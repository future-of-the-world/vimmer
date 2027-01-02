use super::*;
use anyhow::Context;
use serde::Deserialize;
use ton_core::traits::tlb::TLB;

#[cfg(not(target_arch = "wasm32"))]
pub struct Toncenter {
    origin: &'static str,
    agent: ureq::Agent,
    key: Option<ureq::http::HeaderValue>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Toncenter {
    pub fn new(collection: &Collection, key: Option<String>) -> Result<Self> {
        let origin = match collection.network {
            collection::Network::Mainnet => "https://toncenter.com/api/v3",
            collection::Network::Testnet => "https://testnet.toncenter.com/api/v3",
        };
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(INTERVAL))
            .build()
            .into();
        let mut key = key
            .map(|value| value.parse::<ureq::http::HeaderValue>())
            .transpose()?;
        if let Some(key) = &mut key {
            key.set_sensitive(true);
        }
        Ok(Self { origin, agent, key })
    }

    fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        params: Vec<(&str, String)>,
    ) -> Result<T> {
        let mut request = self
            .agent
            .get(format!("{}/{path}", self.origin))
            .query_pairs(params);
        if let Some(key) = &self.key {
            request = request.header("X-API-Key", key);
        }
        Ok(request
            .call()?
            .body_mut()
            .with_config()
            .limit(32 * 1024 * 1024)
            .read_json()?)
    }
}

#[derive(Deserialize)]
pub(crate) struct Accounts {
    pub(crate) accounts: Vec<Row>,
}
impl Accounts {
    pub(crate) fn active(self) -> Vec<Account> {
        self.accounts
            .into_iter()
            .filter(|row| row.status == "active")
            .filter_map(|row| {
                row.decode()
                    .map_err(|error| eprintln!("invalid account: {error}"))
                    .ok()
            })
            .collect()
    }
}
#[derive(Deserialize)]
pub(crate) struct Row {
    pub(crate) address: String,
    pub(crate) status: String,
    #[cfg(target_arch = "wasm32")]
    pub(crate) balance: Option<String>,
    last_transaction_hash: Option<String>,
    last_transaction_lt: Option<String>,
    code_boc: Option<String>,
    data_boc: Option<String>,
    code_hash: Option<String>,
    data_hash: Option<String>,
}

impl Row {
    pub(crate) fn fingerprint(&self) -> Result<Fingerprint> {
        Ok(Fingerprint {
            address: self.address.parse()?,
            code: self
                .code_hash
                .as_deref()
                .context("missing code hash")?
                .parse()?,
            data: self
                .data_hash
                .as_deref()
                .context("missing data hash")?
                .parse()?,
            last: Cursor {
                lt: self
                    .last_transaction_lt
                    .as_deref()
                    .context("missing account lt")?
                    .parse()?,
                hash: self
                    .last_transaction_hash
                    .as_deref()
                    .context("missing account hash")?
                    .parse()?,
            },
        })
    }

    pub(crate) fn decode(self) -> Result<Account> {
        let code = self.code_boc.as_deref().context("missing code")?;
        let data = self.data_boc.as_deref().context("missing data")?;
        ensure!(
            code.len() <= 36000 && data.len() <= 500000,
            "oversized account"
        );
        let code = TonCell::from_boc_base64(code)?;
        let data = TonCell::from_boc_base64(data)?;
        let state = self.fingerprint()?;
        let account = Account {
            address: state.address,
            code,
            data,
            last: state.last,
        };
        ensure!(state.matches(&account)?, "account hash mismatch");
        Ok(account)
    }
}

#[derive(Deserialize)]
pub(crate) struct History {
    transactions: Vec<Tx>,
}
#[derive(Deserialize)]
struct Tx {
    account: String,
    lt: String,
    hash: String,
    prev_trans_lt: String,
    prev_trans_hash: String,
    finality: Option<serde_json::Value>,
    emulated: Option<bool>,
    out_msgs: Vec<Message>,
    in_msg: Option<serde_json::Value>,
    description: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct Message {
    source: String,
    message_content: Content,
}
#[derive(Deserialize)]
struct Content {
    body: String,
}

// A duplicate Issued after settlement cannot start a second calculation.
// The Controller authenticates the origin and binds the id and request
// before emitting Calculate. Do not index aborted or merely queued inputs.
fn accepted_registration(
    input: Option<&serde_json::Value>,
    outputs: &[TonCell],
) -> Result<Option<(TonAddress, DrawingId)>> {
    let Some(input) = input else { return Ok(None) };
    let Some(encoded) = input["message_content"]["body"].as_str() else {
        return Ok(None);
    };
    for output in outputs {
        let mut calculate = output.parser();
        if output.data_len_bits() < 96 || calculate.read_num::<u32>(32)? != 0x46414354 {
            continue;
        }
        let body = TonCell::from_boc_base64(encoded)?;
        if let Some(id) = collection::registration(&body)? {
            let mut issue = body.parser();
            issue.seek_bits(32)?;
            ensure!(
                issue.read_num::<u64>(64)? == calculate.read_num::<u64>(64)?,
                "wrong registration request"
            );
            return Ok(Some((
                input["source"]
                    .as_str()
                    .context("missing registrar")?
                    .parse()?,
                id,
            )));
        }
    }
    Ok(None)
}

impl History {
    pub(crate) fn decode(self, collection: TonAddress) -> Result<Vec<Transaction>> {
        let mut page = Vec::new();
        for tx in self.transactions {
            // V3 omits finality on older history. Never consume a pending tail.
            if tx.emulated == Some(true) || tx.finality.is_some_and(|v| v != 2 && v != "finalized")
            {
                break;
            }
            ensure!(
                tx.account.parse::<TonAddress>()? == collection,
                "wrong history account"
            );
            let mut messages = Vec::new();
            for msg in tx.out_msgs {
                ensure!(
                    msg.source.parse::<TonAddress>()? == collection,
                    "wrong message source"
                );
                messages.push(TonCell::from_boc_base64(&msg.message_content.body)?);
            }
            let accepted =
                if tx.description.as_ref().and_then(|d| d["aborted"].as_bool()) == Some(false) {
                    accepted_registration(tx.in_msg.as_ref(), &messages)?
                } else {
                    None
                };
            page.push(Transaction {
                accepted,
                previous: Cursor {
                    lt: tx.prev_trans_lt.parse()?,
                    hash: tx.prev_trans_hash.parse()?,
                },
                current: Cursor {
                    lt: tx.lt.parse()?,
                    hash: tx.hash.parse()?,
                },
                messages,
            });
        }
        Ok(page)
    }
}

#[cfg(test)]
#[test]
fn v3_history_preserves_full_width_ids_and_stops_before_pending() -> Result<()> {
    // Synthetic mint Issued message and address produced by @ton/core with
    // protocol/drawing-item.mjs identity(), initializer = one byte (0x02).
    let address = TonAddress::new(0, [1; 32].into());
    let mut tx = serde_json::json!({
        "account":address.to_hex(), "lt":"1", "hash":TonHash::from([9;32]).to_base64(),
        "prev_trans_lt":"0", "prev_trans_hash":TonHash::ZERO.to_base64(), "finality":2,
        "out_msgs":[{"source":address.to_hex(), "message_content":{
            "body":"te6cckEBAgEAMwABWURPTkkAAAAAAAAAAaurq6urq6urq6urq6urq6urq6urq6urq6urq6urq6urwAEAAgI2ro+F"
        }}]
    });
    let first = tx.clone();
    tx["finality"] = 1.into();
    let history: History = serde_json::from_value(serde_json::json!({"transactions":[first,tx]}))?;
    let page = history.decode(address)?;
    assert_eq!(page.len(), 1);
    let id = collection::registration(&page[0].messages[0])?.unwrap();
    assert_eq!(id, DrawingId([0xab; 32].into()));
    let mut init = TonCell::builder();
    init.write_num(&2u8, 8)?;
    let init = init.build()?;
    let config = serde_json::json!({
        "network":"testnet","vimmersAddress":address.to_hex(),"collectionCodeHash":TonHash::ZERO.to_hex(),
        "initializer":init.to_boc_base64()?,
        "mintCode":{"initializer":init.hash()?.to_hex(),"item":TonHash::ZERO.to_hex()}
    });
    let collection = Collection::from_config(&config.to_string())?;
    assert_eq!(
        collection.item_address(id)?,
        "0:5271b000d7f2fcdbd33bc0482b1e0b9e95c88cf14e480cd16df1af579e197edb".parse()?
    );
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
impl Provider for Toncenter {
    async fn fingerprints(&mut self, addresses: &[TonAddress]) -> Result<Vec<Fingerprint>> {
        let mut params = vec![("include_boc", "false".to_string())];
        params.extend(addresses.iter().map(|a| ("address", a.to_hex())));
        let response: Accounts = self.get("accountStates", params)?;
        response
            .accounts
            .into_iter()
            .filter(|r| r.status == "active")
            .map(|row| row.fingerprint())
            .collect()
    }
    async fn accounts(&mut self, addresses: &[TonAddress]) -> Result<Vec<Account>> {
        let mut params = vec![("include_boc", "true".to_string())];
        params.extend(
            addresses
                .iter()
                .map(|address| ("address", address.to_hex())),
        );
        let response: Accounts = self.get("accountStates", params)?;
        Ok(response.active())
    }

    async fn history(&mut self, collection: TonAddress, after: Cursor) -> Result<Vec<Transaction>> {
        let start = after.lt.checked_add(1).context("invalid lt")?;
        let history: History = self.get(
            "transactions",
            vec![
                ("account", collection.to_hex()),
                ("start_lt", start.to_string()),
                ("sort", "asc".into()),
                ("limit", "100".into()),
            ],
        )?;
        history.decode(collection)
    }
}
