//! Two signed W5 transactions: deploy the mint contracts, then authorize the controller.
pub(super) mod contracts;
#[cfg(test)]
mod tests;
use super::*;
use crate::collection::{Collection, Pending, Registry, friendly};
use contracts::MintContracts;
use std::time::{Duration, Instant};

const CONFIRMATION_TIMEOUT: Duration = Duration::from_secs(120);

const ALLOWANCE: Gram = Gram(50_000_000);
const TESTNET: Network = Network::Testnet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Deploy,
    Partial,
    Authorize,
    Complete,
}

fn nonce() -> Result<[u8; 16]> {
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(|_| "cannot obtain deployment randomness")?;
    Ok(id)
}

fn all_sends_skipped(
    records: &crate::network::Transactions,
    admin: &TonAddress,
    hash: &TonHash,
    count: u32,
) -> bool {
    let mut matching = records.transactions.iter().filter(|tx| {
        &tx.account == admin
            && !tx.emulated
            && tx.finality == "finalized"
            && tx
                .in_msg
                .as_ref()
                .is_some_and(|msg| &msg.message_content.hash == hash)
    });
    let Some(tx) = matching.next() else {
        return false;
    };
    matching.next().is_none()
        && !tx.description.aborted
        && tx.out_msgs.is_empty()
        && tx.description.action.as_ref().is_some_and(|a| {
            a.tot_actions == count && a.skipped_actions == count && a.msgs_created == 0
        })
}

pub struct Deployment {
    pending: Pending,
    admin: Account,
    treasury: Option<Account>,
    collection: Collection,
    contracts: MintContracts,
}

impl Deployment {
    pub fn prepare(
        registry: &Registry,
        index: &[Account],
        admin: &Account,
        name: &str,
        to: &str,
        price: Gram,
    ) -> Result<Self> {
        if admin.network != TESTNET || friendly(&admin.address)?.1 != TESTNET {
            return Err("deployment requires a testnet wallet".into());
        }
        if price.0 < 50_000_000 {
            return Err("minimum mint price is 0.05 GRAM".into());
        }
        let treasury = Recipient::resolve(index, TESTNET, to)?;
        if treasury.address.workchain != 0 {
            return Err("treasury must be on the basechain".into());
        }
        let destination = treasury.address.to_base64(false, false, true);
        let pending = if let Some(previous) = registry.pending(name) {
            if previous.admin != admin.address
                || previous.treasury != destination
                || previous.price != price.to_string()
            {
                return Err(
                    "pending deployment requires the original wallet, treasury and mint price"
                        .into(),
                );
            }
            previous.clone()
        } else {
            registry.available(name)?;
            let id = nonce()?;
            Pending {
                name: name.into(),
                admin: admin.address.clone(),
                treasury: destination,
                price: price.to_string(),
                id,
                data_nonce: true,
                deploy: None,
                authorize: None,
            }
        };
        Self::from_pending(registry, pending, admin, treasury.named)
    }

    fn from_pending(
        registry: &Registry,
        pending: Pending,
        admin: &Account,
        treasury: Option<Account>,
    ) -> Result<Self> {
        let contracts = MintContracts::build(
            admin.address.parse()?,
            pending.treasury.parse()?,
            pending.price.parse()?,
            pending.id,
            !pending.data_nonce,
        )?;
        let collection = Collection::new(
            &pending.name,
            &contracts.collection().address.to_base64(false, true, true),
        )?;
        registry.unique(&collection)?;
        Ok(Self {
            pending,
            admin: admin.clone(),
            treasury,
            collection,
            contracts,
        })
    }

    // Replace a checkpoint only after a new review and signature. Cancellation
    // or any RPC failure leaves the original evidence in the registry.
    pub fn reviewable(self, registry: &Registry, rpc: &mut Toncenter) -> Result<Self> {
        self.reviewable_with(registry, |deployment, hash| {
            Ok(deployment.failed_deploy(rpc, hash)? && deployment.inspect(rpc)? == Stage::Deploy)
        })
    }

    fn reviewable_with(
        self,
        registry: &Registry,
        may_replace: impl FnOnce(&Self, &str) -> Result<bool>,
    ) -> Result<Self> {
        if self.pending.authorize.is_none()
            && let Some(hash) = &self.pending.deploy
            && may_replace(&self, hash).map_err(|e| self.uncertain("Deploy", hash, e))?
        {
            let pending = Pending {
                id: nonce()?,
                data_nonce: true,
                deploy: None,
                ..self.pending
            };
            return Self::from_pending(registry, pending, &self.admin, self.treasury);
        }
        Ok(self)
    }

    fn failed_deploy(&self, rpc: &mut Toncenter, hash: &str) -> Result<bool> {
        let records = rpc.transactions(TESTNET, hash, "in")?;
        Ok(all_sends_skipped(
            &records,
            &self.admin.address.parse()?,
            &hash.parse::<TonHash>()?,
            self.contracts.targets.len() as u32,
        ))
    }

    pub fn review_fields(&self) -> Vec<(&'static str, String)> {
        let mut rows = vec![
            ("Collection", self.pending.name.clone()),
            ("Network", "testnet".into()),
            (
                "Administrator",
                format!("{} ({})", self.admin.name, self.admin.address),
            ),
            (
                "Treasury",
                match &self.treasury {
                    Some(account) => format!("{} ({})", account.name, self.pending.treasury),
                    None => self.pending.treasury.clone(),
                },
            ),
            ("Mint price", format!("{} GRAM", self.pending.price)),
        ];
        for target in &self.contracts.targets {
            rows.push((
                target.role,
                format!(
                    "{}  {} GRAM",
                    target.address.to_base64(false, true, true),
                    target.amount
                ),
            ));
        }
        rows.push(("Controller authorization", format!("{ALLOWANCE} GRAM")));
        rows
    }

    fn uncertain(&self, step: &str, hash: &str, reason: impl std::fmt::Display) -> Warning {
        Warning(format!(
            "Deployment status is uncertain.\n\nCollection:   {}\nStep:         {step}\nSigned body:  {hash}\nReason:       {reason}\n\nRepeat the same command to verify progress. An uncertain submission will not be sent again.",
            self.pending.name
        ))
    }

    // Match the complete release data including admin, treasury, policy, validator
    // and controller binding. Only authorization changes the initial registry.
    fn inspect(&self, rpc: &mut Toncenter) -> Result<Stage> {
        self.check_states(|address| {
            rpc.address_state(TESTNET, &address.to_base64(false, true, true))
        })
    }

    fn check_states(&self, mut read: impl FnMut(TonAddress) -> Result<State>) -> Result<Stage> {
        let mut active = 0;
        let mut authorized = false;
        for target in &self.contracts.targets {
            let state = read(target.address)?;
            if matches!(state.status, Status::Uninitialized)
                && !state.suspended
                && state.balance.0 == 0
            {
                continue;
            }
            if !matches!(state.status, Status::Active) || state.suspended || state.balance.0 == 0 {
                return Err(format!("unexpected {} account state", target.role).into());
            }
            let code =
                TonCell::from_boc_base64(state.code.as_deref().ok_or("missing contract code")?)?;
            let data =
                TonCell::from_boc_base64(state.data.as_deref().ok_or("missing contract data")?)?;
            if code.hash()? != target.init.code.as_ref().unwrap().hash()? {
                return Err(format!("unexpected {} code", target.role).into());
            }
            if target.address == self.contracts.collection().address
                && data.hash()? == &self.contracts.authorized
            {
                authorized = true;
            } else if data.hash()? != target.init.data.as_ref().unwrap().hash()? {
                return Err(format!("unexpected {} configuration", target.role).into());
            }
            active += 1;
        }
        match (active, authorized) {
            (0, false) => Ok(Stage::Deploy),
            (4, false) => Ok(Stage::Authorize),
            (4, true) => Ok(Stage::Complete),
            _ => Ok(Stage::Partial),
        }
    }

    // A submitted transaction may be visible on only some accounts while
    // TON Center catches up. Never plan another transfer from a partial view.
    fn progress(&self, rpc: &mut Toncenter) -> Result<Stage> {
        let result = self.poll_progress(CONFIRMATION_TIMEOUT, |retry| {
            if retry {
                rpc.pace_poll(TESTNET);
            }
            self.inspect(rpc)
        });
        if result.is_err()
            && self.pending.authorize.is_none()
            && let Some(hash) = &self.pending.deploy
            && self.failed_deploy(rpc, hash).unwrap_or(false)
            && matches!(self.inspect(rpc), Ok(Stage::Deploy))
        {
            return Err(Warning(format!("Deployment failed: TON skipped all four contract sends.\n\nCollection:   {}\nSigned body:  {hash}\n\nRepeat the same command to review a replacement deployment.", self.pending.name)).into());
        }
        result
    }

    fn poll_progress(
        &self,
        timeout: Duration,
        mut inspect: impl FnMut(bool) -> Result<Stage>,
    ) -> Result<Stage> {
        let (label, hash, expected) = if let Some(hash) = &self.pending.authorize {
            ("Authorize Controller", hash, Stage::Complete)
        } else if let Some(hash) = &self.pending.deploy {
            ("Deploy", hash, Stage::Authorize)
        } else {
            return match inspect(false)? {
                Stage::Partial => {
                    Err("incomplete collection deployment; inspect before retrying".into())
                }
                stage => Ok(stage),
            };
        };

        let start = Instant::now();
        let mut retry = false;
        loop {
            let stage = inspect(retry).map_err(|reason| self.uncertain(label, hash, reason))?;
            if stage == expected || stage == Stage::Complete {
                return Ok(stage);
            }
            if start.elapsed() >= timeout {
                return Err(self
                    .uncertain(
                        label,
                        hash,
                        "The expected contract state is not yet visible.",
                    )
                    .into());
            }
            retry = true;
        }
    }

    fn build(&self, state: &State, stage: Stage) -> Result<(Transfer, Gram)> {
        if !matches!(state.status, Status::Active) {
            let action = match state.status {
                Status::Uninitialized => {
                    "Fund the wallet if needed and complete its first outgoing transaction to activate it."
                }
                _ => "This wallet cannot deploy contracts while frozen. Check its on-chain state.",
            };
            return Err(format!("Deployment requires an active wallet.\n\nAccount:  {}\nNetwork:  testnet\nState:    {}\nBalance:  {} GRAM\n\n{action}",self.admin.name,state.status,state.balance).into());
        }
        let (messages, amount, reserve) = if stage == Stage::Deploy {
            let messages = self
                .contracts
                .targets
                .iter()
                .map(|t| t.message())
                .collect::<Result<Vec<_>>>()?;
            let amount = self
                .contracts
                .targets
                .iter()
                .try_fold(Gram(0), |sum, t| sum.plus(t.amount))?;
            (messages, amount, ALLOWANCE.plus(Gram(10_000_000))?)
        } else {
            (vec![self.contracts.authorize()?], ALLOWANCE, Gram(0))
        };
        let recipient = Recipient {
            named: None,
            address: self.contracts.collection().address,
            bounce: true,
            reserve_record: None,
        };
        let plan = Transfer::build_messages(
            &self.admin,
            recipient,
            amount,
            state,
            now()?.checked_add(120).ok_or("invalid clock")?,
            messages,
        )?;
        Ok((plan, reserve))
    }

    fn plan(&self, rpc: &mut Toncenter, stage: Stage) -> Result<Transfer> {
        let state = rpc.state(&self.admin)?;
        let (mut plan, reserve) = self.build(&state, stage)?;
        plan.fee = rpc.estimate(TESTNET, plan.estimate_request()?)?;
        if plan.total()?.plus(reserve)? > state.balance {
            return Err(
                format!("Insufficient testnet balance for deployment, authorization and fees.\n\nAvailable:  {} GRAM\nRequired:   {} GRAM\n\nFund the administrator wallet before continuing.",state.balance,plan.total()?.plus(reserve)?).into(),
            );
        }
        Ok(plan)
    }

    pub fn execute(
        mut self,
        registry: &mut Registry,
        rpc: &mut Toncenter,
        accounts: &Accounts,
        mut confirm: impl FnMut(&str, Gram, Gram) -> Result<()>,
    ) -> Result<Collection> {
        if accounts.get(&self.admin.name)? != &self.admin
            || self
                .treasury
                .as_ref()
                .is_some_and(|t| accounts.get(&t.name).ok() != Some(t))
        {
            return Err("account changed; review deployment again".into());
        }
        let mut stage = self.progress(rpc)?;
        for (step, label) in [
            (Stage::Deploy, "Deploy"),
            (Stage::Authorize, "Authorize Controller"),
        ] {
            if stage != step {
                continue;
            }
            if step == Stage::Deploy && !self.pending.data_nonce {
                return Err("cannot submit a legacy deployment".into());
            }
            let plan = self.plan(rpc, step)?;
            confirm(label, plan.amount, plan.fee)?;
            if self.inspect(rpc)? != step {
                return Err("deployment changed; review again".into());
            }
            plan.revalidate(&rpc.state(&self.admin)?, now()?)?;
            let signed = plan.signed(accounts)?;
            let hash = signed.body_hash.to_base64();
            if step == Stage::Deploy {
                self.pending.deploy = Some(hash.clone());
            } else {
                self.pending.authorize = Some(hash.clone());
            }
            // Persist identity and the public submission guard before a single broadcast.
            registry.checkpoint(self.pending.clone())?;
            signed
                .broadcast(rpc, TESTNET)
                .map_err(|reason| self.uncertain(label, &hash, reason))?;
            stage = self.progress(rpc)?;
        }
        if stage != Stage::Complete {
            return Err("deployment verification failed".into());
        }
        registry.finish(self.collection.clone()).map_err(|reason|Warning(format!("Deployment verified, but local registration failed.\n\nCollection:  {}\nAddress:     {}\nReason:      {reason}\n\nCheck the registry before deploying again.",self.collection.name,self.collection.address)))?;
        Ok(self.collection)
    }
}
