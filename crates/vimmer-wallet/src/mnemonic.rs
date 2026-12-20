use super::{Network, Result};
use bip39::{Language, Mnemonic};
use ed25519_dalek::SigningKey;
use hmac::{Hmac, Mac};
use pbkdf2::pbkdf2_hmac;
use serde::{Deserialize, Serialize};
use sha2::Sha512;
use ton::ton_wallet::{KeyPair, TonWallet, WalletVersion};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Scheme {
    Multichain,
    Native,
}

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Recovery {
    #[zeroize(skip)]
    pub scheme: Scheme,
    pub words: String,
    pub passphrase: String,
}

impl Recovery {
    pub fn generate() -> Result<Self> {
        let mut entropy = Zeroizing::new([0u8; 16]);
        getrandom::fill(entropy.as_mut()).map_err(|_| "cannot obtain secure randomness")?;
        let phrase = Mnemonic::from_entropy(&*entropy)?;
        Ok(Self {
            words: phrase.to_string(),
            passphrase: String::new(),
            scheme: Scheme::Multichain,
        })
    }

    // TEP-3 §8: never silently prefer a scheme when both checksums pass.
    pub fn candidates(input: &str, passphrase: &str) -> Result<Vec<Self>> {
        let mut words = Zeroizing::new(String::with_capacity(input.len()));
        for word in input.split_whitespace() {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(word);
        }
        words.make_ascii_lowercase();
        let count = words.split_whitespace().count();
        if !matches!(count, 12 | 24)
            || !words
                .split_whitespace()
                .all(|w| Language::English.word_list().binary_search(&w).is_ok())
        {
            return Err("expected 12 or 24 English recovery words".into());
        }
        let mut result = vec![];
        let make = |scheme| Self {
            scheme,
            words: words.to_string(),
            passphrase: passphrase.into(),
        };
        if Mnemonic::parse_in_normalized(Language::English, &words).is_ok() {
            result.push(make(Scheme::Multichain));
        }
        if count == 24 && valid_native(&words, passphrase) {
            result.push(make(Scheme::Native));
        }
        if result.is_empty() {
            return Err("invalid recovery phrase or mnemonic password".into());
        }
        Ok(result)
    }

    pub fn public_key(&self) -> Result<[u8; 32]> {
        Ok(self.signing_key()?.verifying_key().to_bytes())
    }

    // TEP-911 starts before either the SLIP-0010 path or TON default seed step.
    pub(crate) fn root(&self) -> Result<Zeroizing<[u8; 64]>> {
        match self.scheme {
            Scheme::Multichain => {
                let phrase = Mnemonic::parse_in_normalized(Language::English, &self.words)?;
                Ok(Zeroizing::new(phrase.to_seed(self.passphrase.as_str())))
            }
            Scheme::Native => Ok(native_entropy(&self.words, &self.passphrase)),
        }
    }

    pub(crate) fn signing_key(&self) -> Result<SigningKey> {
        let root = self.root()?;
        let secret = match self.scheme {
            Scheme::Multichain => Zeroizing::new(slip10_ed25519::derive_ed25519_private_key(
                &*root,
                &[44, 607, 0],
            )),
            Scheme::Native => {
                let mut seed = Zeroizing::new([0u8; 32]);
                pbkdf2_hmac::<Sha512>(&*root, b"TON default seed", 100_000, seed.as_mut());
                seed
            }
        };
        Ok(SigningKey::from_bytes(&secret))
    }
}

fn native_entropy(words: &str, password: &str) -> Zeroizing<[u8; 64]> {
    let mut mac =
        Hmac::<Sha512>::new_from_slice(words.as_bytes()).expect("HMAC accepts arbitrary keys");
    mac.update(password.as_bytes());
    Zeroizing::new(mac.finalize().into_bytes().into())
}

fn valid_native(words: &str, password: &str) -> bool {
    let check = |password: &str, salt: &[u8], iterations| {
        let mut tag = [0];
        pbkdf2_hmac::<Sha512>(
            &*native_entropy(words, password),
            salt,
            iterations,
            &mut tag,
        );
        tag[0]
    };
    let basic = |p| check(p, b"TON seed version", 100_000 / 256) == 0;
    if password.is_empty() {
        basic("")
    } else {
        check("", b"TON fast seed version", 1) == 1 && !basic("") && basic(password)
    }
}

// TEP-3 V5R1, basechain, subwallet zero. Never pass secret material to the address codec.
pub fn address(public_key: [u8; 32], network: Network) -> Result<String> {
    Ok(wallet(public_key, network)?
        .address
        .to_base64(network == Network::Mainnet, false, true))
}

pub(crate) fn wallet(public_key: [u8; 32], network: Network) -> Result<TonWallet> {
    let wallet_id = match network {
        Network::Mainnet => 0x7fff_ff11,
        Network::Testnet => 0x7fff_fffd,
    };
    let keys = KeyPair {
        public_key,
        secret_key: [0; 64],
    };
    Ok(TonWallet::new_with_params(
        WalletVersion::V5R1,
        keys,
        0,
        wallet_id,
    )?)
}
