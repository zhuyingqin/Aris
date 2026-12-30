//! Model-facing projection of file-change echoes in tool results.
//!
//! Every mutating tool reports what it did to the workspace under a top-level
//! `changes` object: `{ path: { type, unified_diff | content, changeId,
//! revision } }`. The session keeps that output exactly as produced — the chat
//! UI draws its diff cards from those bodies, and the audit log holds its own
//! copy for `change_get` / `change_revert`.
//!
//! The model needs much less of it. For the edit/write tools it authored the
//! bytes itself in the call input, and for anything else it can fetch the exact
//! hunks by `changeId` when it actually wants them. Yet each tool result is
//! resent on every later request of the session, so a 16k-character diff
//! echoed once is paid for twenty times over. This projection shortens only the
//! request copy, the same way `limit_request_images` treats images.
//!
//! Change-echo trimming is a pure function of (tool name, stored output): the same
//! result renders to the same bytes on every request, so the provider's prefix
//! cache keeps matching.
//!
//! Older results are also folded. Once a tool result has been superseded by
//! enough newer ones the model has already acted on it, yet it is still resent
//! in full on every request until compaction. Results older than the most
//! recent [`KEEP_RECENT_TOOL_RESULTS`] are replaced by a short preview plus the
//! path of their persisted full output. A warm prefix can defer small batches
//! to avoid repeatedly rewriting history for very little space saved.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::session::{ContentBlock, ConversationMessage};
use crate::tool_output_artifact::{change_line_delta, fold_consumed_tool_output};

/// Diffs from the edit/write tools up to this size are kept whole: a small
/// hunk is cheap and lets the model confirm the edit landed where it meant.
const AUTHORED_DIFF_KEEP_CHARS: usize = 1_200;
/// Head of one change body kept for tools whose file effects the model did not
/// spell out itself (shell, REPL, plugin tools…).
const OBSERVED_BODY_KEEP_CHARS: usize = 4_000;
/// Budget shared by every change body of one such result, so a command that
/// touched many files cannot reintroduce the bulk one file at a time.
const OBSERVED_TOTAL_KEEP_CHARS: usize = 8_000;

/// The newest tool results always reach the model whole.
const KEEP_RECENT_TOOL_RESULTS: usize = 10;
/// The fold boundary advances this many results at a time.
const FOLD_BATCH_SIZE: usize = 8;
/// At most two extra batches, and less than 48 KiB of eligible output, may
/// remain unabridged beyond the ordinary fold boundary.
const MAX_DEFERRED_RESULTS: usize = 2 * FOLD_BATCH_SIZE;
const MAX_DEFERRED_BYTES: usize = 48 * 1024;
/// Results at or below this size are cheaper to resend than to fold.
const FOLD_MIN_CHARS: usize = 2_500;
/// Preview budget of a folded result.
const FOLD_PREVIEW_CHARS: usize = 1_500;
/// Set to `0`, `false` or `off` to send every older result whole again.
const FOLD_ENV: &str = "ARIS_FOLD_CONSUMED_TOOL_RESULTS";

pub(crate) const MODEL_VIEW_NOTE: &str = "Change bodies were shortened in this model view only; the files on disk and the audit log are complete. Call change_get with a changeId for the exact hunks, or read_file for the current contents.";

/// Tools whose call input already carries the bytes they write.
fn is_authored_change_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "edit_file"
            | "multi_edit"
            | "WorkspacePatch"
            | "write_file"
            | "write_files"
            | "append_file"
            | "append_write_chunk"
            | "WriteFileCommit"
            | "edit_docx"
    )
}

/// Results that must stay whole however old they are: skill instructions the
/// task still follows, tool schemas loaded on demand, the user's own answers.
fn never_fold(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "Skill" | "ToolSearch" | "AskUserQuestion" | "TodoWrite"
    )
}

/// How many of the oldest `total` tool results are eligible: everything but the
/// newest [`KEEP_RECENT_TOOL_RESULTS`], rounded down to whole batches.
fn fold_boundary(total: usize) -> usize {
    total.saturating_sub(KEEP_RECENT_TOOL_RESULTS) / FOLD_BATCH_SIZE * FOLD_BATCH_SIZE
}

fn fold_candidate(tool_name: &str, output: &str) -> bool {
    !never_fold(tool_name) && output.chars().count() > FOLD_MIN_CHARS
}

/// Replay each complete batch using only the history up to its end. Using
/// the latest request's hit rate here could *unfold* an earlier batch on a
/// warm request following a miss, breaking the prefix a second time.
fn cache_aware_fold_boundary(messages: &[ConversationMessage], eligible: usize) -> usize {
    if eligible == 0 {
        return 0;
    }
    let mut boundary = 0;
    let mut seen = 0;
    let mut pending_bytes = 0usize;
    let mut batch_reads = 0;
    for message in messages {
        if let Some(usage) = message.usage {
            batch_reads = batch_reads.max(usage.cache_read_input_tokens as usize);
        }
        for block in &message.blocks {
            let ContentBlock::ToolResult {
                tool_name, output, ..
            } = block
            else {
                continue;
            };
            seen += 1;
            if fold_candidate(tool_name, output) {
                pending_bytes = pending_bytes.saturating_add(output.len());
            }
            if seen % FOLD_BATCH_SIZE != 0 {
                continue;
            }
            // Allow one byte per observed cached token, not a tokenizer
            // estimate. Cold or unmetered batches keep the original cadence.
            if pending_bytes >= batch_reads.min(MAX_DEFERRED_BYTES)
                || seen - boundary > MAX_DEFERRED_RESULTS
            {
                boundary = seen;
                pending_bytes = 0;
            }
            if seen == eligible {
                return boundary;
            }
            batch_reads = 0;
        }
    }
    boundary
}

/// Folding persists full outputs under the project, so it only runs inside a
/// project execution context (every desktop turn has one) and can be switched
/// off for comparison runs.
fn folding_enabled() -> bool {
    if crate::active_project_execution_context().is_none() {
        return false;
    }
    !crate::execution_env_var_os(FOLD_ENV).is_some_and(|value| {
        matches!(
            value.to_string_lossy().trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off"
        )
    })
}

/// Shorten the tool results of a request copy: fold older ones, and trim
/// file-change echoes in the rest. Returns how many bytes were left out, for
/// diagnostics and tests.
pub(crate) fn project_tool_results_for_model(messages: &mut [ConversationMessage]) -> usize {
    let total = messages
        .iter()
        .flat_map(|message| &message.blocks)
        .filter(|block| matches!(block, ContentBlock::ToolResult { .. }))
        .count();
    let boundary = if folding_enabled() {
        cache_aware_fold_boundary(messages, fold_boundary(total))
    } else {
        0
    };

    let mut omitted = 0_usize;
    let mut ordinal = 0_usize;
    for message in messages.iter_mut() {
        for block in &mut message.blocks {
            let ContentBlock::ToolResult {
                tool_use_id,
                tool_name,
                output,
                ..
            } = block
            else {
                continue;
            };
            let foldable = ordinal < boundary && fold_candidate(tool_name, output);
            ordinal += 1;
            let projected = foldable
                .then(|| {
                    fold_consumed_tool_output(tool_use_id, tool_name, output, FOLD_PREVIEW_CHARS)
                })
                .flatten()
                .or_else(|| project_change_echo(tool_name, output));
            if let Some(projected) = projected {
                omitted = omitted.saturating_add(output.len().saturating_sub(projected.len()));
                *output = projected;
            }
        }
    }
    omitted
}

/// Freeze the request-only model view of the tool results that already exist at
/// the start of a turn. `None` means the result was intentionally left whole;
/// it is still recorded so later requests do not newly fold it in this turn.
///
/// New tool results are appended after this snapshot. They can receive the
/// deterministic change-echo projection, but the old prefix never changes.
pub(crate) fn freeze_tool_result_views(
    messages: &mut [ConversationMessage],
) -> BTreeMap<String, Option<String>> {
    let originals = messages
        .iter()
        .flat_map(|message| &message.blocks)
        .filter_map(|block| match block {
            ContentBlock::ToolResult {
                tool_use_id, output, ..
            } => Some((tool_use_id.clone(), output.clone())),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    project_tool_results_for_model(messages);
    messages
        .iter()
        .flat_map(|message| &message.blocks)
        .filter_map(|block| match block {
            ContentBlock::ToolResult {
                tool_use_id, output, ..
            } => {
                let original = originals.get(tool_use_id)?;
                Some((
                    tool_use_id.clone(),
                    (output != original).then(|| output.clone()),
                ))
            }
            _ => None,
        })
        .collect()
}

/// Reapply the frozen view and project only results that were appended after
/// the snapshot. Folding is deliberately excluded here: folding an old result
/// after a later tool call would rewrite the provider prefix mid-turn.
pub(crate) fn apply_frozen_tool_result_views(
    messages: &mut [ConversationMessage],
    frozen: &mut BTreeMap<String, Option<String>>,
) {
    for message in messages.iter_mut() {
        for block in &mut message.blocks {
            let ContentBlock::ToolResult {
                tool_use_id,
                tool_name,
                output,
                ..
            } = block
            else {
                continue;
            };
            if let Some(view) = frozen.get(tool_use_id) {
                if let Some(view) = view {
                    *output = view.clone();
                }
                continue;
            }
            let projected = project_change_echo(tool_name, output);
            frozen.insert(tool_use_id.clone(), projected.clone());
            if let Some(projected) = projected {
                *output = projected;
            }
        }
    }
}

/// The model view of one tool result, or `None` when it has nothing to shorten
/// (no audited `changes`, or every body already fits its budget).
pub(crate) fn project_change_echo(tool_name: &str, output: &str) -> Option<String> {
    // Cheap pre-filter: most results never mention `changes` at all.
    if !output.contains("\"changes\"") {
        return None;
    }
    // The runtime may append a plain-text notice after the JSON body; parse the
    // leading value only and carry any trailing text through verbatim.
    let body = output.trim_start();
    let leading = &output[..output.len() - body.len()];
    let mut values = serde_json::Deserializer::from_str(body).into_iter::<Value>();
    let mut value = values.next()?.ok()?;
    let trailing = &body[values.byte_offset()..];

    let object = value.as_object_mut()?;
    // Edit tools put the audit handles beside `changes` rather than inside
    // each entry; either placement marks the entries as audit records.
    let top_level_handles = ["changeId", "changeIds", "revision"]
        .iter()
        .any(|key| object.contains_key(*key));
    let changes = object.get_mut("changes")?.as_object_mut()?;

    let authored = is_authored_change_tool(tool_name);
    let mut observed_budget = OBSERVED_TOTAL_KEEP_CHARS;
    let mut shortened = false;
    for change in changes.values_mut() {
        if let Some(change) = change.as_object_mut() {
            shortened |= project_change(change, top_level_handles, authored, &mut observed_budget);
        }
    }
    if !shortened {
        return None;
    }
    object.insert(
        "modelView".to_string(),
        Value::String(MODEL_VIEW_NOTE.to_string()),
    );

    let rendered = if body.starts_with("{\n") {
        serde_json::to_string_pretty(&value)
    } else {
        serde_json::to_string(&value)
    }
    .ok()?;
    let rendered = format!("{leading}{rendered}{trailing}");
    (rendered.len() < output.len()).then_some(rendered)
}

/// Shorten one audited change in place. Only entries that look like audit
/// records — a known change `type` plus a `changeId`/`revision` handle, on the
/// entry or beside `changes` — are touched, so an unrelated tool that happens
/// to return a `changes` key keeps its output as is.
fn project_change(
    change: &mut Map<String, Value>,
    top_level_handles: bool,
    authored: bool,
    budget: &mut usize,
) -> bool {
    let known_type = matches!(
        change.get("type").and_then(Value::as_str),
        Some("add" | "update" | "delete")
    );
    let has_handle =
        top_level_handles || change.contains_key("changeId") || change.contains_key("revision");
    if !known_type || !has_handle {
        return false;
    }
    // `lines` is what this projection adds: the entry is already a model view.
    if change.contains_key("lines") {
        return false;
    }
    let body_key = if change.get("unified_diff").is_some_and(Value::is_string) {
        "unified_diff"
    } else if change.get("content").is_some_and(Value::is_string) {
        "content"
    } else {
        return false;
    };
    let body = change
        .get(body_key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let body_chars = body.chars().count();
    let is_delete = change.get("type").and_then(Value::as_str) == Some("delete");

    let keep = if is_delete {
        // A deleted file's old content is history, not something to act on.
        0
    } else if authored {
        if body_key == "unified_diff" && body_chars <= AUTHORED_DIFF_KEEP_CHARS {
            body_chars
        } else {
            0
        }
    } else {
        OBSERVED_BODY_KEEP_CHARS.min(*budget)
    };

    if body_chars <= keep {
        *budget = budget.saturating_sub(body_chars);
        return false;
    }

    let lines = change_line_delta(&Value::Object(change.clone()));
    change.insert("lines".to_string(), Value::String(lines));
    if keep == 0 {
        change.remove(body_key);
    } else {
        *budget = budget.saturating_sub(keep);
        let head = head_at_line_boundary(&body, keep);
        let omitted = body_chars.saturating_sub(head.chars().count());
        change.insert(
            body_key.to_string(),
            Value::String(format!(
                "{head}\n[{omitted} more characters omitted from this model view]"
            )),
        );
    }
    true
}

/// At most `max_chars` leading characters, cut back to the last full line when
/// one fits so a diff never ends mid-hunk-line.
fn head_at_line_boundary(text: &str, max_chars: usize) -> String {
    let head = text.chars().take(max_chars).collect::<String>();
    match head.rfind('\n') {
        Some(index) if index > 0 => head[..index].to_string(),
        _ => head,
    }
}

#[cfg(test)]
#[path = "tests/tool_result_projection.rs"]
mod tests;
