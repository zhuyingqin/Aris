//! Bulk jobs in the desktop: running a job's items, saving their results, the
//! Chat tools that start and steer jobs, and the commands the Tasks page uses.
//!
//! A job is planned in a Chat turn (`JobStart`) and approved by the user on a
//! card; from then on the host runs it in the background. Each item gets a
//! short turn of its own with a clean context and read-only tools; the worker
//! reports the item's outcome through `JobItemResult`, the host checks it
//! against the job's schema, writes it to the job's sinks and the ledger, and
//! decides what runs next. Nothing depends on the worker having budget left to
//! save its result, and nothing a website refused is tried another way: the
//! job pauses and says which host refused.
//!
//! The ledger and the rules live in `runtime::bulk_job`. Design:
//! `docs/development-logic/long-running-bulk-work.md` §5.

use super::*;
use runtime::bulk_job::{
    budget_reason, check_against_schema, items_from_text, normalize_spec, render_arguments,
    result_line, stop_reason, ItemOutcome, ItemRow, ItemStatus, JobItemInput, JobRecord, JobSpec,
    JobState, JobStore, JobUsage, PauseReason,
};

pub(crate) const JOB_START_TOOL: &str = "JobStart";
pub(crate) const JOB_STATUS_TOOL: &str = "JobStatus";
pub(crate) const JOB_CONTROL_TOOL: &str = "JobControl";
const ITEM_RESULT_TOOL: &str = "JobItemResult";
/// Tools an item's worker may be given: reading the project and the web. No
/// shell, no writes, no sub-agents; results are saved by the host.
pub(crate) const JOB_WORKER_TOOLS: &[&str] = &[
    "read_file",
    "read_files",
    "read_pdf_pages",
    "glob_search",
    "grep_search",
    "WebFetch",
    "WebSearch",
    "LiteratureSearch",
];
/// Items a `JobStart` call may list inline; longer lists come from a file or
/// a plugin tool.
const MAX_INLINE_ITEMS: usize = 2_000;
/// Item workers running at once across every job of every project.
const GLOBAL_MAX_WORKERS: usize = 8;
const JOBS_CHANGED_EVENT: &str = "bulk-jobs-changed";
const SINK_PANEL_ID: &str = "bulk-job";

pub(crate) fn is_job_tool(name: &str) -> bool {
    matches!(name, JOB_START_TOOL | JOB_STATUS_TOOL | JOB_CONTROL_TOOL)
}

/// `JobStart` waits on the user's card.
pub(crate) fn may_wait_on_card(name: &str) -> bool {
    name == JOB_START_TOOL
}

pub(crate) fn job_tool_specs() -> Vec<tools::ToolSpec> {
    vec![
        tools::ToolSpec {
            name: JOB_START_TOOL,
            description: "Run one instruction over many items in the background (e.g. look up review times for 300 journals, write a reading card for each of 200 papers). Use it instead of working through a long list yourself in this conversation. Give the items (inline, a project file, or a plugin tool that lists them), what to do for each, the JSON Schema of one item's result, the read-only tools a worker may use, and where results go (a project .jsonl file and/or a plugin tool called for every answered item, e.g. a plugin's record tool). The user approves it on a card (when the chat is in Auto-approve it starts at once and the card is only a record); then each item runs in a short turn of its own, results are saved as they arrive, and the job pauses by itself when a website refuses several items in a row or many items in a row get no answer. Returns the job id; follow it with JobStatus.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short title the user sees." },
                    "instruction": { "type": "string", "description": "What to do for each item, written for a worker that sees only this instruction and one item." },
                    "items": { "type": "array", "maxItems": MAX_INLINE_ITEMS, "items": {
                        "type": "object",
                        "properties": { "key": { "type": "string" }, "data": { "type": "object" } },
                        "required": ["key"]
                    }},
                    "itemsFile": { "type": "object", "properties": {
                        "path": { "type": "string", "description": "Project-relative .jsonl, .csv or .txt file." },
                        "keyField": { "type": "string", "description": "Field or column that is each item's key." }
                    }, "required": ["path"] },
                    "itemsFromPluginTool": { "type": "object", "properties": {
                        "plugin": { "type": "string" },
                        "tool": { "type": "string", "description": "The plugin's MCP tool name, as the plugin lists it." },
                        "arguments": { "type": "object" },
                        "itemsPath": { "type": "string", "description": "Dot path to the array of items in the tool's structured result, e.g. items." },
                        "keyField": { "type": "string" }
                    }, "required": ["plugin", "tool", "itemsPath", "keyField"] },
                    "outputSchema": { "type": "object", "description": "JSON Schema (type/properties/required/items/enum) one item's result must satisfy." },
                    "tools": { "type": "array", "items": { "type": "string", "enum": JOB_WORKER_TOOLS } },
                    "sourcePolicy": { "type": "string", "description": "Which sources are acceptable, as the user decided, e.g. 'Only the journal's official ScienceDirect page; no search-engine snippets or archives'." },
                    "sink": { "type": "object", "properties": {
                        "file": { "type": "string", "description": "Project-relative .jsonl file, one line per settled item." },
                        "pluginTool": { "type": "object", "properties": {
                            "plugin": { "type": "string" },
                            "tool": { "type": "string" },
                            "arguments": { "type": "object", "description": "Arguments with placeholders {{item.key}}, {{item.data.x}}, {{result}}, {{result.x}}." }
                        }, "required": ["plugin", "tool", "arguments"] }
                    }},
                    "limits": { "type": "object", "properties": {
                        "itemMaxIterations": { "type": "integer", "minimum": 2, "maximum": 30 },
                        "itemMaxSeconds": { "type": "integer", "minimum": 30, "maximum": 1200 },
                        "concurrency": { "type": "integer", "minimum": 1, "maximum": 8 },
                        "maxJobMinutes": { "type": "integer", "minimum": 1 },
                        "maxJobTokens": { "type": "integer", "minimum": 1 }
                    }},
                    "stop": { "type": "object", "properties": {
                        "refusalsPerHost": { "type": "integer", "minimum": 1 },
                        "noProgressItems": { "type": "integer", "minimum": 3 }
                    }},
                    "model": { "type": "string" }
                },
                "required": ["title", "instruction", "tools"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: JOB_STATUS_TOOL,
            description: "Bulk jobs of this project: without jobId, every job with its state and counts; with jobId, its state, counts, cost, why it paused, a few failed or refused items and a few results.",
            input_schema: json!({
                "type": "object",
                "properties": { "jobId": { "type": "string" } },
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: JOB_CONTROL_TOOL,
            description: "Pause, resume or cancel a bulk job, or put its failed items back in the queue (retry_failed). A job a website refused can only be resumed by the user from the Tasks page.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "jobId": { "type": "string" },
                    "action": { "type": "string", "enum": ["pause", "resume", "cancel", "retry_failed"] }
                },
                "required": ["jobId", "action"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
    ]
}

// ── Store ────────────────────────────────────────────────────────────────────

fn store_path(project_id: &str) -> PathBuf {
    let safe: String = project_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    crate::state::desktop_runtime_dir()
        .join("jobs")
        .join(format!("{safe}.sqlite"))
}

/// The project's ledger. The first open in this process pauses, as
/// interrupted, any job the app was running when it last stopped.
fn open_store(project_id: &str) -> Result<JobStore, String> {
    static RECOVERED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut store = JobStore::open(&store_path(project_id))?;
    let first = RECOVERED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(project_id.to_string());
    if first {
        store.recover_interrupted()?;
    }
    Ok(store)
}

fn emit_changed(app: &AppHandle, project_id: &str, job_id: &str) {
    let _ = app.emit(JOBS_CHANGED_EVENT, json!({ "projectId": project_id, "jobId": job_id }));
}

fn new_job_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    format!("job-{now}-{}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

// ── Runner ───────────────────────────────────────────────────────────────────

struct RunnerHandle {
    stop: Arc<AtomicBool>,
}

fn runners() -> &'static Mutex<HashMap<String, RunnerHandle>> {
    static RUNNERS: OnceLock<Mutex<HashMap<String, RunnerHandle>>> = OnceLock::new();
    RUNNERS.get_or_init(Default::default)
}

fn runner_key(project_id: &str, job_id: &str) -> String {
    format!("{project_id}/{job_id}")
}

fn workers() -> Arc<tokio::sync::Semaphore> {
    static WORKERS: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    Arc::clone(WORKERS.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(GLOBAL_MAX_WORKERS))))
}

/// Stop the job's runner, if one is going; its in-flight items are cancelled
/// and their late results are dropped by the ledger's generation check.
fn stop_runner(project_id: &str, job_id: &str) {
    if let Some(handle) = runners()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&runner_key(project_id, job_id))
    {
        handle.stop.store(true, Ordering::SeqCst);
    }
}

/// Start the job's runner unless one is going.
fn ensure_runner(app: &AppHandle, project_id: &str, project_path: &Path, job_id: &str) {
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut runners = runners().lock().unwrap_or_else(PoisonError::into_inner);
        let key = runner_key(project_id, job_id);
        if runners.contains_key(&key) {
            return;
        }
        runners.insert(key, RunnerHandle { stop: Arc::clone(&stop) });
    }
    let (project_id, project_path, job_id) =
        (project_id.to_string(), project_path.to_path_buf(), job_id.to_string());
    let runner: ItemRunner = {
        let (project_id, project_path) = (project_id.clone(), project_path.clone());
        Arc::new(move |job: &JobRecord, item: &ItemRow, stop: &Arc<AtomicBool>| {
            run_item(&project_id, &project_path, job, item, stop)
        })
    };
    let changed: Changed = {
        let (app, project_id, job_id) = (app.clone(), project_id.clone(), job_id.clone());
        Arc::new(move || emit_changed(&app, &project_id, &job_id))
    };
    tauri::async_runtime::spawn(async move {
        run_job(&project_id, &project_path, &job_id, &stop, runner, changed).await;
        let mut runners = runners().lock().unwrap_or_else(PoisonError::into_inner);
        let key = runner_key(&project_id, &job_id);
        if runners.get(&key).is_some_and(|handle| Arc::ptr_eq(&handle.stop, &stop)) {
            runners.remove(&key);
        }
    });
}

type ItemRun = (JobItemInput, ItemOutcome, JobUsage, u32);
/// Runs one item to its outcome. The real one runs a model turn; tests pass
/// a scripted one.
type ItemRunner = Arc<dyn Fn(&JobRecord, &ItemRow, &Arc<AtomicBool>) -> (ItemOutcome, JobUsage) + Send + Sync>;
/// Tells the UI the job changed.
type Changed = Arc<dyn Fn() + Send + Sync>;

/// Run a job until it is done, paused (by the user, a refusing host, no
/// progress or a budget) or cancelled. Items run `limits.concurrency` at a
/// time; each outcome is delivered to the sinks and settled in the ledger
/// before the stop rules look at it.
async fn run_job(
    project_id: &str,
    project_path: &Path,
    job_id: &str,
    stop: &Arc<AtomicBool>,
    runner: ItemRunner,
    changed: Changed,
) {
    let mut in_flight: tokio::task::JoinSet<ItemRun> = tokio::task::JoinSet::new();
    // A pause the rules called for: no new items, the running ones finish.
    let mut stopping: Option<JobState> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let job = match open_store(project_id).and_then(|store| store.get(job_id)) {
            Ok(Some(job)) if job.state.is_running() => job,
            _ => return,
        };
        if stopping.is_none() {
            stopping = budget_reason(&job.spec.limits, &job.usage)
                .map(|reason| JobState::Paused { reason });
        }
        if stopping.is_none() {
            let free = job.spec.limits.concurrency.saturating_sub(in_flight.len());
            let claimed = open_store(project_id)
                .and_then(|mut store| store.claim(job_id, job.run_seq, free))
                .unwrap_or_default();
            if !claimed.is_empty() {
                changed();
            }
            for item in claimed {
                let Ok(permit) = workers().acquire_owned().await else {
                    return;
                };
                let (job, stop, runner) = (job.clone(), Arc::clone(stop), Arc::clone(&runner));
                in_flight.spawn(async move {
                    let _permit = permit;
                    let run_seq = job.run_seq;
                    let input = JobItemInput { key: item.key.clone(), data: item.data.clone() };
                    let fallback = input.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let (outcome, usage) = runner(&job, &item, &stop);
                        (input, outcome, usage, run_seq)
                    })
                    .await
                    .unwrap_or_else(|error| {
                        (fallback, ItemOutcome::failed(format!("the worker stopped unexpectedly: {error}")), JobUsage::default(), run_seq)
                    })
                });
            }
        }
        if in_flight.is_empty() {
            let finished = match stopping.take() {
                Some(state) => Some(state),
                None => match open_store(project_id).and_then(|store| store.counts(job_id)) {
                    Ok(counts) if counts.todo == 0 && counts.running == 0 => Some(JobState::Done),
                    Ok(_) => None,
                    Err(error) => Some(JobState::Failed { error }),
                },
            };
            if let Some(state) = finished {
                let _ = open_store(project_id).and_then(|mut store| store.set_state(job_id, &state));
                changed();
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        let Some(Ok((item, outcome, usage, run_seq))) = in_flight.join_next().await else {
            continue;
        };
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let outcome = deliver(project_id, project_path, &job, &item, outcome).await;
        let settled = open_store(project_id).and_then(|mut store| {
            store.add_usage(job_id, &usage)?;
            store.settle(job_id, run_seq, &item.key, &outcome)
        });
        changed();
        if settled.is_ok() && stopping.is_none() {
            let window = job.spec.stop.no_progress_items.max(job.spec.stop.refusals_per_host);
            if let Ok(recent) = open_store(project_id).and_then(|store| store.recent_settled(job_id, window)) {
                stopping = stop_reason(&job.spec.stop, &recent).map(|reason| JobState::Paused { reason });
            }
        }
    }
}

/// Save an item's outcome to the job's sinks. The ledger records it either
/// way; a sink that fails turns the item into `failed` (with its result kept)
/// so a retry runs it again.
async fn deliver(
    project_id: &str,
    project_path: &Path,
    job: &JobRecord,
    item: &JobItemInput,
    outcome: ItemOutcome,
) -> ItemOutcome {
    if let Some(file) = &job.spec.sink.file {
        if outcome.status.is_final() {
            if let Err(error) = append_line(&project_path.join(file), &result_line(item, &outcome)) {
                return ItemOutcome { reason: Some(format!("could not write {file}: {error}")), status: ItemStatus::Failed, ..outcome };
            }
        }
    }
    let (Some(sink), ItemStatus::Done, Some(result)) = (&job.spec.sink.plugin_tool, outcome.status, &outcome.result) else {
        return outcome;
    };
    let arguments = render_arguments(&sink.arguments, item, result);
    match call_plugin_tool(project_id, project_path, &sink.plugin, &sink.tool, arguments, &job.session_id).await {
        Ok(_) => outcome,
        Err(error) => ItemOutcome {
            status: ItemStatus::Failed,
            reason: Some(format!("saving through {}.{} failed: {error}", sink.plugin, sink.tool)),
            ..outcome
        },
    }
}

fn append_line(path: &Path, line: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{line}")
}

/// One call to a plugin's MCP tool, the way a plugin panel runs it: only an
/// approved, enabled package's own servers.
async fn call_plugin_tool(
    project_id: &str,
    project_path: &Path,
    plugin: &str,
    tool: &str,
    arguments: Value,
    session_id: &str,
) -> Result<(String, Option<Value>), String> {
    let root = crate::state::plugin_project_root(&project_path.to_path_buf(), project_id);
    let store = Arc::new(runtime::plugins::PluginStore::for_workspace(&root));
    let servers = store.package_mcp_servers(plugin)?;
    if servers.is_empty() {
        return Err(format!("{plugin} is not enabled here, or has no tools"));
    }
    let Value::Object(arguments) = arguments else {
        return Err("tool arguments must be an object".into());
    };
    let plan = runtime::plugins::UiToolRun {
        servers,
        calls: vec![runtime::plugins::UiToolCall { tool: tool.to_string(), arguments: Some(arguments), into: None }],
        package_digest: String::new(),
    };
    let (outcome, _) = crate::plugins::run_panel_tools(
        store,
        plan,
        plugin,
        SINK_PANEL_ID,
        session_id,
        Arc::new(tokio::sync::Notify::new()),
    )
    .await;
    if let Some(error) = outcome.error {
        return Err(error);
    }
    let result = outcome.results.into_iter().next().ok_or("the tool returned nothing")?;
    if result.is_error {
        return Err(result.text.chars().take(500).collect());
    }
    Ok((result.text, result.structured))
}

// ── One item ─────────────────────────────────────────────────────────────────

struct JobObserver {
    cancel: Arc<AtomicBool>,
}

impl aris_executor::StreamObserver for JobObserver {
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
    fn cancel_probe(&self) -> Option<aris_executor::CancelProbe> {
        let cancel = Arc::clone(&self.cancel);
        Some(Arc::new(move || cancel.load(Ordering::SeqCst)))
    }
}

/// The item worker's tools: the job's read-only tools, and `JobItemResult`,
/// which the host checks and keeps instead of running anything.
struct JobItemTools {
    inner: KernelToolExecutor,
    allowed: HashSet<String>,
    schema: Option<Value>,
    verdict: Arc<Mutex<Option<ItemOutcome>>>,
    cancel: Arc<AtomicBool>,
}

impl ToolExecutor for JobItemTools {
    fn execute(&mut self, name: &str, input: &str) -> Result<String, ToolError> {
        self.execute_with_id("", name, input)
    }
    fn execute_with_id(&mut self, id: &str, name: &str, input: &str) -> Result<String, ToolError> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(ToolError::interrupted_by_user());
        }
        if name == ITEM_RESULT_TOOL {
            let outcome = parse_item_result(input, self.schema.as_ref()).map_err(ToolError::new)?;
            *self.verdict.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
            return Ok("Recorded. This item is finished: reply with one short line and stop.".into());
        }
        if !self.allowed.contains(name) {
            return Err(ToolError::new(format!("{name} is not available to this job's workers")));
        }
        self.inner.execute_with_id(id, name, input)
    }
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || self.inner.is_cancelled()
    }
}

/// Check a worker's report. A rejected report is returned to the worker with
/// the reason, so it can correct it within its budget.
fn parse_item_result(input: &str, schema: Option<&Value>) -> Result<ItemOutcome, String> {
    let value: Value = serde_json::from_str(input).map_err(|error| format!("invalid JobItemResult: {error}"))?;
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .and_then(ItemStatus::parse)
        .filter(|status| matches!(status, ItemStatus::Done | ItemStatus::Empty | ItemStatus::Refused | ItemStatus::Failed))
        .ok_or("status must be done, empty, refused or failed")?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(|text| text.trim().chars().take(1_000).collect::<String>())
            .filter(|text| !text.is_empty())
    };
    let result = value.get("result").filter(|result| !result.is_null()).cloned();
    if status == ItemStatus::Done {
        let result = result.as_ref().ok_or("a done item needs its result")?;
        if let Some(schema) = schema {
            check_against_schema(result, schema).map_err(|error| format!("the result does not fit the job's schema: {error}. Correct it and call JobItemResult again."))?;
        }
    } else if text("reason").is_none() {
        return Err(format!("a {} item needs a reason", status.as_str()));
    }
    if status == ItemStatus::Refused && text("host").is_none() {
        return Err("a refused item needs the host that refused it".into());
    }
    let sources = value
        .get("sources")
        .and_then(Value::as_array)
        .map(|sources| sources.iter().take(10).cloned().collect())
        .unwrap_or_default();
    Ok(ItemOutcome {
        status,
        result: if status == ItemStatus::Done { result } else { None },
        reason: text("reason"),
        host: text("host").map(|host| host.to_ascii_lowercase()),
        sources,
    })
}

fn item_result_spec() -> tools::ToolSpec {
    tools::ToolSpec {
        name: ITEM_RESULT_TOOL,
        description: "Report this item's outcome, once, then stop. done: the result (it must fit the job's schema). empty: you checked and there is nothing to report (give the reason). refused: a website refused you (HTTP 401/403/429, robots.txt, a bot check): give the host and do not try another way. failed: you could not finish (give the reason). Give sources (url, short excerpt) for every value you report.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "status": { "type": "string", "enum": ["done", "empty", "refused", "failed"] },
                "result": { "type": "object" },
                "reason": { "type": "string" },
                "host": { "type": "string" },
                "sources": { "type": "array", "items": { "type": "object", "properties": {
                    "url": { "type": "string" }, "excerpt": { "type": "string" }, "kind": { "type": "string" }
                }}}
            },
            "required": ["status"]
        }),
        required_permission: PermissionMode::ReadOnly,
    }
}

fn worker_prompt(spec: &JobSpec) -> String {
    let mut prompt = String::from(
        "You are one worker of a SomniQ bulk job, running unattended. Handle exactly one item: the one in the user message. \
         Use only the tools you have. When you have the outcome, call JobItemResult once and then reply with one short line:\n\
         - done, with a result that fits the output schema, when you found the answer;\n\
         - empty, with the reason, when you checked and there is nothing to report;\n\
         - refused, with the host and the reason, when a website refused you (HTTP 401/403/429, robots.txt, a bot check). Do not try to reach the same content another way;\n\
         - failed, with the reason, when you could not finish.\n\
         Report only values a source you read states; give each source's URL and a short excerpt. Never estimate or invent a value. Nobody will answer questions.",
    );
    if let Some(policy) = &spec.source_policy {
        prompt.push_str(&format!("\n\nSource policy (decided by the user): {policy}"));
    }
    if let Some(schema) = &spec.output_schema {
        prompt.push_str(&format!("\n\nOutput schema of a done result:\n{schema}"));
    }
    prompt
}

fn run_item(
    project_id: &str,
    project_path: &Path,
    job: &JobRecord,
    item: &ItemRow,
    stop: &Arc<AtomicBool>,
) -> (ItemOutcome, JobUsage) {
    let started = Instant::now();
    let mut usage = JobUsage::default();
    let outcome = (|| -> Result<ItemOutcome, String> {
        let (model, _provider, config) = resolve_executor_for_model(job.spec.model.as_deref())?;
        let workspace = project_path.to_path_buf();
        let run = crate::state::begin_plugin_run(&workspace, project_id, format!("job {} item {}", job.id, item.key));
        let context = crate::state::project_run_execution_context(&workspace, project_id, &run)
            .map_err(|error| error.to_string())?;
        let mut specs = tool_specs_for(&[], run.set())
            .into_iter()
            .filter(|spec| job.spec.tools.iter().any(|tool| tool == spec.name))
            .collect::<Vec<_>>();
        let allowed = specs.iter().map(|spec| spec.name.to_string()).collect::<HashSet<_>>();
        specs.push(item_result_spec());
        let specs = aris_chat::chat_tool_specs(specs);
        let verdict = Arc::new(Mutex::new(None));
        let item_session = format!("{}-{}", job.id, item.ordinal);
        let executor = JobItemTools {
            inner: KernelToolExecutor {
                account_access: None,
                session_id: item_session.clone(),
                turn_id: format!("{item_session}-{}", item.attempts),
                turn_agent: None,
                extra_blocked_tools: &[],
                cancelled: Some(Arc::clone(stop)),
                progress_sink: None,
                max_output_tokens: Some(8_000),
                project_execution_context: context,
            },
            allowed,
            schema: job.spec.output_schema.clone(),
            verdict: Arc::clone(&verdict),
            cancel: Arc::clone(stop),
        };
        let policy = aris_chat::permission_policy_for_tools(specs.clone(), PermissionMode::ReadOnly);
        let mut runtime = aris_chat::build_conversation_runtime(
            Session::new(),
            config,
            model,
            true,
            specs,
            Box::new(JobObserver { cancel: Arc::clone(stop) }),
            executor,
            policy,
            vec![worker_prompt(&job.spec)],
            runtime::RuntimeFeatureConfig::default(),
            None,
            None,
        )?
        .with_max_iterations(job.spec.limits.item_max_iterations)
        .with_max_turn_duration(Some(Duration::from_secs(job.spec.limits.item_max_seconds)));
        let message = format!(
            "Item {}:\n{}\n\nTask:\n{}",
            item.key,
            serde_json::to_string_pretty(&item.data).unwrap_or_default(),
            job.spec.instruction
        );
        let turn = runtime.run_turn(message, None);
        let cumulative = runtime.usage().cumulative_usage();
        usage.input_tokens = u64::from(cumulative.input_tokens);
        usage.output_tokens = u64::from(cumulative.output_tokens);
        if let Ok(summary) = &turn {
            usage.model_calls = summary.iterations as u64;
        }
        if let Some(outcome) = verdict.lock().unwrap_or_else(PoisonError::into_inner).take() {
            return Ok(outcome);
        }
        if stop.load(Ordering::SeqCst) {
            return Ok(ItemOutcome::failed("the job was paused or cancelled"));
        }
        Ok(match turn {
            Ok(_) => ItemOutcome::failed("the worker ended without reporting a result with JobItemResult"),
            Err(error) => ItemOutcome::failed(error.to_string()),
        })
    })()
    .unwrap_or_else(ItemOutcome::failed);
    usage.running_secs = started.elapsed().as_secs();
    (outcome, usage)
}

// ── Chat tools ───────────────────────────────────────────────────────────────

struct ApprovalHandle {
    session_id: String,
    digest: String,
    sender: mpsc::Sender<bool>,
}

fn approvals() -> &'static Mutex<HashMap<String, ApprovalHandle>> {
    static APPROVALS: OnceLock<Mutex<HashMap<String, ApprovalHandle>>> = OnceLock::new();
    APPROVALS.get_or_init(Default::default)
}

pub(crate) struct JobToolCall<'a> {
    pub app: &'a AppHandle,
    pub project_id: &'a str,
    pub project_path: &'a Path,
    pub session_id: &'a str,
    pub tool_use_id: &'a str,
    /// Someone at this computer can click a card.
    pub interactive: bool,
    /// The chat is in Auto-approve mode: the user chose not to be asked.
    pub auto_approve: bool,
    pub cancelled: &'a AtomicBool,
    pub show_card: &'a (dyn Fn(Value) + Sync),
}

pub(crate) fn run_job_tool(call: &JobToolCall<'_>, name: &str, input: &str) -> Result<String, ToolError> {
    let value: Value = serde_json::from_str(input).map_err(|error| ToolError::new(format!("invalid {name} input: {error}")))?;
    let output = match name {
        JOB_START_TOOL => job_start(call, value)?,
        JOB_STATUS_TOOL => job_status(call, &value).map_err(ToolError::new)?,
        JOB_CONTROL_TOOL => job_control(call, &value).map_err(ToolError::new)?,
        other => return Err(ToolError::new(format!("unknown job tool {other}"))),
    };
    serde_json::to_string_pretty(&output).map_err(|error| ToolError::new(error.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Approval {
    /// Wait for a click on the card.
    Card,
    /// Auto-approve is on: show the card as a record and start at once.
    Auto,
}

/// How a `JobStart` gets its yes. A run nobody is watching (a background or
/// scheduled turn) gets none, whatever the mode: a job it started would keep
/// running with nobody who chose it.
fn approval_for(interactive: bool, auto_approve: bool) -> Result<Approval, &'static str> {
    match (interactive, auto_approve) {
        (false, _) => Err(
            "A bulk job needs someone in the chat to start it, and nobody is watching this run. Describe the job instead; the user can start it from an interactive chat.",
        ),
        (true, true) => Ok(Approval::Auto),
        (true, false) => Ok(Approval::Card),
    }
}

fn job_start(call: &JobToolCall<'_>, value: Value) -> Result<Value, ToolError> {
    let approval = approval_for(call.interactive, call.auto_approve).map_err(ToolError::new)?;
    let mut spec_value = value.clone();
    if let Value::Object(map) = &mut spec_value {
        for key in ["items", "itemsFile", "itemsFromPluginTool"] {
            map.remove(key);
        }
    }
    let spec: JobSpec = serde_json::from_value(spec_value).map_err(|error| ToolError::new(format!("invalid JobStart: {error}")))?;
    let spec = normalize_spec(spec, JOB_WORKER_TOOLS).map_err(ToolError::new)?;
    let (items, items_source) = resolve_items(call, &value).map_err(ToolError::new)?;
    runtime::bulk_job::check_items(&items).map_err(ToolError::new)?;

    let card = json!({
        "title": spec.title,
        "instruction": spec.instruction,
        "itemCount": items.len(),
        "itemsSource": items_source,
        "sampleItems": items.iter().take(5).map(|item| item.key.clone()).collect::<Vec<_>>(),
        "tools": spec.tools,
        "sourcePolicy": spec.source_policy,
        "outputSchema": spec.output_schema,
        "sink": spec.sink,
        "limits": spec.limits,
        "stop": spec.stop,
        "model": spec.model,
    });
    let digest = runtime::paper_reading::content_sha256(card.to_string().as_bytes());
    let mut card = card;
    card["digest"] = Value::String(digest.clone());

    if approval == Approval::Auto {
        card["autoApproved"] = Value::Bool(true);
        (call.show_card)(card);
    } else if let Some(declined) = wait_for_card(call, card, digest)? {
        return Ok(declined);
    }
    let id = new_job_id();
    let job = open_store(call.project_id)
        .and_then(|mut store| store.create(&id, call.session_id, &spec, &items))
        .map_err(ToolError::new)?;
    ensure_runner(call.app, call.project_id, call.project_path, &id);
    emit_changed(call.app, call.project_id, &id);
    let next_step = match approval {
        Approval::Auto => "Auto-approve is on, so the job started without asking. Tell the user what started and how many items; they can pause or cancel it on the Tasks page. Do not work through the items yourself. Check it with JobStatus when the user asks or later in the conversation.",
        Approval::Card => "The job runs in the background; the user can watch it on the Tasks page. Do not work through the items yourself. Check it with JobStatus when the user asks or later in the conversation.",
    };
    Ok(json!({
        "status": "started",
        "jobId": job.id,
        "items": job.counts.total,
        "approvedBy": match approval { Approval::Auto => "auto-approve", Approval::Card => "user" },
        "nextStep": next_step,
    }))
}

/// Show the card and wait for the user. `Some` is the declined result.
fn wait_for_card(call: &JobToolCall<'_>, card: Value, digest: String) -> Result<Option<Value>, ToolError> {
    let (sender, receiver) = mpsc::channel();
    approvals()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(call.tool_use_id.to_string(), ApprovalHandle { session_id: call.session_id.to_string(), digest, sender });
    (call.show_card)(card);
    let approved = loop {
        match receiver.recv_timeout(Duration::from_millis(200)) {
            Ok(approved) => break approved,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if call.cancelled.load(Ordering::SeqCst) || runtime::is_interrupted() {
                    approvals().lock().unwrap_or_else(PoisonError::into_inner).remove(call.tool_use_id);
                    return Err(ToolError::interrupted_by_user());
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(ToolError::new("the confirmation card was dismissed"));
            }
        }
    };
    Ok((!approved).then(|| {
        json!({
            "status": "declined",
            "nextStep": "The user declined this job. Do not start it again in this turn; ask what to change."
        })
    }))
}

/// The job's items, and a line describing where they came from for the card.
fn resolve_items(call: &JobToolCall<'_>, value: &Value) -> Result<(Vec<JobItemInput>, String), String> {
    let sources = ["items", "itemsFile", "itemsFromPluginTool"]
        .iter()
        .filter(|key| value.get(**key).is_some_and(|value| !value.is_null()))
        .count();
    if sources != 1 {
        return Err("give the items exactly one way: items, itemsFile or itemsFromPluginTool".into());
    }
    if let Some(items) = value.get("items") {
        let items: Vec<JobItemInput> = serde_json::from_value(items.clone()).map_err(|error| error.to_string())?;
        if items.len() > MAX_INLINE_ITEMS {
            return Err(format!("at most {MAX_INLINE_ITEMS} items inline; put longer lists in a file"));
        }
        let count = items.len();
        return Ok((items, format!("{count} items listed in the request")));
    }
    if let Some(file) = value.get("itemsFile") {
        let path = file.get("path").and_then(Value::as_str).ok_or("itemsFile needs a path")?;
        runtime::bulk_job::check_project_relative(path)?;
        let text = fs::read_to_string(call.project_path.join(path)).map_err(|error| format!("could not read {path}: {error}"))?;
        let items = items_from_text(path, &text, file.get("keyField").and_then(Value::as_str))?;
        return Ok((items, format!("the project file {path}")));
    }
    let source = value.get("itemsFromPluginTool").ok_or("no items")?;
    let field = |key: &str| source.get(key).and_then(Value::as_str).map(str::to_string).ok_or(format!("itemsFromPluginTool needs {key}"));
    let (plugin, tool, path, key_field) = (field("plugin")?, field("tool")?, field("itemsPath")?, field("keyField")?);
    let arguments = source.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let (text, structured) = tauri::async_runtime::block_on(call_plugin_tool(
        call.project_id,
        call.project_path,
        &plugin,
        &tool,
        arguments,
        call.session_id,
    ))?;
    let structured = structured
        .or_else(|| serde_json::from_str::<Value>(&text).ok())
        .ok_or("the plugin tool returned no structured data")?;
    let list = path
        .split('.')
        .filter(|part| !part.is_empty())
        .try_fold(&structured, |value, part| value.get(part))
        .and_then(Value::as_array)
        .ok_or_else(|| format!("the tool's result has no array at {path}"))?;
    let items = list
        .iter()
        .map(|entry| {
            let key = entry
                .get(&key_field)
                .map(|key| match key {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .ok_or_else(|| format!("an item has no {key_field}"))?;
            Ok(JobItemInput { key, data: entry.clone() })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((items, format!("{plugin}.{tool}")))
}

fn job_summary(job: &JobRecord) -> Value {
    json!({
        "jobId": job.id,
        "title": job.spec.title,
        "state": job.state,
        "counts": job.counts,
        "usage": job.usage,
        "resultFile": job.spec.sink.file,
        "createdAt": job.created_at,
        "updatedAt": job.updated_at,
    })
}

fn job_status(call: &JobToolCall<'_>, value: &Value) -> Result<Value, String> {
    let store = open_store(call.project_id)?;
    let Some(id) = value.get("jobId").and_then(Value::as_str) else {
        return Ok(json!({ "jobs": store.list()?.iter().map(job_summary).collect::<Vec<_>>() }));
    };
    let job = store.get(id)?.ok_or_else(|| format!("no job {id} in this project"))?;
    let sample = |status: ItemStatus, limit: usize| -> Result<Vec<Value>, String> {
        Ok(store
            .items(id, Some(status), 0, limit)?
            .into_iter()
            .map(|item| json!({ "key": item.key, "result": item.result, "reason": item.reason, "host": item.host }))
            .collect())
    };
    Ok(json!({
        "job": job_summary(&job),
        "failed": sample(ItemStatus::Failed, 5)?,
        "refused": sample(ItemStatus::Refused, 5)?,
        "sampleResults": sample(ItemStatus::Done, 3)?,
    }))
}

fn job_control(call: &JobToolCall<'_>, value: &Value) -> Result<Value, String> {
    let id = value.get("jobId").and_then(Value::as_str).ok_or("jobId is required")?;
    let action = value.get("action").and_then(Value::as_str).ok_or("action is required")?;
    let job = control(call.app, call.project_id, call.project_path, id, action, false)?;
    Ok(json!({ "job": job_summary(&job) }))
}

/// Pause, resume, cancel or retry failed items. `by_user` is a click on the
/// Tasks page: only the user may resume a job a website refused.
fn control(app: &AppHandle, project_id: &str, project_path: &Path, id: &str, action: &str, by_user: bool) -> Result<JobRecord, String> {
    let mut store = open_store(project_id)?;
    let job = store.get(id)?.ok_or_else(|| format!("no job {id} in this project"))?;
    let job = match action {
        "pause" => {
            if !job.state.is_running() {
                return Err("the job is not running".into());
            }
            stop_runner(project_id, id);
            store.set_state(id, &JobState::Paused { reason: PauseReason::User })?
        }
        "cancel" => {
            stop_runner(project_id, id);
            store.set_state(id, &JobState::Canceled)?
        }
        "resume" | "retry_failed" => {
            if let JobState::Paused { reason: PauseReason::Refused { host } } = &job.state {
                if !by_user {
                    return Err(format!(
                        "{host} refused this job's requests, so it paused. Only the user can resume it, from the Tasks page; tell them, and do not reach that content another way."
                    ));
                }
            }
            if matches!(job.state, JobState::Canceled) {
                return Err("a cancelled job cannot be resumed".into());
            }
            if action == "retry_failed" {
                store.retry(id, &[ItemStatus::Failed])?;
            } else if matches!(job.state, JobState::Done) {
                return Err("the job is done; use retry_failed to run its failed items again".into());
            }
            let job = if job.state.is_running() { store.get(id)?.ok_or("no such job")? } else { store.set_state(id, &JobState::Running)? };
            ensure_runner(app, project_id, project_path, id);
            job
        }
        other => return Err(format!("unknown action {other}")),
    };
    emit_changed(app, project_id, id);
    Ok(job)
}

// ── Commands ─────────────────────────────────────────────────────────────────

/// Answer a `JobStart` card. Main window only: nothing a model calls gets here.
#[tauri::command]
pub async fn bulk_job_approval_respond(
    window: tauri::Window,
    tool_use_id: String,
    digest: String,
    approve: bool,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Jobs can only be confirmed in SomniQ's main window.".into());
    }
    let handle = approvals()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&tool_use_id)
        .ok_or("This card is no longer waiting for an answer.")?;
    if handle.digest != digest {
        return Err("The job changed after this card was shown; nothing was started.".into());
    }
    let _ = handle.session_id;
    handle.sender.send(approve).map_err(|_| "The conversation that asked has ended.".to_string())
}

#[tauri::command]
pub async fn bulk_jobs_list(projects: tauri::State<'_, crate::projects::ProjectState>) -> Result<Vec<JobRecord>, String> {
    let (project_id, _) = crate::projects::current_project_binding(&projects)?;
    crate::blocking::off_main_thread(move || open_store(&project_id)?.list()).await
}

#[tauri::command]
pub async fn bulk_job_items(
    projects: tauri::State<'_, crate::projects::ProjectState>,
    job_id: String,
    status: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<Vec<ItemRow>, String> {
    let (project_id, _) = crate::projects::current_project_binding(&projects)?;
    let status = status.as_deref().map(|status| ItemStatus::parse(status).ok_or("unknown status")).transpose()?;
    crate::blocking::off_main_thread(move || {
        open_store(&project_id)?.items(&job_id, status, offset.unwrap_or(0), limit.unwrap_or(100))
    })
    .await
}

#[tauri::command]
pub async fn bulk_job_control(
    app: AppHandle,
    projects: tauri::State<'_, crate::projects::ProjectState>,
    job_id: String,
    action: String,
) -> Result<JobRecord, String> {
    let (project_id, project_path) = crate::projects::current_project_binding(&projects)?;
    crate::blocking::off_main_thread(move || control(&app, &project_id, &project_path, &job_id, &action, true)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Value {
        json!({ "type": "object", "required": ["days"], "properties": { "days": { "type": "integer" } } })
    }

    #[test]
    fn a_worker_report_is_checked_before_the_host_keeps_it() {
        let ok = parse_item_result(r#"{"status":"done","result":{"days":54},"sources":[{"url":"u"}]}"#, Some(&schema())).unwrap();
        assert_eq!(ok.status, ItemStatus::Done);
        assert_eq!(ok.result, Some(json!({"days": 54})));
        assert_eq!(ok.sources.len(), 1);

        let wrong = parse_item_result(r#"{"status":"done","result":{"days":"54"}}"#, Some(&schema())).unwrap_err();
        assert!(wrong.contains("schema"), "{wrong}");
        assert!(parse_item_result(r#"{"status":"done"}"#, None).is_err());
        assert!(parse_item_result(r#"{"status":"empty"}"#, None).unwrap_err().contains("reason"));
        assert!(parse_item_result(r#"{"status":"refused","reason":"403"}"#, None).unwrap_err().contains("host"));
        let refused = parse_item_result(r#"{"status":"refused","reason":"403","host":"WWW.ScienceDirect.com"}"#, None).unwrap();
        assert_eq!(refused.host.as_deref(), Some("www.sciencedirect.com"));
        assert!(parse_item_result(r#"{"status":"running"}"#, None).is_err());
    }

    #[test]
    fn workers_get_only_read_only_tools_and_the_job_tools_are_desktop_tools() {
        for tool in JOB_WORKER_TOOLS {
            assert!(!matches!(*tool, "bash" | "PowerShell" | "write_file" | "edit_file" | "spawn_agent"));
        }
        assert!(is_job_tool(JOB_START_TOOL) && is_job_tool(JOB_STATUS_TOOL) && is_job_tool(JOB_CONTROL_TOOL));
        assert!(!is_job_tool(ITEM_RESULT_TOOL), "the worker's report tool is never offered to Chat");
        assert!(may_wait_on_card(JOB_START_TOOL));
        assert_eq!(job_tool_specs().len(), 3);
    }

    #[test]
    fn auto_approve_starts_a_job_without_the_card_but_never_in_a_run_nobody_watches() {
        assert_eq!(approval_for(true, false), Ok(Approval::Card));
        assert_eq!(approval_for(true, true), Ok(Approval::Auto));
        assert!(approval_for(false, true).is_err());
        assert!(approval_for(false, false).is_err());
    }

    struct EnvGuard(Option<std::ffi::OsString>);
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => std::env::set_var("ARIS_CONFIG_ROOT", value),
                None => std::env::remove_var("ARIS_CONFIG_ROOT"),
            }
        }
    }

    fn job_spec(file: &str) -> JobSpec {
        JobSpec {
            title: "Fill review speed".into(),
            instruction: "Look it up.".into(),
            output_schema: Some(schema()),
            tools: vec!["WebSearch".into()],
            source_policy: None,
            sink: runtime::bulk_job::JobSink { file: Some(file.into()), plugin_tool: None },
            limits: runtime::bulk_job::JobLimits { concurrency: 1, ..Default::default() },
            stop: runtime::bulk_job::StopPolicy { refusals_per_host: 3, no_progress_items: 10 },
            model: None,
        }
    }

    /// The whole loop with a scripted worker: every item runs once, results
    /// reach the file and the ledger, and a host that refuses three items in a
    /// row pauses the job with the rest still waiting.
    #[test]
    fn the_runner_saves_every_outcome_and_pauses_when_a_host_keeps_refusing() {
        let _serial = crate::test_env_lock().lock().unwrap_or_else(PoisonError::into_inner);
        let temp = tempfile::tempdir().unwrap();
        let _env = EnvGuard(std::env::var_os("ARIS_CONFIG_ROOT"));
        std::env::set_var("ARIS_CONFIG_ROOT", temp.path().join("config"));
        let project = temp.path().join("project");
        fs::create_dir_all(&project).unwrap();

        // Items 0..4 answer (item 3 with "nothing there"); from item 5 on a host refuses.
        let items = (0..12)
            .map(|index| JobItemInput { key: format!("j{index:02}"), data: json!({ "n": index }) })
            .collect::<Vec<_>>();
        open_store("proj-runner")
            .unwrap()
            .create("job-a", "chat-1", &job_spec("out/results.jsonl"), &items)
            .unwrap();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&ran);
        let runner: ItemRunner = Arc::new(move |_job: &JobRecord, item: &ItemRow, _stop: &Arc<AtomicBool>| {
            seen.lock().unwrap().push(item.key.clone());
            let index = item.data["n"].as_i64().unwrap();
            let outcome = match index {
                3 => ItemOutcome { status: ItemStatus::Empty, reason: Some("no data".into()), ..ItemOutcome::failed("") },
                0..=4 => ItemOutcome { status: ItemStatus::Done, result: Some(json!({ "days": index })), reason: None, host: None, sources: vec![] },
                _ => ItemOutcome { status: ItemStatus::Refused, host: Some("sd.example".into()), ..ItemOutcome::failed("403") },
            };
            (outcome, JobUsage { input_tokens: 10, output_tokens: 2, model_calls: 1, running_secs: 0 })
        });
        let changes = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&changes);
        let changed: Changed = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        tauri::async_runtime::block_on(run_job(
            "proj-runner",
            &project,
            "job-a",
            &Arc::new(AtomicBool::new(false)),
            runner,
            changed,
        ));

        let job = open_store("proj-runner").unwrap().get("job-a").unwrap().unwrap();
        assert_eq!(job.state, JobState::Paused { reason: PauseReason::Refused { host: "sd.example".into() } });
        assert_eq!((job.counts.done, job.counts.empty, job.counts.refused), (4, 1, 3));
        assert_eq!((job.counts.todo, job.counts.running), (4, 0), "the rest still waits");
        let ran = ran.lock().unwrap().clone();
        assert_eq!(ran.len(), 8, "{ran:?}");
        assert_eq!(job.usage.input_tokens, 80);
        let unique = ran.iter().collect::<HashSet<_>>();
        assert_eq!(unique.len(), ran.len(), "no item ran twice: {ran:?}");
        let lines = fs::read_to_string(project.join("out/results.jsonl")).unwrap();
        assert_eq!(lines.lines().count(), 8, "every settled item has a line");
        assert!(lines.contains("\"days\":2"));
        assert!(changes.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn the_worker_prompt_carries_the_source_policy_and_schema() {
        let spec = JobSpec {
            title: "t".into(),
            instruction: "i".into(),
            output_schema: Some(schema()),
            tools: vec![],
            source_policy: Some("Official pages only".into()),
            sink: Default::default(),
            limits: Default::default(),
            stop: Default::default(),
            model: None,
        };
        let prompt = worker_prompt(&spec);
        assert!(prompt.contains("Official pages only"));
        assert!(prompt.contains("\"days\""));
        assert!(prompt.contains("Do not try to reach the same content another way"));
    }
}
