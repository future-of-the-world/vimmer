use super::{Account, Accounts, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, Signer, VerifyingKey};
use sha2::{Digest, Sha256};
use tonlib_core::{cell::CellBuilder, types::TonAddress};

// @ton/core safeSign(beginCell().storeAddress(account).storeStringRefTail(text).endCell()).
// Bind the text to this network's wallet address. Never expose signing of arbitrary hashes.
fn text_hash(account: &Account, message: &str) -> Result<[u8; 32]> {
    if message.is_empty() || message.len() > 16_384 {
        return Err("message must contain 1 to 16384 UTF-8 bytes".into());
    }
    let mut tail = None;
    for chunk in message.as_bytes().chunks(127).rev() {
        let mut builder = CellBuilder::new();
        builder.store_slice(chunk)?;
        if let Some(next) = tail {
            builder.store_reference(&next)?;
        }
        tail = Some(builder.build()?.to_arc());
    }
    let cell = CellBuilder::new()
        .store_address(&TonAddress::from_base64_url(&account.address)?)?
        .store_reference(&tail.ok_or("missing message")?)?
        .build()?;
    Ok(Sha256::new()
        .chain_update(b"\xff\xffton-safe-sign-magic")
        .chain_update(cell.cell_hash().as_slice())
        .finalize()
        .into())
}

impl Accounts {
    pub fn sign_text(&self, name: &str, message: &str) -> Result<String> {
        let hash = text_hash(self.get(name)?, message)?;
        let key = self.recovery(name)?.signing_key()?;
        Ok(STANDARD.encode(key.sign(&hash).to_bytes()))
    }
}

impl Account {
    pub fn verify_text(&self, message: &str, signature: &str) -> Result<()> {
        let signature = Signature::from_slice(&STANDARD.decode(signature)?)?;
        VerifyingKey::from_bytes(&self.public_key)?
            .verify_strict(&text_hash(self, message)?, &signature)
            .map_err(|_| "invalid message signature".into())
    }
}
