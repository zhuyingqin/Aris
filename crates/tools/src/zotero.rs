//! Import a local Zotero library.
//!
//! Zotero is read in one of two ways, both producing the item JSON of the
//! Zotero web API (`data` objects):
//!
//! * the **local API** (`http://127.0.0.1:23119/api/`), when Zotero is running
//!   and the user enabled "Allow other applications on this computer to
//!   communicate with Zotero";
//! * a **read-only copy of `zotero.sqlite`**, when Zotero is closed. Zotero
//!   holds an exclusive lock on its database while it runs, and writing to it
//!   from outside corrupts it, so the file is copied (with its WAL) and only
//!   the copy is opened.
//!
//! Both feed `literature::import_standard_items_at`, the importer used for
//! Zotero JSON exports, so a Zotero library enters through the same identity
//! resolver as every other source. Only the personal library is imported:
//! keys are unique per library, and group libraries would collide.
//!
//! No Zotero code is used or shipped (Zotero is AGPL); this module only
//! speaks Zotero's documented HTTP API and reads its database file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::literature::{
    import_standard_items_at, AttachmentImportPolicy, StandardImportProgress, StandardItemImport,
};

pub const ZOTERO_LOCAL_API_PORT: u16 = 23119;
const PROVIDER: &str = "zotero";
const PERSONAL_LIBRARY: &str = "users/0";

/// Where a Zotero installation keeps its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoteroLocation {
    pub data_dir: PathBuf,
    pub database: PathBuf,
    /// Base directory for linked files stored as `attachments:<relative>`.
    pub base_attachment_dir: Option<PathBuf>,
}

/// Whether Zotero's local API answered, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalApiState {
    /// Zotero is running and the local API returns data.
    Enabled,
    /// Zotero is running but the local API is switched off (HTTP 403).
    Disabled,
    /// Nothing answered on the port: Zotero is not running.
    NotRunning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZoteroSource {
    LocalApi,
    Database,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroCounts {
    pub items: usize,
    pub notes: usize,
    pub standalone_notes: usize,
    pub standalone_attachments: usize,
    pub attachments: usize,
    pub annotations: usize,
    pub collections: usize,
}

/// What the import dialog shows before anything is read in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroProbe {
    pub data_dir: Option<String>,
    pub database_found: bool,
    pub local_api: LocalApiState,
    /// The source an import would use now, if any.
    pub source: Option<ZoteroSource>,
    pub counts: Option<ZoteroCounts>,
    /// Why no source is usable, in plain words.
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZoteroAttachmentMode {
    /// Copy files Zotero stores into the project; keep linked files linked.
    #[default]
    Copy,
    /// Leave every file where Zotero keeps it.
    Link,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroImportOptions {
    #[serde(default)]
    pub attachments: ZoteroAttachmentMode,
    /// Use this data directory instead of the one Zotero is configured with.
    #[serde(default)]
    pub data_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroImportReport {
    pub source: ZoteroSource,
    pub imported: usize,
    pub merged: usize,
    pub skipped: usize,
    pub attachments: usize,
    pub notes: usize,
    pub annotations: usize,
    pub collections: usize,
    /// Notes not attached to any item. Not imported yet.
    pub standalone_notes: usize,
    /// Files not attached to any item (a PDF dropped straight into Zotero).
    /// Not imported yet.
    pub standalone_attachments: usize,
    /// Ink and image annotations without a comment. Not imported yet.
    pub drawing_annotations: usize,
    pub warnings: Vec<String>,
    pub warning_count: usize,
    pub total: usize,
    pub cancelled: bool,
}

/// One library read from Zotero, in web-API item shape.
#[derive(Debug, Clone, Default)]
pub struct ZoteroSnapshot {
    pub items: Vec<Value>,
    pub collections: Vec<Value>,
}

// ── Locating Zotero ──────────────────────────────────────────────────────────

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn profile_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(app_data) = std::env::var_os("APPDATA") {
        roots.push(
            PathBuf::from(app_data)
                .join("Zotero")
                .join("Zotero")
                .join("Profiles"),
        );
    }
    if let Some(home) = home_dir() {
        roots.push(home.join("Library/Application Support/Zotero/Profiles"));
        roots.push(home.join(".zotero/zotero"));
    }
    roots
}

/// Read one `user_pref("name", value);` from a Firefox-style prefs.js.
fn pref_value(prefs: &str, name: &str) -> Option<Value> {
    let needle = format!("user_pref(\"{name}\",");
    let start = prefs.find(&needle)? + needle.len();
    let rest = &prefs[start..];
    let end = rest.find(");")?;
    serde_json::from_str(rest[..end].trim()).ok()
}

fn configured_locations() -> Vec<(Option<PathBuf>, Option<PathBuf>)> {
    let mut found = Vec::new();
    for root in profile_roots() {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(prefs) = std::fs::read_to_string(entry.path().join("prefs.js")) else {
                continue;
            };
            let custom = pref_value(&prefs, "extensions.zotero.useDataDir")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            let data_dir = custom
                .then(|| pref_value(&prefs, "extensions.zotero.dataDir"))
                .flatten()
                .and_then(|value| value.as_str().map(PathBuf::from));
            let base = pref_value(&prefs, "extensions.zotero.baseAttachmentPath")
                .and_then(|value| value.as_str().map(PathBuf::from));
            found.push((data_dir, base));
        }
    }
    found
}

/// Find the Zotero data directory: an explicit override, the directory set in
/// Zotero's preferences, or Zotero's default `~/Zotero`.
pub fn locate_zotero(override_dir: Option<&Path>) -> Option<ZoteroLocation> {
    let configured = configured_locations();
    let base_attachment_dir = configured.iter().find_map(|(_, base)| base.clone());
    let mut candidates = Vec::new();
    if let Some(dir) = override_dir {
        candidates.push(dir.to_path_buf());
    }
    candidates.extend(configured.into_iter().filter_map(|(dir, _)| dir));
    if let Some(home) = home_dir() {
        candidates.push(home.join("Zotero"));
    }
    candidates.into_iter().find_map(|data_dir| {
        let database = data_dir.join("zotero.sqlite");
        database.is_file().then(|| ZoteroLocation {
            data_dir,
            database,
            base_attachment_dir: base_attachment_dir.clone(),
        })
    })
}

// ── Local API ────────────────────────────────────────────────────────────────

fn local_api_client() -> Result<reqwest::blocking::Client, String> {
    // Zotero rejects requests whose User-Agent starts with "Mozilla/" (browser
    // content) and requires a localhost Host header; a plain client to
    // 127.0.0.1 satisfies both.
    reqwest::blocking::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(300))
        .user_agent("SomniQ-Studio-Zotero-Import")
        .build()
        .map_err(|error| error.to_string())
}

fn local_api_url(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}/api/{path}")
}

/// Probe the local API without reading the library.
pub fn local_api_state(port: u16) -> LocalApiState {
    let Ok(client) = local_api_client() else {
        return LocalApiState::NotRunning;
    };
    match client
        .get(local_api_url(port, "users/0/items/top?limit=1"))
        .header("Zotero-API-Version", "3")
        .send()
    {
        Ok(response) if response.status().is_success() => LocalApiState::Enabled,
        Ok(_) => LocalApiState::Disabled,
        Err(_) => LocalApiState::NotRunning,
    }
}

fn local_api_list(
    client: &reqwest::blocking::Client,
    port: u16,
    path: &str,
) -> Result<Vec<Value>, String> {
    // The local API returns whole lists unless asked to page; still follow
    // `start` in case a future version starts paging by default.
    let mut out = Vec::new();
    loop {
        let separator = if path.contains('?') { '&' } else { '?' };
        let url = local_api_url(port, &format!("{path}{separator}start={}", out.len()));
        let response = client
            .get(&url)
            .header("Zotero-API-Version", "3")
            .send()
            .map_err(|error| format!("Zotero local API request failed: {error}"))?;
        let status = response.status();
        if status.as_u16() == 403 {
            return Err("Zotero's local API is switched off".to_string());
        }
        if !status.is_success() {
            return Err(format!(
                "Zotero local API returned HTTP {status} for {path}"
            ));
        }
        let total = response
            .headers()
            .get("Total-Results")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok());
        let page: Vec<Value> = response
            .json()
            .map_err(|error| format!("Zotero local API returned unreadable JSON: {error}"))?;
        let received = page.len();
        out.extend(page);
        match total {
            Some(total) if received > 0 && out.len() < total => continue,
            _ => break,
        }
    }
    Ok(out)
}

/// Read the personal library through the local API.
pub fn read_local_api(
    port: u16,
    location: Option<&ZoteroLocation>,
) -> Result<ZoteroSnapshot, String> {
    let client = local_api_client()?;
    let collections = local_api_list(&client, port, "users/0/collections")?
        .into_iter()
        .filter_map(|entry| api_data(entry))
        .filter(|data| !truthy(&data["deleted"]))
        .collect();
    let mut items = Vec::new();
    for entry in local_api_list(&client, port, "users/0/items")? {
        let Some(mut data) = api_data(entry) else {
            continue;
        };
        if truthy(&data["deleted"]) {
            continue;
        }
        if data["itemType"].as_str() == Some("attachment") {
            normalize_attachment_path(&mut data, location);
        }
        items.push(data);
    }
    Ok(ZoteroSnapshot { items, collections })
}

/// `{key, version, data: {...}}` -> the `data` object with key and version.
fn api_data(entry: Value) -> Option<Value> {
    let key = entry["key"].as_str().map(ToOwned::to_owned);
    let version = entry["version"].clone();
    let mut data = entry.get("data").cloned().filter(Value::is_object)?;
    if data.get("key").is_none() {
        data["key"] = Value::String(key?);
    }
    if data.get("version").is_none() {
        data["version"] = version;
    }
    Some(data)
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

/// Give a stored attachment the `storage:<file>` path the importer resolves
/// against `<data dir>/storage/<key>/`, and a linked file its absolute path.
fn normalize_attachment_path(data: &mut Value, location: Option<&ZoteroLocation>) {
    let link_mode = data["linkMode"].as_str().unwrap_or("").to_string();
    let path = data["path"].as_str().unwrap_or("").to_string();
    match link_mode.as_str() {
        "imported_file" | "imported_url" | "embedded_image" => {
            if !path.starts_with("storage:") {
                if let Some(filename) = data["filename"].as_str().filter(|name| !name.is_empty()) {
                    data["path"] = Value::String(format!("storage:{filename}"));
                }
            }
        }
        "linked_file" => {
            if let Some(relative) = path.strip_prefix("attachments:") {
                if let Some(base) =
                    location.and_then(|location| location.base_attachment_dir.as_ref())
                {
                    data["path"] = Value::String(base.join(relative).to_string_lossy().to_string());
                }
            }
        }
        _ => {}
    }
}

// ── Database copy ────────────────────────────────────────────────────────────

/// A temporary copy of the Zotero database, removed when dropped.
struct DatabaseCopy {
    dir: PathBuf,
    path: PathBuf,
}

impl Drop for DatabaseCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn copy_database(database: &Path) -> Result<DatabaseCopy, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let dir = std::env::temp_dir().join(format!("somniq-zotero-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join("zotero.sqlite");
    let copy = DatabaseCopy {
        dir,
        path: path.clone(),
    };
    std::fs::copy(database, &path).map_err(|error| {
        format!(
            "could not copy the Zotero database ({error}). Zotero locks it while running: \
             close Zotero, or enable its local API, then try again"
        )
    })?;
    // Recent changes may still sit in the write-ahead log.
    for suffix in ["-wal", "-journal"] {
        let side = PathBuf::from(format!("{}{suffix}", database.display()));
        if side.is_file() {
            let target = PathBuf::from(format!("{}{suffix}", path.display()));
            std::fs::copy(&side, &target).map_err(|error| error.to_string())?;
        }
    }
    Ok(copy)
}

fn table_exists(connection: &Connection, name: &str) -> bool {
    connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
}

fn sql_error(error: rusqlite::Error) -> String {
    format!("could not read the Zotero database: {error}")
}

/// `2020-05-00 May 2020` -> `May 2020`. Zotero stores dates as a sortable
/// prefix followed by the date as typed.
fn multipart_date(value: &str) -> String {
    let bytes = value.as_bytes();
    let sortable = bytes.len() > 11
        && bytes[10] == b' '
        && bytes[..10].iter().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        });
    if sortable {
        value[11..].to_string()
    } else {
        value.to_string()
    }
}

/// `2026-06-09 23:07:33` (UTC) -> `2026-06-09T23:07:33Z`.
fn sql_timestamp(value: &str) -> String {
    if value.len() == 19 && value.as_bytes()[10] == b' ' {
        format!("{}T{}Z", &value[..10], &value[11..])
    } else {
        value.to_string()
    }
}

fn link_mode_name(mode: i64) -> &'static str {
    match mode {
        0 => "imported_file",
        1 => "imported_url",
        2 => "linked_file",
        3 => "linked_url",
        4 => "embedded_image",
        _ => "imported_file",
    }
}

fn annotation_type_name(kind: i64) -> &'static str {
    match kind {
        1 => "highlight",
        2 => "note",
        3 => "image",
        4 => "ink",
        5 => "underline",
        6 => "text",
        _ => "highlight",
    }
}

/// Read the personal library from a Zotero database file.
pub fn read_database(location: &ZoteroLocation) -> Result<ZoteroSnapshot, String> {
    let copy = copy_database(&location.database)?;
    let connection = Connection::open_with_flags(
        &copy.path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sql_error)?;
    read_connection(&connection, location)
}

fn read_connection(
    connection: &Connection,
    location: &ZoteroLocation,
) -> Result<ZoteroSnapshot, String> {
    let library_id: i64 = connection
        .query_row(
            "SELECT libraryID FROM libraries WHERE type = 'user' ORDER BY libraryID LIMIT 1",
            [],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    let fields_table = if table_exists(connection, "fieldsCombined") {
        "fieldsCombined"
    } else {
        "fields"
    };
    let types_table = if table_exists(connection, "itemTypesCombined") {
        "itemTypesCombined"
    } else {
        "itemTypes"
    };

    // Items of the personal library that are not in the trash.
    let mut items = BTreeMap::<i64, Map<String, Value>>::new();
    let mut keys = BTreeMap::<i64, String>::new();
    {
        let mut statement = connection
            .prepare(&format!(
                "SELECT i.itemID, t.typeName, i.key, i.version, i.dateAdded, i.dateModified
                 FROM items i JOIN {types_table} t ON t.itemTypeID = i.itemTypeID
                 WHERE i.libraryID = ?1
                   AND i.itemID NOT IN (SELECT itemID FROM deletedItems)"
            ))
            .map_err(sql_error)?;
        let rows = statement
            .query_map([library_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (id, item_type, key, version, added, modified) = row.map_err(sql_error)?;
            let mut data = Map::new();
            data.insert("key".into(), Value::String(key.clone()));
            data.insert("version".into(), Value::from(version));
            data.insert("itemType".into(), Value::String(item_type));
            data.insert("dateAdded".into(), Value::String(sql_timestamp(&added)));
            data.insert(
                "dateModified".into(),
                Value::String(sql_timestamp(&modified)),
            );
            data.insert("tags".into(), Value::Array(Vec::new()));
            data.insert("collections".into(), Value::Array(Vec::new()));
            data.insert("relations".into(), Value::Object(Map::new()));
            items.insert(id, data);
            keys.insert(id, key);
        }
    }

    // Field values.
    {
        let mut statement = connection
            .prepare(&format!(
                "SELECT d.itemID, f.fieldName, v.value
                 FROM itemData d
                 JOIN {fields_table} f ON f.fieldID = d.fieldID
                 JOIN itemDataValues v ON v.valueID = d.valueID"
            ))
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, SqlValue>(2)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (id, field, value) = row.map_err(sql_error)?;
            let Some(data) = items.get_mut(&id) else {
                continue;
            };
            let text = match value {
                SqlValue::Text(text) => text,
                SqlValue::Integer(number) => number.to_string(),
                SqlValue::Real(number) => number.to_string(),
                SqlValue::Null | SqlValue::Blob(_) => continue,
            };
            let text = if field == "date" {
                multipart_date(&text)
            } else {
                text
            };
            data.insert(field, Value::String(text));
        }
    }

    // Creators, in order.
    {
        let mut statement = connection
            .prepare(
                "SELECT ic.itemID, ct.creatorType, c.firstName, c.lastName, c.fieldMode
                 FROM itemCreators ic
                 JOIN creators c ON c.creatorID = ic.creatorID
                 JOIN creatorTypes ct ON ct.creatorTypeID = ic.creatorTypeID
                 ORDER BY ic.itemID, ic.orderIndex",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (id, creator_type, first, last, mode) = row.map_err(sql_error)?;
            let Some(data) = items.get_mut(&id) else {
                continue;
            };
            let creator = if mode == Some(1) {
                json!({ "creatorType": creator_type, "name": last.unwrap_or_default() })
            } else {
                json!({
                    "creatorType": creator_type,
                    "firstName": first.unwrap_or_default(),
                    "lastName": last.unwrap_or_default(),
                })
            };
            data.entry("creators")
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .expect("creators is an array")
                .push(creator);
        }
    }

    // Tags.
    {
        let mut statement = connection
            .prepare("SELECT it.itemID, t.name, it.type FROM itemTags it JOIN tags t ON t.tagID = it.tagID")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (id, name, kind) = row.map_err(sql_error)?;
            if let Some(Value::Array(tags)) =
                items.get_mut(&id).and_then(|data| data.get_mut("tags"))
            {
                tags.push(if kind == 0 {
                    json!({ "tag": name })
                } else {
                    json!({ "tag": name, "type": kind })
                });
            }
        }
    }

    // Collections and membership.
    let mut collection_keys = BTreeMap::<i64, String>::new();
    let mut collections = Vec::new();
    {
        let mut statement = connection
            .prepare(
                "SELECT collectionID, key, collectionName, parentCollectionID, version
                 FROM collections
                 WHERE libraryID = ?1
                   AND collectionID NOT IN (SELECT collectionID FROM deletedCollections)",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([library_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(sql_error)?;
        let mut raw = Vec::new();
        for row in rows {
            let (id, key, name, parent, version) = row.map_err(sql_error)?;
            collection_keys.insert(id, key.clone());
            raw.push((key, name, parent, version));
        }
        for (key, name, parent, version) in raw {
            let parent_key = parent
                .and_then(|parent| collection_keys.get(&parent).cloned())
                .map_or(Value::Bool(false), Value::String);
            collections.push(json!({
                "key": key,
                "version": version,
                "name": name,
                "parentCollection": parent_key,
            }));
        }
    }
    {
        let mut statement = connection
            .prepare("SELECT collectionID, itemID FROM collectionItems ORDER BY collectionID, orderIndex")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .map_err(sql_error)?;
        for row in rows {
            let (collection, item) = row.map_err(sql_error)?;
            let Some(key) = collection_keys.get(&collection) else {
                continue;
            };
            if let Some(Value::Array(list)) = items
                .get_mut(&item)
                .and_then(|data| data.get_mut("collections"))
            {
                list.push(Value::String(key.clone()));
            }
        }
    }

    // Relations (`dc:relation` and friends).
    {
        let mut statement = connection
            .prepare(
                "SELECT ir.itemID, rp.predicate, ir.object
                 FROM itemRelations ir JOIN relationPredicates rp ON rp.predicateID = ir.predicateID",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (id, predicate, object) = row.map_err(sql_error)?;
            if let Some(Value::Object(relations)) = items
                .get_mut(&id)
                .and_then(|data| data.get_mut("relations"))
            {
                let entry = relations
                    .entry(predicate)
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(list) = entry {
                    list.push(Value::String(object));
                }
            }
        }
    }

    // Attachments.
    {
        let charsets = table_exists(connection, "charsets");
        let mut statement = connection
            .prepare(if charsets {
                "SELECT a.itemID, a.parentItemID, a.linkMode, a.contentType, a.path,
                        a.storageHash, a.storageModTime, c.charset
                 FROM itemAttachments a LEFT JOIN charsets c ON c.charsetID = a.charsetID"
            } else {
                "SELECT itemID, parentItemID, linkMode, contentType, path,
                        storageHash, storageModTime, NULL
                 FROM itemAttachments"
            })
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (id, parent, mode, content_type, path, hash, mtime, charset) =
                row.map_err(sql_error)?;
            let parent_key = parent.and_then(|parent| keys.get(&parent).cloned());
            if parent.is_some() && parent_key.is_none() {
                // The parent is in the trash, so this attachment is too.
                items.remove(&id);
                keys.remove(&id);
                continue;
            }
            let Some(data) = items.get_mut(&id) else {
                continue;
            };
            let link_mode = link_mode_name(mode.unwrap_or(0));
            data.insert("linkMode".into(), Value::String(link_mode.into()));
            if let Some(parent_key) = parent_key {
                data.insert("parentItem".into(), Value::String(parent_key));
            }
            if let Some(content_type) = content_type {
                data.insert("contentType".into(), Value::String(content_type));
            }
            if let Some(charset) = charset {
                data.insert("charset".into(), Value::String(charset));
            }
            if let Some(path) = path {
                if let Some(filename) = path.strip_prefix("storage:") {
                    data.insert("filename".into(), Value::String(filename.to_string()));
                }
                data.insert("path".into(), Value::String(path));
            }
            if let Some(hash) = hash {
                data.insert("md5".into(), Value::String(hash));
            }
            if let Some(mtime) = mtime {
                data.insert("mtime".into(), Value::from(mtime));
            }
            let mut value = Value::Object(std::mem::take(data));
            normalize_attachment_path(&mut value, Some(location));
            if let Value::Object(map) = value {
                *data = map;
            }
        }
    }

    // Notes.
    {
        let mut statement = connection
            .prepare("SELECT itemID, parentItemID, note, title FROM itemNotes")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (id, parent, note, title) = row.map_err(sql_error)?;
            let parent_key = parent.and_then(|parent| keys.get(&parent).cloned());
            if parent.is_some() && parent_key.is_none() {
                items.remove(&id);
                keys.remove(&id);
                continue;
            }
            let Some(data) = items.get_mut(&id) else {
                continue;
            };
            if data.get("itemType").and_then(Value::as_str) != Some("note") {
                continue;
            }
            data.insert("note".into(), Value::String(note.unwrap_or_default()));
            if let Some(title) = title.filter(|title| !title.is_empty()) {
                data.insert("title".into(), Value::String(title));
            }
            if let Some(parent_key) = parent_key {
                data.insert("parentItem".into(), Value::String(parent_key));
            }
        }
    }

    // Annotations.
    if table_exists(connection, "itemAnnotations") {
        let mut statement = connection
            .prepare(
                "SELECT itemID, parentItemID, type, authorName, text, comment, color,
                        pageLabel, sortIndex, position, isExternal
                 FROM itemAnnotations",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<i64>>(10)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rows {
            let (
                id,
                parent,
                kind,
                author,
                text,
                comment,
                color,
                page_label,
                sort_index,
                position,
                external,
            ) = row.map_err(sql_error)?;
            let Some(parent_key) = keys.get(&parent).cloned() else {
                // Its attachment was trashed (attachments are read first).
                items.remove(&id);
                continue;
            };
            let parent_key = Some(parent_key);
            let Some(data) = items.get_mut(&id) else {
                continue;
            };
            data.insert(
                "annotationType".into(),
                Value::String(annotation_type_name(kind).into()),
            );
            if let Some(parent_key) = parent_key {
                data.insert("parentItem".into(), Value::String(parent_key));
            }
            for (name, value) in [
                ("annotationAuthorName", author),
                ("annotationText", text),
                ("annotationComment", comment),
                ("annotationColor", color),
                ("annotationPageLabel", page_label),
                ("annotationSortIndex", sort_index),
                ("annotationPosition", position),
            ] {
                if let Some(value) = value {
                    data.insert(name.into(), Value::String(value));
                }
            }
            data.insert("isExternal".into(), Value::Bool(external.unwrap_or(0) != 0));
        }
    }

    Ok(ZoteroSnapshot {
        items: items.into_values().map(Value::Object).collect(),
        collections,
    })
}

// ── Counting and probing ─────────────────────────────────────────────────────

/// Ink and image annotations with no comment: nothing the library can hold
/// yet, since annotations here are text.
fn is_drawing_annotation(item: &Value) -> bool {
    let blank = |field: &str| {
        item[field]
            .as_str()
            .map_or(true, |text| text.trim().is_empty())
    };
    item["itemType"].as_str() == Some("annotation")
        && matches!(item["annotationType"].as_str(), Some("ink" | "image"))
        && blank("annotationText")
        && blank("annotationComment")
}

fn is_standalone(item: &Value, item_type: &str) -> bool {
    item["itemType"].as_str() == Some(item_type) && item["parentItem"].as_str().is_none()
}

/// What the library can take now. The rest is counted, not silently dropped.
fn is_importable(item: &Value) -> bool {
    !is_standalone(item, "note")
        && !is_standalone(item, "attachment")
        && !is_drawing_annotation(item)
}

pub fn snapshot_counts(snapshot: &ZoteroSnapshot) -> ZoteroCounts {
    let mut counts = ZoteroCounts {
        collections: snapshot.collections.len(),
        ..ZoteroCounts::default()
    };
    for item in &snapshot.items {
        match item["itemType"].as_str() {
            Some("note") if item["parentItem"].as_str().is_none() => counts.standalone_notes += 1,
            Some("note") => counts.notes += 1,
            Some("attachment") if item["parentItem"].as_str().is_none() => {
                counts.standalone_attachments += 1
            }
            Some("attachment") => counts.attachments += 1,
            Some("annotation") => counts.annotations += 1,
            _ => counts.items += 1,
        }
    }
    counts
}

/// Counts for the dialog, read from a fresh copy of the database.
fn database_counts(location: &ZoteroLocation) -> Result<ZoteroCounts, String> {
    let copy = copy_database(&location.database)?;
    let connection = Connection::open_with_flags(&copy.path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(sql_error)?;
    let snapshot = read_connection(&connection, location)?;
    Ok(snapshot_counts(&snapshot))
}

/// Look for Zotero and decide which source an import would use.
pub fn probe(port: u16, override_dir: Option<&Path>, with_counts: bool) -> ZoteroProbe {
    let location = locate_zotero(override_dir);
    let local_api = local_api_state(port);
    let mut blocked_reason = None;
    let source = match (local_api, &location) {
        (LocalApiState::Enabled, _) => Some(ZoteroSource::LocalApi),
        (LocalApiState::NotRunning, Some(_)) => Some(ZoteroSource::Database),
        (LocalApiState::Disabled, _) => {
            blocked_reason = Some(
                "Zotero is running with its local API switched off. Enable \"Allow other \
                 applications on this computer to communicate with Zotero\" in Zotero's \
                 Settings → Advanced, or quit Zotero."
                    .to_string(),
            );
            None
        }
        (LocalApiState::NotRunning, None) => {
            blocked_reason = Some("No Zotero data directory was found.".to_string());
            None
        }
    };
    let counts = if with_counts {
        match source {
            Some(ZoteroSource::LocalApi) => read_local_api(port, location.as_ref())
                .map(|snapshot| snapshot_counts(&snapshot))
                .map_err(|error| blocked_reason = Some(error))
                .ok(),
            Some(ZoteroSource::Database) => location
                .as_ref()
                .map(database_counts)
                .transpose()
                .map_err(|error| blocked_reason = Some(error))
                .ok()
                .flatten(),
            None => None,
        }
    } else {
        None
    };
    ZoteroProbe {
        data_dir: location
            .as_ref()
            .map(|location| location.data_dir.to_string_lossy().to_string()),
        database_found: location.is_some(),
        local_api,
        // Reading failed: the source is not usable after all.
        source: if with_counts && counts.is_none() {
            None
        } else {
            source
        },
        counts,
        blocked_reason,
    }
}

// ── Import ───────────────────────────────────────────────────────────────────

const MAX_REPORTED_WARNINGS: usize = 50;

/// Import a snapshot into the project at `base` and record the key mapping.
pub fn import_snapshot_at(
    base: &Path,
    snapshot: ZoteroSnapshot,
    source: ZoteroSource,
    data_dir: &Path,
    attachments: ZoteroAttachmentMode,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(StandardImportProgress),
) -> Result<ZoteroImportReport, String> {
    let counts = snapshot_counts(&snapshot);
    let drawing_annotations = snapshot
        .items
        .iter()
        .filter(|item| is_drawing_annotation(item))
        .count();
    let pristine_by_key = snapshot
        .items
        .iter()
        .chain(snapshot.collections.iter())
        .filter_map(|item| Some((item["key"].as_str()?.to_string(), item.clone())))
        .collect::<BTreeMap<_, _>>();
    let collection_catalog = snapshot
        .collections
        .iter()
        .filter_map(crate::literature::zotero_collection_value)
        .collect::<BTreeMap<_, _>>();
    let items = snapshot
        .items
        .into_iter()
        .filter(is_importable)
        .collect::<Vec<_>>();
    let outcome = import_standard_items_at(
        base,
        StandardItemImport {
            format: "zotero-json".to_string(),
            items,
            collections: collection_catalog.clone(),
            // The importer resolves `storage:<file>` against
            // `<parent of this path>/storage/<key>/`.
            source_path: data_dir.join("zotero.sqlite"),
            attachments: match attachments {
                ZoteroAttachmentMode::Copy => AttachmentImportPolicy::CopyStoredKeepLinked,
                ZoteroAttachmentMode::Link => AttachmentImportPolicy::LinkFiles,
            },
            cancel,
            all_collections: true,
        },
        progress,
    )?;

    let now = runtime::now_iso8601();
    let link = |local_id: String, kind: &str, key: &str| runtime::LibraryExternalLink {
        local_id,
        object_kind: kind.to_string(),
        provider: PROVIDER.to_string(),
        library_ref: PERSONAL_LIBRARY.to_string(),
        remote_key: key.to_string(),
        remote_version: pristine_by_key
            .get(key)
            .and_then(|item| item["version"].as_i64())
            .unwrap_or(0),
        pristine: pristine_by_key.get(key).cloned().unwrap_or(Value::Null),
        synced_at: now.clone(),
    };
    let mut links = Vec::new();
    for (key, record_id) in &outcome.records_by_key {
        links.push(link(record_id.clone(), "item", key));
    }
    for (key, (kind, local_id, _record_id)) in &outcome.children_by_key {
        links.push(link(local_id.clone(), kind, key));
    }
    for (key, collection) in &collection_catalog {
        if let Some(local_id) = collection["id"].as_str() {
            links.push(link(local_id.to_string(), "collection", key));
        }
    }
    let mut store = runtime::open_literature_store_at(base)?;
    store.upsert_external_links(&links)?;

    let report = outcome.report;
    let warning_count = report.warnings.len();
    Ok(ZoteroImportReport {
        source,
        imported: report.imported,
        merged: report.merged,
        skipped: report.skipped,
        attachments: report.attachments,
        notes: report.notes,
        annotations: report.annotations,
        collections: report.collections,
        standalone_notes: counts.standalone_notes,
        standalone_attachments: counts.standalone_attachments,
        drawing_annotations,
        warnings: report
            .warnings
            .into_iter()
            .take(MAX_REPORTED_WARNINGS)
            .collect(),
        warning_count,
        total: report.total,
        cancelled: outcome.cancelled,
    })
}

/// Read the user's Zotero library from the best available source and import it.
pub fn import_zotero_at(
    base: &Path,
    options: &ZoteroImportOptions,
    port: u16,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(StandardImportProgress),
) -> Result<ZoteroImportReport, String> {
    let override_dir = options.data_dir.as_deref().map(Path::new);
    let location = locate_zotero(override_dir);
    progress(StandardImportProgress {
        phase: "reading",
        done: 0,
        total: 0,
    });
    let (snapshot, source) = match local_api_state(port) {
        LocalApiState::Enabled => (
            read_local_api(port, location.as_ref())?,
            ZoteroSource::LocalApi,
        ),
        LocalApiState::Disabled => {
            return Err(probe(port, override_dir, false)
                .blocked_reason
                .unwrap_or_else(|| "Zotero's local API is switched off".to_string()))
        }
        LocalApiState::NotRunning => {
            let location = location
                .as_ref()
                .ok_or_else(|| "No Zotero data directory was found.".to_string())?;
            (read_database(location)?, ZoteroSource::Database)
        }
    };
    let data_dir = location
        .as_ref()
        .map(|location| location.data_dir.clone())
        .or_else(|| home_dir().map(|home| home.join("Zotero")))
        .unwrap_or_default();
    import_snapshot_at(
        base,
        snapshot,
        source,
        &data_dir,
        options.attachments,
        cancel,
        progress,
    )
}

#[cfg(test)]
#[path = "tests/zotero.rs"]
mod tests;
