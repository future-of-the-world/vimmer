use super::*;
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
    not(wallet_core),
    ignore = "install TON dependencies with npm ci --prefix ton and rebuild"
)]
fn independent_cores_resume_and_execute_on_w5() -> Result<()> {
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
    for (a, b) in one.core.targets.iter().zip(&two.core.targets) {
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
    for core in [&one, &two] {
        let mut signed = vec![];
        for stage in [Stage::Deploy, Stage::Authorize] {
            let state = serde_json::from_value(json!({"balance":"3000000000","status":"active",
                "code":boc(WalletVersion::get_code(wallet.version)?)?,"data":boc(&data.to_cell()?)?}))?;
            let (plan, _) = core.build(&state, stage)?;
            signed.push(plan.signed(&accounts)?.encoded);
            data.seqno += 1;
        }
        messages.push(json!({"signed":signed,"address":core.collection.address,"authorized":core.core.authorized.to_hex(),
            "targets":core.core.targets.iter().map(|t|t.address.to_hex()).collect::<Vec<_>>()}));
    }
    let mut child = Command::new("node")
        .arg("../../ton/wallet-core-sandbox.mjs")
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
    assert!(output.status.success());
    let snapshots: [serde_json::Value; 4] = serde_json::from_slice(&output.stdout)?;
    for (core, steps) in [&one, &two].into_iter().zip(snapshots.as_chunks::<2>().0) {
        let check = |snapshot: &serde_json::Value| {
            core.check_states(|address| {
                Ok(serde_json::from_value(snapshot[address.to_hex()].clone())?)
            })
        };
        assert!(check(&steps[0])? == Stage::Authorize);
        assert!(check(&steps[1])? == Stage::Complete);
        let mut partial = steps[0].clone();
        partial[core.core.controller().address.to_hex()] = json!({"balance":"0","status":"uninit"});
        assert!(check(&partial)? == Stage::Partial);
        let mut invalid = steps[1].clone();
        invalid[core.core.controller().address.to_hex()]["data"] =
            steps[1][core.core.collection().address.to_hex()]["data"].clone();
        assert!(check(&invalid).is_err());
    }
    registry.finish(one.collection)?;
    assert!(registry.pending("genesis").is_none());
    assert_eq!(registry.get("genesis")?.address, resumed.collection.address);
    Ok(())
}
