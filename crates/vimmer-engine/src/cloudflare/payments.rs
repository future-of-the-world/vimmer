//! Wallet transactions are newest first. Only a later receipt addressed to
//! this payer, from the correct service, can settle an outgoing tagged quote.
use super::*;
use ton::block_tlb::{CommonMsgInfo, Msg, Tx};
use ton_core::traits::tlb::TLB;

const QUOTE: u32 = 0x514d494e;

fn payment(wallet: TonAddress, msg: &Msg, now: u32) -> Result<Value> {
    let CommonMsgInfo::Int(info) = &msg.info else {
        anyhow::bail!("not internal")
    };
    ensure!(
        !info.bounced && TonAddress::try_from(msg.src())? == wallet,
        "not sent"
    );
    let mut body = msg.body.parser();
    ensure!(body.read_num::<u32>(32)? == QUOTE, "not a quote");
    let token = body.read_num::<u128>(128)?;
    ensure!(token != 0, "untagged");
    let controller = TonAddress::read(&mut body)?;
    let route = body.read_num::<u64>(64)?;
    let revision = body.read_num::<u64>(64)?;
    let mut draft = body.read_next_ref()?.parser();
    let template = if draft.data_bits_left()? == 256 {
        Some(TonHash::read(&mut draft)?.to_hex())
    } else {
        None
    };
    let label = draft.read_next_ref()?;
    let bits = label.data_len_bits();
    ensure!(
        bits <= 512 && bits.is_multiple_of(8) && label.refs().is_empty(),
        "invalid name"
    );
    let handle = String::from_utf8(label.parser().read_bits(bits)?)?;
    ensure!(reads::valid_name(&handle), "invalid name");
    let mut art = draft.read_next_ref()?.parser();
    let id = TonHash::read(&mut art)?;
    let bytes = collection::content(art.read_next_ref()?, vimmer_script::BROWSER_VMA_BYTES)?;
    art.ensure_empty()?;
    draft.ensure_empty()?;
    body.ensure_empty()?;
    ensure!(
        vimmer_script::drawing_id(&bytes).map_err(anyhow::Error::msg)? == *id.as_slice_sized(),
        "wrong geometry"
    );
    Ok(
        json!({"payer":wallet.to_hex(),"id":id.to_hex(),"handle":handle,"controller":controller.to_hex(),
        "pricing":TonAddress::try_from(msg.dst())?.to_hex(),"token":format!("{token:x}"),
        "bytes":STANDARD.encode(bytes),"amount":info.value.coins.to_u128().to_string(),"validUntil":u64::from(now)+300,
        "wire":{"route":route.to_string(),"revision":revision.to_string(),"template":template,"hash":msg.body.hash()?.to_hex()}}),
    )
}

fn receipt(wallet: TonAddress, msg: &Msg) -> Result<Value> {
    let CommonMsgInfo::Int(info) = &msg.info else {
        anyhow::bail!("not internal")
    };
    ensure!(TonAddress::try_from(msg.dst())? == wallet, "wrong wallet");
    let mut body = msg.body.parser();
    let op = body.read_num::<u32>(32)?;
    let mut result = json!({"from":TonAddress::try_from(msg.src())?.to_hex(),"value":info.value.coins.to_u128().to_string()});
    let state = match (info.bounced, op, body.data_bits_left()?) {
        (true, 0xffffffff, 160..) if body.read_num::<u32>(32)? == QUOTE => "declined",
        (false, 0x52454a32, 160) => {
            result["code"] = json!(body.read_num::<u32>(32)?);
            "refunded"
        }
        (false, 0x4d464149, 128) => "declined",
        (false, 0x4d444f4e, 384) => "minted",
        _ => anyhow::bail!("not a receipt"),
    };
    result["state"] = json!(state);
    result["token"] = json!(format!("{:x}", body.read_num::<u128>(128)?));
    if state == "minted" {
        result["id"] = json!(TonHash::read(&mut body)?.to_hex());
    }
    Ok(result)
}

#[derive(Deserialize)]
struct Row {
    data: String,
}

fn page(payer: &str, input: &str) -> Result<Value> {
    let wallet = payer.parse::<TonAddress>()?;
    let rows: Vec<Row> = serde_json::from_str(input).context("Invalid wallet transaction")?;
    ensure!(rows.len() <= 32, "invalid wallet page");
    let mut txs = Vec::new();
    for row in rows {
        ensure!(row.data.len() <= 2_000_000, "Invalid wallet transaction");
        let root = TonCell::from_boc_base64(&row.data)?;
        let tx = Tx::from_cell(&root)?;
        ensure!(tx.account_addr == wallet.hash, "Wrong wallet history");
        txs.push((tx, *root.hash()?));
    }
    txs.sort_by_key(|(tx, _)| std::cmp::Reverse(tx.lt));
    let mut events = Vec::new();
    let mut next = None;
    for (tx, hash) in txs {
        ensure!(
            next.is_none_or(|cursor| cursor == (tx.lt, hash)),
            "Incomplete wallet history"
        );
        // Other applications can use any opcode. Malformed or unrelated
        // messages are not evidence of a Vimmer payment.
        let sent = tx
            .msgs
            .out_msgs
            .iter()
            .filter_map(|m| payment(wallet, m, tx.now).ok())
            .collect::<Vec<_>>();
        let received = tx
            .msgs
            .in_msg
            .as_ref()
            .and_then(|m| receipt(wallet, m).ok());
        events.push(
            json!({"lt":tx.lt.to_string(),"hash":hash.to_hex(),"previous":tx.prev_tx_lt.to_string(),
            "previousHash":tx.prev_tx_hash.to_hex(),"sent":sent,"received":received}),
        );
        next = Some((tx.prev_tx_lt, tx.prev_tx_hash));
    }
    Ok(Value::Array(events))
}

#[wasm_bindgen]
pub fn wallet_page(payer: &str, input: &str) -> std::result::Result<String, JsValue> {
    page(payer, input).map(|v| v.to_string()).map_err(error)
}

#[wasm_bindgen]
pub fn wallet_mints(input: &str) -> std::result::Result<String, JsValue> {
    let events: Vec<Value> = serde_json::from_str(input).map_err(|e| error(e.into()))?;
    let mut receipts = HashMap::new();
    let mut attempts = Vec::new();
    for event in &events {
        for sent in event["sent"].as_array().into_iter().flatten() {
            let mut attempt = sent.clone();
            for service in ["controller", "pricing"] {
                let key = (sent[service].as_str(), sent["token"].as_str());
                if let Some(&outcome) = receipts.get(&key) {
                    let outcome: &Value = outcome;
                    if (outcome["state"] == "declined") == (service == "pricing")
                        && (outcome["id"].is_null() || outcome["id"] == sent["id"])
                    {
                        attempt["outcome"] = outcome.clone();
                        break;
                    }
                }
            }
            attempts.push(attempt);
        }
        let r = &event["received"];
        if !r.is_null() {
            receipts.insert((r["from"].as_str(), r["token"].as_str()), r);
        }
    }
    Ok(Value::Array(attempts).to_string())
}
