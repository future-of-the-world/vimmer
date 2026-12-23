mod explorer;
mod operations;
mod sync;
use super::{
    Command, Result,
    display::{self, wallet_output},
    is_help,
};
use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
};
use sync::View;
use vimmer_wallet::{Account, Network, Recovery, Scheme, Vault, address, validate_name};
use zeroize::Zeroizing;

pub(super) const HELP: &str = "Manage TON Wallet V5R1 accounts and GRAM payments.

Usage:
  vimmer wallet [--sync] [--verbose]
  vimmer wallet COMMAND
  vimmer wallet --name NAME [OPERATION]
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
  NAME info     Show account details and on-chain state
  NAME address  Print a receiving address
  NAME qr       Show a receiving QR code
  NAME balance  Show the GRAM balance
  NAME history  Browse and filter account transactions
  NAME send     Send GRAM to an account or address
  NAME sign     Sign text with this wallet
  NAME quantum  Inspect or register quantum backup commitments
  NAME deploy   Deploy a testnet collection

Defaults:
  No command   Show cached balances for all accounts (wallet.cache beside the default vault)
  NAME         Show account information
  NAME --help  Show account operations
  --name NAME  Select an account even when its name matches a command

Synchronization:
  Default      Show cached data immediately, then refresh silently in the background.
  --sync       Refresh before display. Exit with status 1 if the refresh fails.
  --verbose    Show update times, last errors and API key warnings on stderr.
  Applies to   Overview, NAME, NAME info, NAME balance and NAME quantum
  Offline      Failed lookups keep previous values. — means no cached value.
  Exceptions   List stays offline. JSON, exploration and financial operations stay live.

Networks:
  Accounts     Always use the saved network
  Addresses    Mainnet unless the address is testnet-only
  --testnet    Select testnet for public queries

TON Center:
  Mainnet    VIMMER_TONCENTER_MAINNET_API_KEY
  Testnet    VIMMER_TONCENTER_TESTNET_API_KEY
  Keys       Optional. Faster requests on the corresponding network only.
  Fallback   Missing or rejected keys trigger an anonymous lookup.
  Broadcast  Signed messages are never retried automatically.

Vault:
  Location     ~/.vimmer/wallet.vault
  Override     VIMMER_WALLET_VAULT

Security:
  Public       Names, networks, addresses and public keys need no password.
  Encrypted    Recovery phrases and mnemonic passphrases
  Warning      Keep the vault private. Anyone with a copy can try passwords offline.";

const ACCOUNT_HELP: &str = "NAME [OPERATION] [--sync] [--verbose]

Operations:
  info     Show account details and on-chain state (default)
  address  Print a receiving address
  qr       Show a receiving QR code
  balance  Show the GRAM balance
  history  Browse and filter account transactions
  send     Send GRAM to an account or address
  sign     Sign text with this wallet
  quantum  Inspect or register quantum backup commitments
  deploy   Deploy a testnet Vimmer collection

Syntax:
  vimmer wallet NAME send AMOUNT GRAM DESTINATION
  vimmer wallet NAME sign MESSAGE
  vimmer wallet NAME quantum [register]
  vimmer wallet NAME deploy COLLECTION --treasury NAME|ADDRESS --mint-price AMOUNT GRAM";

const QUANTUM_HELP: &str = "NAME quantum [--sync] [--verbose]
  vimmer wallet NAME quantum register
  vimmer wallet verify quantum NAME

Operations:
  Status    Check public registration without unlocking the vault
  Register  Publish TEP-911 commitments in a self-transfer
  Verify    Check both published keys against the recovery phrase

Registration:
  Amount    0.001 GRAM plus network fees
  Privacy   Reusing commitments can link accounts across networks.
  Limits    Ordinary signing is unchanged. Recovery is not guaranteed.";

fn state_label(state: vimmer_wallet::Status) -> &'static str {
    match state {
        vimmer_wallet::Status::Active => "Active",
        vimmer_wallet::Status::Uninitialized => "Uninitialized",
        vimmer_wallet::Status::Frozen => "Frozen",
    }
}

const HISTORY_OPTIONS: &str = "[--limit N] [--from YYYY-MM-DD] [--failed]
    [--address COUNTERPARTY] [--testnet] [--json]

Filters:
  --limit N       Latest transactions to inspect (1–1000; default: 20)
  --from DATE     Start at midnight UTC on YYYY-MM-DD
  --failed        Show failed transactions only
  --address       Filter by counterparty address

Output:
  Amount          Net GRAM message value before fees
  --json          Print matching records as JSON";

fn utility_usage(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "init" => {
            "init

Security:
  Password  Choose a strong, unique passphrase.
  Files     Existing files are never overwritten."
        }
        "password" => {
            "password

Security:
  Backups   Older vault copies still use their previous passwords."
        }
        "list" => {
            "list

Access:
  Offline   Display the public index without unlocking the vault."
        }
        "create" => {
            "create NAME (--mainnet | --testnet) [--from ACCOUNT]

Keys:
  Default         Generate 12 recovery words
  --from ACCOUNT  Reuse the same key on the other network"
        }
        "import" => {
            "import NAME (--mainnet | --testnet)

Recovery:
  Wallet       V5R1 only
  Words        Enter 12 or 24 English words at the hidden prompt.
  Multichain   m/44'/607'/0'
  Check        Verify the restored address before use."
        }
        "export" => {
            "export NAME

Security:
  Reveals   Recovery words and any original mnemonic passphrase
  Warning   Do not share them or expose the terminal to others."
        }
        "rename" => "rename NAME NEW_NAME",
        "remove" => {
            "remove NAME

Removal:
  Scope     Local record only
  Backup    Keep a recovery backup before removing the account."
        }
        "info" => "info ADDRESS [--testnet] [--json]",
        "history" => "history ADDRESS",
        "transaction" => {
            "transaction HASH [--testnet] [--messages | --raw | --boc | --json]

Input:
  HASH        Hex or Base64 transaction hash

Output modes:
  --messages  Include incoming and outgoing messages
  --raw       Display message cells
  --json      Print the transaction as JSON
  --boc       Redirect a hash-verified ordinary transaction to a binary file

Verification:
  Export fails if indexed fields cannot reproduce the transaction hash."
        }
        "trace" => {
            "trace HASH [--testnet] [--json]

Input:
  HASH  Transaction hash to follow through its execution tree"
        }
        "contract" => {
            "contract NAME|ADDRESS (--code | --data | --methods) [--testnet] [--json]

Views:
  --code     Contract code as a Base64 BoC
  --data     Contract data as a Base64 BoC
  --methods  Method IDs with name hints for known IDs"
        }
        "get" => {
            "get NAME|ADDRESS METHOD [--testnet] [--json]

Execution:
  METHOD  Read-only getter with an empty argument stack"
        }
        "verify" => {
            "verify NAME MESSAGE SIGNATURE
  vimmer wallet verify quantum NAME

Verification:
  Text     Check a Base64 signature against the account public key and address offline.
  Quantum  Check the published commitments against the local reserve keys."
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
    let mut topic = args.as_slice();
    while let [rest @ .., "--sync" | "--verbose"] = topic {
        topic = rest;
    }
    let Some((&first, rest)) = topic.split_first() else {
        display::page(HELP);
        return Ok(());
    };
    let selected = Command::Wallet.named(topic)?;
    let account_usage = |rest: &[&str]| -> Result<&'static str> {
        Ok(match rest {
            [] => ACCOUNT_HELP,
            ["info", ..] => {
                "NAME info [--testnet] [--sync] [--verbose]\n  vimmer wallet NAME info [--testnet] --json"
            }
            ["history", ..] => "NAME history",
            ["address", ..] => "NAME address",
            ["qr", ..] => "NAME qr",
            ["balance", ..] => "NAME balance [--sync] [--verbose]",
            ["send", ..] => {
                "NAME send AMOUNT GRAM DESTINATION

Arguments:
  AMOUNT       Positive GRAM amount with up to nine decimals
  DESTINATION  Local name or checksummed address on the same network

Authorization:
  Review the amount, address and estimated fee before signing."
            }
            ["deploy", ..] => {
                "NAME deploy COLLECTION --treasury NAME|ADDRESS --mint-price AMOUNT GRAM

Arguments:
  NAME                 Active testnet administrator wallet
  COLLECTION           Local collection name

Required options:
  --treasury           Testnet wallet name or address
  --mint-price N GRAM  Price per drawing (minimum: 0.05 GRAM)

Deployment:
  Balance        Allow 1.2 GRAM for deployment and Controller authorization.
  Identity       A fresh deployment ID is generated for each new collection.
  Authorization  Review each transaction before signing.
  Registration   Automatic after verification
  Recovery       Repeat the same command to check an interrupted deployment.

Example:
  vimmer wallet alice deploy genesis --treasury bob --mint-price 1 GRAM"
            }
            ["sign", ..] => {
                "NAME sign MESSAGE

Signing:
  Message    UTF-8 text (1–16384 bytes)
  Format     TON safeSign over a cell with the wallet address and a string reference
  Signature  Base64
  Privacy    Text arguments may enter shell history."
            }
            ["quantum"] | ["quantum", "register"] => QUANTUM_HELP,
            _ => return Err(Command::Wallet.usage_error("unknown account operation")),
        })
    };
    let usage = if let Some((_, operations)) = selected {
        account_usage(operations)?
    } else if first == "verify" && matches!(rest, ["quantum"] | ["quantum", _]) {
        QUANTUM_HELP
    } else if let Some(usage) = utility_usage(first) {
        usage
    } else {
        validate_name(first)?;
        account_usage(rest)?
    };
    let options = if matches!(usage, "history ADDRESS" | "NAME history") {
        format!(" {HISTORY_OPTIONS}")
    } else {
        String::new()
    };
    let network = if usage == "NAME history" {
        "\n\nNetwork:\n  Account  Always use its saved network."
    } else {
        ""
    };
    let sync = if usage.contains("[--sync]") {
        "\n\nCached views (overview, info, balance, quantum status):\n  Default    Show cached data, then refresh silently. — means no cached value.\n  --sync     Wait for a refresh. Failed lookups retain old values and exit 1.\n  --verbose  Show the last completed attempt, update times and warnings on stderr.\n  --json     For info only: always live, without cache options."
    } else {
        ""
    };
    let usage = if selected.is_some() {
        format!(
            "--name {}",
            usage.replace("vimmer wallet NAME", "vimmer wallet --name NAME")
        )
    } else {
        usage.to_owned()
    };
    display::page(&format!(
        "Manage TON Wallet V5R1 accounts and GRAM payments.\n\nUsage:\n  vimmer wallet {usage}{options}{network}{sync}"
    ));
    Ok(())
}

pub(super) fn path() -> Result<PathBuf> {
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
        return Err("Wallet secrets require an interactive terminal without redirection.\n\nRun the command directly in a terminal, without pipes or redirects.".into());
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

/// A collection upgrade signs with a wallet account. Keep the password prompt,
/// the account-unchanged check and the cache refresh in one place.
pub(in crate::cli) fn authorize<'a>(
    path: &'a Path,
    source: &Account,
    label: &str,
) -> Result<Vault<'a>> {
    operations::unlock(path, source, label)
}

pub(in crate::cli) fn refreshed(addresses: &[&str]) {
    sync::after_transaction(addresses);
}

fn table(accounts: &[Account]) -> String {
    wallet_output::table(
        ["NAME", "NETWORK", "ADDRESS"],
        accounts
            .iter()
            .map(|a| [a.name.clone(), a.network.name().into(), a.address.clone()]),
        &[],
    )
}

fn recover(network: Network) -> Result<Recovery> {
    let words = prompt("Recovery words: ")?;
    let passphrase = prompt("Original mnemonic passphrase (Enter if none): ")?;
    let mut choices = Recovery::candidates(&words, &passphrase)?;
    if choices.len() == 1 {
        return Ok(choices.remove(0));
    }
    let mut candidates = Vec::new();
    for choice in &choices {
        let label = match choice.scheme {
            Scheme::Native => "native",
            Scheme::Multichain => "multichain",
        };
        candidates.push((label, address(choice.public_key()?, network)?));
    }
    println!("{}", wallet_output::fields(&candidates));
    let selected = match prompt("Ambiguous phrase. Type native or multichain: ")?.as_str() {
        "native" => Scheme::Native,
        "multichain" => Scheme::Multichain,
        _ => {
            return Err(
                vimmer_wallet::Warning("Import cancelled. No account was added.".into()).into(),
            );
        }
    };
    choices
        .into_iter()
        .find(|c| c.scheme == selected)
        .ok_or_else(|| "invalid scheme".into())
}

fn show(recovery: &Recovery) {
    println!("Recovery words  {}", recovery.words);
    if !recovery.passphrase.is_empty() {
        println!("Passphrase      {}", recovery.passphrase);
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
                _ => return Err(Command::Wallet.usage_error(format!("For {op}, specify --mainnet or --testnet. Example: vimmer wallet {op} alice --testnet"))),
            };
            match (*op, rest) {
                ("import", []) => Action::Import(name, network),
                ("create", []) => Action::Create(name, network, None),
                ("create", ["--from", source]) => {
                    validate_name(source)?;
                    Action::Create(name, network, Some(source))
                }
                _ => return Err(Command::Wallet.usage_error(format!("Found invalid account options. See `vimmer wallet {op} --help` for supported options."))),
            }
        }
        _ => {
            if let Some(op) = args.first()
                && let Some(syntax) = utility_usage(op).and_then(|u| u.lines().next())
            {
                return Err(format!("Invalid arguments for {op}.\n\nUsage:\n  vimmer wallet {syntax}\n\nTry `vimmer wallet {op} --help` for details.").into());
            }
            return Err(Command::Wallet.usage_error("invalid wallet command or arguments"));
        }
    };
    validate_name(args[1])?;
    Ok(action)
}

fn account_operand(name: &str) -> std::borrow::Cow<'_, str> {
    if utility_usage(name).is_some() {
        format!("--name {name}").into()
    } else {
        name.into()
    }
}

fn account_operation(name: &str, args: &[&str]) -> Result<()> {
    match args {
        [] | ["--sync" | "--verbose", ..] => sync::run(View::Info, Some(name), args),
        ["info", flags @ ..] if !flags.contains(&"--json") => {
            sync::run(View::Info, Some(name), flags)
        }
        ["balance", flags @ ..] => sync::run(View::Balance, Some(name), flags),
        ["quantum", flags @ ..] if flags.first() != Some(&"register") => {
            sync::run(View::Quantum, Some(name), flags)
        }
        [op @ ("info" | "history"), flags @ ..] => explorer::run(op, name, flags, true),
        _ => operations::run(&path()?, name, args),
    }
}

pub(super) fn run(args: &[OsString]) -> Result<()> {
    if let Some(i) = args.iter().position(is_help) {
        return help(&args[..i]);
    }
    let args = arguments(args)?;
    if matches!(args.as_slice(), [] | ["--sync" | "--verbose", ..]) {
        return sync::run(View::Overview, None, &args);
    }
    if let Some((name, operations)) = Command::Wallet.named(&args)? {
        return account_operation(name, operations);
    }
    if let Some((&first, rest)) = args.split_first()
        && utility_usage(first).is_none()
    {
        validate_name(first)?;
        return account_operation(first, rest);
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
        ["verify", rest @ ..] => return operations::verify(&path, rest),
        ["list"] => {
            println!("{}", table(&Vault::list(&path)?));
            return Ok(());
        }
        ["init"] => {
            if path.try_exists()? {
                return Err(format!(
                    "Vault already exists at {}. Run `vimmer wallet list` to see its accounts.",
                    path.display()
                )
                .into());
            }
            Vault::init(&path, &new_password()?)?;
            println!("Created {}", path.display());
            return Ok(());
        }
        _ => {}
    }
    let action = parse(&args)?;
    if !path.try_exists()? {
        return Err(format!("Vault not found at {path:?}.\n\nCheck VIMMER_WALLET_VAULT or run `vimmer wallet init` to create a new vault.").into());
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
            "\nRecovery words  {}\n\nKeep these words private and back them up offline.",
            words.as_str()
        );
    }
    Ok(())
}
