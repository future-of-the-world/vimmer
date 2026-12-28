use super::super::contracts::{Target, bundle, cell, validator_data};
use super::*;
use crate::transfer::tests::sandbox::funded;
use crate::upgrade::{RESERVE, Upgrade};
use ton::block_tlb::{
    AccountState, AccountStateActive, MaybeAccount, Msg, ShardAccount, StateInit, Tx, TxDescr,
};
use ton::emulators::{
    emul_bc_config::EmulBCConfig,
    tx_emulator::{TXEmulArgs, TXEmulOrdArgs, TXEmulator},
};

// common/global-version.h in the native TON release pinned by build.rs.
// This is an emulator ceiling, not a network requirement.
const SUPPORTED_VERSION: u64 = 19;

#[test]
#[ignore = "requires live public TON configuration; required by bin/check"]
fn matches_live_ton_deployment_rules() -> Result<()> {
    assert!(
        cfg!(wallet_contracts),
        "install TON dependencies with npm ci --prefix ton and rebuild"
    );
    // SAFETY: The native setter accepts a plain log level. This test is run
    // in its own process by bin/check.
    assert!(unsafe { tonlib_sys::emulator_set_verbosity_level(0) });
    for network in ["mainnet", "testnet"] {
        check_network(network).map_err(|e| format!("{network} deployment compatibility: {e}"))?;
    }
    Ok(())
}

fn check_network(network: &str) -> Result<()> {
    let fetched = Command::new("node")
        .args(["../../ton/gallery/wallet-live-config.mjs", network])
        .output()?;
    if !fetched.status.success() {
        return Err(format!(
            "could not fetch live config: {}",
            String::from_utf8_lossy(&fetched.stderr)
        )
        .into());
    }
    let cfg: serde_json::Value = serde_json::from_slice(&fetched.stdout)?;
    let version = cfg["version"]
        .as_u64()
        .ok_or("missing TON global version")?;
    if version > SUPPORTED_VERSION {
        return Err(format!("network uses protocol v{version}; update the emulator (supports through v{SUPPORTED_VERSION})").into());
    }
    eprintln!(
        "{network}: protocol v{version}, capabilities {}",
        cfg["capabilities"]
    );
    let config = cfg["boc"].as_str().ok_or("missing full TON config")?;
    let time = now()?;
    let emulate = |state: &ShardAccount, msg: Vec<u8>, lt| {
        TXEmulator::new(0, false)?
            .emulate_ord(&TXEmulOrdArgs {
                in_msg_boc: msg.into(),
                emul_args: TXEmulArgs {
                    shard_account_boc: state.to_boc()?.into(),
                    bc_config: EmulBCConfig::from_boc_base64(config)?,
                    rand_seed: TonHash::from([1; 32]),
                    utime: time,
                    lt,
                    ignore_chksig: false,
                    c7_prev_blocks_info_boc: None,
                    libs_boc: None,
                },
            })?
            .into_success()
    };
    let accounts = crate::transfer::tests::accounts()?;
    let admin = accounts.get("test")?;
    // The CLI only deploys on testnet. Run its exact W5 messages against both
    // networks' action and storage rules without sending anything to either.
    let addr = admin.address.parse()?;
    let wallet = wallet(admin.public_key, TESTNET)?;
    let code = WalletVersion::get_code(wallet.version)?.clone();
    let data = WalletVersion::get_default_data(wallet.version, &wallet.key_pair, wallet.wallet_id)?;
    let mut sender = funded(addr);
    let MaybeAccount::Account(account) = &mut *sender.account else {
        unreachable!()
    };
    account.storage_stat.last_paid = time;
    account.storage.state = AccountState::Active(AccountStateActive {
        state_init: StateInit::new(code, data),
    });
    let dir = tempfile::tempdir()?;
    let registry = Registry::open(&dir.path().join("collections.json"))?;
    let deployment = Deployment::prepare(
        &registry,
        &accounts.index,
        admin,
        "fixture",
        &admin.address,
        "0.1".parse()?,
    )?;
    let mut pending = deployment.pending.clone();
    pending.data_nonce = false;
    let old = Deployment::from_pending(&registry, pending, admin, None)?;
    let state = |s: &ShardAccount| -> Result<State> {
        Ok(serde_json::from_value(
            match (s.account.get_code(), s.account.get_data()) {
                (Some(code), Some(data)) => json!({ "status": "active", "code": boc(code)?,
                "data": boc(data)?, "balance": s.account.get_balance().unwrap().to_u128().to_string() }),
                _ => json!({ "status": "uninit", "balance": "0" }),
            },
        )?)
    };
    let sign = |deployment: &Deployment, stage, from: &ShardAccount| -> Result<Vec<u8>> {
        let (plan, _) = deployment.build(&state(from)?, stage)?;
        Ok(STANDARD.decode(plan.signed(&accounts)?.encoded)?)
    };
    let legacy = emulate(&sender, sign(&old, Stage::Deploy, &sender)?, 1_000_000)?.tx_parsed()?;
    if version >= 18 {
        assert_eq!(
            legacy.out_msgs_cnt, 0,
            "legacy deployment unexpectedly sent messages"
        );
        assert_eq!(legacy.descr.action().unwrap().skipped_actions, 4);
    }
    let sent = emulate(
        &sender,
        sign(&deployment, Stage::Deploy, &sender)?,
        1_000_000,
    )?;
    let tx = sent.tx_parsed()?;
    assert_eq!(tx.out_msgs_cnt, 4);
    assert_eq!(tx.descr.action().unwrap().skipped_actions, 0);
    let deliver = |state: &ShardAccount, msg: &Msg, lt| -> Result<ShardAccount> {
        let result = emulate(state, msg.to_boc()?, lt)?;
        assert!(matches!(&*result.tx_parsed()?.descr, TxDescr::Ord(d) if !d.aborted));
        Ok(result.shard_account_parsed()?)
    };
    let mut contracts = std::collections::HashMap::new();
    for msg in &tx.msgs.out_msgs {
        assert!(
            contracts
                .insert(
                    TonAddress::from_msg_address(msg.dst())?,
                    deliver(&ShardAccount::NON_EXIST, msg, 2_000_000)?
                )
                .is_none()
        );
    }
    assert!(deployment.check_states(|addr| state(&contracts[&addr]))? == Stage::Authorize);
    let mut sender = sent.shard_account_parsed()?;
    let tx = emulate(
        &sender,
        sign(&deployment, Stage::Authorize, &sender)?,
        3_000_000,
    )?
    .tx_parsed()?;
    assert_eq!(tx.out_msgs_cnt, 1);
    let msg = &tx.msgs.out_msgs[0];
    let addr = deployment.contracts.collection().address;
    assert_eq!(TonAddress::from_msg_address(msg.dst())?, addr);
    contracts.insert(addr, deliver(&contracts[&addr], msg, 4_000_000)?);
    assert!(deployment.check_states(|addr| state(&contracts[&addr]))? == Stage::Complete);

    // The same wallet then upgrades the Validator: deploy the replacement with its
    // operating reserve, switch the Controller, retire the previous Validator.
    let validator = cell(&bundle()?, "validator")?;
    let previous = deployment.contracts.targets[0].address;
    let upgrade = Upgrade::assemble(
        Collection::new("upgrade", &deployment.collection.address)?,
        admin.clone(),
        deployment.contracts.controller().address,
        1,
        Some(previous),
        Target::new(
            "Validator",
            validator.clone(),
            validator_data(addr, 0)?,
            None,
            RESERVE.0,
        )?,
        *validator.hash()?,
    );
    let (replacement, controller) = (
        upgrade.validator(),
        deployment.contracts.controller().address,
    );
    let apply = |state: &ShardAccount, message: &[u8], lt| -> Result<(ShardAccount, Tx)> {
        let result = emulate(state, message.to_vec(), lt)?;
        let tx = result.tx_parsed()?;
        assert!(matches!(&*tx.descr, TxDescr::Ord(d) if !d.aborted));
        Ok((result.shard_account_parsed()?, tx))
    };
    let balance = |s: &ShardAccount| s.account.get_balance().map_or(0, |c| c.to_u128());
    let before = balance(&contracts[&previous]);
    let mut lt = 5_000_000;
    for (step, target) in [replacement, controller, previous].into_iter().enumerate() {
        let signed = STANDARD.decode(upgrade.signed_step(step, &state(&sender)?, &accounts)?)?;
        let (after, tx) = apply(&sender, &signed, lt)?;
        assert_eq!(tx.out_msgs_cnt, 1);
        assert_eq!(tx.descr.action().unwrap().skipped_actions, 0);
        let message = tx.msgs.out_msgs[0].clone();
        assert_eq!(TonAddress::from_msg_address(message.dst())?, target);
        sender = after;
        lt += 1_000_000;
        let (next, delivered) = apply(
            contracts.get(&target).unwrap_or(&ShardAccount::NON_EXIST),
            &message.to_boc()?,
            lt,
        )?;
        contracts.insert(target, next);
        if step == 2 {
            // Retirement forwards everything above the floor to the replacement.
            assert_eq!(delivered.out_msgs_cnt, 1);
            let funds = delivered.msgs.out_msgs[0].clone();
            assert_eq!(TonAddress::from_msg_address(funds.dst())?, replacement);
            let (credited, _) = apply(&contracts[&replacement], &funds.to_boc()?, lt + 1_000_000)?;
            contracts.insert(replacement, credited);
        }
    }
    assert_eq!(balance(&contracts[&previous]), 40_000_000);
    assert!(balance(&contracts[&replacement]) > before + 50_000_000);
    let data = TonCell::from_boc_base64(&boc(contracts[&controller].account.get_data().unwrap())?)?;
    let mut terms = data.parser();
    assert_eq!(
        TonAddress::read(&mut terms)?,
        deployment.contracts.collection().address
    );
    let mut terms = terms.read_next_ref()?.parser();
    for _ in 0..2 {
        TonAddress::read(&mut terms)?;
    }
    assert_eq!(TonAddress::read(&mut terms)?, replacement);
    assert_eq!(terms.read_num::<u64>(64)?, 2);
    Ok(())
}
