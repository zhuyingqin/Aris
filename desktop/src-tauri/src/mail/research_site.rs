//! Shared isolated WebView2 document binding, legacy previews and PDF import.
//! The browser module projects visible data only after per-turn approval.
//! CDP stays inside the native host; no model script/selector/URL input.
#[path = "browser.rs"]
pub(super) mod browser;
use super::{
    sites,
    vault::{Site, PDF, STATUS},
};
use crate::{
    computer_tools::{self, ComputerToolContext},
    projects::ProjectState,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path, sync::Mutex};
use tauri::{Manager, Url, WebviewWindow};

pub(super) const DENIED: &str =
    "Website operation denied, stopped or expired. Do not retry without the user.";
const PAGE: &str = "No supported page. Ask the user to open the isolated website, sign in manually and show a visible manuscript table or an article with one direct same-origin PDF link.";
const CHANGED: &str =
    "The approved website or document changed. Stop and ask the user to check the page.";
const INVALID: &str = "No matching, verified PDF (direct same-origin PDF up to 12 MiB required). Ask the user to check the article or import it manually.";
const SAVE: &str = "Cannot safely add this PDF. Check the project library for a conflicting record or an incomplete import.";
const LIMIT: usize = 12 * 1024 * 1024;
type SafeResult<T> = Result<T, &'static str>;

#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Row {
    number: String,
    title: String,
    status: String,
    updated: String,
}
#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(untagged, deny_unknown_fields)]
enum Preview {
    Status {
        rows: Vec<Row>,
    },
    Article {
        title: String,
        #[serde(skip_serializing)]
        fingerprint: String,
    },
}
fn preview(value: Value, action: &str) -> SafeResult<Preview> {
    let snapshot: Preview = serde_json::from_value(value).map_err(|_| PAGE)?;
    let clean = |s: &str, max| {
        s.chars().count() <= max
            && !s.chars().any(char::is_control)
            && !s.contains("://")
            && !s.contains('@')
    };
    match &snapshot {
        Preview::Status { rows }
            if action == STATUS
                && (1..=10).contains(&rows.len())
                && rows.iter().all(|r| {
                    !r.status.is_empty()
                        && (!r.number.is_empty() || !r.title.is_empty())
                        && clean(&r.title, 260)
                        && clean(&r.number, 64)
                        && clean(&r.status, 90)
                        && clean(&r.updated, 40)
                }) =>
        {
            Ok(snapshot)
        }
        Preview::Article { title, fingerprint }
            if action == PDF
                && !title.is_empty()
                && clean(title, 260)
                && !fingerprint.is_empty()
                && fingerprint.len() <= 128 =>
        {
            Ok(snapshot)
        }
        _ => Err(PAGE),
    }
}

fn cdp(window: &WebviewWindow, method: &str, params: Value) -> SafeResult<Value> {
    let reply =
        crate::plugin_render_capture::cdp(window, method, &params.to_string()).map_err(|_| PAGE)?;
    serde_json::from_str(&reply).map_err(|_| PAGE)
}
#[derive(Clone, PartialEq, Debug)]
struct Document {
    frame: String,
    loader: String,
    url: Url,
}
fn document(frame: &Value, origin: &str) -> SafeResult<Document> {
    let field = |k: &str| frame[k].as_str().filter(|x| !x.is_empty()).ok_or(CHANGED);
    let url = Url::parse(field("url")?).map_err(|_| CHANGED)?;
    if url.scheme() != "https"
        || url.origin().ascii_serialization() != origin
        || !url.username().is_empty()
        || url.password().is_some()
        || frame.get("parentId").is_some()
        || frame.get("unreachableUrl").is_some()
    {
        return Err(CHANGED);
    }
    Ok(Document {
        frame: field("id")?.into(),
        loader: field("loaderId")?.into(),
        url,
    })
}
fn current(window: &WebviewWindow, origin: &str) -> SafeResult<Document> {
    let tree = cdp(window, "Page.getFrameTree", json!({}))?;
    document(&tree["frameTree"]["frame"], origin)
}
struct Page<'a> {
    window: &'a WebviewWindow,
    origin: String,
    doc: Document,
    world: u64,
}
impl<'a> Page<'a> {
    fn attach(window: &'a WebviewWindow, site: &Site) -> SafeResult<Self> {
        let origin = Url::parse(&site.url)
            .map_err(|_| PAGE)?
            .origin()
            .ascii_serialization();
        let doc = current(window, &origin)?;
        let world = cdp(
            window,
            "Page.createIsolatedWorld",
            json!({"frameId":doc.frame,"worldName":"SomniQResearch"}),
        )?["executionContextId"]
            .as_u64()
            .ok_or(PAGE)?;
        Ok(Self {
            window,
            origin,
            doc,
            world,
        })
    }
    fn verify(&self) -> SafeResult<()> {
        if current(self.window, &self.origin)? != self.doc {
            return Err(CHANGED);
        }
        Ok(())
    }
    fn evaluate(&self, action: &str, approved: Option<&str>) -> SafeResult<Value> {
        self.verify()?;
        let options = json!({"origin":self.origin,"action":if action==STATUS {"status"} else {"pdf"},"approved":approved,"limit":LIMIT});
        let expression = format!("({}\n)({options})", include_str!("research_page.js"));
        self.script(expression)
    }
    fn script(&self, expression: String) -> SafeResult<Value> {
        self.verify()?;
        let mut reply = cdp(
            self.window,
            "Runtime.evaluate",
            json!({
                "expression":expression,"contextId":self.world,"awaitPromise":true,"returnByValue":true,
                "silent":true,"userGesture":false
            }),
        )?;
        self.verify()?;
        if reply.get("exceptionDetails").is_some() {
            return Err(PAGE);
        }
        Ok(reply["result"]["value"].take())
    }
}

pub(super) fn run(
    context: &ComputerToolContext<'_>,
    site: &Site,
    project: &str,
    action: &str,
    active_window: Option<WebviewWindow>,
    valid: impl Fn() -> bool,
) -> Result<Value, String> {
    let window = active_window
        .or_else(|| context.app.get_webview_window(&sites::label(site)))
        .ok_or(PAGE)?;
    let projects = context.app.state::<ProjectState>();
    let base = crate::literature::project_base_for(&projects, Some(project)).map_err(|_| DENIED)?;
    if !valid() {
        return Err(DENIED.into());
    }
    let page = Page::attach(&window, site)?;
    let read = || preview(page.evaluate(action, None)?, action);
    let first = read()?;
    let card = json!({"origin":page.origin,"name":site.name,"project":base.file_name().and_then(|x| x.to_str()).unwrap_or(project),"preview":first});
    if !computer_tools::confirm_site(context, card, || {
        valid() && window.is_visible().unwrap_or(false)
    }) {
        return Err(DENIED.into());
    }
    if read()? != first {
        return Err(CHANGED.into());
    }
    let active = || {
        valid()
            && page.verify().is_ok()
            && crate::literature::project_base_for(&projects, Some(project))
                .is_ok_and(|p| p == base)
    };
    if !active() {
        return Err(DENIED.into());
    }
    match first {
        Preview::Status { rows } => Ok(
            json!({"untrustedWebsiteData":true,"scope":"visible table rows only (up to 10)","rows":rows}),
        ),
        Preview::Article { title, fingerprint } => {
            let result = page
                .evaluate(PDF, Some(&fingerprint))
                .map_err(|_| INVALID)?;
            let encoded = result["data"]
                .as_str()
                .filter(|s| s.len() <= LIMIT * 4 / 3)
                .ok_or(INVALID)?;
            let bytes = STANDARD.decode(encoded).map_err(|_| INVALID)?;
            if !active()
                || read()?
                    != (Preview::Article {
                        title: title.clone(),
                        fingerprint,
                    })
            {
                return Err(CHANGED.into());
            }
            import(&base, &title, &bytes, active).map_err(String::from)
        }
    }
}

// Do not start the general download fallback, shell, OCR or model indexing.
// Reuse the library's identity gate and canonical record writer, with a
// content-addressed, no-clobber destination rather than a page-supplied name.
fn import(base: &Path, title: &str, bytes: &[u8], active: impl Fn() -> bool) -> SafeResult<Value> {
    use tools::literature::{self, ExpectedPaperIdentity, PdfIdentityStatus};
    if bytes.len() > LIMIT
        || !bytes.starts_with(b"%PDF-")
        || !bytes.trim_ascii_end().ends_with(b"%%EOF")
    {
        return Err(INVALID);
    }
    let evidence = crate::playwright_pdf::pdf_identity_evidence(bytes).ok_or(INVALID)?;
    let mut expected = ExpectedPaperIdentity::default();
    expected.add_title(title);
    if literature::judge_pdf_identity(&expected, &evidence).status != PdfIdentityStatus::Verified {
        return Err(INVALID);
    }
    static IMPORT: Mutex<()> = Mutex::new(());
    let _lock = IMPORT.lock().map_err(|_| SAVE)?;
    if !active() {
        return Err(DENIED);
    }
    let mut dir = base.canonicalize().map_err(|_| SAVE)?;
    for name in [tools::layout::PROJECT_DATA_DIR, tools::layout::PAPERS_DIR] {
        dir.push(name);
        if !dir.exists() {
            std::fs::create_dir(&dir).map_err(|_| SAVE)?;
        }
        if dir.canonicalize().map_err(|_| SAVE)? != dir {
            return Err(SAVE);
        }
    }
    let name = format!("site-{:x}.pdf", Sha256::digest(bytes));
    let relative = format!(
        "{}/{}/{name}",
        tools::layout::PROJECT_DATA_DIR,
        tools::layout::PAPERS_DIR
    );
    let destination = dir.join(&name);
    let receipt = |duplicate: bool| json!({"imported":!duplicate,"alreadyInLibrary":duplicate,"titleVerified":true,"bytes":bytes.len()});
    if destination.exists() {
        if destination.canonicalize().map_err(|_| SAVE)? == destination
            && destination.metadata().map_err(|_| SAVE)?.len() == bytes.len() as u64
            && std::fs::read(&destination).map_err(|_| SAVE)? == bytes
            && literature::library_record_id_for_pdf_at(base, &relative)
                .map_err(|_| SAVE)?
                .is_some()
        {
            return Ok(receipt(true));
        }
        return Err(SAVE);
    }
    let library = literature::library_load_at(base).map_err(|_| SAVE)?;
    if library["papers"].as_array().is_some_and(|papers| {
        papers.iter().any(|paper| {
            paper["title"]
                .as_str()
                .is_some_and(|t| t.trim().to_lowercase() == title.to_lowercase())
        })
    }) {
        return Err(SAVE);
    }
    let mut staged = tempfile::NamedTempFile::new_in(&dir).map_err(|_| SAVE)?;
    staged.write_all(bytes).map_err(|_| SAVE)?;
    staged.as_file().sync_all().map_err(|_| SAVE)?;
    if !active() {
        return Err(DENIED);
    }
    staged.persist_noclobber(destination).map_err(|_| SAVE)?;
    literature::library_create_pdf_record_at(base, title, &relative, bytes.len() as u64, None)
        .map_err(|_| SAVE)?;
    Ok(receipt(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_is_bound_to_top_level_origin_and_loader() {
        let origin = "https://journal.example";
        let mut frame = json!({"url":"https://journal.example/me", "id":"frame", "loaderId":"a"});
        let frozen = document(&frame, origin).unwrap();
        frame["loaderId"] = json!("b");
        assert_ne!(document(&frame, origin).unwrap(), frozen);
        frame["parentId"] = json!("top");
        assert!(document(&frame, origin).is_err());
        frame.as_object_mut().unwrap().remove("parentId");
        for url in [
            "https://journal.example.attacker.invalid",
            "https://name:pass@journal.example",
            "https://journal.example:4321",
            "http://journal.example",
            "file:///test",
        ] {
            frame["url"] = json!(url);
            assert!(document(&frame, origin).is_err());
        }
    }
    #[test]
    fn snapshot_has_no_raw_html_urls_or_private_fingerprint() {
        let row = json!({"title":"Paper", "number":"123", "status":"Under review", "updated":""});
        assert!(preview(json!({"rows":[row.clone()]}), STATUS).is_ok());
        assert!(preview(json!({"rows":vec![row.clone();11]}), STATUS).is_err());
        assert!(preview(json!({"rows":[row], "html":"secret"}), STATUS).is_err());
        let article = json!({"title":"Paper", "fingerprint":"private"});
        assert!(preview(article.clone(), STATUS).is_err());
        assert_eq!(
            json!(preview(article, PDF).unwrap()),
            json!({"title":"Paper"})
        );
        assert!(preview(
            json!({"title":"https://example.org", "fingerprint":"private"}),
            PDF
        )
        .is_err());
    }
    #[test]
    fn website_pdf_gate_checks_identity_cancel_and_duplicate_before_import() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let title = "Open Access Fixture: Measuring Reviewer Agreement";
        let pdf = crate::playwright_pdf::tests::fixture_pdf(title, "10.5555/somniq.r0.0001", 2);
        for bad in [b"<html>login</html>".as_slice(), b"%PDF-1.5 invalid %%EOF"] {
            assert_eq!(import(base, title, bad, || true), Err(INVALID));
        }
        assert_eq!(
            import(
                base,
                "Completely different biomolecular spectroscopy paper",
                &pdf,
                || true
            ),
            Err(INVALID)
        );
        assert_eq!(import(base, title, &pdf, || false), Err(DENIED));
        assert!(!tools::layout::papers_dir_at(base).exists());
        let receipt = import(base, title, &pdf, || true).unwrap();
        assert_eq!(receipt["imported"], true);
        assert!(!receipt.to_string().contains(title));
        assert_eq!(
            import(base, title, &pdf, || true).unwrap()["alreadyInLibrary"],
            true
        );
        let records = tools::literature::library_pdf_records_at(base).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(
            std::fs::read(base.join(&records[0].relative_path)).unwrap(),
            pdf
        );
    }
}

// Requires an interactive Windows desktop. Run alone: tao allows one event
// loop per process. The fixture protocol serves both page and PDF from memory;
// no external site, user browser profile or real account is involved.
#[cfg(all(test, target_os = "windows"))]
#[test]
#[ignore = "start a hidden WebView2 with a temporary offline fixture profile"]
fn offline_website_webview2_smoke() {
    const TITLE: &str = "Open Access Fixture: Measuring Reviewer Agreement";
    const URL: &str = "https://researchfixture.localhost/article";
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    let app = tauri::Builder::default().any_thread()
        .register_uri_scheme_protocol("researchfixture", |_,request| {
            let (mime, body) = if request.uri().path() == "/article.pdf" {
                ("application/pdf", crate::playwright_pdf::tests::fixture_pdf(TITLE,"10.5555/somniq.r0.0001",2))
            } else {
                ("text/html; charset=utf-8",format!(r#"<!doctype html><title>Author</title>
                <table><tr><th>Manuscript ID</th><th>Current Status</th></tr><tr><td>MS-1</td><td>Under Review</td></tr></table>
                <h1>{TITLE}</h1><a href="/article.pdf">Download PDF</a>
                <a href="/next">Next</a><a href="/delete">Delete</a><form action="/search" method="get"><input name="q" type="search" value="private-field"></form>
                <div style="height:120vh"></div><p>Below fold</p>
                <script>window.fetch = () => {{throw Error('must run in isolated world')}};</script>"#).into_bytes())
            };
            tauri::http::Response::builder().header("Content-Type",mime).body(body).unwrap()
        })
        .setup(move |app| {
            app.manage(sites::OfflineProfile(base.join("profile")));
            let site=Site{id:"fixture".into(),name:"Fixture".into(),url:URL.into()};
            sites::open(app.handle(), &site, false)?;
            let window=app.get_webview_window(&sites::label(&site)).expect("fixture");
            let handle=app.handle().clone();
            std::thread::spawn(move || {
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut page=None;
                    for _ in 0..80 {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        if let Ok(p)=Page::attach(&window,&site) {
                            if let Ok(v)=p.evaluate(STATUS,None) {
                                if v["rows"][0]["status"] == "Under Review" { page=Some(p); break; }
                            }
                        }
                    }
                    let page=page.expect("WebView2 did not return the submission fixture");
                    let Preview::Article{title,fingerprint}=preview(page.evaluate(PDF,None).unwrap(),PDF).unwrap() else {panic!("no article")};
                    assert_eq!(title,TITLE);
                    let data=page.evaluate(PDF,Some(&fingerprint)).unwrap();
                    let pdf=STANDARD.decode(data["data"].as_str().expect("fixture PDF bytes")).unwrap();
                    assert_eq!(import(&base,&title,&pdf,||true).unwrap()["imported"],true);
                    browser::smoke(&page,&site);
                }));
                let _=tx.send(result.is_ok());
                handle.exit(0);
            });
            Ok(())
        }).build(crate::app_context()).unwrap();
    app.run_return(|_, _| {});
    assert!(rx.recv().unwrap());
}
