use super::*;
use crate::Recovery;

const TEST: &str = "0QDMSAmRLcSMWXLxRBud0nfiP0ORYlKOfNZe2sZC0HSnTL0u";
const MAIN: &str = "UQC020bHeiUqqyw8BB4EttblmRidKkT_hnINJ-8rZCP0L1Dw";

fn accounts() -> Result<Accounts> {
    let mut accounts = Accounts::default();
    let words = "abandon ".repeat(11) + "about";
    accounts.import(
        "test",
        Network::Testnet,
        Recovery::candidates(&words, "")?.remove(0),
    )?;
    accounts.counterpart("main", Network::Mainnet, "test")?;
    Ok(accounts)
}

fn plan(accounts: &Accounts, deployed: bool) -> Result<Transfer> {
    let source = accounts.get("test")?;
    let state = if deployed {
        let w = wallet(source.public_key, source.network)?;
        let mut data = WalletDataV5::from_cell(&VersionHelper::get_data(
            w.version,
            &w.key_pair,
            w.wallet_id,
        )?)?;
        data.seqno = 7;
        json!({"state":"active","balance":"9000000000","code":boc(VersionHelper::get_code(w.version)?)?, "data":boc(&data.to_cell()?)?})
    } else {
        json!({"state":"uninitialized","balance":"9000000000"})
    };
    Transfer::build(
        source,
        Recipient::resolve(&accounts.index, source.network, TEST)?,
        "1.234567891".parse()?,
        &State::parse(state)?,
        1930000000,
    )
}

// Independently produced by @ton/ton WalletContractV5R1 with sendMode 3, the
// public BIP-39 vector above, and the same timeout/amount. No live RPC.
#[test]
fn transfer_matches_ton_sdk() -> Result<()> {
    let accounts = accounts()?;
    for (deployed, body, external) in [
        (
            false,
            "33213acce109f20453e2ac39d45314480cded012520c495c48ebb080efdf5e63",
            "bfb0a415baf51f34028fde13307971027be9b8fe39573a870400554f022a3bc2",
        ),
        (
            true,
            "c9615973c5ae0f074b3349ef376b68c151a17687420e7f98a9e36dfd7eca2b4b",
            "2f38b536d6da061a797184fc38ae6608b33e2ede75f3cafdf34afbfed7a50105",
        ),
    ] {
        let transfer = plan(&accounts, deployed)?;
        let estimate = transfer.estimate_request()?;
        assert_eq!(estimate["init_code"].is_null(), deployed);
        assert_eq!(estimate["init_data"].is_null(), deployed);
        let (encoded, hash) = transfer.signed(&accounts)?;
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(&STANDARD.decode(hash)?), body);
        let root = BagOfCells::parse_base64(&encoded)?.single_root()?;
        assert_eq!(hex(root.as_ref().cell_hash().as_slice()), external);
    }
    Ok(())
}

#[test]
fn text_signature_matches_safe_sign_and_is_not_replayable_across_networks() -> Result<()> {
    let accounts = accounts()?;
    let sig = accounts.sign_text("test", "Hello")?;
    assert_eq!(
        sig,
        "Kjs+ar8c6SE2rb9wqcp2ZdXrAIoM86bfm/k1v5johaRu2RejzAh7Sc8vxLNMtYtJ3DQjRZ87clmgJple3xz7Dg=="
    );
    assert!(accounts.get("test")?.verify_text("hello", &sig).is_err());
    assert!(accounts.get("main")?.verify_text("Hello", &sig).is_err());
    let long = "🪙".repeat(150);
    let sig = accounts.sign_text("test", &long)?;
    accounts.get("test")?.verify_text(&long, &sig)
}

#[test]
fn rejects_network_mismatch_tampering_and_invalid_fees() -> Result<()> {
    let mut accounts = accounts()?;
    for to in [MAIN, "main", "bad address"] {
        assert!(Recipient::resolve(&accounts.index, Network::Testnet, to).is_err());
    }
    assert!(Recipient::resolve(&accounts.index, Network::Mainnet, TEST).is_err());
    let mut p = plan(&accounts, true)?;
    p.recipient = Recipient::resolve(&accounts.index, Network::Testnet, "test")?;
    p.recipient.named.as_mut().unwrap().public_key[0] ^= 1;
    assert!(p.signed(&accounts).is_err());
    let p = plan(&accounts, false)?;
    accounts.rename("test", "renamed")?;
    assert!(p.signed(&accounts).is_err());
    assert!(source_fee(&json!({})).is_err());
    assert_eq!(
        source_fee(
            &json!({"source_fees":{"in_fwd_fee":10,"storage_fee":1,"gas_fee":100,"fwd_fee":20}})
        )?,
        Gram(131)
    );
    Ok(())
}

#[test]
fn requires_fresh_state_and_sufficient_funds() -> Result<()> {
    let accounts = accounts()?;
    let mut transfer = plan(&accounts, false)?;
    transfer.fee = Gram(1_000_000);
    let mut state = State::parse(json!({"state":"uninitialized","balance":"1235567891"}))?;
    let now = transfer.expires - 60;
    transfer.revalidate(&state, now)?;
    assert!(transfer.revalidate(&state, transfer.expires).is_err());
    state.balance = Gram(1_235_567_890);
    assert!(transfer.revalidate(&state, now).is_err());

    let active = plan(&accounts, true)?;
    let w = &active.wallet;
    let code = boc(VersionHelper::get_code(w.version)?)?;
    let mut data = WalletDataV5::from_cell(&VersionHelper::get_data(
        w.version,
        &w.key_pair,
        w.wallet_id,
    )?)?;
    for (seqno, allowed) in [(8, true), (7, false), (7, true)] {
        data.seqno = seqno;
        data.signature_allowed = allowed;
        let state = State::parse(
            json!({"state":"active","balance":"9000000000","code":code,"data":boc(&data.to_cell()?)?}),
        )?;
        assert_eq!(
            active.revalidate(&state, now).is_ok(),
            seqno == 7 && allowed
        );
        assert!(transfer.revalidate(&state, now).is_err());
    }
    Ok(())
}

#[test]
fn confirmation_requires_matching_message_and_payment() -> Result<()> {
    let accounts = accounts()?;
    let receipt = Receipt {
        source: accounts.get("test")?.clone(),
        destination: TEST.parse()?,
        amount: Gram(100),
        body_hash: STANDARD.encode([2; 32]),
    };
    let hash = STANDARD.encode([1; 32]);
    let mut transactions =
        json!([{"in_msg":{"body_hash":"other"}, "transaction_id":{"hash":hash}, "out_msgs":[]}]);
    assert!(receipt.find(&transactions)?.is_none());
    transactions[0]["in_msg"]["body_hash"] = json!("02".repeat(32));
    assert!(receipt.find(&transactions).is_err());
    transactions[0]["out_msgs"] = json!([{"destination":TEST,"value":"100"}]);
    assert_eq!(receipt.find(&transactions)?, Some(hash));
    Ok(())
}
