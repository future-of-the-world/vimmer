use super::*;
use vimmer_wallet::cache::{KeyWarning, Value};

fn accounts() -> [Account; 3] {
    [
        ("one", Network::Mainnet),
        ("two", Network::Mainnet),
        ("three", Network::Testnet),
    ]
    .map(|(name, network)| Account {
        name: name.into(),
        network,
        address: format!("address-{name}"),
        public_key: [0; 32],
    })
}

#[test]
fn default_presentation_contains_no_sync_information() {
    let accounts = accounts();
    let mut entry = Entry::default();
    assert_eq!(present(View::Balance, &accounts, &[entry]), "—");
    entry.attempted = 5000;
    entry.balance = Some(Value {
        value: "2.3".parse().unwrap(),
        updated: 2000,
    });
    entry.warning = Some(KeyWarning::Missing);
    entry.issue = Some(ProviderIssue::Connection);
    assert_eq!(
        present(View::Balance, &accounts, &[entry]),
        "2.300000000 GRAM"
    );
    let entries = [entry; 3];
    let table = present(View::Overview, &accounts, &entries);
    assert!(!table.contains("Warning") && !table.contains("Last attempt"));
    let report = diagnostics(View::Balance, &accounts, &entries);
    assert_eq!(report.matches("Cannot reach TON Center").count(), 1);
    assert_eq!(report.matches("Last attempt").count(), 1);
    assert!(report.contains("mainnet, testnet") && report.contains("Showing cached"));
    assert!(report.contains("VIMMER_TONCENTER_MAINNET_API_KEY"));
    assert!(report.contains("VIMMER_TONCENTER_TESTNET_API_KEY"));
}

#[test]
fn partial_failure_identifies_account_and_only_affects_requested_fields() {
    let mut entry = Entry::default();
    entry.attempted = 5000;
    entry.balance = Some(Value {
        value: Default::default(),
        updated: 5000,
    });
    assert!(View::Balance.issue(entry).is_none());
    assert_eq!(View::Quantum.issue(entry), Some(ProviderIssue::Missing));
    let mut entries = [entry; 3];
    entries[1].issue = Some(ProviderIssue::Http(429));
    entries[2].issue = Some(ProviderIssue::Timeout);
    entries[2].attempted = 10000;
    let report = diagnostics(View::Balance, &accounts(), &entries);
    assert!(report.contains("mainnet (two)") && report.contains("429"));
    assert!(report.contains("testnet") && report.contains("timed out"));
    assert_eq!(report.matches("Last attempt").count(), 2);
}
