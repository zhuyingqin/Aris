//! One-call, read-only workspace queries.
//!
//! Models frequently need a small set of independent file windows plus one or
//! two searches. Sending those as separate tool cards repeats the same
//! conversation prefix and makes the next provider request less cacheable.
//! `WorkspaceBatch` keeps the existing file/search implementations and their
//! path policy, but returns their results in one deterministic envelope.

use runtime::{glob_search_with_cancel, GrepSearchInput};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{from_value, io_to_string, parallel_windows, ReadFileInput, ToolRunContext, ToolSpec};
use runtime::PermissionMode;

const MAX_OPERATIONS: usize = 16;
const DEFAULT_READ_LIMIT: usize = 200;
const MAX_READ_LIMIT: usize = 2_000;
const DEFAULT_GREP_HEAD_LIMIT: usize = 200;
const MAX_GREP_HEAD_LIMIT: usize = 1_000;

#[derive(Debug, Deserialize)]
struct BatchInput {
    operations: Vec<Value>,
}

#[derive(Debug, Deserialize)]
struct GlobInput {
    pattern: String,
    path: Option<String>,
}

pub(super) fn spec() -> ToolSpec {
    ToolSpec {
        name: "WorkspaceBatch",
        description: concat!(
            "Run up to 16 independent local read/search operations in one call. ",
            "Use this instead of repeated read_file, grep_search or glob_search calls ",
            "when the paths/patterns are already known. Operations stay ordered and ",
            "each item reports its own success or error; all normal workspace path ",
            "and read-only policies still apply. To find edit sites use one search_context with patterns (literal alternatives), path/glob and context_lines. Returns grouped UTF-8 windows and revisionRef for direct edits; check truncated/skipped, read only missing context."
        ),
        input_schema: json!({
            "type": "object",
            "properties": {
                "operations": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_OPERATIONS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "kind": {"type": "string", "enum": ["read", "grep", "glob", "search_context"]},
                            "path": {"type": "string"},
                            "offset": {"type": "integer", "minimum": 0},
                            "limit": {"type": "integer", "minimum": 1, "maximum": MAX_READ_LIMIT},
                            "pattern": {"type": "string"},
                            "patterns": {"type":"array", "items":{"type":"string"}, "minItems":1,"maxItems":16},
                            "context_lines":{"type":"integer","minimum":0,"maximum":8},
                            "refresh":{"type":"boolean"},
                            "glob": {"type": "string"},
                            "output_mode": {"type": "string"},
                            "-B": {"type": "integer", "minimum": 0},
                            "-A": {"type": "integer", "minimum": 0},
                            "-C": {"type": "integer", "minimum": 0},
                            "context": {"type": "integer", "minimum": 0},
                            "-n": {"type": "boolean"},
                            "-i": {"type": "boolean"},
                            "type": {"type": "string"},
                            "head_limit": {"type": "integer", "minimum": 1, "maximum": MAX_GREP_HEAD_LIMIT},
                            "multiline": {"type": "boolean"}
                        },
                        "required": ["kind"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["operations"],
            "additionalProperties": false
        }),
        required_permission: PermissionMode::ReadOnly,
    }
}

pub(crate) fn run(
    input: &Value,
    context: &ToolRunContext,
    should_cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    let request = from_value::<BatchInput>(input)?;
    if !(1..=MAX_OPERATIONS).contains(&request.operations.len()) {
        return Err(format!(
            "WorkspaceBatch requires 1..{MAX_OPERATIONS} operations"
        ));
    }

    let files = runtime::FileContext::new(context.session_id.as_deref());
    let mut results = Vec::with_capacity(request.operations.len());
    let mut ops = request.operations.iter().enumerate().peekable();
    while let Some((index, op)) = ops.next() {
        if should_cancel() {
            return Err("WorkspaceBatch interrupted".into());
        }
        if op["kind"] == "read" {
            let mut windows = vec![(index, op)];
            while ops.peek().is_some_and(|(_, next)| next["kind"] == "read") {
                windows.push(ops.next().unwrap());
            }
            results.extend(parallel_windows(windows, |(idx, op)| {
                let read = from_value::<ReadFileInput>(op).and_then(|input| {
                    if input.path.trim().is_empty() {
                        return Err("read.path is required".into());
                    }
                    let limit = input
                        .limit
                        .unwrap_or(DEFAULT_READ_LIMIT)
                        .clamp(1, MAX_READ_LIMIT);
                    let result = files
                        .read(&input.path, input.offset, Some(limit), input.refresh)
                        .map_err(io_to_string)?;
                    serde_json::to_value(result).map_err(|e| e.to_string())
                });
                item(idx, "read", read)
            }));
        } else {
            let kind = op["kind"].as_str().unwrap_or("unknown");
            let result = if kind == "search_context" {
                from_value::<runtime::ContextSearch>(op)
                    .and_then(|query| files.search(&query, should_cancel).map_err(io_to_string))
            } else {
                run_operation(op, &files, should_cancel)
            };
            results.push(item(index, kind, result));
        }
    }
    if should_cancel() {
        return Err("WorkspaceBatch interrupted".into());
    }
    let succeeded = results.iter().filter(|v| v["ok"] == true).count();
    serde_json::to_string(&json!({
        "kind": "WorkspaceBatch",
        "readMetrics":files.metrics(),
        "requested": results.len(),
        "succeeded": succeeded,
        "failed": results.len().saturating_sub(succeeded),
        "results": results,
    }))
    .map_err(|error| error.to_string())
}

fn item(index: usize, kind: &str, result: Result<Value, String>) -> Value {
    match result {
        Ok(result) => json!({"index":index,"kind":kind,"ok":true,"result":result}),
        Err(error) => json!({"index":index,"kind":kind,"ok":false,"error":error}),
    }
}

fn run_operation(
    operation: &Value,
    files: &runtime::FileContext,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let kind = operation
        .get("kind")
        .and_then(Value::as_str)
        .ok_or("operation.kind is required")?;
    match kind {
        "glob" => {
            let input = from_value::<GlobInput>(operation)?;
            if input.pattern.trim().is_empty() {
                return Err("glob.pattern is required".to_string());
            }
            serde_json::to_value(
                glob_search_with_cancel(&input.pattern, input.path.as_deref(), should_cancel)
                    .map_err(io_to_string)?,
            )
            .map_err(|error| error.to_string())
        }
        "grep" => {
            let mut input = from_value::<GrepSearchInput>(operation)?;
            if input.pattern.trim().is_empty() {
                return Err("grep.pattern is required".to_string());
            }
            input.head_limit = Some(
                input
                    .head_limit
                    .unwrap_or(DEFAULT_GREP_HEAD_LIMIT)
                    .min(MAX_GREP_HEAD_LIMIT),
            );
            serde_json::to_value(files.grep(&input, should_cancel).map_err(io_to_string)?)
                .map_err(|error| error.to_string())
        }
        other => Err(format!(
            "unsupported WorkspaceBatch operation `{other}`; use read, grep, glob or search_context"
        )),
    }
}
