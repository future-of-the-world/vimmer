//! V5R1 accounts, GRAM transfers and text signing. Only public records are available before authentication.
pub mod cache;
pub mod collection;
pub mod explorer;
mod mnemonic;
mod network;
mod quantum;
mod signing;
mod transfer;
mod vault;

pub use mnemonic::{Recovery, Scheme, address};
pub use network::{Gram, ProviderIssue, State, Status, Toncenter, WalletSummary};

/// A partial result or uncertain submission. Remains a non-success exit for scripts.
#[derive(Debug)]
pub struct Warning(pub String);

impl std::fmt::Display for Warning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Warning {}
pub use quantum::QuantumBackup;
use serde::{Deserialize, Serialize};
pub use transfer::{Receipt, Transfer, deployment, upgrade};
pub use vault::Vault;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    Mainnet,
    Testnet,
}

impl Network {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mainnet => "mainnet",
            Self::Testnet => "testnet",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub network: Network,
    pub public_key: [u8; 32],
    pub address: String,
}

pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 64
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(
            "use 1–64 letters, digits, dots, underscores or hyphens (no leading hyphen)".into(),
        );
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Default)]
pub struct Accounts {
    #[serde(skip)]
    index: Vec<Account>,
    // One recovery record per signing key, regardless of network.
    keys: Vec<([u8; 32], Recovery)>,
}

impl Accounts {
    pub fn get(&self, name: &str) -> Result<&Account> {
        self.index
            .iter()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("Wallet account {name:?} does not exist. Run `vimmer wallet list` to see available accounts.").into())
    }

    pub fn recovery(&self, name: &str) -> Result<&Recovery> {
        let key = self.get(name)?.public_key;
        let (_, recovery) = self
            .keys
            .iter()
            .find(|(k, _)| *k == key)
            .ok_or("missing recovery material")?;
        if recovery.public_key()? != key {
            return Err("inconsistent recovery material".into());
        }
        Ok(recovery)
    }

    fn available(&self, name: &str) -> Result<()> {
        validate_name(name)?;
        if self.index.iter().any(|a| a.name == name) {
            return Err(format!(
                "Account '{name}' already exists. Choose another name or run `vimmer wallet list`."
            )
            .into());
        }
        Ok(())
    }

    fn add(&mut self, name: &str, network: Network, key: [u8; 32]) -> Result<()> {
        self.available(name)?;
        let address = address(key, network)?;
        if self.index.iter().any(|a| a.address == address) {
            return Err("account already exists on this network".into());
        }
        self.index.push(Account {
            name: name.into(),
            network,
            public_key: key,
            address,
        });
        Ok(())
    }

    pub fn import(&mut self, name: &str, network: Network, recovery: Recovery) -> Result<()> {
        let key = recovery.public_key()?;
        self.add(name, network, key)?;
        if !self.keys.iter().any(|(k, _)| *k == key) {
            self.keys.push((key, recovery));
        }
        Ok(())
    }

    pub fn counterpart(&mut self, name: &str, network: Network, source: &str) -> Result<()> {
        let original = self.get(source)?;
        if original.network == network {
            return Err("choose the opposite network for --from".into());
        }
        self.add(name, network, original.public_key)
    }

    pub fn rename(&mut self, name: &str, new: &str) -> Result<()> {
        self.available(new)?;
        self.index
            .iter_mut()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("Wallet account {name:?} does not exist. Run `vimmer wallet list` to see available accounts."))?
            .name = new.into();
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Result<()> {
        let key = self.get(name)?.public_key;
        self.index.retain(|a| a.name != name);
        if !self.index.iter().any(|a| a.public_key == key) {
            self.keys.retain(|(k, _)| *k != key);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
