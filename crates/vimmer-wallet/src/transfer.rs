use crate::{Account, Accounts, Gram, Network, Result, State, Toncenter, mnemonic::wallet};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use ton::{
    block_tlb::{CommonMsgInfoInt, Msg},
    ton_wallet::{TonWallet, WalletV5Data, WalletVersion},
};
use ton_core::{
    cell::{TonCell, TonHash},
    traits::tlb::TLB,
    types::{
        TonAddress,
        tlb_core::{EitherRefLayout, TLBCoins},
    },
};

#[cfg(test)]
mod tests;

fn now() -> Result<u32> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}

fn boc(cell: &TonCell) -> Result<String> {
    Ok(STANDARD.encode(cell.to_boc_extra(true)?))
}

fn sequence(wallet: &TonWallet, state: &State) -> Result<(u32, bool)> {
    if state.raw["suspended"] == true {
        return Err("wallet is suspended".into());
    }
    match state.status {
        "uninitialized" => return Ok((0, true)),
        "active" => (),
        _ => return Err("wallet is not spendable".into()),
    }
    let cell = |field: &str| -> Result<TonCell> {
        Ok(TonCell::from_boc_base64(
            state.raw[field].as_str().ok_or("missing account state")?,
        )?)
    };
    if cell("code")?.hash()? != WalletVersion::get_code(wallet.version)?.hash()? {
        return Err("unexpected wallet contract code".into());
    }
    let data = WalletV5Data::from_cell(&cell("data")?)?;
    if !data.sign_allowed
        || data.wallet_id != wallet.wallet_id
        || data.public_key.as_slice() != wallet.key_pair.public_key
    {
        return Err("wallet does not allow signatures from this account".into());
    }
    Ok((data.seqno, false))
}

struct Recipient {
    named: Option<Account>,
    address: TonAddress,
    bounce: bool,
}

impl Recipient {
    fn resolve(index: &[Account], network: Network, to: &str) -> Result<Self> {
        let named = index.iter().find(|a| a.name == to);
        if let Some(account) = named {
            if account.network != network {
                return Err("cannot transfer between networks".into());
            }
            if to.parse::<TonAddress>().is_ok() {
                return Err("ambiguous account name and address".into());
            }
        }
        let value = named.map_or(to, |a| a.address.as_str());
        let address = value
            .parse::<TonAddress>()
            .map_err(|_| "expected an account name or checksummed TON address")?;
        // TonAddress discards both user-friendly flags. Round-trip to require
        // a checksummed address on this network and preserve the bounce bit.
        let matches = |bounce| {
            [true, false]
                .into_iter()
                .any(|url| address.to_base64(network == Network::Mainnet, bounce, url) == value)
        };
        let bounce = matches(true);
        if !bounce && !matches(false) {
            return Err("expected a checksummed address on the source network".into());
        }
        if !matches!(address.workchain, 0 | -1) || address.is_zero() {
            return Err("unsupported or null destination".into());
        }
        Ok(Self {
            named: named.cloned(),
            address,
            bounce,
        })
    }

    fn message(&self, amount: Gram) -> Result<TonCell> {
        let mut info = CommonMsgInfoInt::new(
            self.address.to_msg_address(),
            TLBCoins::from_num(&amount.0)?,
        );
        info.bounce = self.bounce;
        // @ton/core stores the empty payment body inline; Msg::new defaults to a reference.
        let mut message = Msg::new(info, TonCell::empty().clone());
        message.body.layout = EitherRefLayout::ToCell;
        Ok(message.to_cell()?)
    }
}

// Keep the exact reviewed body private and immutable from estimation through signing.
pub struct Transfer {
    source: Account,
    recipient: Recipient,
    wallet: TonWallet,
    amount: Gram,
    fee: Gram,
    sequence: (u32, bool),
    expires: u32,
    body: TonCell,
}

impl Transfer {
    pub fn prepare(
        rpc: &mut Toncenter,
        index: &[Account],
        source: &Account,
        amount: Gram,
        to: &str,
    ) -> Result<Self> {
        let recipient = Recipient::resolve(index, source.network, to)?;
        let state = rpc.state(source)?;
        let mut plan = Self::build(
            source,
            recipient,
            amount,
            &state,
            now()?.checked_add(120).ok_or("invalid clock")?,
        )?;
        let fees = rpc.request(source, "estimateFee", Some(plan.estimate_request()?))?;
        plan.fee = source_fee(&fees)?;
        if plan.total()? > state.balance {
            return Err("insufficient balance including estimated network fee".into());
        }
        Ok(plan)
    }

    fn build(
        source: &Account,
        recipient: Recipient,
        amount: Gram,
        state: &State,
        expires: u32,
    ) -> Result<Self> {
        let wallet = wallet(source.public_key, source.network)?;
        if wallet.address != source.address.parse()? {
            return Err("incorrect source address".into());
        }
        if amount.0 == 0 || amount.0 >= 1 << 120 || amount >= state.balance {
            return Err("invalid amount or insufficient balance for transfer and fees".into());
        }
        let sequence = sequence(&wallet, state)?;
        let body =
            wallet.create_ext_in_body(expires, sequence.0, vec![recipient.message(amount)?])?;
        Ok(Self {
            source: source.clone(),
            recipient,
            wallet,
            amount,
            fee: Gram(0),
            sequence,
            expires,
            body,
        })
    }

    pub fn destination(&self) -> String {
        self.recipient.address.to_base64(
            self.source.network == Network::Mainnet,
            self.recipient.bounce,
            true,
        )
    }

    pub fn fee(&self) -> Gram {
        self.fee
    }
    pub fn total(&self) -> Result<Gram> {
        self.amount.plus(self.fee)
    }

    fn estimate_request(&self) -> Result<Value> {
        // W5 appends the signature to the signing cell. Estimate with zero bytes only.
        let mut builder = TonCell::builder();
        builder.write_cell(&self.body)?;
        builder.write_bits([0; 64], 512)?;
        let placeholder = builder.build()?;
        let mut request =
            json!({"address":self.source.address, "body":boc(&placeholder)?, "ignore_chksig":true});
        if self.sequence.1 {
            let w = &self.wallet;
            request["init_code"] = boc(WalletVersion::get_code(w.version)?)?.into();
            request["init_data"] = boc(&WalletVersion::get_default_data(
                w.version,
                &w.key_pair,
                w.wallet_id,
            )?)?
            .into();
        }
        Ok(request)
    }

    fn signed(&self, accounts: &Accounts) -> Result<(String, String)> {
        // The passwordless preview may have used a different or tampered vault.
        if accounts.get(&self.source.name)? != &self.source
            || self
                .recipient
                .named
                .as_ref()
                .is_some_and(|a| accounts.get(&a.name).ok() != Some(a))
        {
            return Err("account changed; review a fresh transfer".into());
        }
        let key = accounts.recovery(&self.source.name)?.signing_key()?;
        let mut signer = self.wallet.clone();
        signer.key_pair.secret_key = key.to_keypair_bytes();
        let signed = signer.sign_ext_in_body(&self.body)?;
        let hash = STANDARD.encode(signed.hash()?.as_slice());
        let external = self
            .wallet
            .create_ext_in_msg_from_body(signed, self.sequence.1)?;
        // Preserve the original external message hash by inlining the body when it fits.
        let mut message = Msg::<TonCell>::from_cell(&external)?;
        message.body.layout = EitherRefLayout::Native;
        Ok((boc(&message.to_cell()?)?, hash))
    }

    fn revalidate(&self, state: &State, timestamp: u32) -> Result<()> {
        if sequence(&self.wallet, state)? != self.sequence
            || state.balance < self.total()?
            || self.expires.saturating_sub(timestamp) < 20
        {
            return Err("wallet state changed or estimate expired; review a fresh transfer".into());
        }
        Ok(())
    }

    pub fn submit(self, rpc: &mut Toncenter, accounts: &Accounts) -> Result<Receipt> {
        self.revalidate(&rpc.state(&self.source)?, now()?)?;
        let (encoded, hash) = self.signed(accounts)?;
        // A lost response does not mean a lost transaction. Never retry a write.
        rpc.request(&self.source, "sendBoc", Some(json!({"boc":encoded}))).map_err(|_|
            format!("broadcast outcome unknown (signed body {hash}); check account history before retrying"))?;
        Ok(Receipt {
            source: self.source,
            destination: self.recipient.address,
            amount: self.amount,
            body_hash: hash,
        })
    }
}

fn source_fee(response: &Value) -> Result<Gram> {
    ["in_fwd_fee", "storage_fee", "gas_fee", "fwd_fee"]
        .into_iter()
        .try_fold(Gram(0), |total, field| {
            total.plus(Gram::from_rpc(&response["source_fees"][field])?)
        })
}

pub struct Receipt {
    source: Account,
    destination: TonAddress,
    amount: Gram,
    pub body_hash: String,
}

// TON Center represents 256-bit hashes as either hex or standard Base64.
fn rpc_hash(value: &Value) -> Option<String> {
    let s = value.as_str()?;
    let hash = s.parse::<TonHash>().ok()?;
    Some(STANDARD.encode(hash.as_slice()))
}

impl Receipt {
    // Sequence advances alone do not identify this payment. Match the signed
    // body and the actual outgoing message, not just an accepted external request.
    fn find(&self, transactions: &Value) -> Result<Option<String>> {
        let list = transactions
            .as_array()
            .ok_or("invalid transaction response")?;
        for tx in list {
            if rpc_hash(&tx["in_msg"]["body_hash"]).as_ref() != Some(&self.body_hash) {
                continue;
            }
            let sent = tx["out_msgs"].as_array().is_some_and(|messages| {
                messages.iter().any(|msg| {
                    msg["destination"]
                        .as_str()
                        .and_then(|s| s.parse::<TonAddress>().ok())
                        .as_ref()
                        == Some(&self.destination)
                        && Gram::from_rpc(&msg["value"]).ok() == Some(self.amount)
                })
            });
            if !sent {
                return Err("wallet transaction found without the expected outgoing transfer; inspect before retrying".into());
            }
            let hash = rpc_hash(&tx["transaction_id"]["hash"]).ok_or("invalid transaction hash")?;
            return Ok(Some(hash));
        }
        Ok(None)
    }

    pub fn confirm(&self, rpc: &mut Toncenter) -> Result<Option<String>> {
        for _ in 0..8 {
            let response = rpc
                .request(&self.source, "getTransactions", None)
                .map_err(|_| "confirmation unavailable; check account history before retrying")?;
            if let Some(tx) = self.find(&response)? {
                return Ok(Some(tx));
            }
        }
        Ok(None)
    }
}
