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
    let attempts = report
        .split_once("Last attempt")
        .unwrap()
        .1
        .split("\n\n")
        .next()
        .unwrap();
    assert!(attempts.contains("two (mainnet)") && attempts.contains("Testnet"));
    assert!(!attempts.contains("one (mainnet)"));
}

#[test]
fn relative_time_uses_whole_units_and_handles_clock_skew() {
    let now = 300_000_000;
    assert_eq!(relative(None, now), "Never");
    assert_eq!(relative(Some(now + 1000), now), "Just now");
    for (seconds, expected) in [
        (4, "Just now"),
        (5, "5 seconds ago"),
        (59, "59 seconds ago"),
        (60, "1 minute ago"),
        (2700, "45 minutes ago"),
        (3600, "1 hour ago"),
        (7200, "2 hours ago"),
        (86400, "1 day ago"),
        (259200, "3 days ago"),
    ] {
        assert_eq!(relative(Some(now - seconds * 1000), now), expected);
    }
}

#[test]
fn timing_only_shows_attempts_after_failure() {
    let accounts = accounts();
    let mut entries = [Entry::default(); 3];
    let now = 10_000_000;
    assert!(timing(View::Balance, &accounts, &entries, now).ends_with("Never"));
    for e in &mut entries {
        e.attempted = now - 300_000;
        e.balance = Some(Value {
            value: Default::default(),
            updated: e.attempted,
        });
    }
    let success = timing(View::Balance, &accounts, &entries, now);
    assert_eq!(success.lines().count(), 1);
    assert!(success.ends_with("5 minutes ago"));
    entries[2].attempted = now - 12_000;
    entries[2].balance.as_mut().unwrap().updated = entries[2].attempted;
    let split = timing(View::Balance, &accounts, &entries, now);
    assert_eq!(split.lines().count(), 3);
    assert!(split.starts_with("Last updated\n  Mainnet"));
    assert!(split.contains("5 minutes ago\n  Testnet") && split.ends_with("12 seconds ago"));
    entries[2].attempted = now;
    entries[2].issue = Some(ProviderIssue::Timeout);
    let failure = timing(View::Balance, &accounts[2..], &entries[2..], now);
    assert!(failure.contains("12 seconds ago\nLast attempt") && failure.ends_with("Just now"));
}
