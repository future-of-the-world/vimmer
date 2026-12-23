//! Public, read-only TON Center v3 queries. No signing or vault access.
mod boc;
use crate::{Gram, Network, Result, Toncenter};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::HashMap;
use ton_core::{cell::TonCell, traits::tlb::TLB, types::tlb_core::MsgAddress};
pub use ton_core::{cell::TonHash, types::TonAddress};

/// Resolve an explicitly supplied address. TonAddress discards the test-only tag.
pub fn address(input: &str, testnet: bool) -> Result<(TonAddress, Network)> {
    let addr: TonAddress = input
        .parse()
        .map_err(|_| "Invalid TON address. Check the address and its checksum.")?;
    let mut test = testnet;
    if input.len() == 48 {
        let matches = |mainnet| {
            [false, true].into_iter().any(|bounce| {
                [false, true]
                    .into_iter()
                    .any(|url| addr.to_base64(mainnet, bounce, url) == input)
            })
        };
        if matches(false) {
            test = true;
        } else if !matches(true) {
            return Err("invalid TON address flags".into());
        }
    }
    Ok((
        addr,
        if test {
            Network::Testnet
        } else {
            Network::Mainnet
        },
    ))
}

pub fn hash(input: &str) -> Result<TonHash> {
    use base64::{
        Engine,
        engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
    };
    if let Ok(hash) = input.parse::<TonHash>() {
        return Ok(hash);
    }
    let bytes = URL_SAFE
        .decode(input)
        .or_else(|_| URL_SAFE_NO_PAD.decode(input))
        .map_err(
            |_| "Invalid transaction hash. Use a 32-byte hash encoded in hexadecimal or Base64.",
        )?;
    Ok(TonHash::from_vec(bytes)?)
}

/// Keep the original API fields for JSON output and lossless export, including
/// data not needed by the terminal view.
pub struct Record<T> {
    pub data: T,
    pub raw: Value,
}

impl<T: DeserializeOwned> Record<T> {
    fn parse(raw: Value) -> Result<Self> {
        let data = T::deserialize(&raw)?;
        Ok(Self { data, raw })
    }
}

#[derive(Deserialize)]
pub struct Contract {
    pub address: TonAddress,
    pub balance: Option<Gram>,
    pub status: String,
    pub code_hash: Option<TonHash>,
    pub data_hash: Option<TonHash>,
    pub code_boc: Option<String>,
    pub data_boc: Option<String>,
    pub interfaces: Option<Vec<String>>,
    pub contract_methods: Option<Vec<i64>>,
    pub last_transaction_hash: Option<TonHash>,
}

impl Contract {
    // An ID alone is not an ABI. Offer known standard names as hints only.
    pub fn method_hint(id: i64) -> Option<&'static str> {
        use ton::contracts::TVMGetMethodID;
        [
            "seqno",
            "get_public_key",
            "get_subwallet_id",
            "get_extensions",
            "is_signature_allowed",
            "get_wallet_data",
            "get_wallet_address",
            "get_jetton_data",
            "get_nft_data",
            "get_collection_data",
            "get_nft_address_by_index",
            "get_nft_content",
            "royalty_params",
            "get_sale_data",
            "get_owner",
        ]
        .into_iter()
        .find(|name| i64::from(TVMGetMethodID::from(*name).to_id()) == id)
    }
}

#[derive(Deserialize)]
pub struct GetResult {
    pub exit_code: i32,
    pub gas_used: u64,
    pub stack: Vec<Value>,
}

impl GetResult {
    fn entry(&self, index: usize) -> Result<&Value> {
        if !matches!(self.exit_code, 0 | 1) {
            return Err(format!("getter exited with code {}", self.exit_code).into());
        }
        self.stack.get(index).ok_or_else(|| {
            format!(
                "getter returned {} values; expected at least {}",
                self.stack.len(),
                index + 1
            )
            .into()
        })
    }

    // TON Center v3 writes integers as 0x-prefixed hex, or decimal, with a
    // leading minus; TVM true arrives as -1.
    pub fn number(&self, index: usize) -> Result<i128> {
        let entry = self.entry(index)?;
        if entry["type"] != "num" {
            return Err(format!("getter value {index} is not a number").into());
        }
        let value = entry["value"]
            .as_str()
            .ok_or("getter returned no number value")?;
        let (negative, digits) = value
            .strip_prefix('-')
            .map_or((false, value), |d| (true, d));
        let magnitude = if let Some(hex) = digits.strip_prefix("0x") {
            u128::from_str_radix(hex, 16)
        } else {
            digits.parse::<u128>()
        }
        .map_err(|_| format!("getter returned an unreadable number {value:?}"))?;
        let magnitude = i128::try_from(magnitude)
            .map_err(|_| format!("getter returned an out-of-range number {value:?}"))?;
        Ok(if negative { -magnitude } else { magnitude })
    }

    pub fn coins(&self, index: usize) -> Result<Gram> {
        Ok(Gram(
            u128::try_from(self.number(index)?).map_err(|_| "getter returned a negative amount")?,
        ))
    }

    pub fn flag(&self, index: usize) -> Result<bool> {
        Ok(self.number(index)? != 0)
    }

    // An address result is a cell holding exactly one address; null is addr_none.
    pub fn address(&self, index: usize) -> Result<TonAddress> {
        self.optional_address(index)?
            .ok_or_else(|| format!("getter value {index} is a null address").into())
    }

    // A nullable address that is absent arrives as TVM null: an empty list.
    pub fn optional_address(&self, index: usize) -> Result<Option<TonAddress>> {
        let entry = self.entry(index)?;
        if entry["type"] == "list" {
            return if entry["value"].as_array().is_some_and(Vec::is_empty) {
                Ok(None)
            } else {
                Err(format!("getter value {index} is not an address").into())
            };
        }
        if entry["type"] != "cell" {
            return Err(format!("getter value {index} is not an address").into());
        }
        let boc = entry["value"]
            .as_str()
            .ok_or("getter returned no cell value")?;
        let cell = TonCell::from_boc_base64(boc)?;
        let mut parser = cell.parser();
        let address = match MsgAddress::read(&mut parser)? {
            MsgAddress::Int(inner) => Some(TonAddress::from_msg_address(inner)?),
            _ => None,
        };
        Ok(address)
    }
}

#[derive(Deserialize)]
pub struct Execution {
    pub aborted: bool,
    pub destroyed: bool,
    pub compute_ph: Option<Compute>,
    pub action: Option<Action>,
    pub storage_ph: Option<Storage>,
}

#[derive(Deserialize)]
pub struct Storage {
    pub storage_fees_collected: Gram,
}

#[derive(Deserialize)]
pub struct Compute {
    pub skipped: bool,
    pub success: Option<bool>,
    pub exit_code: Option<i32>,
    pub gas_fees: Option<Gram>,
}

#[derive(Deserialize)]
pub struct Action {
    pub success: bool,
    pub result_code: i32,
    pub total_action_fees: Option<Gram>,
}

#[derive(Deserialize)]
pub struct TxView {
    pub hash: TonHash,
    pub account: TonAddress,
    #[serde(default)]
    pub emulated: bool,
    pub now: u32,
    pub lt: String,
    pub total_fees: Gram,
    pub description: Execution,
    pub in_msg: Option<Message>,
    pub out_msgs: Vec<Message>,
    pub orig_status: String,
    pub end_status: String,
    pub account_state_before: Option<Balance>,
    pub account_state_after: Option<Balance>,
    pub block_ref: Block,
}

#[derive(Deserialize)]
pub struct Block {
    pub seqno: u32,
}
#[derive(Deserialize)]
pub struct Balance {
    pub balance: Option<Gram>,
}

#[derive(Deserialize)]
pub struct Message {
    pub hash: TonHash,
    pub source: Option<TonAddress>,
    pub destination: Option<TonAddress>,
    pub value: Option<Gram>,
    pub opcode: Option<String>,
    pub decoded_opcode: Option<String>,
    pub bounce: Option<bool>,
    pub bounced: Option<bool>,
    pub message_content: Option<Content>,
}
#[derive(Deserialize)]
pub struct Content {
    pub hash: TonHash,
    pub body: Option<String>,
    pub decoded: Option<Value>,
}

impl Content {
    fn cell(&self) -> Result<TonCell> {
        let cell =
            TonCell::from_boc_base64(self.body.as_deref().ok_or("message body unavailable")?)?;
        if cell.hash()? != &self.hash {
            return Err("message body hash mismatch".into());
        }
        Ok(cell)
    }

    pub fn cells(&self) -> Result<String> {
        // Traverse each shared cell once; avoid recursive expansion of arbitrary DAGs.
        let root = self.cell()?;
        let mut pending = vec![(&root, 0usize)];
        let mut seen = std::collections::HashSet::new();
        let mut lines = vec![];
        while let Some((cell, depth)) = pending.pop() {
            if !seen.insert(*cell.hash()?) {
                continue;
            }
            lines.push(format!(
                "{}{} bits  {} refs  {}",
                "  ".repeat(depth.min(32)),
                cell.data_len_bits(),
                cell.refs().len(),
                cell.data_bitstring()?
            ));
            pending.extend(cell.refs().iter().rev().map(|c| (c, depth + 1)));
        }
        Ok(lines.join("\n"))
    }
}

impl TxView {
    pub fn failed(&self) -> bool {
        let desc = &self.description;
        desc.aborted
            || desc
                .compute_ph
                .as_ref()
                .is_some_and(|c| c.success == Some(false))
            || desc.action.as_ref().is_some_and(|a| !a.success)
    }

    pub fn involves(&self, peer: TonAddress) -> bool {
        self.in_msg.as_ref().is_some_and(|m| m.source == Some(peer))
            || self.out_msgs.iter().any(|m| m.destination == Some(peer))
    }
}

#[derive(Deserialize)]
pub struct Trace {
    pub trace_id: TonHash,
    pub is_incomplete: bool,
    pub trace: TraceNode,
    pub transactions: HashMap<String, TxView>,
}
#[derive(Deserialize)]
pub struct TraceNode {
    pub tx_hash: TonHash,
    pub children: Option<Vec<TraceNode>>,
}

fn single<T: DeserializeOwned>(mut response: Value, key: &str) -> Result<Record<T>> {
    let rows = response[key]
        .as_array_mut()
        .ok_or("invalid TON Center response")?;
    if rows.len() != 1 {
        if rows.is_empty() {
            return Err(format!("TON Center returned no matching {key}. Check the network and identifier; recent data may not be indexed yet.").into());
        }
        return Err(format!("TON Center returned {} records for {key}; expected one. Cannot verify which record to use.", rows.len()).into());
    }
    Record::parse(rows.pop().unwrap())
}

impl Toncenter {
    pub fn contract(&mut self, network: Network, address: TonAddress) -> Result<Record<Contract>> {
        let raw = self.get(
            network,
            "accountStates",
            [
                ("address", address.to_hex()),
                ("include_boc", "true".into()),
            ],
        )?;
        let record: Record<Contract> = single(raw, "accounts")?;
        if record.data.address != address {
            return Err("wrong account returned by TON Center".into());
        }
        Ok(record)
    }

    pub fn getter(
        &mut self,
        network: Network,
        address: TonAddress,
        method: &str,
        stack: &[Value],
    ) -> Result<Record<GetResult>> {
        #[derive(Serialize)]
        struct Request<'a> {
            address: String,
            method: &'a str,
            stack: &'a [Value],
        }
        Record::parse(self.post(
            network,
            "runGetMethod",
            Request {
                address: address.to_hex(),
                method,
                stack,
            },
        )?)
    }

    pub fn history(
        &mut self,
        network: Network,
        address: TonAddress,
        limit: u16,
        from: Option<u32>,
    ) -> Result<Vec<Record<TxView>>> {
        #[derive(Deserialize)]
        struct Page {
            transactions: Vec<Value>,
        }
        let mut params = vec![
            ("account", address.to_hex()),
            ("limit", limit.to_string()),
            ("sort", "desc".into()),
        ];
        if let Some(start) = from {
            params.push(("start_utime", start.to_string()));
        }
        let page: Page = self.get(network, "transactions", params)?;
        page.transactions
            .into_iter()
            .map(|raw| {
                let record = Record::<TxView>::parse(raw)?;
                if record.data.account != address {
                    return Err("unexpected history account".into());
                }
                Ok(record)
            })
            .collect()
    }

    pub fn transaction(&mut self, network: Network, hash: TonHash) -> Result<Record<TxView>> {
        let raw = self.get(network, "transactions", [("hash", hash.to_hex())])?;
        let record: Record<TxView> = single(raw, "transactions")?;
        if record.data.hash != hash {
            return Err("wrong transaction returned by TON Center".into());
        }
        Ok(record)
    }

    pub fn trace(&mut self, network: Network, hash: TonHash) -> Result<Record<Trace>> {
        let raw = self.get(network, "traces", [("tx_hash", hash.to_hex())])?;
        let record: Record<Trace> = single(raw, "traces")?;
        if !record.data.transactions.values().any(|t| t.hash == hash) {
            return Err("transaction missing from trace".into());
        }
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_targets_preserve_test_only_tags_and_hash_encodings() {
        let (addr, network) =
            address("0QCf9EYCGEnzNflKo0BRm4IM0g2i094C_uqgJBSBmHZMUG87", false).unwrap();
        assert!(network == Network::Testnet);
        assert!(address(&addr.to_hex(), false).unwrap().1 == Network::Mainnet);
        assert!(address(&addr.to_base64(true, true, false), true).unwrap().1 == Network::Testnet);
        assert!(address("0QCf9EYCGEnzNflKo0BRm4IM0g2i094C_uqgJBSBmHZMUG8A", false).is_err());
        let id = hash("O7SeXBvwCYx46RspVQAJ/eVGWLsMHB9w9fNCxSoPZMk=").unwrap();
        assert_eq!(hash(&id.to_hex()).unwrap(), id);
        assert_eq!(
            hash("O7SeXBvwCYx46RspVQAJ_eVGWLsMHB9w9fNCxSoPZMk").unwrap(),
            id
        );
        assert!(hash("bad").is_err());
    }

    #[test]
    fn getter_values_follow_ton_center_v3_encoding() -> Result<()> {
        let (addr, _) = address("0QCf9EYCGEnzNflKo0BRm4IM0g2i094C_uqgJBSBmHZMUG87", false)?;
        let mut cell = TonCell::builder();
        addr.to_msg_address_int().write(&mut cell)?;
        let mut empty = TonCell::builder();
        TonAddress::ZERO.to_msg_address_none()?.write(&mut empty)?;
        let result: GetResult = serde_json::from_value(serde_json::json!({
            "exit_code": 0, "gas_used": 1, "stack": [
                {"type":"num","value":"0x1"},
                {"type":"num","value":"0xee6b280"},
                {"type":"num","value":"-0x1"},
                {"type":"num","value":"42"},
                {"type":"cell","value": cell.build()?.to_boc_base64()?},
                {"type":"cell","value": empty.build()?.to_boc_base64()?},
                {"type":"cell","value": TonCell::empty().to_boc_base64()?},
                {"type":"num","value":"0x0"},
                {"type":"list","value":[]},
                {"type":"list","value":[{"type":"num","value":"0x1"}]}
            ]
        }))?;
        assert_eq!(result.number(0)?, 1);
        assert_eq!(result.number(1)?, 250_000_000);
        assert_eq!(result.number(2)?, -1);
        assert_eq!(result.number(3)?, 42);
        assert!(result.flag(2)? && !result.flag(7)?);
        assert_eq!(result.coins(1)?, Gram(250_000_000));
        assert_eq!(result.address(4)?, addr);
        assert_eq!(result.optional_address(5)?, None);
        assert!(result.address(5).is_err());
        assert!(result.number(4).is_err());
        assert!(result.number(8).is_err());
        assert!(result.coins(2).is_err());
        assert!(result.optional_address(6).is_err());
        // get_successor of a Validator that was never retired.
        assert_eq!(result.optional_address(8)?, None);
        assert!(result.address(8).is_err());
        assert!(result.optional_address(9).is_err());
        let failed: GetResult = serde_json::from_value(
            serde_json::json!({"exit_code": 9, "gas_used": 0, "stack": []}),
        )?;
        assert!(failed.number(0).is_err());
        Ok(())
    }

    #[test]
    fn reconstruct_testnet_credit_only_when_hash_matches() -> Result<()> {
        let mut record =
            Record::<TxView>::parse(serde_json::from_str(include_str!("explorer/credit.json"))?)?;
        assert!(!record.data.failed());
        assert!(record.data.involves(record.data.account));
        let bytes = record.boc()?;
        assert_eq!(TonCell::from_boc(bytes)?.hash()?, &record.data.hash);
        record.data.now += 1;
        assert!(record.boc().is_err());
        record.data.now -= 1;
        record.raw["in_msg"]["value"] = "123".into();
        assert!(record.boc().is_err());
        record.data.description.action.as_mut().unwrap().success = false;
        assert!(record.data.failed());
        Ok(())
    }
}
