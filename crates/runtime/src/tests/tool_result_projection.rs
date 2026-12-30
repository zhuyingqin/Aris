use serde_json::{json, Value};

use super::{
    apply_frozen_tool_result_views, cache_aware_fold_boundary, fold_boundary,
    freeze_tool_result_views, project_change_echo, project_tool_results_for_model, FOLD_BATCH_SIZE,
    FOLD_ENV, KEEP_RECENT_TOOL_RESULTS, MAX_DEFERRED_BYTES, MODEL_VIEW_NOTE,
};
use crate::session::{ContentBlock, ConversationMessage, MessageRole};

fn diff_of(lines: usize) -> String {
    let mut diff = String::from("--- a/src/app.ts\n+++ b/src/app.ts\n@@ -1,3 +1,3 @@\n");
    for index in 0..lines {
        diff.push_str(&format!("-old line {index} with some padding text\n"));
        diff.push_str(&format!("+new line {index} with some padding text\n"));
    }
    diff
}

fn content_of(lines: usize) -> String {
    (0..lines)
        .map(|index| format!("line {index}: {}\n", "x".repeat(40)))
        .collect()
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("projection stays valid JSON")
}

#[test]
fn authored_edit_drops_large_diff_but_keeps_handles_and_context() {
    let output = serde_json::to_string_pretty(&json!({
        "filePath": "src/app.ts",
        "editsApplied": 4,
        "context": [{ "startLine": 1, "endLine": 3, "content": "kept as is" }],
        "changeId": "chg_1",
        "revision": "rev-after",
        "changes": {
            "src/app.ts": {
                "type": "update",
                "unified_diff": diff_of(200),
                "changeId": "chg_1",
                "revision": "rev-after"
            }
        }
    }))
    .unwrap();

    let projected = project_change_echo("multi_edit", &output).expect("large diff is shortened");
    assert!(projected.len() < output.len() / 5);
    let value = parse(&projected);
    let change = &value["changes"]["src/app.ts"];
    assert!(change.get("unified_diff").is_none());
    assert_eq!(change["lines"], "+200/-200");
    assert_eq!(change["changeId"], "chg_1");
    assert_eq!(change["revision"], "rev-after");
    assert_eq!(value["revision"], "rev-after");
    assert_eq!(value["context"][0]["content"], "kept as is");
    assert_eq!(value["modelView"], MODEL_VIEW_NOTE);
}

#[test]
fn authored_small_diff_is_left_untouched() {
    let output = json!({
        "changes": {
            "a.txt": { "type": "update", "unified_diff": diff_of(3), "changeId": "c", "revision": "r" }
        }
    })
    .to_string();
    assert_eq!(project_change_echo("edit_file", &output), None);
}

#[test]
fn authored_new_file_content_is_dropped() {
    let output = json!({
        "changes": {
            "new.md": { "type": "add", "content": content_of(300), "changeId": "c", "revision": "r" }
        }
    })
    .to_string();
    let value = parse(&project_change_echo("write_file", &output).unwrap());
    let change = &value["changes"]["new.md"];
    assert!(change.get("content").is_none());
    assert_eq!(change["lines"], "+300/-0");
}

#[test]
fn shell_changes_keep_a_bounded_head_within_a_shared_budget() {
    let output = json!({
        "stdout": "",
        "changes": {
            "a.json": { "type": "add", "content": content_of(400), "changeId": "c1", "revision": "r1" },
            "b.json": { "type": "add", "content": content_of(400), "changeId": "c2", "revision": "r2" },
            "c.json": { "type": "add", "content": content_of(400), "changeId": "c3", "revision": "r3" },
            "old.json": { "type": "delete", "content": content_of(400), "changeId": "c4", "revision": "absent" }
        }
    })
    .to_string();
    let value = parse(&project_change_echo("bash", &output).unwrap());
    let changes = &value["changes"];

    let a = changes["a.json"]["content"].as_str().unwrap();
    assert!(a.starts_with("line 0:"));
    assert!(a.ends_with("more characters omitted from this model view]"));
    assert!(a.chars().count() < 4_200);
    assert!(changes["b.json"]["content"].as_str().is_some());
    // The shared budget is spent by the first two files.
    assert!(changes["c.json"].get("content").is_none());
    assert_eq!(changes["c.json"]["lines"], "+400/-0");
    // A deleted file's old body is never echoed.
    assert!(changes["old.json"].get("content").is_none());
    assert_eq!(changes["old.json"]["lines"], "+0/-400");
}

#[test]
fn unrelated_changes_keys_and_non_json_are_ignored() {
    let not_audit = json!({ "changes": { "x": { "content": content_of(500) } } }).to_string();
    assert_eq!(project_change_echo("bash", &not_audit), None);
    assert_eq!(
        project_change_echo("bash", "\"changes\" in plain text"),
        None
    );
    assert_eq!(project_change_echo("bash", "{\"stdout\":\"ok\"}"), None);
}

#[test]
fn projection_is_deterministic_for_prefix_caching() {
    let output = json!({
        "changes": {
            "a.ts": { "type": "update", "unified_diff": diff_of(150), "changeId": "c", "revision": "r" },
            "b.ts": { "type": "add", "content": content_of(200), "changeId": "d", "revision": "s" }
        }
    })
    .to_string();
    let first = project_change_echo("bash", &output).unwrap();
    let second = project_change_echo("bash", &output).unwrap();
    assert_eq!(first, second);
    // Projecting an already projected result changes nothing further.
    assert_eq!(project_change_echo("bash", &first), None);
}

#[test]
fn only_tool_results_in_the_request_copy_are_rewritten() {
    let big = json!({
        "changes": {
            "a.ts": { "type": "update", "unified_diff": diff_of(150), "changeId": "c", "revision": "r" }
        }
    })
    .to_string();
    let mut messages = vec![
        ConversationMessage {
            role: MessageRole::User,
            blocks: vec![ContentBlock::Text { text: big.clone() }],
            usage: None,
        },
        ConversationMessage {
            role: MessageRole::Tool,
            blocks: vec![ContentBlock::ToolResult {
                tool_use_id: "t1".to_string(),
                tool_name: "multi_edit".to_string(),
                output: big.clone(),
                is_error: false,
            }],
            usage: None,
        },
    ];
    let omitted = project_tool_results_for_model(&mut messages);
    assert!(omitted > 0);
    assert!(matches!(&messages[0].blocks[0], ContentBlock::Text { text } if *text == big));
    assert!(matches!(
        &messages[1].blocks[0],
        ContentBlock::ToolResult { output, .. } if !output.contains("unified_diff")
    ));
}

#[test]
fn edit_tool_shape_with_handles_beside_changes_is_projected() {
    // multi_edit / edit_file put changeId and revision at the top level and
    // only `type` + `unified_diff` inside each entry.
    let output = serde_json::to_string_pretty(&json!({
        "filePath": "src/app.ts",
        "changeId": "chg_9",
        "revision": "rev-9",
        "changes": { "src/app.ts": { "type": "update", "unified_diff": diff_of(120) } }
    }))
    .unwrap();
    let value = parse(&project_change_echo("multi_edit", &output).unwrap());
    let change = &value["changes"]["src/app.ts"];
    assert!(change.get("unified_diff").is_none());
    assert_eq!(change["lines"], "+120/-120");
    assert_eq!(value["revision"], "rev-9");
}

#[test]
fn trailing_runtime_notice_is_carried_through_verbatim() {
    let json_body = serde_json::to_string_pretty(&json!({
        "changeId": "c",
        "changes": { "a.ts": { "type": "update", "unified_diff": diff_of(120) } }
    }))
    .unwrap();
    let notice = "\n\nRuntime budget notice: this turn has 14 model request(s) left.";
    let output = format!("{json_body}{notice}");
    let projected = project_change_echo("edit_file", &output).unwrap();
    assert!(projected.ends_with(notice));
    let json_part = projected.strip_suffix(notice).unwrap();
    assert!(parse(json_part)["changes"]["a.ts"]
        .get("unified_diff")
        .is_none());
}

fn tool_message(id: usize, tool_name: &str, output: String) -> ConversationMessage {
    ConversationMessage {
        role: MessageRole::Tool,
        blocks: vec![ContentBlock::ToolResult {
            tool_use_id: format!("call-{id}"),
            tool_name: tool_name.to_string(),
            output,
            is_error: false,
        }],
        usage: None,
    }
}

fn big_stdout(id: usize) -> String {
    json!({ "stdout": format!("result {id}\n{}", "evidence line\n".repeat(400)), "stderr": "" })
        .to_string()
}

fn outputs(messages: &[ConversationMessage]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|message| &message.blocks)
        .filter_map(|block| match block {
            ContentBlock::ToolResult { output, .. } => Some(output.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn fold_boundary_keeps_recent_results_and_moves_in_batches() {
    assert_eq!(fold_boundary(0), 0);
    assert_eq!(fold_boundary(KEEP_RECENT_TOOL_RESULTS), 0);
    assert_eq!(
        fold_boundary(KEEP_RECENT_TOOL_RESULTS + FOLD_BATCH_SIZE - 1),
        0
    );
    assert_eq!(
        fold_boundary(KEEP_RECENT_TOOL_RESULTS + FOLD_BATCH_SIZE),
        FOLD_BATCH_SIZE
    );
    assert_eq!(
        fold_boundary(KEEP_RECENT_TOOL_RESULTS + 2 * FOLD_BATCH_SIZE + 3),
        2 * FOLD_BATCH_SIZE
    );
}

fn metered_batch(start: usize, reads: u32, output: String) -> Vec<ConversationMessage> {
    let mut batch = vec![ConversationMessage::assistant_with_usage(
        vec![],
        Some(crate::TokenUsage {
            cache_read_input_tokens: reads,
            ..Default::default()
        }),
    )];
    batch.push(tool_message(start, "bash", output));
    batch.extend(
        (start + 1..start + FOLD_BATCH_SIZE).map(|id| tool_message(id, "bash", "ok".into())),
    );
    batch
}

#[test]
fn warm_prefix_batches_small_rewrites_without_unfolding_history() {
    let dir = tempfile::tempdir().unwrap();
    let context = crate::ProjectExecutionContext::new(dir.path());
    let project = |history: &[ConversationMessage]| {
        let mut request = history.to_vec();
        crate::with_project_execution_context(&context, || {
            project_tool_results_for_model(&mut request)
        });
        outputs(&request)
    };
    let mut history = metered_batch(0, 0, big_stdout(0));
    history.extend(metered_batch(8, 80_000, big_stdout(8)));
    history.extend(metered_batch(16, 80_000, big_stdout(16)));
    let first = project(&history);
    assert_eq!(parse(&first[0])["status"], "folded");
    history.extend(metered_batch(24, 80_000, big_stdout(24)));
    let second = project(&history);
    history.extend(metered_batch(32, 80_000, big_stdout(32)));
    let third = project(&history);
    assert!(second.starts_with(&first));
    assert!(third.starts_with(&second));
    assert_eq!(third[8], big_stdout(8));
    assert_eq!(third[16], big_stdout(16));
    history.extend(metered_batch(40, 80_000, big_stdout(40)));
    let fourth = project(&history);
    assert_eq!(fourth[0], first[0]);
    for i in [8, 16, 24] {
        assert_eq!(parse(&fourth[i])["status"], "folded");
    }
    assert_eq!(&fourth[32..], &outputs(&history)[32..]);
}

#[test]
fn frozen_projection_does_not_move_a_fold_boundary_mid_turn() {
    let directory = tempfile::tempdir().expect("temporary project");
    let context = crate::ProjectExecutionContext::new(directory.path());
    let mut history = metered_batch(0, 0, big_stdout(0));
    history.extend(metered_batch(8, 80_000, big_stdout(8)));
    history.extend(metered_batch(16, 80_000, big_stdout(16)));

    let mut first = history.clone();
    let mut frozen = crate::with_project_execution_context(&context, || {
        freeze_tool_result_views(&mut first)
    });
    let first_outputs = outputs(&first);
    assert_eq!(parse(&first_outputs[0])["status"], "folded");

    history.extend(metered_batch(24, 80_000, big_stdout(24)));
    let mut second = history;
    crate::with_project_execution_context(&context, || {
        apply_frozen_tool_result_views(&mut second, &mut frozen)
    });
    let second_outputs = outputs(&second);
    assert_eq!(&second_outputs[..first_outputs.len()], &first_outputs);
    assert_eq!(second_outputs[24], big_stdout(24));
}

#[test]
fn deferral_is_bounded_by_observed_reads_and_combined_utf8_bytes() {
    let mut history = metered_batch(0, 4_000, big_stdout(0));
    assert_eq!(cache_aware_fold_boundary(&history, 8), 8);
    let half = "研".repeat(MAX_DEFERRED_BYTES / 6);
    history.extend(metered_batch(8, 100_000, half.clone()));
    assert_eq!(cache_aware_fold_boundary(&history, 16), 8);
    history.extend(metered_batch(16, 100_000, half));
    assert_eq!(cache_aware_fold_boundary(&history, 24), 24);
}

#[test]
fn older_results_fold_to_a_preview_with_their_full_output_on_disk() {
    let directory = tempfile::tempdir().expect("temporary project");
    let context = crate::ProjectExecutionContext::new(directory.path());
    let mut original = vec![tool_message(0, "Skill", big_stdout(0))];
    original.extend((1..20).map(|id| tool_message(id, "bash", big_stdout(id))));

    let mut first = original.clone();
    crate::with_project_execution_context(&context, || project_tool_results_for_model(&mut first));
    let sent = outputs(&first);
    let raw = outputs(&original);

    // Skill instructions stay whole however old they are.
    assert_eq!(sent[0], raw[0]);
    for index in 1..8 {
        let value = parse(&sent[index]);
        assert_eq!(value["status"], "folded");
        assert!(sent[index].len() < raw[index].len() / 3);
        let path = value["persistedOutputPath"].as_str().unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), raw[index]);
    }
    // The newest results are untouched.
    assert_eq!(&sent[8..], &raw[8..]);

    // One more result does not move the boundary: the folded prefix renders
    // to the same bytes, so the provider cache still matches.
    let mut grown = original.clone();
    grown.push(tool_message(20, "bash", big_stdout(20)));
    crate::with_project_execution_context(&context, || project_tool_results_for_model(&mut grown));
    assert_eq!(&outputs(&grown)[..20], &sent[..]);
}

#[test]
fn folding_needs_a_project_context_and_can_be_switched_off() {
    let original: Vec<_> = (0..30)
        .map(|id| tool_message(id, "bash", big_stdout(id)))
        .collect();

    let mut without_context = original.clone();
    project_tool_results_for_model(&mut without_context);
    assert_eq!(outputs(&without_context), outputs(&original));

    let directory = tempfile::tempdir().expect("temporary project");
    let context = crate::ProjectExecutionContext::new(directory.path()).with_env(FOLD_ENV, "0");
    let mut switched_off = original.clone();
    crate::with_project_execution_context(&context, || {
        project_tool_results_for_model(&mut switched_off)
    });
    assert_eq!(outputs(&switched_off), outputs(&original));
}

#[test]
fn an_existing_artifact_reference_only_shrinks_its_preview() {
    let directory = tempfile::tempdir().expect("temporary project");
    let context = crate::ProjectExecutionContext::new(directory.path());
    let referenced = serde_json::to_string_pretty(&json!({
        "status": "referenced",
        "preview": "p".repeat(12_000),
        "persistedOutputPath": "/elsewhere/tool-output/abc.txt",
        "originalChars": 90_000,
        "retrievalHint": "old hint"
    }))
    .unwrap();
    let mut messages = vec![tool_message(0, "read_file", referenced)];
    messages.extend((1..20).map(|id| tool_message(id, "bash", big_stdout(id))));
    crate::with_project_execution_context(&context, || {
        project_tool_results_for_model(&mut messages)
    });

    let value = parse(&outputs(&messages)[0]);
    assert_eq!(value["status"], "folded");
    assert_eq!(
        value["persistedOutputPath"],
        "/elsewhere/tool-output/abc.txt"
    );
    assert!(value["preview"].as_str().unwrap().chars().count() <= 1_500);
}

#[test]
fn visible_reads_only_elide_proven_ranges_still_in_this_request() {
    let first = "A".repeat(500);
    let middle = "B".repeat(500);
    let read = |id, start, content: String, rev: &str| {
        tool_message(id,"read_file",json!({"type":"text","file":{"filePath":"x.md","revision":rev,"startLine":start,"numLines":content.split('\n').count(),"truncated":false,"content":content}}).to_string())
    };
    let original = vec![
        read(1, 2, format!("{first}\n{middle}"), "sha256:one"),
        read(2, 3, format!("{middle}\nlast"), "sha256:one"),
        read(3, 3, middle.clone(), "sha256:two"),
        read(4, 2, first.clone(), "sha256:one"),
    ];
    let mut request = original.clone();
    crate::visible_reads::project(&mut request);
    let views = outputs(&request);
    assert!(views[0].contains(&first));
    assert!(
        views[1].contains("alreadyVisible")
            && views[1].contains("last")
            && !views[1].contains(&middle)
    );
    assert!(views[2].contains(&middle));
    assert!(views[3].contains("call-1") && !views[3].contains(&first));
    let mut compacted = original[1..].to_vec();
    crate::visible_reads::project(&mut compacted);
    assert!(outputs(&compacted)[0].contains(&middle));
    let mut refresh = original.clone();
    refresh.insert(
        1,
        ConversationMessage {
            role: MessageRole::Assistant,
            blocks: vec![ContentBlock::ToolUse {
                id: "call-2".into(),
                name: "read_file".into(),
                input: r#"{"refresh":true}"#.into(),
            }],
            usage: None,
        },
    );
    crate::visible_reads::project(&mut refresh);
    assert!(outputs(&refresh)[1].contains(&middle));
}

#[test]
fn visible_search_context_covers_reads_but_respects_per_window_refresh() {
    let content = "a".repeat(480);
    let search = tool_message(
        1,
        "WorkspaceBatch",
        json!({"results":[{
            "ok":true,"kind":"search_context","result":{"truncated":false,"files":[{
                "filePath":"x.md","revision":"sha256:one",
                "windows":[{"startLine":2,"endLine":2,"content":content}]
            }]}
        }]})
        .to_string(),
    );
    let item = json!({"ok":true,"result":{"type":"text","file":{
        "filePath":"x.md","revision":"sha256:one","startLine":2,"numLines":1,"truncated":false,"content":content
    }}});
    let mut messages = vec![
        search,
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call-2".into(),
            name: "read_files".into(),
            input: json!({"requests":[{"refresh":false},{"refresh":true}]}).to_string(),
        }]),
        tool_message(2, "read_files", json!({"results":[item,item]}).to_string()),
    ];
    crate::visible_reads::project(&mut messages);
    let value = parse(&outputs(&messages)[1]);
    let results = &value["results"];
    assert_eq!(
        results[0]["result"]["file"]["alreadyVisible"][0]["toolUseId"],
        "call-1"
    );
    assert_eq!(results[1]["result"]["file"]["content"], content);
}
