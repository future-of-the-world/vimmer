mod explorer;
mod operations;
use super::{Command, Result, is_help};
use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal},
    path::PathBuf,
};
use vimmer_wallet::{Account, Network, Recovery, Scheme, Vault, address, validate_name};
use zeroize::Zeroizing;

pub(super) const HELP: &str = "Manage TON Wallet V5R1 accounts and GRAM payments.

Usage:
  vimmer wallet [COMMAND]
  vimmer wallet NAME [OPERATION]

Wallet commands:
  init         Create a password-protected vault
  password     Change the vault password
  list         List local accounts offline
  create       Generate a new account or add its network counterpart
  import       Restore an account from a recovery phrase
  export       Reveal recovery material in the terminal
  rename       Rename an account
  remove       Remove an account from this vault
  verify       Verify signed text offline or check quantum backup commitments

Public exploration:
  info         Show on-chain state for an address
  history      Browse and filter transactions for an address
  transaction  Inspect a transaction and its messages
  trace        Follow related transactions
  contract     Inspect contract code, data or method IDs
  get          Run a read-only contract getter

Account operations:
  NAME info | address | qr | balance | history
  NAME send AMOUNT GRAM DESTINATION
  NAME deploy COLLECTION --treasury NAME|ADDRESS --mint-price AMOUNT GRAM
  NAME sign MESSAGE
  NAME quantum [register]

With no command, query TON Center for balances on each account's network.
NAME alone shows account info. Use NAME --help for account operations.
Wallet commands take precedence over identical account names.
Public exploration defaults to mainnet unless an address is testnet-only
or --testnet is supplied. Named accounts always use their saved network.
VIMMER_WALLET_VAULT selects the vault file (default: ~/.vimmer/wallet.vault).
Names, networks, addresses and public keys are visible without a password.
Keep the file private. Anyone with a copy can try passwords offline.";

const ACCOUNT_HELP: &str = "NAME [OPERATION]

  info         Show account details and on-chain state (default)
  address      Print a receiving address
  qr           Show a receiving address as a QR code
  balance      Show the balance in GRAM
  history      Browse and filter account transactions
  deploy       Deploy a testnet Vimmer collection
  send         Send GRAM to an account or address
  sign         Sign text with this wallet
  quantum      Inspect or register post-quantum backup commitments";

const QUANTUM_HELP: &str = "NAME quantum
  vimmer wallet NAME quantum register
  vimmer wallet verify quantum NAME

Status is public. Register publishes TEP-911 commitments in a 0.001 GRAM
self-transfer and costs network fees. Verify checks both keys against the
recovery phrase. This does not change ordinary signing or guarantee recovery.";

fn utility_usage(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "init" => {
            "init\n\nChoose a strong unique passphrase. Existing files are never overwritten."
        }
        "password" => "password\n\nOlder copies still use their previous passwords.",
        "list" => "list\n\nDisplay the public index without unlocking the vault.",
        "create" => {
            "create NAME (--mainnet | --testnet) [--from ACCOUNT]\n\nGenerate 12 recovery words. With --from, reuse the same key on the other network."
        }
        "import" => {
            "import NAME (--mainnet | --testnet)\n\nEnter 12 or 24 words at the hidden prompt. Only V5R1 is supported.\nMultichain path: m/44'/607'/0'. Check the restored address before use."
        }
        "export" => {
            "export NAME\n\nReveal the recovery words and any original mnemonic passphrase. Do not share them."
        }
        "rename" => "rename NAME NEW_NAME",
        "remove" => "remove NAME\n\nRemoves the local record only. Keep a recovery backup first.",
        "info" => "info ADDRESS [--testnet] [--json]",
        "history" => {
            "history ADDRESS [--limit N] [--from YYYY-MM-DD] [--failed]\n                        [--address COUNTERPARTY] [--testnet] [--json]\n\nFilter the latest N transactions (default 20, maximum 1000) from the optional UTC date.\nAmounts show net GRAM message value before fees."
        }
        "transaction" => {
            "transaction HASH [--testnet] [--messages | --raw | --boc | --json]\n\nUse a hex or Base64 transaction hash. --raw displays message cells.\nRedirect --boc to a file for a hash-verified ordinary transaction.\nExport fails when indexed fields cannot reproduce the transaction hash."
        }
        "trace" => {
            "trace HASH [--testnet] [--json]\n\nFollow a transaction hash through its execution tree."
        }
        "contract" => {
            "contract NAME|ADDRESS (--code | --data | --methods) [--testnet] [--json]\n\nCode and data are Base64 BoCs. Method names are hints for known IDs."
        }
        "get" => {
            "get NAME|ADDRESS METHOD [--testnet] [--json]\n\nRun a read-only getter with an empty argument stack."
        }
        "verify" => {
            "verify NAME MESSAGE SIGNATURE\n  vimmer wallet verify quantum NAME\n\nCheck a Base64 text signature against the named account's public key and address."
        }
        _ => return None,
    })
}

fn arguments(args: &[OsString]) -> Result<Vec<&str>> {
    args.iter()
        .map(|s| s.to_str().ok_or_else(|| "invalid wallet argument".into()))
        .collect()
}

pub(super) fn help(args: &[OsString]) -> Result<()> {
    let args = arguments(args)?;
    let Some((&first, rest)) = args.split_first() else {
        println!("{HELP}");
        return Ok(());
    };
    let usage = if first == "verify" && matches!(rest, ["quantum"] | ["quantum", _]) {
        QUANTUM_HELP
    } else if let Some(usage) = utility_usage(first) {
        usage
    } else {
        validate_name(first)?;
        match rest {
            [] => ACCOUNT_HELP,
            ["info", ..] => "NAME info [--testnet] [--json]",
            ["history", ..] => {
                "NAME history [--limit N] [--from YYYY-MM-DD] [--failed]\n                        [--address COUNTERPARTY] [--testnet] [--json]\n\nFilter the latest N transactions (default 20, maximum 1000) from the optional UTC date.\nAmounts show net GRAM message value before fees. Names use their saved network."
            }
            ["address", ..] => "NAME address",
            ["qr", ..] => "NAME qr",
            ["balance", ..] => "NAME balance",
            ["send", ..] => {
                "NAME send AMOUNT GRAM DESTINATION\n\nUse up to nine decimals. DESTINATION is a local name or a checksummed address\non the same network. Review the amount, address and estimated fee before authorizing."
            }
            ["deploy", ..] => {
                "NAME deploy COLLECTION --treasury NAME|ADDRESS --mint-price AMOUNT GRAM

Use an active testnet wallet and a testnet treasury. Minimum mint price: 0.05 GRAM.
Allow 1.2 GRAM for deployment and Controller authorization. Review each step
before signing. Rerun with the same arguments to check an interrupted deployment.
Only verified deployments are registered. Each new name gets a fresh deployment ID."
            }
            ["sign", ..] => {
                "NAME sign MESSAGE\n\nSign UTF-8 text using TON safeSign over a cell containing the wallet address\nand a string reference. The signature is Base64. Text arguments may enter shell history."
            }
            ["quantum"] | ["quantum", "register"] => QUANTUM_HELP,
            _ => return Err(Command::Wallet.usage_error("unknown account operation")),
        }
    };
    println!(
        "Manage TON Wallet V5R1 accounts and GRAM payments.\n\nUsage:\n  vimmer wallet {usage}"
    );
    Ok(())
}

fn path() -> Result<PathBuf> {
    match env::var_os("VIMMER_WALLET_VAULT") {
        Some(value) if value.is_empty() => Err("VIMMER_WALLET_VAULT cannot be empty".into()),
        Some(value) => Ok(value.into()),
        None => Ok(env::home_dir()
            .ok_or("cannot find home directory")?
            .join(".vimmer/wallet.vault")),
    }
}

fn prompt(label: &str) -> Result<Zeroizing<String>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() || !io::stderr().is_terminal() {
        return Err("wallet secrets require an interactive terminal without redirection".into());
    }
    Ok(Zeroizing::new(rpassword::prompt_password(label)?))
}

fn new_password() -> Result<Zeroizing<String>> {
    let first = prompt("New vault password: ")?;
    if first.is_empty() {
        return Err("password cannot be empty".into());
    }
    if first != prompt("Confirm vault password: ")? {
        return Err("passwords do not match".into());
    }
    Ok(first)
}

fn table(accounts: &[Account]) -> String {
    let width = accounts
        .iter()
        .map(|a| a.name.len())
        .max()
        .unwrap_or(0)
        .max(4);
    let mut lines = vec![format!("{:<width$}  NETWORK  ADDRESS", "NAME")];
    for account in accounts {
        lines.push(format!(
            "{:<width$}  {}  {}",
            account.name,
            account.network.name(),
            account.address
        ));
    }
    lines.join("\n")
}

fn recover(network: Network) -> Result<Recovery> {
    let words = prompt("Recovery words: ")?;
    let passphrase = prompt("Original mnemonic passphrase (Enter if none): ")?;
    let mut choices = Recovery::candidates(&words, &passphrase)?;
    if choices.len() == 1 {
        return Ok(choices.remove(0));
    }
    for choice in &choices {
        let label = match choice.scheme {
            Scheme::Native => "native",
            Scheme::Multichain => "multichain",
        };
        println!("{label:>10}:  {}", address(choice.public_key()?, network)?);
    }
    let selected = match prompt("Ambiguous phrase. Type native or multichain: ")?.as_str() {
        "native" => Scheme::Native,
        "multichain" => Scheme::Multichain,
        _ => return Err("import cancelled".into()),
    };
    choices
        .into_iter()
        .find(|c| c.scheme == selected)
        .ok_or_else(|| "invalid scheme".into())
}

fn show(recovery: &Recovery) {
    println!("Recovery words:  {}", recovery.words);
    if !recovery.passphrase.is_empty() {
        println!("    Passphrase:  {}", recovery.passphrase);
    }
}

enum Action<'a> {
    Password,
    Create(&'a str, Network, Option<&'a str>),
    Import(&'a str, Network),
    Rename(&'a str, &'a str),
    Remove(&'a str),
    Export(&'a str),
}

fn parse<'a>(args: &[&'a str]) -> Result<Action<'a>> {
    let action = match args {
        ["password"] => return Ok(Action::Password),
        ["rename", name, new] => {
            validate_name(new)?;
            Action::Rename(name, new)
        }
        ["remove", name] => Action::Remove(name),
        ["export", name] => Action::Export(name),
        [op @ ("create" | "import"), name, flag, rest @ ..] => {
            let network = match *flag {
                "--mainnet" => Network::Mainnet,
                "--testnet" => Network::Testnet,
                _ => return Err(Command::Wallet.usage_error("specify --mainnet or --testnet")),
            };
            match (*op, rest) {
                ("import", []) => Action::Import(name, network),
                ("create", []) => Action::Create(name, network, None),
                ("create", ["--from", source]) => {
                    validate_name(source)?;
                    Action::Create(name, network, Some(source))
                }
                _ => return Err(Command::Wallet.usage_error("invalid account options")),
            }
        }
        _ => return Err(Command::Wallet.usage_error("invalid wallet command or arguments")),
    };
    validate_name(args[1])?;
    Ok(action)
}

pub(super) fn run(args: &[OsString]) -> Result<()> {
    if let Some(i) = args.iter().position(is_help) {
        return help(&args[..i]);
    }
    let args = arguments(args)?;
    if let Some((&first, rest)) = args.split_first()
        && utility_usage(first).is_none()
    {
        validate_name(first)?;
        return match rest {
            [] => explorer::run("info", first, &[], true),
            [op @ ("info" | "history"), flags @ ..] => explorer::run(op, first, flags, true),
            _ => operations::run(&path()?, &args),
        };
    }
    if let [
        op @ ("history" | "transaction" | "trace" | "contract" | "get" | "info"),
        input,
        rest @ ..,
    ] = args.as_slice()
    {
        return explorer::run(op, input, rest, false);
    }
    let path = path()?;
    match args.as_slice() {
        [] => return operations::overview(&Vault::list(&path)?),
        ["verify", ..] => return operations::run(&path, &args),
        ["list"] => {
            println!("{}", table(&Vault::list(&path)?));
            return Ok(());
        }
        ["init"] => {
            if path.try_exists()? {
                return Err("vault already exists".into());
            }
            Vault::init(&path, &new_password()?)?;
            println!("Created {}", path.display());
            return Ok(());
        }
        _ => {}
    }
    let action = parse(&args)?;
    if !path.try_exists()? {
        return Err("vault not found; run `vimmer wallet init`".into());
    }
    let password = prompt("Vault password: ")?;
    let mut vault = Vault::unlock(&path, &password)?;
    let accounts = &mut vault.accounts;
    let mut output = None;
    let mut generated = None;
    match action {
        Action::Password => return vault.save(&new_password()?),
        Action::Export(name) => {
            show(accounts.recovery(name)?);
            return Ok(());
        }
        Action::Create(name, network, source) => {
            if let Some(source) = source {
                accounts.counterpart(name, network, source)?;
            } else {
                let recovery = Recovery::generate()?;
                generated = Some(Zeroizing::new(recovery.words.clone()));
                accounts.import(name, network, recovery)?;
            }
            output = Some(accounts.get(name)?.clone());
        }
        Action::Import(name, network) => {
            accounts.import(name, network, recover(network)?)?;
            output = Some(accounts.get(name)?.clone());
        }
        Action::Rename(name, new) => accounts.rename(name, new)?,
        Action::Remove(name) => accounts.remove(name)?,
    }
    vault.save(&password)?;
    if let Some(account) = output {
        println!("{}", table(&[account]));
    }
    if let Some(words) = generated {
        println!(
            "Recovery words:  {}\nKeep these words private and back them up offline.",
            words.as_str()
        );
    }
    Ok(())
}
