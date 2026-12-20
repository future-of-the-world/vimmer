use super::*;

// TEP-911 §5. Public test vectors, including the native hash's leading zero.
#[test]
fn official_vectors() -> Result<()> {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    for (words, wallet, root, ml, slh, hash) in [
        (
            "century property cereal retire proud umbrella combine pretty shop obscure tired once proof brave little siren ritual mass float ahead border shadow piano snap",
            "0:007f71dc28e7578e06bd16bbe15361dddfa56a40222dc4910261e05aa6c14bce",
            "97933da2a42e6005e176f0b5ecc3814b4a8c474c76ba305a2ea4d661c3d0c9a5ac38dc3b7b2d875387017ff73a577f67ca9ebd53c5580049c6f36b822825908b",
            "00342a64d9a6ca60c905b85054d21fbb9aefc1739d5d30e30de438480b4aea914631789af8f8ce3406aed9b9f50a0cc13d09806e267e00517058b95a99d264bc",
            "8e060ed8829e43ff0d7c3abd893fce1c5bac36f36ea473a4ef4932955203339f891d8d6e23791bc660cbb7b11f7cfde0f345654c451d7d6e4e1cc6063150b4f2",
            "14580f60e8ac59aa781df507237f422cdef57c9c3d083eaa0b1bfa31d65fbf6e",
        ),
        (
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
            "0:47caefa86550c7458435fab2a51aaa47cb9c80a9a9cf062ac440d30d3a67c72e",
            "5eb00bbddcf069084889a8ab9155568165f5c453ccb85e70811aaed6f6da5fc19a5ac40b389cd370d086206dec8aa6c43daea6690f20ad3d8d48b2d2ce9e38e4",
            "7e75f3e9909dff13ab44cc251ca52dc69e6eac500bd38dc4295244af6046ce6f42fba9d9972d47dbbc716c6af730b2f3c2cf6f994470e07d3f9355f14abbe98d",
            "ebde6732769a82e5269a38ea0facad4a6813aac5f498a58cabba440a792c50e6c559b1441e4c897073b3203a87570a23d45253e655a27a718c5083a10d6ca300",
            "2d56c46b6cb090f8521274bab64442a026749696ae40cc7088b1153f42a8c8be",
        ),
    ] {
        let mut accounts = Accounts::default();
        let recovery = Recovery::candidates(words, "")?.remove(0);
        assert_eq!(hex(&*recovery.root()?), root);
        accounts.import("main", Network::Mainnet, recovery)?;
        let backup = accounts.quantum_backup("main")?;
        assert_eq!(
            backup.account.address.parse::<TonAddress>()?.to_hex(),
            wallet
        );
        assert_eq!(hex(&backup.ml), ml);
        assert_eq!(hex(&backup.slh), slh);
        let body = backup.body()?;
        assert_eq!(body.data_len_bits(), 859);
        assert_eq!(body.refs().len(), 1);
        assert_eq!(body.refs()[0].data_len_bits(), 520);
        assert!(body.refs()[0].refs().is_empty());
        assert_eq!(body.hash()?.to_hex(), hash);
    }
    Ok(())
}

#[test]
fn verification_requires_a_finalized_matching_self_message() -> Result<()> {
    use serde_json::{from_value, json};
    let mut accounts = Accounts::default();
    let words = "abandon ".repeat(23) + "art";
    let recovery = Recovery::candidates(&words, "a separate passphrase")?.remove(0);
    accounts.import("main", Network::Mainnet, recovery)?;
    accounts.counterpart("test", Network::Testnet, "main")?;
    let main = accounts.quantum_backup("main")?;
    let test = accounts.quantum_backup("test")?;
    assert_eq!(main.ml, test.ml);
    assert_eq!(main.slh, test.slh);
    let expected = *main.body()?.hash()?;
    let other = *test.body()?.hash()?;
    assert_ne!(expected, other);

    let wallet = main.account.address.parse()?;
    let mut tx: Transaction = from_value(json!({
        "account":main.account.address,"hash":expected.to_hex(),"emulated":false,
        "finality":"finalized","description":{"aborted":false},
        "out_msgs":[{"source":main.account.address,"destination":main.account.address,
          "bounced":false,"value":"1","message_content":{"hash":expected.to_hex()}}]
    }))?;
    assert!(published(&tx, wallet, expected));
    assert!(!published(&tx, wallet, other));
    tx.out_msgs[0].bounced = Some(true);
    assert!(!published(&tx, wallet, expected));
    tx.out_msgs[0].bounced = Some(false);
    tx.out_msgs[0].destination = Some(TonAddress::ZERO);
    assert!(!published(&tx, wallet, expected));
    tx.out_msgs[0].destination = Some(wallet);
    tx.out_msgs[0].source = None;
    assert!(!published(&tx, wallet, expected));
    tx.out_msgs[0].source = Some(wallet);
    tx.finality = "pending".into();
    assert!(!published(&tx, wallet, expected));
    tx.finality = "finalized".into();
    tx.description.aborted = true;
    assert!(!published(&tx, wallet, expected));
    tx.description.aborted = false;
    tx.out_msgs.clear();
    assert!(!published(&tx, wallet, expected));
    Ok(())
}
