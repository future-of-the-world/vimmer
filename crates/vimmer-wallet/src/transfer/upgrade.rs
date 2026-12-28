//! Replace a collection's Validator with the release embedded in this build and carry
//! the previous Validator's balance over. Three signed W5 messages, each observed
//! on chain before the next is planned.
use super::deployment::contracts::{self, Target};
use super::*;
use crate::collection::{Collection, Inheritance, Registry};
use crate::explorer::GetResult;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const TESTNET: Network = Network::Testnet;
const TIMEOUT: Duration = Duration::from_secs(120);
const OP_SET_VALIDATOR: u32 = 0x5641_4c32;
const OP_RETIRE: u32 = 0x5245_5452;
const ROLE_VALIDATOR: i128 = 0x5641_4c32;
const FLOOR: u128 = 40_000_000;
const SEED: u128 = 20_000_000;
// validator.tolk: a primary keeps PRIMARY_FLOOR and seeds each of its three
// workers from the balance above it. This is also Pricing's primary target
// (mint-pricing.mjs), so the replacement serves before anything is inherited.
pub(crate) const RESERVE: Gram = Gram(FLOOR + 3 * SEED);
// ACTION_ALLOWANCE in messages.tolk: the smallest attachment the Controller and
// a Validator's retirement accept. Both return the unused part.
const ALLOWANCE: Gram = Gram(50_000_000);
// Fee headroom for the steps after the one being estimated.
const BUFFER: Gram = Gram(40_000_000);

/// What the upgrade reads and submits. TON Center in the CLI, a table in tests.
pub(in crate::transfer) trait Chain {
    fn account(&mut self, address: TonAddress) -> Result<State>;
    fn call(&mut self, address: TonAddress, method: &str, stack: &[Value]) -> Result<GetResult>;
    fn estimate(&mut self, request: Estimate<'_>) -> Result<Gram>;
    fn broadcast(&mut self, signed: &SignedMessage) -> Result<()>;
    /// Keep a keyed client from exhausting confirmation attempts.
    fn pace(&mut self) {}
}

impl Chain for Toncenter {
    fn account(&mut self, address: TonAddress) -> Result<State> {
        self.address_state(TESTNET, &text(address))
    }
    fn call(&mut self, address: TonAddress, method: &str, stack: &[Value]) -> Result<GetResult> {
        Ok(self.getter(TESTNET, address, method, stack)?.data)
    }
    fn estimate(&mut self, request: Estimate<'_>) -> Result<Gram> {
        self.estimate(TESTNET, request)
    }
    fn broadcast(&mut self, signed: &SignedMessage) -> Result<()> {
        signed.broadcast(self, TESTNET)
    }
    fn pace(&mut self) {
        self.pace_poll(TESTNET);
    }
}

fn text(address: TonAddress) -> String {
    address.to_base64(false, true, true)
}

fn code_hash(state: &State) -> Result<TonHash> {
    Ok(*TonCell::from_boc_base64(state.code.as_deref().ok_or("missing contract code")?)?.hash()?)
}

fn body(op: u32, address: TonAddress) -> Result<TonCell> {
    let mut body = TonCell::builder();
    body.write_num(&op, 32)?;
    address.to_msg_address_int().write(&mut body)?;
    Ok(body.build()?)
}

fn argument(number: u8) -> Vec<Value> {
    vec![json!({"type": "num", "value": number.to_string()})]
}

// An administrative message to a mint contract: bounceable, with the unused
// attachment returned to the wallet.
fn admin_message(dest: TonAddress, amount: Gram, op: u32, address: TonAddress) -> Result<TonCell> {
    let mut info = CommonMsgInfoInt::new(dest.to_msg_address(), TLBCoins::from_num(&amount.0)?);
    info.bounce = true;
    Ok(Msg::new(info, body(op, address)?).to_cell()?)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Deploy,
    Switch,
    Inherit,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Self::Deploy => "Deploy replacement Validator",
            Self::Switch => "Switch the Controller to the replacement",
            Self::Inherit => "Inherit the previous Validator's balance",
        }
    }

    fn reached(self, sight: &Sight) -> bool {
        match self {
            Self::Deploy => sight.deployed,
            Self::Switch => sight.switched,
            Self::Inherit => sight.inherited(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Stage {
    Deploy,
    Switch,
    Inherit,
    Complete,
}

#[derive(Debug)]
struct Previous {
    retired: bool,
    foreign: bool,
    balance: Gram,
}

#[derive(Debug)]
struct Sight {
    deployed: bool,
    switched: bool,
    previous: Option<Previous>,
}

impl Sight {
    // Nothing to inherit counts as done. Otherwise retirement is final, but
    // workers close asynchronously: the transfer is complete only once the
    // previous account is down to its floor.
    fn inherited(&self) -> bool {
        self.previous
            .as_ref()
            .is_none_or(|p| p.retired && p.balance.0 <= FLOOR)
    }

    fn stage(&self) -> Stage {
        if !self.deployed {
            Stage::Deploy
        } else if !self.switched {
            Stage::Switch
        } else if !self.inherited() {
            Stage::Inherit
        } else {
            Stage::Complete
        }
    }
}

/// Everything one step needs besides the upgrade itself.
struct Link<'a, C: Chain> {
    registry: &'a mut Registry,
    chain: &'a mut C,
    timeout: Duration,
}

pub struct Outcome {
    pub collection: Collection,
    pub fields: Vec<(&'static str, String)>,
}

pub struct Upgrade {
    collection: Collection,
    admin: Account,
    controller: TonAddress,
    revision: u64,
    /// Absent once the collection runs the embedded release and nothing is pending.
    previous: Option<TonAddress>,
    /// The Validator the Controller names when the upgrade was prepared.
    current: TonAddress,
    replacement: Target,
    code: TonHash,
    stage: Stage,
}

impl Upgrade {
    /// Read everything the upgrade depends on. No password and nothing signed.
    pub fn prepare(
        registry: &Registry,
        index: &[Account],
        rpc: &mut Toncenter,
        name: &str,
    ) -> Result<Self> {
        Self::survey(registry, index, rpc, name, &contracts::bundle()?)
    }

    fn survey<C: Chain>(
        registry: &Registry,
        index: &[Account],
        chain: &mut C,
        name: &str,
        bundle: &contracts::Bundle,
    ) -> Result<Self> {
        let collection = registry.get(name)?;
        if collection.network != TESTNET {
            return Err(format!(
                "Upgrades are testnet-only.\n\nCollection:  {name}\nNetwork:     {}\n\nOnly a testnet collection deployed by this CLI can be upgraded.",
                collection.network.name()
            )
            .into());
        }
        let root: TonAddress = collection.address.parse()?;
        crate::collection::verify_state(&chain.account(root)?)?;
        let controller = chain.call(root, "get_mint_controller", &[])?.address(0)?;
        let state = chain.account(controller)?;
        if !matches!(state.status, Status::Active)
            || code_hash(&state)? != *contracts::cell(bundle, "controller")?.hash()?
        {
            return Err(
                "Unsupported Controller. Only a collection deployed by this CLI can be upgraded."
                    .into(),
            );
        }
        let config = chain.call(controller, "get_config", &[])?;
        let (admin, current) = (config.address(1)?, config.address(3)?);
        if config.address(4)? != root {
            return Err("The Controller is not bound to this collection.".into());
        }
        if config.flag(5)? {
            return Err("The Controller is paused. Resume minting before upgrading.".into());
        }
        let account = index
            .iter()
            .find(|a| a.network == TESTNET && a.address.parse::<TonAddress>().is_ok_and(|a| a == admin))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "The collection's admin is not in this wallet.\n\nAdmin:  {}\n\nRun `vimmer wallet list`. Import the admin account before upgrading the collection.",
                    text(admin)
                )
            })?;
        let code = contracts::cell(bundle, "validator")?;
        let mut upgrade = Self::assemble(
            collection.clone(),
            account,
            controller,
            config.number(0)?,
            None,
            Target::new(
                "Validator",
                code.clone(),
                contracts::validator_data(admin, 0)?,
                None,
                RESERVE.0,
            )?,
            *code.hash()?,
        );
        upgrade.current = current;
        // The Controller forgets the previous Validator once switched. A repeated
        // command takes it from the registry and only finishes the transfer.
        if current == upgrade.replacement.address {
            if let Some(record) = registry.inheritance_into(&text(current)) {
                upgrade.previous = Some(record.previous.parse()?);
                upgrade.check_previous(chain)?;
            }
            upgrade.stage = upgrade.inspect(chain)?.stage();
            return Ok(upgrade);
        }
        let previous_code = code_hash(&chain.account(current)?)?;
        // Registry keys cannot be migrated by swapping a Validator. Mixing
        // byte and geometry IDs would allow a second mint of the same art.
        if !bundle.geometry_validators.contains(&previous_code.to_hex()) {
            return Err(
                "Incompatible Validator identity. Use a fresh collection for geometry IDs.".into(),
            );
        }
        if previous_code == upgrade.code {
            // The embedded release, deployed from elsewhere: nothing to replace.
            upgrade.stage = Stage::Complete;
            return Ok(upgrade);
        }
        upgrade.previous = Some(current);
        upgrade.check_previous(chain)?;
        let state = chain.account(upgrade.replacement.address)?;
        let pristine = matches!(state.status, Status::Uninitialized)
            && !state.suspended
            && state.balance.0 == 0;
        if !pristine && !matches!(state.status, Status::Active) {
            return Err(format!(
                "The replacement Validator address holds an unexpected account state.\n\nAddress:  {}\nState:    {}\n\nNothing was sent. Inspect the address before upgrading.",
                text(upgrade.replacement.address),
                state.status
            )
            .into());
        }
        upgrade.stage = upgrade.inspect(chain)?.stage();
        Ok(upgrade)
    }

    pub fn admin(&self) -> &Account {
        &self.admin
    }

    /// The Validator the Controller named when the upgrade was prepared.
    pub fn current(&self) -> String {
        text(self.current)
    }

    /// Nothing left to sign: the embedded release is already active and any
    /// recorded transfer has completed.
    pub fn finished(&self) -> bool {
        self.stage == Stage::Complete
    }

    /// Drop the record of a completed transfer. No password is needed.
    pub fn settle(&self, registry: &mut Registry) -> Result<()> {
        if let Some(previous) = self.previous.filter(|_| self.stage == Stage::Complete) {
            registry.unpin(&text(previous))?;
        }
        Ok(())
    }

    pub fn review_fields(&self) -> Vec<(&'static str, String)> {
        let mut rows = vec![
            ("Collection", self.collection.name.clone()),
            ("Network", "testnet".into()),
            ("Address", self.collection.address.clone()),
            (
                "Controller",
                format!("{}  revision {}", text(self.controller), self.revision),
            ),
            (
                "Administrator",
                format!("{} ({})", self.admin.name, self.admin.address),
            ),
            (
                "Replacement validator",
                format!(
                    "{}  code {}",
                    text(self.replacement.address),
                    self.code.to_hex().get(..16).unwrap_or("")
                ),
            ),
            (
                "Deploy",
                if self.stage > Stage::Deploy {
                    "already deployed".into()
                } else {
                    format!("{RESERVE} GRAM")
                },
            ),
            ("Switch", format!("{ALLOWANCE} GRAM")),
        ];
        if let Some(previous) = self.previous {
            rows.push(("Previous validator", text(previous)));
            rows.push(("Inherit", format!("{ALLOWANCE} GRAM")));
        }
        rows
    }

    /// Sign and send the remaining steps in order. Each is planned from fresh
    /// wallet state, broadcast once and observed before the next one.
    pub fn execute(
        self,
        registry: &mut Registry,
        rpc: &mut Toncenter,
        accounts: &Accounts,
        confirm: impl FnMut(&str, Gram, Gram) -> Result<()>,
    ) -> Result<Outcome> {
        self.run(registry, rpc, accounts, TIMEOUT, confirm)
    }

    fn run<C: Chain>(
        mut self,
        registry: &mut Registry,
        chain: &mut C,
        accounts: &Accounts,
        timeout: Duration,
        mut confirm: impl FnMut(&str, Gram, Gram) -> Result<()>,
    ) -> Result<Outcome> {
        if accounts.get(&self.admin.name)? != &self.admin {
            return Err("account changed; review the upgrade again".into());
        }
        let mut sight = self.inspect(chain)?;
        // An earlier run may have broadcast a step that is not visible yet. Give
        // it the same two minutes before planning anything, without resending.
        if self
            .previous
            .as_ref()
            .is_some_and(|p| registry.inheritance(&text(*p)).is_some())
            && sight.stage() != Stage::Complete
        {
            let pending = sight.stage();
            sight = self.wait(chain, timeout, |s| s.stage() != pending)?;
        }
        // The balance the previous Validator holds just before its retirement.
        let mut transferred = None;
        for step in [Step::Deploy, Step::Switch, Step::Inherit] {
            if step == Step::Inherit && self.previous.is_none() {
                continue;
            }
            if !step.reached(&sight) {
                if step == Step::Inherit {
                    transferred = sight.previous.as_ref().map(|p| p.balance);
                }
                let mut link = Link {
                    registry,
                    chain,
                    timeout,
                };
                sight = self.advance(step, sight, &mut link, accounts, &mut confirm)?;
            }
        }
        let previous = self.previous.take();
        if let Some(previous) = previous {
            registry.unpin(&text(previous))?;
        }
        let mut fields = vec![(
            "Validator",
            format!(
                "{}  {} GRAM",
                text(self.replacement.address),
                chain.account(self.replacement.address)?.balance
            ),
        )];
        if let Some(address) = previous {
            let retained = sight.previous.map_or(Gram(0), |p| p.balance);
            if let Some(before) = transferred {
                fields.push((
                    "Inherited",
                    format!("{} GRAM", Gram(before.0.saturating_sub(retained.0))),
                ));
            }
            fields.push((
                "Previous validator",
                format!("{}  {retained} GRAM retained", text(address)),
            ));
        }
        Ok(Outcome {
            collection: self.collection.clone(),
            fields,
        })
    }

    fn advance<C: Chain>(
        &self,
        step: Step,
        mut sight: Sight,
        link: &mut Link<'_, C>,
        accounts: &Accounts,
        confirm: &mut impl FnMut(&str, Gram, Gram) -> Result<()>,
    ) -> Result<Sight> {
        match step {
            Step::Deploy => {}
            Step::Switch => {
                // Remember the replaced Validator before the Controller forgets it.
                link.registry.pin(Inheritance {
                    collection: self.collection.name.clone(),
                    previous: text(self.inherit_target()?),
                    successor: text(self.replacement.address),
                })?;
            }
            Step::Inherit => {
                if sight.previous.as_ref().is_some_and(|p| p.foreign) {
                    return Err(
                        "The previous Validator is retired to another account. Its balance cannot be inherited."
                            .into(),
                    );
                }
                // Retirement needs an idle primary and idle funded workers. A busy
                // worker withholds its acknowledgement, so wait instead of leaving
                // a half transfer; the switch is already complete at this point.
                self.quiet(link.chain, link.timeout)?;
                sight = self.inspect(link.chain)?;
                if step.reached(&sight) {
                    return Ok(sight);
                }
            }
        }
        let plan = self.plan(link.chain, step)?;
        confirm(step.label(), plan.amount, plan.fee)?;
        if self.inspect(link.chain)?.stage() != sight.stage() {
            return Err("collection changed; review the upgrade again".into());
        }
        plan.revalidate(&link.chain.account(self.admin.address.parse()?)?, now()?)?;
        let signed = plan.signed(accounts)?;
        link.chain
            .broadcast(&signed)
            .map_err(|reason| self.uncertain(step, &reason.to_string()))?;
        let sight = self.wait(link.chain, link.timeout, |s| step.reached(s))?;
        if step.reached(&sight) {
            Ok(sight)
        } else {
            Err(self
                .uncertain(step, "The expected state is not yet visible.")
                .into())
        }
    }

    fn inherit_target(&self) -> Result<TonAddress> {
        self.previous.ok_or_else(|| "nothing to inherit".into())
    }

    fn quiet<C: Chain>(&self, chain: &mut C, timeout: Duration) -> Result<()> {
        let address = self.inherit_target()?;
        let start = Instant::now();
        loop {
            let idle = chain.call(address, "get_capacity", &[])?.number(0)? == 0;
            let mask = chain.call(address, "get_pool", &[])?.number(3)?;
            let mut workers = true;
            for slot in 1..=3u8 {
                if mask >> (slot - 1) & 1 == 1 {
                    let worker = chain
                        .call(address, "get_worker", &argument(slot))?
                        .address(0)?;
                    workers &= chain.call(worker, "get_capacity", &[])?.number(0)? == 0;
                }
            }
            if idle && workers {
                return Ok(());
            }
            if start.elapsed() >= timeout {
                return Err(Warning(
                    format!(
                        "Balance inheritance is pending.\n\nCollection:          {}\nPrevious validator:  {}\n\nIt still holds validations. Repeat the same command once they finish; the switch is complete.",
                        self.collection.name,
                        text(address)
                    ),
                )
                .into());
            }
            chain.pace();
        }
    }

    fn plan<C: Chain>(&self, chain: &mut C, step: Step) -> Result<Transfer> {
        let state = chain.account(self.admin.address.parse()?)?;
        if !matches!(state.status, Status::Active) {
            return Err(format!(
                "Upgrading requires an active wallet.\n\nAccount:  {}\nNetwork:  testnet\nState:    {}\nBalance:  {} GRAM\n\nFund the administrator wallet and complete its first transaction to activate it.",
                self.admin.name, state.status, state.balance
            )
            .into());
        }
        let plan = self.build(chain, &state, step)?;
        let required = self.remaining(step)?.plus(plan.fee)?.plus(BUFFER)?;
        if required > state.balance {
            return Err(format!(
                "Insufficient testnet balance for the upgrade and fees.\n\nAvailable:  {} GRAM\nRequired:   {required} GRAM\n\nFund the administrator wallet before continuing.",
                state.balance
            )
            .into());
        }
        Ok(plan)
    }

    // The reviewed destination, attachment, bounce flag and single message of a step.
    fn parts(&self, step: Step) -> Result<(TonAddress, Gram, bool, TonCell)> {
        let previous = || self.inherit_target();
        Ok(match step {
            Step::Deploy => (
                self.replacement.address,
                RESERVE,
                false,
                self.replacement.message()?,
            ),
            Step::Switch => (
                self.controller,
                ALLOWANCE,
                true,
                admin_message(
                    self.controller,
                    ALLOWANCE,
                    OP_SET_VALIDATOR,
                    self.replacement.address,
                )?,
            ),
            Step::Inherit => (
                previous()?,
                ALLOWANCE,
                true,
                admin_message(previous()?, ALLOWANCE, OP_RETIRE, self.replacement.address)?,
            ),
        })
    }

    fn build<C: Chain>(&self, chain: &mut C, state: &State, step: Step) -> Result<Transfer> {
        let (address, amount, bounce, message) = self.parts(step)?;
        let recipient = Recipient {
            named: None,
            address,
            bounce,
            reserve_record: None,
        };
        let mut plan = Transfer::build_messages(
            &self.admin,
            recipient,
            amount,
            state,
            now()?.checked_add(120).ok_or("invalid clock")?,
            vec![message],
        )?;
        plan.fee = chain.estimate(plan.estimate_request()?)?;
        Ok(plan)
    }

    // Everything this step and the later ones still attach.
    fn remaining(&self, step: Step) -> Result<Gram> {
        let mut total = if step == Step::Deploy {
            RESERVE
        } else {
            ALLOWANCE
        };
        if step != Step::Inherit {
            total = total.plus(ALLOWANCE)?;
            if self.previous.is_some() {
                total = total.plus(ALLOWANCE)?;
            }
        }
        Ok(total)
    }

    fn inspect<C: Chain>(&self, chain: &mut C) -> Result<Sight> {
        let state = chain.account(self.replacement.address)?;
        let deployed = match state.status {
            Status::Active => {
                if code_hash(&state)? != self.code {
                    return Err(format!(
                        "The replacement Validator runs unexpected code.\n\nAddress:  {}\n\nNothing was sent.",
                        text(self.replacement.address)
                    )
                    .into());
                }
                true
            }
            _ => false,
        };
        let switched = chain
            .call(self.controller, "get_validator", &[])?
            .address(0)?
            == self.replacement.address;
        let previous = match self.previous {
            Some(address) => {
                let state = chain.account(address)?;
                let successor = chain
                    .call(address, "get_successor", &[])?
                    .optional_address(0)?;
                Some(Previous {
                    retired: successor == Some(self.replacement.address),
                    foreign: successor.is_some_and(|s| s != self.replacement.address),
                    balance: state.balance,
                })
            }
            None => None,
        };
        Ok(Sight {
            deployed,
            switched,
            previous,
        })
    }

    fn check_previous<C: Chain>(&self, chain: &mut C) -> Result<()> {
        let address = self.inherit_target()?;
        let read = |chain: &mut C, method: &str| {
            chain.call(address, method, &[]).map_err(|e| {
                format!(
                    "Cannot read the previous Validator {}.\n\nReason:  {e}",
                    text(address)
                )
            })
        };
        let admin: TonAddress = self.admin.address.parse()?;
        let migration = read(chain, "get_migration")?;
        if migration.number(0)? != ROLE_VALIDATOR || migration.address(1)? != admin {
            return Err(format!(
                "The previous Validator is not administered by this wallet.\n\nValidator:  {}\nAdmin:      {}\n\nOnly its own admin can transfer its balance.",
                text(address),
                self.admin.address
            )
            .into());
        }
        if let Some(successor) = read(chain, "get_successor")?.optional_address(0)?
            && successor != self.replacement.address
        {
            return Err(format!(
                "The previous Validator is already retired to another account.\n\nValidator:  {}\nSuccessor:  {}\n\nIts balance cannot be inherited.",
                text(address),
                text(successor)
            )
            .into());
        }
        Ok(())
    }

    fn wait<C: Chain>(
        &self,
        chain: &mut C,
        timeout: Duration,
        until: impl Fn(&Sight) -> bool,
    ) -> Result<Sight> {
        let start = Instant::now();
        let mut sight = self.inspect(chain)?;
        while !until(&sight) && start.elapsed() < timeout {
            chain.pace();
            sight = self.inspect(chain)?;
        }
        Ok(sight)
    }

    fn uncertain(&self, step: Step, reason: &str) -> Warning {
        Warning(format!(
            "Upgrade status is uncertain.\n\nCollection:  {}\nStep:        {}\nReason:      {reason}\n\nRepeat the same command to continue from the verified step. An uncertain submission will not be sent again.",
            self.collection.name,
            step.label()
        ))
    }
    pub(in crate::transfer) fn assemble(
        collection: Collection,
        admin: Account,
        controller: TonAddress,
        revision: i128,
        previous: Option<TonAddress>,
        replacement: Target,
        code: TonHash,
    ) -> Self {
        Self {
            collection,
            admin,
            controller,
            revision: u64::try_from(revision).unwrap_or(0),
            previous,
            current: previous.unwrap_or(replacement.address),
            replacement,
            code,
            stage: Stage::Deploy,
        }
    }
}

/// Fixtures for the sandbox suites, which drive the signed messages themselves.
#[cfg(test)]
impl Upgrade {
    /// The address the embedded release is deployed to for this admin.
    pub(in crate::transfer) fn validator(&self) -> TonAddress {
        self.replacement.address
    }

    /// One signed step for a wallet at `state`, with a flat fee estimate. Used by
    /// the sandbox fixtures, which do not consult TON Center.
    pub(in crate::transfer) fn signed_step(
        &self,
        step: usize,
        state: &State,
        accounts: &Accounts,
    ) -> Result<String> {
        struct Flat(Gram);
        impl Chain for Flat {
            fn account(&mut self, _: TonAddress) -> Result<State> {
                unreachable!("no reads while signing")
            }
            fn call(&mut self, _: TonAddress, _: &str, _: &[Value]) -> Result<GetResult> {
                unreachable!("no reads while signing")
            }
            fn estimate(&mut self, _: Estimate<'_>) -> Result<Gram> {
                Ok(self.0)
            }
            fn broadcast(&mut self, _: &SignedMessage) -> Result<()> {
                unreachable!("no broadcasts while signing")
            }
        }
        let step = [Step::Deploy, Step::Switch, Step::Inherit]
            .get(step)
            .copied()
            .ok_or("unknown upgrade step")?;
        Ok(self
            .build(&mut Flat(Gram(0)), state, step)?
            .signed(accounts)?
            .encoded)
    }
}

#[cfg(test)]
mod tests;
