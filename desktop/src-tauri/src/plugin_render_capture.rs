//! The webview's DevTools protocol, for the plugin page preview: read the
//! render view's report and take the screenshot. WebView2 only for now.

use std::time::Duration;

use serde_json::Value;

const CALL_LIMIT: Duration = Duration::from_secs(15);

/// Call one DevTools protocol method on the window's webview and wait for its JSON answer.
#[cfg(target_os = "windows")]
pub fn cdp(window: &tauri::WebviewWindow, method: &str, params: &str) -> Result<String, String> {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::{HSTRING, PCWSTR};

    let (sender, receiver) = std::sync::mpsc::channel::<Result<String, String>>();
    let (method, params) = (method.to_string(), params.to_string());
    window
        .with_webview(move |webview| {
            let fail = sender.clone();
            let started = (|| -> windows::core::Result<()> {
                // SAFETY: called on the webview's own thread, where its controller lives.
                let core = unsafe { webview.controller().CoreWebView2()? };
                let reply = sender.clone();
                let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
                    let _ = reply.send(result.map(|()| json).map_err(|error| error.to_string()));
                    Ok(())
                }));
                let (method, params) = (HSTRING::from(method), HSTRING::from(params));
                // SAFETY: the strings outlive the call; the handler is reference counted.
                unsafe { core.CallDevToolsProtocolMethod(PCWSTR(method.as_ptr()), PCWSTR(params.as_ptr()), &handler) }
            })();
            if let Err(error) = started {
                let _ = fail.send(Err(error.to_string()));
            }
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(CALL_LIMIT)
        .map_err(|_| "the webview did not answer".to_string())?
}

#[cfg(not(target_os = "windows"))]
pub fn cdp(_window: &tauri::WebviewWindow, _method: &str, _params: &str) -> Result<String, String> {
    Err("drawing plugin pages for preview is only available on Windows for now".to_string())
}

/// Evaluate an expression in the render view and return its string value.
pub fn evaluate(window: &tauri::WebviewWindow, expression: &str) -> Result<String, String> {
    let params = serde_json::json!({ "expression": expression, "returnByValue": true });
    let answer: Value = serde_json::from_str(&cdp(window, "Runtime.evaluate", &params.to_string())?)
        .map_err(|error| error.to_string())?;
    answer
        .pointer("/result/value")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "no value".to_string())
}

/// The window's webview as a PNG, base64.
pub fn capture_png(window: &tauri::WebviewWindow) -> Result<String, String> {
    let params = serde_json::json!({ "format": "png", "fromSurface": true });
    let answer: Value = serde_json::from_str(&cdp(window, "Page.captureScreenshot", &params.to_string())?)
        .map_err(|error| error.to_string())?;
    answer
        .get("data")
        .and_then(Value::as_str)
        .filter(|data| !data.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "the webview drew nothing".to_string())
}
