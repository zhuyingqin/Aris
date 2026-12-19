//! A worker's environment fingerprint.
//!
//! Cross-machine replication is only meaningful when the reader can see what
//! differed between machines. The fingerprint records the platform plus the
//! default Python interpreter's version and a digest of its installed
//! packages. It is informational: a mismatch is reported, never enforced.
//!
//! Probing spawns Python twice, so the result is cached for a few minutes.

use sha2::{Digest, Sha256};
use std::{
    process::Command,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// `os=…; arch=…; somniq=…; python=…; packages=…` with stable key order, so
/// two fingerprints can be compared as strings.
#[must_use]
pub fn environment_fingerprint(app_version: &str) -> String {
    static CACHE: OnceLock<Mutex<Option<(Instant, String, String)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(cached) = cache.lock() {
        if let Some((at, version, value)) = cached.as_ref() {
            if version == app_version && at.elapsed() < CACHE_TTL {
                return value.clone();
            }
        }
    }
    let python = default_python();
    let (python_version, packages) = probe_python(python);
    let value = format!(
        "os={}; arch={}; somniq={}; python={}; packages={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        app_version,
        python_version.unwrap_or_else(|| "unavailable".into()),
        packages.unwrap_or_else(|| "unavailable".into()),
    );
    if let Ok(mut cached) = cache.lock() {
        *cached = Some((Instant::now(), app_version.to_string(), value.clone()));
    }
    value
}

#[must_use]
pub const fn default_python() -> &'static str {
    if cfg!(windows) {
        "python"
    } else {
        "python3"
    }
}

/// One interpreter start: the version, then `name==version` per installed
/// distribution. Reading metadata directly is several times faster than
/// `pip freeze` (16 s vs 3 s for ~270 packages on a Windows dev machine).
const PROBE_SCRIPT: &str = "import sys, importlib.metadata as m\n\
print(sys.version.split()[0])\n\
for d in m.distributions():\n    \
n = d.metadata['Name']\n    \
if n: print(f'{n}=={d.version}')\n";

fn probe_python(python: &str) -> (Option<String>, Option<String>) {
    let Some(output) = run(python, &["-c", PROBE_SCRIPT]) else {
        return (None, None);
    };
    let mut lines = output.lines();
    let version = lines
        .next()
        .map(str::trim)
        .filter(|value| value.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_string);
    if version.is_none() {
        return (None, None);
    }
    let packages = package_digest(&lines.collect::<Vec<_>>().join("\n"));
    (version, Some(packages))
}

/// `<count> pkgs <first 12 hex of sha256>` over the sorted, normalised
/// `name==version` lines. Order, case and line endings do not change it.
#[must_use]
pub fn package_digest(freeze: &str) -> String {
    let mut lines: Vec<String> = freeze
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_ascii_lowercase)
        .collect();
    lines.sort();
    lines.dedup();
    let mut hash = Sha256::new();
    for line in &lines {
        hash.update(line.as_bytes());
        hash.update(b"\n");
    }
    let digest = format!("{:x}", hash.finalize());
    format!("{} pkgs {}", lines.len(), &digest[..12])
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command: Command = runtime::hidden_command(program);
    command.args(args).env("PYTHONUTF8", "1");
    let output =
        runtime::run_managed_command(&mut command, "environment probe", Some(PROBE_TIMEOUT), false)
            .ok()?;
    if !output.status.success() || output.timed_out {
        return None;
    }
    // `python --version` prints to stderr on Python 2 and old 3.x.
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if text.trim().is_empty() {
        text = String::from_utf8_lossy(&output.stderr).into_owned();
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_digest_ignores_order_case_and_line_endings() {
        let a = package_digest("numpy==1.26.4\r\nTorch==2.3.0\r\n");
        let b = package_digest("torch==2.3.0\nnumpy==1.26.4\n\n# comment\n");
        assert_eq!(a, b);
        assert!(a.starts_with("2 pkgs "));
        assert_ne!(a, package_digest("numpy==2.0.0\ntorch==2.3.0\n"));
    }

    #[test]
    fn fingerprint_has_stable_keys() {
        let started = Instant::now();
        let value = environment_fingerprint("9.9.9");
        eprintln!("probe took {:?}: {value}", started.elapsed());
        for key in ["os=", "arch=", "somniq=9.9.9", "python=", "packages="] {
            assert!(value.contains(key), "{value}");
        }
    }
}
