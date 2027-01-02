//! A service account and a drawing share the same accountStates request.
//! V3 omits storage statistics and undeployed workers. Supplement changes
//! from shard cells at one pinned block, never from a Status page request.
use super::*;
use crate::collection::Network;
use ton_core::{traits::tlb::TLB, types::tlb_core::TLBCoins};

#[derive(Deserialize)]
struct Saved {
    seqno: u64,
    reference: u64,
    data: String,
}

pub(super) struct Observation<'a> {
    pub io: &'a Bindings,
    collection: &'a Collection,
    now: u64,
    previous: Value,
    services: Vec<TonAddress>,
    seen: HashMap<TonAddress, Value>,
    reference: u64,
    seqno: u64,
    archive: bool,
    snapshot: Value,
}

fn address(value: &Value) -> Result<TonAddress> {
    Ok(value.as_str().context("missing service address")?.parse()?)
}

impl<'a> Observation<'a> {
    pub async fn load(io: &'a Bindings, collection: &'a Collection, now: u64) -> Result<Self> {
        let saved = io
            .query::<Saved>(
                "SELECT seqno,reference,data FROM live_status WHERE collection=?",
                json!([collection.identity()]),
            )
            .await?
            .pop();
        let (previous, seqno, reference) = match saved {
            Some(row) => (
                serde_json::from_str::<Value>(&row.data)?,
                row.seqno,
                row.reference,
            ),
            None => (Value::Null, 0, 0),
        };
        let mut previous = previous;
        // Rehydrate legacy snapshots that predate the storage term.
        if previous["years"].is_null() && previous["health"]["pricing"].is_object() {
            previous["health"]["pricing"] = Value::Null;
        }
        let mut services = Vec::new();
        if collection.directory.is_some() {
            services.push(collection.address);
        }
        for role in ["controller", "pricing", "validator"] {
            if !(collection.directory.is_some() && role == "controller")
                && !previous[role].is_null()
            {
                services.push(address(&previous[role])?);
            }
        }
        if let Some(workers) = previous["workers"].as_array() {
            ensure!(workers.len() <= 3, "invalid worker count");
            for worker in workers {
                services.push(address(&worker["address"])?);
            }
        }
        Ok(Self {
            io,
            collection,
            now,
            previous,
            services,
            seen: HashMap::new(),
            seqno,
            reference,
            archive: now / 900 > reference / 900,
            snapshot: Value::Null,
        })
    }

    pub fn additional_accounts(&self) -> usize {
        self.services.len()
    }

    pub async fn fetch(&mut self, addresses: &[TonAddress]) -> Result<Vec<Fingerprint>> {
        let fields = addresses
            .iter()
            .chain(&self.services)
            .map(|a| a.to_hex())
            .collect::<Vec<_>>();
        ensure!(fields.len() <= ITEMS + 1, "oversized account batch");
        let raw = self.io.call("fingerprints", json!(fields)).await?;
        let response: toncenter::Accounts = serde_json::from_str(&raw)?;
        let mut active = Vec::new();
        for row in response.accounts {
            let key = row.address.parse()?;
            let source = self
                .collection
                .directory
                .as_ref()
                .map_or(self.collection.address, |d| d.controller);
            if key != source && !self.services.contains(&key) {
                if row.status == "active" {
                    active.push(row.fingerprint()?);
                }
                continue;
            }
            let mut identity = json!({"status":row.status,"balanceNano":row.balance});
            if row.status == "active" {
                let state = row.fingerprint()?;
                identity["hash"] = json!(state.code.to_hex());
                identity["lastTransactionLt"] = json!(state.last.lt.to_string());
                identity["lastHash"] = json!(state.last.hash.to_hex());
                if key == source {
                    active.push(state);
                }
            }
            ensure!(
                self.seen.insert(key, identity).is_none(),
                "duplicate service account"
            );
        }
        Ok(active)
    }

    fn format(&self, a: TonAddress) -> String {
        a.to_base64(
            matches!(self.collection.network, Network::Mainnet),
            false,
            true,
        )
    }

    async fn read(&self, op: &str, args: Value) -> Result<Value> {
        Ok(serde_json::from_str(&self.io.call(op, args).await?)?)
    }

    // Only reuse a measurement while the same address, implementation,
    // transaction and balance are present. An omitted active account needs
    // confirmation; omission by itself is not evidence of deletion.
    async fn measure(
        &self,
        role: &str,
        key: TonAddress,
        prior: &Value,
        worker: Value,
    ) -> Result<(Value, Option<TonCell>)> {
        let current = self.seen.get(&key);
        let same = match current {
            Some(fields) => fields
                .as_object()
                .unwrap()
                .iter()
                .all(|(k, v)| prior[k] == *v),
            None => prior["status"] == "missing" && self.services.contains(&key),
        };
        if same {
            let health = if self.archive && prior["status"] == "active" {
                self.read("reprice", json!([role, prior])).await?
            } else {
                prior.clone()
            };
            return Ok((health, None));
        }
        let mut sample = self
            .read("measure", json!([role, key.to_hex(), worker]))
            .await?;
        let health = sample["health"].take();
        if let Some(fields) = current {
            ensure!(
                fields
                    .as_object()
                    .unwrap()
                    .iter()
                    .all(|(k, v)| health[k] == *v),
                "{role} index and shard state disagree"
            );
        }
        if health["status"] != "active" {
            return Ok((health, None));
        }
        if prior["status"] == "active" {
            let parse = |h: &Value| {
                cursor(
                    h["lastTransactionLt"]
                        .as_str()
                        .context("missing service lt")?,
                    h["lastHash"].as_str().context("missing service hash")?,
                )
            };
            ensure!(
                parse(&health)?.follows(parse(prior)?),
                "service head regressed"
            );
        }
        let data =
            TonCell::from_boc_base64(sample["data"].as_str().context("missing service data")?)?;
        Ok((health, Some(data)))
    }

    async fn route(&self) -> Result<Value> {
        let mut data = self.previous.clone();
        if data.is_null() {
            data = json!({"health":{}});
        }
        let root = self.collection.address;
        let (health, registry) = self
            .measure(
                "collection",
                root,
                &data["health"]["collection"],
                Value::Null,
            )
            .await?;
        data["health"]["collection"] = health;
        let controller = if let Some(dir) = &self.collection.directory {
            ensure!(
                data["health"]["collection"]["hash"] == self.collection.code.to_hex(),
                "unexpected directory"
            );
            dir.controller
        } else if let Some(cell) = registry {
            let mut r = cell.parser();
            r.seek_bits(64)?;
            if r.read_bit()? {
                r.read_next_ref()?;
            }
            let mut settings = r.read_next_ref()?.parser();
            TonAddress::read(&mut settings)?; // admin
            TonAddress::read(&mut settings)?; // optional successor
            TonAddress::read(&mut settings)?
        } else {
            address(&data["controller"])?
        };
        let prior = if self.previous["controller"] == self.format(controller) {
            &self.previous["health"]["controller"]
        } else {
            &Value::Null
        };
        let (health, issuer) = self
            .measure("controller", controller, prior, Value::Null)
            .await?;
        data["controller"] = json!(self.format(controller));
        data["health"]["controller"] = health;
        if data["health"]["controller"]["status"] != "active" {
            return Ok(
                json!({"controller":data["controller"],"health":{"collection":data["health"]["collection"],"controller":data["health"]["controller"]}}),
            );
        }
        if let Some(cell) = issuer {
            let mut c = cell.parser();
            ensure!(
                TonAddress::read(&mut c)? == root,
                "controller for another collection"
            );
            let mut terms = c.read_next_ref()?.parser();
            TonAddress::read(&mut terms)?;
            data["pricing"] = json!(self.format(TonAddress::read(&mut terms)?));
            data["validator"] = json!(self.format(TonAddress::read(&mut terms)?));
            data["route"] = json!(terms.read_num::<u64>(64)?.to_string());
            c.seek_bits(64)?;
            TLBCoins::read(&mut c)?;
            c.read_bit()?; // requests dictionary
            data["draining"] = json!(c.read_bit()?);
        }
        for role in ["pricing", "validator"] {
            let target = address(&data[role])?;
            let prior = if self.previous[role] == data[role] {
                &self.previous["health"][role]
            } else {
                &Value::Null
            };
            let (health, changed) = self.measure(role, target, prior, Value::Null).await?;
            data["health"][role] = health;
            if role == "pricing" {
                if let Some(cell) = changed {
                    let mut p = cell.parser();
                    TonAddress::read(&mut p)?;
                    TonAddress::read(&mut p)?;
                    data["revision"] = json!(p.read_num::<u64>(64)?.to_string());
                    data["mintFeeNano"] = json!(TLBCoins::read(&mut p)?.to_u128().to_string());
                    data["paused"] = json!(p.read_bit()?);
                    let mut funding = p.read_next_ref()?.parser();
                    for _ in 0..7 {
                        TLBCoins::read(&mut funding)?;
                    }
                    data["years"] = json!(funding.read_num::<u16>(16)?);
                    funding.ensure_empty()?;
                } else if data["health"][role]["status"] != "active" {
                    for field in ["revision", "mintFeeNano", "paused", "years"] {
                        data.as_object_mut().unwrap().remove(field);
                    }
                }
            } else if changed.is_some() {
                ensure!(
                    data["health"][role]["slot"] == 0,
                    "expected primary validator"
                );
                let mut pool = self.read("capacity", data[role].clone()).await?;
                for field in ["workers", "maxJobs", "cellBudget", "retired"] {
                    data[field] = pool
                        .get_mut(field)
                        .context("incomplete validator snapshot")?
                        .take();
                }
            } else if data["health"][role]["status"] != "active" {
                for field in ["workers", "maxJobs", "cellBudget", "retired"] {
                    data.as_object_mut().unwrap().remove(field);
                }
            } else if let Some(workers) = data["workers"].as_array_mut() {
                let primary = &self.previous["health"][role];
                for w in workers {
                    let binding =
                        json!({"parent":target.to_hex(),"slot":w["slot"],"hash":primary["hash"]});
                    w["health"] = self
                        .measure("validator", address(&w["address"])?, &w["health"], binding)
                        .await?
                        .0;
                }
            }
        }
        Ok(data)
    }

    pub async fn prepare(&mut self) -> Result<Value> {
        let mut data = self.route().await?;
        if self.archive || data != self.previous {
            let block = self.read("block", Value::Null).await?;
            let time = block["time"].as_u64().context("missing block time")?;
            let seqno = block["seqno"].as_u64().context("missing block number")?;
            ensure!(
                time.abs_diff(self.now) < 900 && seqno >= self.seqno,
                "stale status block"
            );
            self.reference = time;
            self.seqno = seqno;
            data["rate"] = block["rate"].clone();
        }
        if !self.archive && data == self.previous {
            return Ok(json!([
                "UPDATE live_status SET observed=? WHERE singleton=1 AND collection=?",
                [self.now, self.collection.identity()]
            ]));
        }
        self.snapshot = data;
        Ok(json!([
            "INSERT OR REPLACE INTO live_status(singleton,collection,observed,seqno,reference,data) VALUES(1,?,?,?,?,?)",
            [
                self.collection.identity(),
                self.now,
                self.seqno,
                self.reference,
                self.snapshot.to_string()
            ]
        ]))
    }

    pub async fn history(&self) -> Result<()> {
        if self.archive {
            self.io
                .call(
                    "archive",
                    json!([self.reference - self.reference % 900, self.snapshot]),
                )
                .await?;
        }
        Ok(())
    }
}
