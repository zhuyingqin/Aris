//! Live CPU, memory, disk and GPU load of this computer, for the people
//! choosing where work runs (Multi-machine page, Remote control).
//!
//! One sampler thread owns the `sysinfo` handles: CPU and Windows GPU usage
//! are time-differenced, so the handles must live between samples, and the
//! Windows GPU handle is not `Send`. Callers send a request and wait.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use remote_protocol::{ComputeGpuStatus, ComputeResourceStatus};
use sysinfo::{Disks, Gpus, System, MINIMUM_CPU_UPDATE_INTERVAL};
#[cfg(not(windows))]
use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate};

const SAMPLE_TIMEOUT: Duration = Duration::from_secs(6);
const NVIDIA_SMI_TIMEOUT: Duration = Duration::from_secs(3);
/// After `nvidia-smi` is missing or fails, do not spawn it again for a while.
const NVIDIA_SMI_RETRY: Duration = Duration::from_mins(10);

type Request = (Option<PathBuf>, mpsc::Sender<ComputeResourceStatus>);

/// This computer's physical memory, read once.
pub fn physical_memory_bytes() -> Option<u64> {
    static TOTAL: OnceLock<Option<u64>> = OnceLock::new();
    *TOTAL.get_or_init(|| {
        let mut system = System::new().ok()?;
        system.refresh_memory();
        Some(system.total_memory()).filter(|total| *total > 0)
    })
}

/// Sample this computer now. `workspace` picks the disk to report. Returns
/// `None` only if the sampler thread is gone or does not answer in time.
pub fn local_resource_status(workspace: Option<&Path>) -> Option<ComputeResourceStatus> {
    let sender = sampler()?;
    let (reply, answer) = mpsc::channel();
    sender
        .lock()
        .ok()?
        .send((workspace.map(Path::to_path_buf), reply))
        .ok()?;
    answer.recv_timeout(SAMPLE_TIMEOUT).ok()
}

fn sampler() -> Option<&'static Mutex<mpsc::Sender<Request>>> {
    static SAMPLER: OnceLock<Option<Mutex<mpsc::Sender<Request>>>> = OnceLock::new();
    SAMPLER
        .get_or_init(|| {
            let (sender, requests) = mpsc::channel::<Request>();
            thread::Builder::new()
                .name("somniq-resource-sampler".into())
                .spawn(move || run_sampler(&requests))
                .ok()?;
            Some(Mutex::new(sender))
        })
        .as_ref()
}

fn run_sampler(requests: &mpsc::Receiver<Request>) {
    let mut system = System::new().ok();
    if let Some(system) = system.as_mut() {
        // Brand names come with the CPU list; usage needs a first reading to
        // difference against.
        system.refresh_cpu_all();
    }
    let mut last_cpu_refresh = Instant::now();
    let mut gpus = Gpus::new_with_refreshed_list().ok();
    let mut nvidia = NvidiaSmi::default();
    while let Ok((workspace, reply)) = requests.recv() {
        let status = sample(
            system.as_mut(),
            &mut last_cpu_refresh,
            gpus.as_mut(),
            &mut nvidia,
            workspace.as_deref(),
        );
        let _ = reply.send(status);
    }
}

fn sample(
    system: Option<&mut System>,
    last_cpu_refresh: &mut Instant,
    gpus: Option<&mut Gpus>,
    nvidia: &mut NvidiaSmi,
    workspace: Option<&Path>,
) -> ComputeResourceStatus {
    let mut status = ComputeResourceStatus {
        sampled_at_unix_ms: now_unix_ms(),
        logical_cpus: thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get),
        physical_cores: System::physical_core_count().ok(),
        ..ComputeResourceStatus::default()
    };
    if let Some(system) = system {
        // Usage is the average since the previous refresh; too short a gap
        // gives noise, so wait out the library's minimum.
        let wait = MINIMUM_CPU_UPDATE_INTERVAL.saturating_sub(last_cpu_refresh.elapsed());
        if !wait.is_zero() {
            thread::sleep(wait);
        }
        system.refresh_cpu_usage();
        *last_cpu_refresh = Instant::now();
        system.refresh_memory();
        status.cpu_usage_percent = Some(system.global_cpu_usage().clamp(0.0, 100.0));
        status.cpu_model = system
            .cpus()
            .first()
            .map(|cpu| cpu.brand().trim().to_string())
            .filter(|brand| !brand.is_empty());
        if !system.cpus().is_empty() {
            status.logical_cpus = system.cpus().len();
        }
        status.memory_total_bytes = system.total_memory();
        status.memory_used_bytes = system.used_memory();
    }
    if let Some(workspace) = workspace {
        if let Ok(disks) = Disks::new_with_refreshed_list() {
            let mounts: Vec<(PathBuf, u64, u64)> = disks
                .iter()
                .map(|disk| (disk.mount_point().to_path_buf(), disk.total_space(), disk.available_space()))
                .collect();
            if let Some((_, total, available)) = disk_for(workspace, &mounts) {
                status.disk_total_bytes = Some(total);
                status.disk_available_bytes = Some(available);
            }
        }
    }
    if let Some(gpus) = gpus {
        gpus.refresh(true);
        status.gpus = gpus
            .iter()
            .filter_map(|gpu| {
                let name = gpu.model().or(gpu.vendor())?.trim().to_string();
                (!name.is_empty() && !is_virtual_adapter(&name)).then(|| ComputeGpuStatus {
                    name,
                    utilization_percent: gpu.usage().map(|usage| usage.clamp(0.0, 100.0)),
                    memory_total_bytes: gpu.total_memory().filter(|bytes| *bytes > 0),
                    memory_used_bytes: gpu.used_memory(),
                    temperature_celsius: None,
                })
            })
            .collect();
    }
    if status.gpus.iter().any(|gpu| is_nvidia(&gpu.name)) {
        if let Some(readings) = nvidia.query() {
            merge_nvidia(&mut status.gpus, &readings);
        }
    }
    status
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

/// Display-only adapters that would read as "a GPU" to someone placing work.
fn is_virtual_adapter(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["basic render", "basic display", "remote display", "indirect display", "virtual display"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn is_nvidia(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("nvidia") || lower.contains("geforce") || lower.contains("quadro") || lower.contains("tesla")
}

/// The disk whose mount point is the longest prefix of `workspace`.
pub(crate) fn disk_for(workspace: &Path, mounts: &[(PathBuf, u64, u64)]) -> Option<(PathBuf, u64, u64)> {
    let target = comparable(&std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf()));
    mounts
        .iter()
        .filter(|(mount, total, _)| *total > 0 && target.starts_with(&comparable(mount)))
        .max_by_key(|(mount, _, _)| comparable(mount).len())
        .cloned()
}

/// Path text for prefix matching: no `\\?\` verbatim prefix, forward
/// slashes, and case-folded on Windows where paths are case-insensitive.
fn comparable(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text).to_string();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

/// One row of `nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NvidiaReading {
    pub name: String,
    pub utilization_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_celsius: Option<f32>,
}

#[derive(Default)]
struct NvidiaSmi {
    unavailable_until: Option<Instant>,
}

impl NvidiaSmi {
    fn query(&mut self) -> Option<Vec<NvidiaReading>> {
        if self.unavailable_until.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let readings = run_nvidia_smi();
        if readings.is_none() {
            self.unavailable_until = Some(Instant::now() + NVIDIA_SMI_RETRY);
        }
        readings
    }
}

fn run_nvidia_smi() -> Option<Vec<NvidiaReading>> {
    let mut command: Command = runtime::hidden_command("nvidia-smi");
    command.args([
        "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
        "--format=csv,noheader,nounits",
    ]);
    let output =
        runtime::run_managed_command(&mut command, "nvidia-smi", Some(NVIDIA_SMI_TIMEOUT), false).ok()?;
    if !output.status.success() || output.timed_out {
        return None;
    }
    let readings = parse_nvidia_smi(&String::from_utf8_lossy(&output.stdout));
    (!readings.is_empty()).then_some(readings)
}

pub(crate) fn parse_nvidia_smi(text: &str) -> Vec<NvidiaReading> {
    const MIB: u64 = 1024 * 1024;
    let number = |field: Option<&str>| -> Option<f64> {
        field.map(str::trim).and_then(|value| value.parse::<f64>().ok()).filter(|value| value.is_finite() && *value >= 0.0)
    };
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split(',');
            let name = fields.next()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let utilization = number(fields.next());
            let used = number(fields.next());
            let total = number(fields.next());
            let temperature = number(fields.next());
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some(NvidiaReading {
                name,
                utilization_percent: utilization.map(|value| value.min(100.0) as f32),
                memory_used_bytes: used.map(|value| value as u64 * MIB),
                memory_total_bytes: total.map(|value| value as u64 * MIB),
                temperature_celsius: temperature.map(|value| value as f32),
            })
        })
        .collect()
}

/// Fill what `sysinfo` could not read from `nvidia-smi`, pairing the n-th
/// NVIDIA adapter with the n-th `nvidia-smi` row (both list in bus order).
/// The vendor tool wins field by field; `sysinfo` is only the fallback. On
/// Windows `sysinfo` read a laptop RTX 3060's dedicated VRAM use as 0 where
/// `nvidia-smi` reported the real figure.
pub(crate) fn merge_nvidia(gpus: &mut [ComputeGpuStatus], readings: &[NvidiaReading]) {
    for (gpu, reading) in gpus.iter_mut().filter(|gpu| is_nvidia(&gpu.name)).zip(readings) {
        gpu.utilization_percent = reading.utilization_percent.or(gpu.utilization_percent);
        gpu.memory_total_bytes = reading.memory_total_bytes.or(gpu.memory_total_bytes);
        gpu.memory_used_bytes = reading.memory_used_bytes.or(gpu.memory_used_bytes);
        gpu.temperature_celsius = reading.temperature_celsius;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_rows_and_skips_unreadable_fields() {
        let rows = parse_nvidia_smi(
            "NVIDIA GeForce RTX 4090, 37, 9216, 24564, 62\nNVIDIA A100, [N/A], 100, 81920, [N/A]\n\n",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "NVIDIA GeForce RTX 4090");
        assert_eq!(rows[0].utilization_percent, Some(37.0));
        assert_eq!(rows[0].memory_used_bytes, Some(9216 * 1024 * 1024));
        assert_eq!(rows[0].temperature_celsius, Some(62.0));
        assert_eq!(rows[1].utilization_percent, None);
        assert_eq!(rows[1].temperature_celsius, None);
    }

    #[test]
    fn nvidia_readings_win_and_leave_other_vendors_alone() {
        let mut gpus = vec![
            ComputeGpuStatus { name: "Intel(R) UHD Graphics 770".into(), ..ComputeGpuStatus::default() },
            ComputeGpuStatus {
                name: "NVIDIA GeForce RTX 4090".into(),
                utilization_percent: Some(40.0),
                memory_used_bytes: Some(0),
                ..ComputeGpuStatus::default()
            },
        ];
        let readings = parse_nvidia_smi("NVIDIA GeForce RTX 4090, [N/A], 9216, 24564, 62\n");
        merge_nvidia(&mut gpus, &readings);
        assert_eq!(gpus[0].temperature_celsius, None);
        assert_eq!(gpus[1].memory_used_bytes, Some(9216 * 1024 * 1024));
        assert_eq!(gpus[1].memory_total_bytes, Some(24564 * 1024 * 1024));
        // A field nvidia-smi cannot read keeps sysinfo's value.
        assert_eq!(gpus[1].utilization_percent, Some(40.0));
        assert_eq!(gpus[1].temperature_celsius, Some(62.0));
    }

    #[test]
    fn picks_the_most_specific_mount_for_the_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("project");
        std::fs::create_dir_all(&workspace).expect("mkdir");
        let canonical = std::fs::canonicalize(&workspace).expect("canonical");
        let root = canonical.ancestors().last().expect("root").to_path_buf();
        let parent = canonical.parent().expect("parent").to_path_buf();
        let mounts = vec![(root, 100, 50), (parent.clone(), 10, 5), (PathBuf::from("/nowhere/else"), 1, 1)];
        assert_eq!(disk_for(&workspace, &mounts), Some((parent, 10, 5)));
        assert_eq!(disk_for(&workspace, &[(PathBuf::from("/nowhere/else"), 1, 1)]), None);
    }

    #[test]
    fn hides_display_only_adapters() {
        assert!(is_virtual_adapter("Microsoft Basic Render Driver"));
        assert!(is_virtual_adapter("Microsoft Remote Display Adapter"));
        assert!(!is_virtual_adapter("AMD Radeon RX 7900 XTX"));
    }

    #[test]
    fn samples_this_computer() {
        let status = local_resource_status(Some(Path::new("."))).expect("sample");
        assert!(status.logical_cpus >= 1);
        assert!(status.memory_total_bytes > 0);
        assert!(status.memory_used_bytes <= status.memory_total_bytes);
        let usage = status.cpu_usage_percent.expect("cpu usage");
        assert!((0.0..=100.0).contains(&usage));
        assert!(status.disk_available_bytes.is_some());
        eprintln!("{status:#?}");
    }
}

/// Resident memory of a process and its descendants, for platforms where the
/// kernel does not cap a process tree for us (Windows uses a Job Object).
/// Descendants are found through parent links, so one a shell detached and
/// that was re-parented is not counted.
#[cfg(not(windows))]
pub(crate) struct TreeMemory {
    system: Option<System>,
}

#[cfg(not(windows))]
impl TreeMemory {
    pub(crate) fn new() -> Self {
        Self {
            system: System::new().ok(),
        }
    }

    pub(crate) fn sample(&mut self, root: u32) -> Option<u64> {
        let system = self.system.as_mut()?;
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
        let processes = system.processes();
        let mut tree = std::collections::HashSet::from([Pid::from_u32(root)]);
        loop {
            let before = tree.len();
            for (pid, process) in processes {
                if process.parent().is_some_and(|parent| tree.contains(&parent)) {
                    tree.insert(*pid);
                }
            }
            if tree.len() == before {
                break;
            }
        }
        Some(tree.iter().filter_map(|pid| processes.get(pid)).map(Process::memory).sum())
    }
}
