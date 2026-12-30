//! The read and approval boundaries shared by the desktop and local CLI.
use super::*;
use runtime::LiteratureStore;

fn snapshot(store: &LiteratureStore, base: &Path) -> Result<Value, String> {
    if !store.has_legacy_library_bootstrap()? && existing_library_path_at(base).exists() {
        return Err("Open the Literature page once to migrate this legacy library first".into());
    }
    current_library_projection(store)
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn summary(paper: &Value) -> Value {
    json!({"id":paper["id"],"title":paper["title"],"year":paper["year"],"doi":paper["doi"],
        "pdfPath": paper["pdf"]["path"],"citationKey":paper["citationKey"],"tags":paper["tags"],
        "collectionIds":paper["collectionIds"],"stage":paper["stage"],"starred":paper["starred"],"unread":paper["unread"],"rating":paper["rating"]})
}

fn page<T: Serialize>(items: &[T], offset: usize, limit: usize) -> Value {
    let start = offset.min(items.len());
    let end = (start + limit).min(items.len());
    json!({"total":items.len(),"items":&items[start..end],"nextOffset":(end<items.len()).then_some(end)})
}

#[derive(Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Filter {
    query: Option<String>,
    year_from: Option<u64>,
    year_to: Option<u64>,
    has_pdf: Option<bool>,
    has_doi: Option<bool>,
    tag: Option<String>,
    collection_id: Option<String>,
    search_id: Option<String>,
    source: Option<String>,
    stage: Option<String>,
    starred: Option<bool>,
    unread: Option<bool>,
}

fn present(v: &Value) -> bool {
    v.as_str().is_some_and(|v| !v.trim().is_empty())
}
impl Filter {
    fn matches(&self, p: &Value) -> bool {
        let year = p["year"].as_u64();
        self.year_from
            .is_none_or(|from| year.is_some_and(|y| y >= from))
            && self.year_to.is_none_or(|to| year.is_some_and(|y| y <= to))
            && self.has_pdf.is_none_or(|b| present(&p["pdf"]["path"]) == b)
            && self.has_doi.is_none_or(|b| present(&p["doi"]) == b)
            && self.starred.is_none_or(|b| p["starred"] == b)
            && self.unread.is_none_or(|b| p["unread"] == b)
            && self.source.as_ref().is_none_or(|v| p["source"] == *v)
            && self.stage.as_ref().is_none_or(|v| p["stage"] == *v)
            && [
                (&self.tag, "tags"),
                (&self.collection_id, "collectionIds"),
                (&self.search_id, "searchIds"),
            ]
            .iter()
            .all(|(v, k)| {
                v.as_ref()
                    .is_none_or(|x| array(&p[*k]).iter().any(|y| y == x))
            })
            && self.query.as_ref().is_none_or(|q| {
                let q = q.to_lowercase();
                [
                    "title",
                    "doi",
                    "venue",
                    "citationKey",
                    "arxivId",
                    "abstract",
                    "authors",
                ]
                .iter()
                .any(|k| p[*k].to_string().to_lowercase().contains(&q))
            })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryQuery {
    action: String,
    #[serde(default)]
    filter: Filter,
    #[serde(default)]
    trash: bool,
    #[serde(default)]
    item_ids: Vec<String>,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
    format: Option<String>,
}

fn ids(raw: &[String]) -> Result<BTreeSet<&str>, String> {
    if !(1..=100).contains(&raw.len()) || raw.iter().any(|s| s.trim().is_empty()) {
        return Err("provide 1–100 non-empty itemIds".into());
    }
    Ok(raw.iter().map(|s| s.trim()).collect())
}

fn select<'a>(library: &'a Value, trash: bool, raw: &[String]) -> Result<Vec<&'a Value>, String> {
    let key = if trash { "trash" } else { "papers" };
    let mut remaining = ids(raw)?;
    let items = array(&library[key])
        .iter()
        .filter(|p| p["id"].as_str().is_some_and(|id| remaining.remove(id)))
        .collect();
    if !remaining.is_empty() {
        return Err(format!(
            "IDs not in {key}: {remaining:?}; batch not applied"
        ));
    }
    Ok(items)
}

pub fn query_library_at(base: &Path, q: LibraryQuery) -> Result<Value, String> {
    let store = runtime::literature::read_literature_store_at(base)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 100);
    let offset = q.offset;
    if !store.has_legacy_library_bootstrap()? && existing_library_path_at(base).exists() {
        return Err("Open the Literature page once to migrate this legacy library first".into());
    }
    // Plain browsing and exact lookups should not deserialize every paper,
    // note and attachment in a large project for each page.
    if q.action == "get"
        || (matches!(q.action.as_str(), "list" | "count") && q.filter == Filter::default())
    {
        let hidden = store.hidden_paper_ids()?;
        let mut selected: Vec<_> = if q.action == "get" {
            ids(&q.item_ids)?.into_iter().map(str::to_owned).collect()
        } else {
            store.canonical_record_ids()?
        };
        selected.retain(|id| hidden.contains(id) == q.trash);
        let total = selected.len();
        if q.action == "count" {
            return Ok(json!({"total":total}));
        }
        if q.action == "list" {
            selected = selected.into_iter().skip(offset).take(limit).collect();
        }
        let records = store.load_canonical_records(&selected)?;
        let runs = if q.action == "get" {
            store.list_search_runs(None)?
        } else {
            vec![]
        };
        let projected = project_legacy_library(&store, &json!({}), &records, &runs)?;
        if q.action == "get" {
            return Ok(json!({"items":select(&projected,q.trash,&q.item_ids)?}));
        }
        let items: Vec<_> = array(&projected[if q.trash { "trash" } else { "papers" }])
            .iter()
            .map(summary)
            .collect();
        let next = offset.saturating_add(items.len());
        return Ok(json!({"total":total,"items":items,"nextOffset":(next<total).then_some(next)}));
    }
    if q.action == "history" {
        return Ok(json!({"items":store.recent_library_changes(offset)?}));
    }
    if q.action == "duplicates" {
        return Ok(page(&store.duplicate_candidates()?, offset, limit));
    }
    let library = snapshot(&store, base)?;
    match q.action.as_str() {
        "collections" | "searches" => Ok(page(array(&library[&q.action]), offset, limit)),
        "export" => {
            select(&library, false, &q.item_ids)?;
            let input = LiteratureBibliographyExportInput {
                format: q.format.ok_or("specify export format")?,
                record_ids: q.item_ids,
            };
            if normalize_bibliography_export_format(&input.format)? == "zotero-json" {
                return Err("Use desktop for Zotero exports".into());
            }
            serde_json::to_value(export_projection(base, &library, &input)?)
                .map_err(|e| e.to_string())
        }
        "health" => health(base, &store, &library, offset, limit),
        "citations" => citation_report(base, &library),
        "list" | "count" | "aggregate" => {
            if q.filter
                .year_from
                .zip(q.filter.year_to)
                .is_some_and(|(a, b)| a > b)
            {
                return Err("invalid year range".into());
            }
            let papers = array(&library[if q.trash { "trash" } else { "papers" }]);
            let mut total = 0;
            let mut items = Vec::new();
            let mut stats = json!({});
            for p in papers.iter().filter(|p| q.filter.matches(p)) {
                if q.action == "list" && total >= offset && items.len() < limit {
                    items.push(summary(p));
                }
                if q.action == "aggregate" {
                    for k in ["stage", "source", "year"] {
                        let key = p[k]
                            .as_str()
                            .map_or_else(|| p[k].to_string(), str::to_owned);
                        stats[k][&key] = json!(stats[k][&key].as_u64().unwrap_or(0) + 1);
                    }
                }
                total += 1;
            }
            let next = offset.saturating_add(items.len());
            Ok(
                json!({"total":total,"items":items,"groups":stats,"nextOffset":(q.action=="list" && next<total).then_some(next)}),
            )
        }
        _ => Err("unknown library query".into()),
    }
}

fn health(
    base: &Path,
    store: &LiteratureStore,
    library: &Value,
    offset: usize,
    limit: usize,
) -> Result<Value, String> {
    let papers = array(&library["papers"]);
    let mut issues = Vec::new();
    let mut counts = BTreeMap::new();
    let mut seen = BTreeMap::new();
    let indexed = crate::pdf_rag::indexed_documents_at(base)?;
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    for p in papers {
        let mut issue = |kind: &str| {
            *counts.entry(kind.to_string()).or_insert(0usize) += 1;
            issues.push(json!({"id":p["id"],"issue":kind}));
        };
        if !present(&p["doi"]) {
            issue("missingDoi");
        }
        if !present(&p["title"]) || array(&p["authors"]).is_empty() || p["year"].is_null() {
            issue("incompleteMetadata");
        }
        for (key, value) in [
            ("duplicateDoi", &p["doi"]),
            ("duplicateKey", &p["citationKey"]),
            ("sharedPdf", &p["pdf"]["path"]),
        ] {
            if let Some(v) = value.as_str().filter(|s| !s.is_empty()) {
                if seen.insert((key, v.to_lowercase()), &p["id"]).is_some() {
                    issue(key);
                }
            }
        }
        let Some(path) = p["pdf"]["path"].as_str().filter(|s| !s.is_empty()) else {
            issue("noPdf");
            continue;
        };
        let Ok(file) = base.join(path).canonicalize() else {
            issue("missingPdf");
            continue;
        };
        if !file.starts_with(&root)
            || !file.is_file()
            || !file
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
        {
            issue("invalidPdfPath");
            continue;
        }
        let mut signature = [0u8; 4];
        if std::fs::File::open(&file)
            .and_then(|mut file| file.read_exact(&mut signature))
            .is_err()
            || &signature != b"%PDF"
        {
            issue("invalidPdf");
        }
        if !indexed.contains(&(record_str(p, "id").to_owned(), path.replace('\\', "/"))) {
            issue("missingIndex");
        }
    }
    Ok(
        json!({"database":store.health()?,"active":papers.len(),"trash":array(&library["trash"]).len(),"duplicateCandidates":store.duplicate_candidates()?.len(),"counts":counts,"issues":page(&issues,offset,limit)}),
    )
}

// Conservative local citation check, not a TeX interpreter. Never follow links
// out of the project or treat a partial scan as a clean bill of health.
#[derive(Default)]
struct Citations {
    keys: BTreeSet<String>,
    bib: BTreeSet<String>,
    issues: Vec<Value>,
    deferred: Vec<(std::path::PathBuf, usize)>,
    referenced: BTreeSet<String>,
    has_tex: bool,
    files: usize,
    bytes: u64,
}
impl Citations {
    const DEFERRED: &'static [&'static str] = &[
        ".codex", ".history", "history", "archive", "backups", "build", "_build",
    ];
    fn issue(&mut self, base: &Path, path: &Path, reason: &str) {
        if self.issues.len() < 10 {
            self.issues.push(json!({"path":path.strip_prefix(base).unwrap_or(path).display().to_string(),"reason":reason}));
        }
    }
    fn skipped(&self, base: &Path) -> Vec<String> {
        self.deferred
            .iter()
            .take(20)
            .map(|(p, _)| p.strip_prefix(base).unwrap_or(p).display().to_string())
            .collect()
    }
    fn scan(&mut self, base: &Path) {
        self.walk(base, base, 0);
        // Preserve full coverage if the only manuscript lives under a deferred directory.
        let fallback = !self.has_tex;
        while let Some(i) = self.deferred.iter().position(|(p, _)| {
            fallback
                || self.referenced.contains(
                    &p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .to_ascii_lowercase(),
                )
        }) {
            let (dir, depth) = self.deferred.swap_remove(i);
            self.walk(base, &dir, depth);
        }
    }
    fn walk(&mut self, base: &Path, dir: &Path, depth: usize) {
        if depth > 12 {
            self.issue(base, dir, "depthLimit");
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            self.issue(base, dir, "unreadableDirectory");
            return;
        };
        for entry in entries {
            if self.files >= 2000 || self.bytes > 32 * 1024 * 1024 {
                self.issue(base, dir, "scanBudget");
                break;
            }
            let Ok(entry) = entry else {
                self.issue(base, dir, "unreadableEntry");
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                self.issue(base, &entry.path(), "unknownFileType");
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if !matches!(
                    entry.file_name().to_str(),
                    Some(
                        "target" | "node_modules" | ".git" | ".somniq" | ".aris" | "dist" | ".venv"
                    )
                ) {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if Self::DEFERRED.contains(&name.as_str()) {
                        self.deferred.push((path, depth + 1));
                    } else {
                        self.walk(base, &path, depth + 1);
                    }
                }
                continue;
            }
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "tex" | "bib") {
                continue;
            }
            if !kind.is_file() || entry.metadata().map_or(true, |m| m.len() > 4 * 1024 * 1024) {
                self.issue(base, &path, "unsupportedOrOversizedFile");
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                self.issue(base, &path, "unreadableText");
                continue;
            };
            self.files += 1;
            self.bytes += text.len() as u64;
            if ext == "bib" {
                for entry in text.split('@').skip(1) {
                    if let Some((_, rest)) = entry.split_once(['{', '(']) {
                        if let Some((key, _)) = rest.split_once(',') {
                            self.bib.insert(key.trim().to_owned());
                        }
                    }
                }
            } else {
                let text = text
                    .lines()
                    .map(|line| {
                        let mut escaped = false;
                        for (index, ch) in line.char_indices() {
                            if ch == '%' && !escaped {
                                return &line[..index];
                            }
                            escaped = ch == '\\' && !escaped;
                        }
                        line
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                self.has_tex = true;
                // Include deferred trees named by literal paths, including nested inputs.
                let lower = text.to_ascii_lowercase();
                for &name in Self::DEFERRED {
                    if lower.contains(&format!("{name}/")) {
                        self.referenced.insert(name.to_owned());
                    }
                }
                for cmd in text.split('\\').skip(1) {
                    let name = cmd
                        .split(|c: char| !c.is_ascii_alphabetic())
                        .next()
                        .unwrap_or_default();
                    // Style switches and punctuation macros contain "cite" but take
                    // no bibliography keys. In particular, a bare \citepunct
                    // must not turn every cleanup into an incomplete scan.
                    if !name.to_ascii_lowercase().contains("cite")
                        || matches!(
                            name,
                            "citestyle"
                                | "setcitestyle"
                                | "citepunct"
                                | "citedash"
                                | "citeleft"
                                | "citeright"
                                | "citemid"
                                | "citenumfont"
                                | "citeform"
                                | "CiteMoveChars"
                        )
                    {
                        continue;
                    }
                    let mut tail = cmd[name.len()..].trim_start_matches('*').trim_start();
                    while let Some(opt) = tail.strip_prefix('[') {
                        let Some((_, rest)) = opt.split_once(']') else {
                            break;
                        };
                        tail = rest.trim_start();
                    }
                    if let Some((keys, _)) = tail.strip_prefix('{').and_then(|s| s.split_once('}'))
                    {
                        self.keys.extend(
                            keys.split(',')
                                .map(str::trim)
                                .filter(|k| !k.is_empty())
                                .map(str::to_owned),
                        );
                    } else {
                        self.issue(base, &path, "unparsedCitation");
                    }
                }
            }
        }
    }
}
fn citation_report(base: &Path, library: &Value) -> Result<Value, String> {
    let mut scan = Citations::default();
    scan.scan(base);
    let keys = |scope: &str| {
        let mut used = BTreeSet::new();
        array(&library[scope])
            .iter()
            .map(|p| bibliography_citation_key(p, &mut used))
            .collect::<BTreeSet<_>>()
    };
    let active = keys("papers");
    let trash = keys("trash");
    Ok(
        json!({"scope":"project .tex/.bib; explicit and generated export keys, not a TeX parser", "files":scan.files,"incomplete":!scan.issues.is_empty(),"scanIssues":scan.issues,"skippedDirectories":scan.skipped(base),"cited":scan.keys,"missingInBib":scan.keys.difference(&scan.bib).collect::<Vec<_>>(),"missingInActiveLibrary":scan.keys.difference(&active).collect::<Vec<_>>(),"inTrash":scan.keys.intersection(&trash).collect::<Vec<_>>(),"unusedBib":scan.bib.difference(&scan.keys).collect::<Vec<_>>() }),
    )
}

#[derive(Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Organization {
    add_tags: Vec<String>,
    remove_tags: Vec<String>,
    add_collections: Vec<String>,
    remove_collections: Vec<String>,
    fields: BTreeMap<String, String>,
    rating: Option<u8>,
    starred: Option<bool>,
    unread: Option<bool>,
    stage: Option<String>,
}
impl Organization {
    fn patch(&self, p: &Value, library: &Value) -> Result<Value, String> {
        let mut patch = json!({});
        for (field, add, remove) in [
            ("tags", &self.add_tags, &self.remove_tags),
            (
                "collectionIds",
                &self.add_collections,
                &self.remove_collections,
            ),
        ] {
            if add.is_empty() && remove.is_empty() {
                continue;
            }
            for v in add.iter().chain(remove) {
                if v.trim().is_empty()
                    || v.trim() != v
                    || v.len() > 256
                    || v.contains(char::is_control)
                    || (add.contains(v) && remove.contains(v))
                {
                    return Err(format!("invalid or conflicting {field}"));
                }
                if field == "collectionIds"
                    && !array(&library["collections"]).iter().any(|c| c["id"] == *v)
                {
                    return Err(format!("unknown collection {v}"));
                }
            }
            let mut next: Vec<_> = array(&p[field])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .filter(|v| !remove.contains(v))
                .collect();
            for v in add {
                if !next.contains(v) {
                    next.push(v.clone());
                }
            }
            patch[field] = json!(next);
        }
        for (key, value) in &self.fields {
            if !matches!(
                key.as_str(),
                "title"
                    | "publicationTitle"
                    | "date"
                    | "pages"
                    | "volume"
                    | "issue"
                    | "publisher"
                    | "language"
                    | "abstractNote"
            ) || value.trim().is_empty()
                || value.len() > 2000
                || value.contains(char::is_control)
            {
                return Err(format!("invalid metadata field {key}"));
            }
            patch[key] = json!(value);
        }
        if let Some(r) = self.rating {
            if r > 5 {
                return Err("rating must be 0–5".into());
            }
            patch["rating"] = json!(r);
        }
        if let Some(b) = self.starred {
            patch["starred"] = json!(b);
        }
        if let Some(b) = self.unread {
            patch["unread"] = json!(b);
        }
        if let Some(stage) = &self.stage {
            if !matches!(
                stage.as_str(),
                "inbox" | "screened" | "shortlist" | "downloaded" | "read" | "excluded"
            ) {
                return Err("invalid stage".into());
            }
            patch["stage"] = json!(stage);
        }
        if patch == json!({}) {
            return Err("provide an organizational edit".into());
        }
        Ok(patch)
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum LibraryManageInput {
    List {
        #[serde(default)]
        offset: usize,
    },
    ListTrash {
        #[serde(default)]
        offset: usize,
    },
    Trash {
        item_ids: Vec<String>,
        #[serde(default)]
        skip_protected: bool,
        #[serde(default)]
        confirm: bool,
    },
    Restore {
        item_ids: Vec<String>,
        #[serde(default)]
        confirm: bool,
    },
    Organize {
        item_ids: Vec<String>,
        changes: Organization,
        #[serde(default)]
        confirm: bool,
    },
    Merge {
        primary_id: String,
        duplicate_id: String,
        #[serde(default)]
        confirm: bool,
    },
    CreateCollection {
        collection_id: String,
        label: String,
        #[serde(default)]
        confirm: bool,
    },
    RenameCollection {
        collection_id: String,
        label: String,
        #[serde(default)]
        confirm: bool,
    },
    Backup {
        #[serde(default)]
        confirm: bool,
    },
}

fn protection(p: &Value, library: &Value, citations: &Citations) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if citations.keys.contains("*")
        || citations
            .keys
            .contains(&bibliography_citation_key(p, &mut BTreeSet::new()))
        || p["citationKey"]
            .as_str()
            .is_some_and(|k| citations.keys.contains(k))
    {
        reasons.push("cited");
    }
    for k in [
        "notes",
        "pdfAnnotations",
        "evidence",
        "answerChains",
        "workflowGrades",
    ] {
        if !array(&p[k]).is_empty() {
            reasons.push(k);
        }
    }
    if p["screenings"]
        .as_object()
        .is_some_and(|s| s.values().any(|v| v["decision"] == "include"))
        || array(&library["reviewTasks"]).iter().any(|task| {
            array(&task["suggestions"])
                .iter()
                .any(|s| array(&s["basisPaperIds"]).contains(&p["id"]))
        })
    {
        reasons.push("review");
    }
    reasons
}

/// The JSON flag requests a decision. Only the caller's trusted UI callback
/// can grant it. The same store stays open to bind that click to its version.
pub fn review_library_at(
    base: &Path,
    request: LibraryManageInput,
    approve: impl FnOnce(&Value) -> Result<bool, String>,
) -> Result<Value, String> {
    use LibraryManageInput::*;
    let wants_write = match &request {
        List { .. } | ListTrash { .. } => false,
        Trash { confirm, .. }
        | Restore { confirm, .. }
        | Organize { confirm, .. }
        | CreateCollection { confirm, .. }
        | RenameCollection { confirm, .. }
        | Backup { confirm }
        | Merge { confirm, .. } => *confirm,
    };
    let mut store = if wants_write {
        runtime::open_literature_store_at(base)?
    } else {
        runtime::literature::read_literature_store_at(base)?
    };
    let version = store.library_version()?;
    let mut citations = Citations::default();
    if matches!(request, Trash { .. } | Merge { .. }) {
        citations.scan(base);
    }
    // Export-key collision suffixes depend on the full library's order. Only
    // skip that projection when there are no citation keys to resolve. Keep
    // review metadata and normalized child relations even for a single paper.
    let library = match &request {
        Trash { item_ids, .. } | Restore { item_ids, .. } | Organize { item_ids, .. }
            if citations.keys.is_empty() =>
        {
            if !store.has_legacy_library_bootstrap()? && existing_library_path_at(base).exists() {
                return Err(
                    "Open the Literature page once to migrate this legacy library first".into(),
                );
            }
            let selected = ids(item_ids)?
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            project_legacy_library(
                &store,
                &store.legacy_library_projection_meta()?,
                &store.load_canonical_records(&selected)?,
                &[],
            )?
        }
        _ => snapshot(&store, base)?,
    };
    let (action, raw, confirm) = match &request {
        List { offset } | ListTrash { offset } => {
            let scope = if matches!(request, ListTrash { .. }) {
                "trash"
            } else {
                "papers"
            };
            let mut result = page(array(&library[scope]), *offset, 50);
            result["items"] = json!(array(&result["items"])
                .iter()
                .map(summary)
                .collect::<Vec<_>>());
            result["scope"] = json!(scope);
            return Ok(result);
        }
        CreateCollection {
            collection_id,
            label,
            confirm,
        }
        | RenameCollection {
            collection_id,
            label,
            confirm,
        } => {
            let create = matches!(request, CreateCollection { .. });
            let previous = array(&library["collections"])
                .iter()
                .find(|c| c["id"] == *collection_id);
            if previous.is_some() == create
                || [collection_id, label].iter().any(|s| {
                    s.trim().is_empty()
                        || s.trim() != s.as_str()
                        || s.len() > 200
                        || s.contains(char::is_control)
                })
            {
                return Err("Use a new collectionId to create, or an existing collectionId to rename; provide a nonempty label".into());
            }
            let action = if create {
                "createCollection"
            } else {
                "renameCollection"
            };
            let mut plan = json!({"action":action,"items":[{"id":collection_id,"title":previous.map(|v|&v["label"]),"after":label}],"applied":false});
            if *confirm && approve(&plan)? {
                store.edit_library_collection(collection_id, label, create, version)?;
                plan["applied"] = json!(true);
                if let Err(error) = refresh_library_projection(base, &store) {
                    plan["projectionWarning"] = json!(error);
                }
            }
            return Ok(plan);
        }
        Backup { confirm } => {
            let mut plan = json!({"action":"backup","applied":false});
            if *confirm && approve(&plan)? {
                plan["backup"] = json!(store.create_backup()?);
                plan["applied"] = json!(true);
            }
            return Ok(plan);
        }
        Trash {
            item_ids, confirm, ..
        } => ("trash", item_ids.clone(), *confirm),
        Restore { item_ids, confirm } => ("restore", item_ids.clone(), *confirm),
        Organize {
            item_ids, confirm, ..
        } => ("organize", item_ids.clone(), *confirm),
        Merge {
            primary_id,
            duplicate_id,
            confirm,
        } => {
            if !store.duplicate_candidates()?.iter().any(|c| {
                c.primary_record_id == *primary_id && c.duplicate_record_id == *duplicate_id
            }) {
                return Err("select a current primary/duplicate pair from duplicates".into());
            }
            (
                "merge",
                vec![primary_id.clone(), duplicate_id.clone()],
                *confirm,
            )
        }
    };
    let papers = select(&library, action == "restore", &raw)?;
    let skip_protected = matches!(
        request,
        Trash {
            skip_protected: true,
            ..
        }
    );
    let mut skipped = Vec::new();
    let mut export_cited = BTreeSet::new();
    if !citations.keys.is_empty() {
        let mut used = BTreeSet::new();
        for p in array(&library["papers"]) {
            if citations
                .keys
                .contains(&bibliography_citation_key(p, &mut used))
            {
                export_cited.insert(record_str(p, "id"));
            }
        }
    }
    let mut protected = 0;
    let mut patches = BTreeMap::new();
    let mut items = Vec::new();
    for p in papers {
        let id = record_str(p, "id");
        let mut item = summary(p);
        if let Organize { changes, .. } = &request {
            if !changes.fields.is_empty() && raw.len() != 1 {
                return Err("metadata edits require exactly one record".into());
            }
            let patch = changes.patch(p, &library)?;
            item["after"] = patch.clone();
            patches.insert(id.to_owned(), patch);
        }
        if matches!(action, "trash" | "merge") {
            let mut reasons = protection(p, &library, &citations);
            if export_cited.contains(id) && !reasons.contains(&"cited") {
                reasons.push("cited");
            }
            if let Merge { duplicate_id, .. } = &request {
                item["role"] = json!(if id == duplicate_id {
                    "duplicate"
                } else {
                    "primary"
                });
                if id == duplicate_id
                    && (present(&p["pdf"]["path"])
                        || present(&p["citationKey"])
                        || ["attachments", "relations", "collectionIds", "tags"]
                            .iter()
                            .any(|k| !array(&p[*k]).is_empty()))
                {
                    reasons.push("linkedDuplicate");
                }
            }
            if !reasons.is_empty() {
                protected += 1;
                if skip_protected {
                    skipped.push(json!({"id":id, "protectedBy":reasons}));
                    continue;
                }
            }
            item["protectedBy"] = json!(reasons);
        }
        items.push(item);
    }
    // The write set is derived from the displayed plan, never the raw request.
    let selected = items
        .iter()
        .map(|item| record_str(item, "id").to_owned())
        .collect::<Vec<_>>();
    let blocked =
        !citations.issues.is_empty() || (!skip_protected && protected > 0) || items.is_empty();
    let mut plan = json!({
        "action": action, "count": items.len(), "items": items, "protected": protected,
        "skipped": skipped, "blocked": blocked, "citationScanIncomplete": !citations.issues.is_empty(),
        "scanIssues": citations.issues, "skippedDirectories": citations.skipped(base), "applied": false
    });
    if !confirm || (skip_protected && items.is_empty() && citations.issues.is_empty()) {
        return Ok(plan);
    }
    if blocked {
        let reasons: Vec<_> = items
            .iter()
            .filter(|item| !array(&item["protectedBy"]).is_empty())
            .take(5)
            .map(|item| json!({"id":item["id"],"protectedBy":item["protectedBy"]}))
            .collect();
        let hint = if action == "trash" && citations.issues.is_empty() {
            "Preview with confirm:false, skipProtected:true to request approval for eligible papers only."
        } else {
            "Review scanIssues and protectedBy with confirm:false in Literature."
        };
        return Err(format!("No changes applied. Protected records: {protected} {}; citation scan issues: {}. {hint}", Value::Array(reasons), plan["scanIssues"]));
    }
    if !approve(&plan)? {
        plan["rejected"] = json!(true);
        return Ok(plan);
    }
    if matches!(action, "trash" | "merge") {
        let mut current = Citations::default();
        current.scan(base);
        if !current.issues.is_empty()
            || current.keys != citations.keys
            || current.bib != citations.bib
        {
            return Err("Manuscript citations changed during approval. Preview again.".into());
        }
    }
    if matches!(action, "merge" | "organize") {
        plan["backup"] = json!(store.create_backup()?);
    }
    match request {
        Merge {
            primary_id,
            duplicate_id,
            ..
        } => {
            store.merge_checked(&primary_id, &duplicate_id, Some(version))?;
        }
        Organize { .. } => store.organize_library_items(&patches, version)?,
        _ => store.checked_library_trash(&selected, action == "trash", version)?,
    }
    plan["applied"] = json!(true);
    if let Err(error) = refresh_library_projection(base, &store) {
        plan["projectionWarning"] = json!(error);
    }
    Ok(plan)
}

pub(crate) fn query_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["action"],"properties":{
        "action":{"type":"string","enum":["list","count","aggregate","get","collections","searches","history","health","citations","duplicates","export"]},
        "offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":100},"trash":{"type":"boolean"},
        "itemIds":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":100},
        "format":{"type":"string","enum":["bibtex","biblatex","ris","csl-json"]},
        "filter":{"type":"object","additionalProperties":false,"properties":{
            "query":{"type":"string"},"yearFrom":{"type":"integer"},"yearTo":{"type":"integer"},
            "tag":{"type":"string"},"collectionId":{"type":"string"},"searchId":{"type":"string"},"source":{"type":"string"},"stage":{"type":"string"},
            "hasDoi":{"type":"boolean"},"hasPdf":{"type":"boolean"},"starred":{"type":"boolean"},"unread":{"type":"boolean"}
        }}
    }})
}

pub(crate) fn manage_schema() -> Value {
    let names = json!({"type":"array","items":{"type":"string"}});
    json!({"type":"object","additionalProperties":false,"required":["action"],"properties":{
        "action":{"type":"string","enum":["list","listTrash","trash","restore","organize","merge","backup","createCollection","renameCollection"]},
        "itemIds":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":100},"primaryId":{"type":"string"},"duplicateId":{"type":"string"},
        "collectionId":{"type":"string"},"label":{"type":"string"},
        "skipProtected":{"type":"boolean","default":false,"description":"trash only: skip protected items and request approval only for the remaining IDs. Never overrides an incomplete citation scan."},
        "confirm":{"type":"boolean","default":false},"offset":{"type":"integer","minimum":0},
        "changes":{"type":"object","additionalProperties":false,"properties":{
            "fields":{"type":"object","description":"Single record only. Use verified sources; do not guess.","additionalProperties":false,"properties":{
                "title":{"type":"string"},"publicationTitle":{"type":"string"},"date":{"type":"string"},"pages":{"type":"string"},"volume":{"type":"string"},"issue":{"type":"string"},"publisher":{"type":"string"},"language":{"type":"string"},"abstractNote":{"type":"string"}
            }},
            "addTags":names,"removeTags":names,"addCollections":names,"removeCollections":names,
            "rating":{"type":"integer","minimum":0,"maximum":5},"starred":{"type":"boolean"},"unread":{"type":"boolean"},
            "stage":{"type":"string","enum":["inbox","screened","shortlist","downloaded","read","excluded"]}
        }}
    }})
}
