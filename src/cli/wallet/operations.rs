use super::{Account, Command, Result, Vault, prompt, table};
use qrcode::{QrCode, render::unicode::Dense1x2};
use std::path::Path;
use vimmer_wallet::{Gram, Toncenter, Transfer};

pub(super) fn overview(index: &[Account]) -> Result<()> {
    let mut rpc = Toncenter::default();
    let balances: Vec<_> = index
        .iter()
        .map(|a| rpc.state(a).map(|s| s.balance).ok())
        .collect();
    println!("{}", balance_table(index, &balances));
    if balances.iter().any(Option::is_none) {
        return Err("some balances are unavailable from TON Center".into());
    }
    Ok(())
}

fn balance_table(accounts: &[Account], balances: &[Option<Gram>]) -> String {
    let amounts: Vec<_> = balances
        .iter()
        .map(|b| b.map_or_else(|| "unavailable".into(), |v| v.to_string()))
        .collect();
    let width = amounts.iter().map(String::len).max().unwrap_or(0).max(7);
    let rows = table(accounts);
    let mut lines = rows.lines();
    // The address is 48 ASCII columns regardless of network.
    let header = lines.next().unwrap_or_default();
    let gap = 48 - "ADDRESS".len();
    let mut out = format!("{header}{}  {:>width$}  UNIT", " ".repeat(gap), "BALANCE");
    for (line, amount) in lines.zip(amounts) {
        out.push_str(&format!("\n{line}  {amount:>width$}  GRAM"));
    }
    out
}

fn account<'a>(index: &'a [Account], name: &str) -> Result<&'a Account> {
    index
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| "account not found".into())
}

fn authorize<'a>(path: &'a Path, source: &Account) -> Result<Vault<'a>> {
    let vault = Vault::unlock(path, &prompt("Vault password to authorize: ")?)?;
    if vault.accounts.get(&source.name)? != source {
        return Err("account changed; review the request again".into());
    }
    Ok(vault)
}

pub(super) fn run(path: &Path, args: &[&str]) -> Result<()> {
    let usage = || Command::Wallet.usage_error("invalid wallet command or arguments");
    let [op, name, rest @ ..] = args else {
        return Err(usage());
    };
    let index = Vault::list(path)?;
    let source = account(&index, name)?;
    let address = &source.address;
    let network = source.network.name();
    match (*op, rest) {
        ("address", []) => println!("{address}"),
        ("qr", []) => {
            let qr = QrCode::new(address.as_bytes())?;
            println!(
                "{}",
                qr.render::<Dense1x2>()
                    .dark_color(Dense1x2::Light)
                    .light_color(Dense1x2::Dark)
                    .build()
            );
        }
        ("info" | "balance", []) => {
            let state = Toncenter::default().state(source)?;
            if *op == "info" {
                println!(
                    "Account:  {name}\nNetwork:  {network}\nAddress:  {address}\n Wallet:  V5R1\n  State:  {}",
                    state.status
                );
                println!("Balance:  {} GRAM", state.balance);
            } else {
                println!("{} GRAM", state.balance);
            }
        }
        ("verify", [text, signature]) => {
            source.verify_text(text, signature)?;
            println!("Valid signature");
        }
        ("sign", [text]) => {
            println!(
                "Account:  {name}\nNetwork:  {network}\nAddress:  {address}\nMessage:  {text:?}"
            );
            let vault = authorize(path, source)?;
            println!("{}", vault.accounts.sign_text(name, text)?);
        }
        ("send", [amount, "GRAM", to]) => {
            let amount: Gram = amount.parse()?;
            let mut rpc = Toncenter::default();
            let plan = Transfer::prepare(&mut rpc, &index, source, amount, to)?;
            let total = plan.total()?;
            let width = total.to_string().len();
            println!(
                "         From:  {name} ({address})\n           To:  {}\n      Network:  {network}",
                plan.destination()
            );
            println!(
                "       Amount:  {amount:>width$} GRAM\nEstimated fee:  {:>width$} GRAM\n        Total:  {total:>width$} GRAM",
                plan.fee()
            );
            let vault = authorize(path, source)?;
            let receipt = plan.submit(&mut rpc, &vault.accounts)?;
            drop(vault);
            println!("  Signed body:  {}", receipt.body_hash);
            match receipt.confirm(&mut rpc)? {
                Some(hash) => {
                    println!("  Transaction:  {hash}\n       Status:  Outgoing transfer confirmed")
                }
                None => {
                    return Err(
                        "submitted but not yet confirmed; check account history before retrying"
                            .into(),
                    );
                }
            }
        }
        _ => return Err(usage()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vimmer_wallet::Network;

    #[test]
    fn aligned_balances_distinguish_unavailable_from_zero() {
        let make = |name: &str| Account {
            name: name.into(),
            address: "X".repeat(48),
            network: Network::Testnet,
            public_key: [0; 32],
        };
        let accounts = [make("a"), make("long-account"), make("other")];
        let zero = vimmer_wallet::Gram::default();
        let rows = balance_table(
            &accounts,
            &[Some(zero), Some("1342.123456789".parse().unwrap()), None],
        );
        let lines: Vec<_> = rows.lines().collect();
        assert_eq!(lines[1].find('.'), lines[2].find('.'));
        assert!(lines[1].ends_with("0.000000000  GRAM"));
        assert!(lines[3].ends_with("unavailable  GRAM"));
        for line in &lines[1..] {
            assert_eq!(lines[0].find("UNIT"), line.find("GRAM"));
            assert_eq!(lines[0].find("ADDRESS"), line.find('X'));
        }
    }
}
