use super::{Account, Command, Result, Vault, prompt, table};
use qrcode::{QrCode, render::unicode::Dense1x2};
use std::path::Path;
use vimmer_wallet::{QuantumBackup, Toncenter, Transfer, WalletSummary};

fn status(published: Option<bool>) -> &'static str {
    match published {
        Some(true) => "Registered",
        Some(false) => "Not registered",
        None => "Unavailable",
    }
}

pub(super) fn overview(index: &[Account]) -> Result<()> {
    let mut rpc = Toncenter::default();
    let summaries = rpc.summaries(index);
    println!("{}", balance_table(index, &summaries));
    if summaries.iter().any(|s| s.balance.is_none()) {
        return Err("some balances are unavailable from TON Center".into());
    }
    Ok(())
}

fn balance_table(accounts: &[Account], summaries: &[WalletSummary]) -> String {
    let amounts: Vec<_> = summaries
        .iter()
        .map(|s| {
            s.balance
                .map_or_else(|| "unavailable".into(), |v| v.to_string())
        })
        .collect();
    let width = amounts.iter().map(String::len).max().unwrap_or(0).max(7);
    let rows = table(accounts);
    let mut lines = rows.lines();
    // The address is 48 ASCII columns regardless of network.
    let header = lines.next().unwrap_or_default();
    let gap = 48 - "ADDRESS".len();
    let mut out = format!(
        "{header}{}  {:>width$}  UNIT  QUANTUM BACKUP",
        " ".repeat(gap),
        "BALANCE"
    );
    for ((line, amount), summary) in lines.zip(amounts).zip(summaries) {
        out.push_str(&format!(
            "\n{line}  {amount:>width$}  GRAM  {}",
            status(summary.pq_keys_published)
        ));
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
    unlock(path, source, "Vault password to authorize: ")
}

fn unlock<'a>(path: &'a Path, source: &Account, label: &str) -> Result<Vault<'a>> {
    let vault = Vault::unlock(path, &prompt(label)?)?;
    if vault.accounts.get(&source.name)? != source {
        return Err("account changed; review the request again".into());
    }
    Ok(vault)
}

fn quantum(path: &Path, source: &Account, op: &str) -> Result<()> {
    let name = &source.name;
    let mut rpc = Toncenter::default();
    println!(
        "          Account:  {name}\n          Network:  {}\n          Address:  {}",
        source.network.name(),
        source.address
    );
    if op == "status" {
        let published = rpc.quantum_status(source)?;
        println!("   Quantum backup:  {}", status(Some(published)));
        if published {
            println!("     Verification:  Not checked");
        }
        return Ok(());
    }

    let vault = unlock(path, source, "Vault password to derive reserve keys: ")?;
    let (backup, tx) = if op == "verify" {
        vault.accounts.verify_quantum(name, &mut rpc)?
    } else {
        if rpc.quantum_status(source)? {
            return Err(
                "backup already published; use `vimmer wallet verify quantum NAME` to check it"
                    .into(),
            );
        }
        let backup = vault.accounts.quantum_backup(name)?;
        let plan = Transfer::prepare_backup(&mut rpc, &backup)?;
        let width = plan.total()?.to_string().len();
        println!(
            "    Self-transfer:  {:>width$} GRAM\n    Estimated fee:  {:>width$} GRAM",
            QuantumBackup::AMOUNT,
            plan.fee()
        );
        println!("Publishing the same commitments can link your accounts across networks.");
        eprint!("Publish post-quantum backup commitments? Type yes to authorize: ");
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if answer.trim() != "yes" {
            return Err("registration cancelled".into());
        }
        let receipt = plan.submit(&mut rpc, &vault.accounts)?;
        drop(vault);
        println!("      Signed body:  {}", receipt.body_hash);
        let tx = receipt
            .confirm(&mut rpc)?
            .ok_or("submitted but not confirmed; verify the backup before retrying")?;
        (backup, tx)
    };
    let [ml, slh] = backup.fingerprints();
    println!(
        "   Quantum backup:  Verified\n        ML-DSA-44:  {ml}\nSLH-DSA-SHA2-192s:  {slh}\n      Transaction:  {tx}"
    );
    Ok(())
}

fn deploy(path: &Path, name: &str, args: &[&str]) -> Result<()> {
    let (collection, treasury, amount) = match args {
        [
            collection,
            "--treasury",
            treasury,
            "--mint-price",
            amount,
            "GRAM",
        ]
        | [
            collection,
            "--mint-price",
            amount,
            "GRAM",
            "--treasury",
            treasury,
        ] => (*collection, *treasury, *amount),
        _ => {
            return Err(Command::Wallet.usage_error(
                "expected deploy COLLECTION --treasury NAME|ADDRESS --mint-price AMOUNT GRAM",
            ));
        }
    };
    let price: vimmer_wallet::Gram = amount.parse()?;
    let index = Vault::list(path)?;
    let source = account(&index, name)?;
    let mut registry = super::super::collection::registry()?;
    let deployment = vimmer_wallet::deployment::Deployment::prepare(
        &registry, &index, source, collection, treasury, price,
    )?;
    println!("{}", deployment.review());
    let vault = unlock(path, source, "Vault password to review deployment: ")?;
    let result = deployment.execute(
        &mut registry,
        &mut Toncenter::default(),
        &vault.accounts,
        |step, amount, fee| {
            println!("{step}: {amount} GRAM\nEstimated wallet fee: {fee} GRAM");
            eprint!("Type yes to authorize: ");
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "yes" {
                return Err("deployment cancelled".into());
            }
            Ok(())
        },
    )?;
    println!(
        "Verified and registered {}: {}",
        result.name, result.address
    );
    Ok(())
}

pub(super) fn run(path: &Path, args: &[&str]) -> Result<()> {
    enum Operation<'a> {
        Address,
        Qr,
        Balance,
        Send(&'a str, &'a str),
        Sign(&'a str),
        Verify(&'a str, &'a str),
        Quantum(&'static str),
    }
    let (name, operation) = match args {
        [name, "deploy", args @ ..] if *name != "verify" => return deploy(path, name, args),
        ["verify", "quantum", name] => (name, Operation::Quantum("verify")),
        ["verify", name, text, signature] => (name, Operation::Verify(text, signature)),
        ["verify", ..] => return Err(Command::Wallet.usage_error("invalid verification arguments")),
        [name, "address"] => (name, Operation::Address),
        [name, "qr"] => (name, Operation::Qr),
        [name, "balance"] => (name, Operation::Balance),
        [name, "send", amount, "GRAM", to] => (name, Operation::Send(amount, to)),
        [name, "sign", text] => (name, Operation::Sign(text)),
        [name, "quantum"] => (name, Operation::Quantum("status")),
        [name, "quantum", "register"] => (name, Operation::Quantum("register")),
        _ => return Err(Command::Wallet.usage_error("invalid wallet command or arguments")),
    };
    let index = Vault::list(path)?;
    let source = account(&index, name)?;
    let address = &source.address;
    let network = source.network.name();
    match operation {
        Operation::Quantum(op) => return quantum(path, source, op),
        Operation::Verify(text, signature) => {
            source.verify_text(text, signature)?;
            println!("Valid signature");
        }
        Operation::Address => println!("{address}"),
        Operation::Qr => {
            let qr = QrCode::new(address.as_bytes())?;
            println!(
                "{}",
                qr.render::<Dense1x2>()
                    .dark_color(Dense1x2::Light)
                    .light_color(Dense1x2::Dark)
                    .build()
            );
        }
        Operation::Balance => {
            let state = Toncenter::default().state(source)?;
            println!("{} GRAM", state.balance);
        }
        Operation::Sign(text) => {
            println!(
                "Account:  {name}\nNetwork:  {network}\nAddress:  {address}\nMessage:  {text:?}"
            );
            let vault = authorize(path, source)?;
            println!("{}", vault.accounts.sign_text(name, text)?);
        }
        Operation::Send(amount, to) => {
            let amount: vimmer_wallet::Gram = amount.parse()?;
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
            &[
                WalletSummary {
                    balance: Some(zero),
                    pq_keys_published: Some(false),
                },
                WalletSummary {
                    balance: Some("1342.123456789".parse().unwrap()),
                    pq_keys_published: Some(true),
                },
                WalletSummary::default(),
            ],
        );
        let lines: Vec<_> = rows.lines().collect();
        assert_eq!(lines[1].find('.'), lines[2].find('.'));
        assert!(lines[1].ends_with("0.000000000  GRAM  Not registered"));
        assert!(lines[2].ends_with("GRAM  Registered"));
        assert!(lines[3].ends_with("unavailable  GRAM  Unavailable"));
        assert_eq!(lines[0].find("QUANTUM BACKUP"), lines[2].find("Registered"));
        for line in &lines[1..] {
            assert_eq!(lines[0].find("UNIT"), line.find("GRAM"));
            assert_eq!(lines[0].find("ADDRESS"), line.find('X'));
        }
    }
}
