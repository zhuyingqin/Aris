//! Recovery for deterministic editing/command mistakes. Preserve diagnostics,
//! recommend an actionable alternative immediately, and bound unchanged retries.

use std::collections::HashMap;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_UNCHANGED_FAILURES: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FailureKind {
    RegexEscape,
    Quoting,
    MissingPath,
    StaleAnchor,
    PartialPatch,
    ScriptType,
}

impl FailureKind {
    fn name(self) -> &'static str {
        match self {
            Self::RegexEscape => "regex_escape",
            Self::Quoting => "quoting",
            Self::MissingPath => "missing_path",
            Self::StaleAnchor => "stale_edit_anchor",
            Self::PartialPatch => "partial_patch",
            Self::ScriptType => "script_type_error",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::RegexEscape => "For literal edits, read the source and use edit_file or multi_edit; escape regex patterns separately.",
            Self::Quoting => "Avoid nested quoting: use a standalone script with arguments, or edit_file for text changes.",
            Self::MissingPath => "Check the working directory and locate the path with glob/read_file before retrying.",
            Self::StaleAnchor => "Check the reported lines and revision. Retry with an exact unique anchor from the current text.",
            Self::PartialPatch => "Never replay the entire batch. Repair only unpublished paths; inspect published but unverified files without replaying them.",
            Self::ScriptType => "Check the actual value/type before retrying the failing step.",
        }
    }
}

#[derive(Debug, Clone)]
struct RequestFailure {
    kind: FailureKind,
    count: usize,
}

#[derive(Debug, Default)]
pub(crate) struct ToolRecoveryState {
    requests: HashMap<String, RequestFailure>,
    families: HashMap<(String, FailureKind), usize>,
}

impl ToolRecoveryState {
    /// A new human turn authorizes a fresh attempt. State is otherwise retained
    /// through context compaction instead of repeatedly forgiving the same call.
    pub(crate) fn reset(&mut self) {
        self.requests.clear();
        self.families.clear();
    }

    pub(crate) fn before_tool(&self, tool_name: &str, input: &str) -> Option<String> {
        let failure = self.requests.get(&request_key(tool_name, input))?;
        if failure.kind == FailureKind::PartialPatch {
            return Some(json!({
                "status":"blocked", "reason":"patch_already_partially_published",
                "recoveryHint":failure.kind.hint()
            }).to_string());
        }
        if failure.count < MAX_UNCHANGED_FAILURES {
            return None;
        }
        Some(json!({
            "status": "blocked",
            "reason": "repeated_failed_tool_request",
            "failureKind": failure.kind.name(),
            "failedAttempts": failure.count,
            "changeMechanismRequired": true,
            "recoveryHint": failure.kind.hint(),
            "message": "This unchanged request has already failed twice. Continue with a corrected request or a different editing mechanism; read, discovery and repair tools remain available. Changing only the description or timeout is not a correction."
        }).to_string())
    }

    pub(crate) fn observe(
        &mut self,
        tool_name: &str,
        input: &str,
        output: String,
        is_error: bool,
    ) -> String {
        let key = request_key(tool_name, input);
        if !is_error {
            self.requests.remove(&key);
            // An actual source/script correction can make an old command valid.
            // Merely reading a file does not erase its unresolved failures.
            if matches!(
                tool_name,
                "edit_file"
                    | "multi_edit"
                    | "WorkspacePatch"
                    | "edit_docx"
                    | "write_file"
                    | "write_files"
                    | "WriteFileCommit"
            ) {
                self.reset();
            }
            return output;
        }
        let Some(kind) = failure_kind(tool_name, &output) else {
            if matches!(tool_name, "bash" | "PowerShell") {
                return shell_probe_advice(tool_name, input, output);
            }
            return output;
        };
        let failure = self
            .requests
            .entry(key)
            .or_insert(RequestFailure { kind, count: 0 });
        if failure.kind != kind {
            failure.kind = kind;
            failure.count = 0;
        }
        failure.count += 1;
        let request_failures = failure.count;
        let mechanism = if matches!(tool_name, "bash" | "PowerShell") {
            "shell"
        } else {
            tool_name
        };
        let family_failures = self
            .families
            .entry((mechanism.to_string(), kind))
            .or_default();
        *family_failures += 1;
        let mut advice = json!({
            "failureKind": kind.name(),
            "failedAttempts": request_failures,
            "sameMechanismFailures": *family_failures,
            "changeMechanismRequired": *family_failures >= MAX_UNCHANGED_FAILURES
        });
        match serde_json::from_str::<Value>(&output) {
            Ok(Value::Object(mut value)) => {
                value.insert(
                    "recoveryHint".to_string(),
                    Value::String(kind.hint().to_string()),
                );
                value.insert("toolRecovery".to_string(), advice);
                Value::Object(value).to_string()
            }
            _ => {
                advice["recoveryHint"] = Value::from(kind.hint());
                format!("{output}\n\nTool recovery: {advice}")
            }
        }
    }
}

// A pipeline's final status cannot prove its upstream stages succeeded.
// Replace generic retry advice, never the exit code, command or retry policy.
fn shell_probe_advice(tool: &str, input: &str, output: String) -> String {
    let Ok(mut result) = serde_json::from_str::<Value>(&output) else {
        return output;
    };
    if result["returnCodeInterpretation"] != "exit_code:1"
        || result["interrupted"] == true
        || !result["stderr"]
            .as_str()
            .is_some_and(|s| s.trim().is_empty())
        || result["recoveryHint"]
            .as_str()
            .is_some_and(|h| !h.starts_with("The command exited non-zero."))
    {
        return output;
    }
    let Ok(args) = serde_json::from_str::<Value>(input) else {
        return output;
    };
    let Some(command) = args["command"].as_str() else {
        return output;
    };
    let Some(hint) = probe_hint(tool, command, cfg!(windows)) else {
        return output;
    };
    result["recoveryHint"] = Value::from(hint);
    result.to_string()
}

fn probe_hint(tool: &str, command: &str, windows: bool) -> Option<&'static str> {
    let command = command.rsplit([';', '\n']).next()?.trim();
    if command.contains(['&', '`']) || command.contains("||") {
        return None;
    }
    let mut stages = command.split('|').map(str::trim);
    let first = stages.next()?;
    let last = stages.clone().next_back().unwrap_or(first);
    let search =
        last.starts_with("grep ") || last.starts_with("rg ") || last.starts_with("git grep ");
    let preview = tool == "PowerShell"
        && stages.clone().all(|stage| {
            stage.split_whitespace().next().is_some_and(|verb| {
                verb.eq_ignore_ascii_case("Select-Object")
                    || verb.eq_ignore_ascii_case("Select-String")
            })
        });
    if search || (preview && first.starts_with("git grep ")) {
        return Some("Search exit 1 may mean no matches. Check upstream errors before retrying; grep_search returns empty results directly.");
    }
    if windows && preview && first.starts_with("git ") {
        let mut args = first.split_whitespace().skip(1);
        let verb = match args.next()? {
            "-C" => args.nth(1)?,
            verb => verb,
        };
        if matches!(verb, "show" | "log" | "diff" | "ls-remote")
            && stages.any(|stage| {
                let mut words = stage.split_whitespace();
                words
                    .next()
                    .is_some_and(|word| word.eq_ignore_ascii_case("Select-Object"))
                    && words.any(|word| word.eq_ignore_ascii_case("-First"))
                    && !stage.to_ascii_lowercase().contains("-wait")
            })
        {
            return Some("PowerShell may have cut Git output short. Verify the preview; -Wait on Select-Object can drain finite output.");
        }
    }
    None
}

fn request_key(tool_name: &str, input: &str) -> String {
    let mut value =
        serde_json::from_str::<Value>(input).unwrap_or(Value::String(input.to_string()));
    if let Value::Object(object) = &mut value {
        for key in ["description", "timeout", "timeout_ms", "run_in_background"] {
            object.remove(key);
        }
    }
    let mut hash = Sha256::new();
    hash.update(tool_name.as_bytes());
    hash.update([0]);
    hash.update(value.to_string().as_bytes());
    format!("{:x}", hash.finalize())
}

fn failure_kind(tool_name: &str, output: &str) -> Option<FailureKind> {
    // Never infer execution errors from a successful file read or search hit.
    let shell = matches!(tool_name, "bash" | "PowerShell");
    let editing = matches!(tool_name, "edit_file" | "multi_edit" | "WorkspacePatch");
    let reading = matches!(tool_name, "read_file" | "read_files");
    if !shell && !editing && !reading {
        return None;
    }
    let detail = match serde_json::from_str::<Value>(output) {
        Ok(value) if tool_name == "WorkspacePatch" && value["published"].as_u64().is_some_and(|n| n > 0) => {
            return Some(FailureKind::PartialPatch);
        }
        Ok(value @ Value::Object(_)) => diagnostic_text(&value),
        _ => output.to_string(),
    }
    .to_ascii_lowercase();
    if shell
        && (detail.contains("bad escape")
            || detail.contains("invalid group reference")
            || detail.contains("unterminated character set"))
    {
        return Some(FailureKind::RegexEscape);
    }
    if shell
        && (detail.contains("unterminated string")
            || detail.contains("eol while scanning string")
            || detail.contains("unexpected eof while looking for matching")
            || detail.contains("string is missing the terminator"))
    {
        return Some(FailureKind::Quoting);
    }
    if editing && (detail.contains("old_string_not_found") || detail.contains("revision_conflict")) {
        return Some(FailureKind::StaleAnchor);
    }
    if editing
        && detail.contains("old_string")
        && (detail.contains("not found")
            || detail.contains("does not match")
            || detail.contains("no match")
            || detail.contains("matches 0"))
    {
        return Some(FailureKind::StaleAnchor);
    }
    if detail.contains("filenotfounderror")
        || detail.contains("no such file or directory")
        || detail.contains("path_not_found")
        || detail.contains("file_not_found")
        || detail.contains("cannot find path")
        || detail.contains("系统找不到指定的文件")
    {
        return Some(FailureKind::MissingPath);
    }
    if shell && (detail.contains("typeerror:") || detail.contains("attributeerror:")) {
        return Some(FailureKind::ScriptType);
    }
    None
}

fn diagnostic_text(value: &Value) -> String {
    let Some(object) = value.as_object() else {
        return String::new();
    };
    let mut details = ["stderr", "error", "message", "stdout", "code"]
        .iter()
        .filter_map(|key| object.get(*key).and_then(Value::as_str))
        .map(str::to_string)
        .collect::<Vec<_>>();
    if let Some(issues) = object.get("issues").and_then(Value::as_array) {
        details.extend(issues.iter().map(diagnostic_text));
    }
    if let Some(results) = object.get("results").and_then(Value::as_array) {
        details.extend(
            results
                .iter()
                .filter(|result| result.get("ok") == Some(&Value::Bool(false)))
                .map(diagnostic_text),
        );
    }
    details.join("\n")
}

#[cfg(test)]
#[path = "tests/tool_recovery.rs"]
mod tests;
