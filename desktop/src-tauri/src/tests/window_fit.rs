use super::*;

const DESIRED: (f64, f64) = (1440.0, 920.0);
const MINIMUM: (f64, f64) = (1024.0, 680.0);

fn area(width: u32, height: u32, scale: f64) -> WorkArea {
    WorkArea { x: 0, y: 0, width, height, scale }
}

#[test]
fn a_large_screen_keeps_the_configured_size_and_centers_it() {
    // 2560×1440 at 100 %, 48 px taskbar.
    let fit = fit_window(DESIRED, MINIMUM, area(2560, 1392, 1.0));
    assert_eq!((fit.width, fit.height), DESIRED);
    assert_eq!((fit.min_width, fit.min_height), MINIMUM);
    assert_eq!((fit.x, fit.y), (560, 236));
    assert!(!fit.maximize);
}

#[test]
fn a_1366x768_screen_at_125_percent_fits_inside_the_work_area() {
    // 1366×720 physical work area → about 1093×576 logical.
    let fit = fit_window(DESIRED, MINIMUM, area(1366, 720, 1.25));
    assert!(fit.maximize);
    assert!(fit.width * 1.25 <= 1366.0 && fit.height * 1.25 <= 720.0);
    // The minimum can never push the window past the screen again.
    assert!(fit.min_width <= fit.width && fit.min_height <= fit.height);
    assert!(fit.x >= 0 && fit.y >= 0);
}

#[test]
fn a_1080p_laptop_at_150_percent_opens_maximized() {
    // 1920×1032 physical work area → 1280×688 logical: 920 does not fit.
    let fit = fit_window(DESIRED, MINIMUM, area(1920, 1032, 1.5));
    assert!(fit.maximize);
    assert_eq!(fit.width, 1248.0);
    assert_eq!(fit.height, 656.0);
    assert_eq!(fit.min_height, 656.0);
}

#[test]
fn a_secondary_monitor_offset_is_kept() {
    let fit = fit_window(DESIRED, MINIMUM, WorkArea { x: -1920, y: 120, width: 1920, height: 1040, scale: 1.0 });
    assert!(!fit.maximize);
    assert_eq!((fit.x, fit.y), (-1920 + 240, 120 + 60));
}

#[test]
fn a_bad_scale_factor_is_treated_as_one() {
    let fit = fit_window(DESIRED, MINIMUM, area(2560, 1392, 0.0));
    assert_eq!((fit.width, fit.height), DESIRED);
}
