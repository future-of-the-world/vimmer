use super::*;
use crate::Vault;
use ton::block_tlb::{
    Account as ChainAccount, AccountState, AccountStateUninit, AccountStorage, CurrencyCollection,
    MaybeAccount, MaybeStorageExtraInfo, ShardAccount, StorageExtraInfoNone, StorageInfo,
    StorageUsed,
};
use ton::emulators::{
    emul_bc_config::EmulBCConfig,
    tx_emulator::{TXEmulArgs, TXEmulOrdArgs, TXEmulationResponse, TXEmulator},
};
use ton_core::{
    constants::TON_ZERO_CONFIG_BOC_B64,
    types::tlb_core::{TLBRef, VarLenBytes},
};

const TIME: u32 = 1_790_000_000;
const FUNDS: u128 = 9_000_000_000;

pub(in crate::transfer) fn funded(addr: TonAddress) -> ShardAccount {
    let account = ChainAccount {
        addr: addr.to_msg_address_int(),
        storage_stat: StorageInfo {
            used: StorageUsed {
                cells: VarLenBytes::new(0u64, 0),
                bits: VarLenBytes::new(0u64, 0),
            },
            storage_extra: MaybeStorageExtraInfo::None(StorageExtraInfoNone),
            last_paid: TIME,
            due_payment: None,
        },
        storage: AccountStorage {
            last_tx_lt: 0,
            balance: CurrencyCollection::new(TLBCoins::new(FUNDS)),
            state: AccountState::Uninit(AccountStateUninit),
        },
    };
    ShardAccount {
        account: TLBRef::new(MaybeAccount::Account(Box::new(account))),
        ..ShardAccount::NON_EXIST
    }
}

fn execute(state: &ShardAccount, message: Vec<u8>, lt: u64) -> Result<TXEmulationResponse> {
    let args = TXEmulOrdArgs {
        in_msg_boc: message.into(),
        emul_args: TXEmulArgs {
            shard_account_boc: state.to_boc()?.into(),
            bc_config: EmulBCConfig::from_boc_base64(TON_ZERO_CONFIG_BOC_B64)?,
            rand_seed: TonHash::from([1; 32]),
            utime: TIME,
            lt,
            ignore_chksig: false,
            c7_prev_blocks_info_boc: None,
            libs_boc: None,
        },
    };
    Ok(TXEmulator::new(0, false)?.emulate_ord(&args)?)
}

// The emulator processes one account at a time. Deliver the actual emitted
// message to the recipient rather than assuming the sender's success implies credit.
fn pay(
    sender: &ShardAccount,
    receiver: &ShardAccount,
    transfer: &Transfer,
    message: &[u8],
    lt: u64,
) -> Result<(ShardAccount, ShardAccount)> {
    let result = execute(sender, message.to_vec(), lt)?.into_success()?;
    let after = result.shard_account_parsed()?;
    let tx = result.tx_parsed()?;
    assert_eq!(tx.out_msgs_cnt, 1);
    assert!(tx.total_fees.coins.to_u128() > 0);
    let balance = |state: &ShardAccount| state.account.get_balance().map_or(0, |c| c.to_u128());
    assert!(balance(&after) + transfer.amount.nanograms() < balance(sender));
    let data = WalletV5Data::from_cell(after.account.get_data().unwrap())?;
    assert_eq!(data.seqno, transfer.sequence.0 + 1);
    let outgoing = &tx.msgs.out_msgs[0];
    assert_eq!(
        TonAddress::from_msg_address(outgoing.dst())?,
        transfer.recipient.address
    );
    let credit = execute(receiver, outgoing.to_boc()?, lt + 1_000_000)?.into_success()?;
    let credited = credit.shard_account_parsed()?;
    assert_eq!(
        balance(&credited),
        balance(receiver) + transfer.amount.nanograms()
    );
    Ok((after, credited))
}

fn rejected(state: &ShardAccount, message: Vec<u8>, code: i32) -> Result<()> {
    let result = execute(state, message, 3_000_000)?;
    assert!(!result.success);
    assert_eq!(result.external_not_accepted, Some(true));
    assert_eq!(result.vm_exit_code, Some(code));
    Ok(())
}

#[test]
fn publishes_tep911_as_an_outgoing_self_message() -> Result<()> {
    let accounts = accounts()?;
    let backup = accounts.quantum_backup("test")?;
    let source = accounts.get("test")?;
    let state: State = from_value(json!({"status":"uninit","balance":FUNDS.to_string()}))?;
    let transfer = Transfer::build(
        source,
        Recipient::reserve(&backup)?,
        QuantumBackup::AMOUNT,
        &state,
        TIME + 120,
    )?;
    let wallet = transfer.wallet.address;
    let signed = transfer.signed(&accounts)?;
    let result = execute(
        &funded(wallet),
        STANDARD.decode(&signed.encoded)?,
        1_000_000,
    )?
    .into_success()?;
    let tx = result.tx_parsed()?;
    assert_eq!(tx.out_msgs_cnt, 1);
    let msg = &tx.msgs.out_msgs[0];
    let ton::block_tlb::CommonMsgInfo::Int(info) = &msg.info else {
        panic!("not an internal message")
    };
    assert!(!info.bounce && !info.bounced);
    assert_eq!(info.value.coins.to_u128(), 1_000_000);
    assert_eq!(TonAddress::from_msg_address(msg.src())?, wallet);
    assert_eq!(TonAddress::from_msg_address(msg.dst())?, wallet);
    let hash = *msg.body.value.hash()?;
    assert_eq!(hash, *backup.body()?.hash()?);

    let receipt = Receipt {
        source: wallet,
        network: source.network,
        destination: wallet,
        amount: QuantumBackup::AMOUNT,
        reserve_hash: Some(hash),
        normalized: signed.normalized,
        message_hash: signed.hash,
        body_hash: signed.body_hash.to_base64(),
    };
    let tx_hash = tx.cell_hash()?.to_base64();
    let mut response: Transactions = from_value(json!({"transactions":[{
        "account":wallet.to_hex(),"hash":tx_hash,"emulated":false,"finality":"finalized",
        "description":{"aborted":false},
        "in_msg":{"hash":signed.hash.to_hex(),"hash_norm":signed.normalized.to_hex(),
            "message_content":{"hash":receipt.body_hash}},
        "out_msgs":[{"source":wallet.to_hex(),"destination":wallet.to_hex(),
            "bounced":info.bounced,"value":"1000000","message_content":{"hash":hash.to_hex()}}]
    }]}))?;
    assert_eq!(receipt.find(&response)?, Some(tx_hash));
    response.transactions[0].out_msgs[0]
        .message_content
        .as_mut()
        .unwrap()
        .hash = TonHash::ZERO;
    assert!(receipt.find(&response).is_err());
    Ok(())
}

#[test]
fn deploy_pay_recover_and_pay_again() -> Result<()> {
    let phrase = Recovery::generate()?;
    assert_eq!(phrase.words.split_whitespace().count(), 12);
    let mut accounts = Accounts::default();
    accounts.import("test", Network::Testnet, phrase)?;
    let transfer = plan(&accounts, false)?;
    let initial = funded(transfer.wallet.address);
    let message = STANDARD.decode(transfer.signed(&accounts)?.encoded)?;
    let (sender, receiver) = pay(
        &initial,
        &ShardAccount::NON_EXIST,
        &transfer,
        &message,
        1_000_000,
    )?;
    rejected(&sender, message, 133)?; // stale sequence number

    // Only the recovery words cross into the new vault. Reload the encrypted
    // record before signing against state returned by the first transaction.
    let backup = zeroize::Zeroizing::new(accounts.recovery("test")?.words.clone());
    drop(accounts);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("restored.vault");
    Vault::init(&path, "fixture")?;
    let mut vault = Vault::unlock(&path, "fixture")?;
    vault.accounts.import(
        "restored",
        Network::Testnet,
        Recovery::candidates(&backup, "")?.remove(0),
    )?;
    vault.save("fixture")?;
    let vault = Vault::unlock(&path, "fixture")?;
    let recovered = &vault.accounts;
    let source = recovered.get("restored")?;
    assert_eq!(
        source.address.parse::<TonAddress>()?,
        transfer.wallet.address
    );
    let state = State {
        status: Status::Active,
        suspended: false,
        balance: Gram(sender.account.get_balance().unwrap().to_u128()),
        code: Some(boc(sender.account.get_code().unwrap())?),
        data: Some(boc(sender.account.get_data().unwrap())?),
    };
    let next = |expires| {
        Transfer::build(
            source,
            Recipient::resolve(&recovered.index, source.network, TEST)?,
            transfer.amount,
            &state,
            expires,
        )
    };
    let expired = next(TIME - 1)?.signed(recovered)?;
    rejected(&sender, STANDARD.decode(expired.encoded)?, 136)?; // expired request

    let payment = next(TIME + 120)?;
    let placeholder = TonCell::from_boc_base64(&payment.estimate_request()?.body)?;
    let invalid = payment
        .wallet
        .create_ext_in_msg_from_body(placeholder, false)?;
    rejected(&sender, invalid.to_boc()?, 135)?; // invalid signature

    let message = STANDARD.decode(payment.signed(recovered)?.encoded)?;
    pay(&sender, &receiver, &payment, &message, 4_000_000)?;
    Ok(())
}
