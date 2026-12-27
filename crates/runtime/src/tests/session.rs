use super::{ContentBlock, ConversationMessage, MessageRole, Session, SessionCompactionRecord};
use crate::get_compact_continuation_message;
use crate::usage::TokenUsage;
use std::{
    fs,
    io::Write,
    sync::{Arc, Barrier},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn logical_messages_restore_compacted_history_without_internal_continuations() {
    let first_continuation = ConversationMessage::user_text(get_compact_continuation_message(
        "first summary",
        true,
        true,
    ));
    let second_continuation = ConversationMessage::user_text(get_compact_continuation_message(
        "second summary",
        true,
        true,
    ));
    let mut session = Session::new();
    session.compactions.push(SessionCompactionRecord {
        summary: "first summary".to_string(),
        messages: vec![
            ConversationMessage::user_text("original request"),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "original answer".to_string(),
            }]),
        ],
        removed_message_count: 2,
        preserved_message_count: 2,
        tokens_before: 100,
        tokens_after: 50,
        summary_source: "model".to_string(),
    });
    session.compactions.push(SessionCompactionRecord {
        summary: "second summary".to_string(),
        messages: vec![
            first_continuation,
            ConversationMessage::user_text("middle request"),
            ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "middle answer".to_string(),
            }]),
        ],
        removed_message_count: 3,
        preserved_message_count: 1,
        tokens_before: 120,
        tokens_after: 55,
        summary_source: "model".to_string(),
    });
    session.messages = vec![
        second_continuation,
        ConversationMessage::user_text("latest request"),
        ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "latest answer".to_string(),
        }]),
    ];

    let visible_text = session
        .logical_messages()
        .into_iter()
        .filter_map(|message| message.blocks.first())
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        visible_text,
        vec![
            "original request",
            "original answer",
            "middle request",
            "middle answer",
            "latest request",
            "latest answer",
        ]
    );
    assert_eq!(session.logical_message_count(), 6);
}

#[test]
fn persists_and_restores_session_json() {
    let mut session = Session::new();
    session.messages.push(ConversationMessage::user_blocks(vec![
        ContentBlock::Text {
            text: "hello".to_string(),
        },
        ContentBlock::Image {
            media_type: "image/png".to_string(),
            data: "ZmFrZQ==".to_string(),
        },
    ]));
    session
        .messages
        .push(ConversationMessage::assistant_with_usage(
            vec![
                ContentBlock::Text {
                    text: "thinking".to_string(),
                },
                ContentBlock::ToolUse {
                    id: "tool-1".to_string(),
                    name: "bash".to_string(),
                    input: "echo hi".to_string(),
                },
            ],
            Some(TokenUsage {
                input_tokens: 10,
                output_tokens: 4,
                cache_creation_input_tokens: 1,
                cache_read_input_tokens: 2,
            }),
        ));
    session.messages.push(ConversationMessage::tool_result(
        "tool-1", "bash", "hi", false,
    ));

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("runtime-session-{nanos}.json"));
    session.save_to_path(&path).expect("session should save");
    let manifest = fs::read_to_string(&path).expect("manifest should be readable");
    assert!(manifest.contains("\"storage\":\"event_log\""));
    assert!(!manifest.contains("\"messages\""));
    let event_path = path.with_extension("events.jsonl");
    assert!(event_path.exists());
    let restored = Session::load_from_path(&path).expect("session should load");
    fs::remove_file(&path).expect("temp file should be removable");
    fs::remove_file(event_path).expect("event log should be removable");

    assert_eq!(restored, session);
    assert!(matches!(
        &restored.messages[0].blocks[1],
        ContentBlock::Image { media_type, data }
            if media_type == "image/png" && data == "ZmFrZQ=="
    ));
    assert_eq!(restored.messages[2].role, MessageRole::Tool);
    assert_eq!(
        restored.messages[1].usage.expect("usage").total_tokens(),
        17
    );
}

#[test]
fn appends_new_messages_to_event_log_without_rewriting_snapshot() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("runtime-session-append-{nanos}.json"));
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("first"));
    session.save_to_path(&path).expect("first save");

    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "second".to_string(),
        }]));
    session.save_to_path(&path).expect("second save");

    let event_path = path.with_extension("events.jsonl");
    let events = fs::read_to_string(&event_path).expect("event log");
    assert_eq!(events.matches("\"kind\":\"session_reset\"").count(), 1);
    assert_eq!(events.matches("\"kind\":\"session_message\"").count(), 2);
    let restored = Session::load_from_path(&path).expect("session restores from events");
    assert_eq!(restored, session);

    fs::remove_file(path).expect("remove manifest");
    fs::remove_file(event_path).expect("remove event log");
}

#[test]
fn restores_and_repairs_event_logs_with_malformed_telemetry_rows() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("runtime-session-repair-{nanos}.json"));
    let event_path = path.with_extension("events.jsonl");
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("before repair"));
    session.save_to_path(&path).expect("initial save");

    let mut event_file = fs::OpenOptions::new()
        .append(true)
        .open(&event_path)
        .expect("open event log");
    writeln!(
        event_file,
        r#"{{"version":1,"seq":99,"kind":"assistant_delta","payload":{{"text":"telemetry"}}}}"#
    )
    .expect("write valid telemetry");
    // Matches the failure mode of two independent JSONL writes interleaving:
    // neither fragment is a valid complete JSON document.
    writeln!(event_file, r#"{{{{"version":1,"kind":"assistant_delta"}}"#)
        .expect("write malformed first fragment");
    writeln!(event_file, r#""payload":{{"text":"orphan"}}}}"#)
        .expect("write malformed second fragment");
    event_file.flush().expect("flush telemetry");
    drop(event_file);

    let before_repair = Session::load_from_path(&path).expect("malformed telemetry is ignored");
    assert_eq!(before_repair, session);

    session
        .messages
        .push(ConversationMessage::assistant(vec![ContentBlock::Text {
            text: "after repair".to_string(),
        }]));
    session.save_to_path(&path).expect("save repairs event log");

    let repaired = fs::read_to_string(&event_path).expect("read repaired event log");
    assert!(!repaired.contains("orphan"));
    // The repair restarts the session behind a fresh `session_reset`, so the
    // telemetry row it preserved is now superseded and collected with the rest
    // of the dead generation. Telemetry only has to outlive a repair, not the
    // rewrite that follows it.
    assert!(!repaired.contains("telemetry"));
    assert_eq!(repaired.matches(r#""kind":"session_reset""#).count(), 1);
    for line in repaired.lines().filter(|line| !line.trim().is_empty()) {
        let value = serde_json::from_str::<serde_json::Value>(line)
            .expect("every repaired event row is valid JSON");
        assert!(value.is_object(), "event rows must be JSON objects");
    }
    let restored = Session::load_from_path(&path).expect("session restores after repair");
    assert_eq!(restored, session);

    fs::remove_file(path).expect("remove manifest");
    fs::remove_file(event_path).expect("remove event log");
}

#[test]
fn concurrent_session_saves_leave_a_parseable_event_log() {
    const WRITERS: usize = 8;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("runtime-session-concurrent-{nanos}.json"));
    let start = Arc::new(Barrier::new(WRITERS));
    let mut writers = Vec::new();

    for index in 0..WRITERS {
        let path = path.clone();
        let start = Arc::clone(&start);
        writers.push(thread::spawn(move || {
            let mut session = Session::new();
            session
                .messages
                .push(ConversationMessage::user_text(format!("writer {index}")));
            start.wait();
            session.save_to_path(&path)
        }));
    }
    for writer in writers {
        writer
            .join()
            .expect("writer thread should not panic")
            .expect("concurrent session save should succeed");
    }

    let event_path = path.with_extension("events.jsonl");
    let events = fs::read_to_string(&event_path).expect("event log");
    for line in events.lines().filter(|line| !line.trim().is_empty()) {
        let value = serde_json::from_str::<serde_json::Value>(line)
            .expect("concurrent writes must not interleave JSON rows");
        assert!(value.is_object(), "event rows must be JSON objects");
    }
    let restored = Session::load_from_path(&path).expect("concurrent event log restores");
    assert_eq!(restored.messages.len(), 1);

    fs::remove_file(path).expect("remove manifest");
    fs::remove_file(event_path).expect("remove event log");
}

fn temp_session_path(label: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("runtime-session-{label}-{nanos}.json"))
}

/// A session that no longer shares a prefix with its log is rewritten behind a
/// `session_reset`. Everything before that reset is unreachable, and letting it
/// accumulate is what grew real logs to 98 MB.
#[test]
fn a_rewritten_session_leaves_one_generation_in_its_event_log() {
    let path = temp_session_path("compact-generation");
    let event_path = path.with_extension("events.jsonl");

    let mut session = Session::new();
    for index in 0..40 {
        session
            .messages
            .push(ConversationMessage::user_text(format!("message {index}")));
    }
    session.save_to_path(&path).expect("first save");
    let first_len = fs::metadata(&event_path).expect("event log").len();

    // Diverge from the stored prefix, the way a compaction or a rewind does.
    session.messages = vec![ConversationMessage::user_text("after compaction")];
    session.compactions.push(SessionCompactionRecord {
        summary: "archived".to_string(),
        messages: (0..40)
            .map(|index| ConversationMessage::user_text(format!("message {index}")))
            .collect(),
        removed_message_count: 40,
        preserved_message_count: 1,
        tokens_before: 100,
        tokens_after: 10,
        summary_source: "model".to_string(),
    });
    session.save_to_path(&path).expect("rewriting save");

    let events = fs::read_to_string(&event_path).expect("event log");
    assert_eq!(events.matches(r#""kind":"session_reset""#).count(), 1);
    assert!(
        fs::metadata(&event_path).expect("event log").len() < first_len * 2,
        "a rewrite must not leave the previous generation behind it",
    );
    assert_eq!(
        Session::load_from_path(&path).expect("session restores"),
        session
    );

    fs::remove_file(path).expect("remove manifest");
    fs::remove_file(event_path).expect("remove event log");
}

/// Streaming rows are only needed until a checkpoint folds their turn into the
/// canonical stream.
#[test]
fn compaction_drops_streaming_rows_a_checkpoint_superseded() {
    let path = temp_session_path("compact-checkpoint");
    let event_path = path.with_extension("events.jsonl");
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("durable"));
    session.save_to_path(&path).expect("save");

    let mut log = fs::OpenOptions::new()
        .append(true)
        .open(&event_path)
        .expect("open event log");
    writeln!(
        log,
        r#"{{"version":1,"seq":90,"ts":1,"sessionId":"x","kind":"assistant_delta","payload":{{"text":"superseded"}}}}"#
    )
    .expect("write delta");
    writeln!(
        log,
        r#"{{"version":1,"seq":91,"ts":1,"sessionId":"x","kind":"session_checkpoint","payload":{{"messageCount":1}}}}"#
    )
    .expect("write checkpoint");
    writeln!(
        log,
        r#"{{"version":1,"seq":92,"ts":1,"sessionId":"x","kind":"assistant_delta","payload":{{"text":"in flight"}}}}"#
    )
    .expect("write in-flight delta");
    // A row from another writer, in a shape this cannot classify.
    writeln!(log, r#"{{"seq":93,"note":"foreign"}}"#).expect("write foreign row");
    log.flush().expect("flush");
    drop(log);

    let outcome = crate::compact_session_event_log(&event_path).expect("compact");
    assert_eq!(outcome.removed_lines, 1);

    let events = fs::read_to_string(&event_path).expect("event log");
    assert!(!events.contains("superseded"), "{events}");
    assert!(events.contains("in flight"));
    assert!(events.contains("foreign"), "unclassifiable rows are kept");
    assert!(events.contains(r#""kind":"session_message""#));
    assert_eq!(
        Session::load_from_path(&path).expect("session restores"),
        session
    );

    fs::remove_file(path).expect("remove manifest");
    fs::remove_file(event_path).expect("remove event log");
}

#[test]
fn compaction_is_a_no_op_for_a_log_with_no_dead_rows() {
    let path = temp_session_path("compact-noop");
    let event_path = path.with_extension("events.jsonl");
    let mut session = Session::new();
    session
        .messages
        .push(ConversationMessage::user_text("only"));
    session.save_to_path(&path).expect("save");
    let before = fs::read_to_string(&event_path).expect("event log");

    let outcome = crate::compact_session_event_log(&event_path).expect("compact");
    assert_eq!(outcome, crate::EventLogCompaction::default());
    assert_eq!(fs::read_to_string(&event_path).expect("event log"), before);

    fs::remove_file(path).expect("remove manifest");
    fs::remove_file(event_path).expect("remove event log");
}

/// Listing sessions needs the visible message count; replaying the event log
/// for it is what made the list command expensive.
#[test]
fn the_manifest_publishes_the_logical_message_count() {
    let path = temp_session_path("manifest-count");
    let event_path = path.with_extension("events.jsonl");
    let mut session = Session::new();
    session.compactions.push(SessionCompactionRecord {
        summary: "archived".to_string(),
        messages: vec![ConversationMessage::user_text("archived question")],
        removed_message_count: 1,
        preserved_message_count: 1,
        tokens_before: 10,
        tokens_after: 5,
        summary_source: "model".to_string(),
    });
    session
        .messages
        .push(ConversationMessage::user_text("current question"));
    session.save_to_path(&path).expect("save");

    assert_eq!(
        crate::session_manifest_logical_message_count(&path),
        Some(session.logical_message_count()),
    );

    fs::remove_file(path).expect("remove manifest");
    fs::remove_file(event_path).expect("remove event log");
}

#[test]
fn incremental_checkpoints_interleave_telemetry_and_reconcile_after_compaction() {
    let path = temp_session_path("cursor");
    let log = path.with_extension("events.jsonl");
    let mut session = Session::new();
    let mut cursor = super::CheckpointCursor::default();
    for step in 0..500 {
        session.messages.push(ConversationMessage::user_text(format!("step {step}")));
        cursor.save(&path, &session).unwrap();
        if step == 20 || step == 200 {
            let mut file = fs::OpenOptions::new().append(true).open(&log).unwrap();
            // Include a valid final object without its line delimiter.
            write!(file, "{{\"kind\":\"assistant_delta\",\"seq\":{}}}{}", step * 10,
                if step == 20 { "\n" } else { "" }).unwrap();
        }
    }
    assert_eq!(Session::load_from_path(&path).unwrap(), session);
    let events = fs::read_to_string(&log).unwrap();
    let seqs = events.lines().map(|line| {
        serde_json::from_str::<serde_json::Value>(line).unwrap()["seq"].as_u64().unwrap()
    }).collect::<Vec<_>>();
    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(events.matches("\"session_message\"").count(), 500);
    session.compactions.push(SessionCompactionRecord {
        summary: "first 400".into(), messages: session.messages.drain(..400).collect(),
        removed_message_count: 400, preserved_message_count: 100,
        tokens_before: 1000, tokens_after: 300, summary_source: "test".into(),
    });
    cursor.save(&path, &session).unwrap();
    *session.messages.last_mut().unwrap() = ConversationMessage::user_text("corrected");
    cursor.save(&path, &session).unwrap();
    session.messages.push(ConversationMessage::user_text("after compaction"));
    cursor.save(&path, &session).unwrap();
    assert_eq!(super::session_manifest_logical_message_count(&path), Some(501));
    assert_eq!(Session::load_from_path(&path).unwrap(), session);
    session.save_to_path(&path).unwrap();
    assert_eq!(Session::load_from_path(&path).unwrap(), session);
    fs::remove_file(path).unwrap();
    fs::remove_file(log).unwrap();
}
