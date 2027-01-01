//! One model call, independently checked and audited commits. Never replay a
//! successful destination to recover a different one.
use super::{revision_refs, ToolRunContext, ToolSpec, MAX_BATCH_WRITE_FILES};
use runtime::{MultiEditOperation, PatchTarget, PermissionMode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(super) fn spec() -> ToolSpec {
    ToolSpec {
        name: "WorkspacePatch",
        required_permission: PermissionMode::WorkspaceWrite,
        description: concat!("For authorized edits across existing UTF-8 files (max 2,000,000 bytes before/after for undo), group ALL independent exact replacements by path in one call. ",
          "Use the current revisionRef or revision from WorkspaceBatch search_context, reads or mutations. Each old_string must be unique in the original and disjoint. ",
          "One audited write per file, verified against published bytes. Not atomic across files: valid files can succeed despite others failing. Only repair failed paths. Use multi_edit for dependent replacements."),
        input_schema: json!({"type":"object","required":["files"],"additionalProperties":false,"properties":{
            "files":{"type":"array","minItems":1,"maxItems":MAX_BATCH_WRITE_FILES,"items":{
                "type":"object","required":["path","expected_revision","edits"],"additionalProperties":false,"properties":{
                    "path":{"type":"string"},"expected_revision":{"type":"string"},
                    "edits":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,
                        "required":["old_string","new_string"],"properties":{"old_string":{"type":"string","minLength":1},"new_string":{"type":"string"}}}}
                }}}
        }})
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    files: Vec<File>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    path: String,
    expected_revision: String,
    edits: Vec<Anchor>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    old_string: String,
    new_string: String,
}

fn failed(path: &str, error: String, stage: &str) -> Value {
    let parsed = serde_json::from_str::<Value>(&error).unwrap_or(Value::Null);
    let published = parsed["published"] == true;
    let code = parsed["code"].as_str().unwrap_or(stage);
    let mut result = json!({
        "ok": false, "filePath": if published { parsed["filePath"].as_str().unwrap_or(path) } else { path },
        "code": code, "error": parsed["message"].as_str().unwrap_or(&error),
        "published": published, "verified": false,
        "stage": if published { "audit" } else { stage },
        "recovery": if published { "inspect audit; do not replay" } else { "repair only this file against its current version" }
    });
    // Keep the common mutation diagnostics (including per-edit errors) available
    // without repeating the successful files or trusting a conflict's hash.
    for field in [
        "issues",
        "auditState",
        "auditError",
        "fileState",
        "currentRevision",
    ] {
        if let Some(value) = parsed.get(field) {
            result[field] = value.clone();
        }
    }
    result
}

pub(super) fn run(
    input: &Value,
    context: &ToolRunContext,
    cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    let Batch { files } = serde_json::from_value(input.clone()).map_err(|_| {
        "Expected files:[{path,expected_revision,edits:[{old_string,new_string}]}]".to_owned()
    })?;
    if !(1..=MAX_BATCH_WRITE_FILES).contains(&files.len())
        || input.to_string().len() > runtime::MAX_FILE_TOOL_PAYLOAD_BYTES
    {
        return Err("WorkspacePatch accepts 1..16 files and at most 8 MiB of arguments".into());
    }
    let ledger = runtime::FileContext::new(context.session_id.as_deref());
    let mut plans = Vec::with_capacity(files.len());
    let mut paths = BTreeSet::new();
    let mut targets = Vec::with_capacity(files.len());
    for file in files {
        if cancel() {
            return Err("WorkspacePatch cancelled before publication".into());
        }
        let target = PatchTarget::resolve(&file.path).map_err(|e| e.to_string());
        if let Ok(target) = &target {
            let key = target.path().to_string_lossy().into_owned();
            #[cfg(windows)]
            let key = key.to_lowercase();
            if !paths.insert(key) {
                return Err("Duplicate WorkspacePatch destination. Group the edits in one files item. Nothing published.".into());
            }
        }
        targets.push((file, target));
    }
    for (mut file, target) in targets {
        if cancel() {
            return Err("WorkspacePatch cancelled before publication".into());
        }
        let path = file.path;
        let edits = file
            .edits
            .into_iter()
            .map(|e| MultiEditOperation {
                old_string: e.old_string,
                new_string: e.new_string,
                replace_all: false,
            })
            .collect::<Vec<_>>();
        let plan = target.and_then(|target| {
            revision_refs::expand(context, &path, &mut file.expected_revision)?;
            target
                .prepare(&ledger, &file.expected_revision, &edits)
                .map_err(|e| e.to_string())
        });
        plans.push((path, plan));
    }
    let mut results = Vec::with_capacity(plans.len());
    let mutation = context.mutation_context("WorkspacePatch");
    let mut cancelled = false;
    for (path, plan) in plans {
        cancelled |= cancel();
        let plan = match plan {
            Err(e) => {
                results.push(failed(&path, e, "preflight"));
                continue;
            }
            Ok(_) if cancelled => {
                results.push(failed(&path, "Not attempted".into(), "cancelled"));
                continue;
            }
            Ok(plan) => plan,
        };
        let receipt = match plan.publish(&mutation) {
            Ok(r) => r,
            Err(e) => {
                results.push(failed(&path, e.to_string(), "publish"));
                continue;
            }
        };
        // A successful replace does not imply the file is still current. Verify
        // exact bytes, warming the session snapshot for follow-up windows.
        let verified = ledger
            .verify_revision(&receipt.file_path, &receipt.revision)
            .unwrap_or(false);
        let mut result = json!({
            "filePath": receipt.file_path, "ok": verified, "published": true,
            "verified": verified, "revision": receipt.revision,
            "changeId": receipt.change_id, "replacements": receipt.replacements
        });
        if !verified {
            result["code"] = json!("verification_failed");
            result["recovery"] = json!(
                "Inspect current content and changeId before deciding; do not replay this write"
            );
        }
        results.push(result);
    }
    let succeeded = results.iter().filter(|r| r["ok"] == true).count();
    let published = results.iter().filter(|r| r["published"] == true).count();
    let verified_replacements = results
        .iter()
        .filter(|r| r["ok"] == true)
        .filter_map(|r| r["replacements"].as_u64())
        .sum::<u64>();
    let retry: Vec<_> = results
        .iter()
        .filter(|r| r["published"] == false)
        .map(|r| &r["filePath"])
        .collect();
    let changes: serde_json::Map<_, _> = results
        .iter()
        .filter(|r| r["published"] == true)
        .map(|r| {
            (
                r["filePath"].as_str().unwrap().to_owned(),
                json!({"type":"update","changeId":r["changeId"]}),
            )
        })
        .collect();
    let ids: Vec<_> = results
        .iter()
        .filter_map(|r| r["changeId"].as_str())
        .collect();
    Ok(json!({
        "kind": "WorkspacePatch", "ok": succeeded == results.len(),
        "requested": results.len(), "succeeded": succeeded, "failed": results.len() - succeeded,
        "published": published, "verifiedReplacements": verified_replacements,
        "unpublished": retry, "readMetrics": ledger.metrics(),
        "changeIds": ids, "changes": changes, "results": results
    })
    .to_string())
}
