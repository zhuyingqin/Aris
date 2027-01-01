//! The model's scheduled-task tools.
//!
//! Each test runs the real path — tool call, card, click, record on disk —
//! under an isolated `ARIS_CONFIG_ROOT` with a real Git repository as the
//! project, holding `crate::test_env_lock()` for its whole body. The tool runs
//! on its own thread, blocked on its card, while the test thread plays the
//! user's click through `respond_to_schedule_approval`, the function the main
//! window's command calls.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use runtime::PermissionMode;
use serde_json::{json, Value};

use super::super::{
    all_records, create_core, now_millis, read_record, task_dir, write_record,
    ArisScheduledRecord, HostLookups, ScheduledTaskInput, STATUS_ACTIVE, STATUS_PAUSED,
    TRIGGER_MAIL,
};
use super::{
    new_registry, respond_to_schedule_approval, run_with, tool_specs, Caller,
    ScheduleApprovalRegistry, ScheduleToolCall, ScheduleTurn, SCHEDULE_CREATE_TOOL,
    SCHEDULE_EDIT_TOOL, SCHEDULE_LIST_TOOL, SCHEDULE_VIEW_TOOL,
};
use super::super::{update_core, STATUS_ENDED};

const SESSION: &str = "chat-1795750000000-abcdef";
const OTHER_SESSION: &str = "chat-1795750000001-zzzzzz";
/// A registered-project id in the shape `state::valid_project_id` accepts.
const PROJECT: &str = "project-5c4ed01e0000abcd";

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(previous) => std::env::set_var(self.key, previous),
            None => std::env::remove_var(self.key),
        }
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    _config: EnvGuard,
    _serial: std::sync::MutexGuard<'static, ()>,
    project_path: PathBuf,
}

fn fixture() -> Fixture {
    let serial = crate::test_env_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = tempfile::tempdir().expect("tempdir");
    let config = EnvGuard {
        key: "ARIS_CONFIG_ROOT",
        previous: std::env::var_os("ARIS_CONFIG_ROOT"),
    };
    std::env::set_var("ARIS_CONFIG_ROOT", temp.path().join("config"));
    let project_path = temp.path().join("repo");
    init_repo(&project_path);
    Fixture {
        _temp: temp,
        _config: config,
        _serial: serial,
        project_path,
    }
}

fn git(root: &Path, args: &[&str]) {
    let output = crate::process::hidden_command("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

fn init_repo(root: &Path) {
    std::fs::create_dir_all(root).expect("repo dir");
    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.email", "task@example.com"]);
    git(root, &["config", "user.name", "Task Runner"]);
    std::fs::write(root.join("README.md"), "seed\n").expect("seed");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "seed"]);
}

/// Lookups that know the fixture's one project and put every chat in it.
fn with_host<R>(fixture: &Fixture, body: impl FnOnce(&HostLookups<'_>) -> R) -> R {
    let path = fixture.project_path.clone();
    let resolve = move |id: &str| (id == PROJECT).then(|| path.clone());
    let session = |_: &str| Some(PROJECT.to_string());
    body(&HostLookups {
        project_path: &resolve,
        session_project: &session,
    })
}

/// How the turn the tool runs in looks.
#[derive(Clone, Copy)]
struct Turn {
    permission_mode: PermissionMode,
    kind: ScheduleTurn,
    /// The scheduled task a work-task run belongs to.
    own_task: Option<&'static str>,
    /// The project the calling chat is in.
    project_id: &'static str,
}

const CHAT: Turn = Turn {
    permission_mode: PermissionMode::WorkspaceWrite,
    kind: ScheduleTurn::Interactive,
    own_task: None,
    project_id: PROJECT,
};

/// A scheduled run of `own_task`, with the access a work task has.
fn scheduled_run(own_task: Option<&'static str>) -> Turn {
    Turn {
        permission_mode: PermissionMode::DangerFullAccess,
        kind: ScheduleTurn::Unattended("work task or scheduled run"),
        own_task,
        project_id: PROJECT,
    }
}

/// A tool call in flight on its own thread, and what it has shown so far.
struct Running<'scope> {
    handle: std::thread::ScopedJoinHandle<'scope, Result<Value, String>>,
    cards: Arc<Mutex<Vec<Value>>>,
    changes: Arc<Mutex<usize>>,
}

fn spawn_call<'scope, 'env>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    fixture: &'env Fixture,
    registry: &ScheduleApprovalRegistry,
    cancelled: &Arc<AtomicBool>,
    turn: Turn,
    tool: &'static str,
    input: Value,
) -> Running<'scope> {
    let cards = Arc::new(Mutex::new(Vec::new()));
    let changes = Arc::new(Mutex::new(0usize));
    let (registry, cancelled) = (registry.clone(), cancelled.clone());
    let (seen, counted) = (cards.clone(), changes.clone());
    let handle = scope.spawn(move || {
        let show_card = move |card: Value| seen.lock().expect("cards").push(card);
        let changed = move || *counted.lock().expect("changes") += 1;
        let call = ScheduleToolCall {
            caller: Caller {
                session_id: SESSION,
                project_id: turn.project_id,
            },
            tool_use_id: "toolu_test",
            permission_mode: turn.permission_mode,
            turn: turn.kind,
            own_task: turn.own_task.map(str::to_string),
            approvals: &registry,
            cancelled: &cancelled,
            show_card: &show_card,
            changed: &changed,
        };
        with_host(fixture, |host| {
            run_with(&call, tool, &input.to_string(), host, now_millis).map_err(|error| error.to_string())
        })
    });
    Running {
        handle,
        cards,
        changes,
    }
}

/// Run a call that must finish without a card.
fn call_now(fixture: &Fixture, turn: Turn, tool: &'static str, input: Value) -> Result<Value, String> {
    let registry = new_registry();
    let cancelled = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let running = spawn_call(scope, fixture, &registry, &cancelled, turn, tool, input);
        let result = running.handle.join().expect("tool thread");
        assert!(running.cards.lock().expect("cards").is_empty(), "no card expected");
        result
    })
}

/// The card the call is waiting on. A call that ends without one is reported
/// with its result rather than waited out.
fn wait_for_card(running: Running<'_>) -> (Value, Running<'_>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let card = running.cards.lock().expect("cards").first().cloned();
        if let Some(card) = card {
            return (card, running);
        }
        if running.handle.is_finished() {
            let result = running.handle.join().expect("tool thread");
            panic!("the call ended without a card: {result:?}");
        }
        assert!(Instant::now() < deadline, "the call never showed its card");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What answering a card did.
struct Answered {
    card: Value,
    result: Result<Value, String>,
    changes: usize,
    saved: bool,
    error: Option<String>,
}

/// Run a call that shows a card; with the card on screen run `meanwhile`, then
/// click `approve` `click_after_ms` later than now.
fn answer_card(
    fixture: &Fixture,
    turn: Turn,
    tool: &'static str,
    input: Value,
    approve: bool,
    click_after_ms: i64,
    meanwhile: impl FnOnce(&Value),
) -> Answered {
    let registry = new_registry();
    let cancelled = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let running = spawn_call(scope, fixture, &registry, &cancelled, turn, tool, input);
        let (card, running) = wait_for_card(running);
        meanwhile(&card);
        let digest = card["digest"].as_str().expect("digest").to_string();
        let response = with_host(fixture, |host| {
            respond_to_schedule_approval(
                &registry,
                "main",
                "toolu_test",
                &digest,
                approve,
                host,
                now_millis() + click_after_ms,
            )
        })
        .expect("answer the card");
        let result = running.handle.join().expect("tool thread");
        let changes = *running.changes.lock().expect("changes");
        Answered {
            card,
            result,
            changes,
            saved: response.saved,
            error: response.error,
        }
    })
}

/// Run a call that shows a card, answer it at once, and return the card and result.
fn call_and_answer(
    fixture: &Fixture,
    tool: &'static str,
    input: Value,
    approve: bool,
) -> (Value, Result<Value, String>, usize) {
    let answered = answer_card(fixture, CHAT, tool, input, approve, 0, |_| {});
    assert_eq!(answered.saved, approve, "save error: {:?}", answered.error);
    (answered.card, answered.result, answered.changes)
}

fn first_shown(card: &Value) -> i64 {
    card["task"]["nextOccurrences"][0]
        .as_str()
        .and_then(|at| at.parse().ok())
        .expect("the card shows a next run")
}

fn daily_at_nine(target: &str) -> Value {
    json!({
        "title": "Summarise new papers",
        "prompt": "Summarise the papers added to the library since yesterday.",
        "schedule": { "kind": "cron", "expression": "0 9 * * *", "timeZone": "Asia/Shanghai" },
        "target": target,
    })
}

fn saved_task(fixture: &Fixture, target_mode: &str) -> String {
    let input = ScheduledTaskInput {
        title: "Check citations".to_string(),
        prompt: "Count new citations.".to_string(),
        session_id: if target_mode == "session" { SESSION.to_string() } else { String::new() },
        status: Some("active".to_string()),
        schedule_kind: Some("cron".to_string()),
        cron: Some("0 8 * * 1".to_string()),
        time_zone: Some("Asia/Shanghai".to_string()),
        target_mode: Some(target_mode.to_string()),
        project_id: (target_mode != "session").then(|| PROJECT.to_string()),
        ..ScheduledTaskInput::default()
    };
    with_host(fixture, |host| create_core(input, now_millis(), host))
        .expect("create")
        .id
}

#[test]
fn every_tool_is_offered_with_a_closed_schema() {
    let specs = tool_specs();
    let names = specs.iter().map(|spec| spec.name).collect::<Vec<_>>();
    assert_eq!(
        names,
        [SCHEDULE_CREATE_TOOL, SCHEDULE_LIST_TOOL, SCHEDULE_VIEW_TOOL, SCHEDULE_EDIT_TOOL]
    );
    for spec in &specs {
        assert_eq!(spec.input_schema["additionalProperties"], json!(false), "{}", spec.name);
    }
    let create = &specs[0];
    assert!(create.description.contains("schtasks"), "must steer away from OS schedulers");
    assert_eq!(create.input_schema["required"], json!(["prompt", "schedule", "target"]));
}

/// Nothing is written until the user confirms, and then exactly what the card
/// showed: the rule, its zone, and this conversation as the target.
#[test]
fn create_saves_only_after_the_user_confirms_the_card() {
    let fixture = fixture();
    let (card, result, changes) =
        call_and_answer(&fixture, SCHEDULE_CREATE_TOOL, daily_at_nine("this_session"), true);

    assert_eq!(card["action"], "create");
    assert_eq!(card["task"]["title"], "Summarise new papers");
    assert_eq!(card["task"]["target"], "this_session");
    assert_eq!(card["task"]["timeZone"], "Asia/Shanghai");
    assert_eq!(card["task"]["nextOccurrences"].as_array().map(Vec::len), Some(5));

    let output = result.expect("created");
    assert_eq!(output["status"], "created");
    assert_eq!(changes, 1, "the page must be told");
    let id = output["task"]["id"].as_str().expect("id");
    let record = read_record(id).expect("record on disk");
    assert_eq!(record.cron, "0 9 * * *");
    assert_eq!(record.time_zone, "Asia/Shanghai");
    assert_eq!(record.target_mode, "session");
    assert_eq!(record.target_thread_id, SESSION);
    assert_eq!(record.status, STATUS_ACTIVE);
    assert!(output["task"]["nextRun"].as_str().expect("next run").contains("09:00 +08:00"));
}

#[test]
fn a_declined_card_saves_nothing_and_says_not_to_work_around_it() {
    let fixture = fixture();
    let (_, result, changes) =
        call_and_answer(&fixture, SCHEDULE_CREATE_TOOL, daily_at_nine("new_once"), false);
    let output = result.expect("a decision is not an error");
    assert_eq!(output["status"], "declined");
    assert!(output["nextStep"].as_str().expect("next step").contains("operating-system scheduler"));
    assert_eq!(changes, 0);
    assert!(all_records().is_empty());
}

/// Only the main window, and only for the card it is looking at. A refused
/// answer leaves the card waiting; stopping the turn withdraws it.
#[test]
fn only_a_matching_click_in_the_main_window_answers() {
    let fixture = fixture();
    let registry = new_registry();
    let cancelled = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let running = spawn_call(
            scope,
            &fixture,
            &registry,
            &cancelled,
            CHAT,
            SCHEDULE_CREATE_TOOL,
            daily_at_nine("this_session"),
        );
        let (card, running) = wait_for_card(running);
        let digest = card["digest"].as_str().expect("digest").to_string();
        with_host(&fixture, |host| {
            let other_window =
                respond_to_schedule_approval(&registry, "remote", "toolu_test", &digest, true, host, now_millis());
            assert!(other_window.is_err());
            let stale = respond_to_schedule_approval(&registry, "main", "toolu_test", "0000", true, host, now_millis());
            assert!(stale.is_err());
        });
        assert!(registry.lock().expect("registry").contains_key("toolu_test"), "card still waiting");
        cancelled.store(true, Ordering::SeqCst);
        let result = running.handle.join().expect("tool thread");
        assert!(result.is_err(), "a stopped turn gives up");
        assert!(registry.lock().expect("registry").is_empty(), "the card is withdrawn");
    });
    assert!(all_records().is_empty());
}

/// A request the save would refuse is refused before the user is asked.
#[test]
fn an_invalid_request_never_reaches_a_card() {
    let fixture = fixture();
    for (input, expected) in [
        (
            json!({ "prompt": "x", "target": "new", "schedule": { "kind": "rrule", "rrule": "FREQ=MINUTELY;INTERVAL=5" } }),
            "finer than HOURLY",
        ),
        (
            json!({ "prompt": "x", "target": "new", "schedule": { "kind": "once", "every": 5 } }),
            "belongs to kind interval",
        ),
        (
            json!({ "prompt": "x", "target": "new", "schedule": { "kind": "once", "at": "2001-01-01T09:00" } }),
            "no future occurrences",
        ),
        (
            json!({ "prompt": "x", "target": "elsewhere", "schedule": { "kind": "cron", "expression": "0 9 * * *" } }),
            "target must be",
        ),
        (
            json!({ "prompt": " ", "target": "new", "schedule": { "kind": "cron", "expression": "0 9 * * *" } }),
            "prompt is required",
        ),
    ] {
        let error = call_now(&fixture, CHAT, SCHEDULE_CREATE_TOOL, input).expect_err("refused");
        assert!(error.contains(expected), "expected '{expected}' in: {error}");
    }
    assert!(all_records().is_empty());
}

/// Models sometimes send nested objects as JSON text.
#[test]
fn a_schedule_sent_as_json_text_is_read_as_the_object() {
    let fixture = fixture();
    let mut input = daily_at_nine("new");
    input["schedule"] = json!("{\"kind\":\"interval\",\"every\":2,\"unit\":\"hours\"}");
    let (card, result, _) = call_and_answer(&fixture, SCHEDULE_CREATE_TOOL, input, true);
    assert!(card["task"]["scheduleLabel"].as_str().expect("label").contains('2'));
    let id = result.expect("created")["task"]["id"].as_str().expect("id").to_string();
    let record = read_record(&id).expect("record");
    assert_eq!(record.schedule_kind, "interval");
    assert_eq!(record.rrule, "FREQ=HOURLY;INTERVAL=2");
    assert_eq!(record.target_mode, "new");
    assert_eq!(record.project_id, PROJECT);
}

/// Work tasks — every scheduled run among them — and review workflows cannot
/// make or widen automations; they may still pause one that has done its job.
#[test]
fn unattended_runs_may_pause_but_not_create_or_resume() {
    let fixture = fixture();
    let id = saved_task(&fixture, "new_once");
    let own: &'static str = Box::leak(id.clone().into_boxed_str());
    let run = scheduled_run(Some(own));
    let error = call_now(&fixture, run, SCHEDULE_CREATE_TOOL, daily_at_nine("new")).expect_err("refused");
    assert!(error.contains("must not schedule more runs"), "{error}");

    let paused = call_now(&fixture, run, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "pause" }))
        .expect("pause");
    assert_eq!(paused["status"], "paused");
    assert_eq!(read_record(&id).expect("record").status, STATUS_PAUSED);

    let error = call_now(&fixture, run, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "resume" }))
        .expect_err("refused");
    assert!(error.contains("cannot be resumed"), "{error}");
    assert_eq!(all_records().len(), 1);
}

#[test]
fn plan_mode_reads_but_does_not_change() {
    let fixture = fixture();
    let id = saved_task(&fixture, "session");
    let plan = Turn {
        permission_mode: PermissionMode::ReadOnly,
        ..CHAT
    };
    assert!(call_now(&fixture, plan, SCHEDULE_LIST_TOOL, json!({})).is_ok());
    assert!(call_now(&fixture, plan, SCHEDULE_VIEW_TOOL, json!({ "id": id })).is_ok());
    let error = call_now(&fixture, plan, SCHEDULE_CREATE_TOOL, daily_at_nine("new")).expect_err("refused");
    assert!(error.contains("read-only"), "{error}");
    let error = call_now(&fixture, plan, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "pause" }))
        .expect_err("refused");
    assert!(error.contains("read-only"), "{error}");
}

/// The list names where each task's runs go from the caller's point of view.
#[test]
fn list_and_view_report_tasks_in_their_own_zone() {
    let fixture = fixture();
    let here = saved_task(&fixture, "session");
    let elsewhere = saved_task(&fixture, "new");
    let mut other = read_record(&elsewhere).expect("record");
    other.target_mode = "session".to_string();
    other.target_thread_id = OTHER_SESSION.to_string();
    write_record(&other).expect("rewrite");

    let list = call_now(&fixture, CHAT, SCHEDULE_LIST_TOOL, json!({})).expect("list");
    assert_eq!(list["total"], 2);
    let target_of = |id: &str| {
        list["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .find(|task| task["id"] == id)
            .map(|task| task["target"].clone())
    };
    assert_eq!(target_of(&here), Some(json!("this_session")));
    assert_eq!(target_of(&elsewhere), Some(json!("other_session")));

    let view = call_now(&fixture, CHAT, SCHEDULE_VIEW_TOOL, json!({ "id": here })).expect("view");
    assert_eq!(view["prompt"], "Count new citations.");
    assert_eq!(view["rule"], json!({ "kind": "cron", "expression": "0 8 * * 1" }));
    let runs = view["nextRuns"].as_array().expect("next runs");
    assert_eq!(runs.len(), 5);
    assert!(runs[0].as_str().expect("run").contains("Mon 08:00 +08:00"), "{runs:?}");

    let missing = call_now(&fixture, CHAT, SCHEDULE_VIEW_TOOL, json!({ "id": "task-nope" })).expect_err("missing");
    assert!(missing.contains("ScheduleList"), "{missing}");
}

/// An update names only what changes; everything else — including a mail
/// trigger this tool cannot set — is kept, and the card shows before and after.
#[test]
fn an_update_changes_only_the_named_fields() {
    let fixture = fixture();
    let id = saved_task(&fixture, "session");
    let mut mail = read_record(&id).expect("record");
    mail.trigger_kind = TRIGGER_MAIL.to_string();
    mail.mail_keywords = vec!["review".to_string()];
    mail.next_occurrence_at = None;
    write_record(&mail).expect("make it a mail task");

    let (card, result, _) = call_and_answer(
        &fixture,
        SCHEDULE_EDIT_TOOL,
        json!({ "id": id, "action": "update", "prompt": "Reply to the reviewer." }),
        true,
    );
    assert_eq!(card["before"]["prompt"], "Count new citations.");
    assert_eq!(card["task"]["prompt"], "Reply to the reviewer.");
    assert_eq!(result.expect("updated")["status"], "updated");
    let record: ArisScheduledRecord = read_record(&id).expect("record");
    assert_eq!(record.prompt, "Reply to the reviewer.");
    assert_eq!(record.trigger_kind, TRIGGER_MAIL);
    assert_eq!(record.mail_keywords, ["review"]);
    assert_eq!(record.name, "Check citations");
    assert_eq!(record.target_thread_id, SESSION);

    let error = call_now(
        &fixture,
        CHAT,
        SCHEDULE_EDIT_TOOL,
        json!({ "id": id, "action": "update", "schedule": { "kind": "cron", "expression": "0 9 * * *" } }),
    )
    .expect_err("a mail task has no clock rule to replace");
    assert!(error.contains("mail arrives"), "{error}");
    let error = call_now(&fixture, CHAT, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "update" }))
        .expect_err("nothing to change");
    assert!(error.contains("at least one"), "{error}");
}

#[test]
fn delete_and_resume_wait_for_the_card() {
    let fixture = fixture();
    let id = saved_task(&fixture, "new_once");
    call_now(&fixture, CHAT, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "pause" })).expect("pause");

    let (card, result, _) =
        call_and_answer(&fixture, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "resume" }), true);
    assert_eq!(card["action"], "resume");
    assert_eq!(result.expect("resumed")["status"], "resumed");
    assert_eq!(read_record(&id).expect("record").status, STATUS_ACTIVE);

    let (card, result, _) =
        call_and_answer(&fixture, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "delete" }), false);
    assert_eq!(card["action"], "delete");
    assert_eq!(result.expect("declined")["status"], "declined");
    assert!(task_dir(&id).expect("dir").exists(), "declined delete keeps the task");

    let (_, result, changes) =
        call_and_answer(&fixture, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "delete" }), true);
    assert_eq!(result.expect("deleted")["status"], "deleted");
    assert_eq!(changes, 1);
    assert!(!task_dir(&id).expect("dir").exists());
}

/// A run nobody watches may stop its own automation, and nothing else: text a
/// run reads must not be able to switch off the user's other tasks.
#[test]
fn an_unattended_run_may_pause_only_its_own_task() {
    let fixture = fixture();
    let own = saved_task(&fixture, "new_once");
    let other = saved_task(&fixture, "new");
    let own_id: &'static str = Box::leak(own.clone().into_boxed_str());

    let error = call_now(&fixture, scheduled_run(Some(own_id)), SCHEDULE_EDIT_TOOL, json!({ "id": other, "action": "pause" }))
        .expect_err("another task");
    assert!(error.contains("only the scheduled task it is a run of"), "{error}");
    let error = call_now(&fixture, scheduled_run(None), SCHEDULE_EDIT_TOOL, json!({ "id": own, "action": "pause" }))
        .expect_err("a run of no task");
    assert!(error.contains("only the scheduled task"), "{error}");
    assert_eq!(read_record(&other).expect("record").status, STATUS_ACTIVE);

    call_now(&fixture, scheduled_run(Some(own_id)), SCHEDULE_EDIT_TOOL, json!({ "id": own, "action": "pause" }))
        .expect("its own task");
    assert_eq!(read_record(&own).expect("record").status, STATUS_PAUSED);
}

/// A paired device cannot click a card, so a change that needs one is refused
/// at once instead of leaving the phone's turn waiting until Stop.
#[test]
fn a_paired_device_cannot_make_changes_that_need_a_card() {
    let fixture = fixture();
    let id = saved_task(&fixture, "session");
    let phone = Turn {
        kind: ScheduleTurn::Remote,
        ..CHAT
    };
    let error = call_now(&fixture, phone, SCHEDULE_CREATE_TOOL, daily_at_nine("new")).expect_err("refused");
    assert!(error.contains("paired device"), "{error}");
    let paused = call_now(&fixture, phone, SCHEDULE_EDIT_TOOL, json!({ "id": id, "action": "pause" }))
        .expect("pausing needs no card");
    assert_eq!(paused["status"], "paused");
}

/// The card is drawn now and the user clicks later. A rule with no start must
/// still save the runs the card showed, not ones re-anchored at the click.
#[test]
fn a_rule_without_a_start_saves_the_runs_the_card_showed() {
    let fixture = fixture();
    for schedule in [
        json!({ "kind": "interval", "every": 2, "unit": "hours", "timeZone": "Asia/Shanghai" }),
        json!({ "kind": "rrule", "rrule": "FREQ=WEEKLY;BYDAY=MO,WE,FR", "timeZone": "Asia/Shanghai" }),
    ] {
        let input = json!({ "prompt": "Check the queue.", "schedule": schedule, "target": "new" });
        let answered = answer_card(&fixture, CHAT, SCHEDULE_CREATE_TOOL, input, true, 4 * 60_000, |_| {});
        assert!(answered.saved, "{:?}", answered.error);
        let id = answered.result.expect("created")["task"]["id"].as_str().expect("id").to_string();
        let record = read_record(&id).expect("record");
        assert_eq!(record.next_occurrence_at, Some(first_shown(&answered.card)), "{schedule}");

        // A rename keeps that committed run.
        let (_, renamed, _) = call_and_answer(
            &fixture,
            SCHEDULE_EDIT_TOOL,
            json!({ "id": id, "action": "update", "title": "Queue check" }),
            true,
        );
        renamed.expect("renamed");
        let after = read_record(&id).expect("record");
        assert_eq!(after.name, "Queue check");
        assert_eq!(after.next_occurrence_at, record.next_occurrence_at, "{schedule}");
    }
}

/// An edit made after the card was drawn (here: on the page) wins; the click
/// saves nothing rather than writing the card's older copy back over it. A run
/// firing meanwhile (the runner's own fields) does not void the card.
#[test]
fn a_task_edited_after_its_card_was_drawn_is_not_overwritten() {
    let fixture = fixture();
    let id = saved_task(&fixture, "session");
    let edit = json!({ "id": id, "action": "update", "prompt": "Count citations and h-index." });

    let answered = answer_card(&fixture, CHAT, SCHEDULE_EDIT_TOOL, edit.clone(), true, 0, |_| {
        let mut runner = read_record(&id).expect("record");
        runner.next_occurrence_at = runner.next_occurrence_at.map(|at| at + 7 * 24 * 3_600_000);
        runner.last_run_at = Some(now_millis());
        write_record(&runner).expect("runner write");
    });
    assert!(answered.saved, "a runner write must not void the card: {:?}", answered.error);
    assert_eq!(read_record(&id).expect("record").prompt, "Count citations and h-index.");

    let answered = answer_card(
        &fixture,
        CHAT,
        SCHEDULE_EDIT_TOOL,
        json!({ "id": id, "action": "update", "prompt": "Older idea." }),
        true,
        0,
        |_| {
            let mut page = super::input_from_record(&read_record(&id).expect("record"));
            page.title = "Renamed on the page".to_string();
            with_host(&fixture, |host| update_core(&id, page, now_millis(), host)).expect("page save");
        },
    );
    assert!(!answered.saved);
    let error = answered.result.expect_err("refused");
    assert!(error.contains("was changed after this card was shown"), "{error}");
    let record = read_record(&id).expect("record");
    assert_eq!(record.name, "Renamed on the page");
    assert_eq!(record.prompt, "Count citations and h-index.");
}

/// A one-time task that already ran can still be renamed; it stays ended.
#[test]
fn an_ended_task_can_be_renamed_and_stays_ended() {
    let fixture = fixture();
    let id = saved_task(&fixture, "new");
    let mut ended = read_record(&id).expect("record");
    ended.schedule_kind = "once".to_string();
    ended.start_local = "2099-01-05T09:00".to_string();
    // 2099-01-05 09:00 in Shanghai, as normalising that start would anchor it.
    ended.anchor_at = Some(4_071_258_000_000);
    ended.cron = String::new();
    ended.status = STATUS_ENDED.to_string();
    ended.next_occurrence_at = None;
    write_record(&ended).expect("ended");

    let (card, result, _) = call_and_answer(
        &fixture,
        SCHEDULE_EDIT_TOOL,
        json!({ "id": id, "action": "update", "title": "Archived reminder" }),
        true,
    );
    assert_eq!(card["task"]["status"], "ended");
    assert_eq!(card["task"]["nextOccurrences"], json!([]));
    result.expect("renamed");
    let record = read_record(&id).expect("record");
    assert_eq!(record.name, "Archived reminder");
    assert_eq!(record.status, STATUS_ENDED);
}

/// Retargeting a task from a chat in another project keeps the task's runs in
/// its own project, and the card says which project that is.
#[test]
fn retargeting_from_another_project_keeps_the_task_where_it_was() {
    let fixture = fixture();
    let id = saved_task(&fixture, "new");
    let elsewhere = Turn {
        project_id: "project-00000000000000ff",
        ..CHAT
    };
    let answered = answer_card(
        &fixture,
        elsewhere,
        SCHEDULE_EDIT_TOOL,
        json!({ "id": id, "action": "update", "target": "new_once" }),
        true,
        0,
        |_| {},
    );
    assert!(answered.saved, "{:?}", answered.error);
    assert_eq!(answered.card["task"]["projectId"], PROJECT);
    let record = read_record(&id).expect("record");
    assert_eq!(record.target_mode, "new_once");
    assert_eq!(record.project_id, PROJECT);
}
