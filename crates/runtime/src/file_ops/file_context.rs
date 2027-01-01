//! Session-local small text snapshots. A snapshot is a read optimisation, never
//! authority to write. Mutations still compare the actual bytes under the path lock.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub(super) const MAX_ENTRIES: usize = 64;
const TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Eq, PartialEq)]
struct Key {
    session: String,
    root: PathBuf,
    path: PathBuf,
}

#[derive(PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
    identity: (u64, u64, i64, i64),
}

// The stable Windows MetadataExt still lacks change_time. LastWriteTime +
// size alone misses same-size replacements with restored timestamps.
#[cfg(windows)]
#[allow(unsafe_code)]
fn identity(file: &fs::File, _: &fs::Metadata) -> Option<(u64, u64, i64, i64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
    };
    let mut basic = FILE_BASIC_INFO::default();
    let mut id = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: live borrowed handle; each output buffer is the corresponding
    // Win32 structure, writable for the duration of the synchronous call.
    let ok = unsafe {
        GetFileInformationByHandle(file.as_raw_handle(), &mut id) != 0
            && GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                std::ptr::from_mut(&mut basic).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            ) != 0
    };
    (ok && basic.ChangeTime != 0).then_some((
        u64::from(id.dwVolumeSerialNumber),
        (u64::from(id.nFileIndexHigh) << 32) | u64::from(id.nFileIndexLow),
        basic.ChangeTime,
        basic.CreationTime,
    ))
}

#[cfg(unix)]
fn identity(_: &fs::File, meta: &fs::Metadata) -> Option<(u64, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()))
}
#[cfg(not(any(unix, windows)))]
fn identity(_: &fs::File, _: &fs::Metadata) -> Option<(u64, u64, i64, i64)> {
    None
}

fn stamp(file: &fs::File) -> Option<Stamp> {
    let meta = file.metadata().ok()?;
    Some(Stamp {
        modified: meta.modified().ok()?,
        len: meta.len(),
        identity: identity(file, &meta)?,
    })
}

struct Snapshot {
    text: String,
    revision: String,
    utf8: bool,
    stamp: Option<Stamp>,
    loaded: Instant,
}

type Slot = Arc<Mutex<Option<Arc<Snapshot>>>>;
#[derive(Default)]
struct Ledger(Mutex<VecDeque<(Key, Slot)>>);

impl Ledger {
    fn slot(&self, key: Key) -> Slot {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let slot = entries
            .iter()
            .position(|(k, _)| k == &key)
            .and_then(|i| entries.remove(i))
            .map(|(_, slot)| slot)
            .unwrap_or_default();
        if entries.len() >= MAX_ENTRIES {
            entries.pop_front();
        }
        entries.push_back((key, slot.clone()));
        slot
    }
}

/// One tool invocation, shared by its scoped read workers. Anonymous callers
/// only share within this invocation. Every lookup rechecks the path policy.
pub struct FileContext {
    session: String,
    ledger: Arc<Ledger>,
    loads: AtomicUsize,
    hits: AtomicUsize,
}

impl FileContext {
    #[must_use]
    pub fn new(session: Option<&str>) -> Self {
        static SHARED: OnceLock<Arc<Ledger>> = OnceLock::new();
        let session = session.filter(|s| !s.trim().is_empty());
        let ledger = if session.is_some() {
            SHARED.get_or_init(Default::default).clone()
        } else {
            Arc::default()
        };
        Self {
            session: session.unwrap_or_default().to_owned(),
            ledger,
            loads: AtomicUsize::default(),
            hits: AtomicUsize::default(),
        }
    }

    #[must_use]
    pub fn metrics(&self) -> serde_json::Value {
        serde_json::json!({
            "snapshotLoads": self.loads.load(Ordering::Relaxed),
            "snapshotHits": self.hits.load(Ordering::Relaxed),
        })
    }

    fn slot(&self, path: &Path) -> io::Result<Slot> {
        Ok(self.ledger.slot(Key {
            session: self.session.clone(),
            root: workspace_root()?.unwrap_or(crate::execution_current_dir()?),
            path: path.to_owned(),
        }))
    }

    /// Reopen the destination, bypassing cached bytes. The new snapshot also
    /// serves follow-up windows; verification needs no line rendering.
    pub fn verify_revision(&self, path: &str, revision: &str) -> io::Result<bool> {
        let path = normalize_read_path(path)?;
        Ok(self.load(&path, true)?.revision == revision)
    }

    /// Validate stored evidence against the current, policy-checked snapshot.
    pub(crate) fn matches_revision(&self, path: &Path, revision: &str) -> bool {
        path.to_str().and_then(|p| normalize_read_path(p).ok()).is_some_and(|real| {
            real == path && self.load(&real, false).is_ok_and(|s| s.revision == revision)
        })
    }

    fn load(&self, path: &Path, refresh: bool) -> io::Result<Arc<Snapshot>> {
        self.snapshot(path, refresh, false)
    }

    fn snapshot(&self, path: &Path, refresh: bool, grep: bool) -> io::Result<Arc<Snapshot>> {
        let slot = self.slot(path)?;
        let mut entry = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut file = fs::File::open(path)?;
        let before = stamp(&file);
        if let Some(hit) = entry.as_ref().filter(|s| {
            !refresh && before.is_some() && s.stamp == before && s.loaded.elapsed() < TTL
        }) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(hit.clone());
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(GREP_MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > GREP_MAX_FILE_BYTES {
            return Err(io::Error::other(
                "File grew beyond the text snapshot limit; retry with a smaller window",
            ));
        }
        self.loads.fetch_add(1, Ordering::Relaxed);
        let after = stamp(&file);
        if before != after {
            return Err(io::Error::other(
                "File changed during read; retry this path",
            ));
        }
        let revision = content_revision(&bytes);
        let (text, utf8) = if grep {
            let text = decode_grep_candidate(bytes).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "not searchable UTF-8 text")
            })?;
            (text, true)
        } else {
            decode_text_with_encoding(&bytes)?
        };
        let snapshot = Arc::new(Snapshot {
            text,
            utf8,
            revision,
            stamp: after,
            loaded: Instant::now(),
        });
        // Grep historically sniffs only the initial bytes for binary data. A
        // later NUL must never enter the general read or patch cache.
        if snapshot.text.len() < STREAMING_TEXT_READ_THRESHOLD_BYTES as usize
            && (!grep || !snapshot.text.as_bytes().contains(&0))
        {
            *entry = Some(snapshot.clone());
        }
        Ok(snapshot)
    }

    // Used only after the caller has resolved a *writable* canonical path.
    // Publication always revalidates the full revision under the writer lock.
    pub(super) fn patch_source(&self, path: &Path, revision: &str) -> io::Result<String> {
        validate_text_target(path)?;
        let snapshot = self.load(path, false)?;
        if !snapshot.utf8 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Patch requires UTF-8 text",
            ));
        }
        validate_revision_match(path, revision, snapshot.revision.clone())?;
        Ok(snapshot.text.clone())
    }

    pub fn grep(
        &self,
        input: &GrepSearchInput,
        cancel: &dyn Fn() -> bool,
    ) -> io::Result<GrepSearchOutput> {
        grep_search_in_context(input, cancel, Some(self))
    }

    pub(super) fn grep_candidate(&self, path: &Path, skipped_large: &mut usize) -> Option<String> {
        let path = normalize_read_path(&display_path(path)).ok()?;
        if fs::metadata(&path).ok()?.len() >= STREAMING_TEXT_READ_THRESHOLD_BYTES {
            return read_grep_candidate(&path, skipped_large);
        }
        let snapshot = self.snapshot(&path, false, true).ok()?;
        snapshot.utf8.then(|| snapshot.text.clone())
    }

    pub fn read(
        &self,
        path: &str,
        offset: Option<usize>,
        limit: Option<usize>,
        refresh: bool,
    ) -> io::Result<ReadFileOutput> {
        let absolute = normalize_read_path(path)?;
        if is_pdf_path(&absolute)
            || fs::metadata(&absolute)?.len() >= STREAMING_TEXT_READ_THRESHOLD_BYTES
        {
            return read_resolved_file(absolute, offset, limit);
        }
        let snapshot = self.load(&absolute, refresh)?;
        Ok(read_text_payload(
            absolute,
            &snapshot.text,
            offset,
            limit,
            snapshot.revision.clone(),
        ))
    }

    pub fn read_with_images(
        &self,
        path: &str,
        offset: Option<usize>,
        limit: Option<usize>,
        refresh: bool,
    ) -> io::Result<ReadFileResult> {
        if image_media_type(path).is_some() {
            return read_image_file(path).map(ReadFileResult::Image);
        }
        self.read(path, offset, limit, refresh)
            .map(ReadFileResult::Text)
    }
}

/// Literal, line-oriented search for edit anchors. Returned text and revision
/// always come from the same bytes. Never return a clipped line as an anchor.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextSearch {
    #[serde(rename = "kind")]
    _kind: String,
    patterns: Vec<String>,
    path: Option<String>,
    glob: Option<String>,
    context_lines: Option<usize>,
    head_limit: Option<usize>,
    #[serde(default)]
    refresh: bool,
}

impl FileContext {
    pub fn search(
        &self,
        input: &ContextSearch,
        cancel: &dyn Fn() -> bool,
    ) -> io::Result<serde_json::Value> {
        use serde_json::json;
        if !(1..=16).contains(&input.patterns.len())
            || input
                .patterns
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 512 || s.contains(['\r', '\n']))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "patterns must be 1..16 nonempty single-line literals of at most 512 bytes",
            ));
        }
        let context = input.context_lines.unwrap_or(2).min(8);
        let limit = input.head_limit.unwrap_or(40).clamp(1, 128);
        let budget = SearchBudget {
            started: Instant::now(),
            should_cancel: cancel,
        };
        let base = input
            .path
            .as_deref()
            .map(normalize_read_path)
            .transpose()?
            .or(workspace_root()?)
            .unwrap_or(crate::execution_current_dir()?);
        let filter = input
            .glob
            .as_deref()
            .map(Pattern::new)
            .transpose()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let (paths, stop) = collect_search_files(&base, &budget, None)?;
        if stop == Some(SearchStop::Cancelled) {
            return Err(search_interrupted());
        }
        let mut truncated = stop.is_some();
        let mut skipped = 0usize;
        let mut scanned = 0usize;
        let mut matches = 0usize;
        let mut remaining = 32_000usize;
        let mut results = Vec::new();
        // In a large tree, later non-matches would evict the very anchors
        // returned to the caller. Retain at most 16 small matching snapshots.
        let broad = paths.len() > MAX_ENTRIES;
        let mut anchors = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for path in paths {
            match budget.check() {
                Some(SearchStop::Cancelled) => return Err(search_interrupted()),
                Some(SearchStop::OutOfTime) => {
                    truncated = true;
                    break;
                }
                None => {}
            }
            if filter.as_ref().is_some_and(|g| {
                !g.matches_path_with(&path, glob_match_options())
                    && !g.matches_path_with(
                        path.strip_prefix(&base).unwrap_or(&path),
                        glob_match_options(),
                    )
            }) {
                continue;
            }
            let Ok(path) = normalize_read_path(&display_path(&path)) else {
                skipped += 1;
                continue;
            };
            if !seen.insert(path.clone()) {
                continue;
            }
            if results.len() == 16 || matches >= limit || remaining == 0 {
                truncated = true;
                break;
            }
            if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= GREP_MAX_FILE_BYTES)
                || is_pdf_path(&path)
            {
                skipped += 1;
                continue;
            }
            scanned += 1;
            let Ok(snap) = self.load(&path, input.refresh) else {
                skipped += 1;
                continue;
            };
            if !snap.utf8 {
                skipped += 1;
                continue;
            }
            let mut ranges = Vec::<(usize, usize)>::new();
            let mut hits = Vec::new();
            for (i, line) in snap.text.lines().enumerate() {
                if !input.patterns.iter().any(|p| line.contains(p)) {
                    continue;
                }
                if matches >= limit {
                    truncated = true;
                    break;
                }
                hits.push(i + 1);
                matches += 1;
                let start = i.saturating_sub(context);
                if let Some(last) = ranges.last_mut().filter(|last| last.1 >= start) {
                    last.1 = i + 1 + context;
                } else {
                    ranges.push((start, i + 1 + context));
                }
            }
            if hits.is_empty() {
                continue;
            }
            let mut windows = Vec::new();
            let mut lines = snap.text.lines().enumerate().peekable();
            for (start, end) in ranges {
                while lines.peek().is_some_and(|(i, _)| *i < start) {
                    lines.next();
                }
                let mut text = Vec::new();
                while lines.peek().is_some_and(|(i, _)| *i < end) {
                    let (_, line) = lines.next().unwrap();
                    if line.len() + 1 > remaining {
                        truncated = true;
                        remaining = 0;
                        break;
                    }
                    remaining -= line.len() + 1;
                    text.push(line);
                }
                if !text.is_empty() {
                    windows.push(EditContextWindow {
                        start_line: start + 1,
                        end_line: start + text.len(),
                        content: text.join("\n"),
                    });
                }
                if remaining == 0 {
                    break;
                }
            }
            results.push(json!({
                "filePath": display_path(&path), "revision": snap.revision,
                "matchedLines": hits, "windows": windows
            }));
            if broad && snap.text.len() < STREAMING_TEXT_READ_THRESHOLD_BYTES as usize {
                anchors.push((path, snap));
            }
        }
        for (path, snap) in anchors {
            // Do not overwrite a newer concurrent read. Even these entries
            // are checked against a freshly opened handle on every lookup.
            self.slot(&path)?
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_or_insert(snap);
        }
        Ok(json!({
            "files": results, "matchedLines": matches, "scanned": scanned,
            "skipped": skipped, "truncated": truncated
        }))
    }
}
