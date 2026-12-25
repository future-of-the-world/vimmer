use super::{
    Account, Result, Vault,
    display::wallet_output::{self, fields, table},
    prompt,
};
use qrcode::{QrCode, render::unicode::Dense1x2};
use std::path::Path;
use vimmer_wallet::{QuantumBackup, Toncenter, Transfer, WalletSummary};
use vimmer_wallet::{Status, Warning};

fn status(published: Option<bool>) -> &'static str {
    match published {
        Some(true) => "Registered",
        Some(false) => "Not registered",
        None => "—",
    }
}

pub(super) fn balance_table(accounts: &[Account], summaries: &[WalletSummary]) -> String {
    table(
        [
            "NAME",
            "NETWORK",
            "ADDRESS",
            "BALANCE",
            "UNIT",
            "QUANTUM BACKUP",
        ],
        accounts.iter().zip(summaries).map(|(account, summary)| {
            [
                account.name.clone(),
                account.network.name().into(),
                account.address.clone(),
                summary
                    .balance
                    .map_or_else(|| "—".into(), |v| v.to_string()),
                "GRAM".into(),
                status(summary.pq_keys_published).into(),
            ]
        }),
        &[3],
    )
}

pub(super) fn account<'a>(index: &'a [Account], name: &str) -> Result<&'a Account> {
    index
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| format!("Wallet account {name:?} does not exist.\n\nRun `vimmer wallet list` to see available accounts.").into())
}

fn authorize<'a>(path: &'a Path, source: &Account) -> Result<Vault<'a>> {
    unlock(path, source, "Vault password to authorize: ")
}

pub(super) fn unlock<'a>(path: &'a Path, source: &Account, label: &str) -> Result<Vault<'a>> {
    let vault = Vault::unlock(path, &prompt(label)?)?;
    if vault.accounts.get(&source.name)? != source {
        return Err("account changed; review the request again".into());
    }
    Ok(vault)
}

pub(super) fn identity(source: &Account) -> Vec<(&'static str, String)> {
    vec![
        ("Account", source.name.clone()),
        ("Network", source.network.name().into()),
        ("Address", source.address.clone()),
    ]
}

pub(super) fn quantum_details(source: &Account, summary: WalletSummary) -> String {
    let mut details = identity(source);
    if let Some(state) = summary.state {
        details.push(("State", super::state_label(state).into()));
    }
    details.push(("Quantum backup", status(summary.pq_keys_published).into()));
    if summary.pq_keys_published == Some(true) {
        details.push(("Verification", "Not checked".into()));
    }
    let mut output = fields(&details);
    if matches!(summary.state, Some(Status::Uninitialized)) {
        output.push_str("\n\nThe wallet contract has not been deployed.");
    }
    output
}

fn quantum(path: &Path, source: &Account, op: &str) -> Result<()> {
    let name = &source.name;
    let mut rpc = Toncenter::default();
    println!("{}", fields(&identity(source)));

    let vault = unlock(path, source, "Vault password to derive reserve keys: ")?;
    let (backup, tx) = if op == "verify" {
        vault.accounts.verify_quantum(name, &mut rpc)?
    } else {
        if rpc.quantum_status(source)? {
            return Err(format!(
                "Backup already published. Run `vimmer wallet verify quantum {name}` to check it."
            )
            .into());
        }
        let backup = vault.accounts.quantum_backup(name)?;
        let plan = Transfer::prepare_backup(&mut rpc, &backup)?;
        let width = plan.total()?.to_string().len();
        wallet_output::interactive_section(&fields(&[
            (
                "Self-transfer",
                format!("{:>width$} GRAM", QuantumBackup::AMOUNT),
            ),
            ("Estimated fee", format!("{:>width$} GRAM", plan.fee())),
        ]));
        wallet_output::interactive_section(
            "Publishing the same commitments can link your accounts across networks.",
        );
        eprint!("Publish post-quantum backup commitments? Type yes to authorize: ");
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if answer.trim() != "yes" {
            return Err(Warning("Registration cancelled. No backup was submitted.".into()).into());
        }
        let receipt = plan.submit(&mut rpc, &vault.accounts)?;
        drop(vault);
        wallet_output::interactive_section(&fields(&[(
            "Signed body",
            receipt.body_hash.to_string(),
        )]));
        let tx = receipt
            .confirm(&mut rpc)?
            .ok_or_else(||Warning(format!("Backup submission is not confirmed.\n\nRun `vimmer wallet verify quantum {name}` before retrying.")))?;
        super::sync::after_transaction(&[&source.address]);
        (backup, tx)
    };
    let [ml, slh] = backup.fingerprints();
    let details = fields(&[
        ("Quantum backup", "Verified".into()),
        ("ML-DSA-44", ml),
        ("SLH-DSA-SHA2-192s", slh),
        ("Transaction", tx),
    ]);
    wallet_output::interactive_section(&details);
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
            let operand = super::account_operand(name);
            return Err(format!("Invalid deployment arguments: expected deploy COLLECTION --treasury NAME|ADDRESS --mint-price AMOUNT GRAM.\n\nTry `vimmer wallet {operand} deploy --help` for usage.").into());
        }
    };
    let price: vimmer_wallet::Gram = amount.parse().map_err(|e|format!("Invalid --mint-price.\n\nExpected:  A GRAM amount of at least 0.05 with up to nine decimals.\nReason:    {e}"))?;
    let index = Vault::list(path)?;
    let source = account(&index, name)?;
    let mut registry = super::super::collection::registry()?;
    let mut rpc = Toncenter::default();
    let deployment = vimmer_wallet::deployment::Deployment::prepare(
        &registry, &index, source, collection, treasury, price,
    )?
    .reviewable(&registry, &mut rpc)?;
    println!("{}", fields(&deployment.review_fields()));
    let vault = unlock(path, source, "Vault password to review deployment: ")?;
    let result = deployment.execute(
        &mut registry,
        &mut rpc,
        &vault.accounts,
        |step, amount, fee| {
            wallet_output::interactive_section(&fields(&[
                (step, format!("{amount} GRAM")),
                ("Estimated wallet fee", format!("{fee} GRAM")),
            ]));
            eprint!("Type yes to authorize: ");
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "yes" {
                return Err(
                    Warning(format!("{step} cancelled. This step was not submitted.")).into(),
                );
            }
            Ok(())
        },
    )?;
    super::sync::after_transaction(&[&source.address]);
    wallet_output::interactive_section(&super::super::collection::summary(&result));
    Ok(())
}

pub(super) fn verify(path: &Path, args: &[&str]) -> Result<()> {
    match args {
        ["quantum", name] => quantum(path, account(&Vault::list(path)?, name)?, "verify"),
        [name, text, signature] => {
            account(&Vault::list(path)?, name)?.verify_text(text, signature)?;
            println!("Valid signature");
            Ok(())
        }
        _ => Err("Invalid verification arguments.\n\nUsage:\n  vimmer wallet verify NAME MESSAGE SIGNATURE\n  vimmer wallet verify quantum NAME".into()),
    }
}

pub(super) fn run(path: &Path, name: &str, args: &[&str]) -> Result<()> {
    enum Operation<'a> {
        Address,
        Qr,
        Send(&'a str, &'a str),
        Sign(&'a str),
        Register,
    }
    let operand = super::account_operand(name);
    let operation = match args {
        ["deploy", args @ ..] => return deploy(path, name, args),
        ["address"] => Operation::Address,
        ["qr"] => Operation::Qr,
        ["send", amount, "GRAM", to] => Operation::Send(amount, to),
        ["sign", text] => Operation::Sign(text),
        ["quantum", "register"] => Operation::Register,
        ["send", _, "GRAM"] => {
            return Err("Missing destination.\n\nUsage:\n  vimmer wallet NAME send AMOUNT GRAM DESTINATION\n\nExample:\n  vimmer wallet alice send 10 GRAM bob".into());
        }
        [op @ ("address" | "balance" | "sign" | "qr" | "send" | "quantum"), ..] => {
            return Err(format!("Invalid wallet command or arguments for {op}.\n\nTry `vimmer wallet {operand} {op} --help` for usage.").into());
        }
        _ => return Err(format!("Invalid wallet command.\n\nTry `vimmer wallet {operand} --help` for available operations.").into()),
    };
    let index = Vault::list(path)?;
    let source = account(&index, name)?;
    let address = &source.address;
    let network = source.network.name();
    match operation {
        Operation::Register => return quantum(path, source, "register"),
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
        Operation::Sign(text) => {
            println!(
                "{}",
                fields(&[
                    ("Account", name.to_string()),
                    ("Network", network.into()),
                    ("Address", address.clone()),
                    ("Message", format!("{text:?}")),
                ])
            );
            let vault = authorize(path, source)?;
            println!("{}", vault.accounts.sign_text(name, text)?);
        }
        Operation::Send(amount, to) => {
            let amount: vimmer_wallet::Gram = amount.parse().map_err(|e|format!("Invalid payment amount.\n\nReason:  {e}\n\nExample:\n  vimmer wallet {operand} send 1 GRAM bob"))?;
            let mut rpc = Toncenter::default();
            let plan = Transfer::prepare(&mut rpc, &index, source, amount, to)?;
            let total = plan.total()?;
            let destination = plan
                .destination()
                .parse::<vimmer_wallet::explorer::TonAddress>()?;
            let width = total.to_string().len();
            println!(
                "{}",
                fields(&[
                    ("From", format!("{name} ({address})")),
                    ("To", plan.destination()),
                    ("Network", network.into()),
                ])
            );
            wallet_output::section(&fields(&[
                ("Amount", format!("{amount:>width$} GRAM")),
                ("Estimated fee", format!("{:>width$} GRAM", plan.fee())),
                ("Total", format!("{total:>width$} GRAM")),
            ]));
            let vault = authorize(path, source)?;
            let receipt = plan.submit(&mut rpc, &vault.accounts)?;
            drop(vault);
            wallet_output::interactive_section(&fields(&[(
                "Signed body",
                receipt.body_hash.to_string(),
            )]));
            match receipt.confirm(&mut rpc)? {
                Some(hash) => {
                    let mut affected = vec![address.as_str()];
                    if let Some(recipient) = index.iter().find(|a| {
                        a.network == source.network
                            && a.address
                                .parse::<vimmer_wallet::explorer::TonAddress>()
                                .ok()
                                == Some(destination)
                    }) {
                        affected.push(&recipient.address);
                    }
                    super::sync::after_transaction(&affected);
                    wallet_output::interactive_section(&fields(&[
                        ("Transaction", hash),
                        ("Status", "Outgoing transfer confirmed".into()),
                    ]))
                }
                None => {
                    return Err(Warning(format!("Transaction confirmation is pending.\n\nThe payment may already have been processed. Check `vimmer wallet {operand} history` before sending again.")).into());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vimmer_wallet::{Network, ProviderIssue};

    #[test]
    fn uninitialized_is_not_a_provider_error() {
        let source = Account {
            name: "alice".into(),
            address: "address".into(),
            network: Network::Testnet,
            public_key: [0; 32],
        };
        let summary = WalletSummary {
            state: Some(Status::Uninitialized),
            pq_keys_published: Some(false),
            ..Default::default()
        };
        assert!(!summary.quantum_status(&source).unwrap());
        assert_eq!(
            quantum_details(&source, summary),
            if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                "Account         alice\nNetwork         testnet\nAddress         address\nState           Uninitialized\nQuantum backup  Not registered\n\nThe wallet contract has not been deployed."
            } else {
                "Account:         alice\nNetwork:         testnet\nAddress:         address\nState:           Uninitialized\nQuantum backup:  Not registered\n\nThe wallet contract has not been deployed."
            }
        );
        let issue = WalletSummary {
            issue: Some(ProviderIssue::Http(429)),
            ..Default::default()
        };
        let error = issue.quantum_status(&source).unwrap_err().to_string();
        assert!(error.contains("alice") && error.contains("429"));
        assert!(!quantum_details(&source, issue).contains("Uninitialized"));
    }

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
                    ..Default::default()
                },
                WalletSummary {
                    balance: Some("1342.123456789".parse().unwrap()),
                    pq_keys_published: Some(true),
                    ..Default::default()
                },
                WalletSummary::default(),
            ],
        );
        let lines: Vec<_> = rows.lines().collect();
        assert_eq!(lines[1].find('.'), lines[2].find('.'));
        assert!(lines[1].ends_with("0.000000000  GRAM  Not registered"));
        assert!(lines[2].ends_with("GRAM  Registered"));
        assert!(lines[3].ends_with("—  GRAM  —"));
        assert_eq!(lines[0].find("QUANTUM BACKUP"), lines[2].find("Registered"));
        for line in &lines[1..] {
            assert_eq!(
                lines[0].find("UNIT").unwrap(),
                line[..line.find("GRAM").unwrap()].chars().count()
            );
            assert_eq!(lines[0].find("ADDRESS"), line.find('X'));
        }
    }
}
