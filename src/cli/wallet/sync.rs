//! Cached wallet inspection only. Payment and registration paths use live RPC.
use super::{
    Account, Command, Network, Result, Vault,
    display::inset::{self, fields},
    operations, path, state_label,
};
use chrono::{DateTime, Utc};
use std::{
    env,
    io::{self, Write},
    path::Path,
    process::{Command as Process, Stdio},
};
use vimmer_wallet::{
    ProviderIssue, Status,
    cache::{Cache, Entry},
};

#[cfg(test)]
mod tests;

const WORKER: &str = "VIMMER_INTERNAL_WALLET_REFRESH";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum View {
    Overview,
    Info,
    Balance,
    Quantum,
}

impl View {
    // Freshness is specific to what is being displayed. A missing backup
    // flag, for example, does not invalidate a successful balance lookup.
    fn updated(self, entry: Entry) -> Option<u64> {
        let balance = entry.balance.map(|v| v.updated);
        let other = match self {
            Self::Info => entry.state.map(|v| v.updated),
            Self::Overview | Self::Quantum => entry.quantum.map(|v| v.updated),
            Self::Balance => return balance,
        };
        if self == Self::Quantum {
            return other;
        }
        balance.zip(other).map(|(a, b)| a.min(b))
    }

    fn issue(self, entry: Entry) -> Option<ProviderIssue> {
        entry.issue.or_else(|| {
            (entry.attempted != 0 && self.updated(entry) != Some(entry.attempted))
                .then_some(ProviderIssue::Missing)
        })
    }
}

fn timestamp(time: Option<u64>) -> String {
    time.and_then(|t| i64::try_from(t).ok())
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .map(|t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|| "Never".into())
}

fn diagnostics(view: View, accounts: &[Account], entries: &[Entry]) -> String {
    let mut lines = vec![];
    let mut warnings = vec![];
    let mut failures: Vec<(ProviderIssue, Vec<&Account>)> = vec![];
    for (a, &entry) in accounts.iter().zip(entries) {
        if let Some(warning) = entry.warning {
            let message = warning.message(a.network);
            if !warnings.contains(&message) {
                warnings.push(message);
            }
        }
        if let Some(issue) = view.issue(entry) {
            if let Some((_, affected)) = failures.iter_mut().find(|(cause, _)| *cause == issue) {
                affected.push(a);
            } else {
                failures.push((issue, vec![a]));
            }
        }
    }
    let times = |entry: Entry| {
        (
            timestamp(view.updated(entry)),
            timestamp((entry.attempted != 0).then_some(entry.attempted)),
        )
    };
    let format_times = |entry| {
        let (updated, attempted) = times(entry);
        inset::diagnostic_fields(&[("Last updated", updated), ("Last attempt", attempted)])
    };
    if entries.iter().all(|&e| times(e) == times(entries[0])) {
        lines.push(format_times(entries[0]));
    } else {
        for network in [Network::Mainnet, Network::Testnet] {
            let group: Vec<_> = accounts
                .iter()
                .zip(entries)
                .filter(|(a, _)| a.network == network)
                .collect();
            let Some(&(_, first)) = group.first() else {
                continue;
            };
            if group.iter().all(|(_, e)| times(**e) == times(*first)) {
                lines.push(format!("{}:\n{}", network.name(), format_times(*first)));
            } else {
                for (a, e) in group {
                    lines.push(format!(
                        "{} ({}):\n{}",
                        a.name,
                        network.name(),
                        format_times(*e)
                    ));
                }
            }
        }
    }
    let failed = !failures.is_empty();
    for (issue, affected) in failures {
        let mut labels = vec![];
        for network in [Network::Mainnet, Network::Testnet] {
            let group: Vec<_> = affected
                .iter()
                .filter(|a| a.network == network)
                .map(|a| a.name.as_str())
                .collect();
            if group.is_empty() {
                continue;
            }
            if group.len() == accounts.iter().filter(|a| a.network == network).count() {
                labels.push(network.name().to_string());
            } else {
                labels.push(format!("{} ({})", network.name(), group.join(", ")));
            }
        }
        lines.push(format!(
            "Warning: Synchronization failed for {}.\nReason:  {issue}",
            labels.join(", ")
        ));
    }
    if failed {
        let has_cache = entries
            .iter()
            .any(|entry| view.issue(*entry).is_some() && view.updated(*entry).is_some());
        lines.push(
            if has_cache {
                "Showing cached values for failed lookups."
            } else {
                "Missing values are shown as —."
            }
            .into(),
        );
    }
    for warning in warnings {
        lines.push(format!("Warning: {warning}"));
    }
    lines.join("\n\n")
}

fn present(view: View, accounts: &[Account], entries: &[Entry]) -> String {
    let account = &accounts[0];
    let summary = entries[0].summary();
    let balance = || {
        summary
            .balance
            .map_or_else(|| "—".into(), |b| format!("{b} GRAM"))
    };
    match view {
        View::Overview => operations::balance_table(
            accounts,
            &entries.iter().map(Entry::summary).collect::<Vec<_>>(),
        ),
        View::Balance => balance(),
        View::Quantum => operations::quantum_details(account, summary),
        View::Info => {
            let mut details = operations::identity(account);
            details.extend([
                ("Wallet", "V5R1".into()),
                (
                    "State",
                    summary.state.map(state_label).unwrap_or("—").into(),
                ),
                ("Balance", balance()),
            ]);
            let mut output = fields(&details);
            if matches!(summary.state, Some(Status::Uninitialized)) {
                output.push_str("\n\nThe wallet contract has not been deployed.");
            }
            output
        }
    }
}

// The child can only refresh public addresses still present in the vault.
// No command line arguments, names, credentials or signing material in the marker.
fn background(revision: u64, selected: &[&str]) -> Result<()> {
    let mut cmd = Process::new(env::current_exe()?);
    cmd.args(["wallet", "--sync"])
        .env(WORKER, format!("{revision} {}", selected.join(" ")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd.spawn()?;
    Ok(())
}

pub(super) fn after_transaction(addresses: &[&str]) {
    // An in-flight lookup may predate the transaction. Always refresh after it.
    if let Err(error) = background(u64::MAX, addresses) {
        eprintln!(
            "{}",
            inset::diagnostic(&format!(
                "Warning: Cannot start wallet cache update: {error}"
            ))
        );
    }
}

pub(super) fn run(view: View, name: Option<&str>, flags: &[&str]) -> Result<()> {
    let mut sync = false;
    let mut verbose = false;
    let mut testnet = false;
    for &flag in flags {
        let setting = match flag {
            "--sync" => &mut sync,
            "--verbose" => &mut verbose,
            "--testnet" if view == View::Info => &mut testnet,
            _ => return Err(Command::Wallet.usage_error("invalid wallet command or arguments")),
        };
        if *setting {
            return Err(Command::Wallet.usage_error(format!("Duplicate option {flag}.")));
        }
        *setting = true;
    }
    let vault = path()?;
    let mut index = Vault::list(&vault)?;
    if view == View::Overview
        && sync
        && let Ok(marker) = env::var(WORKER)
    {
        let mut parts = marker.split_whitespace();
        let revision = parts.next().ok_or("Missing cache revision")?.parse()?;
        let selected: Vec<_> = parts.collect();
        if !selected.is_empty() {
            index.retain(|a| selected.contains(&a.address.as_str()));
        }
        Cache::synchronize(&vault, &index, revision)?;
        return Ok(());
    }
    let accounts = if let Some(name) = name {
        let account = operations::account(&index, name)?;
        if testnet && account.network != Network::Testnet {
            return Err("You cannot change a named account's network. Remove --testnet to use the saved network.".into());
        }
        std::slice::from_ref(account)
    } else {
        &index
    };
    if accounts.is_empty() {
        inset::block(&operations::balance_table(accounts, &[]));
        return Ok(());
    }
    inspect(&vault, accounts, view, sync, verbose)
}

fn inspect(
    vault: &Path,
    accounts: &[Account],
    view: View,
    sync: bool,
    verbose: bool,
) -> Result<()> {
    let mut cache = Cache::read(vault)?;
    if sync {
        cache = Cache::synchronize(vault, accounts, cache.revision)?;
    }
    let entries: Vec<_> = accounts.iter().map(|a| cache.entry(a)).collect();
    let output = present(view, accounts, &entries);
    if view == View::Balance {
        println!("{output}");
    } else {
        inset::block(&output);
    }
    io::stdout().flush()?;
    if verbose {
        eprintln!(
            "{}",
            inset::diagnostic(&diagnostics(view, accounts, &entries))
        );
    }
    if !sync {
        if view == View::Overview {
            background(cache.revision, &[])?;
        } else {
            background(cache.revision, &[&accounts[0].address])?;
        }
    } else if entries.iter().any(|&entry| view.issue(entry).is_some()) {
        return Err(crate::cli::SyncFailed.into());
    }
    Ok(())
}
