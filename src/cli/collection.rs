use super::{Command, Result, is_help};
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

List and address read ~/.vimmer/collections.json offline. Add and info check
the active Collection code hash on the network encoded by the checksummed
address. This does not establish ownership or official provenance.
Rename and remove affect only this local registry.";

pub(super) fn registry() -> Result<Registry> {
    let home = std::env::home_dir().ok_or("cannot find home directory")?;
    Registry::open(&home.join(".vimmer/collections.json"))
}

fn show(entry: &Collection) {
    println!(
        "Collection: {}\n   Network: {}\n   Address: {}\n    Status: Verified",
        entry.name,
        entry.network.name(),
        entry.address
    );
}

pub(super) fn run(args: &[OsString]) -> Result<()> {
    if args.iter().any(is_help) {
        println!("{HELP}");
        return Ok(());
    }
    let args = args
        .iter()
        .map(|s| s.to_str().ok_or("invalid collection argument"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut registry = registry()?;
    match args.as_slice() {
        [] | ["list"] => {
            let width = registry
                .list()
                .iter()
                .map(|c| c.name.len())
                .max()
                .unwrap_or(0)
                .max(4);
            println!("{:<width$}  NETWORK  ADDRESS", "NAME");
            for entry in registry.list() {
                println!(
                    "{:<width$}  {}  {}",
                    entry.name,
                    entry.network.name(),
                    entry.address
                );
            }
        }
        ["add", name, address] => {
            let entry = Collection::new(name, address)?;
            registry.add(&mut Toncenter::default(), entry)?;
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
            entry.verify(&mut Toncenter::default())?;
            show(entry);
        }
        _ => return Err(Command::Collection.usage_error("invalid collection arguments")),
    }
    Ok(())
}
