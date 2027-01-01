//! Fit the main window to the screen it opens on.
//!
//! `tauri.conf.json` asks for a 1440×920 window with a 1024×680 minimum. On a
//! small or highly scaled screen (1366×768 at 125 %, 1920×1080 at 150 %) that
//! is larger than the work area: the frameless window spills past the screen,
//! its own title bar and window buttons end up off screen, and it covers the
//! taskbar. Here the configured size is only a wish: the window is shrunk to
//! the work area, centered in it, and maximized when the wish does not fit.

use tauri::{LogicalSize, PhysicalPosition, Runtime, WebviewWindow};

/// Space kept free around a window that does not fill the work area.
const MARGIN: f64 = 16.0;

/// A monitor's work area (screen minus taskbar), in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowFit {
    /// Logical size of the restored (not maximized) window.
    pub width: f64,
    pub height: f64,
    /// Logical minimum size; never larger than the restored size.
    pub min_width: f64,
    pub min_height: f64,
    /// Physical position that centers the restored window in the work area.
    pub x: i32,
    pub y: i32,
    /// The configured size does not fit: open maximized.
    pub maximize: bool,
}

pub fn fit_window(desired: (f64, f64), minimum: (f64, f64), area: WorkArea) -> WindowFit {
    let scale = if area.scale.is_finite() && area.scale > 0.0 { area.scale } else { 1.0 };
    let available_width = f64::from(area.width) / scale;
    let available_height = f64::from(area.height) / scale;
    let room_width = (available_width - 2.0 * MARGIN).max(available_width * 0.9).max(1.0);
    let room_height = (available_height - 2.0 * MARGIN).max(available_height * 0.9).max(1.0);
    let width = desired.0.min(room_width).floor();
    let height = desired.1.min(room_height).floor();
    let x = area.x + ((f64::from(area.width) - width * scale) / 2.0).max(0.0).round() as i32;
    let y = area.y + ((f64::from(area.height) - height * scale) / 2.0).max(0.0).round() as i32;
    WindowFit {
        width,
        height,
        min_width: minimum.0.min(width),
        min_height: minimum.1.min(height),
        x,
        y,
        maximize: desired.0 > room_width || desired.1 > room_height,
    }
}

/// Size, center and, if needed, maximize `window` for the monitor it is on.
/// Leaves the window alone when no monitor can be read.
pub fn fit_to_screen<R: Runtime>(window: &WebviewWindow<R>, desired: (f64, f64), minimum: (f64, f64)) {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let work = monitor.work_area();
    if work.size.width == 0 || work.size.height == 0 {
        return;
    }
    let fit = fit_window(
        desired,
        minimum,
        WorkArea {
            x: work.position.x,
            y: work.position.y,
            width: work.size.width,
            height: work.size.height,
            scale: monitor.scale_factor(),
        },
    );
    // The minimum first: otherwise the configured minimum clamps the new size.
    let _ = window.set_min_size(Some(LogicalSize::new(fit.min_width, fit.min_height)));
    let _ = window.set_size(LogicalSize::new(fit.width, fit.height));
    let _ = window.set_position(PhysicalPosition::new(fit.x, fit.y));
    if fit.maximize {
        let _ = window.maximize();
    }
}

#[cfg(test)]
#[path = "tests/window_fit.rs"]
mod tests;
