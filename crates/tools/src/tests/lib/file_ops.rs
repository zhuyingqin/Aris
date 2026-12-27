use super::*;
use crate::{read_file_cache_get, read_file_cache_put, ReadFileCacheKey, READ_FILE_CACHE};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::SystemTime;

fn execute_file_tool(name: &str, input: &serde_json::Value) -> Result<String, String> {
    let mut input = input.clone();
    if matches!(
        name,
        "write_file" | "append_file" | "edit_file" | "multi_edit"
    ) && input.get("expected_revision").is_none()
    {
        let path = input["path"]
            .as_str()
            .expect("file mutation test input has a path");
        let revision = match runtime::file_revision(path) {
            Ok(revision) => revision,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "absent".to_string(),
            Err(error) => return Err(error.to_string()),
        };
        input["expected_revision"] = json!(revision);
    }
    let execute = execute_tool;
    execute(name, &input)
}

#[test]
fn batch_read_preserves_order_and_partial_success() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("batch-read");
    fs::create_dir_all(&root).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let first = root.join("first.txt");
    let second = root.join("second.txt");
    fs::write(&first, "alpha\nbeta\n").expect("write first");
    fs::write(&second, "gamma\ndelta\n").expect("write second");

    let output = execute_tool(
        "read_files",
        &json!({
            "requests": [
                { "path": first, "offset": 1, "limit": 1 },
                { "path": root.join("missing.txt") },
                { "path": second, "limit": 1 }
            ]
        }),
    )
    .expect("batch itself should succeed");
    let output: serde_json::Value = serde_json::from_str(&output).expect("batch json");

    assert_eq!(output["requested"], 3);
    assert_eq!(output["succeeded"], 2);
    assert_eq!(output["failed"], 1);
    assert!(!runtime::tool_output_reports_failure(
        "read_files",
        &output.to_string()
    ));
    assert_eq!(output["results"][0]["result"]["file"]["content"], "beta");
    assert_eq!(output["results"][1]["ok"], false);
    assert_eq!(output["results"][2]["result"]["file"]["content"], "gamma");
    assert_eq!(tool_execution("read_files"), ToolExecution::Parallel);
    assert!(mvp_tool_specs()
        .iter()
        .any(|spec| spec.name == "read_files"));

    let all_failed = execute_tool(
        "read_files",
        &json!({ "requests": [{ "path": root.join("also-missing.txt") }] }),
    )
    .expect("batch payload should remain inspectable");
    assert!(runtime::tool_output_reports_failure(
        "read_files",
        &all_failed
    ));

    fs::remove_dir_all(root).expect("remove root");
}

#[test]
fn file_tools_cover_read_write_and_edit_behaviors() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("fs-suite");
    fs::create_dir_all(&root).expect("create root");
    // Resolve relative artifact paths against this isolated test workspace,
    // not the SomniQ process workspace that may be injected by the session.
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    let write_create = execute_file_tool(
        "write_file",
        &json!({ "path": "nested/demo.txt", "content": "alpha\nbeta\nalpha\n" }),
    )
    .expect("write create should succeed");
    let write_create_output: serde_json::Value = serde_json::from_str(&write_create).expect("json");
    assert_eq!(write_create_output["type"], "create");
    assert!(write_create_output["filePath"].is_string());
    assert!(write_create_output["revision"]
        .as_str()
        .is_some_and(|revision| revision.starts_with("sha256:")));
    assert!(write_create_output.get("content").is_none());
    assert!(write_create_output.get("originalFile").is_none());
    assert!(write_create_output.get("changes").is_none());
    assert!(root.join("nested/demo.txt").exists());

    let write_update = execute_file_tool(
        "write_file",
        &json!({ "path": "nested/demo.txt", "content": "alpha\nbeta\ngamma\n" }),
    )
    .expect("write update should succeed");
    let write_update_output: serde_json::Value = serde_json::from_str(&write_update).expect("json");
    assert_eq!(write_update_output["type"], "update");
    assert_eq!(write_update_output["diff_summary"]["addedLines"], 1);
    assert_eq!(write_update_output["diff_summary"]["removedLines"], 1);
    assert!(write_update_output.get("originalFile").is_none());
    assert!(write_update_output.get("changes").is_none());

    let read_full = execute_file_tool("read_file", &json!({ "path": "nested/demo.txt" }))
        .expect("read full should succeed");
    let read_full_output: serde_json::Value = serde_json::from_str(&read_full).expect("json");
    assert_eq!(read_full_output["file"]["content"], "alpha\nbeta\ngamma");
    assert_eq!(read_full_output["file"]["startLine"], 1);

    let read_slice = execute_file_tool(
        "read_file",
        &json!({ "path": "nested/demo.txt", "offset": 1, "limit": 1 }),
    )
    .expect("read slice should succeed");
    let read_slice_output: serde_json::Value = serde_json::from_str(&read_slice).expect("json");
    assert_eq!(read_slice_output["file"]["content"], "beta");
    assert_eq!(read_slice_output["file"]["startLine"], 2);

    let read_past_end = execute_file_tool(
        "read_file",
        &json!({ "path": "nested/demo.txt", "offset": 50 }),
    )
    .expect("read past EOF should succeed");
    let read_past_end_output: serde_json::Value =
        serde_json::from_str(&read_past_end).expect("json");
    assert_eq!(read_past_end_output["file"]["content"], "");
    assert_eq!(read_past_end_output["file"]["startLine"], 4);

    let read_error = execute_file_tool("read_file", &json!({ "path": "missing.txt" }))
        .expect_err("missing file should fail");
    assert!(!read_error.is_empty());

    let long_write = execute_file_tool(
            "write_file",
            &json!({ "path": "nested/too-long.txt", "content": "x".repeat(MAX_FILE_TOOL_PAYLOAD_BYTES + 1) }),
        )
        .expect_err("oversized single-call writes should fail explicitly");
    assert!(long_write.contains("byte per-call safety limit"));
    assert!(long_write.contains("begin_large_write"));
    assert!(!root.join("nested/too-long.txt").exists());

    let append_output = execute_file_tool(
        "append_file",
        &json!({ "path": "nested/demo.txt", "content": "delta\n", "create_if_missing": false }),
    )
    .expect("append should succeed");
    let append_output: serde_json::Value = serde_json::from_str(&append_output).expect("json");
    assert_eq!(append_output["type"], "append");
    assert_eq!(append_output["created"], false);
    assert_eq!(append_output["appendedChars"], 6);
    assert!(append_output.get("content").is_none());
    assert_eq!(
        fs::read_to_string(root.join("nested/demo.txt")).expect("read file"),
        "alpha\nbeta\ngamma\ndelta\n"
    );

    let long_append = execute_file_tool(
            "append_file",
            &json!({ "path": "nested/demo.txt", "content": "x".repeat(MAX_FILE_TOOL_PAYLOAD_BYTES + 1) }),
        )
        .expect_err("oversized append writes should fail explicitly");
    assert!(long_append.contains("byte per-call safety limit"));

    execute_file_tool(
        "write_file",
        &json!({ "path": "nested/demo.txt", "content": "alpha\nbeta\ngamma\n" }),
    )
    .expect("reset appended file before edit checks");

    let edit_once = execute_file_tool(
        "edit_file",
        &json!({ "path": "nested/demo.txt", "old_string": "alpha", "new_string": "omega" }),
    )
    .expect("single edit should succeed");
    let edit_once_output: serde_json::Value = serde_json::from_str(&edit_once).expect("json");
    assert_eq!(edit_once_output["ok"], true);
    assert_eq!(edit_once_output["diff_summary"]["replaceAll"], false);
    assert_eq!(edit_once_output["diff_summary"]["replacements"], 1);
    assert_eq!(edit_once_output["diff_summary"]["hunks"], 1);
    assert!(edit_once_output.get("originalFile").is_none());
    assert!(edit_once_output.get("oldString").is_none());
    assert!(edit_once_output.get("newString").is_none());
    assert!(edit_once_output.get("changes").is_none());
    assert!(edit_once_output.get("context").is_none());
    assert!(edit_once_output.get("content").is_none());
    assert_eq!(
        fs::read_to_string(root.join("nested/demo.txt")).expect("read file"),
        "omega\nbeta\ngamma\n"
    );

    execute_file_tool(
        "write_file",
        &json!({ "path": "nested/demo.txt", "content": "alpha\nbeta\nalpha\n" }),
    )
    .expect("reset file");
    let edit_all = execute_file_tool(
        "edit_file",
        &json!({
            "path": "nested/demo.txt",
            "old_string": "alpha",
            "new_string": "omega",
            "replace_all": true
        }),
    )
    .expect("replace all should succeed");
    let edit_all_output: serde_json::Value = serde_json::from_str(&edit_all).expect("json");
    assert_eq!(edit_all_output["diff_summary"]["replaceAll"], true);
    assert_eq!(
        fs::read_to_string(root.join("nested/demo.txt")).expect("read file"),
        "omega\nbeta\nomega\n"
    );

    let edit_with_content = execute_file_tool(
        "edit_file",
        &json!({
            "path": "nested/demo.txt",
            "old_string": "beta",
            "new_string": "BETA",
            "include_content": true
        }),
    )
    .expect("explicit full-content edit should succeed");
    let edit_with_content: serde_json::Value =
        serde_json::from_str(&edit_with_content).expect("json");
    assert_eq!(
        edit_with_content["content"], "omega\nBETA\nomega\n",
        "full updated content is returned only after explicit opt-in"
    );

    let edit_same = execute_file_tool(
        "edit_file",
        &json!({ "path": "nested/demo.txt", "old_string": "omega", "new_string": "omega" }),
    )
    .expect_err("identical old/new should fail");
    assert!(edit_same.contains("must differ"));

    let edit_missing = execute_file_tool(
        "edit_file",
        &json!({ "path": "nested/demo.txt", "old_string": "missing", "new_string": "omega" }),
    )
    .expect_err("missing substring should fail");
    assert!(edit_missing.contains("old_string not found"));

    execute_file_tool(
        "write_file",
        &json!({ "path": "nested/demo.txt", "content": "alpha\nbeta\ngamma\n" }),
    )
    .expect("reset file before multi edit");
    let multi = execute_file_tool(
        "multi_edit",
        &json!({
            "path": "nested/demo.txt",
            "edits": [
                { "old_string": "alpha", "new_string": "one" },
                { "old_string": "beta", "new_string": "two" },
                { "old_string": "one", "new_string": "ONE" }
            ]
        }),
    )
    .expect("multi edit should succeed");
    let multi: serde_json::Value = serde_json::from_str(&multi).expect("json");
    assert_eq!(multi["editsApplied"], 3);
    assert_eq!(multi["replacements"], 3);
    assert!(multi.get("structuredPatch").is_none());
    assert_eq!(
        fs::read_to_string(root.join("nested/demo.txt")).expect("read file"),
        "ONE\ntwo\ngamma\n"
    );

    let before_failed_batch =
        fs::read_to_string(root.join("nested/demo.txt")).expect("read before failure");
    let multi_error = execute_file_tool(
        "multi_edit",
        &json!({
            "path": "nested/demo.txt",
            "edits": [
                { "old_string": "ONE", "new_string": "changed" },
                { "old_string": "missing", "new_string": "never written" }
            ]
        }),
    )
    .expect_err("failed batch should not partially write");
    assert!(multi_error.contains("edit 2"));
    assert_eq!(
        fs::read_to_string(root.join("nested/demo.txt")).expect("read after failure"),
        before_failed_batch
    );

    let lossy_error = execute_file_tool(
        "multi_edit",
        &json!({
            "path": "nested/demo.txt",
            "edits": [
                { "old_string": "ONE���", "new_string": "clean" }
            ]
        }),
    )
    .expect_err("lossy Unicode should produce an actionable tool error");
    assert!(lossy_error.contains("edit 1"));
    assert!(lossy_error.contains("U+FFFD"));
    assert!(lossy_error.contains("No changes were written"));
    assert_eq!(
        fs::read_to_string(root.join("nested/demo.txt")).expect("read after lossy input"),
        before_failed_batch
    );

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn read_file_cache_is_lru_and_keys_distinct_read_windows() {
    let mut cache = READ_FILE_CACHE
        .get_or_init(|| Mutex::new(VecDeque::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.clear();
    drop(cache);

    let path = PathBuf::from("cache-unit.txt");
    let modified = SystemTime::UNIX_EPOCH;
    let first = ReadFileCacheKey {
        path: path.clone(),
        modified,
        len: 12,
        revision: "sha256:first".to_string(),
        offset: None,
        limit: None,
    };
    let window = ReadFileCacheKey {
        path,
        modified,
        len: 12,
        revision: "sha256:first".to_string(),
        offset: Some(2),
        limit: Some(3),
    };

    read_file_cache_put(first.clone(), "full".to_string());
    read_file_cache_put(window.clone(), "window".to_string());
    assert_eq!(read_file_cache_get(&first).as_deref(), Some("full"));
    assert_eq!(read_file_cache_get(&window).as_deref(), Some("window"));

    let changed_file = ReadFileCacheKey {
        modified: modified + std::time::Duration::from_secs(1),
        revision: "sha256:changed".to_string(),
        ..first
    };
    assert!(
        read_file_cache_get(&changed_file).is_none(),
        "a changed mtime must invalidate the cached read"
    );
}

#[test]
fn change_tools_list_and_revert_audited_file_writes() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("change-tools");
    fs::create_dir_all(&root).expect("create root");
    let original_dir = std::env::current_dir().expect("cwd");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let _session = EnvGuard::set("ARIS_SESSION_ID", "tool-ledger-session");
    std::env::set_current_dir(&root).expect("set cwd");

    let output = execute_tool_with_context(
        "write_file",
        &json!({ "path": "tracked.txt", "content": "hello\n", "expected_revision": "absent" }),
        ToolRunContext {
            tool_use_id: Some("toolu-ledger-1".to_string()),
            session_id: None,
            turn_id: None,
            max_output_tokens: None,
            project_execution_context: None,
        },
    )
    .expect("write should succeed");
    let output: serde_json::Value = serde_json::from_str(&output).expect("json");
    let change_id = output["changeId"].as_str().expect("change id").to_string();

    let listed = execute_file_tool(
        "change_list",
        &json!({ "session_id": "tool-ledger-session" }),
    )
    .expect("list changes");
    let listed: serde_json::Value = serde_json::from_str(&listed).expect("json");
    let records = listed["records"].as_array().expect("records");
    assert!(records.iter().any(|record| {
        record["changeId"] == change_id && record["toolUseId"] == "toolu-ledger-1"
    }));

    let reverted = execute_file_tool(
        "change_revert",
        &json!({ "change_id": change_id, "session_id": "tool-ledger-session" }),
    )
    .expect("revert change");
    let reverted: serde_json::Value = serde_json::from_str(&reverted).expect("json");
    assert_eq!(reverted["reverted"], true);
    assert!(!root.join("tracked.txt").exists());

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn parallel_project_contexts_keep_tool_writes_in_their_own_workspaces() {
    let root_a = temp_path("parallel-project-a");
    let root_b = temp_path("parallel-project-b");
    fs::create_dir_all(&root_a).expect("project a");
    fs::create_dir_all(&root_b).expect("project b");
    let barrier = Arc::new(std::sync::Barrier::new(3));

    let run = |root: PathBuf, content: &'static str, barrier: Arc<std::sync::Barrier>| {
        std::thread::spawn(move || {
            let project_context = runtime::ProjectExecutionContext::new(&root)
                .with_env("ARIS_WORKSPACE_ROOT", root.as_os_str())
                .with_env("ARIS_DESKTOP_PROJECT_ID", content);
            barrier.wait();
            execute_tool_with_context(
                "write_file",
                &json!({ "path": "result.txt", "content": content, "expected_revision": "absent" }),
                ToolRunContext {
                    session_id: Some(format!("session-{content}")),
                    project_execution_context: Some(project_context),
                    ..ToolRunContext::default()
                },
            )
            .expect("project-scoped write");
        })
    };

    let worker_a = run(root_a.clone(), "project-a", Arc::clone(&barrier));
    let worker_b = run(root_b.clone(), "project-b", Arc::clone(&barrier));
    barrier.wait();
    worker_a.join().expect("project a worker");
    worker_b.join().expect("project b worker");

    assert_eq!(
        fs::read_to_string(root_a.join("result.txt")).expect("project a result"),
        "project-a"
    );
    assert_eq!(
        fs::read_to_string(root_b.join("result.txt")).expect("project b result"),
        "project-b"
    );
    let _ = fs::remove_dir_all(root_a);
    let _ = fs::remove_dir_all(root_b);
}

#[test]
fn multi_edit_creates_one_revertible_audit_record() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("multi-edit-ledger");
    fs::create_dir_all(&root).expect("create root");
    let original_dir = std::env::current_dir().expect("cwd");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let _session = EnvGuard::set("ARIS_SESSION_ID", "multi-edit-ledger-session");
    std::env::set_current_dir(&root).expect("set cwd");
    fs::write(root.join("tracked.txt"), "alpha\nbeta\n").expect("write initial file");

    let output = execute_tool_with_context(
        "multi_edit",
        &json!({
            "path": "tracked.txt",
            "expected_revision": runtime::file_revision("tracked.txt").expect("revision"),
            "edits": [
                { "old_string": "alpha", "new_string": "one" },
                { "old_string": "beta", "new_string": "two" }
            ]
        }),
        ToolRunContext {
            tool_use_id: Some("toolu-multi-edit-1".to_string()),
            session_id: None,
            turn_id: None,
            max_output_tokens: None,
            project_execution_context: None,
        },
    )
    .expect("multi edit should succeed");
    let output: serde_json::Value = serde_json::from_str(&output).expect("json");
    let change_id = output["changeId"].as_str().expect("change id").to_string();

    let listed = execute_file_tool(
        "change_list",
        &json!({ "session_id": "multi-edit-ledger-session" }),
    )
    .expect("list changes");
    let listed: serde_json::Value = serde_json::from_str(&listed).expect("json");
    let records = listed["records"].as_array().expect("records");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["changeId"], change_id);
    assert_eq!(records[0]["toolUseId"], "toolu-multi-edit-1");
    assert_eq!(records[0]["toolName"], "multi_edit");

    execute_file_tool(
        "change_revert",
        &json!({
            "change_id": change_id,
            "session_id": "multi-edit-ledger-session"
        }),
    )
    .expect("revert batch");
    assert_eq!(
        fs::read_to_string(root.join("tracked.txt")).expect("read reverted file"),
        "alpha\nbeta\n"
    );

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[cfg(windows)]
#[test]
fn multi_edit_retries_a_readable_windows_lock_and_keeps_one_latex_audit() {
    use std::os::windows::fs::OpenOptionsExt;

    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("multi-edit-windows-lock");
    let dir = root.join("答辩 资料");
    fs::create_dir_all(&dir).expect("create Unicode workspace");
    let _workspace = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let path = dir.join("main.tex");
    let original = "\\begin{frame}{研究问题}\r\n旧目标\r\n\\end{frame}\r\n\\begin{frame}{方法}\r\n旧方法\r\n\\end{frame}\r\n";
    fs::write(&path, original).expect("seed CRLF LaTeX source");
    let read = execute_tool("read_file", &json!({ "path": path })).expect("read source");
    let read: serde_json::Value = serde_json::from_str(&read).expect("read JSON");
    let input = json!({
        "path": path,
        "expected_revision": issued_revision(&read),
        "edits": [
            { "old_string": "旧目标", "new_string": "新目标\n补充证据" },
            { "old_string": "旧方法", "new_string": "新方法" }
        ]
    });
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2) // FILE_SHARE_READ | FILE_SHARE_WRITE; no DELETE
        .open(&path)
        .expect("hold readable source without delete sharing");
    let writer = thread::spawn(move || {
        execute_tool_with_context(
            "multi_edit",
            &input,
            ToolRunContext {
                session_id: Some("windows-latex-edit".to_string()),
                tool_use_id: Some("toolu-windows-latex-edit".to_string()),
                ..ToolRunContext::default()
            },
        )
    });
    wait_for_file_tool_temporary(&dir);
    thread::sleep(Duration::from_millis(600));
    drop(held);

    let output = writer
        .join()
        .expect("file tool worker")
        .expect("multi_edit should survive the transient lock");
    let output: serde_json::Value = serde_json::from_str(&output).expect("multi_edit JSON");
    let expected = original
        .replace("旧目标", "新目标\r\n补充证据")
        .replace("旧方法", "新方法");
    assert_eq!(
        fs::read(&path).expect("read edited source"),
        expected.as_bytes()
    );
    assert_eq!(output["editsApplied"], 2);
    assert_eq!(output["replacements"], 2);
    assert_eq!(
        output["revision"],
        runtime::file_revision(path.to_str().unwrap()).expect("current source revision")
    );
    let listed = execute_tool(
        "change_list",
        &json!({ "session_id": "windows-latex-edit" }),
    )
    .expect("list source audit");
    let listed: serde_json::Value = serde_json::from_str(&listed).expect("audit JSON");
    let records = listed["records"].as_array().expect("audit records");
    assert_eq!(records.len(), 1, "retries must not duplicate the audit");
    assert_eq!(records[0]["changeId"], output["changeId"]);
    assert_eq!(records[0]["toolUseId"], "toolu-windows-latex-edit");
    assert_eq!(
        fs::read_dir(&dir).expect("list source directory").count(),
        1
    );
    fs::remove_dir_all(root).expect("remove temporary workspace");
}

#[cfg(windows)]
#[test]
fn multi_edit_rechecks_revision_when_a_windows_lock_releases_after_an_external_save() {
    use std::os::windows::fs::OpenOptionsExt;

    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("multi-edit-windows-external-save");
    let dir = root.join("答辩 资料");
    fs::create_dir_all(&dir).expect("create Unicode workspace");
    let _workspace = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let path = dir.join("main.tex");
    fs::write(
        &path,
        "\\begin{frame}{研究问题}\r\n旧目标\r\n\\end{frame}\r\n",
    )
    .expect("seed source");
    let revision = runtime::file_revision(path.to_str().unwrap()).expect("source revision");
    let input = json!({
        "path": path,
        "expected_revision": revision,
        "edits": [{ "old_string": "旧目标", "new_string": "本次修改" }]
    });
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2) // readable and writable, but replacement is blocked
        .open(&path)
        .expect("hold target without delete sharing");
    let writer = thread::spawn(move || {
        execute_tool_with_context(
            "multi_edit",
            &input,
            ToolRunContext {
                session_id: Some("windows-external-save".to_string()),
                tool_use_id: Some("toolu-must-not-publish".to_string()),
                ..ToolRunContext::default()
            },
        )
    });
    wait_for_file_tool_temporary(&dir);
    // The sibling temporary file proves source validation has completed.
    // Allow failed replacement attempts before emulating an editor's save.
    thread::sleep(Duration::from_millis(100));
    let later = "\\begin{frame}{外部编辑器保存}\r\n保留这个更新\r\n\\end{frame}\r\n";
    fs::write(&path, later).expect("external save while replacement waits");
    drop(held);

    let error = writer
        .join()
        .expect("file tool worker")
        .expect_err("a changed source must reject the pending replacement");
    let report: serde_json::Value =
        serde_json::from_str(&error).expect("tool preserves structured revision conflict");
    assert_eq!(report["code"], "revision_conflict");
    assert_eq!(report["expectedRevision"], revision);
    assert_eq!(
        report["currentRevision"],
        runtime::file_revision(path.to_str().unwrap()).expect("external source revision")
    );
    assert_eq!(
        fs::read(&path).expect("read external save"),
        later.as_bytes()
    );
    let listed = execute_tool(
        "change_list",
        &json!({ "session_id": "windows-external-save" }),
    )
    .expect("inspect rejected mutation's audit");
    let listed: serde_json::Value = serde_json::from_str(&listed).expect("audit JSON");
    assert!(listed["records"]
        .as_array()
        .expect("audit records")
        .is_empty());
    assert_eq!(
        fs::read_dir(&dir).expect("list source directory").count(),
        1
    );
    fs::remove_dir_all(root).expect("remove temporary workspace");
}

#[cfg(windows)]
fn wait_for_file_tool_temporary(dir: &std::path::Path) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        if fs::read_dir(dir)
            .expect("list source directory")
            .any(|entry| {
                entry
                    .expect("source directory entry")
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".tmp")
            })
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "file tool should stage a sibling temporary file before replacement"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn multi_edit_preserves_the_published_state_in_a_tool_level_audit_error() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("multi-edit-tool-audit-failure");
    fs::create_dir_all(&root).expect("create workspace");
    let _workspace = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let path = root.join("main.tex");
    fs::write(&path, "old source\r\n").expect("seed source");
    fs::create_dir_all(root.join(".somniq/changes/tool-audit-failure/ledger.jsonl"))
        .expect("block audit append destination");
    let error = execute_tool_with_context(
        "multi_edit",
        &json!({
            "path": path,
            "expected_revision": runtime::file_revision(path.to_str().unwrap()).expect("revision"),
            "edits": [{ "old_string": "old source", "new_string": "new source" }]
        }),
        ToolRunContext {
            session_id: Some("tool-audit-failure".to_string()),
            ..ToolRunContext::default()
        },
    )
    .expect_err("audit append must fail");
    let report: serde_json::Value =
        serde_json::from_str(&error).expect("tool preserves structured audit failure");
    assert_eq!(report["code"], "multi_edit_audit_failed");
    assert_eq!(report["stage"], "audit");
    assert_eq!(report["published"], true);
    assert_eq!(report["auditState"], "unconfirmed");
    assert_eq!(report["fileState"], "attempted_update");
    assert_eq!(
        report["currentRevision"],
        runtime::file_revision(path.to_str().unwrap()).expect("published source revision")
    );
    assert_eq!(
        fs::read(&path).expect("read published source"),
        b"new source\r\n"
    );
    fs::remove_dir_all(root).expect("remove temporary workspace");
}

/// Read the `revision` a tool result issued for `path`.
fn issued_revision(output: &serde_json::Value) -> &str {
    output["file"]["revision"]
        .as_str()
        .or_else(|| output["revision"].as_str())
        .expect("tool result carries a revision")
}

fn conflict_payload(error: &str) -> serde_json::Value {
    let start = error.find('{').expect("conflict error embeds json");
    serde_json::from_str(&error[start..]).expect("conflict json")
}

/// The revision `read_file` hands out must be exactly the one a mutation
/// validates against, for every file shape that reaches these tools.
///
/// The two sides hash independently — `read_file` over the bytes it just read,
/// the mutation over the bytes it reads back under the path lock — and a file
/// over 512 KiB is hashed by a third path, the streaming reader. Any spelling
/// difference between them (a stripped BOM, a normalized line ending, a decoded
/// string standing in for raw bytes) would make some class of file permanently
/// unwritable: read, edit, conflict, re-read, conflict again.
#[test]
fn a_read_revision_is_accepted_by_the_next_mutation_for_every_file_shape() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("revision-roundtrip");
    fs::create_dir_all(&root).expect("create root");
    let _workspace = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    // The last case crosses the 512 KiB streaming-read threshold; the others
    // stay on the ordinary path but differ in encoding and line endings.
    let cases: Vec<(&str, String)> = vec![
        ("lf.tex", "\\section{Reply}\nalpha\nbeta\n".to_string()),
        (
            "crlf.tex",
            "\\section{Reply}\r\nalpha\r\nbeta\r\n".to_string(),
        ),
        (
            "bom-cjk.tex",
            "\u{feff}\\section{审稿意见}\n评审人一：alpha\n评审人二：beta\n".to_string(),
        ),
        (
            "streamed.tex",
            format!("alpha\n{}beta\n", "填充行 padding line\n".repeat(40_000)),
        ),
    ];

    for (name, content) in &cases {
        fs::write(root.join(name), content).expect("write case file");
        assert_eq!(
            fs::read(root.join(name)).expect("read back").len(),
            content.len(),
            "{name}: the harness must not rewrite the bytes under test"
        );

        let read = execute_file_tool("read_file", &json!({ "path": name })).expect("read");
        let read: serde_json::Value = serde_json::from_str(&read).expect("json");
        let revision = issued_revision(&read).to_string();
        assert_eq!(
            revision,
            runtime::file_revision(name).expect("revision on disk"),
            "{name}: read_file issued a revision that is not the file's own"
        );

        // No re-read in between: this is the exact sequence that was failing.
        let edited = execute_tool(
            "edit_file",
            &json!({
                "path": name,
                "expected_revision": revision,
                "old_string": "alpha",
                "new_string": "ALPHA"
            }),
        )
        .unwrap_or_else(|error| panic!("{name}: edit rejected a fresh read revision: {error}"));
        let edited: serde_json::Value = serde_json::from_str(&edited).expect("json");
        assert_eq!(
            issued_revision(&edited),
            runtime::file_revision(name).expect("revision after edit"),
            "{name}: the edit result's revision does not describe the bytes it wrote"
        );
        // A chained edit must work off that result alone.
        execute_tool(
            "edit_file",
            &json!({
                "path": name,
                "expected_revision": issued_revision(&edited),
                "old_string": "beta",
                "new_string": "BETA"
            }),
        )
        .unwrap_or_else(|error| {
            panic!("{name}: chained edit rejected the issued revision: {error}")
        });
    }

    // Line endings survive the round trip; a rewritten file would also have
    // silently changed its revision.
    assert!(fs::read_to_string(root.join("crlf.tex"))
        .expect("read crlf")
        .contains("ALPHA\r\n"));
    assert!(fs::read_to_string(root.join("bom-cjk.tex"))
        .expect("read bom")
        .starts_with('\u{feff}'));

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

/// Both observed ways a model arrives at a bad token must fail the same
/// legible way: rejected, file untouched, and told the revision the file
/// actually has.
///
/// The stale case is what two same-path edits in one response produce — the
/// first to land invalidates the token the second is already carrying. The
/// invented case is what a model reaches for when a shell command has
/// invalidated everything it holds.
#[test]
fn a_stale_or_invented_revision_is_rejected_without_touching_the_file() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("revision-conflict-shape");
    fs::create_dir_all(&root).expect("create root");
    let _workspace = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");
    fs::write(root.join("paper.tex"), "alpha\nbeta\ngamma\n").expect("write initial file");

    let read = execute_file_tool("read_file", &json!({ "path": "paper.tex" })).expect("read");
    let read: serde_json::Value = serde_json::from_str(&read).expect("json");
    let stale = issued_revision(&read).to_string();

    execute_tool(
        "edit_file",
        &json!({
            "path": "paper.tex",
            "expected_revision": stale,
            "old_string": "alpha",
            "new_string": "one"
        }),
    )
    .expect("first edit should land");
    let after_first = fs::read_to_string(root.join("paper.tex")).expect("read after first");

    let invented = format!("sha256:{}", "d1cb4ea1".repeat(8));
    for (label, bad) in [("stale", stale.as_str()), ("invented", invented.as_str())] {
        let error = execute_tool(
            "edit_file",
            &json!({
                "path": "paper.tex",
                "expected_revision": bad,
                "old_string": "beta",
                "new_string": "two"
            }),
        )
        .expect_err("a bad revision must be rejected");
        let payload = conflict_payload(&error);
        assert_eq!(payload["code"], "revision_conflict", "{label}");
        assert_eq!(payload["expectedRevision"], bad, "{label}");
        assert_eq!(
            payload["currentRevision"],
            runtime::file_revision("paper.tex").expect("current revision"),
            "{label}: the error must report the file's real revision"
        );
        assert_eq!(
            fs::read_to_string(root.join("paper.tex")).expect("read after reject"),
            after_first,
            "{label}: a rejected mutation must leave the file untouched"
        );
    }

    // Recovery is a fresh read, and it works on the first try.
    let reread = execute_file_tool("read_file", &json!({ "path": "paper.tex" })).expect("re-read");
    let reread: serde_json::Value = serde_json::from_str(&reread).expect("json");
    execute_tool(
        "edit_file",
        &json!({
            "path": "paper.tex",
            "expected_revision": issued_revision(&reread),
            "old_string": "beta",
            "new_string": "two"
        }),
    )
    .expect("re-read revision should be accepted");

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

/// A shell command that rewrites a file must hand back the revision the file
/// now has. Without it the model holds only tokens the command invalidated, and
/// its next edit either pays for a full re-read or ships an invented sha256 that
/// can never pass the check.
#[test]
fn shell_file_writes_report_the_revision_the_next_edit_needs() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("bash-change-revision");
    fs::create_dir_all(&root).expect("create root");
    let original_dir = std::env::current_dir().expect("cwd");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let _session = EnvGuard::set("ARIS_SESSION_ID", "bash-change-revision-session");
    std::env::set_current_dir(&root).expect("set cwd");
    fs::write(root.join("tracked.txt"), "alpha\nbeta\n").expect("write initial file");

    let output = execute_tool_with_context(
        "bash",
        &json!({ "command": "printf 'alpha\\ngamma\\n' > tracked.txt" }),
        ToolRunContext {
            tool_use_id: Some("toolu-bash-revision-1".to_string()),
            session_id: Some("bash-change-revision-session".to_string()),
            turn_id: None,
            max_output_tokens: None,
            project_execution_context: None,
        },
    )
    .expect("bash write should succeed");
    let output: serde_json::Value = serde_json::from_str(&output).expect("json");
    let changes = output["changes"].as_object().expect("changes");
    let (_, change) = changes
        .iter()
        .find(|(path, _)| path.ends_with("tracked.txt"))
        .expect("tracked.txt change");
    assert!(change["revisionRef"].is_string());
    let reported = change["revision"].as_str().expect("reported revision");
    assert_eq!(
        reported,
        runtime::file_revision("tracked.txt").expect("revision on disk"),
        "the reported revision must be the file's post-command revision"
    );

    // The token is only worth reporting if a mutation accepts it without a
    // re-read in between.
    execute_tool(
        "edit_file",
        &json!({
            "path": "tracked.txt",
            "expected_revision": reported,
            "old_string": "gamma",
            "new_string": "delta"
        }),
    )
    .expect("edit using the bash-reported revision should be accepted");
    assert_eq!(
        fs::read_to_string(root.join("tracked.txt"))
            .expect("read edited file")
            .replace("\r\n", "\n"),
        "alpha\ndelta\n"
    );

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn repl_file_writes_are_audited_and_revertible() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("repl-change-audit");
    fs::create_dir_all(&root).expect("create root");
    let original_dir = std::env::current_dir().expect("cwd");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let _session = EnvGuard::set("ARIS_SESSION_ID", "tool-repl-session");
    std::env::set_current_dir(&root).expect("set cwd");
    fs::write(root.join("tracked.txt"), "before\n").expect("write initial file");

    let file_literal =
        serde_json::to_string(&root.join("tracked.txt").display().to_string()).expect("path json");
    let output = execute_tool_with_context(
        "REPL",
        &json!({
            "language": "python",
            "code": format!(
                "from pathlib import Path\nPath({file_literal}).write_text('after\\n', encoding='utf-8')\n"
            )
        }),
        ToolRunContext {
            tool_use_id: Some("toolu-repl-1".to_string()),
            session_id: Some("tool-repl-session".to_string()),
            turn_id: None,
            max_output_tokens: None,
            project_execution_context: None,
        },
    );
    let output = match output {
        Ok(output) => output,
        Err(error) if error.contains("python runtime not found") => {
            std::env::set_current_dir(&original_dir).expect("restore cwd");
            let _ = fs::remove_dir_all(root);
            return;
        }
        Err(error) => panic!("REPL write should succeed: {error}"),
    };
    let output: serde_json::Value = serde_json::from_str(&output).expect("json");
    let change_id = output["changeId"].as_str().expect("change id").to_string();
    let changes = output["changes"].as_object().expect("changes");
    assert_eq!(changes.len(), 1);
    assert_eq!(
        fs::read_to_string(root.join("tracked.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "after\n"
    );

    let reverted = execute_file_tool(
        "change_revert",
        &json!({ "change_id": change_id, "session_id": "tool-repl-session" }),
    )
    .expect("revert change");
    let reverted: serde_json::Value = serde_json::from_str(&reverted).expect("json");
    assert_eq!(reverted["reverted"], true);
    assert_eq!(
        fs::read_to_string(root.join("tracked.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "before\n"
    );

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn read_file_tool_repeatedly_returns_long_text_preview_without_error() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("repeat-read-tool-suite");
    fs::create_dir_all(root.join("book")).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    let mut lines = vec!["# Chapter 7".to_string()];
    for index in 1..=1_800 {
        if index % 450 == 0 {
            lines.push(format!("## Section {}", index / 450));
        } else {
            lines.push(format!("line {index} {}", "x".repeat(100)));
        }
    }
    fs::write(root.join("book/chapter7.md"), lines.join("\n")).expect("write long chapter");

    let mut previous: Option<serde_json::Value> = None;
    for attempt in 1..=3 {
        let output = execute_file_tool("read_file", &json!({ "path": "book/chapter7.md" }))
            .unwrap_or_else(|error| panic!("read attempt {attempt} should not fail: {error}"));
        let output: serde_json::Value = serde_json::from_str(&output).expect("json");
        assert_eq!(output["file"]["truncated"], true);
        assert_eq!(output["file"]["totalLines"], 1_801);
        let content = output["file"]["content"].as_str().expect("content");
        assert!(content.contains("[read_file long-file preview:"));
        assert!(content.contains("L1: # Chapter 7"));
        assert!(content.contains("L451: ## Section 1"));
        assert!(!content.contains("L200: line 200"));
        assert!(
            content.chars().count() <= 64_000,
            "attempt {attempt} returned an oversized preview"
        );

        if let Some(previous) = previous.as_ref() {
            assert_eq!(previous, &output, "attempt {attempt} should be stable");
        }
        previous = Some(output);
    }

    let window = execute_file_tool(
        "read_file",
        &json!({ "path": "book/chapter7.md", "offset": 449, "limit": 4 }),
    )
    .expect("explicit line window should succeed after repeated previews");
    let window: serde_json::Value = serde_json::from_str(&window).expect("json");
    assert_eq!(window["file"]["startLine"], 450);
    assert_eq!(window["file"]["truncated"], false);
    assert!(window["file"]["content"]
        .as_str()
        .expect("window content")
        .contains("## Section 1"));

    let missing = execute_file_tool("read_file", &json!({ "path": "book/missing.md" }))
        .expect_err("missing file should still produce a visible tool error");
    assert!(
        missing.contains("missing.md") || missing.contains("No such file"),
        "missing read should include a useful error message: {missing}"
    );

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn glob_and_grep_tools_cover_success_and_errors() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("search-suite");
    fs::create_dir_all(root.join("nested")).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    fs::write(
        root.join("nested/lib.rs"),
        "fn main() {}\nlet alpha = 1;\nlet alpha = 2;\n",
    )
    .expect("write rust file");
    fs::write(root.join("nested/notes.txt"), "alpha\nbeta\n").expect("write txt file");

    let globbed = execute_file_tool("glob_search", &json!({ "pattern": "nested/*.rs" }))
        .expect("glob should succeed");
    let globbed_output: serde_json::Value = serde_json::from_str(&globbed).expect("json");
    assert_eq!(globbed_output["numFiles"], 1);
    assert!(globbed_output["filenames"][0]
        .as_str()
        .expect("filename")
        .ends_with("nested/lib.rs"));

    let glob_error = execute_file_tool("glob_search", &json!({ "pattern": "[" }))
        .expect_err("invalid glob should fail");
    assert!(!glob_error.is_empty());

    let grep_content = execute_file_tool(
        "grep_search",
        &json!({
            "pattern": "alpha",
            "path": "nested",
            "glob": "*.rs",
            "output_mode": "content",
            "-n": true,
            "head_limit": 1,
            "offset": 1
        }),
    )
    .expect("grep content should succeed");
    let grep_content_output: serde_json::Value = serde_json::from_str(&grep_content).expect("json");
    assert_eq!(grep_content_output["numFiles"], 0);
    assert!(grep_content_output["appliedLimit"].is_null());
    assert_eq!(grep_content_output["appliedOffset"], 1);
    assert!(grep_content_output["content"]
        .as_str()
        .expect("content")
        .contains("let alpha = 2;"));

    let grep_count = execute_file_tool(
        "grep_search",
        &json!({ "pattern": "alpha", "path": "nested", "output_mode": "count" }),
    )
    .expect("grep count should succeed");
    let grep_count_output: serde_json::Value = serde_json::from_str(&grep_count).expect("json");
    assert_eq!(grep_count_output["numMatches"], 3);

    let grep_error = execute_file_tool(
        "grep_search",
        &json!({ "pattern": "(alpha", "path": "nested" }),
    )
    .expect_err("invalid regex should fail");
    assert!(!grep_error.is_empty());

    std::env::set_current_dir(&original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn batch_write_preflights_every_revision_before_publishing() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("batch-write-preflight");
    fs::create_dir_all(&root).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");
    fs::write(root.join("existing.txt"), "current\n").expect("seed file");

    let rejected = execute_file_tool(
        "write_files",
        &json!({ "files": [
            { "path": "new.txt", "content": "new\n", "expected_revision": "absent" },
            { "path": "existing.txt", "content": "replacement\n", "expected_revision": "stale" }
        ] }),
    )
    .expect_err("a stale item rejects the whole batch");
    assert!(rejected.contains("No files were changed"));
    assert!(!root.join("new.txt").exists());
    assert_eq!(
        fs::read_to_string(root.join("existing.txt")).unwrap(),
        "current\n"
    );

    let current = runtime::read_file("existing.txt", None, None).expect("read revision");
    let written = execute_file_tool(
        "write_files",
        &json!({ "files": [
            { "path": "new.txt", "content": "new\n", "expected_revision": "absent" },
            { "path": "existing.txt", "content": "replacement\n", "expected_revision": current.file.revision }
        ] }),
    )
    .expect("write batch");
    let written: serde_json::Value = serde_json::from_str(&written).expect("batch json");
    assert_eq!(written["written"], 2);
    assert_eq!(fs::read_to_string(root.join("new.txt")).unwrap(), "new\n");
    assert_eq!(
        fs::read_to_string(root.join("existing.txt")).unwrap(),
        "replacement\n"
    );

    std::env::set_current_dir(original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn small_staged_write_is_rejected_before_allocating_transaction_state() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("small-staged-write");
    fs::create_dir_all(&root).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    let error = execute_file_tool(
        "begin_large_write",
        &json!({ "path": "small.md", "expected_revision": "absent", "estimated_bytes": 1024 }),
    )
    .expect_err("small file should use direct write");
    assert!(error.contains("staged-write threshold"));
    assert!(!root.join("small.md").exists());

    let accepted = execute_file_tool(
        "begin_large_write",
        &json!({ "path": "model-limited.jsx", "expected_revision": "absent", "estimated_bytes": 9000 }),
    )
    .expect("9 KB output may require model-side chunking");
    let accepted: serde_json::Value = serde_json::from_str(&accepted).expect("begin json");
    let write_id = accepted["writeId"].as_str().expect("write id");
    execute_file_tool("abort_large_write", &json!({ "write_id": write_id }))
        .expect("abort fixture transaction");

    std::env::set_current_dir(original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn oversized_write_recommends_atomic_staging_for_every_file_kind() {
    let oversized = "x".repeat(MAX_FILE_TOOL_PAYLOAD_BYTES + 1);
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("oversized-remedy");
    fs::create_dir_all(&root).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    for path in ["src/generated.rs", "papers/chapter.tex"] {
        let error = execute_file_tool("write_file", &json!({ "path": path, "content": oversized }))
            .expect_err("oversized direct writes should fail safely");
        assert!(error.contains("byte per-call safety limit"));
        assert!(error.contains("begin_large_write"));
        assert!(error.contains("append_write_chunk"));
        assert!(error.contains("commit_large_write"));
        assert!(!root.join(path).exists());
    }

    std::env::set_current_dir(original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(&root);
}

/// A mistyped append path must fail, not quietly become a second file.
///
/// The old default was `create_if_missing: true`, so `src/component/Panel.tsx`
/// instead of `src/components/Panel.tsx` returned success with `created: true`
/// — a field nothing forces the caller to read. In the scaffold-then-append
/// flow that produced two half-written files, both reported successful, with
/// the real target untouched. The scaffold guarantees the target exists, so
/// creating on append was never the wanted behavior there.
#[test]
fn appending_to_a_missing_path_fails_instead_of_creating_a_second_file() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("append-missing");
    fs::create_dir_all(&root).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    execute_file_tool(
        "write_file",
        &json!({ "path": "src/components/Panel.tsx", "content": "export function Panel() {}\n" }),
    )
    .expect("scaffold the real target");

    // The typo: `component` instead of `components`.
    let typo = execute_file_tool(
        "append_file",
        &json!({ "path": "src/component/Panel.tsx", "content": "// chunk 2\n" }),
    )
    .expect_err("appending to a mistyped path must fail");
    assert!(typo.contains("does not exist"));
    assert!(typo.contains("Check the path for a typo"));
    // The resolved absolute path is what makes the typo visible.
    assert!(typo.contains("component"));
    assert!(
        !root.join("src/component/Panel.tsx").exists(),
        "the mistyped path must not have been created"
    );

    // The real target still appends normally, without needing the flag.
    execute_file_tool(
        "append_file",
        &json!({ "path": "src/components/Panel.tsx", "content": "// chunk 2\n" }),
    )
    .expect("appending to the existing scaffold should succeed");
    assert_eq!(
        fs::read_to_string(root.join("src/components/Panel.tsx")).expect("read back"),
        "export function Panel() {}\n// chunk 2\n"
    );

    // Creating on append stays available, but only when asked for explicitly.
    let opted_in = execute_file_tool(
        "append_file",
        &json!({ "path": "logs/run.log", "content": "started\n", "create_if_missing": true }),
    )
    .expect("explicit create_if_missing should still work");
    let opted_in: serde_json::Value = serde_json::from_str(&opted_in).expect("json");
    assert_eq!(opted_in["created"], true);

    std::env::set_current_dir(original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn complete_valid_cjk_payload_above_the_old_token_cap_succeeds_compactly() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("complete-cjk-payload");
    fs::create_dir_all(&root).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    // This reproduces the reported ~23 KB Chinese LaTeX call: its JSON is
    // complete and well inside the filesystem byte guard, so a guessed model
    // token cap must not reject it after the call already arrived intact.
    let chinese = "研究方法、证据约束与动态增强。\n".repeat(850);
    assert!(chinese.len() > 23_196);
    assert!(runtime::estimate_text_tokens(&chinese) > 9_000);
    let output = execute_file_tool(
        "write_file",
        &json!({
            "path": ".somniq/papers/third-paper-chapter2-revised.tex",
            "content": chinese,
            "expected_revision": "absent"
        }),
    )
    .expect("complete valid CJK payload should be written");
    let parsed: serde_json::Value = serde_json::from_str(&output).expect("compact json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["bytes"], chinese.len());
    assert!(parsed.get("content").is_none());
    assert!(parsed.get("originalFile").is_none());
    assert!(parsed.get("changes").is_none());
    assert!(
        output.len() < 2_000,
        "tool result must not echo the large file"
    );
    assert_eq!(
        fs::read_to_string(root.join(".somniq/papers/third-paper-chapter2-revised.tex"))
            .expect("read generated paper"),
        chinese
    );

    std::env::set_current_dir(original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn staged_write_tools_publish_once_and_keep_tool_results_compact() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("staged-write-tools");
    fs::create_dir_all(&root).expect("create root");
    let _workspace_root = EnvGuard::set(ARIS_WORKSPACE_ROOT_ENV, &root);
    let original_dir = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");

    let begun = execute_file_tool(
        "begin_large_write",
        &json!({ "path": ".somniq/papers/chapter.tex", "expected_revision": "absent", "estimated_bytes": 100_000 }),
    )
    .expect("begin staged write");
    let begun: serde_json::Value = serde_json::from_str(&begun).expect("begin json");
    let write_id = begun["writeId"].as_str().expect("write id").to_string();
    assert!(!root.join(".somniq/papers/chapter.tex").exists());

    let chunk = "研究方法与实验结果。\n".repeat(1_000);
    let first = execute_file_tool(
        "append_write_chunk",
        &json!({ "write_id": write_id, "sequence": 0, "content": chunk }),
    )
    .expect("append staged chunk");
    let first: serde_json::Value = serde_json::from_str(&first).expect("chunk json");
    assert_eq!(first["nextSequence"], 1);
    assert!(!root.join(".somniq/papers/chapter.tex").exists());

    let committed = execute_file_tool("commit_large_write", &json!({ "write_id": write_id }))
        .expect("commit staged write");
    let committed: serde_json::Value = serde_json::from_str(&committed).expect("commit json");
    assert_eq!(committed["ok"], true);
    assert_eq!(committed["staged"], true);
    assert_eq!(committed["type"], "create");
    assert!(committed.get("content").is_none());
    assert!(committed.get("changes").is_none());
    assert_eq!(
        fs::read_to_string(root.join(".somniq/papers/chapter.tex")).expect("read committed"),
        chunk
    );

    std::env::set_current_dir(original_dir).expect("restore cwd");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn file_mutation_schemas_require_a_revision_token() {
    let specs = mvp_tool_specs();
    for tool_name in ["write_file", "append_file", "edit_file", "multi_edit"] {
        let schema = specs
            .iter()
            .find(|spec| spec.name == tool_name)
            .expect("file tool spec")
            .input_schema
            .clone();
        let required = schema["required"].as_array().expect("required fields");
        assert!(
            required.iter().any(|field| field == "expected_revision"),
            "{tool_name} must require expected_revision"
        );
    }
}

#[test]
fn file_mutations_reject_missing_revisions_even_without_schema_validation() {
    let inputs = [
        ("write_file", json!({ "path": "new.txt", "content": "new" })),
        (
            "append_file",
            json!({ "path": "existing.txt", "content": "append" }),
        ),
        (
            "edit_file",
            json!({ "path": "existing.txt", "old_string": "old", "new_string": "new" }),
        ),
        (
            "multi_edit",
            json!({ "path": "existing.txt", "edits": [{ "old_string": "old", "new_string": "new" }] }),
        ),
    ];

    let execute = execute_tool;
    for (name, input) in inputs {
        let error = execute(name, &input).expect_err("missing revision must be rejected");
        assert!(
            error.contains("missing field `expected_revision`"),
            "{name}: {error}"
        );
    }
}

#[test]
fn multi_edit_parameter_errors_locate_bad_items_without_echoing_content() {
    let mut request = json!({
        "path": "doc.txt", "expected_revision": "absent",
        "edits": [{"old_string":"a", "new_string":"b"}, {"old_string":"b", "private text":"c"}]
    });
    let err = crate::parse_multi_edit(&request).unwrap_err();
    assert!(err.contains("edit 2") && err.contains("new_string"));
    assert!(!err.contains("private text"));
    request["edits"] = json!("[private text]");
    let err = crate::parse_multi_edit(&request).unwrap_err();
    assert!(err.contains("array") && !err.contains("private text"));
}

#[test]
#[ignore = "local workspace audit timing, not a CI performance gate"]
fn benchmark_workspace_audit_unchanged() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = temp_path("audit-no-change-benchmark");
    fs::create_dir_all(&dir).unwrap();
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &dir);
    let text = "abcd".repeat(65536);
    for n in 0..128 {
        fs::write(dir.join(format!("sample-{n}.txt")), &text).unwrap();
    }
    assert_eq!(
        crate::capture_workspace_text_snapshot()
            .unwrap()
            .files
            .len(),
        128
    );
    let mut times = Vec::new();
    for _ in 0..9 {
        let started = std::time::Instant::now();
        let result =
            crate::run_json_with_workspace_audit("bash", &ToolRunContext::default(), || {
                Ok(json!({}))
            })
            .unwrap();
        times.push(started.elapsed().as_micros());
        assert_eq!(result, "{}");
    }
    times.sort_unstable();
    eprintln!(
        "audit-only 128 x 256 KiB, median {} us: {times:?}",
        times[4]
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn revision_refs_are_optional_and_bound_to_observed_session_path_and_bytes() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("revision-refs");
    fs::create_dir_all(root.join("child")).unwrap();
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    for file in ["child/a.txt", "child/b.txt"] {
        fs::write(root.join(file), "original").unwrap();
    }
    let call = |session: &str, tool: &str, args: serde_json::Value| {
        let ctx = ToolRunContext {
            session_id: Some(session.into()),
            ..ToolRunContext::default()
        };
        execute_tool_with_context(tool, &args, ctx)
            .map(|s| serde_json::from_str::<serde_json::Value>(&s).unwrap())
    };
    let read = call("author", "read_file", json!({"path":"child/a.txt"})).unwrap();
    let handle = read["file"]["revisionRef"].as_str().unwrap();
    assert!(handle.starts_with("r:") && handle.len() < 24);
    assert!(read["file"]["revision"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    let request = |path: &str| json!({"path":path,"expected_revision":handle,"old_string":"original","new_string":"updated"});
    assert!(call("reviewer", "edit_file", request("child/a.txt"))
        .unwrap_err()
        .contains("revisionRef"));
    assert!(call("author", "edit_file", request("child/b.txt"))
        .unwrap_err()
        .contains("revisionRef"));
    {
        let _nested = EnvGuard::set("ARIS_WORKSPACE_ROOT", root.join("child"));
        assert!(call("author", "edit_file", request("a.txt"))
            .unwrap_err()
            .contains("revisionRef"));
    }
    let changed = call("author", "edit_file", request("child/a.txt")).unwrap();
    let current = changed["revisionRef"].as_str().unwrap();
    assert_ne!(handle, current);
    assert!(call("author", "edit_file", request("child/a.txt"))
        .unwrap_err()
        .contains("revision_conflict"));
    fs::write(root.join("child/a.txt"), "outside").unwrap();
    let err = call(
        "author",
        "write_file",
        json!({"path":"child/a.txt","expected_revision":current,"content":"overwrite"}),
    )
    .unwrap_err();
    assert!(err.contains("revision_conflict"));
    assert_eq!(
        fs::read_to_string(root.join("child/a.txt")).unwrap(),
        "outside"
    );
    let batch = call(
        "author",
        "read_files",
        json!({"requests":[{"path":"child/a.txt"},{"path":"child/b.txt"}]}),
    )
    .unwrap();
    let results = &batch["results"];
    let written = call("author", "write_files", json!({"files":[
        {"path":"child/a.txt","expected_revision":results[0]["result"]["file"]["revisionRef"],"content":"A"},
        {"path":"child/b.txt","expected_revision":results[1]["result"]["file"]["revision"],"content":"B"}
    ]})).unwrap();
    assert!(written["results"][0]["revisionRef"].is_string());
    assert_eq!(fs::read_to_string(root.join("child/b.txt")).unwrap(), "B");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn audit_scan_retains_only_delta_including_same_size_rewrites() {
    let _guard = env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = temp_path("audit-delta");
    fs::create_dir_all(&root).unwrap();
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    for name in ["stable.txt", "removed.txt", "changed.txt"] {
        fs::write(root.join(name), "before").unwrap();
    }
    let mut before = crate::capture_workspace_text_snapshot().unwrap();
    fs::remove_file(root.join("removed.txt")).unwrap();
    fs::write(root.join("changed.txt"), "change").unwrap();
    fs::write(root.join("new.txt"), "new").unwrap();
    let after = crate::scan_workspace_text(Some(&mut before)).unwrap();
    assert_eq!(before.files.len(), 2);
    assert_eq!(after.files.len(), 2);
    let root = runtime::canonicalize(root).unwrap();
    assert_eq!(before.files[&root.join("changed.txt")], "before");
    assert_eq!(after.files[&root.join("changed.txt")], "change");
    assert!(before.files.contains_key(&root.join("removed.txt")));
    assert!(after.files.contains_key(&root.join("new.txt")));
    fs::remove_dir_all(root).unwrap();
}
