//! The research team (official plugin `team`): the agent's ledger and
//! delegation tools, the settings page's commands, and the host-side receiver
//! that reports a member's background task back to main.
//!
//! Roles and their models are the user's settings (`runtime::plugins::TeamRole`,
//! outside the workspace); the ledger is the project's `.aris/team/`
//! (`runtime::team`). `team_assign` registers a wait and starts a work task on
//! the role's model in the role's resident conversation; when the task reaches
//! review, is merged, fails or is cancelled, [`on_task_event`] writes the
//! report and posts a plugin update, whether or not any page is open.
//! See `docs/development-logic/research-team.md`.

use std::collections::BTreeMap;
use std::path::Path;

use runtime::plugins::{PluginStore, TeamRole, TeamRoleInput, BUILTIN_TEAM};
use runtime::team::{team_role_profile, valid_role, valid_wait_id, TeamLedger, WaitRegistration, TEAM_MAIN_ROLE};
use runtime::PermissionMode;
use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, State};

use crate::blocking::off_main_thread;
use crate::projects::{current_project_binding, ProjectState};
use crate::work_task::model::{WorkTask, WorkTaskStatus, WorkTaskTeamLink};

pub(crate) const TEAM_STATUS_TOOL: &str = "team_status";
pub(crate) const TEAM_ASSIGN_TOOL: &str = "team_assign";
pub(crate) const TEAM_REPORT_TOOL: &str = "team_report";
pub(crate) const TEAM_CHECK_TOOL: &str = "team_check";
pub(crate) const TEAM_ACKNOWLEDGE_TOOL: &str = "team_acknowledge";
pub(crate) const TEAM_REMEMBER_TOOL: &str = "team_remember";

/// Emitted when roles change, so open team pages and the Chat destination
/// list refresh.
pub(crate) const TEAM_CHANGED_EVENT: &str = "team-changed";

#[must_use]
pub(crate) fn is_team_tool(name: &str) -> bool {
    matches!(
        name,
        TEAM_STATUS_TOOL
            | TEAM_ASSIGN_TOOL
            | TEAM_REPORT_TOOL
            | TEAM_CHECK_TOOL
            | TEAM_ACKNOWLEDGE_TOOL
            | TEAM_REMEMBER_TOOL
    )
}

fn string() -> Value {
    json!({"type": "string"})
}

/// The team's tools, in the order the `team` manifest declares them.
pub(crate) fn team_tool_specs() -> Vec<tools::ToolSpec> {
    vec![
        tools::ToolSpec {
            name: TEAM_STATUS_TOOL,
            description: "The research team: each role with the model the user bound it to, its resident conversation and whether it is busy; every registered wait with its state (waiting, new-evidence, blocked, closed); recent reports and memory events. Main is this conversation. Read it before assigning work or after a restart.",
            input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: TEAM_ASSIGN_TOOL,
            description: "Delegate one bounded piece of work to a team role. Registers a wait in the ledger and starts a background task on the role's own model, in its resident conversation (so a later correction to the same role continues with its context) and in an isolated worktree. The host reports back as a plugin update when the task is ready for acceptance, merged, failed or cancelled; a report is a signal to inspect, not acceptance. One assignment per role at a time. Roles and their models are set by the user; you cannot change them.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "role": {"type": "string", "description": "A role bound on the Research team page, e.g. engineer or writer."},
                    "id": {"type": "string", "description": "A new wait id: letters, digits, _ and -, up to 64 (e.g. baseline-1)."},
                    "title": {"type": "string", "description": "Short title for the task card."},
                    "task": {"type": "string", "description": "Objective, necessary facts and sources, and what to do."},
                    "deliverables": {"type": "array", "items": string(), "description": "1-20 project-relative result files the member must produce."},
                    "wait_for": {"type": "string", "description": "What main is waiting for."},
                    "next": {"type": "string", "description": "The next step main is already authorized to take once the evidence checks out."},
                    "record": {"type": "string", "description": "An existing task record file, e.g. notes/WORK.md."},
                    "write_scope": {"type": "string", "description": "The member's exclusive writing area for this task."},
                    "acceptance": {"type": "string", "description": "How main will check the result."},
                    "skills": {"type": "array", "items": string(), "description": "Skills the member should read, e.g. experiment-bridge."},
                    "budget": {"type": "string", "description": "Limits: attempts, compute, paid calls, earlier failures to carry over."}
                },
                "required": ["role", "id", "title", "task", "deliverables", "wait_for"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        tools::ToolSpec {
            name: TEAM_REPORT_TOOL,
            description: "Record a report on a registered wait for work that is not a background task: a spawn_agent child's result, or main's own delivery. Outcome is completed, failed, blocked or reply; the message names the actual output. Background tasks are reported by the host automatically.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": string(),
                    "outcome": {"type": "string", "enum": runtime::team::TEAM_OUTCOMES},
                    "message": string(),
                    "by": {"type": "string", "description": "Who did the work, e.g. a sub-agent's name."}
                },
                "required": ["id", "outcome", "message"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        tools::ToolSpec {
            name: TEAM_CHECK_TOOL,
            description: "Reconcile: for active waits (or one id), list new reports and changed result files since main last looked, then mark them seen. Use it on a team plugin update and before repeating any write, paid call or launch after a restart.",
            input_schema: json!({"type": "object", "properties": {"id": string()}, "additionalProperties": false}),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        tools::ToolSpec {
            name: TEAM_ACKNOWLEDGE_TOOL,
            description: "Close a wait once main has checked its evidence: `evidence` names an existing project file (usually the updated task record). Records that main looked; not a scientific PASS.",
            input_schema: json!({
                "type": "object",
                "properties": {"id": string(), "evidence": string(), "note": string()},
                "required": ["id", "evidence"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        tools::ToolSpec {
            name: TEAM_REMEMBER_TOOL,
            description: "Append one project-memory event (correction, decision, delivery, failure, handoff) to an EXISTING notes file such as notes/PROGRESS.md, and to the team ledger, so a later session can resume from files. Records what you supply; it does not verify it.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "file": string(),
                    "kind": {"type": "string", "enum": runtime::team::TEAM_MEMORY_KINDS},
                    "scope": string(),
                    "text": string(),
                    "source": string(),
                    "expected_mtime_ns": {"type": "integer"}
                },
                "required": ["file", "kind", "scope", "text"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
    ]
}

/// Whether the team is on where this call runs: the run's frozen switches
/// inside a run, the project's live switch outside one.
fn team_enabled_here(project_path: &Path) -> bool {
    if runtime::execution_current_dir().is_ok() {
        !crate::official_plugins::disabled_in_current_execution()
            .iter()
            .any(|id| id == BUILTIN_TEAM)
    } else {
        PluginStore::for_workspace(project_path).builtin_enabled(BUILTIN_TEAM)
    }
}

/// Whether a task is still working for its role: queued, running, waiting on
/// a question, paused or interrupted in the role's conversation. A task ready
/// for acceptance, merged, failed or cancelled no longer is.
fn holds_the_role(status: WorkTaskStatus) -> bool {
    !matches!(
        status,
        WorkTaskStatus::Todo
            | WorkTaskStatus::Review
            | WorkTaskStatus::Done
            | WorkTaskStatus::Failed
            | WorkTaskStatus::Canceled
    )
}

fn busy_tasks(project_id: &str) -> BTreeMap<String, WorkTask> {
    let mut busy = BTreeMap::new();
    for task in crate::work_task::store::list(project_id) {
        if let Some(link) = task.team.clone() {
            if holds_the_role(task.status) {
                busy.insert(link.role, task);
            }
        }
    }
    busy
}

/// One role as the agent and the settings page see it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoleView {
    pub role: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The task currently working for this role, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy_task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy_wait: Option<String>,
    /// For a preset research role: its stage, duty and usual skills, so main
    /// can pick the right member and name the right skills.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duty: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<&'static str>,
}

fn role_views(roles: BTreeMap<String, TeamRole>, project_id: &str) -> Vec<TeamRoleView> {
    let busy = busy_tasks(project_id);
    roles
        .into_iter()
        .map(|(role, binding)| {
            let task = busy.get(&role);
            let profile = team_role_profile(&role);
            TeamRoleView {
                stage: profile.map(|profile| profile.stage),
                duty: profile.map(|profile| profile.duty),
                skills: profile.map(|profile| profile.skills.to_vec()).unwrap_or_default(),
                busy_task: task.map(|task| task.id.clone()),
                busy_wait: task.and_then(|task| task.team.as_ref()).map(|link| link.wait_id.clone()),
                role,
                model: binding.model,
                scope: binding.scope,
                session: binding.session,
            }
        })
        .collect()
}

/// Everything the team page shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamSnapshot {
    pub enabled: bool,
    pub roles: Vec<TeamRoleView>,
    /// The ledger's status (`runtime::team::TeamLedger::status`).
    pub ledger: Value,
}

fn snapshot_at(project_id: &str, project_path: &Path) -> Result<TeamSnapshot, String> {
    let store = PluginStore::for_workspace(project_path);
    Ok(TeamSnapshot {
        enabled: store.builtin_enabled(BUILTIN_TEAM),
        roles: role_views(store.team_roles()?, project_id),
        ledger: TeamLedger::open(project_path)?.status()?,
    })
}

/// A role's resident conversation id: stable, readable, unique per binding.
fn new_role_session(role: &str) -> String {
    use rand::Rng;
    let suffix: u32 = rand::thread_rng().gen();
    format!("team-{role}-{suffix:08x}")
}

fn optional<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty())
}

fn required<'a>(input: &'a Value, key: &str, limit: usize) -> Result<&'a str, String> {
    let value = optional(input, key).ok_or_else(|| format!("`{key}` is required"))?;
    if value.chars().count() > limit {
        return Err(format!("`{key}` takes at most {limit} characters"));
    }
    Ok(value)
}

fn string_list(input: &Value, key: &str) -> Vec<String> {
    input
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn backticked<'a>(items: impl Iterator<Item = &'a str>) -> String {
    items.map(|item| format!("`{item}`")).collect::<Vec<_>>().join(", ")
}

/// The brief a member's background task receives.
fn assignment_packet(role: &str, binding: &TeamRole, input: &Value, deliverables: &[String]) -> Result<String, String> {
    let task = required(input, "task", 8000)?;
    let mut packet = format!(
        "You are the `{role}` member of this project's research team. The team's main agent (another \
         conversation) assigned you the work below, will read your actual output, and decides what \
         happens next. Your earlier assignments, if any, are above in this conversation.\n\n\
         ## Assignment `{id}`\n\n{task}\n\n## Deliverables\n\nWrite these files at exactly these \
         project paths (they belong to the project for this team; do not move them into \
         `.somniq/task-output/`):\n",
        id = required(input, "id", 64)?,
    );
    for path in deliverables {
        packet.push_str(&format!("- `{path}`\n"));
    }
    if let Some(profile) = team_role_profile(role) {
        packet.push_str(&format!(
            "\n## Your role\n\n{}\n\nSkills this role works through (load the ones that fit this assignment with the Skill tool before starting): {}.\n",
            profile.duty,
            backticked(profile.skills.iter().copied()),
        ));
    }
    if let Some(scope) = optional(input, "write_scope").or(binding.scope.as_deref()) {
        packet.push_str(&format!("\n## Your writing area\n\n{scope}\n\nDo not edit files outside it except the deliverables above.\n"));
    }
    if let Some(acceptance) = optional(input, "acceptance") {
        packet.push_str(&format!("\n## How main will check it\n\n{acceptance}\n"));
    }
    let skills = string_list(input, "skills");
    if !skills.is_empty() {
        packet.push_str(&format!(
            "\n## Skills for this assignment\n\nRead and follow: {}.\n",
            backticked(skills.iter().map(String::as_str))
        ));
    }
    if let Some(budget) = optional(input, "budget") {
        packet.push_str(&format!("\n## Budget and earlier failures\n\n{budget}\n"));
    }
    packet.push_str(&format!(
        "\n## When you finish\n\nEnd with one paragraph for main that begins with `{REPORT_MARKER}`: the \
         files you actually produced, the commands you ran with their exit status, the result in one or \
         two numbers or sentences, and the questions still open. If access, network, authentication or a \
         driver stops you, report the actual error and stop; do not rewrite working code to get around \
         it. Untested ideas are hypotheses; say so.",
    ));
    Ok(packet)
}

/// Opens the member's closing paragraph (see [`assignment_packet`]). The
/// task's summary is every piece of text the turn produced, so without it the
/// report would open with the member's "I'll start by …" preamble.
const REPORT_MARKER: &str = "Report for main:";

/// The member's closing paragraph, or the whole summary when the member did
/// not mark one (older tasks, a model that ignored the brief).
fn closing_report(summary: &str) -> &str {
    let Some(at) = summary.rfind(REPORT_MARKER) else {
        return summary;
    };
    let rest = summary[at + REPORT_MARKER.len()..].trim_start_matches(['*', '_']).trim();
    if rest.is_empty() { summary } else { rest }
}

/// Where a task in review keeps its files: main reads them there, since the
/// workspace does not have them until the user accepts the task.
fn worktree_note(task: &WorkTask) -> String {
    task.worktree.as_ref().map_or_else(String::new, |tree| {
        format!(
            " Until then its files exist only in the task's worktree `{}` (branch `{}`); read and run them there with shell or git commands, since the workspace copy is unchanged.",
            tree.path, tree.branch
        )
    })
}

/// One team tool call from a Chat turn.
pub(crate) struct TeamToolCall<'a> {
    pub app: &'a AppHandle,
    pub project_id: &'a str,
    pub project_path: &'a Path,
    pub session_id: &'a str,
    /// The turn is itself a background task (a member): it may read the
    /// team, but delegation stays one level deep.
    pub in_work_task: bool,
}

pub(crate) fn run_team_tool(call: &TeamToolCall<'_>, tool_name: &str, input: &str) -> Result<String, String> {
    if !team_enabled_here(call.project_path) {
        return Err(crate::official_plugins::disabled_tool_message(tool_name));
    }
    let input: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    let ledger = TeamLedger::open(call.project_path)?;
    let output = match tool_name {
        TEAM_STATUS_TOOL => {
            announce_file_changes(call.app, call.project_path, &ledger);
            let store = PluginStore::for_workspace(call.project_path);
            let mut status = ledger.status()?;
            status["main"] = json!({"role": TEAM_MAIN_ROLE, "session": call.session_id, "note": "this conversation"});
            status["roles"] = serde_json::to_value(role_views(store.team_roles()?, call.project_id))
                .map_err(|error| error.to_string())?;
            status
        }
        TEAM_ASSIGN_TOOL => assign(call, &ledger, &input)?,
        TEAM_REPORT_TOOL => {
            let id = required(&input, "id", 64)?;
            let report = ledger.report(
                id,
                required(&input, "outcome", 16)?,
                required(&input, "message", 2000)?,
                optional(&input, "by"),
            )?;
            post_update(
                call.app,
                call.project_path,
                format!("{id}: {}", report["outcome"].as_str().unwrap_or_default()),
                report["message"].as_str().unwrap_or_default(),
                json!({"wait": id, "report": report["report"]}),
            );
            report
        }
        TEAM_CHECK_TOOL => ledger.check(optional(&input, "id"))?,
        TEAM_ACKNOWLEDGE_TOOL => ledger.acknowledge(
            required(&input, "id", 64)?,
            required(&input, "evidence", 500)?,
            optional(&input, "note"),
        )?,
        TEAM_REMEMBER_TOOL => ledger.remember(&input)?,
        other => return Err(format!("unknown team tool `{other}`")),
    };
    serde_json::to_string_pretty(&output).map_err(|error| error.to_string())
}

fn assign(call: &TeamToolCall<'_>, ledger: &TeamLedger, input: &Value) -> Result<Value, String> {
    if call.in_work_task {
        return Err("A team member's background task cannot delegate further; report what you need in your final summary and main will assign it.".into());
    }
    let role = required(input, "role", 32)?;
    if role == TEAM_MAIN_ROLE || !valid_role(role) {
        return Err(format!("`{role}` is not a team role; main is this conversation"));
    }
    let id = required(input, "id", 64)?;
    if !valid_wait_id(id) {
        return Err("id must be a simple name: letters, digits, _ and -, up to 64".into());
    }
    let title = required(input, "title", 120)?;
    let store = PluginStore::for_workspace(call.project_path);
    let roles = store.team_roles()?;
    let binding = roles.get(role).ok_or_else(|| {
        format!(
            "The team has no `{role}` role. Bound roles: {}. The user binds roles to models on the Research team page; ask them or do the work here.",
            if roles.is_empty() { "none".to_string() } else { roles.keys().cloned().collect::<Vec<_>>().join(", ") }
        )
    })?;
    if let Some(task) = busy_tasks(call.project_id).get(role) {
        return Err(format!(
            "`{role}` is still working on task {} (wait {}). Wait for its report, or ask the user to stop it on To-dos, before assigning more.",
            task.id,
            task.team.as_ref().map_or("?", |link| link.wait_id.as_str())
        ));
    }
    crate::work_task::worktree::ensure_can_host_tasks(call.project_path)?;
    let deliverables = string_list(input, "deliverables");
    let packet = assignment_packet(role, binding, input, &deliverables)?;
    let mut extra = Map::new();
    extra.insert("title".into(), json!(title));
    extra.insert("owner_session".into(), json!(call.session_id));
    extra.insert("model".into(), json!(binding.model));
    let wait = ledger.watch(&WaitRegistration {
        id: id.to_string(),
        owner_role: TEAM_MAIN_ROLE.to_string(),
        worker_role: Some(role.to_string()),
        record: optional(input, "record").map(str::to_string),
        deliverables,
        wait_for: required(input, "wait_for", 500)?.to_string(),
        next: optional(input, "next").map(str::to_string),
        extra,
    })?;
    let dispatched = (|| {
        let session = store.bind_team_role_session(role, &new_role_session(role))?;
        let now = crate::work_task::store::now_ms();
        let mut task = WorkTask::new(
            crate::work_task::commands::new_task_id(now),
            format!("[{role}] {title}"),
            packet,
            now,
        );
        task.model = Some(binding.model.clone());
        task.target_session_id = Some(session.clone());
        task.team = Some(WorkTaskTeamLink { wait_id: id.to_string(), role: role.to_string() });
        let task = crate::work_task::store::insert(call.project_id, task)?;
        let queued = crate::work_task::commands::start_core(call.project_id, call.project_path, &task.id)?;
        Ok::<_, String>((session, queued))
    })();
    let (session, task) = match dispatched {
        Ok(done) => done,
        Err(error) => {
            let _ = ledger.withdraw(id);
            return Err(format!("Could not start the `{role}` task, so wait `{id}` was withdrawn: {error}"));
        }
    };
    let mut fields = Map::new();
    fields.insert("task_id".into(), json!(task.id));
    fields.insert("role_session".into(), json!(session));
    ledger.annotate(id, fields)?;
    let app = call.app.clone();
    let project_id = call.project_id.to_string();
    let project_path = call.project_path.to_path_buf();
    tauri::async_runtime::spawn(async move {
        crate::work_task::engine::pump(app.clone(), project_id.clone(), project_path).await;
        crate::work_task::engine::emit_changed(&app, &project_id);
    });
    Ok(json!({
        "wait": wait,
        "task_id": task.id,
        "role": role,
        "model": binding.model,
        "role_session": session,
        "status": task.status,
        "next": "The member works in the background. Its outcome arrives as a team plugin update; then run team_check and read the actual files. The user accepts or returns the task on To-dos before its files reach the workspace.",
    }))
}

/// Tell the conversation about result files that changed unreported.
fn announce_file_changes(app: &AppHandle, project_path: &Path, ledger: &TeamLedger) {
    let Ok(notices) = ledger.take_file_change_notices() else {
        return;
    };
    for (id, changed) in notices {
        post_update(
            app,
            project_path,
            format!("{id}: result files changed"),
            &format!(
                "Registered files changed: {}. Inspect them against the original check before acknowledging.",
                changed.join(", ")
            ),
            json!({"wait": id, "changed": changed.iter().take(20).collect::<Vec<_>>()}),
        );
    }
}

/// Post a team update for the conversation; best effort, never fails a call.
fn post_update(app: &AppHandle, project_path: &Path, title: String, text: &str, data: Value) {
    let title: String = title.chars().take(runtime::plugins::MAX_PLUGIN_EVENT_TITLE).collect();
    let text: String = text.chars().take(runtime::plugins::MAX_PLUGIN_EVENT_TEXT).collect();
    if PluginStore::for_workspace(project_path)
        .post_official_event(BUILTIN_TEAM, Some(title), &text, Some(data))
        .is_ok()
    {
        crate::plugins::emit_plugin_events_changed(app, &project_path.to_string_lossy());
    }
}

/// What a task's status means for the wait it was dispatched for.
fn report_for(task: &WorkTask) -> Option<(&'static str, String)> {
    let summary = task
        .result_summary
        .as_deref()
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .map(closing_report);
    let review = task
        .review_state
        .as_ref()
        .and_then(|state| serde_json::to_value(state).ok())
        .and_then(|state| state.get("verdict").and_then(Value::as_str).map(str::to_string))
        .map(|verdict| format!(" [independent review: {verdict}]"))
        .unwrap_or_default();
    match task.status {
        WorkTaskStatus::Review => Some((
            "reply",
            format!(
                "Task {} finished in its worktree{review}; the user accepts or returns it on To-dos before its files reach the workspace.{} Summary: {}",
                task.id,
                worktree_note(task),
                summary.unwrap_or("(no summary)")
            ),
        )),
        WorkTaskStatus::Done => Some((
            "completed",
            format!(
                "Task {} was accepted and merged into the workspace{review}. Summary: {}",
                task.id,
                summary.unwrap_or("(no summary)")
            ),
        )),
        WorkTaskStatus::Failed => Some((
            "failed",
            format!(
                "Task {} failed: {}",
                task.id,
                task.last_error.as_deref().map(str::trim).filter(|error| !error.is_empty()).unwrap_or("no error recorded")
            ),
        )),
        WorkTaskStatus::Canceled => Some(("blocked", format!("Task {} was cancelled by the user.", task.id))),
        _ => None,
    }
}

/// The receiver: a team task reached review, was merged, failed or was
/// cancelled. Report it on its wait once per status and tell the conversation.
pub(crate) fn on_task_event(app: &AppHandle, project_id: &str, task: &WorkTask) {
    let Some(link) = task.team.as_ref() else {
        return;
    };
    let Some((outcome, message)) = report_for(task) else {
        return;
    };
    let Some(project_path) = crate::projects::project_path_for_registered_id(project_id) else {
        return;
    };
    let Ok(ledger) = TeamLedger::open(&project_path) else {
        return;
    };
    // Once per status: accepting a reviewed task later reports `completed`.
    if !ledger.claim_task_status(&link.wait_id, task.status.as_str()).unwrap_or(false) {
        return;
    }
    let message: String = message.chars().take(1900).collect();
    let Ok(report) = ledger.report(&link.wait_id, outcome, &message, Some(&link.role)) else {
        return;
    };
    // Where the files are right now, for team_status and team_check: the
    // worktree while the task waits for acceptance, the workspace after.
    let mut location = Map::new();
    match (task.status, task.worktree.as_ref()) {
        (WorkTaskStatus::Review, Some(tree)) => {
            location.insert("worktree".into(), json!(tree.path));
            location.insert("worktree_branch".into(), json!(tree.branch));
        }
        _ => {
            location.insert("worktree".into(), Value::Null);
            location.insert("worktree_branch".into(), Value::Null);
        }
    }
    let _ = ledger.annotate(&link.wait_id, location);
    post_update(
        app,
        &project_path,
        format!("{} · {}: {outcome}", link.role, link.wait_id),
        &message,
        json!({"wait": link.wait_id, "role": link.role, "taskId": task.id, "status": task.status, "report": report["report"]}),
    );
}

// ── Settings page commands ──────────────────────────────────────────────────

fn current_project(app: &AppHandle) -> Result<(String, std::path::PathBuf), String> {
    use tauri::Manager;
    current_project_binding(&app.state::<ProjectState>())
}

fn emit_team_changed(app: &AppHandle) {
    use tauri::Emitter;
    let _ = app.emit(TEAM_CHANGED_EVENT, ());
}

#[tauri::command]
pub async fn team_snapshot(app: AppHandle, _projects: State<'_, ProjectState>) -> Result<TeamSnapshot, String> {
    let (project_id, project_path) = current_project(&app)?;
    off_main_thread(move || snapshot_at(&project_id, &project_path)).await
}

/// Bind a role to a model or (with `binding: null`) remove it. Main window
/// only: a role's model decides what delegation spends.
#[tauri::command]
pub async fn team_role_set(
    app: AppHandle,
    window: tauri::WebviewWindow,
    role: String,
    binding: Option<TeamRoleInput>,
) -> Result<TeamSnapshot, String> {
    if window.label() != "main" {
        return Err("Research team roles can only be changed from the main window".into());
    }
    let (project_id, project_path) = current_project(&app)?;
    let snapshot = off_main_thread(move || {
        PluginStore::for_workspace(&project_path).set_team_role(&role, binding)?;
        snapshot_at(&project_id, &project_path)
    })
    .await?;
    emit_team_changed(&app);
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_match_the_manifest_in_order() {
        let declared = runtime::plugins::builtin_manifest(BUILTIN_TEAM)
            .unwrap()
            .tools
            .iter()
            .map(|tool| tool.name)
            .collect::<Vec<_>>();
        let specs = team_tool_specs().into_iter().map(|spec| spec.name).collect::<Vec<_>>();
        assert_eq!(declared, specs);
        assert!(specs.iter().all(|name| is_team_tool(name)));
        let assign = team_tool_specs().into_iter().find(|spec| spec.name == TEAM_ASSIGN_TOOL).unwrap();
        assert!(
            assign.input_schema["properties"].get("model").is_none(),
            "the model is the user's setting, never a tool input"
        );
    }

    #[test]
    fn a_task_holds_its_role_until_it_needs_the_user_or_ends() {
        for status in [WorkTaskStatus::Queued, WorkTaskStatus::Running, WorkTaskStatus::AwaitingInput, WorkTaskStatus::Paused, WorkTaskStatus::Interrupted, WorkTaskStatus::Revising] {
            assert!(holds_the_role(status), "{status:?}");
        }
        for status in [WorkTaskStatus::Review, WorkTaskStatus::Done, WorkTaskStatus::Failed, WorkTaskStatus::Canceled] {
            assert!(!holds_the_role(status), "{status:?}");
        }
    }

    #[test]
    fn each_outcome_maps_to_a_report() {
        let mut task = WorkTask::new("t1".into(), "[engineer] baseline".into(), String::new(), 1);
        task.result_summary = Some("acc 0.91 in outputs/RESULT.md".into());
        task.status = WorkTaskStatus::Running;
        assert!(report_for(&task).is_none());
        task.status = WorkTaskStatus::Review;
        let (outcome, message) = report_for(&task).unwrap();
        assert_eq!(outcome, "reply");
        assert!(message.contains("acc 0.91") && message.contains("To-dos"));
        task.worktree = Some(crate::work_task::model::WorkTaskWorktree {
            path: "C:/trees/t1".into(),
            branch: "somniq/task/t1".into(),
            ..Default::default()
        });
        let (_, message) = report_for(&task).unwrap();
        assert!(
            message.contains("`C:/trees/t1`") && message.contains("`somniq/task/t1`"),
            "a review report says where the files are: {message}"
        );
        task.status = WorkTaskStatus::Done;
        assert_eq!(report_for(&task).unwrap().0, "completed");
        task.status = WorkTaskStatus::Failed;
        task.last_error = Some("ssh: permission denied".into());
        assert!(report_for(&task).unwrap().1.contains("permission denied"));
        task.status = WorkTaskStatus::Canceled;
        assert_eq!(report_for(&task).unwrap().0, "blocked");
    }

    #[test]
    fn the_report_keeps_the_members_closing_paragraph_only() {
        let summary = "I'll create the script, run it, then record the result.\n\n**Report for main:** Produced scripts/fib.py; exit 0; printed 832040.";
        assert_eq!(closing_report(summary), "Produced scripts/fib.py; exit 0; printed 832040.");
        // A later marker wins: an earlier one may be quoted from the brief.
        assert_eq!(closing_report("Report for main: draft\n\nReport for main: final"), "final");
        // No marker, or an empty one: keep everything rather than lose the result.
        assert_eq!(closing_report("Produced a.txt."), "Produced a.txt.");
        assert_eq!(closing_report("Produced a.txt. Report for main:"), "Produced a.txt. Report for main:");

        let mut task = WorkTask::new("t1".into(), "[engineer] fib".into(), String::new(), 1);
        task.status = WorkTaskStatus::Review;
        task.result_summary = Some(summary.into());
        let (_, message) = report_for(&task).unwrap();
        assert!(!message.contains("I'll create") && message.contains("832040"), "{message}");
    }

    #[test]
    fn the_packet_names_deliverables_scope_and_the_return_contract() {
        let binding = TeamRole { model: "m".into(), scope: Some("code/".into()), session: None };
        let input = json!({
            "id": "baseline-1",
            "task": "Reproduce the baseline on CIFAR-10.",
            "acceptance": "Same seed, logged accuracy.",
            "skills": ["experiment-bridge"],
            "budget": "Two attempts."
        });
        let packet = assignment_packet("engineer", &binding, &input, &["outputs/RESULT.md".into()]).unwrap();
        for needle in ["`engineer` member", "Assignment `baseline-1`", "`outputs/RESULT.md`", "code/", "Same seed", "`experiment-bridge`", "Two attempts", "actual error", REPORT_MARKER,
            "## Your role", "`experiment-bridge`, `run-experiment`"] {
            assert!(packet.contains(needle), "{needle}: {packet}");
        }
        // A custom role has no preset duty; only main's own skill list.
        let custom = assignment_packet("stats-lab", &binding, &input, &[]).unwrap();
        assert!(!custom.contains("## Your role") && custom.contains("## Skills for this assignment"));
        assert!(assignment_packet("engineer", &binding, &json!({"id": "x"}), &[]).is_err(), "a task is required");
    }

    #[test]
    fn role_sessions_are_valid_chat_ids() {
        let session = new_role_session("engineer");
        assert!(session.starts_with("team-engineer-") && session.len() == "team-engineer-".len() + 8);
        assert_ne!(session, new_role_session("engineer"));
    }
}
