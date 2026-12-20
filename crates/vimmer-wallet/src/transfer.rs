use crate::{Account, Accounts, Gram, Network, Result, State, Toncenter, mnemonic::wallet};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::Signer;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use tonlib_core::{
    cell::{ArcCell, BagOfCells, Cell, CellBuilder},
    tlb_types::tlb::TLB,
    types::{TonAddress, TonHash},
    wallet::{ton_wallet::TonWallet, version_helper::VersionHelper, versioned::v5::WalletDataV5},
};

#[cfg(test)]
mod tests;

fn now() -> Result<u32> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}

fn boc(cell: &Cell) -> Result<String> {
    Ok(STANDARD.encode(BagOfCells::from_root(cell.clone()).serialize(true)?))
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
    let cell = |field: &str| -> Result<ArcCell> {
        Ok(
            BagOfCells::parse_base64(state.raw[field].as_str().ok_or("missing account state")?)?
                .single_root()?,
        )
    };
    if cell("code")?.as_ref().cell_hash()
        != VersionHelper::get_code(wallet.version)?
            .as_ref()
            .cell_hash()
    {
        return Err("unexpected wallet contract code".into());
    }
    let data = WalletDataV5::from_cell(cell("data")?.as_ref())?;
    if !data.signature_allowed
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
            if TonAddress::from_base64_url(to).is_ok() {
                return Err("ambiguous account name and address".into());
            }
        }
        let value = named.map_or(to, |a| a.address.as_str());
        let (address, non_bounce, test) = TonAddress::from_base64_url_flags(value)
            .or_else(|_| TonAddress::from_base64_std_flags(value))
            .map_err(|_| "expected an account name or checksummed TON address")?;
        if test != (network == Network::Testnet) {
            return Err("destination network flag does not match source".into());
        }
        if !matches!(address.workchain, 0 | -1) || address == TonAddress::NULL {
            return Err("unsupported or null destination".into());
        }
        Ok(Self {
            named: named.cloned(),
            address,
            bounce: !non_bounce,
        })
    }

    fn message(&self, amount: Gram) -> Result<ArcCell> {
        // int_msg_info, ihr_disabled, bounce, !bounced, addr_none; empty extra
        // currencies, fees, lt/time, no StateInit and an empty inline body.
        let mut builder = CellBuilder::new();
        builder
            .store_u8(6, if self.bounce { 0x18 } else { 0x10 })?
            .store_address(&self.address)?
            .store_coins(&amount.0.into())?
            .store_u64(64, 0)?
            .store_u64(43, 0)?;
        Ok(builder.build()?.to_arc())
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
    body: Cell,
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
            wallet.create_external_body(expires, sequence.0, [recipient.message(amount)?])?;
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
        self.recipient.address.to_base64_url_flags(
            !self.recipient.bounce,
            self.source.network == Network::Testnet,
        )
    }

    pub fn fee(&self) -> Gram {
        self.fee
    }
    pub fn total(&self) -> Result<Gram> {
        self.amount.plus(self.fee)
    }

    fn estimate_request(&self) -> Result<Value> {
        let placeholder = VersionHelper::sign_msg(self.wallet.version, &self.body, &[0; 64])?;
        let mut request =
            json!({"address":self.source.address, "body":boc(&placeholder)?, "ignore_chksig":true});
        if self.sequence.1 {
            let w = &self.wallet;
            request["init_code"] = boc(VersionHelper::get_code(w.version)?)?.into();
            request["init_data"] = boc(&VersionHelper::get_data(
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
        let signature = key.sign(self.body.cell_hash().as_slice());
        let signed =
            VersionHelper::sign_msg(self.wallet.version, &self.body, &signature.to_bytes())?;
        let hash = STANDARD.encode(signed.cell_hash().as_slice());
        let external = self.wallet.wrap_signed_body(signed, self.sequence.1)?;
        Ok((boc(&external)?, hash))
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
    let hash = match s.len() {
        64 => TonHash::from_hex(s).ok()?,
        44 => TonHash::try_from(STANDARD.decode(s).ok()?).ok()?,
        _ => return None,
    };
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
