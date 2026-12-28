use super::*;
use crate::transfer::deployment::contracts;
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use ton::block_tlb::CommonMsgInfo;

// TON Center v3 encodes integers as 0x-prefixed hex and addresses as cells.
fn num(value: i128) -> Value {
    let sign = if value < 0 { "-" } else { "" };
    json!({"type": "num", "value": format!("{sign}{:#x}", value.unsigned_abs())})
}

fn address(address: TonAddress) -> Result<Value> {
    let mut cell = TonCell::builder();
    address.to_msg_address_int().write(&mut cell)?;
    Ok(json!({"type": "cell", "value": cell.build()?.to_boc_base64()?}))
}

// TON Center v3 returns an absent `address?` as TVM null.
fn null_address() -> Value {
    json!({"type": "list", "value": []})
}

fn active(code: &str, balance: &str) -> Value {
    json!({"status": "active", "balance": balance, "code": code})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Deploy,
    Switch,
    Retire,
    Nothing,
    Fail,
}

/// A scripted chain: reads come from tables, each broadcast applies the next effect.
#[derive(Clone)]
struct Table {
    controller: TonAddress,
    previous: TonAddress,
    replacement: TonAddress,
    validator: String,
    accounts: HashMap<TonAddress, Value>,
    getters: HashMap<(TonAddress, &'static str), Vec<Value>>,
    effects: VecDeque<Effect>,
    sent: Vec<TonHash>,
    fee: Gram,
}

impl Table {
    fn getter(&mut self, target: TonAddress, method: &'static str, stack: Vec<Value>) {
        self.getters.insert((target, method), stack);
    }

    fn stack(&self, target: TonAddress, method: &'static str) -> Vec<Value> {
        self.getters[&(target, method)].clone()
    }

    fn deployed(&mut self) {
        self.accounts.insert(
            self.replacement,
            active(&self.validator, &RESERVE.0.to_string()),
        );
    }

    // The Controller's terms and its getter both name the replacement.
    fn switched(&mut self) {
        self.getter(
            self.controller,
            "get_validator",
            vec![address(self.replacement).unwrap()],
        );
        let mut config = self.stack(self.controller, "get_config");
        config[3] = address(self.replacement).unwrap();
        self.getter(self.controller, "get_config", config);
    }

    fn retired(&mut self, successor: TonAddress) {
        self.getter(
            self.previous,
            "get_successor",
            vec![address(successor).unwrap()],
        );
        if successor == self.replacement {
            self.accounts.get_mut(&self.previous).unwrap()["balance"] = json!(FLOOR.to_string());
        }
    }
}

impl Chain for Table {
    fn account(&mut self, target: TonAddress) -> Result<State> {
        Ok(serde_json::from_value(
            self.accounts
                .get(&target)
                .cloned()
                .unwrap_or(json!({"status": "uninit", "balance": "0"})),
        )?)
    }
    fn call(&mut self, target: TonAddress, method: &str, _: &[Value]) -> Result<GetResult> {
        let stack = self
            .getters
            .get(&(target, method))
            .cloned()
            .ok_or_else(|| format!("no getter {method} on {}", text(target)))?;
        Ok(serde_json::from_value(
            json!({"exit_code": 0, "gas_used": 0, "stack": stack}),
        )?)
    }
    fn estimate(&mut self, _: Estimate<'_>) -> Result<Gram> {
        Ok(self.fee)
    }
    fn broadcast(&mut self, signed: &SignedMessage) -> Result<()> {
        self.sent.push(signed.body_hash);
        match self.effects.pop_front().ok_or("unexpected broadcast")? {
            Effect::Deploy => self.deployed(),
            Effect::Switch => self.switched(),
            Effect::Retire => self.retired(self.replacement),
            Effect::Nothing => {}
            Effect::Fail => return Err("rejected".into()),
        }
        Ok(())
    }
}

struct World {
    accounts: Accounts,
    admin: Account,
    _dir: tempfile::TempDir,
    path: PathBuf,
    root: TonAddress,
    controller: TonAddress,
    previous: TonAddress,
    other: TonAddress,
    worker: TonAddress,
    codes: HashMap<&'static str, String>,
    table: Table,
}

// The fixture uses the Item code as a distinct earlier Validator binary.
// Approve it only in the simulated upgrade path, never in the release bundle.
fn test_bundle() -> Result<contracts::Bundle> {
    let mut bundle = contracts::bundle()?;
    let previous = contracts::cell(&bundle, "item")?.hash()?.to_hex();
    bundle.geometry_validators.push(previous);
    Ok(bundle)
}

impl World {
    fn new() -> Result<Self> {
        let accounts = crate::transfer::tests::accounts()?;
        let admin = accounts.get("test")?.clone();
        let owner: TonAddress = admin.address.parse()?;
        let bundle = contracts::bundle()?;
        let codes: HashMap<&'static str, String> =
            ["collection", "controller", "validator", "item"]
                .into_iter()
                .map(|key| Ok((key, contracts::cell(&bundle, key)?.to_boc_base64()?)))
                .collect::<Result<_>>()?;
        let at = |byte: u8| TonAddress::new(0, [byte; 32].into());
        let (root, controller, pricing, previous, other, worker) =
            (at(1), at(2), at(3), at(4), at(5), at(6));
        let replacement = Target::new(
            "Validator",
            TonCell::from_boc_base64(&codes["validator"])?,
            contracts::validator_data(owner, 0)?,
            None,
            RESERVE.0,
        )?
        .address;
        let wallet = wallet(admin.public_key, TESTNET)?;
        let data = WalletV5Data::from_cell(&WalletVersion::get_default_data(
            wallet.version,
            &wallet.key_pair,
            wallet.wallet_id,
        )?)?;
        let mut table = Table {
            controller,
            previous,
            replacement,
            validator: codes["validator"].clone(),
            accounts: HashMap::new(),
            getters: HashMap::new(),
            effects: VecDeque::new(),
            sent: Vec::new(),
            fee: Gram(1_000_000),
        };
        for (target, key) in [(root, "collection"), (controller, "controller")] {
            table
                .accounts
                .insert(target, active(&codes[key], "1000000000"));
        }
        // The previous Validator runs another release of the same contract family.
        table
            .accounts
            .insert(previous, active(&codes["item"], "349912065"));
        table.accounts.insert(
            owner,
            json!({"status":"active","balance":"3000000000",
                "code": boc(WalletVersion::get_code(wallet.version)?)?,
                "data": boc(&data.to_cell()?)?}),
        );
        table.getter(root, "get_mint_controller", vec![address(controller)?]);
        table.getter(
            controller,
            "get_config",
            vec![
                num(1),
                address(owner)?,
                address(pricing)?,
                address(previous)?,
                address(root)?,
                num(0),
            ],
        );
        table.getter(controller, "get_validator", vec![address(previous)?]);
        table.getter(
            previous,
            "get_migration",
            vec![num(ROLE_VALIDATOR), address(owner)?, num(0)],
        );
        table.getter(previous, "get_successor", vec![null_address()]);
        table.getter(previous, "get_capacity", vec![num(0); 6]);
        table.getter(
            previous,
            "get_pool",
            vec![num(0), num(3), num(0xee6b280), num(0), num(0)],
        );
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collections.json");
        let mut registry = Registry::open(&path)?;
        registry.finish(Collection::new("genesis", &text(root))?)?;
        drop(registry);
        Ok(Self {
            accounts,
            admin,
            _dir: dir,
            path,
            root,
            controller,
            previous,
            other,
            worker,
            codes,
            table,
        })
    }

    fn owner(&self) -> TonAddress {
        self.admin.address.parse().unwrap()
    }

    fn registry(&self) -> Result<Registry> {
        Registry::open(&self.path)
    }

    fn pin(&self) -> Result<()> {
        self.registry()?.pin(Inheritance {
            collection: "genesis".into(),
            previous: text(self.previous),
            successor: text(self.table.replacement),
        })
    }

    fn survey(&mut self) -> Result<Upgrade> {
        Upgrade::survey(
            &self.registry()?,
            &self.accounts.index,
            &mut self.table,
            "genesis",
            &test_bundle()?,
        )
    }

    fn run(
        &mut self,
        effects: &[Effect],
        confirm: impl FnMut(&str, Gram, Gram) -> Result<()>,
    ) -> Result<Outcome> {
        let mut registry = self.registry()?;
        let upgrade = Upgrade::survey(
            &registry,
            &self.accounts.index,
            &mut self.table,
            "genesis",
            &test_bundle()?,
        )?;
        self.table.effects = effects.iter().copied().collect();
        upgrade.run(
            &mut registry,
            &mut self.table,
            &self.accounts,
            Duration::ZERO,
            confirm,
        )
    }
}

const FULL: [Effect; 3] = [Effect::Deploy, Effect::Switch, Effect::Retire];

fn accepting(_: &str, _: Gram, _: Gram) -> Result<()> {
    Ok(())
}

// Every refusal happens before a password is requested or anything is signed.
fn refused(world: &mut World, message: &str) {
    let error = world
        .survey()
        .err()
        .expect("expected a refusal")
        .to_string();
    assert!(error.contains(message), "{error}");
    assert!(world.table.sent.is_empty());
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn survey_refuses_unsafe_upgrades_before_anything_is_signed() -> Result<()> {
    let mut w = World::new()?;
    w.table
        .accounts
        .insert(w.root, active(&w.codes["item"], "1"));
    refused(&mut w, "Unsupported Collection");

    let mut w = World::new()?;
    let mut controller = w.table.accounts[&w.controller].clone();
    controller["code"] = json!(w.codes["validator"]);
    w.table.accounts.insert(w.controller, controller);
    refused(&mut w, "Unsupported Controller");

    let mut w = World::new()?;
    let error = Upgrade::survey(
        &w.registry()?,
        &w.accounts.index,
        &mut w.table,
        "genesis",
        &contracts::bundle()?,
    )
    .err()
    .expect("unapproved identity scheme");
    assert!(error.to_string().contains("fresh collection"));
    assert!(w.table.sent.is_empty());

    let mut w = World::new()?;
    let mut config = w.table.stack(w.controller, "get_config");
    config[4] = address(w.other)?;
    w.table.getter(w.controller, "get_config", config);
    refused(&mut w, "not bound");

    let mut w = World::new()?;
    let mut config = w.table.stack(w.controller, "get_config");
    config[5] = num(-1);
    w.table.getter(w.controller, "get_config", config);
    refused(&mut w, "paused");

    let mut w = World::new()?;
    w.table.getter(
        w.previous,
        "get_migration",
        vec![num(ROLE_VALIDATOR), address(w.other)?, num(0)],
    );
    refused(&mut w, "not administered");

    let mut w = World::new()?;
    w.table.getter(
        w.previous,
        "get_migration",
        vec![num(0x5052_4943), address(w.owner())?, num(0)],
    );
    refused(&mut w, "not administered");

    let mut w = World::new()?;
    w.table
        .getter(w.previous, "get_successor", vec![address(w.other)?]);
    refused(&mut w, "retired to another account");

    for state in [
        active(&w.codes["item"], "1"),
        json!({"status":"frozen","balance":"1","code": w.codes["item"]}),
        json!({"status":"uninit","balance":"5"}),
    ] {
        let mut w = World::new()?;
        w.table.accounts.insert(w.table.replacement, state);
        refused(&mut w, "unexpected");
    }

    // The admin must be a local testnet account.
    let mut w = World::new()?;
    let index = Vec::from([w.accounts.get("main")?.clone()]);
    let error = Upgrade::survey(
        &w.registry()?,
        &index,
        &mut w.table,
        "genesis",
        &contracts::bundle()?,
    )
    .err()
    .expect("expected a refusal")
    .to_string();
    assert!(error.contains("not in this wallet"), "{error}");
    assert!(error.contains(&text(w.owner())), "{error}");

    // Mainnet collections are out of scope.
    let mut w = World::new()?;
    let mut registry = w.registry()?;
    registry.finish(Collection::new(
        "main",
        &TonAddress::new(0, [9; 32].into()).to_base64(true, true, true),
    )?)?;
    drop(registry);
    let error = Upgrade::survey(
        &w.registry()?,
        &w.accounts.index,
        &mut w.table,
        "main",
        &contracts::bundle()?,
    )
    .err()
    .expect("expected a refusal")
    .to_string();
    assert!(error.contains("testnet-only"), "{error}");
    assert!(w.table.sent.is_empty());
    Ok(())
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn survey_reports_the_first_unfinished_step() -> Result<()> {
    let mut w = World::new()?;
    let upgrade = w.survey()?;
    assert!(upgrade.stage == Stage::Deploy && !upgrade.finished());
    assert_eq!(upgrade.admin().address, w.admin.address);
    assert_eq!(
        upgrade.review_fields(),
        vec![
            ("Collection", "genesis".into()),
            ("Network", "testnet".into()),
            ("Address", text(w.root)),
            ("Controller", format!("{}  revision 1", text(w.controller))),
            ("Administrator", format!("test ({})", w.admin.address)),
            (
                "Replacement validator",
                format!(
                    "{}  code {}",
                    text(w.table.replacement),
                    upgrade.code.to_hex()[..16].to_owned()
                )
            ),
            ("Deploy", format!("{RESERVE} GRAM")),
            ("Switch", format!("{ALLOWANCE} GRAM")),
            ("Previous validator", text(w.previous)),
            ("Inherit", format!("{ALLOWANCE} GRAM")),
        ]
    );

    // A deployed replacement is not deployed twice.
    w.table.deployed();
    let upgrade = w.survey()?;
    assert!(upgrade.stage == Stage::Switch);
    assert!(
        upgrade
            .review_fields()
            .contains(&("Deploy", "already deployed".into()))
    );

    // After the switch the Controller no longer names the previous Validator.
    w.table.switched();
    let upgrade = w.survey()?;
    assert!(upgrade.stage == Stage::Complete && upgrade.finished());

    // A recorded inheritance restores it and only the transfer remains.
    w.pin()?;
    let upgrade = w.survey()?;
    assert!(upgrade.stage == Stage::Inherit && !upgrade.finished());

    // A record left behind by an interrupted run is cleaned up without signing.
    w.table.retired(w.table.replacement);
    let upgrade = w.survey()?;
    assert!(upgrade.stage == Stage::Complete && upgrade.finished());
    upgrade.settle(&mut w.registry()?)?;
    assert!(w.table.sent.is_empty());
    assert!(w.registry()?.inheritance(&text(w.previous)).is_none());
    Ok(())
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn steps_carry_the_contract_operations() -> Result<()> {
    let w = World::new()?;
    let mut table = w.table.clone();
    let upgrade = Upgrade::survey(
        &w.registry()?,
        &w.accounts.index,
        &mut table,
        "genesis",
        &test_bundle()?,
    )?;
    let (replacement, previous) = (w.table.replacement, w.previous);

    // The replacement is a fresh primary for this admin at a deterministic address.
    let target = Target::new(
        "Validator",
        TonCell::from_boc_base64(&w.codes["validator"])?,
        contracts::validator_data(w.owner(), 0)?,
        None,
        RESERVE.0,
    )?;
    assert_eq!(upgrade.replacement.address, target.address);
    assert_ne!(target.address, previous);
    assert_eq!(*target.init.code.as_ref().unwrap().hash()?, upgrade.code);

    let (dest, amount, bounce, message) = upgrade.parts(Step::Deploy)?;
    assert_eq!((dest, amount, bounce), (replacement, RESERVE, false));
    assert_eq!(message.hash()?, target.message()?.hash()?);

    for (step, op, dest) in [
        (Step::Switch, OP_SET_VALIDATOR, w.controller),
        (Step::Inherit, OP_RETIRE, previous),
    ] {
        let (to, amount, bounce, message) = upgrade.parts(step)?;
        assert_eq!((to, amount, bounce), (dest, ALLOWANCE, true));
        let message = Msg::<TonCell>::from_cell(&message)?;
        let CommonMsgInfo::Int(info) = message.info else {
            panic!("expected an internal message")
        };
        assert!(info.bounce);
        assert_eq!(TonAddress::from_msg_address(info.dst)?, dest);
        assert_eq!(info.value.coins.to_u128(), ALLOWANCE.0);
        let body = message.body.into_inner();
        let mut parser = body.parser();
        assert_eq!(parser.read_num::<u32>(32)?, op);
        assert_eq!(TonAddress::read(&mut parser)?, replacement);
        parser.ensure_empty()?;
    }
    Ok(())
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn execute_sends_each_step_once_and_finishes_the_inheritance() -> Result<()> {
    let mut w = World::new()?;
    let fee = w.table.fee;
    let mut labels = Vec::new();
    let outcome = w.run(&FULL, |step, amount, fee| {
        labels.push((step.to_owned(), amount, fee));
        Ok(())
    })?;
    assert_eq!(
        labels,
        [
            ("Deploy replacement Validator".to_owned(), RESERVE, fee),
            (
                "Switch the Controller to the replacement".to_owned(),
                ALLOWANCE,
                fee
            ),
            (
                "Inherit the previous Validator's balance".to_owned(),
                ALLOWANCE,
                fee
            ),
        ]
    );
    assert_eq!(w.table.sent.len(), 3);
    assert_eq!(w.table.sent.iter().collect::<HashSet<_>>().len(), 3);
    assert!(w.registry()?.inheritance(&text(w.previous)).is_none());
    assert_eq!(
        outcome.fields,
        vec![
            (
                "Validator",
                format!("{}  0.100000000 GRAM", text(w.table.replacement))
            ),
            ("Inherited", "0.309912065 GRAM".to_owned()),
            (
                "Previous validator",
                format!("{}  0.040000000 GRAM retained", text(w.previous))
            ),
        ]
    );
    Ok(())
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn execute_resumes_from_the_first_unfinished_step() -> Result<()> {
    // Interrupted after the deployment was confirmed.
    let mut w = World::new()?;
    w.table.deployed();
    w.run(&FULL[1..], accepting)?;
    assert_eq!(w.table.sent.len(), 2);
    assert!(w.registry()?.inheritance(&text(w.previous)).is_none());

    // Interrupted after the switch was broadcast: the record restores the previous
    // Validator and only the transfer is sent.
    let mut w = World::new()?;
    w.table.deployed();
    w.table.switched();
    w.pin()?;
    let outcome = w.run(&FULL[2..], accepting)?;
    assert_eq!(w.table.sent.len(), 1);
    assert!(w.registry()?.inheritance(&text(w.previous)).is_none());
    assert_eq!(
        outcome.fields[1],
        ("Inherited", "0.309912065 GRAM".to_owned())
    );

    // A busy Validator withholds the transfer. Nothing is sent and the record stays.
    let mut w = World::new()?;
    w.table.deployed();
    w.table.switched();
    w.pin()?;
    w.table.getter(
        w.previous,
        "get_capacity",
        vec![num(1), num(32), num(0), num(0xea60), num(1), num(0)],
    );
    let error = w.run(&FULL, accepting).err().expect("pending").to_string();
    assert!(error.contains("Balance inheritance is pending"), "{error}");
    assert!(error.contains(&text(w.previous)), "{error}");
    assert!(w.table.sent.is_empty());
    assert!(w.registry()?.inheritance(&text(w.previous)).is_some());
    Ok(())
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn execute_keeps_the_record_when_a_step_does_not_complete() -> Result<()> {
    // An unobserved switch is uncertain, never resent within the run.
    let mut w = World::new()?;
    let effects = [Effect::Deploy, Effect::Nothing, Effect::Retire];
    let error = w
        .run(&effects, accepting)
        .err()
        .expect("uncertain")
        .to_string();
    assert!(error.contains("Upgrade status is uncertain"), "{error}");
    assert!(error.contains("Switch the Controller"), "{error}");
    assert_eq!(w.table.sent.len(), 2);
    assert!(w.registry()?.inheritance(&text(w.previous)).is_some());

    // A rejected broadcast is just as uncertain.
    let mut w = World::new()?;
    let error = w
        .run(&[Effect::Fail], accepting)
        .err()
        .expect("uncertain")
        .to_string();
    assert!(error.contains("rejected"), "{error}");
    assert_eq!(w.table.sent.len(), 1);
    assert!(w.registry()?.inheritance(&text(w.previous)).is_none());

    // Cancelling at the switch leaves the deployment and the record intact.
    let mut w = World::new()?;
    let effects = [Effect::Deploy, Effect::Retire];
    let error = w
        .run(&effects, |step, _, _| {
            if step.starts_with("Switch") {
                Err(Warning("cancelled".into()).into())
            } else {
                Ok(())
            }
        })
        .err()
        .expect("cancelled")
        .to_string();
    assert!(error.contains("cancelled"), "{error}");
    assert_eq!(w.table.sent.len(), 1);
    assert!(w.registry()?.inheritance(&text(w.previous)).is_some());

    // A retirement pinned elsewhere by hand cannot be inherited.
    let mut w = World::new()?;
    w.table.deployed();
    w.table.switched();
    w.pin()?;
    w.table.retired(w.other);
    let error = w.run(&FULL, accepting).err().expect("foreign").to_string();
    assert!(error.contains("retired to another account"), "{error}");
    assert!(w.table.sent.is_empty());
    Ok(())
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn retirement_waits_for_every_funded_worker() -> Result<()> {
    let mut w = World::new()?;
    w.table.deployed();
    w.table.switched();
    w.pin()?;
    w.table.getter(
        w.previous,
        "get_pool",
        vec![num(0), num(3), num(0x6aca_2400), num(0b111), num(0)],
    );
    w.table
        .getter(w.previous, "get_worker", vec![address(w.worker)?]);
    w.table.getter(
        w.worker,
        "get_capacity",
        vec![num(1), num(32), num(0), num(0xea60), num(1), num(0)],
    );
    let error = w.run(&FULL, accepting).err().expect("pending").to_string();
    assert!(error.contains("Balance inheritance is pending"), "{error}");
    assert!(w.table.sent.is_empty());
    w.table.getter(w.worker, "get_capacity", vec![num(0); 6]);
    w.run(&FULL[2..], accepting)?;
    assert_eq!(w.table.sent.len(), 1);
    assert!(w.registry()?.inheritance(&text(w.previous)).is_none());
    Ok(())
}
