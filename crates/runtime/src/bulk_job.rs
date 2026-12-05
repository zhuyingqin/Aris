//! Bulk jobs: one instruction applied to many items, driven by the host.
//!
//! A chat turn is built to answer a question: its budgets (iterations, time,
//! retrieval calls) keep the model converging. Work over thousands of items
//! does not fit that shape; forced into it, it was cut into pieces and lost
//! verified results at a delivery checkpoint (debug export 134). A job keeps
//! the item list and every item's outcome in a ledger, and the host runs each
//! item in a short turn of its own. The model only reports each item's result;
//! the host checks it, saves it and decides what runs next and when to stop,
//! from progress rather than from how many attempts were made.
//!
//! This module is the host-independent part: the job and item model, the
//! SQLite ledger, claiming and settling items, the stop rules, and the small
//! helpers the runner needs (result checking, sink arguments, item lists read
//! from files). The desktop owns running items, sinks, approval and the UI.
//! Design: `docs/development-logic/long-running-bulk-work.md` §5.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Items one job may hold.
pub const MAX_ITEMS: usize = 20_000;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_INSTRUCTION_CHARS: usize = 8_000;
pub const MAX_ITEM_DATA_BYTES: usize = 16 * 1024;
pub const MAX_KEY_CHARS: usize = 300;
pub const DEFAULT_ITEM_MAX_ITERATIONS: usize = 8;
pub const DEFAULT_ITEM_MAX_SECONDS: u64 = 180;
pub const DEFAULT_CONCURRENCY: usize = 2;
pub const MAX_CONCURRENCY: usize = 8;
pub const DEFAULT_REFUSALS_PER_HOST: usize = 3;
pub const DEFAULT_NO_PROGRESS_ITEMS: usize = 20;

// ── Model ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSpec {
    pub title: String,
    /// What to do for each item. The item's data is given with it.
    pub instruction: String,
    /// JSON Schema a `done` result must satisfy (a practical subset: type,
    /// properties, required, items, enum).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Tools an item's worker may use, by name. The host decides which names
    /// are allowed at all.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Which sources are acceptable, in the user's words, shown on the
    /// approval card and given to every worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_policy: Option<String>,
    #[serde(default)]
    pub sink: JobSink,
    #[serde(default)]
    pub limits: JobLimits,
    #[serde(default)]
    pub stop: StopPolicy,
    /// The model items run on; the configured executor when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Where results go besides the ledger.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSink {
    /// A project-relative `.jsonl` file one line per settled item is appended to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// A plugin tool called once for every `done` item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_tool: Option<PluginToolSink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginToolSink {
    pub plugin: String,
    pub tool: String,
    /// Arguments with placeholders: a string that is exactly `{{item.key}}`,
    /// `{{item.data.x}}`, `{{result}}` or `{{result.x}}` becomes that value;
    /// placeholders inside longer strings are replaced by their text.
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JobLimits {
    pub item_max_iterations: usize,
    pub item_max_seconds: u64,
    pub concurrency: usize,
    /// Stop taking new items after this much running time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_job_minutes: Option<u64>,
    /// Stop taking new items after this many model tokens (input + output).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_job_tokens: Option<u64>,
}

impl Default for JobLimits {
    fn default() -> Self {
        Self {
            item_max_iterations: DEFAULT_ITEM_MAX_ITERATIONS,
            item_max_seconds: DEFAULT_ITEM_MAX_SECONDS,
            concurrency: DEFAULT_CONCURRENCY,
            max_job_minutes: None,
            max_job_tokens: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StopPolicy {
    /// Items in a row one host refuses before the job pauses.
    pub refusals_per_host: usize,
    /// Items in a row that end without an answer (failed or refused) before
    /// the job pauses.
    pub no_progress_items: usize,
}

impl Default for StopPolicy {
    fn default() -> Self {
        Self {
            refusals_per_host: DEFAULT_REFUSALS_PER_HOST,
            no_progress_items: DEFAULT_NO_PROGRESS_ITEMS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobItemInput {
    pub key: String,
    #[serde(default)]
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PauseReason {
    /// The user paused it.
    User,
    /// The app stopped while it ran.
    Interrupted,
    /// One host refused several items in a row.
    Refused { host: String },
    /// Several items in a row ended without an answer.
    NoProgress { items: usize },
    /// A job budget ran out.
    Budget { what: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum JobState {
    Running,
    Paused { reason: PauseReason },
    /// Every item reached a final status.
    Done,
    Canceled,
    Failed { error: String },
}

impl JobState {
    #[must_use]
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemStatus {
    Todo,
    Running,
    /// Answered, with a result.
    Done,
    /// Checked; there is nothing to report for it.
    Empty,
    /// Could not be completed (an error, no result, a bad result). Retryable.
    Failed,
    /// An external source refused it. Not retried automatically.
    Refused,
    Skipped,
}

impl ItemStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Running => "running",
            Self::Done => "done",
            Self::Empty => "empty",
            Self::Failed => "failed",
            Self::Refused => "refused",
            Self::Skipped => "skipped",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "todo" => Self::Todo,
            "running" => Self::Running,
            "done" => Self::Done,
            "empty" => Self::Empty,
            "failed" => Self::Failed,
            "refused" => Self::Refused,
            "skipped" => Self::Skipped,
            _ => return None,
        })
    }

    /// Whether the item reached an answer: something found, or confirmed absent.
    #[must_use]
    pub fn is_answer(self) -> bool {
        matches!(self, Self::Done | Self::Empty)
    }

    #[must_use]
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Todo | Self::Running)
    }
}

/// What a worker reported for its item, or what the host concluded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemOutcome {
    pub status: ItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Why it is empty, failed or refused, in a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The host that refused, for a refused item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Where the result came from: `{ url, excerpt?, kind? }`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Value>,
}

impl ItemOutcome {
    #[must_use]
    pub fn failed(reason: impl Into<String>) -> Self {
        Self {
            status: ItemStatus::Failed,
            result: None,
            reason: Some(reason.into()),
            host: None,
            sources: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobCounts {
    pub total: usize,
    pub todo: usize,
    pub running: usize,
    pub done: usize,
    pub empty: usize,
    pub failed: usize,
    pub refused: usize,
    pub skipped: usize,
}

impl JobCounts {
    fn add(&mut self, status: ItemStatus, count: usize) {
        self.total += count;
        let slot = match status {
            ItemStatus::Todo => &mut self.todo,
            ItemStatus::Running => &mut self.running,
            ItemStatus::Done => &mut self.done,
            ItemStatus::Empty => &mut self.empty,
            ItemStatus::Failed => &mut self.failed,
            ItemStatus::Refused => &mut self.refused,
            ItemStatus::Skipped => &mut self.skipped,
        };
        *slot += count;
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub model_calls: u64,
    /// Seconds items have been running, summed over runs.
    pub running_secs: u64,
}

impl JobUsage {
    #[must_use]
    pub fn tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub id: String,
    /// The conversation that started it, to report back to.
    pub session_id: String,
    pub spec: JobSpec,
    pub state: JobState,
    /// Generation: pausing or cancelling bumps it, so a late result from an
    /// earlier run cannot settle an item.
    pub run_seq: u32,
    pub created_at: i64,
    pub updated_at: i64,
    pub counts: JobCounts,
    pub usage: JobUsage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRow {
    pub key: String,
    pub ordinal: usize,
    pub data: Value,
    pub status: ItemStatus,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Value>,
    pub updated_at: i64,
}

// ── Spec checks ──────────────────────────────────────────────────────────────

/// Check a spec and bring its limits into range. `allowed_tools` is the set of
/// tool names the host lets a worker use.
pub fn normalize_spec(mut spec: JobSpec, allowed_tools: &[&str]) -> Result<JobSpec, String> {
    spec.title = spec.title.trim().to_string();
    if spec.title.is_empty() || spec.title.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("title must have 1..{MAX_TITLE_CHARS} characters"));
    }
    spec.instruction = spec.instruction.trim().to_string();
    if spec.instruction.is_empty() || spec.instruction.chars().count() > MAX_INSTRUCTION_CHARS {
        return Err(format!("instruction must have 1..{MAX_INSTRUCTION_CHARS} characters"));
    }
    if let Some(schema) = &spec.output_schema {
        if !schema.is_object() {
            return Err("outputSchema must be a JSON Schema object".into());
        }
    }
    let mut seen = HashSet::new();
    spec.tools.retain(|tool| seen.insert(tool.clone()));
    if let Some(tool) = spec.tools.iter().find(|tool| !allowed_tools.contains(&tool.as_str())) {
        return Err(format!(
            "a job's items cannot use {tool}; allowed: {}",
            allowed_tools.join(", ")
        ));
    }
    if let Some(file) = &spec.sink.file {
        check_project_relative(file)?;
        if !file.to_ascii_lowercase().ends_with(".jsonl") {
            return Err("sink.file must be a project-relative .jsonl file".into());
        }
    }
    if let Some(sink) = &spec.sink.plugin_tool {
        if sink.plugin.trim().is_empty() || sink.tool.trim().is_empty() {
            return Err("sink.pluginTool needs plugin and tool".into());
        }
        if !sink.arguments.is_object() {
            return Err("sink.pluginTool.arguments must be an object".into());
        }
    }
    let limits = &mut spec.limits;
    limits.item_max_iterations = limits.item_max_iterations.clamp(2, 30);
    limits.item_max_seconds = limits.item_max_seconds.clamp(30, 1_200);
    limits.concurrency = limits.concurrency.clamp(1, MAX_CONCURRENCY);
    limits.max_job_minutes = limits.max_job_minutes.filter(|minutes| *minutes > 0);
    limits.max_job_tokens = limits.max_job_tokens.filter(|tokens| *tokens > 0);
    spec.stop.refusals_per_host = spec.stop.refusals_per_host.clamp(1, 50);
    spec.stop.no_progress_items = spec.stop.no_progress_items.clamp(3, 500);
    spec.source_policy = spec
        .source_policy
        .map(|policy| policy.trim().to_string())
        .filter(|policy| !policy.is_empty());
    Ok(spec)
}

/// A path inside the project: relative, no `..`, no drive or root.
pub fn check_project_relative(path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    let bad = trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains(':')
        || trimmed.split(['/', '\\']).any(|part| part == "..");
    if bad {
        return Err(format!("{path} must be a path inside the project"));
    }
    Ok(())
}

/// Check items before they go into a ledger.
pub fn check_items(items: &[JobItemInput]) -> Result<(), String> {
    if items.is_empty() {
        return Err("a job needs at least one item".into());
    }
    if items.len() > MAX_ITEMS {
        return Err(format!("a job holds at most {MAX_ITEMS} items"));
    }
    let mut keys = HashSet::new();
    for item in items {
        let key = item.key.trim();
        if key.is_empty() || key.chars().count() > MAX_KEY_CHARS {
            return Err(format!("every item needs a key of 1..{MAX_KEY_CHARS} characters"));
        }
        if !keys.insert(key) {
            return Err(format!("item key {key} appears twice"));
        }
        if serde_json::to_vec(&item.data).map_or(true, |bytes| bytes.len() > MAX_ITEM_DATA_BYTES) {
            return Err(format!("item {key} carries more than {MAX_ITEM_DATA_BYTES} bytes of data"));
        }
    }
    Ok(())
}

// ── Items from files ─────────────────────────────────────────────────────────

/// Items read from a file's text: `.jsonl` (one object per line), `.csv`
/// (a header row), or `.txt` (one key per line). `key_field` names the field
/// that is the key; the first column (CSV) or `key` (JSONL) by default.
pub fn items_from_text(
    path: &str,
    text: &str,
    key_field: Option<&str>,
) -> Result<Vec<JobItemInput>, String> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".jsonl") || lower.ends_with(".ndjson") {
        let field = key_field.unwrap_or("key");
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .enumerate()
            .map(|(index, line)| {
                let value: Value = serde_json::from_str(line)
                    .map_err(|error| format!("line {}: {error}", index + 1))?;
                let key = value
                    .get(field)
                    .map(|key| match key {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    })
                    .ok_or_else(|| format!("line {} has no {field}", index + 1))?;
                Ok(JobItemInput { key, data: value })
            })
            .collect()
    } else if lower.ends_with(".csv") {
        let mut rows = csv_rows(text).into_iter();
        let header = rows.next().ok_or("the CSV file is empty")?;
        let key_index = match key_field {
            Some(field) => header
                .iter()
                .position(|name| name == field)
                .ok_or_else(|| format!("the CSV has no {field} column"))?,
            None => 0,
        };
        rows.filter(|row| row.iter().any(|cell| !cell.trim().is_empty()))
            .map(|row| {
                let key = row.get(key_index).map(|cell| cell.trim().to_string()).unwrap_or_default();
                let data = header
                    .iter()
                    .zip(row.iter())
                    .map(|(name, cell)| (name.clone(), Value::String(cell.clone())))
                    .collect::<Map<_, _>>();
                Ok(JobItemInput { key, data: Value::Object(data) })
            })
            .collect()
    } else if lower.ends_with(".txt") {
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| JobItemInput { key: line.to_string(), data: json!({ "value": line }) })
            .collect())
    } else {
        Err("items can be read from .jsonl, .csv or .txt files".into())
    }
}

/// Rows of a CSV text: quoted fields, doubled quotes, commas and newlines in quotes.
fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', true) => quoted = false,
            ('"', false) if field.is_empty() => quoted = true,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\r', false) => {}
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (other, _) => field.push(other),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

// ── Results ──────────────────────────────────────────────────────────────────

/// Check a value against a JSON Schema subset: `type` (one or a list),
/// `properties`, `required`, `items`, `enum`. Unknown keywords are ignored.
pub fn check_against_schema(value: &Value, schema: &Value) -> Result<(), String> {
    check_node(value, schema, "result")
}

fn check_node(value: &Value, schema: &Value, at: &str) -> Result<(), String> {
    let Some(schema) = schema.as_object() else {
        return Ok(());
    };
    if let Some(expected) = schema.get("type") {
        let types: Vec<&str> = match expected {
            Value::String(name) => vec![name.as_str()],
            Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !types.is_empty() && !types.iter().any(|name| type_matches(value, name)) {
            return Err(format!("{at} must be {}", types.join(" or ")));
        }
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array) {
        if !options.contains(value) {
            return Err(format!("{at} must be one of {}", Value::Array(options.clone())));
        }
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for name in required.iter().filter_map(Value::as_str) {
                if object.get(name).is_none_or(Value::is_null) {
                    return Err(format!("{at}.{name} is required"));
                }
            }
        }
        if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
            for (name, property) in properties {
                if let Some(inner) = object.get(name).filter(|inner| !inner.is_null()) {
                    check_node(inner, property, &format!("{at}.{name}"))?;
                }
            }
        }
    }
    if let (Some(items), Some(element)) = (value.as_array(), schema.get("items")) {
        for (index, inner) in items.iter().enumerate() {
            check_node(inner, element, &format!("{at}[{index}]"))?;
        }
    }
    Ok(())
}

fn type_matches(value: &Value, name: &str) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|number| number.fract() == 0.0),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

/// The plugin tool's arguments for one item, with placeholders filled in.
#[must_use]
pub fn render_arguments(template: &Value, item: &JobItemInput, result: &Value) -> Value {
    let scope = json!({ "item": { "key": item.key, "data": item.data }, "result": result });
    render_value(template, &scope)
}

fn render_value(template: &Value, scope: &Value) -> Value {
    match template {
        Value::String(text) => {
            let trimmed = text.trim();
            if let Some(path) = trimmed.strip_prefix("{{").and_then(|rest| rest.strip_suffix("}}")) {
                if !path.contains("{{") {
                    return lookup(scope, path.trim()).cloned().unwrap_or(Value::Null);
                }
            }
            let mut out = String::new();
            let mut rest = text.as_str();
            while let Some(start) = rest.find("{{") {
                out.push_str(&rest[..start]);
                let Some(end) = rest[start..].find("}}") else {
                    out.push_str(&rest[start..]);
                    rest = "";
                    break;
                };
                let path = rest[start + 2..start + end].trim();
                match lookup(scope, path) {
                    Some(Value::String(value)) => out.push_str(value),
                    Some(Value::Null) | None => {}
                    Some(other) => out.push_str(&other.to_string()),
                }
                rest = &rest[start + end + 2..];
            }
            out.push_str(rest);
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|item| render_value(item, scope)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), render_value(value, scope)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn lookup<'a>(scope: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .filter(|part| !part.is_empty())
        .try_fold(scope, |value, part| value.get(part))
}

/// One line of the result file for a settled item.
#[must_use]
pub fn result_line(item: &JobItemInput, outcome: &ItemOutcome) -> String {
    let mut line = json!({ "key": item.key, "status": outcome.status.as_str() });
    if let Some(result) = &outcome.result {
        line["result"] = result.clone();
    }
    if let Some(reason) = &outcome.reason {
        line["reason"] = Value::String(reason.clone());
    }
    if let Some(host) = &outcome.host {
        line["host"] = Value::String(host.clone());
    }
    if !outcome.sources.is_empty() {
        line["sources"] = Value::Array(outcome.sources.clone());
    }
    line.to_string()
}

// ── Stop rules ───────────────────────────────────────────────────────────────

/// Whether the most recently settled items (newest first) call for a pause:
/// one host refusing several in a row, or several in a row ending without an
/// answer. `empty` counts as an answer: a confirmed absence is progress.
#[must_use]
pub fn stop_reason(policy: &StopPolicy, recent: &[(ItemStatus, Option<String>)]) -> Option<PauseReason> {
    if let Some((ItemStatus::Refused, Some(host))) = recent.first() {
        let streak = recent
            .iter()
            .take_while(|(status, other)| *status == ItemStatus::Refused && other.as_deref() == Some(host))
            .count();
        if streak >= policy.refusals_per_host {
            return Some(PauseReason::Refused { host: host.clone() });
        }
    }
    let window = policy.no_progress_items;
    if recent.len() >= window
        && recent
            .iter()
            .take(window)
            .all(|(status, _)| matches!(status, ItemStatus::Failed | ItemStatus::Refused))
    {
        return Some(PauseReason::NoProgress { items: window });
    }
    None
}

/// Whether a job budget ran out.
#[must_use]
pub fn budget_reason(limits: &JobLimits, usage: &JobUsage) -> Option<PauseReason> {
    if let Some(minutes) = limits.max_job_minutes {
        if usage.running_secs >= minutes.saturating_mul(60) {
            return Some(PauseReason::Budget { what: format!("{minutes} minutes of running time") });
        }
    }
    if let Some(tokens) = limits.max_job_tokens {
        if usage.tokens() >= tokens {
            return Some(PauseReason::Budget { what: format!("{tokens} model tokens") });
        }
    }
    None
}

// ── Ledger ───────────────────────────────────────────────────────────────────

/// The jobs of one project, with every item, in one SQLite file.
pub struct JobStore {
    connection: Connection,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

fn sql(error: rusqlite::Error) -> String {
    error.to_string()
}

impl JobStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let connection = Connection::open(path).map_err(sql)?;
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA busy_timeout=5000;
                 CREATE TABLE IF NOT EXISTS jobs (
                    id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL,
                    spec TEXT NOT NULL,
                    state TEXT NOT NULL,
                    run_seq INTEGER NOT NULL DEFAULT 0,
                    usage TEXT NOT NULL DEFAULT '{}',
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS items (
                    job_id TEXT NOT NULL,
                    key TEXT NOT NULL,
                    ordinal INTEGER NOT NULL,
                    data TEXT NOT NULL,
                    status TEXT NOT NULL,
                    attempts INTEGER NOT NULL DEFAULT 0,
                    run_seq INTEGER NOT NULL DEFAULT 0,
                    result TEXT,
                    reason TEXT,
                    host TEXT,
                    sources TEXT,
                    settled_seq INTEGER,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (job_id, key)
                 );
                 CREATE INDEX IF NOT EXISTS items_by_status ON items(job_id, status, ordinal);
                 CREATE INDEX IF NOT EXISTS items_by_settled ON items(job_id, settled_seq);",
            )
            .map_err(sql)?;
        Ok(Self { connection })
    }

    /// Record a new job with its items, running.
    pub fn create(
        &mut self,
        id: &str,
        session_id: &str,
        spec: &JobSpec,
        items: &[JobItemInput],
    ) -> Result<JobRecord, String> {
        check_items(items)?;
        let now = now_ms();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        transaction
            .execute(
                "INSERT INTO jobs (id, session_id, spec, state, run_seq, usage, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 1, '{}', ?5, ?5)",
                params![
                    id,
                    session_id,
                    serde_json::to_string(spec).map_err(|error| error.to_string())?,
                    serde_json::to_string(&JobState::Running).map_err(|error| error.to_string())?,
                    now
                ],
            )
            .map_err(sql)?;
        {
            let mut insert = transaction
                .prepare(
                    "INSERT INTO items (job_id, key, ordinal, data, status, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 'todo', ?5)",
                )
                .map_err(sql)?;
            for (ordinal, item) in items.iter().enumerate() {
                insert
                    .execute(params![id, item.key.trim(), ordinal as i64, item.data.to_string(), now])
                    .map_err(sql)?;
            }
        }
        transaction.commit().map_err(sql)?;
        self.get(id)?.ok_or_else(|| "the job was not saved".to_string())
    }

    pub fn get(&self, id: &str) -> Result<Option<JobRecord>, String> {
        let row = self
            .connection
            .query_row(
                "SELECT session_id, spec, state, run_seq, usage, created_at, updated_at FROM jobs WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                    ))
                },
            )
            .optional()
            .map_err(sql)?;
        let Some((session_id, spec, state, run_seq, usage, created_at, updated_at)) = row else {
            return Ok(None);
        };
        Ok(Some(JobRecord {
            id: id.to_string(),
            session_id,
            spec: serde_json::from_str(&spec).map_err(|error| error.to_string())?,
            state: serde_json::from_str(&state).map_err(|error| error.to_string())?,
            run_seq: u32::try_from(run_seq).unwrap_or(0),
            created_at,
            updated_at,
            counts: self.counts(id)?,
            usage: serde_json::from_str(&usage).unwrap_or_default(),
        }))
    }

    /// Every job, newest first.
    pub fn list(&self) -> Result<Vec<JobRecord>, String> {
        let ids = {
            let mut statement = self
                .connection
                .prepare("SELECT id FROM jobs ORDER BY created_at DESC")
                .map_err(sql)?;
            let ids = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(sql)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql)?;
            ids
        };
        ids.iter()
            .filter_map(|id| self.get(id).transpose())
            .collect()
    }

    pub fn counts(&self, id: &str) -> Result<JobCounts, String> {
        let mut statement = self
            .connection
            .prepare("SELECT status, COUNT(*) FROM items WHERE job_id = ?1 GROUP BY status")
            .map_err(sql)?;
        let mut counts = JobCounts::default();
        let rows = statement
            .query_map(params![id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))
            .map_err(sql)?;
        for row in rows {
            let (status, count) = row.map_err(sql)?;
            if let Some(status) = ItemStatus::parse(&status) {
                counts.add(status, usize::try_from(count).unwrap_or(0));
            }
        }
        Ok(counts)
    }

    /// Change a job's state. Leaving `running` bumps the generation, so items
    /// still in flight from the old run cannot settle; they go back to `todo`.
    pub fn set_state(&mut self, id: &str, state: &JobState) -> Result<JobRecord, String> {
        let current = self.get(id)?.ok_or("no such job")?;
        let bump = current.state.is_running() != state.is_running() || !state.is_running();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        transaction
            .execute(
                "UPDATE jobs SET state = ?2, run_seq = run_seq + ?3, updated_at = ?4 WHERE id = ?1",
                params![
                    id,
                    serde_json::to_string(state).map_err(|error| error.to_string())?,
                    i64::from(bump),
                    now_ms()
                ],
            )
            .map_err(sql)?;
        if bump {
            transaction
                .execute(
                    "UPDATE items SET status = 'todo', updated_at = ?2 WHERE job_id = ?1 AND status = 'running'",
                    params![id, now_ms()],
                )
                .map_err(sql)?;
        }
        transaction.commit().map_err(sql)?;
        self.get(id)?.ok_or_else(|| "no such job".to_string())
    }

    /// Take up to `count` waiting items for the run with generation `run_seq`.
    /// Nothing is taken when the job is not running or the generation moved.
    pub fn claim(&mut self, id: &str, run_seq: u32, count: usize) -> Result<Vec<ItemRow>, String> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let job: Option<(String, i64)> = transaction
            .query_row("SELECT state, run_seq FROM jobs WHERE id = ?1", params![id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
            .map_err(sql)?;
        let Some((state, current)) = job else {
            return Ok(Vec::new());
        };
        let running = serde_json::from_str::<JobState>(&state).is_ok_and(|state| state.is_running());
        if !running || current != i64::from(run_seq) || count == 0 {
            return Ok(Vec::new());
        }
        let keys = {
            let mut statement = transaction
                .prepare(
                    "SELECT key FROM items WHERE job_id = ?1 AND status = 'todo' ORDER BY ordinal LIMIT ?2",
                )
                .map_err(sql)?;
            let keys = statement
                .query_map(params![id, count as i64], |row| row.get::<_, String>(0))
                .map_err(sql)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql)?;
            keys
        };
        for key in &keys {
            transaction
                .execute(
                    "UPDATE items SET status = 'running', attempts = attempts + 1, run_seq = ?3, updated_at = ?4
                     WHERE job_id = ?1 AND key = ?2",
                    params![id, key, i64::from(run_seq), now_ms()],
                )
                .map_err(sql)?;
        }
        transaction.commit().map_err(sql)?;
        keys.iter()
            .map(|key| self.item(id, key)?.ok_or_else(|| format!("item {key} vanished")))
            .collect()
    }

    /// Record an item's outcome. Returns `false`, writing nothing, when the
    /// item is no longer running for generation `run_seq` (the job was paused,
    /// cancelled or restarted meanwhile).
    pub fn settle(&mut self, id: &str, run_seq: u32, key: &str, outcome: &ItemOutcome) -> Result<bool, String> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let next: i64 = transaction
            .query_row(
                "SELECT COALESCE(MAX(settled_seq), 0) + 1 FROM items WHERE job_id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(sql)?;
        let changed = transaction
            .execute(
                "UPDATE items SET status = ?4, result = ?5, reason = ?6, host = ?7, sources = ?8,
                    settled_seq = ?9, updated_at = ?10
                 WHERE job_id = ?1 AND key = ?2 AND status = 'running' AND run_seq = ?3",
                params![
                    id,
                    key,
                    i64::from(run_seq),
                    outcome.status.as_str(),
                    outcome.result.as_ref().map(Value::to_string),
                    outcome.reason,
                    outcome.host,
                    (!outcome.sources.is_empty()).then(|| Value::Array(outcome.sources.clone()).to_string()),
                    next,
                    now_ms()
                ],
            )
            .map_err(sql)?;
        transaction.commit().map_err(sql)?;
        Ok(changed == 1)
    }

    /// Add what a run of items cost.
    pub fn add_usage(&mut self, id: &str, add: &JobUsage) -> Result<(), String> {
        let mut usage = self.get(id)?.ok_or("no such job")?.usage;
        usage.input_tokens = usage.input_tokens.saturating_add(add.input_tokens);
        usage.output_tokens = usage.output_tokens.saturating_add(add.output_tokens);
        usage.model_calls = usage.model_calls.saturating_add(add.model_calls);
        usage.running_secs = usage.running_secs.saturating_add(add.running_secs);
        self.connection
            .execute(
                "UPDATE jobs SET usage = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, serde_json::to_string(&usage).map_err(|error| error.to_string())?, now_ms()],
            )
            .map_err(sql)?;
        Ok(())
    }

    /// Put items with these statuses back to `todo` (e.g. retry the failed ones).
    pub fn retry(&mut self, id: &str, statuses: &[ItemStatus]) -> Result<usize, String> {
        let mut total = 0;
        for status in statuses.iter().filter(|status| status.is_final()) {
            total += self
                .connection
                .execute(
                    "UPDATE items SET status = 'todo', result = NULL, reason = NULL, host = NULL, sources = NULL,
                        settled_seq = NULL, updated_at = ?3
                     WHERE job_id = ?1 AND status = ?2",
                    params![id, status.as_str(), now_ms()],
                )
                .map_err(sql)?;
        }
        Ok(total)
    }

    /// The most recently settled items, newest first: status and host.
    pub fn recent_settled(&self, id: &str, count: usize) -> Result<Vec<(ItemStatus, Option<String>)>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT status, host FROM items WHERE job_id = ?1 AND settled_seq IS NOT NULL
                 ORDER BY settled_seq DESC LIMIT ?2",
            )
            .map_err(sql)?;
        let rows = statement
            .query_map(params![id, count as i64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(sql)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql)?;
        Ok(rows
            .into_iter()
            .filter_map(|(status, host)| ItemStatus::parse(&status).map(|status| (status, host)))
            .collect())
    }

    pub fn item(&self, id: &str, key: &str) -> Result<Option<ItemRow>, String> {
        self.connection
            .query_row(
                &format!("{ITEM_COLUMNS} WHERE job_id = ?1 AND key = ?2"),
                params![id, key],
                item_row,
            )
            .optional()
            .map_err(sql)
    }

    /// Items in order, optionally only those with one status.
    pub fn items(
        &self,
        id: &str,
        status: Option<ItemStatus>,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<ItemRow>, String> {
        let limit = limit.clamp(1, 1_000) as i64;
        let offset = offset as i64;
        let mut statement;
        let rows = match status {
            Some(status) => {
                statement = self
                    .connection
                    .prepare(&format!("{ITEM_COLUMNS} WHERE job_id = ?1 AND status = ?2 ORDER BY ordinal LIMIT ?3 OFFSET ?4"))
                    .map_err(sql)?;
                statement.query_map(params![id, status.as_str(), limit, offset], item_row)
            }
            None => {
                statement = self
                    .connection
                    .prepare(&format!("{ITEM_COLUMNS} WHERE job_id = ?1 ORDER BY ordinal LIMIT ?2 OFFSET ?3"))
                    .map_err(sql)?;
                statement.query_map(params![id, limit, offset], item_row)
            }
        }
        .map_err(sql)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql)
    }

    /// On start-up: a job the app was running when it stopped is paused as
    /// interrupted, and its in-flight items wait again. Returns their ids.
    pub fn recover_interrupted(&mut self) -> Result<Vec<String>, String> {
        let running = self
            .list()?
            .into_iter()
            .filter(|job| job.state.is_running())
            .map(|job| job.id)
            .collect::<Vec<_>>();
        for id in &running {
            self.set_state(id, &JobState::Paused { reason: PauseReason::Interrupted })?;
        }
        Ok(running)
    }
}

const ITEM_COLUMNS: &str =
    "SELECT key, ordinal, data, status, attempts, result, reason, host, sources, updated_at FROM items";

fn item_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ItemRow> {
    let parse = |text: Option<String>| text.and_then(|text| serde_json::from_str::<Value>(&text).ok());
    Ok(ItemRow {
        key: row.get(0)?,
        ordinal: usize::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
        data: parse(Some(row.get(2)?)).unwrap_or(Value::Null),
        status: ItemStatus::parse(&row.get::<_, String>(3)?).unwrap_or(ItemStatus::Failed),
        attempts: u32::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
        result: parse(row.get(5)?),
        reason: row.get(6)?,
        host: row.get(7)?,
        sources: parse(row.get(8)?)
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default(),
        updated_at: row.get(9)?,
    })
}

#[cfg(test)]
#[path = "tests/bulk_job.rs"]
mod tests;
