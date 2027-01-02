//! Drawing collection synchronization. Only the single writer owns a provider;
//! applications read committed data through a separate, provider-free handle.
#[cfg(target_arch = "wasm32")]
mod cloudflare;
mod collection;
#[cfg(not(target_arch = "wasm32"))]
mod sqlite;
mod toncenter;

use anyhow::{Result, ensure};
use std::collections::{BTreeMap, HashMap};
use ton_core::{
    cell::{TonCell, TonHash},
    types::TonAddress,
};

pub use collection::Collection;
#[cfg(not(target_arch = "wasm32"))]
pub use sqlite::Sqlite;
#[cfg(not(target_arch = "wasm32"))]
pub use toncenter::Toncenter;

pub const INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
// Leave one account slot for the permanent collection, even on a full batch.
#[cfg(target_arch = "wasm32")]
const ITEMS: usize = 99;
#[cfg(not(target_arch = "wasm32"))]
const ITEMS: usize = 49;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DrawingId(pub TonHash);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub lt: u64,
    pub hash: TonHash,
}

pub struct Account {
    pub address: TonAddress,
    pub last: Cursor,
    pub code: TonCell,
    pub data: TonCell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub address: TonAddress,
    pub last: Cursor,
    pub code: TonHash,
    pub data: TonHash,
}

impl Fingerprint {
    fn matches(&self, account: &Account) -> Result<bool> {
        Ok(self.address == account.address
            && self.last == account.last
            && self.code == *account.code.hash()?
            && self.data == *account.data.hash()?)
    }
}

pub struct Transaction {
    // Successful inbound Issued followed by a matching Calculate on the
    // pinned Controller. Check the responsible registrar before publication.
    pub accepted: Option<(TonAddress, DrawingId)>,
    pub previous: Cursor,
    pub current: Cursor,
    pub messages: Vec<TonCell>,
}

#[allow(async_fn_in_trait)]
pub trait Provider {
    async fn fingerprints(&mut self, addresses: &[TonAddress]) -> Result<Vec<Fingerprint>>;
    async fn accounts(&mut self, addresses: &[TonAddress]) -> Result<Vec<Account>>;
    async fn history(&mut self, collection: TonAddress, after: Cursor) -> Result<Vec<Transaction>>;
}

#[derive(Debug)]
pub struct Drawing {
    // Cloudflare persists the exact verified code and data, not a re-encoding of VMA.
    #[cfg(target_arch = "wasm32")]
    pub(crate) recovery: TonCell,
    pub id: DrawingId,
    pub name: String,
    pub owner: TonAddress,
    pub bytes: Vec<u8>,
    pub last: Cursor,
    pub observed: u64,
}

#[derive(Debug)]
pub struct Status {
    pub synced: Cursor,
    pub head: Cursor,
    pub observed: Option<u64>,
    pub drawings: u64,
    pub pending: u64,
    pub stale: u64,
}

pub enum Lookup {
    Unknown,
    Pending,
    Available { drawing: Drawing, stale: bool },
}

pub trait Reader {
    fn status(&self) -> Result<Status>;
    fn drawing(&self, id: DrawingId) -> Result<Lookup>;
}

pub struct Plan {
    pub generation: u64,
    pub synced: Cursor,
    pub head: Cursor,
    pub items: Vec<DrawingId>,
    pub known: BTreeMap<DrawingId, Cursor>,
    pub pending: std::collections::BTreeSet<DrawingId>,
}

pub enum ItemUpdate {
    Current,
    Verified(Drawing),
    Unavailable,
}

pub struct Batch {
    pub generation: u64,
    pub observed: u64,
    pub synced: Cursor,
    pub head: Cursor,
    pub registrations: BTreeMap<DrawingId, u64>,
    pub results: Vec<(DrawingId, ItemUpdate)>,
}

pub trait Storage: Reader {
    fn hint(&self, id: DrawingId) -> Result<()>;
    fn plan(&self, limit: usize) -> Result<Plan>;
    /// Publish results, newly registered work and checkpoint together, only if
    /// the generation still matches. Never erase the last good drawing on a miss.
    fn commit(&mut self, batch: Batch) -> Result<()>;
}

impl Cursor {
    fn follows(self, earlier: Self) -> bool {
        self.lt > earlier.lt || self == earlier
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Engine<P, S> {
    collection: Collection,
    provider: P,
    storage: S,
}

#[cfg(not(target_arch = "wasm32"))]
impl<P: Provider, S: Storage> Engine<P, S> {
    pub fn new(collection: Collection, provider: P, storage: S) -> Self {
        Self {
            collection,
            provider,
            storage,
        }
    }

    pub fn reader(&self) -> &impl Reader {
        &self.storage
    }

    /// Queue a local mint attempt without polling or trusting its outcome.
    pub fn newly_minted(&self, id: DrawingId) -> Result<()> {
        self.storage.hint(id)
    }

    pub fn tick(&mut self, observed: u64) -> Result<()> {
        let plan = self.storage.plan(ITEMS)?;
        let batch = futures_lite::future::block_on(synchronize(
            &self.collection,
            &mut self.provider,
            plan,
            observed,
        ))?;
        self.storage.commit(batch)
    }
}

async fn synchronize(
    collection: &Collection,
    provider: &mut impl Provider,
    plan: Plan,
    observed: u64,
) -> Result<Batch> {
    let (root, code) = collection
        .directory
        .as_ref()
        .map(|r| (r.controller, r.code))
        .unwrap_or((collection.address, collection.code));
    let mut requested = HashMap::new();
    for id in plan.items {
        requested.insert(collection.item_address(id)?, id);
    }
    ensure!(
        requested.len() <= ITEMS && !requested.contains_key(&root),
        "invalid batch"
    );
    let mut addresses = vec![root];
    addresses.extend(requested.keys().copied());
    let mut states = HashMap::new();
    for state in provider.fingerprints(&addresses).await? {
        ensure!(
            addresses.contains(&state.address) && states.insert(state.address, state).is_none(),
            "unexpected or duplicate account"
        );
    }
    let root_state = states
        .remove(&root)
        .ok_or_else(|| anyhow::anyhow!("missing collection"))?;
    ensure!(root_state.code == code, "wrong collection code");
    let head = root_state.last;
    ensure!(
        head.follows(plan.head),
        "collection head regressed or changed"
    );
    let mut synced = plan.synced;
    let mut registrations = BTreeMap::new();
    if synced != head {
        // A history page may already contain transactions newer than the
        // observed account. Never advance past this batch's anchor.
        for tx in provider.history(root, synced).await? {
            ensure!(
                tx.previous == synced && tx.current.lt > synced.lt && head.follows(tx.current),
                "inconsistent collection history"
            );
            if let Some(directory) = &collection.directory {
                if let Some((source, id)) = tx.accepted {
                    ensure!(source == directory.issuer(id), "wrong drawing registrar");
                    registrations.entry(id).or_insert(tx.current.lt);
                }
            } else {
                for message in tx.messages {
                    if let Some(id) = collection::registration(&message)? {
                        registrations.entry(id).or_insert(tx.current.lt);
                    }
                }
            }
            synced = tx.current;
            if synced == head {
                break;
            }
        }
    }
    // A transaction cursor names the entire account state. Only a cursor
    // committed after validating the Item can suppress a full read. Never
    // mix the owner from one provider observation with another one's cursor.
    let mut results = Vec::new();
    let mut changed = HashMap::new();
    for (address, id) in requested {
        let prior = plan.known.get(&id);
        let Some(state) = states
            .remove(&address)
            .filter(|s| s.code == collection.item && prior.is_none_or(|p| s.last.follows(*p)))
        else {
            results.push((id, ItemUpdate::Unavailable));
            continue;
        };
        if prior == Some(&state.last) {
            results.push((id, ItemUpdate::Current));
        } else if prior.is_some() || registrations.contains_key(&id) || plan.pending.contains(&id) {
            changed.insert(address, (id, state));
        } else {
            results.push((id, ItemUpdate::Unavailable));
        }
    }
    let mut fetch: Vec<_> = changed.keys().copied().collect();
    // Check the actual collection code on bootstrap and whenever it advances.
    let mut check_root = plan.head == Cursor::default() || plan.head != head;
    if check_root {
        fetch.push(root);
    }
    if !fetch.is_empty() {
        // Worker responses are size-bounded. Native providers retain their smaller window.
        let window = if cfg!(target_arch = "wasm32") { 32 } else { 8 };
        for group in fetch.chunks(window) {
            for account in provider.accounts(group).await? {
                if account.address == root {
                    ensure!(
                        check_root && root_state.matches(&account)?,
                        "collection changed during read"
                    );
                    check_root = false;
                    continue;
                }
                let (id, state) = changed
                    .remove(&account.address)
                    .ok_or_else(|| anyhow::anyhow!("unexpected or duplicate item"))?;
                let update = if state.matches(&account)? {
                    collection
                        .decode(id, account, observed)
                        .map(ItemUpdate::Verified)
                        .unwrap_or(ItemUpdate::Unavailable)
                } else {
                    ItemUpdate::Unavailable
                };
                results.push((id, update));
            }
        }
        ensure!(!check_root, "missing collection body");
        results.extend(
            changed
                .into_values()
                .map(|(id, _)| (id, ItemUpdate::Unavailable)),
        );
    }
    Ok(Batch {
        generation: plan.generation,
        observed,
        synced,
        head,
        registrations,
        results,
    })
}

#[cfg(test)]
mod tests;
