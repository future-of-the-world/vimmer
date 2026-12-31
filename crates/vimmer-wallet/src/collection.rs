//! Public collection identities and interrupted deployment records. No signing keys.
use crate::{
    Network, Result, State, Status, Toncenter,
    explorer::{self, TonAddress},
    validate_name,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use ton_core::{cell::TonCell, traits::tlb::TLB};

pub(crate) const COLLECTION_HASH: &str = env!("VIMMER_COLLECTION_HASH");

fn supported_collection(hash: &str) -> bool {
    matches!(
        hash,
        COLLECTION_HASH | env!("VIMMER_ORIGINAL_COLLECTION_HASH")
    )
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Collection {
    pub name: String,
    pub network: Network,
    pub address: String,
}

pub(crate) fn friendly(input: &str) -> Result<(TonAddress, Network)> {
    if input.len() != 48 {
        return Err("expected a checksummed network-specific TON address".into());
    }
    let (address, network) = explorer::address(input, false)?;
    if address.workchain != 0 || address.is_zero() {
        return Err("expected a nonzero basechain address".into());
    }
    Ok((address, network))
}

impl Collection {
    pub fn new(name: &str, address: &str) -> Result<Self> {
        validate_name(name)?;
        let (addr, network) = friendly(address)?;
        Ok(Self {
            name: name.into(),
            network,
            address: addr.to_base64(network == Network::Mainnet, true, true),
        })
    }

    pub fn verify(&self, rpc: &mut Toncenter) -> Result<()> {
        let contract = rpc.contract(self.network, self.address.parse()?)?.data;
        verify_contract(&contract)
    }
}

/// The same checks as `verify` for a caller that already holds account state.
pub(crate) fn verify_state(state: &State) -> Result<()> {
    if !matches!(state.status, Status::Active) {
        return Err("Collection contract is not active. Check the address and network, or wait for deployment to complete.".into());
    }
    let code = state.code.as_deref().ok_or("missing collection code")?;
    if !supported_collection(&TonCell::from_boc_base64(code)?.hash()?.to_hex()) {
        return Err("Unsupported Collection code hash. Check that the address belongs to a supported Vimmer Collection.".into());
    }
    Ok(())
}

fn verify_contract(contract: &explorer::Contract) -> Result<()> {
    if contract.status != "active" {
        return Err("Collection contract is not active. Check the address and network, or wait for deployment to complete.".into());
    }
    let hash = contract.code_hash.ok_or("missing collection code hash")?;
    if !supported_collection(&hash.to_hex()) {
        return Err("Unsupported Collection code hash. Check that the address belongs to a supported Vimmer Collection.".into());
    }
    if let Some(code) = &contract.code_boc
        && TonCell::from_boc_base64(code)?.hash()? != &hash
    {
        return Err("inconsistent Collection code".into());
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub name: String,
    pub admin: String,
    pub treasury: String,
    pub price: String,
    pub id: [u8; 16],
    #[serde(default)]
    pub data_nonce: bool,
    pub deploy: Option<String>,
    pub authorize: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Records {
    collections: Vec<Collection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending: Vec<Pending>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    inheritance: Vec<Inheritance>,
}

/// A Validator whose balance transfer to its replacement is not yet complete.
/// Only public addresses: the Controller forgets the previous Validator as
/// soon as it is switched, so this is how a repeated command finds it again.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Inheritance {
    pub collection: String,
    pub previous: String,
    pub successor: String,
}

pub struct Registry {
    records: Records,
    path: PathBuf,
    _lock: File,
}

impl Registry {
    pub fn open(path: &Path) -> Result<Self> {
        let directory = path.parent().ok_or("missing collection directory")?;
        fs::create_dir_all(directory)?;
        let lock = File::create(path.with_extension("lock"))?;
        lock.try_lock().map_err(
            |_| "Collection registry is busy. Wait for the other collection operation to finish.",
        )?;
        let records: Records = match File::open(path) {
            Ok(file) => serde_json::from_reader(file)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Records::default(),
            Err(e) => return Err(e.into()),
        };
        let mut names = std::collections::HashSet::new();
        let mut addresses = std::collections::HashSet::new();
        for entry in &records.collections {
            let checked = Collection::new(&entry.name, &entry.address)?;
            if checked.network != entry.network
                || checked.address != entry.address
                || !names.insert(&entry.name)
                || !addresses.insert(&entry.address)
            {
                return Err("inconsistent collection registry".into());
            }
        }
        for pending in &records.pending {
            validate_name(&pending.name)?;
            if !names.insert(&pending.name) {
                return Err("duplicate pending deployment".into());
            }
        }
        let mut previous = std::collections::HashSet::new();
        for record in &records.inheritance {
            friendly(&record.previous)?;
            friendly(&record.successor)?;
            if record.previous == record.successor
                || !previous.insert(&record.previous)
                || !records
                    .collections
                    .iter()
                    .any(|c| c.name == record.collection)
            {
                return Err("inconsistent collection registry".into());
            }
        }
        Ok(Self {
            path: path.into(),
            records,
            _lock: lock,
        })
    }

    fn save(&self) -> Result<()> {
        let directory = self.path.parent().unwrap();
        let mut tmp = NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut tmp, &self.records)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        #[cfg(unix)]
        File::open(directory)?.sync_all()?;
        Ok(())
    }

    pub fn list(&self) -> &[Collection] {
        &self.records.collections
    }

    fn index(&self, name: &str) -> Result<usize> {
        self.list()
            .iter()
            .position(|c| c.name == name)
            .ok_or_else(|| format!("Collection {name:?} is not registered.\n\nRun `vimmer collection list` to see registered collections.").into())
    }

    pub fn get(&self, name: &str) -> Result<&Collection> {
        Ok(&self.list()[self.index(name)?])
    }

    pub(crate) fn available(&self, name: &str) -> Result<()> {
        validate_name(name)?;
        if self.index(name).is_ok() || self.pending(name).is_some() {
            return Err(format!(
                "Collection name '{name}' is already in use. Choose another name."
            )
            .into());
        }
        Ok(())
    }

    pub(crate) fn unique(&self, entry: &Collection) -> Result<()> {
        if self.list().iter().any(|c| c.address == entry.address) {
            return Err("Collection address already registered. Run `vimmer collection list` to find its local name.".into());
        }
        Ok(())
    }

    pub fn add(&mut self, rpc: &mut Toncenter, entry: Collection) -> Result<()> {
        self.available(&entry.name)?;
        self.unique(&entry)?;
        entry.verify(rpc)?;
        self.records.collections.push(entry);
        self.save()
    }

    pub fn rename(&mut self, name: &str, new: &str) -> Result<()> {
        let i = self.index(name)?;
        self.available(new)?;
        self.records.collections[i].name = new.into();
        self.save()
    }

    pub fn remove(&mut self, name: &str) -> Result<()> {
        let i = self.index(name)?;
        self.records.collections.remove(i);
        self.save()
    }

    pub(crate) fn pending(&self, name: &str) -> Option<&Pending> {
        self.records.pending.iter().find(|p| p.name == name)
    }

    pub(crate) fn checkpoint(&mut self, pending: Pending) -> Result<()> {
        self.records.pending.retain(|p| p.name != pending.name);
        self.records.pending.push(pending);
        self.save()
    }

    pub(crate) fn finish(&mut self, entry: Collection) -> Result<()> {
        self.unique(&entry)?;
        self.records.pending.retain(|p| p.name != entry.name);
        self.records.collections.push(entry);
        self.save()
    }

    pub(crate) fn inheritance(&self, previous: &str) -> Option<&Inheritance> {
        self.records
            .inheritance
            .iter()
            .find(|i| i.previous == previous)
    }

    /// The unfinished transfer, if any, that names this Validator as successor.
    pub(crate) fn inheritance_into(&self, successor: &str) -> Option<&Inheritance> {
        self.records
            .inheritance
            .iter()
            .find(|i| i.successor == successor)
    }

    // Written before the switch is broadcast, so a later run can always finish the transfer.
    pub(crate) fn pin(&mut self, record: Inheritance) -> Result<()> {
        self.records
            .inheritance
            .retain(|i| i.previous != record.previous);
        self.records.inheritance.push(record);
        self.save()
    }

    pub(crate) fn unpin(&mut self, previous: &str) -> Result<()> {
        if self.inheritance(previous).is_some() {
            self.records.inheritance.retain(|i| i.previous != previous);
            self.save()
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_recognized_active_collection_is_required() -> Result<()> {
        let address = TonAddress::new(0, [6; 32].into());
        let mut contract: explorer::Contract = serde_json::from_value(json!({
            "address":address.to_hex(),"status":"active","code_hash":COLLECTION_HASH
        }))?;
        verify_contract(&contract)?;
        contract.status = "frozen".into();
        assert!(verify_contract(&contract).is_err());
        contract.status = "active".into();
        contract.code_hash = Some([0; 32].into());
        assert!(verify_contract(&contract).is_err());
        contract.code_hash = None;
        assert!(verify_contract(&contract).is_err());
        Ok(())
    }

    #[test]
    fn identities_are_canonical_and_network_locked() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("collections.json");
        let mut registry = Registry::open(&path)?;
        assert!(Registry::open(&path).is_err());
        let address = TonAddress::new(0, [0xfe; 32].into());
        assert!(Collection::new("one", &address.to_hex()).is_err());
        let main = Collection::new("one", &address.to_base64(true, false, false))?;
        let test = Collection::new("two", &address.to_base64(false, false, true))?;
        assert!(Collection::new("list", &main.address).is_ok());
        registry.finish(main)?;
        assert!(registry.available("one").is_err());
        assert!(
            registry
                .unique(&Collection::new(
                    "another",
                    &address.to_base64(true, true, true)
                )?)
                .is_err()
        );
        registry.finish(test)?;
        assert!(registry.rename("two", "one").is_err());
        registry.rename("one", "originals")?;
        registry.remove("two")?;
        drop(registry);
        let registry = Registry::open(&path)?;
        assert_eq!(registry.list().len(), 1);
        assert!(registry.get("originals")?.network == Network::Mainnet);
        assert_eq!(
            registry.get("originals")?.address,
            address.to_base64(true, true, true)
        );
        drop(registry);
        let mut value: serde_json::Value = serde_json::from_reader(File::open(&path)?)?;
        value["collections"][0]["network"] = json!("testnet");
        fs::write(&path, value.to_string())?;
        assert!(Registry::open(&path).is_err());
        Ok(())
    }

    #[test]
    fn unfinished_inheritances_survive_reloads_and_older_files_load() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("collections.json");
        let address = |byte: u8| TonAddress::new(0, [byte; 32].into()).to_base64(false, true, true);
        let mut registry = Registry::open(&path)?;
        registry.finish(Collection::new("one", &address(1))?)?;
        let (previous, successor) = (address(2), address(3));
        assert!(registry.inheritance(&previous).is_none());
        registry.unpin(&previous)?;
        registry.pin(Inheritance {
            collection: "one".into(),
            previous: previous.clone(),
            successor: successor.clone(),
        })?;
        // A repeated pin replaces the destination rather than accumulating records.
        registry.pin(Inheritance {
            collection: "one".into(),
            previous: previous.clone(),
            successor: address(4),
        })?;
        drop(registry);
        let mut registry = Registry::open(&path)?;
        assert!(registry.inheritance_into(&successor).is_none());
        assert_eq!(
            registry.inheritance_into(&address(4)).unwrap().previous,
            previous
        );
        registry.unpin(&previous)?;
        assert!(registry.inheritance_into(&address(4)).is_none());
        drop(registry);
        for (field, value) in [
            ("collection", json!("another")),
            ("successor", json!(previous)),
        ] {
            let mut record = json!({"collection":"one","previous":previous,"successor":successor});
            record[field] = value;
            let mut records: serde_json::Value = serde_json::from_reader(File::open(&path)?)?;
            records["inheritance"] = json!([record, record]);
            if field == "successor" {
                records["inheritance"] = json!([record]);
            }
            fs::write(&path, records.to_string())?;
            assert!(Registry::open(&path).is_err(), "{field}");
        }
        // Registries written before inheritances existed have no such field.
        let mut records: serde_json::Value = serde_json::from_reader(File::open(&path)?)?;
        records.as_object_mut().unwrap().remove("inheritance");
        fs::write(&path, records.to_string())?;
        let registry = Registry::open(&path)?;
        assert_eq!(registry.list().len(), 1);
        Ok(())
    }
}
