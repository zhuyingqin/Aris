use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use runtime::TokenUsage;
use serde::{Deserialize, Serialize};

use crate::state;

static USAGE_LOG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLogEntry {
    pub created_at: u64,
    pub session_id: String,
    #[serde(default = "default_usage_role")]
    pub role: String,
    #[serde(default)]
    pub server: String,
    pub model: String,
    pub provider: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    #[serde(default)]
    pub cache_creation_input_tokens: u32,
    #[serde(default)]
    pub cache_read_input_tokens: u32,
    /// Wall-clock duration of **this request** in milliseconds — request sent
    /// to response complete, retries included. `0` when the timing was not
    /// captured (legacy rows, non-executor entries, or a turn whose request
    /// count did not line up with its usage rows).
    ///
    /// It used to hold the whole *turn's* duration, stamped identically onto
    /// every request row of that turn. Anything summing the column then counted
    /// the same interval once per request: one 3.2-hour session reported 27
    /// hours. Per-request is also the number worth having — a turn total says
    /// nothing about which call was slow.
    #[serde(default)]
    pub duration_ms: u64,
    /// Elapsed turn time (take max per turn), or final duration on batch logs. Separate
    /// from request latency so tools/approvals survive event-log compaction
    /// without inflating per-request duration totals. Zero on legacy rows.
    #[serde(default)]
    pub turn_duration_ms: u64,
    /// Reasoning effort applied for this turn (empty when not applicable or on
    /// legacy rows).
    #[serde(default)]
    pub reasoning_effort: String,
    /// Which turn these rows belong to.
    ///
    /// Turn-level aggregates used to group by `(sessionId, createdAt)`, which
    /// only held because every row of a turn was written with an identical
    /// timestamp. Rows now carry their own request time, so the grouping has to
    /// be named rather than inferred. Empty on legacy rows, where consumers
    /// fall back to the old timestamp grouping.
    #[serde(default)]
    pub turn_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub request_id: String,
}

/// When and how long one model request took, captured from the wire trace.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelRequestTiming {
    pub finished_at_secs: u64,
    pub duration_ms: u64,
}

/// The rows a turn contributes to the log. Split out from the append so the
/// attribution rules are testable without touching the real log file.
#[allow(clippy::too_many_arguments)]
fn build_usage_rows(
    session_id: &str,
    turn_id: &str,
    role: &str,
    model: &str,
    provider: &str,
    server: &str,
    usages: &[TokenUsage],
    timings: &[ModelRequestTiming],
    turn_duration_ms: u64,
    reasoning_effort: &str,
    now_secs: u64,
) -> Vec<UsageLogEntry> {
    let aligned = timings.len() == usages.len();
    let mut entries = usages
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, usage)| has_billable_tokens(usage))
        .map(|(index, usage)| {
            let timing = if aligned {
                timings[index]
            } else {
                ModelRequestTiming::default()
            };
            UsageLogEntry {
                created_at: if timing.finished_at_secs > 0 {
                    timing.finished_at_secs
                } else {
                    now_secs
                },
                session_id: session_id.to_string(),
                role: role.to_string(),
                server: server.to_string(),
                model: model.to_string(),
                provider: provider.to_string(),
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_creation_input_tokens: usage.cache_creation_input_tokens,
                cache_read_input_tokens: usage.cache_read_input_tokens,
                duration_ms: timing.duration_ms,
                turn_duration_ms: 0,
                reasoning_effort: reasoning_effort.to_string(),
                turn_id: turn_id.to_string(),
                request_id: String::new(),
            }
        })
        .collect::<Vec<_>>();
    if !aligned {
        // One row carries the turn so the column still sums to real elapsed
        // time; stamping all of them (the old behaviour) counted the same
        // interval once per request.
        if let Some(last) = entries.last_mut() {
            last.duration_ms = turn_duration_ms;
        }
    }
    if let Some(last) = entries.last_mut() {
        last.turn_duration_ms = turn_duration_ms;
    }
    entries
}

/// Append one row per billable request of a turn.
///
/// `timings` must be positionally aligned with `usages` — the *n*-th request's
/// timing against the *n*-th request's usage. A length mismatch means the
/// alignment cannot be trusted (an interleaved reviewer run, a request that
/// returned no usage), and rather than mislabel every row the whole turn falls
/// back to `turn_duration_ms` on its last row and zero on the rest. That keeps
/// `sum(duration_ms)` equal to real elapsed time either way, which is the
/// property every aggregate over this log depends on.
pub fn append_turn_usage(
    session_id: &str,
    turn_id: &str,
    role: &str,
    model: &str,
    provider: &str,
    server: &str,
    usages: &[TokenUsage],
    timings: &[ModelRequestTiming],
    turn_duration_ms: u64,
    reasoning_effort: &str,
) -> Result<(), String> {
    let entries = build_usage_rows(
        session_id,
        turn_id,
        role,
        model,
        provider,
        server,
        usages,
        timings,
        turn_duration_ms,
        reasoning_effort,
        now_epoch_secs(),
    );
    append_rows(&usage_log_path(), &entries)
}

/// A recorder belongs to one runtime, not a session-wide timing queue. The
/// nonce separates revision/reviewer instances under the same audit turn.
/// There is no second summary write: a cancelled turn keeps its partial rows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn request_recorder(
    path: PathBuf, session: &str, turn: &str, role: &'static str,
    model: &str, provider: &str, server: &str, effort: &str, started: Instant,
) -> impl FnMut(TokenUsage, Duration) + Send + 'static {
    let (session, turn, model, provider, server, effort) = (
        session.to_owned(), turn.to_owned(), model.to_owned(), provider.to_owned(),
        server.to_owned(), effort.to_owned(),
    );
    let prefix = format!("{turn}:{role}:{:016x}", rand::random::<u64>());
    let mut sequence = 0_u64;
    move |usage, duration| {
        sequence += 1;
        let now = now_epoch_secs();
        let timing = ModelRequestTiming { finished_at_secs: now, duration_ms: duration.as_millis() as u64 };
        let mut rows = build_usage_rows(&session, &turn, role, &model, &provider, &server,
            &[usage], &[timing], started.elapsed().as_millis() as u64, &effort, now);
        if let Some(row) = rows.first_mut() {
            row.request_id = format!("{prefix}:{sequence}");
            if let Err(error) = append_rows(&path, &rows) {
                eprintln!("SomniQ: failed to write request usage: {error}");
            }
        }
    }
}

fn append_rows(path: &Path, entries: &[UsageLogEntry]) -> Result<(), String> {
    if entries.is_empty() { return Ok(()); }
    let _guard = USAGE_LOG_LOCK
        .lock()
        .map_err(|_| "usage log lock poisoned".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    for entry in entries {
        let line = serde_json::to_string(&entry).map_err(|error| error.to_string())?;
        writeln!(file, "{line}").map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub(crate) fn usage_log_path() -> PathBuf {
    state::state_root().join("usage-log.jsonl")
}

/// Remove only this task's rows under the same lock used by append. Preserve
/// unrelated and unrecognized rows byte-for-byte, including future schemas.
pub(crate) fn remove_session_usage_at(path: &Path, session_id: &str) -> Result<(), String> {
    let _guard = USAGE_LOG_LOCK.lock().map_err(|_| "usage log lock poisoned".to_string())?;
    let content = match fs::read(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("Cannot remove figure usage records: {error}")),
    };
    let mut retained = Vec::with_capacity(content.len());
    for line in content.split_inclusive(|byte| *byte == b'\n') {
        let belongs = serde_json::from_slice::<serde_json::Value>(line).ok()
            .is_some_and(|entry| entry.get("sessionId").and_then(|id| id.as_str()) == Some(session_id));
        if !belongs { retained.extend_from_slice(line); }
    }
    if retained.len() == content.len() { return Ok(()); }
    if retained.is_empty() {
        fs::remove_file(path).map_err(|error| format!("Cannot remove figure usage records: {error}"))
    } else {
        runtime::write_file_atomically(path, &retained)
            .map_err(|error| format!("Cannot remove figure usage records: {error}"))
    }
}

/// Return only the usage entries belonging to one chat session. Debug exports
/// must never attach the process-wide usage ledger because it can contain
/// metadata from unrelated conversations.
pub(crate) fn session_usage_log(session_id: &str) -> Result<String, String> {
    let content = match fs::read_to_string(usage_log_path()) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.to_string()),
    };
    Ok(filter_usage_log_for_session(&content, session_id))
}

/// The executor model this chat session last ran on, from the usage ledger.
///
/// Sessions created before a chat remembered its own model carry no `model`
/// field, so they followed the app-wide default and silently switched model
/// whenever another conversation changed that default. The ledger is the only
/// durable record of what such a session actually used.
pub(crate) fn session_last_executor_model(session_id: &str) -> Result<Option<String>, String> {
    let content = match fs::read_to_string(usage_log_path()) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    Ok(last_executor_model_in(&content, session_id))
}

fn last_executor_model_in(content: &str, session_id: &str) -> Option<String> {
    content
        .lines()
        .rev()
        // Cheap substring gate first: the ledger holds every conversation.
        .filter(|line| line.contains(session_id))
        .filter_map(|line| serde_json::from_str::<UsageLogEntry>(line).ok())
        .find(|entry| {
            entry.session_id == session_id
                && entry.role == "executor"
                && !entry.model.trim().is_empty()
        })
        .map(|entry| entry.model.trim().to_string())
}

fn filter_usage_log_for_session(content: &str, session_id: &str) -> String {
    let mut filtered = String::new();
    for line in content.lines() {
        let Ok(entry) = serde_json::from_str::<UsageLogEntry>(line) else {
            continue;
        };
        if entry.session_id == session_id {
            filtered.push_str(line);
            filtered.push('\n');
        }
    }
    filtered
}

fn has_billable_tokens(usage: &TokenUsage) -> bool {
    usage.input_tokens > 0
        || usage.output_tokens > 0
        || usage.cache_creation_input_tokens > 0
        || usage.cache_read_input_tokens > 0
}

fn default_usage_role() -> String {
    "executor".to_string()
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "tests/usage_log.rs"]
mod tests;
