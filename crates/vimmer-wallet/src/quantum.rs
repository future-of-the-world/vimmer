//! TEP-911 reserve-key commitments. Only public hashes survive derivation.
use crate::{
    Account, Accounts, Network, Recovery, Result, Scheme, Toncenter, network::Transaction,
};
use ml_dsa::Keypair;
use pbkdf2::pbkdf2_hmac;
use sha2::{Digest, Sha512};
use ton_core::{
    cell::{TonCell, TonHash},
    traits::tlb::TLB,
    types::TonAddress,
};
use zeroize::Zeroizing;

pub struct QuantumBackup {
    pub(crate) account: Account,
    ml: [u8; 64],
    slh: [u8; 64],
}

impl Accounts {
    pub fn quantum_backup(&self, name: &str) -> Result<QuantumBackup> {
        let recovery = self.recovery(name)?;
        let suffix = match recovery.scheme {
            Scheme::Multichain => " m/44'/607'/0'",
            Scheme::Native => "",
        };
        QuantumBackup::derive(self.get(name)?, recovery, suffix)
    }

    pub fn verify_quantum(
        &self,
        name: &str,
        rpc: &mut Toncenter,
    ) -> Result<(QuantumBackup, String)> {
        let backup = self.quantum_backup(name)?;
        if let Some(tx) = backup.publication(rpc)? {
            return Ok((backup, tx));
        }
        // TEP-911 §1.2 also permits BIP-39 publications without account separation.
        let recovery = self.recovery(name)?;
        if recovery.scheme == Scheme::Multichain {
            let unscoped_backup = QuantumBackup::derive(&backup.account, recovery, "")?;
            if let Some(tx) = unscoped_backup.publication(rpc)? {
                return Ok((unscoped_backup, tx));
            }
        }
        Err("no finalized publication matching both local reserve keys was found".into())
    }
}

fn seed<const N: usize>(root: &[u8; 64], label: &str, suffix: &str) -> Zeroizing<[u8; N]> {
    let mut bytes = Zeroizing::new([0; N]);
    pbkdf2_hmac::<Sha512>(
        root,
        format!("{label}{suffix}").as_bytes(),
        100_000,
        bytes.as_mut(),
    );
    bytes
}

impl QuantumBackup {
    pub const AMOUNT: crate::Gram = crate::Gram(1_000_000);

    fn derive(account: &Account, recovery: &Recovery, suffix: &str) -> Result<Self> {
        let root = recovery.root()?;
        let ml = {
            let bytes = seed::<32>(&root, "TON ML-DSA-44 seed", suffix);
            let key = ml_dsa::SigningKey::<ml_dsa::MlDsa44>::from_seed((&*bytes).into());
            Sha512::digest(key.verifying_key().encode()).into()
        };
        let slh = {
            // TEP-911 specifies the three FIPS 205 inputs directly, not an RNG.
            let bytes = seed::<72>(&root, "TON SLH-DSA-SHA2-192s seed", suffix);
            let key = slh_dsa::SigningKey::<slh_dsa::Sha2_192s>::slh_keygen_internal(
                &bytes[..24],
                &bytes[24..48],
                &bytes[48..],
            );
            Sha512::digest(key.verifying_key().to_bytes()).into()
        };
        Ok(Self {
            account: account.clone(),
            ml,
            slh,
        })
    }

    pub fn fingerprints(&self) -> [String; 2] {
        [&self.ml, &self.slh].map(|h| {
            format!(
                "{:02x}{:02x}{:02x}{:02x}...{:02x}{:02x}{:02x}{:02x}",
                h[0], h[1], h[2], h[3], h[60], h[61], h[62], h[63]
            )
        })
    }

    fn publication(&self, rpc: &mut Toncenter) -> Result<Option<String>> {
        let address = self.account.address.parse()?;
        let expected = *self.body()?.hash()?;
        let result = rpc.transactions(self.account.network, &expected.to_base64(), "out")?;
        Ok(result
            .transactions
            .iter()
            .find(|tx| published(tx, address, expected))
            .map(|tx| tx.hash.to_base64()))
    }

    pub(crate) fn body(&self) -> Result<TonCell> {
        let global_id: i32 = match self.account.network {
            Network::Mainnet => -239,
            Network::Testnet => -3,
        };
        let mut leaf = TonCell::builder();
        leaf.write_bits([2], 8)?;
        leaf.write_bits(self.slh, 512)?;
        let mut root = TonCell::builder();
        root.write_bits(b"RSVK\x02", 40)?;
        root.write_bits(global_id.to_be_bytes(), 32)?;
        self.account
            .address
            .parse::<TonAddress>()?
            .write(&mut root)?;
        root.write_bits([1], 8)?;
        root.write_bits(self.ml, 512)?;
        root.write_ref(leaf.build()?)?;
        Ok(root.build()?)
    }
}

// Compare the representation hash of the exact canonical record, binding both
// keys, address and network. The receiving transaction and value are immaterial.
pub(crate) fn published(tx: &Transaction, wallet: TonAddress, expected: TonHash) -> bool {
    tx.account == wallet
        && !tx.emulated
        && tx.finality == "finalized"
        && !tx.description.aborted
        && tx.out_msgs.iter().any(|m| {
            m.source == Some(wallet)
                && m.destination == Some(wallet)
                && m.bounced == Some(false)
                && m.message_content
                    .as_ref()
                    .is_some_and(|body| body.hash == expected)
        })
}

#[cfg(test)]
mod tests;
