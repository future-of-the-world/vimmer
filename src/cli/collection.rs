use super::{
    Command, Result,
    display::{self, wallet_output},
    is_help, wallet,
};
use std::ffi::OsString;
use vimmer_wallet::{
    Toncenter, Vault, Warning,
    collection::{Collection, Registry},
    upgrade::Upgrade,
};

pub(super) const HELP: &str = "Manage named Vimmer collections.

Usage:
  vimmer collection
  vimmer collection list
  vimmer collection add NAME ADDRESS
  vimmer collection rename NAME NEW_NAME
  vimmer collection remove NAME
  vimmer collection --name NAME [info | address | upgrade validator]
  vimmer collection NAME [info | address | upgrade validator]

Options:
  --name NAME  Select a collection even when its name matches a command

Local storage:
  Registry  ~/.vimmer/collections.json
  Offline   List collections or print an address without a network request.
  Changes   Rename and remove affect only this local registry.

Verification:
  Network   Determined by the checksummed address
  Check     Add and info verify the active Collection code hash.
  Limits    A match does not establish ownership or official provenance.

Upgrades:
  Testnet   NAME upgrade validator replaces the Validator with the code embedded in this CLI.
  Details   See `vimmer collection NAME upgrade --help`.";

const UPGRADE_HELP: &str = "Replace a collection's Validator with the release embedded in this CLI.

Usage:
  vimmer collection NAME upgrade validator

Arguments:
  NAME        Local testnet collection
  validator   The only component that can be upgraded

Steps (each reviewed before signing):
  Deploy      A new Validator from the code embedded in this CLI, funded with 0.1 GRAM
  Switch      Point the Controller at it (0.05 GRAM)
  Inherit     Retire the previous Validator into it (0.05 GRAM); 0.04 GRAM stays there

Checks:
  Current     A different approved Validator using geometry IDs; byte-ID collections cannot upgrade
  Controller  Active, embedded Controller code, bound to the collection, not paused
  Admin       The Controller's admin must be an account in this vault with 0.2 GRAM plus fees

Recovery:
  Repeat the same command to continue from the first unfinished step.
  Earlier mint requests finish on their original Validator.

Example:
  vimmer collection genesis upgrade validator";

/// `vimmer help collection [NAME [OPERATION]]` and the `--help` pages.
pub(super) fn help(args: &[OsString]) -> Result<()> {
    let args = args
        .iter()
        .map(|s| s.to_str().ok_or("invalid collection argument"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let selection = Command::Collection.named(&args)?;
    let operations = selection.map_or(args.as_slice(), |(_, operations)| operations);
    if !operations.contains(&"upgrade") {
        display::page(HELP);
        return Ok(());
    }
    // The explicit selector is spelled out wherever the shorthand would be.
    let page = match selection {
        Some(_) => UPGRADE_HELP.replacen(
            "vimmer collection NAME upgrade validator",
            "vimmer collection --name NAME upgrade validator",
            2,
        ),
        None => UPGRADE_HELP.to_owned(),
    };
    display::page(&page);
    Ok(())
}

pub(super) fn registry() -> Result<Registry> {
    let home = std::env::home_dir().ok_or("cannot find home directory")?;
    Registry::open(&home.join(".vimmer/collections.json"))
}

pub(super) fn summary(entry: &Collection) -> String {
    display::fields(&identity(entry))
}

fn identity(entry: &Collection) -> Vec<(&'static str, String)> {
    vec![
        ("Collection", entry.name.clone()),
        ("Network", entry.network.name().into()),
        ("Address", entry.address.clone()),
        ("Status", "Verified".into()),
    ]
}

// One block for the collection and the upgrade result, so every value starts
// behind the longest label of either.
fn report(entry: &Collection, fields: Vec<(&'static str, String)>) -> String {
    wallet_output::fields(&rows(entry, fields))
}

fn rows(entry: &Collection, fields: Vec<(&'static str, String)>) -> Vec<(&'static str, String)> {
    identity(entry).into_iter().chain(fields).collect()
}

fn selected(registry: &mut Registry, name: &str, args: &[&str]) -> Result<()> {
    match args {
        ["address"] => println!("{}", registry.get(name)?.address),
        [] | ["info"] => {
            let entry = registry.get(name)?;
            entry.verify(&mut Toncenter::default()).map_err(|e| {
                format!(
                    "Cannot verify collection '{name}' ({}).\n\nReason:  {e}",
                    entry.network.name()
                )
            })?;
            println!("{}", summary(entry));
        }
        ["upgrade"] => {
            return Err(Command::Collection.usage_error("upgrade requires a component: validator"));
        }
        ["upgrade", component, args @ ..] => upgrade(registry, name, component, args)?,
        _ => return Err(Command::Collection.usage_error("invalid collection arguments")),
    }
    Ok(())
}

// Deploy the embedded Validator release, switch the Controller, then carry the
// previous Validator's balance over. Re-entering the command continues from the
// first step that is not yet visible on chain.
fn upgrade(registry: &mut Registry, name: &str, component: &str, args: &[&str]) -> Result<()> {
    if component != "validator" {
        return Err(Command::Collection.usage_error(format!(
            "unknown component {component:?}: only validator can be upgraded"
        )));
    }
    if !args.is_empty() {
        return Err(Command::Collection.usage_error("upgrade validator takes no arguments"));
    }
    let path = wallet::path()?;
    if !path.try_exists()? {
        return Err(format!("Vault not found at {path:?}.\n\nCheck VIMMER_WALLET_VAULT or run `vimmer wallet init` to create a new vault.").into());
    }
    let index = Vault::list(&path)?;
    let mut rpc = Toncenter::default();
    let upgrade = Upgrade::prepare(registry, &index, &mut rpc, name)?;
    if upgrade.finished() {
        upgrade.settle(registry)?;
        println!(
            "{}",
            report(
                registry.get(name)?,
                vec![(
                    "Validator",
                    format!("{}  already on the embedded release", upgrade.current()),
                )],
            )
        );
        return Ok(());
    }
    println!("{}", wallet_output::fields(&upgrade.review_fields()));
    let source = upgrade.admin().clone();
    let vault = wallet::authorize(&path, &source, "Vault password to review the upgrade: ")?;
    let outcome = upgrade.execute(registry, &mut rpc, &vault.accounts, |step, amount, fee| {
        wallet_output::interactive_section(&wallet_output::fields(&[
            (step, format!("{amount} GRAM")),
            ("Estimated wallet fee", format!("{fee} GRAM")),
        ]));
        eprint!("Type yes to authorize: ");
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if answer.trim() != "yes" {
            return Err(Warning(format!("{step} cancelled. This step was not submitted.")).into());
        }
        Ok(())
    })?;
    wallet::refreshed(&[&source.address]);
    println!("{}", report(&outcome.collection, outcome.fields));
    Ok(())
}

pub(super) fn run(args: &[OsString]) -> Result<()> {
    let help = args.iter().position(is_help);
    let topic = if let Some(i) = help { &args[..i] } else { args };
    if help.is_some() {
        return self::help(topic);
    }
    let args = topic
        .iter()
        .map(|s| s.to_str().ok_or("invalid collection argument"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let selection = Command::Collection.named(&args)?;
    let mut registry = registry()?;
    if let Some((name, operations)) = selection {
        return selected(&mut registry, name, operations);
    }
    match args.as_slice() {
        [] | ["list"] => {
            println!(
                "{}",
                display::table(
                    ["NAME", "NETWORK", "ADDRESS"],
                    registry.list().iter().map(|entry| [
                        entry.name.clone(),
                        entry.network.name().into(),
                        entry.address.clone()
                    ]),
                    &[]
                )
            );
        }
        ["add", name, address] => {
            let entry = Collection::new(name, address)?;
            registry
                .add(&mut Toncenter::default(), entry)
                .map_err(|e| format!("Cannot add collection {name:?}.\n\nReason:  {e}"))?;
            println!("{}", summary(registry.get(name)?));
        }
        ["rename", name, new] => registry.rename(name, new)?,
        ["remove", name] => registry.remove(name)?,
        ["upgrade", ..] => {
            return Err(Command::Collection
                .usage_error("select a collection: vimmer collection NAME upgrade validator"));
        }
        ["add" | "rename" | "remove" | "list", ..] => {
            return Err(Command::Collection.usage_error("invalid collection arguments"));
        }
        [name, operations @ ..] => return selected(&mut registry, name, operations),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vimmer_wallet::explorer::TonAddress;

    #[test]
    fn upgrade_report_aligns_every_value_behind_the_longest_label() {
        let entry = Collection::new(
            "genesis",
            &TonAddress::new(0, [1; 32].into()).to_base64(false, true, true),
        )
        .unwrap();
        let text = display::fields(&rows(
            &entry,
            vec![
                ("Validator", "kQ…  0.459308280 GRAM".into()),
                ("Inherited", "0.309912065 GRAM".into()),
                (
                    "Previous validator",
                    "kQ…  0.040000000 GRAM retained".into(),
                ),
            ],
        ));
        // In the plain layout every value follows its label's padding directly.
        let starts: Vec<usize> = text
            .lines()
            .map(|line| {
                let colon = line.find(':').unwrap() + 1;
                colon + line[colon..].len() - line[colon..].trim_start().len()
            })
            .collect();
        assert_eq!(starts.len(), 7);
        assert!(starts.iter().all(|&start| start == starts[0]), "{text}");
        // "Previous validator" is the longest label; every other label is padded to it.
        let expected = format!("Inherited:{}0.309912065 GRAM", " ".repeat(11));
        assert!(text.contains(&expected), "{text}");
    }
}
