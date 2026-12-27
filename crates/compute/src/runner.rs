use crate::{metrics::MetricScanner, ComputeJobStore, ComputeStoreError};
use glob::Pattern;
use remote_protocol::{
    ComputeArtifact, ComputeJobEvent, ComputeJobEventPayload, ComputeJobRequest, ComputeJobStatus,
    ComputeLogStream, ComputeResultManifest, ComputeWorkload,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use thiserror::Error;
use walkdir::WalkDir;

#[derive(Debug, Clone, Default)]
pub struct WorkerIdentity {
    pub device_id: Option<remote_protocol::DeviceId>,
    pub display_name: Option<String>,
    pub environment_fingerprint: Option<String>,
}

/// The text a worker refuses or hands back a job with when it is full. A
/// coordinator requeues such a job without charging the shard; 0.4.97
/// coordinators match this exact text, so it must not change.
pub const WORKER_AT_CAPACITY: &str = "this compute worker has reached its parallel job limit";

/// Added to [`WORKER_AT_CAPACITY`] when the worker's owner needs the
/// computer back (in use, on battery). Coordinators back off longer.
pub const OWNER_BUSY: &str = "its owner needs the computer";

/// Start of the error of a job that hit its memory limit.
pub const MEMORY_LIMIT_ERROR: &str = "the job reached its memory limit";

/// How a host wants its jobs' processes treated, on top of the request.
#[derive(Debug, Clone, Default)]
pub struct ProcessPolicy {
    /// Below-normal priority for the whole process tree, so the job yields to
    /// whoever is using the computer.
    pub low_priority: bool,
    /// Upper bound on memory, whatever the request asks for.
    pub memory_cap_bytes: Option<u64>,
    /// Raised by the host when its owner wants the computer back: the job
    /// ends `Lost` with a capacity error, so the coordinator moves it.
    pub preempt: Option<Arc<AtomicBool>>,
}

impl ProcessPolicy {
    /// The tighter of the request's and the policy's memory limit.
    #[must_use]
    pub fn memory_limit(&self, request: &ComputeJobRequest) -> Option<u64> {
        match (request.limits.max_memory_bytes, self.memory_cap_bytes) {
            (Some(asked), Some(cap)) => Some(asked.min(cap)),
            (asked, cap) => asked.or(cap),
        }
    }
}

/// How often memory is measured where the kernel does not enforce it.
#[cfg(not(windows))]
const MEMORY_POLL: Duration = Duration::from_secs(1);

/// Watches the end of stderr for the ways common runtimes report a refused
/// allocation (Python, .NET/PowerShell, C++, C, Java, Node).
#[derive(Default)]
struct OutOfMemoryWatch {
    tail: Vec<u8>,
    seen: bool,
}

impl OutOfMemoryWatch {
    const KEEP: usize = 8 * 1024;
    const MARKERS: [&'static str; 7] = [
        "memoryerror",
        "outofmemory",
        "out of memory",
        "bad_alloc",
        "cannot allocate memory",
        "insufficient memory",
        "heap out of memory",
    ];

    fn feed(&mut self, bytes: &[u8]) {
        self.tail.extend_from_slice(bytes);
        if self.tail.len() > Self::KEEP {
            let excess = self.tail.len() - Self::KEEP;
            self.tail.drain(..excess);
        }
        if !self.seen {
            let text = String::from_utf8_lossy(&self.tail).to_ascii_lowercase();
            self.seen = Self::MARKERS.iter().any(|marker| text.contains(marker));
        }
    }
}

fn gigabytes(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let gb = bytes as f64 / f64::from(1024_u32 * 1024 * 1024);
    format!("{gb:.1} GB")
}

#[derive(Debug, Error)]
pub enum ComputeRunnerError {
    #[error(transparent)]
    Store(#[from] ComputeStoreError),
    #[error("invalid compute request: {0}")]
    InvalidRequest(String),
    #[error("compute process failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("notebook workloads require a notebook worker adapter")]
    NotebookAdapterRequired,
}

#[derive(Debug, Clone)]
pub struct ComputeRunner {
    store: ComputeJobStore,
    workspace: PathBuf,
    identity: WorkerIdentity,
    policy: ProcessPolicy,
}

impl ComputeRunner {
    #[must_use]
    pub fn new(
        store: ComputeJobStore,
        workspace: impl Into<PathBuf>,
        identity: WorkerIdentity,
    ) -> Self {
        Self {
            store,
            workspace: workspace.into(),
            identity,
            policy: ProcessPolicy::default(),
        }
    }

    /// Run jobs under `policy` (priority, memory cap, preemption).
    #[must_use]
    pub fn with_policy(mut self, policy: ProcessPolicy) -> Self {
        self.policy = policy;
        self
    }

    // Keeping process startup, output draining, cancellation, and terminal
    // manifest emission together makes the job lifecycle auditable.
    #[allow(clippy::too_many_lines)]
    pub fn run(
        &self,
        request: &ComputeJobRequest,
        cancelled: &AtomicBool,
        mut on_event: impl FnMut(&ComputeJobEvent),
    ) -> Result<ComputeResultManifest, ComputeRunnerError> {
        Self::validate(request)?;
        let job_id = request.job_id;
        emit(
            &self.store,
            job_id,
            ComputeJobEventPayload::Status {
                status: ComputeJobStatus::Preparing,
                message: Some("preparing isolated job execution".to_string()),
            },
            &mut on_event,
        )?;
        let started_at = now_unix_ms();
        emit(
            &self.store,
            job_id,
            ComputeJobEventPayload::Status {
                status: ComputeJobStatus::Running,
                message: Some("worker process started".to_string()),
            },
            &mut on_event,
        )?;

        let working_directory = self.resolve_working_directory(request)?;
        let (program, args) = Self::command_line(request, &working_directory)?;
        let mut command = runtime::hidden_command(&program);
        command
            .args(&args)
            .current_dir(&working_directory)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in &request.environment {
            command.env(name, value);
        }
        runtime::configure_owned_command(&mut command);
        let mut child = command.spawn()?;
        let pid = child.id();
        // Owning the whole tree (a Job Object on Windows, a process group on
        // Unix) means a detached grandchild can neither keep the job's pipes
        // open forever nor outlive the job.
        let _process_guard = runtime::register_owned_process(
            &child,
            format!("compute job {job_id}"),
            runtime::ManagedProcessKind::Foreground,
        );
        let memory_limit = self.policy.memory_limit(request);
        if (memory_limit.is_some() || self.policy.low_priority)
            && !runtime::limit_owned_process(pid, memory_limit, self.policy.low_priority)
        {
            let note = b"[somniq] could not apply the job's priority or memory limit\n";
            let _ = self.store.append_log(job_id, ComputeLogStream::Stderr, note);
        }
        #[cfg(not(windows))]
        let mut tree_memory = memory_limit.map(|_| crate::resources::TreeMemory::new());
        #[cfg(not(windows))]
        let mut next_memory_check = Instant::now();
        let mut peak_memory: Option<u64> = None;
        let mut metrics = MetricScanner::default();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ComputeRunnerError::InvalidRequest("stdout pipe unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| ComputeRunnerError::InvalidRequest("stderr pipe unavailable".into()))?;
        let (sender, receiver) = mpsc::channel();
        let stdout_reader = stream_reader(stdout, ComputeLogStream::Stdout, sender.clone());
        let stderr_reader = stream_reader(stderr, ComputeLogStream::Stderr, sender);
        let started = Instant::now();
        let timeout = Duration::from_secs(request.limits.timeout_secs.max(1));
        let output_limit = request.limits.max_output_bytes.unwrap_or(u64::MAX);
        let mut stdout_bytes = 0_u64;
        let mut stderr_bytes = 0_u64;
        let mut stderr_tail = OutOfMemoryWatch::default();
        let mut terminal_status = None;
        let mut terminal_error = None;
        let exit_code;

        loop {
            while let Ok(chunk) = receiver.try_recv() {
                let total = stdout_bytes
                    .saturating_add(stderr_bytes)
                    .saturating_add(chunk.bytes.len().try_into().unwrap_or(u64::MAX));
                if total > output_limit {
                    terminal_status = Some(ComputeJobStatus::Failed);
                    terminal_error = Some(format!(
                        "combined stdout/stderr exceeded the {output_limit} byte limit"
                    ));
                    runtime::terminate_managed_process_tree(pid);
                    break;
                }
                let offset = self.store.append_log(job_id, chunk.stream, &chunk.bytes)?;
                match chunk.stream {
                    ComputeLogStream::Stdout => {
                        stdout_bytes = stdout_bytes
                            .saturating_add(chunk.bytes.len().try_into().unwrap_or(u64::MAX));
                        metrics.feed(&chunk.bytes);
                    }
                    ComputeLogStream::Stderr => {
                        stderr_bytes = stderr_bytes
                            .saturating_add(chunk.bytes.len().try_into().unwrap_or(u64::MAX));
                        stderr_tail.feed(&chunk.bytes);
                    }
                    ComputeLogStream::System => {}
                }
                emit(
                    &self.store,
                    job_id,
                    ComputeJobEventPayload::Log {
                        stream: chunk.stream,
                        text: String::from_utf8_lossy(&chunk.bytes).into_owned(),
                        offset,
                    },
                    &mut on_event,
                )?;
            }
            if terminal_status.is_some() {
                let status = child.wait()?;
                exit_code = status.code();
                break;
            }
            if let Some(status) = child.try_wait()? {
                exit_code = status.code();
                terminal_status = Some(if status.success() {
                    ComputeJobStatus::Succeeded
                } else {
                    ComputeJobStatus::Failed
                });
                if !status.success() {
                    terminal_error = Some(format!("process exited with status {status}"));
                }
                break;
            }
            if cancelled.load(Ordering::SeqCst) {
                terminal_status = Some(ComputeJobStatus::Cancelled);
                terminal_error = Some("cancelled by coordinator".to_string());
                runtime::terminate_managed_process_tree(pid);
                let status = child.wait()?;
                exit_code = status.code();
                break;
            }
            if self
                .policy
                .preempt
                .as_ref()
                .is_some_and(|preempt| preempt.load(Ordering::SeqCst))
            {
                terminal_status = Some(ComputeJobStatus::Lost);
                terminal_error = Some(format!(
                    "{WORKER_AT_CAPACITY} ({OWNER_BUSY}); the job was handed back to run elsewhere"
                ));
                runtime::terminate_managed_process_tree(pid);
                let status = child.wait()?;
                exit_code = status.code();
                break;
            }
            #[cfg(not(windows))]
            if let (Some(limit), Some(sampler)) = (memory_limit, tree_memory.as_mut()) {
                if Instant::now() >= next_memory_check {
                    next_memory_check = Instant::now() + MEMORY_POLL;
                    if let Some(used) = sampler.sample(pid) {
                        peak_memory = Some(peak_memory.unwrap_or(0).max(used));
                        if used > limit {
                            terminal_status = Some(ComputeJobStatus::Failed);
                            terminal_error = Some(format!(
                                "{MEMORY_LIMIT_ERROR} of {} (used {})",
                                gigabytes(limit),
                                gigabytes(used)
                            ));
                            runtime::terminate_managed_process_tree(pid);
                            let status = child.wait()?;
                            exit_code = status.code();
                            break;
                        }
                    }
                }
            }
            if started.elapsed() >= timeout {
                terminal_status = Some(ComputeJobStatus::TimedOut);
                terminal_error = Some(format!(
                    "execution exceeded the {} second timeout",
                    request.limits.timeout_secs
                ));
                runtime::terminate_managed_process_tree(pid);
                let status = child.wait()?;
                exit_code = status.code();
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }

        if let Some(peak) = runtime::owned_process_peak_memory(pid) {
            peak_memory = Some(peak);
        }

        // The pipes close when the last process holding them exits. A
        // grandchild the job detached (`start /b`, `&`) would keep them open
        // forever, so drain for a bounded grace period, then end the tree.
        let mut drain_deadline = Instant::now() + POST_EXIT_DRAIN;
        let mut survivors_terminated = false;
        let mut pipes_closed = false;
        loop {
            let wait = drain_deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            let chunk = match receiver.recv_timeout(wait) {
                Ok(chunk) => chunk,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    pipes_closed = true;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if survivors_terminated {
                        break;
                    }
                    runtime::terminate_managed_process_tree(pid);
                    survivors_terminated = true;
                    drain_deadline = Instant::now() + POST_EXIT_DRAIN;
                    continue;
                }
            };
            let total = stdout_bytes
                .saturating_add(stderr_bytes)
                .saturating_add(chunk.bytes.len().try_into().unwrap_or(u64::MAX));
            if total <= output_limit {
                let offset = self.store.append_log(job_id, chunk.stream, &chunk.bytes)?;
                match chunk.stream {
                    ComputeLogStream::Stdout => {
                        stdout_bytes = stdout_bytes
                            .saturating_add(chunk.bytes.len().try_into().unwrap_or(u64::MAX));
                        metrics.feed(&chunk.bytes);
                    }
                    ComputeLogStream::Stderr => {
                        stderr_bytes = stderr_bytes
                            .saturating_add(chunk.bytes.len().try_into().unwrap_or(u64::MAX));
                        stderr_tail.feed(&chunk.bytes);
                    }
                    ComputeLogStream::System => {}
                }
                emit(
                    &self.store,
                    job_id,
                    ComputeJobEventPayload::Log {
                        stream: chunk.stream,
                        text: String::from_utf8_lossy(&chunk.bytes).into_owned(),
                        offset,
                    },
                    &mut on_event,
                )?;
            }
        }
        if pipes_closed {
            let _ = stdout_reader.join();
            let _ = stderr_reader.join();
        }
        // Otherwise the readers are blocked on a handle some unkillable process
        // still holds; they finish on their own once it goes away.
        if survivors_terminated {
            let note = b"[somniq] background processes left running by the job were terminated\n";
            // Not `System`: that stream shares `events.jsonl` with the event log.
            let offset = self
                .store
                .append_log(job_id, ComputeLogStream::Stderr, note)?;
            stderr_bytes = stderr_bytes.saturating_add(note.len() as u64);
            emit(
                &self.store,
                job_id,
                ComputeJobEventPayload::Log {
                    stream: ComputeLogStream::Stderr,
                    text: String::from_utf8_lossy(note).into_owned(),
                    offset,
                },
                &mut on_event,
            )?;
        }

        // Windows enforces the cap in the kernel: an allocation past it fails
        // and the job dies of it — or, like PowerShell, reports it and exits
        // 0. The refused allocation never shows in the peak, so out-of-memory
        // text on stderr counts as much as a peak at the cap.
        if let Some(limit) = memory_limit {
            let at_cap = peak_memory
                .is_some_and(|peak| peak.saturating_mul(100) >= limit.saturating_mul(97));
            let ran_out = match terminal_status {
                Some(ComputeJobStatus::Failed) => at_cap || stderr_tail.seen,
                Some(ComputeJobStatus::Succeeded) => stderr_tail.seen,
                _ => false,
            };
            let already = terminal_error
                .as_deref()
                .is_some_and(|error| error.starts_with(MEMORY_LIMIT_ERROR));
            if ran_out && !already {
                terminal_status = Some(ComputeJobStatus::Failed);
                terminal_error = Some(match terminal_error.take() {
                    Some(error) => {
                        format!("{MEMORY_LIMIT_ERROR} of {} ({error})", gigabytes(limit))
                    }
                    None => format!("{MEMORY_LIMIT_ERROR} of {}", gigabytes(limit)),
                });
            }
        }

        let status = terminal_status.unwrap_or(ComputeJobStatus::Failed);
        let artifacts = self.collect_artifacts(request, &working_directory, &mut on_event)?;
        let metrics = metrics.finish(&working_directory);
        let finished_at = now_unix_ms();
        let result = ComputeResultManifest {
            job_id,
            status,
            exit_code,
            started_at_unix_ms: Some(started_at),
            finished_at_unix_ms: finished_at,
            duration_ms: Some(duration_ms(started.elapsed())),
            stdout_bytes,
            stderr_bytes,
            artifacts,
            metrics,
            error: terminal_error,
            worker_device_id: self.identity.device_id,
            worker_name: self.identity.display_name.clone(),
            environment_fingerprint: self.identity.environment_fingerprint.clone(),
        };
        emit(
            &self.store,
            job_id,
            ComputeJobEventPayload::Completed {
                result: result.clone(),
            },
            &mut on_event,
        )?;
        Ok(result)
    }

    fn validate(request: &ComputeJobRequest) -> Result<(), ComputeRunnerError> {
        if !request.protocol_version.is_supported() {
            return Err(ComputeRunnerError::InvalidRequest(
                "unsupported protocol version".to_string(),
            ));
        }
        if request.display_name.trim().is_empty() {
            return Err(ComputeRunnerError::InvalidRequest(
                "display name is empty".to_string(),
            ));
        }
        validate_relative_path(&request.working_directory)?;
        for name in request.environment.keys() {
            if name.is_empty()
                || name.contains('=')
                || name.contains('\0')
                || name.chars().any(char::is_whitespace)
            {
                return Err(ComputeRunnerError::InvalidRequest(format!(
                    "invalid environment variable name: {name}"
                )));
            }
        }
        match &request.workload {
            ComputeWorkload::Command { executable, .. } if executable.trim().is_empty() => Err(
                ComputeRunnerError::InvalidRequest("command executable is empty".to_string()),
            ),
            ComputeWorkload::Python { entrypoint, .. } => {
                validate_relative_path(entrypoint)?;
                if entrypoint.trim().is_empty() {
                    Err(ComputeRunnerError::InvalidRequest(
                        "Python entrypoint is empty".to_string(),
                    ))
                } else {
                    Ok(())
                }
            }
            ComputeWorkload::Notebook { notebook_path, .. } => {
                validate_relative_path(notebook_path)?;
                Err(ComputeRunnerError::NotebookAdapterRequired)
            }
            ComputeWorkload::Command { .. } => Ok(()),
        }
    }

    fn resolve_working_directory(
        &self,
        request: &ComputeJobRequest,
    ) -> Result<PathBuf, ComputeRunnerError> {
        let path = if request.working_directory.is_empty() {
            self.workspace.clone()
        } else {
            self.workspace.join(&request.working_directory)
        };
        if !path.is_dir() {
            return Err(ComputeRunnerError::InvalidRequest(format!(
                "working directory does not exist: {}",
                request.working_directory
            )));
        }
        Ok(path)
    }

    fn command_line(
        request: &ComputeJobRequest,
        working_directory: &Path,
    ) -> Result<(String, Vec<String>), ComputeRunnerError> {
        match &request.workload {
            ComputeWorkload::Command { executable, args } => Ok((executable.clone(), args.clone())),
            ComputeWorkload::Python {
                entrypoint,
                args,
                interpreter,
            } => {
                let entrypoint_path = working_directory.join(entrypoint);
                if !entrypoint_path.is_file() {
                    return Err(ComputeRunnerError::InvalidRequest(format!(
                        "Python entrypoint does not exist: {entrypoint}"
                    )));
                }
                let mut command_args = vec![entrypoint.clone()];
                command_args.extend(args.iter().cloned());
                Ok((
                    interpreter
                        .clone()
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or_else(|| {
                            if cfg!(windows) {
                                "python".to_string()
                            } else {
                                "python3".to_string()
                            }
                        }),
                    command_args,
                ))
            }
            ComputeWorkload::Notebook { .. } => Err(ComputeRunnerError::NotebookAdapterRequired),
        }
    }

    fn collect_artifacts(
        &self,
        request: &ComputeJobRequest,
        working_directory: &Path,
        on_event: &mut impl FnMut(&ComputeJobEvent),
    ) -> Result<Vec<ComputeArtifact>, ComputeRunnerError> {
        if request.artifact_globs.is_empty() {
            return Ok(Vec::new());
        }
        let patterns = request
            .artifact_globs
            .iter()
            .map(|value| {
                Pattern::new(value).map_err(|error| {
                    ComputeRunnerError::InvalidRequest(format!(
                        "invalid artifact glob {value:?}: {error}"
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let destination_root = self.store.artifacts_dir(request.job_id);
        fs::create_dir_all(&destination_root)?;
        let artifact_limit = request.limits.max_artifact_bytes.unwrap_or(u64::MAX);
        let mut total = 0_u64;
        let mut artifacts = Vec::new();
        for entry in WalkDir::new(working_directory)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
        {
            let relative = entry
                .path()
                .strip_prefix(working_directory)
                .map_err(|error| ComputeRunnerError::InvalidRequest(error.to_string()))?;
            let wire_path = relative.to_string_lossy().replace('\\', "/");
            if !patterns.iter().any(|pattern| pattern.matches(&wire_path)) {
                continue;
            }
            let size = fs::metadata(entry.path())?.len();
            total = total.saturating_add(size);
            if total > artifact_limit {
                return Err(ComputeRunnerError::InvalidRequest(format!(
                    "artifacts exceeded the {artifact_limit} byte limit"
                )));
            }
            let destination = destination_root.join(relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(entry.path(), &destination)?;
            let artifact = ComputeArtifact {
                path: wire_path,
                size_bytes: size,
                sha256: sha256_file(&destination)?,
                media_type: media_type_for(&destination),
            };
            emit(
                &self.store,
                request.job_id,
                ComputeJobEventPayload::Artifact {
                    artifact: artifact.clone(),
                },
                on_event,
            )?;
            artifacts.push(artifact);
        }
        Ok(artifacts)
    }
}

/// How long output may keep arriving after the job's own process exited
/// before the rest of its tree is ended, and again after that.
const POST_EXIT_DRAIN: Duration = Duration::from_secs(3);

struct StreamChunk {
    stream: ComputeLogStream,
    bytes: Vec<u8>,
}

fn stream_reader(
    mut reader: impl Read + Send + 'static,
    stream: ComputeLogStream,
    sender: mpsc::Sender<StreamChunk>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0_u8; 8 * 1024];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(size) => {
                    if sender
                        .send(StreamChunk {
                            stream,
                            bytes: buffer[..size].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    })
}

fn emit(
    store: &ComputeJobStore,
    job_id: remote_protocol::ComputeJobId,
    payload: ComputeJobEventPayload,
    on_event: &mut impl FnMut(&ComputeJobEvent),
) -> Result<(), ComputeStoreError> {
    let event = store.append(job_id, payload)?;
    on_event(&event);
    Ok(())
}

fn validate_relative_path(value: &str) -> Result<(), ComputeRunnerError> {
    let path = Path::new(value);
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(ComputeRunnerError::InvalidRequest(format!(
            "path must stay inside the project: {value}"
        )));
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, std::io::Error> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024].into_boxed_slice();
    loop {
        let size = file.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn media_type_for(path: &Path) -> Option<String> {
    let value = match path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "csv" => "text/csv",
        "json" => "application/json",
        "log" | "md" | "txt" => "text/plain",
        "html" => "text/html",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "pdf" => "application/pdf",
        "svg" => "image/svg+xml",
        _ => return None,
    };
    Some(value.to_string())
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().try_into().unwrap_or(i64::MAX))
        .unwrap_or_default()
}

fn duration_ms(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComputeTarget;
    use remote_protocol::ComputeResourceLimits;

    fn echo_request() -> ComputeJobRequest {
        let workload = if cfg!(windows) {
            ComputeWorkload::Command {
                executable: "cmd".to_string(),
                args: vec!["/C".to_string(), "echo hello".to_string()],
            }
        } else {
            ComputeWorkload::Command {
                executable: "sh".to_string(),
                args: vec!["-c".to_string(), "printf hello".to_string()],
            }
        };
        ComputeJobRequest::new("project", "echo", workload)
    }

    #[test]
    fn runs_command_and_persists_result() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("workspace");
        fs::create_dir_all(&workspace).expect("workspace");
        let store = ComputeJobStore::new(temp.path().join("compute"));
        let request = echo_request();
        store
            .create(request.clone(), ComputeTarget::Local)
            .expect("create");
        let runner = ComputeRunner::new(store.clone(), &workspace, WorkerIdentity::default());
        let result = runner
            .run(&request, &AtomicBool::new(false), |_| {})
            .expect("run");
        assert_eq!(result.status, ComputeJobStatus::Succeeded);
        assert!(result.stdout_bytes > 0);
        assert_eq!(
            store.get(request.job_id).expect("record").status,
            ComputeJobStatus::Succeeded
        );
    }

    fn sleep_request() -> ComputeJobRequest {
        let workload = if cfg!(windows) {
            ComputeWorkload::Command {
                executable: "cmd".to_string(),
                args: vec!["/C".to_string(), "ping 127.0.0.1 -n 20 >NUL".to_string()],
            }
        } else {
            ComputeWorkload::Command {
                executable: "sh".to_string(),
                args: vec!["-c".to_string(), "sleep 20".to_string()],
            }
        };
        ComputeJobRequest::new("project", "sleep", workload)
    }

    #[test]
    fn a_preempted_job_is_handed_back_as_lost_capacity() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = ComputeJobStore::new(temp.path().join("compute"));
        let request = sleep_request();
        store
            .create(request.clone(), ComputeTarget::Local)
            .expect("create");
        let preempt = Arc::new(AtomicBool::new(false));
        let runner = ComputeRunner::new(store, temp.path(), WorkerIdentity::default()).with_policy(
            ProcessPolicy {
                low_priority: true,
                memory_cap_bytes: None,
                preempt: Some(Arc::clone(&preempt)),
            },
        );
        let trigger = Arc::clone(&preempt);
        let flip = thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            trigger.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let result = runner
            .run(&request, &AtomicBool::new(false), |_| {})
            .expect("run");
        flip.join().expect("flip");
        assert!(started.elapsed() < Duration::from_secs(15));
        assert_eq!(result.status, ComputeJobStatus::Lost);
        let error = result.error.expect("error");
        // 0.4.97 coordinators requeue without charging only on this text.
        assert!(error.contains(WORKER_AT_CAPACITY), "{error}");
        assert!(error.contains(OWNER_BUSY), "{error}");
    }

    #[test]
    fn the_tighter_memory_limit_wins() {
        let mut request = echo_request();
        let policy = ProcessPolicy {
            memory_cap_bytes: Some(8 << 30),
            ..ProcessPolicy::default()
        };
        assert_eq!(policy.memory_limit(&request), Some(8 << 30));
        request.limits.max_memory_bytes = Some(2 << 30);
        assert_eq!(policy.memory_limit(&request), Some(2 << 30));
        assert_eq!(ProcessPolicy::default().memory_limit(&request), Some(2 << 30));
    }

    #[test]
    fn a_job_over_its_memory_limit_fails_and_says_so() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = ComputeJobStore::new(temp.path().join("compute"));
        // Ask for ~400 MB under a 200 MB cap.
        let workload = if cfg!(windows) {
            ComputeWorkload::Command {
                executable: "powershell".to_string(),
                args: vec![
                    "-NoProfile".to_string(),
                    "-Command".to_string(),
                    "$ErrorActionPreference = 'Stop'; $a = [byte[]]::new(400MB); $a[0] = 1; Start-Sleep -Seconds 3".to_string(),
                ],
            }
        } else {
            ComputeWorkload::Command {
                // Hold resident pages across multiple MEMORY_POLL intervals.
                // A fast pipeline can release its buffer before the first poll.
                executable: "python3".to_string(),
                args: vec![
                    "-c".to_string(),
                    "import time; data = b'x' * (400 * 1024 * 1024); time.sleep(5)".to_string(),
                ],
            }
        };
        let mut request = ComputeJobRequest::new("project", "memory", workload);
        request.limits.max_memory_bytes = Some(200 * 1024 * 1024);
        request.limits.timeout_secs = 60;
        store
            .create(request.clone(), ComputeTarget::Local)
            .expect("create");
        let runner = ComputeRunner::new(store, temp.path(), WorkerIdentity::default());
        let result = runner
            .run(&request, &AtomicBool::new(false), |_| {})
            .expect("run");
        assert_eq!(result.status, ComputeJobStatus::Failed, "{:?}", result.error);
        let error = result.error.expect("error");
        assert!(error.starts_with(MEMORY_LIMIT_ERROR), "{error}");
    }

    #[test]
    fn rejects_project_escape() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = ComputeJobStore::new(temp.path().join("compute"));
        let mut request = echo_request();
        request.working_directory = "../outside".to_string();
        store
            .create(request.clone(), ComputeTarget::Local)
            .expect("create");
        let runner = ComputeRunner::new(store, temp.path(), WorkerIdentity::default());
        let error = runner
            .run(&request, &AtomicBool::new(false), |_| {})
            .expect_err("reject");
        assert!(error.to_string().contains("inside the project"));
    }

    #[test]
    fn times_out_long_process() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = ComputeJobStore::new(temp.path().join("compute"));
        let workload = if cfg!(windows) {
            ComputeWorkload::Command {
                executable: "cmd".to_string(),
                args: vec!["/C".to_string(), "ping 127.0.0.1 -n 10 >NUL".to_string()],
            }
        } else {
            ComputeWorkload::Command {
                executable: "sh".to_string(),
                args: vec!["-c".to_string(), "sleep 10".to_string()],
            }
        };
        let mut request = ComputeJobRequest::new("project", "timeout", workload);
        request.limits = ComputeResourceLimits {
            timeout_secs: 1,
            ..ComputeResourceLimits::default()
        };
        store
            .create(request.clone(), ComputeTarget::Local)
            .expect("create");
        let runner = ComputeRunner::new(store, temp.path(), WorkerIdentity::default());
        let result = runner
            .run(&request, &AtomicBool::new(false), |_| {})
            .expect("run");
        assert_eq!(result.status, ComputeJobStatus::TimedOut);
    }

    #[test]
    fn detached_grandchild_cannot_hang_the_job() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = ComputeJobStore::new(temp.path().join("compute"));
        let workload = if cfg!(windows) {
            ComputeWorkload::Command {
                executable: "cmd".to_string(),
                args: vec![
                    "/C".to_string(),
                    "start /b ping 127.0.0.1 -n 60 & echo SOMNIQ_METRIC acc=0.75".to_string(),
                ],
            }
        } else {
            ComputeWorkload::Command {
                executable: "sh".to_string(),
                args: vec![
                    "-c".to_string(),
                    "sleep 60 & echo SOMNIQ_METRIC acc=0.75".to_string(),
                ],
            }
        };
        let request = ComputeJobRequest::new("project", "detached", workload);
        store
            .create(request.clone(), ComputeTarget::Local)
            .expect("create");
        let runner = ComputeRunner::new(store, temp.path(), WorkerIdentity::default());
        let started = Instant::now();
        let result = runner
            .run(&request, &AtomicBool::new(false), |_| {})
            .expect("run");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "job waited for its detached grandchild: {:?}",
            started.elapsed()
        );
        assert_eq!(result.status, ComputeJobStatus::Succeeded);
        assert_eq!(result.metrics["acc"], serde_json::Value::from(0.75));
    }
}
