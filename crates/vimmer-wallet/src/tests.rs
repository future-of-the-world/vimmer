use super::*;
use std::fs;
use tempfile::tempdir;

// Public BIP-39 and tonlib fixtures, not funded accounts. Cross-checked with
// @ton/crypto and WalletContractV5R1 from the repository's ton/ toolchain.
const WORDS: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const NATIVE: &str = "section garden tomato dinner season dice renew length useful spin trade intact use universe what post spike keen mandate behind concert egg doll rug";

#[test]
fn reference_addresses() -> Result<()> {
    for (words, main, test) in [
        (
            WORDS.to_owned(),
            "UQBHyu-oZVDHRYQ1-rKlGqpHy5yAqanPBirEQNMNOmfHLtaT",
            "0QCf9EYCGEnzNflKo0BRm4IM0g2i094C_uqgJBSBmHZMUG87",
        ),
        (
            "abandon ".repeat(23) + "art",
            "UQC020bHeiUqqyw8BB4EttblmRidKkT_hnINJ-8rZCP0L1Dw",
            "0QDMSAmRLcSMWXLxRBud0nfiP0ORYlKOfNZe2sZC0HSnTL0u",
        ),
        (
            NATIVE.to_owned(),
            "UQDv2YSmlrlLH3hLNOVxC8FcQf4F9eGNs4vb2zKma4txo6i3",
            "0QA_6fh0aRAkD7n1MNfAUx8TvyCUw2iTQfzVM-0isMze2anN",
        ),
    ] {
        let candidates = Recovery::candidates(&words, "")?;
        assert_eq!(candidates.len(), 1);
        let key = candidates[0].public_key()?;
        assert_eq!(address(key, Network::Mainnet)?, main);
        assert_eq!(address(key, Network::Testnet)?, test);
    }
    assert!(Recovery::candidates(&"abandon ".repeat(12), "").is_err());
    Ok(())
}

#[test]
fn generated_phrase_and_counterparts() -> Result<()> {
    let mut accounts = Accounts::default();
    let phrase = Recovery::generate()?;
    assert_eq!(phrase.words.split_whitespace().count(), 12);
    let key = phrase.public_key()?;
    assert_eq!(
        Recovery::candidates(&phrase.words, "")?[0].public_key()?,
        key
    );
    accounts.import("main", Network::Mainnet, phrase)?;
    assert!(
        accounts
            .counterpart("main", Network::Testnet, "main")
            .is_err()
    );
    assert!(
        accounts
            .counterpart("second", Network::Mainnet, "main")
            .is_err()
    );
    accounts.counterpart("test", Network::Testnet, "main")?;
    assert!(accounts.rename("main", "test").is_err());
    assert!(accounts.rename("main", "bad\nname").is_err());
    accounts.remove("main")?;
    accounts.rename("test", "other")?;
    assert_eq!(accounts.recovery("other")?.public_key()?, key);
    accounts.counterpart("new", Network::Mainnet, "other")?;
    accounts.remove("other")?;
    accounts.remove("new")?;
    assert!(accounts.keys.is_empty());
    Ok(())
}

#[test]
fn stale_session_does_not_overwrite_replacement() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("wallet.vault");
    Vault::init(&path, "old")?;
    let session = Vault::unlock(&path, "old")?;
    fs::rename(&path, dir.path().join("previous"))?;
    Vault::init(&path, "new")?;
    let replaced = fs::read(&path)?;
    assert!(session.save("old").is_err());
    assert_eq!(fs::read(path)?, replaced);
    Ok(())
}

#[test]
fn encrypted_roundtrip_rekey_and_corruption() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("nested/wallet.vault");
    assert!(Vault::list(&path).is_err());
    Vault::init(&path, "before")?;
    assert!(Vault::init(&path, "other").is_err());
    let mut vault = Vault::unlock(&path, "before")?;
    assert!(Vault::unlock(&path, "before").is_err());
    vault.accounts.import(
        "personal",
        Network::Mainnet,
        Recovery::candidates(WORDS, "secret phrase")?.remove(0),
    )?;
    vault.save("after")?;
    assert_eq!(Vault::list(&path)?[0].name, "personal");
    let original = fs::read(&path)?;
    for secret in [WORDS, "secret phrase"] {
        assert!(
            !original
                .windows(secret.len())
                .any(|w| w == secret.as_bytes())
        );
    }
    assert!(Vault::unlock(&path, "before").is_err());
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(
        Vault::unlock(&path, "after")?
            .accounts
            .recovery("personal")?
            .words,
        WORDS
    );
    let name = original.windows(8).position(|w| w == b"personal").unwrap();
    for offset in [7, name, original.len() - 1] {
        let mut bad = original.clone();
        bad[offset] ^= 1;
        fs::write(&path, bad)?;
        assert!(Vault::unlock(&path, "after").is_err());
    }
    Ok(())
}
