//! User-initiated isolated website sessions. Never attach to a daily browser,
//! export cookies or accept model-provided URLs/scripts. Website actions run
//! separately in a WebView2 isolated world after scope checks.
use super::{sealed, vault::Site};
use tauri::{AppHandle, Manager, Url};

pub(super) fn new(name: &str, address: &str) -> Result<Site, String> {
    let name = name.trim();
    let url = Url::parse(address.trim()).map_err(|_| "Use a full HTTPS address")?;
    if name.is_empty()
        || name.chars().count() > 64
        || name.chars().any(char::is_control)
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port().is_some()
        || !url.domain().is_some_and(|d| {
            d.contains('.')
                && !d.ends_with(".localhost")
                && !d.ends_with(".local")
                && !d.ends_with(".tauri.localhost")
        })
    {
        return Err(
            "Use a name and a public HTTPS address without credentials, port, query or fragment"
                .into(),
        );
    }
    Ok(Site {
        id: sealed::id(),
        name: name.into(),
        url: url.to_string(),
    })
}

pub(super) fn label(site: &Site) -> String {
    format!("account-site-{}", site.id)
}

pub(super) fn open(app: &AppHandle, site: &Site, clear: bool) -> Result<(), String> {
    if !cfg!(target_os = "windows") {
        return Err("Isolated web profiles require Windows".into());
    }
    let label = label(site);
    if let Some(window) = app.get_webview_window(&label) {
        if clear {
            return Err("Close this website window before removing its local session".into());
        }
        return window
            .set_focus()
            .map_err(|_| "Cannot focus website window".into());
    }
    let url = Url::parse(&site.url).map_err(|_| "Invalid site")?;
    if clear
        && app
            .webview_windows()
            .keys()
            .any(|key| key.starts_with(&format!("{label}-tab-")))
    {
        return Err("Close this website's tabs first".into());
    }
    let window = build(app, site, label, url, clear)?;
    if clear {
        let result = window.clear_all_browsing_data();
        let closed = window.destroy();
        result
            .and(closed)
            .map_err(|_| "Unable to clear website data; please retry")?;
    }
    Ok(())
}

pub(super) fn open_tab(
    app: &AppHandle,
    site: &Site,
    url: Url,
) -> Result<tauri::WebviewWindow, String> {
    let label = format!("{}-tab-{}", label(site), sealed::id());
    build(app, site, label, url, false)
}

#[cfg(all(test, target_os = "windows"))]
pub(super) struct OfflineProfile(pub std::path::PathBuf);

fn build(
    app: &AppHandle,
    site: &Site,
    label: String,
    url: Url,
    clear: bool,
) -> Result<tauri::WebviewWindow, String> {
    if url.origin() != Url::parse(&site.url).map_err(|_| "Invalid site")?.origin() {
        return Err("Unexpected website origin".into());
    }
    let origin = url.origin();
    let title = format!("SomniQ · {} · {}", origin.ascii_serialization(), site.name);
    let dir = crate::state::config_dir()
        .join("site-profiles")
        .join(&site.id);
    let initial = if clear {
        Url::parse("about:blank").unwrap()
    } else {
        url
    };
    let builder =
        tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::External(initial))
            .title(title)
            .inner_size(1040., 760.)
            .visible(!clear)
            .data_directory(dir);
    #[cfg(all(test, target_os = "windows"))]
    let builder = match app.try_state::<OfflineProfile>() {
        Some(profile) => builder
            .visible(false)
            .data_directory(profile.0.clone())
            .use_https_scheme(true),
        None => builder,
    };
    let window = builder
        .on_navigation(move |target| {
            if clear {
                target.as_str() == "about:blank"
            } else {
                target.origin() == origin
                    && target.scheme() == "https"
                    && target.username().is_empty()
                    && target.password().is_none()
            }
        })
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .devtools(false)
        .build()
        .map_err(|_| "Cannot open isolated website")?;
    Ok(window)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault_site_targets_and_profiles() {
        for url in [
            "http://example.org",
            "file:///etc/test",
            "https://user:pass@example.org",
            "https://tauri.localhost/",
            "https://127.0.0.1",
            "https://example.org/?token=a",
            "https://example.org/#secret",
        ] {
            assert!(new("a", url).is_err(), "{url}");
        }
        let a = new("a", "https://example.org/login").unwrap();
        let b = new("b", &a.url).unwrap();
        assert_ne!(label(&a), label(&b));
    }
}
