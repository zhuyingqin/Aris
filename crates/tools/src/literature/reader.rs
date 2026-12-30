//! Conditional reads for the desktop. Keep at most one project snapshot.
use super::{bootstrap_library, current_library_projection, library_path_at, write_library_file};
use runtime::{literature::read_literature_store_at, LiteratureStore};
use serde_json::Value;
use std::path::Path;

/// SQLite data_version is comparable only on the same connection. Keep one
/// observer for the active workspace without a long-lived read transaction.
/// A change of database invalidates every previous client token.
#[derive(Default)]
pub struct LibraryReader {
    observer: Option<LiteratureStore>,
    generation: u64,
    cached: Option<(String, Value)>,
}

impl LibraryReader {
    pub fn load(&mut self, base: &Path, known: &str) -> Result<Value, String> {
        let root = runtime::literature::literature_root_for(base);
        let mut migrated = false;
        if !self
            .observer
            .as_ref()
            .is_some_and(|db| db.root() == root && db.database_path().is_file())
        {
            self.observer = None;
            let mut db = runtime::open_literature_store_at(base)?;
            migrated = bootstrap_library(base, &mut db)?;
            self.generation += 1;
            self.cached = None;
            self.observer = Some(db);
        }
        let db = self.observer.as_ref().unwrap();
        let version = db.library_version()?;
        let token = format!("{}:{version}", self.generation);
        if !migrated && known == token {
            return Ok(serde_json::json!({"libraryRevision":token,"unchanged":true}));
        }
        if let Some((cached_token, cached)) = &self.cached {
            if cached_token == &token {
                return Ok(cached.clone());
            }
        }
        // A short read-only transaction keeps the whole projection consistent.
        // Never stamp an old snapshot with a concurrent writer's newer version.
        let mut result = current_library_projection(&read_literature_store_at(base)?)?;
        if migrated {
            write_library_file(&library_path_at(base), &result)?;
        }
        result["libraryRevision"] = Value::String(token.clone());
        self.cached = Some((token, result.clone()));
        Ok(result)
    }
}
