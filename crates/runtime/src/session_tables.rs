//! Opaque, immutable results for local table operations. Nothing here is a
//! workspace deliverable. Publication uses the normal file change ledger.
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const MAX_TABLE: usize = 32 * 1024 * 1024;
const MAX_SESSION: u64 = 128 * 1024 * 1024;
const MAX_TABLES: usize = 256;

pub struct SessionTables {
    dir: PathBuf,
    binding: Sha256,
}

fn table_dir(sessions: &Path, session: &str) -> PathBuf {
    let key = format!("{:x}", Sha256::digest(session.as_bytes()));
    sessions.join(format!("tables-{}", &key[..32]))
}

fn validate_dir(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.is_symlink() || crate::canonicalize(path)? != path {
        return Err(io::Error::other("invalid session table directory"));
    }
    Ok(())
}

fn valid_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
}

impl SessionTables {
    pub fn open(session: &str) -> io::Result<Self> {
        if session.trim().is_empty() {
            return Err(io::Error::other("a bound session is required"));
        }
        let sessions = crate::project_sessions_dir_from_env();
        fs::create_dir_all(&sessions)?;
        let sessions = crate::canonicalize(&sessions)?;
        let dir = table_dir(&sessions, session);
        let mut binding = Sha256::new();
        for value in [
            crate::canonicalize(crate::workspace_root_from_env())?.into_os_string(),
            sessions.into_os_string(),
            crate::execution_env_var_os("ARIS_DESKTOP_PROJECT_ID").unwrap_or_default(),
            session.into(),
        ] {
            binding.update(value.as_encoded_bytes());
            binding.update([0]);
        }
        Ok(Self { dir, binding })
    }

    fn id(&self, bytes: &[u8]) -> String {
        format!(
            "table:{:x}",
            self.binding.clone().chain_update(bytes).finalize()
        )
    }

    fn path(&self, id: &str) -> io::Result<PathBuf> {
        let key = id
            .strip_prefix("table:")
            .filter(|s| valid_key(s))
            .ok_or_else(|| io::Error::other("invalid table ID"))?;
        Ok(self.dir.join(format!("{key}.table")))
    }

    pub fn load(&self, id: &str) -> io::Result<Vec<u8>> {
        let path = self.path(id)?;
        validate_dir(&self.dir)?;
        if !fs::symlink_metadata(&path)?.is_file() || crate::canonicalize(&path)? != path {
            return Err(io::Error::other("invalid table file"));
        }
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_TABLE as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_TABLE || self.id(&bytes) != id {
            return Err(io::Error::other(
                "table is damaged or belongs to another session or project",
            ));
        }
        Ok(bytes)
    }

    pub fn store(&self, bytes: &[u8]) -> io::Result<String> {
        if bytes.len() > MAX_TABLE {
            return Err(io::Error::other(
                "table exceeds 32 MiB, select fewer fields or filter first",
            ));
        }
        let id = self.id(bytes);
        let path = self.path(&id)?;
        crate::with_path_lock(&self.dir, || {
            if !self.dir.try_exists()? {
                fs::create_dir(&self.dir)?;
            }
            validate_dir(&self.dir)?;
            if fs::symlink_metadata(&path).is_ok() {
                self.load(&id)?;
                return Ok(id);
            }
            let mut size = bytes.len() as u64;
            for (i, entry) in fs::read_dir(&self.dir)?.enumerate() {
                size = size.saturating_add(entry?.metadata()?.len());
                if i >= MAX_TABLES - 1 || size > MAX_SESSION {
                    return Err(io::Error::other(
                        "session table quota reached (256 tables or 128 MiB)",
                    ));
                }
            }
            // Holding the directory stripe already. Taking a second stripe
            // could deadlock when the file hashes to the same lock.
            crate::write_file_atomically_while_locked(&path, bytes)?;
            Ok(id)
        })
    }
}

/// Only remove cache entries with the exact generated filename shape.
pub fn clear_session_tables(sessions: &Path, session: &str) -> io::Result<()> {
    if !sessions.try_exists()? {
        return Ok(());
    }
    let dir = table_dir(&crate::canonicalize(sessions)?, session);
    crate::with_path_lock(&dir, || {
        if !dir.try_exists()? {
            return Ok(());
        }
        validate_dir(&dir)?;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_suffix(".table"))
                    .is_some_and(valid_key)
            {
                fs::remove_file(entry.path())?;
            }
        }
        fs::remove_dir(&dir)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_tables_are_bound_verified_and_cleaned_independently() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let sessions = root.join("sessions");
        let ctx = crate::ProjectExecutionContext::new(root)
            .with_env(crate::ARIS_WORKSPACE_ROOT_ENV, root)
            .with_env(crate::ARIS_SESSIONS_DIR_ENV, &sessions);
        crate::with_project_execution_context(&ctx, || {
            let a = SessionTables::open("a").unwrap();
            let b = SessionTables::open("b").unwrap();
            let key = a.store(b"x").unwrap();
            assert_eq!(a.store(b"x").unwrap(), key);
            let second = b.store(b"x").unwrap();
            assert_ne!(second, key);
            assert!(b.load(&key).is_err());
            assert!(a.load("table:../../escaped").is_err());
            fs::write(a.path(&key).unwrap(), b"corrupt").unwrap();
            assert!(a.load(&key).is_err());
            clear_session_tables(&sessions, "a").unwrap();
            assert!(!a.dir.exists());
            assert_eq!(b.load(&second).unwrap(), b"x");
        });
    }
}
