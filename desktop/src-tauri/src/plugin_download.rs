//! Download a reviewed desktop package without granting a website or a plugin
//! access to installation. The normal import flow owns preview, digest checks,
//! installation (disabled) and approval. No account or project data is sent.
use std::io::{Cursor, Read};
use std::sync::Mutex;
use std::time::Duration;

use runtime::plugins::PluginImportPreview;
use sha2::{Digest, Sha256};
use tauri::State;
use tempfile::TempDir;

use crate::blocking::off_main_thread;
use crate::plugins::bound_store;
use crate::projects::{current_project_path, ProjectState};

// Pinned to the reviewed v0.5.2 release, not to metadata fetched from the site.
const JOURNAL_URL: &str = "https://ensuanx.com/plugins/journal-advisor-0.9.0.zip";
const JOURNAL_SHA256: &str = "64ee3da40bd6d4ead0c4d436cd828c32a2bfe3f6df397016c3bed96a41304f75";
const MAX_BYTES: u64 = 8192;

// The import dialog needs a real source until Install. Retain at most one
// uninstalled download, outside every project, until replacement or app exit.
#[derive(Default)]
pub struct DownloadPreview(Mutex<Option<TempDir>>);

fn unpack_journal(bytes: &[u8]) -> Result<TempDir, String> {
    let invalid = || {
        runtime::tr!(
            "选刊助手插件校验失败",
            "Journal Advisor verification failed",
            "No se pudo verificar el buscador de revistas"
        )
        .to_string()
    };
    if bytes.len() as u64 > MAX_BYTES || format!("{:x}", Sha256::digest(bytes)) != JOURNAL_SHA256 {
        return Err(invalid());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    if archive.len() != 2 {
        return Err(invalid());
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    // Never use a path supplied by the ZIP. No commands, code, or data files.
    for name in ["package.json", "ui.json"] {
        let file = archive.by_name(name).map_err(|_| invalid())?;
        let mut data = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut data)
            .map_err(|_| invalid())?;
        if data.len() as u64 > MAX_BYTES {
            return Err(invalid());
        }
        std::fs::write(dir.path().join(name), data).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn download_journal() -> Result<TempDir, String> {
    let failed = || {
        runtime::tr!(
            "选刊助手插件下载失败，请检查网络后重试。",
            "Journal Advisor download failed. Check your connection and try again.",
            "No se pudo descargar el plugin. Comprueba la conexión e inténtalo de nuevo."
        )
        .to_string()
    };
    let response = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| failed())?
        .get(JOURNAL_URL)
        .send()
        .map_err(|_| failed())?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(failed());
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failed())?;
    unpack_journal(&bytes)
}

#[tauri::command]
pub async fn plugins_download_journal(
    projects: State<'_, ProjectState>,
    download: State<'_, DownloadPreview>,
    project_path: String,
) -> Result<PluginImportPreview, String> {
    let store = bound_store(&current_project_path(&projects)?, &project_path)?;
    let (dir, preview) = off_main_thread(move || {
        let dir = download_journal()?;
        let preview = store.preview_import(dir.path())?;
        Ok((dir, preview))
    })
    .await?;
    bound_store(&current_project_path(&projects)?, &project_path)?;
    *download.0.lock().map_err(|e| e.to_string())? = Some(dir);
    Ok(preview)
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::plugins::PluginStore;

    #[test]
    fn rejects_untrusted_and_oversized_downloads() {
        assert!(unpack_journal(b"not the approved package").is_err());
        assert!(unpack_journal(&vec![0; MAX_BYTES as usize + 1]).is_err());
    }

    #[test]
    #[ignore = "explicit release check: downloads the public manifest ZIP only"]
    fn published_journal_previews_before_installation() {
        let package = download_journal().unwrap();
        let project = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let store = PluginStore::with_user_root(project.path(), user.path());
        let preview = store.preview_import(package.path()).unwrap().package;
        assert_eq!(preview.name, "@local/journal-advisor");
        assert_eq!(preview.version, "0.9.0");
        assert!(preview.can_enable);
        assert!(store.list().unwrap().is_empty());
        let installed = store.install(&preview.source, &preview.digest).unwrap();
        assert!(!installed.enabled);
    }
}
