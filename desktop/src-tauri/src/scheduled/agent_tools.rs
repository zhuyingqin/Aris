//! The model's side of scheduled tasks: `ScheduleCreate`, `ScheduleList`,
//! `ScheduleView` and `ScheduleEdit`.
//!
//! Before these existed the Scheduled page was the only way to make a SomniQ
//! scheduled task. A model asked in Chat to "do this every morning" had no tool
//! for it and reached for the shell instead — a Windows Task Scheduler entry, a
//! cron line, a sleeping script — which SomniQ cannot list, review or remove,
//! and which outlives the project and the plugin that made it. These tools act
//! on the same records the page edits (`create_core`, `update_core`, …), so a
//! task made in Chat is one the page lists, pauses and deletes.
//!
//! Anything that makes SomniQ do work later — creating, editing, resuming or
//! deleting a task — waits on a card in the Chat that shows exactly what will
//! be saved, and only the user's click saves it (`chat_schedule_approval_respond`,
//! main window only). Pausing needs no card: it can only stop work.
//!
//! A run nobody is watching (a work task, which includes every scheduled run,
//! or a review workflow) may read tasks and pause one — a check that has done
//! its job — but cannot create, change, resume or delete any, so an automation
//! can never schedule more automations. Delegated sub-agents never see these
//! tools: their registry is the read-only allow-list in `collaboration.rs`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use runtime::{PermissionMode, ToolError};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, State};

use super::{
    apply_timing, compiled_timing, create_core, emit_tasks_changed, fnv1a64,
    first_occurrence, history_for, host_lookups, interval_from_rrule, is_mail, legacy_anchor,
    normalize_input, normalize_timing, now_millis, read_record, record_schedule, record_zone,
    rule_kind, rules,
    schedule_label, set_status_core, status_view, task_dir, timing_of, update_core,
    validate_task_id, ArisScheduledRecord, HostLookups, ScheduledTask, ScheduledTaskInput,
    STATUS_ACTIVE, STATUS_ENDED, TARGET_NEW, TARGET_NEW_ONCE, TARGET_SESSION,
    TRIGGER_MAIL, TRIGGER_SCHEDULE, UPCOMING_PREVIEW,
};

pub(crate) const SCHEDULE_CREATE_TOOL: &str = "ScheduleCreate";
pub(crate) const SCHEDULE_LIST_TOOL: &str = "ScheduleList";
pub(crate) const SCHEDULE_VIEW_TOOL: &str = "ScheduleView";
pub(crate) const SCHEDULE_EDIT_TOOL: &str = "ScheduleEdit";

/// The only window whose click answers a card.
const MAIN_WINDOW_LABEL: &str = "main";
/// Most tasks one `ScheduleList` returns.
const LIST_LIMIT: usize = 50;
/// Recent runs `ScheduleView` reports.
const VIEW_HISTORY: usize = 5;
/// Longest run summary `ScheduleView` repeats.
const SUMMARY_CHARS: usize = 400;

/// Model-facing target names. `session` on disk is `this_session` for the
/// conversation it points at and `other_session` for every other caller.
const TARGET_THIS_SESSION: &str = "this_session";
const TARGET_OTHER_SESSION: &str = "other_session";

pub(crate) fn is_schedule_tool(name: &str) -> bool {
    matches!(
        name,
        SCHEDULE_CREATE_TOOL | SCHEDULE_LIST_TOOL | SCHEDULE_VIEW_TOOL | SCHEDULE_EDIT_TOOL
    )
}

/// Calls that may sit on a card. Waiting for a click is not progress.
pub(crate) fn may_wait_on_card(name: &str) -> bool {
    matches!(name, SCHEDULE_CREATE_TOOL | SCHEDULE_EDIT_TOOL)
}

// ── Tool specs ───────────────────────────────────────────────────────────────

fn schedule_schema() -> Value {
    json!({
        "type": "object",
        "description": "When the task runs. Fields other than kind and timeZone belong to one kind each.",
        "properties": {
            "kind": { "type": "string", "enum": ["once", "interval", "cron", "rrule"] },
            "at": {
                "type": "string",
                "description": "once: the local date and time, YYYY-MM-DDTHH:MM, in timeZone."
            },
            "every": {
                "type": "integer",
                "minimum": 1,
                "maximum": 10000,
                "description": "interval: units between runs."
            },
            "unit": { "type": "string", "enum": ["minutes", "hours", "days"], "description": "interval: the unit of every." },
            "start": {
                "type": "string",
                "description": "interval: the first run, YYYY-MM-DDTHH:MM (default one interval from now). rrule: the DTSTART used when rrule has no DTSTART line (default now)."
            },
            "expression": {
                "type": "string",
                "description": "cron: five fields, minute hour day-of-month month day-of-week, e.g. \"0 9 * * 1-5\" for 09:00 on weekdays."
            },
            "rrule": {
                "type": "string",
                "description": "rrule: RFC 5545, a DTSTART line and an RRULE line or the RRULE line alone, e.g. \"DTSTART;TZID=Asia/Shanghai:20261201T080000\\nRRULE:FREQ=MONTHLY;BYDAY=MO;BYSETPOS=1\". HOURLY is the finest frequency; use interval for minutes."
            },
            "timeZone": {
                "type": "string",
                "description": "IANA zone such as Asia/Shanghai; default this computer's zone. A DTSTART with its own TZID wins."
            }
        },
        "required": ["kind"],
        "additionalProperties": false
    })
}

fn target_schema() -> Value {
    json!({
        "type": "string",
        "enum": ["this_session", "new_once", "new"],
        "description": "Where each run goes. this_session continues this conversation (a run waits while a turn is going here); new_once opens one new conversation at the first run and reuses it; new opens a fresh conversation every run. Use this_session for follow-ups to this conversation and new_once or new for independent recurring work such as a daily report."
    })
}

fn missed_runs_schema() -> Value {
    json!({
        "type": "string",
        "enum": ["run_latest", "skip"],
        "description": "Occurrences missed while SomniQ was closed: run_latest (default) runs the latest one late, skip drops them."
    })
}

pub(crate) fn tool_specs() -> Vec<tools::ToolSpec> {
    vec![
        tools::ToolSpec {
            name: SCHEDULE_CREATE_TOOL,
            description: "Create a SomniQ scheduled task. Whenever the user wants something done later or repeatedly (a reminder, a daily summary, a weekly check), use this, not an operating-system scheduler (schtasks, cron, launchd) or a looping script. At each occurrence of schedule, prompt runs as a background work task on the task board, in an isolated copy of the project (independently reviewed when review is on in Settings); its file changes reach the project only after the user accepts them on the board. Write prompt as a complete instruction; a new conversation starts without this one's context. Only create or change a task at the user's explicit request. The call shows the user a card with the rule, the next run times and the prompt, and waits: nothing is saved unless they confirm. SomniQ must be open for a task to fire. The result has the task id and its next runs.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short name in the user's language: action plus object, without the timing." },
                    "prompt": { "type": "string", "description": "The instruction each run carries out." },
                    "schedule": schedule_schema(),
                    "target": target_schema(),
                    "missedRuns": missed_runs_schema()
                },
                "required": ["prompt", "schedule", "target"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: SCHEDULE_LIST_TOOL,
            description: "List SomniQ scheduled tasks, including those made on the Scheduled page or in other conversations: id, title, status, rule, the next run in the task's time zone, where runs go, and how the last run was handed over. Active tasks come first.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "status": { "type": "string", "enum": ["active", "paused", "ended"], "description": "Only tasks in this state; omit for all." }
                },
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: SCHEDULE_VIEW_TOOL,
            description: "Read one scheduled task by id: its prompt, rule, next five runs, target, missed-run policy, and its recent runs with their outcome (work-task status and independent review verdict).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id from ScheduleList or ScheduleCreate." }
                },
                "required": ["id"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: SCHEDULE_EDIT_TOOL,
            description: "Change one scheduled task by id. action update changes title, prompt, schedule (replaces the whole rule), target and/or missedRuns — give only what changes; pause stops it from firing; resume restarts it from the next future occurrence; delete removes it and its run history (runs already on the task board stay). Only create or change a task at the user's explicit request. pause takes effect at once; update, resume and delete show the user a confirmation card and wait for their decision.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id." },
                    "action": { "type": "string", "enum": ["update", "pause", "resume", "delete"] },
                    "title": { "type": "string" },
                    "prompt": { "type": "string" },
                    "schedule": schedule_schema(),
                    "target": target_schema(),
                    "missedRuns": missed_runs_schema()
                },
                "required": ["id", "action"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
    ]
}

// ── Inputs ───────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ScheduleSpec {
    kind: String,
    #[serde(default)]
    at: Option<String>,
    #[serde(default)]
    every: Option<u32>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    start: Option<String>,
    #[serde(default)]
    expression: Option<String>,
    #[serde(default)]
    rrule: Option<String>,
    #[serde(default)]
    time_zone: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CreateArgs {
    #[serde(default)]
    title: Option<String>,
    prompt: String,
    schedule: Value,
    target: String,
    #[serde(default)]
    missed_runs: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ListArgs {
    #[serde(default)]
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ViewArgs {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct EditArgs {
    id: String,
    action: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    schedule: Option<Value>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    missed_runs: Option<String>,
}

fn parse_args<T: for<'de> Deserialize<'de>>(tool: &str, input: &str) -> Result<T, String> {
    let value: Value = serde_json::from_str(if input.trim().is_empty() { "{}" } else { input })
        .map_err(|error| format!("{tool} input is not JSON: {error}"))?;
    serde_json::from_value(value).map_err(|error| format!("invalid {tool} input: {error}"))
}

/// `schedule` as an object. Some models send nested objects as a JSON string;
/// that string is read the same way rather than refused.
fn parse_schedule(value: &Value) -> Result<ScheduleSpec, String> {
    let parsed = match value {
        Value::String(text) => serde_json::from_str::<Value>(text)
            .map_err(|_| "schedule must be an object such as {\"kind\":\"cron\",\"expression\":\"0 9 * * *\"}".to_string())?,
        other => other.clone(),
    };
    serde_json::from_value(parsed).map_err(|error| format!("invalid schedule: {error}"))
}

/// Who is calling: the conversation and project a `this_session` / `new*`
/// target resolves to.
pub(crate) struct Caller<'a> {
    pub session_id: &'a str,
    pub project_id: &'a str,
}

fn clean(value: Option<&String>) -> Option<String> {
    value.map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

/// Write the rule half of `spec` onto `input`. A field set for another kind is
/// refused rather than ignored: it is a sign the call meant something else.
fn apply_schedule(input: &mut ScheduledTaskInput, spec: &ScheduleSpec) -> Result<(), String> {
    let kind = spec.kind.trim();
    let given = [
        ("at", spec.at.is_some(), "once"),
        ("every", spec.every.is_some(), "interval"),
        ("unit", spec.unit.is_some(), "interval"),
        ("expression", spec.expression.is_some(), "cron"),
        ("rrule", spec.rrule.is_some(), "rrule"),
        ("start", spec.start.is_some(), "interval or rrule"),
    ];
    for (field, present, owner) in given {
        let belongs = owner == kind || (field == "start" && matches!(kind, "interval" | "rrule"));
        if present && !belongs {
            return Err(format!("schedule.{field} belongs to kind {owner}, not {kind}"));
        }
    }
    input.trigger_kind = Some(TRIGGER_SCHEDULE.to_string());
    input.schedule_kind = Some(kind.to_string());
    input.time_zone = clean(spec.time_zone.as_ref());
    input.start_local = None;
    input.cron = None;
    input.rrule = None;
    match kind {
        rules::RULE_ONCE => {
            input.start_local = Some(
                clean(spec.at.as_ref()).ok_or("schedule kind once needs at (YYYY-MM-DDTHH:MM)")?,
            );
        }
        rules::RULE_INTERVAL => {
            input.interval_value = spec.every.ok_or("schedule kind interval needs every")?;
            input.interval_unit =
                clean(spec.unit.as_ref()).ok_or("schedule kind interval needs unit")?;
            input.start_local = clean(spec.start.as_ref());
        }
        rules::RULE_CRON => {
            input.cron = Some(
                clean(spec.expression.as_ref()).ok_or("schedule kind cron needs expression")?,
            );
        }
        rules::RULE_RRULE => {
            input.rrule = Some(clean(spec.rrule.as_ref()).ok_or("schedule kind rrule needs rrule")?);
            input.start_local = clean(spec.start.as_ref());
        }
        other => {
            return Err(format!(
                "schedule kind must be once, interval, cron or rrule (got '{other}')"
            ))
        }
    }
    Ok(())
}

/// Point `input` at `target`. `this_session` is the calling conversation;
/// `new_once` / `new` open conversations in `project_id` — the caller's project
/// for a new task, the task's own for an edit, so retargeting a task never
/// moves its runs into whichever project the chat happens to be in.
fn apply_target(
    input: &mut ScheduledTaskInput,
    target: &str,
    caller_session: &str,
    project_id: &str,
) -> Result<(), String> {
    match target.trim() {
        TARGET_THIS_SESSION => {
            input.target_mode = Some(TARGET_SESSION.to_string());
            input.session_id = caller_session.to_string();
            input.project_id = None;
        }
        mode @ (TARGET_NEW_ONCE | TARGET_NEW) => {
            input.target_mode = Some(mode.to_string());
            input.session_id = String::new();
            input.project_id = Some(project_id.to_string());
        }
        other => {
            return Err(format!(
                "target must be this_session, new_once or new (got '{other}')"
            ))
        }
    }
    Ok(())
}

fn apply_missed(input: &mut ScheduledTaskInput, missed: Option<&String>) {
    if let Some(policy) = clean(missed) {
        input.missed_policy = Some(policy);
    }
}

fn create_input(args: &CreateArgs, caller: &Caller<'_>) -> Result<ScheduledTaskInput, String> {
    if args.prompt.trim().is_empty() {
        return Err("prompt is required: the instruction each run carries out".to_string());
    }
    let mut input = ScheduledTaskInput {
        title: args.title.clone().unwrap_or_default(),
        prompt: args.prompt.clone(),
        status: Some("active".to_string()),
        ..ScheduledTaskInput::default()
    };
    apply_schedule(&mut input, &parse_schedule(&args.schedule)?)?;
    apply_target(&mut input, &args.target, caller.session_id, caller.project_id)?;
    apply_missed(&mut input, args.missed_runs.as_ref());
    Ok(input)
}

/// The project a saved task's runs happen in.
fn task_project(record: &ArisScheduledRecord, host: &HostLookups<'_>) -> Option<String> {
    let own = (!record.project_id.trim().is_empty()).then(|| record.project_id.trim().to_string());
    if record.target_mode.is_empty() || record.target_mode == TARGET_SESSION {
        (host.session_project)(&record.target_thread_id).or(own)
    } else {
        own
    }
}

/// Fill in the start a rule would otherwise take from the clock at save time.
/// Without this an interval with no start, or an RRULE with no DTSTART, is
/// anchored when the card is drawn and again when the user clicks, and the
/// saved runs are minutes off the ones the card showed.
fn pin_start(input: &mut ScheduledTaskInput, now: i64) -> Result<(), String> {
    if input.trigger_kind.as_deref() == Some(TRIGGER_MAIL) {
        return Ok(());
    }
    match input.schedule_kind.as_deref() {
        Some(rules::RULE_INTERVAL) if input.start_local.is_none() => {
            let timing = normalize_timing(input, TRIGGER_SCHEDULE, now)?;
            input.start_local = Some(timing.start_local);
        }
        Some(rules::RULE_RRULE) => {
            let timing = normalize_timing(input, TRIGGER_SCHEDULE, now)?;
            input.rrule = Some(timing.recurrence);
            input.time_zone = Some(timing.time_zone);
            input.start_local = Some(timing.start_local);
        }
        _ => {}
    }
    Ok(())
}

/// The input the page would send to save `record` unchanged — what an edit
/// starts from, so a field the call does not name keeps its value (including
/// a mail trigger, which this tool cannot set but must not erase).
fn input_from_record(record: &ArisScheduledRecord) -> ScheduledTaskInput {
    let kind = rule_kind(record).to_string();
    let mail = is_mail(record);
    let (interval_value, interval_unit) = if kind == rules::RULE_INTERVAL && !mail {
        interval_from_rrule(&record.rrule)
    } else {
        (15, "minutes".to_string())
    };
    let start_local = if !record.start_local.is_empty() {
        Some(record.start_local.clone())
    } else if kind == rules::RULE_INTERVAL && !mail {
        // A v1 interval: keep the grid it has been firing on.
        Some(rules::format_local(rules::local_at(
            record_zone(record),
            legacy_anchor(record),
        )))
    } else {
        None
    };
    let target_mode = if record.target_mode.is_empty() {
        TARGET_SESSION.to_string()
    } else {
        record.target_mode.clone()
    };
    ScheduledTaskInput {
        title: record.name.clone(),
        prompt: record.prompt.clone(),
        session_id: if target_mode == TARGET_SESSION {
            record.target_thread_id.clone()
        } else {
            String::new()
        },
        model: Some(record.model.clone()),
        interval_value,
        interval_unit,
        status: None,
        trigger_kind: Some(if mail { TRIGGER_MAIL } else { TRIGGER_SCHEDULE }.to_string()),
        mail_account_id: Some(record.mail_account_id.clone()),
        mail_keywords: Some(record.mail_keywords.clone()),
        schedule_kind: (!mail).then_some(kind.clone()),
        time_zone: Some(record_zone(record).name().to_string()),
        start_local,
        cron: (kind == rules::RULE_CRON).then(|| record.cron.clone()),
        rrule: (kind == rules::RULE_RRULE).then(|| record.recurrence.clone()),
        missed_policy: (!record.missed_policy.is_empty()).then(|| record.missed_policy.clone()),
        target_mode: Some(target_mode),
        project_id: (!record.project_id.is_empty()).then(|| record.project_id.clone()),
    }
}

fn edit_input(
    args: &EditArgs,
    existing: &ArisScheduledRecord,
    caller: &Caller<'_>,
    host: &HostLookups<'_>,
) -> Result<ScheduledTaskInput, String> {
    let mut input = input_from_record(existing);
    let mut changed = false;
    if let Some(title) = args.title.as_ref() {
        input.title = title.clone();
        changed = true;
    }
    if let Some(prompt) = args.prompt.as_ref() {
        if prompt.trim().is_empty() {
            return Err("prompt cannot be empty".to_string());
        }
        input.prompt = prompt.clone();
        changed = true;
    }
    if let Some(schedule) = args.schedule.as_ref() {
        if is_mail(existing) {
            return Err(
                "this task runs when mail arrives, not on a clock; change its trigger on the Scheduled page"
                    .to_string(),
            );
        }
        apply_schedule(&mut input, &parse_schedule(schedule)?)?;
        changed = true;
    }
    if let Some(target) = args.target.as_ref() {
        let project = task_project(existing, host).unwrap_or_else(|| caller.project_id.to_string());
        apply_target(&mut input, target, caller.session_id, &project)?;
        changed = true;
    }
    if args.missed_runs.is_some() {
        apply_missed(&mut input, args.missed_runs.as_ref());
        changed = true;
    }
    if !changed {
        return Err(
            "action update needs at least one of title, prompt, schedule, target or missedRuns"
                .to_string(),
        );
    }
    Ok(input)
}

// ── Views ────────────────────────────────────────────────────────────────────

/// An instant on `zone`'s wall clock, with weekday and offset, so a model can
/// say "Friday 09:00" without doing time-zone arithmetic.
fn local_text(zone: &str, ms: i64) -> String {
    let tz = rules::parse_time_zone(zone).unwrap_or_else(|_| rules::system_time_zone());
    rules::instant(tz, ms).format("%Y-%m-%d %a %H:%M %:z").to_string()
}

fn ms(value: &str) -> Option<i64> {
    value.parse::<i64>().ok()
}

fn target_name(task: &ScheduledTask, caller_session: &str) -> &'static str {
    match task.target_mode.as_str() {
        TARGET_NEW_ONCE => TARGET_NEW_ONCE,
        TARGET_NEW => TARGET_NEW,
        _ if task.session_id.as_deref() == Some(caller_session) => TARGET_THIS_SESSION,
        _ => TARGET_OTHER_SESSION,
    }
}

fn summary(task: &ScheduledTask, caller_session: &str) -> Value {
    let zone = task.time_zone.as_str();
    let mut value = json!({
        "id": task.id,
        "title": task.title,
        "status": task.status,
        "schedule": task.schedule_label,
        "timeZone": zone,
        "target": target_name(task, caller_session),
    });
    let object = value.as_object_mut().expect("object");
    if task.trigger_kind == TRIGGER_MAIL {
        object.insert("trigger".into(), json!("mail"));
    }
    if let Some(next) = task.next_run.as_deref().and_then(ms) {
        object.insert("nextRun".into(), json!(local_text(zone, next)));
    }
    if let Some(session) = task.session_id.as_ref() {
        object.insert("sessionId".into(), json!(session));
    }
    if let Some(project) = task.project_id.as_ref() {
        object.insert("projectId".into(), json!(project));
    }
    if let Some(last) = task.last_delivery.as_ref() {
        object.insert(
            "lastRun".into(),
            json!({ "at": local_text(zone, last.occurrence_at), "handedOver": last.status }),
        );
    }
    for (key, field) in [
        ("lastError", &task.last_error),
        ("waitingReason", &task.waiting_reason),
        ("scheduleError", &task.schedule_error),
    ] {
        if let Some(text) = field {
            object.insert(key.into(), json!(text));
        }
    }
    value
}

fn status_rank(status: &str) -> u8 {
    match status {
        "active" => 0,
        "paused" => 1,
        _ => 2,
    }
}

fn list_output(args: &ListArgs, caller: &Caller<'_>) -> Result<Value, String> {
    if let Some(status) = args.status.as_deref() {
        if !matches!(status, "active" | "paused" | "ended") {
            return Err(format!("status must be active, paused or ended (got '{status}')"));
        }
    }
    let mut tasks = super::scheduled_tasks_list()
        .into_iter()
        .filter(|task| args.status.as_deref().is_none_or(|status| task.status == status))
        .collect::<Vec<_>>();
    tasks.sort_by(|left, right| {
        status_rank(&left.status)
            .cmp(&status_rank(&right.status))
            .then_with(|| {
                let key = |task: &ScheduledTask| task.next_run.as_deref().and_then(ms).unwrap_or(i64::MAX);
                key(left).cmp(&key(right))
            })
    });
    let total = tasks.len();
    let shown = tasks
        .iter()
        .take(LIST_LIMIT)
        .map(|task| summary(task, caller.session_id))
        .collect::<Vec<_>>();
    Ok(json!({
        "tasks": shown,
        "shown": shown.len(),
        "total": total,
        "note": if total == 0 { "No scheduled tasks." } else { "Runs happen only while SomniQ is open." },
    }))
}

fn truncate(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let head = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn find_task(id: &str) -> Result<ScheduledTask, String> {
    validate_task_id(id)?;
    super::scheduled_tasks_list()
        .into_iter()
        .find(|task| task.id == id)
        .ok_or_else(|| format!("no scheduled task with id '{id}'; call ScheduleList for the ids"))
}

fn view_output(args: &ViewArgs, caller: &Caller<'_>) -> Result<Value, String> {
    let task = find_task(args.id.trim())?;
    let zone = task.time_zone.clone();
    let mut value = summary(&task, caller.session_id);
    let object = value.as_object_mut().expect("object");
    object.insert("prompt".into(), json!(task.prompt));
    object.insert("missedRuns".into(), json!(task.missed_policy));
    if !task.model.is_empty() {
        object.insert("model".into(), json!(task.model));
    }
    object.insert(
        "nextRuns".into(),
        json!(task
            .next_occurrences
            .iter()
            .filter_map(|at| ms(at))
            .map(|at| local_text(&zone, at))
            .collect::<Vec<_>>()),
    );
    if task.trigger_kind == TRIGGER_MAIL {
        object.insert("mailKeywords".into(), json!(task.mail_keywords));
    } else {
        object.insert("rule".into(), rule_detail(&task));
    }
    // Legacy JSON tasks have no ledger; their history is simply empty.
    let runs = history_for(&task.id, VIEW_HISTORY)
        .map(|history| {
            history
                .deliveries
                .iter()
                .map(|view| {
                    let mut run = json!({
                        "at": local_text(&zone, view.delivery.occurrence_at),
                        "trigger": view.delivery.trigger,
                        "handedOver": view.delivery.status,
                    });
                    let run_object = run.as_object_mut().expect("object");
                    if view.delivery.coalesced > 0 {
                        run_object.insert("missedFolded".into(), json!(view.delivery.coalesced));
                    }
                    if let Some(error) = view.delivery.error.as_ref() {
                        run_object.insert("error".into(), json!(error));
                    }
                    if let Some(outcome) = view.outcome.as_ref() {
                        let mut result = json!({ "status": outcome.status });
                        let result_object = result.as_object_mut().expect("object");
                        if let Some(verdict) = outcome.review_verdict.as_ref() {
                            result_object.insert("review".into(), json!(verdict));
                        }
                        if let Some(text) = outcome.summary.as_ref() {
                            result_object.insert("summary".into(), json!(truncate(text, SUMMARY_CHARS)));
                        }
                        if let Some(error) = outcome.error.as_ref() {
                            result_object.insert("error".into(), json!(error));
                        }
                        if let Some(session) = outcome.session_id.as_ref() {
                            result_object.insert("sessionId".into(), json!(session));
                        }
                        run_object.insert("outcome".into(), result);
                    }
                    run
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    object.insert("recentRuns".into(), json!(runs));
    Ok(value)
}

fn rule_detail(task: &ScheduledTask) -> Value {
    match task.schedule_kind.as_str() {
        rules::RULE_ONCE => json!({ "kind": "once", "at": task.start_local }),
        rules::RULE_CRON => json!({ "kind": "cron", "expression": task.cron }),
        rules::RULE_RRULE => json!({ "kind": "rrule", "rrule": task.recurrence }),
        _ => json!({
            "kind": "interval",
            "every": task.interval_value,
            "unit": task.interval_unit,
            "start": task.start_local,
        }),
    }
}

// ── Plans and cards ──────────────────────────────────────────────────────────

/// A change the user is asked to confirm, kept with the card that shows it so
/// the click applies exactly what was shown. A change to a saved task carries
/// the task's revision when the card was drawn: if the user edited the task
/// in the meantime (on the page, or through another card), the click saves
/// nothing instead of writing the older copy back over that edit.
#[derive(Clone)]
pub(crate) enum PlannedChange {
    Create(ScheduledTaskInput),
    Update {
        id: String,
        input: ScheduledTaskInput,
        revision: u64,
    },
    Resume {
        id: String,
        revision: u64,
    },
    Delete {
        id: String,
        revision: u64,
    },
}

impl PlannedChange {
    fn action(&self) -> &'static str {
        match self {
            Self::Create(_) => "create",
            Self::Update { .. } => "update",
            Self::Resume { .. } => "resume",
            Self::Delete { .. } => "delete",
        }
    }

    fn task_id(&self) -> Option<&str> {
        match self {
            Self::Create(_) => None,
            Self::Update { id, .. } | Self::Resume { id, .. } | Self::Delete { id, .. } => Some(id),
        }
    }

    fn revision(&self) -> Option<(&str, u64)> {
        match self {
            Self::Create(_) => None,
            Self::Update { id, revision, .. }
            | Self::Resume { id, revision }
            | Self::Delete { id, revision } => Some((id, *revision)),
        }
    }
}

/// Everything about a task the user can change, hashed. The runner's own
/// writes (the next occurrence, the last run, a wait reason) are left out, so
/// a run firing while a card is open does not void the card.
fn revision_of(record: &ArisScheduledRecord) -> u64 {
    let fields = json!([
        record.name,
        record.prompt,
        record.model,
        record.status,
        record.trigger_kind,
        record.mail_account_id,
        record.mail_keywords,
        record.schedule_kind,
        record.time_zone,
        record.start_local,
        record.anchor_at,
        record.cron,
        record.recurrence,
        record.rrule,
        record.missed_policy,
        record.target_mode,
        record.target_thread_id,
        record.project_id,
    ]);
    fnv1a64(fields.to_string().as_bytes())
}

/// What a saved (or would-be saved) task does, as the card shows it.
fn task_card_fields(record: &ArisScheduledRecord, occurrences: &[i64], caller_session: &str) -> Value {
    let zone = record_zone(record).name().to_string();
    let target = match record.target_mode.as_str() {
        TARGET_NEW_ONCE => TARGET_NEW_ONCE,
        TARGET_NEW => TARGET_NEW,
        _ if record.target_thread_id == caller_session => TARGET_THIS_SESSION,
        _ => TARGET_OTHER_SESSION,
    };
    json!({
        "title": record.name,
        "prompt": record.prompt,
        "status": status_view(&record.status),
        "scheduleLabel": schedule_label(record),
        "trigger": if is_mail(record) { TRIGGER_MAIL } else { TRIGGER_SCHEDULE },
        "timeZone": zone,
        "nextOccurrences": occurrences.iter().map(|at| at.to_string()).collect::<Vec<_>>(),
        "target": target,
        "sessionId": (!record.target_thread_id.is_empty()).then(|| record.target_thread_id.clone()),
        "projectId": (!record.project_id.is_empty()).then(|| record.project_id.clone()),
        "missedPolicy": if record.missed_policy.is_empty() { "run_latest" } else { record.missed_policy.as_str() },
    })
}

/// The preview's worth of occurrences, starting at `first`.
fn occurrences_from(schedule: &rules::Schedule, first: Option<i64>) -> Vec<i64> {
    let Some(first) = first else {
        return Vec::new();
    };
    let mut out = vec![first];
    out.extend(schedule.upcoming(first, UPCOMING_PREVIEW - 1));
    out
}

/// Validate `input` exactly as saving would, and describe the record it would
/// produce. A request the save would refuse never reaches a card; which
/// occurrence is shown first follows `update_core`'s rules for what it keeps.
fn preview_record(
    input: &ScheduledTaskInput,
    existing: Option<&ArisScheduledRecord>,
    task_id: &str,
    now: i64,
    host: &HostLookups<'_>,
) -> Result<(ArisScheduledRecord, Vec<i64>), String> {
    let normalized = normalize_input(input.clone(), existing, task_id, now, host)?;
    let created_at = existing.map_or(now, |record| record.created_at);
    let mut record = ArisScheduledRecord {
        id: task_id.to_string(),
        name: normalized.title,
        prompt: normalized.prompt,
        status: normalized.status,
        target_thread_id: normalized.target_thread_id,
        model: normalized.model,
        created_at,
        updated_at: now,
        trigger_kind: normalized.trigger_kind,
        mail_account_id: normalized.mail_account_id,
        mail_keywords: normalized.mail_keywords,
        missed_policy: normalized.missed_policy,
        target_mode: normalized.target_mode,
        project_id: normalized.project_id,
        ..ArisScheduledRecord::default()
    };
    let timing = normalized.timing;
    apply_timing(&mut record, timing.clone());
    if is_mail(&record) {
        return Ok((record, Vec::new()));
    }
    let schedule = compiled_timing(&timing, created_at)?;
    let rule_unchanged = existing.is_some_and(|old| timing_of(old) == timing && !is_mail(old));
    let first = match existing {
        // Nothing left to fire and the rule is untouched: it stays ended.
        Some(old) if rule_unchanged && old.status == STATUS_ENDED => {
            record.status = STATUS_ENDED.to_string();
            return Ok((record, Vec::new()));
        }
        // The committed occurrence is kept.
        Some(old) if rule_unchanged && old.status == record.status => {
            old.next_occurrence_at.or_else(|| schedule.next_after(now))
        }
        _ => {
            let first = if rule_unchanged {
                schedule.next_after(now)
            } else {
                first_occurrence(&timing, &schedule, now)
            };
            Some(first.ok_or_else(|| "this schedule has no future occurrences".to_string())?)
        }
    };
    // A paused task keeps its rule but runs nothing until it is resumed.
    let shown = if record.status == STATUS_ACTIVE { first } else { None };
    Ok((record, occurrences_from(&schedule, shown)))
}

fn existing_record(id: &str) -> Result<ArisScheduledRecord, String> {
    validate_task_id(id)?;
    if !task_dir(id)?.join("automation.toml").is_file() {
        return Err(match find_task(id) {
            // Listed from the pre-TOML JSON file, which is read-only.
            Ok(_) => format!("task '{id}' is from an older SomniQ version and is read-only"),
            Err(error) => error,
        });
    }
    read_record(id)
}

/// The card for `change`, and the digest a click must echo.
fn plan_card(
    change: &PlannedChange,
    caller: &Caller<'_>,
    now: i64,
    host: &HostLookups<'_>,
) -> Result<Value, String> {
    let mut card = match change {
        PlannedChange::Create(input) => {
            let (record, occurrences) = preview_record(input, None, "task-preview", now, host)?;
            json!({ "task": task_card_fields(&record, &occurrences, caller.session_id) })
        }
        PlannedChange::Update { id, input, .. } => {
            let existing = existing_record(id)?;
            let (record, occurrences) = preview_record(input, Some(&existing), id, now, host)?;
            let before = task_card_fields(&existing, &current_occurrences(&existing, now), caller.session_id);
            json!({
                "task": task_card_fields(&record, &occurrences, caller.session_id),
                "before": before,
            })
        }
        PlannedChange::Resume { id, .. } => {
            let mut record = existing_record(id)?;
            if record.status == STATUS_ACTIVE {
                return Err(format!("task '{id}' is already active"));
            }
            let occurrences = if is_mail(&record) {
                Vec::new()
            } else {
                let schedule = record_schedule(&record)?;
                let first = schedule.next_after(now);
                if first.is_none() {
                    return Err("this schedule has no future occurrences; give it a new schedule with action update".to_string());
                }
                occurrences_from(&schedule, first)
            };
            // The card shows the task as the click leaves it.
            record.status = STATUS_ACTIVE.to_string();
            json!({ "task": task_card_fields(&record, &occurrences, caller.session_id) })
        }
        PlannedChange::Delete { id, .. } => {
            let record = existing_record(id)?;
            let runs = super::ledger::read(&task_dir(id)?).records.len();
            json!({
                "task": task_card_fields(&record, &current_occurrences(&record, now), caller.session_id),
                "recordedRuns": runs,
            })
        }
    };
    let object = card.as_object_mut().expect("object");
    object.insert("action".into(), json!(change.action()));
    object.insert("taskId".into(), json!(change.task_id()));
    if let Some((_, revision)) = change.revision() {
        object.insert("revision".into(), json!(format!("{revision:016x}")));
    }
    // Only a click in this computer's main window answers.
    object.insert("approveOn".into(), json!("desktop"));
    let digest = format!("{:016x}", fnv1a64(card.to_string().as_bytes()));
    card.as_object_mut()
        .expect("object")
        .insert("digest".into(), json!(digest));
    Ok(card)
}

/// The next runs a saved task owes now, as the page would list them.
fn current_occurrences(record: &ArisScheduledRecord, now: i64) -> Vec<i64> {
    if is_mail(record) || record.status != STATUS_ACTIVE {
        return Vec::new();
    }
    let Ok(schedule) = record_schedule(record) else {
        return Vec::new();
    };
    occurrences_from(&schedule, record.next_occurrence_at.or_else(|| schedule.next_after(now)))
}

// ── Approval ─────────────────────────────────────────────────────────────────

pub(crate) enum ApprovalOutcome {
    /// Saved; `None` for a deletion.
    Applied(Option<ScheduledTask>),
    Rejected,
    /// The user confirmed, but saving failed.
    Failed(String),
}

/// A schedule call blocked on its card, keyed by tool-use id.
pub(crate) struct ScheduleApprovalHandle {
    session_id: String,
    digest: String,
    change: PlannedChange,
    sender: Sender<ApprovalOutcome>,
}

pub(crate) type ScheduleApprovalRegistry = Arc<Mutex<HashMap<String, ScheduleApprovalHandle>>>;

pub(crate) fn new_registry() -> ScheduleApprovalRegistry {
    Arc::new(Mutex::new(HashMap::new()))
}

/// Who is on the other end of the turn a schedule tool runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScheduleTurn {
    /// Someone at this computer can click a card.
    Interactive,
    /// A paired device drives the chat; it cannot answer a card.
    Remote,
    /// Nobody is watching: a work task (every scheduled run is one) or an
    /// autonomous review-workflow action.
    Unattended(&'static str),
}

/// One schedule tool call and what about its turn it depends on.
pub(crate) struct ScheduleToolCall<'a> {
    pub caller: Caller<'a>,
    pub tool_use_id: &'a str,
    pub permission_mode: PermissionMode,
    pub turn: ScheduleTurn,
    /// The scheduled task this run is an occurrence of, if it is one. The only
    /// task an unattended run may pause.
    pub own_task: Option<String>,
    pub approvals: &'a ScheduleApprovalRegistry,
    pub cancelled: &'a AtomicBool,
    /// Render the card. Called after the card is registered.
    pub show_card: &'a (dyn Fn(Value) + Sync),
    /// A task was saved, paused or deleted.
    pub changed: &'a (dyn Fn() + Sync),
}

pub(crate) fn run_schedule_tool(
    call: &ScheduleToolCall<'_>,
    tool_name: &str,
    input: &str,
) -> Result<String, ToolError> {
    let output = run_with(call, tool_name, input, &host_lookups(), now_millis)?;
    serde_json::to_string_pretty(&output).map_err(|error| ToolError::new(error.to_string()))
}

fn run_with(
    call: &ScheduleToolCall<'_>,
    tool_name: &str,
    input: &str,
    host: &HostLookups<'_>,
    now: impl Fn() -> i64,
) -> Result<Value, ToolError> {
    let caller = &call.caller;
    match tool_name {
        SCHEDULE_LIST_TOOL => {
            let args = parse_args::<ListArgs>(tool_name, input).map_err(ToolError::new)?;
            list_output(&args, caller).map_err(ToolError::new)
        }
        SCHEDULE_VIEW_TOOL => {
            let args = parse_args::<ViewArgs>(tool_name, input).map_err(ToolError::new)?;
            view_output(&args, caller).map_err(ToolError::new)
        }
        SCHEDULE_CREATE_TOOL => {
            let args = parse_args::<CreateArgs>(tool_name, input).map_err(ToolError::new)?;
            ensure_can_change(call, "create")?;
            let mut input = create_input(&args, caller).map_err(ToolError::new)?;
            pin_start(&mut input, now()).map_err(ToolError::new)?;
            confirm(call, PlannedChange::Create(input), host, now)
        }
        SCHEDULE_EDIT_TOOL => {
            let args = parse_args::<EditArgs>(tool_name, input).map_err(ToolError::new)?;
            let id = args.id.trim().to_string();
            match args.action.trim() {
                "pause" => {
                    ensure_can_pause(call, &id)?;
                    let existing = existing_record(&id).map_err(ToolError::new)?;
                    if existing.status != STATUS_ACTIVE {
                        return Err(ToolError::new(format!("task '{id}' is not active")));
                    }
                    let task = set_status_core(&id, "paused", now()).map_err(ToolError::new)?;
                    (call.changed)();
                    Ok(json!({
                        "status": "paused",
                        "task": summary(&task, caller.session_id),
                        "nextStep": "It will not fire until resumed (ScheduleEdit action resume, or the Scheduled page).",
                    }))
                }
                "resume" => {
                    ensure_can_change(call, "resume")?;
                    let revision = revision_of(&existing_record(&id).map_err(ToolError::new)?);
                    confirm(call, PlannedChange::Resume { id, revision }, host, now)
                }
                "delete" => {
                    ensure_can_change(call, "delete")?;
                    let revision = revision_of(&existing_record(&id).map_err(ToolError::new)?);
                    confirm(call, PlannedChange::Delete { id, revision }, host, now)
                }
                "update" => {
                    ensure_can_change(call, "update")?;
                    let existing = existing_record(&id).map_err(ToolError::new)?;
                    let mut input = edit_input(&args, &existing, caller, host).map_err(ToolError::new)?;
                    pin_start(&mut input, now()).map_err(ToolError::new)?;
                    let revision = revision_of(&existing);
                    confirm(call, PlannedChange::Update { id, input, revision }, host, now)
                }
                other => Err(ToolError::new(format!(
                    "action must be update, pause, resume or delete (got '{other}')"
                ))),
            }
        }
        other => Err(ToolError::new(format!("unknown schedule tool: {other}"))),
    }
}

fn ensure_can_change(call: &ScheduleToolCall<'_>, action: &str) -> Result<(), ToolError> {
    if let ScheduleTurn::Unattended(run) = call.turn {
        return Err(ToolError::new(format!(
            "Scheduled tasks cannot be {action}d in a {run}: nobody is here to confirm, and a run must not \
             schedule more runs. A scheduled run may still pause its own task. Say in your result what you \
             would schedule and why, so the user can set it up."
        )));
    }
    if call.permission_mode == PermissionMode::ReadOnly {
        return Err(ToolError::new(format!(
            "A scheduled task {action} changes what SomniQ will run later, which read-only (Plan) mode does \
             not allow. Describe the schedule, or ask the user to switch the permission mode."
        )));
    }
    if call.turn == ScheduleTurn::Remote {
        return Err(ToolError::new(format!(
            "A scheduled task {action} needs a click on its card in SomniQ's main window on the computer, \
             which this paired device cannot give. Describe the change and ask the user to make it at the \
             computer (in Chat or on the Scheduled tasks page)."
        )));
    }
    Ok(())
}

fn ensure_can_pause(call: &ScheduleToolCall<'_>, id: &str) -> Result<(), ToolError> {
    if call.permission_mode == PermissionMode::ReadOnly {
        return Err(ToolError::new(
            "Pausing a scheduled task changes it, which read-only (Plan) mode does not allow. \
             Ask the user to pause it on the Scheduled page or to switch the permission mode.",
        ));
    }
    if let ScheduleTurn::Unattended(run) = call.turn {
        if call.own_task.as_deref() != Some(id) {
            return Err(ToolError::new(format!(
                "A {run} may pause only the scheduled task it is a run of, not task '{id}'. \
                 Say in your result which task should be paused and why."
            )));
        }
    }
    Ok(())
}

/// Show the card for `change`, wait for the user, and report the outcome.
fn confirm(
    call: &ScheduleToolCall<'_>,
    change: PlannedChange,
    host: &HostLookups<'_>,
    now: impl Fn() -> i64,
) -> Result<Value, ToolError> {
    if call.tool_use_id.is_empty() {
        return Err(ToolError::new(
            "this schedule change needs the user's confirmation, but the tool call has no id to answer",
        ));
    }
    let card = plan_card(&change, &call.caller, now(), host).map_err(ToolError::new)?;
    let digest = card["digest"].as_str().unwrap_or_default().to_string();
    let action = change.action();
    let task_id = change.task_id().map(str::to_string);
    match await_approval(call, change, digest, card)? {
        ApprovalOutcome::Applied(task) => {
            (call.changed)();
            Ok(match (action, task) {
                ("delete", _) | (_, None) => json!({
                    "status": "deleted",
                    "id": task_id,
                    "nextStep": "Tell the user it is gone. Runs already on the task board are not withdrawn.",
                }),
                (_, Some(task)) => {
                    let zone = task.time_zone.clone();
                    let mut task_value = summary(&task, call.caller.session_id);
                    task_value["nextRuns"] = json!(task
                        .next_occurrences
                        .iter()
                        .filter_map(|at| ms(at))
                        .map(|at| local_text(&zone, at))
                        .collect::<Vec<_>>());
                    json!({
                        "status": match action { "create" => "created", "resume" => "resumed", _ => "updated" },
                        "task": task_value,
                        "nextStep": "Tell the user it is saved and when it next runs. It is listed on the Scheduled tasks page, where they can pause, edit or delete it; runs need SomniQ to be open, and each run's file changes wait on the task board for the user to accept.",
                    })
                }
            })
        }
        // A decision, not a failure: it must not count toward runaway guards.
        ApprovalOutcome::Rejected => Ok(json!({
            "status": "declined",
            "action": action,
            "id": task_id,
            "nextStep": "The user declined, so nothing was saved. Do not ask again in this turn, and do not set it up another way (an operating-system scheduler, a startup entry, a looping script). Ask what they want changed.",
        })),
        ApprovalOutcome::Failed(error) => Err(ToolError::new(format!(
            "The user confirmed, but the task could not be saved: {error}"
        ))),
    }
}

/// Register the card, show it, and wait for the decision. Polls so a stopped
/// turn gives up instead of hanging.
fn await_approval(
    call: &ScheduleToolCall<'_>,
    change: PlannedChange,
    digest: String,
    card: Value,
) -> Result<ApprovalOutcome, ToolError> {
    let (sender, receiver) = mpsc::channel();
    call.approvals
        .lock()
        .map_err(|_| ToolError::new("schedule approval registry is unavailable"))?
        .insert(
            call.tool_use_id.to_string(),
            ScheduleApprovalHandle {
                session_id: call.caller.session_id.to_string(),
                digest,
                change,
                sender,
            },
        );
    (call.show_card)(card);
    loop {
        match receiver.recv_timeout(Duration::from_millis(200)) {
            // The click removed the card from the registry when it took it.
            Ok(outcome) => return Ok(outcome),
            Err(RecvTimeoutError::Timeout) => {
                if call.cancelled.load(Ordering::SeqCst) || runtime::is_interrupted() {
                    let withdrawn = call
                        .approvals
                        .lock()
                        .map(|mut pending| pending.remove(call.tool_use_id).is_some())
                        .unwrap_or(true);
                    if withdrawn {
                        return Err(ToolError::interrupted_by_user());
                    }
                    // A click took the card just before Stop and is saving it:
                    // report what it did rather than claim nothing happened.
                    return receiver
                        .recv_timeout(Duration::from_secs(30))
                        .map_err(|_| ToolError::interrupted_by_user());
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Ok(mut pending) = call.approvals.lock() {
                    pending.remove(call.tool_use_id);
                }
                return Err(ToolError::new("the confirmation card was dismissed"));
            }
        }
    }
}

/// What answering a card did, for the command to record.
struct ApprovalResponse {
    session_id: String,
    audit: Value,
    saved: bool,
    error: Option<String>,
}

/// The task a confirmed change is about must be the one the card described.
fn ensure_unchanged(change: &PlannedChange) -> Result<(), String> {
    let Some((id, revision)) = change.revision() else {
        return Ok(());
    };
    let current = read_record(id).map_err(|_| format!("task '{id}' no longer exists"))?;
    if revision_of(&current) != revision {
        return Err(format!(
            "task '{id}' was changed after this card was shown (on the Scheduled page or through another \
             card), so nothing was saved; read it again with ScheduleView before asking again"
        ));
    }
    Ok(())
}

/// Apply the user's decision. The only caller is the main window's click
/// through [`chat_schedule_approval_respond`]; nothing a model calls gets here.
fn respond_to_schedule_approval(
    registry: &ScheduleApprovalRegistry,
    window_label: &str,
    tool_use_id: &str,
    digest: &str,
    approve: bool,
    host: &HostLookups<'_>,
    now: i64,
) -> Result<ApprovalResponse, String> {
    if window_label != MAIN_WINDOW_LABEL {
        return Err("Scheduled tasks can only be confirmed in SomniQ's main window.".into());
    }
    let handle = {
        let mut pending = registry.lock().unwrap_or_else(PoisonError::into_inner);
        match pending.get(tool_use_id) {
            None => return Err("This request is no longer waiting for an answer.".into()),
            // Left waiting: an answer for a different card is not a decision.
            Some(handle) if handle.digest != digest => {
                return Err("This card no longer matches the change it asks about.".into())
            }
            Some(_) => pending
                .remove(tool_use_id)
                .ok_or("This request is no longer waiting for an answer.")?,
        }
    };
    let ScheduleApprovalHandle {
        session_id,
        digest,
        change,
        sender,
    } = handle;
    let mut audit = json!({
        "sessionId": session_id,
        "toolUseId": tool_use_id,
        "action": change.action(),
        "taskId": change.task_id(),
        "digest": digest,
        "decision": if approve { "approve" } else { "reject" },
    });
    if !approve {
        let _ = sender.send(ApprovalOutcome::Rejected);
        return Ok(ApprovalResponse {
            session_id,
            audit,
            saved: false,
            error: None,
        });
    }
    let applied = ensure_unchanged(&change).and_then(|()| match &change {
        PlannedChange::Create(input) => create_core(input.clone(), now, host).map(Some),
        PlannedChange::Update { id, input, .. } => update_core(id, input.clone(), now, host).map(Some),
        PlannedChange::Resume { id, .. } => set_status_core(id, "active", now).map(Some),
        PlannedChange::Delete { id, .. } => super::delete_core(id).map(|()| None),
    });
    let (outcome, saved, error) = match applied {
        Ok(task) => {
            if let Some(task) = task.as_ref() {
                audit["taskId"] = json!(task.id);
            }
            (ApprovalOutcome::Applied(task), true, None)
        }
        Err(error) => (ApprovalOutcome::Failed(error.clone()), false, Some(error)),
    };
    audit["result"] = json!(if saved { "applied" } else { "failed" });
    if let Some(error) = &error {
        audit["error"] = json!(error);
    }
    // The turn may have stopped waiting; what the user confirmed stands.
    let _ = sender.send(outcome);
    Ok(ApprovalResponse {
        session_id,
        audit,
        saved,
        error,
    })
}

/// The user's click on a scheduled-task card in the Chat.
#[tauri::command]
pub async fn chat_schedule_approval_respond(
    app: AppHandle,
    window: tauri::Window,
    chat: State<'_, crate::engine::ChatState>,
    tool_use_id: String,
    digest: String,
    approve: bool,
) -> Result<(), String> {
    let registry = chat.schedule_approvals();
    let label = window.label().to_string();
    let response = crate::blocking::off_main_thread(move || {
        let response = respond_to_schedule_approval(
            &registry,
            &label,
            &tool_use_id,
            &digest,
            approve,
            &host_lookups(),
            now_millis(),
        )?;
        crate::chat_events::record_event(
            &response.session_id,
            "schedule_approval",
            response.audit.clone(),
        );
        Ok(response)
    })
    .await?;
    if response.saved {
        emit_tasks_changed(&app);
    }
    match response.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "../tests/scheduled/agent_tools.rs"]
mod tests;
