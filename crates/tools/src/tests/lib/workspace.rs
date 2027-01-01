//! Redacted shape of the 6-document, 8-anchor incident. No user files or model
//! calls. Metrics below count real tool executions, not provider latency.
use super::*;
use serde_json::Value;

struct Project {
    root: PathBuf,
    context: ToolRunContext,
}
impl Project {
    fn new() -> Self {
        let root = temp_path("workspace-p0");
        fs::create_dir_all(&root).unwrap();
        let binding = runtime::ProjectExecutionContext::new(&root)
            .with_env(ARIS_WORKSPACE_ROOT_ENV, &root)
            .with_env("ARIS_SESSION_ID", "author");
        Self {
            root,
            context: ToolRunContext {
                session_id: Some("author".into()),
                turn_id: Some("test-turn".into()),
                tool_use_id: Some("patch-1".into()),
                project_execution_context: Some(binding),
                ..Default::default()
            },
        }
    }
    fn write(&self, path: &str, text: &str) {
        fs::write(self.root.join(path), text).unwrap();
    }
    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }
    fn call(&self, tool: &str, input: Value) -> Value {
        let output = execute_tool_with_context(tool, &input, self.context.clone()).unwrap();
        serde_json::from_str(&output).unwrap()
    }
    fn read(&self, path: &str) -> Value {
        self.call("read_file", json!({"path":path}))["file"].take()
    }
    fn target(&self, path: &str) -> Value {
        json!({"path":path,"expected_revision":self.read(path)["revisionRef"],"edits":[{"old_string":"old","new_string":"new"}]})
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[path = "../fixtures/workspace_edit.rs"]
mod fixture;
use fixture::{find_sites, seed_documents, targets_from_search, WINDOWS};

#[test]
fn workspace_replay_six_files_eight_windows_and_verified_changes() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    let names = seed_documents(&p.root);
    let windows = WINDOWS;
    let requests = windows
        .iter()
        .map(|&(i, offset, limit)| json!({"path":names[i],"offset":offset,"limit":limit}))
        .collect::<Vec<_>>();
    let before = p.call("read_files", json!({"requests":requests}));
    assert_eq!(before["succeeded"], 8);
    assert_eq!(
        before["readMetrics"],
        json!({"snapshotLoads":6,"snapshotHits":2})
    );
    for (item, (_, offset, limit)) in before["results"].as_array().unwrap().iter().zip(windows) {
        let file = &item["result"]["file"];
        assert_eq!(file["startLine"], offset + 1);
        assert_eq!(file["numLines"], limit);
    }
    let search = p.call("WorkspaceBatch", find_sites());
    let result = &search["results"][0]["result"];
    assert_eq!(result["matchedLines"], 8, "{search}");
    assert_eq!(result["truncated"], false);
    assert_eq!(search["readMetrics"]["snapshotHits"], 6);
    let targets = targets_from_search(result);
    let patch = p.call("WorkspacePatch", json!({"files":targets}));
    assert_eq!(patch["succeeded"], 6, "{patch}");
    assert_eq!(patch["verifiedReplacements"], 8);
    assert_eq!(patch["changeIds"].as_array().unwrap().len(), 6);
    assert_eq!(patch["changes"].as_object().unwrap().len(), 6);
    assert!(patch["results"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["verified"] == true && r["revisionRef"].is_string()));
    assert_eq!(
        names
            .iter()
            .map(|name| p.text(name).matches("编号：TEST-42").count())
            .sum::<usize>(),
        8
    );
    assert!(p.text("a.md").contains("\r\n编号：TEST-42\r\n"));
    let stale = p.call("WorkspacePatch", json!({"files":targets}));
    assert_eq!(stale["published"], 0);
    let id = &patch["results"][0]["changeId"];
    let path = patch["results"][0]["filePath"].as_str().unwrap();
    p.call(
        "change_revert",
        json!({"session_id":"author","change_id":id}),
    );
    assert!(fs::read_to_string(path).unwrap().contains("编号待填"));
}

#[test]
fn workspace_cache_is_scoped_by_session_and_disk_version() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut p = Project::new();
    p.write("a.md", "old\nsecond");
    let read = |p: &Project, refresh| {
        p.call("WorkspaceBatch",json!({"operations":[{"kind":"read","path":"a.md","offset":0,"limit":1,"refresh":refresh}]}))
    };
    let a = p.read("a.md");
    assert_eq!(read(&p, false)["readMetrics"]["snapshotHits"], 1);
    assert_eq!(read(&p, true)["readMetrics"]["snapshotLoads"], 1);
    p.context.session_id = Some("reviewer".into());
    assert_eq!(read(&p, false)["readMetrics"]["snapshotHits"], 0);
    let path = p.root.join("a.md");
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(15));
    p.write("a.md", "new\nsecond");
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let current = read(&p, false);
    let f = &current["results"][0]["result"]["file"];
    assert_eq!(f["content"], "new");
    assert_ne!(f["revision"], a["revision"]);
    assert!(f["revisionRef"].is_string());
}

#[test]
fn workspace_patch_retries_only_unpublished_paths_and_rejects_aliases() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("a.md", "old");
    p.write("b.md", "old");
    let a = p.target("a.md");
    let b = p.target("b.md");
    let mut alias = p.target("./a.md");
    assert!(execute_tool_with_context(
        "WorkspacePatch",
        &json!({"files":[a,alias]}),
        p.context.clone()
    )
    .is_err());
    alias["expected_revision"] = json!("r:expired");
    assert!(execute_tool_with_context(
        "WorkspacePatch",
        &json!({"files":[alias,a]}),
        p.context.clone()
    )
    .is_err());
    assert_eq!(p.text("a.md"), "old");
    p.write("b.md", "old external");
    let partial = p.call("WorkspacePatch", json!({"files":[a,b]}));
    assert_eq!(partial["published"], 1, "{partial}");
    assert_eq!(partial["results"][1]["code"], "revision_conflict");
    assert_eq!(partial["unpublished"], json!(["b.md"]));
    assert!(runtime::tool_output_reports_failure(
        "WorkspacePatch",
        &partial.to_string()
    ));
    assert_eq!(p.text("b.md"), "old external");
    assert_eq!(p.text("a.md"), "new");
    let retry = p.call("WorkspacePatch", json!({"files":[p.target("b.md")]}));
    assert_eq!(retry["failed"], 0);
    assert_eq!(p.text("b.md"), "new external");
    assert_eq!(
        p.call("change_list", json!({"session_id":"author"}))["records"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn workspace_patch_refuses_ambiguous_overlapping_and_unversioned_writes() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("a.md", "old value old");
    let mut file = p.target("a.md");
    assert_eq!(
        p.call("WorkspacePatch", json!({"files":[file]}))["published"],
        0
    );
    file["edits"] = json!([{"old_string":"old value","new_string":"a"},{"old_string":"value old","new_string":"b"}]);
    assert_eq!(
        p.call("WorkspacePatch", json!({"files":[file]}))["published"],
        0
    );
    file.as_object_mut().unwrap().remove("expected_revision");
    assert!(execute_tool_with_context(
        "WorkspacePatch",
        &json!({"files":[file]}),
        p.context.clone()
    )
    .is_err());
    assert_eq!(p.text("a.md"), "old value old");
    assert_eq!(tool_execution("WorkspacePatch"), ToolExecution::Serial);
    assert_eq!(
        mvp_tool_specs()
            .iter()
            .find(|s| s.name == "WorkspacePatch")
            .unwrap()
            .required_permission,
        PermissionMode::WorkspaceWrite
    );
}

#[test]
fn workspace_patch_cancel_after_first_commit_preserves_receipt() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("a.md", "old");
    p.write("b.md", "old");
    let input = json!({"files":[p.target("a.md"),p.target("b.md")]});
    let output = super::super::execute_tool_with_cancel_and_progress_with_context(
        "WorkspacePatch",
        &input,
        &|| p.text("a.md") == "new",
        |_| {},
        p.context.clone(),
    )
    .unwrap();
    let result: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(result["published"], 1);
    assert_eq!(result["results"][1]["stage"], "cancelled");
    assert_eq!(result["unpublished"], json!(["b.md"]));
    assert_eq!(p.text("b.md"), "old");
    assert!(result["results"][0]["changeId"].is_string());
}

#[test]
fn workspace_patch_audit_failure_is_not_an_unpublished_write() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("a.md", "old");
    fs::create_dir_all(p.root.join(".somniq/changes/author/ledger.jsonl")).unwrap();
    let patch = p.call("WorkspacePatch", json!({"files":[p.target("a.md")]}));
    assert_eq!(patch["published"], 1, "{patch}");
    assert_eq!(patch["succeeded"], 0);
    assert_eq!(patch["results"][0]["stage"], "audit");
    assert_eq!(patch["results"][0]["auditState"], "unconfirmed");
    assert_eq!(patch["unpublished"], json!([]));
    assert_eq!(p.text("a.md"), "new");
}

#[test]
fn workspace_patch_rechecks_at_publication_and_refuses_protected_paths() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("a.md", "old");
    let rev = p.read("a.md")["revision"].as_str().unwrap().to_owned();
    fs::create_dir_all(p.root.join(".somniq/plugins")).unwrap();
    p.write(".somniq/plugins/official.md", "old");
    let outside = temp_path("sibling.md");
    fs::write(&outside, "old").unwrap();
    let mut file = p.target("a.md");
    file["expected_revision"] = json!(rev);
    file["path"] = json!(outside);
    let mut protected = file.clone();
    protected["path"] = json!(".somniq/plugins/official.md");
    let patch = p.call("WorkspacePatch", json!({"files":[file,protected]}));
    assert_eq!(patch["published"], 0, "{patch}");
    assert_eq!(p.text(".somniq/plugins/official.md"), "old");
    assert_eq!(fs::read_to_string(&outside).unwrap(), "old");
    fs::remove_file(outside).unwrap();
    runtime::with_project_execution_context(
        p.context.project_execution_context.as_ref().unwrap(),
        || {
            let ledger = runtime::FileContext::new(Some("author"));
            let plan = runtime::PatchTarget::resolve("a.md")
                .unwrap()
                .prepare(
                    &ledger,
                    &rev,
                    &[runtime::MultiEditOperation {
                        old_string: "old".into(),
                        new_string: "new".into(),
                        replace_all: false,
                    }],
                )
                .unwrap();
            p.write("a.md", "external save");
            let error = plan
                .publish(&runtime::FileMutationContext::default())
                .unwrap_err();
            assert!(error.to_string().contains("revision_conflict"));
        },
    );
    assert_eq!(p.text("a.md"), "external save");
}

#[test]
fn workspace_search_merges_neighbors_and_never_returns_a_clipped_anchor() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("a.md", "before\nfind one\nfind two\nafter\n");
    let search = |limit| {
        p.call("WorkspaceBatch",json!({"operations":[{"kind":"search_context","path":"a.md","patterns":["find"],"head_limit":limit,"context_lines":1}]}))["results"][0]["result"].take()
    };
    let result = search(2);
    assert_eq!(result["files"][0]["windows"].as_array().unwrap().len(), 1);
    assert_eq!(result["files"][0]["matchedLines"], json!([2, 3]));
    assert_eq!(search(1)["truncated"], true);
    p.write("a.md", &format!("find {}", "a".repeat(32000)));
    let result = search(2);
    assert_eq!(result["truncated"], true);
    assert_eq!(result["files"][0]["windows"], json!([]));
    p.write("a.md", "aaa");
    let mut file = p.target("a.md");
    file["edits"][0]["old_string"] = json!("aa");
    let refused = p.call("WorkspacePatch", json!({"files":[file]}));
    assert!(refused["results"][0]["error"]
        .as_str()
        .unwrap()
        .contains("ambiguous_match"));
    assert_eq!(p.text("a.md"), "aaa");
}

#[test]
fn workspace_grep_search_and_read_share_one_snapshot_but_not_binary_results() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("a.md", "first\nfind it\nlast\n");
    let output = p.call(
        "WorkspaceBatch",
        json!({"operations":[
            {"kind":"grep", "path":"a.md", "pattern":"find .+", "output_mode":"content"},
            {"kind":"read", "path":"a.md", "offset":1, "limit":1},
            {"kind":"search_context", "path":"a.md", "patterns":["find"]}
        ]}),
    );
    assert_eq!(output["succeeded"], 3, "{output}");
    assert_eq!(
        output["readMetrics"],
        json!({"snapshotLoads":1,"snapshotHits":2})
    );
    assert_eq!(output["results"][0]["result"]["numLines"], 1);
    assert_eq!(output["results"][1]["result"]["file"]["content"], "find it");
    p.write("binary.txt", &format!("find {}\0", "x".repeat(9000)));
    let output = p.call(
        "WorkspaceBatch",
        json!({"operations":[
            {"kind":"grep", "path":"binary.txt", "pattern":"find"},
            {"kind":"read", "path":"binary.txt"}
        ]}),
    );
    assert_eq!(output["results"][0]["result"]["numFiles"], 1);
    assert_eq!(output["results"][1]["ok"], false);
}

#[test]
fn workspace_patch_preserves_one_bom_and_the_original_multiline_eol() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Project::new();
    p.write("form.md", "\u{feff}表头\r\n编号：待填\r\n末行\r\n");
    let file = p.read("form.md");
    let patch = p.call("WorkspacePatch", json!({"files":[{
        "path":"form.md", "expected_revision": file["revisionRef"],
        "edits":[{"old_string":"\u{feff}表头\n编号：待填", "new_string":"\u{feff}表头\n编号：TEST-42"}]
    }]}));
    assert_eq!(patch["succeeded"], 1, "{patch}");
    assert_eq!(
        p.text("form.md"),
        "\u{feff}表头\r\n编号：TEST-42\r\n末行\r\n"
    );
}
