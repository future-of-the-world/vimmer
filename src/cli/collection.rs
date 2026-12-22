use super::{Command, Result, display, is_help};
use std::ffi::OsString;
use vimmer_wallet::{
    Toncenter,
    collection::{Collection, Registry},
};

pub(super) const HELP: &str = "Manage named Vimmer collections.

Usage:
  vimmer collection
  vimmer collection list
  vimmer collection add NAME ADDRESS
  vimmer collection rename NAME NEW_NAME
  vimmer collection remove NAME
  vimmer collection NAME [info | address]

Local storage:
  Registry  ~/.vimmer/collections.json
  Offline   List collections or print an address without a network request.
  Changes   Rename and remove affect only this local registry.

Verification:
  Network   Determined by the checksummed address
  Check     Add and info verify the active Collection code hash.
  Limits    A match does not establish ownership or official provenance.";

pub(super) fn registry() -> Result<Registry> {
    let home = std::env::home_dir().ok_or("cannot find home directory")?;
    Registry::open(&home.join(".vimmer/collections.json"))
}

pub(super) fn show(entry: &Collection) {
    println!(
        "{}",
        display::fields(&[
            ("Collection", entry.name.clone()),
            ("Network", entry.network.name().into()),
            ("Address", entry.address.clone()),
            ("Status", "Verified".into())
        ])
    );
}

pub(super) fn run(args: &[OsString]) -> Result<()> {
    if args.iter().any(is_help) {
        display::page(HELP);
        return Ok(());
    }
    let args = args
        .iter()
        .map(|s| s.to_str().ok_or("invalid collection argument"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut registry = registry()?;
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
            show(registry.get(name)?);
        }
        ["rename", name, new] => registry.rename(name, new)?,
        ["remove", name] => registry.remove(name)?,
        ["add" | "rename" | "remove" | "list", ..] => {
            return Err(Command::Collection.usage_error("invalid collection arguments"));
        }
        [name, "address"] => println!("{}", registry.get(name)?.address),
        [name] | [name, "info"] => {
            let entry = registry.get(name)?;
            entry.verify(&mut Toncenter::default()).map_err(|e| {
                format!(
                    "Cannot verify collection '{name}' ({}).\n\nReason:  {e}",
                    entry.network.name()
                )
            })?;
            show(entry);
        }
        _ => return Err(Command::Collection.usage_error("invalid collection arguments")),
    }
    Ok(())
}
