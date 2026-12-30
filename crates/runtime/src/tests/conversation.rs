use super::{
    assistant_output_looks_degenerate, assistant_text_from_turn_summary, build_assistant_message,
    in_flight_compactions, is_internal_continuation_message, overflow_preserve_message_count,
    parse_auto_compaction_threshold, run_compaction_singleflight,
    strip_trailing_internal_continuation_messages, ApiClient, ApiRequest, AssistantEvent,
    CompactionFlightKey, ConversationRuntime, DynamicToolRouting, DynamicToolRoutingState,
    RuntimeError, StaticToolExecutor, ToolError, ToolExecution, ToolExecutor, ToolInvocation,
    ToolMedia, ToolOutput, TurnSummary, DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD,
};
use crate::compact::CompactionTokenEstimateSource;

#[test]
fn cache_scope_is_main_only_and_compaction_notifies_only_on_commit() {
    #[derive(Default)]
    struct Client {
        scope: Option<u128>,
        commits: usize,
    }
    impl ApiClient for Client {
        fn set_prompt_cache_scope(&mut self, scope: u128) {
            self.scope = Some(scope);
        }

        fn on_session_compacted(&mut self, removed: usize) {
            assert!(removed > 0);
            self.commits += 1;
        }

        fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            assert_eq!(self.scope, None, "only the summarizer should run");
            Ok(vec![
                AssistantEvent::TextDelta("<summary>Current focus: continue the compaction work and preserve the evidence.</summary>".into()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    for config in [
        CompactionConfig::manual(None),
        CompactionConfig { max_estimated_tokens: 0, ..Default::default() },
        CompactionConfig::overflow(2),
    ] {
        let mut runtime = ConversationRuntime::new(
            preloaded_session_over_budget(), Client::default(), StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::ReadOnly), vec!["stable".into()],
        )
        .with_summarizer(Client::default())
        .with_prompt_cache_scope(123)
        .with_compaction_session_id("same-model");
        let noop = runtime.compact(CompactionConfig { max_estimated_tokens: usize::MAX, ..Default::default() });
        assert_eq!(noop.removed_message_count, 0);
        assert_eq!(runtime.api_client.commits, 0);
        let compacted = runtime.compact(config);
        assert!(compacted.removed_message_count > 0);
        assert_eq!(runtime.api_client.scope, Some(123));
        assert_eq!(runtime.api_client.commits, 1);
        assert_eq!(runtime.summarizer.as_ref().unwrap().scope, None);
        assert_eq!(runtime.summarizer.as_ref().unwrap().commits, 0);
    }
}

#[test]
fn stable_session_id_is_propagated_to_main_and_summarizer_clients() {
    #[derive(Clone)]
    struct SessionAwareClient {
        observed: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl ApiClient for SessionAwareClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Err(RuntimeError::new("not used"))
        }

        fn set_session_id(&mut self, session_id: &str) {
            self.observed
                .lock()
                .expect("session observations")
                .push(session_id.to_string());
        }
    }

    let main_ids = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let summarizer_ids = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = ConversationRuntime::new(
        Session::new(),
        SessionAwareClient {
            observed: std::sync::Arc::clone(&main_ids),
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::Allow),
        Vec::new(),
    )
    .with_summarizer(SessionAwareClient {
        observed: std::sync::Arc::clone(&summarizer_ids),
    })
    .with_compaction_session_id("chat-stable-123");

    assert_eq!(
        main_ids
            .lock()
            .expect("main session IDs")
            .last()
            .map(String::as_str),
        Some("chat-stable-123")
    );
    assert_eq!(
        summarizer_ids
            .lock()
            .expect("summarizer session IDs")
            .last()
            .map(String::as_str),
        Some("chat-stable-123")
    );
    drop(runtime);
}

#[test]
fn tool_result_listener_receives_the_post_guard_retrieval_plan() {
    struct PlanThenStop {
        calls: usize,
    }

    impl ApiClient for PlanThenStop {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "plan-1".to_string(),
                        name: "RetrievalPlan".to_string(),
                        input: serde_json::json!({
                            "clues": [
                                {"clue": "cited dataset provenance", "required": true},
                                {"clue": "weak labeling construction", "required": true},
                                {"clue": "text punctuation preprocessing", "required": true},
                                {"clue": "half nominal frame rate exclusion", "required": true}
                            ]
                        })
                        .to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Err(RuntimeError::new("stop after tool result"))
        }
    }

    let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let listener_observed = std::sync::Arc::clone(&observed);
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        PlanThenStop { calls: 0 },
        StaticToolExecutor::new().register("RetrievalPlan", |_input| Ok("{}".to_string())),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_tool_result_listener(move |block| {
        if let ContentBlock::ToolResult { output, .. } = block {
            listener_observed
                .lock()
                .expect("listener lock")
                .push(output.clone());
        }
    });

    runtime
        .run_turn("identify the paper", None)
        .expect_err("scripted second request stops the turn");
    let output = observed
        .lock()
        .expect("listener lock")
        .first()
        .cloned()
        .expect("canonical tool result");
    let output: serde_json::Value = serde_json::from_str(&output).expect("plan output JSON");
    assert_eq!(output["status"], "locked");
    assert_eq!(output["candidateEvidence"]["summary"]["cluesLocked"], true);
}

#[test]
fn a_finished_tool_group_is_announced_before_the_next_group_runs() {
    struct TwoToolsThenStop {
        calls: usize,
    }

    impl ApiClient for TwoToolsThenStop {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "fast-1".to_string(),
                        name: "fast".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::ToolUse {
                        id: "slow-2".to_string(),
                        name: "slow".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Err(RuntimeError::new("stop after tool results"))
        }
    }

    // Serial tools run as separate groups. The UI used to receive no result
    // until every group of the message had finished, so a quick call sat
    // behind a slow sibling looking "running".
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let slow_log = std::sync::Arc::clone(&log);
    let listener_log = std::sync::Arc::clone(&log);
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        TwoToolsThenStop { calls: 0 },
        StaticToolExecutor::new()
            .register("fast", |_input| Ok("fast done".to_string()))
            .register("slow", move |_input| {
                slow_log.lock().expect("log").push("run:slow".to_string());
                Ok("slow done".to_string())
            }),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_tool_result_listener(move |block| {
        if let ContentBlock::ToolResult { tool_use_id, .. } = block {
            listener_log
                .lock()
                .expect("log")
                .push(format!("result:{tool_use_id}"));
        }
    });

    runtime
        .run_turn("run both", None)
        .expect_err("scripted second request stops the turn");
    assert_eq!(
        *log.lock().expect("log"),
        vec![
            "result:fast-1".to_string(),
            "run:slow".to_string(),
            "result:slow-2".to_string(),
        ],
        "each result is announced once, as soon as its group finishes"
    );
}

#[test]
fn concurrent_identical_compactions_share_one_in_flight_summary() {
    let key = CompactionFlightKey {
        session_id: "single-flight-session".to_string(),
        slice_hash: [0x5a; 32],
    };
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();

    let leader_key = key.clone();
    let leader_calls = std::sync::Arc::clone(&calls);
    let leader = std::thread::spawn(move || {
        run_compaction_singleflight(leader_key, || {
            leader_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            started_tx.send(()).expect("announce leader");
            release_rx.recv().expect("release leader");
            Some(Some(("<summary>shared</summary>".to_string(), Some(7))))
        })
    });
    started_rx.recv().expect("leader should start");

    let follower_key = key.clone();
    let follower_calls = std::sync::Arc::clone(&calls);
    let follower = std::thread::spawn(move || {
        run_compaction_singleflight(follower_key, || {
            follower_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(Some(("<summary>duplicate</summary>".to_string(), Some(99))))
        })
    });

    let mut follower_registered = false;
    for _ in 0..1_000 {
        let strong_count = in_flight_compactions()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .map_or(0, std::sync::Arc::strong_count);
        if strong_count >= 3 {
            follower_registered = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        follower_registered,
        "the duplicate caller should join the existing flight"
    );
    release_tx.send(()).expect("release compaction");

    let leader_result = leader.join().expect("leader thread");
    let follower_result = follower.join().expect("follower thread");
    assert_eq!(leader_result, follower_result);
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "only the flight leader may invoke the summarizer"
    );
    assert!(
        !in_flight_compactions()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&key),
        "completed flights must not leak into later compactions"
    );
}

// The CLI's Opus 4.8 to 4.7 fallback keys off this flag.
#[test]
fn runtime_error_model_unavailable_flag() {
    assert!(!RuntimeError::new("boom").is_model_unavailable());
    assert!(RuntimeError::model_unavailable("model x not found").is_model_unavailable());
}

#[test]
fn turn_summary_assistant_text_omits_superseded_steps() {
    let summary = TurnSummary {
        assistant_messages: vec![
            ConversationMessage::assistant(vec![
                ContentBlock::Text {
                    text: "Checking files.".to_string(),
                },
                ContentBlock::ToolUse {
                    id: "tool-1".to_string(),
                    name: "read_file".to_string(),
                    input: "{}".to_string(),
                },
            ]),
            ConversationMessage::assistant(vec![
                ContentBlock::Thinking {
                    thinking: "private reasoning".to_string(),
                    signature: String::new(),
                },
                ContentBlock::Text {
                    text: "Fix complete.".to_string(),
                },
            ]),
        ],
        tool_results: Vec::new(),
        iterations: 2,
        usage: TokenUsage::default(),
        auto_compaction: None,
        delivery_checkpoint: None,
        outcome: crate::TurnOutcome::Completed,
        answer_start: None,
    };

    assert_eq!(
        assistant_text_from_turn_summary(&summary),
        "Fix complete."
    );
}

#[test]
fn overflow_preserves_the_current_and_previous_user_turns() {
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("older request"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "older answer".to_string(),
        }]));
    session
        .messages
        .push(ConversationMessage::user_text("previous request"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "previous answer".to_string(),
        }]));
    session
        .messages
        .push(ConversationMessage::user_text("current request"));

    assert_eq!(overflow_preserve_message_count(&session), 3);
}

#[test]
fn turn_summary_assistant_text_falls_back_to_thinking_only_output() {
    let summary = TurnSummary {
        assistant_messages: vec![ConversationMessage::assistant(vec![
            ContentBlock::Thinking {
                thinking: "Visible answer streamed as reasoning_content.".to_string(),
                signature: String::new(),
            },
        ])],
        tool_results: Vec::new(),
        iterations: 1,
        usage: TokenUsage::default(),
        auto_compaction: None,
        delivery_checkpoint: None,
        outcome: crate::TurnOutcome::Completed,
        answer_start: None,
    };

    assert_eq!(
        assistant_text_from_turn_summary(&summary),
        "Visible answer streamed as reasoning_content."
    );
}

#[test]
fn summary_prompts_name_the_reasoning_label_and_keep_research_state() {
    // The prompts are raw strings and cannot interpolate the label, so pin that
    // the text they tell the summarizer about is the text it will see.
    for prompt in [super::SUMMARY_SYSTEM_PROMPT, super::MAP_SUMMARY_SYSTEM_PROMPT] {
        assert!(prompt.contains(super::SUMMARY_REASONING_LABEL), "{prompt}");
        assert!(prompt.contains("arXiv IDs"), "{prompt}");
        // Summary-aware clients recognize compaction requests by this phrase.
        assert!(prompt.contains("compacting a long coding-assistant conversation"));
    }
    assert!(super::SUMMARY_SYSTEM_PROMPT.contains("## Research State"));
}

#[test]
fn summarizer_transcript_labels_and_bounds_reasoning() {
    let reasoning = format!("{}Settled on the loader fix.", "maybe the cache is stale. ".repeat(400));
    let segments = super::build_transcript_segments(&[
        ConversationMessage::assistant(vec![
            ContentBlock::Thinking {
                thinking: reasoning,
                signature: String::new(),
            },
            ContentBlock::ToolUse {
                id: "tool-1".to_string(),
                name: "read_file".to_string(),
                input: "{}".to_string(),
            },
        ]),
        ConversationMessage::assistant(vec![
            ContentBlock::Thinking {
                thinking: "   ".to_string(),
                signature: String::new(),
            },
            ContentBlock::Text {
                text: "The loader is fixed.".to_string(),
            },
        ]),
    ]);

    let reasoning_line = segments[0]
        .lines()
        .next()
        .expect("reasoning line");
    assert!(
        reasoning_line.starts_with("assistant: [reasoning, not shown to the user] …"),
        "{reasoning_line}"
    );
    // The tail survives: it is what led to the next action.
    assert!(reasoning_line.ends_with("Settled on the loader fix."));
    assert!(reasoning_line.chars().count() < super::MAX_SUMMARY_REASONING_CHARS + 80);
    // Blank reasoning adds nothing; the visible answer is unlabelled.
    assert_eq!(segments[1], "assistant: The loader is fixed.");
}

fn reasoning_step(thinking: &str, tool_id: &str) -> ConversationMessage {
    ConversationMessage::assistant(vec![
        ContentBlock::Thinking {
            thinking: thinking.to_string(),
            signature: String::new(),
        },
        ContentBlock::ToolUse {
            id: tool_id.to_string(),
            name: "read_file".to_string(),
            input: "{}".to_string(),
        },
    ])
}

fn summary_of(assistant_messages: Vec<ConversationMessage>) -> TurnSummary {
    TurnSummary {
        iterations: assistant_messages.len(),
        assistant_messages,
        tool_results: Vec::new(),
        usage: TokenUsage::default(),
        auto_compaction: None,
        delivery_checkpoint: None,
        outcome: crate::TurnOutcome::Completed,
        answer_start: None,
    }
}

#[test]
fn turn_summary_assistant_text_omits_reasoning_from_tool_steps() {
    // A reasoning model's tool loop: thinking + tool call, twice, then the
    // answer. The thinking is chain of thought, not part of the answer the
    // Reviewer judges or a review revision writes back into the session.
    let summary = summary_of(vec![
        reasoning_step("I should read the config first.", "tool-1"),
        reasoning_step("The config is wrong; check the loader next.", "tool-2"),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "Fix complete.".to_string(),
        }]),
    ]);

    assert_eq!(assistant_text_from_turn_summary(&summary), "Fix complete.");
}

#[test]
fn turn_summary_assistant_text_uses_reasoning_only_for_the_closing_message() {
    // The closing message streamed its answer as reasoning_content.
    let summary = summary_of(vec![
        ConversationMessage::assistant(vec![
            ContentBlock::Text {
                text: "Checking files.".to_string(),
            },
            ContentBlock::ToolUse {
                id: "tool-1".to_string(),
                name: "read_file".to_string(),
                input: "{}".to_string(),
            },
        ]),
        ConversationMessage::assistant(vec![ContentBlock::Thinking {
            thinking: "The chart shows a rising trend.".to_string(),
            signature: String::new(),
        }]),
    ]);
    assert_eq!(
        assistant_text_from_turn_summary(&summary),
        "The chart shows a rising trend."
    );

    // A turn that stopped on a tool step has no answer; its reasoning is not one.
    let stopped = summary_of(vec![reasoning_step("Read the file next.", "tool-1")]);
    assert_eq!(assistant_text_from_turn_summary(&stopped), "");
}

#[test]
fn repeated_single_word_output_is_rejected() {
    let error = build_assistant_message(vec![
        AssistantEvent::TextDelta("loop ".repeat(120)),
        AssistantEvent::MessageStop,
    ])
    .expect_err("degenerate output should fail");

    assert!(error.to_string().contains("repeated text"));
}

#[test]
fn repeated_reasoning_output_is_rejected() {
    let error = build_assistant_message(vec![
        AssistantEvent::Thinking {
            thinking: "wait ".repeat(120),
            signature: String::new(),
        },
        AssistantEvent::MessageStop,
    ])
    .expect_err("degenerate reasoning output should fail");

    assert!(error.to_string().contains("repeated text"));
}

#[test]
fn repetition_guard_allows_normal_text() {
    let normal = vec![ContentBlock::Text {
        text: "Context context context matters, but this sentence has enough variety to be a normal explanation.".to_string(),
    }];
    assert!(!assistant_output_looks_degenerate(&normal));

    let numeric_table = vec![ContentBlock::Text {
        text: "0 ".repeat(120),
    }];
    assert!(!assistant_output_looks_degenerate(&numeric_table));
}

use crate::compact::CompactionConfig;
use crate::config::{RuntimeFeatureConfig, RuntimeHookConfig};
use crate::permissions::{
    PermissionMode, PermissionPolicy, PermissionPromptDecision, PermissionPrompter,
    PermissionRequest,
};
use crate::prompt::{ProjectContext, SystemPromptBuilder};
use crate::session::{ContentBlock, ConversationMessage, MessageRole, Session};
use crate::usage::TokenUsage;
use std::path::PathBuf;

struct ScriptedApiClient {
    call_count: usize,
}

impl ApiClient for ScriptedApiClient {
    fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        self.call_count += 1;
        match self.call_count {
            1 => {
                assert!(request
                    .messages
                    .iter()
                    .any(|message| message.role == MessageRole::User));
                Ok(vec![
                    AssistantEvent::TextDelta("Let me calculate that.".to_string()),
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "add".to_string(),
                        input: "2,2".to_string(),
                    },
                    AssistantEvent::Usage(TokenUsage {
                        input_tokens: 20,
                        output_tokens: 6,
                        cache_creation_input_tokens: 1,
                        cache_read_input_tokens: 2,
                    }),
                    AssistantEvent::MessageStop,
                ])
            }
            2 => {
                let last_message = request
                    .messages
                    .last()
                    .expect("tool result should be present");
                assert_eq!(last_message.role, MessageRole::Tool);
                Ok(vec![
                    AssistantEvent::TextDelta("The answer is 4.".to_string()),
                    AssistantEvent::Usage(TokenUsage {
                        input_tokens: 24,
                        output_tokens: 4,
                        cache_creation_input_tokens: 1,
                        cache_read_input_tokens: 3,
                    }),
                    AssistantEvent::MessageStop,
                ])
            }
            _ => Err(RuntimeError::new("unexpected extra API call")),
        }
    }
}

struct PromptAllowOnce;

impl PermissionPrompter for PromptAllowOnce {
    fn decide(&mut self, request: &PermissionRequest) -> PermissionPromptDecision {
        assert_eq!(request.tool_name, "add");
        PermissionPromptDecision::Allow
    }
}

#[test]
fn runs_user_to_tool_to_result_loop_end_to_end_and_tracks_usage() {
    let api_client = ScriptedApiClient { call_count: 0 };
    let tool_executor = StaticToolExecutor::new().register("add", |input| {
        let total = input
            .split(',')
            .map(|part| part.parse::<i32>().expect("input must be valid integer"))
            .sum::<i32>();
        Ok(total.to_string())
    });
    let permission_policy = PermissionPolicy::new(PermissionMode::WorkspaceWrite);
    let system_prompt = SystemPromptBuilder::new()
        .with_project_context(ProjectContext {
            cwd: PathBuf::from("/tmp/project"),
            current_date: "2026-03-31".to_string(),
            git_status: None,
            git_diff: None,
            directory_tree: None,
            instruction_files: Vec::new(),
        })
        .with_os("linux", "6.8")
        .build();
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        api_client,
        tool_executor,
        permission_policy,
        system_prompt,
    );

    let summary = runtime
        .run_turn("what is 2 + 2?", Some(&mut PromptAllowOnce))
        .expect("conversation loop should succeed");

    assert_eq!(summary.iterations, 2);
    assert_eq!(summary.assistant_messages.len(), 2);
    assert_eq!(summary.tool_results.len(), 1);
    assert_eq!(runtime.session().messages.len(), 4);
    assert_eq!(summary.usage.output_tokens, 10);
    assert_eq!(summary.auto_compaction, None);
    assert!(matches!(
        runtime.session().messages[1].blocks[1],
        ContentBlock::ToolUse { .. }
    ));
    assert!(matches!(
        runtime.session().messages[2].blocks[0],
        ContentBlock::ToolResult {
            is_error: false,
            ..
        }
    ));
}

#[test]
fn repeated_browser_backend_timeout_stops_before_another_remote_call() {
    struct BrowserTimeoutApi {
        calls: usize,
    }

    impl ApiClient for BrowserTimeoutApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            let input = match self.calls {
                1 => r#"{"query":"a broad topic","limit":20}"#,
                // Equivalent JSON with a different key order must still be
                // treated as the same request.
                2 => r#"{"limit":20,"query":"a broad topic"}"#,
                _ => return Err(RuntimeError::new("the timeout loop was not stopped")),
            };
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: format!("browser-{}", self.calls),
                    name: "browser".to_string(),
                    input: input.to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }

    struct BrowserTimeoutExecutor {
        executions: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl ToolExecutor for BrowserTimeoutExecutor {
        fn execute(&mut self, _tool_name: &str, _input: &str) -> Result<String, ToolError> {
            self.executions
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(ToolError::new(
                "TimeoutError: browserBackend.callTool: Timeout 30000ms exceeded.",
            ))
        }
    }

    let executions = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        BrowserTimeoutApi { calls: 0 },
        BrowserTimeoutExecutor {
            executions: std::sync::Arc::clone(&executions),
        },
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_focus_nudge(false)
    .with_evidence_guard_mode(crate::EvidenceGuardMode::Off);

    let error = runtime
        .run_turn("search the web", None)
        .expect_err("an identical browser timeout retry must be stopped");
    assert!(error.to_string().contains("retry was stopped"));
    assert_eq!(
        executions.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the second invocation must not reach the browser backend"
    );
    assert!(runtime.session().messages.iter().any(|message| {
        message.blocks.iter().any(|block| {
            matches!(block, ContentBlock::ToolResult { output, is_error: true, .. }
                if output.contains("already timed out in the browser backend"))
        })
    }));
}

#[test]
fn read_file_image_result_is_split_into_a_tool_result_and_an_image_block() {
    struct AllowReadFile;
    impl PermissionPrompter for AllowReadFile {
        fn decide(&mut self, request: &PermissionRequest) -> PermissionPromptDecision {
            assert_eq!(request.tool_name, "read_file");
            PermissionPromptDecision::Allow
        }
    }

    struct ReadsFileThenAnswersApiClient {
        call_count: usize,
    }
    impl ApiClient for ReadsFileThenAnswersApiClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.call_count += 1;
            match self.call_count {
                1 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "read_file".to_string(),
                        input: r#"{"path":"photo.jpg"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                2 => Ok(vec![
                    AssistantEvent::TextDelta("It's a photo.".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                _ => Err(RuntimeError::new("unexpected extra API call")),
            }
        }
    }

    let api_client = ReadsFileThenAnswersApiClient { call_count: 0 };
    let tool_executor = StaticToolExecutor::new().register("read_file", |_input| {
        Ok(r#"{"type":"image","filePath":"/tmp/photo.jpg","mediaType":"image/png","base64":"aGVsbG8=","bytes":5}"#
            .to_string())
    });
    let permission_policy = PermissionPolicy::new(PermissionMode::WorkspaceWrite);
    let system_prompt = SystemPromptBuilder::new()
        .with_project_context(ProjectContext {
            cwd: PathBuf::from("/tmp/project"),
            current_date: "2026-03-31".to_string(),
            git_status: None,
            git_diff: None,
            directory_tree: None,
            instruction_files: Vec::new(),
        })
        .with_os("linux", "6.8")
        .build();
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        api_client,
        tool_executor,
        permission_policy,
        system_prompt,
    );

    runtime
        .run_turn("what's in this image?", Some(&mut AllowReadFile))
        .expect("conversation loop should succeed");

    let tool_message_blocks = &runtime.session().messages[2].blocks;
    assert_eq!(
        tool_message_blocks.len(),
        2,
        "expected a text summary plus an image block"
    );
    match &tool_message_blocks[0] {
        ContentBlock::ToolResult {
            is_error, output, ..
        } => {
            assert!(!is_error);
            assert!(
                !output.contains("base64"),
                "the raw base64 must not leak into the text summary"
            );
        }
        other => panic!("expected a ToolResult, got {other:?}"),
    }
    match &tool_message_blocks[1] {
        ContentBlock::Image { media_type, data } => {
            assert_eq!(media_type, "image/png");
            assert_eq!(data, "aGVsbG8=");
        }
        other => panic!("expected an Image block, got {other:?}"),
    }
}

#[test]
fn rendered_pdf_pages_reach_the_model_as_image_blocks_with_ocr_text() {
    struct ReadsPagesThenAnswers {
        calls: usize,
    }
    impl ApiClient for ReadsPagesThenAnswers {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "pages-1".to_string(),
                        name: "read_pdf_pages".to_string(),
                        input: r#"{"path":"review.pdf","pages":"1-2","ocr":true}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                2 => Ok(vec![
                    AssistantEvent::TextDelta("Read both pages.".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                _ => Err(RuntimeError::new("unexpected extra API call")),
            }
        }
    }

    let tool_executor = StaticToolExecutor::new().register("read_pdf_pages", |_input| {
        Ok(r#"{"type":"pdf_pages","filePath":"/tmp/review.pdf","pageCount":5,"renderer":"the Windows PDF renderer","dpi":130,
"pages":[{"page":1,"mediaType":"image/png","bytes":3,"base64":"UEFHRTE=","ocrText":"审稿意见：方法部分"},
{"page":2,"mediaType":"image/png","bytes":3,"base64":"UEFHRTI="}],"ocrEngine":"Windows OCR","warnings":[]}"#
            .to_string())
    });
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ReadsPagesThenAnswers { calls: 0 },
        tool_executor,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    );
    runtime.run_turn("read the scanned review", None).expect("turn");

    let blocks = &runtime.session().messages[2].blocks;
    assert_eq!(blocks.len(), 3, "a text summary plus one image per page: {blocks:?}");
    match &blocks[0] {
        ContentBlock::ToolResult { is_error, output, .. } => {
            assert!(!is_error);
            assert!(!output.contains("UEFHRTE="), "base64 must not stay in the text: {output}");
            assert!(output.contains("Rendered page(s) 1-2"), "{output}");
            assert!(output.contains("审稿意见：方法部分"), "{output}");
        }
        other => panic!("expected a ToolResult, got {other:?}"),
    }
    assert!(matches!(&blocks[1], ContentBlock::Image { data, .. } if data == "UEFHRTE="));
    assert!(matches!(&blocks[2], ContentBlock::Image { data, .. } if data == "UEFHRTI="));
}

#[test]
fn unreadable_pdf_text_publishes_the_page_view_tool_for_the_next_step() {
    #[derive(Clone)]
    struct RoutingClient {
        calls: usize,
        active_history: std::sync::Arc<std::sync::Mutex<Vec<std::collections::BTreeSet<String>>>>,
    }
    impl ApiClient for RoutingClient {
        fn set_active_tools(&mut self, tool_names: Option<&std::collections::BTreeSet<String>>) {
            self.active_history
                .lock()
                .expect("active history")
                .push(tool_names.cloned().unwrap_or_default());
        }
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "read-1".to_string(),
                        name: "read_file".to_string(),
                        input: r#"{"path":"scan.pdf"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            } else {
                Ok(vec![
                    AssistantEvent::TextDelta("viewing pages".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }
    }

    let scanned = crate::pdf_text::PdfTextExtraction {
        text: String::new(),
        page_lines: vec![],
        metadata: crate::pdf_text::PdfExtractionMetadata {
            method: "pdf_extract".to_string(),
            quality: crate::pdf_text::PdfTextQuality::NoText,
            warnings: Vec::new(),
            page_count: Some(3),
            pages_without_text: vec![1, 2, 3],
            returned_pages: vec![],
            suspicious_pages: vec![],
            exact_content_verified: false,
            verification_hint: String::new(),
        },
    }
    .text_for_reading();
    let history = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let tools = StaticToolExecutor::new().register("read_file", move |_| {
        Ok(serde_json::json!({ "type": "text", "file": { "content": scanned.clone() } }).to_string())
    });
    let routing = DynamicToolRouting {
        catalog: ["read_file", "read_pdf_pages"].into_iter().map(str::to_string).collect(),
        active: ["read_file"].into_iter().map(str::to_string).collect(),
        pinned: ["read_file"].into_iter().map(str::to_string).collect(),
        max_active: 24,
    };
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        RoutingClient { calls: 0, active_history: history.clone() },
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_dynamic_tool_routing(routing);

    runtime.run_turn("read scan.pdf", None).expect("turn");
    let history = history.lock().expect("active history");
    assert!(!history[0].contains("read_pdf_pages"), "{history:?}");
    assert_eq!(history.len(), 1, "the schema must stay frozen within the turn: {history:?}");
    assert!(runtime
        .dynamic_tool_routing_carry_forward()
        .contains("read_pdf_pages"));
}

#[test]
fn rich_tool_output_keeps_mcp_image_even_when_tool_reports_error() {
    struct RichExecutor;
    impl ToolExecutor for RichExecutor {
        fn execute(&mut self, _tool_name: &str, _input: &str) -> Result<String, ToolError> {
            Ok("legacy text".to_string())
        }

        fn execute_output_with_id(
            &mut self,
            _tool_use_id: &str,
            _tool_name: &str,
            _input: &str,
        ) -> Result<ToolOutput, ToolError> {
            Ok(ToolOutput {
                text: "assertion failed".to_string(),
                media: vec![ToolMedia::Image {
                    media_type: "image/png".to_string(),
                    data: "aGVsbG8=".to_string(),
                }],
                reported_error: true,
                evidence_text: None,
            })
        }

        fn execute_output_batch(
            &mut self,
            invocations: &[ToolInvocation],
        ) -> Vec<Result<ToolOutput, ToolError>> {
            invocations
                .iter()
                .map(|invocation| {
                    self.execute_output_with_id(
                        &invocation.tool_use_id,
                        &invocation.tool_name,
                        &invocation.input,
                    )
                })
                .collect()
        }
    }

    struct ToolThenStop {
        calls: usize,
    }
    impl ApiClient for ToolThenStop {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "mcp-1".to_string(),
                        name: "mcp__playwright__screenshot".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            } else {
                Err(RuntimeError::new("stop after rich result"))
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ToolThenStop { calls: 0 },
        RichExecutor,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    );
    runtime
        .run_turn("inspect the page", None)
        .expect_err("second scripted request stops the turn");

    let blocks = &runtime.session().messages[2].blocks;
    assert!(matches!(
        blocks.first(),
        Some(ContentBlock::ToolResult {
            is_error: true,
            output,
            ..
        }) if output.contains("assertion failed")
    ));
    assert!(matches!(
        blocks.get(1),
        Some(ContentBlock::Image { media_type, data })
            if media_type == "image/png" && data == "aGVsbG8="
    ));
}

#[test]
fn records_denied_tool_results_when_prompt_rejects() {
    struct RejectPrompter;
    impl PermissionPrompter for RejectPrompter {
        fn decide(&mut self, _request: &PermissionRequest) -> PermissionPromptDecision {
            PermissionPromptDecision::Deny {
                reason: "not now".to_string(),
            }
        }
    }

    struct SingleCallApiClient;
    impl ApiClient for SingleCallApiClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            if request
                .messages
                .iter()
                .any(|message| message.role == MessageRole::Tool)
            {
                return Ok(vec![
                    AssistantEvent::TextDelta("I could not use the tool.".to_string()),
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: "tool-1".to_string(),
                    name: "blocked".to_string(),
                    input: "secret".to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        SingleCallApiClient,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("use the tool", Some(&mut RejectPrompter))
        .expect("conversation should continue after denied tool");

    assert_eq!(summary.tool_results.len(), 1);
    assert!(matches!(
        &summary.tool_results[0].blocks[0],
        ContentBlock::ToolResult { is_error: true, output, .. } if output == "not now"
    ));
}

#[test]
fn context_overflow_force_compacts_and_retries() {
    // First request is rejected for exceeding the model's context window;
    // the loop must force-compact the (compactable) session and retry,
    // succeeding on the second attempt.
    struct OverflowThenSucceedClient {
        calls: usize,
    }
    impl ApiClient for OverflowThenSucceedClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                Err(RuntimeError::context_overflow(
                    "OpenAI API error 400: context window exceeds limit (2013)",
                ))
            } else {
                Ok(vec![
                    AssistantEvent::TextDelta("recovered".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }
    }

    // Preload enough history that compaction can actually remove messages.
    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("q1 ".repeat(50)),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "a1 ".repeat(50),
        }]),
        ConversationMessage::user_text("q2 ".repeat(50)),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "a2 ".repeat(50),
        }]),
    ];

    let mut runtime = ConversationRuntime::new(
        session,
        OverflowThenSucceedClient { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("q3", None)
        .expect("loop should recover after force-compaction");

    // Two stream attempts: overflow, then success.
    assert_eq!(summary.iterations, 2);
    assert_eq!(assistant_text_from_turn_summary(&summary), "recovered");
    // Preserve the immediately preceding q2/a2 exchange verbatim while
    // summarizing the older q1/a1 exchange.
    assert_eq!(
        summary
            .auto_compaction
            .expect("a compaction should have happened")
            .removed_message_count,
        2
    );
}

#[test]
fn context_overflow_compacts_a_long_active_tool_loop() {
    use std::cell::RefCell;
    use std::rc::Rc;

    struct OverflowAfterToolLoopClient {
        calls: usize,
        message_counts: Rc<RefCell<Vec<usize>>>,
        request_tokens: Rc<RefCell<Vec<usize>>>,
    }
    impl ApiClient for OverflowAfterToolLoopClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.message_counts
                .borrow_mut()
                .push(request.messages.len());
            self.request_tokens
                .borrow_mut()
                .push(crate::estimate_session_tokens(&Session {
                    version: 1,
                    messages: request.messages.clone(),
                    compactions: Vec::new(),
                }));
            self.calls += 1;
            if self.calls <= 12 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: format!("tool-{}", self.calls),
                        name: "echo".to_string(),
                        input: "large diagnostic request".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            if self.calls == 13 {
                return Err(RuntimeError::context_overflow(
                    "context window exceeds limit after a long tool loop",
                ));
            }
            Ok(vec![
                AssistantEvent::TextDelta("recovered after compaction".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let message_counts = Rc::new(RefCell::new(Vec::new()));
    let request_tokens = Rc::new(RefCell::new(Vec::new()));
    let client = OverflowAfterToolLoopClient {
        calls: 0,
        message_counts: Rc::clone(&message_counts),
        request_tokens: Rc::clone(&request_tokens),
    };
    let tools =
        StaticToolExecutor::new().register("echo", |_| Ok("diagnostic output ".repeat(1_000)));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        client,
        tools,
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("investigate the failure", None)
        .expect("overflow recovery should summarize the earlier active tool loop");

    let counts = message_counts.borrow();
    let tokens = request_tokens.borrow();
    assert_eq!(counts.len(), 14);
    assert_eq!(tokens.len(), 14);
    assert!(
        counts[13] < counts[12],
        "the retry must send fewer messages than the rejected request: {counts:?}"
    );
    assert!(
        tokens[13] < tokens[12],
        "the retry must send fewer tokens than the rejected request: {tokens:?}"
    );
    assert!(
        summary
            .auto_compaction
            .is_some_and(|event| event.removed_message_count > 0),
        "the active tool loop should have been compacted"
    );
}

#[test]
fn system_prompt_overhead_triggers_preflight_compaction() {
    use std::cell::Cell;
    use std::rc::Rc;

    struct InspectClient(Rc<Cell<usize>>);
    impl ApiClient for InspectClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.0.set(request.messages.len());
            Ok(vec![
                AssistantEvent::TextDelta("ok".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("u".repeat(1_000)),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "a".repeat(1_000),
        }]),
        ConversationMessage::user_text("u".repeat(1_000)),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "a".repeat(1_000),
        }]),
    ];
    let seen_message_count = Rc::new(Cell::new(usize::MAX));
    let mut runtime = ConversationRuntime::new(
        session,
        InspectClient(Rc::clone(&seen_message_count)),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".repeat(500)],
    )
    .with_context_compaction_estimated_tokens_threshold(1_300);

    runtime
        .run_turn("continue", None)
        .expect("system-prompt-aware preflight compaction should succeed");
    assert!(
        seen_message_count.get() < 5,
        "system prompt overhead should trigger compaction before the request"
    );
}

#[test]
fn context_overflow_surfaces_error_when_irreducible() {
    // A single oversized turn cannot be compacted further, so the error
    // must surface instead of looping forever.
    struct AlwaysOverflowClient;
    impl ApiClient for AlwaysOverflowClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Err(RuntimeError::context_overflow("context length exceeded"))
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        AlwaysOverflowClient,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".to_string()],
    );

    let error = runtime
        .run_turn("only message", None)
        .expect_err("an irreducible overflow must surface");
    assert!(error.is_context_overflow());
}

#[test]
fn transient_network_errors_retry_three_times_before_success() {
    struct NetworkFlakyClient {
        calls: usize,
    }
    impl ApiClient for NetworkFlakyClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls <= 3 {
                Err(RuntimeError::new("connection reset by peer"))
            } else {
                Ok(vec![
                    AssistantEvent::TextDelta("recovered".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        NetworkFlakyClient { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("hello", None)
        .expect("third retry should recover a transient network failure");

    assert_eq!(assistant_text_from_turn_summary(&summary), "recovered");
    assert_eq!(summary.iterations, 4);
}

/// new-api relays an upstream rejection it could not classify — including a
/// context-window overflow — as a bare 502 with no context/length/token keyword
/// anywhere in the body, so `is_context_overflow()` is false and the strict
/// force-compact branch never fires. Measured on gpt-5.6 at ~395k tokens.
const OPAQUE_GATEWAY_502: &str = concat!(
    "OpenAI API error 502: {\"error\":{\"message\":\"openai_error\",",
    "\"type\":\"bad_response_status_code\",\"param\":\"\",",
    "\"code\":\"bad_response_status_code\"}}"
);

fn session_with_four_large_turns() -> Session {
    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("q1 ".repeat(200)),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "a1 ".repeat(200),
        }]),
        ConversationMessage::user_text("q2 ".repeat(200)),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "a2 ".repeat(200),
        }]),
    ];
    session
}

#[test]
fn opaque_gateway_failure_on_a_large_request_escalates_to_compaction() {
    use std::cell::Cell;
    use std::rc::Rc;

    struct OpaqueGatewayClient {
        calls: Rc<Cell<usize>>,
        fail_through: usize,
    }
    impl ApiClient for OpaqueGatewayClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls.set(self.calls.get() + 1);
            if self.calls.get() <= self.fail_through {
                Err(RuntimeError::new(OPAQUE_GATEWAY_502))
            } else {
                Ok(vec![
                    AssistantEvent::TextDelta("recovered".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }
    }

    let calls = Rc::new(Cell::new(0));
    // Budget is above the session estimate (so the proactive pass stays out of
    // the way) but no more than 2x it, so the request counts as near-budget.
    let mut runtime = ConversationRuntime::new(
        session_with_four_large_turns(),
        OpaqueGatewayClient {
            calls: Rc::clone(&calls),
            fail_through: 4,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000);

    let summary = runtime
        .run_turn("q3", None)
        .expect("an opaque 502 on a large request should compact and recover");

    // Three plain transient retries, then the escalation, then success.
    assert_eq!(calls.get(), 5);
    assert_eq!(assistant_text_from_turn_summary(&summary), "recovered");
    assert!(
        summary
            .auto_compaction
            .expect("the escalation should have compacted")
            .removed_message_count
            > 0
    );
}

#[test]
fn opaque_gateway_failure_on_a_small_request_stays_transient() {
    use std::cell::Cell;
    use std::rc::Rc;

    // Same gateway shape, but a session nowhere near the budget: this is an
    // ordinary upstream blip and must never cost the user context.
    struct AlwaysFailingClient {
        calls: Rc<Cell<usize>>,
    }
    impl ApiClient for AlwaysFailingClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls.set(self.calls.get() + 1);
            Err(RuntimeError::new(OPAQUE_GATEWAY_502))
        }
    }

    let calls = Rc::new(Cell::new(0));
    let mut runtime = ConversationRuntime::new(
        session_with_four_large_turns(),
        AlwaysFailingClient {
            calls: Rc::clone(&calls),
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(10_000_000);

    let error = runtime
        .run_turn("q3", None)
        .expect_err("an irreducible opaque failure should surface");

    // Four attempts (initial + 3 transient retries) and no escalation.
    assert_eq!(calls.get(), 4);
    assert!(error.to_string().contains("bad_response_status_code"));
}

#[test]
fn runtime_error_context_overflow_flag() {
    assert!(!RuntimeError::new("boom").is_context_overflow());
    assert!(RuntimeError::context_overflow("too long").is_context_overflow());
}

#[test]
fn denies_tool_use_when_pre_tool_hook_blocks() {
    struct SingleCallApiClient;
    impl ApiClient for SingleCallApiClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            if request
                .messages
                .iter()
                .any(|message| message.role == MessageRole::Tool)
            {
                return Ok(vec![
                    AssistantEvent::TextDelta("blocked".to_string()),
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: "tool-1".to_string(),
                    name: "blocked".to_string(),
                    input: r#"{"path":"secret.txt"}"#.to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new_with_features(
        Session::new(),
        SingleCallApiClient,
        StaticToolExecutor::new().register("blocked", |_input| {
            panic!("tool should not execute when hook denies")
        }),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
        RuntimeFeatureConfig::default().with_hooks(RuntimeHookConfig::new(
            vec![shell_snippet("printf 'blocked by hook'; exit 2")],
            Vec::new(),
        )),
    );

    let summary = runtime
        .run_turn("use the tool", None)
        .expect("conversation should continue after hook denial");

    assert_eq!(summary.tool_results.len(), 1);
    let ContentBlock::ToolResult {
        is_error, output, ..
    } = &summary.tool_results[0].blocks[0]
    else {
        panic!("expected tool result block");
    };
    assert!(
        *is_error,
        "hook denial should produce an error result: {output}"
    );
    assert!(
        output.contains("denied tool") || output.contains("blocked by hook"),
        "unexpected hook denial output: {output:?}"
    );
}

#[test]
fn appends_post_tool_hook_feedback_to_tool_result() {
    struct TwoCallApiClient {
        calls: usize,
    }

    impl ApiClient for TwoCallApiClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "add".to_string(),
                        input: r#"{"lhs":2,"rhs":2}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                2 => {
                    assert!(request
                        .messages
                        .iter()
                        .any(|message| message.role == MessageRole::Tool));
                    Ok(vec![
                        AssistantEvent::TextDelta("done".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
                _ => Err(RuntimeError::new("unexpected extra API call")),
            }
        }
    }

    let mut runtime = ConversationRuntime::new_with_features(
        Session::new(),
        TwoCallApiClient { calls: 0 },
        StaticToolExecutor::new().register("add", |_input| Ok("4".to_string())),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
        RuntimeFeatureConfig::default().with_hooks(RuntimeHookConfig::new(
            vec![shell_snippet("printf 'pre hook ran'")],
            vec![shell_snippet("printf 'post hook ran'")],
        )),
    );

    let summary = runtime
        .run_turn("use add", None)
        .expect("tool loop succeeds");

    assert_eq!(summary.tool_results.len(), 1);
    let ContentBlock::ToolResult {
        is_error, output, ..
    } = &summary.tool_results[0].blocks[0]
    else {
        panic!("expected tool result block");
    };
    assert!(
        !*is_error,
        "post hook should preserve non-error result: {output:?}"
    );
    assert!(
        output.contains("4"),
        "tool output missing value: {output:?}"
    );
    assert!(
        output.contains("pre hook ran"),
        "tool output missing pre hook feedback: {output:?}"
    );
    assert!(
        output.contains("post hook ran"),
        "tool output missing post hook feedback: {output:?}"
    );
}

#[test]
fn blank_terminal_message_after_tool_use_is_nudged() {
    struct ToolThenBlankApi {
        calls: usize,
    }

    impl ApiClient for ToolThenBlankApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    AssistantEvent::TextDelta("I will inspect that first.".to_string()),
                    AssistantEvent::ToolUse {
                        id: "probe-1".to_string(),
                        name: "probe".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                2 => Ok(vec![
                    AssistantEvent::StopReason("end_turn".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                3 => {
                    assert!(request.messages.iter().any(|message| {
                        message.blocks.iter().any(|block| {
                            matches!(block, ContentBlock::Text { text }
                                if text.starts_with("Your latest assistant message is empty"))
                        })
                    }));
                    assert!(request.messages.iter().any(|message| {
                        message.blocks.iter().any(|block| {
                            matches!(block, ContentBlock::Text { text }
                                if text.contains("do not repeat earlier visible answer text"))
                        })
                    }));
                    Ok(vec![
                        AssistantEvent::TextDelta("The probe completed successfully.".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
                _ => Err(RuntimeError::new("unexpected extra API call")),
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ToolThenBlankApi { calls: 0 },
        StaticToolExecutor::new().register("probe", |_| Ok("ok".to_string())),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("inspect the state", None)
        .expect("tool followed by blank terminal response should recover");
    assert_eq!(summary.iterations, 3);
    assert_eq!(
        assistant_text_from_turn_summary(&summary),
        "The probe completed successfully."
    );
}

#[test]
fn runtime_error_keeps_user_and_partial_session_history() {
    struct FailingApi;
    impl ApiClient for FailingApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Err(RuntimeError::new(
                "provider stream failed after partial output",
            ))
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        FailingApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let error = runtime
        .run_turn("keep this request in history", None)
        .expect_err("the provider failure should surface");
    assert!(error.to_string().contains("provider stream failed"));
    assert!(runtime.session().messages.iter().any(|message| {
        message.blocks.iter().any(|block| {
            matches!(block, ContentBlock::Text { text } if text == "keep this request in history")
        })
    }));
}

#[test]
fn adjacent_parallel_tools_execute_as_one_ordered_batch() {
    struct ParallelToolsApi {
        calls: usize,
    }
    impl ApiClient for ParallelToolsApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-read".to_string(),
                        name: "read_file".to_string(),
                        input: r#"{"path":"a.md"}"#.to_string(),
                    },
                    AssistantEvent::ToolUse {
                        id: "tool-grep".to_string(),
                        name: "grep_search".to_string(),
                        input: r#"{"query":"needle"}"#.to_string(),
                    },
                    AssistantEvent::ToolUse {
                        id: "tool-glob".to_string(),
                        name: "glob_search".to_string(),
                        input: r#"{"pattern":"*.md"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    struct RecordingBatchExecutor {
        batches: std::sync::Arc<std::sync::Mutex<Vec<Vec<String>>>>,
    }
    impl ToolExecutor for RecordingBatchExecutor {
        fn execute(&mut self, tool_name: &str, _input: &str) -> Result<String, ToolError> {
            Ok(format!("{tool_name} output"))
        }

        fn execution(&self, _tool_name: &str) -> ToolExecution {
            ToolExecution::Parallel
        }

        fn execute_batch(
            &mut self,
            invocations: &[ToolInvocation],
        ) -> Vec<Result<String, ToolError>> {
            self.batches.lock().expect("batch log").push(
                invocations
                    .iter()
                    .map(|call| call.tool_name.clone())
                    .collect(),
            );
            invocations
                .iter()
                .map(|call| Ok(format!("{} output", call.tool_name)))
                .collect()
        }
    }

    let batches = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut runtime = ConversationRuntime::new(
        crate::Session::new(),
        ParallelToolsApi { calls: 0 },
        RecordingBatchExecutor {
            batches: std::sync::Arc::clone(&batches),
        },
        crate::PermissionPolicy::new(crate::PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("inspect in parallel", None)
        .expect("parallel tool turn");

    assert_eq!(
        *batches.lock().expect("batch log"),
        vec![vec![
            "read_file".to_string(),
            "grep_search".to_string(),
            "glob_search".to_string(),
        ]]
    );
    let result_ids = summary.tool_results[0]
        .blocks
        .iter()
        .filter_map(|block| match block {
            crate::ContentBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(result_ids, vec!["tool-read", "tool-grep", "tool-glob"]);
}

#[test]
fn adjacent_arxiv_literature_searches_are_serialized_within_one_turn() {
    struct ArxivSearchApi {
        calls: usize,
    }
    impl ApiClient for ArxivSearchApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "arxiv-broad".to_string(),
                        name: "LiteratureSearch".to_string(),
                        input: r#"{"query":"broad clue query","sources":["arxiv"]}"#.to_string(),
                    },
                    AssistantEvent::ToolUse {
                        id: "arxiv-exact".to_string(),
                        name: "LiteratureSearch".to_string(),
                        input: r#"{"query":"exact clue query","sources":["arxiv"]}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("searches complete".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    struct RecordingBatchExecutor {
        batches: std::sync::Arc<std::sync::Mutex<Vec<Vec<String>>>>,
    }
    impl ToolExecutor for RecordingBatchExecutor {
        fn execute(&mut self, tool_name: &str, _input: &str) -> Result<String, ToolError> {
            Ok(format!(r#"{{"source":"{tool_name}","papers":[]}}"#))
        }

        fn execution(&self, _tool_name: &str) -> ToolExecution {
            ToolExecution::Parallel
        }

        fn execute_batch(
            &mut self,
            invocations: &[ToolInvocation],
        ) -> Vec<Result<String, ToolError>> {
            self.batches.lock().expect("batch log").push(
                invocations
                    .iter()
                    .map(|call| call.tool_name.clone())
                    .collect(),
            );
            invocations
                .iter()
                .map(|_call| Ok(r#"{"source":"arxiv","papers":[]}"#.to_string()))
                .collect()
        }
    }

    let batches = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut runtime = ConversationRuntime::new(
        crate::Session::new(),
        ArxivSearchApi { calls: 0 },
        RecordingBatchExecutor {
            batches: std::sync::Arc::clone(&batches),
        },
        crate::PermissionPolicy::new(crate::PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    runtime
        .run_turn("collect literature", None)
        .expect("serialized arXiv literature turn");

    assert_eq!(
        *batches.lock().expect("batch log"),
        vec![
            vec!["LiteratureSearch".to_string()],
            vec!["LiteratureSearch".to_string()],
        ],
        "arXiv searches may be parallel-capable in general but not within one assistant turn"
    );
}

#[test]
fn deterministic_duplicate_retrieval_is_blocked_before_batch_execution() {
    struct DuplicateSearchApi {
        calls: usize,
    }
    impl ApiClient for DuplicateSearchApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "plan".to_string(),
                        name: "RetrievalPlan".to_string(),
                        input: serde_json::json!({
                            "clues": [
                                {"clue": "candidate provenance", "required": true},
                                {"clue": "dataset construction", "required": true},
                                {"clue": "text preprocessing", "required": true},
                                {"clue": "recording exclusion", "required": true}
                            ]
                        })
                        .to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            if self.calls == 2 {
                let input = r#"{"query":"candidate paper","maxResults":20}"#;
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "search-1".to_string(),
                        name: "WebSearch".to_string(),
                        input: input.to_string(),
                    },
                    AssistantEvent::ToolUse {
                        id: "search-2".to_string(),
                        name: "WebSearch".to_string(),
                        input: input.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("状态：未确认；候选证据尚未闭环。".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    struct CountingSearchExecutor {
        executed: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    impl ToolExecutor for CountingSearchExecutor {
        fn execute(&mut self, tool_name: &str, _input: &str) -> Result<String, ToolError> {
            if tool_name == "WebSearch" {
                self.executed
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(r#"{"results":[{"url":"https://arxiv.org/abs/2405.02984"}]}"#.to_string())
        }

        fn execution(&self, _tool_name: &str) -> ToolExecution {
            ToolExecution::Parallel
        }
    }

    let executed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut runtime = ConversationRuntime::new(
        crate::Session::new(),
        DuplicateSearchApi { calls: 0 },
        CountingSearchExecutor {
            executed: std::sync::Arc::clone(&executed),
        },
        crate::PermissionPolicy::new(crate::PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("use web search to find the paper", None)
        .expect("duplicate fetch turn");

    assert_eq!(
        executed.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the duplicate must not reach the tool executor"
    );
    // A refused call is not a successful one. Reported as success it reached
    // the model, the transcript and the desktop badge wearing a green check,
    // so nothing downstream — the repeat counter, the compaction dead-end pin,
    // the error badge — could see a turn losing work to the guard. `is_error`
    // is the flag every one of those consumers reads; the payload's
    // `status: "blocked"` is what still separates a refusal from a crash.
    let refusal = summary
        .tool_results
        .iter()
        .flat_map(|message| &message.blocks)
        .find_map(|block| match block {
            ContentBlock::ToolResult {
                output, is_error, ..
            } if output.contains("duplicate_request") => Some(*is_error),
            _ => None,
        })
        .expect("the duplicate is refused");
    assert!(refusal, "a refused call must not be reported as a success");
}

#[test]
fn retrieval_evidence_updates_the_runtime_candidate_table_end_to_end() {
    struct EvidenceApi {
        calls: usize,
    }
    impl ApiClient for EvidenceApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "plan".to_string(),
                        name: "RetrievalPlan".to_string(),
                        input: serde_json::json!({
                            "clues": [
                                {"clue": "candidate provenance", "required": true},
                                {"clue": "dataset construction", "required": true},
                                {"clue": "text preprocessing", "required": true},
                                {"clue": "recording exclusion", "required": true}
                            ]
                        }).to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                2 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "search-1".to_string(),
                        name: "WebSearch".to_string(),
                        input: r#"{"query":"broad candidate title and method","maxResults":20}"#
                            .to_string(),
                    },
                    AssistantEvent::ToolUse {
                        id: "search-2".to_string(),
                        name: "WebSearch".to_string(),
                        input: r#"{"query":"distinct clue combination","maxResults":20}"#
                            .to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                3 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "seal".to_string(),
                        name: "RetrievalCorpusSeal".to_string(),
                        input: r#"{"coverageNote":"Covered broad title/method terms and a distinct clue combination across the available sources."}"#
                            .to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                4 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "fetch".to_string(),
                        name: "WebFetch".to_string(),
                        input: r#"{"url":"https://arxiv.org/html/2405.02984","prompt":"dataset frame rate"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                5 => {
                    let output = request
                        .messages
                        .iter()
                        .rev()
                        .flat_map(|message| &message.blocks)
                        .find_map(|block| match block {
                            ContentBlock::ToolResult { output, .. } => Some(output),
                            _ => None,
                        })
                        .expect("fetch result");
                    let value: serde_json::Value =
                        serde_json::from_str(output).expect("fetch result JSON");
                    let evidence_id = value["candidateEvidence"]["updates"]["latestEvidence"]
                        ["evidenceId"]
                        .as_str()
                        .expect("evidence ID");
                    let clue_id = request
                        .messages
                        .iter()
                        .flat_map(|message| &message.blocks)
                        .filter_map(|block| match block {
                            ContentBlock::ToolResult { output, .. } => {
                                serde_json::from_str::<serde_json::Value>(output).ok()
                            }
                            _ => None,
                        })
                        .find_map(|value| {
                            value["candidateEvidence"]["clues"][0]["clueId"]
                                .as_str()
                                .map(str::to_string)
                        })
                        .expect("stable clue ID");
                    Ok(vec![
                        AssistantEvent::ToolUse {
                            id: "assess".to_string(),
                            name: "RetrievalEvidence".to_string(),
                            input: serde_json::json!({
                                "candidateId": "arxiv:2405.02984",
                                "clueId": clue_id,
                                "verdict": "excludes",
                                "directness": "explicit",
                                "evidenceId": evidence_id,
                                "quote": "The dataset uses an incompatible rate.",
                                "note": "The fetched window gives an incompatible rate."
                            })
                            .to_string(),
                        },
                        AssistantEvent::MessageStop,
                    ])
                }
                6 => {
                    let output = request
                        .messages
                        .iter()
                        .rev()
                        .flat_map(|message| &message.blocks)
                        .find_map(|block| match block {
                            ContentBlock::ToolResult { output, .. } => Some(output),
                            _ => None,
                        })
                        .expect("assessment result");
                    let value: serde_json::Value =
                        serde_json::from_str(output).expect("assessment JSON");
                    assert_eq!(
                        value["candidateEvidence"]["updates"]["candidates"][0]["status"],
                        "excluded"
                    );
                    assert_eq!(value["candidateEvidence"]["reviewed"], false);
                    Ok(vec![
                        AssistantEvent::TextDelta(
                            "状态：未确认；候选已被证据排除。".to_string(),
                        ),
                        AssistantEvent::MessageStop,
                    ])
                }
                _ => Err(RuntimeError::new("unexpected API call")),
            }
        }
    }

    struct EvidenceExecutor;
    impl ToolExecutor for EvidenceExecutor {
        fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError> {
            match tool_name {
                "RetrievalPlan" => Ok(input.to_string()),
                "WebSearch" => Ok(serde_json::json!({
                    "results": [{
                        "title": "E-TSL",
                        "url": "https://arxiv.org/abs/2405.02984"
                    }]
                })
                .to_string()),
                "RetrievalCorpusSeal" => Ok(input.to_string()),
                "WebFetch" => Ok(serde_json::json!({
                    "status": "partial",
                    "url": "https://arxiv.org/html/2405.02984",
                    "title": "E-TSL",
                    "contentHash": "content-hash",
                    "windowHash": "window-hash",
                    "result": "The dataset uses an incompatible rate.",
                    "contentWindow": {
                        "sourceChunk": 7,
                        "startChar": 100,
                        "endChar": 200
                    },
                    "snapshot": {
                        "markdownPath": ".somniq/web-fetch/objects/artifact/content.md"
                    }
                })
                .to_string()),
                "RetrievalEvidence" => Ok(input.to_string()),
                _ => Err(ToolError::new("unexpected tool")),
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        crate::Session::new(),
        EvidenceApi { calls: 0 },
        EvidenceExecutor,
        crate::PermissionPolicy::new(crate::PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );
    let summary = runtime
        .run_turn("use web search to identify the paper", None)
        .expect("evidence ledger turn");
    assert_eq!(summary.iterations, 6);
    assert_eq!(summary.tool_results.len(), 5);
}

#[test]
fn unsupported_candidate_answer_is_labelled_unconfirmed_without_another_turn() {
    struct AnswerGateApi {
        calls: usize,
    }
    impl ApiClient for AnswerGateApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "plan".to_string(),
                        name: "RetrievalPlan".to_string(),
                        input: serde_json::json!({
                            "clues": [
                                {"clue": "candidate provenance", "required": true},
                                {"clue": "dataset construction", "required": true},
                                {"clue": "text preprocessing", "required": true},
                                {"clue": "recording exclusion", "required": true}
                            ]
                        })
                        .to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                2 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "fetch".to_string(),
                        name: "WebFetch".to_string(),
                        input: r#"{"url":"https://arxiv.org/html/2405.02984","prompt":"verify"}"#
                            .to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]),
                3 => Ok(vec![
                    AssistantEvent::TextDelta(
                        "The target is definitely arxiv:2405.02984.".to_string(),
                    ),
                    AssistantEvent::MessageStop,
                ]),
                // A fourth call would mean the draft was sent back for more
                // verification, which is exactly what this change removes.
                _ => Err(RuntimeError::new("unexpected API call")),
            }
        }
    }

    struct AnswerGateExecutor;
    impl ToolExecutor for AnswerGateExecutor {
        fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError> {
            match tool_name {
                "RetrievalPlan" => Ok(input.to_string()),
                "WebFetch" => Ok(serde_json::json!({
                    "status": "partial",
                    "url": "https://arxiv.org/html/2405.02984",
                    "title": "Candidate",
                    "contentHash": "content-hash",
                    "windowHash": "window-hash",
                    "result": "An observed but unassessed window.",
                    "contentWindow": {
                        "sourceChunk": 1,
                        "startChar": 0,
                        "endChar": 100
                    },
                    "snapshot": {
                        "markdownPath": ".somniq/web-fetch/objects/artifact/content.md"
                    }
                })
                .to_string()),
                _ => Err(ToolError::new("unexpected tool")),
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        crate::Session::new(),
        AnswerGateApi { calls: 0 },
        AnswerGateExecutor,
        crate::PermissionPolicy::new(crate::PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );
    let summary = runtime
        .run_turn("find the paper", None)
        .expect("answer-gated turn");
    let answer = assistant_text_from_turn_summary(&summary);

    // The claim is not withheld, but the runtime owns the confidence: this turn
    // discovered no candidate and assessed nothing, so the header says so and
    // marks the assertive prose below it as unsupported.
    assert!(answer.starts_with("状态：未确认"), "{answer}");
    assert!(answer.contains("未对任何候选建立直接取证"), "{answer}");
    assert!(answer.contains("不代表已核实结论"), "{answer}");
    // This fixture's `WebFetch` is refused for screening before the corpus was
    // sealed, and the turn never reissues it. That was invisible when a refusal
    // was reported as a successful call; the same status block now says which
    // retrieval the answer below is missing.
    assert!(
        answer.contains("WebFetch × 1（corpus_not_sealed）"),
        "{answer}"
    );
    assert!(
        answer.contains("The target is definitely arxiv:2405.02984."),
        "the draft itself is preserved under the label: {answer}"
    );
}

#[test]
fn a_toolless_utility_turn_answers_without_a_coverage_label() {
    // Chat-title and intent-inference turns quote the user's request, so text
    // that reads as candidate research reaches the guard's classifier. They
    // have no tools and cannot retrieve anything, and their callers need the
    // bare model output — a title, or JSON.
    struct TitleApi;
    impl ApiClient for TitleApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("二区投稿建议指南".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    struct NoTools;
    impl ToolExecutor for NoTools {
        fn execute(&mut self, _tool_name: &str, _input: &str) -> Result<String, ToolError> {
            Err(ToolError::new("no tools"))
        }
    }

    let prompt =
        "User request:\n针对这篇论文，使用 scopus search 查询论文，找出候选并核实\n\nTitle:";
    let build = || {
        ConversationRuntime::new(
            crate::Session::new(),
            TitleApi,
            NoTools,
            crate::PermissionPolicy::new(crate::PermissionMode::ReadOnly),
            vec!["name this chat".to_string()],
        )
    };

    let guarded = assistant_text_from_turn_summary(
        &build().run_turn(prompt, None).expect("guarded title turn"),
    );
    assert!(guarded.starts_with("状态：未确认"), "{guarded}");

    let unguarded = assistant_text_from_turn_summary(
        &build()
            .without_retrieval_guard()
            .run_turn(prompt, None)
            .expect("unguarded title turn"),
    );
    assert_eq!(unguarded, "二区投稿建议指南");
}

#[test]
fn cancelling_mid_tool_loop_preserves_executed_results() {
    // One assistant turn asks for two tools. The executor runs the first
    // successfully, then arms cancellation so the loop is interrupted before
    // the second runs. The already-executed result must survive in the
    // session, and the un-run tool must still get an answer, so the
    // assistant/tool message pair stays valid for resumption.
    struct OneTurnTwoToolsClient {
        called: bool,
    }
    impl ApiClient for OneTurnTwoToolsClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            if self.called {
                return Err(RuntimeError::new("unexpected API call after interrupt"));
            }
            self.called = true;
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: "tool-1".to_string(),
                    name: "first".to_string(),
                    input: "{}".to_string(),
                },
                AssistantEvent::ToolUse {
                    id: "tool-2".to_string(),
                    name: "second".to_string(),
                    input: "{}".to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }

    struct CancelAfterFirstTool {
        cancel: bool,
    }
    impl ToolExecutor for CancelAfterFirstTool {
        fn execute(&mut self, tool_name: &str, _input: &str) -> Result<String, ToolError> {
            self.cancel = true;
            Ok(format!("{tool_name} output"))
        }
        fn is_cancelled(&self) -> bool {
            self.cancel
        }
    }

    let mut runtime = ConversationRuntime::new_with_features(
        Session::new(),
        OneTurnTwoToolsClient { called: false },
        CancelAfterFirstTool { cancel: false },
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
        RuntimeFeatureConfig::default(),
    );

    let result = runtime.run_turn("do two things", None);
    let error = result.expect_err("cancellation should surface as an error");
    assert!(
        error.to_string().contains("interrupted"),
        "unexpected error: {error}"
    );

    let tool_message = runtime
        .session()
        .messages
        .iter()
        .rev()
        .find(|message| message.role == MessageRole::Tool)
        .expect("interrupted turn should still record a tool-result message");
    assert_eq!(
        tool_message.blocks.len(),
        2,
        "every tool_use must be answered so the history is valid"
    );

    let ContentBlock::ToolResult {
        tool_use_id,
        output,
        is_error,
        ..
    } = &tool_message.blocks[0]
    else {
        panic!("expected first tool result block");
    };
    assert_eq!(tool_use_id, "tool-1");
    assert!(!*is_error, "executed tool result should not be an error");
    assert!(
        output.contains("first output"),
        "executed tool result must be preserved: {output:?}"
    );

    let ContentBlock::ToolResult {
        tool_use_id,
        is_error,
        ..
    } = &tool_message.blocks[1]
    else {
        panic!("expected second tool result block");
    };
    assert_eq!(tool_use_id, "tool-2");
    assert!(
        *is_error,
        "the un-run tool must receive a synthetic interrupted result"
    );
}

#[test]
fn reconstructs_usage_tracker_from_restored_session() {
    struct SimpleApi;
    impl ApiClient for SimpleApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut session = Session::new();
    session
        .messages
        .push(crate::session::ConversationMessage::assistant_with_usage(
            vec![ContentBlock::Text {
                text: "earlier".to_string(),
            }],
            Some(TokenUsage {
                input_tokens: 11,
                output_tokens: 7,
                cache_creation_input_tokens: 2,
                cache_read_input_tokens: 1,
            }),
        ));

    let runtime = ConversationRuntime::new(
        session,
        SimpleApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    assert_eq!(runtime.usage().turns(), 1);
    assert_eq!(runtime.usage().cumulative_usage().total_tokens(), 21);
}

#[test]
fn compacts_session_after_turns() {
    struct SimpleApi;
    impl ApiClient for SimpleApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        SimpleApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );
    runtime.run_turn("a", None).expect("turn a");
    runtime.run_turn("b", None).expect("turn b");
    runtime.run_turn("c", None).expect("turn c");

    let result = runtime.compact(CompactionConfig {
        preserve_recent_messages: 2,
        max_estimated_tokens: 1,
        ..CompactionConfig::default()
    });
    assert!(result.summary.contains("## Current Focus"));
    assert_eq!(result.compacted_session.messages[0].role, MessageRole::User);
}

#[cfg(windows)]
fn shell_snippet(script: &str) -> String {
    script
        .replace("printf '", "echo ")
        .replace("'; exit ", " & exit /b ")
        .replace('\'', "")
}

#[cfg(not(windows))]
fn shell_snippet(script: &str) -> String {
    script.to_string()
}

#[test]
fn auto_compacts_when_latest_input_threshold_is_crossed_and_history_near_budget() {
    struct SimpleApi;
    impl ApiClient for SimpleApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::Usage(TokenUsage {
                    input_tokens: 120_000,
                    output_tokens: 4,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                }),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let session = Session {
        version: 1,
        messages: vec![
            crate::session::ConversationMessage::user_text("one ".repeat(700)),
            crate::session::ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "two ".repeat(700),
            }]),
            crate::session::ConversationMessage::user_text("three ".repeat(700)),
            crate::session::ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "four ".repeat(700),
            }]),
        ],
        compactions: Vec::new(),
    };

    let mut runtime = ConversationRuntime::new(
        session,
        SimpleApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_auto_compaction_input_tokens_threshold(100_000)
    .with_context_compaction_estimated_tokens_threshold(4_000);

    let summary = runtime
        .run_turn("trigger", None)
        .expect("turn should succeed");

    let compaction = summary.auto_compaction.expect("compaction should fire");
    assert_eq!(compaction.removed_message_count, 2);
    assert!(compaction.tokens_after > 0);
    assert_eq!(
        compaction.token_estimate_source,
        CompactionTokenEstimateSource::Heuristic
    );
    assert_eq!(runtime.session().messages[0].role, MessageRole::User);
}

#[test]
fn high_fixed_prompt_usage_does_not_compact_tiny_history_every_turn() {
    struct LargeFixedPromptApi;
    impl ApiClient for LargeFixedPromptApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::Usage(TokenUsage {
                    input_tokens: 120_000,
                    output_tokens: 4,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                }),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        LargeFixedPromptApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["large fixed system/tool prompt".to_string()],
    )
    .with_auto_compaction_input_tokens_threshold(100_000)
    .with_context_compaction_estimated_tokens_threshold(150_000);

    for index in 0..3 {
        let summary = runtime
            .run_turn(format!("short turn {index}"), None)
            .expect("turn should succeed");
        assert_eq!(summary.auto_compaction, None, "turn {index} compacted");
    }
}

#[test]
fn skips_auto_compaction_below_threshold() {
    struct SimpleApi;
    impl ApiClient for SimpleApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::Usage(TokenUsage {
                    input_tokens: 99_999,
                    output_tokens: 4,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                }),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        SimpleApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_auto_compaction_input_tokens_threshold(100_000);

    let summary = runtime
        .run_turn("trigger", None)
        .expect("turn should succeed");
    assert_eq!(summary.auto_compaction, None);
    assert_eq!(runtime.session().messages.len(), 2);
}

/// Regression for the cumulative-sum bug: many turns whose individual
/// prompts are each well under the budget must NOT trigger compaction, even
/// though the *sum* of their input tokens crosses it many times over. The
/// signal is the latest prompt size, not the running total.
#[test]
fn does_not_compact_from_summed_input_across_many_small_turns() {
    struct SmallTurnApi;
    impl ApiClient for SmallTurnApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("ok".to_string()),
                AssistantEvent::Usage(TokenUsage {
                    input_tokens: 1_000,
                    output_tokens: 2,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                }),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        SmallTurnApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_auto_compaction_input_tokens_threshold(100_000)
    // Isolate the input-token signal — keep the estimate path well clear.
    .with_context_compaction_estimated_tokens_threshold(usize::MAX);

    // 200 × 1_000 = 200k cumulative input — twice the threshold — yet each
    // individual prompt is only 1_000 tokens, so nothing should compact.
    for index in 0..200 {
        let summary = runtime
            .run_turn(format!("turn-{index}"), None)
            .expect("turn succeeds");
        assert_eq!(summary.auto_compaction, None, "turn {index} compacted");
    }
}

#[test]
fn auto_compaction_threshold_defaults_and_parses_values() {
    assert_eq!(
        parse_auto_compaction_threshold(None),
        DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD
    );
    assert_eq!(parse_auto_compaction_threshold(Some("4321")), 4321);
    assert_eq!(
        parse_auto_compaction_threshold(Some("not-a-number")),
        DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD
    );
}

#[test]
fn output_limit_continues_instead_of_stopping_the_task() {
    struct OutputLimitedApi {
        calls: usize,
    }

    impl ApiClient for OutputLimitedApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::TextDelta(
                        (0..2_000)
                            .map(|index| {
                                format!("partial segment {index} keeps varied continuation context")
                            })
                            .collect::<Vec<_>>()
                            .join(" "),
                    ),
                    AssistantEvent::StopReason("max_tokens".to_string()),
                    AssistantEvent::MessageStop,
                ]);
            }
            assert!(request.messages.iter().any(|message| {
                message.role == MessageRole::User
                    && message.blocks.iter().any(|block| {
                        matches!(block, ContentBlock::Text { text } if text.contains("Continue the unfinished task"))
                    })
            }));
            Ok(vec![
                AssistantEvent::TextDelta("finished".to_string()),
                AssistantEvent::StopReason("end_turn".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        OutputLimitedApi { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("do the whole task", None)
        .expect("task continues");
    let answer = super::assistant_text_from_turn_summary(&summary);
    assert!(answer.starts_with("partial segment 0"));
    assert!(answer.ends_with("finished"));
    assert_eq!(summary.iterations, 2);
    assert!(matches!(
        &summary.assistant_messages.last().unwrap().blocks[0],
        ContentBlock::Text { text } if text == "finished"
    ));
}

#[test]
fn truncated_tool_call_is_retried_without_executing_partial_json() {
    struct TruncatedToolApi {
        calls: usize,
    }

    impl ApiClient for TruncatedToolApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    AssistantEvent::StopReason("stream_truncated".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                2 => {
                    assert!(request
                        .messages
                        .iter()
                        .any(is_internal_continuation_message));
                    Ok(vec![
                        AssistantEvent::ToolUse {
                            id: "complete-tool".to_string(),
                            name: "count".to_string(),
                            input: r#"{"complete":true}"#.to_string(),
                        },
                        AssistantEvent::MessageStop,
                    ])
                }
                3 => Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                _ => Err(RuntimeError::new("unexpected call")),
            }
        }
    }

    let executions = std::rc::Rc::new(std::cell::Cell::new(0));
    let executions_for_tool = std::rc::Rc::clone(&executions);
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        TruncatedToolApi { calls: 0 },
        StaticToolExecutor::new().register("count", move |input| {
            assert_eq!(input, r#"{"complete":true}"#);
            executions_for_tool.set(executions_for_tool.get() + 1);
            Ok("ok".to_string())
        }),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    runtime
        .run_turn("use the tool", None)
        .expect("task recovers");
    assert_eq!(executions.get(), 1);
}

#[test]
fn stripping_trailing_internal_prompts_keeps_real_turn_history() {
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("real user request"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "partial but useful answer".to_string(),
        }]));
    session.messages.push(ConversationMessage::user_text(
        "Continue the unfinished task from the exact point where the previous response stopped (length).",
    ));
    session.messages.push(ConversationMessage::user_text(
        "Your previous response contained no visible text. Continue now.",
    ));
    session.messages.push(ConversationMessage::user_text(
        "Your latest assistant message is empty. Continue now.",
    ));

    strip_trailing_internal_continuation_messages(&mut session);

    assert_eq!(session.messages.len(), 2);
    assert!(matches!(
        &session.messages[0].blocks[0],
        ContentBlock::Text { text } if text == "real user request"
    ));
    assert!(matches!(
        &session.messages[1].blocks[0],
        ContentBlock::Text { text } if text == "partial but useful answer"
    ));
}

#[test]
fn bounds_large_tool_results_and_shrinks_consumed_results() {
    struct ToolLoopApi {
        calls: usize,
    }

    impl ApiClient for ToolLoopApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 | 2 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: format!("tool-{}", self.calls),
                        name: "huge".to_string(),
                        input: "x".repeat(500_000),
                    },
                    AssistantEvent::MessageStop,
                ]),
                3 => {
                    let outputs = request
                        .messages
                        .iter()
                        .flat_map(|message| message.blocks.iter())
                        .filter_map(|block| match block {
                            ContentBlock::ToolResult { output, .. } => Some(output),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(outputs.len(), 2);
                    assert!(outputs[0].chars().count() <= 16_000);
                    assert!(outputs[1].chars().count() <= 64_000);
                    let inputs = request
                        .messages
                        .iter()
                        .flat_map(|message| message.blocks.iter())
                        .filter_map(|block| match block {
                            ContentBlock::ToolUse { input, .. } => Some(input),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    assert!(inputs.iter().all(|input| input.chars().count() <= 8_000));
                    assert!(inputs
                        .iter()
                        .all(|input| serde_json::from_str::<serde_json::Value>(input).is_ok()));
                    Ok(vec![
                        AssistantEvent::TextDelta("done".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
                _ => Err(RuntimeError::new("unexpected call")),
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ToolLoopApi { calls: 0 },
        StaticToolExecutor::new().register("huge", |_| Ok("x".repeat(500_000))),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    runtime
        .run_turn("run tools", None)
        .expect("tool loop succeeds");
    assert!(runtime.session().messages.iter().all(|message| {
        message.blocks.iter().all(|block| match block {
            ContentBlock::ToolResult { output, .. } => output.chars().count() <= 64_000,
            _ => true,
        })
    }));
}

/// Regression guard for "limits too strong": while the session stays under
/// the compaction threshold, an already-consumed tool result and a
/// completed tool input must NOT be retroactively shrunk. Only the fresh
/// per-result cap (applied at execution time) may apply.
#[test]
fn under_budget_sessions_keep_consumed_context_intact() {
    struct TwoStepApi {
        calls: usize,
    }

    impl ApiClient for TwoStepApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "modest".to_string(),
                        // ~12k chars: above the gated input cap (8k). If the
                        // history shrink ran unconditionally it would become a
                        // placeholder; under gating + small session it stays.
                        input: format!(r#"{{"q":"{}"}}"#, "x".repeat(12_000)),
                    },
                    AssistantEvent::MessageStop,
                ]),
                2 => {
                    // The consumed tool result and the completed tool input
                    // are both still full-size — nothing was shrunk.
                    let consumed_result = request
                        .messages
                        .iter()
                        .flat_map(|message| message.blocks.iter())
                        .find_map(|block| match block {
                            ContentBlock::ToolResult { output, .. } => Some(output.clone()),
                            _ => None,
                        })
                        .expect("tool result present");
                    assert!(
                        consumed_result.chars().count() >= 20_000,
                        "consumed result was shrunk while under budget: {}",
                        consumed_result.chars().count()
                    );
                    let input = request
                        .messages
                        .iter()
                        .flat_map(|message| message.blocks.iter())
                        .find_map(|block| match block {
                            ContentBlock::ToolUse { input, .. } => Some(input.clone()),
                            _ => None,
                        })
                        .expect("tool input present");
                    assert!(
                        !input.contains("_aris_compacted"),
                        "tool input was replaced while under budget"
                    );
                    Ok(vec![
                        AssistantEvent::TextDelta("done".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
                _ => Err(RuntimeError::new("unexpected call")),
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        TwoStepApi { calls: 0 },
        // 20k-char result: below the fresh 64k cap, so it enters the session
        // verbatim and must stay that way while the session is small.
        StaticToolExecutor::new().register("modest", |_| Ok("y".repeat(20_000))),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    runtime.run_turn("do a thing", None).expect("turn succeeds");
}

#[test]
fn proactively_compacts_old_context_before_request() {
    struct CompactingApi;
    impl ApiClient for CompactingApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            assert!(request.messages.len() < 10);
            assert!(request.messages.iter().any(|message| {
                message
                    .blocks
                    .iter()
                    .any(|block| matches!(block, ContentBlock::Text { text } if text == "trigger"))
            }));
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut session = Session::new();
    for index in 0..20 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "old-{index} {}",
                "x".repeat(500)
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "y".repeat(500),
            }]));
    }
    let mut runtime = ConversationRuntime::new(
        session,
        CompactingApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000);

    let summary = runtime
        .run_turn("trigger", None)
        .expect("request fits context");
    assert!(summary.auto_compaction.is_some());
}

/// A mock that returns a canned `<summary>` block for summarization
/// requests (detected by the summarizer system prompt) and "done" for
/// normal turns. `summary_text: None` makes summarization fail so the
/// fallback path can be exercised.
struct SummaryAwareApi {
    summary_text: Option<String>,
    summary_output_tokens: Option<u32>,
    /// When set, attached to summary responses so the quality gate's
    /// truncation check can be exercised (e.g. `Some("max_tokens")`).
    stop_reason: Option<String>,
}
impl ApiClient for SummaryAwareApi {
    fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        let is_summary_request = request
            .system_prompt
            .iter()
            .any(|p| p.contains("compacting a long coding-assistant conversation"));
        if is_summary_request {
            return match &self.summary_text {
                Some(text) => {
                    let mut events = vec![AssistantEvent::TextDelta(text.clone())];
                    if let Some(tokens) = self.summary_output_tokens {
                        events.push(AssistantEvent::Usage(TokenUsage {
                            output_tokens: tokens,
                            ..TokenUsage::default()
                        }));
                    }
                    if let Some(reason) = &self.stop_reason {
                        events.push(AssistantEvent::StopReason(reason.clone()));
                    }
                    events.push(AssistantEvent::MessageStop);
                    Ok(events)
                }
                None => Err(RuntimeError::new("summarizer unavailable")),
            };
        }
        Ok(vec![
            AssistantEvent::TextDelta("done".to_string()),
            AssistantEvent::MessageStop,
        ])
    }
}

fn preloaded_session_over_budget() -> Session {
    let mut session = Session::new();
    for index in 0..20 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "old-{index} {}",
                "x".repeat(500)
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "y".repeat(500),
            }]));
    }
    session
}

fn first_message_text(session: &Session) -> String {
    session
        .messages
        .first()
        .map(|message| {
            message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

#[test]
fn llm_summarizer_replaces_text_assembly_when_attached() {
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_summarizer(SummaryAwareApi {
        summary_text: Some(
            "<summary>\n## Current Focus\n- LLM-CONDENSED GOALS AND STATE\n</summary>".to_string(),
        ),
        summary_output_tokens: None,
        stop_reason: None,
    });

    let summary = runtime.run_turn("trigger", None).expect("turn succeeds");
    assert!(summary.auto_compaction.is_some(), "compaction must fire");

    let continuation = first_message_text(runtime.session());
    // The LLM summary text is present...
    assert!(
        continuation.contains("LLM-CONDENSED GOALS AND STATE"),
        "continuation should carry the LLM summary, got: {continuation}"
    );
    // ...and the bulky text-assembly timeline is NOT (it was replaced).
    assert!(
        !continuation.contains("Key timeline (audit only"),
        "LLM path must not emit the text-assembly timeline"
    );
}

#[test]
fn manual_compact_uses_llm_summarizer_when_attached() {
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_summarizer(SummaryAwareApi {
        summary_text: Some(
            "<summary>\n## Current Focus\n- MANUAL LLM SUMMARY of the compaction work\n</summary>"
                .to_string(),
        ),
        summary_output_tokens: None,
        stop_reason: None,
    });

    let result = runtime.compact(CompactionConfig {
        preserve_recent_messages: 2,
        max_estimated_tokens: 1,
        ..CompactionConfig::default()
    });

    assert!(result.summary.contains("MANUAL LLM SUMMARY"));
    assert!(!result.summary.contains("Key timeline (audit only"));
    assert!(first_message_text(runtime.session()).contains("MANUAL LLM SUMMARY"));
}

#[test]
fn compaction_uses_summarizer_output_usage_for_tokens_after() {
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_summarizer(SummaryAwareApi {
        summary_text: Some(
            "<summary>\n## Current Focus\n- USAGE-BACKED SUMMARY\n</summary>".to_string(),
        ),
        summary_output_tokens: Some(37),
        stop_reason: None,
    });

    let result = runtime.compact(CompactionConfig {
        preserve_recent_messages: 2,
        max_estimated_tokens: 1,
        ..CompactionConfig::default()
    });

    assert_eq!(result.summary_output_tokens, Some(37));
    assert_eq!(
        result.token_estimate_source,
        CompactionTokenEstimateSource::ProviderSummaryUsage
    );
    assert!(result.tokens_after > 37);
    // tokens_after must account for the deterministic pinned-context block that
    // was injected after the provider reported its 37 output tokens — otherwise
    // the persisted record understates the compacted summary's real size.
    assert!(
        result.tokens_after
            >= crate::compact::estimate_message_tokens(&result.compacted_session.messages[0]),
        "tokens_after ({}) must cover the assembled summary message including pinned context",
        result.tokens_after
    );
}

#[test]
fn compaction_falls_back_to_text_assembly_when_summarizer_fails() {
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    // Summarizer errors on every summary request → must fall back.
    .with_summarizer(SummaryAwareApi {
        summary_text: None,
        summary_output_tokens: None,
        stop_reason: None,
    });

    let summary = runtime.run_turn("trigger", None).expect("turn succeeds");
    assert!(
        summary.auto_compaction.is_some(),
        "compaction must still fire via the fallback"
    );

    let continuation = first_message_text(runtime.session());
    assert!(
        continuation.contains("Key timeline (audit only"),
        "fallback should use the text-assembly summary, got: {continuation}"
    );
}

#[test]
fn unsupported_summarizer_opens_a_runtime_circuit_after_one_call() {
    #[derive(Clone)]
    struct UnsupportedSummaryApi {
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    impl ApiClient for UnsupportedSummaryApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(RuntimeError::new(
                "Requested model Qwen3.8-Flash-Next not supported",
            ))
        }
    }
    struct FallbackSink {
        reasons: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }
    impl crate::EventSink for FallbackSink {
        fn emit(&mut self, event: &crate::RuntimeEvent) {
            if let crate::EventType::CompactionSummaryFallback { reason } = &event.event_type {
                self.reasons.lock().expect("reasons").push(reason.clone());
            }
        }
    }

    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let reasons = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let unsupported = UnsupportedSummaryApi {
        calls: std::sync::Arc::clone(&calls),
    };
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        unsupported.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_summarizer(unsupported)
    .with_event_sink(Box::new(FallbackSink {
        reasons: std::sync::Arc::clone(&reasons),
    }));

    runtime.compact(CompactionConfig {
        preserve_recent_messages: 2,
        max_estimated_tokens: 1,
        ..CompactionConfig::default()
    });
    runtime
        .session
        .messages
        .extend(preloaded_session_over_budget().messages);
    runtime.compact(CompactionConfig {
        preserve_recent_messages: 2,
        max_estimated_tokens: 1,
        ..CompactionConfig::default()
    });

    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        *reasons.lock().expect("reasons"),
        vec![
            "summarizer_model_unavailable".to_string(),
            "summarizer_circuit_open".to_string(),
        ]
    );
}

#[test]
fn summarizer_transcript_uses_only_the_canonical_prior_summary() {
    let continuation = crate::compact::get_compact_continuation_message(
        "<summary>\n## Current Focus\n- canonical focus\n\n## Prior Compaction Summary\n- stale recursive copy\n\n## Active Issues\n- current issue\n</summary>",
        true,
        false,
    );
    let segments =
        super::build_transcript_segments(&[ConversationMessage::user_text(continuation)]);
    let transcript = segments.join("\n");

    assert!(transcript.contains("canonical focus"));
    assert!(transcript.contains("current issue"));
    assert!(!transcript.contains("This session is being continued"));
    assert!(!transcript.contains("Prior Compaction Summary"));
    assert!(!transcript.contains("stale recursive copy"));
}

/// Records each summary request body and how many summary calls were made, and
/// returns a scripted summary (optionally flagged truncated via `stop_reason`).
/// Serves as both the main client ("done" for normal turns) and the summarizer.
#[derive(Clone)]
struct ScriptedSummaryApi {
    summary_bodies: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    summary_text: String,
    stop_reason: Option<String>,
}

impl ScriptedSummaryApi {
    fn new(summary_text: &str, stop_reason: Option<&str>) -> Self {
        Self {
            summary_bodies: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
            summary_text: summary_text.to_string(),
            stop_reason: stop_reason.map(str::to_string),
        }
    }

    fn call_count(&self) -> usize {
        self.summary_bodies.borrow().len()
    }

    fn all_bodies(&self) -> String {
        self.summary_bodies.borrow().join("\n----\n")
    }
}

impl ApiClient for ScriptedSummaryApi {
    fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        let is_summary = request
            .system_prompt
            .iter()
            .any(|prompt| prompt.contains("compacting a long coding-assistant conversation"));
        if is_summary {
            let body = request
                .messages
                .iter()
                .flat_map(|message| message.blocks.iter())
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            self.summary_bodies.borrow_mut().push(body);
            let mut events = vec![AssistantEvent::TextDelta(self.summary_text.clone())];
            if let Some(reason) = &self.stop_reason {
                events.push(AssistantEvent::StopReason(reason.clone()));
            }
            events.push(AssistantEvent::MessageStop);
            return Ok(events);
        }
        Ok(vec![
            AssistantEvent::TextDelta("done".to_string()),
            AssistantEvent::MessageStop,
        ])
    }
}

fn session_all_text(session: &Session) -> String {
    session
        .messages
        .iter()
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.clone()),
            ContentBlock::ToolResult { output, .. } => Some(output.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn map_reduce_summarizes_early_content_instead_of_truncating_the_front() {
    // A removed transcript far larger than one summarizer call, with a sentinel
    // fact in the very first (oldest) message. The old drop-front bound would
    // discard it before the summarizer ran; Map-Reduce must feed it in.
    let filler = "context ".repeat(900); // ~7.2k chars per message
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text(format!(
            "SENTINEL_EARLY_FACT api base is api.example.test {filler}"
        )));
    for index in 0..24 {
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("assistant {index} {filler}"),
            }]));
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "follow-up {index} {filler}"
            )));
    }

    let scripted = ScriptedSummaryApi::new(
        "<summary>\n## Current Focus\n- reduced the follow-up context work into notes\n</summary>",
        None,
    );
    let mut runtime = ConversationRuntime::new(
        session,
        scripted.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    // Small budget → preserve little → most of the transcript is removed.
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_summarizer(scripted.clone());

    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(result.removed_message_count > 0, "compaction must fire");
    assert!(
        scripted.call_count() >= 2,
        "an over-budget transcript must be summarized Map-Reduce (>1 call), got {}",
        scripted.call_count()
    );
    assert!(
        scripted.all_bodies().contains("SENTINEL_EARLY_FACT"),
        "early content must reach the summarizer instead of being truncated from the front"
    );
    assert_eq!(
        result.summary_source,
        crate::compact::CompactionSummarySource::Llm,
        "the Map-Reduce summary should be used, not a lossy fallback"
    );
    assert!(
        result.summary.contains("follow-up"),
        "pinned recent requests must reach the final summary, not just the request: {}",
        result.summary
    );
}

#[test]
fn map_reduce_handles_a_huge_transcript_without_a_lossy_cliff() {
    // A removed transcript large enough to need many Map chunks. The old code
    // gave up past a fixed chunk cap and fell back to the lossy deterministic
    // summary; hierarchical Map-Reduce must summarize it on the LLM path.
    let filler = "context ".repeat(1_000); // ~8k chars per message
    let mut session = Session::new();
    for index in 0..110 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "ask {index} {filler}"
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("reply {index} {filler}"),
            }]));
    }

    let scripted = ScriptedSummaryApi::new(
        "<summary>\n## Current Focus\n- condensed the context of the asks\n</summary>",
        None,
    );
    let mut runtime = ConversationRuntime::new(
        session,
        scripted.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_summarizer(scripted.clone());

    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(result.removed_message_count > 0, "compaction must fire");
    assert!(
        scripted.call_count() > 6,
        "a huge transcript needs many summarizer calls (>6), got {}",
        scripted.call_count()
    );
    assert_eq!(
        result.summary_source,
        crate::compact::CompactionSummarySource::Llm,
        "a huge transcript must still summarize on the LLM path, not drop to a lossy fallback"
    );
}

#[test]
fn quality_gate_rejects_truncated_summary_and_falls_back() {
    // The summarizer returns a summary flagged truncated (`max_tokens`). The
    // gate must reject it on every attempt and fall back to the deterministic
    // summary rather than accept a partial one.
    let scripted = ScriptedSummaryApi::new(
        "<summary>\n## Current Focus\n- TRUNCATED_SHOULD_NOT_APPEAR partial state\n</summary>",
        Some("max_tokens"),
    );
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        scripted.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_summarizer(scripted.clone());

    let result = runtime.compact(CompactionConfig {
        preserve_recent_messages: 2,
        max_estimated_tokens: 1,
        ..CompactionConfig::default()
    });

    assert!(
        !result.summary.contains("TRUNCATED_SHOULD_NOT_APPEAR"),
        "a truncated summary must never be accepted into the session"
    );
    assert!(
        result.summary.contains("Key timeline (audit only"),
        "rejecting the truncated summary must fall back to the deterministic summary"
    );
}

#[test]
fn pinned_context_survives_when_the_model_summary_omits_the_latest_request() {
    // The removed range's most recent real user request carries a sentinel; the
    // model's summary omits it. Pinned re-injection must guarantee it survives.
    let filler = "detail ".repeat(300);
    let session = Session {
        version: 1,
        messages: vec![
            ConversationMessage::user_text(format!(
                "SENTINEL_REQUEST_ABC implement the parser {filler}"
            )),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("working on it {filler}"),
            }]),
            ConversationMessage::user_text(format!("second request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("second reply {filler}"),
            }]),
            ConversationMessage::user_text(format!("third request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("third reply {filler}"),
            }]),
        ],
        compactions: Vec::new(),
    };

    let scripted = ScriptedSummaryApi::new(
        "<summary>\n## Current Focus\n- generic summary that forgot the earliest request\n</summary>",
        None,
    );
    let mut runtime = ConversationRuntime::new(
        session,
        scripted.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_summarizer(scripted.clone());

    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(result.removed_message_count > 0, "compaction must fire");
    assert!(
        result.summary.contains("generic summary that forgot"),
        "the model summary should be used when it passes the gate"
    );
    assert!(
        result.summary.contains("SENTINEL_REQUEST_ABC"),
        "pinned re-injection must restore the omitted user request, got: {}",
        result.summary
    );
}

#[test]
fn preservation_keeps_at_least_the_last_two_user_turns_verbatim() {
    let filler = "work ".repeat(400);
    let mut session = Session::new();
    for index in 1..=4 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "req-{index} {filler}"
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("reply-{index} {filler}"),
            }]));
    }

    // No summarizer → deterministic summary; isolates the preservation policy.
    let mut runtime = ConversationRuntime::new(
        session,
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(result.removed_message_count > 0, "compaction must fire");

    // The preserved tail is everything after the leading continuation summary.
    let preserved_tail = result
        .compacted_session
        .messages
        .iter()
        .skip(1)
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        preserved_tail.contains("req-4") && preserved_tail.contains("req-3"),
        "the last two user turns must be preserved verbatim, got: {preserved_tail}"
    );
    assert!(
        !preserved_tail.contains("req-1"),
        "the oldest turn should have been summarized, not preserved verbatim"
    );
}

#[test]
fn repeated_compaction_preserves_the_original_request() {
    // Drive several auto-compactions and confirm the very first request is not
    // lost across rounds (the round-two near-reset failure mode).
    struct BigReplyApi;
    impl ApiClient for BigReplyApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            // Varied wording so the reply is large without tripping the
            // repeated-text degeneracy guard.
            Ok(vec![
                AssistantEvent::TextDelta(format!(
                    "progress update: {}",
                    "alpha beta gamma delta epsilon zeta eta theta ".repeat(120)
                )),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut seed = Session::new();
    seed.messages.push(ConversationMessage::user_text(
        "ORIGINAL_REQUEST_XYZ build the widget pipeline to spec".to_string(),
    ));
    seed.messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "Starting on the widget pipeline.".to_string(),
        }]));
    // Huge budget so auto/proactive compaction never fires on its own; each
    // round we grow the session and force a compaction explicitly, isolating
    // the deterministic pinned roll-forward across repeated re-summarization.
    let mut runtime = ConversationRuntime::new(
        seed,
        BigReplyApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(100_000_000);

    for round in 0..5 {
        // Grow the session past the compaction floor without auto-compacting.
        runtime
            .run_turn(format!("continue work {round} step a"), None)
            .expect("turn a succeeds");
        runtime
            .run_turn(format!("continue work {round} step b"), None)
            .expect("turn b succeeds");

        let result = runtime.compact(CompactionConfig::manual(None));
        assert!(
            result.removed_message_count > 0,
            "round {round}: a compaction should have removed messages"
        );
        assert!(
            session_all_text(runtime.session()).contains("ORIGINAL_REQUEST_XYZ"),
            "round {round}: the original request must survive repeated compaction"
        );
    }
}

#[test]
fn overflow_compaction_preserves_the_latest_user_request() {
    // A context-overflow forces the aggressive overflow path. Even there the
    // active user request must survive via the minimal pinned block.
    struct OverflowOnceApi {
        calls: usize,
    }
    impl ApiClient for OverflowOnceApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Err(RuntimeError::context_overflow("window exceeded"));
            }
            Ok(vec![
                AssistantEvent::TextDelta("recovered".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut session = Session::new();
    for index in 0..12 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "step {index} {}",
                "detail ".repeat(50)
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("ok {index} {}", "detail ".repeat(50)),
            }]));
    }
    // The most recent pre-turn user request carries the sentinel; overflow
    // recovery preserves only a tiny active tail, so this ends up summarized.
    session.messages.push(ConversationMessage::user_text(
        "SENTINEL_OVERFLOW fix the tokenizer bug".to_string(),
    ));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "acknowledged".to_string(),
        }]));

    let mut runtime = ConversationRuntime::new(
        session,
        OverflowOnceApi { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    runtime
        .run_turn("continue please", None)
        .expect("overflow recovery succeeds");
    assert!(
        session_all_text(runtime.session()).contains("SENTINEL_OVERFLOW"),
        "the latest user request must survive the overflow path"
    );
}

#[test]
fn gate_rejects_a_summary_that_ignores_the_user_request() {
    // A structurally valid but content-irrelevant summary that shares no
    // vocabulary with the latest user request must be rejected by the fidelity
    // gate and fall back to the deterministic summary.
    let filler = "detail ".repeat(50);
    let session = Session {
        version: 1,
        messages: vec![
            ConversationMessage::user_text(format!(
                "please refactor the authentication middleware carefully {filler}"
            )),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("working {filler}"),
            }]),
            ConversationMessage::user_text(format!("second request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("second reply {filler}"),
            }]),
            ConversationMessage::user_text(format!("third request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("third reply {filler}"),
            }]),
        ],
        compactions: Vec::new(),
    };
    let scripted = ScriptedSummaryApi::new(
        "<summary>\n## Current Focus\n- vague notes concerning unrelated wombat topics zzz\n</summary>",
        None,
    );
    let mut runtime = ConversationRuntime::new(
        session,
        scripted.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_summarizer(scripted.clone());

    let result = runtime.compact(CompactionConfig::manual(None));
    assert_eq!(
        result.summary_source,
        crate::compact::CompactionSummarySource::Fallback,
        "a summary sharing no vocabulary with the latest request must be rejected"
    );
    assert!(
        !result.summary.contains("wombat"),
        "the rejected low-fidelity summary must not be used: {}",
        result.summary
    );
}

#[test]
fn coverage_failure_recovers_via_escalated_retry_before_falling_back() {
    // The model ignores the request on the first attempt but complies on the
    // escalated retry. The LLM summary must be used — no degrade to deterministic.
    struct EscalatingSummaryApi {
        plain: String,
        covering: String,
    }
    impl ApiClient for EscalatingSummaryApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            let is_summary = request
                .system_prompt
                .iter()
                .any(|p| p.contains("compacting a long coding-assistant conversation"));
            if is_summary {
                let body = request
                    .messages
                    .iter()
                    .flat_map(|m| m.blocks.iter())
                    .filter_map(|b| match b {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>();
                let escalated = body.contains("did not cover the user's most recent request");
                let text = if escalated {
                    &self.covering
                } else {
                    &self.plain
                };
                return Ok(vec![
                    AssistantEvent::TextDelta(text.clone()),
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let filler = "detail ".repeat(50);
    let session = Session {
        version: 1,
        messages: vec![
            ConversationMessage::user_text(format!(
                "please refactor the authentication middleware carefully {filler}"
            )),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("working {filler}"),
            }]),
            ConversationMessage::user_text(format!("second request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("second reply {filler}"),
            }]),
            ConversationMessage::user_text(format!("third request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("third reply {filler}"),
            }]),
        ],
        compactions: Vec::new(),
    };
    let mut runtime = ConversationRuntime::new(
        session,
        EscalatingSummaryApi {
            plain: "<summary>\n## Current Focus\n- generic unrelated wombat notes zzz\n</summary>"
                .to_string(),
            covering: "<summary>\n## Current Focus\n- refactor the authentication middleware as requested\n</summary>"
                .to_string(),
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_summarizer(EscalatingSummaryApi {
        plain: "<summary>\n## Current Focus\n- generic unrelated wombat notes zzz\n</summary>"
            .to_string(),
        covering: "<summary>\n## Current Focus\n- refactor the authentication middleware as requested\n</summary>"
            .to_string(),
    });

    let result = runtime.compact(CompactionConfig::manual(None));
    assert_eq!(
        result.summary_source,
        crate::compact::CompactionSummarySource::Llm,
        "the escalated retry should recover the LLM summary instead of falling back"
    );
    assert!(
        result.summary.contains("as requested"),
        "the covering (escalated) summary should be used: {}",
        result.summary
    );
}

#[test]
fn preserves_two_user_turns_through_a_tool_chain() {
    // A tool-heavy session: preservation must keep the last two user turns
    // verbatim even though tool exchanges sit between them, and must not let the
    // safe-split search move the boundary past the two-turn floor.
    let filler = "work ".repeat(120);
    let tool_turn = |request: &str| -> Vec<ConversationMessage> {
        vec![
            ConversationMessage::user_text(format!("{request} {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::ToolUse {
                id: "t".into(),
                name: "bash".into(),
                input: "{}".into(),
            }]),
            ConversationMessage::tool_result("t", "bash", "output", false),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("done {filler}"),
            }]),
        ]
    };
    let mut messages = Vec::new();
    messages.extend(tool_turn("turn-1 oldest"));
    messages.extend(tool_turn("turn-2 middle"));
    messages.extend(tool_turn("turn-3 newest"));
    let session = Session {
        version: 1,
        messages,
        compactions: Vec::new(),
    };

    let mut runtime = ConversationRuntime::new(
        session,
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(result.removed_message_count > 0, "compaction must fire");
    let preserved_tail = result
        .compacted_session
        .messages
        .iter()
        .skip(1)
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        preserved_tail.contains("turn-2 middle") && preserved_tail.contains("turn-3 newest"),
        "both recent user turns must be preserved verbatim through the tool chain: {preserved_tail}"
    );
    assert!(
        !preserved_tail.contains("turn-1 oldest"),
        "the oldest turn should have been summarized"
    );
}

#[test]
fn overflow_archive_keeps_pristine_tool_content() {
    // The overflow path lossily shrinks large tool output before archiving. The
    // archive must nonetheless retain the full pristine content (recoverable via
    // search), even though the live/preserved copy is truncated.
    struct OverflowOnceApi {
        calls: usize,
    }
    impl ApiClient for OverflowOnceApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Err(RuntimeError::context_overflow("window exceeded"));
            }
            Ok(vec![
                AssistantEvent::TextDelta("recovered".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    // A tool result larger than the consumed-result shrink cap (16k), with a
    // unique marker in the MIDDLE so the head+tail shrink would drop it.
    let big_output = format!(
        "{} PRISTINE_MIDDLE_MARKER {}",
        "data ".repeat(3_000),
        "more ".repeat(3_000)
    );
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("run the big job"));
    session.messages.push(ConversationMessage::assistant(vec![
        ContentBlock::ToolUse {
            id: "t".into(),
            name: "bash".into(),
            input: "{}".into(),
        },
    ]));
    session.messages.push(ConversationMessage::tool_result(
        "t", "bash", big_output, false,
    ));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "done".into(),
        }]));
    for index in 0..6 {
        session
            .messages
            .push(ConversationMessage::user_text(format!("follow {index}")));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("ok {index}"),
            }]));
    }

    let mut runtime = ConversationRuntime::new(
        session,
        OverflowOnceApi { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    runtime
        .run_turn("continue", None)
        .expect("overflow recovery succeeds");

    let archived = runtime
        .session()
        .compactions
        .iter()
        .flat_map(|record| record.messages.iter())
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolResult { output, .. } => Some(output.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        archived.contains("PRISTINE_MIDDLE_MARKER"),
        "the archive must keep the full pristine tool output, not the shrunk copy"
    );
}

#[test]
fn pinned_context_includes_key_files_and_assistant_state() {
    let filler = "detail ".repeat(50);
    let session = Session {
        version: 1,
        messages: vec![
            ConversationMessage::user_text(format!(
                "edit src/parser/lexer.rs to fix the bug {filler}"
            )),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!(
                    "DECISION_MARKER refactor the tokenizer in src/parser/lexer.rs {filler}"
                ),
            }]),
            ConversationMessage::user_text(format!("second {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("second reply {filler}"),
            }]),
            ConversationMessage::user_text(format!("third {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("third reply {filler}"),
            }]),
        ],
        compactions: Vec::new(),
    };
    // Deterministic path isolates the pinned-context extraction.
    let mut runtime = ConversationRuntime::new(
        session,
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(
        result.summary.contains("src/parser/lexer.rs"),
        "key files must be pinned: {}",
        result.summary
    );
    assert!(
        result.summary.contains("DECISION_MARKER"),
        "the latest assistant decision must be pinned: {}",
        result.summary
    );
}

#[test]
fn compaction_handles_a_lone_leading_user_message() {
    // Two consecutive user messages at the head (no assistant reply between).
    // The user→user boundary must be splittable so the lead can be compacted
    // instead of blocking compaction entirely.
    let filler = "work ".repeat(200);
    let session = Session {
        version: 1,
        messages: vec![
            ConversationMessage::user_text(format!("LEAD_REQUEST {filler}")),
            ConversationMessage::user_text(format!("second request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("reply {filler}"),
            }]),
            ConversationMessage::user_text(format!("third request {filler}")),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("reply3 {filler}"),
            }]),
        ],
        compactions: Vec::new(),
    };
    let mut runtime = ConversationRuntime::new(
        session,
        SummaryAwareApi {
            summary_text: None,
            summary_output_tokens: None,
            stop_reason: None,
        },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(
        result.removed_message_count > 0,
        "a lone leading user message must be compactable, not block compaction"
    );
    assert!(
        result.summary.contains("LEAD_REQUEST"),
        "the compacted lead request must be pinned: {}",
        result.summary
    );
}

#[test]
fn bounds_oversized_user_and_assistant_text_before_requests() {
    struct TextBoundsApi {
        calls: usize,
    }
    impl ApiClient for TextBoundsApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            let text_lengths = request
                .messages
                .iter()
                .flat_map(|message| message.blocks.iter())
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.chars().count()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(text_lengths.iter().all(|length| *length <= 120_000));
            if self.calls == 2 {
                assert!(request.messages.iter().all(|message| {
                    message.role != MessageRole::Assistant
                        || message.blocks.iter().all(|block| match block {
                            ContentBlock::Text { text } => text.chars().count() <= 64_000,
                            _ => true,
                        })
                }));
            }
            Ok(vec![
                AssistantEvent::TextDelta(if self.calls == 1 {
                    (0..4_000)
                        .map(|index| {
                            format!(
                                "oversized assistant response segment {index} keeps varied context words for bounding"
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    "done".to_string()
                }),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        TextBoundsApi { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    // Incoming user text is bounded unconditionally; assistant-text
    // shrinking is gated, so drop the threshold below the carried-over
    // turn-1 size to exercise it on the turn-2 request.
    .with_context_compaction_estimated_tokens_threshold(50_000);

    runtime
        .run_turn("u".repeat(300_000), None)
        .expect("large user turn succeeds");
    runtime
        .run_turn("next", None)
        .expect("next request stays bounded");
}

#[test]
fn repeated_turns_keep_session_memory_bounded() {
    struct SimpleApi;
    impl ApiClient for SimpleApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta(
                    (0..20)
                        .map(|index| {
                            format!(
                                "bounded memory response segment {index} keeps enough varied words"
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        SimpleApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(2_000);

    for index in 0..100 {
        runtime
            .run_turn(format!("turn-{index} {}", "x".repeat(1_000)), None)
            .expect("turn succeeds");
    }

    assert!(runtime.estimated_tokens() < 5_000);
    assert!(runtime.session().messages.len() < 20);
}

/// Regression: if the Anthropic executor receives `stop_reason: "end_turn"`
/// in a MessageDelta but the stream drops before the MessageStop event, the
/// executor now always overrides the stop_reason to "stream_truncated". This
/// ensures the conversation loop triggers a continuation instead of silently
/// returning partial output.
#[test]
fn stream_truncated_after_end_turn_triggers_continuation() {
    struct PartialThenComplete {
        calls: usize,
    }

    impl ApiClient for PartialThenComplete {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            match self.calls {
                1 => Ok(vec![
                    // Simulates what the fixed executor emits when the
                    // stream carries MessageDelta(stop_reason: "end_turn")
                    // but drops before MessageStop arrives.
                    AssistantEvent::TextDelta("half".to_string()),
                    AssistantEvent::StopReason("stream_truncated".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                2 => {
                    assert!(request.messages.iter().any(|m| {
                        m.role == MessageRole::User
                            && m.blocks.iter().any(|b| {
                                matches!(b, ContentBlock::Text { text }
                                    if text.contains("Continue the unfinished task"))
                            })
                    }));
                    Ok(vec![
                        AssistantEvent::TextDelta("-done".to_string()),
                        AssistantEvent::StopReason("end_turn".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
                _ => Err(RuntimeError::new("unexpected extra call")),
            }
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        PartialThenComplete { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("write something", None)
        .expect("should continue after stream truncation");
    assert_eq!(summary.iterations, 2, "must have sent a continuation turn");
    let last_text = summary
        .assistant_messages
        .last()
        .unwrap()
        .blocks
        .iter()
        .find_map(|b| {
            if let ContentBlock::Text { text } = b {
                Some(text.as_str())
            } else {
                None
            }
        })
        .unwrap_or("");
    assert_eq!(last_text, "-done");
}

// ----------------------------------------------------------------------
// Silent-stop fix.
//
// A turn that ends with no visible output (blank/whitespace-only text,
// empty reasoning, a filtered/proxy `" "` finish, or a post-compaction
// "nothing to add" reply) must NOT finish silently. The loop nudges the
// model to continue; if it recovers, the real text is returned; if it
// never does, a visible placeholder is returned so the desktop emits a
// non-empty `chat-done` instead of a blank stop with no error.
// ----------------------------------------------------------------------

/// A whitespace-only reply no longer ends the turn silently: the loop
/// nudges the model to respond, and after the bounded retries are
/// exhausted it returns a visible placeholder (never empty text).
#[test]
fn persistently_blank_response_ends_with_visible_placeholder() {
    struct BlankApi {
        calls: usize,
    }
    impl ApiClient for BlankApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            // After the first blank reply every later request must carry
            // the blank-response nudge.
            if self.calls > 1 {
                assert!(
                    request.messages.iter().any(|message| {
                        message.blocks.iter().any(|block| {
                            matches!(block, ContentBlock::Text { text }
                            if text.starts_with("Your latest assistant message is empty"))
                        })
                    }),
                    "expected the blank-response continuation nudge on retry {}",
                    self.calls
                );
            }
            Ok(vec![
                // A lone whitespace delta: non-empty as a String (passes the
                // "no content" guard) but blank once trimmed for display.
                AssistantEvent::TextDelta("   \n  ".to_string()),
                AssistantEvent::StopReason("end_turn".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        BlankApi { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("do the task", None)
        .expect("turn returns Ok with a visible placeholder, never a silent empty stop");

    // It retried before giving up: 1 initial + MAX_BLANK_RESPONSE_CONTINUATIONS.
    assert_eq!(summary.iterations, 3);
    let text = assistant_text_from_turn_summary(&summary);
    assert!(
        !text.trim().is_empty(),
        "the turn must never finish with empty visible text"
    );
    assert!(
        text.contains("empty response"),
        "expected the visible placeholder, got: {text:?}"
    );
}

/// The key behaviour the user asked for: a blank reply makes the model
/// *keep going*. Here it returns blank once, then real text on the nudge —
/// the turn surfaces the recovered answer, not a placeholder.
#[test]
fn blank_then_real_response_recovers_with_the_model_continuing() {
    struct BlankThenRealApi {
        calls: usize,
    }
    impl ApiClient for BlankThenRealApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::TextDelta(" ".to_string()),
                    AssistantEvent::StopReason("end_turn".to_string()),
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("Here is the answer.".to_string()),
                AssistantEvent::StopReason("end_turn".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        BlankThenRealApi { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime
        .run_turn("do the task", None)
        .expect("turn succeeds");
    assert_eq!(
        summary.iterations, 2,
        "the model was nudged once and continued"
    );
    assert_eq!(
        assistant_text_from_turn_summary(&summary),
        "Here is the answer.",
        "the recovered answer should be returned, not a placeholder"
    );
}

/// Context pressure forces a real compaction; the model then replies blank
/// every time. The turn must still recover into a visible placeholder
/// rather than a silent empty stop — confirming the fix covers the
/// compaction path the user identified.
#[test]
fn compaction_then_blank_response_recovers_not_silent() {
    struct CompactThenBlankApi;
    impl ApiClient for CompactThenBlankApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            // Prove compaction actually ran: the heavy preloaded history is
            // gone, replaced by the summary continuation message.
            assert!(
                request.messages.len() < 12,
                "expected history to be compacted before the request"
            );
            assert!(
                request
                    .messages
                    .iter()
                    .any(|message| message.blocks.iter().any(|block| {
                        matches!(block, ContentBlock::Text { text }
                        if text.contains("This session is being continued"))
                    })),
                "expected the compaction continuation summary in the request"
            );
            Ok(vec![
                AssistantEvent::TextDelta(" ".to_string()),
                AssistantEvent::StopReason("end_turn".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    // Preload a large history so the context-estimate threshold is crossed
    // and `prepare_context_for_request` summarizes it away.
    let mut session = Session::new();
    for index in 0..40 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "old-{index} {}",
                "x".repeat(500)
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "y".repeat(500),
            }]));
    }

    let mut runtime = ConversationRuntime::new(
        session,
        CompactThenBlankApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000);

    let summary = runtime
        .run_turn("continue", None)
        .expect("turn returns Ok with a visible placeholder, not a silent empty stop");

    assert!(
        summary.auto_compaction.is_some(),
        "the heavy history should have been compacted"
    );
    assert!(
        !assistant_text_from_turn_summary(&summary).trim().is_empty(),
        "blank reply after compaction must recover into visible text, never a silent stop"
    );
}

/// Regression for providers that emit a terminal `end_turn` without a text
/// delta after compaction. The empty stream must enter the same continuation
/// path as a whitespace-only response, and a later turn must still be able to
/// use the compacted session and return visible text.
#[test]
fn compaction_then_empty_stream_recovers_and_next_turn_replies() {
    struct CompactThenEmptyApi {
        calls: usize,
    }

    impl ApiClient for CompactThenEmptyApi {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            assert!(
                request.messages.iter().any(|message| {
                    message.blocks.iter().any(|block| {
                        matches!(block, ContentBlock::Text { text }
                            if text.contains("This session is being continued"))
                    })
                }),
                "every request in this regression must retain the compaction continuation"
            );

            match self.calls {
                1 => Ok(vec![
                    // No TextDelta: this is the provider response shape that
                    // previously escaped the blank-response continuation path.
                    AssistantEvent::StopReason("stop".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                2 => {
                    assert!(
                        request.messages.iter().any(|message| {
                            message.blocks.iter().any(|block| {
                                matches!(block, ContentBlock::Text { text }
                                    if text.starts_with("Your latest assistant message is empty"))
                            })
                        }),
                        "empty terminal response must trigger a continuation prompt"
                    );
                    Ok(vec![
                        AssistantEvent::TextDelta("recovered after compaction".to_string()),
                        AssistantEvent::StopReason("end_turn".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
                3 => Ok(vec![
                    AssistantEvent::TextDelta("next turn still replies".to_string()),
                    AssistantEvent::StopReason("end_turn".to_string()),
                    AssistantEvent::MessageStop,
                ]),
                _ => Err(RuntimeError::new("unexpected extra call")),
            }
        }
    }

    let mut session = Session::new();
    for index in 0..40 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "old-{index} {}",
                "x".repeat(500)
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "y".repeat(500),
            }]));
    }

    let mut runtime = ConversationRuntime::new(
        session,
        CompactThenEmptyApi { calls: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000);

    let first = runtime
        .run_turn("first request after compaction", None)
        .expect("empty terminal response should recover");
    assert_eq!(
        assistant_text_from_turn_summary(&first),
        "recovered after compaction"
    );
    assert!(first.auto_compaction.is_some());

    let second = runtime
        .run_turn("second request", None)
        .expect("a later turn must still reply after compaction");
    assert_eq!(
        assistant_text_from_turn_summary(&second),
        "next turn still replies"
    );
}

/// Contrast case / guard: a final message carrying only `Thinking` (no
/// visible text) is NOT a silent stop — the summary falls back to the
/// reasoning text, so the user still sees something. This pins the boundary
/// so a future change that drops the thinking fallback is caught here.
#[test]
fn thinking_only_final_response_is_not_a_silent_stop() {
    struct ThinkingOnlyApi;
    impl ApiClient for ThinkingOnlyApi {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::Thinking {
                    thinking: "The answer streamed as reasoning content.".to_string(),
                    signature: String::new(),
                },
                AssistantEvent::StopReason("end_turn".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ThinkingOnlyApi,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    );

    let summary = runtime.run_turn("ask", None).expect("turn succeeds");
    assert_eq!(
        assistant_text_from_turn_summary(&summary),
        "The answer streamed as reasoning content.",
        "thinking-only output must still surface text, not a silent stop"
    );
}

/// The in-band main-line reminder must reach the model *during* a long stretch
/// of narrow work — the failure it exists for is a session that spends its
/// whole context on one point, which no compaction-boundary signal can catch in
/// time.
#[test]
fn a_narrow_tool_loop_gets_an_in_band_main_line_reminder() {
    use std::cell::RefCell;
    use std::rc::Rc;

    struct EditLoopClient {
        calls: usize,
        edits: usize,
        seen_reminders: Rc<RefCell<Vec<String>>>,
    }

    impl ApiClient for EditLoopClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            for message in &request.messages {
                for block in &message.blocks {
                    if let ContentBlock::ToolResult { output, .. } = block {
                        if output.contains("Main-line check") {
                            self.seen_reminders.borrow_mut().push(output.clone());
                        }
                    }
                }
            }
            self.calls += 1;
            if self.calls <= self.edits {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: format!("edit-{}", self.calls),
                        name: "echo".to_string(),
                        input: r#"{"path":"crates/parser/src/v3.rs"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let seen_reminders = Rc::new(RefCell::new(Vec::new()));
    let tools = StaticToolExecutor::new().register("echo", |_| Ok("edited".to_string()));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        EditLoopClient {
            calls: 0,
            edits: crate::RABBIT_HOLE_FILE_REPEATS + 2,
            seen_reminders: Rc::clone(&seen_reminders),
        },
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_evidence_guard_mode(crate::EvidenceGuardMode::Off);

    runtime
        .run_turn("make the parser accept v3", None)
        .expect("turn");

    let reminders = seen_reminders.borrow();
    assert!(
        !reminders.is_empty(),
        "the model must see the reminder while the loop is still running"
    );
    let reminder = &reminders[0];
    assert!(
        reminder.starts_with("edited"),
        "the tool's own output is kept: {reminder}"
    );
    assert!(reminder.contains("crates/parser/src/v3.rs has been operated on"));
    assert!(reminder.contains("not by the user"));

    // Fires once per stretch, not on every iteration after the crossing.
    let reminder_count = runtime
        .session()
        .messages
        .iter()
        .flat_map(|message| message.blocks.iter())
        .filter(|block| {
            matches!(block, ContentBlock::ToolResult { output, .. } if output.contains("Main-line check"))
        })
        .count();
    assert_eq!(reminder_count, 1, "one reminder per stretch of work");
}

#[test]
fn the_main_line_reminder_can_be_switched_off() {
    struct EditLoopClient {
        calls: usize,
    }

    impl ApiClient for EditLoopClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls <= crate::RABBIT_HOLE_FILE_REPEATS + 2 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: format!("edit-{}", self.calls),
                        name: "echo".to_string(),
                        input: r#"{"path":"one.rs"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let tools = StaticToolExecutor::new().register("echo", |_| Ok("edited".to_string()));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        EditLoopClient { calls: 0 },
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_focus_nudge(false);

    runtime.run_turn("edit one file a lot", None).expect("turn");

    assert!(runtime
        .session()
        .messages
        .iter()
        .flat_map(|message| message.blocks.iter())
        .all(|block| !matches!(block, ContentBlock::ToolResult { output, .. } if output.contains("Main-line check"))));
}

#[test]
fn failed_shell_retry_budget_preserves_a_path_to_read_and_repair() {
    struct RecoveryClient {
        calls: usize,
    }
    impl ApiClient for RecoveryClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 4 {
                assert!(
                    request
                        .messages
                        .iter()
                        .flat_map(|message| &message.blocks)
                        .any(|block| {
                            matches!(block, ContentBlock::ToolResult { output, is_error: true, .. }
                        if output.contains("repeated_failed_tool_request"))
                        }),
                    "the third unchanged call must be refused with actionable recovery"
                );
            }
            let (name, input) = match self.calls {
                1..=3 | 6 => (
                    "bash",
                    r#"{"command":"python broken_inline_edit","description":"edit source"}"#,
                ),
                4 => ("read_file", r#"{"path":"main.tex"}"#),
                5 => ("multi_edit", r#"{"path":"main.tex","edits":[]}"#),
                _ => {
                    return Ok(vec![
                        AssistantEvent::TextDelta(
                            "source repaired and command verified".to_string(),
                        ),
                        AssistantEvent::MessageStop,
                    ])
                }
            };
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: format!("recovery-{}", self.calls),
                    name: name.to_string(),
                    input: input.to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }
    let executions = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = std::sync::Arc::clone(&executions);
    let tools = StaticToolExecutor::new()
        .register("bash", move |_| {
            let count = observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if count < 2 {
                Ok(r#"{"stderr":"re.error: bad escape \\e at position 0","returnCodeInterpretation":"exit_code:1"}"#.to_string())
            } else {
                Ok(r#"{"stdout":"verified","returnCodeInterpretation":null}"#.to_string())
            }
        })
        .register("read_file", |_| Ok("current source and revision".to_string()))
        .register("multi_edit", |_| Ok("source corrected".to_string()));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        RecoveryClient { calls: 0 },
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_evidence_guard_mode(crate::EvidenceGuardMode::Off)
    .with_focus_nudge(false);
    let result = runtime
        .run_turn("correct this file", None)
        .expect("repair remains possible");
    assert_eq!(
        executions.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "two failed executions plus one successful execution after a real correction"
    );
    assert!(assistant_text_from_turn_summary(&result).contains("source repaired"));
}

/// An explicitly capped turn enters a bounded delivery phase and returns
/// visible status instead of surfacing an internal budget error.
#[test]
fn an_explicit_request_limit_still_bounds_delivery() {
    struct NeverFinishesClient;
    impl ApiClient for NeverFinishesClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: "call".to_string(),
                    name: "retry".to_string(),
                    input: "{}".to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }

    let executions = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed_executions = std::sync::Arc::clone(&executions);
    let tools = StaticToolExecutor::new().register("retry", move |_| {
        let step = observed_executions.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(format!("saved {step}"))
    });
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        NeverFinishesClient,
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_max_iterations(40)
    .with_focus_nudge(false)
    .with_evidence_guard_mode(crate::EvidenceGuardMode::Off);

    let summary = runtime
        .run_turn("keep going forever", None)
        .expect("the runtime should deliver preserved status");
    let message = assistant_text_from_turn_summary(&summary);
    assert!(message.contains("delivery checkpoint"), "{message}");
    assert!(summary.iterations <= 43, "{}", summary.iterations);
    assert_eq!(
        executions.load(std::sync::atomic::Ordering::SeqCst),
        43,
        "after the checkpoint only the save allowance (3 calls) may run"
    );
    // The partial work stays in the session, so the user can resume rather than
    // lose the turn.
    assert!(!runtime.session().messages.is_empty());
}

#[test]
fn interactive_turn_audits_40_and_80_steps_without_withdrawing_tools() {
    #[derive(Default, Clone)]
    struct Audits(std::sync::Arc<std::sync::Mutex<Vec<usize>>>);
    impl crate::EventSink for Audits {
        fn emit(&mut self, event: &crate::RuntimeEvent) {
            if let crate::EventType::TurnProgress {
                completed_steps, tool_calls, steps_without_progress, ..
            } = &event.event_type {
                assert_eq!(completed_steps, tool_calls);
                assert_eq!(*steps_without_progress, 0);
                self.0.lock().unwrap().push(*completed_steps);
            }
        }
    }
    let audits = Audits::default();
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ToolLoopClient { calls: 0, tool_calls: 500 },
        echo_tools(),
        PermissionPolicy::new(PermissionMode::Allow),
        vec![],
    )
    .with_event_sink(Box::new(audits.clone()));
    let summary = runtime.run_turn("finish all steps", None).unwrap();
    assert_eq!(assistant_text_from_turn_summary(&summary), "done");
    assert_eq!(summary.iterations, 501);
    assert_eq!(summary.delivery_checkpoint, None);
    assert_eq!(*audits.0.lock().unwrap(), (40..=500).step_by(40).collect::<Vec<_>>());
    assert_eq!(summary.tool_results.len(), 500);
    for result in &summary.tool_results {
        assert!(matches!(&result.blocks[0], ContentBlock::ToolResult { output, is_error: false, .. }
            if output.starts_with("echoed step") && !output.contains("Runtime budget notice")));
    }
}

#[test]
fn repeated_refusal_loop_is_not_a_successful_delivery() {
    struct Repeats(usize);
    impl ApiClient for Repeats {
        fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.0 += 1;
            assert!(self.0 < 15, "ignored refusals must not spin forever");
            Ok(vec![AssistantEvent::ToolUse {
                id: format!("step-{}", self.0), name: "read_file".into(),
                input: r#"{"path":"same.txt"}"#.into(),
            }, AssistantEvent::MessageStop])
        }
    }
    let mut runtime = ConversationRuntime::new(
        Session::new(), Repeats(0),
        StaticToolExecutor::new().register("read_file", |_| Ok("unchanged".into())),
        PermissionPolicy::new(PermissionMode::Allow), vec![],
    ).with_evidence_guard_mode(crate::EvidenceGuardMode::Block);
    let summary = runtime.run_turn("investigate", None).unwrap();
    assert_eq!(summary.outcome, crate::TurnOutcome::Blocked);
    assert!(assistant_text_from_turn_summary(&summary).contains("all refused"));
    assert!(matches!(&summary.tool_results.last().unwrap().blocks[0],
        ContentBlock::ToolResult { is_error: true, output, .. } if output.contains("no_new_evidence_loop")));
}

#[test]
fn changing_only_todos_prompts_one_request_scoped_strategy_check() {
    struct Planner(usize);
    impl ApiClient for Planner {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.0 += 1;
            let messages = format!("{:?}", request.messages);
            assert_eq!(messages.contains("Progress check:"), self.0 == 4);
            assert!(!messages.contains("Runtime budget notice"));
            if self.0 == 6 {
                return Ok(vec![AssistantEvent::TextDelta("verified".into()), AssistantEvent::MessageStop]);
            }
            Ok(vec![AssistantEvent::ToolUse {
                id: format!("step-{}", self.0),
                name: if self.0 == 5 { "echo" } else { "TodoWrite" }.into(),
                input: format!("item {}", self.0),
            }, AssistantEvent::MessageStop])
        }
    }
    let mut runtime = ConversationRuntime::new(
        Session::new(), Planner(0), echo_tools().register("TodoWrite", |input| Ok(input.into())),
        PermissionPolicy::new(PermissionMode::Allow), vec![],
    ).with_evidence_guard_mode(crate::EvidenceGuardMode::Nudge);
    let summary = runtime.run_turn("investigate", None).unwrap();
    assert_eq!(summary.iterations, 6);
    assert!(!format!("{:?}", runtime.session().messages).contains("Progress check:"));
}

#[test]
fn legacy_delivery_controls_expire_without_rewriting_history_or_user_prose() {
    let mut session = Session::new();
    session.messages.push(ConversationMessage::user_text("Do not compile or restart."));
    for i in 0..9 {
        let id = format!("call-{i}");
        let output = format!("verified-{i}\n\n{}8 model request(s), about 9 minute(s){}",
            super::BUDGET_NOTICE_PREFIX, super::BUDGET_NOTICE_SUFFIX);
        session.messages.push(ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: id.clone(), name: "bash".into(), input: "{}".into(),
        }]));
        session.messages.push(ConversationMessage {
            role: MessageRole::Tool,
            blocks: vec![ContentBlock::ToolResult {
                tool_use_id: id, tool_name: "bash".into(), output, is_error: false,
            }],
            usage: None,
        });
        session.messages.push(ConversationMessage::user_text(super::DELIVERY_CHECKPOINT_TOOL_RESULT));
        session.messages.push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "partial".into(),
        }]));
    }
    let transcript = super::build_transcript_segments(&session.messages).join("\n");
    assert!(!transcript.contains("delivery checkpoint"));
    assert!(transcript.contains("verified-8"));
    let original = session.messages.clone();
    struct Inspect;
    impl ApiClient for Inspect {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            let text = format!("{:?}", request.messages);
            assert_eq!(request.messages.len(), 29);
            assert!(text.contains("Do not compile or restart."));
            assert!(text.contains("Explain: Runtime delivery checkpoint reached."));
            assert_eq!(text.matches("verified-").count(), 9);
            assert!(!text.contains("Runtime budget notice:"));
            assert!(!text.contains(super::DELIVERY_CHECKPOINT_TOOL_RESULT));
            Ok(vec![AssistantEvent::TextDelta("ok".into()), AssistantEvent::MessageStop])
        }
    }
    let mut runtime = ConversationRuntime::new(
        session, Inspect, echo_tools(), PermissionPolicy::new(PermissionMode::Allow), vec![],
    );
    runtime.run_turn("Explain: Runtime delivery checkpoint reached.", None).unwrap();
    assert_eq!(&runtime.session().messages[..original.len()], original.as_slice());
}

/// The checkpoint once refused every tool and landed between verifying results
/// and writing them (debug export 134). Saving still runs after it; new work
/// does not, and the save allowance is bounded.
#[test]
fn after_the_checkpoint_saves_run_and_new_work_is_refused() {
    struct SaveAtCheckpointClient {
        calls: usize,
    }
    impl ApiClient for SaveAtCheckpointClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            let history = format!("{:?}", request.messages);
            assert_eq!(history.contains("Runtime budget notice"), self.calls == 33);
            assert_eq!(history.contains(super::DELIVERY_CHECKPOINT_TOOL_RESULT), self.calls > 40);
            if self.calls <= 40 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: format!("verify-{}", self.calls),
                        name: "bash".to_string(),
                        input: format!(r#"{{"command":"verify {}"}}"#, self.calls),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            if self.calls == 41 {
                // Save the verified rows, and also try to start new work.
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "save".to_string(),
                        name: "write_file".to_string(),
                        input: r#"{"path":"rows.csv","content":"a,b"}"#.to_string(),
                    },
                    AssistantEvent::ToolUse {
                        id: "more".to_string(),
                        name: "WebSearch".to_string(),
                        input: r#"{"query":"one more journal"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("saved and delivered".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let saves = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let searches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (observed_saves, observed_searches) = (std::sync::Arc::clone(&saves), std::sync::Arc::clone(&searches));
    let tools = StaticToolExecutor::new()
        .register("bash", |input| Ok(format!("verified {input}")))
        .register("write_file", move |_| {
            observed_saves.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok("written".to_string())
        })
        .register("WebSearch", move |_| {
            observed_searches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok("results".to_string())
        });
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        SaveAtCheckpointClient { calls: 0 },
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_max_iterations(40)
    .with_focus_nudge(false)
    .with_evidence_guard_mode(crate::EvidenceGuardMode::Off);

    let summary = runtime
        .run_turn("verify and record many rows", None)
        .expect("the checkpoint turn delivers");
    assert_eq!(assistant_text_from_turn_summary(&summary), "saved and delivered");
    assert_eq!(saves.load(std::sync::atomic::Ordering::SeqCst), 1, "the save ran");
    assert_eq!(searches.load(std::sync::atomic::Ordering::SeqCst), 0, "new work was refused");
    let outputs = summary
        .tool_results
        .iter()
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolResult { tool_use_id, output, is_error, .. } => Some((tool_use_id.as_str(), output.as_str(), *is_error)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(outputs.iter().any(|(id, output, error)| *id == "more" && *error && output.contains("starts new work")), "{outputs:?}");
    assert!(outputs.iter().any(|(id, _, error)| *id == "save" && !*error), "{outputs:?}");
    assert_eq!(summary.delivery_checkpoint.as_deref(), Some("iteration_budget"));
    assert_eq!(summary.outcome, crate::TurnOutcome::BudgetLimited);
    let saved = format!("{:?}", runtime.session().messages);
    assert!(!saved.contains("Runtime budget notice"));
    assert!(!saved.contains(super::DELIVERY_CHECKPOINT_TOOL_RESULT));
}

/// Wall-clock exhaustion uses the same bounded delivery phase.
#[test]
fn a_slow_turn_stops_on_the_wall_clock_budget() {
    struct SlowLoopClient;
    impl ApiClient for SlowLoopClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: "call".to_string(),
                    name: "slow".to_string(),
                    input: "{}".to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }

    let tools = StaticToolExecutor::new().register("slow", |_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        Ok("still working".to_string())
    });
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        SlowLoopClient,
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_focus_nudge(false)
    .with_max_turn_duration(Some(std::time::Duration::from_millis(50)));

    let summary = runtime
        .run_turn("take your time", None)
        .expect("the wall-clock checkpoint should deliver preserved status");
    let message = assistant_text_from_turn_summary(&summary);
    assert!(message.contains("delivery checkpoint"), "{message}");
}

#[test]
fn ordinary_turns_have_no_default_hard_deadline_or_request_limit() {
    let runtime = ConversationRuntime::new(
        Session::new(), ToolLoopClient { calls: 0, tool_calls: 0 }, echo_tools(),
        PermissionPolicy::new(PermissionMode::Allow), Vec::new(),
    );
    assert_eq!(runtime.max_iterations, usize::MAX);
    assert_eq!(runtime.max_turn_duration, None);
    assert!(runtime.delivery_notice(500, std::time::Duration::from_secs(7200)).is_none());
    if std::env::var_os("ARIS_MAX_TURN_ITERATIONS").is_none() {
        assert_eq!(super::max_turn_iterations_from_env(), usize::MAX);
    }
    if std::env::var_os("ARIS_MAX_TURN_SECONDS").is_none() {
        assert_eq!(super::max_turn_duration_from_env(), None);
    }
}

#[test]
fn tool_search_publishes_a_unique_match_before_the_next_request() {
    #[derive(Clone)]
    struct RoutingClient {
        calls: usize,
        active_history: std::sync::Arc<std::sync::Mutex<Vec<std::collections::BTreeSet<String>>>>,
    }

    impl ApiClient for RoutingClient {
        fn set_active_tools(&mut self, tool_names: Option<&std::collections::BTreeSet<String>>) {
            self.active_history
                .lock()
                .expect("active history")
                .push(tool_names.cloned().unwrap_or_default());
        }

        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "search-1".to_string(),
                        name: "ToolSearch".to_string(),
                        input: r#"{"query":"browser"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            } else {
                Ok(vec![
                    AssistantEvent::TextDelta("ready".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }
    }

    let history = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let client = RoutingClient {
        calls: 0,
        active_history: history.clone(),
    };
    let tools = StaticToolExecutor::new().register("ToolSearch", |_| {
        Ok(r#"{"matches":["browser_snapshot"],"query":"browser"}"#.to_string())
    });
    let routing = DynamicToolRouting {
        catalog: ["ToolSearch", "browser_snapshot"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        active: ["ToolSearch"].into_iter().map(str::to_string).collect(),
        pinned: ["ToolSearch"].into_iter().map(str::to_string).collect(),
        max_active: 24,
    };
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        client,
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_dynamic_tool_routing(routing);

    let summary = runtime.run_turn("inspect the page", None).expect("turn");
    let history = history.lock().expect("active history");
    assert_eq!(history.len(), 2);
    assert!(!history[0].contains("browser_snapshot"));
    assert!(history[1].contains("browser_snapshot"));
    let ContentBlock::ToolResult { output, .. } = &summary.tool_results[0].blocks[0] else {
        panic!("missing discovery receipt");
    };
    let receipt: serde_json::Value = serde_json::from_str(output).unwrap();
    assert_eq!(
        receipt["activated"],
        serde_json::json!(["browser_snapshot"])
    );
    assert_eq!(receipt["available"], receipt["activated"]);
    assert_eq!(receipt["deferred_until_next_turn"], serde_json::json!([]));
    assert!(!runtime
        .dynamic_tool_routing_carry_forward()
        .contains("browser_snapshot"));
}

#[test]
fn tool_search_only_changes_the_prefix_once_and_reports_actual_visibility() {
    use serde_json::{json, Value};
    use std::collections::BTreeSet;
    #[derive(Default)]
    struct Client(usize);
    impl ApiClient for Client {
        fn set_active_tools(&mut self, _: Option<&BTreeSet<String>>) {
            self.0 += 1;
        }
        fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".into()),
                AssistantEvent::MessageStop,
            ])
        }
    }
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        Client::default(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::ReadOnly),
        vec![],
    )
    .with_dynamic_tool_routing(DynamicToolRouting {
        catalog: ["ToolSearch", "a", "b", "c"].map(str::to_owned).into(),
        active: ["ToolSearch", "a"].map(str::to_owned).into(),
        pinned: ["ToolSearch".into()].into(),
        max_active: 2,
    });
    let mut search = |query: &str, matches: &[&str]| -> Value {
        serde_json::from_str(&runtime.activate_tool_search_matches(
            &json!({"query":query}).to_string(),
            json!({"matches":matches,"activated":["unknown"]}).to_string(),
        ))
        .unwrap()
    };
    let broad = search("keyword", &["a", "b", "unknown", "c"]);
    assert_eq!(broad["matches"], json!(["a", "b", "c"]));
    assert_eq!(broad["available"], json!(["a"]));
    assert_eq!(broad["activated"], json!([]));
    assert_eq!(search("select:unknown", &["unknown"])["matches"], json!([]));
    assert_eq!(search("select:a", &["a"])["activated"], json!([]));
    let exact = search("select:b,b,c", &["b", "b", "c"]);
    assert_eq!(exact["activated"], json!(["b"]));
    assert_eq!(exact["deactivated"], json!(["a"]));
    assert_eq!(exact["active_tool_count"], 2);
    assert_eq!(exact["deferred_until_next_turn"], json!(["c"]));
    assert_eq!(search("select:b", &["b"])["activated"], json!([]));
    let late = search("select:c", &["c"]);
    assert_eq!(late["available"], json!([]));
    assert_eq!(late["deferred_until_next_turn"], json!(["c"]));
    assert_eq!(runtime.api_client.0, 2, "initial plus one real change");
    assert_eq!(
        runtime.dynamic_tool_routing_carry_forward(),
        ["c".into()].into()
    );
    runtime.run_turn("next user turn", None).unwrap();
    assert!(runtime.active_schema_names().unwrap().contains("c"));
    assert!(runtime.dynamic_tool_routing_carry_forward().is_empty());
    let result = runtime.activate_tool_search_matches(
        r#"{"query":"a"}"#,
        format!("{}\n\nHook feedback:\nkeep", json!({"matches":["a","c"]})),
    );
    let body = result.strip_suffix("\n\nHook feedback:\nkeep").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap()["activated"],
        json!(["a"])
    );
    assert_eq!(runtime.api_client.0, 4);
}

fn routing_state(active: &[&str], pinned: &[&str], max_active: usize) -> DynamicToolRoutingState {
    DynamicToolRoutingState {
        catalog: [
            "ToolSearch",
            "read_file",
            "grep_search",
            "glob_search",
            "browser_click",
            "browser_snapshot",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        active: active.iter().copied().map(str::to_string).collect(),
        pinned: pinned.iter().copied().map(str::to_string).collect(),
        max_active,
        last_used: std::collections::BTreeMap::new(),
        tick: 0,
        initial_positions: Default::default(),
        used_this_turn: std::collections::BTreeSet::new(),
        pending_next_turn: std::collections::BTreeSet::new(),
        search_expanded: false,
    }
}

#[test]
fn active_but_unused_browser_tool_is_not_carried_to_the_next_turn() {
    struct DoneClient;
    impl ApiClient for DoneClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let routing = DynamicToolRouting {
        catalog: ["ToolSearch", "browser_snapshot"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        active: ["ToolSearch", "browser_snapshot"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        pinned: ["ToolSearch"].into_iter().map(str::to_string).collect(),
        max_active: 24,
    };
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        DoneClient,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_dynamic_tool_routing(routing);

    runtime
        .run_turn("answer without browsing", None)
        .expect("turn");

    assert!(!runtime
        .dynamic_tool_routing_carry_forward()
        .contains("browser_snapshot"));
}

#[test]
fn dynamic_tool_routing_breaks_unused_ties_at_the_schema_tail_only() {
    let mut state = routing_state(
        &["ToolSearch", "glob_search", "grep_search", "read_file"],
        &["ToolSearch"],
        4,
    );
    let mut legacy = state.clone();
    assert_eq!(
        legacy.activate(vec!["browser_click".into()]).1,
        ["glob_search"]
    );
    state.initial_positions = ["ToolSearch", "glob_search", "grep_search", "read_file"]
        .into_iter()
        .enumerate()
        .map(|(i, n)| (n.to_owned(), i))
        .collect();
    let mut used = state.clone();
    used.touch("read_file");
    assert_eq!(
        used.activate(vec!["browser_click".into()]).1,
        ["grep_search"]
    );
    let (_, evicted) = state.activate(vec!["browser_click".into(), "browser_snapshot".into()]);
    assert_eq!(evicted, ["read_file", "grep_search"]);
    assert!(state.active.contains("glob_search"));
    assert!(state.used_this_turn.is_empty());
}

#[test]
fn dynamic_tool_routing_schema_budget_protects_discovery() {
    let mut state = routing_state(&["ToolSearch", "read_file", "grep_search"], &["ToolSearch"], 8);
    let costs = ["ToolSearch", "read_file", "grep_search", "browser_click"]
        .into_iter().map(|name| (name.to_owned(), 100)).collect();
    let (_, evicted) = state.activate_budgeted(
        vec!["read_file".into(), "browser_click".into()], &costs, Some(200),
    );
    assert_eq!(evicted, vec!["grep_search"]);
    assert!(state.active.contains("ToolSearch") && state.active.contains("read_file"));
    assert!(state.active.contains("browser_click"));
}

#[test]
fn dynamic_tool_routing_evicts_the_least_recently_used_unpinned_tool() {
    let mut state = routing_state(
        &["ToolSearch", "read_file", "grep_search", "glob_search"],
        &["ToolSearch", "read_file"],
        4,
    );
    state.touch("grep_search");

    let (activated, evicted) = state.activate(vec![
        "browser_click".to_string(),
        "browser_snapshot".to_string(),
    ]);

    assert_eq!(activated, vec!["browser_click", "browser_snapshot"]);
    // `glob_search` was never used this turn; `grep_search` was used once.
    assert_eq!(evicted, vec!["glob_search", "grep_search"]);
    assert_eq!(state.active.len(), 4);
    assert!(state.active.contains("ToolSearch"));
    assert!(state.active.contains("read_file"));
}

#[test]
fn dynamic_tool_routing_never_evicts_a_pinned_tool() {
    let mut state = routing_state(
        &["ToolSearch", "read_file"],
        &["ToolSearch", "read_file"],
        2,
    );

    let (activated, evicted) = state.activate(vec![
        "browser_click".to_string(),
        "browser_snapshot".to_string(),
    ]);

    // When pins fill all slots, report no admission instead of silently
    // exceeding the live cap or publishing a phantom activation.
    assert!(activated.is_empty());
    assert!(evicted.is_empty());
    assert_eq!(state.active, state.pinned);
}

#[test]
fn dynamic_tool_routing_ignores_names_outside_the_authorized_catalog() {
    let mut state = routing_state(&["ToolSearch"], &["ToolSearch"], 4);

    let (activated, evicted) = state.activate(vec!["rm_rf".to_string()]);

    assert!(activated.is_empty());
    assert!(evicted.is_empty());
    assert!(!state.active.contains("rm_rf"));
}

/// Calling a deferred tool must not rewrite the tool array mid-turn.
///
/// Tool schemas head the prompt, so each such rewrite invalidates the provider
/// prefix cache and re-bills the entire transcript. In one measured session
/// five of them re-paid 249k of 364k total input tokens. The tool still runs;
/// it simply becomes visible again at the next turn boundary.
#[test]
fn calling_a_deferred_tool_does_not_rewrite_the_tool_array_mid_turn() {
    struct ProbeClient {
        calls: usize,
        active_history: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        active: Option<String>,
    }

    impl ApiClient for ProbeClient {
        fn set_active_tools(&mut self, names: Option<&std::collections::BTreeSet<String>>) {
            self.active = names.map(|names| names.iter().cloned().collect::<Vec<_>>().join(","));
        }

        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.active_history
                .lock()
                .expect("history")
                .push(self.active.clone().unwrap_or_default());
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "call-1".to_string(),
                        name: "browser_snapshot".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let history = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let client = ProbeClient {
        calls: 0,
        active_history: history.clone(),
        active: None,
    };
    let tools = StaticToolExecutor::new().register("browser_snapshot", |_| Ok("{}".to_string()));
    let routing = DynamicToolRouting {
        catalog: ["ToolSearch", "browser_snapshot"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        active: ["ToolSearch"].into_iter().map(str::to_string).collect(),
        pinned: ["ToolSearch"].into_iter().map(str::to_string).collect(),
        max_active: 24,
    };
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        client,
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_dynamic_tool_routing(routing);

    runtime.run_turn("take a snapshot", None).expect("turn");

    let history = history.lock().expect("history");
    assert_eq!(history.len(), 2);
    assert!(
        history
            .iter()
            .all(|active| !active.contains("browser_snapshot")),
        "the array must be identical across the turn: {history:?}"
    );
    // But the next turn starts with it visible, so the capability is not lost.
    assert!(
        runtime
            .dynamic_tool_routing_carry_forward()
            .contains("browser_snapshot"),
        "a tool the turn actually used must carry into the next plan"
    );
}

#[test]
fn repeated_tool_results_are_nudged_then_blocked_without_reexecuting() {
    struct RepeatingClient {
        calls: usize,
    }

    impl ApiClient for RepeatingClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            let blocked = request.messages.last().is_some_and(|message| {
                message.blocks.iter().any(|block| {
                    matches!(
                        block,
                        ContentBlock::ToolResult { output, .. }
                            if output.contains("no_new_evidence_loop")
                    )
                })
            });
            if blocked {
                return Ok(vec![
                    AssistantEvent::TextDelta(
                        "The repeated read is blocked; I will stop.".to_string(),
                    ),
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::ToolUse {
                    id: format!("read-{}", self.calls),
                    name: "read_file".to_string(),
                    input: r#"{"path":"same.txt"}"#.to_string(),
                },
                AssistantEvent::MessageStop,
            ])
        }
    }

    let executions = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed_executions = executions.clone();
    let tools = StaticToolExecutor::new().register("read_file", move |_| {
        observed_executions.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("unchanged contents".to_string())
    });
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        RepeatingClient { calls: 0 },
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_focus_nudge(false);

    let summary = runtime
        .run_turn("inspect until useful", None)
        .expect("turn");
    assert_eq!(
        executions.load(std::sync::atomic::Ordering::SeqCst),
        7,
        "the eighth identical attempt must be refused before execution"
    );
    let outputs = summary
        .tool_results
        .iter()
        .flat_map(|message| message.blocks.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolResult { output, .. } => Some(output.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(outputs
        .iter()
        .any(|output| output.contains("Evidence check")));
    assert!(outputs
        .iter()
        .any(|output| output.contains("no_new_evidence_loop")));
}

#[test]
fn large_tool_output_is_addressable_without_entering_model_context_in_full() {
    struct ArtifactClient {
        calls: usize,
    }
    impl ApiClient for ArtifactClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "large-1".to_string(),
                        name: "large_read".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            let output = request
                .messages
                .iter()
                .flat_map(|message| message.blocks.iter())
                .find_map(|block| match block {
                    ContentBlock::ToolResult { output, .. } => Some(output),
                    _ => None,
                })
                .expect("projected tool result");
            let value: serde_json::Value =
                serde_json::from_str(output).expect("artifact reference envelope");
            assert_eq!(value["status"], "referenced");
            assert!(output.chars().count() < crate::TOOL_OUTPUT_ARTIFACT_THRESHOLD_CHARS);
            let path = value["persistedOutputPath"]
                .as_str()
                .expect("artifact path");
            assert!(std::path::Path::new(path).is_file());
            assert!(std::fs::read_to_string(path)
                .expect("full artifact")
                .contains("middle evidence"));
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    let directory = tempfile::tempdir().expect("temporary project");
    let context = crate::ProjectExecutionContext::new(directory.path());
    let output = format!(
        "start\n{}\nmiddle evidence\n{}\nend",
        "x".repeat(30_000),
        "y".repeat(30_000)
    );
    let tools = StaticToolExecutor::new().register("large_read", move |_| Ok(output.clone()));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ArtifactClient { calls: 0 },
        tools,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    );

    crate::with_project_execution_context(&context, || {
        runtime.run_turn("inspect it", None).expect("turn")
    });
}

#[test]
fn low_context_budget_lowers_the_large_output_reference_threshold() {
    struct OneShotClient;
    impl ApiClient for OneShotClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }
    let runtime = ConversationRuntime::new(
        Session::new(),
        OneShotClient,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(20_000);

    assert_eq!(
        runtime.tool_output_artifact_threshold_chars(),
        crate::tool_output_artifact::MIN_TOOL_OUTPUT_ARTIFACT_THRESHOLD_CHARS
    );
}

#[test]
fn evidence_ledger_observes_pristine_text_instead_of_the_context_projection() {
    struct TwoToolClient {
        calls: usize,
    }
    impl ApiClient for TwoToolClient {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls += 1;
            if self.calls <= 2 {
                return Ok(vec![
                    AssistantEvent::ToolUse {
                        id: format!("call-{}", self.calls),
                        name: "projected".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]);
            }
            Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }

    struct ProjectingExecutor;
    impl ToolExecutor for ProjectingExecutor {
        fn execute(&mut self, _tool_name: &str, _input: &str) -> Result<String, ToolError> {
            unreachable!("rich execution path")
        }

        fn execute_output_batch(
            &mut self,
            invocations: &[ToolInvocation],
        ) -> Vec<Result<ToolOutput, ToolError>> {
            invocations
                .iter()
                .map(|invocation| {
                    Ok(ToolOutput {
                        text: "same compact preview".to_string(),
                        media: Vec::new(),
                        reported_error: false,
                        evidence_text: Some(format!(
                            "distinct pristine evidence from {}",
                            invocation.tool_use_id
                        )),
                    })
                })
                .collect()
        }
    }

    struct ObservationSink(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
    impl crate::EventSink for ObservationSink {
        fn emit(&mut self, event: &crate::RuntimeEvent) {
            if let crate::EventType::EvidenceObservation { novelty, .. } = &event.event_type {
                self.0.lock().expect("observations").push(novelty.clone());
            }
        }
    }

    let observations = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        TwoToolClient { calls: 0 },
        ProjectingExecutor,
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_event_sink(Box::new(ObservationSink(observations.clone())));

    runtime.run_turn("inspect twice", None).expect("turn");
    assert_eq!(
        observations.lock().expect("observations").as_slice(),
        ["new", "new"]
    );
}

/// Asks for `tool_calls` distinct `echo` calls, one per request, then answers.
struct ToolLoopClient {
    calls: usize,
    tool_calls: usize,
}

impl ApiClient for ToolLoopClient {
    fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        self.calls += 1;
        if self.calls <= self.tool_calls {
            return Ok(vec![
                AssistantEvent::ToolUse {
                    id: format!("step-{}", self.calls),
                    name: "echo".to_string(),
                    input: format!("step {}", self.calls),
                },
                AssistantEvent::MessageStop,
            ]);
        }
        Ok(vec![
            AssistantEvent::TextDelta("done".to_string()),
            AssistantEvent::MessageStop,
        ])
    }
}

fn echo_tools() -> StaticToolExecutor {
    StaticToolExecutor::new().register("echo", |input| Ok(format!("echoed {input}")))
}

#[test]
fn many_tool_calls_in_a_roomy_window_do_not_compact_the_session() {
    let session = session_with_four_large_turns();
    let earlier_messages = session.messages.len();
    let mut runtime = ConversationRuntime::new(
        session,
        ToolLoopClient {
            calls: 0,
            tool_calls: 45,
        },
        echo_tools(),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    )
    .with_max_iterations(100)
    .with_context_compaction_estimated_tokens_threshold(1_000_000);

    let summary = runtime
        .run_turn("walk through every step", None)
        .expect("turn completes");

    // Past the tool-call interval, but at a few percent of the budget: there
    // is nothing to gain from summarizing, so nothing is.
    assert!(
        summary.auto_compaction.is_none(),
        "{:?}",
        summary.auto_compaction
    );
    assert!(runtime.session().compactions.is_empty());
    // Earlier turns, the request, 45 tool exchanges and the answer, verbatim.
    assert_eq!(
        runtime.session().messages.len(),
        earlier_messages + 1 + 45 * 2 + 1
    );
}

#[test]
fn single_threshold_preserves_history_through_tool_loops_until_budget() {
    for at_budget in [false, true] {
        let mut session = Session::new();
        for turn in 0..12 {
            session.messages.push(ConversationMessage::user_text(format!("question {turn}")));
            session.messages.push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "answer ".repeat(2_000),
            }]));
        }
        let tokens = crate::estimate_session_tokens(&session);
        let budget = if at_budget { tokens } else { tokens * 4 / 3 };
        let mut runtime = ConversationRuntime::new(
            session,
            ToolLoopClient {
                calls: 0,
                tool_calls: 45,
            },
            echo_tools(),
            PermissionPolicy::new(PermissionMode::WorkspaceWrite),
            Vec::new(),
        )
        .with_max_iterations(100)
        .with_compaction_budget(budget)
        .without_early_compaction();

        let summary = runtime.run_turn("keep going", None).expect("turn completes");
        assert_eq!(summary.auto_compaction.is_some(), at_budget);
        assert_eq!(runtime.session().compactions.len(), usize::from(at_budget));
        if at_budget {
            // The ordinary preservation target keeps more than the emergency tail.
            assert!(runtime.session().compactions[0].preserved_message_count > 8);
        }
    }
}

#[test]
fn soft_checkpoint_under_pressure_keeps_the_previous_turn_verbatim() {
    // One large finished turn, then a tool-heavy one whose fourteen messages
    // are more than the overflow path's eight-message tail could keep.
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("old request"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "old answer ".repeat(4_000),
        }]));
    session
        .messages
        .push(ConversationMessage::user_text("previous request"));
    for step in 0..6 {
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::ToolUse {
                id: format!("previous-{step}"),
                name: "echo".to_string(),
                input: format!("previous {step}"),
            }]));
        session.messages.push(ConversationMessage::tool_result(
            format!("previous-{step}"),
            "echo",
            format!("echoed previous {step}"),
            false,
        ));
    }
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "previous answer".to_string(),
        }]));
    // ~75% of the budget: past the soft-checkpoint ratio, short of the point
    // where the budget-time overflow path takes over.
    let budget = crate::estimate_session_tokens(&session) * 4 / 3;
    let mut runtime = ConversationRuntime::new(
        session,
        ToolLoopClient {
            calls: 0,
            tool_calls: 1,
        },
        echo_tools(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        Vec::new(),
    )
    .with_context_compaction_estimated_tokens_threshold(budget);

    let summary = runtime
        .run_turn("current request", None)
        .expect("turn completes");

    assert!(
        summary
            .auto_compaction
            .is_some_and(|event| event.removed_message_count > 0),
        "the large old turn should be summarized: {:?}",
        summary.auto_compaction
    );
    let messages = &runtime.session().messages;
    let user_texts = messages
        .iter()
        .filter(|message| message.role == MessageRole::User)
        .filter_map(|message| {
            message.blocks.iter().find_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
        })
        .collect::<Vec<_>>();
    assert!(!user_texts.contains(&"old request"), "{user_texts:?}");
    assert!(user_texts.contains(&"previous request"), "{user_texts:?}");
    assert!(user_texts.contains(&"current request"), "{user_texts:?}");
    // Every earlier tool result survives verbatim, plus this turn's.
    let tool_results = messages
        .iter()
        .flat_map(|message| &message.blocks)
        .filter(|block| matches!(block, ContentBlock::ToolResult { .. }))
        .count();
    assert_eq!(tool_results, 7);
}

fn image_tool_message(n: usize) -> ConversationMessage {
    ConversationMessage {
        role: MessageRole::Tool,
        blocks: vec![
            ContentBlock::ToolResult {
                tool_use_id: format!("call-{n}"),
                tool_name: "ReadMediaFile".to_string(),
                output: format!("render {n}"),
                is_error: false,
            },
            ContentBlock::Image { media_type: "image/png".to_string(), data: format!("PIXELS{n}") },
        ],
        usage: None,
    }
}

fn request_images(messages: &[ConversationMessage]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|message| &message.blocks)
        .filter_map(|block| match block {
            ContentBlock::Image { data, .. } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn request_keeps_only_newest_images_and_notes_the_rest_in_their_tool_results() {
    let mut messages: Vec<ConversationMessage> = (1..=9).map(image_tool_message).collect();
    let omitted = super::limit_request_images(&mut messages, super::MAX_REQUEST_IMAGES);
    assert_eq!(omitted, 9 - super::MAX_REQUEST_IMAGES);
    let kept = request_images(&messages);
    assert_eq!(kept.len(), super::MAX_REQUEST_IMAGES);
    assert_eq!(kept.last().map(String::as_str), Some("PIXELS9"), "newest image survives");
    assert!(!kept.contains(&"PIXELS1".to_string()), "oldest image is dropped");
    let ContentBlock::ToolResult { output, .. } = &messages[0].blocks[0] else { panic!("tool result") };
    assert!(output.starts_with("render 1") && output.contains("ReadMediaFile"), "{output}");
    assert_eq!(messages[0].blocks.len(), 1, "image block removed, tool result kept");
}

#[test]
fn omitted_user_images_become_a_visible_note() {
    let mut messages = vec![
        ConversationMessage {
            role: MessageRole::User,
            blocks: vec![
                ContentBlock::Text { text: "look".to_string() },
                ContentBlock::Image { media_type: "image/jpeg".to_string(), data: "OLD".to_string() },
            ],
            usage: None,
        },
        image_tool_message(2),
    ];
    assert_eq!(super::limit_request_images(&mut messages, 1), 1);
    assert!(matches!(&messages[0].blocks[1], ContentBlock::Text { text } if text.contains("already viewed")));
    assert_eq!(request_images(&messages), vec!["PIXELS2".to_string()]);
}

#[test]
fn timeout_retries_resend_a_lighter_request_instead_of_the_identical_one() {
    struct TimeoutThenOk {
        seen: std::sync::Arc<std::sync::Mutex<Vec<usize>>>,
    }
    impl ApiClient for TimeoutThenOk {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            let mut seen = self.seen.lock().expect("seen");
            seen.push(request_images(&request.messages).len());
            if seen.len() == 1 {
                return Err(RuntimeError::new("OpenAI API error 408 Request Timeout: "));
            }
            Ok(vec![AssistantEvent::TextDelta("done".to_string()), AssistantEvent::MessageStop])
        }
    }

    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut session = Session::new();
    for n in 1..=8 {
        session.messages.push(image_tool_message(n));
    }
    let mut runtime = ConversationRuntime::new(
        session,
        TimeoutThenOk { seen: seen.clone() },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    );
    runtime.run_turn("continue", None).expect("turn recovers after one timeout");
    let seen = seen.lock().expect("seen").clone();
    assert_eq!(seen, vec![super::MAX_REQUEST_IMAGES, super::TIMEOUT_RETRY_REQUEST_IMAGES]);
    // the stored session still has every image
    assert_eq!(request_images(&runtime.session().messages).len(), 8);
}

#[test]
fn turn_context_rides_on_this_turns_user_message_in_requests_only() {
    use crate::session::{ContentBlock, ConversationMessage, MessageRole, Session};
    use crate::permissions::{PermissionMode, PermissionPolicy};

    #[derive(Clone)]
    struct Recorder {
        requests: std::sync::Arc<std::sync::Mutex<Vec<Vec<ConversationMessage>>>>,
    }
    impl ApiClient for Recorder {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            let mut requests = self.requests.lock().unwrap();
            requests.push(request.messages);
            Ok(if requests.len() == 1 {
                vec![
                    AssistantEvent::ToolUse {
                        id: "t1".to_string(),
                        name: "echo".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]
            } else {
                vec![AssistantEvent::TextDelta("done".to_string()), AssistantEvent::MessageStop]
            })
        }
    }

    let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut session = Session::new();
    session.messages.push(ConversationMessage::user_text("earlier question"));
    session.messages.push(ConversationMessage::assistant(vec![ContentBlock::Text {
        text: "earlier answer".to_string(),
    }]));
    let mut runtime = ConversationRuntime::new(
        session,
        Recorder { requests: requests.clone() },
        StaticToolExecutor::new().register("echo", |_input| Ok("echoed".to_string())),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    );
    runtime.set_turn_context(Some("# recalled history\n- old decision".to_string()));
    runtime.run_turn("what did we decide?", None).expect("turn");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2, "tool call then answer");
    for messages in requests.iter() {
        // Earlier history is sent exactly as stored: its cached prefix holds.
        assert_eq!(messages[0], ConversationMessage::user_text("earlier question"));
        let turn = &messages[2];
        assert_eq!(turn.role, MessageRole::User);
        assert!(matches!(turn.blocks.last(), Some(ContentBlock::Text { text }) if text.contains("old decision")));
    }
    // The Session keeps only what the user wrote.
    assert_eq!(runtime.session().messages[2], ConversationMessage::user_text("what did we decide?"));
    drop(requests);

    // The context belongs to that turn alone.
    runtime.run_turn("next question", None).expect("second turn");
    let last = runtime.session().messages.len();
    assert!(last > 4);
}

#[test]
fn catalog_context_reuses_only_an_identical_live_catalog_across_runtimes() {
    #[derive(Default)]
    struct Recorder(Vec<Vec<ConversationMessage>>);
    impl ApiClient for Recorder {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.0.push(request.messages);
            Ok(vec![
                AssistantEvent::TextDelta("done".into()),
                AssistantEvent::MessageStop,
            ])
        }
    }
    let make = |session| {
        ConversationRuntime::new(
            session,
            Recorder::default(),
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::Allow),
            vec!["system".into()],
        )
    };
    let mut first = make(Session::new());
    first.set_catalog_context(Some("live skills".into()), None);
    first.run_turn("continue", None).unwrap();
    let prefix = first.api_client.0[0].clone();
    assert_eq!(prefix[0].blocks.len(), 2);
    let anchor = first.catalog_anchor().unwrap();
    let stored = first.into_session();
    assert_eq!(
        stored.messages[0],
        ConversationMessage::user_text("continue")
    );
    let mut second = make(stored.clone());
    second.set_catalog_context(Some("live skills".into()), Some(anchor));
    second.set_turn_context(Some("private recall".into()));
    second.run_turn("continue", None).unwrap();
    let request = &second.api_client.0[0];
    assert!(request.starts_with(&prefix));
    assert_eq!(request[2].blocks.len(), 2);
    assert!(
        matches!(&request[2].blocks[1], ContentBlock::Text { text } if text == "private recall")
    );
    assert_eq!(
        second.session().messages[2],
        ConversationMessage::user_text("continue")
    );
    // A changed catalog is attached to the new user, not the old one.
    let previous = second.catalog_anchor();
    second.set_catalog_context(Some("different skills".into()), previous);
    second.run_turn("new task", None).unwrap();
    let changed = &second.api_client.0[1];
    assert_eq!(&changed[..4], &second.session().messages[..4]);
    assert!(
        matches!(&changed[4].blocks[1], ContentBlock::Text { text } if text == "different skills")
    );
    // No catalog supplied on a revision: no automatic replay of any prior data.
    second.run_turn("revision", None).unwrap();
    assert_eq!(second.api_client.0[2], second.session().messages[..7]);
    assert!(second.catalog_anchor().is_none());
    let mut edited = stored;
    edited.messages[0] = ConversationMessage::user_text("replacement");
    let mut replaced = make(edited);
    replaced.set_catalog_context(Some("live skills".into()), Some(anchor));
    replaced.run_turn("next", None).unwrap();
    assert_eq!(replaced.api_client.0[0][0].blocks.len(), 1);
    assert_eq!(replaced.api_client.0[0][2].blocks.len(), 2);
}

#[test]
fn catalog_context_compaction_reanchors_only_to_a_surviving_request() {
    let mut session = Session::new();
    let mut context = crate::request_context::RequestContext::default();
    context.catalog = Some("live catalog".into());
    context.begin(&session);
    session
        .messages
        .push(ConversationMessage::user_text("first"));
    context.finish(&session, true);
    context.catalog = Some("live catalog".into());
    context.turn = Some("current cue".into());
    context.begin(&session);
    assert!(context.tokens > crate::estimate_text_tokens("live catalog"));
    let summary = ConversationMessage::user_text("summary");
    let mut messages = vec![summary.clone(), ConversationMessage::user_text("second")];
    context.compacted(1);
    context.attach(&mut messages);
    assert_eq!(messages[0], summary);
    assert_eq!(messages[1].blocks.len(), 3);
    context.compacted(2);
    let mut removed = vec![summary.clone(), ConversationMessage::user_text("second")];
    context.attach(&mut removed);
    assert_eq!(removed[0], summary);
    assert_eq!(removed[1].blocks.len(), 1);
    context.finish(&session, false);
    assert!(context.anchor.is_none());
    assert_eq!(context.tokens, 0);
}

/// A removed transcript that needs several Map calls and a Reduce.
fn map_reduce_sized_session() -> Session {
    let filler = "context ".repeat(1_000); // ~8k chars per message
    let mut session = Session::new();
    for index in 0..40 {
        session
            .messages
            .push(ConversationMessage::user_text(format!(
                "ask {index} {filler}"
            )));
        session
            .messages
            .push(ConversationMessage::assistant(vec![ContentBlock::Text {
                text: format!("reply {index} {filler}"),
            }]));
    }
    session
}

const CANCEL_TEST_SUMMARY: &str =
    "<summary>\n## Current Focus\n- condensed notes of the asks and replies\n</summary>";

fn is_summary_request(request: &ApiRequest) -> bool {
    request
        .system_prompt
        .iter()
        .any(|prompt| prompt.contains("You are compacting"))
}

/// Answers its first `ok_summaries` summary requests, then fails them the way
/// an executor reports a Stop that arrived while it waited on the provider.
/// Any other request is the chat model finishing the turn; those are counted.
#[derive(Clone)]
struct InterruptedAfterCalls {
    summary_calls: std::rc::Rc<std::cell::Cell<usize>>,
    chat_calls: std::rc::Rc<std::cell::Cell<usize>>,
    ok_summaries: usize,
}

impl InterruptedAfterCalls {
    fn new(ok_summaries: usize) -> Self {
        Self {
            summary_calls: std::rc::Rc::new(std::cell::Cell::new(0)),
            chat_calls: std::rc::Rc::new(std::cell::Cell::new(0)),
            ok_summaries,
        }
    }
}

impl ApiClient for InterruptedAfterCalls {
    fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        if !is_summary_request(&request) {
            self.chat_calls.set(self.chat_calls.get() + 1);
            return Ok(vec![
                AssistantEvent::TextDelta("done".to_string()),
                AssistantEvent::MessageStop,
            ]);
        }
        let call = self.summary_calls.get() + 1;
        self.summary_calls.set(call);
        if call > self.ok_summaries {
            return Err(RuntimeError::new("interrupted by user"));
        }
        Ok(vec![
            AssistantEvent::TextDelta(CANCEL_TEST_SUMMARY.to_string()),
            AssistantEvent::MessageStop,
        ])
    }
}

/// Records compaction progress and fallback events by their display names.
struct CompactionEventLog {
    events: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl crate::EventSink for CompactionEventLog {
    fn emit(&mut self, event: &crate::RuntimeEvent) {
        if matches!(
            event.event_type,
            crate::EventType::CompactionProgress { .. }
                | crate::EventType::CompactionSummaryFallback { .. }
        ) {
            self.events
                .lock()
                .expect("compaction events")
                .push(event.event_type.to_string());
        }
    }
}

#[test]
fn a_stop_during_map_reduce_abandons_the_compaction_and_keeps_the_session() {
    let session = map_reduce_sized_session();
    let before = session.messages.clone();
    let client = InterruptedAfterCalls::new(1);
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut runtime = ConversationRuntime::new(
        session,
        client.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_summarizer(client.clone())
    .with_event_sink(Box::new(CompactionEventLog {
        events: std::sync::Arc::clone(&events),
    }));

    let result = runtime.compact(CompactionConfig::manual(None));

    assert_eq!(result.removed_message_count, 0);
    assert_eq!(
        result.summary_source,
        crate::compact::CompactionSummarySource::Skipped
    );
    assert_eq!(
        runtime.session.messages, before,
        "a stopped compaction must not swap history for a deterministic summary"
    );
    assert_eq!(
        client.summary_calls.get(),
        2,
        "nothing may be sent after the request that reported the Stop"
    );
    assert_eq!(
        *events.lock().expect("compaction events"),
        vec![
            "compaction_progress:started".to_string(),
            "compaction_progress:finished".to_string(),
        ],
        "a cancelled summary still closes its progress and is not a fallback"
    );

    // Later compactions in the same stopped turn send nothing either.
    runtime.compact(CompactionConfig::manual(None));
    assert_eq!(client.summary_calls.get(), 2);
}

#[test]
fn a_stop_between_summary_calls_sends_no_further_request() {
    /// The Stop lands while the first Map call is running; that call still
    /// returns a summary, as a provider that already answered would.
    #[derive(Clone)]
    struct StopsTheTurn {
        calls: std::rc::Rc<std::cell::Cell<usize>>,
        stop: std::rc::Rc<std::cell::Cell<bool>>,
    }
    impl ApiClient for StopsTheTurn {
        fn stream(&mut self, _request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.calls.set(self.calls.get() + 1);
            self.stop.set(true);
            Ok(vec![
                AssistantEvent::TextDelta(CANCEL_TEST_SUMMARY.to_string()),
                AssistantEvent::MessageStop,
            ])
        }
    }
    struct StoppableTools(std::rc::Rc<std::cell::Cell<bool>>);
    impl ToolExecutor for StoppableTools {
        fn execute(&mut self, tool_name: &str, _input: &str) -> Result<String, ToolError> {
            Err(ToolError::new(format!("no tool `{tool_name}` here")))
        }
        fn is_cancelled(&self) -> bool {
            self.0.get()
        }
    }

    let session = map_reduce_sized_session();
    let before = session.messages.clone();
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let stop = std::rc::Rc::new(std::cell::Cell::new(false));
    let summarizer = StopsTheTurn {
        calls: std::rc::Rc::clone(&calls),
        stop: std::rc::Rc::clone(&stop),
    };
    let mut runtime = ConversationRuntime::new(
        session,
        summarizer.clone(),
        StoppableTools(std::rc::Rc::clone(&stop)),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_summarizer(summarizer);

    let result = runtime.compact(CompactionConfig::manual(None));

    assert_eq!(calls.get(), 1, "the remaining Map calls must not be sent");
    assert_eq!(result.removed_message_count, 0);
    assert_eq!(runtime.session.messages, before);
}

#[test]
fn a_stop_during_an_in_turn_compaction_ends_the_turn_without_a_model_request() {
    let client = InterruptedAfterCalls::new(0);
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        client.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_summarizer(client.clone());

    let error = runtime
        .run_turn("continue", None)
        .expect_err("a Stop during the compaction must end the turn");

    assert!(error.is_interrupted(), "unexpected error: {error}");
    assert_eq!(client.summary_calls.get(), 1);
    assert_eq!(
        client.chat_calls.get(),
        0,
        "the uncompacted history must not be sent to the chat model"
    );
}

#[test]
fn compaction_reports_progress_only_when_it_asks_a_summarizer() {
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let scripted = ScriptedSummaryApi::new(CANCEL_TEST_SUMMARY, None);
    let mut runtime = ConversationRuntime::new(
        preloaded_session_over_budget(),
        scripted.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_summarizer(scripted)
    .with_event_sink(Box::new(CompactionEventLog {
        events: std::sync::Arc::clone(&events),
    }));
    let result = runtime.compact(CompactionConfig::manual(None));
    assert!(result.removed_message_count > 0, "compaction must fire");
    assert_eq!(
        *events.lock().expect("compaction events"),
        vec![
            "compaction_progress:started".to_string(),
            "compaction_progress:finished".to_string(),
        ]
    );

    let quiet = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut deterministic = ConversationRuntime::new(
        preloaded_session_over_budget(),
        ScriptedSummaryApi::new(CANCEL_TEST_SUMMARY, None),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::DangerFullAccess),
        vec!["system".to_string()],
    )
    .with_context_compaction_estimated_tokens_threshold(1_000)
    .with_event_sink(Box::new(CompactionEventLog {
        events: std::sync::Arc::clone(&quiet),
    }));
    deterministic.compact(CompactionConfig::manual(None));
    assert!(
        quiet
            .lock()
            .expect("compaction events")
            .iter()
            .all(|event| !event.starts_with("compaction_progress")),
        "an instant deterministic summary has no progress to show"
    );
}

#[test]
fn a_cancelled_flight_leader_hands_the_summary_to_a_waiting_caller() {
    let key = CompactionFlightKey {
        session_id: "abandoned-flight-session".to_string(),
        slice_hash: [0x3c; 32],
    };
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();

    let leader_key = key.clone();
    let leader = std::thread::spawn(move || {
        run_compaction_singleflight(leader_key, || {
            started_tx.send(()).expect("announce leader");
            release_rx.recv().expect("release leader");
            None
        })
    });
    started_rx.recv().expect("leader should start");

    let follower_key = key.clone();
    let follower = std::thread::spawn(move || {
        run_compaction_singleflight(follower_key, || {
            Some(Some(("<summary>own</summary>".to_string(), Some(3))))
        })
    });

    let mut follower_registered = false;
    for _ in 0..1_000 {
        let strong_count = in_flight_compactions()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .map_or(0, std::sync::Arc::strong_count);
        if strong_count >= 3 {
            follower_registered = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(follower_registered, "the second caller should wait on the flight");
    release_tx.send(()).expect("release leader");

    assert_eq!(leader.join().expect("leader thread"), None);
    assert_eq!(
        follower.join().expect("follower thread"),
        Some(Some(("<summary>own</summary>".to_string(), Some(3)))),
        "the waiter must summarize itself, not inherit the cancelled non-answer"
    );
    assert!(!in_flight_compactions()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_key(&key));
}

#[test]
fn dynamic_tool_routing_overhead_counts_only_active_tools_and_updates_on_activation() {
    use std::collections::{BTreeMap, BTreeSet};

    let mut per_tool = BTreeMap::new();
    per_tool.insert("ToolSearch".to_string(), 100);
    per_tool.insert("read_file".to_string(), 150);
    for idx in 0..80 {
        per_tool.insert(format!("deferred_mcp_{idx}"), 500);
    }
    let catalog = per_tool.keys().cloned().collect::<BTreeSet<_>>();
    let active = ["ToolSearch", "read_file"]
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    let pinned = active.clone();

    let mut runtime = ConversationRuntime::new(
        Session::new(),
        ScriptedApiClient { call_count: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::ReadOnly),
        vec!["short system prompt".to_string()],
    )
    .with_tool_schema_overhead_tokens(per_tool, 128);

    let full_overhead = runtime.context_overhead_estimated_tokens;
    assert!(
        full_overhead > 40_000,
        "without dynamic routing all 82 tools are counted: {full_overhead}"
    );

    runtime = runtime.with_dynamic_tool_routing(DynamicToolRouting {
        catalog,
        active,
        pinned,
        max_active: 24,
    });
    let active_overhead = runtime.context_overhead_estimated_tokens;
    assert!(
        active_overhead < 1_000,
        "with dynamic routing only the 2 active tools should count, not 80 deferred ones: {active_overhead}"
    );

    let (activated, _) = runtime.activate_tools(vec!["deferred_mcp_0".to_string()]);
    assert_eq!(activated, vec!["deferred_mcp_0".to_string()]);
    assert_eq!(
        runtime.context_overhead_estimated_tokens,
        active_overhead + 500,
        "activating one deferred tool must add only its schema tokens"
    );
}

#[test]
fn activating_spawn_agent_via_tool_search_also_activates_collaboration_companions() {
    use std::collections::{BTreeMap, BTreeSet};

    let catalog = [
        "ToolSearch",
        "spawn_agent",
        "followup_task",
        "wait_agent",
        "list_agents",
        "read_file",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<BTreeSet<_>>();
    let active = ["ToolSearch", "read_file"]
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    let mut state = DynamicToolRoutingState {
        catalog,
        active,
        pinned: ["ToolSearch", "read_file"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        max_active: 24,
        last_used: BTreeMap::new(),
        tick: 0,
        initial_positions: Default::default(),
        used_this_turn: BTreeSet::new(),
        pending_next_turn: BTreeSet::new(),
        search_expanded: false,
    };

    let (activated, _) = state.activate(vec!["spawn_agent".to_string()]);
    assert!(activated.contains(&"spawn_agent".to_string()));
    assert!(state.active.contains("followup_task"));
    assert!(state.active.contains("wait_agent"));
    assert!(state.active.contains("list_agents"));
}

#[test]
fn soft_checkpoint_skips_when_non_summary_removed_content_is_negligible() {
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text(format!(
            "This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion of the conversation.\n\nSummary:\n{}",
            "Big prior summary. ".repeat(3_000)
        )));
    // Tiny removed turn (way below the 3% / 4,000-token non-summary threshold).
    session.messages.push(ConversationMessage::user_text("hi"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "ok".to_string(),
        }]));
    // Two recent turns that stay verbatim.
    session
        .messages
        .push(ConversationMessage::user_text("recent 1"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "reply 1 ".repeat(1_500),
        }]));
    session
        .messages
        .push(ConversationMessage::user_text("recent 2"));
    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "reply 2 ".repeat(1_500),
        }]));

    let mut runtime = ConversationRuntime::new(
        session,
        ScriptedApiClient { call_count: 0 },
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::ReadOnly),
        Vec::new(),
    )
    .with_context_compaction_estimated_tokens_threshold(350_000);

    let before_len = runtime.session().messages.len();
    assert!(
        runtime.soft_checkpoint(1, 10, "context_growth").is_none(),
        "negligible non-summary removed content must not trigger a soft checkpoint"
    );
    assert_eq!(runtime.session().messages.len(), before_len);
}

#[test]
fn parallel_map_reduce_summarization_preserves_chunk_order_and_caps_oversized_tool_results() {
    use crate::conversation::{bound_tool_block_for_summary, MAX_SUMMARY_TOOL_RESULT_CHARS};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[derive(Clone)]
    struct ParallelMockSummarizer {
        in_flight: Arc<AtomicUsize>,
        max_in_flight: Arc<AtomicUsize>,
        seen_inputs: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl ApiClient for ParallelMockSummarizer {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            let current = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(current, Ordering::SeqCst);
            let prompt = request
                .messages
                .first()
                .and_then(|msg| msg.blocks.first())
                .and_then(|block| match block {
                    ContentBlock::Text { text } => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            self.seen_inputs
                .lock()
                .expect("seen_inputs lock")
                .push(prompt.clone());
            // Hold briefly so concurrent Map threads overlap observably.
            std::thread::sleep(std::time::Duration::from_millis(35));
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            let tag = if prompt.contains("CHUNK_ALPHA") {
                "ALPHA_OK"
            } else if prompt.contains("CHUNK_BETA") {
                "BETA_OK"
            } else if prompt.contains("CHUNK_GAMMA") {
                "GAMMA_OK"
            } else {
                "REDUCED_FINAL"
            };
            let summary = if prompt.contains("Partial summaries to merge") {
                format!(
                    "<summary>\n## Current Focus\n- Active user goal: verify parallel compaction\n- Merged: {prompt}\n</summary>"
                )
            } else {
                format!("<summary>slice={tag}</summary>")
            };
            Ok(vec![
                AssistantEvent::TextDelta(summary),
                AssistantEvent::StopReason("end_turn".to_string()),
                AssistantEvent::MessageStop,
            ])
        }

        fn clone_for_parallel(&self) -> Option<Box<dyn ApiClient + Send>> {
            Some(Box::new(self.clone()))
        }
    }

    // 1. Oversized ToolResult capping preserves head and tail.
    let huge_tool = format!(
        "HEAD_MARKER_{}_TAIL_MARKER",
        "x".repeat(MAX_SUMMARY_TOOL_RESULT_CHARS + 5_000)
    );
    let capped = bound_tool_block_for_summary(&huge_tool, MAX_SUMMARY_TOOL_RESULT_CHARS);
    assert!(capped.contains("HEAD_MARKER_"));
    assert!(capped.contains("_TAIL_MARKER"));
    assert!(capped.contains("truncated"));
    assert!(capped.chars().count() < huge_tool.chars().count());

    // 2. Parallel Map-Reduce runs chunks concurrently and merges in deterministic order.
    let summarizer = ParallelMockSummarizer {
        in_flight: Arc::new(AtomicUsize::new(0)),
        max_in_flight: Arc::new(AtomicUsize::new(0)),
        seen_inputs: Arc::new(std::sync::Mutex::new(Vec::new())),
    };
    let max_in_flight = Arc::clone(&summarizer.max_in_flight);
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        summarizer.clone(),
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::ReadOnly),
        Vec::new(),
    )
    .with_summarizer(summarizer);

    let segments = vec![
        format!("user: CHUNK_ALPHA {}", "a".repeat(80_000)),
        format!("user: CHUNK_BETA {}", "b".repeat(80_000)),
        format!("user: CHUNK_GAMMA {}", "c".repeat(80_000)),
    ];
    let mut remaining = 12;
    let (merged, _) = runtime
        .map_reduce_summarize(&segments, "", None, None, 0, &mut remaining)
        .expect("parallel map-reduce should succeed");

    assert!(
        max_in_flight.load(Ordering::SeqCst) >= 2,
        "expected >=2 concurrent Map workers, got {}",
        max_in_flight.load(Ordering::SeqCst)
    );
    let pos_a = merged.find("slice=ALPHA_OK").expect("alpha present");
    let pos_b = merged.find("slice=BETA_OK").expect("beta present");
    let pos_c = merged.find("slice=GAMMA_OK").expect("gamma present");
    assert!(
        pos_a < pos_b && pos_b < pos_c,
        "merged partial summaries must preserve original chunk order: {merged}"
    );
}

#[test]
fn file_change_echoes_are_shortened_in_requests_but_kept_in_the_session() {
    struct EditThenAnswer {
        requests: std::rc::Rc<std::cell::RefCell<Vec<ApiRequest>>>,
    }
    impl ApiClient for EditThenAnswer {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            let mut requests = self.requests.borrow_mut();
            requests.push(request);
            Ok(if requests.len() == 1 {
                vec![
                    AssistantEvent::ToolUse {
                        id: "edit-1".to_string(),
                        name: "multi_edit".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ]
            } else {
                vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::MessageStop,
                ]
            })
        }
    }

    let diff: String = (0..300)
        .map(|index| format!("-old {index} padding padding\n+new {index} padding padding\n"))
        .collect();
    let tool_output = serde_json::to_string_pretty(&serde_json::json!({
        "editsApplied": 1,
        "changes": {
            "src/app.ts": {
                "type": "update",
                "unified_diff": format!("--- a/src/app.ts\n+++ b/src/app.ts\n{diff}"),
                "changeId": "chg_1",
                "revision": "rev-1"
            }
        },
        "changeId": "chg_1"
    }))
    .unwrap();
    let stored_output = tool_output.clone();
    let requests = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        EditThenAnswer {
            requests: requests.clone(),
        },
        StaticToolExecutor::new().register("multi_edit", move |_| Ok(tool_output.clone())),
        PermissionPolicy::new(PermissionMode::Allow),
        vec!["system".to_string()],
    );
    runtime
        .run_turn("edit the app", None)
        .expect("turn completes");

    let session_output = runtime
        .session()
        .messages
        .iter()
        .flat_map(|message| &message.blocks)
        .find_map(|block| match block {
            ContentBlock::ToolResult { output, .. } => Some(output.clone()),
            _ => None,
        })
        .expect("tool result stored");
    assert_eq!(session_output, stored_output, "the session keeps the full echo for the UI");

    let requests = requests.borrow();
    let sent_output = requests[1]
        .messages
        .iter()
        .flat_map(|message| &message.blocks)
        .find_map(|block| match block {
            ContentBlock::ToolResult { output, .. } => Some(output.clone()),
            _ => None,
        })
        .expect("tool result sent");
    assert!(!sent_output.contains("unified_diff"));
    assert!(sent_output.contains("\"lines\": \"+300/-300\""));
    assert!(sent_output.contains("rev-1"));
    assert!(sent_output.len() < stored_output.len() / 5);
}

#[test]
fn single_threshold_rejects_an_expanding_auto_summary_without_altering_history() {
    let mut session = Session::new();
    for _ in 0..3 {
        session.messages.push(ConversationMessage::user_text("a"));
        session.messages.push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "b".into(),
        }]));
    }
    let mut runtime = ConversationRuntime::new(
        session.clone(),
        ToolLoopClient { calls: 0, tool_calls: 0 },
        echo_tools(),
        PermissionPolicy::new(PermissionMode::WorkspaceWrite),
        Vec::new(),
    )
    .without_early_compaction();
    let result = runtime.compact(CompactionConfig {
        max_estimated_tokens: 0,
        ..CompactionConfig::default()
    });
    assert_eq!(result.removed_message_count, 0);
    assert_eq!(runtime.session().messages, session.messages);
    assert!(runtime.session().compactions.is_empty());
}

#[test]
fn data_script_uses_child_permissions_and_both_hooks() {
    use crate::data_script::ScriptTool;
    for (tool, input) in [
        (ScriptTool::Query, r#"{"source":"a.csv"}"#),
        (ScriptTool::Read, r#"{"path":"a.md"}"#),
    ] {
        let call = |policy: PermissionPolicy, hooks: RuntimeHookConfig, should_execute: bool| {
            let mut rt = ConversationRuntime::new_with_features(
                Session::new(),
                ScriptedApiClient { call_count: 0 },
                StaticToolExecutor::new().register(tool.name(), move |_| {
                    assert!(should_execute);
                    Ok("private page".into())
                }),
                policy,
                vec![],
                RuntimeFeatureConfig::default().with_hooks(hooks),
            );
            let child = crate::data_script::ScriptCall::new(
                tool, "p:child:1".into(), input.into(), None,
                std::time::Instant::now() + std::time::Duration::from_secs(20),
            );
            let result = rt.execute_script_wave(&[child], &mut None).pop().unwrap().result;
            let err = result.unwrap_err().to_string();
            assert!(!err.contains("private page"));
        };
        let allow = PermissionPolicy::new(PermissionMode::ReadOnly)
            .with_tool_requirement(tool.name(), PermissionMode::ReadOnly);
        call(
            PermissionPolicy::new(PermissionMode::ReadOnly),
            RuntimeHookConfig::new(vec![], vec![]),
            false,
        );
        let deny = shell_snippet("printf 'blocked'; exit 2");
        call(
            allow.clone(),
            RuntimeHookConfig::new(vec![deny.clone()], vec![]),
            false,
        );
        call(allow, RuntimeHookConfig::new(vec![], vec![deny]), true);
    }
}

#[test]
fn data_script_requires_explicit_catalog_and_host_opt_in() {
    for include_query in [false, true] {
        let mut policy = PermissionPolicy::new(PermissionMode::Allow)
            .with_tool_requirement("DataScript", PermissionMode::ReadOnly);
        if include_query {
            policy = policy.with_tool_requirement("DataQuery", PermissionMode::ReadOnly);
        }
        let mut rt = ConversationRuntime::new(
            Session::new(),
            ScriptedApiClient { call_count: 0 },
            StaticToolExecutor::new(),
            policy,
            vec![],
        );
        let err = rt
            .execute_data_script(
                &ToolInvocation {
                    tool_name: "DataScript".into(),
                    tool_use_id: "parent".into(),
                    input: "{}".into(),
                },
                &mut None,
                &mut 0,
                &mut crate::data_script::Scratch::default(),
            )
            .unwrap_err();
        assert!(err.to_string().contains(if include_query {
            "unavailable"
        } else {
            "both be enabled"
        }));
    }
}

#[test]
fn even_disabled_preflight_cannot_spin_on_mixed_non_progress() {
    struct Mixed(usize);
    impl ApiClient for Mixed {
        fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.0 += 1;
            assert!(self.0 < 30);
            Ok(vec![AssistantEvent::ToolUse {
                id: format!("a{}", self.0), name: "TodoWrite".into(), input: format!("new plan {}", self.0),
            }, AssistantEvent::ToolUse {
                id: format!("b{}", self.0), name: "read_file".into(), input: format!("{}", self.0),
            }, AssistantEvent::MessageStop])
        }
    }
    for mode in [crate::EvidenceGuardMode::Block, crate::EvidenceGuardMode::Off] {
        let mut runtime = ConversationRuntime::new(Session::new(), Mixed(0),
            StaticToolExecutor::new().register("TodoWrite", |input| Ok(input.into()))
                .register("read_file", |_| Ok("unchanged".into())),
            PermissionPolicy::new(PermissionMode::Allow), vec![]).with_evidence_guard_mode(mode);
        let summary = runtime.run_turn("do it", None).unwrap();
        assert_eq!(summary.outcome, crate::TurnOutcome::Blocked);
        assert!(summary.delivery_checkpoint.is_none());
    }
}

#[test]
fn request_usage_survives_later_failure_and_deduplicates_stream_updates() {
    struct Failure(bool);
    impl ApiClient for Failure {
        fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            if self.0 { return Err(RuntimeError::new("model not available")); }
            self.0 = true;
            Ok(vec![AssistantEvent::Usage(TokenUsage { output_tokens: 2, ..Default::default() }),
                AssistantEvent::Usage(TokenUsage { output_tokens: 8, ..Default::default() }),
                AssistantEvent::ToolUse {id: "step".into(), name: "echo".into(), input:"test".into()},
                AssistantEvent::MessageStop])
        }
    }
    let recorded = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = recorded.clone();
    let mut runtime = ConversationRuntime::new(Session::new(), Failure(false), echo_tools(), PermissionPolicy::new(PermissionMode::Allow), vec![])
        .with_usage_listener(move |usage, _| sink.lock().unwrap().push(usage.output_tokens));
    assert!(runtime.run_turn("test", None).is_err());
    assert_eq!(*recorded.lock().unwrap(), vec![8]);
}

#[test]
fn revisions_share_the_remaining_parent_budget() {
    let mut runtime = ConversationRuntime::new(Session::new(), ToolLoopClient {calls:0, tool_calls:0}, echo_tools(), PermissionPolicy::new(PermissionMode::Allow), vec![])
        .with_max_iterations(10).with_max_turn_duration(Some(std::time::Duration::from_secs(90)));
    assert!(runtime.charge_revision_budget(8, std::time::Duration::from_secs(65)));
    assert_eq!(runtime.max_iterations, 2);
    assert!(!runtime.charge_revision_budget(1, std::time::Duration::from_secs(25)));
}

#[test]
fn tool_result_is_checkpointed_before_exposing_the_finished_batch() {
    use std::sync::{Arc, Mutex};
    #[derive(Default, Clone)]
    struct Checkpoint(Arc<Mutex<Session>>);
    impl super::TurnInputSource for Checkpoint {
        fn take_ready(&mut self) -> Vec<super::TurnInput> { vec![] }
        fn checkpoint(&mut self, session: &Session) -> Result<(), RuntimeError> {
            *self.0.lock().unwrap() = session.clone();
            Ok(())
        }
    }
    let saved = Checkpoint::default();
    let observed = saved.clone();
    let mut runtime = ConversationRuntime::new(
        Session::new(), ToolLoopClient { calls: 0, tool_calls: 1 }, echo_tools(),
        PermissionPolicy::new(PermissionMode::Allow), vec![],
    ).with_turn_input_source(Box::new(saved))
        .with_tool_result_listener(move |block| {
            let session = observed.0.lock().unwrap();
            assert_eq!(session.messages.last().unwrap().blocks.first(), Some(block));
        });
    runtime.run_turn("verify", None).unwrap();
}

#[test]
fn unchanged_background_job_pauses_polling_but_is_not_reported_as_failed_or_done() {
    struct Poll(usize);
    impl ApiClient for Poll {
        fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.0 += 1;
            assert!(self.0 < 25);
            Ok(vec![AssistantEvent::ToolUse {
                id: format!("poll-{}", self.0), name: "JobStatus".into(),
                input: r#"{"jobId":"job-1"}"#.into(),
            }, AssistantEvent::MessageStop])
        }
    }
    let tools = StaticToolExecutor::new().register("JobStatus", |_| {
        Ok(r#"{"job":{"jobId":"job-1","state":{"state":"running"},"counts":{"done":1}}}"#.into())
    });
    let mut runtime = ConversationRuntime::new(Session::new(), Poll(0), tools,
        PermissionPolicy::new(PermissionMode::Allow), vec![])
        .with_evidence_guard_mode(crate::EvidenceGuardMode::Block);
    let summary = runtime.run_turn("Check job-1", None).unwrap();
    assert_eq!(summary.outcome, crate::TurnOutcome::NeedsContinuation);
    assert!(assistant_text_from_turn_summary(&summary).contains("Paused polling"));
}
