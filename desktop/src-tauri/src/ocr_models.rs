//! Optional, per-device OCR weights. Only an explicit Settings action may use the network.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

pub(crate) fn store() -> PathBuf {
    crate::state::desktop_runtime_dir().join("ocr-models/v3.10.0")
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pack {
    Small,
    Orientation,
}

struct Asset {
    name: &'static str,
    path: &'static str,
    size: u64,
    digest: &'static str,
}

impl Pack {
    fn dir(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Orientation => "orientation",
        }
    }
    fn files(self) -> &'static [Asset] {
        match self {
            Self::Small => &[
                Asset {
                    name: "det.onnx",
                    path: "onnx/PP-OCRv6/det/PP-OCRv6_det_small.onnx",
                    size: 9_929_594,
                    digest: "090f04abcd9d9a7498bc4ebf677e4cb9bdce1fe4197ddb7e529f1ef44e1ff94f",
                },
                Asset {
                    name: "rec.onnx",
                    path: "onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
                    size: 21_234_383,
                    digest: "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884",
                },
                Asset {
                    name: "dict.txt",
                    path: "paddle/PP-OCRv6/rec/PP-OCRv6_rec_small/ppocrv6_dict.txt",
                    size: 74_947,
                    digest: "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
                },
            ],
            Self::Orientation => &[Asset {
                name: "cls.onnx",
                path: "onnx/PP-OCRv5/cls/ch_PP-LCNet_x0_25_textline_ori_cls_mobile.onnx",
                size: 1_018_508,
                digest: "54379ae5174d026780215fc748a7f31910dee36818e63d49e17dc598ecc82df7",
            }],
        }
    }
}

#[derive(Serialize)]
pub struct ModelState {
    installed: bool,
    enabled: bool,
}
#[derive(Serialize)]
pub struct Status {
    bundled: bool,
    small: ModelState,
    orientation: ModelState,
}

fn valid(asset: &Asset, bytes: &[u8]) -> bool {
    bytes.len() as u64 == asset.size && format!("{:x}", Sha256::digest(bytes)) == asset.digest
}

fn state(root: &Path, pack: Pack) -> ModelState {
    let dir = root.join(pack.dir());
    let installed = pack.files().iter().all(|file| {
        fs::metadata(dir.join(file.name)).is_ok_and(|m| m.is_file() && m.len() == file.size)
    });
    ModelState {
        installed,
        enabled: installed && dir.join("enabled").is_file(),
    }
}

fn status() -> Status {
    let root = store();
    Status {
        bundled: runtime::pdf_render::bundled_ocr_available(),
        small: state(&root, Pack::Small),
        orientation: state(&root, Pack::Orientation),
    }
}

#[tauri::command]
pub fn ocr_models_status() -> Status {
    status()
}

fn download(file: &Asset) -> Result<Vec<u8>, String> {
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .user_agent(concat!("SomniQ-Studio/", env!("CARGO_PKG_VERSION")))
        .referer(false)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(150))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(format!(
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/{}",
            file.path
        ))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| format!("{}: {}", file.name, e.without_url()))?;
    let mut bytes = Vec::new();
    response
        .take(file.size + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn update(
    root: &Path,
    pack: Pack,
    enabled: bool,
    allow_download: bool,
    fetch: impl Fn(&Asset) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let dir = root.join(pack.dir());
    let marker = dir.join("enabled");
    if !enabled {
        return match fs::remove_file(marker) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut pending = Vec::new();
    for file in pack.files() {
        let dest = dir.join(file.name);
        if fs::metadata(&dest).is_ok_and(|m| m.len() == file.size)
            && fs::read(&dest).is_ok_and(|b| valid(file, &b))
        {
            continue;
        }
        if !allow_download {
            return Err("OCR model missing or damaged; download again".into());
        }
        let bytes = fetch(file)?;
        if !valid(file, &bytes) {
            return Err(format!("OCR model integrity check failed: {}", file.name));
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes)
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        pending.push((dest, tmp));
    }
    // A missing file in an already enabled pack may leave a stale marker.
    // Remove it before publishing any replacement, not before a successful fetch.
    if !pending.is_empty() && marker.is_file() {
        fs::remove_file(&marker).map_err(|e| e.to_string())?;
    }
    // An interrupted fetch never activates a partially downloaded model.
    for (dest, temp) in pending {
        temp.persist(dest).map_err(|e| e.to_string())?;
    }
    fs::write(marker, b"1").map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ocr_model_set(
    pack: Pack,
    enabled: bool,
    allow_download: bool,
) -> Result<Status, String> {
    static BUSY: Mutex<()> = Mutex::new(());
    crate::blocking::off_main_thread(move || {
        let _guard = BUSY
            .try_lock()
            .map_err(|_| "An OCR model update is already running")?;
        if !runtime::pdf_render::bundled_ocr_available() {
            return Err("The bundled OCR reader is unavailable".into());
        }
        update(&store(), pack, enabled, allow_download, download)?;
        Ok(status())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_toggles_never_fetch_and_corruption_is_not_activated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for pack in [Pack::Small, Pack::Orientation] {
            assert!(!state(root, pack).installed);
            update(root, pack, false, true, |_| {
                panic!("disable must not download")
            })
            .unwrap();
            assert!(update(root, pack, true, false, |_| panic!("missing consent")).is_err());
            let error =
                update(root, pack, true, true, |f| Ok(vec![0; f.size as usize])).unwrap_err();
            assert!(error.contains("integrity"));
            assert!(!state(root, pack).enabled);
            assert!(!state(root, pack).installed);
        }
    }

    #[test]
    #[ignore = "downloads optional models to a temporary directory; requires npm run build:ocr"]
    fn download_and_load_optional_models() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for pack in [Pack::Small, Pack::Orientation] {
            update(root, pack, true, true, download).unwrap();
            assert!(state(root, pack).enabled);
            update(root, pack, false, false, |_| panic!("unexpected download")).unwrap();
            assert!(state(root, pack).installed && !state(root, pack).enabled);
            update(root, pack, true, false, |_| panic!("unexpected download")).unwrap();
            assert!(state(root, pack).enabled);
        }
        let reader = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/ocr")
            .join(if cfg!(windows) {
                "somniq-ocr.exe"
            } else {
                "somniq-ocr"
            });
        let dir = root.join("small");
        fs::copy(root.join("orientation/cls.onnx"), dir.join("cls.onnx")).unwrap();
        let input = std::env::var_os("SOMNIQ_TEST_OCR_PPM");
        if let Some(image) = &input {
            fs::copy(image, dir.join("input.ppm")).unwrap();
        } else {
            let mut ppm = b"P6\n128 64\n255\n".to_vec();
            ppm.extend_from_slice(&[255; 128 * 64 * 3]);
            fs::write(dir.join("input.ppm"), ppm).unwrap();
        }
        let out = std::process::Command::new(reader)
            .current_dir(dir)
            .arg("--orientation")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        if input.is_some() {
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(
                text.contains("中文办公文档") && text.contains("12345.67"),
                "{text}"
            );
        }
    }
}
