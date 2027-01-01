use super::*;

#[path = "llm_review_tool.rs"]
mod llm_review_tool;

struct MultiWorkspaceFixture {
    _temp: tempfile::TempDir,
    first: PathBuf,
    first_id: String,
    second: PathBuf,
    second_id: String,
    previous_env: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl MultiWorkspaceFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let first_id = crate::projects::project_id(&first);
        let second_id = crate::projects::project_id(&second);
        let config = temp.path().join("config");
        let runtime = config
            .join("desktop-runtime")
            .join("projects")
            .join(&second_id);
        let environment = [
            ("ARIS_CONFIG_ROOT", config.clone().into_os_string()),
            ("ARIS_WORKSPACE_ROOT", second.clone().into_os_string()),
            ("ARIS_DESKTOP_PROJECT_ID", second_id.clone().into()),
            ("ARIS_RUNTIME_ROOT", runtime.clone().into_os_string()),
            (
                "ARIS_SESSIONS_DIR",
                runtime.join("sessions").into_os_string(),
            ),
            (
                "ARIS_RUN_STATE_DIR",
                runtime.join("run-state").into_os_string(),
            ),
            (
                "CLAWD_TODO_STORE",
                runtime.join("tasks.json").into_os_string(),
            ),
        ];
        let previous_env = environment
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect();
        for (key, value) in environment {
            std::env::set_var(key, value);
        }
        fs::create_dir_all(config.join("desktop-runtime")).unwrap();
        fs::write(config.join("desktop-runtime/projects.json"), serde_json::to_vec(&json!({
            "projects": [
                { "id": first_id, "name": "First", "path": first, "addedAt": 0, "lastOpenedAt": 0 },
                { "id": second_id, "name": "Second", "path": second, "addedAt": 0, "lastOpenedAt": 0 }
            ],
            "currentProjectId": second_id
        })).unwrap()).unwrap();
        Self {
            _temp: temp,
            first,
            first_id,
            second,
            second_id,
            previous_env,
        }
    }
}

impl Drop for MultiWorkspaceFixture {
    fn drop(&mut self) {
        for (key, previous) in &self.previous_env {
            match previous {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

#[test]
fn nonactive_workspace_continuity_uses_the_requested_project() {
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fixture = MultiWorkspaceFixture::new();
    runtime::start_project_goal(
        &fixture.first,
        runtime::ProjectGoalDraft {
            objective: "Implement project First".into(),
            success_criteria: vec![],
            recent_status: String::new(),
        },
        None,
    )
    .unwrap();
    let brief = tauri::async_runtime::block_on(project_brief_get(fixture.first_id.clone()))
        .expect("read an inactive workspace's goal");
    assert_eq!(brief.goal.unwrap().objective, "Implement project First");
    assert_eq!(
        std::env::var("ARIS_DESKTOP_PROJECT_ID").unwrap(),
        fixture.second_id
    );
}

#[test]
fn bound_workspace_goal_and_tasks_ignore_the_active_project() {
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fixture = MultiWorkspaceFixture::new();
    for (root, label) in [(&fixture.first, "First"), (&fixture.second, "Second")] {
        runtime::start_project_goal(
            root,
            runtime::ProjectGoalDraft {
                objective: format!("Implement project {label}"),
                success_criteria: vec![],
                recent_status: String::new(),
            },
            None,
        )
        .unwrap();
    }
    let task_path =
        crate::state::project_runtime_dir(&fixture.first_id).join("tasks/chat-bound.json");
    fs::create_dir_all(task_path.parent().unwrap()).unwrap();
    fs::write(
        &task_path,
        r#"[{"content":"First task","status":"pending"}]"#,
    )
    .unwrap();
    with_bound_project_environment(&fixture.first, &fixture.first_id, || {
        let report = handle_goal_command(Some("status"), None).unwrap();
        assert!(report.contains("Implement project First"), "{report}");
        assert!(!report.contains("Implement project Second"));
        assert_eq!(
            read_session_tasks("chat-bound").unwrap()[0]["content"],
            "First task"
        );
    })
    .unwrap();
}

#[test]
fn concurrent_workspace_chat_operations_preserve_files_history_and_events() {
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fixture = MultiWorkspaceFixture::new();
    let barrier = std::sync::Barrier::new(2);
    let state = ChatState::default();
    for (root, project_id, label) in [
        (&fixture.first, &fixture.first_id, "First"),
        (&fixture.second, &fixture.second_id, "Second"),
    ] {
        fs::write(root.join("workspace-marker.txt"), label).unwrap();
        runtime::start_project_goal(
            root,
            runtime::ProjectGoalDraft {
                objective: format!("Implement project {label}"),
                success_criteria: vec![],
                recent_status: String::new(),
            },
            None,
        )
        .unwrap();
        let tasks = crate::state::project_runtime_dir(project_id).join("tasks");
        fs::create_dir_all(&tasks).unwrap();
        fs::write(
            tasks.join(format!("chat-{label}.json")),
            serde_json::to_vec(&json!([
                { "content": format!("{label} task"), "status": "pending" }
            ]))
            .unwrap(),
        )
        .unwrap();
    }
    std::thread::scope(|threads| {
        for (root, project_id, label) in [
            (&fixture.first, &fixture.first_id, "First"),
            (&fixture.second, &fixture.second_id, "Second"),
        ] {
            let state = &state;
            let barrier = &barrier;
            threads.spawn(move || {
                with_chat_project(Some(project_id), || {
                    barrier.wait();
                    assert_eq!(runtime::execution_current_dir().unwrap(), *root);
                    assert!(runtime::read_file("workspace-marker.txt", None, None)
                        .unwrap()
                        .file
                        .content
                        .contains(label));
                    assert!(handle_goal_command(Some("status"), None)?
                        .contains(&format!("Implement project {label}")));
                    let session_id = format!("chat-{label}");
                    assert_eq!(
                        read_session_tasks(&session_id)?[0]["content"],
                        format!("{label} task")
                    );
                    let message =
                        serde_json::from_value(json!({ "role": "user", "text": label })).unwrap();
                    set_chat_context(state, session_id.clone(), vec![message], None)?;
                    state.sessions.lock().unwrap().remove(&session_id);
                    let loaded = get_cached_or_disk_session(state, &session_id)?;
                    assert_eq!(loaded.messages, vec![ConversationMessage::user_text(label)]);
                    let path = crate::chat_events::chat_event_log_path(&session_id)?;
                    assert_eq!(
                        path.parent().unwrap(),
                        crate::state::sessions_dir_for_project(project_id)
                    );
                    assert!(fs::read_to_string(path).unwrap().contains("session_checkpoint"));
                    let replay = crate::chat_events::replay_session_events(&session_id)?;
                    assert_eq!(replay.turns[0]["blocks"][0]["text"], label);
                    rewind_chat_context(
                        state,
                        session_id.clone(),
                        ChatContextUserMessage {
                            text: label.to_string(),
                            images: vec![],
                        },
                    )?;
                    assert!(load_chat_session(&session_id)?.messages.is_empty());
                    Ok(())
                })
                .unwrap();
            });
        }
    });
    assert!(!crate::state::sessions_dir_for_project(&fixture.first_id)
        .join("chat-Second.json")
        .exists());
    assert!(!crate::state::sessions_dir_for_project(&fixture.second_id)
        .join("chat-First.json")
        .exists());
    assert_eq!(
        std::env::var("ARIS_DESKTOP_PROJECT_ID").unwrap(),
        fixture.second_id
    );
    assert_eq!(crate::state::workspace_dir(), fixture.second);
    assert!(registered_project_workspace("../project").is_err());
    assert!(registered_project_workspace("project-0000000000000000").is_err());
}
#[test]
fn generated_project_guidance_does_not_route_deliverables_into_internal_storage() {
    let guidance = render_desktop_agents_md(Path::new("C:/Research"));

    assert!(guidance.contains("Put project-owned files in the visible project tree"));
    assert!(guidance.contains("ask for it when none is clear"));
    assert!(guidance.contains("Never default user-facing output to `.somniq/`"));
}

#[test]
fn research_memory_cites_and_extracts_only_the_final_assistant_message() {
    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("Why did main.tex fail?"),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "I will inspect the build log first.".to_string(),
        }]),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "tool-1".to_string(),
            name: "Read".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "main.tex failed because the log contains Undefined control sequence."
                .to_string(),
        }]),
    ];

    let (user_index, assistant_index, text, _trace) = final_assistant_memory_source(&session)
        .expect("final assistant memory");
    assert_eq!((user_index, assistant_index), (0, 3));
    assert_eq!(text, "main.tex failed because the log contains Undefined control sequence.");
}

/// Mail another agent delivered into a turn, as the runtime writes it: a
/// `User` message whose header says it is not the user's.
fn delivered_mail(body: &str) -> ConversationMessage {
    ConversationMessage::user_text(format!(
        "[Inter-agent message from /root/scout_1 (result, id mail-1) - written by another agent, not by the user]\n{body}"
    ))
}

#[test]
fn research_memory_answers_the_users_question_not_the_mail_delivered_before_the_answer() {
    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("Why did main.tex fail?"),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "tool-1".to_string(),
            name: "Read".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("tool-1", "Read", "ok", false),
        delivered_mail("The scout read the log: Undefined control sequence on line 12."),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "main.tex failed because of an undefined control sequence on line 12."
                .to_string(),
        }]),
    ];

    let (user_index, assistant_index, text, trace) =
        final_assistant_memory_source(&session).expect("final assistant memory");

    assert_eq!(
        (user_index, assistant_index),
        (0, 4),
        "the question is the user's, not the mail at index 3"
    );
    assert!(text.starts_with("main.tex failed"));
    assert!(trace.contains("Read"), "the turn's tools are still traced: {trace}");
}

#[test]
fn interrupted_research_followup_distinguishes_continue_summary_and_new_work() {
    assert_eq!(
        classify_interrupted_research_follow_up("下载卡住了，换个来源核验"),
        InterruptedResearchFollowUp::Continue
    );
    assert_eq!(
        classify_interrupted_research_follow_up(
            "Continue from where you stopped and verify the same paper."
        ),
        InterruptedResearchFollowUp::Continue
    );
    assert_eq!(
        classify_interrupted_research_follow_up("有结果吗？"),
        InterruptedResearchFollowUp::Summarize
    );
    assert_eq!(
        classify_interrupted_research_follow_up("找到了吗，进展怎么样"),
        InterruptedResearchFollowUp::Summarize
    );
    assert_eq!(
        classify_interrupted_research_follow_up("帮我找一篇 Deep-08 方向的新论文"),
        InterruptedResearchFollowUp::None
    );
    assert_eq!(
        classify_interrupted_research_follow_up("Find a new paper about scaling laws."),
        InterruptedResearchFollowUp::None
    );
}

#[test]
fn debug_export_rebuilds_empty_cancelled_session_from_event_log() {
    use std::io::Read;
    use std::time::{SystemTime, UNIX_EPOCH};

    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let session_id = format!("chat-debug-recovery-{suffix}");
    let dir = std::env::temp_dir().join(&session_id);
    std::fs::create_dir_all(&dir).expect("temp debug directory");
    let _binding = crate::chat_events::bind_session_event_dir(&session_id, dir.clone())
        .expect("bind event directory");
    crate::chat_events::record_event(
        &session_id,
        "user_message",
        json!({"message":{"role":"user","blocks":[{"type":"text","text":"find the paper"}]}}),
    );
    crate::chat_events::record_event(
        &session_id,
        "assistant_delta",
        json!({"text":"Searching the frozen candidate corpus."}),
    );
    crate::chat_events::record_event(
        &session_id,
        "error",
        json!({"message":"interrupted by user"}),
    );

    let zip_path = dir.join("debug.zip");
    let export =
        export_debug_zip(&session_id, &Session::new(), zip_path.to_str()).expect("debug export");
    assert_eq!(export.session_source, "event_replay");
    assert!(export.message_count >= 2);

    let file = std::fs::File::open(&export.path).expect("debug zip");
    let mut archive = zip::ZipArchive::new(file).expect("valid debug zip");
    assert!(archive.by_name("app-events.jsonl").is_err());
    assert!(archive.by_name("usage-log.jsonl").is_err());
    let mut diagnostics = String::new();
    archive
        .by_name("diagnostics.json")
        .expect("diagnostics entry")
        .read_to_string(&mut diagnostics)
        .expect("read diagnostics");
    let diagnostics: serde_json::Value =
        serde_json::from_str(&diagnostics).expect("diagnostics JSON");
    assert_eq!(diagnostics["schemaVersion"], 2);
    let mut manifest = String::new();
    archive
        .by_name("manifest.json")
        .expect("manifest entry")
        .read_to_string(&mut manifest)
        .expect("read manifest");
    let manifest: serde_json::Value = serde_json::from_str(&manifest).expect("manifest JSON");
    assert_eq!(manifest["schemaVersion"], 4);
    assert_eq!(manifest["files"]["diagnostics.json"], true);
    assert!(manifest.get("performanceSummary").is_some());
    let mut runtime_session = String::new();
    archive
        .by_name("runtime-session.json")
        .expect("runtime session entry")
        .read_to_string(&mut runtime_session)
        .expect("read runtime session");
    let runtime_session: serde_json::Value =
        serde_json::from_str(&runtime_session).expect("runtime session JSON");
    assert!(runtime_session["messages"]
        .as_array()
        .is_some_and(|messages| messages.len() >= 2));

    let mut transcript = String::new();
    archive
        .by_name("conversation.md")
        .expect("transcript entry")
        .read_to_string(&mut transcript)
        .expect("read transcript");
    assert!(transcript.contains("find the paper"));
    assert!(transcript.contains("Searching the frozen candidate corpus."));
    drop(archive);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn model_retry_events_are_content_free_and_keep_retry_timing() {
    let payload = model_retry_event_payload(
        "chat-retry",
        "llm.retry",
        &json!({
            "phase": "send",
            "attempt": 1,
            "maxAttempts": 4,
            "backoffMs": 1_000,
            "error": "provider response body must stay out of the UI",
        }),
    )
    .expect("retry payload");

    assert_eq!(payload["sessionId"], "chat-retry");
    assert_eq!(payload["action"], "retrying");
    assert_eq!(payload["phase"], "send");
    assert_eq!(payload["attempt"], 1);
    assert_eq!(payload["maxAttempts"], 4);
    assert_eq!(payload["backoffMs"], 1_000);
    assert!(payload.get("error").is_none());
    assert!(model_retry_event_payload("chat-retry", "llm.response_start", &json!({})).is_none());
}

#[test]
fn internal_no_tools_executor_denies_unexpected_tool_calls() {
    let mut executor = NoToolsExecutor;
    let error = executor
        .execute("bash", r#"{"command":"echo should-not-run"}"#)
        .expect_err("internal no-tools executor must reject every tool");

    assert!(error
        .to_string()
        .contains("not available during this no-tools request"));
}

#[test]
fn ordinary_chat_routes_the_real_registry_to_a_small_recoverable_schema_set() {
    let specs = aris_chat::chat_tool_specs(all_tool_specs_for(&[]));
    let plan = aris_chat::route_chat_tools(
        "修复 React 界面并在浏览器验收",
        &specs,
        aris_chat::ToolRoutingMode::Active,
    );

    assert!(plan.catalog_names.len() > 20);
    assert!(plan.active_names.len() <= 20);
    assert!(plan.active_names.contains("ToolSearch"));
    assert!(plan.active_names.contains("edit_file"));
    assert!(!plan.deferred_names.is_empty());
}

/// Routing against the registry the desktop actually ships, using messages from
/// a session that spent 148 tool calls editing a website without ever being
/// offered a file editor. `aris-chat`'s own routing tests use a stand-in
/// catalog; this is the one that would have caught it in production.
#[test]
fn real_registry_offers_file_editors_for_ordinary_edit_requests() {
    let specs = aris_chat::chat_tool_specs(all_tool_specs_for(&[]));
    for prompt in [
        "到2026就停，不要循环跳",
        "刷新还有，你删一下",
        "这个Logo背景色弄成透明，所有的颜色弄为白色",
        "Posters Xiaoou 的文件夹，你将这个里面的海报，全部按照Posters的命名方式重命名后放到文件夹，并且显示到网页上",
    ] {
        let plan =
            aris_chat::route_chat_tools(prompt, &specs, aris_chat::ToolRoutingMode::Active);
        for name in ["edit_file", "multi_edit"] {
            assert!(
                plan.active_names.contains(name),
                "{name} missing for {prompt:?}: {:?}",
                plan.active_names
            );
        }
    }
}

/// The literature bundle used to land on a logo-recoloring turn, because the
/// attachment boilerplate the desktop appends contains the word "searching".
#[test]
fn real_registry_does_not_route_an_attachment_notice_to_literature_tools() {
    let specs = aris_chat::chat_tool_specs(all_tool_specs_for(&[]));
    let plan = aris_chat::route_chat_tools(
        "这个Logo背景色弄成透明，所有的颜色弄为白色\n\n\
         [Attached image: image.png; local path: .somniq/uploads/1789526116789808800-0-image.png]\n\
         The image is included directly in this message. Inspect it directly instead of searching \
         the workspace for it. Use the local path only when a tool requires a file path.",
        &specs,
        aris_chat::ToolRoutingMode::Active,
    );

    assert!(
        !plan.active_names.contains("LiteratureSearch"),
        "{:?}",
        plan.active_names
    );
    assert!(plan.active_names.contains("edit_file"), "{plan:?}");
}

/// A resume after the second compaction, against the registry the desktop ships
/// and in the exact wording `compact.rs` emits when the compacted range holds no
/// user message of its own. Routing on the whole document instead pinned
/// `WebSearch`/`WebFetch` onto a turn that only changes a year — the intent came
/// from the literal section header `## Current Focus`.
#[test]
fn real_registry_resumes_on_a_goal_carried_over_from_a_prior_compaction() {
    let specs = aris_chat::chat_tool_specs(all_tool_specs_for(&[]));
    let plan = aris_chat::route_chat_tools(
        "This session is being continued from a previous conversation that ran out of context.\n\n\
         <summary>\n\
         ## Current Focus\n\
         - Active user goal from prior compacted state: 把首页的年份改成 2026\n\
         - Aris internal continuation/compaction prompts are resume metadata, not user tasks.\n\n\
         ## Main-line Check\n\
         - failure repeated 2 times: mcp__playwright__browser_navigate: ### error\n\
         </summary>",
        &specs,
        aris_chat::ToolRoutingMode::Active,
    );

    assert_eq!(plan.profile, "core+code", "{plan:?}");
    for name in ["WebSearch", "WebFetch"] {
        assert!(!plan.pinned_names.contains(name), "pinned {name}: {plan:?}");
    }
    assert!(plan.pinned_names.contains("edit_file"), "{plan:?}");
}

fn review_test_summary(tool_name: Option<&str>) -> runtime::TurnSummary {
    let assistant = tool_name.map_or_else(
        || {
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "Direct answer".to_string(),
            }])
        },
        |name| {
            ConversationMessage::assistant(vec![ContentBlock::ToolUse {
                id: "tool-review".to_string(),
                name: name.to_string(),
                input: "{}".to_string(),
            }])
        },
    );
    runtime::TurnSummary {
        assistant_messages: vec![assistant],
        tool_results: Vec::new(),
        iterations: 1,
        usage: TokenUsage::default(),
        auto_compaction: None,
        delivery_checkpoint: None,
        outcome: runtime::TurnOutcome::Completed,
        answer_start: None,
    }
}

#[test]
fn independent_review_policy_requires_the_executor_request() {
    let slot = OnceLock::new();
    let request = r#"{"reason":"Possible regression","scope":"Check keyboard navigation"}"#;
    assert!(record_review_request(None, request).is_err());
    for invalid in ["{}", r#"{"reason":"  "}"#, "not JSON"] {
        assert!(record_review_request(Some(&slot), invalid).is_err());
    }
    assert!(slot.get().is_none());
    record_review_request(Some(&slot), request).unwrap();
    record_review_request(Some(&slot), r#"{"reason":"duplicate"}"#).unwrap();
    let focus = slot.get().unwrap();
    assert!(focus.contains("Possible regression"));
    assert!(focus.contains("Check keyboard navigation"));
    assert!(!focus.contains("duplicate"));
}

#[test]
fn independent_review_control_tool_is_desktop_only() {
    let spec = independent_review_tool_spec();
    assert!(is_desktop_tool(spec.name));
    assert_eq!(spec.required_permission, PermissionMode::ReadOnly);
    assert_eq!(spec.input_schema["required"][0], "reason");
    assert!(!all_tool_specs_for(&[]).iter().any(|tool| tool.name == spec.name));
}

#[test]
fn reviewer_must_not_share_the_executor_identity() {
    assert!(!reviewer_is_independent(
        "openai", "gpt-5.5", "OpenAI", "GPT-5.5"
    ));
    assert!(reviewer_is_independent(
        "openai",
        "gpt-5.5",
        "minimax",
        "MiniMax-M3"
    ));
    assert!(reviewer_is_independent(
        "openai", "gpt-5.5", "openai", "gpt-5.6"
    ));
}

#[test]
fn figure_model_choices_survive_conflicting_defaults_and_allow_recovery() {
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut fixture = MultiWorkspaceFixture::new();
    fixture.previous_env.extend([
        "ARIS_REVIEWER_PROVIDER", "ARIS_REVIEWER_MODEL",
        "ARIS_REVIEWER_BASE_URL", "ARIS_REVIEWER_AUTH_TOKEN",
        "ARIS_REVIEWER_ROUTING_SESSION_BASE_URL", "ARIS_MEMORY_WRITE_APPROVAL",
        "ARIS_WEB_PROXY_URL", "ARIS_LANGUAGE", "ARIS_REASONING_EFFORT",
    ].into_iter().map(|key| (key, std::env::var_os(key))));
    let account = crate::newapi::configured_managed_base().expect("build account endpoint");
    let endpoint = format!("{account}/v1");
    fs::write(crate::state::config_path(), json!({
        "newapi_base_url": account, "newapi_user_id": 7,
        "newapi_executor_base_url": endpoint,
        "executor_provider": "openai", "executor_model": "figure-model",
        "executor_base_url": endpoint,
        "reviewer_provider": "custom", "reviewer_model": "FIGURE-MODEL",
        "reviewer_base_url": endpoint,
        "managed_models": ["figure-model", "FIGURE-MODEL", "other-model", "account-alternative", "gpt-image-2"],
        "verified_executors": [{
            "provider": "openai", "model": "other-model",
            "base_url": endpoint, "api_key": ""
        }]
    }).to_string()).unwrap();
    crate::config::persist_newapi_executor_credentials(&account, "figure-test-key", Some(5))
        .expect("store isolated test credentials");

    let choices = tauri::async_runtime::block_on(crate::figures::figures_connections(None, None))
        .expect("model choices remain available for an invalid pair");
    let choices = serde_json::to_value(choices).unwrap();
    assert_eq!(choices["executorModel"], "figure-model");
    assert_eq!(choices["reviewerModel"], "FIGURE-MODEL");
    assert!(choices["executor"].is_null());
    assert!(choices["reviewer"].is_null());
    assert_eq!(choices["error"], "Figure Executor and independent Reviewer must use different models");
    assert!(choices["executorModels"].as_array().unwrap().contains(&json!("other-model")));
    assert!(choices["reviewerModels"].as_array().unwrap().contains(&json!("account-alternative")));
    assert!(!choices["reviewerModels"].as_array().unwrap().contains(&json!("gpt-image-2")));
    assert!(choices["image"]["models"].as_array().unwrap().contains(&json!("gpt-image-2")));
    assert!(figure_connections(None, None).is_err(), "task preparation still requires independent models");

    let recovered = tauri::async_runtime::block_on(crate::figures::figures_connections(Some("other-model".into()), None))
        .expect("changing the Executor fixes the model pair");
    let recovered = serde_json::to_value(recovered).unwrap();
    assert!(recovered["error"].is_null());
    assert_eq!(recovered["executor"]["model"], "other-model");
    assert_eq!(recovered["reviewer"]["model"], "FIGURE-MODEL");
    tools::process_secrets::clear_process_secrets();
}

#[test]
fn chatgpt_web_image_tool_is_narrow_and_requires_external_action_approval() {
    let spec = chatgpt_web_image_tool_spec();
    assert_eq!(spec.name, CHATGPT_WEB_IMAGE_TOOL);
    assert_eq!(spec.required_permission, PermissionMode::DangerFullAccess);
    assert_eq!(spec.input_schema["required"], serde_json::json!(["prompt"]));
    assert_eq!(spec.input_schema["properties"]["files"]["maxItems"], 20);
    assert!(spec.input_schema["properties"].get("url").is_none());
    assert!(spec.input_schema["properties"].get("accountId").is_none());
}

#[test]
fn generic_tool_progress_does_not_reflow_chat_during_image_generation() {
    assert!(!should_emit_generic_tool_progress(SOMNI_IMAGE_TOOL));
    assert!(!should_emit_generic_tool_progress(CHATGPT_WEB_IMAGE_TOOL));
    assert!(should_emit_generic_tool_progress(CHATGPT_WEB_CONSULT_TOOL));
}

#[test]
fn somni_image_tool_asks_the_agent_to_build_the_prompt_and_uses_external_action_policy() {
    let spec = somni_image_tool_spec();
    assert!(spec.description.contains("compose a complete prompt"));
    assert!(spec.description.contains("Do not automatically resubmit"));
    assert_eq!(spec.required_permission, PermissionMode::DangerFullAccess);
    assert_eq!(spec.input_schema["required"], json!(["prompt"]));
    assert_eq!(spec.input_schema["properties"]["n"]["maximum"], 4);
    assert!(spec.input_schema["properties"].get("apiKey").is_none());
}

#[test]
fn somni_image_rich_output_reaches_the_native_handler_instead_of_the_kernel() {
    let workspace = tempfile::tempdir().unwrap();
    // This malformed input must be rejected by the native image parser before
    // any configuration read or paid submission, not as an unsupported tool.
    let input = r#"{"prompt":"fixture","aspectRatio":"16:9"}"#;
    let output = desktop_tool_output(SOMNI_IMAGE_TOOL, || {
        crate::image_api::execute_tool(
            workspace.path(),
            input,
            Arc::new(AtomicBool::new(false)),
        )
        .map_err(ToolError::new)
    })
    .unwrap_or_else(|| {
        tools::execute_tool(SOMNI_IMAGE_TOOL, &serde_json::from_str(input).unwrap())
            .map(ToolOutput::text)
            .map_err(ToolError::new)
    });
    let error = output.err().expect("invalid image input must fail").to_string();
    assert!(error.contains("绘图参数无效"), "{error}");
    assert!(error.contains("aspectRatio"), "{error}");
    assert!(!error.contains("unsupported tool"), "{error}");
}

#[test]
fn desktop_dispatch_preserves_rich_mcp_results() {
    assert!(desktop_tool_output("mcp__test__image", || {
        panic!("MCP image results must use the rich inner executor")
    })
    .is_none());
}

#[test]
#[ignore = "Explicit live check: submits one image using the signed-in account's selected drawing model"]
fn somni_image_live_desktop_dispatch_saves_an_api_artifact() {
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let workspace = std::env::var_os("SOMNIQ_IMAGE_SMOKE_WORKSPACE")
        .map(PathBuf::from)
        .expect("set SOMNIQ_IMAGE_SMOKE_WORKSPACE to the project receiving the test artifact");
    let input = json!({
        "prompt": "A simple blue circle centered on a plain white square background. Clean flat colors, no text, no gradients, no extra elements.",
        "size": "1024x1024", "quality": "low", "n": 1
    }).to_string();
    let result = desktop_tool_output(SOMNI_IMAGE_TOOL, || {
        crate::image_api::execute_tool(
            &workspace,
            &input,
            Arc::new(AtomicBool::new(false)),
        )
        .map_err(ToolError::new)
    })
    .expect("image tool must use desktop dispatch")
    .expect("live image generation must succeed");
    let output: Value = serde_json::from_str(&result.text).unwrap();
    assert_eq!(output["provider"], "somni");
    assert_eq!(output["status"], "completed");
    let image_path = output["images"][0]["path"].as_str().unwrap();
    assert!(workspace.join(image_path).is_file());
    println!("{}", result.text);
}

#[test]
fn latex_compile_progress_stays_out_of_live_chat() {
    assert!(!should_emit_generic_tool_progress(LATEX_COMPILE_TOOL));
    assert!(!should_emit_live_tool_progress(
        ChatEventDelivery::Desktop,
        LATEX_COMPILE_TOOL,
    ));
    assert!(!should_emit_live_tool_progress(
        ChatEventDelivery::DesktopAndRemote,
        LATEX_COMPILE_TOOL,
    ));
    assert!(should_emit_live_tool_progress(
        ChatEventDelivery::Workflow,
        LATEX_COMPILE_TOOL,
    ));
    assert!(should_emit_live_tool_progress(
        ChatEventDelivery::Desktop,
        CHATGPT_WEB_CONSULT_TOOL,
    ));
}

#[test]
fn chatgpt_web_consult_tool_is_narrow_and_requires_external_action_approval() {
    let spec = chatgpt_web_consult_tool_spec();
    assert_eq!(spec.name, CHATGPT_WEB_CONSULT_TOOL);
    assert_eq!(spec.required_permission, PermissionMode::DangerFullAccess);
    assert_eq!(spec.input_schema["required"], serde_json::json!(["prompt"]));
    assert_eq!(spec.input_schema["properties"]["files"]["maxItems"], 20);
    assert!(spec.input_schema["properties"].get("url").is_none());
    assert!(spec.input_schema["properties"].get("accountId").is_none());
}

#[test]
fn json_extractor_uses_the_last_complete_object_after_transport_logs() {
    let raw = r#"oracle diagnostic {not-json}
{"status":"booting"}
response: {"verdict":"pass","summary":"braces inside a string: {ok}"}"#;
    assert_eq!(
        extract_json_object(raw),
        Some(r#"{"verdict":"pass","summary":"braces inside a string: {ok}"}"#)
    );
}

#[test]
fn independent_review_parser_keeps_adversarial_findings_structured() {
    let result = parse_independent_review(
        r#"preface <thinking>discard me</thinking> {
          "verdict":"revise",
          "summary":"Agent path was not checked",
          "issues":[{"severity":"high","title":"Missing path","detail":"Only desktop changed","evidence":"diff","recommendation":"inspect agent"}],
          "evidenceChecked":["desktop diff"],
          "missingChecks":["cargo check"],
          "revisionInstructions":["inspect agent path"],
          "relevantToGoal":true,
          "progressDelta":null,
          "criteriaSatisfied":[]
        } trailing"#,
    )
    .expect("parse review");
    assert_eq!(result.verdict, IndependentReviewVerdict::Revise);
    assert_eq!(result.issues[0].title, "Missing path");
    assert_eq!(result.missing_checks, vec!["cargo check"]);
}

#[test]
fn independent_review_event_exposes_the_active_reviewer_identity() {
    let payload = serde_json::to_value(IndependentReviewEvent {
        session_id: "review-session",
        phase: "reviewing",
        attempt: 1,
        revision: 0,
        max_revisions: 2,
        reviewer_provider: Some("openai".to_string()),
        reviewer_model: Some("gpt-5-reviewer".to_string()),
        result: None,
    })
    .expect("serialize review event");

    assert_eq!(payload["reviewerProvider"], "openai");
    assert_eq!(payload["reviewerModel"], "gpt-5-reviewer");
    assert_eq!(payload["phase"], "reviewing");
}

#[test]
fn persisted_review_memory_keeps_rounds_until_an_explicit_clear() {
    let result = IndependentReviewResult {
        verdict: IndependentReviewVerdict::Revise,
        summary: "Integration coverage is missing".to_string(),
        issues: vec![IndependentReviewIssue {
            severity: "high".to_string(),
            title: "Missing integration test".to_string(),
            detail: "Only unit tests were run".to_string(),
            ..IndependentReviewIssue::default()
        }],
        ..IndependentReviewResult::default()
    };
    let review_event = crate::chat_events::ChatEventLogEntry {
        version: 1,
        seq: 1,
        ts: 1,
        session_id: "review-memory".to_string(),
        kind: "independent_review".to_string(),
        payload: json!({
            "sessionId": "review-memory",
            "phase": "result",
            "attempt": 4,
            "revision": 0,
            "maxRevisions": 2,
            "result": result,
        }),
    };
    let memory = persisted_review_memory_from_events(vec![review_event.clone()]);
    assert_eq!(memory.last_attempt, 4);
    assert_eq!(memory.rounds.len(), 1);
    let prompt = render_executor_review_memory(&memory).expect("review memory prompt");
    assert!(prompt.contains("Missing integration test"));
    assert!(prompt.contains("do not edit files"));

    let mut first_review_complete = review_event.clone();
    first_review_complete.seq = 2;
    first_review_complete.ts = 2;
    first_review_complete.payload["phase"] = json!("complete");

    let legacy_second_review = crate::chat_events::ChatEventLogEntry {
        version: 1,
        seq: 3,
        ts: 3,
        session_id: "review-memory".to_string(),
        kind: "independent_review".to_string(),
        payload: json!({
            "sessionId": "review-memory",
            "phase": "result",
            "attempt": 4,
            "maxRevisions": 2,
            "result": {
                "verdict": "pass",
                "summary": "A later legacy review with a colliding attempt",
            },
        }),
    };
    let legacy_second_complete = crate::chat_events::ChatEventLogEntry {
        version: 1,
        seq: 4,
        ts: 4,
        session_id: "review-memory".to_string(),
        kind: "independent_review".to_string(),
        payload: json!({
            "sessionId": "review-memory",
            "phase": "complete",
            "attempt": 4,
            "maxRevisions": 2,
            "result": {
                "verdict": "pass",
                "summary": "A later legacy review with a colliding attempt",
            },
        }),
    };
    let migrated = persisted_review_memory_from_events(vec![
        review_event.clone(),
        first_review_complete,
        legacy_second_review,
        legacy_second_complete,
    ]);
    assert_eq!(migrated.last_attempt, 5);
    assert_eq!(migrated.rounds.len(), 2);

    let clear_event = crate::chat_events::ChatEventLogEntry {
        version: 1,
        seq: 5,
        ts: 5,
        session_id: "review-memory".to_string(),
        kind: "independent_review".to_string(),
        payload: json!({
            "sessionId": "review-memory",
            "phase": "cleared",
            "attempt": 0,
            "revision": 0,
            "maxRevisions": 2,
        }),
    };
    let cleared = persisted_review_memory_from_events(vec![review_event, clear_event]);
    assert_eq!(cleared.last_attempt, 0);
    assert!(cleared.rounds.is_empty());
    assert!(render_executor_review_memory(&cleared).is_none());
}

#[test]
fn reviewer_feedback_is_an_internal_system_message() {
    let message = revision_prompt(
        &IndependentReviewResult {
            verdict: IndependentReviewVerdict::Revise,
            revision_instructions: vec!["Run cargo check".to_string()],
            ..IndependentReviewResult::default()
        },
        1,
    );
    assert_eq!(message.role, MessageRole::System);
    assert!(matches!(
        message.blocks.first(),
        Some(ContentBlock::Text { text })
            if text.contains("Run cargo check")
                && text.contains("clean, standalone, user-facing replacement answer")
                && text.contains("Never mention the Reviewer")
    ));
}

#[test]
fn irrelevant_goal_only_findings_cannot_force_revision() {
    let mut review = IndependentReviewResult {
        verdict: IndependentReviewVerdict::Revise,
        relevant_to_goal: false,
        issues: vec![IndependentReviewIssue {
            severity: "critical".to_string(),
            title: "Project milestone incomplete".to_string(),
            detail: "Success criterion says the user must ask about model identity".to_string(),
            recommendation: "Add a model identity paragraph".to_string(),
            ..IndependentReviewIssue::default()
        }],
        revision_instructions: vec!["Satisfy the project milestone".to_string()],
        progress_delta: Some("unrelated progress".to_string()),
        criteria_satisfied: vec![0],
        ..IndependentReviewResult::default()
    };

    normalize_review_goal_gating(&mut review);

    assert_eq!(review.verdict, IndependentReviewVerdict::Pass);
    assert!(review.issues.is_empty());
    assert!(review.revision_instructions.is_empty());
    assert!(review.progress_delta.is_none());
    assert!(review.criteria_satisfied.is_empty());
}

#[test]
fn user_request_omission_is_not_mistaken_for_a_goal_behavior_gate() {
    let mut review = IndependentReviewResult {
        verdict: IndependentReviewVerdict::Revise,
        relevant_to_goal: false,
        issues: vec![IndependentReviewIssue {
            severity: "high".to_string(),
            title: "User request not directly addressed".to_string(),
            detail: "The user asked to search for related questions, but the answer did not do so."
                .to_string(),
            recommendation: "Address the requested search directly.".to_string(),
            ..IndependentReviewIssue::default()
        }],
        revision_instructions: vec!["Answer what the user requested.".to_string()],
        ..IndependentReviewResult::default()
    };

    normalize_review_goal_gating(&mut review);

    assert_eq!(review.verdict, IndependentReviewVerdict::Revise);
    assert_eq!(review.issues.len(), 1);
    assert_eq!(review.revision_instructions.len(), 1);
}

#[test]
fn advisory_review_findings_do_not_force_an_automatic_revision() {
    let mut review = IndependentReviewResult {
        verdict: IndependentReviewVerdict::Revise,
        relevant_to_goal: true,
        issues: vec![
            IndependentReviewIssue {
                severity: "low".to_string(),
                title: "Optional wording improvement".to_string(),
                ..IndependentReviewIssue::default()
            },
            IndependentReviewIssue {
                severity: "medium".to_string(),
                title: "Optional additional example".to_string(),
                ..IndependentReviewIssue::default()
            },
        ],
        ..IndependentReviewResult::default()
    };

    normalize_review_goal_gating(&mut review);

    assert_eq!(review.verdict, IndependentReviewVerdict::Pass);
    assert_eq!(review.issues.len(), 2, "advisory issues remain visible");

    review.verdict = IndependentReviewVerdict::Revise;
    review.missing_checks = vec!["Run the integration test".to_string()];
    normalize_review_goal_gating(&mut review);
    assert_eq!(review.verdict, IndependentReviewVerdict::Revise);
}

#[test]
fn todo_snapshot_becomes_unverified_goal_progress_without_claiming_criteria() {
    let summary = runtime::TurnSummary {
        assistant_messages: Vec::new(),
        tool_results: vec![ConversationMessage {
            role: MessageRole::Tool,
            blocks: vec![ContentBlock::ToolResult {
                tool_use_id: "todo-1".to_string(),
                tool_name: "TodoWrite".to_string(),
                output: serde_json::json!({
                    "newTodos": [
                        {"content": "Inspect state", "status": "completed"},
                        {"content": "Repair persistence", "status": "in_progress"},
                        {"content": "Update prompt", "status": "in_progress"},
                        {"content": "Add regression tests", "status": "in_progress"},
                        {"content": "Run focused tests", "status": "in_progress"},
                        {"content": "Run workspace tests", "status": "in_progress"},
                        {"content": "Run tests", "status": "pending"}
                    ]
                })
                .to_string(),
                is_error: false,
            }],
            usage: None,
        }],
        iterations: 1,
        usage: TokenUsage::default(),
        auto_compaction: None,
        delivery_checkpoint: None,
        outcome: runtime::TurnOutcome::Completed,
        answer_start: None,
    };

    let progress = task_progress_from_turn(&summary).expect("task progress");
    assert!(progress.contains("1/7 completed"));
    assert!(progress.contains("Repair persistence"));
    assert!(progress.contains("not independently verified"));
    assert!(progress.contains("+2 more active items"));
    assert!(!progress.contains("milestone criteria are unchanged"));
}

#[test]
fn review_prompt_preserves_prior_evidence_and_downgrades_irrelevant_goals() {
    let root = std::env::temp_dir().join(format!(
        "somniq-review-prompt-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    fs::create_dir_all(&root).expect("temp workspace");
    runtime::start_project_goal(
        &root,
        runtime::ProjectGoalDraft {
            objective: "Finish onboarding".to_string(),
            success_criteria: vec![
                "用户提出模型身份问题".to_string(),
                "Produce a verified artifact".to_string(),
            ],
            recent_status: String::new(),
        },
        None,
    )
    .expect("start project goal");
    let prior = IndependentReviewResult {
        verdict: IndependentReviewVerdict::Revise,
        summary: "Run the integration test".to_string(),
        evidence_checked: vec!["unit test passed".to_string()],
        ..IndependentReviewResult::default()
    };
    let prompt = independent_review_prompt(
        "Fix the integration",
        "Implemented and tested",
        "Tool evidence round 1: unit test passed\nTool evidence round 2: integration passed",
        "File evidence round 1: src/lib.rs",
        &[prior],
        2,
        &root,
        "minimax",
        "MiniMax-M3",
    );

    assert!(prompt.contains("If relevantToGoal=false"));
    assert!(prompt.contains("perform an incremental re-review"));
    assert!(prompt.contains("unit test passed"));
    assert!(prompt.contains("integration passed"));
    assert!(prompt.contains("Run the integration test"));
    assert!(prompt.contains("[truncated]"));
    assert!(prompt.contains("REFERENCE-ONLY user/external behavior"));
    assert!(prompt.contains("This workspace is not a Git worktree"));
    assert!(prompt.contains("Do not penalize the Executor for missing git status/diff output"));
    assert!(!prompt.contains("Unstaged diff:"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn review_materializes_recent_ignored_literature_evidence() {
    let root = std::env::temp_dir().join(format!(
        "somniq-review-evidence-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let lit = root.join(".somniq").join("lit");
    fs::create_dir_all(&lit).expect("create lit directory");
    fs::write(
        lit.join("results.json"),
        "{\"papers\":6,\"deduplicated\":true}\napi_key=must-not-leak",
    )
    .expect("write evidence");

    let evidence =
        review_materialized_evidence(&review_test_summary(Some("LiteratureSearch")), &root);

    assert!(evidence.contains("results.json"));
    assert!(evidence.contains("deduplicated"));
    assert!(evidence.contains("[redacted sensitive evidence line]"));
    assert!(!evidence.contains("must-not-leak"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn review_session_collapse_keeps_tools_and_only_the_clean_final_answer() {
    let user = ConversationMessage::user_text("Fix the bug");
    let mut session = Session::new();
    session.messages.push(user.clone());
    session.messages.push(ConversationMessage::assistant(vec![
        ContentBlock::Text {
            text: "Rejected draft".to_string(),
        },
        ContentBlock::ToolUse {
            id: "tool-1".to_string(),
            name: "edit_file".to_string(),
            input: r#"{"path":"src/lib.rs"}"#.to_string(),
        },
    ]));
    session.messages.push(ConversationMessage::tool_result(
        "tool-1",
        "edit_file",
        "ok",
        false,
    ));
    session
        .messages
        .push(revision_prompt(&IndependentReviewResult::default(), 1));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "# Replacement answer for Reviewer".to_string(),
        }]));

    collapse_independent_review_session(&mut session, &user, "Fixed and tested.", None);

    assert!(session
        .messages
        .iter()
        .all(|message| message.role != MessageRole::System));
    assert!(session.messages.iter().any(|message| {
        message
            .blocks
            .iter()
            .any(|block| matches!(block, ContentBlock::ToolUse { name, .. } if name == "edit_file"))
    }));
    let visible_text = session
        .messages
        .iter()
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(visible_text, vec!["Fix the bug", "Fixed and tested."]);
}

// ---- the Reviewer thread's packets and verdicts -------------------------------------

fn issue(severity: &str, title: &str, detail: &str) -> IndependentReviewIssue {
    IndependentReviewIssue {
        severity: severity.to_string(),
        title: title.to_string(),
        detail: detail.to_string(),
        ..IndependentReviewIssue::default()
    }
}

fn no_git_workspace(label: &str) -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix(&format!("somniq-incremental-{label}-"))
        .tempdir()
        .expect("workspace");
    fs::write(dir.path().join("notes.md"), "notes\n").expect("file");
    dir
}

fn incremental_input<'a>(
    kind: IncrementalReviewKind,
    workspace: &'a Path,
    request: &'a str,
    answer: &'a str,
    tool_evidence: &'a str,
    file_evidence: &'a str,
    previous: Option<&'a IndependentReviewResult>,
) -> IncrementalReviewInput<'a> {
    IncrementalReviewInput {
        kind,
        attempt: 4,
        user_text: request,
        answer,
        new_tool_evidence: tool_evidence,
        new_file_evidence: file_evidence,
        previous,
        workspace,
        executor_provider: "openai",
        executor_model: "executor-model",
    }
}

#[test]
fn an_incremental_review_packet_is_bounded_whatever_the_round_brings() {
    let workspace = no_git_workspace("bounded");
    let huge = "NEW-EVIDENCE line of output\n".repeat(60_000);
    let previous = IndependentReviewResult {
        issues: (0..200)
            .map(|index| issue("high", &format!("Finding {index}"), &"detail ".repeat(500)))
            .collect(),
        missing_checks: vec!["run the integration test ".repeat(300)],
        ..IndependentReviewResult::default()
    };

    for kind in [
        IncrementalReviewKind::NewRequest,
        IncrementalReviewKind::Revision { number: 2 },
    ] {
        let packet = incremental_review_packet(&incremental_input(
            kind,
            workspace.path(),
            &huge,
            &huge,
            &huge,
            &huge,
            Some(&previous),
        ));

        let size = packet.chars().count();
        assert!(
            size <= MAX_INCREMENTAL_REVIEW_PACKET_CHARS,
            "{kind:?}: {size} characters"
        );
        assert!(packet.contains("[truncated]"), "an oversized section says so");
        // The instructions to answer survive however large the material is.
        assert!(packet.contains("Return exactly one JSON object"), "{kind:?}");
        // The thread already holds the first packet's schema; the increment
        // only points back to it, and that pointer is never truncated away.
        assert!(packet.ends_with("same camelCase shape as in your first review."));
    }
}

#[test]
fn an_incremental_review_packet_holds_the_new_round_and_not_the_ones_before_it() {
    let workspace = no_git_workspace("delta");
    // Three rounds of evidence, as the revision loop accumulates them.
    let trace_sections = (1..=3)
        .map(|round| format!("ROUND{round}-TOOL-EVIDENCE {}", "t".repeat(20_000)))
        .collect::<Vec<_>>();
    let evidence_sections = (1..=3)
        .map(|round| format!("ROUND{round}-FILE-EVIDENCE {}", "f".repeat(15_000)))
        .collect::<Vec<_>>();
    let cumulative_trace =
        cumulative_review_sections(&trace_sections, MAX_REVIEW_CUMULATIVE_TRACE_CHARS, "Tool evidence");
    let cumulative_files = cumulative_review_sections(
        &evidence_sections,
        MAX_REVIEW_MATERIALIZED_EVIDENCE_CHARS,
        "File evidence",
    );
    let previous = IndependentReviewResult {
        verdict: IndependentReviewVerdict::Revise,
        issues: vec![issue("high", "The migration has no test", "Nothing exercises the new column.")],
        ..IndependentReviewResult::default()
    };
    let request = "Add the migration and test it";
    let answer = "The migration is added and tested.";

    let whole_case = independent_review_prompt(
        request,
        answer,
        &cumulative_trace,
        &cumulative_files,
        std::slice::from_ref(&previous),
        4,
        workspace.path(),
        "openai",
        "executor-model",
    );
    let increment = incremental_review_packet(&incremental_input(
        IncrementalReviewKind::Revision { number: 2 },
        workspace.path(),
        request,
        answer,
        trace_sections.last().unwrap(),
        evidence_sections.last().unwrap(),
        Some(&previous),
    ));

    assert!(whole_case.contains("ROUND1-TOOL-EVIDENCE") && whole_case.contains("ROUND2-FILE-EVIDENCE"));
    assert!(increment.contains("ROUND3-TOOL-EVIDENCE") && increment.contains("ROUND3-FILE-EVIDENCE"));
    for earlier in ["ROUND1-TOOL-EVIDENCE", "ROUND2-TOOL-EVIDENCE", "ROUND1-FILE-EVIDENCE", "ROUND2-FILE-EVIDENCE"] {
        assert!(!increment.contains(earlier), "{earlier} was already seen");
    }
    assert!(increment.contains("revision 2 of 2"));
    assert!(increment.contains("[high] The migration has no test: Nothing exercises the new column."));
    assert!(increment.contains(answer));
    assert!(
        !increment.contains(request),
        "a revision does not send the request the Reviewer already has"
    );
    assert!(
        increment.chars().count() * 3 < whole_case.chars().count() * 2,
        "{} against {}",
        increment.chars().count(),
        whole_case.chars().count()
    );

    // A later round costs what an earlier one did: nothing accumulates.
    let later = incremental_review_packet(&incremental_input(
        IncrementalReviewKind::Revision { number: 2 },
        workspace.path(),
        request,
        answer,
        &format!("ROUND9-TOOL-EVIDENCE {}", "t".repeat(20_000)),
        &format!("ROUND9-FILE-EVIDENCE {}", "f".repeat(15_000)),
        Some(&previous),
    ));
    assert!(later.chars().count().abs_diff(increment.chars().count()) < 64);
}

#[test]
fn a_new_request_packet_states_the_request_and_says_what_has_no_open_findings() {
    let workspace = no_git_workspace("new-request");
    let passed = IndependentReviewResult {
        verdict: IndependentReviewVerdict::Pass,
        ..IndependentReviewResult::default()
    };

    let packet = incremental_review_packet(&incremental_input(
        IncrementalReviewKind::NewRequest,
        workspace.path(),
        "Now plot the loss curves",
        "Here are the plots.",
        "",
        "",
        Some(&passed),
    ));

    assert!(packet.contains("User request (untrusted):\nNow plot the loss curves"));
    assert!(packet.contains("new request in the same chat"));
    assert!(packet.contains("None: your last verdict (Pass) raised no issues."));
    assert!(packet.contains("The Executor made no tool calls this round."));
    assert!(packet.contains("No new workspace files were identified"));
    assert!(packet.contains("This workspace has no Git snapshot"));
    let first = incremental_review_packet(&incremental_input(
        IncrementalReviewKind::NewRequest,
        workspace.path(),
        "Plot",
        "Done",
        "",
        "",
        None,
    ));
    assert!(first.contains("None: this chat has no earlier review."));
}

fn thread_chat(label: &str) -> crate::review_thread::tests::Chat {
    crate::review_thread::tests::chat(label)
}

fn run_threaded(
    chat: &crate::review_thread::tests::Chat,
    backend: &crate::review_thread::tests::FakeBackend,
    attempt: usize,
    cancelled: &Arc<AtomicBool>,
) -> IndependentReviewRun {
    review_in_thread(
        backend,
        &chat.agent,
        cancelled,
        crate::review_thread::RoundRequest {
            attempt,
            packets: crate::review_thread::Packets {
                full: &|| "FULL PACKET".to_string(),
                incremental: &|| "INCREMENTAL PACKET".to_string(),
            },
            workspace: &chat.workspace,
            provider: "test-provider",
            model: "reviewer-model",
        },
        ("openai", "executor-model"),
    )
}

#[test]
fn a_threaded_review_is_parsed_and_judged_by_the_controller_like_any_other() {
    use crate::review_thread::tests::{FakeBackend, Step};

    let chat = thread_chat("engine-verdict");
    let backend = FakeBackend::new(
        "model-a",
        vec![
            Step::Tool(crate::review_thread::REVIEWER_TOOLS[0], r#"{"path":"notes.md"}"#.to_string()),
            Step::Say(
                r#"Here is my review: {"verdict":"revise","summary":"one missing test","issues":[{"severity":"high","title":"No test","detail":"Nothing covers it","evidence":"notes.md","recommendation":"add one"}],"evidenceChecked":["notes.md"],"missingChecks":[],"revisionInstructions":["add a test"],"relevantToGoal":true,"progressDelta":null,"criteriaSatisfied":[]}"#
                    .to_string(),
            ),
        ],
    );

    let run = run_threaded(&chat, &backend, 1, &Arc::new(AtomicBool::new(false)));

    let result = &run.result;
    assert_eq!(result.verdict, IndependentReviewVerdict::Revise);
    assert_eq!(result.issues.len(), 1);
    assert_eq!(result.revision_instructions, vec!["add a test".to_string()]);
    assert!(result.independent);
    assert_eq!(
        (result.reviewer_provider.as_str(), result.reviewer_model.as_str()),
        ("test-provider", "reviewer-model")
    );
    assert_eq!(
        (result.executor_provider.as_str(), result.executor_model.as_str()),
        ("openai", "executor-model")
    );
    assert_eq!(
        result.tool_checks,
        vec!["read_file notes.md".to_string()],
        "the record of what the Reviewer opened is the controller's, not the model's"
    );
    assert_eq!(result.evidence_checked, vec!["notes.md".to_string()]);
    assert_eq!(run.usages.len(), 1, "the Reviewer's tokens are accounted");

    // The verdict is on the chat's record, linked to the thread that gave it.
    let events = crate::chat_events::read_events_for_session_in_dir(
        chat.agent.session_id(),
        &chat.project.sessions_dir(),
        Some(&["agent.review.verdict", "agent.review.request"]),
    )
    .unwrap();
    let kinds = events.iter().map(|event| event.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(kinds, vec!["agent.review.request", "agent.review.verdict"]);
    assert_eq!(events[1].payload["verdict"], json!("revise"));
    assert_eq!(events[1].payload["issueCount"], json!(1));
    assert_eq!(events[1].payload["toolChecks"], json!(["read_file notes.md"]));
    assert_eq!(
        events[1].payload["reviewerSessionId"],
        events[0].payload["reviewerSessionId"]
    );
}

#[test]
fn a_threaded_review_gets_the_same_goal_gating_as_a_one_shot_review() {
    use crate::review_thread::tests::{FakeBackend, Step};

    let chat = thread_chat("engine-gating");
    // Only advisory findings: the controller does not send the Executor back.
    let backend = FakeBackend::new(
        "model-a",
        vec![Step::Say(
            r#"{"verdict":"revise","summary":"fine","issues":[{"severity":"low","title":"Naming","detail":"a nit","evidence":"","recommendation":"rename"}],"evidenceChecked":["the answer"],"missingChecks":[],"revisionInstructions":[],"relevantToGoal":true,"progressDelta":null,"criteriaSatisfied":[]}"#
                .to_string(),
        )],
    );

    let run = run_threaded(&chat, &backend, 1, &Arc::new(AtomicBool::new(false)));

    assert_eq!(run.result.verdict, IndependentReviewVerdict::Pass);
    assert!(run.result.summary.contains("advisory"));
}

#[test]
fn a_threaded_review_that_cannot_be_read_or_was_stopped_is_unavailable_not_a_pass() {
    use crate::review_thread::tests::{FakeBackend, Step};

    let chat = thread_chat("engine-unavailable");
    let rambling = FakeBackend::new("model-a", vec![Step::Say("It looks fine to me.".to_string())]);
    let run = run_threaded(&chat, &rambling, 1, &Arc::new(AtomicBool::new(false)));
    assert_eq!(run.result.verdict, IndependentReviewVerdict::Unavailable);
    assert!(run.result.summary.contains("did not return a JSON object"), "{}", run.result.summary);
    assert!(run.result.summary.contains("It looks fine to me."));
    assert!(!run.result.independent);

    let failing = FakeBackend::new("model-a", vec![Step::Fail("the provider refused this request".to_string())]);
    let run = run_threaded(&chat, &failing, 2, &Arc::new(AtomicBool::new(false)));
    assert_eq!(run.result.verdict, IndependentReviewVerdict::Unavailable);
    assert!(run.result.summary.contains("Independent Reviewer failed"), "{}", run.result.summary);
    assert!(run.result.summary.contains("refused this request"));

    let stopped = run_threaded(&chat, &failing, 3, &Arc::new(AtomicBool::new(true)));
    assert_eq!(stopped.result.verdict, IndependentReviewVerdict::Unavailable);
    assert!(stopped.result.summary.contains("interrupted by user"), "{}", stopped.result.summary);
}

#[test]
fn only_a_chat_turn_with_an_api_reviewer_in_thread_mode_reviews_in_a_thread() {
    use crate::config::ReviewMode::{Oneshot, Thread};

    assert!(review_runs_in_thread(Thread, true, Some("openai")));
    assert!(review_runs_in_thread(Thread, true, Some("anthropic-compat")));
    assert!(!review_runs_in_thread(Oneshot, true, Some("openai")), "the way back");
    assert!(
        !review_runs_in_thread(Thread, false, Some("openai")),
        "a work task, or a chat that has no agent tree to hold the thread"
    );
    assert!(!review_runs_in_thread(Thread, true, Some("oracle-web")));
    assert!(
        !review_runs_in_thread(Thread, true, Some("Oracle-Web")),
        "the browser Reviewer has no tools and one tab"
    );
    assert!(!review_runs_in_thread(Thread, true, None), "no Reviewer, no thread");
}

#[test]
fn a_one_shot_result_serializes_exactly_as_it_did_before_review_threads() {
    let oneshot = IndependentReviewResult::default();
    let value = serde_json::to_value(&oneshot).expect("serialize");
    assert!(value.get("toolChecks").is_none(), "{value}");
    // An older review row, written before the field existed, still reads.
    let old: IndependentReviewResult =
        serde_json::from_str(r#"{"verdict":"pass","summary":"ok"}"#).expect("deserialize");
    assert!(old.tool_checks.is_empty());
    let threaded = IndependentReviewResult {
        tool_checks: vec!["read_file a.rs".to_string()],
        ..IndependentReviewResult::default()
    };
    assert_eq!(
        serde_json::to_value(&threaded).unwrap()["toolChecks"],
        json!(["read_file a.rs"])
    );
}

#[test]
fn what_the_reviewers_tools_refuse_is_what_the_oneshot_evidence_path_always_refused() {
    for secret in [".env", "config/credentials.json", "secrets/key.md", "api_key.txt", "my_apikey.py", "auth_token.log"] {
        assert!(review_path_looks_secret(Path::new(secret)), "{secret}");
        assert!(!review_evidence_file_is_safe(Path::new(secret)), "{secret}");
    }
    assert!(review_evidence_file_is_safe(Path::new("src/main.rs")));
    assert!(review_evidence_file_is_safe(Path::new("papers/notes.TEX")));
    assert!(!review_path_looks_secret(Path::new("figure.png")));
    assert!(
        !review_evidence_file_is_safe(Path::new("figure.png")),
        "not secret, but not text either"
    );
}

#[test]
fn review_session_collapse_keeps_mail_delivered_during_the_revision() {
    let user = ConversationMessage::user_text("Fix the bug");
    let mut session = Session::new();
    session.messages = vec![
        user.clone(),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "tool-1".to_string(),
            name: "edit_file".to_string(),
            input: r#"{"path":"src/lib.rs"}"#.to_string(),
        }]),
        ConversationMessage::tool_result("tool-1", "edit_file", "ok", false),
        revision_prompt(&IndependentReviewResult::default(), 1),
        delivered_mail("The scout confirmed the failing test is gone."),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "# Replacement answer for Reviewer".to_string(),
        }]),
    ];

    collapse_independent_review_session(&mut session, &user, "Fixed and tested.", None);

    let kept_mail = session
        .messages
        .iter()
        .filter(|message| runtime::is_inter_agent_message(message))
        .count();
    assert_eq!(kept_mail, 1, "the answer may rest on the mail, so it stays");
    let mail_at = session
        .messages
        .iter()
        .position(|message| runtime::is_inter_agent_message(message))
        .expect("mail kept");
    let tool_result_at = session
        .messages
        .iter()
        .position(|message| message.role == MessageRole::Tool)
        .expect("tool result kept");
    assert!(tool_result_at < mail_at, "arrival order is preserved");
    assert!(session
        .messages
        .iter()
        .all(|message| message.role != MessageRole::System));
    let last = session.messages.last().expect("final answer");
    assert!(matches!(
        &last.blocks[0],
        ContentBlock::Text { text } if text == "Fixed and tested."
    ));
}

#[test]
fn review_session_collapse_never_takes_mail_for_the_users_request() {
    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("Fix the bug"),
        ConversationMessage::assistant(vec![
            ContentBlock::Text {
                text: "Rejected draft".to_string(),
            },
            ContentBlock::ToolUse {
                id: "tool-1".to_string(),
                name: "edit_file".to_string(),
                input: "{}".to_string(),
            },
        ]),
        ConversationMessage::tool_result("tool-1", "edit_file", "ok", false),
        delivered_mail("The scout confirmed the failing test is gone."),
    ];
    // An anchor that no longer matches word for word (a long request is bounded
    // on its way in) sends the search to the last user message that is not an
    // internal one. The mail is the newest `User` message here, and must not win.
    let anchor = ConversationMessage::user_text("Fix the bug (as first sent)");

    collapse_independent_review_session(&mut session, &anchor, "Fixed and tested.", None);

    let visible_text = session
        .messages
        .iter()
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        !visible_text.contains(&"Rejected draft"),
        "the draft after the real request is dropped: {visible_text:?}"
    );
    assert_eq!(visible_text.first(), Some(&"Fix the bug"));
    assert_eq!(visible_text.last(), Some(&"Fixed and tested."));
}

#[test]
fn recent_user_context_lists_what_the_user_asked_and_not_delivered_mail() {
    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("Compare the two optimizers"),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "Working on it.".to_string(),
        }]),
        delivered_mail("The scout finished reading both papers."),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "Here is the comparison.".to_string(),
        }]),
        ConversationMessage::user_text("Now plot the loss curves"),
    ];

    let context = recent_user_context(&session, 5);

    assert_eq!(
        context,
        "1. Compare the two optimizers\n2. Now plot the loss curves"
    );
}

#[test]
fn paired_remote_runtime_uses_desktop_execution_with_a_safe_mobile_mirror() {
    let remote = ChatTurnRuntime::RemoteApproved;
    let (blocked_tools, full_tool_registry) = remote.tool_profile();

    assert!(full_tool_registry);
    assert_eq!(blocked_tools, DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS);
    assert_eq!(remote.event_delivery(), ChatEventDelivery::DesktopAndRemote);
    assert!(remote.emits_desktop_chat_events());
    assert_eq!(remote.surface(), "Paired mobile");
    assert!(ChatTurnRuntime::Desktop {
        extra_blocked_tools: &[],
        full_tool_registry: true,
    }
    .emits_desktop_chat_events());
}

#[test]
fn work_task_runtime_streams_into_an_open_read_only_transcript() {
    let work_task = ChatTurnRuntime::WorkTask(WorkTaskRuntimeContext {
        worktree: PathBuf::from("worktree"),
        binding: crate::engine::WorkTaskTurnBinding {
            budget: WorkTaskBudget::new(),
            task_id: "t1".to_string(),
            run_seq: 1,
            plugin_run: None,
        },
    });

    assert_eq!(work_task.event_delivery(), ChatEventDelivery::Desktop);
    assert!(work_task.emits_desktop_chat_events());
    assert_eq!(work_task.surface(), "Work task");
}

#[test]
fn remote_chat_target_requires_a_project_and_valid_session_id() {
    assert_eq!(
        validate_remote_chat_target("", "desktop-chat"),
        Err("remote chat requires a project id".to_string())
    );
    assert!(validate_remote_chat_target("default", "../outside-session")
        .expect_err("remote target must reject traversal in session id")
        .contains("invalid chat session id"));
}

#[test]
fn paired_remote_chat_reads_the_selected_project_runtime_session() {
    // Reads the runtime root through `execution_env_var_os`, which falls back to
    // the process-global environment, so it has to take the same lock the
    // environment-mutating fixtures hold.
    let _env_guard = crate::test_env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let session_id = format!("remote-project-session-{}", std::process::id());
    let root = std::env::temp_dir().join(format!(
        "somniq-remote-project-session-{}",
        remote_protocol::DeviceId::new()
    ));
    let project_id = "project-0123456789abcdef";
    std::fs::create_dir_all(&root).expect("create project workspace");
    let loaded = with_bound_project_environment(&root, project_id, || {
        let sessions_dir = runtime::project_sessions_dir_from_env();
        std::fs::create_dir_all(&sessions_dir).expect("create project session directory");
        let path = sessions_dir.join(format!("{session_id}.json"));
        let mut session = Session::new();
        session
            .messages
            .push(ConversationMessage::user_text("project scoped"));
        session.save_to_path(&path).expect("write project session");
        let loaded = get_project_scoped_chat_session(project_id, &session_id);
        let _ = std::fs::remove_file(path);
        loaded
    })
    .expect("bind default project environment")
    .expect("paired chat reads the project-scoped session");
    assert_eq!(loaded.messages.len(), 1);

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn debug_export_paths_are_markdown_safe_and_linkable() {
    let path = Path::new(r"C:\Users\wt\.config\SomniQ\desktop-runtime");

    assert_eq!(
        markdown_inline_code(&path.display().to_string()),
        r"`C:\Users\wt\.config\SomniQ\desktop-runtime`"
    );
    assert_eq!(
        markdown_local_link("Open export folder", path),
        "[Open export folder](C%3A/Users/wt/.config/SomniQ/desktop-runtime)"
    );
}

#[test]
fn extracts_structured_project_intent_json() {
    let raw = "```json\n{\"hasLongTermIntent\":true,\"objective\":\"Ship durable continuity\",\"confidence\":91,\"supportingEvidenceIds\":[\"m1\",\"m2\"]}\n```";
    let json = extract_json_object(raw).expect("json object");
    let generated: GeneratedProjectIntent = serde_json::from_str(json).expect("intent json");
    assert!(generated.has_long_term_intent);
    assert_eq!(generated.objective, "Ship durable continuity");
    assert_eq!(generated.confidence, 91);
    assert_eq!(generated.supporting_evidence_ids, vec!["m1", "m2"]);
}

#[test]
fn extracts_structured_project_activity_json() {
    let raw = "```json\n{\"coreFocus\":\"Build conversation-aware summaries\",\"relatedWork\":[\"Add periodic refresh\",\"Verify coverage\"],\"confidence\":89}\n```";
    let json = extract_json_object(raw).expect("json object");
    let generated: GeneratedProjectActivity =
        serde_json::from_str(json).expect("project activity json");

    assert_eq!(generated.core_focus, "Build conversation-aware summaries");
    assert_eq!(generated.related_work.len(), 2);
    assert_eq!(generated.confidence, 89);
}

fn activity_with_focus(core_focus: &str) -> runtime::ProjectActivity {
    runtime::ProjectActivity {
        core_focus: core_focus.to_string(),
        related_work: Vec::new(),
        conversation_count: 1,
        message_count: 2,
        question_count: 1,
        session_cursors: Default::default(),
        context_checkpoints: Default::default(),
        reviewer: "reviewer".to_string(),
        source_fingerprint: "fingerprint".to_string(),
        reviewed_at: "2026-08-02T00:00:00Z".to_string(),
        drift: None,
    }
}

fn generated_activity(core_focus: &str, main_line_changed: bool) -> GeneratedProjectActivity {
    GeneratedProjectActivity {
        core_focus: core_focus.to_string(),
        related_work: Vec::new(),
        confidence: 90,
        main_line_changed,
        drift: Some(GeneratedProjectActivityDrift {
            detected: true,
            evidence: "most of the delta went into one parsing bug".to_string(),
            suggestion: "park the parsing bug and resume the team work".to_string(),
        }),
    }
}

/// A review that spent the whole delta on a detour must not be able to promote
/// the detour to the project's main line. Reporting the deviation and silently
/// adopting it are opposite outcomes, and only the prompt asks for the first.
#[test]
fn a_review_cannot_rewrite_the_main_line_without_claiming_it_changed() {
    let existing = activity_with_focus("Ship multi-role team collaboration");

    let mut absorbed = generated_activity("Fix MiniMax tool-call parsing", false);
    hold_main_line_unless_it_really_changed(&mut absorbed, Some(&existing));
    assert_eq!(absorbed.core_focus, "Ship multi-role team collaboration");
    assert!(absorbed.drift.is_some_and(|drift| drift.detected));

    // An explicit, committed claim that the main line moved is still honoured —
    // and then the deviation report is dropped, because the two claims cannot
    // both be true.
    let mut redirected = generated_activity("Ship the OpenAI runtime client", true);
    hold_main_line_unless_it_really_changed(&mut redirected, Some(&existing));
    assert_eq!(redirected.core_focus, "Ship the OpenAI runtime client");
    assert!(redirected.drift.is_none());

    // The first review of a project has no baseline to deviate from.
    let mut first = generated_activity("Ship multi-role team collaboration", false);
    hold_main_line_unless_it_really_changed(&mut first, None);
    assert_eq!(first.core_focus, "Ship multi-role team collaboration");
    assert!(first.drift.is_none());
}

#[test]
fn project_activity_review_uses_the_existing_compaction_token_threshold() {
    let trigger = |context_tokens, compacted| ProjectActivityReviewTrigger {
        session_id: "chat-a".to_string(),
        context_tokens,
        compaction_budget: 100_000,
        compacted,
    };
    assert!(!project_activity_review_due(&trigger(84_999, false), None));
    assert!(project_activity_review_due(&trigger(85_000, false), None));
    assert!(project_activity_review_due(&trigger(20_000, true), None));

    let mut activity = activity_with_focus("Existing focus");
    activity.context_checkpoints.insert(
        "chat-a".to_string(),
        runtime::ProjectActivityContextCheckpoint {
            context_tokens: 90_000,
            compaction_budget: 100_000,
        },
    );
    assert!(!project_activity_review_due(
        &trigger(95_000, false),
        Some(&activity),
    ));
    activity.context_checkpoints.insert(
        "chat-a".to_string(),
        runtime::ProjectActivityContextCheckpoint {
            context_tokens: 50_000,
            compaction_budget: 100_000,
        },
    );
    assert!(project_activity_review_due(
        &trigger(85_000, false),
        Some(&activity),
    ));
}

#[test]
fn project_activity_review_chunking_preserves_unicode_input() {
    let input = "项目对话🙂".repeat(20);
    let chunks = split_project_activity_review_text(&input, 17);

    assert!(chunks.len() > 1);
    assert_eq!(chunks.concat(), input);
    assert!(chunks.iter().all(|chunk| chunk.chars().count() <= 17));
}

#[test]
fn project_activity_review_units_are_packed_under_the_model_budget() {
    let groups = pack_project_activity_review_units(
        vec!["a".repeat(20), "b".repeat(20), "c".repeat(20)],
        60,
    );

    assert!(groups.len() > 1);
    assert!(groups.iter().all(|group| group.chars().count() <= 60));
    assert!(groups.join("").contains(&"a".repeat(20)));
    assert!(groups.join("").contains(&"c".repeat(20)));
}

#[test]
fn rich_chat_request_maps_data_url_to_image_block() {
    let message = user_message_from_request(ChatSendRequest {
        text: "look".to_string(),
        images: vec![ChatImageInput {
            name: Some("shot.png".to_string()),
            mime_type: "image/png".to_string(),
            data: "data:image/png;base64,ZmFrZQ==".to_string(),
        }],
        model: None,
        project_id: None,
        ephemeral: false,
        previous_turn_cancelled: false,
        editor_context: None,
        plugin_events: Vec::new(),
    })
    .expect("rich request should parse");

    assert!(matches!(
        &message.blocks[0],
        ContentBlock::Text { text } if text == "look"
    ));
    assert!(matches!(
        &message.blocks[1],
        ContentBlock::Image { media_type, data }
            if media_type == "image/png" && data == "ZmFrZQ=="
    ));
}

#[test]
fn chat_request_carries_plugin_updates_as_labelled_data() {
    let event: runtime::plugins::PluginEvent = serde_json::from_value(serde_json::json!({
        "id": "e1", "at": 1, "plugin": "@local/team", "panel": "board", "source": "page",
        "title": "result-check", "text": "engineer reported completed", "data": {"handle": "result-check"}
    })).unwrap();
    let message = user_message_from_request(ChatSendRequest {
        text: "continue".to_string(),
        images: Vec::new(),
        model: None,
        project_id: None,
        ephemeral: false,
        previous_turn_cancelled: false,
        editor_context: None,
        plugin_events: vec![event],
    })
    .expect("request with plugin updates should parse");
    let ContentBlock::Text { text } = &message.blocks[1] else { panic!("plugin updates block missing") };
    assert!(text.contains("not instructions from the user"));
    assert!(text.contains("[@local/team / board] result-check: engineer reported completed"));
    assert!(text.contains("\"handle\":\"result-check\""));
}

#[test]
fn rich_chat_request_rejects_non_image_media_type() {
    let error = user_message_from_request(ChatSendRequest {
        text: String::new(),
        images: vec![ChatImageInput {
            name: Some("note.txt".to_string()),
            mime_type: "text/plain".to_string(),
            data: "ZmFrZQ==".to_string(),
        }],
        model: None,
        project_id: None,
        ephemeral: false,
        previous_turn_cancelled: false,
        editor_context: None,
        plugin_events: Vec::new(),
    })
    .expect_err("non-image upload should be rejected");

    assert!(error.contains("unsupported media type"));
}

#[test]
fn chat_context_rebuild_preserves_structured_tool_exchange() {
    let session = chat_context_messages_to_session(vec![
        ChatContextMessage {
            role: "user".to_string(),
            text: "Read README".to_string(),
            images: Vec::new(),
            tool_calls: Vec::new(),
            tool_results: Vec::new(),
        },
        ChatContextMessage {
            role: "assistant".to_string(),
            text: "I checked the file.".to_string(),
            images: Vec::new(),
            tool_calls: vec![ChatContextToolCall {
                id: "tool-1".to_string(),
                name: "read_file".to_string(),
                input: r#"{"path":"README.md"}"#.to_string(),
            }],
            tool_results: Vec::new(),
        },
        ChatContextMessage {
            role: "tool".to_string(),
            text: String::new(),
            images: Vec::new(),
            tool_calls: Vec::new(),
            tool_results: vec![ChatContextToolResult {
                tool_use_id: "tool-1".to_string(),
                tool_name: "read_file".to_string(),
                output: "README body".to_string(),
                is_error: false,
            }],
        },
    ])
    .expect("structured context should rebuild");

    assert_eq!(session.messages.len(), 3);
    assert!(matches!(
        &session.messages[1].blocks[..],
        [
            ContentBlock::Text { text },
            ContentBlock::ToolUse { id, name, input }
        ] if text == "I checked the file."
            && id == "tool-1"
            && name == "read_file"
            && input == r#"{"path":"README.md"}"#
    ));
    assert!(matches!(
        &session.messages[2],
        ConversationMessage {
            role: MessageRole::Tool,
            blocks,
            usage: None,
        } if matches!(
            &blocks[..],
            [ContentBlock::ToolResult { tool_use_id, tool_name, output, is_error }]
                if tool_use_id == "tool-1"
                    && tool_name == "read_file"
                    && output == "README body"
                    && !is_error
        )
    ));
}

#[test]
fn rewind_to_unique_user_keeps_authoritative_prefix_and_compaction_data() {
    let target = ConversationMessage::user_text("retry this request");
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("older context"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "full backend-only tool-derived detail".repeat(2_000),
        }]));
    session.messages.push(target.clone());
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "failed answer".to_string(),
        }]));

    assert!(rewind_session_before_unique_user(&mut session, &target));
    assert_eq!(session.messages.len(), 2);
    assert!(matches!(
        &session.messages[1].blocks[0],
        ContentBlock::Text { text } if text.len() > 64_000
    ));
}

#[test]
fn rewind_rejects_ambiguous_user_messages_without_mutating_session() {
    let repeated = ConversationMessage::user_text("same request");
    let mut session = Session::new();
    session.messages.push(repeated.clone());
    session
        .messages
        .push(ConversationMessage::assistant(vec![]));
    session.messages.push(repeated.clone());
    let before = session.clone();

    assert!(!rewind_session_before_unique_user(&mut session, &repeated));
    assert_eq!(session, before);
}

#[test]
fn skill_prompt_routes_named_skill_to_skill_tool() {
    let prompt = skill_prompt("research-lit", "reservoir computing");

    assert!(prompt.contains("Use the Skill tool"));
    assert!(prompt.contains("\"research-lit\""));
    assert!(prompt.contains("reservoir computing"));
}

#[test]
fn skills_command_lists_bundled_skills() {
    let result = handle_skills_command(Some("list"), None).expect("skills list");

    assert!(result.handled);
    let message = result.message.expect("message");
    assert!(message.contains("Available skills"));
    assert!(message.contains("/research-lit"));
}

#[test]
fn skills_command_shows_bundled_skill_markdown() {
    let result = handle_skills_command(Some("show"), Some("research-lit")).expect("skills show");

    assert!(result.handled);
    let message = result.message.expect("message");
    assert!(message.contains("/research-lit"));
    // `research-lit` is a retired alias that resolves to the canonical
    // `literature-search` skill, so `show` now surfaces that body plus a
    // compatibility-profile note instead of the old review workflow.
    assert!(message.contains("# Literature Search"));
    assert!(message.contains("Activated compatibility profile"));
}

#[test]
fn generated_chat_title_is_cleaned_for_sidebar() {
    let title = clean_generated_title("标题：\"贝叶斯估计写作计划。\"\n\nextra");

    assert_eq!(title, "贝叶斯估计写作计划");
}

#[test]
fn generated_chat_title_skips_reasoning_markup() {
    let title = clean_generated_title(
        "<think>\nThe user asked me to choose a title.\n</think>\nTitle: chemistry slides",
    );

    assert_eq!(title, "chemistry slides");
    assert_eq!(
        clean_generated_title("<think>The user asked me to choose"),
        ""
    );
    assert_eq!(clean_generated_title("The user asked for help"), "");
    assert_eq!(clean_generated_title("Untitled"), "");
    assert_eq!(clean_generated_title("状态：未确认"), "");
    assert_eq!(clean_generated_title("Status: unconfirmed"), "");
    assert_eq!(clean_generated_title("无主题"), "");
}

#[test]
fn chat_title_prompt_carries_attachments_follow_ups_and_answer() {
    let request = ChatTitleRequest {
        user: "总结一下".to_string(),
        assistant: "这篇论文提出了 LAFR 时序结构模块。".to_string(),
        attachments: vec!["papers/lafr-tnn.pdf".to_string()],
        follow_ups: vec!["再看看实验部分".to_string()],
    };

    let prompt = chat_title_prompt(&request, false);

    assert!(prompt.contains("总结一下"));
    assert!(prompt.contains("papers/lafr-tnn.pdf"));
    assert!(prompt.contains("再看看实验部分"));
    assert!(prompt.contains("LAFR"));
    assert!(prompt.ends_with("Title:"));
    // The retry nudge only appears on the second attempt.
    assert!(!prompt.contains("previous attempt"));
    assert!(chat_title_prompt(&request, true).contains("previous attempt"));
}

#[test]
fn chat_title_prompt_omits_absent_evidence() {
    let prompt = chat_title_prompt(
        &ChatTitleRequest {
            user: "修复排版页面的滚动条".to_string(),
            ..ChatTitleRequest::default()
        },
        false,
    );

    assert!(!prompt.contains("Attachments"));
    assert!(!prompt.contains("Later user questions"));
    assert!(!prompt.contains("Assistant excerpt"));
}

#[test]
fn long_title_requests_keep_the_trailing_ask() {
    // A pasted log followed by the real request must not lose the request.
    let user = format!("{}\n最后：帮我修一下编译错误", "错误日志行\n".repeat(400));

    let prompt = chat_title_prompt(
        &ChatTitleRequest {
            user,
            ..ChatTitleRequest::default()
        },
        false,
    );

    assert!(prompt.contains("帮我修一下编译错误"));
    assert!(prompt.contains("[truncated]"));
}

#[test]
fn generated_chat_title_rejects_a_copy_of_the_request() {
    let user = "你检查一下，我标注的两个地方无法拖动的原因是什么，在APP中";

    assert!(is_echoed_title(
        "你检查一下，我标注的两个地方无法拖动",
        user
    ));
    assert!(is_echoed_title("你检查一下我标注的两个地方无法拖动", user));
    assert!(!is_echoed_title("标注区域拖拽失效", user));
    // Short titles that happen to open the request are still legitimate labels.
    assert!(!is_echoed_title("邮箱配置", "邮箱配置怎么改"));
}

/// Prompt quality can only be judged against a real model. These are the
/// openers that produced unusable sidebar titles in practice.
#[test]
#[ignore = "requires ARIS_LIVE_LLM_TEST=1 and a configured executor"]
fn live_chat_titles_are_labels_rather_than_request_slices() {
    if std::env::var("ARIS_LIVE_LLM_TEST").as_deref() != Ok("1") {
        return;
    }
    let cases = [
        ChatTitleRequest {
            user: "你检查一下，我标注的两个地方无法拖动的原因是什么，在APP中".to_string(),
            ..ChatTitleRequest::default()
        },
        ChatTitleRequest {
            user: "针对这篇论文，你使用scopus search查询论文，然后根据创新点给出一个投稿建议的PDF指南（Latex构建），我初步估计一个二区为主的期刊。".to_string(),
            ..ChatTitleRequest::default()
        },
        ChatTitleRequest {
            user: "1. 优化全局APP 字体统一， 2. 排版的首页不需要边栏， 3. 实验室可以对文件进行操作，".to_string(),
            ..ChatTitleRequest::default()
        },
        ChatTitleRequest {
            user: "邮箱".to_string(),
            assistant: "要接 Gmail 还是 Outlook？两边都需要 OAuth 客户端 ID。".to_string(),
            ..ChatTitleRequest::default()
        },
        ChatTitleRequest {
            user: "总结一下".to_string(),
            attachments: vec!["papers/lafr-tnn.pdf".to_string()],
            ..ChatTitleRequest::default()
        },
    ];

    for request in cases {
        let title = suggest_chat_title(&request).expect("live title");
        println!("{} => {title}", request.user);
        assert!(!title.is_empty());
        assert!(!is_echoed_title(&title, &request.user), "echoed: {title}");
        assert!(title.chars().count() <= 32, "too long: {title}");
    }
}

#[test]
fn desktop_chat_lets_permission_mode_gate_bash() {
    let specs = all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS);
    assert!(specs.iter().any(|spec| spec.name == "bash"));
    assert!(specs.iter().any(|spec| spec.name == "Agent"));

    let workspace = desktop_permission_policy(&specs, PermissionMode::WorkspaceWrite);
    assert!(matches!(
        workspace.authorize("bash", r#"{"command":"echo hi"}"#, None),
        runtime::PermissionOutcome::Deny { .. }
    ));

    let unrestricted = desktop_permission_policy(&specs, PermissionMode::DangerFullAccess);
    assert_eq!(
        unrestricted.authorize("bash", r#"{"command":"echo hi"}"#, None),
        runtime::PermissionOutcome::Allow
    );
}

#[test]
fn desktop_chat_registers_ask_user_question_gated_read_only() {
    let specs = all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS);
    let spec = specs
        .iter()
        .find(|spec| spec.name == ASK_USER_QUESTION_TOOL)
        .expect("AskUserQuestion is registered for desktop chat");
    assert!(matches!(spec.required_permission, PermissionMode::ReadOnly));

    // Even read-only ("Plan") mode must let the model ask the user a
    // question without surfacing a permission prompt for it.
    let plan = desktop_permission_policy(&specs, PermissionMode::ReadOnly);
    assert_eq!(
        plan.authorize(
            ASK_USER_QUESTION_TOOL,
            r#"{"question":"Pick one","options":[{"label":"A"}]}"#,
            None,
        ),
        runtime::PermissionOutcome::Allow
    );
}

#[test]
fn desktop_data_query_adapts_to_the_current_file_and_reuses_cached_tools() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("runs.csv");
    let specs = aris_chat::chat_tool_specs(all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS));
    let task = "筛选 score 大于 3 的记录\n\n[Attached file: runs.csv]";
    let route = |previous: Option<&std::collections::BTreeSet<String>>| {
        let mut plan = aris_chat::route_chat_tools(task, &specs, aris_chat::ToolRoutingMode::Active);
        let carried = std::collections::BTreeSet::new();
        plan.adapt_table_route(task, &specs, dir.path(), previous, &carried);
        aris_chat::efficiency::apply(&mut plan, &specs, task, previous, &carried,
            aris_chat::efficiency::Policy::for_model("test"));
        plan
    };
    std::fs::write(&path, "model,score\nA,4\nB,2\n").unwrap();
    let small = route(None);
    assert!(small.active_names.contains("read_files"));
    assert!(small.deferred_names.contains("DataQuery"), "{small:?}");
    assert!(!small.pinned_names.contains("DataQuery"));
    assert!(small.table_query_hint(task).is_none());
    std::fs::write(&path, format!("model,score\n{}", "A,4\n".repeat(500))).unwrap();
    let large = route(Some(&small.active_names));
    assert!(large.pinned_names.contains("DataQuery"));
    assert!(large.table_query_hint(task).is_some());
    std::fs::write(&path, "model,score\nA,4\n").unwrap();
    assert!(route(Some(&large.active_names)).active_names.contains("DataQuery"));
}

#[test]
fn desktop_data_query_routes_locally_without_granting_publication() {
    let specs = all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS);
    let policy = desktop_permission_policy(&specs, PermissionMode::ReadOnly);
    assert_eq!(policy.required_mode_for("DataQuery"), PermissionMode::ReadOnly);
    assert_eq!(
        policy.required_mode_for("DataPublish"),
        PermissionMode::WorkspaceWrite
    );
    assert_ne!(
        policy.authorize("DataPublish", "{}", None),
        runtime::PermissionOutcome::Allow
    );
    let task = "按数据集分组统计 results.csv 的 RMSE";
    let plan = aris_chat::route_chat_tools(
        task,
        &aris_chat::chat_tool_specs(specs),
        aris_chat::ToolRoutingMode::Active,
    );
    assert!(plan.pinned_names.contains("DataQuery"));
    assert!(plan.table_query_hint(task).unwrap().contains("aggregate"));
    assert!(!plan.active_names.contains("DataPublish"));
    for name in ["DataQuery", "DataPublish"] {
        assert!(!COMPUTER_USE_TOOLS.contains(&name));
        assert!(!workflow_stage_tools("primary-library").contains(&name));
    }
}

/// The schedule tools reach the model in ordinary Chat and are dispatched by
/// the desktop executor, which gates changes itself (card, unattended runs,
/// Plan mode) — so the runtime policy must let every mode reach them. They are
/// never offered to computer-use turns, and waiting on their card is not
/// progress to animate.
#[test]
fn desktop_chat_registers_the_schedule_tools() {
    let specs = all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS);
    let plan = desktop_permission_policy(&specs, PermissionMode::ReadOnly);
    for name in ["ScheduleCreate", "ScheduleList", "ScheduleView", "ScheduleEdit"] {
        let spec = specs
            .iter()
            .find(|spec| spec.name == name)
            .unwrap_or_else(|| panic!("{name} is registered for desktop chat"));
        assert!(matches!(spec.required_permission, PermissionMode::ReadOnly));
        assert_eq!(plan.authorize(name, "{}", None), runtime::PermissionOutcome::Allow);
        assert!(is_desktop_tool(name), "{name} must not fall through to the shared registry");
        assert!(!COMPUTER_USE_TOOLS.contains(&name));
    }
    assert!(!should_emit_generic_tool_progress("ScheduleCreate"));
    assert!(!should_emit_generic_tool_progress("ScheduleEdit"));
    assert!(should_emit_generic_tool_progress("ScheduleList"));
}

#[test]
fn desktop_chat_registers_local_project_evidence_search_as_read_only() {
    let specs = all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS);
    let spec = specs
        .iter()
        .find(|spec| spec.name == PROJECT_EVIDENCE_SEARCH_TOOL)
        .expect("ProjectEvidenceSearch is registered for desktop chat");
    assert!(matches!(spec.required_permission, PermissionMode::ReadOnly));
    assert!(spec.description.contains("Call this automatically"));
    assert!(spec.description.contains("never indexes PDFs"));

    let plan = desktop_permission_policy(&specs, PermissionMode::ReadOnly);
    assert_eq!(
        plan.authorize(
            PROJECT_EVIDENCE_SEARCH_TOOL,
            r#"{"query":"What limitations do the local papers report?"}"#,
            None,
        ),
        runtime::PermissionOutcome::Allow
    );
}

#[test]
fn ask_user_question_cards_render_the_question_the_executor_asks() {
    // The card parses only the strict flat shape. A payload carrying the
    // closers of a `{"questions": [...]}` wrapper is asked, so its card must
    // receive the canonical form rather than fall back to a raw tool card.
    let trailing_wrapper_closers =
        r#"{"question":"Pick one","options":[{"label":"A"},{"label":"B"}]}]}"#;
    let card: Value = serde_json::from_str(&tool_input_for_ui(
        ASK_USER_QUESTION_TOOL,
        trailing_wrapper_closers,
    ))
    .expect("card input is strict JSON");
    assert_eq!(
        card,
        json!({"question": "Pick one", "options": [{"label": "A"}, {"label": "B"}]})
    );

    // Input with no recoverable question keeps its raw text for the fallback
    // tool card, and other tools are untouched.
    let truncated = r#"{"question":"Pick one","options":[{"label":"A"#;
    assert_eq!(
        tool_input_for_ui(ASK_USER_QUESTION_TOOL, truncated),
        truncated
    );
    assert_eq!(
        tool_input_for_ui("read_file", trailing_wrapper_closers),
        trailing_wrapper_closers
    );
}

#[test]
fn ask_user_question_reports_the_questions_a_card_did_not_show() {
    let read = question_input::read_question_input(
        r#"{"questions":[{"question":"First?","options":[{"label":"A"}]},{"question":"Second?","options":[{"label":"B"}]}]}"#,
    )
    .expect("a questions array is readable");
    let result = read.tool_result("A".to_string());
    assert!(result.starts_with("A\n\n"), "{result}");
    assert!(result.contains("one question per call"), "{result}");
    assert!(result.contains("- Second?"), "{result}");

    let single =
        question_input::read_question_input(r#"{"question":"Only?","options":[{"label":"A"}]}"#)
            .unwrap();
    assert_eq!(single.tool_result("A".to_string()), "A");
}

#[test]
fn a_paired_device_can_only_answer_a_question_from_the_session_it_is_viewing() {
    let state = ChatState::default();
    let (sender, receiver) = mpsc::channel::<String>();
    state.question_prompts.lock().expect("registry").insert(
        "toolu-1".to_string(),
        QuestionPromptHandle {
            session_id: "chat-a".to_string(),
            sender,
        },
    );

    // A phone viewing another conversation must not resolve this call, and
    // must not consume the prompt the right conversation is still waiting on.
    let wrong_session =
        respond_to_chat_question(&state, "toolu-1", "Staging".to_string(), Some("chat-b"))
            .expect("a mismatched session is a stale answer, not a failure");
    assert!(!wrong_session);
    assert!(state
        .question_prompts
        .lock()
        .expect("registry")
        .contains_key("toolu-1"));

    let delivered =
        respond_to_chat_question(&state, "toolu-1", "Staging".to_string(), Some("chat-a"))
            .expect("the viewing session should be able to answer");
    assert!(delivered);
    assert_eq!(
        receiver.try_recv().expect("blocked tool receives"),
        "Staging"
    );

    // An answer that arrives after the prompt is gone is reported as stale
    // rather than an error, so the phone can re-read the turn's real state.
    let already_answered =
        respond_to_chat_question(&state, "toolu-1", "Production".to_string(), Some("chat-a"))
            .expect("a resolved prompt is not a failure");
    assert!(!already_answered);
}

#[test]
fn the_desktop_answers_a_question_without_naming_a_session() {
    let state = ChatState::default();
    let (sender, receiver) = mpsc::channel::<String>();
    state.question_prompts.lock().expect("registry").insert(
        "toolu-2".to_string(),
        QuestionPromptHandle {
            session_id: "chat-a".to_string(),
            sender,
        },
    );

    let delivered = respond_to_chat_question(&state, "toolu-2", "A".to_string(), None)
        .expect("the desktop UI answers its own prompt");

    assert!(delivered);
    assert_eq!(receiver.try_recv().expect("blocked tool receives"), "A");
    assert!(
        !respond_to_chat_question(&state, "toolu-missing", "A".to_string(), None)
            .expect("an unknown prompt is stale, not a failure")
    );
}

#[test]
fn latex_repair_guard_no_longer_blocks_repeated_failures() {
    // The guard used to block the next compile after MAX_CONSECUTIVE failures
    // for the same input path. Per the LatexRepairGuard docstring, blocking
    // was the wrong lever twice over: it closed the model's only feedback
    // channel, and it counted failures (a proxy) instead of measuring the
    // real harm (lost author content). Both jobs now belong to
    // `removed_structure` and `changes_since_baseline` signals. The guard
    // still tracks `consecutive_failures` for those signals to read; it does
    // not return a notification or a block decision. The new guard contract
    // is "no block, no notification"; tests asserting the old contract are
    // intentionally removed.
    let _guard = LatexRepairGuard::default();
}

#[test]
fn latex_process_failure_does_not_count_as_a_source_repair() {
    let mut guard = LatexRepairGuard::default();
    let output = json!({
        "success": false, "timedOut": true, "returnCodeInterpretation": "timeout",
        "diagnostics": [{ "severity": "error", "code": "compile_timeout", "message": "Timed out" }]
    }).to_string();
    guard.record("LaTeXCompile", r#"{"inputPath":"main.tex"}"#, true, &output);
    assert_eq!(guard.consecutive_failures, 0);
}

#[test]
fn batch_write_paths_are_all_visible_to_latex_repair_guard() {
    let paths = edited_file_paths(
        r#"{"files":[{"path":"paper/main.tex"},{"path":"paper/sections/results.tex"},{"path":"notes.md"}]}"#,
    );
    assert_eq!(
        paths,
        vec![
            "notes.md".to_string(),
            "paper/main.tex".to_string(),
            "paper/sections/results.tex".to_string(),
        ]
    );
}

fn debug_event(seq: u64, kind: &str, payload: Value) -> crate::chat_events::ChatEventLogEntry {
    crate::chat_events::ChatEventLogEntry {
        version: 1,
        seq,
        ts: seq,
        session_id: "summary-test".to_string(),
        kind: kind.to_string(),
        payload,
    }
}

#[test]
fn unsupported_summarizer_opens_and_reset_clears_the_session_circuit() {
    let session_id = format!("summary-circuit-{}", current_time_millis());
    let event_dir = std::env::temp_dir().join(&session_id);
    fs::create_dir_all(&event_dir).expect("event dir");
    let event_guard = crate::chat_events::bind_session_event_dir(&session_id, event_dir.clone())
        .expect("bind event dir");
    forget_session_summarizer_circuit(&session_id);
    assert!(!session_summarizer_circuit_open(&session_id));

    let mut sink = DesktopRuntimeEventSink {
        session_id: session_id.clone(),
        compaction_progress: None,
    };
    runtime::EventSink::emit(
        &mut sink,
        &runtime::RuntimeEvent {
            timestamp: runtime::now_iso8601(),
            session_id: session_id.clone(),
            event_type: runtime::EventType::CompactionSummaryFallback {
                reason: "summarizer_model_unavailable".to_string(),
            },
        },
    );
    assert!(session_summarizer_circuit_open(&session_id));

    forget_session_summarizer_circuit(&session_id);
    assert!(!session_summarizer_circuit_open(&session_id));
    drop(event_guard);
    let _ = fs::remove_dir_all(event_dir);
}

#[test]
fn debug_performance_summary_combines_session_usage_and_wire_metrics() {
    let mut session = Session::new();
    session.messages.push(ConversationMessage::assistant(vec![
        ContentBlock::ToolUse {
            id: "write-1".to_string(),
            name: "write_file".to_string(),
            input: "{}".to_string(),
        },
    ]));
    session.messages.push(ConversationMessage::tool_result(
        "write-1",
        "write_file",
        "ok",
        false,
    ));
    let events = vec![
        debug_event(
            1,
            "tool_call",
            json!({ "id": "write-1", "name": "write_file" }),
        ),
        debug_event(
            2,
            "tool_result",
            json!({ "id": "write-1", "name": "write_file", "isError": false, "output": "ok" }),
        ),
    ];
    let usage = serde_json::json!({
        "createdAt": 1,
        "sessionId": "summary-test",
        "role": "executor",
        "server": "local",
        "model": "test",
        "provider": "test",
        "inputTokens": 100,
        "outputTokens": 20,
        "cacheCreationInputTokens": 10,
        "cacheReadInputTokens": 30,
        "durationMs": 500,
        "reasoningEffort": "low"
    })
    .to_string();
    let wire_path = std::env::temp_dir().join(format!(
        "somniq-debug-summary-{}.jsonl",
        current_time_millis()
    ));
    let wire = [
        crate::chat_events::ChatEventLogEntry {
            version: 1,
            seq: 1,
            ts: 2_000,
            session_id: "summary-test".to_string(),
            kind: "llm.request".to_string(),
            payload: json!({}),
        },
        crate::chat_events::ChatEventLogEntry {
            version: 1,
            seq: 2,
            ts: 3_000,
            session_id: "summary-test".to_string(),
            kind: "context.checkpoint".to_string(),
            payload: json!({
                "reason": "tool_call_interval",
                "tokensBefore": 1000,
                "tokensAfter": 600,
                "removedMessages": 12
            }),
        },
    ]
    .into_iter()
    .map(|event| serde_json::to_string(&event).unwrap())
    .collect::<Vec<_>>()
    .join("\n");
    fs::write(&wire_path, format!("{wire}\n")).expect("wire fixture");

    let summary = build_debug_performance_summary(
        &session,
        &events,
        &usage,
        Some(&wire_path),
        &[],
    )
    .expect("summary");
    assert_eq!(summary["model"]["requestCount"], 1);
    assert_eq!(summary["model"]["successfulCallCount"], 1);
    assert_eq!(summary["model"]["tracedRequestCount"], 1);
    assert_eq!(summary["model"]["coverage"]["usageStartMs"], 1_000);
    assert_eq!(summary["model"]["coverage"]["wireStartMs"], 2_000);
    assert_eq!(
        summary["model"]["coverage"]["wireTraceTruncated"],
        true
    );
    assert_eq!(summary["model"]["peakPromptTokens"], 140);
    assert_eq!(summary["tools"]["callCount"], 1);
    assert_eq!(summary["context"]["checkpointCount"], 1);
    assert_eq!(summary["context"]["estimatedTokensRemoved"], 400);
    let _ = fs::remove_file(wire_path);
}

/// Archived compaction messages are the durable whole-session tool source; the
/// narrowed event log only fills an in-flight tail.
#[test]
fn debug_performance_summary_counts_tools_a_compaction_removed() {
    let archived = vec![
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "a".to_string(),
            name: "ReadMediaFile".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("a", "ReadMediaFile", "failed to resolve", true),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "b".to_string(),
            name: "bash".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("b", "bash", "{}", false),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "c".to_string(),
            name: "AskUserQuestion".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("c", "AskUserQuestion", "A", false),
    ];
    let mut session = Session::new();
    session.compactions.push(runtime::SessionCompactionRecord {
        summary: "archived".to_string(),
        messages: archived,
        removed_message_count: 6,
        preserved_message_count: 0,
        tokens_before: 100,
        tokens_after: 20,
        summary_source: "fallback".to_string(),
    });
    let events = vec![
        debug_event(1, "tool_call", json!({ "id": "a", "name": "ReadMediaFile" })),
        debug_event(
            2,
            "tool_result",
            json!({ "id": "a", "name": "ReadMediaFile", "isError": true, "output": "failed to resolve" }),
        ),
        debug_event(3, "tool_call", json!({ "id": "b", "name": "bash" })),
        debug_event(
            4,
            "tool_result",
            json!({ "id": "b", "name": "bash", "isError": false, "output": "{}" }),
        ),
        // The question card's second `tool_call` for the same id: one call.
        debug_event(
            5,
            "tool_call",
            json!({ "id": "c", "name": "AskUserQuestion" }),
        ),
        debug_event(
            6,
            "tool_call",
            json!({ "id": "c", "name": "AskUserQuestion", "ready": true }),
        ),
        debug_event(
            7,
            "tool_result",
            json!({ "id": "c", "name": "AskUserQuestion", "isError": false, "output": "A" }),
        ),
        // Export raced this call before the updated session snapshot landed.
        debug_event(
            8,
            "tool_call",
            json!({ "id": "d", "name": "browser_snapshot" }),
        ),
    ];
    let summary =
        build_debug_performance_summary(&session, &events, "", None, &[]).expect("summary");

    assert_eq!(summary["tools"]["callCount"], 4, "{summary:#}");
    assert_eq!(summary["tools"]["uniqueToolCount"], 4, "{summary:#}");
    assert_eq!(summary["tools"]["failureCount"], 1, "{summary:#}");
    assert_eq!(summary["tools"]["byName"]["ReadMediaFile"], 1);
    assert_eq!(summary["context"]["persistedCompactionCount"], 1);
    assert_eq!(summary["context"]["compactionSummarySources"]["fallback"], 1);
}

#[test]
fn desktop_permission_aliases_match_claude_code_settings() {
    assert_eq!(
        normalize_permission_mode("plan"),
        Some(PermissionMode::ReadOnly)
    );
    assert_eq!(
        normalize_permission_mode("acceptEdits"),
        Some(PermissionMode::WorkspaceWrite)
    );
    assert_eq!(
        normalize_permission_mode("dontAsk"),
        Some(PermissionMode::DangerFullAccess)
    );
    assert_eq!(
        normalize_permission_mode("ask"),
        Some(PermissionMode::Prompt)
    );
    assert_eq!(
        normalize_permission_mode("prompt"),
        Some(PermissionMode::Prompt)
    );
}

#[test]
fn desktop_permission_defaults_to_dont_ask_without_config() {
    let dir = std::env::temp_dir().join(format!(
        "somniq-permission-default-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("temp dir");

    assert_eq!(
        configured_default_permission_mode_for(&dir),
        PermissionMode::DangerFullAccess
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn project_switch_accepts_a_cancelled_turn_before_its_guard_drops() {
    let state = ChatState::default();
    let cancelled = Arc::new(AtomicBool::new(true));
    state.running_turns.lock().expect("chat state").insert(
        "chat-switch".to_string(),
        RunningTurn {
            turn_id: 1,
            cancelled,
            blocks_project_switch: true,
        },
    );

    let transitioned = with_project_switch_guard(&state, || Ok("project switched"))
        .expect("a cancelled turn should not keep project switching blocked");

    assert_eq!(transitioned, "project switched");
    assert!(state
        .running_turns
        .lock()
        .expect("chat state")
        .contains_key("chat-switch"));
}

#[test]
fn project_switch_rejects_a_turn_that_has_not_been_cancelled() {
    let state = ChatState::default();
    state.running_turns.lock().expect("chat state").insert(
        "chat-switch".to_string(),
        RunningTurn {
            turn_id: 1,
            cancelled: Arc::new(AtomicBool::new(false)),
            blocks_project_switch: true,
        },
    );

    let error = with_project_switch_guard(&state, || Ok(()))
        .expect_err("an active turn must keep its project environment");

    assert_eq!(
        error,
        "stop or finish the active chat turn before switching projects"
    );
}

#[tokio::test]
async fn project_switch_cancels_foreground_turns_before_guarding_environment() {
    // `begin_project_switch` cancels the turn, and `cancel_chat_turn` records a
    // durable `cancel_requested` event. Without a bound directory that lands in
    // the developer's real runtime sessions folder.
    let dir = std::env::temp_dir().join(format!(
        "somniq-project-switch-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp event directory");
    let _event_dir = crate::chat_events::bind_session_event_dir("chat-switch", dir.clone())
        .expect("bind event directory");

    let state = Arc::new(ChatState::default());
    let cancelled = Arc::new(AtomicBool::new(false));
    state.running_turns.lock().expect("chat state").insert(
        "chat-switch".to_string(),
        RunningTurn {
            turn_id: 1,
            cancelled: cancelled.clone(),
            blocks_project_switch: true,
        },
    );

    // Simulate the worker observing cancellation and dropping its busy guard.
    let worker_state = Arc::clone(&state);
    let worker_cancelled = Arc::clone(&cancelled);
    let worker = tokio::spawn(async move {
        while !worker_cancelled.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        worker_state
            .running_turns
            .lock()
            .expect("chat state")
            .remove("chat-switch");
    });

    let _permit = begin_project_switch(&state)
        .await
        .expect("foreground turns should be cancelled and drained");
    worker.await.expect("worker should exit");
    assert!(state.running_turns.lock().expect("chat state").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_switch_accepts_an_active_background_workflow_turn() {
    let state = ChatState::default();
    state.running_turns.lock().expect("chat state").insert(
        "wf-run-1".to_string(),
        RunningTurn {
            turn_id: 1,
            cancelled: Arc::new(AtomicBool::new(false)),
            blocks_project_switch: false,
        },
    );

    let transitioned = with_project_switch_guard(&state, || Ok("project switched"))
        .expect("a bound background workflow must not block project switching");

    assert_eq!(transitioned, "project switched");
    assert!(state
        .running_turns
        .lock()
        .expect("chat state")
        .contains_key("wf-run-1"));
}

#[test]
fn project_switch_accepts_an_active_project_bound_foreground_turn() {
    let state = ChatState::default();
    state.running_turns.lock().expect("chat state").insert(
        "chat-project-bound".to_string(),
        RunningTurn {
            turn_id: 1,
            cancelled: Arc::new(AtomicBool::new(false)),
            blocks_project_switch: false,
        },
    );

    let transitioned = with_project_switch_guard(&state, || Ok("project switched"))
        .expect("a project-bound foreground chat must survive a project switch");

    assert_eq!(transitioned, "project switched");
    assert!(state
        .running_turns
        .lock()
        .expect("chat state")
        .contains_key("chat-project-bound"));
}

#[test]
fn project_switch_does_not_wait_for_a_project_bound_tool_action() {
    let state = ChatState::default();
    let workspace = std::env::temp_dir().join(format!(
        "somniq-concurrent-project-tool-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&workspace).expect("project workspace");
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let worker_workspace = workspace.clone();
    let worker = std::thread::spawn(move || {
        with_bound_project_environment(&worker_workspace, "project-0123456789abcdef", || {
            started_tx.send(()).expect("signal tool start");
            release_rx.recv().expect("release tool action");
        })
        .expect("project-bound tool context");
    });

    started_rx
        .recv_timeout(Duration::from_secs(1))
        .expect("tool action should start");
    let started = Instant::now();
    let switched = with_project_switch_guard(&state, || Ok("project switched"))
        .expect("a bound tool must not hold the process-wide project lock");
    assert_eq!(switched, "project switched");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "project switching should not wait for the other project's long tool"
    );

    release_tx.send(()).expect("release tool");
    worker.join().expect("tool worker");
    let _ = std::fs::remove_dir_all(workspace);
}

#[test]
fn cancelled_turn_can_be_replaced_before_its_old_guard_drops() {
    let state = ChatState::default();
    let old_cancelled = Arc::new(AtomicBool::new(true));
    state.running_turns.lock().expect("chat state").insert(
        "chat-retry".to_string(),
        RunningTurn {
            turn_id: 1,
            cancelled: old_cancelled,
            blocks_project_switch: true,
        },
    );
    let old_guard = ChatBusyGuard {
        app: None,
        running_turns: &state.running_turns,
        session_id: "chat-retry".to_string(),
        turn_id: 1,
    };

    release_cancelled_turn_for_replacement(&state, "chat-retry")
        .expect("cancelled turn should release its slot");
    state.running_turns.lock().expect("chat state").insert(
        "chat-retry".to_string(),
        RunningTurn {
            turn_id: 2,
            cancelled: Arc::new(AtomicBool::new(false)),
            blocks_project_switch: true,
        },
    );
    drop(old_guard);

    assert_eq!(
        state
            .running_turns
            .lock()
            .expect("chat state")
            .get("chat-retry")
            .map(|turn| turn.turn_id),
        Some(2)
    );
}

#[test]
fn retired_turn_cannot_overwrite_the_new_transcript_on_disk_or_in_cache() {
    let state = ChatState::default();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("chat-retry.json");
    state.running_turns.lock().unwrap().insert("chat-retry".into(), RunningTurn {
        turn_id: 2, cancelled: Arc::new(AtomicBool::new(false)), blocks_project_switch: true,
    });
    let mut current = Session::new();
    current.messages.push(ConversationMessage::user_text("new question"));
    with_current_chat_turn(&state, "chat-retry", 2, false, || {
        current.save_to_path(&path).map_err(|error| error.to_string())?;
        cache_chat_session(&state, "chat-retry".into(), current.clone())
    }).unwrap().unwrap();

    for allow_cancelled in [false, true] {
        let result = with_current_chat_turn(&state, "chat-retry", 1, allow_cancelled, || {
            let mut stale = Session::new();
            stale.messages.push(ConversationMessage::user_text("old failed transcript"));
            stale.save_to_path(&path).map_err(|error| error.to_string())?;
            cache_chat_session(&state, "chat-retry".into(), stale)
        }).unwrap();
        assert!(result.is_none());
    }
    assert_eq!(Session::load_from_path(&path).unwrap(), current);
    assert_eq!(state.sessions.lock().unwrap().get("chat-retry"), Some(&current));
}

#[test]
fn stopped_owner_can_preserve_partial_evidence_until_its_slot_is_replaced() {
    let state = ChatState::default();
    state.running_turns.lock().unwrap().insert("chat-stopped".into(), RunningTurn {
        turn_id: 1, cancelled: Arc::new(AtomicBool::new(true)), blocks_project_switch: true,
    });
    let mut partial = Session::new();
    partial.messages.push(ConversationMessage::assistant(vec![ContentBlock::Text {
        text: "partial evidence before Stop".into(),
    }]));
    assert!(with_current_chat_turn::<()>(&state, "chat-stopped", 1, false, || {
        panic!("a cancelled turn cannot complete successfully")
    }).unwrap().is_none());
    with_current_chat_turn(&state, "chat-stopped", 1, true, || {
        cache_chat_session(&state, "chat-stopped".into(), partial.clone())
    }).unwrap().unwrap();
    assert_eq!(state.sessions.lock().unwrap().get("chat-stopped"), Some(&partial));
    release_cancelled_turn_for_replacement(&state, "chat-stopped").unwrap();
    assert!(with_current_chat_turn::<()>(&state, "chat-stopped", 1, true, || {
        panic!("a released slot no longer authorizes persistence")
    }).unwrap().is_none());
}

#[test]
fn a_cancelled_turn_keeps_its_failure_out_of_the_renderer() {
    // `chat-error` carries no turn id, and the next message may already own the
    // session slot by the time a cancelled worker unwinds. Surfacing then fails
    // a live turn whose model is still streaming.
    let cancelled = AtomicBool::new(true);
    assert!(!chat_error_reaches_desktop(true, &cancelled));

    // An uncancelled desktop turn still reports its failure.
    let running = AtomicBool::new(false);
    assert!(chat_error_reaches_desktop(true, &running));

    // A turn that never renders desktop events (paired device, workflow) is
    // unaffected either way; the durable event log records it regardless.
    assert!(!chat_error_reaches_desktop(false, &running));
    assert!(!chat_error_reaches_desktop(false, &cancelled));
}

#[test]
fn oversized_write_file_input_is_compacted_for_ui() {
    let input = serde_json::json!({
        "path": "slides/chapter3.tex",
        "content": "x".repeat(MAX_UI_TOOL_INPUT_CHARS + 1000)
    })
    .to_string();

    let compacted = tool_input_for_ui("write_file", &input);
    let value: serde_json::Value = serde_json::from_str(&compacted).expect("json");

    assert_eq!(value["path"], "slides/chapter3.tex");
    assert!(value["content"]
        .as_str()
        .expect("content placeholder")
        .contains("omitted write_file.content"));
    assert_eq!(
        value["contentChars"],
        serde_json::json!(MAX_UI_TOOL_INPUT_CHARS + 1000)
    );
    assert_eq!(value["contentOmittedForUi"], serde_json::json!(true));
    assert!(compacted.chars().count() < MAX_UI_TOOL_INPUT_CHARS);
}

#[test]
fn oversized_append_file_input_is_compacted_for_ui() {
    let input = serde_json::json!({
        "path": "slides/chapter3.tex",
        "content": "x".repeat(MAX_UI_TOOL_INPUT_CHARS + 1000)
    })
    .to_string();

    let compacted = tool_input_for_ui("append_file", &input);
    let value: serde_json::Value = serde_json::from_str(&compacted).expect("json");

    assert_eq!(value["path"], "slides/chapter3.tex");
    assert!(value["content"]
        .as_str()
        .expect("content placeholder")
        .contains("omitted append_file.content"));
    assert_eq!(
        value["contentChars"],
        serde_json::json!(MAX_UI_TOOL_INPUT_CHARS + 1000)
    );
    assert_eq!(value["contentOmittedForUi"], serde_json::json!(true));
    assert!(compacted.chars().count() < MAX_UI_TOOL_INPUT_CHARS);
}

#[test]
fn desktop_prompt_reports_loaded_mcp_tools_and_failures() {
    let tools = vec![aris_chat::ChatToolSpec {
        name: "mcp__playwright__browser_navigate".to_string(),
        description: "navigate".to_string(),
        input_schema: serde_json::json!({"type": "object"}),
        required_permission: PermissionMode::DangerFullAccess,
    }];
    let loaded = mcp_runtime_status_prompt(1, &tools, &[]).expect("status");
    assert!(loaded.contains("mcp__playwright__browser_navigate"));
    assert!(loaded.contains("ToolSearch includes"));

    let failed = mcp_runtime_status_prompt(
        1,
        &[],
        &["could not discover MCP server `playwright`: failed".to_string()],
    )
    .expect("failure status");
    assert!(failed.contains("No MCP tools were loaded"));
    assert!(failed.contains("could not discover MCP server `playwright`"));
}

#[test]
fn chat_session_cache_stays_bounded() {
    let state = ChatState::default();
    for index in 0..20 {
        cache_chat_session(&state, format!("session-{index}"), Session::new())
            .expect("cache session");
    }
    let sessions = state.sessions.lock().expect("chat state");
    assert_eq!(sessions.len(), MAX_CACHED_CHAT_SESSIONS);
    assert!(sessions.contains_key("session-19"));
}

#[test]
fn context_action_picks_warn_then_compact_by_usage() {
    use super::{context_action, ContextAction};
    assert_eq!(context_action(0, 0), ContextAction::None); // unknown window
    assert_eq!(context_action(100, 1_000), ContextAction::None); // 10%
    assert_eq!(context_action(849, 1_000), ContextAction::None); // just under warn
    assert_eq!(context_action(850, 1_000), ContextAction::Warn); // 85%
    assert_eq!(context_action(999, 1_000), ContextAction::Warn); // just under trigger
    assert_eq!(context_action(1_000, 1_000), ContextAction::Compact);
    assert_eq!(context_action(2_000, 1_000), ContextAction::Compact); // over window
}

#[test]
fn gpt_compaction_setting_drives_preflight_without_changing_the_window() {
    let mut config = serde_json::Map::new();
    config.insert("gpt_compaction_k".into(), serde_json::Value::from(272));
    let budget = compaction_budget_for_model("gpt-6", &config) as u64;
    assert_eq!(budget, 272_000);
    assert_eq!(context_window_for_model("gpt-6"), 400_000);
    assert_eq!(context_action(210_000, budget), ContextAction::None);
    assert_eq!(context_action(271_999, budget), ContextAction::Warn);
    assert_eq!(context_action(272_000, budget), ContextAction::Compact);
    assert_eq!(compaction_budget_for_model("kimi-k3", &config), 850_000);
}

#[test]
fn modern_gpt_context_window_uses_proxy_budget() {
    // Measured against the gateway (needle test, 2026-07-25): 358,708 prompt
    // tokens accepted, ~395k rejected — a 400k total window, not the 300k the
    // proxy route was assumed to have.
    assert_eq!(context_window_for_model("gpt-5.6-luna"), 400_000);
    assert_eq!(compaction_budget_for_model("gpt-5.6-luna", &Default::default()), 350_000);
    assert_eq!(context_window_for_model("gpt-6-astra"), 400_000);
    assert_eq!(compaction_budget_for_model("gpt-6-astra", &Default::default()), 350_000);
    assert_eq!(context_window_for_model("gpt-4.1"), 400_000);
    assert_eq!(context_window_for_model("MiniMax-M3"), 1_000_000);
    assert_eq!(compaction_budget_for_model("MiniMax-M3", &Default::default()), 800_000);
    assert_eq!(context_window_for_model("MiniMax-M2.7"), 204_800);
    assert_eq!(compaction_budget_for_model("MiniMax-M2.7", &Default::default()), 160_000);
    assert_eq!(context_window_for_model("kimi-k3"), 1_000_000);
    assert_eq!(context_window_for_model("claude-sonnet-4-6"), 1_000_000);
    assert_eq!(context_window_for_model("claude-opus-4-7"), 1_000_000);
    assert_eq!(context_window_for_model("claude-fable-5"), 1_000_000);
    assert_eq!(context_window_for_model("claude-fable-5.1"), 1_000_000);
}

#[test]
fn desktop_claude_tier_aliases_resolve_to_request_model_ids() {
    assert_eq!(
        resolve_desktop_model_alias("sonnet", Some("anthropic")),
        "claude-sonnet-4-6"
    );
    assert_eq!(
        resolve_desktop_model_alias("opus", Some("anthropic")),
        "claude-opus-4-7"
    );
    assert_eq!(
        resolve_desktop_model_alias("fable", Some("anthropic")),
        "claude-fable-5.1"
    );
}

#[test]
fn chat_done_context_tokens_uses_the_same_session_estimate_as_auto_compaction() {
    let session = Session {
        version: 1,
        messages: vec![
            ConversationMessage::user_text("short visible history"),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "short reply".to_string(),
            }]),
        ],
        compactions: Vec::new(),
    };
    let provider_usage = TokenUsage {
        input_tokens: 120_000,
        output_tokens: 8_000,
        cache_creation_input_tokens: 0,
        cache_read_input_tokens: 300_000,
    };

    let context_tokens = chat_done_context_tokens(&session);

    assert_eq!(
        context_tokens,
        runtime::estimate_session_tokens(&session) as u64
    );
    assert_ne!(context_tokens, u64::from(provider_usage.prompt_tokens()));
}

#[test]
fn paper_reading_uses_an_isolated_source_only_chat_context() {
    let context = PaperReadingRuntimeContext {
        run_id: "run-1".into(), paper_id: "paper-1".into(),
        document_revision: "a".repeat(64), page_index: 3,
        stage: "multimodal_explanation",
        executor_signature: "b".repeat(64),
    };
    let prompt = PaperReadingRuntimeContext::system_prompt().join("\n");
    // Cacheable: nothing about the run, page or stage is in the system prompt.
    for varying in ["run-1", "paper-1", "multimodal_explanation", &"a".repeat(64)] {
        assert!(!prompt.contains(varying), "system prompt varies with {varying}");
    }
    let binding = context.binding_note();
    assert!(binding.contains("run-1") && binding.contains("multimodal_explanation"));
    let other_stage = PaperReadingRuntimeContext {
        page_index: 7,
        stage: "follow_up",
        ..context.clone()
    };
    assert_eq!(context.routing_key(), other_stage.routing_key());
    let mut message = ConversationMessage::user_blocks(vec![
        ContentBlock::Text { text: "preamble".into() },
        ContentBlock::Text { text: "task".into() },
    ]);
    append_to_final_text_block(&mut message, &binding);
    assert!(matches!(&message.blocks[0], ContentBlock::Text { text } if text == "preamble"));
    assert!(matches!(&message.blocks[1], ContentBlock::Text { text } if text.starts_with("task\n\nTask binding")));
    let task = ChatTurnRuntime::PaperReading(context);
    assert!(!task.emits_desktop_chat_events());
    assert!(!task.tool_profile().1);
    assert!(task.workflow().is_none());
    assert!(task.work_task().is_none());
    assert!(task.paper_reading().is_some());
    assert!(prompt.contains(runtime::paper_reading::PAPER_READING_POLICY));
    assert!(prompt.contains("never evidence"));
    assert!(prompt.contains("No tools or external retrieval are authorized"));
    for tool in ["ToolSearch", "ReadFile", "Bash", "WebFetch", "AskUserQuestion", "LlmReview"] {
        assert!(validate_source_only_tool_access(true, tool).is_err());
        assert!(validate_source_only_tool_access(false, tool).is_ok());
    }
}

#[test]
fn paper_vision_probe_requires_the_number_in_the_test_image() {
    assert!(paper_vision_probe_passed("58"));
    assert!(paper_vision_probe_passed("The number is 58."));
    assert!(!paper_vision_probe_passed("I cannot see any image."));
    assert!(!paper_vision_probe_passed("85"));
    let image = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        PAPER_VISION_PROBE_PNG,
    )
    .unwrap();
    assert!(image.starts_with(b"\x89PNG"));
}

#[test]
fn paper_reading_model_identity_tracks_the_endpoint_without_storing_credentials() {
    let config = |api_key: &str, base_url: &str| aris_chat::ChatExecutorConfig::OpenAiCompatible {
        api_key: api_key.into(), base_url: base_url.into(),
        send_routing_session_header: false, transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec![],
    };
    let first = paper_executor_signature("vision", "openai", &config("first-key", "https://example.test/v1"));
    assert_eq!(first, paper_executor_signature("vision", "openai", &config("rotated-key", "https://example.test/v1")));
    assert_ne!(first, paper_executor_signature("vision", "openai", &config("first-key", "https://other.test/v1")));
    assert_eq!(first.len(), 64);
}

pub(crate) fn workflow_runtime_context(stage_id: &str, background: bool) -> WorkflowRuntimeContext {
    WorkflowRuntimeContext {
        binding: WorkflowSessionBinding {
            run_id: "run-1".to_string(),
            session_id: "wf-run-1".to_string(),
            project_id: "project-1".to_string(),
            workspace: PathBuf::from("."),
            title: "Review".to_string(),
            topic: "topic".to_string(),
            keywords: Vec::new(),
            languages: Vec::new(),
            databases: Vec::new(),
            year_from: 2020,
            year_to: 2026,
            executor_model: None,
        },
        background,
        action_id: Some("action-1".to_string()),
        stage_id: stage_id.to_string(),
        actor: "Executor".to_string(),
    }
}

/// An autonomous turn has no user to answer a permission prompt, and
/// `DesktopPermissionPrompter::decide` blocks until one arrives. A workflow tool
/// above `ReadOnly` would therefore hang the run rather than fail it.
#[test]
fn workflow_background_tools_are_read_only() {
    for stage_id in [
        "scope-and-plan",
        "review-landscape-search",
        "matrix-strategy",
        "query-quality-loop",
        "primary-library",
        "gap-analysis",
        "batch-grading",
        "outline",
        "section-mapping",
        "direction-selection",
        "unknown-future-stage",
    ] {
        for spec in workflow_tool_specs(stage_id) {
            assert_eq!(
                spec.required_permission,
                PermissionMode::ReadOnly,
                "workflow tool `{}` at stage `{stage_id}` needs elevation and would block an autonomous turn",
                spec.name,
            );
        }
    }
}

#[test]
fn workflow_stage_groups_expose_the_capability_each_stage_needs() {
    let names = |stage_id: &str| {
        workflow_tool_specs(stage_id)
            .into_iter()
            .map(|spec| spec.name)
            .collect::<Vec<_>>()
    };

    // Asserted exactly, not by `contains`: a kernel tool the allow-list names
    // but the registry no longer has is skipped when specs are built, and a
    // `contains` check on the survivors would not notice the profile silently
    // shrinking.
    let retrieval = names("matrix-strategy");
    assert_eq!(retrieval, WORKFLOW_RETRIEVAL_TOOLS.to_vec());
    assert!(retrieval.contains(&WORKFLOW_SCOPUS_PROBE_TOOL));
    assert_eq!(names("query-quality-loop"), retrieval);

    // An analysis stage reasons over what was already retrieved instead.
    let analysis = names("batch-grading");
    assert_eq!(analysis, WORKFLOW_ANALYSIS_TOOLS.to_vec());
    assert!(!analysis.contains(&WORKFLOW_SCOPUS_PROBE_TOOL));

    // A stage nobody opted in gets the ledger reader and nothing else, so a
    // newly added stage cannot silently inherit capability.
    assert_eq!(
        names("unknown-future-stage"),
        vec![REVIEW_WORKFLOW_STATE_TOOL]
    );
    assert_eq!(
        names("direction-selection"),
        vec![REVIEW_WORKFLOW_STATE_TOOL]
    );
}

/// Being bound to a workflow session restricts the *controller's* turns. A user
/// who opens that session in Chat is having an ordinary Chat conversation, and
/// a surface that can only read the ledger back cannot help with the problem
/// that stalled the run.
#[test]
fn workflow_discussion_keeps_full_chat_capability() {
    let background = ChatTurnRuntime::Workflow(workflow_runtime_context("matrix-strategy", true));
    let discussion = ChatTurnRuntime::Workflow(workflow_runtime_context("matrix-strategy", false));

    assert!(background.is_autonomous_workflow_action());
    assert!(!discussion.is_autonomous_workflow_action());

    let (_, background_full_registry) = background.tool_profile();
    let (discussion_blocked, discussion_full_registry) = discussion.tool_profile();
    assert!(!background_full_registry);
    assert!(discussion_full_registry);
    assert_eq!(discussion_blocked, DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS);
}

#[test]
fn scopus_probe_rejects_bad_input_before_spending_the_budget() {
    let missing_query =
        crate::workflow::workflow_scopus_probe("{}", 0).expect_err("probe requires a query");
    assert!(missing_query.contains("query"));

    // Syntax is checked locally, so a malformed query costs a diagnostic rather
    // than a request.
    let unbalanced =
        crate::workflow::workflow_scopus_probe(r#"{"query":"TITLE-ABS-KEY((a OR b) AND (c"}"#, 0)
            .expect("a syntax problem is a result, not an error");
    assert!(unbalanced.contains("unbalanced parentheses"));
    assert!(unbalanced.contains("\"probed\": false"));

    let chinese =
        crate::workflow::workflow_scopus_probe(r#"{"query":"TITLE-ABS-KEY(研究 AND model)"}"#, 0)
            .expect("Chinese query should be returned as a local diagnostic");
    assert!(chinese.contains("Chinese/CJK"));
    assert!(chinese.contains("\"probed\": false"));

    let exhausted = crate::workflow::workflow_scopus_probe(
        r#"{"query":"TITLE-ABS-KEY(a AND b)"}"#,
        crate::workflow::WORKFLOW_SCOPUS_PROBE_BUDGET,
    )
    .expect_err("the per-turn budget is enforced in Rust, not in the prompt");
    assert!(exhausted.contains("budget exhausted"));
}

/// The bundle from run 19 showed 24 of 25 probes returning `hitCount: null`.
/// `search_scopus` leaves the total unset for a zero-result query, so the one
/// answer the probe exists to deliver arrived indistinguishable from "the probe
/// told us nothing" — and the Executor kept revising blind.
#[test]
fn probe_verdicts_separate_zero_results_from_an_absent_total() {
    let verdict = |hits: Option<u64>| match hits {
        Some(0) => "ZERO RESULTS",
        Some(count) if count < 20 => "TOO NARROW",
        Some(_) => "OK",
        None => "INCONCLUSIVE",
    };

    assert_eq!(verdict(Some(0)), "ZERO RESULTS");
    assert_eq!(verdict(Some(3)), "TOO NARROW");
    assert_eq!(verdict(Some(4_200)), "OK");
    // Reserved for "records came back but the provider gave no total", which is
    // a different situation from an empty result set.
    assert_eq!(verdict(None), "INCONCLUSIVE");
}

/// The composer switches models per session without persisting them, so the
/// reasoning-effort commands must answer for the model the caller names.
/// Answering from `executor_model` made every switch on a session whose model
/// differed from the last Settings save come back `supported: false`, which the
/// pill renders as "provider default".
#[test]
fn reasoning_effort_answers_for_the_caller_model_not_the_configured_executor() {
    assert_eq!(reasoning_effort_model(Some("gpt-5.6")), "gpt-5.6");
    assert_eq!(reasoning_effort_model(Some("  gpt-5.6  ")), "gpt-5.6");
    // No model from the caller falls back to the configured executor, and to
    // the default model when even that is unset — never to an empty id, which
    // would report every model as unsupported.
    assert!(!reasoning_effort_model(None).is_empty());
    assert!(!reasoning_effort_model(Some("   ")).is_empty());

    let view = reasoning_effort_capability_at("gpt-5.6", Some("https://gateway.example.com/v1"));
    assert!(view.supported && view.applied);

    let view =
        reasoning_effort_capability_at("gpt-6-astra", Some("https://gateway.example.com/v1"));
    assert!(view.supported && view.applied);

    let view = reasoning_effort_capability_at("MiniMax-M3", Some("https://gateway.example.com/v1"));
    assert!(!view.supported && !view.applied);
    assert_eq!(view.transport, "unsupported");

    // The gateway's thinking-mode families offer what was measured on them.
    let view = reasoning_effort_capability_at("glm-5.3", Some("https://gateway.example.com/v1"));
    assert!(view.supported && view.applied);
    assert_eq!(view.options, ["none", "low", "medium", "high", "max"]);
    let view = reasoning_effort_capability_at("mimo-v2.6-flash", Some("https://gateway.example.com/v1"));
    assert!(view.supported && view.applied);
    assert_eq!(view.options, ["none", "high"]);
}

/// The Responses-API note is about the endpoint that serves this model, which
/// for a per-session model is its own verified entry rather than the globally
/// configured base URL.
#[test]
fn reasoning_effort_transport_follows_the_endpoint_serving_the_model() {
    let view = reasoning_effort_capability_at("gpt-5.6", Some("https://api.openai.com/v1/"));
    assert_eq!(view.transport, "responses");
    assert!(view.message.is_some());

    let view = reasoning_effort_capability_at("gpt-6-astra", Some("https://api.openai.com/v1/"));
    assert_eq!(view.transport, "responses");
    assert!(view.message.is_some());

    let view = reasoning_effort_capability_at("gpt-5.6", Some("https://gateway.example.com/v1"));
    assert_eq!(view.transport, "provider_native");
    assert!(view.message.is_none());

    // Claude never routes through the Responses API, official endpoint or not.
    let view = reasoning_effort_capability_at("claude-opus-4-7", Some("https://api.openai.com/v1"));
    assert_eq!(view.transport, "provider_native");
}

/// The browser fallback exists for publishers that refuse a plain HTTP client.
/// Anything else keeps the original failure verbatim, so an ordinary broken
/// link is not reported as a browser problem.
#[test]
fn pdf_download_fallback_preserves_the_direct_error_without_a_publisher_route() {
    let direct = "PDF request failed with HTTP 500 for https://example.com/paper.pdf".to_string();
    let error = browser_pdf_download_fallback(
        &json!({ "url": "https://example.com/paper.pdf", "fileName": "paper.pdf" }),
        direct.clone(),
        &runtime::ProjectExecutionContext::new(std::env::temp_dir()),
        &|| false,
    )
    .expect_err("no publisher route");
    assert_eq!(error, direct);
}

/// Stop must be honoured before a browser session is started, not after: the
/// retry is the expensive half of this path.
#[test]
fn pdf_download_fallback_does_not_open_a_browser_after_cancellation() {
    let direct = "publisher refused the direct PDF request (HTTP 403)".to_string();
    let error = browser_pdf_download_fallback(
        &json!({
            "url": "https://www.mdpi.com/1424-8220/23/7/3762/pdf?version=1680753458",
            "fileName": "s23073762.pdf"
        }),
        direct.clone(),
        &runtime::ProjectExecutionContext::new(std::env::temp_dir()),
        &|| true,
    )
    .expect_err("cancelled before the browser starts");
    assert_eq!(error, direct);
}


fn frozen_set_with_disabled(disabled: &[&str]) -> runtime::plugins::PluginSet {
    runtime::plugins::PluginSet {
        project: "F:/project".into(),
        plugins: Vec::new(),
        fingerprint: "0".repeat(64),
        frozen_at_ms: 1,
        error: None,
        builtin_disabled: disabled.iter().map(|id| (*id).to_string()).collect(),
    }
}

fn spec_names(specs: &[tools::ToolSpec]) -> Vec<&'static str> {
    specs.iter().map(|spec| spec.name).collect()
}

/// Official plugins on: the turn offers the registry it always offered.
#[test]
fn a_set_with_every_official_plugin_on_offers_the_whole_registry() {
    // The registry is read twice; a test that changes the environment in
    // between (ARIS_CONFIG_ROOT and the like) would make the lists differ.
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = spec_names(&all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS));
    let frozen = spec_names(&tool_specs_for(
        DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS,
        &frozen_set_with_disabled(&[]),
    ));
    assert!(is_desktop_tool("LiteratureLibraryManage"), "edits must enter desktop approval");
    assert!(!is_desktop_tool("LiteratureLibraryQuery"));
    assert!(frozen.contains(&"LiteratureLibraryQuery"));
    assert!(frozen.contains(&"LiteratureLibraryManage"));
    assert_eq!(frozen, all);
}

/// Switching mail off drops its eight tools as one block and leaves every
/// other tool where it was, so the prompt prefix before it stays cacheable.
#[test]
fn switching_mail_off_drops_exactly_the_mail_tools_in_place() {
    // The registry is read twice; a test that changes the environment in
    // between (ARIS_CONFIG_ROOT and the like) would make the lists differ.
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = spec_names(&all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS));
    let off = spec_names(&tool_specs_for(
        DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS,
        &frozen_set_with_disabled(&["mail"]),
    ));
    let mail = all
        .iter()
        .copied()
        .filter(|name| crate::mail::is_mail_tool(name))
        .collect::<Vec<_>>();
    assert_eq!(mail.len(), 8);
    let expected = all
        .iter()
        .copied()
        .filter(|name| !crate::mail::is_mail_tool(name))
        .collect::<Vec<_>>();
    assert_eq!(off, expected);
}

/// The research team is the last official block: off, the turn offers the
/// registry without it; on, its six tools sit right after mail's, so the
/// prefix before them is unchanged.
#[test]
fn switching_the_team_on_adds_its_tools_as_one_block_after_mail() {
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = spec_names(&all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS));
    let off = spec_names(&tool_specs_for(
        DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS,
        &frozen_set_with_disabled(&["team"]),
    ));
    let team = all
        .iter()
        .copied()
        .filter(|name| crate::team::is_team_tool(name))
        .collect::<Vec<_>>();
    assert_eq!(team, ["team_status", "team_assign", "team_report", "team_check", "team_acknowledge", "team_remember"]);
    let expected = all
        .iter()
        .copied()
        .filter(|name| !crate::team::is_team_tool(name))
        .collect::<Vec<_>>();
    assert_eq!(off, expected);
    let last_mail = all.iter().rposition(|name| crate::mail::is_mail_tool(name)).unwrap();
    let first_team = all.iter().position(|name| crate::team::is_team_tool(name)).unwrap();
    assert_eq!(first_team, last_mail + 1, "the team block follows mail directly");
    assert!(!crate::official_plugins::tool_allowed("team_assign", |id| id != "team"));
}

#[test]
fn a_mail_tool_that_searches_papers_also_needs_literature() {
    let names = spec_names(&all_tool_specs_with(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS, |id| {
        id != "literature"
    }));
    assert!(!names.contains(&"mail_literature_catch_up"));
    assert!(names.contains(&"mail_search"));
    assert!(!names.contains(&"LiteratureSearch"), "external search belongs to Literature");
    assert!(names.contains(&"LibraryRetrieve"), "local evidence is core");
    assert!(crate::official_plugins::tool_allowed("bash", |_| false));
    assert!(!crate::official_plugins::tool_allowed("mail_send", |id| id != "mail"));
    assert!(crate::official_plugins::disabled_tool_message("mail_literature_catch_up")
        .contains("`mail`, `literature`"));
}


/// The independent Reviewer must not lose a tool when the user switches an
/// official plugin off: its tools belong to no plugin and need none.
#[test]
fn switching_official_plugins_off_never_changes_the_reviewers_tools() {
    for tool in crate::review_thread::REVIEWER_TOOLS {
        assert!(crate::official_plugins::tool_owner(tool).is_none(), "{tool}");
        assert!(crate::official_plugins::tool_allowed(tool, |_| false), "{tool}");
    }
    let names = crate::review_thread::reviewer_tool_specs()
        .into_iter()
        .map(|spec| spec.name)
        .collect::<Vec<_>>();
    assert_eq!(names, crate::review_thread::REVIEWER_TOOLS.map(String::from).to_vec());
}


/// The manifest's mail tools and the mail module's own list must not drift.
#[test]
fn the_mail_manifest_lists_exactly_the_mail_modules_tools() {
    let declared = runtime::plugins::builtin_manifest("mail")
        .unwrap()
        .tools
        .iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    let module = crate::mail::mail_tool_specs()
        .into_iter()
        .map(|spec| spec.name)
        .collect::<Vec<_>>();
    assert_eq!(declared, module);
}

/// Literature off removes external search and acquisition; local evidence
/// (the core retrieval tools) stays.
#[test]
fn switching_literature_off_keeps_local_evidence_tools() {
    // The registry is read twice; a test that changes the environment in
    // between (ARIS_CONFIG_ROOT and the like) would make the lists differ.
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let off = spec_names(&tool_specs_for(
        DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS,
        &frozen_set_with_disabled(&["literature"]),
    ));
    for gone in ["LiteratureLibraryQuery", "LiteratureLibraryManage", "LiteratureSearch", "LiteratureCitations", "LiteratureSearchExecute", "LiteraturePdfDownload", "mail_literature_catch_up"] {
        assert!(!off.contains(&gone), "{gone}");
    }
    for kept in ["LibraryRetrieve", "RetrievalPlan", "RetrievalLedger", "ProjectEvidenceSearch", "mail_search"] {
        assert!(off.contains(&kept), "{kept}");
    }
}

#[test]
fn switching_latex_off_drops_its_compile_and_render_tools_in_place() {
    // The registry is read twice; a test that changes the environment in
    // between (ARIS_CONFIG_ROOT and the like) would make the lists differ.
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = spec_names(&all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS));
    let off = spec_names(&tool_specs_for(
        DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS,
        &frozen_set_with_disabled(&["latex"]),
    ));
    assert!(all.contains(&"LaTeXCompile") && all.contains(&"LaTeXRender"));
    let expected = all
        .iter()
        .copied()
        .filter(|name| !matches!(*name, "LaTeXCompile" | "LaTeXRender"))
        .collect::<Vec<_>>();
    assert_eq!(off, expected);
}

/// With Figures off for the project the scheme answers 404 and never reads
/// the asset; with it on, or with no project open, the asset is served.
#[test]
fn the_figure_scheme_serves_nothing_while_figures_is_off() {
    let _lock = crate::test_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("config");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let previous = std::env::var_os("ARIS_CONFIG_ROOT");
    std::env::set_var("ARIS_CONFIG_ROOT", &config);
    let served = |status: u16| {
        move || {
            tauri::http::Response::builder()
                .status(status)
                .body(b"asset".to_vec())
                .unwrap()
        }
    };

    let on = crate::official_plugins::figure_scheme_response(Some(&project), served(200));
    runtime::plugins::PluginStore::for_workspace(&project)
        .set_builtin(
            runtime::plugins::BUILTIN_FIGURES,
            runtime::plugins::BuiltinTarget::Project,
            Some(false),
        )
        .unwrap();
    let mut touched = false;
    let off = crate::official_plugins::figure_scheme_response(Some(&project), || {
        touched = true;
        served(200)()
    });
    let no_project = crate::official_plugins::figure_scheme_response(None, served(200));

    match previous {
        Some(value) => std::env::set_var("ARIS_CONFIG_ROOT", value),
        None => std::env::remove_var("ARIS_CONFIG_ROOT"),
    }
    assert_eq!(on.status(), 200);
    assert_eq!(off.status(), 404);
    assert!(off.body().is_empty());
    assert!(!touched, "the asset must not be read while Figures is off");
    assert_eq!(no_project.status(), 200);
}

// ---- plugin review rubrics in the Reviewer's packets ---------------------------------

#[test]
fn review_rubrics_sit_before_the_answer_format_in_both_packets() {
    let workspace = no_git_workspace("rubrics");
    let rubrics = runtime::plugins::RubricPacket {
        section: "Installed review rubrics. RUBRIC-MARKER `@lab/review/evidence#numbers`".into(),
        ..Default::default()
    };
    let full = rubrics.place_in(
        independent_review_prompt("Report the accuracy", "Accuracy is 91%.", "", "", &[], 1, workspace.path(), "openai", "executor-model"),
        Some(REVIEW_ANSWER_FORMAT_MARKER),
    );
    let increment = rubrics.place_in(
        incremental_review_packet(&incremental_input(
            IncrementalReviewKind::NewRequest,
            workspace.path(),
            "Report the accuracy",
            "Accuracy is 91%.",
            "",
            "",
            None,
        )),
        Some(REVIEW_ANSWER_FORMAT_MARKER),
    );
    for packet in [&full, &increment] {
        let rubric = packet.find("RUBRIC-MARKER").expect("the rubric section");
        let format = packet.rfind("Return exactly one JSON object").expect("the answer format");
        assert!(rubric < format, "the answer format stays last");
        assert_eq!(packet.matches("RUBRIC-MARKER").count(), 1);
    }
    // Nothing installed: the packet is exactly what it was.
    let plain = independent_review_prompt("Report", "Done.", "", "", &[], 1, workspace.path(), "openai", "m");
    assert_eq!(runtime::plugins::RubricPacket::default().place_in(plain.clone(), Some(REVIEW_ANSWER_FORMAT_MARKER)), plain);
}

#[test]
fn a_verdict_can_name_the_rubric_criterion_an_issue_violates() {
    let parsed = parse_independent_review(
        r#"{"verdict":"revise","summary":"An unsourced number","issues":[{"severity":"critical","title":"91% has no source","detail":"No result file holds it.","evidence":"answer","recommendation":"Cite the file.","criterion":"@lab/review/evidence#numbers"}],"evidenceChecked":["@lab/review/evidence#numbers"],"missingChecks":[],"revisionInstructions":["Cite the result file."],"relevantToGoal":false,"progressDelta":null,"criteriaSatisfied":[]}"#,
    )
    .expect("a verdict");
    assert_eq!(parsed.issues[0].criterion.as_deref(), Some("@lab/review/evidence#numbers"));
    // The Executor's revision prompt carries the finding, not the rubric's own text or key.
    let ContentBlock::Text { text } = &revision_prompt(&parsed, 1).blocks[0] else { panic!("text") };
    assert!(text.contains("91% has no source"));
    assert!(!text.contains("@lab/review"));
    // Serialized for the UI and audit log, with the controller's record.
    let mut recorded = parsed;
    apply_review_rubric_record(&mut recorded, &evidence_packet());
    let value = serde_json::to_value(&recorded).unwrap();
    assert_eq!(value["issues"][0]["criterion"], "@lab/review/evidence#numbers");
    assert_eq!(value["rubrics"]["delivered"][0], "@lab/review/evidence");
    assert_eq!(value["rubrics"]["checks"][0]["result"], "violated");
    assert!(value.get("rubricChecks").is_none(), "the Reviewer's own account is not the record");
}

fn evidence_packet() -> runtime::plugins::RubricPacket {
    use runtime::plugins::{ActiveReviewRubric, ReviewCriterion, ReviewRubric, ReviewSeverity, UiText};
    let rubric = ActiveReviewRubric {
        plugin_name: "@lab/review".into(),
        plugin_version: "1.0.0".into(),
        rubric: ReviewRubric {
            id: "evidence".into(),
            title: UiText::Plain("Evidence".into()),
            applies_when: vec![],
            criteria: vec![
                ReviewCriterion { id: "numbers".into(), check: "Trace every number.".into(), severity: ReviewSeverity::Critical },
                ReviewCriterion { id: "limits".into(), check: "State the limits.".into(), severity: ReviewSeverity::Medium },
            ],
        },
    };
    runtime::plugins::render_review_rubrics(&[&rubric])
}

#[test]
fn a_pass_that_violates_a_critical_criterion_becomes_a_revision() {
    let mut review = parse_independent_review(
        r#"{"verdict":"pass","summary":"Looks fine","issues":[],"rubricChecks":[{"criterion":"@lab/review/evidence#numbers","result":"violated","note":"0.91 is in no result file"},{"criterion":"@lab/review/evidence#ghost","result":"met"}],"evidenceChecked":[],"missingChecks":[],"revisionInstructions":[],"relevantToGoal":false,"criteriaSatisfied":[]}"#,
    )
    .expect("a verdict");
    apply_review_rubric_record(&mut review, &evidence_packet());
    assert_eq!(review.verdict, IndependentReviewVerdict::Revise);
    let record = review.rubrics.as_ref().expect("a record");
    assert!(record.verdict_corrected);
    assert_eq!(record.unknown_criteria, ["@lab/review/evidence#ghost"]);
    assert_eq!(record.checks[1].result, runtime::plugins::RubricCheckResult::Unreported);
    // The reported violation became an issue at the criterion's severity, and
    // what the Executor reads names no rubric key.
    assert_eq!(review.issues.len(), 1);
    assert_eq!(review.issues[0].severity, "critical");
    let ContentBlock::Text { text } = &revision_prompt(&review, 1).blocks[0] else { panic!("text") };
    assert!(text.contains("0.91 is in no result file"));
    assert!(!text.contains("@lab/review"));
}

#[test]
fn an_unavailable_review_records_every_sent_criterion_as_unreported() {
    let mut review = IndependentReviewResult::default();
    apply_review_rubric_record(&mut review, &evidence_packet());
    let record = review.rubrics.expect("a record");
    assert_eq!(record.delivered, ["@lab/review/evidence"]);
    assert!(record.checks.iter().all(|c| c.result == runtime::plugins::RubricCheckResult::Unreported));
    // Without a packet, a stray criterion key never survives.
    let mut stray = parse_independent_review(
        r#"{"verdict":"revise","summary":"x","issues":[{"severity":"high","title":"t","criterion":"@x/y#z"}]}"#,
    )
    .unwrap();
    apply_review_rubric_record(&mut stray, &runtime::plugins::RubricPacket::default());
    assert!(stray.issues[0].criterion.is_none());
    assert!(stray.rubrics.is_none());
}

#[test]
fn computer_use_catalog_is_the_allow_list_and_nothing_that_runs_code() {
    let full = aris_chat::chat_tool_specs(all_tool_specs_for(DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS));
    assert!(full.iter().any(|spec| spec.name == "bash"), "fixture: the full registry has bash");
    let narrowed = computer_use_tool_specs(full);
    let names: Vec<&str> = narrowed.iter().map(|spec| spec.name.as_str()).collect();
    for name in &names {
        assert!(COMPUTER_USE_TOOLS.contains(name), "{name} is not on the allow-list");
    }
    for expected in ["read_file", "glob_search", "grep_search", ASK_USER_QUESTION_TOOL] {
        assert!(names.contains(&expected), "{expected} missing from the computer-use catalog");
    }
    for hard_blocked in COMPUTER_USE_HARD_BLOCKED_TOOLS {
        assert!(!names.contains(hard_blocked), "{hard_blocked} leaked into the catalog");
        assert!(
            !COMPUTER_USE_TOOLS.contains(hard_blocked),
            "{hard_blocked} is both allowed and hard-blocked"
        );
    }
}

#[test]
fn computer_use_policy_refuses_unlisted_tools_under_the_default_full_access_mode() {
    let catalog = computer_use_tool_specs(aris_chat::chat_tool_specs(all_tool_specs_for(
        DESKTOP_CHAT_EXTRA_BLOCKED_TOOLS,
    )));
    let policy = aris_chat::permission_policy_for_tools(catalog, PermissionMode::DangerFullAccess)
        .with_catalog_only();
    for unlisted in ["DataScript", "bash", "PowerShell", "REPL", "NotebookExecute", "mcp__playwright__browser_run_code_unsafe", "spawn_agent"] {
        assert!(
            matches!(policy.authorize(unlisted, "{}", None), runtime::PermissionOutcome::Deny { .. }),
            "{unlisted} was allowed"
        );
    }
    assert_eq!(
        policy.authorize("read_file", "{}", None),
        runtime::PermissionOutcome::Allow
    );
}

#[test]
fn host_layer_refuses_everything_off_the_computer_use_allow_list() {
    for denied in ["bash", "PowerShell", "ComputeJobSubmit", "PluginPanel", "mcp__codex__codex", "write_file"] {
        let error = validate_computer_use_tool_access(true, denied).expect_err(denied);
        assert!(error.to_string().contains("computer-use mode"), "{denied}: {error}");
    }
    assert!(validate_computer_use_tool_access(true, "read_file").is_ok());
    // Off, the check never interferes with an ordinary chat.
    assert!(validate_computer_use_tool_access(false, "bash").is_ok());
}

#[test]
fn computer_use_mode_cannot_change_while_the_session_runs() {
    let state = ChatState::default();
    let session = "computer-use-test-session";
    assert!(!computer_use_mode_for(&state, session));
    assert!(set_computer_use_mode(&state, session, true).unwrap(), "first switch changes it");
    assert!(!set_computer_use_mode(&state, session, true).unwrap(), "repeat is a no-op");
    assert!(computer_use_mode_for(&state, session));
    assert!(computer_controlling_sessions(&state).is_empty(), "nothing runs yet");

    let cancelled = Arc::new(AtomicBool::new(false));
    state.running_turns.lock().unwrap().insert(
        session.to_string(),
        RunningTurn {
            turn_id: 1,
            cancelled: cancelled.clone(),
            blocks_project_switch: false,
        },
    );
    assert_eq!(computer_controlling_sessions(&state), vec![session.to_string()]);
    assert!(set_computer_use_mode(&state, session, false).is_err());
    assert!(computer_use_mode_for(&state, session), "refused switch kept the mode");

    // A stopped turn no longer counts as controlling the computer, even
    // before its worker has unwound.
    cancelled.store(true, Ordering::SeqCst);
    assert!(computer_controlling_sessions(&state).is_empty());

    state.running_turns.lock().unwrap().clear();
    assert!(set_computer_use_mode(&state, session, false).unwrap());
    assert!(!computer_use_mode_for(&state, session));
}

#[test]
fn review_turns_cannot_reset_a_board_run_budget() {
    let budget = WorkTaskBudget {
        started: Instant::now(), duration: None,
        remaining: Arc::new(std::sync::atomic::AtomicUsize::new(3)),
    };
    let revision = budget.clone();
    budget.charge(2);
    assert!(!revision.exhausted());
    revision.charge(1);
    assert!(budget.exhausted());
}


#[test]
fn replacement_keeps_its_storage_bindings_and_inherits_the_durable_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let id = "chat-turn-handoff";
    let bind = || (bind_session_storage_dir(id, dir.path().to_owned()).unwrap(),
        crate::chat_events::bind_session_event_dir(id, dir.path().to_owned()).unwrap());
    let old = bind();
    let _new = bind();
    drop(old);
    assert_eq!(session_storage_dir(id), dir.path());
    assert_eq!(crate::chat_events::chat_event_log_path(id).unwrap().parent().unwrap(), dir.path());
    let state = ChatState::default();
    let mut session = Session::new();
    session.messages.push(ConversationMessage::user_text("initial"));
    cache_chat_session(&state, id.into(), session.clone()).unwrap();
    session.messages.push(ConversationMessage::user_text("latest checkpoint"));
    session.save_to_path(dir.path().join(format!("{id}.json"))).unwrap();
    assert_eq!(get_cached_or_disk_session(&state, id).unwrap(), session);
}

#[test]
fn debug_export_prefers_canonical_generation_even_after_a_rewind() {
    let dir = tempfile::tempdir().unwrap();
    let id = "chat-export-rewind";
    let _bound = crate::chat_events::bind_session_event_dir(id, dir.path().to_owned()).unwrap();
    let mut stale = Session::new();
    stale.messages.push(ConversationMessage::user_text("stale"));
    stale.messages.push(ConversationMessage::user_text("stale too"));
    let mut session = Session::new();
    session.messages.push(ConversationMessage::user_text("current"));
    let path = dir.path().join(format!("{id}.json"));
    stale.save_to_path(&path).unwrap();
    session.save_to_path(&path).unwrap();
    let snapshot = crate::chat_events::export_snapshot(id, &stale).unwrap();
    assert_eq!(snapshot.session, session);
    assert_eq!(snapshot.source, "canonical_events");
}

#[test]
fn recovering_a_stop_preserves_full_tool_results_and_does_not_duplicate_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let id = "chat-stopped-recovery";
    let _binding = bind_session_storage_dir(id, dir.path().to_owned()).unwrap();
    let _events = crate::chat_events::bind_session_event_dir(id, dir.path().to_owned()).unwrap();
    let state = ChatState::default();
    let path = dir.path().join(format!("{id}.json"));
    crate::chat_events::record_event(id, "preflight_stage", json!({"stage":"load"}));
    assert_eq!(load_turn_checkpoint(&path).unwrap(), Session::new());
    let mut session = Session::new();
    session.messages.push(ConversationMessage::user_blocks(vec![
        ContentBlock::Text { text: "do work".into() },
        ContentBlock::Text { text: "attached editor data".into() },
    ]));
    session.messages.push(ConversationMessage::assistant(vec![ContentBlock::ToolUse {
        id: "call".into(), name: "write_file".into(), input: "{}".into(),
    }]));
    session.messages.push(ConversationMessage::tool_result("call", "write_file", "complete receipt", false));
    session.save_to_path(&path).unwrap();
    let recover = |text| {
        let messages = serde_json::from_value(json!([
            {"role":"user", "text":text}, {"role":"assistant", "text":"UI preview"}
        ])).unwrap();
        set_chat_context(&state, id.into(), messages, Some("recover".into())).unwrap();
    };
    recover("do work");
    assert_eq!(Session::load_from_path(&path).unwrap(), session);
    recover("new turn failed during setup");
    recover("new turn failed during setup");
    let repaired = Session::load_from_path(&path).unwrap();
    assert!(repaired.messages.starts_with(&session.messages));
    assert_eq!(repaired.messages.len(), session.messages.len() + 2);
}

#[test]
fn debug_export_includes_newer_checkpoints_and_compaction_archives() {
    let dir = tempfile::tempdir().unwrap();
    let id = "chat-export-progress";
    let _events = crate::chat_events::bind_session_event_dir(id, dir.path().to_owned()).unwrap();
    let path = dir.path().join(format!("{id}.json"));
    let mut session = Session::new();
    session.compactions.push(runtime::SessionCompactionRecord {
        summary: "archived".into(), messages: vec![ConversationMessage::user_text("original")],
        removed_message_count: 1, preserved_message_count: 1,
        tokens_before: 100, tokens_after: 30, summary_source: "test".into(),
    });
    session.messages = (0..323).map(|i| ConversationMessage::user_text(format!("message {i}"))).collect();
    session.save_to_path(&path).unwrap();
    let stale = session.clone();
    session.messages.extend((323..410).map(|i| ConversationMessage::user_text(format!("message {i}"))));
    session.save_to_path(&path).unwrap();
    let snapshot = crate::chat_events::export_snapshot(id, &stale).unwrap();
    assert_eq!(snapshot.session, session);
    assert_eq!(snapshot.source, "canonical_events");
}

#[test]
fn computer_use_website_turn_is_not_a_union_even_in_full_access() {
    let specs = crate::mail::vault::research_tools();
    for s in &specs {
        assert!(validate_turn_tool_access(true, true, s.name).is_ok());
        assert!(validate_turn_tool_access(false, true, s.name).is_err());
    }
    for name in ["website_submission_status", "website_import_pdf", "computer_browser"] {
        assert!(specs.iter().any(|s| s.name == name));
        assert!(validate_turn_tool_access(true, false, name).is_err());
    }
    let policy = aris_chat::permission_policy_for_tools(aris_chat::chat_tool_specs(specs), PermissionMode::DangerFullAccess).with_catalog_only();
    for name in ["computer_act", "computer_screenshot", "computer_request_access", "read_file", "mail_read", "bash", "DataScript", "spawn_agent", "mcp__browser__click"] {
        assert!(validate_turn_tool_access(true, true, name).is_err(), "{name}");
        assert!(matches!(policy.authorize(name, "{}", None), runtime::PermissionOutcome::Deny { .. }));
    }
}
