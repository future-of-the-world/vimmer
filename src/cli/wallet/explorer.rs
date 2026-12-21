use super::{
    Network, Result, Vault,
    display::{fields, table},
    path,
};
use chrono::{DateTime, NaiveDate, Utc};
use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
};
use vimmer_wallet::{
    Gram, Toncenter,
    explorer::{self, Contract, Message, TonAddress, Trace, TraceNode, TxView},
};

#[derive(PartialEq, Eq, Clone, Copy, Default)]
enum View {
    #[default]
    Summary,
    Messages,
    Raw,
    Boc,
    Code,
    Data,
    Methods,
}

#[derive(Default)]
struct Options<'a> {
    testnet: bool,
    json: bool,
    view: View,
    limit: Option<u16>,
    since: Option<u32>,
    failed: bool,
    peer: Option<&'a str>,
}

impl<'a> Options<'a> {
    fn parse(op: &str, mut args: &[&'a str]) -> Result<Self> {
        let mut result = Self::default();
        let mut seen = HashSet::new();
        while let Some((&flag, rest)) = args.split_first() {
            if !seen.insert(flag) {
                return Err(format!(
                    "Option {flag:?} was given more than once. Specify it only once."
                )
                .into());
            }
            args = rest;
            let mut next = || -> Result<&'a str> {
                let (&value, tail) = args
                    .split_first()
                    .ok_or_else(|| format!("{flag} requires a value."))?;
                args = tail;
                Ok(value)
            };
            let view = match (op, flag) {
                (_, "--json") => {
                    result.json = true;
                    continue;
                }
                (_, "--testnet") => {
                    result.testnet = true;
                    continue;
                }
                ("history", "--limit") => {
                    let value = next()?;
                    result.limit = Some(value.parse::<u16>().ok().filter(|n| (1..=1000).contains(n))
                        .ok_or_else(||format!("Invalid value for --limit.\n\nReceived:  {value:?}\nExpected:  An integer from 1 to 1000"))?);
                    continue;
                }
                ("history", "--from") => {
                    let date = NaiveDate::parse_from_str(next()?, "%Y-%m-%d")
                        .map_err(|_| "--from requires a valid UTC date in YYYY-MM-DD format.")?;
                    result.since = Some(
                        date.and_time(chrono::NaiveTime::MIN)
                            .and_utc()
                            .timestamp()
                            .try_into()
                            .map_err(|_| "date outside TON timestamp range")?,
                    );
                    continue;
                }
                ("history", "--address") => {
                    result.peer = Some(next()?);
                    continue;
                }
                ("history", "--failed") => {
                    result.failed = true;
                    continue;
                }
                ("transaction", "--messages") => View::Messages,
                ("transaction", "--raw") => View::Raw,
                ("transaction", "--boc") => View::Boc,
                ("contract", "--data") => View::Data,
                ("contract", "--code") => View::Code,
                ("contract", "--methods") => View::Methods,
                _ => {
                    return Err(format!("Unexpected argument {flag:?}.").into());
                }
            };
            if result.view != View::Summary {
                return Err("choose one output mode".into());
            }
            result.view = view;
        }
        if op == "contract" && result.view == View::Summary {
            return Err("choose --code, --data or --methods".into());
        }
        if op == "transaction" && result.json && result.view != View::Summary {
            return Err("choose --json or one transaction view".into());
        }
        Ok(result)
    }

    fn network(&self) -> Network {
        if self.testnet {
            Network::Testnet
        } else {
            Network::Mainnet
        }
    }
}

fn target(
    input: &str,
    testnet: bool,
    named: bool,
    op: &str,
) -> Result<(TonAddress, Network, Option<vimmer_wallet::Account>)> {
    // Public targets never require a vault, even if the user's vault is locked or missing.
    if !named {
        match explorer::address(input, testnet) {
            Ok((address, network)) => return Ok((address, network, None)),
            Err(err) if matches!(op, "info" | "history") => {
                return Err(format!(
                    "{err}\n\nFor a local account, use `vimmer wallet NAME {op}`."
                )
                .into());
            }
            Err(err) if input.contains(':') => return Err(err),
            Err(_) => {}
        }
    }
    vimmer_wallet::validate_name(input)?;
    let account = Vault::list(&path()?)?
        .into_iter()
        .find(|a| a.name == input)
        .ok_or_else(||format!("Wallet account {input:?} does not exist.\n\nRun `vimmer wallet list` to see available accounts."))?;
    if testnet && account.network != Network::Testnet {
        return Err("You cannot change a named account's network. Remove --testnet to use the saved network.".into());
    }
    Ok((account.address.parse()?, account.network, Some(account)))
}

fn json(value: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub(super) fn run(op: &str, input: &str, rest: &[&str], named: bool) -> Result<()> {
    let (method, flags) = if op == "get" {
        let [method, flags @ ..] = rest else {
            return Err("Missing getter name. Try `vimmer wallet get --help` for usage.".into());
        };
        if method.is_empty()
            || !method
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err("Invalid getter name. Use only letters, digits and underscores.".into());
        }
        (Some(*method), flags)
    } else {
        (None, rest)
    };
    let options = Options::parse(op, flags).map_err(|error| {
        let topic = if named {
            format!("{input} {op}")
        } else {
            op.to_string()
        };
        format!("{error}\n\nTry `vimmer wallet {topic} --help` for usage.")
    })?;
    let mut rpc = Toncenter::default();
    if op == "transaction" {
        let hash = explorer::hash(input)?;
        if options.view == View::Boc && io::stdout().is_terminal() {
            return Err("redirect --boc to a binary file".into());
        }
        let result = rpc.transaction(options.network(), hash)?;
        if options.json {
            return json(&result.raw);
        }
        if options.view == View::Boc {
            let bytes = result.boc().map_err(|error|format!("Cannot export this transaction as a verified BoC.\n\nReason:  {error}\n\nUse --json to inspect the indexed fields instead."))?;
            io::stdout().lock().write_all(&bytes)?;
            return Ok(());
        }
        return transaction(&result.data, options.network(), options.view);
    }
    if op == "trace" {
        let trace = rpc.trace(options.network(), explorer::hash(input)?)?;
        if options.json {
            return json(&trace.raw);
        }
        return print_trace(&trace.data, options.network());
    }

    let (addr, network, named) = target(input, options.testnet, named, op)?;
    if op == "history" {
        let peer = options
            .peer
            .map(|value| explorer::address(value, network == Network::Testnet))
            .transpose()?;
        if peer.is_some_and(|(_, n)| n != network) {
            return Err("counterparty network mismatch".into());
        }
        let mut entries = rpc.history(network, addr, options.limit.unwrap_or(20), options.since)?;
        entries.retain(|e| {
            (!options.failed || e.data.failed())
                && peer.is_none_or(|(peer, _)| e.data.involves(peer))
        });
        if options.json {
            return json(&entries.iter().map(|e| &e.raw).collect::<Vec<_>>());
        }
        println!(
            "{}",
            history_table(entries.iter().map(|e| &e.data), network)?
        );
        return Ok(());
    }
    if let Some(method) = method {
        let result = rpc.getter(network, addr, method)?;
        if options.json {
            json(&result.raw)?;
        } else {
            println!(
                "{}",
                fields(&[
                    ("Method", method.into()),
                    ("Exit code", result.data.exit_code.to_string()),
                    ("Gas used", result.data.gas_used.to_string())
                ])
            );
            for (i, entry) in result.data.stack.iter().enumerate() {
                println!("{:<11}{entry}", format!("Stack {i}:"));
            }
        }
        if !matches!(result.data.exit_code, 0 | 1) {
            return Err(format!("Getter '{method}' failed with exit code {}. Check the method name and that it takes no arguments.",result.data.exit_code).into());
        }
        return Ok(());
    }
    if op == "info"
        && !options.json
        && let Some(account) = named
    {
        let state = rpc.state(&account)?;
        println!(
            "{}",
            fields(&[
                ("Account", input.into()),
                ("Network", network.name().into()),
                ("Address", account.address),
                ("Wallet", "V5R1".into()),
                ("State", super::state_label(state.status).into()),
                ("Balance", format!("{} GRAM", state.balance))
            ])
        );
        if matches!(state.status, vimmer_wallet::Status::Uninitialized) {
            println!("\nThe wallet contract has not been deployed.");
        }
        return Ok(());
    }
    let result = rpc.contract(network, addr)?;
    let contract = &result.data;
    match options.view {
        View::Summary if options.json => json(&result.raw)?,
        View::Summary => {
            println!(
                "{}",
                fields(&[
                    ("Network", network.name().into()),
                    ("Address", friendly(addr, network)),
                    ("State", clean(&contract.status)),
                    ("Balance", amount(contract.balance)),
                    (
                        "Interfaces",
                        contract
                            .interfaces
                            .as_ref()
                            .map(|names| clean(&names.join(", ")))
                            .unwrap_or_else(|| "-".into())
                    ),
                    ("Code hash", optional_hash(contract.code_hash)),
                    ("Data hash", optional_hash(contract.data_hash)),
                    ("Last tx", optional_hash(contract.last_transaction_hash))
                ])
            );
        }
        View::Methods => {
            let ids = contract.contract_methods.as_ref().ok_or(
                "TON Center did not return method IDs. Use --code to inspect the contract code.",
            )?;
            if options.json {
                return json(ids);
            }
            println!(
                "{}",
                table(
                    ["METHOD ID", "STANDARD NAME HINT"],
                    ids.iter().map(|&id| [
                        id.to_string(),
                        Contract::method_hint(id).unwrap_or("-").into()
                    ]),
                    &[0]
                )
            );
        }
        View::Data | View::Code => {
            let boc = if options.view == View::Code {
                &contract.code_boc
            } else {
                &contract.data_boc
            };
            let value = boc.as_ref().ok_or("requested contract cell unavailable")?;
            if options.json {
                return json(value);
            }
            println!("{}", clean(value));
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}
fn friendly(address: TonAddress, network: Network) -> String {
    if i8::try_from(address.workchain).is_err() {
        return address.to_hex();
    }
    address.to_base64(network == Network::Mainnet, false, true)
}
fn optional_hash(hash: Option<explorer::TonHash>) -> String {
    hash.map(|h| h.to_base64()).unwrap_or_else(|| "-".into())
}
fn amount(value: Option<Gram>) -> String {
    value.map_or_else(|| "-".into(), |g| format!("{g} GRAM"))
}
fn time(now: u32) -> String {
    DateTime::<Utc>::from_timestamp(i64::from(now), 0)
        .unwrap()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}
fn status(tx: &TxView) -> &'static str {
    if tx.emulated {
        "Emulated"
    } else if tx.failed() {
        "Failed"
    } else if tx.in_msg.as_ref().is_some_and(|m| m.bounced == Some(true)) {
        "Bounced"
    } else {
        "Success"
    }
}

fn operation(tx: &TxView) -> &'static str {
    if tx.orig_status != "active" && tx.end_status == "active" {
        return "Deployment";
    }
    let inbound = tx.in_msg.as_ref().filter(|m| m.source.is_some());
    let msg = tx.out_msgs.first().or(inbound);
    match msg.and_then(|m| m.opcode.as_deref()) {
        Some("0x5253564b")
            if msg.is_some_and(|m| {
                m.source == Some(tx.account) && m.destination == Some(tx.account)
            }) =>
        {
            "Quantum backup"
        }
        Some("0x0f8a7ea5" | "0x178d4519" | "0x7362d09c") => "Jetton transfer",
        Some("0x5fcc3d14") => "NFT transfer",
        Some("0x00000000") | None if tx.out_msgs.len() > 1 => "Batch",
        Some("0x00000000") | None if !tx.out_msgs.is_empty() => "Transfer out",
        Some("0x00000000") | None if inbound.is_some() => "Transfer in",
        _ => "Contract call",
    }
}

fn history_table<'a>(rows: impl Iterator<Item = &'a TxView>, network: Network) -> Result<String> {
    let mut entries = vec![];
    for tx in rows {
        let inbound = tx.in_msg.as_ref();
        let peer = if tx.out_msgs.len() > 1 {
            format!("{} recipients", tx.out_msgs.len())
        } else {
            tx.out_msgs
                .first()
                .and_then(|m| m.destination)
                .or_else(|| inbound.and_then(|m| m.source))
                .map_or_else(
                    || "-".into(),
                    |a| {
                        let s = friendly(a, network);
                        format!("{}...{}", &s[..5], &s[s.len() - 5..])
                    },
                )
        };
        let received = inbound
            .and_then(|m| m.value)
            .unwrap_or_default()
            .nanograms();
        let sent = tx
            .out_msgs
            .iter()
            .filter_map(|m| m.value)
            .map(Gram::nanograms)
            .try_fold(0u128, u128::checked_add)
            .ok_or("outgoing amount overflow")?;
        let delta = received.abs_diff(sent);
        let sign = if sent > received {
            "-"
        } else if received > sent {
            "+"
        } else {
            ""
        };
        let value = format!(
            "{sign}{}.{:09}",
            delta / 1_000_000_000,
            delta % 1_000_000_000
        );
        entries.push([
            time(tx.now),
            operation(tx).into(),
            peer,
            value,
            "GRAM".into(),
            status(tx).into(),
            tx.hash.to_base64(),
        ]);
    }
    if entries.is_empty() {
        return Ok("No matching transactions.".into());
    }
    Ok(table(
        [
            "DATE (UTC)",
            "TYPE",
            "COUNTERPARTY",
            "AMOUNT",
            "UNIT",
            "STATUS",
            "TRANSACTION",
        ],
        entries,
        &[3],
    ))
}

fn transaction(tx: &TxView, network: Network, view: View) -> Result<()> {
    let desc = &tx.description;
    let gas = desc.compute_ph.as_ref().and_then(|p| p.gas_fees);
    let storage = desc.storage_ph.as_ref().map(|p| p.storage_fees_collected);
    let action = desc.action.as_ref().and_then(|p| p.total_action_fees);
    let fees = [
        tx.account_state_before.as_ref().and_then(|a| a.balance),
        tx.account_state_after.as_ref().and_then(|a| a.balance),
        storage,
        gas,
        action,
        Some(tx.total_fees),
    ]
    .map(amount);
    let width = fees.iter().map(String::len).max().unwrap();
    let exit = desc
        .compute_ph
        .as_ref()
        .and_then(|p| p.exit_code)
        .map_or_else(|| "-".into(), |i| i.to_string());
    let result = desc
        .action
        .as_ref()
        .map_or_else(|| "-".into(), |p| p.result_code.to_string());
    println!(
        "{}",
        fields(&[
            ("Hash", tx.hash.to_base64()),
            ("Network", network.name().into()),
            ("Account", friendly(tx.account, network)),
            ("Time UTC", time(tx.now)),
            ("Block", tx.block_ref.seqno.to_string()),
            ("Logical time", clean(&tx.lt)),
            ("Status", status(tx).into()),
            ("Exit code", exit),
            ("Action result", result),
            ("Aborted", desc.aborted.to_string()),
            ("Destroyed", desc.destroyed.to_string())
        ])
    );
    let amounts = [
        "Before",
        "After",
        "Storage",
        "Compute",
        "Action",
        "Total fee",
    ]
    .into_iter()
    .zip(fees)
    .map(|(key, value)| (key, format!("{value:>width$}")))
    .collect::<Vec<_>>();
    println!("\n{}", fields(&amounts));
    println!(
        "\n{}",
        fields(&[
            ("Incoming", usize::from(tx.in_msg.is_some()).to_string()),
            ("Outgoing", tx.out_msgs.len().to_string())
        ])
    );
    if matches!(view, View::Messages | View::Raw) {
        if let Some(msg) = &tx.in_msg {
            message("INCOMING", msg, network, view)?;
        }
        for msg in &tx.out_msgs {
            message("OUTGOING", msg, network, view)?;
        }
    }
    Ok(())
}

fn message(label: &str, m: &Message, network: Network, view: View) -> Result<()> {
    let addr =
        |a: Option<TonAddress>| a.map_or_else(|| "external".into(), |a| friendly(a, network));
    let flag = |f: Option<bool>| f.map_or_else(|| "-".into(), |v| v.to_string());
    let mut details = vec![
        ("Hash", m.hash.to_base64()),
        ("From", addr(m.source)),
        ("To", addr(m.destination)),
        ("Value", amount(m.value)),
        ("Opcode", clean(m.opcode.as_deref().unwrap_or("-"))),
        (
            "Operation",
            clean(m.decoded_opcode.as_deref().unwrap_or("-")),
        ),
        ("Bounce", flag(m.bounce)),
        ("Bounced", flag(m.bounced)),
    ];
    if let Some(c) = &m.message_content {
        details.push(("Body hash", c.hash.to_base64()));
        if view != View::Raw
            && c.decoded.is_none()
            && let Some(body) = &c.body
        {
            details.push(("Body (BoC)", clean(body)));
        }
    }
    println!("\n{label}\n{}", fields(&details));
    if let Some(c) = &m.message_content {
        if view == View::Raw {
            println!("{}", c.cells()?);
        } else if let Some(decoded) = &c.decoded {
            json(decoded)?;
        }
    }
    Ok(())
}

fn print_trace(trace: &Trace, network: Network) -> Result<()> {
    println!(
        "{}",
        fields(&[
            ("Trace", trace.trace_id.to_base64()),
            ("Network", network.name().into()),
            ("Incomplete", trace.is_incomplete.to_string())
        ])
    );
    fn visit(
        node: &TraceNode,
        trace: &Trace,
        network: Network,
        prefix: &str,
        last: bool,
    ) -> Result<()> {
        let hash = node.tx_hash.to_base64();
        let branch = if last { "└── " } else { "├── " };
        if let Some(tx) = trace.transactions.get(&hash) {
            println!(
                "{prefix}{branch}{}  {:<15}  {:<7}  {hash}",
                friendly(tx.account, network),
                operation(tx),
                status(tx)
            );
        } else {
            println!("{prefix}{branch}{hash}  Unavailable");
        }
        if let Some(children) = &node.children {
            let indent = format!("{prefix}{}", if last { "    " } else { "│   " });
            for (i, child) in children.iter().enumerate() {
                visit(child, trace, network, &indent, i + 1 == children.len())?;
            }
        }
        Ok(())
    }
    visit(&trace.trace, trace, network, "", true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn options_reject_ambiguous_output_and_bad_filters() {
        for args in [
            &["--messages", "--boc"],
            &["--json", "--boc"],
            &["--raw", "--raw"],
        ] {
            assert!(Options::parse("transaction", args).is_err());
        }
        for args in [
            &["--limit", "0"],
            &["--from", "2024-02-30"],
            &["--limit", "1001"],
        ] {
            assert!(Options::parse("history", args).is_err());
        }
        let opts = Options::parse(
            "history",
            &["--failed", "--from", "1970-01-02", "--limit", "4"],
        )
        .unwrap();
        assert_eq!(opts.since, Some(86400));
        assert!(opts.failed);
        assert_eq!(opts.limit, Some(4));
    }

    #[test]
    fn history_aligns_amounts_and_units_across_directions() {
        let fixture = include_str!("../../../crates/vimmer-wallet/src/explorer/credit.json");
        let incoming: TxView = serde_json::from_str(fixture).unwrap();
        let mut outgoing: TxView = serde_json::from_str(fixture).unwrap();
        let mut msg = outgoing.in_msg.take().unwrap();
        msg.value = Some("1234.56".parse().unwrap());
        outgoing.out_msgs.push(msg);
        outgoing.description.aborted = true;
        let rows = history_table([&incoming, &outgoing].into_iter(), Network::Testnet).unwrap();
        let mut lines = rows.lines();
        let header = lines.next().unwrap();
        let a = lines.next().unwrap();
        let b = lines.next().unwrap();
        assert!(a.contains("+0.010000000  GRAM  Success"));
        assert!(b.contains("-1234.560000000  GRAM  Failed"));
        assert_eq!(a.find("GRAM"), header.find("UNIT"));
        assert_eq!(a.find("GRAM"), b.find("GRAM"));
        assert_eq!(a.find(".010"), b.find(".560"));
    }
}
