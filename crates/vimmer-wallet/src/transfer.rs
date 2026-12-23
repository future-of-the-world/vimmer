use crate::Warning;
use crate::network::{BroadcastResult, Estimate, Status, Transactions};
use crate::quantum::{QuantumBackup, published};
use crate::{Account, Accounts, Gram, Network, Result, State, Toncenter, mnemonic::wallet};
use base64::{Engine, engine::general_purpose::STANDARD};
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

pub mod deployment;
#[cfg(test)]
mod tests;
pub mod upgrade;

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
    if state.suspended {
        return Err(
            "This wallet is suspended. Check its on-chain status before continuing.".into(),
        );
    }
    match state.status {
        Status::Uninitialized => return Ok((0, true)),
        Status::Active => (),
        Status::Frozen => return Err("This wallet is frozen and cannot send payments. Check its on-chain state before continuing.".into()),
    }
    let code = TonCell::from_boc_base64(state.code.as_deref().ok_or("missing account code")?)?;
    if code.hash()? != WalletVersion::get_code(wallet.version)?.hash()? {
        return Err("unexpected wallet contract code".into());
    }
    let data = WalletV5Data::from_boc_base64(state.data.as_deref().ok_or("missing account data")?)?;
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
    reserve_record: Option<TonCell>,
}

impl Recipient {
    fn resolve(index: &[Account], network: Network, to: &str) -> Result<Self> {
        let named = index.iter().find(|a| a.name == to);
        if let Some(account) = named {
            if account.network != network {
                return Err(format!("You cannot transfer between networks.\n\nSource network:  {}\nDestination:     {} ({})\n\nChoose a destination on {}.",network.name(),account.name,account.network.name(),network.name()).into());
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
            return Err(format!(
                "Expected a checksummed address on {}. Check the destination and network.",
                network.name()
            )
            .into());
        }
        if !matches!(address.workchain, 0 | -1) || address.is_zero() {
            return Err("unsupported or null destination".into());
        }
        Ok(Self {
            named: named.cloned(),
            address,
            bounce,
            reserve_record: None,
        })
    }

    fn reserve(backup: &QuantumBackup) -> Result<Self> {
        Ok(Self {
            named: Some(backup.account.clone()),
            address: backup.account.address.parse()?,
            bounce: false,
            reserve_record: Some(backup.body()?),
        })
    }

    fn message(&self, amount: Gram) -> Result<TonCell> {
        let mut info = CommonMsgInfoInt::new(
            self.address.to_msg_address(),
            TLBCoins::from_num(&amount.0)?,
        );
        info.bounce = self.bounce;
        // A TEP-911 body is too large to inline alongside the message header.
        if let Some(record) = &self.reserve_record {
            return Ok(Msg::new(info, record.clone()).to_cell()?);
        }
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
        Self::estimate(rpc, source, recipient, amount)
    }

    pub fn prepare_backup(rpc: &mut Toncenter, backup: &QuantumBackup) -> Result<Self> {
        Self::estimate(
            rpc,
            &backup.account,
            Recipient::reserve(backup)?,
            QuantumBackup::AMOUNT,
        )
    }

    fn estimate(
        rpc: &mut Toncenter,
        source: &Account,
        recipient: Recipient,
        amount: Gram,
    ) -> Result<Self> {
        let state = rpc.state(source)?;
        let mut plan = Self::build(
            source,
            recipient,
            amount,
            &state,
            now()?.checked_add(120).ok_or("invalid clock")?,
        )?;
        plan.fee = rpc.estimate(source.network, plan.estimate_request()?)?;
        if plan.total()? > state.balance {
            return Err(format!("Insufficient balance for payment and fees.\n\nAccount:    {}\nAvailable:  {} GRAM\nRequested:  {amount} GRAM\nFee:        {} GRAM\nShortfall:  {} GRAM\n\nFund the account or reduce the amount.",source.name,state.balance,plan.fee,Gram(plan.total()?.0-state.balance.0)).into());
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
        let messages = vec![recipient.message(amount)?];
        Self::build_messages(source, recipient, amount, state, expires, messages)
    }

    fn build_messages(
        source: &Account,
        recipient: Recipient,
        amount: Gram,
        state: &State,
        expires: u32,
        messages: Vec<TonCell>,
    ) -> Result<Self> {
        let wallet = wallet(source.public_key, source.network)?;
        if wallet.address != source.address.parse()? {
            return Err("incorrect source address".into());
        }
        if amount.0 == 0 || amount.0 >= 1 << 120 {
            return Err(
                "Invalid GRAM amount. Specify a positive amount within the TON coin limit.".into(),
            );
        }
        if amount >= state.balance {
            return Err(format!("Insufficient balance.\n\nAccount:    {}\nNetwork:    {}\nAvailable:  {} GRAM\nRequested:  {amount} GRAM\n\nFund the account or reduce the amount. Leave enough for network fees.",source.name,source.network.name(),state.balance).into());
        }
        let sequence = sequence(&wallet, state)?;
        let body = wallet.create_ext_in_body(expires, sequence.0, messages)?;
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

    fn estimate_request(&self) -> Result<Estimate<'_>> {
        // W5 appends the signature to the signing cell. Estimate with zero bytes only.
        let mut builder = TonCell::builder();
        builder.write_cell(&self.body)?;
        builder.write_bits([0; 64], 512)?;
        let placeholder = builder.build()?;
        let mut request = Estimate {
            address: &self.source.address,
            body: boc(&placeholder)?,
            ignore_chksig: true,
            init_code: None,
            init_data: None,
        };
        if self.sequence.1 {
            let w = &self.wallet;
            request.init_code = Some(boc(WalletVersion::get_code(w.version)?)?);
            request.init_data = Some(boc(&WalletVersion::get_default_data(
                w.version,
                &w.key_pair,
                w.wallet_id,
            )?)?);
        }
        Ok(request)
    }

    fn signed(&self, accounts: &Accounts) -> Result<SignedMessage> {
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
        let body_hash = *signed.hash()?;
        let external = self
            .wallet
            .create_ext_in_msg_from_body(signed, self.sequence.1)?;
        // Preserve the original external message hash by inlining the body when it fits.
        let mut message = Msg::<TonCell>::from_cell(&external)?;
        message.body.layout = EitherRefLayout::Native;
        let cell = message.to_cell()?;
        Ok(SignedMessage {
            encoded: boc(&cell)?,
            hash: *cell.hash()?,
            normalized: message.cell_hash_normalized()?,
            body_hash,
        })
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
        let reserve_hash = self
            .recipient
            .reserve_record
            .as_ref()
            .map(TonCell::hash)
            .transpose()?
            .copied();
        let signed = self.signed(accounts)?;
        // A timeout or mismatched response is ambiguous: never broadcast twice.
        signed.broadcast(rpc,self.source.network).map_err(|reason|Warning(format!(
            "Payment outcome unknown.\n\nAccount:      {}\nSigned body:  {}\nReason:       {reason}\n\nThe payment may already have been processed. Check `vimmer wallet {} history` before sending again.",
            self.source.name,signed.body_hash.to_base64(),self.source.name
        )))?;
        Ok(Receipt {
            source: self.wallet.address,
            network: self.source.network,
            destination: self.recipient.address,
            amount: self.amount,
            reserve_hash,
            normalized: signed.normalized,
            message_hash: signed.hash,
            body_hash: signed.body_hash.to_base64(),
        })
    }
}

struct SignedMessage {
    encoded: String,
    hash: TonHash,
    normalized: TonHash,
    body_hash: TonHash,
}

impl SignedMessage {
    fn broadcast(&self, rpc: &mut Toncenter, network: Network) -> Result<()> {
        let response = rpc.broadcast(network, &self.encoded)?;
        if !self.matches(&response) {
            return Err("TON Center returned a different message hash.".into());
        }
        Ok(())
    }

    fn matches(&self, response: &BroadcastResult) -> bool {
        response.message_hash == self.hash && response.message_hash_norm == self.normalized
    }
}

pub struct Receipt {
    source: TonAddress,
    network: Network,
    destination: TonAddress,
    amount: Gram,
    reserve_hash: Option<TonHash>,
    normalized: TonHash,
    message_hash: TonHash,
    pub body_hash: String,
}

impl Receipt {
    fn find(&self, response: &Transactions) -> Result<Option<String>> {
        for tx in &response.transactions {
            let Some(inbound) = &tx.in_msg else { continue };
            // A body hash is a search key, not proof that the right wallet ran.
            let matches_message = match inbound.hash_norm {
                Some(hash) => hash == self.normalized,
                None => inbound.hash == self.message_hash,
            };
            if tx.account != self.source
                || tx.emulated
                || tx.finality != "finalized"
                || inbound.message_content.hash.to_base64() != self.body_hash
                || !matches_message
            {
                continue;
            }
            let sent = match self.reserve_hash {
                Some(expected) => published(tx, self.source, expected),
                None => tx.out_msgs.iter().any(|msg| {
                    msg.destination == Some(self.destination) && msg.value == Some(self.amount)
                }),
            };
            if tx.description.aborted || !sent {
                return Err("wallet transaction found without the expected outgoing transfer; inspect before retrying".into());
            }
            return Ok(Some(tx.hash.to_base64()));
        }
        Ok(None)
    }

    pub fn confirm(&self, rpc: &mut Toncenter) -> Result<Option<String>> {
        for _ in 0..8 {
            let response = rpc
                .transactions(self.network, &self.body_hash, "in")
                .map_err(|reason| Warning(format!("Transaction confirmation is unavailable.\n\nSigned body:  {}\nReason:       {reason}\n\nThe transaction may already have been processed. Check account history before retrying.",self.body_hash)))?;
            if let Some(tx) = self.find(&response)? {
                return Ok(Some(tx));
            }
            rpc.pace_poll(self.network);
        }
        Ok(None)
    }
}
