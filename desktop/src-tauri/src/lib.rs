mod agent_threads;
mod app_ctx;
mod blocking;
mod change_review;
mod chat_events;
mod clipboard;
mod codebridge;
mod codeserver;
mod commands;
mod cluster;
mod compute;
mod computer_control;
mod computer_tools;
mod owner_presence;
mod config;
/// Loopback HTTP host for the `AppCtx`-ported commands, used to drive the UI
/// from a plain browser. Compiled only for the `aris-devserver` binary.
#[cfg(feature = "devserver")]
pub mod devserver;
/// One-shot model calls for the memory-L1 evaluation harness.
#[cfg(feature = "memory-eval")]
pub mod memory_eval_bridge;
mod engine;
mod env;
mod files;
mod git;
mod image_assist;
mod image_api;
mod figures;
mod knowledge;
mod literature;
mod ocr_models;
mod paper_reading;
mod mail;
mod managed_key;
mod mcp;
mod membership;
mod memory;
mod newapi;
mod official_plugins;
mod oracle_web;
mod platform;
mod plugins;
mod plugin_download;
mod plugin_render;
mod plugin_render_capture;
mod playwright_pdf;
mod ppt_master;
mod process;
mod profile;
mod projects;
mod remote;
mod review_thread;
mod scheduled;
mod screenshot;
mod sessions;
mod slash_commands;
mod state;
mod system_prompt;
mod team;
mod tencentdb_memory;
mod textdiff;
mod tool_output;
mod typeset;
mod typeset_state;
mod updater;
mod usage_log;
mod watcher;
mod window_fit;
mod work_task;
mod workflow;

use semver::Version;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Mutex, Once, OnceLock};
use tauri::{image::Image, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

static SHUTDOWN_CLEANUP: Once = Once::new();
static CHAT_COMPANION_WINDOW_LOCK: Mutex<()> = Mutex::new(());
#[derive(Default)]
struct ChatCompanionHandoffState(Mutex<Option<serde_json::Value>>);
static PYTHON_ENVIRONMENT_PATH_LOCK: Mutex<()> = Mutex::new(());
static DESKTOP_TOOL_BASE_PATH: OnceLock<OsString> = OnceLock::new();

fn embedded_release_unix_timestamp() -> Option<i64> {
    option_env!("SOMNIQ_RELEASE_UNIX_TIMESTAMP").and_then(|value| value.parse().ok())
}

fn should_offer_update(
    current_version: &Version,
    remote_version: &Version,
    current_release_timestamp: Option<i64>,
    remote_release_timestamp: Option<i64>,
) -> bool {
    use std::cmp::Ordering;

    match remote_version.cmp(current_version) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => matches!(
            (current_release_timestamp, remote_release_timestamp),
            (Some(current), Some(remote)) if remote > current
        ),
    }
}

fn open_chat_companion_window(
    app: tauri::AppHandle,
    handoff: Option<serde_json::Value>,
) -> Result<(), String> {
    // Serialize rapid repeated clicks. Without this guard, two async command
    // workers can both observe a missing label before either finishes WebView2
    // creation, causing duplicate/rejected window builds.
    let _guard = CHAT_COMPANION_WINDOW_LOCK
        .lock()
        .map_err(|_| "chat companion window lock is poisoned".to_string())?;
    if let Some(window) = app.get_webview_window("chat-companion") {
        if let Some(handoff) = handoff {
            window
                .emit("chat-companion-handoff", handoff)
                .map_err(|error| error.to_string())?;
        }
        window.show().map_err(|error| error.to_string())?;
        let _ = window.unminimize();
        let _ = window.set_always_on_top(true);
        window.set_focus().map_err(|error| error.to_string())?;
        return Ok(());
    }

    if let Some(handoff) = handoff {
        let handoff_state = app.state::<ChatCompanionHandoffState>();
        let mut pending = handoff_state
            .0
            .lock()
            .map_err(|_| "chat companion handoff lock is poisoned".to_string())?;
        *pending = Some(handoff);
    }

    let window = commands::harden_app_webview(WebviewWindowBuilder::new(
        &app,
        "chat-companion",
        // `WebviewUrl::App` accepts an asset path, not a URL-with-query. A
        // query here is escaped into the asset name and produces a blank
        // webview. The frontend identifies this surface by its window label.
        WebviewUrl::App("index.html".into()),
    )
    .title("SomniQ Writing Companion")
    .inner_size(560.0, 800.0)
    .min_inner_size(390.0, 520.0)
    .resizable(true)
    .decorations(cfg!(target_os = "macos"))
    .shadow(true)
    .always_on_top(true))
    .build()
    .map_err(|error| error.to_string())?;

    if let Ok(icon) = Image::from_bytes(include_bytes!("../icons/icon.png")) {
        let _ = window.set_icon(icon);
    }
    apply_windows_taskbar_icon(&window);
    window.set_focus().map_err(|error| error.to_string())
}

#[tauri::command]
async fn open_chat_companion(
    app: tauri::AppHandle,
    handoff: Option<serde_json::Value>,
) -> Result<(), String> {
    // A synchronous Tauri command runs on the webview IPC/main-event path on
    // Windows. `WebviewWindowBuilder::build` must wait for that same event loop
    // to create WebView2, so doing both synchronously deadlocks the app: the new
    // native surface stays white and even window controls stop dispatching.
    // Keep the event loop free while the builder performs its cross-thread work.
    tauri::async_runtime::spawn_blocking(move || open_chat_companion_window(app, handoff))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn take_chat_companion_handoff(
    state: tauri::State<'_, ChatCompanionHandoffState>,
) -> Result<Option<serde_json::Value>, String> {
    state
        .0
        .lock()
        .map(|mut handoff| handoff.take())
        .map_err(|_| "chat companion handoff lock is poisoned".to_string())
}

fn prepend_existing_path_entries(paths: impl IntoIterator<Item = PathBuf>) {
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let existing_paths = std::env::split_paths(&existing).collect::<Vec<_>>();
    let mut extras = paths
        .into_iter()
        .filter(|path| path.exists() && !existing_paths.iter().any(|item| item == path))
        .collect::<Vec<_>>();
    if extras.is_empty() {
        return;
    }
    extras.extend(existing_paths);
    if let Ok(joined) = std::env::join_paths(extras) {
        std::env::set_var("PATH", joined);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PythonEnvironment {
    python: PathBuf,
    path_entries: Vec<PathBuf>,
}

fn resolve_python_environment(selected: &str) -> Result<Option<PythonEnvironment>, String> {
    let selected = selected.trim();
    if selected.is_empty() {
        return Ok(None);
    }

    let selected_path = PathBuf::from(selected);
    let python = if selected_path.is_file() {
        selected_path
    } else if selected_path.is_dir() {
        let candidates = if cfg!(windows) {
            vec![
                selected_path.join("python.exe"),
                selected_path.join("Scripts").join("python.exe"),
            ]
        } else {
            vec![
                selected_path.join("bin").join("python"),
                selected_path.join("bin").join("python3"),
            ]
        };
        candidates
            .into_iter()
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| {
                format!(
                    "No Python interpreter was found under `{}`",
                    selected_path.display()
                )
            })?
    } else {
        return Err(format!(
            "Python environment path does not exist: {}",
            selected_path.display()
        ));
    };

    let parent = python.parent().ok_or_else(|| {
        format!(
            "Python interpreter has no parent directory: {}",
            python.display()
        )
    })?;
    let environment_root = if parent
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("Scripts") || name == "bin")
    {
        parent.parent().unwrap_or(parent)
    } else {
        parent
    };

    let candidates = if cfg!(windows) {
        vec![
            python.parent().unwrap_or(environment_root).to_path_buf(),
            environment_root.to_path_buf(),
            environment_root.join("Scripts"),
            environment_root.join("Library").join("bin"),
            environment_root.join("condabin"),
        ]
    } else {
        vec![
            python.parent().unwrap_or(environment_root).to_path_buf(),
            environment_root.join("bin"),
        ]
    };
    let mut path_entries = Vec::new();
    for candidate in candidates {
        if candidate.is_dir() && !path_entries.iter().any(|entry| entry == &candidate) {
            path_entries.push(candidate);
        }
    }

    Ok(Some(PythonEnvironment {
        python,
        path_entries,
    }))
}

pub(crate) fn validate_python_environment_path(selected: &str) -> Result<(), String> {
    resolve_python_environment(selected).map(|_| ())
}

/// Apply the explicitly trusted Python/Conda environment to future desktop
/// subprocesses. The baseline is captured after bundled tool paths are ready,
/// so changing or clearing the selection cannot discard SomniQ's own helpers.
pub(crate) fn apply_python_environment_path(selected: Option<&str>) -> Result<(), String> {
    let _guard = PYTHON_ENVIRONMENT_PATH_LOCK
        .lock()
        .map_err(|_| "Python environment PATH lock is poisoned".to_string())?;
    let baseline = DESKTOP_TOOL_BASE_PATH
        .get_or_init(|| std::env::var_os("PATH").unwrap_or_default())
        .clone();
    let resolved = resolve_python_environment(selected.unwrap_or_default())?;

    let Some(environment) = resolved else {
        std::env::set_var("PATH", baseline);
        std::env::remove_var("SOMNIQ_PYTHON");
        return Ok(());
    };

    let mut entries = environment.path_entries;
    let inherited = std::env::split_paths(&baseline)
        .filter(|path| !entries.iter().any(|entry| entry == path))
        .collect::<Vec<_>>();
    entries.extend(inherited);
    let joined = std::env::join_paths(entries)
        .map_err(|error| format!("Could not build Python environment PATH: {error}"))?;
    std::env::set_var("PATH", joined);
    std::env::set_var("SOMNIQ_PYTHON", environment.python);
    Ok(())
}

fn apply_configured_python_environment() -> Result<(), String> {
    let obj = config::load_object();
    let selected = obj
        .get("python_environment_path")
        .and_then(serde_json::Value::as_str);
    apply_python_environment_path(selected)
}

/// Extend the process PATH with common user-installed tool directories so that
/// MCP stdio servers and Jupyter kernelspecs can find node, npx, uvx, python,
/// and helper scripts when the app is launched from a desktop shortcut on
/// Windows, which does not inherit the full shell PATH.
#[cfg(windows)]
fn augment_path_for_desktop_tools() {
    let home = runtime::home_dir();
    let candidates = [
        // Node.js via nvm-windows
        format!("{home}\\AppData\\Roaming\\nvm\\current"),
        // npm global prefix
        format!("{home}\\AppData\\Roaming\\npm"),
        // Node.js system-wide installer default
        "C:\\Program Files\\nodejs".to_string(),
        // uv / uvx (installed via `pip install uv` or standalone installer)
        format!("{home}\\AppData\\Local\\uv\\bin"),
        format!("{home}\\AppData\\Roaming\\uv\\bin"),
        // pipx
        format!("{home}\\AppData\\Local\\Packages\\PythonSoftwareFoundation.Python.3.12_qbz5n2kfra8p0\\LocalCache\\local-packages\\Python312\\Scripts"),
        // Python Launcher / standard Python installs. Many kernelspecs use
        // "python" instead of an absolute interpreter path.
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python313"),
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python313\\Scripts"),
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python312"),
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python312\\Scripts"),
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python311"),
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python311\\Scripts"),
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python310"),
        format!("{home}\\AppData\\Local\\Programs\\Python\\Python310\\Scripts"),
        // Scoop shims
        format!("{home}\\scoop\\shims"),
    ];
    prepend_existing_path_entries(candidates.into_iter().map(PathBuf::from));
}

#[cfg(target_os = "macos")]
fn augment_path_for_desktop_tools() {
    let home = PathBuf::from(runtime::home_dir());
    // Preserve inherited tool choices; fill Finder's minimal PATH without
    // executing user shell startup files on the application thread.
    platform::append_macos_tool_paths(&home);
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn augment_path_for_desktop_tools() {}

#[cfg(windows)]
fn configure_webview2_user_data_dir() {
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_some() {
        return;
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(runtime::home_dir())
                .join("AppData")
                .join("Local")
        });
    let dir = base.join("com.aris.studio").join("webview2-v2");
    if std::fs::create_dir_all(&dir).is_ok() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir);
    }
}

#[cfg(not(windows))]
fn configure_webview2_user_data_dir() {}

fn resource_dir(app: &tauri::App) -> Option<PathBuf> {
    app.path().resource_dir().ok()
}

/// Tauri keeps globbed `resources/**/*` entries under a `resources/` child in
/// Windows dev/release output, while some packaged layouts expose that child as
/// the resource directory itself. Normalize both shapes before any bundled
/// runtime (Playwright, Node, internal config) resolves a path.
fn normalized_bundled_resource_dir(resource_dir: &std::path::Path) -> PathBuf {
    let nested = resource_dir.join("resources");
    if !resource_dir.join("bin").is_dir()
        && (nested.join("bin").is_dir() || nested.join("ocr").is_dir())
    {
        nested
    } else {
        resource_dir.to_path_buf()
    }
}

/// Bundled resource directory, resolved from a handle rather than the one-shot
/// `&App` available at setup. Used by anything that reads shipped assets after
/// startup — the embedded VS Code bridge extension, for one.
pub(crate) fn bundled_resource_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    use tauri::Manager;
    app.path()
        .resource_dir()
        .ok()
        .map(|dir| normalized_bundled_resource_dir(&dir))
}

fn augment_resource_path_for_mcp(resource_dir: &std::path::Path) {
    prepend_existing_path_entries([resource_dir.join("bin"), resource_dir.join("node")]);
    std::env::set_var("ARIS_RESOURCE_DIR", resource_dir);
}

/// Stop all work owned by this Desktop instance while leaving the application
/// itself and its paired-device transport available for a later resume.
///
/// This is deliberately broader than cancelling one chat session: a paused
/// project must not leave a background shell, local/remote compute job,
/// notebook kernel, or paired-device chat turn consuming resources.
pub(crate) fn stop_all_running_work(app_handle: &tauri::AppHandle) {
    let chat_state = app_handle.state::<engine::ChatState>();
    engine::cancel_all_running_turns(chat_state.inner());
    agent_threads::stop_all("project work stopped; continue explicitly from the saved checkpoint");

    let remote_state = app_handle.state::<remote::RemoteAgentState>();
    remote::cancel_all_active_chat_messages(remote_state.inner());

    compute::cancel_all_active_work(app_handle);
    notebook::KernelManager::shutdown_all();
    runtime::terminate_all_managed_processes();
}

fn cleanup_before_exit(app_handle: &tauri::AppHandle) {
    SHUTDOWN_CLEANUP.call_once(|| {
        playwright_pdf::shutdown();
        stop_all_running_work(app_handle);
        agent_threads::shutdown();
        // Application exit additionally tears down the transport; a project
        // pause intentionally keeps it available so a resumed project can use
        // its existing paired devices without a fresh connection ceremony.
        let compute_state = app_handle.state::<compute::ComputeState>();
        compute::cancel_all(compute_state.inner());
        // The VS Code server forks an extension host and a pty host; killing
        // only the parent would leave both orphaned.
        codeserver::shutdown_on_exit(&app_handle.state::<codeserver::CodeServerState>());
    });
}

/// Give the GUI process a single hidden console on Windows so the console
/// programs we spawn — including ones from third-party crates that don't set
/// `CREATE_NO_WINDOW` (e.g. Jupyter path discovery) — inherit it instead of each
/// flashing its own console window. No-op when a console already exists (e.g.
/// `tauri dev` launched from a terminal) or on non-Windows.
#[cfg(windows)]
fn hide_stray_console() {
    use windows_sys::Win32::System::Console::{AllocConsole, GetConsoleWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};

    // SAFETY: plain Win32 calls. We allocate a console only when the process has
    // none, then immediately hide its window so it never shows persistently.
    unsafe {
        if GetConsoleWindow().is_null() && AllocConsole() != 0 {
            let console = GetConsoleWindow();
            if !console.is_null() {
                ShowWindow(console, SW_HIDE);
            }
        }
    }
}

#[cfg(not(windows))]
fn hide_stray_console() {}

#[cfg(windows)]
fn apply_windows_taskbar_icon(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, ICON_SMALL2, IMAGE_ICON,
        LR_DEFAULTCOLOR, LR_SHARED, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };

    const APP_ICON_RESOURCE_ID: usize = 32512;

    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let hwnd = hwnd.0 as HWND;

    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        if module.is_null() {
            return;
        }

        set_window_icon_from_resource(
            hwnd,
            module,
            ICON_BIG,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
        );
        set_window_icon_from_resource(
            hwnd,
            module,
            ICON_SMALL,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
        );
        set_window_icon_from_resource(
            hwnd,
            module,
            ICON_SMALL2,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
        );
    }

    unsafe fn set_window_icon_from_resource(
        hwnd: HWND,
        module: windows_sys::Win32::Foundation::HINSTANCE,
        icon_type: u32,
        width: i32,
        height: i32,
    ) {
        let icon = LoadImageW(
            module,
            APP_ICON_RESOURCE_ID as *const u16,
            IMAGE_ICON,
            width,
            height,
            LR_DEFAULTCOLOR | LR_SHARED,
        );
        if !icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, icon_type as WPARAM, icon as LPARAM);
        }
    }
}

#[cfg(not(windows))]
fn apply_windows_taskbar_icon(_window: &tauri::WebviewWindow) {}

/// Register the executor's transport-verdict callback so a runtime endpoint
/// fallback (responses→chat or chat→responses) is persisted into the
/// verified-executor registry. This turns "learned once per process, re-probed
/// every launch" into a durable fact: the Settings badge and the next launch
/// reflect the endpoint actually used, killing the first-request-per-launch
/// fallback flip on gateways that only serve one endpoint for a model.
fn install_transport_verdict_hook() {
    aris_executor::set_transport_verdict_hook(Box::new(|base_url, model, verdict| {
        config::record_runtime_transport_verdict(base_url, model, verdict);
    }));
}

/// Let the executor swap in a re-fetched account model key when the gateway
/// answers 401, instead of failing the turn (see `newapi::replace_rejected_model_key`).
fn install_credential_recovery_hook() {
    aris_executor::set_credential_recovery_hook(Box::new(|base_url, rejected_key| {
        Box::pin(newapi::replace_rejected_model_key(base_url, rejected_key))
    }));
}

/// Run one prompt through the real Desktop Chat engine when explicitly
/// requested by an environment variable. This is intentionally opt-in and
/// headless-friendly so diagnostics can exercise SomniQ itself without a
/// second benchmark harness or a synthetic executor stack.
fn spawn_autorun_prompt(app: &tauri::AppHandle) {
    let Some(prompt_path) = std::env::var_os("SOMNIQ_AUTORUN_PROMPT_FILE") else {
        return;
    };
    let prompt_path = PathBuf::from(prompt_path);
    let output_path = std::env::var_os("SOMNIQ_AUTORUN_OUTPUT_FILE").map(PathBuf::from);
    let autorun_effort = std::env::var("SOMNIQ_AUTORUN_REASONING_EFFORT").ok();
    let previous_effort = autorun_effort.as_ref().map(|_| config::reasoning_effort());
    let session_id = std::env::var("SOMNIQ_AUTORUN_SESSION_ID").unwrap_or_else(|_| {
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default();
        format!("somni-autorun-{millis}")
    });
    let model = std::env::var("SOMNIQ_AUTORUN_MODEL").ok();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let started = std::time::Instant::now();
        if let Some(effort) = autorun_effort.as_deref() {
            if let Err(error) = config::set_reasoning_effort(effort) {
                eprintln!("SomniQ autorun: cannot set temporary reasoning effort: {error}");
            }
        }
        let result = match std::fs::read_to_string(&prompt_path) {
            Ok(prompt) => {
                engine::run_background_prompt(app.clone(), session_id.clone(), prompt, model, false)
                    .await
            }
            Err(error) => Err(format!(
                "cannot read autorun prompt {}: {error}",
                prompt_path.display()
            )),
        };
        if let Some(effort) = previous_effort.as_deref() {
            if let Err(error) = config::set_reasoning_effort(effort) {
                eprintln!("SomniQ autorun: cannot restore reasoning effort: {error}");
            }
        }
        let payload = serde_json::json!({
            "session_id": session_id,
            "elapsed_ms": started.elapsed().as_millis(),
            "result": result,
        });
        if let Some(output_path) = output_path {
            if let Err(error) = std::fs::write(
                &output_path,
                serde_json::to_string_pretty(&payload)
                    .unwrap_or_else(|serialization_error| serialization_error.to_string()),
            ) {
                eprintln!(
                    "SomniQ autorun: cannot write {}: {error}",
                    output_path.display()
                );
            }
        } else {
            println!("SomniQ autorun result: {payload}");
        }
        app.exit(0);
    });
}

/// Claim the system-wide screenshot accelerator. Another application may
/// already own the combination; that is a normal outcome, so the failure is
/// recorded for Settings to show rather than aborting startup.
fn register_screenshot_shortcut(app: &tauri::AppHandle) {
    screenshot::register_shortcut(app);
}

// Expand the context macro once: macOS embeds a single Info.plist symbol.
pub(crate) fn app_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(debug_assertions)]
    if let Some(manifest) = std::env::var_os("SOMNIQ_PAPER_READING_DIAGNOSTIC") {
        paper_reading::diagnostic::run(PathBuf::from(manifest));
        return;
    }
    configure_webview2_user_data_dir();
    hide_stray_console();
    augment_path_for_desktop_tools();
    tauri::Builder::default()
        // The scheme is registered at build time whatever the switches say; with
        // the Figures plugin off for the current project it serves nothing.
        .register_uri_scheme_protocol("somniq-figure", |context, request| {
            let app = context.app_handle();
            let project = crate::projects::current_project_path(&app.state::<crate::projects::ProjectState>()).ok();
            official_plugins::figure_scheme_response(project.as_deref(), || {
                figures::editor_asset(app, &request)
            })
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    // Key-down only: the plugin reports press and release, and
                    // reacting to both would raise the overlay twice.
                    if event.state() != tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        return;
                    }
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(error) = screenshot::screenshot_capture_begin(app).await {
                            eprintln!("SomniQ screenshot hotkey failed: {error}");
                        }
                    });
                })
                .build(),
        )
        .plugin(
            tauri_plugin_updater::Builder::new()
                .default_version_comparator(|current_version, remote_release| {
                    let remote_release_timestamp =
                        remote_release.pub_date.map(|date| date.unix_timestamp());
                    should_offer_update(
                        &current_version,
                        &remote_release.version,
                        embedded_release_unix_timestamp(),
                        remote_release_timestamp,
                    )
                })
                .build(),
        )
        .manage(engine::ChatState::default())
        .manage(memory::MemoryState::default())
        .manage(ChatCompanionHandoffState::default())
        .manage(compute::ComputeState::default())
        .manage(projects::ProjectState::default())
        .manage(plugin_download::DownloadPreview::default())
        .manage(remote::RemoteAgentState::default())
        .manage(codeserver::CodeServerState::default())
        .manage(codebridge::CodeBridgeState::default())
        .manage(screenshot::ScreenshotState::default())
        .manage(computer_control::ComputerControlState::default())
        .setup(|app| {
            // The main window is declared in tauri.conf.json but built here, so
            // it can route new-window requests to the system browser and guard
            // frames without an origin of their own (see `harden_app_webview`).
            let main = app.config().app.windows.iter().find(|window| window.label == "main" && !window.create).cloned();
            if let (Some(main), None) = (main, app.get_webview_window("main")) {
                // Built hidden and shown once it fits the screen, so a small
                // screen never sees the configured size spill past its edges.
                let window = commands::harden_app_webview(WebviewWindowBuilder::from_config(app.handle(), &main)?)
                    .visible(false)
                    .build()?;
                window_fit::fit_to_screen(
                    &window,
                    (main.width, main.height),
                    (main.min_width.unwrap_or(0.0), main.min_height.unwrap_or(0.0)),
                );
                if main.visible {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            register_screenshot_shortcut(app.handle());
            // Retire the old HTTP account before bundled settings can be
            // merged; this also removes its URL-scoped Keyring refresh cookie.
            if let Err(error) = newapi::retire_legacy_managed_session() {
                eprintln!("SomniQ retired managed HTTP session cleanup failed: {error}");
            }
            let registered_projects =
                projects::registered_projects(app.state::<projects::ProjectState>().inner())
                    .map(|(projects, _)| projects)
                    .unwrap_or_default();
            app.state::<memory::MemoryState>()
                .configure(registered_projects);
            if let Some(resource_dir) = resource_dir(app) {
                let resource_dir = normalized_bundled_resource_dir(&resource_dir);
                augment_resource_path_for_mcp(&resource_dir);
                runtime::pdf_render::configure_bundled_ocr(
                    resource_dir.join("ocr"),
                    ocr_models::store(),
                );
                if let Err(error) = config::apply_bundled_internal_config(&resource_dir) {
                    eprintln!("SomniQ internal config import skipped: {error}");
                }
            }
            if let Err(error) = newapi::retire_legacy_managed_session() {
                eprintln!("SomniQ retired managed HTTP session cleanup failed: {error}");
            }
            // Before any reader exports config-held keys: an older build kept
            // the account model key in config.json.
            if let Err(error) = config::move_managed_key_to_credential_store() {
                eprintln!("SomniQ account model key migration failed: {error}");
            }
            if let Err(error) = config::retire_third_party_api_settings() {
                eprintln!("SomniQ third-party API settings cleanup failed: {error}");
            }
            if let Err(error) = apply_configured_python_environment() {
                eprintln!("SomniQ Python environment configuration skipped: {error}");
            }
            state::apply_bundle_cache_environment();
            // Configure account review and research preferences before tools run.
            // Account credentials remain in process memory.
            config::apply_reviewer_environment(false);
            install_transport_verdict_hook();
            install_credential_recovery_hook();
            // Without an Elsevier key, or off campus with one, Scopus goes
            // through the school route, which needs the signed-in account.
            tools::research_account::set_research_account_provider(std::sync::Arc::new(
                newapi::ResearchAccount,
            ));
            // Bound before the Code page can start a workbench: the bridge
            // address is handed to that process in its environment, so the
            // listener has to exist first.
            {
                let handle = app.handle().clone();
                let bridge = app.state::<codebridge::CodeBridgeState>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(error) = codebridge::start(handle, bridge).await {
                        eprintln!("SomniQ code bridge unavailable: {error}");
                    }
                });
            }
            projects::init(&app.state::<projects::ProjectState>())
                .map_err(std::io::Error::other)?;
            // Which projects keep which plugin snapshots: what none keeps is collected.
            projects::sync_plugin_snapshot_index(app.state::<projects::ProjectState>().inner());
            let browser_project =
                projects::current_project_path(app.state::<projects::ProjectState>().inner())
                    .map_err(std::io::Error::other)?;
            if let Err(error) = playwright_pdf::initialize(&browser_project) {
                eprintln!("SomniQ Playwright browser startup skipped: {error}");
            }
            compute::init(
                app.handle().clone(),
                app.state::<compute::ComputeState>().inner(),
                app.state::<projects::ProjectState>().inner(),
            )
            .map_err(std::io::Error::other)?;
            // Batches a previous session left running continue in the background.
            cluster::resume(app.handle(), &browser_project);
            remote::init(
                app.handle().clone(),
                app.state::<remote::RemoteAgentState>().inner(),
            )
            .map_err(std::io::Error::other)?;
            if let Some(window) = app.get_webview_window("main") {
                if let Ok(icon) = Image::from_bytes(include_bytes!("../icons/icon.png")) {
                    let _ = window.set_icon(icon);
                }
                apply_windows_taskbar_icon(&window);
                let app_handle = app.handle().clone();
                window.on_window_event(move |event| {
                    #[cfg(target_os = "macos")]
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        if let Some(window) = app_handle.get_webview_window("main") {
                            let _ = window.hide();
                        }
                    }
                    if matches!(event, tauri::WindowEvent::Destroyed) {
                        // The companion's close affordance intentionally hides
                        // it for fast reuse. Once the primary workspace is
                        // actually destroyed, tear the hidden singleton down so
                        // it cannot keep the desktop process alive invisibly.
                        if let Some(companion) = app_handle.get_webview_window("chat-companion") {
                            let _ = companion.destroy();
                        }
                    }
                });
            }
            watcher::spawn_workspace_file_watcher(app.handle().clone());
            official_plugins::start_services(app.handle().clone());
            scheduled::spawn_runner(app.handle().clone());
            work_task::engine::start_runner(app.handle().clone());
            spawn_autorun_prompt(app.handle());
            Ok(())
        })
        .invoke_handler({
            let dispatch: Box<tauri::ipc::InvokeHandler<tauri::Wry>> = Box::new(tauri::generate_handler![
            updater::app_update_check,
            updater::app_update_download_and_install,
            open_chat_companion,
            take_chat_companion_handoff,
            screenshot::screenshot_overlay_context,
            screenshot::screenshot_overlay_image,
            screenshot::screenshot_overlay_ready,
            screenshot::screenshot_cancel,
            screenshot::screenshot_attach,
            screenshot::screenshot_copy,
            screenshot::screenshot_scroll_capture,
            screenshot::screenshot_pin,
            screenshot::screenshot_pin_image,
            screenshot::screenshot_pin_ready,
            screenshot::screenshot_pin_scale,
            screenshot::screenshot_pin_copy,
            screenshot::screenshot_pin_close,
            screenshot::screenshot_shortcut_status,
            screenshot::screenshot_shortcut_set,
            commands::skills_list,
            commands::skill_view,
            ppt_master::ppt_master_status,
            ppt_master::ppt_master_install,
            ppt_master::ppt_master_uninstall,
            ppt_master::ppt_master_decks_list,
            commands::state_dir,
            commands::local_environment_checks,
            commands::local_environment_check,
            engine::chat_research_provider_availability,
            engine::chat_running_turn_count,
            commands::open_external_url,
            process::background_processes_list,
            process::background_process_stop,
            projects::projects_get,
            projects::project_add,
            projects::project_set_current,
            projects::projects_reorder,
            projects::project_remove,
            git::git_status,
            git::local_review_status,
            git::git_initialize,
            git::git_stage,
            git::git_unstage,
            git::git_commit,
            git::git_branch_create,
            git::git_branch_switch,
            git::git_diff,
            textdiff::text_diff_lines,
            textdiff::text_three_way_merge,
            workflow::review_workflows_list,
            workflow::review_workflow_load,
            workflow::review_workflow_transcript,
            workflow::review_workflow_create,
            workflow::review_workflow_save,
            workflow::review_workflow_drive_once,
            workflow::review_workflow_submit_scope_plan,
            workflow::review_workflow_confirm_scope_plan,
            workflow::review_workflow_reset_scope_plan,
            workflow::review_workflow_executor_turn,
            workflow::review_workflow_discuss,
            workflow::review_workflow_reviewer_turn,
            workflow::review_workflow_lease_acquire,
            workflow::review_workflow_lease_release,
            workflow::review_workflow_rename,
            workflow::review_workflow_delete,
            compute::compute_node_config_get,
            compute::compute_node_config_set,
            image_assist::image_assist_publish,
            image_assist::image_assist_roster,
            image_assist::image_assist_decide,
            image_assist::image_assist_consent,
            compute::compute_peers_list,
            compute::compute_peer_connect,
            compute::compute_resources,
            compute::compute_pairing_claim,
            compute::compute_pairing_complete,
            compute::compute_peer_revoke,
            compute::remote_agent_workspace,
            compute::remote_agent_session_create,
            compute::remote_agent_sessions,
            compute::remote_agent_session_open,
            compute::remote_agent_model_options,
            compute::remote_agent_model_set,
            compute::remote_agent_chat_send,
            compute::remote_agent_chat_cancel,
            compute::compute_capabilities,
            compute::compute_jobs_list,
            compute::compute_events_after,
            compute::compute_read_log,
            compute::compute_submit,
            compute::compute_cancel,
            remote::remote_control_status,
            remote::remote_control_create_invitation,
            remote::remote_control_reset_identity,
            remote::remote_control_set_device_name,
            remote::remote_control_disable,
            remote::remote_control_devices,
            remote::remote_control_pending_pairing,
            remote::remote_control_approve_pairing,
            remote::remote_control_discard_pairing,
            remote::remote_control_revoke_device,
            remote::remote_control_p2p_pending,
            remote::remote_control_p2p_offer,
            remote::remote_control_p2p_answer,
            remote::remote_control_p2p_ice_candidate,
            remote::remote_control_p2p_ice_complete,
            remote::remote_control_p2p_opened,
            remote::remote_control_p2p_failed,
            remote::remote_control_p2p_frame,
            remote::remote_control_p2p_closed,
            config::config_get,
            config::config_set,
            memory::memory_status,
            memory::memory_v2_status,
            memory::memory_v2_confirm_r3,
            memory::memory_lessons_status,
            memory::memory_lessons_set_enabled,
            memory::memory_lesson_delete,
            memory::memory_lesson_set_active,
            memory::memory_v2_pending_r3,
            memory::memory_v2_wake,
            memory::memory_v2_history_preview,
            memory::memory_v2_import_history,
            memory::memory_v2_rescreen_rejected,
            memory::memory_v2_start_build,
            memory::memory_v2_build_progress,
            memory::memory_explorer_snapshot,
            memory::memory_recall_preview,
            memory::memory_governance_search,
            memory::memory_governance_read_scenario,
            memory::memory_export,
            newapi::newapi_auth_status,
            newapi::newapi_logout,
            newapi::newapi_login,
            newapi::newapi_register,
            newapi::newapi_send_verification,
            newapi::newapi_models,
            newapi::pricing::newapi_model_pricing,
            newapi::payments::newapi_payment_catalog,
            newapi::payments::newapi_payment_checkout,
            image_api::somni_image_settings,
            figures::figures_connections,
            figures::figures_running_count,
            figures::figures_prepare,
            figures::figures_list,
            figures::figures_start,
            figures::raster::figures_raster_document,
            figures::raster::figures_select_raster,
            figures::raster::figures_edit_image,
            figures::raster_result::figures_edit_result_document,
            figures::raster_result::figures_resolve_edit_result,
            figures::figures_cancel,
            figures::figures_document,
            figures::figures_save,
            figures::draft::figures_save_draft,
            figures::draft::figures_discard_draft,
            figures::figures_export,
            figures::figures_review,
            figures::svg_edit::figures_edit_svg,
            figures::figures_delete,
            image_api::somni_image_settings_set,
            newapi::newapi_bootstrap,
            newapi::newapi_usage_logs,
            newapi::journal_search,
            profile::profile_stats,
            work_task::commands::work_task_list,
            work_task::commands::work_task_snapshot,
            work_task::commands::work_task_create,
            work_task::commands::work_task_create_and_start,
            work_task::commands::work_task_update,
            work_task::commands::work_task_delete,
            work_task::commands::work_task_start,
            work_task::commands::work_task_pause,
            work_task::commands::work_task_resume,
            work_task::commands::work_task_reply,
            work_task::commands::work_task_cancel,
            work_task::commands::work_task_return_to_todo,
            work_task::commands::work_task_accept,
            work_task::commands::work_task_review_snapshot,
            work_task::commands::work_task_review_patch,
            work_task::commands::work_task_artifact_export,
            scheduled::scheduled_tasks_list,
            scheduled::scheduled_task_create,
            scheduled::scheduled_task_update,
            scheduled::scheduled_task_set_status,
            scheduled::scheduled_task_delete,
            scheduled::scheduled_task_preview,
            scheduled::scheduled_task_history,
            scheduled::scheduled_task_run_now,
            scheduled::agent_tools::chat_schedule_approval_respond,
            engine::bulk_jobs::bulk_job_approval_respond,
            engine::bulk_jobs::bulk_jobs_list,
            engine::bulk_jobs::bulk_job_items,
            engine::bulk_jobs::bulk_job_control,
            mcp::mcp_config_get,
            official_plugins::official_plugins_list,
            official_plugins::official_plugins_set,
            team::team_snapshot,
            team::team_role_set,
            cluster::cluster_snapshot,
            cluster::cluster_batch_cancel,
            cluster::cluster_approval_respond,
            plugins::plugins_list,
            plugins::plugins_preview,
            plugin_download::plugins_download_journal,
            plugins::plugins_install,
            plugins::plugins_set_enabled,
            plugins::plugins_set_global,
            plugins::plugins_upgrade,
            plugins::plugins_rollback,
            plugins::plugins_rollback_preview,
            plugins::plugins_workspace_file_changes,
            plugins::plugins_draft_changes,
            plugins::plugins_draft_page,
            plugins::plugins_check_mcp,
            plugins::plugins_remove,
            plugins::plugins_ui_list,
            plugins::plugins_ui_state_get,
            plugins::plugins_ui_state_update,
            plugins::plugins_events_pending,
            plugins::plugins_events_post,
            plugins::plugins_events_take,
            plugins::plugins_ui_page,
            plugins::plugins_ui_run_tool,
            plugins::plugins_ui_cancel_tool,
            plugins::plugins_web_probe,
            mcp::mcp_config_set,
            mcp::mcp_config_test,
            oracle_web::oracle_web_status,
            oracle_web::oracle_web_runtime_install,
            oracle_web::oracle_web_account_create,
            oracle_web::oracle_web_account_login,
            oracle_web::oracle_web_account_model_set,
            oracle_web::oracle_web_account_remove,
            oracle_web::oracle_web_role_set,
            mail::vault::vault_manage,
            mail::mail_accounts_get,
            mail::mail_connect,
            mail::mail_autoconfig,
            mail::mail_generic_test,
            mail::mail_generic_connect,
            mail::mail_disconnect,
            mail::mail_folders,
            mail::mail_list,
            mail::mail_read,
            mail::mail_modify,
            mail::mail_send,
            sessions::sessions_list,
            sessions::chat_ui_sessions_list,
            sessions::chat_ui_session_load,
            sessions::chat_session_last_model,
            sessions::chat_ui_turn_load,
            sessions::chat_ui_session_save,
            sessions::chat_ui_session_delete,
            sessions::chat_ui_sessions_save,
            chat_events::chat_events_read,
            chat_events::chat_events_replay,
            literature::literature_load,
            literature::literature_library_model,
            literature::literature_update_collections,
            literature::literature_preferences,
            literature::literature_set_preferences,
            literature::literature_rename_attachments,
            literature::literature_update_relations,
            literature::literature_update_item,
            literature::literature_create_item,
            literature::literature_trash_items,
            literature::literature_restore_items,
            literature::literature_permanently_delete_items,
            literature::literature_storage_status,
            literature::literature_storage_backup,
            literature::literature_full_text_search,
            literature::literature_search_protocol_create,
            literature::literature_search_protocol_preview,
            literature::literature_search_protocol_execute,
            literature::literature_duplicate_candidates,
            literature::literature_merge_duplicates,
            literature::literature_apply_delta,
            literature::literature_import_bibliography,
            literature::literature_zotero_probe,
            literature::literature_zotero_import,
            literature::literature_zotero_cancel,
            literature::literature_export_bibliography,
            literature::literature_write_bibliography_export,
            literature::literature_import_pdf_as_record,
            literature::literature_import_attachment,
            literature::literature_add_identifier,
            literature::literature_download_pdf,
            literature::literature_llm,
            literature::literature_llm_cancel,
            literature::literature_search_cancel,
            literature::literature_ocr_cancel,
            literature::literature_review_llm,
            literature::literature_llm_vision,
            paper_reading::paper_reading_prepare,
            paper_reading::paper_reading_get,
            paper_reading::paper_reading_source,
            paper_reading::paper_reading_start,
            paper_reading::paper_reading_cancel,
            paper_reading::paper_reading_load,
            paper_reading::paper_reading_list,
            paper_reading::paper_reading_delete,
            paper_reading::paper_reading_follow_ups,
            paper_reading::paper_reading_ask,
            literature::literature_rag_index_pdf,
            literature::literature_rag_index_library,
            literature::literature_rag_status,
            literature::literature_rag_cards,
            literature::literature_pdf_bytes,
            literature::literature_import_pdf,
            literature::literature_image_ocr,
            ocr_models::ocr_models_status,
            ocr_models::ocr_model_set,
            literature::literature_pdf_open,
            literature::literature_attachment_open,
            literature::literature_attachment_open_external,
            literature::literature_attachment_status,
            literature::literature_attachment_read_text,
            literature::literature_attachment_read_external_text,
            literature::literature_index_attachment_text,
            knowledge::knowledge_load,
            knowledge::knowledge_search,
            knowledge::knowledge_retrieval_cards_build,
            knowledge::project_rag_search,
            knowledge::project_rag_answer,
            knowledge::knowledge_upsert,
            knowledge::knowledge_confirm,
            knowledge::knowledge_reject,
            knowledge::knowledge_generate,
            codeserver::code_server_status,
            codeserver::code_server_ensure,
            codeserver::code_server_stop,
            codebridge::code_bridge_connected,
            codebridge::code_bridge_set_shell,
            codebridge::code_bridge_set_theme,
            codebridge::code_bridge_open_file,
            codebridge::code_bridge_open_diff,
            engine::chat_status,
            engine::system_prompt_view,
            engine::user_prompt_view,
            engine::chat_model_options,
            engine::chat_model_set,
            engine::chat_reasoning_effort_get,
            engine::chat_reasoning_effort_set,
            engine::chat_permission_get,
            engine::collaboration::chat_agent_list,
            engine::collaboration::chat_agent_detail,
            engine::collaboration::chat_agent_interrupt,
            engine::collaboration::chat_agent_trace,
            engine::chat_permission_set,
            engine::chat_computer_use_get,
            engine::chat_computer_use_set,
            computer_control::computer_control_status,
            computer_control::computer_control_stop,
            computer_tools::computer_access_respond,
            computer_tools::computer_access_pending,
            engine::chat_permission_respond,
            engine::chat_question_respond,
            plugins::chat_plugin_approval_respond,
            engine::chat_command_specs,
            engine::chat_run_command,
            engine::chat_send_rich,
            engine::chat_suggest_title,
            engine::project_brief_get,
            engine::project_brief_review,
            engine::project_intent_observe,
            engine::chat_rewind_to_user_message,
            engine::chat_context_tokens,
            engine::chat_tasks_get,
            engine::chat_set_context,
            engine::chat_delete,
            engine::chat_cancel,
            engine::chat_review_clear,
            engine::chat_change_revert,
            engine::chat_debug_zip_export,
            files::file_list_dir,
            files::typeset_list_documents,
            files::file_read_text,
            files::file_write_text,
            files::file_create_text,
            files::file_create_dir,
            files::file_rename,
            files::file_duplicate,
            files::file_delete,
            files::file_read_bytes,
            clipboard::clipboard_write_image,
            files::file_read_bytes_info,
            files::file_read_bytes_range,
            files::file_asset_path,
            files::file_search,
            files::file_read,
            files::chat_import_attachment,
            files::chat_import_attachment_data,
            files::typeset_import_image_data,
            files::file_open,
            files::file_reveal,
            typeset::latex_compile,
            typeset::typeset_export_file,
            typeset::typeset_export_project,
            typeset::typeset_output_files,
            typeset::typeset_import_file,
            typeset::latex_compile_cancel,
            typeset::latex_document_context,
            typeset::latex_forward_search,
            typeset::latex_inverse_search,
            typeset_state::typeset_recovery_save,
            typeset_state::typeset_recovery_load,
            typeset_state::typeset_recovery_clear,
            typeset_state::typeset_change_proposal_save,
            typeset_state::typeset_change_proposal_load,
            typeset_state::typeset_change_proposal_clear,
            typeset_state::typeset_comments_list,
            typeset_state::typeset_tracked_changes_load,
            typeset_state::typeset_tracked_changes_save,
            typeset_state::typeset_comment_upsert,
            typeset_state::typeset_comment_delete,
            typeset_state::typeset_revision_capture,
            typeset_state::typeset_revision_list,
            typeset_state::typeset_revision_compare,
            typeset_state::typeset_revision_restore_file,
            typeset_state::typeset_revision_restore_project,
            typeset_state::typeset_revision_export_zip,
            typeset_state::typeset_changeset_create,
            typeset_state::typeset_changeset_list,
            typeset_state::typeset_changeset_read_text,
            typeset_state::typeset_changeset_stage_text,
            typeset_state::typeset_changeset_resolve,
            typeset_state::typeset_project_search,
            typeset_state::typeset_project_replace,
            typeset_state::typeset_project_settings_read,
            typeset_state::typeset_project_settings_write,
            typeset_state::typeset_revision_blob_text,
            ]);
            // External account windows never get the app's native command surface.
            move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
                if invoke.message.webview_ref().label().starts_with("account-site-") {
                    invoke.resolver.reject("Website windows cannot call desktop commands");
                    return true;
                }
                dispatch(invoke)
            }
        })
        .build(app_context())
        .expect("error while building SomniQ Studio")
        .run(|app_handle, event| {
            #[cfg(target_os = "macos")]
            if matches!(event, tauri::RunEvent::Reopen { .. }) {
                if let Some(window) = app_handle.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                cleanup_before_exit(app_handle);
            }
        });
}

/// The one lock for tests that repoint the process-global environment (`HOME`,
/// `ARIS_CONFIG_ROOT`, `ARIS_RUNTIME_ROOT`, …) or that resolve paths through it.
///
/// Path lookups fall back to those variables whenever a thread-local execution
/// context does not override the name, so a fixture that swaps them mid-run can
/// pull the ground out from under any test running in parallel. Per-module
/// locks only serialised each module against itself, which is why the config
/// and remote-session tests failed intermittently.
///
/// Deliberately not `engine::project_env_lock`: production code `try_lock`s that
/// one and reports "project busy" when it is held, so a test must never hold it
/// for the length of a test body.
#[cfg(test)]
pub(crate) fn test_env_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

#[cfg(test)]
#[path = "tests/lib.rs"]
mod tests;
