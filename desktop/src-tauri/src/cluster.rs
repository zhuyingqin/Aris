//! Multi-machine compute (official plugin `cluster`): one verification task
//! split into shards that run on this computer and on paired computers.
//!
//! The pure parts — expanding a spec into shards, choosing nodes, retry and
//! generation rules, the summary — live in `compute::batch`. This module is
//! the desktop's driver around them:
//!
//! - the agent tools (`cluster_status`, `cluster_run`, `cluster_wait`,
//!   `cluster_cancel`) and the approval card `cluster_run` waits on;
//! - a background pump that reconciles running attempts against the ordinary
//!   compute job ledger, places queued shards on free nodes and submits them
//!   from the batch's single source snapshot;
//! - the commands the "Multi-machine" page uses.
//!
//! Paired computers come from Remote Control's computer pairing; nothing here
//! widens what a pairing allows. Each attempt is an ordinary Compute Job, so
//! the wire protocol is unchanged. See
//! `docs/development-logic/distributed-compute.md`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use compute::{
    apply_placement_environment, expand_shards, shard_job, AttemptResult, BatchMode, BatchRecord,
    BatchSource, BatchSpec, BatchStatus, BatchStore, BatchSummary, ComputeJobId, ComputeJobRequest,
    ComputeJobStatus, ComputeLogStream, ComputeResourceLimits, ComputeTarget, ComputeWorkload,
    NodeAvailability, Placement, ShardResources, ShardState, LOCAL_NODE_ID, MAX_RETRIES, OWNER_BUSY,
};
use runtime::plugins::{PluginStore, BUILTIN_CLUSTER};
use runtime::{PermissionMode, ToolError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::blocking::off_main_thread;
use crate::compute::{self as host, ComputeBundle};
use crate::projects::{current_project_binding, ProjectState};

pub(crate) const CLUSTER_STATUS_TOOL: &str = "cluster_status";
pub(crate) const CLUSTER_RUN_TOOL: &str = "cluster_run";
pub(crate) const CLUSTER_WAIT_TOOL: &str = "cluster_wait";
pub(crate) const CLUSTER_CANCEL_TOOL: &str = "cluster_cancel";

/// Emitted whenever a batch changes, so the Multi-machine page refreshes.
pub(crate) const CLUSTER_CHANGED_EVENT: &str = "cluster-changed";

const SOURCE_FILE: &str = "source.zip";
const RUNS_DIR: &str = "runs";
const PUMP_INTERVAL: Duration = Duration::from_millis(1500);
/// A worker that refused for being full is skipped for this long.
const CAPACITY_COOLDOWN: Duration = Duration::from_secs(20);
/// A worker whose owner needed the computer back is skipped for this long.
const OWNER_BUSY_COOLDOWN: Duration = Duration::from_mins(3);
/// A remote attempt with no result this long past its own timeout is lost,
/// whatever the transport says: the lease every attempt carries.
const REMOTE_RESULT_GRACE: Duration = Duration::from_mins(10);
/// No automatic reconnect this soon after the app started: a reconnect reads
/// the keychain, which must not prompt during startup.
const RECONNECT_AFTER_START: Duration = Duration::from_secs(20);
/// At most one automatic reconnect per computer this often.
const RECONNECT_EVERY: Duration = Duration::from_secs(60);
/// How long a sample of this computer's memory and GPUs is reused.
const LOCAL_CAPACITY_MAX_AGE: Duration = Duration::from_mins(5);
/// A local attempt whose record is still open but which is not running here
/// any more (the app restarted) is declared lost after this long.
const LOCAL_ORPHAN_AFTER: Duration = Duration::from_secs(120);
const DEFAULT_WAIT_SECS: u64 = 600;
const MAX_WAIT_SECS: u64 = 1800;
const STDERR_TAIL_CHARS: usize = 2000;

#[must_use]
pub(crate) fn is_cluster_tool(name: &str) -> bool {
    matches!(
        name,
        CLUSTER_STATUS_TOOL | CLUSTER_RUN_TOOL | CLUSTER_WAIT_TOOL | CLUSTER_CANCEL_TOOL
    )
}

/// `cluster_run` waits on the user's card.
pub(crate) fn may_wait_on_card(name: &str) -> bool {
    name == CLUSTER_RUN_TOOL
}

fn workload_schema() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "kind": {"const": "python"},
                    "entrypoint": {"type": "string", "description": "Project-relative script."},
                    "args": {"type": "array", "items": {"type": "string"}, "description": "May contain {param} placeholders filled per shard."},
                    "interpreter": {"type": "string"}
                },
                "required": ["kind", "entrypoint"]
            },
            {
                "type": "object",
                "properties": {
                    "kind": {"const": "command"},
                    "executable": {"type": "string"},
                    "args": {"type": "array", "items": {"type": "string"}, "description": "May contain {param} placeholders filled per shard."}
                },
                "required": ["kind", "executable"]
            },
            {
                "type": "object",
                "properties": {
                    "kind": {"const": "notebook"},
                    "notebook_path": {"type": "string"},
                    "kernel": {"type": "string"},
                    "parameters": {"type": "object"},
                    "stop_on_error": {"type": "boolean"}
                },
                "required": ["kind", "notebook_path"]
            }
        ]
    })
}

/// The cluster's tools, in the order the `cluster` manifest declares them.
pub(crate) fn cluster_tool_specs() -> Vec<tools::ToolSpec> {
    vec![
        tools::ToolSpec {
            name: CLUSTER_STATUS_TOOL,
            description: "Multi-machine compute: this computer and the paired computers (Remote Control) that can take batch shards — online state, free slots, CPUs — and recent batches with their shard counts. Read it before cluster_run.",
            input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: CLUSTER_RUN_TOOL,
            description: "Run one verification task as a batch spread over this computer and paired computers. mode `sweep`: the same workload over the Cartesian product of `matrix` (seeds, configs); each shard gets {param} placeholders filled in its args and SOMNIQ_PARAM_<NAME>, SOMNIQ_SHARD_INDEX and SOMNIQ_SHARD_COUNT in its environment. mode `replicate`: the same unchanged job on `replicas` different machines, then artifacts (SHA-256) and metrics are compared — use it to check that a result reproduces across machines. The project is snapshotted once, so every shard runs the same code. Jobs report metrics by printing `SOMNIQ_METRIC name=value` lines or writing somniq-metrics.json. A worker that disappears (or whose owner needs it back) has its shards moved; a failure of the code itself is recorded, and rerun only if `retries` asks for it. Declare `resources` when a shard needs more than its fair share: it is then placed only where those CPUs, memory and GPUs are free, gets OMP/MKL/OPENBLAS thread counts set to its CPUs, a hard memory limit, and CUDA_VISIBLE_DEVICES for its GPUs. The user approves the batch on a card (in Auto-approve it starts at once). Returns at once with the batch id; a plugin update arrives when it finishes; read results with cluster_wait.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "displayName": {"type": "string"},
                    "mode": {"type": "string", "enum": ["sweep", "replicate"]},
                    "workload": workload_schema(),
                    "workingDirectory": {"type": "string", "description": "Project-relative; default the project root."},
                    "environment": {"type": "object", "additionalProperties": {"type": "string"}},
                    "artifactGlobs": {"type": "array", "items": {"type": "string"}, "description": "Files to bring back from each shard, relative to its working directory, e.g. results/*.json."},
                    "timeoutSecs": {"type": "integer", "minimum": 1, "maximum": 604800, "description": "Per shard; default 1800."},
                    "matrix": {"type": "object", "additionalProperties": {"type": "array", "items": {"type": ["string", "number", "boolean"]}}, "description": "sweep: parameter name (letters, digits, _) -> values. At most 256 shards."},
                    "replicas": {"type": "integer", "minimum": 2, "maximum": 16, "description": "replicate: how many different machines."},
                    "nodes": {"type": "array", "items": {"type": "string"}, "description": "Optional: only these node ids (from cluster_status; `local` is this computer)."},
                    "metricTolerance": {"type": "number", "minimum": 0, "maximum": 1, "description": "replicate: relative tolerance for numeric metrics (default 0 = exact)."},
                    "resources": {
                        "type": "object",
                        "properties": {
                            "cpus": {"type": "integer", "minimum": 1, "maximum": 1024, "description": "CPUs per shard; default the machine's fair share (logical CPUs / its parallel slots)."},
                            "memoryGb": {"type": "number", "exclusiveMinimum": 0, "maximum": 4096, "description": "Memory per shard; enforced as a hard limit."},
                            "gpus": {"type": "integer", "minimum": 0, "maximum": 16, "description": "CUDA GPUs per shard; only machines known to have them are used."}
                        },
                        "additionalProperties": false
                    },
                    "retries": {"type": "integer", "minimum": 0, "maximum": MAX_RETRIES, "description": "Run a failed or timed-out shard again up to this many times, on another machine when one is free (default 0: failures are evidence)."}
                },
                "required": ["displayName", "mode", "workload"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::DangerFullAccess,
        },
        tools::ToolSpec {
            name: CLUSTER_WAIT_TOOL,
            description: "Wait for a batch to finish (up to timeoutSecs, default 600, max 1800) and return its summary: each shard's machine, state, exit code, duration, metrics, artifact digests and environment fingerprint, the replication verdict for `replicate`, and the stderr tail of failed shards. If it is still running at the deadline, returns progress. The summary is evidence for review, not acceptance.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "batchId": {"type": "string"},
                    "timeoutSecs": {"type": "integer", "minimum": 0, "maximum": MAX_WAIT_SECS}
                },
                "required": ["batchId"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: CLUSTER_CANCEL_TOOL,
            description: "Cancel a batch, or only some of its shards (by index). Queued shards stop at once; running ones are asked to stop.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "batchId": {"type": "string"},
                    "shards": {"type": "array", "items": {"type": "integer", "minimum": 0}}
                },
                "required": ["batchId"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
    ]
}

// ── State ────────────────────────────────────────────────────────────────────

/// Active batches: id → project path.
fn active() -> &'static Mutex<HashMap<String, PathBuf>> {
    static ACTIVE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

/// Serialises every load-modify-save of a batch file.
fn ledger() -> MutexGuard<'static, ()> {
    static LEDGER: Mutex<()> = Mutex::new(());
    LEDGER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cooldowns() -> &'static Mutex<HashMap<String, Instant>> {
    static COOLDOWNS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    COOLDOWNS.get_or_init(Default::default)
}

static PUMP_RUNNING: AtomicBool = AtomicBool::new(false);

struct ApprovalHandle {
    digest: String,
    sender: mpsc::Sender<bool>,
}

fn approvals() -> &'static Mutex<HashMap<String, ApprovalHandle>> {
    static APPROVALS: OnceLock<Mutex<HashMap<String, ApprovalHandle>>> = OnceLock::new();
    APPROVALS.get_or_init(Default::default)
}

fn batch_store(project_path: &Path) -> BatchStore {
    BatchStore::new(host::store_at(project_path).root())
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

fn emit_changed(app: &AppHandle, batch_id: &str) {
    let _ = app.emit(CLUSTER_CHANGED_EVENT, json!({ "batchId": batch_id }));
}

// ── Nodes ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NodeView {
    pub node_id: String,
    pub name: String,
    pub online: bool,
    pub local: bool,
    pub parallel_limit: usize,
    pub running: usize,
    pub free_slots: usize,
    pub logical_cpus: Option<usize>,
    pub platform: Option<String>,
    pub transport: Option<String>,
    pub cooling_down: bool,
    /// Physical memory, once a resource sample arrived.
    pub memory_bytes: Option<u64>,
    /// CUDA devices, once a resource sample arrived.
    pub gpus: Option<usize>,
    /// CPUs, memory and CUDA devices held by running batch shards.
    pub reserved_cpus: usize,
    pub reserved_memory_bytes: u64,
    #[serde(skip)]
    reserved_gpus: BTreeSet<usize>,
}

/// What running batch attempts hold on one node, over every active batch.
#[derive(Debug, Default)]
struct Reservation {
    attempts: usize,
    /// CPUs of attempts that recorded theirs.
    cpus: usize,
    /// Attempts from before reservations: they hold the node's fair share.
    unsized_attempts: usize,
    memory_bytes: u64,
    gpus: BTreeSet<usize>,
}

fn reservations_by_node() -> HashMap<String, Reservation> {
    let batches: Vec<(String, PathBuf)> = active()
        .lock()
        .map(|active| active.iter().map(|(id, path)| (id.clone(), path.clone())).collect())
        .unwrap_or_default();
    let mut reservations: HashMap<String, Reservation> = HashMap::new();
    for (id, project) in batches {
        if let Ok(batch) = batch_store(&project).get(&id) {
            for attempt in batch.running_attempts() {
                let held = reservations.entry(attempt.node_id.clone()).or_default();
                held.attempts += 1;
                if attempt.cpus == 0 {
                    held.unsized_attempts += 1;
                } else {
                    held.cpus += attempt.cpus;
                }
                held.memory_bytes += attempt.memory_bytes.unwrap_or(0);
                held.gpus.extend(attempt.gpu_indices.iter().copied());
            }
        }
    }
    reservations
}

/// CUDA devices in a resource sample: `CUDA_VISIBLE_DEVICES` counts only
/// NVIDIA adapters.
fn cuda_devices(status: &remote_protocol::ComputeResourceStatus) -> usize {
    status
        .gpus
        .iter()
        .filter(|gpu| gpu.name.to_ascii_lowercase().contains("nvidia"))
        .count()
}

/// This computer's memory and CUDA devices, from a sample refreshed in the
/// background (sampling waits out a CPU interval and may run nvidia-smi).
/// When it was sampled, physical memory, CUDA devices.
type CapacitySample = (Instant, Option<u64>, Option<usize>);

fn local_capacity() -> (Option<u64>, Option<usize>) {
    static CACHE: OnceLock<Mutex<Option<CapacitySample>>> = OnceLock::new();
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let current = cache.lock().ok().and_then(|cached| *cached);
    let stale = current.is_none_or(|(at, _, _)| at.elapsed() > LOCAL_CAPACITY_MAX_AGE);
    if stale && !REFRESHING.swap(true, Ordering::SeqCst) {
        let spawned = std::thread::Builder::new()
            .name("somniq-cluster-capacity".into())
            .spawn(move || {
                let sample = compute::local_resource_status(None);
                if let (Some(sample), Ok(mut cached)) = (sample, cache.lock()) {
                    *cached = Some((
                        Instant::now(),
                        Some(sample.memory_total_bytes).filter(|total| *total > 0),
                        Some(cuda_devices(&sample)),
                    ));
                }
                REFRESHING.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            REFRESHING.store(false, Ordering::SeqCst);
        }
    }
    match current {
        Some((_, memory, gpus)) => (memory.or_else(compute::physical_memory_bytes), gpus),
        None => (compute::physical_memory_bytes(), None),
    }
}

/// Every node the user has: this computer and each paired computer, online or
/// not. Offline nodes matter: a shard that could still go to one is kept
/// waiting rather than declared unplaceable.
pub(crate) fn nodes(app: &AppHandle) -> Vec<NodeView> {
    let reservations = reservations_by_node();
    let in_flight: HashMap<String, usize> = reservations
        .iter()
        .map(|(node, held)| (node.clone(), held.attempts))
        .collect();
    let cooling: Vec<String> = cooldowns()
        .lock()
        .map(|mut cooldowns| {
            cooldowns.retain(|_, until| *until > Instant::now());
            cooldowns.keys().cloned().collect()
        })
        .unwrap_or_default();
    let local_limit = host::local_parallel_limit(app);
    let local_running = host::local_active_jobs(app).max(in_flight.get(LOCAL_NODE_ID).copied().unwrap_or(0));
    let (local_memory, local_gpus) = local_capacity();
    let mut views = vec![NodeView {
        node_id: LOCAL_NODE_ID.to_string(),
        name: "This computer".to_string(),
        online: true,
        local: true,
        parallel_limit: local_limit,
        running: local_running,
        free_slots: if cooling.iter().any(|id| id == LOCAL_NODE_ID) {
            0
        } else {
            local_limit.saturating_sub(local_running)
        },
        logical_cpus: std::thread::available_parallelism().ok().map(std::num::NonZeroUsize::get),
        platform: Some(std::env::consts::OS.to_string()),
        transport: None,
        cooling_down: cooling.iter().any(|id| id == LOCAL_NODE_ID),
        memory_bytes: local_memory,
        gpus: local_gpus,
        reserved_cpus: 0,
        reserved_memory_bytes: 0,
        reserved_gpus: BTreeSet::new(),
    }];
    for peer in host::compute_peers_list(app.clone()).unwrap_or_default() {
        if views.iter().any(|view| view.node_id == peer.node_id) {
            continue;
        }
        let limit = host::peer_parallel_limit(app, &peer.node_id).unwrap_or(1).max(1);
        let running = in_flight.get(&peer.node_id).copied().unwrap_or(0);
        let cooling_down = cooling.iter().any(|id| *id == peer.node_id);
        if peer.connected {
            host::refresh_peer_resources(app, &peer.node_id);
        }
        let sample = host::peer_resource_sample(app, &peer.node_id).map(|(_, status)| status);
        views.push(NodeView {
            memory_bytes: sample
                .as_ref()
                .map(|status| status.memory_total_bytes)
                .filter(|total| *total > 0),
            gpus: sample.as_ref().map(cuda_devices),
            reserved_cpus: 0,
            reserved_memory_bytes: 0,
            reserved_gpus: BTreeSet::new(),
            free_slots: if peer.connected && !cooling_down {
                limit.saturating_sub(running)
            } else {
                0
            },
            node_id: peer.node_id,
            name: peer.display_name,
            online: peer.connected,
            local: false,
            parallel_limit: limit,
            running,
            logical_cpus: peer.logical_cpus,
            platform: peer.platform,
            transport: peer.transport,
            cooling_down,
        });
    }
    for view in &mut views {
        if let Some(held) = reservations.get(&view.node_id) {
            let default_cpus = fair_share(view);
            view.reserved_cpus = held.cpus + held.unsized_attempts * default_cpus;
            view.reserved_memory_bytes = held.memory_bytes;
            view.reserved_gpus.clone_from(&held.gpus);
        }
    }
    views
}

/// CPUs a shard that names none gets on `view`.
fn fair_share(view: &NodeView) -> usize {
    (view.logical_cpus.unwrap_or(1).max(1) / view.parallel_limit.max(1)).max(1)
}

fn availability(views: &[NodeView]) -> Vec<NodeAvailability> {
    views
        .iter()
        .map(|view| {
            let logical_cpus = view.logical_cpus.unwrap_or(1).max(1);
            NodeAvailability {
                node_id: view.node_id.clone(),
                node_name: view.name.clone(),
                online: view.online,
                free_slots: view.free_slots,
                logical_cpus,
                default_cpus: fair_share(view),
                free_cpus: logical_cpus.saturating_sub(view.reserved_cpus),
                memory_bytes: view.memory_bytes,
                free_memory_bytes: view
                    .memory_bytes
                    .map(|total| total.saturating_sub(view.reserved_memory_bytes)),
                gpu_count: view.gpus,
                free_gpus: (0..view.gpus.unwrap_or(0))
                    .filter(|index| !view.reserved_gpus.contains(index))
                    .collect(),
            }
        })
        .collect()
}

// ── Liveness of remote attempts ──────────────────────────────────────────────

/// When each computer was first seen offline in this outage.
fn unreachable_since() -> &'static Mutex<HashMap<String, Instant>> {
    static SINCE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    SINCE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn started_at() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

/// Note which computers are reachable now; a computer missing from `views`
/// (unpaired) counts as offline.
fn track_reachability(views: &[NodeView], remote_nodes: &BTreeSet<String>) {
    let online: HashSet<&str> = views
        .iter()
        .filter(|view| view.online)
        .map(|view| view.node_id.as_str())
        .collect();
    if let Ok(mut since) = unreachable_since().lock() {
        since.retain(|node, _| !online.contains(node.as_str()));
        for node in remote_nodes {
            if !online.contains(node.as_str()) {
                since.entry(node.clone()).or_insert_with(Instant::now);
            }
        }
    }
}

/// Why a remote attempt should be declared lost now, if it should. Unlike
/// the transport's own grace timer this also covers outages the transport
/// never saw, such as this app having restarted while the worker was away.
fn remote_loss(
    node_id: &str,
    started_at_unix_ms: i64,
    timeout_secs: u64,
    now_unix_ms: i64,
) -> Option<String> {
    let away = unreachable_since()
        .lock()
        .ok()
        .and_then(|since| since.get(node_id).map(Instant::elapsed));
    if away.is_some_and(|away| away > host::PEER_LOSS_GRACE) {
        return Some(format!(
            "the worker was unreachable for more than {} seconds",
            host::PEER_LOSS_GRACE.as_secs()
        ));
    }
    let lease_ms = timeout_secs
        .saturating_mul(1000)
        .saturating_add(u64::try_from(REMOTE_RESULT_GRACE.as_millis()).unwrap_or(u64::MAX));
    let running_ms = u64::try_from(now_unix_ms.saturating_sub(started_at_unix_ms)).unwrap_or(0);
    (running_ms > lease_ms).then(|| {
        format!(
            "no result arrived within the shard's timeout plus {} minutes",
            REMOTE_RESULT_GRACE.as_secs() / 60
        )
    })
}

/// Reconnect computers this one dials while shards wait on them. Computers
/// that dial this one reconnect by themselves.
fn reconnect_for_shards(app: &AppHandle, views: &[NodeView], remote_nodes: &BTreeSet<String>) {
    if started_at().elapsed() < RECONNECT_AFTER_START {
        return;
    }
    static ASKED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let Ok(mut asked) = ASKED.get_or_init(|| Mutex::new(HashMap::new())).lock() else {
        return;
    };
    for node in remote_nodes {
        let offline = !views.iter().any(|view| view.node_id == *node && view.online);
        let recently = asked.get(node).is_some_and(|at| at.elapsed() < RECONNECT_EVERY);
        if offline && !recently {
            asked.insert(node.clone(), Instant::now());
            host::reconnect_claimed_peer(app, node);
        }
    }
}

// ── Pump ─────────────────────────────────────────────────────────────────────

fn register(batch_id: &str, project_path: &Path) {
    if let Ok(mut active) = active().lock() {
        active.insert(batch_id.to_string(), project_path.to_path_buf());
    }
}

fn ensure_pump(app: &AppHandle) {
    if PUMP_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tick(&app).await;
            let idle = active().lock().map(|active| active.is_empty()).unwrap_or(true);
            if idle {
                PUMP_RUNNING.store(false, Ordering::SeqCst);
                // A batch registered between the check and the store would
                // otherwise wait for the next registration.
                let still_idle = active().lock().map(|active| active.is_empty()).unwrap_or(true);
                if still_idle || PUMP_RUNNING.swap(true, Ordering::SeqCst) {
                    break;
                }
            }
            tokio::time::sleep(PUMP_INTERVAL).await;
        }
    });
}

/// Pick up batches a previous app session left running in this project.
pub(crate) fn resume(app: &AppHandle, project_path: &Path) {
    let Ok(batches) = batch_store(project_path).list() else {
        return;
    };
    let mut any = false;
    for batch in batches.iter().filter(|batch| batch.is_active()) {
        register(&batch.id, project_path);
        any = true;
    }
    if any {
        ensure_pump(app);
    }
}

struct Submission {
    request: ComputeJobRequest,
    node: Option<(String, String)>,
    run_dir: PathBuf,
}

async fn tick(app: &AppHandle) {
    let batches: Vec<(String, PathBuf)> = active()
        .lock()
        .map(|active| active.iter().map(|(id, path)| (id.clone(), path.clone())).collect())
        .unwrap_or_default();
    {
        let remote_nodes: BTreeSet<String> = reservations_by_node()
            .into_keys()
            .filter(|node| node != LOCAL_NODE_ID)
            .collect();
        let views = nodes(app);
        track_reachability(&views, &remote_nodes);
        reconnect_for_shards(app, &views, &remote_nodes);
    }
    for (batch_id, project_path) in batches {
        let store = batch_store(&project_path);
        let (submissions, bundle, settled) = {
            let _guard = ledger();
            let Ok(mut batch) = store.get(&batch_id) else {
                if let Ok(mut active) = active().lock() {
                    active.remove(&batch_id);
                }
                continue;
            };
            let before = serde_json::to_value(&batch).ok();
            reconcile(app, &project_path, &mut batch);
            let mut submissions = Vec::new();
            if batch.status == BatchStatus::Running {
                let views = nodes(app);
                for placement in batch.plan(&availability(&views)) {
                    let Some(mut request) = attempt_request(&batch, &placement) else {
                        continue;
                    };
                    // Older workers reject the field (and drop the session).
                    if placement.node_id != LOCAL_NODE_ID
                        && !host::peer_enforces_memory_limit(app, &placement.node_id)
                    {
                        request.limits.max_memory_bytes = None;
                    }
                    batch.start_attempt(&placement, request.job_id, now_unix_ms());
                    let node = (placement.node_id != LOCAL_NODE_ID)
                        .then(|| (placement.node_id.clone(), placement.node_name.clone()));
                    submissions.push(Submission {
                        run_dir: store
                            .batch_dir(&batch.id)
                            .join(RUNS_DIR)
                            .join(request.job_id.to_string()),
                        request,
                        node,
                    });
                }
            }
            batch.settle_if_done();
            let changed = serde_json::to_value(&batch).ok() != before;
            if changed {
                batch.updated_at_unix_ms = now_unix_ms();
                let _ = store.save(&batch);
            }
            let bundle = ComputeBundle {
                path: project_path.join(&batch.source.bundle_path),
                size_bytes: batch.source.size_bytes,
                sha256: batch.source.sha256.clone(),
            };
            let settled = (!batch.is_active()).then_some(batch);
            if changed {
                emit_changed(app, &batch_id);
            }
            (submissions, bundle, settled)
        };
        for submission in submissions {
            host::submit_batch_attempt(
                app.clone(),
                project_path.clone(),
                submission.request,
                submission.node,
                &bundle,
                submission.run_dir,
            )
            .await;
        }
        if let Some(batch) = settled {
            if let Ok(mut active) = active().lock() {
                active.remove(&batch_id);
            }
            clean_up(&store, &batch);
            announce(app, &project_path, &batch);
            emit_changed(app, &batch_id);
        }
    }
}

/// Fold terminal job records into the batch, after declaring lost the remote
/// attempts whose worker is gone or whose lease ran out.
fn reconcile(app: &AppHandle, project_path: &Path, batch: &mut BatchRecord) {
    let jobs = host::store_at(project_path);
    let started: HashMap<ComputeJobId, i64> = batch
        .running_attempts()
        .into_iter()
        .map(|attempt| (attempt.job_id, attempt.started_at_unix_ms))
        .collect();
    for job_id in batch.running_jobs() {
        let Ok(mut record) = jobs.get(job_id) else {
            continue; // Submitted this tick; its record appears shortly.
        };
        if let ComputeTarget::Remote { node_id, .. } = &record.target {
            let loss = (!record.status.is_terminal())
                .then(|| {
                    remote_loss(
                        node_id,
                        started.get(&job_id).copied().unwrap_or(record.created_at_unix_ms),
                        record.request.limits.timeout_secs,
                        now_unix_ms(),
                    )
                })
                .flatten();
            if let Some(reason) = loss {
                if host::end_job_in(app, project_path, job_id, ComputeJobStatus::Lost, reason).is_ok() {
                    if let Ok(updated) = jobs.get(job_id) {
                        record = updated;
                    }
                }
            }
        }
        if !record.status.is_terminal() {
            for attempt in batch
                .shards
                .iter_mut()
                .flat_map(|shard| shard.attempts.iter_mut())
                .filter(|attempt| attempt.job_id == job_id)
            {
                attempt.status = record.status;
            }
            let orphaned = matches!(record.target, ComputeTarget::Local)
                && !host::local_job_running(app, job_id)
                && now_unix_ms().saturating_sub(record.created_at_unix_ms)
                    > i64::try_from(LOCAL_ORPHAN_AFTER.as_millis()).unwrap_or(i64::MAX);
            if orphaned {
                batch.finish_attempt(
                    job_id,
                    ComputeJobStatus::Lost,
                    None,
                    true,
                    now_unix_ms(),
                );
            }
            continue;
        }
        let result = record.result.as_ref();
        let error = result.and_then(|result| result.error.as_deref());
        let charge = !(record.status == ComputeJobStatus::Lost && host::lost_to_capacity(error));
        if !charge {
            let node = match &record.target {
                ComputeTarget::Local => LOCAL_NODE_ID.to_string(),
                ComputeTarget::Remote { node_id, .. } => node_id.clone(),
            };
            let pause = if error.is_some_and(|error| error.contains(OWNER_BUSY)) {
                OWNER_BUSY_COOLDOWN
            } else {
                CAPACITY_COOLDOWN
            };
            if let Ok(mut cooldowns) = cooldowns().lock() {
                cooldowns.insert(node, Instant::now() + pause);
            }
        }
        batch.finish_attempt(
            job_id,
            record.status,
            result.map(AttemptResult::from),
            charge,
            now_unix_ms(),
        );
    }
}

fn attempt_request(batch: &BatchRecord, placement: &Placement) -> Option<ComputeJobRequest> {
    let shard = batch.shards.get(placement.shard_index)?;
    let (workload, mut environment) = shard_job(&batch.spec, &shard.spec, batch.shards.len());
    environment.insert(host::BATCH_ID_ENV.to_string(), batch.id.clone());
    apply_placement_environment(&mut environment, placement);
    let name: String = format!("{} · {}", batch.spec.display_name, shard.spec.label)
        .chars()
        .take(200)
        .collect();
    let mut request = ComputeJobRequest::new(batch.project_id.clone(), name, workload);
    request.working_directory = batch.spec.working_directory.clone();
    request.environment = environment;
    request.artifact_globs = batch.spec.artifact_globs.clone();
    request.limits = batch.spec.limits.clone();
    request.limits.max_memory_bytes = placement.memory_bytes;
    Some(request)
}

/// The snapshot and local run directories are only needed while shards run;
/// artifacts already live in each job's ledger entry.
fn clean_up(store: &BatchStore, batch: &BatchRecord) {
    let dir = store.batch_dir(&batch.id);
    let _ = fs::remove_dir_all(dir.join(RUNS_DIR));
    let _ = fs::remove_file(dir.join(SOURCE_FILE));
}

fn announce(app: &AppHandle, project_path: &Path, batch: &BatchRecord) {
    let summary = batch.summary();
    let counts = summary
        .counts
        .iter()
        .map(|(state, count)| format!("{count} {state}"))
        .collect::<Vec<_>>()
        .join(", ");
    let verdict = summary
        .replication
        .as_ref()
        .map(|report| format!(" Replication: {:?}.", report.verdict).to_lowercase())
        .unwrap_or_default();
    let title: String = format!("Batch finished: {}", batch.spec.display_name)
        .chars()
        .take(runtime::plugins::MAX_PLUGIN_EVENT_TITLE)
        .collect();
    let text: String = format!(
        "{counts}.{verdict} Read the results with cluster_wait {{\"batchId\": \"{}\"}}; the summary is evidence, not acceptance.",
        batch.id
    )
    .chars()
    .take(runtime::plugins::MAX_PLUGIN_EVENT_TEXT)
    .collect();
    if PluginStore::for_workspace(project_path)
        .post_official_event(
            BUILTIN_CLUSTER,
            Some(title),
            &text,
            Some(json!({"batchId": batch.id, "status": batch.status, "counts": summary.counts})),
        )
        .is_ok()
    {
        crate::plugins::emit_plugin_events_changed(app, &project_path.to_string_lossy());
    }
}

// ── Tools ────────────────────────────────────────────────────────────────────

pub(crate) struct ClusterToolCall<'a> {
    pub app: &'a AppHandle,
    pub project_id: &'a str,
    pub project_path: &'a Path,
    pub session_id: &'a str,
    pub tool_use_id: &'a str,
    /// Someone at this computer can click a card.
    pub interactive: bool,
    /// The chat is in Auto-approve mode.
    pub auto_approve: bool,
    pub cancelled: &'a AtomicBool,
    pub show_card: &'a (dyn Fn(Value) + Sync),
}

pub(crate) fn run_cluster_tool(
    call: &ClusterToolCall<'_>,
    name: &str,
    input: &str,
) -> Result<String, ToolError> {
    let value: Value = serde_json::from_str(input)
        .map_err(|error| ToolError::new(format!("invalid {name} input: {error}")))?;
    resume(call.app, call.project_path);
    let output = match name {
        CLUSTER_STATUS_TOOL => status(call),
        CLUSTER_RUN_TOOL => run(call, value)?,
        CLUSTER_WAIT_TOOL => wait(call, &value)?,
        CLUSTER_CANCEL_TOOL => cancel_tool(call, &value).map_err(ToolError::new)?,
        other => return Err(ToolError::new(format!("unknown cluster tool {other}"))),
    };
    serde_json::to_string_pretty(&output).map_err(|error| ToolError::new(error.to_string()))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchBrief {
    id: String,
    display_name: String,
    mode: BatchMode,
    status: BatchStatus,
    created_at_unix_ms: i64,
    shards: usize,
    counts: BTreeMap<String, usize>,
}

fn brief(batch: &BatchRecord) -> BatchBrief {
    BatchBrief {
        id: batch.id.clone(),
        display_name: batch.spec.display_name.clone(),
        mode: batch.spec.mode,
        status: batch.status,
        created_at_unix_ms: batch.created_at_unix_ms,
        shards: batch.shards.len(),
        counts: batch.summary().counts,
    }
}

fn status(call: &ClusterToolCall<'_>) -> Value {
    let batches = batch_store(call.project_path).list().unwrap_or_default();
    json!({
        "nodes": nodes(call.app),
        "batches": batches.iter().take(10).map(brief).collect::<Vec<_>>(),
        "note": "Only computers paired under Settings → Remote control, with 'Accept remote code jobs' and 'Join multi-machine batches' on, take shards.",
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RunInput {
    display_name: String,
    mode: BatchMode,
    workload: ComputeWorkload,
    #[serde(default)]
    working_directory: String,
    #[serde(default)]
    environment: BTreeMap<String, String>,
    #[serde(default)]
    artifact_globs: Vec<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
    #[serde(default)]
    matrix: BTreeMap<String, Vec<Value>>,
    #[serde(default)]
    replicas: Option<usize>,
    #[serde(default)]
    nodes: Option<Vec<String>>,
    #[serde(default)]
    metric_tolerance: Option<f64>,
    #[serde(default)]
    resources: Option<ResourcesInput>,
    #[serde(default)]
    retries: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResourcesInput {
    #[serde(default)]
    cpus: Option<usize>,
    #[serde(default)]
    memory_gb: Option<f64>,
    #[serde(default)]
    gpus: Option<usize>,
}

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn resources_from(input: Option<ResourcesInput>) -> Result<ShardResources, String> {
    let input = input.unwrap_or_default();
    let memory_bytes = match input.memory_gb {
        None => None,
        Some(gb) if gb.is_finite() && gb > 0.0 && gb <= 4096.0 => {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let bytes = (gb * GIB).round() as u64;
            Some(bytes)
        }
        Some(_) => return Err("resources.memoryGb must be above 0 and at most 4096".into()),
    };
    if input.cpus.is_some_and(|cpus| cpus == 0 || cpus > 1024) {
        return Err("resources.cpus must be between 1 and 1024".into());
    }
    if input.gpus.is_some_and(|gpus| gpus > 16) {
        return Err("resources.gpus must be at most 16".into());
    }
    Ok(ShardResources {
        cpus: input.cpus,
        memory_bytes,
        gpus: input.gpus.unwrap_or(0),
    })
}

/// What each shard needs and how often it is retried, for the card; `None`
/// when the batch asked for neither, so such cards stay as they were.
fn requirements_card(spec: &BatchSpec) -> Option<Value> {
    let needs = &spec.resources;
    (needs != &ShardResources::default() || spec.retries > 0).then(|| {
        json!({
            "cpus": needs.cpus,
            "memoryBytes": needs.memory_bytes,
            "gpus": needs.gpus,
            "retries": spec.retries,
        })
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Approval {
    Card,
    Auto,
}

fn approval_for(interactive: bool, auto_approve: bool) -> Result<Approval, &'static str> {
    match (interactive, auto_approve) {
        (false, _) => Err(
            "A batch runs the project's code on other computers and needs someone in the chat to approve it; nobody is watching this run. Describe the batch instead; the user can start it from an interactive chat.",
        ),
        (true, true) => Ok(Approval::Auto),
        (true, false) => Ok(Approval::Card),
    }
}

fn spec_from(input: RunInput) -> Result<BatchSpec, String> {
    let mut limits = ComputeResourceLimits::default();
    if let Some(timeout) = input.timeout_secs {
        limits.timeout_secs = timeout.clamp(1, 7 * 24 * 60 * 60);
    }
    let resources = resources_from(input.resources)?;
    Ok(BatchSpec {
        display_name: input.display_name.trim().chars().take(120).collect(),
        mode: input.mode,
        workload: input.workload,
        working_directory: input.working_directory,
        environment: input.environment,
        artifact_globs: input.artifact_globs,
        limits,
        matrix: input.matrix,
        replicas: input.replicas.unwrap_or(0),
        nodes: input.nodes.filter(|nodes| !nodes.is_empty()),
        metric_tolerance: input.metric_tolerance,
        resources,
        retries: input.retries.unwrap_or(0),
    })
}

/// Refuse a batch whose every shard would fail the same way.
fn check_paths(spec: &BatchSpec, project_path: &Path) -> Result<(), String> {
    let inside = |value: &str| {
        let path = Path::new(value);
        !path.is_absolute()
            && path.components().all(|component| {
                matches!(component, std::path::Component::Normal(_) | std::path::Component::CurDir)
            })
    };
    if !spec.working_directory.is_empty() && !inside(&spec.working_directory) {
        return Err("workingDirectory must stay inside the project".into());
    }
    let working = project_path.join(&spec.working_directory);
    if !working.is_dir() {
        return Err(format!("workingDirectory does not exist: {}", spec.working_directory));
    }
    for name in spec.environment.keys() {
        if name.is_empty() || name.contains('=') || name.chars().any(char::is_whitespace) {
            return Err(format!("invalid environment variable name: {name}"));
        }
        if name.starts_with("SOMNIQ_") {
            return Err(format!("{name}: SOMNIQ_* variables are set by the batch"));
        }
    }
    match &spec.workload {
        ComputeWorkload::Python { entrypoint, .. } => {
            if !inside(entrypoint) || !working.join(entrypoint).is_file() {
                return Err(format!("Python entrypoint not found in the working directory: {entrypoint}"));
            }
        }
        ComputeWorkload::Notebook { notebook_path, .. } => {
            if !inside(notebook_path) || !working.join(notebook_path).is_file() {
                return Err(format!("notebook not found in the working directory: {notebook_path}"));
            }
        }
        ComputeWorkload::Command { executable, .. } => {
            if executable.trim().is_empty() {
                return Err("command executable is empty".into());
            }
        }
    }
    Ok(())
}

fn command_line(workload: &ComputeWorkload) -> String {
    match workload {
        ComputeWorkload::Command { executable, args } => {
            std::iter::once(executable.clone()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ")
        }
        ComputeWorkload::Python { entrypoint, args, interpreter } => std::iter::once(
            interpreter.clone().unwrap_or_else(|| compute::default_python().to_string()),
        )
        .chain(std::iter::once(entrypoint.clone()))
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" "),
        ComputeWorkload::Notebook { notebook_path, .. } => format!("notebook {notebook_path}"),
    }
}

fn new_batch_id() -> String {
    format!("b-{}", ComputeJobId::new())
}

fn run(call: &ClusterToolCall<'_>, value: Value) -> Result<Value, ToolError> {
    let approval = approval_for(call.interactive, call.auto_approve).map_err(ToolError::new)?;
    let input: RunInput = serde_json::from_value(value)
        .map_err(|error| ToolError::new(format!("invalid cluster_run: {error}")))?;
    let spec = spec_from(input).map_err(ToolError::new)?;
    let shards = expand_shards(&spec).map_err(|error| ToolError::new(error.to_string()))?;
    check_paths(&spec, call.project_path).map_err(ToolError::new)?;

    let views = nodes(call.app);
    let eligible: Vec<&NodeView> = views
        .iter()
        .filter(|view| {
            spec.nodes
                .as_ref()
                .is_none_or(|allowed| allowed.iter().any(|id| *id == view.node_id))
        })
        .collect();
    if let Some(allowed) = &spec.nodes {
        if let Some(unknown) = allowed.iter().find(|id| !views.iter().any(|view| view.node_id == **id)) {
            return Err(ToolError::new(format!(
                "unknown node id {unknown}; see cluster_status for the ids"
            )));
        }
    }
    if eligible.is_empty() {
        return Err(ToolError::new("no computer is available for this batch"));
    }
    if spec.mode == BatchMode::Replicate && eligible.len() < spec.replicas {
        return Err(ToolError::new(format!(
            "replicate needs {} different computers but only {} are paired and allowed ({}). Pair more computers under Settings → Remote control, or lower replicas.",
            spec.replicas,
            eligible.len(),
            eligible.iter().map(|view| view.name.as_str()).collect::<Vec<_>>().join(", ")
        )));
    }
    if !eligible.iter().any(|view| view.online) {
        return Err(ToolError::new(
            "none of the allowed computers is online; connect them from the Multi-machine page first",
        ));
    }

    let store = batch_store(call.project_path);
    let batch_id = new_batch_id();
    let bundle_path = store.batch_dir(&batch_id).join(SOURCE_FILE);
    let bundle = host::create_compute_bundle_at(call.project_path, bundle_path.clone())
        .map_err(|error| {
            let _ = fs::remove_dir_all(store.batch_dir(&batch_id));
            ToolError::new(format!("could not snapshot the project: {error}"))
        })?;
    let relative_bundle = bundle_path
        .strip_prefix(call.project_path)
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| bundle_path.to_string_lossy().into_owned());

    let card = json!({
        "title": spec.display_name,
        "mode": spec.mode,
        "shardCount": shards.len(),
        "sampleShards": shards.iter().take(6).map(|shard| shard.label.clone()).collect::<Vec<_>>(),
        "command": command_line(&spec.workload),
        "workingDirectory": spec.working_directory,
        "nodes": eligible.iter().map(|view| json!({"name": view.name, "online": view.online, "local": view.local, "slots": view.parallel_limit})).collect::<Vec<_>>(),
        "replicas": (spec.mode == BatchMode::Replicate).then_some(spec.replicas),
        "timeoutSecs": spec.limits.timeout_secs,
        "artifactGlobs": spec.artifact_globs,
        "sourceBytes": bundle.size_bytes,
        "sourceSha256": bundle.sha256,
    });
    let mut card = card;
    if let Some(requirements) = requirements_card(&spec) {
        card["requirements"] = requirements;
    }
    let digest = runtime::paper_reading::content_sha256(card.to_string().as_bytes());
    card["digest"] = Value::String(digest.clone());
    if approval == Approval::Auto {
        card["autoApproved"] = Value::Bool(true);
        (call.show_card)(card);
    } else {
        let approved = wait_for_card(call, card, digest).inspect_err(|_| {
            let _ = fs::remove_dir_all(store.batch_dir(&batch_id));
        })?;
        if !approved {
            let _ = fs::remove_dir_all(store.batch_dir(&batch_id));
            return Ok(json!({
                "status": "declined",
                "nextStep": "The user declined this batch. Do not start it again in this turn; ask what to change."
            }));
        }
    }

    let mut batch = BatchRecord::new(
        batch_id.clone(),
        call.project_id.to_string(),
        spec,
        shards,
        BatchSource {
            sha256: bundle.sha256,
            size_bytes: bundle.size_bytes,
            bundle_path: relative_bundle,
        },
        now_unix_ms(),
    );
    batch.session_id = Some(call.session_id.to_string());
    {
        let _guard = ledger();
        store.save(&batch).map_err(|error| ToolError::new(error.to_string()))?;
    }
    register(&batch_id, call.project_path);
    ensure_pump(call.app);
    emit_changed(call.app, &batch_id);
    Ok(json!({
        "status": "started",
        "batchId": batch_id,
        "shards": batch.shards.len(),
        "approvedBy": match approval { Approval::Auto => "auto-approve", Approval::Card => "user" },
        "nextStep": "The batch runs in the background; the user can watch it on the Multi-machine page. A plugin update arrives when it finishes. Use cluster_wait to read the results; do not run the shards yourself.",
    }))
}

/// Show the card and wait for the user's click.
fn wait_for_card(call: &ClusterToolCall<'_>, card: Value, digest: String) -> Result<bool, ToolError> {
    let (sender, receiver) = mpsc::channel();
    approvals()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(call.tool_use_id.to_string(), ApprovalHandle { digest, sender });
    (call.show_card)(card);
    loop {
        match receiver.recv_timeout(Duration::from_millis(200)) {
            Ok(approved) => return Ok(approved),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if call.cancelled.load(Ordering::SeqCst) || runtime::is_interrupted() {
                    approvals()
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(call.tool_use_id);
                    return Err(ToolError::interrupted_by_user());
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(ToolError::new("the confirmation card was dismissed"));
            }
        }
    }
}

fn batch_id_of(value: &Value) -> Result<String, String> {
    value
        .get("batchId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "batchId is required".to_string())
}

fn wait(call: &ClusterToolCall<'_>, value: &Value) -> Result<Value, ToolError> {
    let batch_id = batch_id_of(value).map_err(ToolError::new)?;
    let timeout = value
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_WAIT_SECS)
        .min(MAX_WAIT_SECS);
    let store = batch_store(call.project_path);
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        let batch = store
            .get(&batch_id)
            .map_err(|error| ToolError::new(error.to_string()))?;
        if !batch.is_active() {
            return Ok(finished_output(call.project_path, &batch));
        }
        if Instant::now() >= deadline {
            return Ok(json!({
                "status": "running",
                "batch": brief(&batch),
                "nextStep": "Still running. Call cluster_wait again later, or continue other work; a plugin update arrives when it finishes.",
            }));
        }
        if call.cancelled.load(Ordering::SeqCst) || runtime::is_interrupted() {
            return Err(ToolError::interrupted_by_user());
        }
        std::thread::sleep(Duration::from_millis(1000));
    }
}

fn finished_output(project_path: &Path, batch: &BatchRecord) -> Value {
    let summary: BatchSummary = batch.summary();
    let jobs = host::store_at(project_path);
    let failures: Vec<Value> = summary
        .shards
        .iter()
        .filter(|shard| matches!(shard.state, ShardState::Failed | ShardState::TimedOut))
        .filter_map(|shard| {
            let job_id = shard.job_id?;
            let stderr = jobs
                .read_log(job_id, ComputeLogStream::Stderr, 0, 256 * 1024)
                .ok()?;
            let text = String::from_utf8_lossy(&stderr);
            let tail: String = text
                .chars()
                .rev()
                .take(STDERR_TAIL_CHARS)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            Some(json!({"index": shard.index, "label": shard.label, "stderrTail": tail}))
        })
        .collect();
    json!({
        "status": batch.status,
        "summary": summary,
        "failedShardLogs": failures,
        "summaryFile": batch_store(project_path)
            .summary_path(&batch.id)
            .strip_prefix(project_path)
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default(),
        "nextStep": "This is evidence, not acceptance: inspect failures and, for replicate, the differences and environment notes before drawing conclusions. Artifacts are under .somniq/compute/jobs/<jobId>/artifacts/.",
    })
}

fn cancel_batch(app: &AppHandle, project_path: &Path, batch_id: &str, shards: Option<Vec<usize>>) -> Result<BatchRecord, String> {
    let store = batch_store(project_path);
    let (batch, running) = {
        let _guard = ledger();
        let mut batch = store.get(batch_id).map_err(|error| error.to_string())?;
        let running = batch.cancel(shards.as_deref(), now_unix_ms());
        store.save(&batch).map_err(|error| error.to_string())?;
        (batch, running)
    };
    for (job_id, node_id) in running {
        host::cancel_job(app, job_id, (node_id != LOCAL_NODE_ID).then_some(node_id.as_str()));
    }
    if batch.is_active() {
        register(batch_id, project_path);
        ensure_pump(app);
    }
    emit_changed(app, batch_id);
    Ok(batch)
}

fn cancel_tool(call: &ClusterToolCall<'_>, value: &Value) -> Result<Value, String> {
    let batch_id = batch_id_of(value)?;
    let shards = value
        .get("shards")
        .and_then(Value::as_array)
        .map(|shards| {
            shards
                .iter()
                .filter_map(Value::as_u64)
                .filter_map(|index| usize::try_from(index).ok())
                .collect::<Vec<_>>()
        });
    let batch = cancel_batch(call.app, call.project_path, &batch_id, shards)?;
    Ok(json!({"status": "cancelling", "batch": brief(&batch)}))
}

// ── Commands ─────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterSnapshot {
    enabled: bool,
    nodes: Vec<NodeView>,
    batches: Vec<BatchRecord>,
    summaries: BTreeMap<String, BatchSummary>,
}

fn snapshot_at(app: &AppHandle, project_path: &Path) -> Result<ClusterSnapshot, String> {
    resume(app, project_path);
    let batches: Vec<BatchRecord> = batch_store(project_path)
        .list()
        .map_err(|error| error.to_string())?
        .into_iter()
        .take(20)
        .collect();
    let summaries = batches
        .iter()
        .map(|batch| (batch.id.clone(), batch.summary()))
        .collect();
    Ok(ClusterSnapshot {
        enabled: PluginStore::for_workspace(project_path).builtin_enabled(BUILTIN_CLUSTER),
        nodes: nodes(app),
        batches,
        summaries,
    })
}

fn current_project(app: &AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    current_project_binding(&app.state::<ProjectState>()).map(|(_, path)| path)
}

#[tauri::command]
pub async fn cluster_snapshot(app: AppHandle) -> Result<ClusterSnapshot, String> {
    let project_path = current_project(&app)?;
    off_main_thread(move || snapshot_at(&app, &project_path)).await
}

/// Cancel from the page. Main window only.
#[tauri::command]
pub async fn cluster_batch_cancel(
    app: AppHandle,
    window: tauri::Window,
    batch_id: String,
    shards: Option<Vec<usize>>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Batches can only be cancelled from SomniQ's main window.".into());
    }
    let project_path = current_project(&app)?;
    off_main_thread(move || cancel_batch(&app, &project_path, &batch_id, shards).map(|_| ())).await
}

/// Answer a `cluster_run` card. Main window only: nothing a model calls gets here.
#[tauri::command]
pub async fn cluster_approval_respond(
    window: tauri::Window,
    tool_use_id: String,
    digest: String,
    approve: bool,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Batches can only be approved in SomniQ's main window.".into());
    }
    let handle = approvals()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&tool_use_id)
        .ok_or("This card is no longer waiting for an answer.")?;
    if handle.digest != digest {
        return Err("The batch changed after this card was shown; nothing was started.".into());
    }
    handle
        .sender
        .send(approve)
        .map_err(|_| "The conversation that asked has ended.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_match_the_manifest_in_order() {
        let declared = runtime::plugins::builtin_manifest(BUILTIN_CLUSTER)
            .unwrap()
            .tools
            .iter()
            .map(|tool| tool.name)
            .collect::<Vec<_>>();
        let specs = cluster_tool_specs().into_iter().map(|spec| spec.name).collect::<Vec<_>>();
        assert_eq!(declared, specs);
        assert!(specs.iter().all(|name| is_cluster_tool(name)));
        let run = cluster_tool_specs().into_iter().find(|spec| spec.name == CLUSTER_RUN_TOOL).unwrap();
        assert_eq!(run.required_permission, PermissionMode::DangerFullAccess);
    }

    #[test]
    fn nobody_watching_means_no_batch() {
        assert!(approval_for(false, true).is_err());
        assert!(approval_for(false, false).is_err());
        assert_eq!(approval_for(true, true), Ok(Approval::Auto));
        assert_eq!(approval_for(true, false), Ok(Approval::Card));
    }

    #[test]
    fn declared_resources_and_retries_reach_the_spec_and_the_card() {
        let input: RunInput = serde_json::from_value(json!({
            "displayName": "seeds",
            "mode": "sweep",
            "workload": {"kind": "python", "entrypoint": "train.py"},
            "matrix": {"seed": [0, 1]},
            "resources": {"cpus": 4, "memoryGb": 1.5, "gpus": 1},
            "retries": 2
        }))
        .expect("input");
        let spec = spec_from(input).expect("spec");
        assert_eq!(spec.resources.cpus, Some(4));
        assert_eq!(spec.resources.memory_bytes, Some(1_610_612_736));
        assert_eq!(spec.resources.gpus, 1);
        assert_eq!(spec.retries, 2);
        assert_eq!(
            requirements_card(&spec),
            Some(json!({"cpus": 4, "memoryBytes": 1_610_612_736_u64, "gpus": 1, "retries": 2}))
        );

        assert!(resources_from(Some(ResourcesInput { memory_gb: Some(0.0), ..ResourcesInput::default() })).is_err());
        assert!(resources_from(Some(ResourcesInput { cpus: Some(0), ..ResourcesInput::default() })).is_err());
        assert_eq!(resources_from(None), Ok(ShardResources::default()));
        let plain = BatchSpec { resources: ShardResources::default(), retries: 0, ..spec };
        assert_eq!(requirements_card(&plain), None, "cards without needs are unchanged");
    }

    #[test]
    fn a_remote_attempt_is_lost_after_an_outage_or_past_its_lease() {
        let now = 10 * 60 * 60 * 1000;
        // Reachable and within its lease: still running.
        assert_eq!(remote_loss("fresh-node", now - 60_000, 1800, now), None);
        // Past its timeout plus the grace, even while reachable.
        let lease_ms = (1800 + REMOTE_RESULT_GRACE.as_secs() as i64) * 1000;
        assert!(remote_loss("fresh-node", now - lease_ms - 1, 1800, now)
            .is_some_and(|reason| reason.contains("timeout")));
        // Offline longer than the grace, however young the attempt.
        unreachable_since().lock().unwrap().insert(
            "gone-node".into(),
            Instant::now() - host::PEER_LOSS_GRACE - Duration::from_secs(1),
        );
        assert!(remote_loss("gone-node", now - 1_000, 1800, now)
            .is_some_and(|reason| reason.contains("unreachable")));
        // Offline, but only briefly: a reconnect may still resume it.
        unreachable_since().lock().unwrap().insert("blip-node".into(), Instant::now());
        assert_eq!(remote_loss("blip-node", now - 1_000, 1800, now), None);
    }

    #[test]
    fn paths_are_checked_before_anything_is_snapshotted() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("train.py"), "print(1)").unwrap();
        let spec = |entrypoint: &str, working: &str| BatchSpec {
            display_name: "x".into(),
            mode: BatchMode::Replicate,
            workload: ComputeWorkload::Python {
                entrypoint: entrypoint.into(),
                args: Vec::new(),
                interpreter: None,
            },
            working_directory: working.into(),
            environment: BTreeMap::new(),
            artifact_globs: Vec::new(),
            limits: ComputeResourceLimits::default(),
            matrix: BTreeMap::new(),
            replicas: 2,
            nodes: None,
            metric_tolerance: None,
            resources: ShardResources::default(),
            retries: 0,
        };
        assert!(check_paths(&spec("train.py", ""), dir.path()).is_ok());
        assert!(check_paths(&spec("missing.py", ""), dir.path()).is_err());
        assert!(check_paths(&spec("../train.py", ""), dir.path()).is_err());
        assert!(check_paths(&spec("train.py", "../"), dir.path()).is_err());
        let mut reserved = spec("train.py", "");
        reserved.environment.insert("SOMNIQ_BATCH_ID".into(), "x".into());
        assert!(check_paths(&reserved, dir.path()).is_err());
    }

    #[test]
    fn the_card_shows_the_real_command_line() {
        let line = command_line(&ComputeWorkload::Python {
            entrypoint: "train.py".into(),
            args: vec!["--seed".into(), "{seed}".into()],
            interpreter: Some("py".into()),
        });
        assert_eq!(line, "py train.py --seed {seed}");
    }
}
