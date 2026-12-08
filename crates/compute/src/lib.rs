#![forbid(unsafe_code)]

mod batch;
mod env_probe;
mod metrics;
mod runner;
mod store;

pub use remote_protocol::{
    ComputeArtifact, ComputeJobEvent, ComputeJobEventPayload, ComputeJobId, ComputeJobRequest,
    ComputeJobStatus, ComputeLogStream, ComputeNodeCapabilities, ComputeResourceLimits,
    ComputeResultManifest, ComputeWireMessage, ComputeWorkload,
};
pub use batch::{
    expand_shards, shard_job, Attempt, AttemptOutcome, AttemptResult, BatchError, BatchMode,
    BatchRecord, BatchSource, BatchSpec, BatchStatus, BatchStore, BatchSummary, NodeAvailability,
    Placement, ReplicationReport, ReplicationVerdict, ShardRecord, ShardSpec, ShardState,
    ShardSummary, LOCAL_NODE_ID, MAX_REASSIGNMENTS, MAX_REPLICAS, MAX_SHARDS,
};
pub use env_probe::{default_python, environment_fingerprint, package_digest};
pub use metrics::{METRICS_FILE, METRIC_LINE_PREFIX};
pub use runner::{ComputeRunner, ComputeRunnerError, WorkerIdentity};
pub use store::{ComputeJobRecord, ComputeJobStore, ComputeStoreError, ComputeTarget};
