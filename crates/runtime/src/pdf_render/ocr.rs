//! Optional, local-only engines shared by chat, the literature library and embedded pictures.
use super::*;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};

#[cfg(windows)]
fn system_ocr(image: &Path, cancel: &dyn Fn() -> bool) -> io::Result<String> {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
[Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime] | Out-Null
[Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime] | Out-Null
[Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType = WindowsRuntime] | Out-Null
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
  $_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1
})[0]
function Await($operation, $type) {
  $task = $asTask.MakeGenericMethod($type).Invoke($null, @($operation))
  $task.Wait()
  $task.Result
}
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($env:ARIS_OCR_IMAGE)) ([Windows.Storage.StorageFile])
$stream = Await ($file.OpenReadAsync()) ([Windows.Storage.Streams.IRandomAccessStreamWithContentType])
$decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
$bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
if ($null -eq $engine) { throw 'Windows OCR language pack is unavailable' }
$result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
($result.Lines | ForEach-Object { $_.Text }) -join "`n"
"#;
    let bytes = run_renderer(
        crate::hidden_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .env("ARIS_OCR_IMAGE", image),
        "Windows OCR",
        cancel,
    )?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

#[cfg(target_os = "macos")]
fn system_ocr(image: &Path, cancel: &dyn Fn() -> bool) -> io::Result<String> {
    // JavaScript for Automation bridges the installed frameworks, no Swift toolchain on clients.
    const SCRIPT: &str = r#"
ObjC.import('Vision');
function run(args) {
    const handler = $.VNImageRequestHandler.alloc.initWithURLOptions($.NSURL.fileURLWithPath(args[0]), $({}));
    const request = $.VNRecognizeTextRequest.alloc.init;
    request.recognitionLevel = 0;
    if (request.respondsToSelector('setAutomaticallyDetectsLanguage:')) request.automaticallyDetectsLanguage = true;
    const err = Ref();
    if (!handler.performRequestsError($([request]),err)) throw Error(ObjC.unwrap(err[0].localizedDescription));
    const lines=[];
    for (let i=0;i<request.results.count;i++) {
        const top=request.results.objectAtIndex(i).topCandidates(1);
        if (top.count) lines.push(ObjC.unwrap(top.firstObject.string));
    }
    return lines.join('\n');
}"#;
    let bytes = run_renderer(
        crate::hidden_command("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", SCRIPT])
            .arg(image),
        "Apple Vision",
        cancel,
    )?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

#[cfg(target_os = "macos")]
pub(super) fn render_mac(
    path: &Path,
    pages: &[usize],
    dpi: u32,
    dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> io::Result<RenderResult> {
    const SCRIPT: &str = r#"
ObjC.import('AppKit'); ObjC.import('PDFKit');
function run(args){
    const doc=$.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(args[0]));
    if (!doc.pageCount || doc.isLocked) throw Error('Unreadable or locked PDF');
    const scale=Number(args[2])/72;
    for (const n of args.slice(3)) {
        if (+n>doc.pageCount) continue;
        const page=doc.pageAtIndex(+n-1), size=page.boundsForBox(1).size;
        const w=Math.ceil(size.width*scale), h=Math.ceil(size.height*scale);
        if (w*h>32000000) throw Error('Page too large');
        const thumb=page.thumbnailOfSizeForBox(Math.abs(page.rotation)%180 ? $.NSMakeSize(h,w) : $.NSMakeSize(w,h),1);
        const rep=$.NSBitmapImageRep.imageRepWithData(thumb.TIFFRepresentation);
        const png=rep.representationUsingTypeProperties(4,$({}));
        if(!png.writeToFileAtomically(args[1]+'/page-'+n+'.png',true)) throw Error('Could not save page');
    }
    return String(doc.pageCount);
}"#;
    let stdout = run_renderer(
        crate::hidden_command("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", SCRIPT])
            .arg(path)
            .arg(dir)
            .arg(dpi.to_string())
            .args(pages.iter().map(usize::to_string)),
        "PDFKit",
        cancel,
    )?;
    let count = String::from_utf8_lossy(&stdout)
        .trim()
        .parse::<usize>()
        .map_err(io::Error::other)?;
    let mut rendered = Vec::new();
    for &number in pages.iter().filter(|&&n| n <= count) {
        let image = dir.join(format!("page-{number}.png"));
        if !image.is_file() {
            return Err(io::Error::other("PDFKit did not render the requested page"));
        }
        rendered.push(RenderedPage {
            number,
            image,
            ocr_text: None,
        });
    }
    Ok(RenderResult {
        renderer: "PDFKit".into(),
        page_count: Some(count),
        pages: rendered,
        ocr_engine: None,
        warnings: vec![],
    })
}

// The optional CLI and matching weights are explicitly provisioned by the user. Do not
// select the automatic model-download mode, search the workspace or load arbitrary scripts.
fn oar_paths() -> Option<(PathBuf, PathBuf)> {
    let cli = PathBuf::from(std::env::var_os("SOMNIQ_OAR_OCR")?);
    let dir = PathBuf::from(std::env::var_os("SOMNIQ_OAR_MODELS")?);
    (cli.is_absolute()
        && cli.is_file()
        && dir.is_absolute()
        && ["det.onnx", "rec.onnx", "dict.txt"]
            .iter()
            .all(|f| dir.join(f).is_file()))
    .then_some((cli, dir))
}

pub(super) fn has_custom_engine() -> bool {
    super::rapid::bundled_ocr_available() || oar_paths().is_some()
}

#[derive(Clone, Debug, Default)]
pub(super) struct Recognition {
    pub text: String,
    pub boxes: Vec<OcrBox>,
}
impl From<String> for Recognition {
    fn from(text: String) -> Self {
        Self {
            text,
            boxes: vec![],
        }
    }
}

pub(super) type Reading = (&'static str, Recognition);

fn recognize(
    image: &Path,
    cancel: &dyn Fn() -> bool,
    already_tried: Option<&str>,
) -> io::Result<Reading> {
    check_cancel(cancel)?;
    let mut errors = Vec::new();
    if let Some((cli, dir)) = oar_paths() {
        let result = run_renderer(
            crate::hidden_command(cli)
                .args(["ocr", "--det"])
                .arg(dir.join("det.onnx"))
                .arg("--rec")
                .arg(dir.join("rec.onnx"))
                .arg("--dict")
                .arg(dir.join("dict.txt"))
                .args(["--format", "text"])
                .arg(image),
            "OAR-OCR",
            cancel,
        );
        match result {
            Ok(out) if !out.is_empty() => {
                return Ok((
                    "OAR-OCR",
                    String::from_utf8_lossy(&out).trim().to_owned().into(),
                ))
            }
            Ok(_) => (),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => return Err(err),
            Err(err) => errors.push(err.to_string()),
        }
    }
    if let Some(engine) = super::rapid::selected() {
        let tiny = engine.tiny();
        let fallback = (engine.name() != tiny.name()).then_some(tiny);
        for reader in std::iter::once(engine).chain(fallback) {
            if already_tried == Some(reader.name()) {
                continue;
            }
            match reader.read(image, cancel) {
                Ok(text) if !text.text.is_empty() => return Ok((reader.name(), text)),
                Ok(_) => (),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => return Err(err),
                Err(err) => errors.push(err.to_string()),
            }
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    match system_ocr(image, cancel) {
        Ok(text) => {
            return Ok((
                if cfg!(windows) {
                    "Windows OCR"
                } else {
                    "Apple Vision"
                },
                text.into(),
            ))
        }
        Err(err) if err.kind() == io::ErrorKind::Interrupted => return Err(err),
        Err(err) => errors.push(err.to_string()),
    }
    match tesseract_ocr(image, cancel) {
        Ok(text) => Ok(("Tesseract", text.into())),
        Err(err) if err.kind() == io::ErrorKind::Interrupted => Err(err),
        Err(err) => {
            errors.push(err.to_string());
            Err(io::Error::other(errors.join("; ")))
        }
    }
}

// Bounded content cache: no paths, images or OCR files persisted; edited images miss automatically.
static CACHE: Mutex<VecDeque<(String, Reading)>> = Mutex::new(VecDeque::new());

fn cache_key(image: &Path, requested: Option<&str>) -> io::Result<String> {
    Ok(format!(
        "{requested:?}:{}",
        crate::file_ops::content_revision(&std::fs::read(image)?)
    ))
}

fn lookup(key: &str) -> Option<Reading> {
    let cache = CACHE.lock().ok()?;
    cache
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, reading)| reading.clone())
}

fn remember(key: String, reading: &Reading) {
    let text = &reading.1;
    if !text.text.is_empty() && text.text.len() <= 32768 && text.boxes.len() <= 1000 {
        if let Ok(mut cache) = CACHE.lock() {
            if cache.len() >= 32 {
                cache.pop_front();
            }
            cache.push_back((key, reading.clone()));
        }
    }
}

fn cached(image: &Path, cancel: &dyn Fn() -> bool) -> io::Result<Reading> {
    check_cancel(cancel)?;
    if oar_paths().is_some() || std::fs::metadata(image)?.len() > MAX_PAGE_IMAGE_BYTES as u64 {
        return recognize(image, cancel, None);
    }
    let requested = super::rapid::selected().map(|engine| engine.name());
    let key = cache_key(image, requested)?;
    if let Some(hit) = lookup(&key) {
        return Ok(hit);
    }
    let reading = recognize(image, cancel, None)?;
    if requested.is_none_or(|name| name == reading.0) {
        remember(key, &reading);
    }
    Ok(reading)
}

// Only stage uncached full pages. Single misses and duplicate images can use
// the ordinary per-page path, which shares the same content cache.
pub(super) fn recognize_bundled_batch(
    pages: &[RenderedPage],
    cancel: &dyn Fn() -> bool,
) -> io::Result<BTreeMap<usize, Reading>> {
    let mut ready = BTreeMap::new();
    if pages.len() < 2 || oar_paths().is_some() {
        return Ok(ready);
    }
    let Some(engine) = super::rapid::selected() else {
        return Ok(ready);
    };
    let mut pending = Vec::new();
    for page in pages {
        check_cancel(cancel)?;
        if page.ocr_text.is_some()
            || std::fs::metadata(&page.image)?.len() > MAX_PAGE_IMAGE_BYTES as u64
        {
            continue;
        }
        let key = cache_key(&page.image, Some(engine.name()))?;
        if let Some(hit) = lookup(&key) {
            ready.insert(page.number, hit);
        } else if !pending.iter().any(|(_, k)| k == &key) {
            pending.push((page, key));
        }
    }
    if pending.len() > 1 {
        let paths = pending
            .iter()
            .map(|(page, _)| page.image.as_path())
            .collect::<Vec<_>>();
        let results = engine.read_many(&paths, cancel)?;
        for ((page, key), result) in pending.into_iter().zip(results) {
            let reading = (engine.name(), result);
            remember(key, &reading);
            ready.insert(page.number, reading);
        }
    }
    Ok(ready)
}

pub(super) fn recognize_or_warn(
    image: &Path,
    prefetched: Option<Reading>,
    number: usize,
    cancel: &dyn Fn() -> bool,
    engine: &mut Option<String>,
    boxes: &mut Vec<OcrBox>,
    warnings: &mut Vec<String>,
) -> io::Result<Option<String>> {
    let reading = match prefetched {
        // An empty page still gets the normal fallback engines, but do not
        // launch the same model twice for it.
        Some((name, result)) if result.text.is_empty() => recognize(image, cancel, Some(name)),
        Some(hit) => Ok(hit),
        None => cached(image, cancel),
    };
    match reading {
        Ok((name, text)) => {
            if engine.as_deref().is_some_and(|current| current != name) {
                *engine = Some("mixed local engines".into());
            } else {
                *engine = Some(name.to_owned());
            }
            *boxes = text.boxes;
            let uncertain = boxes.iter().filter(|b| b.confidence_milli < 800).count();
            if uncertain > 0 {
                warnings.push(format!("Image {number}: {uncertain} OCR lines below 0.80 confidence; verify against image."));
            }
            Ok(Some(collapse_cjk_spaces(&text.text)))
        }
        Err(err) if err.kind() == io::ErrorKind::Interrupted => Err(err),
        Err(err) => {
            warnings.push(format!("OCR for image {number} unavailable: {err}"));
            Ok(None)
        }
    }
}

/// For trusted local snapshots supplied by the desktop literature importer.
pub fn ocr_image_file(image: &Path, cancel: &dyn Fn() -> bool) -> io::Result<String> {
    cached(image, cancel).map(|(_, text)| collapse_cjk_spaces(&text.text))
}

pub fn ocr_pdf_page(path: &Path, page: usize, cancel: &dyn Fn() -> bool) -> io::Result<String> {
    check_cancel(cancel)?;
    ensure_pdf(path)?;
    let dir = tempfile::tempdir()?;
    let result = render_pages(path, &[page], 180, !has_custom_engine(), dir.path(), cancel)?;
    let rendered = result
        .pages
        .into_iter()
        .find(|p| p.number == page)
        .ok_or_else(|| invalid_input("missing PDF page"))?;
    match rendered.ocr_text {
        Some(text) => Ok(collapse_cjk_spaces(&text)),
        None => ocr_image_file(&rendered.image, cancel),
    }
}
