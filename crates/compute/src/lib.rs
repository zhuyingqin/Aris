#![forbid(unsafe_code)]

mod batch;
mod env_probe;
mod metrics;
mod resources;
mod runner;
mod store;

pub use remote_protocol::{
    ComputeArtifact, ComputeJobEvent, ComputeJobEventPayload, ComputeJobId, ComputeJobRequest,
    ComputeJobStatus, ComputeLogStream, ComputeNodeCapabilities, ComputeResourceLimits,
    ComputeResultManifest, ComputeWireMessage, ComputeWorkload,
};
pub use batch::{
    apply_placement_environment, expand_shards, shard_job, Attempt, AttemptOutcome, AttemptResult, BatchError, BatchMode,
    BatchRecord, BatchSource, BatchSpec, BatchStatus, BatchStore, BatchSummary, NodeAvailability,
    Placement, ReplicationReport, ReplicationVerdict, ShardRecord, ShardResources, ShardSpec,
    ShardState, ShardSummary, LOCAL_NODE_ID, MAX_REASSIGNMENTS, MAX_REPLICAS, MAX_RETRIES,
    MAX_SHARDS, THREAD_ENV_VARS,
};
pub use env_probe::{default_python, environment_fingerprint, package_digest};
pub use metrics::{METRICS_FILE, METRIC_LINE_PREFIX};
pub use resources::{local_resource_status, physical_memory_bytes};
pub use runner::{
    ComputeRunner, ComputeRunnerError, ProcessPolicy, WorkerIdentity, MEMORY_LIMIT_ERROR,
    OWNER_BUSY, WORKER_AT_CAPACITY,
};
pub use store::{ComputeJobRecord, ComputeJobStore, ComputeStoreError, ComputeTarget};
