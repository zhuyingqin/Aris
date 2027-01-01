use super::*;
use serde_json::json;

fn spec() -> JobSpec {
    JobSpec {
        title: "Fill review speed".into(),
        instruction: "Find the journal's review times.".into(),
        output_schema: Some(json!({
            "type": "object",
            "required": ["acceptanceDays"],
            "properties": { "acceptanceDays": { "type": "integer" }, "note": { "type": "string" } }
        })),
        tools: vec!["WebSearch".into()],
        source_policy: None,
        sink: JobSink::default(),
        limits: JobLimits::default(),
        stop: StopPolicy::default(),
        model: None,
    }
}

fn items(count: usize) -> Vec<JobItemInput> {
    (0..count)
        .map(|index| JobItemInput { key: format!("j{index}"), data: json!({ "title": format!("Journal {index}") }) })
        .collect()
}

fn store() -> (tempfile::TempDir, JobStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = JobStore::open(&dir.path().join("jobs.sqlite")).unwrap();
    (dir, store)
}

fn done(value: Value) -> ItemOutcome {
    ItemOutcome { status: ItemStatus::Done, result: Some(value), reason: None, host: None, sources: vec![] }
}

#[test]
fn a_job_runs_its_items_once_each_and_counts_every_outcome() {
    let (_dir, mut store) = store();
    let job = store.create("job-1", "chat-1", &spec(), &items(5)).unwrap();
    assert_eq!(job.counts.todo, 5);
    assert!(job.state.is_running());

    let first = store.claim("job-1", job.run_seq, 2).unwrap();
    assert_eq!(first.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(), ["j0", "j1"]);
    let second = store.claim("job-1", job.run_seq, 10).unwrap();
    assert_eq!(second.len(), 3, "claimed items are not handed out twice");
    assert!(store.claim("job-1", job.run_seq, 10).unwrap().is_empty());

    assert!(store.settle("job-1", job.run_seq, "j0", &done(json!({"acceptanceDays": 120}))).unwrap());
    assert!(store
        .settle("job-1", job.run_seq, "j1", &ItemOutcome { status: ItemStatus::Empty, reason: Some("no data".into()), ..done(Value::Null) })
        .unwrap());
    assert!(store.settle("job-1", job.run_seq, "j2", &ItemOutcome::failed("timeout")).unwrap());
    let counts = store.counts("job-1").unwrap();
    assert_eq!((counts.done, counts.empty, counts.failed, counts.running), (1, 1, 1, 2));
    let saved = store.item("job-1", "j0").unwrap().unwrap();
    assert_eq!(saved.result, Some(json!({"acceptanceDays": 120})));
    assert_eq!(saved.attempts, 1);
}

#[test]
fn pausing_returns_in_flight_items_and_a_late_result_from_the_old_run_is_dropped() {
    let (_dir, mut store) = store();
    let job = store.create("job-1", "chat-1", &spec(), &items(3)).unwrap();
    let claimed = store.claim("job-1", job.run_seq, 3).unwrap();
    assert_eq!(claimed.len(), 3);

    let paused = store.set_state("job-1", &JobState::Paused { reason: PauseReason::User }).unwrap();
    assert!(paused.run_seq > job.run_seq);
    assert_eq!(paused.counts.todo, 3, "in-flight items wait again");
    assert!(!store.settle("job-1", job.run_seq, "j0", &done(json!({"acceptanceDays": 1}))).unwrap());
    assert!(store.claim("job-1", paused.run_seq, 3).unwrap().is_empty(), "a paused job hands out nothing");

    let resumed = store.set_state("job-1", &JobState::Running).unwrap();
    let again = store.claim("job-1", resumed.run_seq, 3).unwrap();
    assert_eq!(again.len(), 3);
    assert_eq!(again[0].attempts, 2);
    assert!(store.settle("job-1", resumed.run_seq, "j0", &done(json!({"acceptanceDays": 1}))).unwrap());
}

#[test]
fn restart_recovery_pauses_running_jobs_as_interrupted_and_keeps_answers() {
    let (dir, mut store) = store();
    let job = store.create("job-1", "chat-1", &spec(), &items(3)).unwrap();
    store.claim("job-1", job.run_seq, 2).unwrap();
    store.settle("job-1", job.run_seq, "j0", &done(json!({"acceptanceDays": 3}))).unwrap();
    drop(store);

    let mut reopened = JobStore::open(&dir.path().join("jobs.sqlite")).unwrap();
    assert_eq!(reopened.recover_interrupted().unwrap(), ["job-1"]);
    let job = reopened.get("job-1").unwrap().unwrap();
    assert_eq!(job.state, JobState::Paused { reason: PauseReason::Interrupted });
    assert_eq!((job.counts.done, job.counts.todo, job.counts.running), (1, 2, 0));
}

#[test]
fn retry_puts_failed_items_back_and_keeps_the_rest() {
    let (_dir, mut store) = store();
    let job = store.create("job-1", "chat-1", &spec(), &items(3)).unwrap();
    store.claim("job-1", job.run_seq, 3).unwrap();
    store.settle("job-1", job.run_seq, "j0", &ItemOutcome::failed("x")).unwrap();
    store.settle("job-1", job.run_seq, "j1", &done(json!({"acceptanceDays": 2}))).unwrap();
    store
        .settle("job-1", job.run_seq, "j2", &ItemOutcome { status: ItemStatus::Refused, host: Some("a.org".into()), ..ItemOutcome::failed("403") })
        .unwrap();
    assert_eq!(store.retry("job-1", &[ItemStatus::Failed]).unwrap(), 1);
    let counts = store.counts("job-1").unwrap();
    assert_eq!((counts.todo, counts.done, counts.refused), (1, 1, 1));
}

#[test]
fn items_with_duplicate_or_missing_keys_are_refused() {
    let (_dir, mut store) = store();
    let mut twice = items(2);
    twice[1].key = "j0".into();
    assert!(store.create("job-1", "chat", &spec(), &twice).unwrap_err().contains("twice"));
    assert!(store.create("job-2", "chat", &spec(), &[]).is_err());
    let mut blank = items(1);
    blank[0].key = "  ".into();
    assert!(store.create("job-3", "chat", &spec(), &blank).is_err());
}

#[test]
fn a_host_refusing_several_in_a_row_or_no_answers_for_a_while_pauses_the_job() {
    let policy = StopPolicy { refusals_per_host: 3, no_progress_items: 4 };
    let refused = |host: &str| (ItemStatus::Refused, Some(host.to_string()));
    assert_eq!(
        stop_reason(&policy, &[refused("sd.com"), refused("sd.com"), refused("sd.com")]),
        Some(PauseReason::Refused { host: "sd.com".into() })
    );
    // Different hosts are not one host's refusal.
    assert_eq!(stop_reason(&policy, &[refused("a.com"), refused("b.com"), refused("a.com")]), None);
    // An empty answer is progress: "checked, nothing there".
    let empty = (ItemStatus::Empty, None);
    let failed = (ItemStatus::Failed, None);
    assert_eq!(stop_reason(&policy, &[failed.clone(), failed.clone(), empty, failed.clone()]), None);
    assert_eq!(
        stop_reason(&policy, &[failed.clone(), refused("a.com"), failed.clone(), failed]),
        Some(PauseReason::NoProgress { items: 4 })
    );
}

#[test]
fn budgets_pause_by_time_or_tokens() {
    let limits = JobLimits { max_job_minutes: Some(10), max_job_tokens: Some(1_000), ..JobLimits::default() };
    let mut usage = JobUsage::default();
    assert_eq!(budget_reason(&limits, &usage), None);
    usage.running_secs = 600;
    assert!(matches!(budget_reason(&limits, &usage), Some(PauseReason::Budget { .. })));
    usage.running_secs = 0;
    usage.input_tokens = 900;
    usage.output_tokens = 100;
    assert!(matches!(budget_reason(&limits, &usage), Some(PauseReason::Budget { .. })));
}

#[test]
fn results_are_checked_against_the_schema_subset() {
    let schema = spec().output_schema.unwrap();
    assert!(check_against_schema(&json!({"acceptanceDays": 120}), &schema).is_ok());
    assert!(check_against_schema(&json!({"note": "x"}), &schema).unwrap_err().contains("acceptanceDays"));
    assert!(check_against_schema(&json!({"acceptanceDays": "120"}), &schema).unwrap_err().contains("integer"));
    assert!(check_against_schema(&json!({"acceptanceDays": 1.5}), &schema).is_err());
    let listed = json!({"type": "array", "items": {"enum": ["a", "b"]}});
    assert!(check_against_schema(&json!(["a", "b"]), &listed).is_ok());
    assert!(check_against_schema(&json!(["c"]), &listed).is_err());
}

#[test]
fn sink_arguments_fill_placeholders_with_typed_values_and_text() {
    let item = JobItemInput { key: "0306-2619".into(), data: json!({"title": "Applied Energy"}) };
    let result = json!({"acceptanceDays": 127});
    let rendered = render_arguments(
        &json!({
            "journal": "{{item.key}}",
            "fields": "{{result}}",
            "source": "pasted for {{item.data.title}} ({{result.acceptanceDays}} days)",
            "missing": "{{result.nothing}}"
        }),
        &item,
        &result,
    );
    assert_eq!(
        rendered,
        json!({
            "journal": "0306-2619",
            "fields": {"acceptanceDays": 127},
            "source": "pasted for Applied Energy (127 days)",
            "missing": null
        })
    );
}

#[test]
fn items_are_read_from_jsonl_csv_and_txt() {
    let jsonl = items_from_text("list.jsonl", "{\"issn\":\"1\",\"t\":\"A\"}\n\n{\"issn\":\"2\"}\n", Some("issn")).unwrap();
    assert_eq!(jsonl.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(), ["1", "2"]);
    let csv = items_from_text(
        "list.csv",
        "\u{feff}title,issn\n\"Energy, Applied\",0306-2619\n\"A \"\"quoted\"\" one\",1234-5678\n",
        Some("issn"),
    )
    .unwrap();
    assert_eq!(csv[0].key, "0306-2619");
    assert_eq!(csv[0].data["title"], "Energy, Applied");
    assert_eq!(csv[1].data["title"], "A \"quoted\" one");
    let txt = items_from_text("list.txt", "a\n\nb\n", None).unwrap();
    assert_eq!(txt.len(), 2);
    assert!(items_from_text("list.xlsx", "", None).is_err());
}

#[test]
fn specs_are_checked_and_limits_brought_into_range() {
    let mut wild = spec();
    wild.limits = JobLimits { item_max_iterations: 500, item_max_seconds: 1, concurrency: 99, ..JobLimits::default() };
    let normalized = normalize_spec(wild, &["WebSearch", "WebFetch"]).unwrap();
    assert_eq!(normalized.limits.item_max_iterations, 30);
    assert_eq!(normalized.limits.item_max_seconds, 30);
    assert_eq!(normalized.limits.concurrency, MAX_CONCURRENCY);

    let mut shell = spec();
    shell.tools = vec!["bash".into()];
    assert!(normalize_spec(shell, &["WebSearch"]).unwrap_err().contains("bash"));
    let mut outside = spec();
    outside.sink.file = Some("../results.jsonl".into());
    assert!(normalize_spec(outside, &["WebSearch"]).is_err());
    let mut wrong = spec();
    wrong.sink.file = Some("results.csv".into());
    assert!(normalize_spec(wrong, &["WebSearch"]).is_err());
}
