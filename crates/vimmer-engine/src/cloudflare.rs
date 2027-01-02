//! The object owns the writer. Only fetch, D1 bindings and TON protocol
//! decoding cross the Worker boundary; the scheduler never runs on a read.
use super::*;
mod activity;
mod health;
mod live;
mod payments;
mod reads;
mod settlement;
use anyhow::Context;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use ton_core::traits::tlb::TLB;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    pub type Bindings;
    #[wasm_bindgen(method, catch)]
    async fn invoke(
        this: &Bindings,
        operation: &str,
        arguments: String,
    ) -> std::result::Result<JsValue, JsValue>;
}

impl Bindings {
    async fn call(&self, operation: &str, args: Value) -> Result<String> {
        self.invoke(operation, args.to_string())
            .await
            .map_err(|e| anyhow::anyhow!("{operation}: {e:?}"))?
            .as_string()
            .context("invalid Worker response")
    }
    async fn query<T: serde::de::DeserializeOwned>(
        &self,
        sql: &str,
        params: Value,
    ) -> Result<Vec<T>> {
        Ok(serde_json::from_str(
            &self.call("query", json!([sql, params])).await?,
        )?)
    }
}

impl Provider for live::Observation<'_> {
    async fn fingerprints(&mut self, addresses: &[TonAddress]) -> Result<Vec<Fingerprint>> {
        self.fetch(addresses).await
    }
    async fn accounts(&mut self, addresses: &[TonAddress]) -> Result<Vec<Account>> {
        let fields: Vec<_> = addresses.iter().map(|a| a.to_hex()).collect();
        let raw = self.io.call("accounts", json!(fields)).await?;
        Ok(serde_json::from_str::<toncenter::Accounts>(&raw)?.active())
    }
    async fn history(&mut self, root: TonAddress, after: Cursor) -> Result<Vec<Transaction>> {
        let start = after.lt.checked_add(1).context("invalid history cursor")?;
        let data = self
            .io
            .call("history", json!([root.to_hex(), start.to_string()]))
            .await?;
        serde_json::from_str::<toncenter::History>(&data)?.decode(root)
    }
}

#[derive(Deserialize)]
struct Checkpoint {
    collection: String,
    pins: String,
    lt: String,
    hash: String,
    head_lt: String,
    head_hash: String,
    observed: u64,
    rotation: Option<String>,
    started: Option<u64>,
    covered_since: Option<u64>,
}
#[derive(Deserialize)]
struct StringRow {
    id: String,
}
#[derive(Deserialize)]
struct Item {
    id: String,
    lt: Option<String>,
    hash: Option<String>,
    stale: u8,
    #[serde(default)]
    unarchived: u8,
}

fn cursor(lt: &str, hash: &str) -> Result<Cursor> {
    Ok(Cursor {
        lt: lt.parse()?,
        hash: hash.parse()?,
    })
}

async fn update(
    io: &mut Bindings,
    config: &str,
    observed: u64,
    after: &str,
    hints: &str,
) -> Result<String> {
    let options = serde_json::from_str::<Value>(config)?;
    let reconcile = options["reconcile"].as_bool().unwrap_or(true);
    let deferred = options["deferPublication"] == true;
    let collection = Collection::from_config(config)?;
    let pins = collection.scope()?;
    let scope = collection.identity();
    let checkpoint = io
        .query::<Checkpoint>(
            "SELECT c.*,s.cursor AS rotation,s.started,s.covered_since FROM collection_sync c
                LEFT JOIN ownership_sweep s USING(singleton) WHERE singleton=1",
            json!([]),
        )
        .await?
        .pop();
    let after = checkpoint
        .as_ref()
        .and_then(|row| row.rotation.as_deref())
        .unwrap_or(after);
    let mut started = checkpoint
        .as_ref()
        .and_then(|row| row.started)
        .unwrap_or(observed);
    let mut covered = checkpoint.as_ref().and_then(|row| row.covered_since);
    let (synced, head, last) = if let Some(row) = &checkpoint {
        ensure!(
            row.collection == scope && row.pins == pins,
            "wrong discovery database"
        );
        (
            cursor(&row.lt, &row.hash)?,
            cursor(&row.head_lt, &row.head_hash)?,
            row.observed,
        )
    } else {
        (Cursor::default(), Cursor::default(), 0)
    };
    let mut observation = live::Observation::load(io, &collection, observed).await?;
    let limit = ITEMS - observation.additional_accounts();
    // Reserve room for periodic refresh even during sustained mints. The
    // rotation position is committed with the batch, including after eviction.
    let mut previous = BTreeMap::new();
    let mut ids = Vec::new();
    // Give registrations discovered without a local notification priority
    // over older ownership refreshes, even if they sort behind the cursor.
    for row in io
        .query::<Item>(
            "SELECT id,lt,hash,stale FROM registered_items WHERE owner IS NULL AND NOT EXISTS (SELECT 1 FROM publishing p WHERE p.id=registered_items.id) ORDER BY id LIMIT ?",
            json!([if deferred { 32 } else { 8 }]),
        )
        .await?
    {
        let id = DrawingId(row.id.parse()?);
        ids.push(id);
        previous.insert(id, row);
    }
    let mut queued = std::collections::BTreeSet::new();
    for row in io.query::<Item>(
        "SELECT i.id,i.lt,i.hash,i.stale FROM owner_checks c JOIN registered_items i ON i.id=c.id ORDER BY requested LIMIT 32",
        json!([]),
    ).await? {
        let id = DrawingId(row.id.parse()?);
        queued.insert(id);
        if !ids.contains(&id) { ids.push(id); }
        previous.insert(id,row);
    }
    let hints = serde_json::from_str::<Vec<String>>(hints)?
        .into_iter()
        .take(24)
        .collect::<Vec<_>>();
    if !hints.is_empty() {
        let keys = vec!["?"; hints.len()].join(",");
        let registered = io
            .query::<StringRow>(
                &format!(
                    "SELECT id FROM registered_items WHERE owner IS NOT NULL AND id IN ({keys})"
                ),
                json!(hints),
            )
            .await?;
        for key in hints {
            if registered.iter().any(|r| r.id == key) {
                continue;
            }
            let id = DrawingId(key.parse()?);
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut next = String::new();
    if reconcile {
        let mut rows = io
            .query::<Item>(
                "SELECT id,lt,hash,stale,NOT EXISTS(SELECT 1 FROM item_rent r WHERE r.id=registered_items.id) AS unarchived FROM registered_items WHERE id>? ORDER BY id LIMIT ?",
                json!([after, limit]),
            )
            .await?;
        if rows.len() < limit && !after.is_empty() {
            rows.extend(
                io.query::<Item>(
                    "SELECT id,lt,hash,stale,NOT EXISTS(SELECT 1 FROM item_rent r WHERE r.id=registered_items.id) AS unarchived FROM registered_items WHERE id<=? ORDER BY id LIMIT ?",
                    json!([after, limit - rows.len()]),
                )
                .await?,
            );
        }
        for row in rows {
            let id = DrawingId(row.id.parse()?);
            if !ids.contains(&id) {
                ids.push(id);
            }
            // A wrap proves the previous pass covered every previously
            // registered item. Failed observations retain their stale bit.
            if row.id.as_str() <= after && (next.is_empty() || next.as_str() > after) {
                covered = Some(started);
                started = observed;
            }
            next = row.id.clone();
            previous.insert(id, row);
            if ids.len() >= limit {
                break;
            }
        }
    }
    let mut pending = std::collections::BTreeSet::new();
    let mut known = BTreeMap::new();
    for (&id, row) in &previous {
        if row.unarchived != 0 {
            pending.insert(id);
        } else if let Some((lt, hash)) = row.lt.as_deref().zip(row.hash.as_deref()) {
            known.insert(id, cursor(lt, hash)?);
        } else {
            pending.insert(id);
        }
    }
    let plan = Plan {
        known,
        pending,
        generation: 0,
        synced,
        head,
        items: ids,
    };
    let batch = synchronize(&collection, &mut observation, plan, observed).await?;
    let mut writes = Vec::new();
    if !next.is_empty() {
        writes.push(json!([
            "INSERT OR REPLACE INTO ownership_sweep VALUES(1,?,?,?)",
            [next, started, covered]
        ]));
    }
    if deferred && !batch.registrations.is_empty() {
        let rows: Vec<_> = batch
            .registrations
            .iter()
            .map(|(id, lt)| json!([id.0.to_hex(), format!("{lt:020}")]))
            .collect();
        io.call("registrations",json!({"rows":rows,"through":batch.synced.lt.to_string(),"hash":batch.synced.hash.to_hex()})).await?;
    }
    for (id, lt) in &batch.registrations {
        writes.push(json!([
            "INSERT OR IGNORE INTO registered_items(id,registered_lt) VALUES(?,?)",
            [id.0.to_hex(), format!("{lt:020}")]
        ]));
    }
    for (id, result) in batch.results {
        let key = id.0.to_hex();
        let old = previous.get(&id);
        // Hints never authorize publication. Only contiguous, anchored
        // Collection transactions can create a registered_items row.
        if old.is_none() && !batch.registrations.contains_key(&id) {
            continue;
        }
        let fresh = old.is_some_and(|r| r.stale == 0);
        let d = match result {
            ItemUpdate::Current => {
                if !fresh {
                    writes.push(json!([
                        "UPDATE registered_items SET stale=0 WHERE id=?",
                        [key]
                    ]));
                }
                continue;
            }
            ItemUpdate::Unavailable => {
                if fresh && old.is_some_and(|r| r.lt.is_some()) {
                    writes.push(json!([
                        "UPDATE registered_items SET stale=1 WHERE id=?",
                        [key]
                    ]));
                }
                continue;
            }
            ItemUpdate::Verified(d) => d,
        };
        let lt = format!("{:020}", d.last.lt);
        let hash = d.last.hash.to_hex();
        // Backfill missing archives without accepting a stale index response.
        if let Some(old) = old.filter(|r| r.unarchived != 0)
            && let Some(prior) = old.lt.as_ref()
            && (prior > &lt || (prior == &lt && old.hash.as_ref() != Some(&hash)))
        {
            continue;
        }
        if deferred {
            // Only the engine may supply a publication. Retain the exact verified state
            // and bind each new owner to the same transaction and immutable artwork.
            io.call("stage", json!({
                "id":key,"lt":lt,"hash":hash,"owner":d.owner.to_hex(),
                "address":collection.item_address(id)?.to_hex(),"name":d.name,
                "art":if old.is_none_or(|r|r.lt.is_none()) {Some(STANDARD.encode(&d.bytes))} else {None},
                "state":d.recovery.hash()?.to_hex(),"boc":d.recovery.to_boc_base64()?
            })).await?;
            continue;
        }
        if old.is_none_or(|r| r.lt.is_none()) {
            // Neither metadata nor the checkpoint can become visible before both files exist.
            io.call("publish", json!([key, STANDARD.encode(&d.bytes)]))
                .await?;
        }
        let state = d.recovery.hash()?.to_hex();
        io.call("backup", json!([state, d.recovery.to_boc_base64()?]))
            .await?;
        writes.push(json!([
            "INSERT INTO item_rent(id,lt,state) VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET lt=excluded.lt,state=excluded.state,review=0,amount=NULL,status='pending' WHERE excluded.lt>item_rent.lt",
            [key,lt,state]
        ]));
        writes.push(json!([
            "UPDATE registered_items SET name=?,owner=?,address=?,lt=?,hash=?,stale=0
             WHERE id=? AND (lt IS NULL OR lt<=?)",
            [
                d.name,
                d.owner.to_hex(),
                collection.item_address(id)?.to_hex(),
                lt,
                hash,
                key,
                lt
            ]
        ]));
    }
    for id in queued {
        writes.push(json!(["DELETE FROM owner_checks WHERE id=? AND lt <= (SELECT lt FROM registered_items WHERE id=? AND stale=0)", [id.0.to_hex(),id.0.to_hex()]]));
    }
    // A failed supplementary read must not stop drawing discovery or
    // attach a new timestamp to the last complete status.
    let live = observation.prepare().await;
    if !writes.is_empty()
        || synced != batch.synced
        || head != batch.head
        || observed.saturating_sub(last) >= 60
    {
        writes.push(json!([
            "INSERT OR REPLACE INTO collection_sync(singleton,collection,pins,lt,hash,head_lt,head_hash,observed)
             VALUES(1,?,?,?,?,?,?,?)",
            [scope,pins,batch.synced.lt.to_string(),batch.synced.hash.to_hex(),
             batch.head.lt.to_string(),batch.head.hash.to_hex(),observed]
        ]));
    }
    let publish = live.is_ok();
    match live {
        Ok(statement) => writes.push(statement),
        Err(error) => {
            io.call("warning", json!(error.to_string())).await?;
        }
    }
    if deferred || !writes.is_empty() {
        io.call("commit", Value::Array(writes)).await?;
    }
    if publish {
        observation.history().await?;
    }
    Ok(next)
}

fn error(e: anyhow::Error) -> JsValue {
    JsValue::from_str(&format!("{e:#}"))
}

#[wasm_bindgen]
pub async fn synchronize_collection(
    mut io: Bindings,
    config: String,
    now: u32,
    after: String,
    hints: String,
) -> std::result::Result<String, JsValue> {
    update(&mut io, &config, now.into(), &after, &hints)
        .await
        .map_err(error)
}

#[wasm_bindgen]
pub fn interval_ms() -> u32 {
    INTERVAL.as_millis() as u32
}
