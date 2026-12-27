//! Bounded local transformations. The provider sees just a page and a
//! content-bound handle. No user program, database query or network access.
mod operations;

use super::{from_value, io_to_string, ToolRunContext, ToolSpec};
use operations::{Issue, Step};
use runtime::{session_tables::SessionTables, PermissionMode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_SOURCE: usize = 8 * 1024 * 1024;
const MAX_ROWS: usize = 50_000;
const MAX_CELLS: usize = 400_000;
const MAX_STEPS: usize = 16;

pub(super) fn specs() -> Vec<ToolSpec> {
    let fields = json!({"type":"array","items":{"type":"string"},"maxItems":64,"uniqueItems":true});
    let query = ToolSpec {
        name: "DataQuery",
        description: concat!(
            "Use first for local table statistics, deduplication and filtering. Compute directly without reading the full file into chat. ",
            "Supports UTF-8 CSV (headers, text values), JSON object arrays or verified tool-output JSON. ",
            "Pass a workspace path or returned table: ID as source. Results persist in this chat. ",
            "Steps in order: filter(field, exact eq OR numeric gte/lte), deduplicate(field, optional normalize: doi/lowercase), ",
            "select(fields), aggregate(field, optional group_by fields) for count/mean/min/max/sampleStdDev. ",
            "Missing keys, duplicates, failed runs and invalid metrics go to issues. Source records are one-based, excluding CSV header. ",
            "Use view=columns for field names, issues for exclusions, trace with zero-based row for contributors, recipe for steps."
        ),
        input_schema: json!({"type":"object","properties":{
            "source":{"type":"string"},
            "pointer":{"type":"string","description":"JSON pointer to a nested array, e.g. /records"},
            "steps":{"type":"array","maxItems":MAX_STEPS,"items":{"type":"object","properties":{
                "op":{"type":"string","enum":["filter","deduplicate","select","aggregate"]},
                "field":{"type":"string"},"fields":fields,"group_by":fields,
                "eq":{"type":["string","number","boolean"]},"gte":{"type":"number"},"lte":{"type":"number"},
                "normalize":{"type":"string","enum":["doi","lowercase"]}
            },"required":["op"],"additionalProperties":false}},
            "view":{"type":"string","enum":["rows","columns","issues","trace","recipe"]},
            "row":{"type":"integer","minimum":0},
            "offset":{"type":"integer","minimum":0},
            "limit":{"type":"integer","minimum":1,"maximum":100,"default":5}
        },"required":["source"],"additionalProperties":false}),
        required_permission: PermissionMode::ReadOnly,
    };
    let publish = ToolSpec {
        name: "DataPublish",
        description: concat!(
            "Save a DataQuery table as a new workspace JSON evidence file with source revision, recipe, ",
            "all rows, contributor indexes and issues. Only on request to export or share. Never overwrites."
        ),
        input_schema: json!({"type":"object","properties":{
            "source":{"type":"string","description":"table: ID"},
            "path":{"type":"string","description":"New workspace .json file"}
        },"required":["source","path"],"additionalProperties":false}),
        required_permission: PermissionMode::WorkspaceWrite,
    };
    let mut specs = vec![query, publish];
    if std::env::var("ARIS_DATA_SCRIPT").as_deref() != Ok("0") {
        specs.push(ToolSpec {
            name: "DataScript",
            description: concat!(
                "For dependent multi-table analysis, joins or custom statistics. For one simple table prefer DataQuery. ",
                "List every project-relative CSV/JSON or table: ID in sources. code is a synchronous JS function body. ",
                "rows(source, steps=[]) automatically reads all pages as [{data,sourceRows}]. Use r.data.column and r.sourceRows[0] (one-based). ",
                "For counts, exclusions or trace use query(DataQueryArgs) for a single page. ",
                "16 queries including pages, 8s, 16 MiB heap. No I/O, imports or writes. Return compact JSON up to 8192 bytes. ",
                "Example: const a=rows('a.csv'), b=rows('b.csv'); return new Set([...a,...b].map(r=>r.data.id)).size;"
            ),
            input_schema: json!({"type":"object","properties":{
                "sources":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":runtime::data_script::MAX_CALLS},
                "code":{"type":"string","maxLength":runtime::data_script::MAX_CODE}
            },"required":["sources","code"],"additionalProperties":false}),
            required_permission: PermissionMode::ReadOnly,
        });
    }
    specs
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum View {
    #[default]
    Rows,
    Columns,
    Issues,
    Trace,
    Recipe,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    source: String,
    pointer: Option<String>,
    #[serde(default)]
    steps: Vec<Step>,
    #[serde(default)]
    view: View,
    row: Option<usize>,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    source: String,
    path: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    data: Map<String, Value>,
    source_rows: Vec<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    failed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Table {
    source: String,
    revision: String,
    pointer: Option<String>,
    source_count: usize,
    columns: BTreeSet<String>,
    steps: Vec<Step>,
    rows: Vec<Row>,
    issues: Vec<Issue>,
    filtered: usize,
}

fn check_cancel(cancel: &dyn Fn() -> bool) -> Result<(), String> {
    if runtime::data_script::deadline_reached() {
        return Err("DataScript time limit reached".into());
    }
    if cancel() {
        Err("interrupted by user".into())
    } else {
        Ok(())
    }
}

fn resolve(source: &str) -> Result<(PathBuf, String), String> {
    let root = super::canonical_workspace_root()?;
    resolve_in(source, &root)
}

fn resolve_in(source: &str, root: &Path) -> Result<(PathBuf, String), String> {
    let file = super::resolve_existing_workspace_path(source, root)?;
    let relative = file
        .strip_prefix(root)
        .map_err(|_| "source outside workspace")?;
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let artifact = file.parent()
        == Some(
            runtime::somniq_project_tmp_dir(root)
                .join("tool-output")
                .as_path(),
        )
        && ext == "txt";
    let uploaded =
        file.parent() == Some(runtime::somniq_project_dir(root).join("uploads").as_path());
    let hidden = relative
        .components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'));
    if !artifact
        && (!matches!(ext.as_str(), "csv" | "json")
            || (hidden && !uploaded)
            || file.starts_with(runtime::project_sessions_dir_from_env()))
    {
        return Err("use a project CSV, JSON or a persisted JSON tool-output artifact".into());
    }
    let path = relative
        .to_str()
        .ok_or("source path must be UTF-8")?
        .to_string();
    Ok((file, path))
}

fn read_source(source: &str) -> Result<(Vec<u8>, String, String), String> {
    let (path, relative) = resolve(source)?;
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .map_err(io_to_string)?
        .take(MAX_SOURCE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_to_string)?;
    if bytes.len() > MAX_SOURCE {
        return Err("source exceeds 8 MiB; use a smaller local extract".into());
    }
    let revision = runtime::content_revision(&bytes);
    if relative.to_ascii_lowercase().ends_with(".txt") {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !name.starts_with(&format!("{}-", &revision[7..23])) {
            return Err("tool-output content hash mismatch".into());
        }
    }
    Ok((bytes, relative, revision))
}

/// Local routing reads at most a tiny, explicitly named table. Only shape
/// information leaves this module. Never create a session table or a workspace.
#[derive(Debug)]
pub struct SmallTableProfile {
    pub rows: usize,
    pub columns: usize,
    pub tokens: usize,
    pub plain_dois: bool,
}

#[must_use]
pub fn small_table_profile(workspace: &Path, source: &str) -> Option<SmallTableProfile> {
    const LIMIT: u64 = 2048;
    let path = Path::new(source);
    let relative = if path.is_absolute() {
        path.strip_prefix(workspace).ok()?
    } else {
        path
    };
    if relative.components().any(|part| {
        !matches!(
            part,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    }) || relative.to_str()?.contains(':')
        || !matches!(
            relative
                .extension()?
                .to_str()?
                .to_ascii_lowercase()
                .as_str(),
            "csv" | "json"
        )
    {
        return None;
    }
    let root = runtime::canonicalize(workspace).ok()?;
    let (file, name) = resolve_in(relative.to_str()?, &root).ok()?;
    if fs::metadata(&file).ok()?.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(file)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    // read_files places the source inside a JSON string. Quotes, backslashes
    // and line breaks cost tokens again even on an otherwise small table.
    let text = std::str::from_utf8(&bytes).ok()?;
    let tokens = runtime::estimate_text_tokens(&serde_json::to_string(text).ok()?);
    let table = Table::parse(&bytes, name, String::new(), None, &|| false).ok()?;
    if table.rows.is_empty()
        || table.rows.iter().any(|row| {
            row.failed
                || row.data.len() != table.columns.len()
                || row.data.values().any(|v| {
                    v.is_object()
                        || v.is_array()
                        || v.as_str()
                            .is_some_and(|s| s.len() > 64 || s.contains(['\n', '\r']))
                })
        })
    {
        return None;
    }
    Some(SmallTableProfile {
        rows: table.rows.len(),
        columns: table.columns.len(),
        tokens,
        plain_dois: table.rows.iter().all(|r| {
            r.data
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("doi") && operations::plain_doi(v))
        }),
    })
}

impl Table {
    fn import(
        source: &str,
        pointer: Option<String>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let (bytes, source, revision) = read_source(source)?;
        Self::parse(&bytes, source, revision, pointer, cancel)
    }

    fn parse(
        bytes: &[u8],
        source: String,
        revision: String,
        pointer: Option<String>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| "source must be UTF-8")?
            .trim_start_matches('\u{feff}');
        let mut rows = Vec::new();
        let mut columns = BTreeSet::new();
        let mut cells = 0;
        if source.to_ascii_lowercase().ends_with(".csv") {
            if pointer.is_some() {
                return Err("pointer only applies to JSON".into());
            }
            let mut reader = csv::Reader::from_reader(text.as_bytes());
            let headers = reader.headers().map_err(|e| e.to_string())?.clone();
            if headers.is_empty()
                || headers.len() > 256
                || headers
                    .iter()
                    .any(|h| h.trim().is_empty() || h.len() > 256 || !columns.insert(h.to_string()))
            {
                return Err(
                    "CSV needs 1-256 distinct nonempty headers (max 256 bytes each)".into(),
                );
            }
            for (i, record) in reader.records().enumerate() {
                if i % 256 == 0 {
                    check_cancel(cancel)?;
                }
                let record = record.map_err(|e| e.to_string())?;
                cells += record.len();
                if i >= MAX_ROWS || cells > MAX_CELLS {
                    return Err("table exceeds row or cell limit".into());
                }
                let data = headers
                    .iter()
                    .zip(record.iter())
                    .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
                    .collect();
                rows.push(Row::new(data, i + 1));
            }
        } else {
            let mut root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
            let records = root
                .pointer_mut(pointer.as_deref().unwrap_or(""))
                .and_then(Value::as_array_mut)
                .ok_or("expected an array of JSON objects; use pointer for a nested array")?;
            if records.len() > MAX_ROWS {
                return Err("table exceeds row limit".into());
            }
            for (i, item) in records.drain(..).enumerate() {
                if i % 256 == 0 {
                    check_cancel(cancel)?;
                }
                let Value::Object(data) = item else {
                    return Err(format!("expected object at record {}", i + 1));
                };
                cells += data.len();
                columns.extend(data.keys().cloned());
                if cells > MAX_CELLS
                    || columns.len() > 256
                    || data.keys().any(|s| s.is_empty() || s.len() > 256)
                {
                    return Err("table exceeds cell or column limits".into());
                }
                rows.push(Row::new(data, i + 1));
            }
        }
        Ok(Self {
            source,
            revision,
            pointer,
            source_count: rows.len(),
            columns,
            steps: vec![],
            rows,
            issues: vec![],
            filtered: 0,
        })
    }

    fn load(store: &SessionTables, source: &str) -> Result<Self, String> {
        let bytes = store
            .load(source)
            .map_err(|e| format!("cannot load this session table: {e}"))?;
        let table: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let (_, relative, revision) = read_source(&table.source)?;
        if table.source != relative || table.revision != revision {
            return Err("source changed; rebuild the table from the current file".into());
        }
        Ok(table)
    }

    fn page(&self, query: &Query, max_tokens: Option<usize>) -> Result<Value, String> {
        let trace = match query.view {
            View::Trace => Some(
                &self
                    .rows
                    .get(query.row.ok_or("trace requires row")?)
                    .ok_or("row out of range")?
                    .source_rows,
            ),
            _ if query.row.is_some() => return Err("row is only valid with view=trace".into()),
            _ => None,
        };
        let (view, count) = match query.view {
            View::Rows => ("rows", self.rows.len()),
            View::Columns => ("columns", self.columns.len()),
            View::Issues => ("issues", self.issues.len()),
            View::Trace => ("trace", trace.map_or(0, Vec::len)),
            View::Recipe => ("recipe", self.steps.len()),
        };
        let mut result = json!({
            "source": self.source, "revision": self.revision, "pointer": self.pointer,
            "sourceCount": self.source_count, "rowCount": self.rows.len(), "filtered": self.filtered,
            "issueCounts": self.issue_counts(), "stepCount": self.steps.len(),
            "view": view, "total": count, "offset": query.offset
        });
        if let Some(row) = query.row {
            result["row"] = json!(row);
        }
        let limit = query.limit.unwrap_or(5);
        if query.offset > count {
            return Err("offset exceeds total".into());
        }
        let budget = max_tokens.unwrap_or(2000).min(2000);
        let mut items = Vec::new();
        // Reserve space for the fixed-length table ID, nextOffset and items.
        let mut used = runtime::estimate_text_tokens(&result.to_string()) + 36;
        if used > budget {
            return Err("table metadata exceeds preview budget".into());
        }
        for i in query.offset..count.min(query.offset.saturating_add(limit)) {
            let item = match query.view {
                View::Rows => {
                    let row = &self.rows[i];
                    json!({"row":i,"data":row.data,"sourceCount":row.source_rows.len(),
                        "sourceRows":&row.source_rows[..row.source_rows.len().min(5)]})
                }
                View::Columns => json!(self.columns.iter().nth(i)),
                View::Issues => json!(&self.issues[i]),
                View::Recipe => json!(&self.steps[i]),
                View::Trace => json!(trace.unwrap()[i]),
            };
            used += runtime::estimate_text_tokens(&item.to_string()) + 1;
            if used > budget {
                if items.is_empty() {
                    // A wide first row must not prevent reuse of the table.
                    let summary = match query.view {
                        View::Rows => {
                            json!({"row":i,"omitted":"wide row; use view=columns then select fewer fields",
                            "sourceCount":self.rows[i].source_rows.len()})
                        }
                        _ => json!({"index":i,"omitted":"item exceeds preview budget"}),
                    };
                    items.push(summary);
                }
                break;
            }
            items.push(item);
        }
        let next = query.offset + items.len();
        result["nextOffset"] = json!((next < count).then_some(next));
        result["items"] = Value::Array(items);
        if runtime::estimate_text_tokens(&result.to_string()) + 24 > budget {
            return Err("increase the preview budget to read this table".into());
        }
        Ok(result)
    }
}

impl Row {
    fn new(data: Map<String, Value>, record: usize) -> Self {
        Self {
            failed: operations::failed(&data),
            data,
            source_rows: vec![record],
        }
    }
}

pub(super) fn run(
    name: &str,
    input: &Value,
    context: &ToolRunContext,
    cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    check_cancel(cancel)?;
    let session = context
        .session_id
        .as_deref()
        .ok_or("table tools require a bound chat session")?;
    let store = SessionTables::open(session).map_err(io_to_string)?;
    if name == "DataPublish" {
        let publish: Publish = from_value(input)?;
        let table = Table::load(&store, &publish.source)?;
        let path = Path::new(&publish.path);
        let safe = path.components().all(|c| {
            matches!(c, std::path::Component::Normal(part) if !part.to_string_lossy().starts_with('.'))
        });
        if !safe
            || publish.path.contains(':')
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            return Err("use a new project-relative JSON evidence path".into());
        }
        let root = super::canonical_workspace_root()?;
        let target = root.join(path);
        // Reject redirects into hidden state and check without creating directories.
        if super::canonicalize_path_allow_missing(&target)? != target
            || target.starts_with(runtime::project_sessions_dir_from_env())
        {
            return Err("use a direct project evidence path outside session storage".into());
        }
        let content = serde_json::to_string_pretty(&table).map_err(|e| e.to_string())?;
        if content.len() > runtime::MAX_FILE_TOOL_PAYLOAD_BYTES {
            return Err("evidence exceeds 8 MiB; filter or narrow the selection first".into());
        }
        check_cancel(cancel)?;
        let output = runtime::write_file_with_context_expected(
            target.to_str().ok_or("invalid evidence path")?,
            &content,
            Some(runtime::ABSENT_FILE_REVISION),
            &context.mutation_context(name),
        )
        .map_err(io_to_string)?;
        return super::compact_write_output(output, false);
    }
    let mut query: Query = from_value(input)?;
    if query.pointer.as_ref().is_some_and(|p| p.len() > 512) {
        return Err("JSON pointer exceeds 512 bytes".into());
    }
    if !(1..=100).contains(&query.limit.unwrap_or(5)) {
        return Err("limit must be 1..100".into());
    }
    let stored = query.source.starts_with("table:");
    let mut table = if stored {
        if query.pointer.is_some() {
            return Err("pointer only applies when importing a JSON file".into());
        }
        Table::load(&store, &query.source)?
    } else {
        Table::import(&query.source, query.pointer.take(), cancel)?
    };
    if table.steps.len() + query.steps.len() > MAX_STEPS {
        return Err("at most 16 steps per table".into());
    }
    let changed = !stored || !query.steps.is_empty();
    for step in std::mem::take(&mut query.steps) {
        check_cancel(cancel)?;
        table.apply(step, cancel)?;
    }
    check_cancel(cancel)?;
    // Validate the requested page before using any of the session's quota.
    let mut result = table.page(&query, context.max_output_tokens)?;
    result["id"] = Value::String(if changed {
        let bytes = serde_json::to_vec(&table).map_err(|e| e.to_string())?;
        check_cancel(cancel)?;
        store.store(&bytes).map_err(io_to_string)?
    } else {
        query.source
    });
    Ok(result.to_string())
}

#[cfg(test)]
#[path = "tests/data_query.rs"]
mod tests;
