use super::{Account, Accounts, Result, address, validate_name};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::AeadInPlace};
use argon2::{Algorithm, Argon2, Params, Version};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

// V1: magic/version | salt | nonce | little-endian index length | JSON index |
// encrypted JSON recovery records and GCM tag. The entire prefix is AAD.
// KDF parameters are fixed by version, never chosen by unauthenticated input.
const MAGIC: &[u8; 8] = b"VIMWALT\x01";
const MAX_SIZE: usize = 16 * 1024 * 1024;
const HEADER: usize = 8 + 16 + 12 + 4;

pub struct Vault<'a> {
    path: &'a Path,
    // Keep the original inode locked until the replacement has been synced.
    lock: File,
    pub accounts: Accounts,
}

fn cipher(password: &str, salt: &[u8]) -> Result<Aes256Gcm> {
    if password.is_empty() {
        return Err("password cannot be empty".into());
    }
    let mut key = Zeroizing::new([0u8; 32]);
    let params = Params::new(64 * 1024, 3, 4, Some(32)).map_err(|_| "invalid Argon2 parameters")?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|_| "password derivation failed")?;
    Ok(Aes256Gcm::new((&*key).into()))
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn open(path: &Path) -> Result<File> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(File::open(path)?),
        Ok(_) => Err("vault must be a regular file, not a link".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("Vault not found at {path:?}.\n\nCheck VIMMER_WALLET_VAULT or run `vimmer wallet init` to create a new vault.").into())
        }
        Err(e) => Err(e.into()),
    }
}

fn read(file: &File) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut data = Vec::new();
    file.take(MAX_SIZE as u64 + 1).read_to_end(&mut data)?;
    if data.len() > MAX_SIZE || data.len() < HEADER + 16 || !data.starts_with(MAGIC) {
        return Err(
            "Invalid or unsupported wallet vault. Check the selected file and keep a backup."
                .into(),
        );
    }
    let len = u32::from_le_bytes(data[36..HEADER].try_into()?) as usize;
    if len > data.len() - HEADER - 16 {
        return Err("invalid vault index length".into());
    }
    let encrypted = data.split_off(HEADER + len);
    Ok((data, encrypted))
}

fn index(header: &[u8]) -> Result<Vec<Account>> {
    let accounts: Vec<Account> = serde_json::from_slice(&header[HEADER..])?;
    for account in &accounts {
        validate_name(&account.name)?;
        if address(account.public_key, account.network)? != account.address {
            return Err("Inconsistent wallet address. Do not send funds until you have verified the vault or restored a trusted backup.".into());
        }
    }
    Ok(accounts)
}

impl<'a> Vault<'a> {
    pub fn init(path: &Path, password: &str) -> Result<()> {
        if path.try_exists()? {
            return Err("vault already exists".into());
        }
        fs::create_dir_all(parent(path))?;
        save(path, &Accounts::default(), password, None)
    }

    /// Public metadata only. Never use this unauthenticated data to authorize a transaction.
    pub fn list(path: &Path) -> Result<Vec<Account>> {
        index(&read(&open(path)?)?.0)
    }

    pub fn unlock(path: &'a Path, password: &str) -> Result<Self> {
        let file = open(path)?;
        file.try_lock()
            .map_err(|_| "Vault is busy or cannot be locked. Wait for other wallet commands to finish and check file permissions.")?;
        check_current(&file, path)?;
        let (header, encrypted) = read(&file)?;
        let mut plaintext = Zeroizing::new(encrypted);
        cipher(password, &header[8..24])?
            .decrypt_in_place(Nonce::from_slice(&header[24..36]), &header, &mut *plaintext)
            .map_err(|_| "Wrong vault password or corrupted vault.\n\nCheck the password and selected vault. Keep the original file if restoring a backup.")?;
        let mut accounts: Accounts =
            serde_json::from_slice(&plaintext).map_err(|_| "invalid encrypted records")?;
        accounts.index = index(&header)?;
        Ok(Self {
            path,
            lock: file,
            accounts,
        })
    }

    pub fn save(self, password: &str) -> Result<()> {
        save(self.path, &self.accounts, password, Some(&self.lock))
    }
}

// A writer can replace the file while another process still holds the old inode.
fn check_current(file: &File, path: &Path) -> Result<()> {
    if same_file::Handle::from_file(file.try_clone()?)? != same_file::Handle::from_path(path)? {
        return Err("vault changed; retry".into());
    }
    Ok(())
}

fn save(path: &Path, accounts: &Accounts, password: &str, lock: Option<&File>) -> Result<()> {
    let mut header = vec![0; HEADER];
    header[..8].copy_from_slice(MAGIC);
    getrandom::fill(&mut header[8..36]).map_err(|_| "cannot obtain secure randomness")?;
    serde_json::to_writer(&mut header, &accounts.index)?;
    let len = u32::try_from(header.len() - HEADER)?;
    header[36..HEADER].copy_from_slice(&len.to_le_bytes());
    let mut payload = Zeroizing::new(serde_json::to_vec(accounts)?);
    cipher(password, &header[8..24])?
        .encrypt_in_place(Nonce::from_slice(&header[24..36]), &header, &mut *payload)
        .map_err(|_| "vault encryption failed")?;
    if header.len() + payload.len() > MAX_SIZE {
        return Err("vault too large".into());
    }
    let dir = parent(path);
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(&header)?;
    tmp.write_all(&payload)?;
    tmp.as_file().sync_all()?;
    if let Some(file) = lock {
        check_current(file, path)?;
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)?;
    }
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}
