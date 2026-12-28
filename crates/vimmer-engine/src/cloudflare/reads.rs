//! Public reads use the collection database only. Historical totals have
//! their own publication cursor and can be unavailable without hiding live state.
use super::*;
use serde::Serialize;

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    offset: Option<String>,
    owner: Option<String>,
    id: Option<String>,
    q: Option<String>,
    after: Option<String>,
    limit: Option<String>,
}

fn decimal(s: &str) -> Option<usize> {
    if s.len() > 9 || !s.bytes().all(|v| v.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}
fn key(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
pub(super) fn valid_name(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(Serialize, Deserialize)]
struct Listing {
    id: String,
    handle: String,
    name: String,
    address: String,
    owner: String,
    stale: u8,
    lt: Option<String>,
}

impl Page {
    fn filter(self, search: bool) -> Option<(String, Value, usize)> {
        if search {
            let q = self.q?.trim().to_ascii_lowercase();
            let after = self.after.map(|s| s.to_ascii_lowercase());
            let limit = decimal(self.limit.as_deref().unwrap_or("50"))?;
            if !valid_name(&q)
                || !(1..=100).contains(&limit)
                || after
                    .as_ref()
                    .is_some_and(|s| !valid_name(s) || !s.starts_with(&q))
            {
                return None;
            }
            // Do not treat underscores as wildcards. The column index uses NOCASE.
            let cmp = if after.is_some() { ">" } else { ">=" };
            let first = after.as_ref().unwrap_or(&q);
            return Some((
                format!("name {cmp} ? AND name < ? ORDER BY registered_items.name LIMIT ?"),
                json!([first, format!("{q}{{"), limit + 1]),
                limit,
            ));
        }
        let offset = decimal(self.offset.as_deref().unwrap_or("0"))?;
        let owner = self.owner.as_deref();
        if self.id.as_ref().is_some_and(|s| !key(s))
            || owner.is_some_and(|s| s.parse::<TonAddress>().is_err() || !s.contains(':'))
        {
            return None;
        }
        let (condition, args) = if let Some(id) = self.id {
            ("id=?", json!([id, 101, offset]))
        } else if let Some(owner) = owner {
            ("owner=?", json!([owner, 101, offset]))
        } else {
            ("1", json!([101, offset]))
        };
        Some((
            format!("{condition} ORDER BY registered_lt DESC,id LIMIT ? OFFSET ?"),
            args,
            100,
        ))
    }
}

#[derive(Deserialize)]
struct Live {
    observed: u64,
    seqno: u64,
    reference: u64,
    data: String,
    registered: u64,
    ready: u8,
}

async fn status(io: &Bindings, scope: &str) -> Result<Value> {
    let live = io
        .query::<Live>(
            "SELECT s.observed,s.seqno,s.reference,s.data,
        c.lt=c.head_lt AND c.hash=c.head_hash AND NOT EXISTS
          (SELECT 1 FROM registered_items WHERE owner IS NULL) AS ready,
        (SELECT count(*) FROM registered_items) AS registered
        FROM live_status s JOIN collection_sync c ON c.collection=s.collection
        WHERE s.singleton=1 AND s.collection=?",
            json!([scope]),
        )
        .await?
        .pop();
    let Some(row) = live else {
        return Ok(Value::Null);
    };
    let (network, collection) = scope.split_once(':').context("invalid collection scope")?;
    let snapshot: Value = serde_json::from_str(&row.data)?;
    let mut data = json!({"network":network,"collection":collection,"observed":row.observed,"seqno":row.seqno,
        "reference":row.reference,"snapshot":snapshot,"registered":row.registered,
        "discovery":if row.ready==1{"caught up at snapshot"}else{"catching up"}});
    if let Ok(rows) = io
        .call(
            "historyQuery",
            json!([
                "SELECT state FROM activity WHERE scope=? AND revision>0",
                [format!("engine:{scope}")]
            ]),
        )
        .await
    {
        let rows: Value = serde_json::from_str(&rows)?;
        if let Some(state) = rows[0]["state"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            && state["published"].is_object()
        {
            let complete = state["complete"] == true
                && state["published"]["through"]
                    .as_u64()
                    .is_some_and(|t| t >= row.reference);
            data["activity"] = state["published"].clone();
            data["activity"]["complete"] = json!(complete);
        }
    }
    Ok(data)
}

async fn read(io: &Bindings, scope: &str, path: &str, params: &str) -> Result<Value> {
    match path {
        "status" => status(io, scope).await,
        "artwork" => {
            let Ok(mut ids) = serde_json::from_str::<Vec<String>>(params) else {
                return Ok(json!(400));
            };
            if !(1..=25).contains(&ids.len()) || !ids.iter().all(|s| key(s)) {
                return Ok(json!(400));
            }
            let fields = vec!["?"; ids.len()].join(",");
            ids.push(scope.to_owned());
            #[derive(Deserialize)]
            struct Art {
                id: String,
                encoded: String,
            }
            let rows = io
                .query::<Art>(
                    &format!(
                        "SELECT a.id,a.encoded FROM artwork a JOIN registered_items i ON i.id=a.id
                WHERE a.id IN ({fields}) AND i.owner IS NOT NULL AND EXISTS
                (SELECT 1 FROM collection_sync WHERE collection=?)"
                    ),
                    json!(ids),
                )
                .await?;
            let mut result = serde_json::Map::new();
            for row in rows {
                result.insert(row.id, Value::String(row.encoded));
            }
            Ok(Value::Object(result))
        }
        "gallery" | "search" => {
            let Some((filter, args, limit)) = serde_json::from_str::<Page>(params)
                .ok()
                .and_then(|page| page.filter(path == "search"))
            else {
                return Ok(json!(400));
            };
            let checkpoint = io
                .query::<Value>(
                    "SELECT collection,covered_since FROM collection_sync LEFT JOIN ownership_sweep USING(singleton) WHERE singleton=1",
                    json!([]),
                )
                .await?;
            ensure!(
                checkpoint
                    .first()
                    .is_some_and(|row| row["collection"] == scope),
                "Collection unavailable"
            );
            let mut rows=io.query::<Listing>(&format!("SELECT id,name AS handle,lower(name) AS name,address,owner,stale,lt FROM registered_items WHERE owner IS NOT NULL AND {filter}"),args).await?;
            let more = rows.len() > limit;
            rows.truncate(limit);
            Ok(json!({"rows":rows,"more":more,"ownersCheckedSince":checkpoint[0]["covered_since"]}))
        }
        _ => Ok(json!(404)),
    }
}

#[wasm_bindgen]
pub async fn read_collection(
    io: Bindings,
    scope: String,
    path: String,
    params: String,
) -> std::result::Result<String, JsValue> {
    read(&io, &scope, &path, &params)
        .await
        .map(|v| v.to_string())
        .map_err(error)
}
