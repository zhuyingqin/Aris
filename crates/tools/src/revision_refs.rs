//! Process-local handles for versions observed by one project session. The
//! original revision remains in results and is still validated under the file
//! lock. Eviction/restart cannot silently select a newer version of a file.
use super::{ToolRunContext, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const CAPACITY: usize = 2048;
const INVALID: &str =
    "Unknown or expired revisionRef for this path/session. Reread the file before retrying.";

#[derive(PartialEq, Eq)]
struct Binding {
    session: String,
    root: PathBuf,
    path: PathBuf,
}

impl Binding {
    fn new(context: &ToolRunContext, path: &str) -> Option<Self> {
        let session = context
            .session_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())?;
        let root = runtime::canonicalize(runtime::workspace_root_from_env()).ok()?;
        let path = runtime::canonicalize(root.join(Path::new(path))).ok()?;
        path.starts_with(&root).then(|| Self {
            session: session.into(),
            root,
            path,
        })
    }
}

struct Entry {
    binding: Binding,
    revision: String,
    handle: String,
}

fn entries() -> std::sync::MutexGuard<'static, VecDeque<Entry>> {
    static CACHE: OnceLock<Mutex<VecDeque<Entry>>> = OnceLock::new();
    CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn attach(context: &ToolRunContext, path: &str, object: &mut Value) {
    let Some(revision) = object
        .get("revision")
        .and_then(Value::as_str)
        .filter(|r| r.starts_with("sha256:"))
    else {
        return;
    };
    let Some(binding) = Binding::new(context, path) else {
        return;
    };
    let mut cache = entries();
    let entry = match cache
        .iter()
        .rposition(|e| e.binding == binding && e.revision == revision)
    {
        Some(index) => cache.remove(index).unwrap(),
        None => {
            let handle = format!("r:{:016x}", rand::random::<u64>());
            if cache.iter().any(|e| e.handle == handle) {
                return;
            }
            if cache.len() == CAPACITY {
                cache.pop_front();
            }
            Entry {
                binding,
                revision: revision.into(),
                handle,
            }
        }
    };
    object["revisionRef"] = Value::String(entry.handle.clone());
    cache.push_back(entry);
}

pub(super) fn expand(
    context: &ToolRunContext,
    path: &str,
    revision: &mut String,
) -> Result<(), String> {
    let handle = revision.trim();
    if !handle.starts_with("r:") {
        return Ok(());
    }
    let binding = Binding::new(context, path).ok_or(INVALID)?;
    let cache = entries();
    let entry = cache
        .iter()
        .find(|e| e.handle == handle && e.binding == binding)
        .ok_or(INVALID)?;
    revision.clone_from(&entry.revision);
    Ok(())
}

pub(super) fn annotate(context: &ToolRunContext, name: &str, output: String) -> String {
    if context.session_id.is_none()
        || !output.contains("\"revision\"")
        || !matches!(
            name,
            "read_file"
                | "WorkspaceBatch"
                | "WorkspacePatch"
                | "read_files"
                | "edit_file"
                | "multi_edit"
                | "append_file"
                | "write_file"
                | "write_files"
                | "commit_large_write"
        )
    {
        return output;
    }
    let Ok(mut result) = serde_json::from_str::<Value>(&output) else {
        return output;
    };
    let annotate_file = |value: &mut Value| {
        let path = value
            .get("filePath")
            .or_else(|| value.pointer("/diff_summary/filePath"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(path) = path {
            attach(context, &path, value);
        }
    };
    match name {
        "read_file" if result["type"] == "text" => annotate_file(&mut result["file"]),
        "read_files" | "WorkspaceBatch" | "WorkspacePatch" | "write_files" => {
            if let Some(items) = result["results"].as_array_mut() {
                for item in items.iter_mut().filter(|item| item["ok"] == true) {
                    if matches!(name, "write_files" | "WorkspacePatch") {
                        annotate_file(item);
                    } else if name == "WorkspaceBatch" && item["kind"] == "search_context" {
                        if let Some(files) = item["result"]["files"].as_array_mut() {
                            for file in files {
                                annotate_file(file);
                            }
                        }
                    } else if item["result"]["type"] == "text" {
                        annotate_file(&mut item["result"]["file"]);
                    }
                }
            }
        }
        "read_file" => return output,
        _ => annotate_file(&mut result),
    }
    if matches!(name, "WorkspacePatch" | "WorkspaceBatch") {
        result.to_string()
    } else {
        serde_json::to_string_pretty(&result).unwrap_or(output)
    }
}
