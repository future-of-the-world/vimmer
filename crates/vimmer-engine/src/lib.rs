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

pub struct Transaction {
    pub previous: Cursor,
    pub current: Cursor,
    pub messages: Vec<TonCell>,
}

#[allow(async_fn_in_trait)]
pub trait Provider {
    async fn accounts(&mut self, addresses: &[TonAddress]) -> Result<Vec<Account>>;
    async fn history(&mut self, collection: TonAddress, after: Cursor) -> Result<Vec<Transaction>>;
}

#[derive(Debug)]
pub struct Drawing {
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
}

pub struct Batch {
    pub generation: u64,
    pub observed: u64,
    pub synced: Cursor,
    pub head: Cursor,
    pub registrations: BTreeMap<DrawingId, u64>,
    pub results: Vec<(DrawingId, Option<Drawing>)>,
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
    let root = collection.address;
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
    let mut accounts = HashMap::new();
    for account in provider.accounts(&addresses).await? {
        ensure!(
            addresses.contains(&account.address)
                && accounts.insert(account.address, account).is_none(),
            "unexpected or duplicate account"
        );
    }
    let root_state = accounts
        .remove(&root)
        .ok_or_else(|| anyhow::anyhow!("missing collection"))?;
    ensure!(
        root_state.code.hash()? == &collection.code,
        "wrong collection code"
    );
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
            for message in tx.messages {
                if let Some(id) = collection::registration(&message)? {
                    registrations.entry(id).or_insert(tx.current.lt);
                }
            }
            synced = tx.current;
            if synced == head {
                break;
            }
        }
    }
    let mut results = Vec::new();
    for (address, id) in requested {
        let drawing = accounts.remove(&address).and_then(|state| {
            collection
                .decode(id, state, observed)
                .map_err(|e| eprintln!("item {address}: {e}"))
                .ok()
        });
        results.push((id, drawing));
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
