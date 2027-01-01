//! Windows backend (R0): window enumeration, read-only UI Automation
//! snapshots, and an action probe that only accepts the fixture window.
//!
//! Every UIA operation runs on a dedicated MTA worker thread with a hard
//! deadline, because a provider whose UI thread is hung blocks the calling
//! thread inside COM. On timeout the caller gets `HELPER_TIMEOUT` and the
//! worker is abandoned (the probe is a short-lived CLI; the real helper will
//! be a separate process the host can kill, per the design).

mod ffi;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;

use crate::policy::{self, Classification, Tier};
use crate::snapshot::{Node, Rect};

#[derive(Debug, Clone, Serialize)]
pub struct ProbeError {
    pub code: &'static str,
    pub message: String,
}

impl ProbeError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProbeError {}

/// A top-level window. `title` is empty for protected windows: their titles
/// are never read.
///
/// `pid`, `image_path` and `exe_name` identify the program the window shows.
/// For a UWP frame (`ApplicationFrameHost.exe`) that is the app hosted in it,
/// and `frame_pid` is the frame's own process.
#[derive(Debug, Clone, Serialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub frame_pid: Option<u32>,
    pub image_path: Option<String>,
    pub exe_name: String,
    pub class_name: String,
    pub title: String,
    pub rect: Rect,
    pub minimized: bool,
    pub dpi: u32,
    pub foreground: bool,
    pub classification: Classification,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct WindowList {
    pub windows: Vec<WindowInfo>,
    /// Protected windows: counted, never described.
    pub hidden_by_policy: usize,
    pub skipped_invisible: usize,
    pub skipped_cloaked: usize,
    pub skipped_tool_windows: usize,
}

/// How the tree is fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    /// `IUIAutomationTreeWalker` with a per-element cache: about two
    /// cross-process calls per element, but each one is small and the walk
    /// can stop at any depth, count, or deadline.
    Walker,
    /// One `TreeScope_Subtree` cache request for the whole control view: a
    /// single cross-process call, then local reads. Cannot be bounded while
    /// it runs.
    Subtree,
}

#[derive(Debug, Clone, Copy)]
pub struct WalkLimits {
    pub max_depth: usize,
    pub max_elements: usize,
    /// Wall-clock budget for one walk; also the worker-thread deadline.
    pub deadline: Duration,
    /// `IUIAutomation2::TransactionTimeout`, per cross-process call.
    pub transaction_timeout_ms: u32,
    /// Values longer than this are clipped when read (document text can be
    /// megabytes).
    pub value_cap_chars: usize,
    /// Most values read per walk; each is a separate cross-process call.
    pub max_values: usize,
}

impl Default for WalkLimits {
    fn default() -> Self {
        Self {
            max_depth: 40,
            max_elements: 5_000,
            deadline: Duration::from_secs(20),
            transaction_timeout_ms: 5_000,
            value_cap_chars: 4_000,
            max_values: 300,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WalkOutcome {
    pub strategy: Strategy,
    #[serde(skip)]
    pub root: Node,
    pub elements: usize,
    pub cross_process_calls: usize,
    /// Time spent fetching from the provider (for `walker` this is the whole
    /// walk, since reads are interleaved).
    pub fetch_ms: f64,
    /// Time spent turning cached elements into [`Node`]s (`subtree` only).
    pub convert_ms: f64,
    /// Set when a limit stopped the walk early.
    pub stopped_by: Option<String>,
}

/// Foreground window and cursor position, to check whether reading or a
/// background action moved either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct InputState {
    pub foreground_hwnd: isize,
    pub cursor: (i32, i32),
}

#[derive(Debug, Clone)]
pub enum Action {
    Invoke,
    SetValue(String),
    Toggle,
    Select,
    Expand,
    Collapse,
    ScrollUp,
    ScrollDown,
}

impl Action {
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Invoke => "invoke",
            Self::SetValue(_) => "set_value",
            Self::Toggle => "toggle",
            Self::Select => "select",
            Self::Expand => "expand",
            Self::Collapse => "collapse",
            Self::ScrollUp => "scroll_up",
            Self::ScrollDown => "scroll_down",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ActReport {
    pub reference: usize,
    pub action: &'static str,
    pub target_control_type: &'static str,
    pub target_name: String,
    pub walk_ms: f64,
    pub action_ms: f64,
}

/// Opts the process into per-monitor DPI awareness so UIA rectangles are
/// physical pixels. Harmless if a manifest already set it.
pub fn enable_per_monitor_dpi() {
    ffi::set_per_monitor_dpi();
}

#[must_use]
pub fn input_state() -> InputState {
    InputState {
        foreground_hwnd: ffi::foreground_hwnd(),
        cursor: ffi::cursor_pos(),
    }
}

/// Lists visible top-level windows. Protected windows are only counted.
#[must_use]
pub fn list_windows() -> WindowList {
    let enumeration = ffi::enumerate_windows();
    let foreground = ffi::foreground_hwnd();
    let mut list = WindowList {
        skipped_invisible: enumeration.skipped_invisible,
        skipped_cloaked: enumeration.skipped_cloaked,
        skipped_tool_windows: enumeration.skipped_tool_windows,
        ..WindowList::default()
    };
    for raw in enumeration.windows {
        let info = describe(raw, foreground);
        if info.classification.tier == Tier::Protected {
            list.hidden_by_policy += 1;
        } else {
            list.windows.push(info);
        }
    }
    list
}

/// Describes one window, or `None` if the handle no longer names a window.
#[must_use]
pub fn window_info(hwnd: isize) -> Option<WindowInfo> {
    ffi::raw_window(hwnd).map(|raw| describe(raw, ffi::foreground_hwnd()))
}

fn describe(raw: ffi::RawWindow, foreground: isize) -> WindowInfo {
    let frame_image = raw.image_path.clone().unwrap_or_default();
    let hosted = (policy::exe_file_name(&frame_image) == "applicationframehost.exe")
        .then(|| hosted_app(raw.hwnd, raw.pid))
        .flatten();
    // Unresolved, a UWP frame stays itself, which the policy protects.
    let (pid, image_path, frame_pid) = match hosted {
        Some((pid, image_path)) => (pid, image_path, Some(raw.pid)),
        None => (raw.pid, raw.image_path, None),
    };
    let image = image_path.clone().unwrap_or_default();
    let classification = classify_process(pid, &image, true);
    let title = if classification.tier == Tier::Protected {
        String::new()
    } else {
        ffi::window_title(raw.hwnd)
    };
    WindowInfo {
        hwnd: raw.hwnd,
        pid,
        frame_pid,
        exe_name: policy::exe_file_name(&image),
        image_path,
        class_name: raw.class_name,
        title,
        rect: raw.rect,
        minimized: raw.minimized,
        dpi: raw.dpi,
        foreground: raw.hwnd == foreground,
        classification,
    }
}

/// The app a UWP frame hosts: the process of its `CoreWindow` child, else of
/// any child window that is not the frame's own. `None` while the app is
/// not attached (minimized and suspended, or still starting).
fn hosted_app(hwnd: isize, frame_pid: u32) -> Option<(u32, Option<String>)> {
    let children = ffi::child_windows(hwnd);
    let hosted = children
        .iter()
        .find(|child| child.pid != frame_pid && child.class_name == "Windows.UI.Core.CoreWindow")
        .or_else(|| children.iter().find(|child| child.pid != frame_pid))?;
    Some((hosted.pid, ffi::process_image(hosted.pid)))
}

/// The policy tier of a process, by image name, plus one check the name
/// cannot give: a process above the helper's integrity level (run as
/// administrator) is protected, and so is one whose level cannot be read.
fn classify_process(pid: u32, image: &str, top_level: bool) -> Classification {
    let by_name = if top_level {
        policy::classify_window(image)
    } else {
        policy::classify(image)
    };
    if by_name.tier == Tier::Protected {
        return by_name;
    }
    // Medium, if the helper cannot read its own token.
    let own = ffi::own_integrity_level().unwrap_or(0x2000);
    match ffi::integrity_level(pid) {
        Some(level) if level <= own => by_name,
        _ => policy::ELEVATED,
    }
}

/// Whether elements (or child windows) provided by `pid` may be read inside
/// a window that is itself allowed. Called once per foreign process per walk.
fn element_process_allowed(pid: u32) -> bool {
    let image = ffi::process_image(pid).unwrap_or_default();
    classify_process(pid, &image, false).tier != Tier::Protected
}

/// The processes a window was classified by: whatever else shows up inside
/// it is judged on its own.
fn own_processes(info: &WindowInfo) -> Vec<u32> {
    std::iter::once(info.pid).chain(info.frame_pid).collect()
}

/// Reads the control tree of a non-protected window. Elements provided by a
/// protected program are left out (`Node::hidden_children`).
pub fn snapshot(
    hwnd: isize,
    strategy: Strategy,
    limits: WalkLimits,
) -> Result<WalkOutcome, ProbeError> {
    let info = window_info(hwnd).ok_or_else(|| gone(hwnd))?;
    if info.classification.tier == Tier::Protected {
        return Err(ProbeError::new(
            "PROTECTED_TARGET",
            info.classification.reason.to_string(),
        ));
    }
    let allowed = own_processes(&info);
    run_on_worker(limits.deadline, move || ffi::walk(hwnd, strategy, limits, &allowed))
}

/// Performs one background UIA action on element `e<reference>` of the R0
/// fixture window, after re-walking the tree and checking that the element
/// still has the expected name. Refuses every other window, and refuses to
/// write into password fields.
pub fn act_on_fixture(
    hwnd: isize,
    reference: usize,
    expected_name: &str,
    action: Action,
    limits: WalkLimits,
) -> Result<ActReport, ProbeError> {
    let info = window_info(hwnd).ok_or_else(|| gone(hwnd))?;
    let image = info.image_path.clone().unwrap_or_default();
    if !policy::is_fixture_window(&info.title, &image) {
        return Err(ProbeError::new(
            "NOT_FIXTURE",
            format!(
                "R0 只允许操作标题以“{}”开头、由 PowerShell 承载的测试窗口",
                policy::FIXTURE_TITLE_PREFIX
            ),
        ));
    }
    let expected = expected_name.to_string();
    let allowed = own_processes(&info);
    run_on_worker(limits.deadline, move || {
        ffi::act(hwnd, reference, limits, &allowed, &action, &|node: &Node| {
            if node.name != expected {
                return Err(ProbeError::new(
                    "STALE_SNAPSHOT",
                    format!(
                        "e{reference} 现在是 {:?}，不是预期的 {expected:?}；请重新快照",
                        node.name
                    ),
                ));
            }
            let writes = matches!(action, Action::SetValue(_));
            if writes && node.password {
                return Err(ProbeError::new(
                    "PROTECTED_TARGET",
                    "密码框不接受写入".to_string(),
                ));
            }
            Ok(())
        })
    })
}

/// Performs one explicitly authorized background UIA action on a normal
/// application window. Browsers, terminals, IDEs and other read-only tiers are
/// deliberately rejected here; the host must use a dedicated browser/tool
/// path instead of silently escalating this desktop grant.
pub fn act_on_window(
    hwnd: isize,
    reference: usize,
    previous: Node,
    action: Action,
    limits: WalkLimits,
) -> Result<ActReport, ProbeError> {
    let info = window_info(hwnd).ok_or_else(|| gone(hwnd))?;
    match info.classification.tier {
        Tier::Protected => {
            return Err(ProbeError::new(
                "PROTECTED_TARGET",
                info.classification.reason.to_string(),
            ));
        }
        Tier::ReadOnly => {
            return Err(ProbeError::new(
                "APP_TIER_DENIED",
                "该应用只允许查看；网页、终端和 IDE 请改用专用工具",
            ));
        }
        Tier::RequiresGrant => {}
    }
    let allowed = own_processes(&info);
    run_on_worker(limits.deadline, move || {
        ffi::act(hwnd, reference, limits, &allowed, &action, &|node: &Node| {
            if !crate::snapshot::find_by_ref(&previous, reference)
                .is_some_and(|target| target.same_action_target(node))
            {
                return Err(ProbeError::new(
                    "STALE_SNAPSHOT",
                    format!("e{reference} 已改变、不可用或受保护；请重新快照"),
                ));
            }
            if matches!(action, Action::SetValue(_)) && node.value_read_only != Some(false) {
                return Err(ProbeError::new("PROTECTED_TARGET", "不能确认输入框可写"));
            }
            Ok(())
        })
    })
}

/// Renders a non-protected, non-minimized window into BGRA pixels. Runs on a
/// worker with a deadline: `PrintWindow` waits on the target's UI thread.
pub fn capture(hwnd: isize, deadline: Duration) -> Result<crate::image::Bgra, ProbeError> {
    let info = window_info(hwnd).ok_or_else(|| gone(hwnd))?;
    if info.classification.tier == Tier::Protected {
        return Err(ProbeError::new(
            "PROTECTED_TARGET",
            info.classification.reason.to_string(),
        ));
    }
    if info.minimized {
        return Err(ProbeError::new(
            "WINDOW_MINIMIZED",
            "窗口已最小化，没有可截取的内容；请让用户还原窗口".to_string(),
        ));
    }
    // A picture cannot leave out one embedded window the way a tree walk
    // leaves out its elements, so any protected one refuses the capture.
    let own = own_processes(&info);
    let mut foreign: Vec<u32> = ffi::child_windows(hwnd)
        .into_iter()
        .map(|child| child.pid)
        .filter(|pid| !own.contains(pid))
        .collect();
    foreign.sort_unstable();
    foreign.dedup();
    if foreign.into_iter().any(|pid| !element_process_allowed(pid)) {
        return Err(ProbeError::new(
            "PROTECTED_TARGET",
            "窗口里嵌着受保护程序的界面，不能截图；可以改用控件树读取".to_string(),
        ));
    }
    run_on_worker(deadline, move || ffi::capture_window(hwnd))
}

fn gone(hwnd: isize) -> ProbeError {
    ProbeError::new("WINDOW_GONE", format!("窗口 {hwnd:#x} 已不存在"))
}

/// Workers given up on after their deadline. Each is still blocked inside
/// a hung provider and cannot be stopped from outside; only ending the
/// process frees it.
static ABANDONED_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// How many UIA workers this process has abandoned. The helper restarts
/// itself once this is non-zero, so stuck threads never accumulate.
#[must_use]
pub fn abandoned_workers() -> usize {
    ABANDONED_WORKERS.load(Ordering::SeqCst)
}

fn run_on_worker<T, F>(deadline: Duration, work: F) -> Result<T, ProbeError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ProbeError> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("uia-probe".to_string())
        .spawn(move || {
            let result = ffi::com_init_mta().and_then(|()| work());
            let _ = sender.send(result);
        })
        .map_err(|error| ProbeError::new("HELPER_ERROR", error.to_string()))?;
    // A little slack over the walk's own deadline, so a walk that stops
    // itself on time still reports its partial tree.
    receiver
        .recv_timeout(deadline + Duration::from_secs(2))
        .unwrap_or_else(|_| {
            ABANDONED_WORKERS.fetch_add(1, Ordering::SeqCst);
            Err(ProbeError::new(
                "HELPER_TIMEOUT",
                format!(
                    "UIA 调用超过 {} 毫秒未返回（目标窗口可能无响应）",
                    deadline.as_millis()
                ),
            ))
        })
}
