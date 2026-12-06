//! Draw a draft plugin page for the agent that wrote it.
//!
//! `PluginManager preview` with `render: true` opens one window per page and
//! width, loads the app's own render view in it (`PluginRender.tsx`: the host's
//! header, the split beside a site, the sidebar width, the project's real data,
//! nothing saved and nothing run), waits for the page to settle, and takes a
//! screenshot through the webview's DevTools protocol. The window never takes
//! the keyboard or a click and is closed right after.
//!
//! The window stays hidden: WebView2 keeps drawing a webview whose host window
//! is hidden, and the DevTools protocol captures what it drew (measured
//! 2026-11-27, nested sandboxed frames included). Showing the window instead,
//! transparent and click-through, made captures time out, so it never is.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};

use crate::plugin_render_capture::{capture_png, evaluate};

/// One picture: a panel of the draft at one window size.
#[derive(Debug, Clone)]
pub struct RenderJob {
    pub panel_id: String,
    pub slot: String,
    pub width: u32,
    pub height: u32,
}

/// What one picture showed and what the page ran into.
#[derive(Debug, Clone)]
pub struct RenderShot {
    pub job: RenderJob,
    /// PNG, base64.
    pub png: Option<String>,
    pub console: Vec<String>,
    pub refused: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PageReport {
    #[serde(default)]
    done: bool,
    #[serde(default)]
    console: Vec<String>,
    #[serde(default)]
    refused: Vec<String>,
    error: Option<String>,
}

const LOAD_LIMIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(250);
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The sizes a panel is drawn at: where it lives, wide and narrow.
pub fn jobs_for(panel_id: &str, slot: &str) -> Vec<RenderJob> {
    let sizes: &[(u32, u32)] = match slot {
        "nav.page" => &[(1280, 820), (720, 820)],
        "chat.brief" => &[(340, 400)],
        _ => &[(380, 820)],
    };
    sizes
        .iter()
        .map(|&(width, height)| RenderJob {
            panel_id: panel_id.to_string(),
            slot: slot.to_string(),
            width,
            height,
        })
        .collect()
}

/// Draw each job; a job that fails says why and the others still run.
pub fn render_draft(
    app: &AppHandle,
    project_path: &str,
    source: &str,
    digest: &str,
    jobs: &[RenderJob],
    cancelled: &AtomicBool,
) -> Vec<RenderShot> {
    jobs.iter()
        .map(|job| {
            if cancelled.load(Ordering::Relaxed) {
                return failed(job, "stopped".to_string());
            }
            render_one(app, project_path, source, digest, job, cancelled)
                .unwrap_or_else(|error| failed(job, error))
        })
        .collect()
}

fn failed(job: &RenderJob, error: String) -> RenderShot {
    RenderShot { job: job.clone(), png: None, console: Vec::new(), refused: Vec::new(), error: Some(error) }
}

fn render_one(
    app: &AppHandle,
    project_path: &str,
    source: &str,
    digest: &str,
    job: &RenderJob,
    cancelled: &AtomicBool,
) -> Result<RenderShot, String> {
    let label = format!("plugin-render-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    // What to draw, handed to the view before its scripts run.
    let params = json!({ "project": project_path, "source": source, "digest": digest, "panel": job.panel_id });
    let window = crate::commands::harden_app_webview(WebviewWindowBuilder::new(
        app,
        &label,
        WebviewUrl::App("index.html".into()),
    ))
    .initialization_script(format!("window.__SOMNIQ_PLUGIN_RENDER_PARAMS__ = {params};"))
    .title("SomniQ plugin preview")
    .inner_size(f64::from(job.width), f64::from(job.height))
    .decorations(false)
    .resizable(false)
    .shadow(false)
    .skip_taskbar(true)
    .focused(false)
    .focusable(false)
    .visible(false)
    .build()
    .map_err(|error| format!("could not open the preview window: {error}"))?;
    let result = draw(&window, job, cancelled);
    let _ = window.destroy();
    result
}

fn draw(window: &tauri::WebviewWindow, job: &RenderJob, cancelled: &AtomicBool) -> Result<RenderShot, String> {
    // The page lays out at exactly the job's size, whatever the window's scale.
    let metrics = json!({ "width": job.width, "height": job.height, "deviceScaleFactor": 1, "mobile": false });
    let _ = capture_call(window, "Emulation.setDeviceMetricsOverride", &metrics);
    let started = Instant::now();
    let report = loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err("stopped".to_string());
        }
        let value = evaluate(window, "JSON.stringify(window.__SOMNIQ_PLUGIN_RENDER__ || null)")
            .ok()
            .and_then(|text| serde_json::from_str::<PageReport>(&text).ok());
        if let Some(report) = value.filter(|report| report.done) {
            break report;
        }
        if started.elapsed() > LOAD_LIMIT {
            break PageReport { error: Some("the page did not finish loading within 20 seconds; this is what it showed".to_string()), ..PageReport::default() };
        }
        std::thread::sleep(POLL);
    };
    // A first capture can come before the compositor's first frame: try once more.
    let png = match capture_png(window) {
        Ok(png) => png,
        Err(_) => {
            std::thread::sleep(Duration::from_millis(800));
            capture_png(window)?
        }
    };
    let png = Some(png);
    Ok(RenderShot { job: job.clone(), png, console: report.console, refused: report.refused, error: report.error })
}

fn capture_call(window: &tauri::WebviewWindow, method: &str, params: &Value) -> Result<String, String> {
    crate::plugin_render_capture::cdp(window, method, &params.to_string())
}

/// What the agent reads beside each picture.
pub fn shot_summary(shot: &RenderShot) -> Value {
    json!({
        "panel": shot.job.panel_id,
        "slot": shot.job.slot,
        "size": format!("{}x{}", shot.job.width, shot.job.height),
        "image": shot.png.is_some(),
        "consoleErrors": shot.console,
        "refusedCalls": shot.refused,
        "error": shot.error,
    })
}
