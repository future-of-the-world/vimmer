use super::*;
use crate::Recovery;
use serde_json::{from_value, json};

#[cfg(feature = "sandbox")]
pub(super) mod sandbox;

const TEST: &str = "0QDMSAmRLcSMWXLxRBud0nfiP0ORYlKOfNZe2sZC0HSnTL0u";
const MAIN: &str = "UQC020bHeiUqqyw8BB4EttblmRidKkT_hnINJ-8rZCP0L1Dw";

pub(super) fn accounts() -> Result<Accounts> {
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
        let mut data = WalletV5Data::from_cell(&WalletVersion::get_default_data(
            w.version,
            &w.key_pair,
            w.wallet_id,
        )?)?;
        data.seqno = 7;
        json!({"status":"active","balance":"9000000000","code":boc(WalletVersion::get_code(w.version)?)?, "data":boc(&data.to_cell()?)?})
    } else {
        json!({"status":"uninit","balance":"9000000000"})
    };
    Transfer::build(
        source,
        Recipient::resolve(&accounts.index, source.network, TEST)?,
        "1.234567891".parse()?,
        &from_value(state)?,
        1930000000,
    )
}

// Independently produced by @ton/ton WalletContractV5R1 with sendMode 3, the
// public BIP-39 vector above, and the same timeout/amount. No live RPC.
#[test]
fn transfer_matches_ton_sdk() -> Result<()> {
    let accounts = accounts()?;
    for (deployed, body, external, normalized) in [
        (
            false,
            "33213acce109f20453e2ac39d45314480cded012520c495c48ebb080efdf5e63",
            "bfb0a415baf51f34028fde13307971027be9b8fe39573a870400554f022a3bc2",
            "5503369c34c08689c66df278050e1c792562ee6188bd5840aee7dcd3f8f91f5a",
        ),
        (
            true,
            "c9615973c5ae0f074b3349ef376b68c151a17687420e7f98a9e36dfd7eca2b4b",
            "2f38b536d6da061a797184fc38ae6608b33e2ede75f3cafdf34afbfed7a50105",
            "a6ebee6d83cf237d2b73dd4043c2f37488d25be85836076c688532a087759c62",
        ),
    ] {
        let transfer = plan(&accounts, deployed)?;
        let estimate = transfer.estimate_request()?;
        assert_eq!(estimate.init_code.is_none(), deployed);
        assert_eq!(estimate.init_data.is_none(), deployed);
        assert!(estimate.ignore_chksig);
        let signed = transfer.signed(&accounts)?;
        assert_eq!(signed.body_hash.to_hex(), body);
        let root = TonCell::from_boc_base64(&signed.encoded)?;
        assert_eq!(root.hash()?.to_hex(), external);
        let mut result: BroadcastResult = from_value(json!({
            "message_hash":external,
            "message_hash_norm":normalized,
        }))?;
        assert!(signed.matches(&result));
        result.message_hash_norm = TonHash::ZERO;
        assert!(!signed.matches(&result));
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
fn rejects_network_mismatch_and_tampering() -> Result<()> {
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

    Ok(())
}

#[test]
fn requires_fresh_state_and_sufficient_funds() -> Result<()> {
    let accounts = accounts()?;
    let mut transfer = plan(&accounts, false)?;
    transfer.fee = Gram(1_000_000);
    let mut state: State = from_value(json!({"status":"uninit","balance":"1235567891"}))?;
    let now = transfer.expires - 60;
    transfer.revalidate(&state, now)?;
    assert!(transfer.revalidate(&state, transfer.expires).is_err());
    state.balance = Gram(1_235_567_890);
    assert!(transfer.revalidate(&state, now).is_err());

    let active = plan(&accounts, true)?;
    let w = &active.wallet;
    let code = boc(WalletVersion::get_code(w.version)?)?;
    let mut data = WalletV5Data::from_cell(&WalletVersion::get_default_data(
        w.version,
        &w.key_pair,
        w.wallet_id,
    )?)?;
    for (seqno, allowed) in [(8, true), (7, false), (7, true)] {
        data.seqno = seqno;
        data.sign_allowed = allowed;
        let state: State = from_value(
            json!({"status":"active","balance":"9000000000","code":code,"data":boc(&data.to_cell()?)?}),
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
        source: accounts.get("test")?.address.parse()?,
        network: Network::Testnet,
        destination: TEST.parse()?,
        amount: Gram(100),
        reserve_hash: None,
        normalized: TonHash::from([3; 32]),
        message_hash: TonHash::from([4; 32]),
        body_hash: STANDARD.encode([2; 32]),
    };
    let hash = STANDARD.encode([1; 32]);
    let mut response: Transactions = from_value(json!({"transactions":[{
        "account":receipt.source.to_hex(), "hash":hash, "description":{"aborted":false},
        "emulated":false, "finality":"finalized",
        "in_msg":{"hash":"04".repeat(32),"hash_norm":"03".repeat(32),
        "message_content":{"hash":"02".repeat(32)}},
        "out_msgs":[{"destination":TEST,"value":"100"}]
    }]}))?;
    assert_eq!(receipt.find(&response)?, Some(hash));
    response.transactions[0]
        .in_msg
        .as_mut()
        .unwrap()
        .message_content
        .hash = TonHash::ZERO;
    assert!(receipt.find(&response)?.is_none());
    response.transactions[0]
        .in_msg
        .as_mut()
        .unwrap()
        .message_content
        .hash = TonHash::from([2; 32]);
    response.transactions[0].emulated = true;
    assert!(receipt.find(&response)?.is_none());
    response.transactions[0].emulated = false;
    response.transactions[0].finality = "pending".into();
    assert!(receipt.find(&response)?.is_none());
    response.transactions[0].finality = "finalized".into();
    response.transactions[0].account = receipt.destination;
    assert!(receipt.find(&response)?.is_none());
    response.transactions[0].account = receipt.source;
    response.transactions[0].in_msg.as_mut().unwrap().hash_norm = Some(TonHash::ZERO);
    assert!(receipt.find(&response)?.is_none());
    response.transactions[0].in_msg.as_mut().unwrap().hash_norm = None;
    response.transactions[0].description.aborted = true;
    assert!(receipt.find(&response).is_err());
    response.transactions[0].description.aborted = false;
    response.transactions[0].out_msgs[0].value = Some(Gram(99));
    assert!(receipt.find(&response).is_err());
    Ok(())
}
