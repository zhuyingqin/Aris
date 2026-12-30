use super::*;
use runtime::{ApiClient, ApiRequest, ContentBlock, ConversationMessage, MessageRole};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

#[test]
fn bounded_artifact_requests_never_resend_and_pin_the_budget() {
    for (status, response_body, managed) in [
        ("500 Internal Server Error", "failed for secret-test-key", false),
        ("400 Bad Request", "Error from provider (Console Go): Request is missing x-opencode-session", false),
        ("400 Bad Request", "Request is missing x-opencode-session: secret-test-key", true),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_mock_http_request(&mut stream);
            write_mock_http_response(&mut stream, status, response_body);
            drop(stream);
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
            let mut resends = 0;
            while std::time::Instant::now() < deadline {
                if let Ok((mut stream, _)) = listener.accept() { resends += 1; write_mock_http_response(&mut stream, status, response_body); }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            (request, resends)
        });
        let mut client = OpenAIRuntimeClient::new(OpenAIExecutorConfig { api_key: "secret-test-key".into(), base_url: format!("http://{address}/v1") }, "figure-boundary-model".into(), false, vec![], Box::new(crate::NoopStreamObserver)).unwrap().with_transport(OpenAiTransport::ChatCompletions).with_routing_session_header(managed).with_single_request(16384);
        client.set_session_id("figure-task-executor");
        let error = client.stream(ApiRequest { system_prompt: vec![], messages: vec![ConversationMessage::user_blocks(vec![ContentBlock::Text { text: "reconstruct".into() }, ContentBlock::Image { media_type: "image/png".into(), data: "aW1hZ2U=".into() }])] }).unwrap_err();
        assert!(!error.to_string().contains("secret-test-key"));
        if managed {
            assert!(error.to_string().contains("HTTP 400"));
            assert!(error.to_string().contains("gateway did not forward it"));
            assert!(error.to_string().contains("{client_header:x-opencode-session}"));
        }
        let (request, resends) = server.join().unwrap(); assert_eq!(resends, 0);
        assert_eq!(request.to_ascii_lowercase().contains("x-opencode-session: figure-task-executor"), managed);
        let payload: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(payload["max_tokens"], 16384);
        assert_eq!(payload["messages"][0]["content"][1]["image_url"]["url"], "data:image/png;base64,aW1hZ2U=");
    }
}

#[test]
fn uncapped_artifact_request_follows_chat_and_keeps_light_reasoning() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_mock_http_request(&mut stream);
        write_mock_http_response(&mut stream, "400 Bad Request", "rejected");
        request
    });
    let mut client = OpenAIRuntimeClient::new(OpenAIExecutorConfig { api_key: "k".into(), base_url: format!("http://{address}/v1") }, "glm-5.3".into(), false, vec![], Box::new(crate::NoopStreamObserver)).unwrap().with_transport(OpenAiTransport::ChatCompletions).with_single_request_limit(None);
    client.stream(ApiRequest { system_prompt: vec![], messages: vec![ConversationMessage::user_blocks(vec![ContentBlock::Text { text: "reconstruct".into() }])] }).unwrap_err();
    let request = server.join().unwrap();
    let payload: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    for field in ["max_tokens", "max_completion_tokens", "max_output_tokens"] {
        assert!(payload.get(field).is_none(), "{field} must not be sent: {payload}");
    }
    assert_eq!(payload["reasoning_effort"], "low");
}

#[test]
fn a_401_is_retried_once_with_the_recovered_key() {
    // The hook is process-wide; it only ever replaces this test's stale key.
    set_credential_recovery_hook(Box::new(|_base_url, rejected| {
        Box::pin(async move { (rejected == "stale-key").then(|| "fresh-key".to_string()) })
    }));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let rejected = read_mock_http_request(&mut stream);
        write_mock_http_response(&mut stream, "401 Unauthorized", r#"{"error":{"message":"invalid token"}}"#);
        drop(stream);
        let (mut stream, _) = listener.accept().unwrap();
        let retried = read_mock_http_request(&mut stream);
        write_mock_sse_success(&mut stream);
        (rejected, retried)
    });
    let mut client = OpenAIRuntimeClient::new(
        OpenAIExecutorConfig { api_key: "stale-key".into(), base_url: format!("http://{address}/v1") },
        "MiniMax-M3".into(),
        false,
        vec![],
        Box::new(crate::NoopStreamObserver),
    )
    .unwrap()
    .with_transport(OpenAiTransport::ChatCompletions);
    let request = ApiRequest {
        system_prompt: vec![],
        messages: vec![ConversationMessage::user_blocks(vec![ContentBlock::Text { text: "hi".into() }])],
    };

    client.stream(request).expect("the retried request succeeds");
    let (rejected, retried) = server.join().unwrap();
    assert!(rejected.to_ascii_lowercase().contains("authorization: bearer stale-key"));
    assert!(retried.to_ascii_lowercase().contains("authorization: bearer fresh-key"));
    assert_eq!(client.api_key, "fresh-key", "later requests keep the recovered key");
}

#[test]
fn a_401_without_a_replacement_key_is_not_resent() {
    set_credential_recovery_hook(Box::new(|_base_url, rejected| {
        Box::pin(async move { (rejected == "stale-key").then(|| "fresh-key".to_string()) })
    }));
    for (key, body) in [
        ("own-key", r#"{"error":{"message":"invalid token"}}"#),
        ("stale-key", r#"{"error":{"code":"api_key_expired","message":"Create a new API key in OpenCode Console. Signing in again will not renew this key."}}"#),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_mock_http_request(&mut stream);
            write_mock_http_response(&mut stream, "401 Unauthorized", body);
            drop(stream);
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
            let mut resends = 0;
            while std::time::Instant::now() < deadline {
                if let Ok((mut stream, _)) = listener.accept() {
                    resends += 1;
                    write_mock_http_response(&mut stream, "401 Unauthorized", "{}");
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            resends
        });
        let mut client = OpenAIRuntimeClient::new(
            OpenAIExecutorConfig { api_key: key.into(), base_url: format!("http://{address}/v1") },
            "MiniMax-M3".into(),
            false,
            vec![],
            Box::new(crate::NoopStreamObserver),
        )
        .unwrap()
        .with_transport(OpenAiTransport::ChatCompletions)
        .with_single_request(1024);
        let request = ApiRequest {
            system_prompt: vec![],
            messages: vec![ConversationMessage::user_blocks(vec![ContentBlock::Text { text: "hi".into() }])],
        };

        let error = client.stream(request).unwrap_err();
        assert!(error.to_string().contains("401"));
        assert_eq!(client.api_key, key);
        assert_eq!(server.join().unwrap(), 0);
    }
}

fn read_mock_http_request(stream: &mut std::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buffer = [0_u8; 4096];
    let mut expected_len = None;
    loop {
        let count = stream.read(&mut buffer).expect("read mock request");
        if count == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..count]);
        if expected_len.is_none() {
            if let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                expected_len = Some(header_end + 4 + content_length);
            }
        }
        if expected_len.is_some_and(|length| request.len() >= length) {
            break;
        }
    }
    String::from_utf8(request).expect("mock request must be UTF-8")
}

fn write_mock_http_response(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len(),
    )
    .expect("write mock response");
}

fn write_mock_sse_success(stream: &mut std::net::TcpStream) {
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    write!(
        stream,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{sse}",
        sse.len(),
    )
    .expect("write successful SSE response");
}

#[test]
fn strict_sse_line_buffer_preserves_chinese_across_every_chunk_boundary() {
    let line = "data: {\"arguments\":\"对查询和任务相关但可能未知\"}\r\n";
    for split in 1..line.len() {
        let mut buffer = StrictSseLineBuffer::default();
        let mut lines = buffer
            .push(&line.as_bytes()[..split])
            .expect("the first arbitrary network chunk should buffer");
        lines.extend(
            buffer
                .push(&line.as_bytes()[split..])
                .expect("the complete line must preserve exact UTF-8"),
        );
        assert_eq!(
            lines,
            vec!["data: {\"arguments\":\"对查询和任务相关但可能未知\"}"],
            "split at byte {split}",
        );
        assert!(!buffer.has_non_whitespace_tail());
    }
}

#[test]
fn strict_sse_line_buffer_rejects_invalid_utf8() {
    let mut buffer = StrictSseLineBuffer::default();
    let error = buffer
        .push(&[b'd', b'a', b't', b'a', b':', b' ', 0xff, b'\n'])
        .expect_err("invalid UTF-8 must not become a replacement character");
    assert_eq!(error.valid_up_to, 6);
    assert!(!error.to_string().contains('\u{fffd}'));
}

#[test]
fn detects_context_window_exceeded_errors() {
    // The exact gmncode-style proxy envelope from the field report.
    assert!(is_context_window_exceeded_error(
        r#"{"type":"error","error":{"type":"bad_request_error","message":"invalid params, context window exceeds limit (2013)","http_code":"400"}}"#
    ));
    // OpenAI canonical structured code.
    assert!(is_context_window_exceeded_error(
        r#"{"error":{"message":"This model's maximum context length is 8192 tokens.","code":"context_length_exceeded"}}"#
    ));
    // Anthropic phrasing.
    assert!(is_context_window_exceeded_error(
        "prompt is too long: 250000 tokens > 200000 maximum"
    ));
    // Looser subject+verb fallback.
    assert!(is_context_window_exceeded_error(
        "the number of tokens exceeds the model limit"
    ));
    // Chinese phrasing.
    assert!(is_context_window_exceeded_error("上下文长度超过限制"));
}

#[test]
fn ignores_unrelated_errors() {
    assert!(!is_context_window_exceeded_error(""));
    assert!(!is_context_window_exceeded_error(
        r#"{"error":{"message":"invalid api key","code":"invalid_api_key"}}"#
    ));
    // A bare "token" mention without an over-limit verb must not match.
    assert!(!is_context_window_exceeded_error("your token was rejected"));
    assert!(!is_context_window_exceeded_error("rate limit exceeded"));
    // Quota and rate-limit messages can contain both "token" and an
    // over-limit verb, but are not context-window errors.
    assert!(!is_context_window_exceeded_error(
        "Daily token allowance exceeded"
    ));
    assert!(!is_context_window_exceeded_error(
        "Quota exceeded for free tier tokens"
    ));
    assert!(!is_context_window_exceeded_error(
        "You have too many tokens"
    ));
    // Bare Chinese "上下文" without an over-limit verb must not misfire
    // force-compaction (e.g. an unrelated context-load error).
    assert!(!is_context_window_exceeded_error("上下文加载失败，请重试"));
}

#[test]
fn detects_only_explicit_missing_opencode_session_errors() {
    assert!(is_missing_opencode_session_error(
        400,
        r#"{"type":"MissingSessionID","message":"Request is missing x-opencode-session and cannot be routed efficiently."}"#,
    ));
    // Some compatible gateways preserve only the provider message and discard
    // OpenCode's structured error type.
    assert!(is_missing_opencode_session_error(
        400,
        "Error from provider (Console Go): Request is missing x-opencode-session",
    ));
    assert!(!is_missing_opencode_session_error(
        401,
        "Request is missing x-opencode-session",
    ));
    assert!(!is_missing_opencode_session_error(
        400,
        "Request is missing an unrelated session identifier",
    ));
}

#[test]
fn opencode_session_header_requires_explicit_connection_identity() {
    let client = reqwest::Client::new();
    for confirmed in [false, true] {
        let request = apply_openai_routing_session_header(
            client.post("https://proxy.test/v1/chat/completions"), confirmed, "conversation-42",
        ).build().unwrap();
        assert_eq!(request.headers().get(api::OPENCODE_SESSION_HEADER).is_some(), confirmed);
    }
}

#[test]
fn proxied_opencode_missing_session_response_retries_with_header() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    let address = listener.local_addr().expect("mock gateway address");
    let server = thread::spawn(move || {
        let (mut first, _) = listener.accept().expect("first request");
        let first_request = read_mock_http_request(&mut first);
        write_mock_http_response(
            &mut first,
            "400 Bad Request",
            r#"{"error":{"message":"Error from provider (Console Go): Request is missing x-opencode-session and cannot be routed efficiently."}}"#,
        );

        let (mut second, _) = listener.accept().expect("retried request");
        let second_request = read_mock_http_request(&mut second);
        write_mock_sse_success(&mut second);
        (first_request, second_request)
    });

    let base_url = format!("http://{address}/v1");
    let model = "adaptive-proxy-e2e-model";
    let mut client = OpenAIRuntimeClient::new(
        OpenAIExecutorConfig {
            api_key: "test-key".to_string(),
            base_url,
        },
        model.to_string(),
        false,
        Vec::new(),
        Box::new(crate::NoopStreamObserver),
    )
    .expect("OpenAI client")
    .with_transport(OpenAiTransport::ChatCompletions);
    client.set_session_id("stable-proxy-conversation");
    let events = client
        .stream(ApiRequest {
            system_prompt: Vec::new(),
            messages: vec![ConversationMessage::user_text("hello")],
        })
        .expect("adaptive retry should succeed");
    assert!(events
        .iter()
        .any(|event| matches!(event, AssistantEvent::TextDelta(text) if text == "ok")));

    let (first_request, second_request) = server.join().expect("mock gateway thread");
    let first_lower = first_request.to_ascii_lowercase();
    let second_lower = second_request.to_ascii_lowercase();
    assert!(!first_lower.contains("x-opencode-session:"));
    assert!(second_lower.contains("x-opencode-session: stable-proxy-conversation"));
}

#[test]
fn confirmed_opencode_connection_does_not_classify_other_clients() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            requests.push(read_mock_http_request(&mut stream));
            write_mock_sse_success(&mut stream);
        }
        requests
    });
    for confirmed_opencode in [true, false] {
        let mut client = OpenAIRuntimeClient::new(
            OpenAIExecutorConfig { api_key: "test-key".into(), base_url: base_url.clone() },
            "same-model-different-connection".into(), false, Vec::new(),
            Box::new(crate::NoopStreamObserver),
        ).unwrap().with_transport(OpenAiTransport::ChatCompletions)
            .with_routing_session_header(confirmed_opencode);
        client.set_session_id("conversation-7");
        client.stream(ApiRequest { system_prompt: Vec::new(), messages: vec![ConversationMessage::user_text("hello")] }).unwrap();
    }
    let requests = server.join().unwrap();
    assert!(requests[0].to_ascii_lowercase().contains("x-opencode-session: conversation-7"));
    assert!(!requests[1].to_ascii_lowercase().contains("x-opencode-session:"));
}

#[test]
fn confirmed_opencode_route_reports_when_newapi_strips_the_session_header() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    let address = listener.local_addr().expect("mock gateway address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("first request");
        let request = read_mock_http_request(&mut stream);
        write_mock_http_response(
            &mut stream,
            "400 Bad Request",
            r#"{"error":{"message":"Error from provider (Console Go): Request is missing x-opencode-session and cannot be routed efficiently."}}"#,
        );
        request
    });

    let base_url = format!("http://{address}/v1");
    let mut client = OpenAIRuntimeClient::new(
        OpenAIExecutorConfig {
            api_key: "test-key".to_string(),
            base_url,
        },
        "managed-newapi-stripped-header-model".to_string(),
        false,
        Vec::new(),
        Box::new(crate::NoopStreamObserver),
    )
    .expect("OpenAI client")
    .with_transport(OpenAiTransport::ChatCompletions)
    .with_routing_session_header(true);
    client.set_session_id("managed-conversation-8");
    let error = client
        .stream(ApiRequest {
            system_prompt: Vec::new(),
            messages: vec![ConversationMessage::user_text("hello")],
        })
        .expect_err("a stripped routing header must be actionable");
    assert!(error
        .to_string()
        .contains("gateway did not forward it to OpenCode Go"));
    assert!(error
        .to_string()
        .contains("{client_header:x-opencode-session}"));

    let first_request = server.join().expect("mock gateway thread");
    assert!(first_request
        .to_ascii_lowercase()
        .contains("x-opencode-session: managed-conversation-8"));
}

#[test]
fn convert_messages_preserves_internal_system_instructions() {
    let messages = vec![
        ConversationMessage {
            role: MessageRole::System,
            blocks: vec![ContentBlock::Text {
                text: "compaction summary".into(),
            }],
            usage: None,
        },
        ConversationMessage::user_text("next question"),
    ];
    let result = convert_messages_openai(&messages, None, "MiniMax-M3");
    assert_eq!(result.len(), 2);
    assert_eq!(result[0]["role"], "system");
    assert_eq!(result[0]["content"], "compaction summary");
    assert_eq!(result[1]["role"], "user");
    assert!(result[1]["content"]
        .as_str()
        .unwrap_or("")
        .contains("next question"));
}

#[test]
fn convert_messages_omits_thinking_only_assistant_turns() {
    let messages = vec![
        ConversationMessage::user_text("continue the workflow"),
        ConversationMessage::assistant(vec![ContentBlock::Thinking {
            thinking: "waiting for the next workflow event".to_string(),
            signature: String::new(),
        }]),
        ConversationMessage::user_text("show the latest result"),
    ];

    let result = convert_messages_openai(&messages, None, "MiniMax-M3");

    assert_eq!(result.len(), 2);
    assert!(result.iter().all(|message| {
        message["role"] != "assistant"
            || message.get("content").is_some()
            || message.get("tool_calls").is_some()
    }));
    assert_eq!(result[1]["content"], "show the latest result");
}

#[test]
fn responses_capable_tool_models_use_responses_on_compatible_gateways() {
    assert!(uses_openai_responses_api(
        "https://api.openai.com/v1",
        "gpt-5.6-sol",
        true,
    ));
    assert!(uses_openai_responses_api(
        "https://api.openai.com/v1/",
        "o4-mini",
        true,
    ));
    assert!(uses_openai_responses_api(
        "https://proxy.example/v1",
        "gpt-5.6-sol",
        true,
    ));
    assert!(uses_openai_responses_api(
        "https://proxy.example/v1",
        "deepseek-v4-pro",
        true,
    ));
    assert!(uses_openai_responses_api(
        "https://proxy.example/v1",
        "deepseek-v4-flash",
        true,
    ));
    assert!(!uses_openai_responses_api(
        "https://proxy.example/v1",
        "deepseek-v4-flash-free",
        true,
    ));
    for model in [
        "deepseek-v4-flash-free",
        "opencode/deepseek-v4-flash-free",
        "opencode:deepseek-v4-flash-free",
    ] {
        let (use_responses, reason) = resolve_transport(
            OpenAiTransport::Responses,
            "https://opencode.ai/zen/v1",
            model,
            true,
        );
        assert!(!use_responses, "{model} must never use /v1/responses");
        assert_eq!(reason, TransportReason::ModelRequiresChatCompletions);
    }
    assert!(!uses_openai_responses_api(
        "https://api.openai.com/v1",
        "gpt-5.6-sol",
        false,
    ));
    assert!(!uses_openai_responses_api(
        "https://proxy.example/v1",
        "deepseek-reasoner",
        true,
    ));
    assert!(!uses_openai_responses_api(
        "https://proxy.example/v1",
        "MiniMax-M3",
        true,
    ));
}

#[test]
fn responses_messages_replay_reasoning_and_pair_tool_outputs() {
    let signature = encode_responses_reasoning_signature(
        &[json!({
            "type": "reasoning",
            "id": "rs-1",
            "encrypted_content": "opaque",
            "summary": [],
        })],
        "gpt-5.6-sol",
    )
    .expect("encoded reasoning signature");
    let messages = vec![
        ConversationMessage::user_text("inspect the workspace"),
        ConversationMessage::assistant(vec![
            ContentBlock::Thinking {
                thinking: "inspect files".to_string(),
                signature,
            },
            ContentBlock::ToolUse {
                id: "call-1".to_string(),
                name: "bash".to_string(),
                input: r#"{"command":"cargo check"}"#.to_string(),
            },
        ]),
        ConversationMessage::tool_result("call-1", "bash", "finished", false),
    ];

    let result = convert_messages_responses(&messages, "gpt-5.6-sol");

    assert_eq!(result[1]["type"], "reasoning");
    assert_eq!(result[2]["type"], "function_call");
    assert_eq!(result[2]["call_id"], "call-1");
    assert_eq!(result[3]["type"], "function_call_output");
    assert_eq!(result[3]["call_id"], "call-1");
    assert_eq!(result[3]["output"], "finished");
}

#[test]
fn responses_messages_remap_duplicate_call_ids_and_matching_outputs() {
    let messages = vec![
        ConversationMessage::user_text("run both steps"),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call-duplicate".to_string(),
            name: "first".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("call-duplicate", "first", "first output", false),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call-duplicate".to_string(),
            name: "second".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("call-duplicate", "second", "second output", false),
    ];

    let result = convert_messages_responses(&messages, "gpt-5.6-sol");
    let calls = result
        .iter()
        .filter(|item| item["type"] == "function_call")
        .collect::<Vec<_>>();
    let outputs = result
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .collect::<Vec<_>>();

    assert_eq!(calls.len(), 2);
    assert_eq!(outputs.len(), 2);
    assert_eq!(calls[0]["call_id"], "call-duplicate");
    let remapped = calls[1]["call_id"].as_str().expect("remapped call id");
    assert_ne!(remapped, "call-duplicate");
    assert!(remapped.starts_with("call_aris_replay_"));
    assert_eq!(outputs[0]["call_id"], calls[0]["call_id"]);
    assert_eq!(outputs[0]["output"], "first output");
    assert_eq!(outputs[1]["call_id"], calls[1]["call_id"]);
    assert_eq!(outputs[1]["output"], "second output");

    let mut appended = messages;
    appended.push(ConversationMessage::user_text("continue"));
    let appended_result = convert_messages_responses(&appended, "gpt-5.6-sol");
    let appended_calls = appended_result
        .iter()
        .filter(|item| item["type"] == "function_call")
        .collect::<Vec<_>>();
    assert_eq!(appended_calls[1]["call_id"], calls[1]["call_id"]);
}

#[test]
fn responses_reasoning_signature_is_provider_scoped_and_filters_item_types() {
    let signature = encode_responses_reasoning_signature(
        &[
            json!({
                "type": "reasoning",
                "id": "rs-1",
                "encrypted_content": "opaque",
            }),
            json!({
                "type": "function_call",
                "call_id": "must-not-be-injected",
            }),
        ],
        "gpt-5.6-sol",
    )
    .expect("signature");
    let decoded = decode_responses_reasoning_signature(&signature, "gpt-5.6-sol");
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0]["type"], "reasoning");
    assert!(decode_responses_reasoning_signature("anthropic-signature", "gpt-5.6-sol").is_empty());
}

#[test]
fn responses_reasoning_signature_v2_is_dropped_for_a_different_model() {
    // Encrypted reasoning is model-specific; replaying it onto another model
    // makes the Responses API 400. A v2 signature carries the producer model so
    // decode drops it when the target model differs (B1).
    let signature = encode_responses_reasoning_signature(
        &[json!({
            "type": "reasoning",
            "id": "rs-1",
            "encrypted_content": "opaque",
        })],
        "gpt-5.5",
    )
    .expect("signature");

    // Same model: replayed.
    assert_eq!(
        decode_responses_reasoning_signature(&signature, "gpt-5.5").len(),
        1
    );
    // Switched model: dropped rather than replayed onto the wrong model.
    assert!(decode_responses_reasoning_signature(&signature, "gpt-5.6-sol").is_empty());
}

#[test]
fn responses_reasoning_signature_v1_legacy_is_replayed_regardless_of_model() {
    // Pre-v2 blocks are a bare array with no model tag. They must still replay
    // (rewriting them would change historical bytes and break prefix caching);
    // the runtime self-heal covers a cross-model rejection instead.
    let legacy = format!(
        "{}{}",
        "openai-responses-reasoning:",
        serde_json::to_string(&[json!({
            "type": "reasoning",
            "id": "rs-legacy",
            "encrypted_content": "opaque",
        })])
        .unwrap()
    );
    let decoded = decode_responses_reasoning_signature(&legacy, "any-model");
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0]["id"], "rs-legacy");
}

#[test]
fn reasoning_item_rejection_matches_ordering_and_encrypted_errors() {
    // Ordering violation (multi-tool turn / hand-edited session).
    assert!(is_reasoning_item_rejected(
        r#"{"error":{"message":"Item 'rs_abc' of type 'reasoning' was provided without its required following item.","type":"invalid_request_error","param":"input"}}"#
    ));
    // Cross-model / stale encrypted content.
    assert!(is_reasoning_item_rejected(
        r#"{"error":{"message":"Invalid value: the encrypted reasoning content could not be decrypted for this model."}}"#
    ));
    // Non-JSON body fallback.
    assert!(is_reasoning_item_rejected(
        "reasoning item was provided without its required following item"
    ));

    // Unrelated 400s must NOT be swallowed behind a silent retry.
    assert!(!is_reasoning_item_rejected(
        r#"{"error":{"message":"Invalid schema for function 'bash': 'command' is required.","param":"tools"}}"#
    ));
    assert!(!is_reasoning_item_rejected(
        r#"{"error":{"message":"You exceeded your current quota."}}"#
    ));
    // Mentions reasoning but carries no structural marker → not a replay reject.
    assert!(!is_reasoning_item_rejected(
        r#"{"error":{"message":"reasoning_effort must be one of low, medium, high."}}"#
    ));
    assert!(!is_reasoning_item_rejected(""));
}

#[test]
fn strip_reasoning_items_removes_only_reasoning_and_reports_change() {
    let mut body = json!({
        "model": "gpt-5.6-sol",
        "input": [
            { "type": "reasoning", "id": "rs-1", "encrypted_content": "opaque" },
            { "role": "user", "content": "hello" },
            { "type": "function_call", "call_id": "call-1", "name": "bash", "arguments": "{}" },
        ],
    });
    assert!(strip_reasoning_items_from_responses_body(&mut body));
    let input = body["input"].as_array().expect("input array");
    assert_eq!(input.len(), 2);
    assert!(input
        .iter()
        .all(|item| item.get("type").and_then(|t| t.as_str()) != Some("reasoning")));

    // Idempotent: a second strip removes nothing and reports no change (so the
    // send loop's retry cannot loop).
    assert!(!strip_reasoning_items_from_responses_body(&mut body));

    // No `input` key (chat/completions body) → no change.
    let mut chat = json!({ "model": "gpt-5.6-sol", "messages": [] });
    assert!(!strip_reasoning_items_from_responses_body(&mut chat));
}

#[test]
fn responses_cache_survives_compaction_without_reusing_old_input() {
    let mut client = OpenAIRuntimeClient::new(
        OpenAIExecutorConfig { api_key: "test".into(), base_url: "http://localhost".into() },
        "test-model".into(), true, vec![], Box::new(crate::NoopStreamObserver),
    ).unwrap();
    let old = [ConversationMessage::user_text("private-original")];
    let new = [ConversationMessage::user_text("fresh-continuation")];
    let key = |client: &OpenAIRuntimeClient, input: &[ConversationMessage]| {
        scoped_responses_cache_key(client.prompt_cache_scope, &client.model, Some("instructions"), input)
    };
    assert_ne!(key(&client, &old), key(&client, &new));
    client.set_prompt_cache_scope(123);
    let before = key(&client, &old);
    client.on_session_compacted(2);
    let after = key(&client, &new);
    assert_eq!(before, after);
    let body = build_responses_body(
        "test-model", convert_messages_responses(&new, "test-model"), &[], true,
        Some("updated instructions"), &after, "low",
    );
    assert_eq!(body["prompt_cache_key"], before);
    assert!(body.to_string().contains("fresh-continuation"));
    assert!(!body.to_string().contains("private-original"));
    client.set_prompt_cache_scope(124);
    assert_ne!(key(&client, &new), before);
}

#[test]
fn responses_prompt_cache_key_is_stable_for_appended_history() {
    let first = ConversationMessage::user_text("stable mission");
    let initial = vec![first.clone()];
    let appended = vec![
        first,
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "progress".to_string(),
        }]),
        ConversationMessage::user_text("continue"),
    ];

    let key = responses_prompt_cache_key("gpt-5.6-terra", Some("system"), &initial);
    assert_eq!(
        key,
        responses_prompt_cache_key("gpt-5.6-terra", Some("system"), &appended)
    );
    assert_ne!(
        key,
        responses_prompt_cache_key(
            "gpt-5.6-terra",
            Some("system"),
            &[ConversationMessage::user_text("different mission")],
        )
    );
}

#[test]
fn responses_messages_use_native_image_and_function_shapes() {
    let messages = vec![ConversationMessage::user_blocks(vec![
        ContentBlock::Text {
            text: "inspect".into(),
        },
        ContentBlock::Image {
            media_type: "image/png".into(),
            data: "ZmFrZQ==".into(),
        },
    ])];
    let result = convert_messages_responses(&messages, "gpt-5.6-sol");
    assert_eq!(result[0]["content"][0]["type"], "input_text");
    assert_eq!(result[0]["content"][1]["type"], "input_image");
    assert_eq!(
        result[0]["content"][1]["image_url"],
        "data:image/png;base64,ZmFrZQ=="
    );

    let spec = ExecutorToolSpec::new(
        "bash",
        "Run a command",
        json!({ "type": "object", "properties": {} }),
    );
    let converted = convert_tool_spec_responses(&spec);
    assert_eq!(converted["type"], "function");
    assert_eq!(converted["name"], "bash");
    assert_eq!(converted["strict"], false);
    assert!(converted.get("function").is_none());
}

#[test]
fn responses_stream_helpers_extract_tools_failures_and_cached_usage() {
    let tool = responses_tool_call_from_output_item(&json!({
        "type": "function_call",
        "id": "fc-1",
        "call_id": "call-1",
        "name": "bash",
        "arguments": "{}",
    }))
    .expect("function call");
    assert_eq!(
        tool,
        ("call-1".to_string(), "bash".to_string(), "{}".to_string())
    );

    let failure = responses_stream_error_detail(&json!({
        "type": "response.failed",
        "response": { "error": { "message": "bad request", "code": "invalid" } }
    }));
    assert_eq!(failure.as_deref(), Some("bad request (invalid)"));

    let usage = token_usage_from_openai_usage(&json!({
        "input_tokens": 1_000,
        "output_tokens": 200,
        "input_tokens_details": { "cached_tokens": 400 }
    }));
    assert_eq!(usage.input_tokens, 600);
    assert_eq!(usage.cache_read_input_tokens, 400);
    assert_eq!(usage.output_tokens, 200);
}

#[test]
fn responses_recovers_tools_when_compatible_gateway_omits_done_events() {
    let mut tools = ResponsesToolAccumulator::default();

    // The V4 Free gateway currently reuses output_index=0 and omits item_id
    // from argument deltas, so event order is the only reliable fallback.
    tools.observe_output_item_added(&json!({
        "type": "response.output_item.added",
        "output_index": 0,
        "item": {
            "id": "call-a",
            "call_id": "call-a",
            "type": "function_call",
            "name": "bash",
            "arguments": ""
        }
    }));
    tools.observe_arguments_delta(&json!({
        "type": "response.function_call_arguments.delta",
        "output_index": 0,
        "delta": "{\"command\":\"pwd\"}"
    }));
    tools.observe_output_item_added(&json!({
        "type": "response.output_item.added",
        "output_index": 0,
        "item": {
            "id": "call-b",
            "call_id": "call-b",
            "type": "function_call",
            "name": "WorkspaceLayout",
            "arguments": ""
        }
    }));
    tools.observe_arguments_delta(&json!({
        "type": "response.function_call_arguments.delta",
        "output_index": 0,
        "delta": "{}"
    }));

    let recovered = tools.drain_completed_fallback();
    assert_eq!(recovered.invalid_count, 0);
    assert_eq!(
        recovered.calls,
        vec![
            (
                "call-a".to_string(),
                "bash".to_string(),
                r#"{"command":"pwd"}"#.to_string(),
            ),
            (
                "call-b".to_string(),
                "WorkspaceLayout".to_string(),
                "{}".to_string(),
            ),
        ]
    );
}

#[test]
fn responses_standard_done_event_does_not_duplicate_recovered_tool() {
    let mut tools = ResponsesToolAccumulator::default();
    tools.observe_output_item_added(&json!({
        "type": "response.output_item.added",
        "output_index": 1,
        "item": {
            "id": "fc-1",
            "call_id": "call-1",
            "type": "function_call",
            "name": "bash",
            "arguments": ""
        }
    }));
    tools.observe_arguments_delta(&json!({
        "type": "response.function_call_arguments.delta",
        "item_id": "fc-1",
        "output_index": 1,
        "delta": "{\"command\":\"cargo test\"}"
    }));

    let finalized = tools
        .observe_output_item_done(&json!({
            "type": "response.output_item.done",
            "output_index": 1,
            "item": {
                "id": "fc-1",
                "call_id": "call-1",
                "type": "function_call",
                "name": "bash",
                "arguments": "{\"command\":\"cargo test\"}"
            }
        }))
        .expect("standard finalized tool call");
    assert_eq!(finalized.0, "call-1");

    let recovered = tools.drain_completed_fallback();
    assert!(recovered.calls.is_empty());
    assert_eq!(recovered.invalid_count, 0);
}

#[test]
fn responses_does_not_execute_invalid_truncated_tool_arguments() {
    let mut tools = ResponsesToolAccumulator::default();
    tools.observe_output_item_added(&json!({
        "type": "response.output_item.added",
        "output_index": 0,
        "item": {
            "id": "call-cut",
            "type": "function_call",
            "name": "bash",
            "arguments": ""
        }
    }));
    tools.observe_arguments_delta(&json!({
        "type": "response.function_call_arguments.delta",
        "output_index": 0,
        "delta": "{\"command\":\"pwd"
    }));

    let recovered = tools.drain_completed_fallback();
    assert!(recovered.calls.is_empty());
    assert_eq!(recovered.invalid_count, 1);
}

#[test]
fn resolve_base_url_falls_back_for_empty_or_whitespace() {
    use std::sync::Mutex;
    // Serialize env mutation to avoid cross-test races.
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock().unwrap();

    let prior_provider = std::env::var("EXECUTOR_PROVIDER").ok();
    let prior_api_key = std::env::var("EXECUTOR_API_KEY").ok();
    let prior_base_url = std::env::var("EXECUTOR_BASE_URL").ok();

    std::env::set_var("EXECUTOR_PROVIDER", "openai");
    std::env::set_var("EXECUTOR_API_KEY", "sk-test");

    // Empty string → falls back to default.
    std::env::set_var("EXECUTOR_BASE_URL", "");
    let cfg = resolve_openai_executor_config().expect("config");
    assert_eq!(cfg.base_url, DEFAULT_OPENAI_BASE_URL);

    // Whitespace-only → falls back to default.
    std::env::set_var("EXECUTOR_BASE_URL", "   ");
    let cfg = resolve_openai_executor_config().expect("config");
    assert_eq!(cfg.base_url, DEFAULT_OPENAI_BASE_URL);

    // Whitespace-padded custom URL → trimmed.
    std::env::set_var("EXECUTOR_BASE_URL", "  https://gmncode.cn  ");
    let cfg = resolve_openai_executor_config().expect("config");
    assert_eq!(cfg.base_url, "https://gmncode.cn");

    // Restore prior state to avoid polluting sibling tests.
    match prior_provider {
        Some(v) => std::env::set_var("EXECUTOR_PROVIDER", v),
        None => std::env::remove_var("EXECUTOR_PROVIDER"),
    }
    match prior_api_key {
        Some(v) => std::env::set_var("EXECUTOR_API_KEY", v),
        None => std::env::remove_var("EXECUTOR_API_KEY"),
    }
    match prior_base_url {
        Some(v) => std::env::set_var("EXECUTOR_BASE_URL", v),
        None => std::env::remove_var("EXECUTOR_BASE_URL"),
    }
}

#[test]
fn convert_messages_preserves_user_role_continuation() {
    // After v0.4.2, the continuation uses User role and must survive.
    let messages = vec![
        ConversationMessage {
            role: MessageRole::User,
            blocks: vec![ContentBlock::Text {
                text: "compaction summary".into(),
            }],
            usage: None,
        },
        ConversationMessage::user_text("next question"),
    ];
    let result = convert_messages_openai(&messages, None, "MiniMax-M3");
    // Both User messages present.
    assert_eq!(result.len(), 2);
    assert_eq!(result[0]["role"], "user");
    assert!(result[0]["content"]
        .as_str()
        .unwrap_or("")
        .contains("compaction summary"));
    assert_eq!(result[1]["role"], "user");
}

#[test]
fn convert_messages_preserves_valid_failed_tool_result() {
    let messages = vec![
        ConversationMessage::user_text("run the tool"),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call-valid".to_string(),
            name: "probe".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("call-valid", "probe", "tool failed", true),
        ConversationMessage::user_text("continue"),
    ];

    let result = convert_messages_openai(&messages, None, "MiniMax-M3");

    assert_eq!(result.len(), 4);
    assert_eq!(result[1]["role"], "assistant");
    assert_eq!(result[1]["tool_calls"][0]["id"], "call-valid");
    assert_eq!(result[2]["role"], "tool");
    assert_eq!(result[2]["tool_call_id"], "call-valid");
    assert_eq!(result[2]["content"], "tool failed");
    assert_eq!(result[3]["role"], "user");
}

#[test]
fn chat_messages_remap_duplicate_call_ids_and_matching_results() {
    let messages = vec![
        ConversationMessage::user_text("run both steps"),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call-duplicate".to_string(),
            name: "first".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("call-duplicate", "first", "first output", false),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call-duplicate".to_string(),
            name: "second".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::tool_result("call-duplicate", "second", "second output", false),
    ];

    let result = convert_messages_openai(&messages, None, "MiniMax-M3");
    let assistant_messages = result
        .iter()
        .filter(|message| message["role"] == "assistant")
        .collect::<Vec<_>>();
    let tool_results = result
        .iter()
        .filter(|message| message["role"] == "tool")
        .collect::<Vec<_>>();

    assert_eq!(assistant_messages.len(), 2);
    assert_eq!(tool_results.len(), 2);
    let first_id = &assistant_messages[0]["tool_calls"][0]["id"];
    let second_id = &assistant_messages[1]["tool_calls"][0]["id"];
    assert_eq!(first_id, "call-duplicate");
    assert_ne!(second_id, first_id);
    assert!(second_id
        .as_str()
        .expect("remapped call id")
        .starts_with("call_aris_replay_"));
    assert_eq!(&tool_results[0]["tool_call_id"], first_id);
    assert_eq!(tool_results[0]["content"], "first output");
    assert_eq!(&tool_results[1]["tool_call_id"], second_id);
    assert_eq!(tool_results[1]["content"], "second output");
}

#[test]
fn convert_messages_repairs_dangling_tool_call_before_next_user() {
    let messages = vec![
        ConversationMessage::user_text("run the tool"),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call-dangling".to_string(),
            name: "probe".to_string(),
            input: "{}".to_string(),
        }]),
        ConversationMessage::user_text("continue after the crash"),
    ];

    let result = convert_messages_openai(&messages, None, "MiniMax-M3");

    assert_eq!(result.len(), 4);
    assert_eq!(result[1]["role"], "assistant");
    assert_eq!(result[1]["tool_calls"][0]["id"], "call-dangling");
    assert_eq!(result[2]["role"], "tool");
    assert_eq!(result[2]["tool_call_id"], "call-dangling");
    assert!(result[2]["content"]
        .as_str()
        .unwrap_or_default()
        .contains("stopped before ARIS recorded a result"));
    assert_eq!(result[3]["role"], "user");
    assert_eq!(result[3]["content"], "continue after the crash");
}

#[test]
fn convert_messages_downgrades_orphan_tool_result() {
    let messages = vec![
        ConversationMessage::tool_result("call-orphan", "probe", "late output", false),
        ConversationMessage::user_text("continue"),
    ];

    let result = convert_messages_openai(&messages, None, "MiniMax-M3");

    assert_eq!(result.len(), 2);
    assert_eq!(result[0]["role"], "user");
    let recovered = result[0]["content"].as_str().unwrap_or_default();
    assert!(recovered.contains("orphan tool result"));
    assert!(recovered.contains("late output"));
    assert_eq!(result[1]["role"], "user");
    assert_eq!(result[1]["content"], "continue");
}

#[test]
fn convert_messages_maps_images_to_openai_image_url_blocks() {
    let messages = vec![ConversationMessage::user_blocks(vec![
        ContentBlock::Text {
            text: "describe this".into(),
        },
        ContentBlock::Image {
            media_type: "image/png".into(),
            data: "ZmFrZQ==".into(),
        },
    ])];

    let result = convert_messages_openai(&messages, None, "MiniMax-M3");

    assert_eq!(result.len(), 1);
    assert_eq!(result[0]["role"], "user");
    assert_eq!(result[0]["content"][0]["type"], "text");
    assert_eq!(result[0]["content"][0]["text"], "describe this");
    assert_eq!(result[0]["content"][1]["type"], "image_url");
    assert_eq!(
        result[0]["content"][1]["image_url"]["url"],
        "data:image/png;base64,ZmFrZQ=="
    );
}

#[test]
#[ignore = "requires ARIS_LIVE_LLM_TEST=1 and real OpenAI-compatible executor credentials"]
fn live_openai_failure_context_diagnostics() {
    let Some((config, model)) = live_openai_test_config() else {
        eprintln!(
            "skipping live diagnostic: set ARIS_LIVE_LLM_TEST=1 and configure EXECUTOR_API_KEY/OPENAI_API_KEY plus EXECUTOR_MODEL, or ~/.config/aris/config.json"
        );
        return;
    };
    eprintln!(
        "live diagnostic using model `{model}` at `{}`",
        config.base_url
    );

    let baseline = run_live_openai_case(
        &config,
        &model,
        false,
        vec![ConversationMessage::user_text(
            "Reply with one short sentence containing the token ARIS_LIVE_BASELINE_OK.",
        )],
    )
    .expect("baseline live call should succeed");
    eprintln!("baseline accepted: {}", short_for_log(&baseline));
    assert!(
        !baseline.trim().is_empty(),
        "baseline should return visible assistant text"
    );

    let valid_failed_tool_history = vec![
        ConversationMessage::user_text(
            "Use the prior tool result as context. Do not call another tool.",
        ),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call_aris_probe_1".to_string(),
            name: "aris_probe".to_string(),
            input: r#"{"action":"simulate_unexpected_failure"}"#.to_string(),
        }]),
        ConversationMessage::tool_result(
            "call_aris_probe_1",
            "aris_probe",
            "simulated unexpected tool failure: process exited with status 1",
            true,
        ),
        ConversationMessage::user_text(
            "Acknowledge that the failed tool result is present, then answer with ARIS_LIVE_TOOL_FAILURE_OK.",
        ),
    ];
    let recovered = run_live_openai_case(&config, &model, true, valid_failed_tool_history)
        .expect("valid failed-tool history should be accepted by the provider");
    eprintln!(
        "failed-tool history accepted: {}",
        short_for_log(&recovered)
    );
    assert!(
        !recovered.trim().is_empty(),
        "valid failed-tool history should produce visible assistant text"
    );

    let dangling_tool_call_history = vec![
        ConversationMessage::user_text("Prepare to call the diagnostic tool."),
        ConversationMessage::assistant(vec![ContentBlock::ToolUse {
            id: "call_aris_probe_dangling".to_string(),
            name: "aris_probe".to_string(),
            input: r#"{"action":"left_without_tool_result"}"#.to_string(),
        }]),
        ConversationMessage::user_text(
            "Continue after the failed task. This intentionally omits the required tool result.",
        ),
    ];
    let raw_dangling_body = json!({
        "model": model,
        "stream": true,
        "messages": [
            {"role": "system", "content": live_openai_system_prompt()},
            {"role": "user", "content": "Prepare to call the diagnostic tool."},
            {
                "role": "assistant",
                "tool_calls": [{
                    "id": "call_aris_probe_dangling",
                    "type": "function",
                    "function": {
                        "name": "aris_probe",
                        "arguments": r#"{"action":"left_without_tool_result"}"#,
                    },
                }],
            },
            {"role": "user", "content": "Continue after the failed task. This intentionally omits the required tool result."},
        ],
        "tools": live_openai_tool_specs_json(),
        "tool_choice": "auto",
    });
    let (raw_status, raw_error) = post_raw_live_openai_body(&config, raw_dangling_body)
        .expect("raw live diagnostic request should complete");
    eprintln!(
        "raw dangling tool-call history rejected: status={raw_status} error={}",
        short_for_log(&raw_error)
    );
    assert_eq!(
        raw_status, 400,
        "raw dangling tool-call history should be rejected before executor repair"
    );
    assert!(raw_error.to_ascii_lowercase().contains("tool"));

    let repaired = run_live_openai_case(&config, &model, true, dangling_tool_call_history)
        .expect("executor should repair dangling tool-call history before sending");
    eprintln!(
        "dangling tool-call history repaired and accepted: {}",
        short_for_log(&repaired)
    );
    assert!(!repaired.trim().is_empty());
}

#[test]
#[ignore = "requires ARIS_LIVE_LLM_TEST=1 and a Responses-capable GPT executor"]
fn live_responses_reasoning_survives_client_rebuild() {
    let Some((config, model)) = live_openai_test_config() else {
        return;
    };
    assert!(
        uses_openai_responses_api(&config.base_url, &model, true),
        "live persistence diagnostic requires a GPT/o Responses model"
    );

    let prompt = "Compute (137 * 89) - (47 * 23). Then call aris_probe exactly once with the integer result encoded as action result:<integer>. Do not answer before the tool call.";
    let mut first_client = live_openai_client(&config, &model, true);
    let first_events = first_client
        .stream(ApiRequest {
            system_prompt: vec![live_openai_system_prompt()],
            messages: vec![ConversationMessage::user_text(prompt)],
        })
        .expect("first Responses tool request");

    let mut blocks = Vec::new();
    let mut tool = None;
    for event in first_events {
        match event {
            AssistantEvent::Thinking {
                thinking,
                signature,
            } => {
                assert!(signature.starts_with(OPENAI_RESPONSES_REASONING_SIGNATURE_PREFIX));
                blocks.push(ContentBlock::Thinking {
                    thinking,
                    signature,
                });
            }
            AssistantEvent::ToolUse { id, name, input } => {
                tool = Some((id.clone(), name.clone()));
                blocks.push(ContentBlock::ToolUse { id, name, input });
            }
            _ => {}
        }
    }
    assert!(
        blocks
            .iter()
            .any(|block| matches!(block, ContentBlock::Thinking { .. })),
        "xhigh Responses tool call should persist an encrypted reasoning item"
    );
    let (tool_id, tool_name) = tool.expect("tool call");

    // A completely fresh client models Desktop's next top-level chat turn.
    // The continuation must work using only the persisted session blocks.
    let mut second_client = live_openai_client(&config, &model, true);
    second_client
        .stream(ApiRequest {
            system_prompt: vec![live_openai_system_prompt()],
            messages: vec![
                ConversationMessage::user_text(prompt),
                ConversationMessage::assistant(blocks),
                ConversationMessage::tool_result(
                    tool_id,
                    tool_name,
                    "persisted-reasoning-ok",
                    false,
                ),
            ],
        })
        .expect("fresh client should replay persisted Responses reasoning");
}

fn live_openai_test_config() -> Option<(OpenAIExecutorConfig, String)> {
    if std::env::var("ARIS_LIVE_LLM_TEST").ok().as_deref() != Some("1") {
        return None;
    }

    let config_json = read_aris_config_json();
    let from_config = |key: &str| -> Option<String> {
        config_json
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    };
    let env_value = |key: &str| -> Option<String> {
        std::env::var(key)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };

    let api_key = env_value("EXECUTOR_API_KEY")
        .or_else(|| env_value("OPENAI_API_KEY"))
        .or_else(|| from_config("executor_api_key"))?;
    let base_url = env_value("EXECUTOR_BASE_URL")
        .or_else(|| from_config("executor_base_url"))
        .unwrap_or_else(|| DEFAULT_OPENAI_BASE_URL.to_string());
    let model = env_value("ARIS_LIVE_LLM_MODEL")
        .or_else(|| env_value("EXECUTOR_MODEL"))
        .or_else(|| from_config("executor_model"))?;

    Some((OpenAIExecutorConfig { api_key, base_url }, model))
}

fn read_aris_config_json() -> Option<Value> {
    let path = std::path::PathBuf::from(runtime::home_dir())
        .join(".config")
        .join("aris")
        .join("config.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|content| serde_json::from_str::<Value>(&content).ok())
}

fn run_live_openai_case(
    config: &OpenAIExecutorConfig,
    model: &str,
    enable_tools: bool,
    messages: Vec<ConversationMessage>,
) -> Result<String, RuntimeError> {
    let mut client = live_openai_client(config, model, enable_tools);
    let events = client.stream(ApiRequest {
        system_prompt: vec![live_openai_system_prompt()],
        messages,
    })?;
    Ok(assistant_text_from_events(&events))
}

fn live_openai_client(
    config: &OpenAIExecutorConfig,
    model: &str,
    enable_tools: bool,
) -> OpenAIRuntimeClient {
    let tool_specs = enable_tools
        .then(|| {
            vec![crate::ExecutorToolSpec::new(
                "aris_probe",
                "Diagnostic no-op tool used only to validate OpenAI-compatible tool-call history.",
                live_openai_tool_schema_json(),
            )]
        })
        .unwrap_or_default();
    OpenAIRuntimeClient::new(
        config.clone(),
        model.to_string(),
        enable_tools,
        tool_specs,
        Box::new(crate::NoopStreamObserver),
    )
    .expect("live OpenAI runtime client should construct")
}

fn live_openai_tool_schema_json() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": { "type": "string" }
        },
        "additionalProperties": true
    })
}

fn live_openai_tool_specs_json() -> Value {
    json!([{
        "type": "function",
        "function": {
            "name": "aris_probe",
            "description": "Diagnostic no-op tool used only to validate OpenAI-compatible tool-call history.",
            "parameters": live_openai_tool_schema_json(),
        },
    }])
}

fn post_raw_live_openai_body(
    config: &OpenAIExecutorConfig,
    body: Value,
) -> Result<(u16, String), String> {
    let url = format!("{}/chat/completions", config.base_url.trim_end_matches('/'));
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let response = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|error| error.to_string())?
            .post(url)
            .bearer_auth(&config.api_key)
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let text = response.text().await.map_err(|error| error.to_string())?;
        Ok((status, text))
    })
}

fn live_openai_system_prompt() -> String {
    "You are running a live diagnostic for ARIS. Keep replies under 20 words. Do not call tools unless the user explicitly asks you to.".to_string()
}

fn assistant_text_from_events(events: &[AssistantEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            AssistantEvent::TextDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn short_for_log(value: &str) -> String {
    const MAX_CHARS: usize = 500;
    let mut shortened = value.chars().take(MAX_CHARS).collect::<String>();
    if value.chars().count() > MAX_CHARS {
        shortened.push_str("...");
    }
    shortened.replace('\n', "\\n")
}

// v0.4.13 regression — v0.4.12 P1.B promoted the o-series detector
// from a bare `contains()` to a word-boundary check so that
// provider-prefixed (`openai/o3-mini`) and proxy-prefixed
// (`proxy:o4-preview`) names still resolve, but mid-word collisions
// (`foo-o3bar`, `o32-mini`) don't accidentally route. Pin every
// boundary case so a future tightening of the boundary set can't
// silently flip executor capability detection.
#[test]
fn word_match_handles_provider_prefixes() {
    // Provider/proxy prefixed forms — `/` and `:` are valid boundaries.
    assert!(word_match("openai/o3-mini", "o3"));
    assert!(word_match("proxy:o4-preview", "o4"));
    // `-` boundary at the start.
    assert!(word_match("o1-mini", "o1"));
    // Mid-word `o3` substring (no boundary before) — must NOT match.
    assert!(!word_match("foo-o3bar", "o3"));
    // Digit-suffix collision (`o32-mini` contains "o3" but the next
    // byte is a digit, not a boundary char) — must NOT match.
    assert!(!word_match("o32-mini", "o3"));
    // Trailing boundary on the needle.
    assert!(word_match("o3-", "o3"));
    // Exact-equality (start-of-string + end-of-string boundaries).
    assert!(word_match("o3", "o3"));
}

// v0.4.13 regression — v0.4.12 added the JSON-first stream_options
// rejection detector. The classifier has three branches and a fail-
// safe; pin all of them so a refactor can't silently relax detection.
#[test]
fn openai_usage_normalizes_cached_prompt_tokens() {
    let usage = token_usage_from_openai_usage(&json!({
        "prompt_tokens": 1000,
        "completion_tokens": 80,
        "prompt_tokens_details": { "cached_tokens": 600 }
    }));

    assert_eq!(usage.input_tokens, 400);
    assert_eq!(usage.output_tokens, 80);
    assert_eq!(usage.cache_read_input_tokens, 600);
    assert_eq!(usage.prompt_tokens(), 1000);
}

#[test]
fn openai_usage_records_deepseek_prefix_cache_hits() {
    let usage = token_usage_from_openai_usage(&json!({
        "prompt_tokens": 1000,
        "completion_tokens": 80,
        "prompt_cache_hit_tokens": 768,
        "prompt_cache_miss_tokens": 232
    }));

    assert_eq!(usage.cache_read_input_tokens, 768);
    assert_eq!(usage.input_tokens, 232);
    assert_eq!(usage.prompt_tokens(), 1000);

    // A gateway that forwards both shapes must not count the hit twice.
    let usage = token_usage_from_openai_usage(&json!({
        "prompt_tokens": 1000,
        "completion_tokens": 80,
        "prompt_cache_hit_tokens": 768,
        "prompt_tokens_details": { "cached_tokens": 768 }
    }));
    assert_eq!(usage.cache_read_input_tokens, 768);
    assert_eq!(usage.input_tokens, 232);
}

#[test]
fn openai_usage_clamps_malformed_cache_counts() {
    let usage = token_usage_from_openai_usage(&json!({
        "prompt_tokens": 100,
        "completion_tokens": 10,
        "prompt_tokens_details": { "cached_tokens": 200 }
    }));

    assert_eq!(usage.input_tokens, 0);
    assert_eq!(usage.cache_read_input_tokens, 200);
}

#[test]
fn openai_usage_accepts_new_api_output_tokens_alias() {
    let usage = token_usage_from_openai_usage(&json!({
        "input_tokens": 120,
        "output_tokens": 37,
    }));

    assert_eq!(usage.input_tokens, 120);
    assert_eq!(usage.output_tokens, 37);
    assert_eq!(usage.prompt_tokens(), 120);
}

#[test]
fn is_stream_options_unknown_field_error_classification() {
    // JSON path: error.param == "stream_options" (exact match).
    assert!(is_stream_options_unknown_field_error(
        r#"{"error":{"message":"x","param":"stream_options","type":"invalid_request_error"}}"#
    ));
    // JSON path: error.param starts_with "stream_options" (deep field
    // like `stream_options.include_usage`).
    assert!(is_stream_options_unknown_field_error(
        r#"{"error":{"param":"stream_options.include_usage","message":"x"}}"#
    ));
    // Text path: body contains "stream_options" + a reject keyword.
    assert!(is_stream_options_unknown_field_error(
        "{\"error\": \"unknown field stream_options\"}"
    ));
    // Negative: 400 about something else entirely.
    assert!(!is_stream_options_unknown_field_error(
        r#"{"error":{"message":"invalid api key","type":"auth_error"}}"#
    ));
    // Negative: contains "stream_options" but no reject keyword.
    assert!(!is_stream_options_unknown_field_error(
        r#"{"error":{"message":"stream_options ok"}}"#
    ));
    // Negative: empty body must not classify (fail-safe).
    assert!(!is_stream_options_unknown_field_error(""));
}

// #249 v0.4.15: clean-EOF completion-vs-truncation truth table.
// Mirrors api/src/client.rs should_retry_on_premature_eof_truth_table.
// Columns: observed_done × observed_finish_reason × nothing_emitted ×
//          retries_remaining → StreamEofAction.
#[test]
fn stream_eof_action_truth_table() {
    use StreamEofAction::*;

    // --- Completion via [DONE] (legacy / OpenAI canonical) ---
    // [DONE] seen → Complete regardless of finish_reason / emitted / retries.
    assert_eq!(stream_eof_action(true, false, false, 2), Complete);
    assert_eq!(stream_eof_action(true, false, true, 0), Complete);
    assert_eq!(stream_eof_action(true, true, false, 2), Complete);

    // --- Completion via finish_reason, NO [DONE] (#249 MiniMax core) ---
    // finish_reason seen + content emitted + clean EOF → Complete, NOT error.
    assert_eq!(stream_eof_action(false, true, false, 2), Complete);
    // finish_reason seen even with retries exhausted → still Complete.
    assert_eq!(stream_eof_action(false, true, false, 0), Complete);
    // finish_reason seen and nothing emitted (terminal-only choice) →
    // Complete (don't waste a restart on a finished-but-empty response).
    assert_eq!(stream_eof_action(false, true, true, 2), Complete);

    // --- Genuine truncation: NEITHER signal, content already emitted ---
    // Cannot restart (would duplicate output) → Truncated (hard error).
    assert_eq!(stream_eof_action(false, false, false, 2), Truncated);
    assert_eq!(stream_eof_action(false, false, false, 0), Truncated);

    // --- Proxy abort before any output: NEITHER signal, nothing emitted ---
    // Restart if budget remains, else Truncated.
    assert_eq!(stream_eof_action(false, false, true, 2), Restart);
    assert_eq!(stream_eof_action(false, false, true, 1), Restart);
    assert_eq!(stream_eof_action(false, false, true, 0), Truncated);
}

// OE4 (#249): mid-stream error envelope detection.
#[test]
fn stream_error_detail_classification() {
    use serde_json::json;
    // Normal data chunk → None.
    assert_eq!(
        stream_error_detail(&json!({"choices": [{"delta": {"content": "hi"}}]})),
        None
    );
    // No error key → None.
    assert_eq!(
        stream_error_detail(&json!({"usage": {"prompt_tokens": 1}})),
        None
    );
    // Explicit null error → None (some providers send `error: null`).
    assert_eq!(stream_error_detail(&json!({"error": null})), None);
    // Error object with message + string code.
    assert_eq!(
        stream_error_detail(&json!({"error": {"message": "rate limited", "code": "rate_limit"}})),
        Some("rate limited (rate_limit)".to_string())
    );
    // Error object with integer code (providers vary).
    assert_eq!(
        stream_error_detail(&json!({"error": {"message": "bad", "code": 400}})),
        Some("bad (400)".to_string())
    );
    // Error object with `type` fallback when no `code`.
    assert_eq!(
        stream_error_detail(
            &json!({"error": {"message": "nope", "type": "invalid_request_error"}})
        ),
        Some("nope (invalid_request_error)".to_string())
    );
    // Error object message only.
    assert_eq!(
        stream_error_detail(&json!({"error": {"message": "boom"}})),
        Some("boom".to_string())
    );
    // Bare string error (some proxies).
    assert_eq!(
        stream_error_detail(&json!({"error": "upstream exploded"})),
        Some("upstream exploded".to_string())
    );
    // Error object with neither message nor code → placeholder.
    assert_eq!(
        stream_error_detail(&json!({"error": {"foo": "bar"}})),
        Some("(no message)".to_string())
    );
}

#[test]
fn classifies_retryable_mid_stream_errors() {
    // The exact field report: a content-sensitivity filter aborts the
    // stream. `stream_error_detail` renders it as "msg (code)".
    let detail = stream_error_detail(&json!({
        "error": {"message": "output new_sensitive", "code": "1027", "type": "unprocessable_entity_error"}
    }))
    .expect("error envelope");
    assert!(stream_error_is_retryable(&detail));

    // Other moderation / transient phrasings.
    assert!(stream_error_is_retryable("content_filter triggered"));
    assert!(stream_error_is_retryable("内容审核未通过：敏感"));
    assert!(stream_error_is_retryable(
        "service unavailable, try again later"
    ));
    assert!(stream_error_is_retryable("upstream timeout"));

    // Permanent failures must NOT be retried.
    assert!(!stream_error_is_retryable("invalid api key"));
    assert!(!stream_error_is_retryable("insufficient quota"));
    assert!(!stream_error_is_retryable("model not found"));
}

#[test]
fn identifies_context_overflow_in_mid_stream_errors() {
    let detail = stream_error_detail(&json!({
        "error": {
            "message": "Your input exceeds the context window of this model.",
            "code": "context_length_exceeded"
        }
    }))
    .expect("error envelope");

    assert!(is_context_window_exceeded_error(&detail));
}

// OE7 (#249): finish_reason read independently of `delta`.
#[test]
fn choice_finish_reason_handles_delta_less_and_empty() {
    use serde_json::json;
    // Terminal choice with finish_reason and NO delta — the core OE7
    // case: must still be recognized.
    assert_eq!(
        choice_finish_reason(&json!({"finish_reason": "stop"})),
        Some("stop")
    );
    // Non-standard terminal value still recognized.
    assert_eq!(
        choice_finish_reason(&json!({"finish_reason": "length"})),
        Some("length")
    );
    // finish_reason alongside a delta.
    assert_eq!(
        choice_finish_reason(&json!({"delta": {"content": "x"}, "finish_reason": "tool_calls"})),
        Some("tool_calls")
    );
    // Empty string finish_reason → None (not a terminal signal).
    assert_eq!(choice_finish_reason(&json!({"finish_reason": ""})), None);
    // Null finish_reason (mid-stream chunk) → None.
    assert_eq!(
        choice_finish_reason(&json!({"delta": {"content": "x"}, "finish_reason": null})),
        None
    );
    // Absent finish_reason → None.
    assert_eq!(
        choice_finish_reason(&json!({"delta": {"content": "x"}})),
        None
    );
}

#[test]
fn truncating_finish_reasons_do_not_flush_pending_tool_payloads() {
    assert!(finish_reason_may_have_partial_tool_payload("length"));
    assert!(finish_reason_may_have_partial_tool_payload("max_output"));
    assert!(finish_reason_may_have_partial_tool_payload(
        "max_output_tokens"
    ));
    assert!(finish_reason_may_have_partial_tool_payload(
        "content_filter"
    ));
    assert!(finish_reason_may_have_partial_tool_payload(
        "stream_truncated"
    ));
    assert!(finish_reason_may_have_partial_tool_payload(
        "stream_error_after_partial_output"
    ));

    assert!(!finish_reason_may_have_partial_tool_payload("stop"));
    assert!(!finish_reason_may_have_partial_tool_payload("tool_calls"));
}

// Tool-call delta accumulation across chunks.
#[test]
fn accumulate_tool_call_builds_and_concatenates() {
    use serde_json::json;
    let mut pending: Vec<(String, String, String)> = Vec::new();

    // First delta: id + name + partial args.
    accumulate_tool_call(
        &mut pending,
        &json!({"index": 0, "id": "call_1", "function": {"name": "search", "arguments": "{\"q\":"}}),
    );
    // Second delta (same index): only more args — id/name must persist,
    // args concatenate.
    accumulate_tool_call(
        &mut pending,
        &json!({"index": 0, "function": {"arguments": "\"rust\"}"}}),
    );
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0, "call_1");
    assert_eq!(pending[0].1, "search");
    assert_eq!(pending[0].2, "{\"q\":\"rust\"}");

    // A second tool at index 1 must not clobber index 0.
    accumulate_tool_call(
        &mut pending,
        &json!({"index": 1, "id": "call_2", "function": {"name": "fetch", "arguments": "{}"}}),
    );
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].0, "call_1"); // unchanged
    assert_eq!(pending[1].0, "call_2");
    assert_eq!(pending[1].1, "fetch");
    assert_eq!(pending[1].2, "{}");

    // A gateway may omit the id from every delta. Keep the generated id
    // stable so the assistant/tool pair remains valid on the next request.
    let mut missing_id: Vec<(String, String, String)> = Vec::new();
    accumulate_tool_call(
        &mut missing_id,
        &json!({"index": 0, "function": {"name": "search", "arguments": "{}"}}),
    );
    assert_eq!(missing_id[0].0, "call_aris_0");

    // Missing index defaults to slot 0 (OpenAI always sends index; this
    // is the documented fallback, not a guarantee of correctness for
    // parallel tool calls — see OE6 deferred to v0.4.16).
    let mut p2: Vec<(String, String, String)> = Vec::new();
    accumulate_tool_call(&mut p2, &json!({"id": "x", "function": {"name": "n"}}));
    assert_eq!(p2.len(), 1);
    assert_eq!(p2[0].0, "x");
}

// OE3 (#249): SSE `data:` payload parsing tolerates missing space.
#[test]
fn sse_data_payload_tolerates_missing_space() {
    // Canonical OpenAI form (one space).
    assert_eq!(sse_data_payload("data: {\"x\":1}"), Some("{\"x\":1}"));
    // No space after colon (OE3 core — some compat providers).
    assert_eq!(sse_data_payload("data:{\"x\":1}"), Some("{\"x\":1}"));
    // [DONE] sentinel both ways.
    assert_eq!(sse_data_payload("data: [DONE]"), Some("[DONE]"));
    assert_eq!(sse_data_payload("data:[DONE]"), Some("[DONE]"));
    // Extra surrounding whitespace is trimmed.
    assert_eq!(sse_data_payload("data:   spaced  "), Some("spaced"));
    // Empty payload (harmless — serde parse fails downstream, skipped).
    assert_eq!(sse_data_payload("data:"), Some(""));
    // Non-data field lines → None (loop skips them).
    assert_eq!(sse_data_payload("event: message"), None);
    assert_eq!(sse_data_payload("id: 42"), None);
    assert_eq!(sse_data_payload("retry: 1000"), None);
    // A field that merely starts with "data" but isn't "data:" → None.
    assert_eq!(sse_data_payload("database: x"), None);
    // Blank / comment lines → None.
    assert_eq!(sse_data_payload(""), None);
    assert_eq!(sse_data_payload(": keep-alive"), None);
}

// v0.4.24 prompt-cache audit: reasoning_content replay is limited to model
// families whose APIs document it as an input field. OpenAI o-series/gpt-5.x
// must NOT replay — attaching the non-standard field through proxies churned
// historical message bytes and broke provider prefix caching.
#[test]
fn reasoning_replay_is_limited_to_reasoning_content_input_families() {
    assert!(supports_reasoning_content_replay("kimi-k3"));
    assert!(supports_reasoning_content_replay("moonshot-v1-128k"));
    assert!(supports_reasoning_content_replay("mimo-v2.5-pro"));
    assert!(supports_reasoning_content_replay("deepseek-r1"));
    assert!(supports_reasoning_content_replay("deepseek-reasoner"));
    assert!(supports_reasoning_content_replay("deepseek-v4-flash-free"));
    assert!(supports_reasoning_content_replay("deepseek-v4.1-flash"));
    assert!(supports_reasoning_content_replay("glm-4.6-thinking"));

    assert!(!supports_reasoning_content_replay("gpt-5.6-terra"));
    assert!(!supports_reasoning_content_replay("gpt-5.5"));
    assert!(!supports_reasoning_content_replay("o3-mini"));
    assert!(!supports_reasoning_content_replay("o4"));
    assert!(!supports_reasoning_content_replay("MiniMax-M3"));

    // The effort-tier sender is unchanged: OpenAI reasoning families still
    // receive reasoning_effort (and the official Responses API transport).
    assert!(crate::reasoning_effort::model_has_levels("gpt-5.6-terra"));
    assert!(crate::reasoning_effort::model_has_levels("o3-mini"));
    assert!(crate::reasoning_effort::model_has_levels(
        "deepseek-v4-flash-free"
    ));
}

fn reasoning_content_thinking_turn(reasoning: &str, answer: &str) -> ConversationMessage {
    ConversationMessage::assistant(vec![
        ContentBlock::Thinking {
            thinking: reasoning.to_string(),
            signature: OPENAI_REASONING_CONTENT_SIGNATURE.to_string(),
        },
        ContentBlock::Text {
            text: answer.to_string(),
        },
    ])
}

fn assistant_messages(converted: &[serde_json::Value]) -> Vec<&serde_json::Value> {
    converted
        .iter()
        .filter(|message| message["role"] == "assistant")
        .collect()
}

#[test]
fn reasoning_content_replayed_from_thinking_block_for_replay_families_only() {
    let messages = vec![
        ConversationMessage::user_text("hi"),
        reasoning_content_thinking_turn("deep thought", "the answer"),
    ];

    // Replay family (Kimi): reasoning_content is sourced from the tagged block —
    // B4, which was dead in Desktop because the old side cache never survived the
    // per-turn client rebuild.
    let kimi = convert_messages_openai(&messages, None, "kimi-k3");
    let asst = assistant_messages(&kimi);
    assert_eq!(asst[0]["reasoning_content"], "deep thought");
    assert_eq!(asst[0]["content"], "the answer");

    // The OpenCode-hosted free Flash model uses Chat Completions and requires
    // its prior thinking payload to be included with the assistant turn.
    let deepseek_free = convert_messages_openai(&messages, None, "deepseek-v4-flash-free");
    let deepseek_assistant = assistant_messages(&deepseek_free);
    assert_eq!(deepseek_assistant[0]["reasoning_content"], "deep thought");
    assert_eq!(deepseek_assistant[0]["content"], "the answer");

    // Non-replay family (gpt-5.x on chat): the block persists for display but is
    // never replayed as reasoning_content (would churn bytes / error upstream).
    let gpt = convert_messages_openai(&messages, None, "gpt-5.5");
    assert!(assistant_messages(&gpt)[0]
        .get("reasoning_content")
        .is_none());

    // A display-only block (empty signature) is never replayed, even for Kimi.
    let display_only = vec![
        ConversationMessage::user_text("hi"),
        ConversationMessage::assistant(vec![
            ContentBlock::Thinking {
                thinking: "shown only".to_string(),
                signature: String::new(),
            },
            ContentBlock::Text {
                text: "the answer".to_string(),
            },
        ]),
    ];
    let kimi_display = convert_messages_openai(&display_only, None, "kimi-k3");
    assert!(assistant_messages(&kimi_display)[0]
        .get("reasoning_content")
        .is_none());
}

#[test]
fn reasoning_content_replay_keeps_every_retained_tool_exchange() {
    // A long tool turn crosses the former 128k replay budget. Its newest calls
    // must retain their reasoning just like the oldest, without rewriting the
    // already-sent prefix. Overall size is managed by runtime compaction.
    let big = "r".repeat(MAX_REASONING_CHARS_PER_TURN);
    let mut messages = vec![ConversationMessage::user_text("go")];
    let mut prefix = Vec::new();
    for n in 0..6 {
        let mut assistant = reasoning_content_thinking_turn(&big, &format!("answer {n}"));
        assistant.blocks.push(ContentBlock::ToolUse {
            id: format!("call_{n}"),
            name: "read_files".to_string(),
            input: "{}".to_string(),
        });
        messages.push(assistant);
        messages.push(ConversationMessage::tool_result(
            format!("call_{n}"),
            "read_files",
            "verified",
            false,
        ));
        if n == 3 {
            prefix = convert_messages_openai(&messages, None, "deepseek-v4.1-flash");
        }
    }

    for model in ["deepseek-v4.1-flash", "kimi-k3", "mimo-v2.5-pro"] {
        let out = convert_messages_openai(&messages, None, model);
        let asst = assistant_messages(&out);
        assert_eq!(asst.len(), 6);
        for message in asst {
            assert_eq!(message["reasoning_content"], big);
        }
        assert_eq!(out[..prefix.len()], prefix);
    }
}

#[test]
fn reasoning_content_tool_only_history_uses_empty_field_without_inventing_thinking() {
    // Covers a provider response without reasoning and a persisted tool call
    // from another model. Display-only thinking is never repurposed as input.
    let messages = vec![
        ConversationMessage::user_text("continue"),
        ConversationMessage::assistant(vec![
            ContentBlock::Thinking {
                thinking: "display only".to_string(),
                signature: String::new(),
            },
            ContentBlock::ToolUse {
                id: "call_no_thinking".to_string(),
                name: "read_files".to_string(),
                input: "{}".to_string(),
            },
        ]),
        ConversationMessage::tool_result("call_no_thinking", "read_files", "done", false),
    ];
    for model in ["deepseek-v4.1-flash", "kimi-k3", "mimo-v2.5-pro"] {
        let out = convert_messages_openai(&messages, None, model);
        assert_eq!(assistant_messages(&out)[0]["reasoning_content"], "");
        assert_eq!(out[2]["tool_call_id"], "call_no_thinking");
    }
    for model in ["gpt-5.5", "MiniMax-M3"] {
        let out = convert_messages_openai(&messages, None, model);
        assert!(assistant_messages(&out)[0]
            .get("reasoning_content")
            .is_none());
    }
}

#[test]
fn deepseek_tool_reasoning_survives_stream_compaction_and_session_reload() {
    use runtime::{
        CompactionConfig, ConversationRuntime, PermissionMode, PermissionPolicy, Session,
        StaticToolExecutor,
    };

    let reasoning = "保留原始推理。".repeat(6_000);
    let expected_reasoning = reasoning.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut requests = Vec::new();
        for index in 0..3 {
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "missing request {index}"
                        );
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("accept: {error}"),
                }
            };
            // Winsock hands an accepted socket the listener's non-blocking
            // mode; without this a read that runs ahead of the client fails
            // with WouldBlock whenever the machine is busy.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let wire = read_mock_http_request(&mut stream);
            let request: Value =
                serde_json::from_str(wire.split_once("\r\n\r\n").unwrap().1).unwrap();
            let valid = assistant_messages(request["messages"].as_array().unwrap())
                .iter()
                .all(|message| {
                    message.get("tool_calls").is_none() || message["reasoning_content"].is_string()
                });
            requests.push(request);
            if !valid {
                write_mock_http_response(
                    &mut stream,
                    "400 Bad Request",
                    r#"{"error":{"message":"The `reasoning_content` in the thinking mode must be passed back to the API."}}"#,
                );
                break;
            }
            if index == 2 {
                write_mock_sse_success(&mut stream);
                break;
            }
            let mut delta = json!({"tool_calls":[{"index":0,"id":format!("call_{index}"),"function":{"name":"read_files","arguments":"{}"}}]});
            if index == 0 {
                delta["reasoning_content"] = json!(expected_reasoning);
            }
            let chunk = json!({"choices":[{"delta":delta,"finish_reason":"tool_calls"}]});
            let body = format!("data: {chunk}\n\ndata: [DONE]\n\n");
            write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
        requests
    });
    let config = OpenAIExecutorConfig {
        api_key: "test-key".into(),
        base_url: format!("http://{address}/v1"),
    };
    let make_client = || {
        OpenAIRuntimeClient::new(
            config.clone(),
            "deepseek-v4.1-flash".into(),
            true,
            vec![ExecutorToolSpec::new(
                "read_files",
                "Read local evidence",
                json!({"type":"object","properties":{}}),
            )],
            Box::new(crate::NoopStreamObserver),
        )
        .unwrap()
        .with_transport(OpenAiTransport::ChatCompletions)
    };
    let mut session = Session::new();
    session.messages = vec![
        ConversationMessage::user_text("inspect evidence"),
        ConversationMessage::assistant(vec![
            ContentBlock::Thinking {
                thinking: "older reasoning".into(),
                signature: OPENAI_REASONING_CONTENT_SIGNATURE.into(),
            },
            ContentBlock::ToolUse {
                id: "call_archived".into(),
                name: "read_files".into(),
                input: "{}".into(),
            },
        ]),
        ConversationMessage::tool_result("call_archived", "read_files", "older result", false),
    ];
    // Two earlier calls plus the long streamed call and a streamed tool-only
    // call recreate the four retained exchanges in the exported failing turn.
    for index in 0..2 {
        let id = format!("call_earlier_{index}");
        let mut assistant = reasoning_content_thinking_turn("earlier reasoning", "checking");
        assistant.blocks.push(ContentBlock::ToolUse {
            id: id.clone(),
            name: "read_files".into(),
            input: "{}".into(),
        });
        session.messages.push(assistant);
        session.messages.push(ConversationMessage::tool_result(
            id,
            "read_files",
            "verified",
            false,
        ));
    }
    let mut client = make_client();
    for _ in 0..2 {
        let events = client
            .stream(ApiRequest {
                system_prompt: vec![],
                messages: session.messages.clone(),
            })
            .unwrap();
        let mut blocks = Vec::new();
        let mut tool_id = None;
        for event in events {
            match event {
                AssistantEvent::Thinking {
                    thinking,
                    signature,
                } => blocks.push(ContentBlock::Thinking {
                    thinking,
                    signature,
                }),
                AssistantEvent::ToolUse { id, name, input } => {
                    tool_id = Some(id.clone());
                    blocks.push(ContentBlock::ToolUse { id, name, input });
                }
                _ => {}
            }
        }
        session
            .messages
            .push(ConversationMessage::assistant(blocks));
        session.messages.push(ConversationMessage::tool_result(
            tool_id.unwrap(),
            "read_files",
            "verified",
            false,
        ));
    }
    let mut runtime = ConversationRuntime::new(
        session,
        client,
        StaticToolExecutor::new(),
        PermissionPolicy::new(PermissionMode::ReadOnly),
        vec![],
    );
    let compacted = runtime.compact(CompactionConfig::overflow(8));
    assert_eq!(compacted.preserved_message_count, 8);
    assert_eq!(compacted.compacted_session.messages.len(), 9);
    // Exercise the durable session codec and a fresh provider client, as on
    // reload/retry. No tool is executed again to repair the request history.
    let directory = std::env::temp_dir().join(format!(
        "aris-deepseek-reasoning-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    let session_path = directory.join("session.json");
    compacted
        .compacted_session
        .save_to_path(&session_path)
        .unwrap();
    let restored = Session::load_from_path(&session_path).unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    let events = make_client()
        .stream(ApiRequest {
            system_prompt: vec![],
            messages: restored.messages,
        })
        .unwrap();
    assert!(events
        .iter()
        .any(|event| matches!(event, AssistantEvent::TextDelta(text) if text == "ok")));
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let messages = requests[2]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 9);
    let assistants = assistant_messages(messages);
    assert_eq!(assistants.len(), 4);
    assert_eq!(assistants[2]["reasoning_content"], reasoning);
    assert_eq!(assistants[3]["reasoning_content"], "");
    assert_eq!(messages[8]["tool_call_id"], "call_1");
}

#[test]
fn truncate_reasoning_per_turn_caps_at_char_boundary() {
    let oversized = "思".repeat(MAX_REASONING_CHARS_PER_TURN + 5_000);
    let truncated = truncate_reasoning_per_turn(oversized);
    assert_eq!(truncated.chars().count(), MAX_REASONING_CHARS_PER_TURN);
    assert!(truncated.chars().all(|c| c == '思'));
    // Under-cap and empty pass through unchanged.
    assert_eq!(truncate_reasoning_per_turn("short".to_string()), "short");
    assert_eq!(truncate_reasoning_per_turn(String::new()), "");
}

// Real error envelopes captured from a self-hosted new-api gateway on
// 2026-07-18 while probing `/v1/responses` per model. These exact shapes drive
// the runtime fallback, so they are pinned here.
#[test]
fn responses_transport_unsupported_matches_observed_gateway_errors() {
    // MiniMax-M3: gateway has no chat→responses converter for this upstream.
    assert!(responses_transport_unsupported(
        500,
        r#"{"error":{"message":"not implemented (request id: 20260718...)","type":"new_api_error","param":"","code":"convert_request_failed"}}"#
    ));
    // kimi-k3 / mimo-v2.5: upstream 404s the endpoint.
    assert!(responses_transport_unsupported(
        404,
        r#"{"error":{"message":"openai_error","type":"bad_response_status_code","param":"","code":"bad_response_status_code"}}"#
    ));
    // Wrong path shape (double /v1) — also a routing miss.
    assert!(responses_transport_unsupported(
        404,
        r#"{"error":{"message":"Invalid URL (POST /v1/v1/responses)","type":"invalid_request_error"}}"#
    ));
    assert!(responses_transport_unsupported(501, ""));

    // Genuine failures must NOT be mistaken for an unsupported endpoint:
    // falling back would mask them behind a second request.
    assert!(!responses_transport_unsupported(
        401,
        r#"{"error":{"message":"invalid api key","code":"invalid_api_key"}}"#
    ));
    assert!(!responses_transport_unsupported(
        429,
        r#"{"error":{"message":"rate limit exceeded","code":"rate_limit"}}"#
    ));
    assert!(!responses_transport_unsupported(
        400,
        r#"{"error":{"message":"Error from provider (Console): Upstream request failed","code":"invalid_request_error"}}"#
    ));
    assert!(!responses_transport_unsupported(
        500,
        "internal server error"
    ));
    // A 200 never reaches this classifier, but it must not claim unsupported.
    assert!(!responses_transport_unsupported(200, ""));
}

#[test]
fn transport_preference_overrides_and_learned_fallback() {
    assert!(
        resolve_transport(
            OpenAiTransport::Auto,
            "https://api.openai.com/v1",
            "gpt-6-astra",
            true,
        )
        .0,
        "gpt-6-astra tool turns default to the Responses API"
    );

    // Explicit preference wins over the Auto heuristic in both directions.
    assert!(
        resolve_transport(
            OpenAiTransport::Responses,
            "https://gateway.example/v1",
            "MiniMax-M3",
            true,
        )
        .0
    );
    assert!(
        !resolve_transport(
            OpenAiTransport::ChatCompletions,
            "https://api.openai.com/v1",
            "gpt-5.6-terra",
            true,
        )
        .0
    );

    // A learned "this server/model cannot serve /v1/responses" fact overrides
    // even an explicit preference, so one failed request per process is the
    // worst case rather than one per turn.
    let base = "https://learned-fallback.example/v1";
    assert!(resolve_transport(OpenAiTransport::Responses, base, "gpt-5.6-terra", true).0);
    mark_responses_unsupported(base, "gpt-5.6-terra");
    let (use_responses, reason) =
        resolve_transport(OpenAiTransport::Responses, base, "gpt-5.6-terra", true);
    assert!(!use_responses);
    assert_eq!(reason, TransportReason::LearnedResponsesUnsupported);
    // Scoped to the (server, model) pair — a sibling model is unaffected.
    assert!(resolve_transport(OpenAiTransport::Responses, base, "gpt-5.6-luna", true).0);

    // Symmetric reverse fact: a chat pair told to use responses starts there.
    let reverse = "https://requires-responses.example/v1";
    assert!(
        !resolve_transport(OpenAiTransport::ChatCompletions, reverse, "gpt-5.5", true).0,
        "configured chat before learning"
    );
    mark_chat_requires_responses(reverse, "gpt-5.5");
    let (use_responses, reason) =
        resolve_transport(OpenAiTransport::ChatCompletions, reverse, "gpt-5.5", true);
    assert!(use_responses, "reverse fact overrides configured chat");
    assert_eq!(reason, TransportReason::LearnedRequiresResponses);
}

#[test]
fn chat_requires_responses_transport_matches_official_openai_gate() {
    // The official OpenAI 400 a gateway forwards verbatim.
    assert!(chat_requires_responses_transport(
        400,
        "Function tools with reasoning_effort are not supported on gpt-5.5 with /v1/chat/completions, please use /v1/responses instead."
    ));
    // Variant without the literal path but the same verdict.
    assert!(chat_requires_responses_transport(
        400,
        r#"{"error":{"message":"reasoning_effort is not supported here; use responses"}}"#
    ));
    // Unrelated 400s and non-400 statuses must not flip transport.
    assert!(!chat_requires_responses_transport(
        400,
        r#"{"error":{"message":"invalid api key"}}"#
    ));
    assert!(!chat_requires_responses_transport(
        429,
        "please use /v1/responses"
    ));
}

#[test]
fn transport_config_values_round_trip() {
    for (raw, expected) in [
        ("responses", OpenAiTransport::Responses),
        ("chat_completions", OpenAiTransport::ChatCompletions),
        ("chat-completions", OpenAiTransport::ChatCompletions),
        ("chat", OpenAiTransport::ChatCompletions),
        ("  Responses  ", OpenAiTransport::Responses),
        ("auto", OpenAiTransport::Auto),
        // Unknown/garbage must degrade to Auto, never wedge a provider onto an
        // endpoint it does not serve.
        ("", OpenAiTransport::Auto),
        ("nonsense", OpenAiTransport::Auto),
    ] {
        assert_eq!(
            OpenAiTransport::from_config_value(raw),
            expected,
            "raw={raw:?}"
        );
    }
    assert_eq!(OpenAiTransport::default(), OpenAiTransport::Auto);
    assert_eq!(
        OpenAiTransport::from_config_value(OpenAiTransport::Responses.as_config_value()),
        OpenAiTransport::Responses
    );
}

// `TokenUsage::prompt_tokens()` (input + creation + read) drives the
// auto-compaction budget, so cache buckets must never sum above the prompt the
// provider actually reported. Gateways disagree on whether `cache_write_tokens`
// is disjoint from `cached_tokens`; the normalizer must survive either reading.
#[test]
fn openai_usage_never_inflates_prompt_occupancy_via_cache_write() {
    // Disjoint (documented) shape: buckets partition the prompt exactly.
    let usage = token_usage_from_openai_usage(&json!({
        "input_tokens": 1_000,
        "output_tokens": 50,
        "input_tokens_details": { "cached_tokens": 600, "cache_write_tokens": 100 }
    }));
    assert_eq!(usage.input_tokens, 300);
    assert_eq!(usage.cache_creation_input_tokens, 100);
    assert_eq!(usage.cache_read_input_tokens, 600);
    assert_eq!(usage.prompt_tokens(), 1_000);

    // Overlapping shape: a gateway reports the whole cached prefix in both
    // fields. Unclamped this would report 1900 tokens of occupancy for a 1000
    // token prompt and force a premature compaction.
    let usage = token_usage_from_openai_usage(&json!({
        "input_tokens": 1_000,
        "output_tokens": 50,
        "input_tokens_details": { "cached_tokens": 950, "cache_write_tokens": 950 }
    }));
    assert_eq!(usage.prompt_tokens(), 1_000);
    assert_eq!(usage.cache_read_input_tokens, 950);
    assert_eq!(usage.cache_creation_input_tokens, 50);
    assert_eq!(usage.input_tokens, 0);

    // Chat completions has no write counter at all — unchanged behaviour.
    let usage = token_usage_from_openai_usage(&json!({
        "prompt_tokens": 500,
        "completion_tokens": 10,
        "prompt_tokens_details": { "cached_tokens": 400 }
    }));
    assert_eq!(usage.input_tokens, 100);
    assert_eq!(usage.cache_creation_input_tokens, 0);
    assert_eq!(usage.cache_read_input_tokens, 400);
    assert_eq!(usage.prompt_tokens(), 500);
}

// Models without a Responses endpoint must keep the exact chat/completions
// request they had before the transport work: same endpoint, no reasoning
// fields, no Responses-only keys. MiniMax-M3 carries the bulk of real traffic,
// so its request shape is pinned here.
#[test]
fn non_responses_models_keep_their_original_chat_request() {
    for model in ["MiniMax-M3", "kimi-k3", "mimo-v2.5-pro"] {
        // Stays on chat/completions under Auto, on any gateway.
        assert!(
            !uses_openai_responses_api("http://gateway.local/v1", model, true),
            "{model} must not be routed to /v1/responses"
        );
        assert!(
            !resolve_transport(
                OpenAiTransport::Auto,
                "http://gateway.local/v1",
                model,
                true
            )
            .0,
            "{model} must resolve to chat/completions"
        );
    }

    let spec = ExecutorToolSpec::new("bash", "Run", json!({ "type": "object" }));
    let body = build_chat_completions_body(
        "MiniMax-M3",
        vec![json!({ "role": "user", "content": "hi" })],
        std::slice::from_ref(&spec),
        true,
        chat_reasoning_effort_for("MiniMax-M3", "http://gateway.local/v1", true, "high"),
    );

    assert_eq!(body["model"], "MiniMax-M3");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["tool_choice"], "auto");
    assert_eq!(body["tools"][0]["function"]["name"], "bash");
    // No reasoning_effort (the model does not accept it) and none of the
    // Responses-only keys leak into the chat body.
    for absent in [
        "reasoning_effort",
        "reasoning",
        "prompt_cache_key",
        "instructions",
        "input",
        "store",
        "include",
    ] {
        assert!(
            body.get(absent).is_none(),
            "chat body must not carry `{absent}`"
        );
    }

    // Usage accounting is also untouched: these gateways report no
    // `cache_write_tokens`, so the cache_creation bucket stays empty and fresh
    // input is still `prompt - cached`.
    let usage = token_usage_from_openai_usage(&json!({
        "prompt_tokens": 195_916,
        "completion_tokens": 98,
        "prompt_tokens_details": { "cached_tokens": 194_048 }
    }));
    assert_eq!(usage.input_tokens, 1_868);
    assert_eq!(usage.cache_read_input_tokens, 194_048);
    assert_eq!(usage.cache_creation_input_tokens, 0);
    assert_eq!(usage.prompt_tokens(), 195_916);
}

/// A gateway that attaches `"usage": null` to every delta chunk used to
/// manufacture one all-zero usage event per chunk: 47,535 of them in a single
/// measured session, 94% of every event the stream produced and half the wire
/// log by volume. Repeats of the same real totals are dropped for the same
/// reason.
#[test]
fn null_and_repeated_usage_frames_do_not_flood_the_event_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    let address = listener.local_addr().expect("mock gateway address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("request");
        let _request = read_mock_http_request(&mut stream);
        let real = "{\"prompt_tokens\":100,\"completion_tokens\":7}";
        let mut sse = String::new();
        // 20 content chunks, each carrying the gateway's null usage.
        for _ in 0..20 {
            sse.push_str(
                "data: {\"usage\":null,\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n",
            );
        }
        // The real totals, then the same totals repeated on the terminal chunk.
        sse.push_str(&format!(
            "data: {{\"usage\":{real},\"choices\":[{{\"delta\":{{\"content\":\"!\"}}}}]}}\n\n"
        ));
        sse.push_str(&format!(
            "data: {{\"usage\":{real},\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n"
        ));
        sse.push_str("data: [DONE]\n\n");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{sse}",
            sse.len(),
        )
        .expect("write SSE");
    });

    let mut client = OpenAIRuntimeClient::new(
        OpenAIExecutorConfig {
            api_key: "test-key".to_string(),
            base_url: format!("http://{address}/v1"),
        },
        "usage-flood-model".to_string(),
        false,
        Vec::new(),
        Box::new(crate::NoopStreamObserver),
    )
    .expect("OpenAI client")
    .with_transport(OpenAiTransport::ChatCompletions);

    let events = client
        .stream(ApiRequest {
            system_prompt: Vec::new(),
            messages: vec![ConversationMessage::user_text("hello")],
        })
        .expect("stream");

    let usage_events = events
        .iter()
        .filter_map(|event| match event {
            AssistantEvent::Usage(usage) => Some(*usage),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        usage_events.len(),
        1,
        "one reported reading, not one per chunk: {usage_events:?}"
    );
    assert_eq!(usage_events[0].input_tokens, 100);
    assert_eq!(usage_events[0].output_tokens, 7);
    server.join().expect("mock gateway thread");
}

/// Mock gateway that accepts every request, optionally writes `prelude`
/// (status line + headers), then holds the connection open without sending
/// anything else — a relay still waiting on a long-reasoning model. Returns
/// how many requests reached it once `stop` is set.
fn spawn_silent_gateway(
    prelude: Option<&'static str>,
) -> (
    String,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread::JoinHandle<usize>,
) {
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    listener
        .set_nonblocking(true)
        .expect("non-blocking mock listener");
    let address = listener.local_addr().expect("mock gateway address");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_flag = std::sync::Arc::clone(&stop);
    let server = thread::spawn(move || {
        let mut held = Vec::new();
        while !stop_flag.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).expect("blocking mock stream");
                    read_mock_http_request(&mut stream);
                    if let Some(prelude) = prelude {
                        stream
                            .write_all(prelude.as_bytes())
                            .expect("write mock prelude");
                        stream.flush().expect("flush mock prelude");
                    }
                    held.push(stream);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("mock gateway accept failed: {error}"),
            }
        }
        held.len()
    });
    (format!("http://{address}/v1"), stop, server)
}

fn silent_gateway_client(
    base_url: String,
    model: &str,
    observer: Box<dyn StreamObserver>,
    wait_policy: api::StreamWaitPolicy,
) -> OpenAIRuntimeClient {
    OpenAIRuntimeClient::new(
        OpenAIExecutorConfig {
            api_key: "test-key".to_string(),
            base_url,
        },
        model.to_string(),
        false,
        Vec::new(),
        observer,
    )
    .expect("OpenAI client")
    .with_transport(OpenAiTransport::ChatCompletions)
    .with_wait_policy(wait_policy)
}

fn hello_request() -> ApiRequest {
    ApiRequest {
        system_prompt: Vec::new(),
        messages: vec![ConversationMessage::user_text("hello")],
    }
}

/// Regression: a gateway that holds headers until the model's first event
/// (NewAPI → Sub2API → OpenAI under max reasoning) was abandoned at 120s and
/// re-sent up to 4 times — ~8 minutes of silence and 4 billed requests.
#[test]
fn post_send_header_timeout_is_resent_at_most_once() {
    let (base_url, stop, server) = spawn_silent_gateway(None);
    let mut client = silent_gateway_client(
        base_url,
        "silent-header-model",
        Box::new(crate::NoopStreamObserver),
        api::StreamWaitPolicy {
            response_header_timeout: Some(Duration::from_millis(300)),
            stream_idle_timeout: Some(Duration::from_secs(30)),
            request_max_duration: None,
        },
    );
    let error = client
        .stream(hello_request())
        .expect_err("a gateway that never answers must fail");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let requests = server.join().expect("mock gateway thread");

    assert_eq!(requests, 1 + api::MAX_TIMEOUT_RESENDS as usize);
    let message = error.to_string();
    assert!(message.contains("no response headers within"), "{message}");
    assert!(message.contains("Not re-sending again"), "{message}");
}

/// Regression: an idle timeout before any output used to end the turn with a
/// fake `stream_error_after_partial_output`, which the runtime answered with
/// an automatic continuation request — another hidden resend.
#[test]
fn idle_timeout_before_output_fails_visibly_after_one_resend() {
    let (base_url, stop, server) = spawn_silent_gateway(Some(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n",
    ));
    let mut client = silent_gateway_client(
        base_url,
        "silent-stream-model",
        Box::new(crate::NoopStreamObserver),
        api::StreamWaitPolicy {
            response_header_timeout: Some(Duration::from_secs(30)),
            stream_idle_timeout: Some(Duration::from_millis(300)),
            request_max_duration: None,
        },
    );
    let error = client
        .stream(hello_request())
        .expect_err("no output at all must surface as an error, not a continuation");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let requests = server.join().expect("mock gateway thread");

    assert_eq!(requests, 1 + api::MAX_TIMEOUT_RESENDS as usize);
    let message = error.to_string();
    assert!(message.contains("produced no output"), "{message}");
    assert!(message.contains("Not re-sending again"), "{message}");
}

/// Regression: desktop Stop only flips the observer's cancel flag, which the
/// send phase never checked — Stop did nothing while waiting for headers.
#[test]
fn stop_interrupts_the_response_header_wait() {
    struct CancelAfter(std::time::Instant);
    impl StreamObserver for CancelAfter {
        fn is_cancelled(&self) -> bool {
            std::time::Instant::now() >= self.0
        }
    }

    let (base_url, stop, server) = spawn_silent_gateway(None);
    let mut client = silent_gateway_client(
        base_url,
        "stop-during-header-wait-model",
        Box::new(CancelAfter(
            std::time::Instant::now() + Duration::from_millis(300),
        )),
        api::StreamWaitPolicy {
            response_header_timeout: Some(Duration::from_secs(60)),
            stream_idle_timeout: Some(Duration::from_secs(60)),
            request_max_duration: None,
        },
    );
    let started = std::time::Instant::now();
    let error = client
        .stream(hello_request())
        .expect_err("Stop must end the wait");
    let elapsed = started.elapsed();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let requests = server.join().expect("mock gateway thread");

    assert!(error.to_string().contains("interrupted by user"), "{error}");
    assert!(elapsed < Duration::from_secs(10), "took {elapsed:?}");
    assert_eq!(requests, 1);
}

/// Mock gateway that answers every request with stream headers, writes
/// `prelude` once, and then writes only `frame` every 50ms: a relay that keeps
/// the connection alive while the model upstream stays quiet. Returns the
/// number of requests it accepted once `stop` is set.
fn spawn_keepalive_gateway(
    prelude: &'static str,
    frame: &'static str,
) -> (
    String,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread::JoinHandle<usize>,
) {
    use std::sync::atomic::{AtomicBool, Ordering};

    fn write_chunk(stream: &mut std::net::TcpStream, data: &str) -> std::io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        stream.write_all(format!("{:x}\r\n{data}\r\n", data.len()).as_bytes())?;
        stream.flush()
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind keep-alive gateway");
    listener
        .set_nonblocking(true)
        .expect("non-blocking keep-alive listener");
    let address = listener.local_addr().expect("keep-alive gateway address");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_flag = std::sync::Arc::clone(&stop);
    let server = thread::spawn(move || {
        let mut held: Vec<std::net::TcpStream> = Vec::new();
        let mut accepted = 0;
        while !stop_flag.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).expect("blocking keep-alive stream");
                    read_mock_http_request(&mut stream);
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n",
                        )
                        .expect("write keep-alive headers");
                    write_chunk(&mut stream, prelude).expect("write keep-alive prelude");
                    accepted += 1;
                    held.push(stream);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => panic!("keep-alive gateway accept failed: {error}"),
            }
            // A connection the client abandoned stops accepting writes.
            held.retain_mut(|stream| write_chunk(stream, frame).is_ok());
            thread::sleep(Duration::from_millis(50));
        }
        accepted
    });
    (format!("http://{address}/v1"), stop, server)
}

/// Run one streaming request against `base_url` on a worker thread, giving up
/// after `limit`. `None` means the client was still waiting.
fn stream_within(
    base_url: String,
    transport: OpenAiTransport,
    wait_policy: api::StreamWaitPolicy,
    limit: Duration,
) -> Option<Result<Vec<AssistantEvent>, String>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut client = silent_gateway_client(
            base_url,
            "keepalive-model",
            Box::new(crate::NoopStreamObserver),
            wait_policy,
        )
        .with_transport(transport);
        let result = client.stream(hello_request());
        let _ = sender.send(result.map_err(|error| error.to_string()));
    });
    receiver.recv_timeout(limit).ok()
}

const KEEPALIVE_TEST_POLICY: api::StreamWaitPolicy = api::StreamWaitPolicy {
    response_header_timeout: Some(Duration::from_millis(800)),
    stream_idle_timeout: Some(Duration::from_millis(300)),
    request_max_duration: None,
};

/// Regression for "等待模型响应 · 23:20" with no error: the idle limit was
/// measured per HTTP body chunk, so bytes that carry no output (SSE comment
/// pings, empty deltas, `response.in_progress`) restarted it, and a relay that
/// pinged while the upstream never answered kept the turn waiting forever.
/// Now the first output must arrive within the time-to-first-output budget,
/// then the request is re-sent once and fails with an explanation.
#[test]
fn keepalive_frames_without_output_still_hit_the_output_deadline() {
    let mut still_waiting = Vec::new();
    for (transport, frame) in [
        (OpenAiTransport::ChatCompletions, ": keep-alive\n\n"),
        (
            OpenAiTransport::ChatCompletions,
            "data: {\"choices\":[{\"index\":0,\"delta\":{}}]}\n\n",
        ),
        (
            OpenAiTransport::Responses,
            "data: {\"type\":\"response.in_progress\"}\n\n",
        ),
    ] {
        let (base_url, stop, server) = spawn_keepalive_gateway("", frame);
        // 800ms to first output, re-sent once: ~1.6s. Anything near the limit
        // means the deadline never fired.
        let outcome = stream_within(base_url, transport, KEEPALIVE_TEST_POLICY, Duration::from_secs(8));
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let requests = server.join().expect("keep-alive gateway thread");
        let Some(result) = outcome else {
            still_waiting.push(format!("{transport:?} {frame:?} ({requests} request(s) sent)"));
            continue;
        };
        let error = result.expect_err("a stream that never produces output must fail");
        assert!(error.contains("kept the connection alive"), "{error}");
        assert!(error.contains("Not re-sending again"), "{error}");
        assert_eq!(requests, 1 + api::MAX_TIMEOUT_RESENDS as usize, "{frame:?}");
    }
    assert!(
        still_waiting.is_empty(),
        "still waiting after 8s; output-free chunks extended the wait: {still_waiting:?}"
    );
}

/// After output started, keep-alives may not stretch the gap to the next
/// output either. Partial output is kept (never re-sent, which would repeat
/// it) and ends as a recoverable partial stop.
#[test]
fn keepalive_frames_after_output_end_the_stream_with_partial_output() {
    let (base_url, stop, server) = spawn_keepalive_gateway(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n",
        ": keep-alive\n\n",
    );
    let outcome = stream_within(
        base_url,
        OpenAiTransport::ChatCompletions,
        KEEPALIVE_TEST_POLICY,
        Duration::from_secs(8),
    );
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let requests = server.join().expect("keep-alive gateway thread");

    let events = outcome
        .expect("keep-alives after output must not extend the wait")
        .expect("partial output is kept");
    assert_eq!(requests, 1, "partial output must never be re-sent");
    assert!(events
        .iter()
        .any(|event| matches!(event, AssistantEvent::TextDelta(text) if text == "partial")));
    assert!(events.iter().any(|event| matches!(
        event,
        AssistantEvent::StopReason(reason) if reason == "stream_error_after_partial_output"
    )));
}

/// A finished answer whose gateway keeps the connection open with pings is
/// complete. It must not be reported as a partial stop, which would make the
/// runtime ask the model to continue an answer it already finished.
#[test]
fn keepalive_after_finish_reason_completes_the_answer() {
    let (base_url, stop, server) = spawn_keepalive_gateway(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\n",
        ": keep-alive\n\n",
    );
    let outcome = stream_within(
        base_url,
        OpenAiTransport::ChatCompletions,
        KEEPALIVE_TEST_POLICY,
        Duration::from_secs(8),
    );
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    server.join().expect("keep-alive gateway thread");

    let events = outcome
        .expect("a finished answer must not wait on the gateway's pings")
        .expect("finished answer");
    assert!(events
        .iter()
        .any(|event| matches!(event, AssistantEvent::StopReason(reason) if reason == "stop")));
    assert!(!events.iter().any(|event| matches!(
        event,
        AssistantEvent::StopReason(reason) if reason == "stream_error_after_partial_output"
    )));
}

/// A healthy stream that keeps producing output may run far past the
/// time-to-first-output budget: output resets the clock.
#[test]
fn steady_output_outlasts_the_first_output_budget() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind steady gateway");
    let address = listener.local_addr().expect("steady gateway address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept steady request");
        read_mock_http_request(&mut stream);
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n",
            )
            .expect("write steady headers");
        let mut write = |data: &str| {
            stream
                .write_all(format!("{:x}\r\n{data}\r\n", data.len()).as_bytes())
                .and_then(|()| stream.flush())
                .expect("write steady chunk");
        };
        // 10 outputs 200ms apart: 2s total, well past the 800ms budget.
        for index in 0..10 {
            write(&format!(
                "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{index}\"}}}}]}}\n\n"
            ));
            write(": keep-alive\n\n");
            thread::sleep(Duration::from_millis(200));
        }
        write("data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
        stream.write_all(b"0\r\n\r\n").expect("end steady stream");
    });
    let outcome = stream_within(
        format!("http://{address}/v1"),
        OpenAiTransport::ChatCompletions,
        KEEPALIVE_TEST_POLICY,
        Duration::from_secs(10),
    );
    server.join().expect("steady gateway thread");

    let events = outcome.expect("steady stream finishes").expect("steady stream succeeds");
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            AssistantEvent::TextDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "0123456789");
}

/// The total request limit ends a stream that never stops trickling output.
/// What streamed is kept as a partial answer and never re-sent.
#[test]
fn request_limit_ends_an_endless_stream_and_keeps_its_output() {
    let (base_url, stop, server) = spawn_keepalive_gateway(
        "",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"x\"}}]}\n\n",
    );
    let policy = api::StreamWaitPolicy {
        request_max_duration: Some(Duration::from_millis(1_500)),
        ..KEEPALIVE_TEST_POLICY
    };
    let outcome = stream_within(base_url, OpenAiTransport::ChatCompletions, policy, Duration::from_secs(8));
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let requests = server.join().expect("endless gateway thread");

    let events = outcome
        .expect("the total limit must end an endless stream")
        .expect("streamed output is kept");
    assert_eq!(requests, 1, "partial output must never be re-sent");
    assert!(events
        .iter()
        .any(|event| matches!(event, AssistantEvent::TextDelta(text) if text.starts_with('x'))));
    assert!(events.iter().any(|event| matches!(
        event,
        AssistantEvent::StopReason(reason) if reason == "stream_error_after_partial_output"
    )));
}

/// Each wait inside a request has its own limit, but 5xx answers have their
/// own retry budget, so slow failures used to stack: four attempts that each
/// took minutes. The total limit bounds the sum.
#[test]
fn request_limit_bounds_stacked_server_error_retries() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind 503 gateway");
    listener.set_nonblocking(true).expect("non-blocking 503 listener");
    let address = listener.local_addr().expect("503 gateway address");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_flag = std::sync::Arc::clone(&stop);
    let server = thread::spawn(move || {
        let mut requests = 0;
        while !stop_flag.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).expect("blocking 503 stream");
                    read_mock_http_request(&mut stream);
                    requests += 1;
                    // A gateway that gives up on its upstream slowly.
                    thread::sleep(Duration::from_secs(1));
                    let _ = write!(
                        stream,
                        "HTTP/1.1 503 Service Unavailable\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}"
                    );
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("503 gateway accept failed: {error}"),
            }
        }
        requests
    });
    let policy = api::StreamWaitPolicy {
        response_header_timeout: Some(Duration::from_secs(5)),
        stream_idle_timeout: Some(Duration::from_secs(5)),
        request_max_duration: Some(Duration::from_millis(1_500)),
    };
    let started = std::time::Instant::now();
    // Without the total limit: 4 attempts of 1s plus 1s + 2s + 4s backoff.
    let outcome = stream_within(
        format!("http://{address}/v1"),
        OpenAiTransport::ChatCompletions,
        policy,
        Duration::from_secs(10),
    );
    let elapsed = started.elapsed();
    stop.store(true, Ordering::SeqCst);
    let requests = server.join().expect("503 gateway thread");

    let error = outcome
        .expect("the total limit must end stacked retries")
        .expect_err("a gateway that only fails must fail the request");
    assert!(error.contains("total time limit"), "{error}");
    assert!(elapsed < Duration::from_secs(6), "took {elapsed:?}");
    assert!(requests < 4, "{requests} requests");
}

#[test]
fn artifact_accepts_late_headers_with_one_streamed_submission() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let wire = read_mock_http_request(&mut stream);
        thread::sleep(Duration::from_millis(200));
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"<svg/>\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
        drop(stream);
        listener.set_nonblocking(true).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(listener.accept().is_err(), "late response must not cause another submission");
        wire
    });
    let mut client = silent_gateway_client(
        format!("http://{address}/v1"), "deepseek-v4.1-flash", Box::new(crate::NoopStreamObserver),
        api::StreamWaitPolicy { response_header_timeout: Some(Duration::from_millis(50)), stream_idle_timeout: Some(Duration::from_secs(2)), request_max_duration: None },
    ).with_single_request_limit(None);
    assert_eq!(client.wait_policy, api::StreamWaitPolicy::single_request_from_env());
    client = client.with_wait_policy(api::StreamWaitPolicy {
        response_header_timeout: Some(Duration::from_secs(2)), stream_idle_timeout: Some(Duration::from_secs(2)),
        request_max_duration: None,
    });
    let events = client.stream(hello_request()).unwrap();
    assert!(events.iter().any(|event| matches!(event, AssistantEvent::TextDelta(text) if text == "<svg/>")));
    let wire = server.join().unwrap();
    let body: Value = serde_json::from_str(wire.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["stream"], true);
    // DeepSeek V4 only switches thinking on or off; "low" narrows to "on",
    // which leaves the provider default and sends no reasoning field.
    assert!(body.get("reasoning_effort").is_none(), "{body}");
    assert!(body.get("thinking").is_none(), "{body}");
    assert!(body.get("max_tokens").is_none());
}

#[test]
fn artifact_header_and_idle_timeouts_never_resend() {
    for prelude in [None, Some("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n")] {
        let (base_url, stop, server) = spawn_silent_gateway(prelude);
        let mut client = silent_gateway_client(
            base_url, "silent-artifact", Box::new(crate::NoopStreamObserver), api::StreamWaitPolicy::from_env(),
        ).with_single_request_limit(None).with_wait_policy(api::StreamWaitPolicy {
            response_header_timeout: Some(Duration::from_millis(200)), stream_idle_timeout: Some(Duration::from_millis(200)),
            request_max_duration: None,
        });
        let error = client.stream(hello_request()).unwrap_err();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(server.join().unwrap(), 1);
        assert!(error.to_string().contains(if prelude.is_some() { "produced no output" } else { "no response headers" }), "{error}");
    }
}

#[test]
fn artifact_long_header_wait_can_still_be_cancelled_without_resending() {
    struct CancelAfter(std::time::Instant);
    impl StreamObserver for CancelAfter {
        fn is_cancelled(&self) -> bool { std::time::Instant::now() >= self.0 }
    }
    let (base_url, stop, server) = spawn_silent_gateway(None);
    let mut client = silent_gateway_client(
        base_url, "cancel-artifact", Box::new(CancelAfter(std::time::Instant::now() + Duration::from_millis(300))),
        api::StreamWaitPolicy::from_env(),
    ).with_single_request_limit(None);
    let started = std::time::Instant::now();
    let error = client.stream(hello_request()).unwrap_err();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(server.join().unwrap(), 1);
    assert!(error.to_string().contains("interrupted by user"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// One tool step that returned a screenshot next to a plain text result.
fn tool_image_turn() -> Vec<ConversationMessage> {
    vec![
        ConversationMessage::user_text("what does the chart show?"),
        ConversationMessage::assistant(vec![
            ContentBlock::ToolUse {
                id: "call-shot".into(),
                name: "read_file".into(),
                input: r#"{"path":"chart.png"}"#.into(),
            },
            ContentBlock::ToolUse {
                id: "call-list".into(),
                name: "bash".into(),
                input: r#"{"command":"ls"}"#.into(),
            },
        ]),
        ConversationMessage {
            role: MessageRole::Tool,
            blocks: vec![
                ContentBlock::ToolResult {
                    tool_use_id: "call-shot".into(),
                    tool_name: "read_file".into(),
                    output: "Read `chart.png` as an image (image/png, 5 bytes). The image content is attached to this turn as an image block.".into(),
                    is_error: false,
                },
                ContentBlock::Image {
                    media_type: "image/png".into(),
                    data: "aW1hZ2U=".into(),
                },
                ContentBlock::ToolResult {
                    tool_use_id: "call-list".into(),
                    tool_name: "bash".into(),
                    output: "chart.png".into(),
                    is_error: false,
                },
            ],
            usage: None,
        },
    ]
}

fn item_kind(item: &Value) -> &str {
    item.get("type")
        .or_else(|| item.get("role"))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

#[test]
fn chat_completions_replays_tool_images_after_every_tool_result() {
    let result = convert_messages_openai(&tool_image_turn(), None, "gpt-5.6-sol");

    // The image may not split the tool results: every `tool` message has to
    // follow the assistant's tool_calls directly.
    let kinds = result.iter().map(item_kind).collect::<Vec<_>>();
    assert_eq!(kinds, ["user", "assistant", "tool", "tool", "user"]);
    let content = result[4]["content"].as_array().expect("image message parts");
    assert_eq!(content[0]["type"], "text");
    assert_eq!(content[1]["text"], "Image from `read_file`:");
    assert_eq!(content[2]["type"], "image_url");
    assert_eq!(content[2]["image_url"]["url"], "data:image/png;base64,aW1hZ2U=");
}

#[test]
fn responses_replays_tool_images_after_every_function_call_output() {
    let result = convert_messages_responses(&tool_image_turn(), "gpt-5.6-sol");

    let kinds = result.iter().map(item_kind).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [
            "user",
            "function_call",
            "function_call",
            "function_call_output",
            "function_call_output",
            "user",
        ]
    );
    let content = result[5]["content"].as_array().expect("image message parts");
    assert_eq!(content[0]["type"], "input_text");
    assert_eq!(content[1]["text"], "Image from `read_file`:");
    assert_eq!(content[2]["type"], "input_image");
    assert_eq!(content[2]["image_url"], "data:image/png;base64,aW1hZ2U=");
}

#[test]
fn tool_images_wait_until_every_pending_call_is_answered() {
    let mut messages = tool_image_turn();
    // Interrupted after the screenshot: the second call never got a result.
    messages
        .last_mut()
        .expect("tool message")
        .blocks
        .truncate(2);
    messages.push(ConversationMessage::user_text("continue"));

    let result = convert_messages_openai(&messages, None, "gpt-5.6-sol");

    let kinds = result.iter().map(item_kind).collect::<Vec<_>>();
    assert_eq!(kinds, ["user", "assistant", "tool", "tool", "user", "user"]);
    assert!(result[3]["content"]
        .as_str()
        .is_some_and(|text| text.contains("Tool execution stopped")));
    assert_eq!(result[4]["content"][2]["type"], "image_url");
    assert_eq!(result[5]["content"], "continue");
}

#[test]
fn image_input_rejection_separates_text_only_models_from_bad_images() {
    // A model that takes no images: resend without them, and remember it.
    for body in [
        r#"{"error":{"message":"Failed to deserialize the JSON body into the target type: messages[3]: unknown variant `image_url`, expected `text` at line 1 column 912","type":"invalid_request_error"}}"#,
        r#"{"error":{"message":"Invalid content type. image_url is only supported by certain models.","type":"invalid_request_error"}}"#,
        r#"{"object":"error","message":"qwen3-coder is not a multimodal model","type":"BadRequestError"}"#,
        r#"{"error":{"message":"This model does not support image input."}}"#,
        r#"{"error":{"message":"messages.content.type is invalid, allowed values: [\"text\"]"}}"#,
    ] {
        assert!(is_image_input_rejected(body), "{body}");
        assert!(is_image_input_unsupported(body), "{body}");
    }
    // One unusable image on a vision model: resend this request only.
    for body in [
        r#"{"error":{"message":"Invalid image: failed to decode base64 data"}}"#,
        r#"{"error":{"message":"Unsupported image format image/tiff"}}"#,
    ] {
        assert!(is_image_input_rejected(body), "{body}");
        assert!(!is_image_input_unsupported(body), "{body}");
    }
    // Not about images, or an overflow the conversation loop must compact for.
    for body in [
        r#"{"error":{"message":"Unsupported parameter: 'reasoning_effort'"}}"#,
        "messages.content.type is invalid, allowed values: ['text', 'audio']",
        "response_format.type is invalid, allowed values: ['text']",
        "context_length_exceeded: messages.content.type is invalid, allowed values: ['text']",
        r#"{"error":{"message":"This model's maximum context length is 128000 tokens; the request is too large (including images).","code":"context_length_exceeded"}}"#,
        "",
    ] {
        assert!(!is_image_input_rejected(body), "{body}");
    }
}

#[test]
fn stripping_images_leaves_a_note_in_both_request_shapes() {
    let mut body = json!({
        "messages": [
            { "role": "user", "content": "plain text stays a string" },
            { "role": "user", "content": [
                { "type": "text", "text": "look" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,AA==" } },
            ] },
        ],
        "input": [
            { "role": "user", "content": [
                { "type": "input_image", "detail": "auto", "image_url": "data:image/png;base64,AA==" },
            ] },
        ],
    });

    assert!(strip_image_parts_from_body(&mut body));
    assert_eq!(
        body["messages"][1]["content"][1],
        json!({ "type": "text", "text": OMITTED_IMAGE_NOTE })
    );
    assert_eq!(body["messages"][1]["content"][0]["text"], "look");
    assert_eq!(
        body["input"][0]["content"][0],
        json!({ "type": "input_text", "text": OMITTED_IMAGE_NOTE })
    );
    assert!(!body.to_string().contains("base64"));
    assert!(!strip_image_parts_from_body(&mut body), "nothing left to strip");
}

/// Serve one image rejection, then two successes. Returns the raw requests:
/// the rejected one, then the resend and a later request from a fresh client
/// for the same endpoint and model.
fn run_image_rejection_gateway(model: &str, rejection: &'static str) -> (String, Vec<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    let address = listener.local_addr().expect("mock gateway address");
    let server = thread::spawn(move || {
        let (mut first, _) = listener.accept().expect("first request");
        let first_request = read_mock_http_request(&mut first);
        write_mock_http_response(&mut first, "400 Bad Request", rejection);
        let mut later = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().expect("later request");
            later.push(read_mock_http_request(&mut stream));
            write_mock_sse_success(&mut stream);
        }
        (first_request, later)
    });

    let base_url = format!("http://{address}/v1");
    let new_client = || {
        OpenAIRuntimeClient::new(
            OpenAIExecutorConfig {
                api_key: "test-key".to_string(),
                base_url: base_url.clone(),
            },
            model.to_string(),
            false,
            Vec::new(),
            Box::new(crate::NoopStreamObserver),
        )
        .expect("OpenAI client")
        .with_transport(OpenAiTransport::ChatCompletions)
    };
    let request = || ApiRequest {
        system_prompt: Vec::new(),
        messages: tool_image_turn(),
    };
    let events = new_client()
        .stream(request())
        .expect("the image-free resend should succeed");
    assert!(events
        .iter()
        .any(|event| matches!(event, AssistantEvent::TextDelta(text) if text == "ok")));
    new_client()
        .stream(request())
        .expect("a later request should succeed");
    server.join().expect("mock gateway thread")
}

#[test]
fn text_only_endpoint_gets_tool_images_as_notes_for_the_rest_of_the_process() {
    let (rejected, later) = run_image_rejection_gateway(
        "text-only-image-fallback-model",
        r#"{"error":{"message":"Failed to deserialize the JSON body into the target type: messages[4]: unknown variant `image_url`, expected `text`","type":"invalid_request_error"}}"#,
    );

    assert!(rejected.contains("image_url"));
    // The resend, and a fresh client's first request: neither pays the 400
    // again, and both tell the model an image existed.
    for request in &later {
        assert!(!request.contains("image_url"), "{request}");
        assert!(request.contains("Image omitted"), "{request}");
    }
}

#[test]
fn text_only_content_allowlist_retries_and_remembers_without_an_image_keyword() {
    let (rejected, later) = run_image_rejection_gateway(
        "text-only-allowlist-model",
        "status_code=400, Upstream request failed: [invalid_request_error] messages.content.type is invalid, allowed values: ['text'] (request_id: gw-9ef1658118e1-1b12a)",
    );
    assert!(rejected.contains("image_url"));
    for request in later {
        assert!(!request.contains("image_url"));
        assert!(request.contains("Image omitted"));
    }
}

#[test]
fn one_bad_image_does_not_mark_a_vision_endpoint_text_only() {
    let (rejected, later) = run_image_rejection_gateway(
        "vision-bad-image-fallback-model",
        r#"{"error":{"message":"Invalid image: failed to decode base64 data"}}"#,
    );

    assert!(rejected.contains("image_url"));
    assert!(!later[0].contains("image_url"), "{}", later[0]);
    assert!(later[0].contains("Image omitted"));
    // The next request still sends images: the endpoint itself takes them.
    assert!(later[1].contains("image_url"), "{}", later[1]);
}

#[test]
fn outdated_client_refusal_is_final_and_identifies_the_release() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    let address = listener.local_addr().expect("mock gateway address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("first request");
        let request = read_mock_http_request(&mut stream);
        write_mock_http_response(
            &mut stream,
            "426 Upgrade Required",
            r#"{"success":false,"error":{"message":"请升级到 9.9.9 或更高版本","type":"client_outdated","code":"client_outdated"}}"#,
        );
        drop(stream);
        // No transport fallback, credential recovery, or retry may follow.
        listener.set_nonblocking(true).expect("nonblocking listener");
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(600);
        let mut extra = 0;
        while std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok(_) => extra += 1,
                Err(_) => thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
        (request, extra)
    });

    let mut client = OpenAIRuntimeClient::new(
        OpenAIExecutorConfig {
            api_key: "test-key".to_string(),
            base_url: format!("http://{address}/v1"),
        },
        "gpt-5.6-luna".to_string(),
        false,
        Vec::new(),
        Box::new(crate::NoopStreamObserver),
    )
    .expect("OpenAI client");
    let error = client
        .stream(ApiRequest {
            system_prompt: Vec::new(),
            messages: vec![ConversationMessage::user_text("hello")],
        })
        .expect_err("a refused release must fail");
    assert_eq!(
        error.to_string(),
        "请升级到 9.9.9 或更高版本 (client_outdated)"
    );

    let (request, extra) = server.join().expect("mock gateway thread");
    assert_eq!(extra, 0, "the refusal was retried");
    let expected = format!("user-agent: {}", runtime::client_user_agent()).to_ascii_lowercase();
    assert!(request.to_ascii_lowercase().contains(&expected), "{request}");
}

/// A side request such as a compaction summary asks for its own level, not the
/// chat's: a summary that inherited `max` thought for minutes per call.
#[test]
fn a_client_level_replaces_the_configured_reasoning_level() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let wire = read_mock_http_request(&mut stream);
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"<summary>ok</summary>\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
        wire
    });
    let mut client = silent_gateway_client(
        format!("http://{address}/v1"),
        "gpt-5.6-luna",
        Box::new(crate::NoopStreamObserver),
        api::StreamWaitPolicy {
            response_header_timeout: Some(Duration::from_secs(5)),
            stream_idle_timeout: Some(Duration::from_secs(5)),
            request_max_duration: None,
        },
    )
    .with_reasoning_level("LOW ");
    let events = client.stream(hello_request()).unwrap();
    assert!(events
        .iter()
        .any(|event| matches!(event, AssistantEvent::TextDelta(text) if text.contains("ok"))));
    let wire = server.join().unwrap();
    let body: Value = serde_json::from_str(wire.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["reasoning_effort"], "low");
}

#[test]
fn the_reasoning_wish_reaches_both_transports_narrowed_to_the_model() {
    assert_eq!(
        chat_reasoning_effort_for("gpt-5.6-luna", "http://gateway.local/v1", false, "low").as_deref(),
        Some("low")
    );
    // A model without levels still sends none, whatever is wished for.
    assert_eq!(
        chat_reasoning_effort_for("MiniMax-M3", "http://gateway.local/v1", false, "low"),
        None
    );
    let body = build_responses_body(
        "gpt-5.6-luna",
        Vec::new(),
        &[],
        false,
        None,
        "cache-key",
        "low",
    );
    assert_eq!(body["reasoning"]["effort"], "low");
}

/// Thinking-switch families (measured 2026-12-16 on the account gateway) only
/// stop thinking on `thinking: {"type": "disabled"}`; `reasoning_effort:
/// "none"` would leave them thinking. GLM still reads the other levels as
/// effort, DeepSeek V4 / MiMo get nothing for "on".
#[test]
fn thinking_switch_families_get_the_switch_on_both_transports() {
    let chat = |model: &str, wish: &str| {
        build_chat_completions_body(
            model,
            vec![json!({ "role": "user", "content": "hi" })],
            &[],
            false,
            chat_reasoning_effort_for(model, "http://gateway.local/v1", false, wish),
        )
    };
    for model in ["glm-5.3", "deepseek-v4.1-flash", "mimo-v2.6-flash"] {
        let off = chat(model, "none");
        assert_eq!(off["thinking"], json!({ "type": "disabled" }), "{model}");
        assert!(off.get("reasoning_effort").is_none(), "{model}: {off}");
    }
    let glm = chat("glm-5.3", "low");
    assert_eq!(glm["reasoning_effort"], "low");
    assert!(glm.get("thinking").is_none());
    for model in ["deepseek-v4.1-flash", "mimo-v2.6-flash"] {
        let on = chat(model, "max");
        assert!(on.get("reasoning_effort").is_none(), "{model}: {on}");
        assert!(on.get("thinking").is_none(), "{model}: {on}");
    }
    let gpt = chat("gpt-5.6-luna", "none");
    assert_eq!(gpt["reasoning_effort"], "none");
    assert!(gpt.get("thinking").is_none());

    let responses = |model: &str, wish: &str| {
        build_responses_body(model, Vec::new(), &[], false, None, "cache-key", wish)
    };
    assert_eq!(responses("glm-5.3", "max")["reasoning"]["effort"], "max");
    assert!(responses("glm-5.3", "none")["reasoning"].get("effort").is_none());
    assert!(responses("deepseek-v4.1-flash", "high")["reasoning"].get("effort").is_none());
}
