//! Whether the person who owns this computer needs it back, for the
//! multi-machine worker (`cluster` plugin) to yield to them, the way desktop
//! cycle-scavenging systems (HTCondor, BOINC) do.
//!
//! Two signals, each `None` where the platform cannot tell:
//! - seconds since the last keyboard or mouse input (Windows, macOS);
//! - whether the computer runs on battery (Windows, macOS, Linux).
//!
//! The policy itself is [`owner_busy`], kept pure so it can be tested.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// When a worker lends itself to other computers' batches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerPolicy {
    /// Any time, at below-normal priority.
    #[default]
    LowPriority,
    /// Only while nobody uses the computer; shards are handed back when its
    /// owner returns.
    IdleOnly,
}

/// A new shard is taken in `idle_only` mode after this much quiet.
pub(crate) const IDLE_BEFORE_START: Duration = Duration::from_secs(5 * 60);
/// Running shards are handed back once input is more recent than this.
pub(crate) const ACTIVE_WITHIN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OwnerPresence {
    pub idle: Option<Duration>,
    pub on_battery: Option<bool>,
}

/// Why the owner needs the computer, or `None` if a shard may run.
/// `starting` asks about a new shard; otherwise about one already running,
/// which only stops on clearly renewed use (hysteresis, so a shard does not
/// flap on and off around one threshold). Unknown signals never block.
pub(crate) fn owner_busy(
    policy: OwnerPolicy,
    pause_on_battery: bool,
    presence: OwnerPresence,
    starting: bool,
) -> Option<&'static str> {
    if pause_on_battery && presence.on_battery == Some(true) {
        return Some("it is running on battery");
    }
    if policy == OwnerPolicy::IdleOnly {
        if let Some(idle) = presence.idle {
            let threshold = if starting { IDLE_BEFORE_START } else { ACTIVE_WITHIN };
            if idle < threshold {
                return Some("someone is using it");
            }
        }
    }
    None
}

/// Read both signals now. Cheap on Windows and Linux; on macOS it runs two
/// short system commands.
pub(crate) fn current() -> OwnerPresence {
    OwnerPresence {
        idle: platform::idle(),
        on_battery: platform::on_battery(),
    }
}

#[cfg(windows)]
mod platform {
    use std::time::Duration;

    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    pub(super) fn idle() -> Option<Duration> {
        let mut info = LASTINPUTINFO {
            cbSize: u32::try_from(std::mem::size_of::<LASTINPUTINFO>()).ok()?,
            dwTime: 0,
        };
        // SAFETY: `info` is a properly sized LASTINPUTINFO the call fills in.
        if unsafe { GetLastInputInfo(&raw mut info) } == 0 {
            return None;
        }
        // SAFETY: no arguments; both counters wrap every ~49 days together.
        let now = unsafe { GetTickCount() };
        Some(Duration::from_millis(u64::from(now.wrapping_sub(info.dwTime))))
    }

    pub(super) fn on_battery() -> Option<bool> {
        // SAFETY: zeroed is a valid SYSTEM_POWER_STATUS the call overwrites.
        let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        // SAFETY: `status` is a valid out-pointer.
        if unsafe { GetSystemPowerStatus(&raw mut status) } == 0 {
            return None;
        }
        // 128 = no system battery: a desktop on mains.
        if status.BatteryFlag == 128 {
            return Some(false);
        }
        match status.ACLineStatus {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::process::{Command, Stdio};
    use std::time::Duration;

    fn output(program: &str, args: &[&str]) -> Option<String> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null()).stderr(Stdio::null());
        let output = runtime::run_managed_command(
            &mut command,
            format!("{program} (owner presence)"),
            Some(Duration::from_secs(3)),
            false,
        )
        .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub(super) fn idle() -> Option<Duration> {
        let text = output("ioreg", &["-c", "IOHIDSystem", "-d", "4"])?;
        super::parse_hid_idle_time(&text)
    }

    pub(super) fn on_battery() -> Option<bool> {
        let text = output("pmset", &["-g", "batt"])?;
        let first = text.lines().next()?;
        if first.contains("Battery Power") {
            Some(true)
        } else if first.contains("AC Power") {
            Some(false)
        } else {
            None
        }
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
mod platform {
    use std::fs;
    use std::time::Duration;

    /// No portable idle signal on Linux (X11 and Wayland differ): unknown.
    pub(super) fn idle() -> Option<Duration> {
        None
    }

    pub(super) fn on_battery() -> Option<bool> {
        let mut has_battery = false;
        let mut mains_online = None;
        for entry in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
            let path = entry.path();
            let kind = fs::read_to_string(path.join("type")).unwrap_or_default();
            match kind.trim() {
                "Battery" => has_battery = true,
                "Mains" => {
                    let online = fs::read_to_string(path.join("online")).unwrap_or_default();
                    let online = online.trim() == "1";
                    mains_online = Some(mains_online.unwrap_or(false) || online);
                }
                _ => {}
            }
        }
        if !has_battery {
            return Some(false);
        }
        mains_online.map(|online| !online)
    }
}

/// `HIDIdleTime` from `ioreg -c IOHIDSystem`, in nanoseconds.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_hid_idle_time(text: &str) -> Option<Duration> {
    let line = text.lines().find(|line| line.contains("\"HIDIdleTime\""))?;
    let value = line.split('=').nth(1)?.trim();
    value.parse::<u64>().ok().map(Duration::from_nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presence(idle_secs: Option<u64>, on_battery: Option<bool>) -> OwnerPresence {
        OwnerPresence {
            idle: idle_secs.map(Duration::from_secs),
            on_battery,
        }
    }

    #[test]
    fn low_priority_lends_the_computer_unless_it_is_on_battery() {
        let policy = OwnerPolicy::LowPriority;
        assert_eq!(owner_busy(policy, true, presence(Some(0), Some(false)), true), None);
        assert!(owner_busy(policy, true, presence(Some(3600), Some(true)), false).is_some());
        assert_eq!(owner_busy(policy, false, presence(Some(0), Some(true)), true), None);
    }

    #[test]
    fn idle_only_starts_after_quiet_and_hands_back_on_renewed_use() {
        let policy = OwnerPolicy::IdleOnly;
        // Two minutes of quiet: too soon to start, not yet a reason to stop.
        let two_minutes = presence(Some(120), Some(false));
        assert!(owner_busy(policy, true, two_minutes, true).is_some());
        assert_eq!(owner_busy(policy, true, two_minutes, false), None);
        assert_eq!(owner_busy(policy, true, presence(Some(600), None), true), None);
        assert!(owner_busy(policy, true, presence(Some(5), None), false).is_some());
    }

    #[test]
    fn unknown_signals_never_block() {
        let unknown = presence(None, None);
        assert_eq!(owner_busy(OwnerPolicy::IdleOnly, true, unknown, true), None);
        assert_eq!(owner_busy(OwnerPolicy::IdleOnly, true, unknown, false), None);
    }

    #[test]
    fn reads_the_macos_idle_counter() {
        let text = "    | |   \"HIDIdleTime\" = 2500000000\n";
        assert_eq!(parse_hid_idle_time(text), Some(Duration::from_millis(2500)));
        assert_eq!(parse_hid_idle_time("nothing here"), None);
    }

    #[test]
    fn this_computer_answers_without_hanging() {
        // Values depend on the machine; only that it returns.
        let _ = current();
    }
}
