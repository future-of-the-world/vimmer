//! Follow each service's transaction chain. Never publish a partial rolling
//! window: the previous one stays readable while a replay catches up.
use super::*;
use serde::Serialize;
use ton_core::{traits::tlb::TLB, types::tlb_core::TLBCoins};

const DAY: u64 = 86400;
const SHARES: [&str; 8] = [
    "treasury",
    "collection",
    "controller",
    "validator",
    "workers",
    "pricing",
    "drawings",
    "names",
];

#[derive(Default, Deserialize, Serialize, Clone)]
struct Totals {
    registered: u64,
    admitted: u64,
    settled: u64,
    refunded: u64,
    declined: u64,
    #[serde(flatten)]
    amounts: BTreeMap<String, String>,
}

impl Totals {
    fn empty() -> Self {
        Self {
            amounts: SHARES
                .into_iter()
                .chain(["revenue", "refunds"])
                .map(|k| (k.into(), "0".into()))
                .collect(),
            ..Self::default()
        }
    }
    fn credit(&mut self, key: &str, value: u128) -> Result<()> {
        let v = self.amounts.get_mut(key).context("unknown amount")?;
        *v = v
            .parse::<u128>()?
            .checked_add(value)
            .context("amount overflow")?
            .to_string();
        Ok(())
    }
    fn add(&mut self, d: &Self) -> Result<()> {
        self.registered += d.registered;
        self.settled += d.settled;
        self.admitted += d.admitted;
        self.refunded += d.refunded;
        self.declined += d.declined;
        for (k, v) in &d.amounts {
            self.credit(k, v.parse()?)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Role {
    Collection,
    Controller,
    Pricing,
}
impl Role {
    fn key(self) -> &'static str {
        match self {
            Self::Collection => "collection",
            Self::Controller => "controller",
            Self::Pricing => "pricing",
        }
    }
}
const ROLES: [Role; 3] = [Role::Collection, Role::Controller, Role::Pricing];
#[derive(Serialize, Deserialize, Clone)]
struct Stream {
    role: Role,
    address: String,
    lt: String,
    hash: String,
}
#[derive(Serialize, Deserialize)]
struct Activity {
    streams: Vec<Stream>,
    totals: Totals,
    complete: bool,
    published: Option<Value>,
}
impl Activity {
    fn discover(&mut self, role: Role, addr: TonAddress) {
        let address = addr.to_hex();
        if !self.streams.iter().any(|s| s.address == address) {
            self.streams.push(Stream {
                role,
                address,
                lt: "0".into(),
                hash: TonHash::ZERO.to_hex(),
            });
        }
    }
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().with_context(|| format!("missing {key}"))
}
fn address(value: &Value) -> Result<TonAddress> {
    Ok(value.as_str().context("missing address")?.parse()?)
}
fn hash(value: &Value) -> Result<String> {
    Ok(value
        .as_str()
        .context("missing hash")?
        .parse::<TonHash>()?
        .to_hex())
}
fn message(m: &Value, op: u32) -> Result<Option<TonCell>> {
    if m.is_null() {
        return Ok(None);
    }
    let hint = &m["opcode"];
    if !hint.is_null() {
        let num = match hint.as_str() {
            Some(s) if s.starts_with("0x") => u32::from_str_radix(&s[2..], 16)?,
            Some(s) => s.parse()?,
            None => hint.as_u64().context("invalid opcode")?.try_into()?,
        };
        if num != op {
            return Ok(None);
        }
    }
    let cell = TonCell::from_boc_base64(field(&m["message_content"], "body")?)?;
    if cell.data_len_bits() >= 32 && cell.parser().read_num::<u32>(32)? == op {
        return Ok(Some(cell));
    }
    ensure!(hint.is_null(), "Inconsistent activity message");
    Ok(None)
}

fn classify(role: Role, tx: &Value, state: &mut Activity, pins: &Value) -> Result<Option<Totals>> {
    if tx["description"]["aborted"]
        .as_bool()
        .context("Incomplete activity transaction")?
    {
        return Ok(None);
    }
    let input = &tx["in_msg"];
    let out = tx["out_msgs"].as_array().context("missing messages")?;
    let before = &tx["account_state_before"];
    let after = &tx["account_state_after"];
    for edge in [before, after] {
        if edge["account_status"] == "active" {
            let actual = hash(&edge["code_hash"])?;
            ensure!(
                pins[role.key()]
                    .as_array()
                    .context("missing approval list")?
                    .iter()
                    .any(|v| *v == actual),
                "Unexpected historical code"
            );
        }
    }
    let mut event = Totals::empty();
    match role {
        Role::Collection => {
            if let Some(c) = message(input, 0x4354524c)? {
                let mut p = c.parser();
                p.seek_bits(32)?;
                state.discover(Role::Controller, TonAddress::read(&mut p)?);
            }
            if let Some(c) = message(input, 0x47524345)? {
                let mut p = c.parser();
                p.seek_bits(96)?;
                TonAddress::read(&mut p)?;
                state.discover(Role::Controller, TonAddress::read(&mut p)?);
            }
            for m in out {
                if let Some(c) = message(m, 0x444f4e49)? {
                    let mut p = c.parser();
                    p.seek_bits(352)?;
                    if p.read_bit()? {
                        let mut pages = p.read_next_ref()?.parser();
                        TonAddress::read(&mut pages)?;
                        TonAddress::read(&mut pages)?;
                        // Only the original issuance carries an owner.
                        if pages.lookup_bits(2)? != 0 {
                            TonAddress::read(&mut pages)?;
                            event.registered += 1;
                        }
                    }
                }
            }
        }
        Role::Controller => {
            if let Some(c) = message(input, 0x50524953)? {
                let mut p = c.parser();
                p.seek_bits(32)?;
                state.discover(Role::Pricing, TonAddress::read(&mut p)?);
            }
            for m in out {
                if message(m, 0x43484b21)?.is_some() {
                    event.admitted = 1;
                    state.discover(Role::Pricing, address(&input["source"])?);
                }
                if message(m, 0x52454a32)?.is_some() {
                    event.refunded += 1;
                    event.credit("refunds", field(m, "value")?.parse()?)?;
                }
            }
            if let Some(c) = message(input, 0x53504c54)? {
                let mut p = c.parser();
                p.seek_bits(96)?;
                let payer = TonAddress::read(&mut p)?;
                // At a block boundary compare data. Inside it, a replay
                // returns gas to the payer without distributing any shares.
                let known = [before, after]
                    .iter()
                    .all(|v| v["account_status"] == "active" && v["data_hash"].is_string());
                if known {
                    if hash(&before["data_hash"])? == hash(&after["data_hash"])? {
                        return Ok(None);
                    }
                } else {
                    let mut payout = false;
                    for m in out {
                        if !m["opcode"].is_null() || address(&m["destination"])? != payer {
                            payout = true;
                            break;
                        }
                    }
                    if !payout {
                        return Ok(None);
                    }
                }
                let mut split = p.read_next_ref()?.parser();
                for share in SHARES {
                    let n = TLBCoins::read(&mut split)?.to_u128();
                    event.credit(share, n)?;
                    event.credit("revenue", n)?;
                }
                split.ensure_empty()?;
                event.settled = 1;
                // A directory has no issuance traffic. Count completed sales
                // here rather than counting repeated registration replies.
                if pins["directory"] == true {
                    event.registered = 1;
                }
            }
        }
        Role::Pricing => {
            for m in out {
                if message(m, 0x4d464149)?.is_none() {
                    continue;
                }
                let dest = if input["bounced"] == true {
                    address(&input["source"])?
                } else if let Some(c) = message(input, 0x514d494e)? {
                    let mut p = c.parser();
                    p.seek_bits(160)?;
                    TonAddress::read(&mut p)?
                } else {
                    continue;
                };
                if state
                    .streams
                    .iter()
                    .any(|s| s.role == Role::Controller && s.address == dest.to_hex())
                {
                    event.declined = 1;
                }
                break;
            }
        }
    }
    Ok(
        (event.admitted + event.settled + event.registered + event.declined + event.refunded > 0)
            .then_some(event),
    )
}

async fn archive(io: Bindings, scope: String, report: Value, time: u64, pins: Value) -> Result<()> {
    let rows = io
        .query::<Value>(
            "SELECT revision,state FROM activity WHERE scope=?",
            json!([scope]),
        )
        .await?;
    let revision = rows
        .first()
        .and_then(|r| r["revision"].as_u64())
        .unwrap_or(0);
    let mut state = if revision == 0 {
        Activity {
            streams: vec![],
            totals: Totals::empty(),
            complete: false,
            published: None,
        }
    } else {
        serde_json::from_str(field(&rows[0], "state")?)?
    };
    if state
        .published
        .as_ref()
        .and_then(|v| v["through"].as_u64())
        .is_some_and(|t| t >= time)
    {
        return Ok(());
    }
    let root = address(&report["address"])?;
    let mut known = HashMap::new();
    for role in ROLES {
        let addr = if role == Role::Collection {
            root
        } else {
            address(&report[role.key()])?
        };
        state.discover(role, addr);
        known.insert(addr.to_hex(), report["health"][role.key()].clone());
    }
    let mut days = BTreeMap::<u64, Totals>::new();
    state.complete = true;
    for role in ROLES {
        for i in 0..state.streams.len() {
            let mut stream = state.streams[i].clone();
            if stream.role != role {
                continue;
            }
            let key = &stream.address;
            let info = if let Some(row) = known.get(key) {
                row.clone()
            } else {
                let old: Value = serde_json::from_str(
                    &io.call("historical", json!([key, role, stream.lt == "0"]))
                        .await?,
                )?;
                if role == Role::Controller && stream.lt == "0" {
                    ensure!(
                        address(&old["collection"])? == root,
                        "Wrong historical Collection"
                    );
                    state.discover(Role::Pricing, address(&old["pricing"])?);
                }
                old
            };
            ensure!(info["status"] == "active", "Inactive monitoring route");
            let head = field(&info, "lastTransactionLt")?.parse::<u64>()?;
            let mut lt = stream.lt.parse::<u64>()?;
            ensure!(lt <= head, "Activity head regressed");
            if lt == head {
                ensure!(info["lastHash"] == stream.hash, "Activity head mismatch");
            }
            // One busy controller must never consume the pricing stream's budget.
            let mut pages = 0;
            while lt < head {
                if pages >= 4 || days.len() >= 250 {
                    state.complete = false;
                    break;
                }
                pages += 1;
                let page: Value = serde_json::from_str(
                    &io.call("transactions", json!([key, stream.lt, 256]))
                        .await?,
                )?;
                let txs = page["transactions"]
                    .as_array()
                    .context("Invalid transaction page")?;
                ensure!(txs.len() <= 256, "Invalid transaction page");
                let start = lt;
                let mut verified = Vec::new();
                for tx in txs {
                    if tx["emulated"] == true
                        || (!tx["finality"].is_null()
                            && tx["finality"] != 2
                            && tx["finality"] != "finalized")
                    {
                        break;
                    }
                    let next = field(tx, "lt")?.parse::<u64>()?;
                    let now = tx["now"].as_u64().context("missing timestamp")?;
                    ensure!(
                        address(&tx["account"])?.to_hex() == *key
                            && tx["prev_trans_lt"] == stream.lt
                            && hash(&tx["prev_trans_hash"])? == stream.hash
                            && next > lt,
                        "Incomplete transaction history"
                    );
                    ensure!(next <= head && now <= time, "Inconsistent activity head");
                    if let Some(event) = classify(role, tx, &mut state, &pins)? {
                        days.entry(now - now % DAY)
                            .or_insert_with(Totals::empty)
                            .add(&event)?;
                        state.totals.add(&event)?;
                    }
                    if role != Role::Collection && tx["description"]["aborted"] == false {
                        verified.push(tx);
                    }
                    lt = next;
                    stream.lt = lt.to_string();
                    stream.hash = hash(&tx["hash"])?;
                    if lt == head {
                        break;
                    }
                }
                if lt == head {
                    ensure!(info["lastHash"] == stream.hash, "Activity head mismatch");
                }
                // Persist idempotently before the independent monitoring cursor advances.
                if !verified.is_empty() {
                    io.call("payments", json!([role, key, verified])).await?;
                }
                if lt == start {
                    state.complete = false;
                    break;
                }
            }
            state.streams[i] = stream;
        }
    }
    let mut writes = vec![json!([
        "INSERT OR IGNORE INTO activity VALUES(?,0,'{}')",
        [scope]
    ])];
    for (day, delta) in &mut days {
        let rows = io
            .query::<Value>(
                "SELECT totals FROM daily WHERE scope=? AND day=?",
                json!([scope, day]),
            )
            .await?;
        if let Some(row) = rows.first() {
            delta.add(&serde_json::from_str(field(row, "totals")?)?)?;
        }
        writes.push(json!([
            "INSERT INTO daily SELECT scope,?,? FROM activity WHERE scope=? AND revision=?
            ON CONFLICT(scope,day) DO UPDATE SET totals=excluded.totals",
            [day, serde_json::to_string(delta)?, scope, revision]
        ]));
    }
    if state.complete {
        let end = time - time % DAY;
        let start = end.saturating_sub(29 * DAY);
        for row in io
            .query::<Value>(
                "SELECT day,totals FROM daily WHERE scope=? AND day BETWEEN ? AND ?",
                json!([scope, start, end]),
            )
            .await?
        {
            let day = row["day"].as_u64().context("invalid day")?;
            days.entry(day)
                .or_insert(serde_json::from_str(field(&row, "totals")?)?);
        }
        let series=(0..30).map(|i|{
            let day=start+i*DAY;
            let d=days.remove(&day).unwrap_or_else(Totals::empty);
            json!({"day":day,"registered":d.registered,"settled":d.settled,"refunded":d.refunded,"revenue":d.amounts["revenue"]})
        }).collect::<Vec<_>>();
        state.published = Some(json!({"through":time,"totals":state.totals,"days":series}));
    }
    writes.push(json!([
        "UPDATE activity SET state=?,revision=revision+1 WHERE scope=? AND revision=?",
        [serde_json::to_string(&state)?, scope, revision]
    ]));
    io.call("commit", Value::Array(writes)).await?;
    Ok(())
}

#[wasm_bindgen]
pub async fn aggregate_activity(
    io: Bindings,
    scope: String,
    time: u32,
    report: String,
    pins: String,
) -> std::result::Result<(), JsValue> {
    let parse = |s: &str| serde_json::from_str::<Value>(s).map_err(|e| error(e.into()));
    archive(io, scope, parse(&report)?, time.into(), parse(&pins)?)
        .await
        .map_err(error)
}
