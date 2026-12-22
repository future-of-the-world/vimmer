//! Presentation-only public data. Neither signing nor authorization reads this file.
pub use crate::network::KeyWarning;
use crate::{Account, Gram, Network, ProviderIssue, Result, Status, Toncenter, WalletSummary};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Value<T> {
    pub value: T,
    pub updated: u64,
}

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
pub struct Entry {
    revision: u64,
    pub attempted: u64,
    pub balance: Option<Value<Gram>>,
    pub state: Option<Value<Status>>,
    pub quantum: Option<Value<bool>>,
    pub issue: Option<ProviderIssue>,
    pub warning: Option<KeyWarning>,
}

impl Entry {
    pub fn summary(&self) -> WalletSummary {
        WalletSummary {
            balance: self.balance.map(|v| v.value),
            state: self.state.map(|v| v.value),
            pq_keys_published: self.quantum.map(|v| v.value),
            issue: self.issue,
        }
    }

    fn merge(
        &mut self,
        summary: WalletSummary,
        warning: Option<KeyWarning>,
        revision: u64,
        now: u64,
    ) {
        self.revision = revision;
        // Ensure two attempts within a single clock tick remain distinguishable.
        let updated = now.max(self.attempted.saturating_add(1));
        self.attempted = updated;
        self.warning = warning;
        self.issue = summary.issue;
        if let Some(value) = summary.balance {
            self.balance = Some(Value { value, updated });
        }
        if let Some(value) = summary.state {
            self.state = Some(Value { value, updated });
        }
        if let Some(value) = summary.pq_keys_published {
            self.quantum = Some(Value { value, updated });
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cache {
    pub revision: u64,
    entries: BTreeMap<String, Entry>,
}

fn identity(account: &Account) -> String {
    format!("{}:{}", account.network.name(), account.address)
}

fn cache_path(vault: &Path) -> PathBuf {
    if vault.file_name().is_some_and(|n| n == "wallet.vault") {
        vault.with_file_name("wallet.cache")
    } else {
        vault.with_added_extension("cache")
    }
}

impl Cache {
    pub fn read(vault: &Path) -> Result<Self> {
        let path = cache_path(vault);
        match File::open(&path) {
            Ok(file) => serde_json::from_reader(file).map_err(|_| {
                format!("Invalid wallet cache at {path:?}. Move the cache aside and run `vimmer wallet --sync`.").into()
            }),
            Err(e) if e.kind()==std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Cannot read wallet cache {path:?}: {e}").into()),
        }
    }

    pub fn entry(&self, account: &Account) -> Entry {
        self.entries
            .get(&identity(account))
            .copied()
            .unwrap_or_default()
    }

    pub fn synchronize(vault: &Path, accounts: &[Account], observed: u64) -> Result<Self> {
        Self::update(vault, accounts, observed, Toncenter::refresh)
    }

    // Readers never lock. Workers serialize on a stable sidecar, then check
    // which addresses a concurrent worker already refreshed since our read.
    fn update(
        vault: &Path,
        accounts: &[Account],
        observed: u64,
        fetch: impl Fn(Network, &[Account]) -> (Vec<WalletSummary>, Option<KeyWarning>) + Sync,
    ) -> Result<Self> {
        let path = cache_path(vault);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_added_extension("lock"))?;
        lock.lock()?;
        let mut cache = Self::read(vault)?;
        let pending: Vec<_> = accounts
            .iter()
            .filter(|a| cache.entry(a).revision <= observed)
            .collect();
        if pending.is_empty() {
            return Ok(cache);
        }
        cache.revision = cache
            .revision
            .checked_add(1)
            .ok_or("Invalid wallet cache revision")?;
        std::thread::scope(|scope| -> Result<()> {
            let mut jobs = Vec::new();
            for network in [Network::Mainnet, Network::Testnet] {
                let group: Vec<_> = pending
                    .iter()
                    .copied()
                    .filter(|a| a.network == network)
                    .cloned()
                    .collect();
                if group.is_empty() {
                    continue;
                }
                let fetch = &fetch;
                jobs.push(scope.spawn(move || {
                    let (results, warning) = fetch(network, &group);
                    (group, results, warning, SystemTime::now())
                }));
            }
            for job in jobs {
                let (group, results, warning, time) = job
                    .join()
                    .map_err(|_| "Wallet synchronization worker stopped")?;
                let now = time.duration_since(UNIX_EPOCH)?.as_millis().try_into()?;
                for (account, row) in group.iter().zip(results) {
                    cache.entries.entry(identity(account)).or_default().merge(
                        row,
                        warning,
                        cache.revision,
                        now,
                    );
                }
            }
            Ok(())
        })?;
        let directory = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut temp, &cache)?;
        temp.as_file().sync_all()?;
        temp.persist(&path)?;
        Ok(cache)
    }
}
