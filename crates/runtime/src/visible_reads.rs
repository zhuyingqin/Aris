//! Index *only* complete text windows still visible in this provider request.
//! Rebuilding after compaction / artifact projection avoids a dangling reference
//! to content the model no longer has. Never mutate the session or the UI.
use crate::{ContentBlock, ConversationMessage};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

struct Window {
    path: String,
    revision: String,
    start: usize,
    text: String,
    len: usize,
    call: String,
}

#[derive(Default)]
struct VisibleReads(VecDeque<Window>);

impl VisibleReads {
    fn project(&mut self, result: &mut Value, id: &str, force: bool) -> bool {
        if result["type"] != "text" || result.get("pdfExtraction").is_some() {
            return false;
        }
        let file = &mut result["file"];
        if file["truncated"] != false {
            return false;
        }
        let (Some(path), Some(revision)) = (file["filePath"].as_str(), file["revision"].as_str())
        else {
            return false;
        };
        self.window(&path.to_owned(), &revision.to_owned(), file, id, force)
    }

    fn search(&mut self, result: &mut Value, id: &str, force: bool) -> bool {
        if result["truncated"] != false {
            return false;
        }
        let mut changed = false;
        for file in result
            .get_mut("files")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let (Some(path), Some(revision)) =
                (file["filePath"].as_str(), file["revision"].as_str())
            else {
                continue;
            };
            let (path, revision) = (path.to_owned(), revision.to_owned());
            if let Some(windows) = file.get_mut("windows").and_then(Value::as_array_mut) {
                for window in windows {
                    changed |= self.window(&path, &revision, window, id, force);
                }
            }
        }
        changed
    }

    fn window(
        &mut self,
        path: &str,
        revision: &str,
        file: &mut Value,
        id: &str,
        force: bool,
    ) -> bool {
        let (Some(start), Some(content)) = (file["startLine"].as_u64(), file["content"].as_str())
        else {
            return false;
        };
        if !revision.starts_with("sha256:") || content.is_empty() || content.len() > 256_000 {
            return false;
        }
        let Ok(start) = usize::try_from(start) else {
            return false;
        };
        let lines = content.split('\n').collect::<Vec<_>>();
        let Some(end) = start.checked_add(lines.len()) else {
            return false;
        };
        if start == 0
            || lines.len() > 4096
            || (file["numLines"].as_u64() != Some(lines.len() as u64)
                && file["endLine"].as_u64() != Some((end - 1) as u64))
        {
            return false;
        }
        let mut shown = vec![None; lines.len()];
        if !force {
            for prior in self
                .0
                .iter()
                .rev()
                .filter(|w| w.path == path && w.revision == revision)
            {
                let from = prior.start.max(start);
                let to = (prior.start + prior.len).min(end);
                if from >= to {
                    continue;
                }
                let previous = prior.text.split('\n').skip(from - prior.start);
                for (row, line) in (from..to).zip(previous) {
                    if line == lines[row - start] {
                        shown[row - start].get_or_insert(prior.call.as_str());
                    }
                }
            }
        }
        let mut missing = Vec::new();
        let mut reused = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let from = i;
            i += 1;
            while i < lines.len() && shown[i] == shown[from] {
                i += 1;
            }
            if let Some(call) = &shown[from] {
                reused.push(json!({"startLine":start+from,"endLine":start+i-1,"toolUseId":call}));
            } else {
                missing.push((start + from, &lines[from..i]));
            }
        }
        let projected = if reused.is_empty() {
            None
        } else {
            let pieces = missing
                .iter()
                .map(|(start, lines)| json!({"startLine":start,"content":lines.join("\n")}))
                .collect::<Vec<_>>();
            let delta = json!({"alreadyVisible":reused,"missingWindows":pieces});
            (delta.to_string().len() < content.len()).then_some(delta)
        };
        // Only record text actually sent, never a chain of references.
        if projected.is_none() {
            missing = vec![(start, &lines[..])];
        }
        for (row, part) in missing {
            if self.0.len() == 32 {
                self.0.pop_front();
            }
            self.0.push_back(Window {
                path: path.to_owned(),
                revision: revision.to_owned(),
                start: row,
                text: part.join("\n"),
                len: part.len(),
                call: id.to_owned(),
            });
        }
        if let Some(Value::Object(delta)) = projected {
            let object = file.as_object_mut().expect("text file");
            object.remove("content");
            object.extend(delta);
            return true;
        }
        false
    }
}

// A forced disk read is also an explicit request for the actual text. Do not
// suppress the other operations in the batch just because one opts out.
fn refresh_flags(input: &str) -> Vec<bool> {
    let Ok(value) = serde_json::from_str::<Value>(input) else {
        return vec![true];
    };
    match value
        .get("requests")
        .or_else(|| value.get("operations"))
        .and_then(Value::as_array)
    {
        Some(items) => items.iter().map(|item| item["refresh"] == true).collect(),
        None => vec![value["refresh"] == true],
    }
}

pub(super) fn project(messages: &mut [ConversationMessage]) {
    let mut visible = VisibleReads::default();
    let mut refresh = HashMap::new();
    for block in messages.iter_mut().flat_map(|message| &mut message.blocks) {
        if let ContentBlock::ToolUse { id, name, input } = block {
            if matches!(name.as_str(), "read_file" | "read_files" | "WorkspaceBatch")
                && input.contains("refresh")
            {
                refresh.insert(id.clone(), refresh_flags(input));
            }
            continue;
        }
        let ContentBlock::ToolResult {
            tool_use_id,
            tool_name,
            output,
            is_error: false,
        } = block
        else {
            continue;
        };
        if !matches!(
            tool_name.as_str(),
            "read_file" | "read_files" | "WorkspaceBatch"
        ) || !output.contains("\"startLine\"")
        {
            continue;
        }
        let Ok(mut value) = serde_json::from_str::<Value>(output) else {
            continue;
        };
        let flags = refresh.remove(tool_use_id).unwrap_or_default();
        let force = |index: usize| flags.get(index).copied().unwrap_or(false);
        let mut changed = false;
        if tool_name == "read_file" {
            changed = visible.project(&mut value, tool_use_id, force(0));
        } else if let Some(items) = value.get_mut("results").and_then(Value::as_array_mut) {
            for (index, item) in items.iter_mut().enumerate() {
                if item["ok"] != true {
                    continue;
                }
                let search = item["kind"] == "search_context";
                let Some(result) = item.get_mut("result") else {
                    continue;
                };
                changed |= if search {
                    visible.search(result, tool_use_id, force(index))
                } else {
                    visible.project(result, tool_use_id, force(index))
                };
            }
        }
        if changed {
            *output = value.to_string();
        }
    }
}
