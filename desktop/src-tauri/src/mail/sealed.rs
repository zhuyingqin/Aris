//! Sealed settings. Keep the full record authenticated, including mail endpoints
//! and grants: changing a server address must not redirect stored credentials.
use super::store::StoreFile;
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305,
};
use rand::{rngs::OsRng, RngCore};
use std::{fs, path::Path};

const MAGIC: &[u8] = b"SomniQ-vault-1\0";
const LOCKED: &str =
    "Vault unavailable. Unlock your system credential store; no data was replaced.";
const CORRUPT: &str = "Vault authentication failed. Check the original OS account and vault file.";

pub(super) fn id() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    format!("{:032x}", u128::from_be_bytes(bytes))
}

#[cfg(all(not(test), not(target_os = "linux")))]
fn key(create: bool) -> Result<[u8; 32], String> {
    let entry = keyring::Entry::new("SomniQ.Accounts.v1", "vault").map_err(|_| LOCKED)?;
    match entry.get_secret() {
        Ok(bytes) => bytes.try_into().map_err(|_| LOCKED.into()),
        Err(keyring::Error::NoEntry) if create => {
            let mut raw = [0; 32];
            OsRng.fill_bytes(&mut raw);
            entry.set_secret(&raw).map_err(|_| LOCKED)?;
            if key(false)? != raw {
                return Err(LOCKED.into());
            }
            Ok(raw)
        }
        _ => Err(LOCKED.into()),
    }
}

// The existing Linux keyutils backend is session-only. Use a persistent Secret
// Service item instead; never seal a file with a key that dies on reboot.
#[cfg(all(not(test), target_os = "linux"))]
fn key(create: bool) -> Result<[u8; 32], String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let command = || Command::new("/usr/bin/secret-tool");
    let args = ["application", "SomniQ.Accounts.v1", "account", "vault"];
    let result = command()
        .arg("lookup")
        .args(args)
        .output()
        .map_err(|_| LOCKED)?;
    if result.status.success() {
        return STANDARD
            .decode(String::from_utf8_lossy(&result.stdout).trim())
            .map_err(|_| LOCKED)?
            .try_into()
            .map_err(|_| LOCKED.into());
    }
    if !create || !result.stderr.is_empty() {
        return Err(LOCKED.into());
    }
    let mut raw = [0; 32];
    OsRng.fill_bytes(&mut raw);
    let mut child = command()
        .args(["store", "--label=SomniQ Accounts"])
        .args(args)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| LOCKED)?;
    child
        .stdin
        .take()
        .ok_or(LOCKED)?
        .write_all(STANDARD.encode(raw).as_bytes())
        .map_err(|_| LOCKED)?;
    if !child.wait().map_err(|_| LOCKED)?.success() || key(false)? != raw {
        return Err(LOCKED.into());
    }
    Ok(raw)
}

#[cfg(test)]
fn key(_: bool) -> Result<[u8; 32], String> {
    Ok([71; 32])
}

fn seal(data: &StoreFile, key: &[u8; 32]) -> Result<Vec<u8>, String> {
    let mut nonce = [0; 24];
    OsRng.fill_bytes(&mut nonce);
    let clear = serde_json::to_vec(data).map_err(|_| CORRUPT)?;
    let encrypted = XChaCha20Poly1305::new(key.into())
        .encrypt((&nonce).into(), clear.as_slice())
        .map_err(|_| CORRUPT)?;
    Ok([MAGIC, &nonce, &encrypted].concat())
}
fn open(bytes: &[u8], key: &[u8; 32]) -> Result<StoreFile, String> {
    let (nonce, body) = bytes
        .strip_prefix(MAGIC)
        .and_then(|b| b.split_at_checked(24))
        .ok_or(CORRUPT)?;
    let clear = XChaCha20Poly1305::new(key.into())
        .decrypt(nonce.into(), body)
        .map_err(|_| CORRUPT)?;
    serde_json::from_slice(&clear).map_err(|_| CORRUPT.into())
}

/// Lock across app instances. Legacy data is replaced only after successful
/// decode, key read-back and authenticated round-trip. Never repair as empty.
pub(super) fn transaction<T>(
    path: &Path,
    write: bool,
    op: impl FnOnce(&mut StoreFile) -> Result<T, String>,
) -> Result<T, String> {
    // A test build must never migrate a live profile with the fixture key.
    #[cfg(test)]
    if !path.starts_with(std::env::temp_dir()) && std::env::var_os("ARIS_CONFIG_ROOT").is_none() {
        return Err(LOCKED.into());
    }
    if !write && !path.try_exists().map_err(|_| LOCKED)? {
        return op(&mut StoreFile::default());
    }
    fs::create_dir_all(path.parent().ok_or(LOCKED)?).map_err(|_| LOCKED)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(|_| LOCKED)?;
    lock.lock().map_err(|_| LOCKED)?;
    let (mut data, legacy, existing) = match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (StoreFile::default(), false, None),
        Err(_) => return Err(LOCKED.into()),
        Ok(bytes) if bytes.starts_with(MAGIC) => {
            let k = key(false)?;
            (open(&bytes, &k)?, false, Some(k))
        }
        Ok(bytes) => {
            let json: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| CORRUPT)?;
            if !json.get("accounts").is_some_and(|v| v.is_array()) || json.get("vault").is_some() {
                return Err(CORRUPT.into());
            }
            (
                serde_json::from_value(json).map_err(|_| CORRUPT)?,
                true,
                None,
            )
        }
    };
    let out = op(&mut data)?;
    if write || legacy {
        let k = match existing {
            Some(k) => k,
            None => key(true)?,
        };
        let bytes = seal(&data, &k)?;
        open(&bytes, &k)?;
        runtime::write_file_atomically(path, bytes)
            .map_err(|_| "Could not save the encrypted vault")?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault_migrates_secrets_and_never_overwrites_corrupt_input() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("accounts.json");
        fs::write(&p,br#"{"accounts":[{"email":"a@example.org","provider":"gmail","refreshToken":"secret-refresh"}],"oauth":{"gmailClientSecret":"secret-client"},"incomingServers":[{"id":"x","kind":"imap","host":"mail.test","port":993,"security":"tls","username":"u","password":"secret-imap"}]}"#).unwrap();
        transaction(&p, false, |s| Ok(assert_eq!(s.accounts.len(), 1))).unwrap();
        let mut bytes = fs::read(&p).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("secret-"));
        assert_eq!(
            open(&bytes, &key(false).unwrap()).unwrap().incoming_servers[0].password,
            "secret-imap"
        );
        assert!(open(&bytes, &[3; 32]).is_err());
        *bytes.last_mut().unwrap() ^= 1;
        for bad in [
            bytes,
            b"{broken".to_vec(),
            br#"{"accounts":[],"vault":{}}"#.to_vec(),
        ] {
            fs::write(&p, &bad).unwrap();
            assert!(transaction(&p, true, |_| Ok(())).is_err());
            assert_eq!(fs::read(&p).unwrap(), bad);
        }
    }
}
