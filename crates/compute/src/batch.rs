//! Batches: one verification task split into shards and spread over the
//! local worker and paired computers.
//!
//! ```text
//! Batch ──1:N── Shard ──1:M── Attempt (= one ordinary ComputeJob)
//! ```
//!
//! Everything here is pure bookkeeping — expansion, placement, retry and
//! summarising — so it can be tested without a transport. The desktop drives
//! it: it feeds node availability in, submits the attempts this module plans,
//! and reports their terminal results back.
//!
//! Invariants:
//! - A shard's definition is fixed at submission; a retry changes only where it
//!   runs. All attempts use the batch's single source snapshot.
//! - Every attempt carries the shard's `run_seq`. A result whose job is not the
//!   shard's current attempt is stale and ignored, so a worker that reappears
//!   after its shard was moved cannot overwrite the newer run.
//! - `Lost` (never ran, or ran somewhere unreachable) is moved to another
//!   node. A failure of the user's code is recorded as is — verification needs
//!   to see real failures — unless the batch asked for `retries`, which rerun a
//!   failed or timed-out shard, preferably on another machine.
//! - `replicate` places every replica on a different machine.
//! - A shard is placed only where its declared CPUs, memory and GPUs are free;
//!   a shard that names none takes the node's fair share of CPUs
//!   (logical CPUs / parallel limit), so slots and CPUs agree.

use remote_protocol::{
    ComputeArtifact, ComputeJobId, ComputeJobStatus, ComputeResourceLimits, ComputeResultManifest,
    ComputeWorkload,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// The node id the scheduler uses for this computer.
pub const LOCAL_NODE_ID: &str = "local";
pub const MAX_SHARDS: usize = 256;
pub const MAX_REPLICAS: usize = 16;
/// How many times a shard may be moved after its node was lost.
pub const MAX_REASSIGNMENTS: u32 = 2;
/// Upper bound on `BatchSpec::retries`.
pub const MAX_RETRIES: u32 = 3;
const BATCHES_DIR: &str = "batches";
const BATCH_FILE: &str = "batch.json";
const SUMMARY_FILE: &str = "summary.json";

#[derive(Debug, Error)]
pub enum BatchError {
    #[error("invalid batch: {0}")]
    Invalid(String),
    #[error("batch store I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("batch store JSON failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("batch {0} was not found")]
    NotFound(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchMode {
    /// The same entrypoint over the Cartesian product of a parameter matrix.
    Sweep,
    /// The same job, unchanged, on several different machines.
    Replicate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchSpec {
    pub display_name: String,
    pub mode: BatchMode,
    pub workload: ComputeWorkload,
    #[serde(default)]
    pub working_directory: String,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    #[serde(default)]
    pub artifact_globs: Vec<String>,
    #[serde(default)]
    pub limits: ComputeResourceLimits,
    /// `sweep` only: parameter name → values.
    #[serde(default)]
    pub matrix: BTreeMap<String, Vec<Value>>,
    /// `replicate` only: number of distinct machines.
    #[serde(default)]
    pub replicas: usize,
    /// Restrict placement to these node ids (`local` = this computer).
    #[serde(default)]
    pub nodes: Option<Vec<String>>,
    /// Relative tolerance when `replicate` compares numeric metrics.
    #[serde(default)]
    pub metric_tolerance: Option<f64>,
    /// What every shard needs on the machine that runs it.
    #[serde(default)]
    pub resources: ShardResources,
    /// How often a failed or timed-out shard is run again (0 = never).
    #[serde(default)]
    pub retries: u32,
}

/// What one shard needs on the machine that runs it. Unset CPUs mean the
/// node's fair share; GPUs are CUDA devices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShardResources {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gpus: usize,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShardSpec {
    pub index: usize,
    pub label: String,
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShardState {
    Queued,
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    /// Lost more often than it may be moved, or no eligible machine is left.
    Lost,
}

impl ShardState {
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttemptResult {
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub metrics: BTreeMap<String, Value>,
    #[serde(default)]
    pub artifacts: Vec<ComputeArtifact>,
    pub environment_fingerprint: Option<String>,
    pub worker_name: Option<String>,
    pub error: Option<String>,
}

impl From<&ComputeResultManifest> for AttemptResult {
    fn from(result: &ComputeResultManifest) -> Self {
        Self {
            exit_code: result.exit_code,
            duration_ms: result.duration_ms,
            metrics: result.metrics.clone(),
            artifacts: result.artifacts.clone(),
            environment_fingerprint: result.environment_fingerprint.clone(),
            worker_name: result.worker_name.clone(),
            error: result.error.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    pub run_seq: u32,
    pub job_id: ComputeJobId,
    pub node_id: String,
    pub node_name: String,
    pub started_at_unix_ms: i64,
    pub status: ComputeJobStatus,
    #[serde(default)]
    pub finished_at_unix_ms: Option<i64>,
    #[serde(default)]
    pub result: Option<AttemptResult>,
    /// CPUs reserved on the node while this attempt runs (0 in records from
    /// before reservations: count the node's fair share).
    #[serde(default)]
    pub cpus: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// CUDA device indices given to this attempt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpu_indices: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShardRecord {
    pub spec: ShardSpec,
    pub state: ShardState,
    pub run_seq: u32,
    pub reassignments: u32,
    /// Nodes this shard must not go back to (lost it before).
    #[serde(default)]
    pub excluded_nodes: BTreeSet<String>,
    #[serde(default)]
    pub attempts: Vec<Attempt>,
    #[serde(default)]
    pub note: Option<String>,
    /// Retries of a failed or timed-out run used so far.
    #[serde(default)]
    pub retries_used: u32,
    /// The node the last failed run used; a retry prefers another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avoid_node: Option<String>,
}

impl ShardRecord {
    #[must_use]
    pub fn current_attempt(&self) -> Option<&Attempt> {
        self.attempts
            .iter()
            .rev()
            .find(|attempt| attempt.run_seq == self.run_seq)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    Running,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchSource {
    pub sha256: String,
    pub size_bytes: u64,
    /// Project-relative path of the snapshot ZIP every attempt uses.
    pub bundle_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRecord {
    pub id: String,
    pub project_id: String,
    pub created_at_unix_ms: i64,
    pub updated_at_unix_ms: i64,
    pub spec: BatchSpec,
    pub source: BatchSource,
    pub status: BatchStatus,
    pub shards: Vec<ShardRecord>,
    #[serde(default)]
    pub session_id: Option<String>,
}

/// A worker the scheduler may place shards on, as the desktop sees it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAvailability {
    pub node_id: String,
    pub node_name: String,
    pub online: bool,
    pub free_slots: usize,
    pub logical_cpus: usize,
    /// CPUs a shard that names none is given: logical CPUs / parallel limit.
    pub default_cpus: usize,
    /// CPUs not reserved by running batch attempts.
    pub free_cpus: usize,
    /// Physical memory, when known; unknown memory is not checked.
    pub memory_bytes: Option<u64>,
    /// Memory not reserved by running batch attempts, when known.
    pub free_memory_bytes: Option<u64>,
    /// CUDA devices, when known. A shard that needs GPUs only goes where
    /// they are known to exist.
    pub gpu_count: Option<usize>,
    /// CUDA device indices not given to a running attempt.
    pub free_gpus: Vec<usize>,
}

impl NodeAvailability {
    /// A node with `slots` free slots and nothing else known or reserved.
    #[must_use]
    pub fn with_slots(node_id: &str, node_name: &str, online: bool, slots: usize, logical_cpus: usize, parallel_limit: usize) -> Self {
        let logical_cpus = logical_cpus.max(1);
        let default_cpus = (logical_cpus / parallel_limit.max(1)).max(1);
        Self {
            node_id: node_id.to_string(),
            node_name: node_name.to_string(),
            online,
            free_slots: slots,
            logical_cpus,
            default_cpus,
            free_cpus: logical_cpus,
            memory_bytes: None,
            free_memory_bytes: None,
            gpu_count: None,
            free_gpus: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub shard_index: usize,
    pub run_seq: u32,
    pub node_id: String,
    pub node_name: String,
    /// CPUs reserved (also exported as the thread-count variables).
    pub cpus: usize,
    /// Memory reserved and enforced as the attempt's memory limit.
    pub memory_bytes: Option<u64>,
    /// CUDA devices given to the attempt (`CUDA_VISIBLE_DEVICES`).
    pub gpu_indices: Vec<usize>,
}

/// What happened when a job's terminal result was reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptOutcome {
    /// The job is not the current attempt of any shard.
    Stale,
    /// The shard went back to the queue to run elsewhere.
    Requeued,
    /// The shard reached a terminal state.
    Settled(ShardState),
}

// ---------------------------------------------------------------------------
// Expansion
// ---------------------------------------------------------------------------

/// Validate a spec and expand it into its fixed shard list.
pub fn expand_shards(spec: &BatchSpec) -> Result<Vec<ShardSpec>, BatchError> {
    if spec.display_name.trim().is_empty() {
        return Err(BatchError::Invalid("displayName is empty".into()));
    }
    if spec.retries > MAX_RETRIES {
        return Err(BatchError::Invalid(format!(
            "retries must be at most {MAX_RETRIES}"
        )));
    }
    if spec.resources.cpus == Some(0) {
        return Err(BatchError::Invalid("resources.cpus must be at least 1".into()));
    }
    if spec.resources.memory_bytes == Some(0) {
        return Err(BatchError::Invalid("resources.memory must be above 0".into()));
    }
    if let Some(tolerance) = spec.metric_tolerance {
        if !(0.0..=1.0).contains(&tolerance) {
            return Err(BatchError::Invalid(
                "metricTolerance must be between 0 and 1".into(),
            ));
        }
    }
    match spec.mode {
        BatchMode::Sweep => {
            if spec.matrix.is_empty() {
                return Err(BatchError::Invalid("sweep needs a non-empty matrix".into()));
            }
            let mut total = 1_usize;
            for (name, values) in &spec.matrix {
                if !valid_param_name(name) {
                    return Err(BatchError::Invalid(format!(
                        "matrix parameter {name:?} must use letters, digits and _ only"
                    )));
                }
                if values.is_empty() {
                    return Err(BatchError::Invalid(format!(
                        "matrix parameter {name:?} has no values"
                    )));
                }
                if let Some(value) = values
                    .iter()
                    .find(|value| value.is_array() || value.is_object() || value.is_null())
                {
                    return Err(BatchError::Invalid(format!(
                        "matrix parameter {name:?} has a non-scalar value {value}"
                    )));
                }
                total = total.saturating_mul(values.len());
            }
            if total > MAX_SHARDS {
                return Err(BatchError::Invalid(format!(
                    "the matrix expands to {total} shards; the limit is {MAX_SHARDS}"
                )));
            }
            let mut shards = vec![BTreeMap::new()];
            for (name, values) in &spec.matrix {
                shards = shards
                    .into_iter()
                    .flat_map(|params: BTreeMap<String, Value>| {
                        values.iter().map(move |value| {
                            let mut params = params.clone();
                            params.insert(name.clone(), value.clone());
                            params
                        })
                    })
                    .collect();
            }
            Ok(shards
                .into_iter()
                .enumerate()
                .map(|(index, params)| ShardSpec {
                    index,
                    label: params
                        .iter()
                        .map(|(name, value)| format!("{name}={}", scalar_text(value)))
                        .collect::<Vec<_>>()
                        .join(", "),
                    params,
                })
                .collect())
        }
        BatchMode::Replicate => {
            if !(2..=MAX_REPLICAS).contains(&spec.replicas) {
                return Err(BatchError::Invalid(format!(
                    "replicate needs 2 to {MAX_REPLICAS} replicas"
                )));
            }
            if !spec.matrix.is_empty() {
                return Err(BatchError::Invalid(
                    "replicate runs one unchanged job; use sweep for a matrix".into(),
                ));
            }
            Ok((0..spec.replicas)
                .map(|index| ShardSpec {
                    index,
                    label: format!("replica {}", index + 1),
                    params: BTreeMap::new(),
                })
                .collect())
        }
    }
}

fn valid_param_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The workload and environment one shard runs with: `{name}` in arguments is
/// replaced by the parameter value, and every parameter is also exported as
/// `SOMNIQ_PARAM_<NAME>`, next to `SOMNIQ_SHARD_INDEX` / `SOMNIQ_SHARD_COUNT`.
#[must_use]
pub fn shard_job(
    spec: &BatchSpec,
    shard: &ShardSpec,
    shard_count: usize,
) -> (ComputeWorkload, BTreeMap<String, String>) {
    let substitute = |arg: &String| {
        shard.params.iter().fold(arg.clone(), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), &scalar_text(value))
        })
    };
    let workload = match &spec.workload {
        ComputeWorkload::Command { executable, args } => ComputeWorkload::Command {
            executable: executable.clone(),
            args: args.iter().map(substitute).collect(),
        },
        ComputeWorkload::Python {
            entrypoint,
            args,
            interpreter,
        } => ComputeWorkload::Python {
            entrypoint: entrypoint.clone(),
            args: args.iter().map(substitute).collect(),
            interpreter: interpreter.clone(),
        },
        ComputeWorkload::Notebook {
            notebook_path,
            kernel,
            parameters,
            stop_on_error,
        } => {
            let mut parameters = parameters.clone();
            for (name, value) in &shard.params {
                parameters.insert(name.clone(), value.clone());
            }
            ComputeWorkload::Notebook {
                notebook_path: notebook_path.clone(),
                kernel: kernel.clone(),
                parameters,
                stop_on_error: *stop_on_error,
            }
        }
    };
    let mut environment = spec.environment.clone();
    environment.insert("SOMNIQ_SHARD_INDEX".into(), shard.index.to_string());
    environment.insert("SOMNIQ_SHARD_COUNT".into(), shard_count.to_string());
    if spec.mode == BatchMode::Replicate {
        environment.insert("SOMNIQ_REPLICA".into(), shard.index.to_string());
    }
    for (name, value) in &shard.params {
        environment.insert(
            format!("SOMNIQ_PARAM_{}", name.to_ascii_uppercase()),
            scalar_text(value),
        );
    }
    (workload, environment)
}

/// Thread-count variables numeric libraries read (`OpenMP`, MKL, `OpenBLAS`,
/// `NumExpr`, Accelerate). Without them each shard would start one thread per
/// core and shards sharing a machine would oversubscribe it.
pub const THREAD_ENV_VARS: [&str; 5] = [
    "OMP_NUM_THREADS",
    "MKL_NUM_THREADS",
    "OPENBLAS_NUM_THREADS",
    "NUMEXPR_NUM_THREADS",
    "VECLIB_MAXIMUM_THREADS",
];

/// Export what `placement` reserved: `SOMNIQ_CPUS`, the thread-count
/// variables (unless the batch set them itself) and, for GPU shards,
/// `CUDA_VISIBLE_DEVICES` in `nvidia-smi` (PCI bus) order.
pub fn apply_placement_environment(
    environment: &mut BTreeMap<String, String>,
    placement: &Placement,
) {
    let cpus = placement.cpus.max(1).to_string();
    environment.insert("SOMNIQ_CPUS".into(), cpus.clone());
    for name in THREAD_ENV_VARS {
        environment.entry(name.to_string()).or_insert_with(|| cpus.clone());
    }
    if !placement.gpu_indices.is_empty() {
        environment.insert("CUDA_DEVICE_ORDER".into(), "PCI_BUS_ID".into());
        environment.insert(
            "CUDA_VISIBLE_DEVICES".into(),
            placement
                .gpu_indices
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
    }
}

// ---------------------------------------------------------------------------
// Scheduling
// ---------------------------------------------------------------------------

impl BatchRecord {
    #[must_use]
    pub fn new(
        id: String,
        project_id: String,
        spec: BatchSpec,
        shards: Vec<ShardSpec>,
        source: BatchSource,
        now_unix_ms: i64,
    ) -> Self {
        Self {
            id,
            project_id,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
            spec,
            source,
            status: BatchStatus::Running,
            shards: shards
                .into_iter()
                .map(|spec| ShardRecord {
                    spec,
                    state: ShardState::Queued,
                    run_seq: 0,
                    reassignments: 0,
                    excluded_nodes: BTreeSet::new(),
                    attempts: Vec::new(),
                    note: None,
                    retries_used: 0,
                    avoid_node: None,
                })
                .collect(),
            session_id: None,
        }
    }

    fn allows_node(&self, node_id: &str) -> bool {
        self.spec
            .nodes
            .as_ref()
            .is_none_or(|nodes| nodes.iter().any(|allowed| allowed == node_id))
    }

    /// Nodes a replica already occupies (running or done), so the next one
    /// goes somewhere else.
    fn replica_nodes(&self, except_shard: usize) -> BTreeSet<String> {
        self.shards
            .iter()
            .filter(|shard| shard.spec.index != except_shard)
            .filter(|shard| matches!(shard.state, ShardState::Running | ShardState::Succeeded))
            .filter_map(|shard| shard.current_attempt().map(|a| a.node_id.clone()))
            .collect()
    }

    fn eligible(&self, shard: &ShardRecord, node: &NodeAvailability) -> bool {
        self.allows_node(&node.node_id)
            && !shard.excluded_nodes.contains(&node.node_id)
            && (self.spec.mode != BatchMode::Replicate
                || !self.replica_nodes(shard.spec.index).contains(&node.node_id))
    }

    /// CPUs a shard of this batch takes on `node`.
    fn cpus_on(&self, node: &NodeAvailability) -> usize {
        self.spec.resources.cpus.unwrap_or(node.default_cpus).max(1)
    }

    /// Whether the shard could ever run on `node` as far as its size goes.
    /// Offline nodes are given the benefit of the doubt: what they have is
    /// learned when they come back.
    fn could_fit(&self, node: &NodeAvailability) -> bool {
        if !node.online {
            return true;
        }
        let needs = &self.spec.resources;
        self.cpus_on(node) <= node.logical_cpus
            && needs
                .memory_bytes
                .is_none_or(|memory| node.memory_bytes.is_none_or(|total| memory <= total))
            && (needs.gpus == 0 || node.gpu_count.is_some_and(|count| needs.gpus <= count))
    }

    /// Choose nodes for queued shards. Does not change the record: the caller
    /// submits each placement and then calls [`Self::start_attempt`].
    ///
    /// Shards with no eligible node among `nodes` — even offline ones — that
    /// is also big enough can never run; they are settled as `Lost` here.
    #[allow(clippy::too_many_lines)] // one placement pass; splitting it scatters the bookkeeping
    pub fn plan(&mut self, nodes: &[NodeAvailability]) -> Vec<Placement> {
        struct Free {
            slots: usize,
            cpus: usize,
            memory: Option<u64>,
            gpus: Vec<usize>,
        }
        if self.status != BatchStatus::Running {
            return Vec::new();
        }
        let mut free: BTreeMap<&str, Free> = nodes
            .iter()
            .filter(|node| node.online)
            .map(|node| {
                (
                    node.node_id.as_str(),
                    Free {
                        slots: node.free_slots,
                        cpus: node.free_cpus,
                        memory: node.free_memory_bytes,
                        gpus: node.free_gpus.clone(),
                    },
                )
            })
            .collect();
        let needs = self.spec.resources.clone();
        let fits_now = |node: &NodeAvailability, room: &Free| {
            room.slots > 0
                && self.cpus_on(node) <= room.cpus
                && needs
                    .memory_bytes
                    .is_none_or(|memory| room.memory.is_none_or(|left| memory <= left))
                && needs.gpus <= room.gpus.len()
                && (needs.gpus == 0 || node.gpu_count.is_some())
        };
        let mut placements = Vec::new();
        let mut claimed_by_replicas: BTreeSet<String> = BTreeSet::new();
        let mut unplaceable = Vec::new();
        for shard in self.shards.iter().filter(|s| s.state == ShardState::Queued) {
            if !nodes
                .iter()
                .any(|node| self.eligible(shard, node) && self.could_fit(node))
            {
                unplaceable.push(shard.spec.index);
                continue;
            }
            let best = nodes
                .iter()
                .filter(|node| {
                    node.online
                        && free
                            .get(node.node_id.as_str())
                            .is_some_and(|room| fits_now(node, room))
                })
                .filter(|node| self.eligible(shard, node))
                .filter(|node| {
                    self.spec.mode != BatchMode::Replicate
                        || !claimed_by_replicas.contains(&node.node_id)
                })
                .max_by(|a, b| {
                    let avoided = |node: &NodeAvailability| {
                        shard.avoid_node.as_deref() == Some(node.node_id.as_str())
                    };
                    // A retry goes elsewhere when it can.
                    avoided(b)
                        .cmp(&avoided(a))
                        .then(free[a.node_id.as_str()].slots.cmp(&free[b.node_id.as_str()].slots))
                        .then(a.logical_cpus.cmp(&b.logical_cpus))
                        // Deterministic: lower id wins a tie.
                        .then(b.node_id.cmp(&a.node_id))
                });
            if let Some(node) = best {
                let cpus = self.cpus_on(node);
                let mut gpu_indices = Vec::new();
                if let Some(room) = free.get_mut(node.node_id.as_str()) {
                    room.slots -= 1;
                    room.cpus -= cpus;
                    if let (Some(left), Some(memory)) = (room.memory.as_mut(), needs.memory_bytes) {
                        *left -= memory;
                    }
                    gpu_indices = room.gpus.drain(..needs.gpus).collect();
                }
                if self.spec.mode == BatchMode::Replicate {
                    claimed_by_replicas.insert(node.node_id.clone());
                }
                placements.push(Placement {
                    shard_index: shard.spec.index,
                    run_seq: shard.run_seq + 1,
                    node_id: node.node_id.clone(),
                    node_name: node.node_name.clone(),
                    cpus,
                    memory_bytes: needs.memory_bytes,
                    gpu_indices,
                });
            }
        }
        for index in unplaceable {
            let replicate = self.spec.mode == BatchMode::Replicate;
            let sized = needs != ShardResources::default();
            if let Some(shard) = self.shards.get_mut(index) {
                shard.state = ShardState::Lost;
                shard.note = Some(if replicate {
                    "no further distinct machine is available for this replica".into()
                } else if sized {
                    "no eligible machine has the CPUs, memory or GPUs this shard needs".into()
                } else {
                    "no eligible machine is available for this shard".into()
                });
            }
        }
        placements
    }

    /// Record that `placement` was submitted as `job_id`.
    pub fn start_attempt(&mut self, placement: &Placement, job_id: ComputeJobId, now_unix_ms: i64) {
        let Some(shard) = self.shards.get_mut(placement.shard_index) else {
            return;
        };
        if shard.state != ShardState::Queued || placement.run_seq != shard.run_seq + 1 {
            return;
        }
        shard.run_seq = placement.run_seq;
        shard.state = ShardState::Running;
        shard.attempts.push(Attempt {
            run_seq: placement.run_seq,
            job_id,
            node_id: placement.node_id.clone(),
            node_name: placement.node_name.clone(),
            started_at_unix_ms: now_unix_ms,
            status: ComputeJobStatus::Queued,
            finished_at_unix_ms: None,
            result: None,
            cpus: placement.cpus,
            memory_bytes: placement.memory_bytes,
            gpu_indices: placement.gpu_indices.clone(),
        });
        self.updated_at_unix_ms = now_unix_ms;
    }

    /// Report a job's terminal status. `charge` is false for refusals that are
    /// not the node's fault (it was simply full), which requeue without using
    /// up the shard's reassignment budget or excluding the node.
    pub fn finish_attempt(
        &mut self,
        job_id: ComputeJobId,
        status: ComputeJobStatus,
        result: Option<AttemptResult>,
        charge: bool,
        now_unix_ms: i64,
    ) -> AttemptOutcome {
        let Some(shard) = self.shards.iter_mut().find(|shard| {
            shard.state == ShardState::Running
                && shard
                    .current_attempt()
                    .is_some_and(|attempt| attempt.job_id == job_id)
        }) else {
            // Still record the late result on the attempt it belongs to, for
            // the audit trail, without touching the shard.
            for shard in &mut self.shards {
                if let Some(attempt) = shard
                    .attempts
                    .iter_mut()
                    .find(|a| a.job_id == job_id && !a.status.is_terminal())
                {
                    attempt.status = status;
                    attempt.finished_at_unix_ms = Some(now_unix_ms);
                    attempt.result = result;
                    break;
                }
            }
            return AttemptOutcome::Stale;
        };
        let run_seq = shard.run_seq;
        let attempt = shard
            .attempts
            .iter_mut()
            .rev()
            .find(|attempt| attempt.run_seq == run_seq)
            .expect("current attempt exists");
        attempt.status = status;
        attempt.finished_at_unix_ms = Some(now_unix_ms);
        attempt.result = result;
        let node_id = attempt.node_id.clone();
        self.updated_at_unix_ms = now_unix_ms;
        let state = match status {
            ComputeJobStatus::Succeeded => ShardState::Succeeded,
            ComputeJobStatus::Failed | ComputeJobStatus::TimedOut
                if shard.retries_used < self.spec.retries =>
            {
                shard.retries_used += 1;
                shard.avoid_node = Some(node_id);
                shard.state = ShardState::Queued;
                return AttemptOutcome::Requeued;
            }
            ComputeJobStatus::Failed => ShardState::Failed,
            ComputeJobStatus::TimedOut => ShardState::TimedOut,
            ComputeJobStatus::Cancelled => ShardState::Cancelled,
            ComputeJobStatus::Lost => {
                if !charge {
                    shard.state = ShardState::Queued;
                    return AttemptOutcome::Requeued;
                }
                if shard.reassignments < MAX_REASSIGNMENTS {
                    shard.reassignments += 1;
                    shard.excluded_nodes.insert(node_id);
                    shard.state = ShardState::Queued;
                    return AttemptOutcome::Requeued;
                }
                ShardState::Lost
            }
            // Not terminal; the caller reports only terminal results.
            ComputeJobStatus::Queued | ComputeJobStatus::Preparing | ComputeJobStatus::Running => {
                return AttemptOutcome::Stale;
            }
        };
        shard.state = state;
        if self.status == BatchStatus::Running && self.shards.iter().all(|s| s.state.is_terminal())
        {
            self.status = BatchStatus::Completed;
        }
        AttemptOutcome::Settled(state)
    }

    /// Settle the batch once every shard is terminal (also after `plan`
    /// settled unplaceable shards).
    pub fn settle_if_done(&mut self) -> bool {
        if self.status == BatchStatus::Running && self.shards.iter().all(|s| s.state.is_terminal())
        {
            self.status = BatchStatus::Completed;
            return true;
        }
        false
    }

    /// Cancel the batch, or just the given shards. Queued shards are settled
    /// immediately; the returned running jobs must be cancelled by the caller,
    /// and their `Cancelled` results settle those shards.
    pub fn cancel(
        &mut self,
        shard_indexes: Option<&[usize]>,
        now_unix_ms: i64,
    ) -> Vec<(ComputeJobId, String)> {
        let mut running = Vec::new();
        for shard in &mut self.shards {
            if shard_indexes.is_some_and(|indexes| !indexes.contains(&shard.spec.index)) {
                continue;
            }
            match shard.state {
                ShardState::Queued => {
                    shard.state = ShardState::Cancelled;
                    shard.note = Some("cancelled before it started".into());
                }
                ShardState::Running => {
                    if let Some(attempt) = shard.current_attempt() {
                        running.push((attempt.job_id, attempt.node_id.clone()));
                    }
                }
                _ => {}
            }
        }
        if shard_indexes.is_none() {
            self.status = BatchStatus::Cancelled;
        }
        self.updated_at_unix_ms = now_unix_ms;
        if self.status == BatchStatus::Running {
            self.settle_if_done();
        }
        running
    }

    /// Jobs currently running on `node_id` for this batch.
    #[must_use]
    pub fn running_on(&self, node_id: &str) -> usize {
        self.shards
            .iter()
            .filter(|shard| shard.state == ShardState::Running)
            .filter(|shard| shard.current_attempt().is_some_and(|a| a.node_id == node_id))
            .count()
    }

    /// Running attempts with the node they run on and what they reserve there.
    #[must_use]
    pub fn running_attempts(&self) -> Vec<&Attempt> {
        self.shards
            .iter()
            .filter(|shard| shard.state == ShardState::Running)
            .filter_map(ShardRecord::current_attempt)
            .collect()
    }

    /// Running attempts, for reconciling against the job ledger.
    #[must_use]
    pub fn running_jobs(&self) -> Vec<ComputeJobId> {
        self.shards
            .iter()
            .filter(|shard| shard.state == ShardState::Running)
            .filter_map(|shard| shard.current_attempt().map(|a| a.job_id))
            .collect()
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.status == BatchStatus::Running
            || self.shards.iter().any(|s| s.state == ShardState::Running)
    }
}

// ---------------------------------------------------------------------------
// Summary
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShardSummary {
    pub index: usize,
    pub label: String,
    pub params: BTreeMap<String, Value>,
    pub state: ShardState,
    pub node_name: Option<String>,
    pub attempts: usize,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    pub metrics: BTreeMap<String, Value>,
    pub artifacts: BTreeMap<String, String>,
    pub environment_fingerprint: Option<String>,
    pub error: Option<String>,
    pub job_id: Option<ComputeJobId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplicationVerdict {
    /// Every succeeded replica produced the same artifacts and metrics.
    Consistent,
    /// At least two succeeded replicas disagree.
    Diverged,
    /// Fewer than two replicas succeeded; nothing to compare.
    Insufficient,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplicationReport {
    pub verdict: ReplicationVerdict,
    pub compared_replicas: usize,
    pub differences: Vec<String>,
    pub environments: Vec<String>,
    pub environments_differ: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchSummary {
    pub batch_id: String,
    pub display_name: String,
    pub mode: BatchMode,
    pub status: BatchStatus,
    pub source_sha256: String,
    pub counts: BTreeMap<String, usize>,
    pub shards: Vec<ShardSummary>,
    #[serde(default)]
    pub replication: Option<ReplicationReport>,
    /// The summary is evidence for review, never an acceptance decision.
    pub acceptance: String,
}

impl BatchRecord {
    #[must_use]
    pub fn summary(&self) -> BatchSummary {
        let shards: Vec<ShardSummary> = self
            .shards
            .iter()
            .map(|shard| {
                let attempt = shard.current_attempt();
                let result = attempt.and_then(|a| a.result.as_ref());
                ShardSummary {
                    index: shard.spec.index,
                    label: shard.spec.label.clone(),
                    params: shard.spec.params.clone(),
                    state: shard.state,
                    node_name: attempt.map(|a| a.node_name.clone()),
                    attempts: shard.attempts.len(),
                    exit_code: result.and_then(|r| r.exit_code),
                    duration_ms: result.and_then(|r| r.duration_ms),
                    metrics: result.map(|r| r.metrics.clone()).unwrap_or_default(),
                    artifacts: result
                        .map(|r| {
                            r.artifacts
                                .iter()
                                .map(|a| (a.path.clone(), a.sha256.clone()))
                                .collect()
                        })
                        .unwrap_or_default(),
                    environment_fingerprint: result.and_then(|r| r.environment_fingerprint.clone()),
                    error: result.and_then(|r| r.error.clone()).or(shard.note.clone()),
                    job_id: attempt.map(|a| a.job_id),
                }
            })
            .collect();
        let mut counts = BTreeMap::new();
        for shard in &shards {
            *counts
                .entry(
                    serde_json::to_value(shard.state)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_default(),
                )
                .or_insert(0) += 1;
        }
        let replication = (self.spec.mode == BatchMode::Replicate)
            .then(|| compare_replicas(&shards, self.spec.metric_tolerance.unwrap_or(0.0)));
        BatchSummary {
            batch_id: self.id.clone(),
            display_name: self.spec.display_name.clone(),
            mode: self.spec.mode,
            status: self.status,
            source_sha256: self.source.sha256.clone(),
            counts,
            shards,
            replication,
            acceptance: "not_evaluated".into(),
        }
    }
}

fn compare_replicas(shards: &[ShardSummary], tolerance: f64) -> ReplicationReport {
    let succeeded: Vec<&ShardSummary> = shards
        .iter()
        .filter(|shard| shard.state == ShardState::Succeeded)
        .collect();
    let environments: Vec<String> = succeeded
        .iter()
        .map(|shard| {
            format!(
                "{}: {}",
                shard.node_name.as_deref().unwrap_or("?"),
                shard.environment_fingerprint.as_deref().unwrap_or("unknown")
            )
        })
        .collect();
    let environments_differ = succeeded
        .iter()
        .map(|shard| shard.environment_fingerprint.as_deref())
        .collect::<BTreeSet<_>>()
        .len()
        > 1;
    let Some((reference, rest)) = succeeded.split_first() else {
        return ReplicationReport {
            verdict: ReplicationVerdict::Insufficient,
            compared_replicas: 0,
            differences: Vec::new(),
            environments,
            environments_differ,
        };
    };
    if rest.is_empty() {
        return ReplicationReport {
            verdict: ReplicationVerdict::Insufficient,
            compared_replicas: 1,
            differences: Vec::new(),
            environments,
            environments_differ,
        };
    }
    let name = |shard: &ShardSummary| {
        format!(
            "{} ({})",
            shard.label,
            shard.node_name.as_deref().unwrap_or("?")
        )
    };
    let mut differences = Vec::new();
    for other in rest {
        let paths: BTreeSet<&String> = reference
            .artifacts
            .keys()
            .chain(other.artifacts.keys())
            .collect();
        for path in paths {
            match (reference.artifacts.get(path), other.artifacts.get(path)) {
                (Some(a), Some(b)) if a == b => {}
                (Some(_), Some(_)) => differences.push(format!(
                    "artifact {path}: content differs between {} and {}",
                    name(reference),
                    name(other)
                )),
                (Some(_), None) => differences.push(format!(
                    "artifact {path}: missing on {}",
                    name(other)
                )),
                (None, Some(_)) => differences.push(format!(
                    "artifact {path}: missing on {}",
                    name(reference)
                )),
                (None, None) => {}
            }
        }
        let metrics: BTreeSet<&String> = reference
            .metrics
            .keys()
            .chain(other.metrics.keys())
            .collect();
        for metric in metrics {
            let (a, b) = (reference.metrics.get(metric), other.metrics.get(metric));
            if !metric_matches(a, b, tolerance) {
                differences.push(format!(
                    "metric {metric}: {} on {} vs {} on {}",
                    a.map_or_else(|| "missing".into(), Value::to_string),
                    name(reference),
                    b.map_or_else(|| "missing".into(), Value::to_string),
                    name(other)
                ));
            }
        }
    }
    ReplicationReport {
        verdict: if differences.is_empty() {
            ReplicationVerdict::Consistent
        } else {
            ReplicationVerdict::Diverged
        },
        compared_replicas: succeeded.len(),
        differences,
        environments,
        environments_differ,
    }
}

fn metric_matches(a: Option<&Value>, b: Option<&Value>, tolerance: f64) -> bool {
    match (a, b) {
        (Some(Value::Number(a)), Some(Value::Number(b))) => {
            match (a.as_f64(), b.as_f64()) {
                (Some(a), Some(b)) => {
                    let scale = a.abs().max(b.abs());
                    (a - b).abs() <= tolerance * scale || a == b
                }
                _ => a == b,
            }
        }
        (a, b) => a == b,
    }
}

// ---------------------------------------------------------------------------
// Ledger
// ---------------------------------------------------------------------------

/// `<compute root>/batches/<batch id>/{batch.json, summary.json}`. Attempts
/// stay in the ordinary job ledger; a batch only references their ids.
#[derive(Debug, Clone)]
pub struct BatchStore {
    root: PathBuf,
}

impl BatchStore {
    #[must_use]
    pub fn new(compute_root: impl Into<PathBuf>) -> Self {
        Self {
            root: compute_root.into().join(BATCHES_DIR),
        }
    }

    #[must_use]
    pub fn batch_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn save(&self, batch: &BatchRecord) -> Result<(), BatchError> {
        validate_batch_id(&batch.id)?;
        let dir = self.batch_dir(&batch.id);
        fs::create_dir_all(&dir)?;
        write_atomic(&dir.join(BATCH_FILE), &serde_json::to_vec_pretty(batch)?)?;
        if !batch.is_active() {
            write_atomic(
                &dir.join(SUMMARY_FILE),
                &serde_json::to_vec_pretty(&batch.summary())?,
            )?;
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<BatchRecord, BatchError> {
        validate_batch_id(id)?;
        let path = self.batch_dir(id).join(BATCH_FILE);
        if !path.is_file() {
            return Err(BatchError::NotFound(id.to_string()));
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    /// Newest first.
    pub fn list(&self) -> Result<Vec<BatchRecord>, BatchError> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Ok(Vec::new());
        };
        let mut batches = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .filter_map(|id| self.get(&id).ok())
            .collect::<Vec<_>>();
        batches.sort_by(|a, b| b.created_at_unix_ms.cmp(&a.created_at_unix_ms));
        Ok(batches)
    }

    #[must_use]
    pub fn summary_path(&self, id: &str) -> PathBuf {
        self.batch_dir(id).join(SUMMARY_FILE)
    }
}

fn validate_batch_id(id: &str) -> Result<(), BatchError> {
    if id.is_empty()
        || id.len() > 64
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(BatchError::Invalid(format!("bad batch id {id:?}")));
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes)?;
    fs::rename(temp, path)
}

#[cfg(test)]
#[path = "tests/batch.rs"]
mod tests;
