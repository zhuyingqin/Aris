use super::*;

#[test]
fn deleting_usage_records_preserves_other_sessions_unknown_rows_and_future_fields() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("usage-log.jsonl");
    let kept = b"{\"sessionId\":\"chat-b\",\"futureField\":42}\r\ninvalid legacy row\n{\"sessionId\":\"figure-ab\"}";
    let mut content = b"{\"sessionId\":\"figure-a\",\"futureField\":42}\n".to_vec();
    content.extend_from_slice(kept);
    fs::write(&path, content).unwrap();
    remove_session_usage_at(&path, "figure-a").unwrap();
    assert_eq!(fs::read(&path).unwrap(), kept);
    remove_session_usage_at(&path, "figure-a").unwrap();
    assert_eq!(fs::read(&path).unwrap(), kept);
    fs::write(&path, b"{\"sessionId\":\"figure-a\"}\n").unwrap();
    remove_session_usage_at(&path, "figure-a").unwrap();
    assert!(!path.exists());
    remove_session_usage_at(&path, "figure-a").unwrap();
    assert!(!path.exists());
}

#[test]
fn append_skips_empty_usage() {
    let usage = TokenUsage::default();
    assert!(!has_billable_tokens(&usage));
}

#[test]
fn legacy_usage_entries_default_to_executor_role() {
    let entry: UsageLogEntry = serde_json::from_str(
        r#"{"createdAt":1,"sessionId":"legacy","server":"","model":"m","provider":"p","inputTokens":1,"outputTokens":1,"cacheCreationInputTokens":0,"cacheReadInputTokens":0}"#,
    )
    .expect("legacy usage entry");

    assert_eq!(entry.role, "executor");
    assert_eq!(entry.turn_duration_ms, 0);
}

#[test]
fn legacy_usage_entries_without_cache_fields_default_to_zero() {
    let entry: UsageLogEntry = serde_json::from_str(
        r#"{"createdAt":1,"sessionId":"legacy","model":"m","provider":"p","inputTokens":1,"outputTokens":1}"#,
    )
    .expect("legacy usage entry without cache fields");

    assert_eq!(entry.cache_creation_input_tokens, 0);
    assert_eq!(entry.cache_read_input_tokens, 0);
}

#[test]
fn debug_export_usage_filter_keeps_only_the_requested_session() {
    let content = concat!(
        "{\"createdAt\":1,\"sessionId\":\"chat-a\",\"server\":\"\",\"model\":\"m\",\"provider\":\"p\",\"inputTokens\":1,\"outputTokens\":1,\"cacheCreationInputTokens\":0,\"cacheReadInputTokens\":0}\n",
        "{not valid json}\n",
        "{\"createdAt\":2,\"sessionId\":\"chat-b\",\"server\":\"\",\"model\":\"m\",\"provider\":\"p\",\"inputTokens\":2,\"outputTokens\":2,\"cacheCreationInputTokens\":0,\"cacheReadInputTokens\":0}\n",
    );

    let filtered = filter_usage_log_for_session(content, "chat-b");
    let lines = filtered.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("\"sessionId\":\"chat-b\""));
}

#[test]
fn last_executor_model_ignores_other_sessions_reviewers_and_bad_rows() {
    let row = |session: &str, role: &str, model: &str| {
        format!(
            "{{\"createdAt\":1,\"sessionId\":\"{session}\",\"role\":\"{role}\",\"server\":\"\",\"model\":\"{model}\",\"provider\":\"p\",\"inputTokens\":1,\"outputTokens\":1,\"cacheCreationInputTokens\":0,\"cacheReadInputTokens\":0}}\n"
        )
    };
    let content = [
        row("chat-a", "executor", "deepseek-v4"),
        row("chat-a", "executor", "claude-opus"),
        row("chat-a", "reviewer", "reviewer-model"),
        "{broken chat-a row\n".to_string(),
        // A later chat switching to GPT must not leak into chat-a.
        row("chat-b", "executor", "gpt-5"),
        // Session ids that merely contain another id are not that session.
        row("chat-a-2", "executor", "gpt-5"),
    ]
    .concat();

    assert_eq!(last_executor_model_in(&content, "chat-a").as_deref(), Some("claude-opus"));
    assert_eq!(last_executor_model_in(&content, "chat-b").as_deref(), Some("gpt-5"));
    assert_eq!(last_executor_model_in(&content, "chat-missing"), None);
}

fn usage(input: u32) -> TokenUsage {
    TokenUsage {
        input_tokens: input,
        output_tokens: 1,
        cache_creation_input_tokens: 0,
        cache_read_input_tokens: 0,
    }
}

/// Every row of a turn used to carry that turn's whole duration, so summing the
/// column counted the same interval once per request: a 3.2-hour session
/// reported 27 hours of model time across its 65 rows.
#[test]
fn each_request_row_carries_its_own_latency() {
    let usages = [usage(100), usage(200), usage(300)];
    let timings = [
        ModelRequestTiming { finished_at_secs: 1_000, duration_ms: 1_200 },
        ModelRequestTiming { finished_at_secs: 1_010, duration_ms: 800 },
        ModelRequestTiming { finished_at_secs: 1_030, duration_ms: 2_500 },
    ];

    let rows = build_usage_rows(
        "chat-1", "turn-1", "executor", "m", "p", "s", &usages, &timings, 99_999, "high",
        2_000,
    );

    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter().map(|row| row.duration_ms).collect::<Vec<_>>(),
        vec![1_200, 800, 2_500],
    );
    // Distinct timestamps too — previously every row shared the turn's end.
    assert_eq!(
        rows.iter().map(|row| row.created_at).collect::<Vec<_>>(),
        vec![1_000, 1_010, 1_030],
    );
    assert_eq!(rows.iter().map(|row| row.duration_ms).sum::<u64>(), 4_500);
    assert_eq!(rows.iter().map(|row| row.turn_duration_ms).sum::<u64>(), 99_999);
    assert_eq!(rows.last().unwrap().turn_duration_ms, 99_999);
}

/// When the wire trace and the usage list cannot be lined up, one row carries
/// the turn rather than all of them. The sum stays honest either way, which is
/// what every aggregate over this log relies on.
#[test]
fn a_turn_with_unusable_timings_reports_its_total_exactly_once() {
    let usages = [usage(100), usage(200), usage(300)];

    let rows = build_usage_rows(
        "chat-1", "turn-1", "executor", "m", "p", "s", &usages, &[], 5_000, "high", 2_000,
    );

    assert_eq!(rows.iter().map(|row| row.duration_ms).sum::<u64>(), 5_000);
    assert_eq!(rows.last().expect("row").duration_ms, 5_000);
    assert!(rows[..2].iter().all(|row| row.duration_ms == 0));
}

/// Alignment is positional, so a usage row dropped for being unbillable must
/// not shift every later row onto the wrong request's timing.
#[test]
fn unbillable_requests_do_not_shift_the_timing_alignment() {
    let usages = [usage(100), TokenUsage::default(), usage(300)];
    let timings = [
        ModelRequestTiming { finished_at_secs: 1, duration_ms: 10 },
        ModelRequestTiming { finished_at_secs: 2, duration_ms: 20 },
        ModelRequestTiming { finished_at_secs: 3, duration_ms: 30 },
    ];

    let rows = build_usage_rows(
        "chat-1", "turn-1", "executor", "m", "p", "s", &usages, &timings, 0, "high", 9,
    );

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].duration_ms, 10);
    assert_eq!(rows[1].duration_ms, 30, "the third request, not the second");
}

#[test]
fn requests_are_durable_without_a_successful_turn_or_a_summary_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.jsonl");
    let mut record = request_recorder(path.clone(), "chat", "cancelled-turn", "executor", "m", "p", "s", "high", Instant::now());
    record(usage(3), Duration::from_millis(17));
    assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
    record(TokenUsage::default(), Duration::ZERO);
    record(usage(9), Duration::from_millis(42));
    drop(record);
    let rows: Vec<UsageLogEntry> = std::fs::read_to_string(path).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].turn_id, "cancelled-turn");
    assert_eq!(rows[1].duration_ms, 42);
    assert_ne!(rows[0].request_id, rows[1].request_id);
}
