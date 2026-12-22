use super::*;
use std::sync::{
    Barrier,
    atomic::{AtomicUsize, Ordering},
};

fn account(name: &str, network: Network) -> Account {
    let public_key = [7; 32];
    Account {
        name: name.into(),
        network,
        public_key,
        address: crate::address(public_key, network).unwrap(),
    }
}

fn good() -> WalletSummary {
    WalletSummary {
        balance: Some("1.000000001".parse().unwrap()),
        state: Some(Status::Active),
        pq_keys_published: Some(true),
        issue: None,
    }
}

#[test]
fn cache_is_network_and_address_scoped_and_never_replaces_good_data_with_errors() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("wallet.vault");
    let mut accounts = [
        account("first", Network::Testnet),
        account("second", Network::Mainnet),
    ];
    let together = Barrier::new(2);
    let cache = Cache::update(&path, &accounts, 0, |network, group| {
        assert!(group.len() == 1 && group[0].network == network);
        together.wait();
        (vec![good()], None)
    })?;
    let original = cache.entry(&accounts[0]);
    assert!(original.attempted > 0);
    accounts[0].name = "renamed".into();
    let cache = Cache::update(&path, &accounts[..1], cache.revision, |_, _| {
        (
            vec![WalletSummary {
                issue: Some(ProviderIssue::Timeout),
                ..Default::default()
            }],
            Some(KeyWarning::Rejected),
        )
    })?;
    let failed = cache.entry(&accounts[0]);
    assert_eq!(failed.issue, Some(ProviderIssue::Timeout));
    assert!(failed.warning == Some(KeyWarning::Rejected));
    assert!(failed.attempted > original.attempted);
    assert_eq!(failed.balance.unwrap().updated, original.attempted);
    assert_eq!(failed.summary().balance, good().balance);
    assert!(matches!(failed.summary().state, Some(Status::Active)));
    assert_eq!(failed.summary().pq_keys_published, Some(true));
    assert!(cache.entry(&accounts[1]).issue.is_none());
    let mut wrong = accounts[0].clone();
    wrong.network = Network::Mainnet;
    assert!(cache.entry(&wrong).balance.is_none());
    let cache = Cache::update(&path, &accounts[..1], cache.revision, |_, _| {
        (vec![good()], None)
    })?;
    let restored = cache.entry(&accounts[0]);
    assert!(restored.issue.is_none() && restored.warning.is_none());
    assert_eq!(restored.attempted, restored.balance.unwrap().updated);
    let public = std::fs::read_to_string(dir.path().join("wallet.cache"))?;
    assert!(!public.contains("renamed") && !public.contains("public_key"));
    assert_eq!(Cache::read(&path)?.revision, cache.revision);
    assert_eq!(Cache::read(&dir.path().join("other.vault"))?.revision, 0);
    Ok(())
}

#[test]
fn overlapping_refreshes_only_fetch_each_address_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("fixture");
    let accounts = [account("one", Network::Testnet)];
    let calls = AtomicUsize::new(0);
    let start = Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let observed = Cache::read(&path).unwrap().revision;
                start.wait();
                let cache = Cache::update(&path, &accounts, observed, |_, _| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    (vec![good()], None)
                })
                .unwrap();
                assert_eq!(cache.entry(&accounts[0]).summary().balance, good().balance);
            });
        }
    });
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    // No TTL: a later foreground or background refresh does new work.
    let cache = Cache::update(&path, &accounts, 1, |_, _| {
        (
            vec![WalletSummary {
                balance: Some(Gram::default()),
                ..Default::default()
            }],
            None,
        )
    })?;
    let entry = cache.entry(&accounts[0]);
    assert_eq!(entry.balance.unwrap().value, Gram::default());
    assert!(entry.quantum.unwrap().updated < entry.attempted);
    Ok(())
}
