#[cfg(feature = "sandbox")]
mod live;

use super::contracts::{Target, bundle, cell, validator_data};
use super::*;
use crate::upgrade::{RESERVE, Upgrade};
use serde_json::json;
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn restrict_network_and_price() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let registry = Registry::open(&dir.path().join("collections.json"))?;
    let accounts = super::super::tests::accounts()?;
    for (admin, to, price) in [
        ("main", "main", "1"),
        ("test", "main", "1"),
        ("test", "test", "0.049999999"),
    ] {
        assert!(
            Deployment::prepare(
                &registry,
                &accounts.index,
                accounts.get(admin)?,
                "genesis",
                to,
                price.parse()?
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
#[cfg_attr(
    not(wallet_contracts),
    ignore = "install TON dependencies with npm ci --prefix ton and rebuild"
)]
fn independent_deployments_resume_and_execute_on_w5() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("collections.json");
    let mut registry = Registry::open(&path)?;
    let accounts = super::super::tests::accounts()?;
    let admin = accounts.get("test")?;
    let treasury = TonAddress::new(0, [42; 32].into()).to_base64(false, false, true);
    let prepare = |r: &Registry, name: &str| {
        Deployment::prepare(r, &accounts.index, admin, name, &treasury, "0.1".parse()?)
    };
    let one = prepare(&registry, "genesis")?;
    assert!(
        one.review_fields()
            .contains(&("Treasury", treasury.clone()))
    );
    let mut named = admin.clone();
    named.name = "fund".into();
    named.address = treasury.clone();
    let review = Deployment::prepare(
        &registry,
        &[named],
        admin,
        "genesis",
        "fund",
        "0.1".parse()?,
    )?;
    assert!(
        review
            .review_fields()
            .contains(&("Treasury", format!("fund ({treasury})")))
    );
    let two = prepare(&registry, "landscapes")?;
    for (a, b) in one.contracts.targets.iter().zip(&two.contracts.targets) {
        assert_ne!(a.address, b.address);
    }
    let mut pending = one.pending.clone();
    pending.deploy = Some("sent".into());
    registry.checkpoint(pending)?;
    drop(registry);
    let mut registry = Registry::open(&path)?;
    assert!(registry.list().is_empty());
    assert!(
        Deployment::prepare(
            &registry,
            &accounts.index,
            admin,
            "genesis",
            &treasury,
            "1".parse()?
        )
        .is_err()
    );
    let mut resumed = prepare(&registry, "genesis")?;
    assert_eq!(resumed.pending.id, one.pending.id);
    let mut reads = 0;
    let stage = resumed.poll_progress(CONFIRMATION_TIMEOUT, |retry| {
        assert_eq!(retry, reads > 0);
        reads += 1;
        Ok(match reads {
            1..=6 => Stage::Deploy,
            7 => Stage::Partial,
            _ => Stage::Authorize,
        })
    })?;
    assert!(stage == Stage::Authorize);
    resumed.pending.authorize = Some("authorization".into());
    assert!(
        resumed
            .poll_progress(Duration::ZERO, |_| Ok(Stage::Authorize))
            .is_err()
    );
    assert!(resumed.poll_progress(Duration::ZERO, |_| Ok(Stage::Complete))? == Stage::Complete);
    assert_eq!(resumed.review_fields(), one.review_fields());
    assert_eq!(resumed.pending.deploy.as_deref(), Some("sent"));
    let wallet = wallet(admin.public_key, TESTNET)?;
    let mut data = WalletV5Data::from_cell(&WalletVersion::get_default_data(
        wallet.version,
        &wallet.key_pair,
        wallet.wallet_id,
    )?)?;
    let mut messages = vec![];
    let bundle = bundle()?;
    let validator = cell(&bundle, "validator")?;
    for (i, deployment) in [&one, &two].into_iter().enumerate() {
        let mut signed = vec![];
        for stage in [Stage::Deploy, Stage::Authorize] {
            let state = serde_json::from_value(json!({"balance":"3000000000","status":"active",
                "code":boc(WalletVersion::get_code(wallet.version)?)?,"data":boc(&data.to_cell()?)?}))?;
            let (plan, _) = deployment.build(&state, stage)?;
            signed.push(plan.signed(&accounts)?.encoded);
            data.seqno += 1;
        }
        // The same wallet then replaces the Validator of the first collection. The
        // replacement address depends only on the release and the admin, so a
        // second collection of the same wallet would reuse it and skip the deploy.
        let mut upgrade = None;
        if i == 0 {
            let previous = deployment.contracts.targets[0].address;
            let replacement = Upgrade::assemble(
                Collection::new("upgrade", &deployment.collection.address)?,
                admin.clone(),
                deployment.contracts.controller().address,
                1,
                Some(previous),
                Target::new(
                    "Validator",
                    validator.clone(),
                    validator_data(admin.address.parse()?, 0)?,
                    None,
                    RESERVE.0,
                )?,
                *validator.hash()?,
            );
            let mut steps = vec![];
            for step in 0..3 {
                let state = serde_json::from_value(
                    json!({"balance":"3000000000","status":"active",
                    "code":boc(WalletVersion::get_code(wallet.version)?)?,"data":boc(&data.to_cell()?)?}),
                )?;
                steps.push(replacement.signed_step(step, &state, &accounts)?);
                data.seqno += 1;
            }
            upgrade = Some(
                json!({"replacement":replacement.validator().to_hex(),"previous":previous.to_hex(),
                "controller":deployment.contracts.controller().address.to_hex(),"signed":steps}),
            );
        }
        messages.push(json!({"signed":signed,"address":deployment.collection.address,"authorized":deployment.contracts.authorized.to_hex(),
            "targets":deployment.contracts.targets.iter().map(|t|t.address.to_hex()).collect::<Vec<_>>(),
            "upgrade":upgrade}));
    }
    let mut child = Command::new("node")
        .arg("../../ton/sim/wallet-deployment-sandbox.mjs")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(
        json!({"messages":messages,"admin":admin.address,
        "publicKey":admin.public_key,"treasury":treasury})
        .to_string()
        .as_bytes(),
    )?;
    let output = child.wait_with_output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let snapshots: [serde_json::Value; 4] = serde_json::from_value(report["snapshots"].clone())?;
    let upgrades: [serde_json::Value; 1] = serde_json::from_value(report["upgrades"].clone())?;
    for upgrade in &upgrades {
        let nano = |key: &str| upgrade[key].as_str().unwrap().parse::<u128>().unwrap();
        assert!(nano("afterDeploy") <= 100_000_000 && nano("afterDeploy") > 90_000_000);
        // The previous primary kept its floor and passed on everything else.
        assert!(nano("inherited") > nano("afterDeploy") + 50_000_000);
        assert!(nano("inherited") <= nano("before") - 40_000_000 + 100_000_000 + 50_000_000);
        assert_eq!(upgrade["revision"], "2");
    }
    for (deployment, steps) in [&one, &two].into_iter().zip(snapshots.as_chunks::<2>().0) {
        let check = |snapshot: &serde_json::Value| {
            deployment.check_states(|address| {
                Ok(serde_json::from_value(snapshot[address.to_hex()].clone())?)
            })
        };
        assert!(check(&steps[0])? == Stage::Authorize);
        assert!(check(&steps[1])? == Stage::Complete);
        let mut partial = steps[0].clone();
        partial[deployment.contracts.controller().address.to_hex()] =
            json!({"balance":"0","status":"uninit"});
        assert!(check(&partial)? == Stage::Partial);
        let mut invalid = steps[1].clone();
        invalid[deployment.contracts.controller().address.to_hex()]["data"] =
            steps[1][deployment.contracts.collection().address.to_hex()]["data"].clone();
        assert!(check(&invalid).is_err());
    }
    registry.finish(one.collection)?;
    assert!(registry.pending("genesis").is_none());
    assert_eq!(registry.get("genesis")?.address, resumed.collection.address);
    Ok(())
}

#[test]
fn only_a_finalized_matching_transaction_with_all_four_sends_skipped_is_failure_evidence()
-> Result<()> {
    let admin = TonAddress::ZERO;
    let hash = TonHash::from([1; 32]);
    let matches = |v: serde_json::Value| -> Result<bool> {
        Ok(all_sends_skipped(
            &serde_json::from_value(v)?,
            &admin,
            &hash,
            4,
        ))
    };
    let response = json!({ "transactions": [{
        "account": admin.to_hex(), "hash": TonHash::ZERO.to_base64(),
        "emulated": false, "finality": "finalized",
        "description": {"aborted": false, "action": {"tot_actions": 4, "skipped_actions": 4, "msgs_created": 0}},
        "in_msg": {"hash": TonHash::ZERO.to_base64(), "message_content": {"hash": hash.to_base64()}},
        "out_msgs": []
    }] });
    assert!(matches(response.clone())?);
    for (pointer, value) in [
        ("/emulated", json!(true)),
        ("/finality", json!("pending")),
        (
            "/account",
            json!(TonAddress::new(0, [2; 32].into()).to_hex()),
        ),
        (
            "/in_msg/message_content/hash",
            json!(TonHash::ZERO.to_base64()),
        ),
        ("/description/action", json!(null)),
        ("/description/action/skipped_actions", json!(3)),
        ("/description/action/msgs_created", json!(1)),
        ("/out_msgs", json!([{}])),
    ] {
        let mut changed = response.clone();
        *changed["transactions"][0].pointer_mut(pointer).unwrap() = value;
        assert!(!matches(changed)?, "unexpected match for {pointer}");
    }
    assert!(!matches(json!({"transactions":[]}))?);
    Ok(())
}

#[test]
#[cfg_attr(not(wallet_contracts), ignore = "requires TON build dependencies")]
fn legacy_checkpoint_stays_until_replacement_is_signed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("collections.json");
    let mut registry = Registry::open(&path)?;
    let accounts = super::super::tests::accounts()?;
    let admin = accounts.get("test")?;
    let prepare = |r: &Registry| {
        Deployment::prepare(r, &accounts.index, admin, "fixture", "test", "0.1".parse()?)
    };
    let pending = prepare(&registry)?.pending;
    // Old checkpoints do not include a layout marker.
    let mut old = serde_json::to_value(pending)?;
    old.as_object_mut().unwrap().remove("data_nonce");
    old["deploy"] = json!(TonHash::ZERO.to_base64());
    registry.checkpoint(serde_json::from_value(old)?)?;
    let legacy = prepare(&registry)?;
    assert!(!legacy.pending.data_nonce);
    assert!(
        legacy
            .contracts
            .targets
            .iter()
            .all(|t| !t.init.library.is_empty())
    );
    let previous = legacy.collection.clone();
    let unchanged = legacy.reviewable_with(&registry, |_, _| Ok(false))?;
    assert_eq!(unchanged.collection.address, previous.address);
    let replacement = unchanged.reviewable_with(&registry, |deployment, hash| {
        assert_eq!(hash, TonHash::ZERO.to_base64());
        assert_eq!(deployment.collection.address, previous.address);
        Ok(true)
    })?;
    assert_eq!(replacement.collection.name, previous.name);
    assert_ne!(replacement.collection.address, previous.address);
    assert!(replacement.pending.data_nonce && replacement.pending.deploy.is_none());
    assert!(!registry.pending("fixture").unwrap().data_nonce);
    assert!(registry.pending("fixture").unwrap().deploy.is_some());
    Ok(())
}
