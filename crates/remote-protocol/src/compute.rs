use crate::{
    Base64UrlBytes, ComputeJobId, ControlRequest, ControlResponse, DeviceId, ProtocolVersion,
    CURRENT_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const COMPUTE_MAX_LOG_CHUNK_BYTES: usize = 64 * 1024;
pub const COMPUTE_MAX_ARTIFACT_CHUNK_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeJobStatus {
    Queued,
    Preparing,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    Lost,
}

impl ComputeJobStatus {
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::TimedOut | Self::Lost
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeLogStream {
    Stdout,
    Stderr,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputeResourceLimits {
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub max_output_bytes: Option<u64>,
    #[serde(default)]
    pub max_artifact_bytes: Option<u64>,
    /// Memory the job's whole process tree may use. Only sent to workers
    /// that pass [`worker_enforces_memory_limit`]: older ones reject unknown
    /// fields here, so the field is omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_memory_bytes: Option<u64>,
}

impl Default for ComputeResourceLimits {
    fn default() -> Self {
        Self {
            timeout_secs: default_timeout_secs(),
            max_output_bytes: Some(64 * 1024 * 1024),
            max_artifact_bytes: Some(512 * 1024 * 1024),
            max_memory_bytes: None,
        }
    }
}

const fn default_timeout_secs() -> u64 {
    30 * 60
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComputeWorkload {
    Command {
        executable: String,
        #[serde(default)]
        args: Vec<String>,
    },
    Python {
        entrypoint: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        interpreter: Option<String>,
    },
    Notebook {
        notebook_path: String,
        #[serde(default)]
        kernel: Option<String>,
        #[serde(default)]
        parameters: BTreeMap<String, Value>,
        #[serde(default = "default_true")]
        stop_on_error: bool,
    },
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputeJobRequest {
    pub protocol_version: ProtocolVersion,
    pub job_id: ComputeJobId,
    pub project_id: String,
    pub display_name: String,
    pub workload: ComputeWorkload,
    #[serde(default)]
    pub working_directory: String,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    #[serde(default)]
    pub artifact_globs: Vec<String>,
    #[serde(default)]
    pub limits: ComputeResourceLimits,
    #[serde(default)]
    pub source_digest: Option<String>,
    #[serde(default)]
    pub input_bundle_digest: Option<String>,
}

impl ComputeJobRequest {
    #[must_use]
    pub fn new(
        project_id: impl Into<String>,
        display_name: impl Into<String>,
        workload: ComputeWorkload,
    ) -> Self {
        Self {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            job_id: ComputeJobId::new(),
            project_id: project_id.into(),
            display_name: display_name.into(),
            workload,
            working_directory: String::new(),
            environment: BTreeMap::new(),
            artifact_globs: Vec::new(),
            limits: ComputeResourceLimits::default(),
            source_digest: None,
            input_bundle_digest: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputeArtifact {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub media_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputeResultManifest {
    pub job_id: ComputeJobId,
    pub status: ComputeJobStatus,
    pub exit_code: Option<i32>,
    pub started_at_unix_ms: Option<i64>,
    pub finished_at_unix_ms: i64,
    pub duration_ms: Option<u64>,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub artifacts: Vec<ComputeArtifact>,
    #[serde(default)]
    pub metrics: BTreeMap<String, Value>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub worker_device_id: Option<DeviceId>,
    #[serde(default)]
    pub worker_name: Option<String>,
    #[serde(default)]
    pub environment_fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComputeJobEventPayload {
    Status {
        status: ComputeJobStatus,
        #[serde(default)]
        message: Option<String>,
    },
    Log {
        stream: ComputeLogStream,
        text: String,
        offset: u64,
    },
    Metric {
        name: String,
        value: Value,
    },
    Artifact {
        artifact: ComputeArtifact,
    },
    Completed {
        result: ComputeResultManifest,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputeJobEvent {
    pub protocol_version: ProtocolVersion,
    pub job_id: ComputeJobId,
    pub sequence: u64,
    pub emitted_at_unix_ms: i64,
    pub payload: ComputeJobEventPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputeNodeCapabilities {
    pub node_id: DeviceId,
    pub display_name: String,
    pub platform: String,
    pub architecture: String,
    pub logical_cpus: usize,
    pub supports_command: bool,
    pub supports_python: bool,
    pub supports_notebook: bool,
    pub max_parallel_jobs: usize,
    pub worker_version: String,
}

/// First worker version that answers [`ComputeWireMessage::ResourceStatus`].
///
/// A frame that does not decode ends the receiving session, so a coordinator
/// must never send the request to an older worker: an older peer would read
/// it as a corrupt frame and drop the whole connection.
pub const RESOURCE_STATUS_MIN_WORKER_VERSION: &str = "0.4.98";

/// Whether a worker reporting `worker_version` answers resource requests.
/// Unparseable versions are treated as too old.
#[must_use]
pub fn worker_supports_resource_status(worker_version: &str) -> bool {
    match (
        parse_version(worker_version),
        parse_version(RESOURCE_STATUS_MIN_WORKER_VERSION),
    ) {
        (Some(version), Some(minimum)) => version >= minimum,
        _ => false,
    }
}

/// First worker version that applies [`ComputeResourceLimits::max_memory_bytes`],
/// runs batch jobs at low priority and yields to its owner.
pub const MEMORY_LIMIT_MIN_WORKER_VERSION: &str = "0.4.98";

/// Whether a worker reporting `worker_version` accepts and enforces a memory
/// limit. Unparseable versions are treated as too old.
#[must_use]
pub fn worker_enforces_memory_limit(worker_version: &str) -> bool {
    match (
        parse_version(worker_version),
        parse_version(MEMORY_LIMIT_MIN_WORKER_VERSION),
    ) {
        (Some(version), Some(minimum)) => version >= minimum,
        _ => false,
    }
}

fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let core = value.trim().split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0))?))
}

/// A live sample of one computer's load, for the people choosing where work
/// runs. Deliberately *not* `deny_unknown_fields`: later versions may add
/// fields without breaking older coordinators.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputeResourceStatus {
    pub sampled_at_unix_ms: i64,
    #[serde(default)]
    pub cpu_model: Option<String>,
    #[serde(default)]
    pub physical_cores: Option<usize>,
    pub logical_cpus: usize,
    /// Whole-machine CPU use, 0–100.
    #[serde(default)]
    pub cpu_usage_percent: Option<f32>,
    pub memory_total_bytes: u64,
    pub memory_used_bytes: u64,
    /// The disk holding the worker's project, when it can be identified.
    #[serde(default)]
    pub disk_total_bytes: Option<u64>,
    #[serde(default)]
    pub disk_available_bytes: Option<u64>,
    #[serde(default)]
    pub gpus: Vec<ComputeGpuStatus>,
}

/// One graphics adapter. Load figures are present only where the vendor tool
/// reports them (today: NVIDIA through `nvidia-smi`); otherwise just the name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputeGpuStatus {
    pub name: String,
    #[serde(default)]
    pub utilization_percent: Option<f32>,
    #[serde(default)]
    pub memory_total_bytes: Option<u64>,
    #[serde(default)]
    pub memory_used_bytes: Option<u64>,
    #[serde(default)]
    pub temperature_celsius: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ComputeWireMessage {
    /// A constrained Agent request carried over the same encrypted
    /// computer-to-computer transport as compute jobs.
    ControlRequest {
        request: ControlRequest,
    },
    /// One correlated Agent progress or terminal response.
    ControlResponse {
        response: ControlResponse,
    },
    Capabilities {
        request_id: String,
    },
    CapabilitiesResult {
        request_id: String,
        capabilities: ComputeNodeCapabilities,
    },
    /// Ask for a [`ComputeResourceStatus`]. Only sent to workers for which
    /// [`worker_supports_resource_status`] holds.
    ResourceStatus {
        request_id: String,
    },
    ResourceStatusResult {
        request_id: String,
        status: ComputeResourceStatus,
    },
    InputBundleStart {
        job_id: ComputeJobId,
        size_bytes: u64,
        sha256: String,
    },
    InputBundleChunk {
        job_id: ComputeJobId,
        offset: u64,
        data: Base64UrlBytes,
        eof: bool,
    },
    Submit {
        request: ComputeJobRequest,
    },
    Accepted {
        job_id: ComputeJobId,
    },
    Cancel {
        job_id: ComputeJobId,
    },
    Subscribe {
        job_id: ComputeJobId,
        after_sequence: u64,
    },
    Event {
        event: ComputeJobEvent,
    },
    ArtifactRead {
        job_id: ComputeJobId,
        path: String,
        offset: u64,
        max_bytes: u32,
    },
    ArtifactChunk {
        job_id: ComputeJobId,
        path: String,
        offset: u64,
        data: Base64UrlBytes,
        eof: bool,
        sha256: String,
    },
    Error {
        request_id: Option<String>,
        job_id: Option<ComputeJobId>,
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_request_round_trips() {
        let request = ComputeJobRequest::new(
            "project-a",
            "train",
            ComputeWorkload::Python {
                entrypoint: "train.py".to_string(),
                args: vec!["--epochs".to_string(), "2".to_string()],
                interpreter: None,
            },
        );
        let encoded = serde_json::to_string(&request).expect("serialize");
        let decoded: ComputeJobRequest = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, request);
    }

    #[test]
    fn resource_status_round_trips_and_tolerates_newer_fields() {
        let message = ComputeWireMessage::ResourceStatusResult {
            request_id: "r-1".to_string(),
            status: ComputeResourceStatus {
                sampled_at_unix_ms: 1,
                logical_cpus: 16,
                cpu_usage_percent: Some(37.5),
                memory_total_bytes: 32,
                memory_used_bytes: 8,
                gpus: vec![ComputeGpuStatus {
                    name: "RTX".to_string(),
                    utilization_percent: Some(12.0),
                    ..ComputeGpuStatus::default()
                }],
                ..ComputeResourceStatus::default()
            },
        };
        let encoded = serde_json::to_string(&message).expect("serialize");
        let decoded: ComputeWireMessage = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, message);

        let newer = r#"{"type":"resource_status_result","request_id":"r","status":{"sampledAtUnixMs":1,"logicalCpus":4,"memoryTotalBytes":2,"memoryUsedBytes":1,"npuCount":2}}"#;
        assert!(serde_json::from_str::<ComputeWireMessage>(newer).is_ok());
    }

    #[test]
    fn only_new_enough_workers_are_asked_for_resources() {
        assert!(!worker_supports_resource_status("0.4.97"));
        assert!(!worker_supports_resource_status("0.4.9"));
        assert!(!worker_supports_resource_status("garbage"));
        assert!(worker_supports_resource_status("0.4.98"));
        assert!(worker_supports_resource_status("0.4.100"));
        assert!(worker_supports_resource_status("0.5.0-beta.1"));
        assert!(worker_supports_resource_status("1.0"));
    }

    #[test]
    fn terminal_statuses_are_explicit() {
        assert!(!ComputeJobStatus::Running.is_terminal());
        assert!(ComputeJobStatus::Succeeded.is_terminal());
        assert!(ComputeJobStatus::TimedOut.is_terminal());
    }

    #[test]
    fn computer_transport_round_trips_agent_control_messages() {
        let message = ComputeWireMessage::ControlRequest {
            request: ControlRequest::new(crate::ControlCommand::GetWorkspaceOverview, 1_000),
        };
        let encoded = serde_json::to_string(&message).expect("serialize");
        let decoded: ComputeWireMessage = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, message);
    }

    #[test]
    fn wire_log_event_round_trips() {
        let job_id = ComputeJobId::new();
        let message = ComputeWireMessage::Event {
            event: ComputeJobEvent {
                protocol_version: CURRENT_PROTOCOL_VERSION,
                job_id,
                sequence: 4,
                emitted_at_unix_ms: 12,
                payload: ComputeJobEventPayload::Log {
                    stream: ComputeLogStream::Stdout,
                    text: "hello".to_string(),
                    offset: 0,
                },
            },
        };
        let value = serde_json::to_value(&message).expect("serialize");
        let decoded: ComputeWireMessage = serde_json::from_value(value).expect("deserialize");
        assert_eq!(decoded, message);
    }
}
