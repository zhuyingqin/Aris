//! Literature kernel tools.
//!
//! Skills (`/arxiv`, `/research-lit`, …) stay the orchestration layer; these
//! tools are the mechanical hands they use in environments without a shell
//! (ARIS desktop chat) — and the contract both CLI agents and the desktop
//! Literature UI share one project-local canonical store. `papers/library.json`
//! is a compatibility projection, never an independent source of truth.
//!
//! - `LiteratureSearch` — Scopus Search API, OpenAlex works, Crossref REST and
//!   arXiv Atom metadata search, normalised into one record shape and
//!   deduplicated. Scopus and OpenAlex are the published-venue core; arXiv runs
//!   last as a preprint supplement, so a paper found in the core keeps its
//!   peer-reviewed record and only borrows arXiv's open PDF link. Scopus goes
//!   to Elsevier directly with `SCOPUS_API_KEY` (desktop Settings exports it)
//!   and otherwise — or once Elsevier refuses the key off campus — through the
//!   SomniQ school route, billed to the signed-in account. OpenAlex uses the
//!   built-in SomniQ research gateway, so its provider key never enters
//!   desktop settings.
//! - `LiteratureLibraryUpsert` — compatibility projection refresh for records
//!   that are already canonical. It cannot ingest untracked search results.
//! - `LiteraturePdfDownload` — fetch a PDF into `papers/` and, when a paper
//!   id is given, mark it downloaded in the library.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::research_account;
use crate::{collapse_whitespace, read_json_file};

const PAPERS_DIR: &str = crate::layout::PAPERS_DIR;
const LIBRARY_FILE: &str = "library.json";
const HTTP_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_PDF_BYTES: u64 = 80 * 1024 * 1024;
/// PDF publishers occasionally keep a response alive indefinitely by sending
/// a few bytes at a time. Use a short per-read idle deadline plus a hard
/// overall deadline so a stalled download cannot hold a chat turn forever.
const PDF_DOWNLOAD_IDLE_TIMEOUT: Duration = Duration::from_secs(10);
const PDF_DOWNLOAD_TOTAL_TIMEOUT: Duration = Duration::from_secs(180);
const PDF_DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;
/// Default per-source result target, used only when the caller omits
/// `maxResults`. There is no hard ceiling — the agent (or user) decides how many
/// records to pull, and every source, including the arXiv supplement, fetches up
/// to that count.
const DEFAULT_RESULT_LIMIT: usize = 50;
const ARXIV_PAGE_MAX: usize = 100;
const CROSSREF_PAGE_MAX: usize = 1_000;
const OPENALEX_PAGE_MAX: usize = 100;
const SEMANTIC_SCHOLAR_PAGE_MAX: usize = 100;
const SEMANTIC_SCHOLAR_RESULT_WINDOW: usize = 1_000;
const MAX_HTTP_ATTEMPTS: usize = 3;
/// The longest a single provider retry may block a search pass.
const MAX_PROVIDER_RETRY_WAIT: Duration = Duration::from_secs(15);
/// Product-level minimum spacing between any two arXiv API request starts.
const ARXIV_MIN_REQUEST_INTERVAL: Duration = Duration::from_secs(2);
/// Three rate-limit waits mean four total attempts for a single arXiv request.
pub(crate) const ARXIV_RATE_LIMIT_RETRIES: usize = 3;
const ARXIV_FALLBACK_BACKOFFS: [Duration; ARXIV_RATE_LIMIT_RETRIES] = [
    Duration::from_secs(3),
    Duration::from_secs(6),
    Duration::from_secs(12),
];
const ARXIV_BACKOFF_JITTER_MAX_MILLIS: u64 = 250;
const EXHAUSTED_VARIANT_CURSOR: &str = "__exhausted__";
/// Wall-clock budget for one bounded search pass.
///
/// Raise it for a protocol that legitimately pages thousands of rows; the run
/// stays `Partial` and continuable when the budget runs out, so a low value
/// costs coverage, never records.
const SEARCH_TIME_BUDGET_ENV: &str = "ARIS_LITERATURE_SEARCH_TIMEOUT_SECONDS";
const DEFAULT_SEARCH_TIME_BUDGET: Duration = Duration::from_secs(300);
const MIN_SEARCH_TIME_BUDGET: Duration = Duration::from_secs(15);
/// Marker for a user-requested stop.
///
/// It travels as an ordinary adapter error so the existing per-source failure
/// plumbing records the partial coverage and the resumable cursor, while the
/// run loop matches on it to stop the remaining sources instead of treating it
/// as one misbehaving provider.
const CANCELLED_ERROR: &str = "search cancelled by the user";
const USER_AGENT: &str = concat!(
    "aris/",
    env!("CARGO_PKG_VERSION"),
    " (literature tools; +https://github.com/zhuyingqin/Aris)"
);
const SCIENCEDIRECT_ORIGIN: &str = "https://www.sciencedirect.com";

fn openalex_gateway_url(path: &str) -> Result<String, String> {
    crate::web::somniq_research_gateway_url(&format!("openalex/{path}")).map(|url| url.to_string())
}

/// Process-wide scheduler for the arXiv API. It deliberately owns queue order
/// rather than relying on per-search sleeps: a broad query, exact query,
/// pagination request, and calls from separate desktop conversations all use
/// this same gate.
static ARXIV_REQUEST_GATE: OnceLock<ArxivRequestGate> = OnceLock::new();

const ATOM_NS: &str = "http://www.w3.org/2005/Atom";
const ARXIV_NS: &str = "http://arxiv.org/schemas/atom";

/// Read-only summary of the local canonical literature store.  The Desktop
/// uses this to distinguish the SQLite source of truth from its legacy JSON
/// compatibility projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureStorageStatus {
    pub schema_version: u32,
    pub database_path: String,
    pub database_bytes: u64,
    pub canonical_record_count: usize,
    pub search_run_count: usize,
    /// `None` when the caller asked for the cheap status. The integrity check
    /// reads the whole database file, so surfaces that only need counts and
    /// paths must not pay for it — see [`library_storage_status_with`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<runtime::literature::LiteratureHealth>,
    pub latest_backup: Option<runtime::literature::LiteratureBackup>,
    pub projection_path: String,
    pub projection_exists: bool,
}

/// A targeted Desktop mutation.  It never accepts a full library snapshot:
/// canonical rows and compatibility-only metadata are updated independently.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureLibraryDelta {
    #[serde(default)]
    pub upsert_papers: Vec<Value>,
    #[serde(default)]
    pub hide_paper_ids: Vec<String>,
    #[serde(default)]
    pub projection_metadata: Option<Value>,
}

/// A user-selected bibliographic export.  `source_path` is intentionally a
/// local desktop path; no bibliography is uploaded during import.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureBibliographyImportInput {
    pub source_path: String,
    /// Optional explicit parser: `zotero-json`, `csl-json`, `ris`, or
    /// `bibtex`. When omitted, the extension and JSON shape are used.
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureBibliographyImportReport {
    pub format: String,
    pub imported: usize,
    pub merged: usize,
    pub skipped: usize,
    pub attachments: usize,
    pub notes: usize,
    pub annotations: usize,
    pub collections: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub total: usize,
}

/// Request a portable bibliography projection from the canonical local store.
/// An empty `record_ids` list exports the complete visible library.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureBibliographyExportInput {
    pub format: String,
    #[serde(default)]
    pub record_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureBibliographyExportReport {
    pub format: String,
    pub exported: usize,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteraturePdfRecordImportReport {
    pub record_id: String,
    pub inserted: bool,
    pub merged_record_ids: Vec<String>,
}

// ── Tool inputs ─────────────────────────────────────────────────────────────

/// The one network-facing literature search.
///
/// Everything a reviewed protocol records can be supplied here, so a systematic
/// search no longer has to be split across create/preview/execute calls just to
/// carry its own design. The call still persists a complete `SearchProtocol`
/// and `SearchRun`; `LiteratureSearchPreview` with the same arguments shows the
/// exact compiled requests without opening a connection.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureSearchInput {
    pub query: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub max_results: Option<usize>,
    /// Publication-date bound, in the same syntax a protocol takes
    /// (`2020..2025`, `since 2023`, `2024-06-01..2024-12-31`).
    ///
    /// Every adapter already implements this filter; without a field for it a
    /// one-shot search could not express "papers since 2023" at all, and the
    /// caller had to fall back to the three-step protocol workflow for one of
    /// the most ordinary requests there is.
    #[serde(default)]
    pub time_window: Option<String>,
    #[serde(default)]
    pub sort_order: Option<String>,
    /// One provider-independent boolean expression, compiled per source. See
    /// `literature_boolean` for the syntax.
    #[serde(default)]
    pub boolean_query: Option<String>,
    /// Source-specific queries; each overrides `booleanQuery` and the planner
    /// for its source and is sent exactly as written.
    #[serde(default)]
    pub queries: BTreeMap<String, String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub inclusion_criteria: Vec<String>,
    #[serde(default)]
    pub exclusion_criteria: Vec<String>,
    /// Papers the result must contain (DOI, arXiv id, or exact title). Each
    /// run reports which of them it retrieved — the benchmark-recall check a
    /// systematic search is validated by.
    #[serde(default)]
    pub known_key_papers: Vec<String>,
    /// Fetch the next bounded page of a previous partial run of this search.
    #[serde(default)]
    pub continue_run_id: Option<String>,
    /// `bounded` (default) fetches one bounded page per source; `saturate`
    /// keeps paging unexhausted sources until a page stops adding new records.
    #[serde(default)]
    pub coverage: Option<String>,
    /// Optional one-hop citation expansion around seed papers.
    #[serde(default)]
    pub snowball: Option<LiteratureSnowballInput>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureSnowballInput {
    /// Explicit seed papers (DOI or arXiv id).
    #[serde(default)]
    pub seeds: Vec<String>,
    /// How many of this search's best-ranked records to expand as well.
    #[serde(default)]
    pub top_records: Option<usize>,
    /// `citing`, `references`, or `both` (default).
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub max_per_seed: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSearch {
    pub query: String,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureLibraryUpsertInput {
    pub papers: Vec<Value>,
    #[serde(default)]
    pub search: Option<UpsertSearch>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteraturePdfDownloadInput {
    pub url: String,
    pub file_name: String,
    #[serde(default)]
    pub paper_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureBrowserDownloadTaskInput {
    /// Publisher landing page or PDF URL returned by LiteratureSearch.
    pub url: String,
    #[serde(default)]
    pub pdf_url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureCitationsInput {
    /// `arxiv:2401.00001`, a bare arXiv id, `doi:10.1145/x`, a bare DOI, or an
    /// opaque Semantic Scholar id.
    pub paper_id: String,
    /// `citing` (default) or `references`.
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub max_results: Option<usize>,
    /// Continues a previous traversal from its reported `nextCursor`.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Creates a durable, project-local retrieval protocol. Executing it is a
/// separate confirmed operation so an agent cannot turn a draft into a full
/// export implicitly.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureSearchProtocolCreateInput {
    pub protocol: runtime::SearchProtocolDraft,
}

/// Preview never opens a connection. It reads a saved protocol by id, or plans
/// an unsaved one from exactly the arguments `LiteratureSearch` would receive.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureSearchPreviewInput {
    #[serde(default)]
    pub protocol_id: Option<String>,
    #[serde(default)]
    pub search: Option<LiteratureSearchInput>,
}

impl LiteratureSearchPreviewInput {
    #[must_use]
    pub fn for_protocol(protocol_id: impl Into<String>) -> Self {
        Self {
            protocol_id: Some(protocol_id.into()),
            search: None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureSearchExecuteInput {
    pub protocol_id: String,
    /// Must be the exact string `execute`, after a user has reviewed the
    /// preview. This makes the confirmation visible in the tool transcript.
    pub confirmation: String,
    #[serde(default)]
    pub max_results: Option<usize>,
    /// Continue a previous, checkpointed non-terminal run for this exact
    /// protocol revision instead of starting a duplicate run.
    #[serde(default)]
    pub resume_run_id: Option<String>,
    /// Start a new bounded page from the per-source cursors of a previous
    /// terminal partial run. A continuation is a distinct SearchRun so the
    /// protocol's per-run `maxResults` bound remains true and auditable.
    #[serde(default)]
    pub continue_run_id: Option<String>,
    /// Per-pass ceiling for individual query variants, keyed by variant `kind`.
    ///
    /// The protocol's own `maxResults` per variant is a *per-request* ceiling
    /// and is re-applied in full on every continuation, so it cannot express a
    /// cumulative corpus quota. A caller that admits records into a bounded
    /// corpus owns the remaining-budget arithmetic; this override lets it spend
    /// only what is left for a variant, and `0` retires a variant that already
    /// reached its quota without fetching another page.
    #[serde(default)]
    pub variant_budgets: Option<BTreeMap<String, usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedTimeWindow {
    from_date: Option<String>,
    until_date: Option<String>,
}

impl ParsedTimeWindow {
    fn from_year(&self) -> Option<u32> {
        self.from_date
            .as_deref()
            .and_then(|value| value.get(0..4))
            .and_then(|value| value.parse().ok())
    }

    fn until_year(&self) -> Option<u32> {
        self.until_date
            .as_deref()
            .and_then(|value| value.get(0..4))
            .and_then(|value| value.parse().ok())
    }
}

// ── Tool entry points (sync, pretty-JSON out) ───────────────────────────────

pub fn run_literature_search_with_cancel(
    input: LiteratureSearchInput,
    should_cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    let base = runtime::workspace_root_from_env();
    serde_json::to_string_pretty(&literature_search_ad_hoc_at_with_cancel(
        &base,
        input,
        should_cancel,
    )?)
    .map_err(|error| error.to_string())
}

/// Execute an explicit Chat search through the same durable path as a reviewed
/// protocol. The tool invocation itself is the user's request for a bounded
/// search, so this creates the protocol and executes it in one call instead of
/// requiring a second confirmation turn. The resulting `SearchRun` still
/// preserves the exact source queries, raw artifacts, quota/failure details,
/// and canonical record identities, and `LiteratureSearchPreview` with the same
/// arguments shows that plan beforehand without a request.
pub fn literature_search_ad_hoc_at(
    base: &Path,
    input: LiteratureSearchInput,
) -> Result<Value, String> {
    literature_search_ad_hoc_at_with_cancel(base, input, &|| false)
}

pub fn literature_search_ad_hoc_at_with_cancel(
    base: &Path,
    input: LiteratureSearchInput,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let coverage = CoverageMode::parse(input.coverage.as_deref())?;
    let snowball = input
        .snowball
        .as_ref()
        .map(SnowballPlan::from_input)
        .transpose()?;
    let continue_run_id = input
        .continue_run_id
        .as_deref()
        .map(str::trim)
        .filter(|run_id| !run_id.is_empty());
    let (protocol, continue_run_id) = match continue_run_id {
        Some(run_id) => (
            continued_protocol(base, run_id, &input.query)?,
            Some(run_id.to_string()),
        ),
        None => {
            let limit = input.max_results.unwrap_or(DEFAULT_RESULT_LIMIT).max(1);
            let draft = search_protocol_draft(&input, limit)?;
            let mut store = runtime::open_literature_store_at(base)?;
            (store.create_protocol(draft)?, None)
        }
    };

    let first = execute_pass(base, &protocol.id, continue_run_id, should_cancel)?;
    let (run, warnings, saturation) = match coverage {
        CoverageMode::Bounded => (first.run, first.warnings, None),
        CoverageMode::Saturate => {
            let saturated = saturate(base, &protocol, first, should_cancel)?;
            (saturated.run, saturated.warnings, Some(saturated.report))
        }
    };
    let snowball = snowball
        .map(|plan| run_snowball(base, &protocol, &run, &plan, should_cancel))
        .transpose()?;

    let store = runtime::open_literature_store_at(base)?;
    let mut papers = Vec::new();
    for record_id in &run.record_ids {
        if let Some(record) = store.load_canonical_record(record_id)? {
            papers.push(remote_paper_from_canonical(&record));
        }
    }
    let snowball_ids = snowball
        .as_ref()
        .map(|outcome| outcome.record_ids.clone())
        .unwrap_or_default();
    let recall = known_paper_recall(
        &store,
        &protocol.draft.known_key_papers,
        &run.record_ids,
        &snowball_ids,
    )?;
    drop(store);
    // Materialise the compatibility view only after the canonical run and
    // records are committed. This is a one-way projection, not a second write
    // path for Chat.
    let library = library_load_at(base)?;
    let resumable = resumable_sources(&protocol, &run);
    let source_counts = cumulative_source_counts(&protocol, &run);
    let run_id = run.id.clone();
    let mut output = json!({
        "protocol": protocol,
        "searchRun": run,
        "papers": papers,
        "warnings": warnings,
        "sourceCounts": source_counts,
        "libraryPath": library_path_at(base),
        "libraryRecordCount": library["papers"].as_array().map_or(0, Vec::len),
        "note": "This search created and executed a SearchProtocol. Its records are already canonical in the local literature database; the compatibility projection has been refreshed. Do not call LiteratureLibraryUpsert to ingest them."
    });
    if let Some(recall) = recall {
        output["knownPaperRecall"] = recall;
    }
    if let Some(saturation) = saturation {
        output["coverage"] = saturation;
    }
    if let Some(snowball) = snowball {
        output["snowball"] = snowball.report;
    }
    if !resumable.is_empty() {
        output["continuation"] = json!({
            "continueRunId": run_id,
            "sources": resumable,
            "how": "Call LiteratureSearch with the same query and this continueRunId to fetch the next bounded page of these sources.",
        });
    }
    Ok(output)
}

/// The protocol a continuation re-runs. A continuation is a further page of
/// one specific search, so accepting it under a different question would file
/// one search's pages under another's.
fn continued_protocol(
    base: &Path,
    run_id: &str,
    query: &str,
) -> Result<runtime::SearchProtocol, String> {
    let store = runtime::open_literature_store_at(base)?;
    let previous = store
        .load_run(run_id)?
        .ok_or_else(|| format!("unknown continuation search run: {run_id}"))?;
    let protocol = store.load_protocol(&previous.protocol_id)?.ok_or_else(|| {
        format!("search run {run_id} names a protocol this project no longer has")
    })?;
    let same_question = collapse_whitespace(&protocol.draft.question).to_lowercase()
        == collapse_whitespace(query).to_lowercase();
    if !same_question {
        return Err(format!(
            "continueRunId {run_id} belongs to the search {:?}; repeat that query to continue it, or start a new search without continueRunId",
            protocol.draft.question
        ));
    }
    Ok(protocol)
}

/// How many unique records each source has contributed to the run so far.
/// A continuation run carries the earlier pages' records but only this pass's
/// attempts, so counting attempts would under-report a saturated search.
fn cumulative_source_counts(
    protocol: &runtime::SearchProtocol,
    run: &runtime::SearchRun,
) -> Vec<SourceCount> {
    effective_protocol_sources(protocol)
        .into_iter()
        .map(|source| SourceCount {
            count: run
                .ranked_records
                .iter()
                .filter(|ranked| ranked.source_ranks.contains_key(&source))
                .count(),
            source,
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoverageMode {
    Bounded,
    Saturate,
}

impl CoverageMode {
    fn parse(value: Option<&str>) -> Result<Self, String> {
        match value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("" | "bounded") => Ok(Self::Bounded),
            Some("saturate") => Ok(Self::Saturate),
            Some(other) => Err(format!(
                "unsupported coverage {other:?}; use \"bounded\" or \"saturate\""
            )),
        }
    }
}

/// One executed page of a protocol.
struct ExecutedPass {
    run: runtime::SearchRun,
    warnings: Vec<String>,
    elapsed: Duration,
    cancelled: bool,
}

fn execute_pass(
    base: &Path,
    protocol_id: &str,
    continue_run_id: Option<String>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<ExecutedPass, String> {
    let started = Instant::now();
    let execution = with_polled_cancel(should_cancel, |stop| {
        literature_search_execute_at_with_cancel(
            base,
            LiteratureSearchExecuteInput {
                protocol_id: protocol_id.to_string(),
                confirmation: "execute".to_string(),
                max_results: None,
                resume_run_id: None,
                continue_run_id,
                variant_budgets: None,
            },
            |_| {},
            stop,
        )
    })?;
    let run = serde_json::from_value(execution["searchRun"].clone())
        .map_err(|error| format!("search returned an invalid SearchRun: {error}"))?;
    let warnings = execution["warnings"]
        .as_array()
        .map(|warnings| {
            warnings
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(ExecutedPass {
        run,
        warnings,
        elapsed: started.elapsed(),
        cancelled: execution["cancelled"].as_bool().unwrap_or(false),
    })
}

/// Run `body` on a scoped worker while this thread polls `should_cancel`.
///
/// Execution fans sources out to threads that share one stop predicate, so it
/// needs a `Sync` one; the tool runner's cancel hook is not. Polling the hook
/// here and publishing the answer through an atomic bridges the two without
/// requiring every caller's hook to be thread-safe.
fn with_polled_cancel<T: Send>(
    should_cancel: &dyn Fn() -> bool,
    body: impl FnOnce(&(dyn Fn() -> bool + Sync)) -> T + Send,
) -> T {
    let stop = AtomicBool::new(should_cancel());
    std::thread::scope(|scope| {
        let stop = &stop;
        let worker = scope.spawn(move || body(&|| stop.load(Ordering::SeqCst)));
        while !worker.is_finished() {
            if should_cancel() {
                stop.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Sources a continuation would still fetch from: those whose latest attempt
/// left results behind a resumable cursor, and those this run never reached —
/// a run stopped before a source started records no attempt for it at all.
fn resumable_sources(protocol: &runtime::SearchProtocol, run: &runtime::SearchRun) -> Vec<String> {
    let attempts = latest_source_attempts(run);
    effective_protocol_sources(protocol)
        .into_iter()
        .filter(|source| match attempts.get(source) {
            Some(attempt) => !attempt.coverage.exhausted && attempt.coverage.next_cursor.is_some(),
            None => true,
        })
        .collect()
}

/// Pages a saturating search may fetch per source, counting the first.
const MAX_SATURATION_PASSES: usize = 5;
/// A continuation page that adds fewer new records than this share of what it
/// could have fetched has stopped paying for itself.
const SATURATION_MIN_YIELD_PERCENT: usize = 10;
const SATURATION_MIN_NEW_RECORDS: usize = 3;

struct SaturatedSearch {
    run: runtime::SearchRun,
    warnings: Vec<String>,
    report: Value,
}

/// Keep paging unexhausted sources until a page stops adding new records.
///
/// A fixed `maxResults` is a cost bound, not a coverage claim: a source with
/// four hundred hits answered with its first thirty is not "searched". Each
/// continuation is its own bounded `SearchRun` carrying the earlier records, so
/// the stop condition is auditable page by page. Several conditions can end it
/// — no source has more, a page's yield fell below the floor, the page or time
/// budget ran out, or the user stopped — and the report names which one did,
/// because "we stopped" and "there was nothing left" are different claims.
fn saturate(
    base: &Path,
    protocol: &runtime::SearchProtocol,
    first: ExecutedPass,
    should_cancel: &dyn Fn() -> bool,
) -> Result<SaturatedSearch, String> {
    let limit = protocol
        .draft
        .max_results
        .unwrap_or(DEFAULT_RESULT_LIMIT)
        .max(1);
    let budget = search_time_budget();
    let mut spent = Duration::ZERO;
    let mut last_elapsed = first.elapsed;
    let mut cancelled = first.cancelled;
    let mut run = first.run;
    let mut warnings = first.warnings;
    let mut pages = vec![json!({
        "runId": run.id,
        "newRecords": run.record_ids.len(),
        "status": run.status,
    })];
    let stop_reason = loop {
        if cancelled || should_cancel() {
            break "cancelled";
        }
        match run.status {
            runtime::SearchRunStatus::Completed => break "exhausted",
            runtime::SearchRunStatus::Failed => break "failed",
            _ => {}
        }
        let resumable = resumable_sources(protocol, &run);
        if resumable.is_empty() {
            let all_exhausted = latest_source_attempts(&run)
                .values()
                .all(|attempt| attempt.coverage.exhausted);
            break if all_exhausted {
                "exhausted"
            } else {
                "unresumable"
            };
        }
        if pages.len() >= MAX_SATURATION_PASSES {
            break "pass_limit";
        }
        // Predictive: a page is not started unless one more like the last one
        // still fits, so the budget bounds the whole call rather than the start
        // of its final page.
        if spent + last_elapsed > budget {
            break "time_budget";
        }
        let before = run.record_ids.len();
        let pass = execute_pass(base, &protocol.id, Some(run.id.clone()), should_cancel)?;
        spent += pass.elapsed;
        last_elapsed = pass.elapsed;
        cancelled = pass.cancelled;
        let added = pass.run.record_ids.len().saturating_sub(before);
        let capacity = limit.saturating_mul(resumable.len()).max(1);
        pages.push(json!({
            "runId": pass.run.id,
            "newRecords": added,
            "sources": resumable,
            "status": pass.run.status,
        }));
        run = pass.run;
        warnings = pass.warnings;
        if !cancelled
            && (added < SATURATION_MIN_NEW_RECORDS
                || added.saturating_mul(100)
                    < capacity.saturating_mul(SATURATION_MIN_YIELD_PERCENT))
        {
            break "low_yield";
        }
    };
    let explanation = match stop_reason {
        "exhausted" => {
            "Every source returned its complete result set for these queries.".to_string()
        }
        "low_yield" => format!(
            "The last page added fewer than {SATURATION_MIN_YIELD_PERCENT}% new records (or under {SATURATION_MIN_NEW_RECORDS}), so later pages were judged not worth fetching. Sources still hold unread results: this is saturation of new material, not an exhausted index."
        ),
        "pass_limit" => format!(
            "Stopped at the {MAX_SATURATION_PASSES}-page limit while sources still had results; continue with continueRunId if more are needed."
        ),
        "time_budget" => "Stopped before another page would exceed the time budget; continue with continueRunId if more are needed.".to_string(),
        "unresumable" => "Some sources report more results but expose no cursor beyond their result window; narrow the query or the time window to reach them.".to_string(),
        "failed" => "Every source failed on the last page; see the run's source attempts.".to_string(),
        _ => "Stopped by the user; continue with continueRunId to resume.".to_string(),
    };
    Ok(SaturatedSearch {
        report: json!({
            "mode": "saturate",
            "pages": pages,
            "stopReason": stop_reason,
            "explanation": explanation,
            "maxPages": MAX_SATURATION_PASSES,
        }),
        run,
        warnings,
    })
}

const MAX_SNOWBALL_SEEDS: usize = 10;
const DEFAULT_SNOWBALL_TOP_RECORDS: usize = 5;
const DEFAULT_SNOWBALL_PER_SEED: usize = 25;
const MAX_SNOWBALL_PER_SEED: usize = 200;
const SNOWBALL_PREVIEW_RECORDS: usize = 20;

#[derive(Debug, Clone)]
struct SnowballPlan {
    seeds: Vec<String>,
    top_records: usize,
    directions: Vec<CitationDirection>,
    max_per_seed: usize,
}

impl SnowballPlan {
    fn from_input(input: &LiteratureSnowballInput) -> Result<Self, String> {
        let directions = match input
            .direction
            .as_deref()
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("" | "both") => {
                vec![CitationDirection::Citing, CitationDirection::References]
            }
            Some(direction) => vec![CitationDirection::parse(Some(direction))?],
        };
        let mut seeds = Vec::new();
        for seed in &input.seeds {
            let anchor = normalize_citation_anchor(seed)?;
            if anchor.openalex_id.is_none() {
                return Err(format!(
                    "snowball seed {seed:?} must be a DOI or an arXiv id"
                ));
            }
            if !seeds.contains(&anchor.label) {
                seeds.push(anchor.label);
            }
        }
        if seeds.len() > MAX_SNOWBALL_SEEDS {
            return Err(format!(
                "snowball takes at most {MAX_SNOWBALL_SEEDS} seeds; choose the most central ones"
            ));
        }
        let default_top = if seeds.is_empty() {
            DEFAULT_SNOWBALL_TOP_RECORDS
        } else {
            0
        };
        Ok(Self {
            top_records: input
                .top_records
                .unwrap_or(default_top)
                .min(MAX_SNOWBALL_SEEDS),
            seeds,
            directions,
            max_per_seed: input
                .max_per_seed
                .unwrap_or(DEFAULT_SNOWBALL_PER_SEED)
                .clamp(1, MAX_SNOWBALL_PER_SEED),
        })
    }

    fn describe(&self) -> Value {
        json!({
            "seeds": self.seeds,
            "topRecords": self.top_records,
            "knownKeyPapersAreSeeds": true,
            "directions": self
                .directions
                .iter()
                .map(|direction| direction.as_str())
                .collect::<Vec<_>>(),
            "maxPerSeed": self.max_per_seed,
            "maxSeeds": MAX_SNOWBALL_SEEDS,
        })
    }
}

struct SnowballOutcome {
    report: Value,
    record_ids: BTreeSet<String>,
}

/// The citation anchor label (`doi:` / `arxiv:`) a record can be expanded from.
fn record_citation_label(record: &runtime::CanonicalRecord) -> Option<String> {
    record
        .identifiers
        .doi
        .as_deref()
        .map(str::trim)
        .filter(|doi| !doi.is_empty())
        .map(|doi| format!("doi:{}", doi.to_ascii_lowercase()))
        .or_else(|| {
            record
                .identifiers
                .arxiv_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| format!("arxiv:{}", strip_version(&id.to_ascii_lowercase())))
        })
}

/// One-hop citation chasing around the search's most trustworthy papers.
///
/// Keyword search cannot reach a paper that names the same idea in different
/// words; the papers that cite, or are cited by, an on-topic paper often do.
/// Seeds are the caller's explicit papers, then its known key papers, then the
/// search's best-ranked records. Each traversal is persisted as its own
/// citation `SearchRun`, so every record found this way carries the edge that
/// found it.
fn run_snowball(
    base: &Path,
    protocol: &runtime::SearchProtocol,
    run: &runtime::SearchRun,
    plan: &SnowballPlan,
    should_cancel: &dyn Fn() -> bool,
) -> Result<SnowballOutcome, String> {
    let mut anchors: Vec<(String, &'static str)> = Vec::new();
    let push = |label: String, origin: &'static str, anchors: &mut Vec<(String, &'static str)>| {
        if anchors.len() < MAX_SNOWBALL_SEEDS
            && !anchors.iter().any(|(existing, _)| existing == &label)
        {
            anchors.push((label, origin));
        }
    };
    for seed in &plan.seeds {
        push(seed.clone(), "seed", &mut anchors);
    }
    for known in &protocol.draft.known_key_papers {
        if let Ok(anchor) = normalize_citation_anchor(known) {
            if anchor.openalex_id.is_some() {
                push(anchor.label, "knownKeyPaper", &mut anchors);
            }
        }
    }
    {
        let store = runtime::open_literature_store_at(base)?;
        let mut taken = 0;
        for record_id in &run.record_ids {
            if taken >= plan.top_records {
                break;
            }
            let Some(label) = store
                .load_canonical_record(record_id)?
                .as_ref()
                .and_then(record_citation_label)
            else {
                continue;
            };
            push(label, "topRecord", &mut anchors);
            taken += 1;
        }
    }

    let search_ids = run.record_ids.iter().cloned().collect::<BTreeSet<_>>();
    let mut found = BTreeSet::new();
    let mut new_records = BTreeMap::<String, String>::new();
    let mut traversals = Vec::new();
    let mut warnings = Vec::new();
    let budget = search_time_budget();
    let started = Instant::now();
    let mut stopped = None;
    'seeds: for (label, origin) in &anchors {
        for direction in &plan.directions {
            if should_cancel() {
                stopped = Some("cancelled");
                break 'seeds;
            }
            if started.elapsed() >= budget {
                stopped = Some("time_budget");
                break 'seeds;
            }
            let traversal = literature_citations_at(
                base,
                LiteratureCitationsInput {
                    paper_id: label.clone(),
                    direction: Some(direction.as_str().to_string()),
                    max_results: Some(plan.max_per_seed),
                    cursor: None,
                },
                should_cancel,
            );
            match traversal {
                Ok(result) => {
                    let record_ids = result["searchRun"]["recordIds"]
                        .as_array()
                        .map(|ids| {
                            ids.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let mut added = 0;
                    for record_id in &record_ids {
                        found.insert(record_id.clone());
                        if !search_ids.contains(record_id) && !new_records.contains_key(record_id) {
                            new_records.insert(
                                record_id.clone(),
                                format!("{} {label}", direction.as_str()),
                            );
                            added += 1;
                        }
                    }
                    if let Some(items) = result["warnings"].as_array() {
                        warnings.extend(
                            items.iter().filter_map(Value::as_str).map(|warning| {
                                format!("{label} {}: {warning}", direction.as_str())
                            }),
                        );
                    }
                    traversals.push(json!({
                        "seed": label,
                        "origin": origin,
                        "direction": direction.as_str(),
                        "provider": result["provider"],
                        "runId": result["searchRun"]["id"],
                        "returned": record_ids.len(),
                        "newRecords": added,
                    }));
                }
                Err(error) => {
                    if is_cancelled_error(&error) {
                        stopped = Some("cancelled");
                        break 'seeds;
                    }
                    warnings.push(format!("{label} {}: {error}", direction.as_str()));
                    traversals.push(json!({
                        "seed": label,
                        "origin": origin,
                        "direction": direction.as_str(),
                        "error": error,
                    }));
                }
            }
        }
    }

    // A citation neighbourhood is mostly off-topic; rank what it added by the
    // same title-term coverage the search itself is re-ranked by, so the few
    // relevant arrivals are the ones a reader sees first.
    let terms = RankingTerms::from_question(&protocol.draft.question);
    let store = runtime::open_literature_store_at(base)?;
    let mut ranked = Vec::new();
    for (record_id, via) in &new_records {
        if let Some(record) = store.load_canonical_record(record_id)? {
            let coverage = title_coverage_millis(&record.title, &terms);
            let cited_by = record.metadata["legacyKernel"]["citedBy"]
                .as_u64()
                .unwrap_or(0);
            ranked.push((coverage, cited_by, record, via.clone()));
        }
    }
    ranked.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then(right.1.cmp(&left.1))
            .then(left.2.id.cmp(&right.2.id))
    });
    let preview = ranked
        .iter()
        .take(SNOWBALL_PREVIEW_RECORDS)
        .map(|(_, _, record, via)| {
            json!({
                "id": record.id,
                "title": record.title,
                "year": record.year,
                "venue": record.venue,
                "via": via,
            })
        })
        .collect::<Vec<_>>();
    Ok(SnowballOutcome {
        report: json!({
            "plan": plan.describe(),
            "traversals": traversals,
            "newRecordCount": new_records.len(),
            "newRecords": preview,
            "warnings": warnings,
            "stopReason": stopped.unwrap_or("completed"),
            "note": "Each traversal is a citation SearchRun with its own provenance. New records are ordered by how well their titles cover the question; a citation neighbourhood is mostly off-topic, so screen these before relying on them.",
        }),
        record_ids: found,
    })
}

/// One caller-supplied key paper, parsed into the identity it names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PaperReference {
    Doi(String),
    Arxiv(String),
    Title(String),
}

fn parse_paper_reference(raw: &str) -> Option<PaperReference> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let stripped = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi.org/",
        "https://arxiv.org/abs/",
        "http://arxiv.org/abs/",
        "arxiv.org/abs/",
        "https://arxiv.org/pdf/",
        "arxiv.org/pdf/",
    ]
    .iter()
    .find_map(|prefix| lower.strip_prefix(prefix))
    .map(|rest| rest.trim_end_matches(".pdf").to_string());
    let candidate = stripped.as_deref().unwrap_or(text);
    match normalize_citation_anchor(candidate) {
        Ok(anchor) if anchor.label.starts_with("doi:") => Some(PaperReference::Doi(
            anchor.label.trim_start_matches("doi:").to_string(),
        )),
        Ok(anchor) if anchor.label.starts_with("arxiv:") => Some(PaperReference::Arxiv(
            anchor.label.trim_start_matches("arxiv:").to_string(),
        )),
        _ => Some(PaperReference::Title(text.to_string())),
    }
}

/// Lower-case alphanumeric words, so `Lifelong Anomaly Detection: A Survey`
/// and `lifelong anomaly detection - a survey` compare equal.
fn loose_title(value: &str) -> String {
    value
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn record_matches_reference(record: &runtime::CanonicalRecord, reference: &PaperReference) -> bool {
    let doi = record
        .identifiers
        .doi
        .as_deref()
        .map(|doi| doi.trim().to_ascii_lowercase());
    let arxiv = record
        .identifiers
        .arxiv_id
        .as_deref()
        .map(|id| strip_version(&id.trim().to_ascii_lowercase()))
        .or_else(|| {
            doi.as_deref()
                .and_then(|doi| doi.strip_prefix("10.48550/arxiv."))
                .map(strip_version)
        });
    match reference {
        PaperReference::Doi(wanted) => {
            doi.as_deref() == Some(wanted.as_str())
                || wanted
                    .strip_prefix("10.48550/arxiv.")
                    .is_some_and(|id| arxiv.as_deref() == Some(strip_version(id).as_str()))
        }
        PaperReference::Arxiv(wanted) => arxiv.as_deref() == Some(strip_version(wanted).as_str()),
        PaperReference::Title(wanted) => {
            let wanted = loose_title(wanted);
            let title = loose_title(&record.title);
            if wanted.is_empty() || title.is_empty() {
                return false;
            }
            // A subtitle or a trailing year on either side is still the same
            // paper; a short generic title is not, so containment needs length.
            wanted == title
                || (wanted.split(' ').count() >= 4
                    && title.split(' ').count() >= 4
                    && (title.contains(&wanted) || wanted.contains(&title)))
        }
    }
}

/// Which of the caller's known key papers this search retrieved.
///
/// This is the benchmark-recall check systematic reviews validate a strategy
/// with: a strategy that misses a paper the researcher already knows is
/// relevant will miss the ones nobody knows about yet. A miss that the library
/// already holds is reported as such, because it means the paper is reachable
/// and the *query* did not reach it — the actionable kind of miss.
fn known_paper_recall(
    store: &runtime::LiteratureStore,
    references: &[String],
    record_ids: &[String],
    snowball_ids: &BTreeSet<String>,
) -> Result<Option<Value>, String> {
    let references = references
        .iter()
        .filter_map(|raw| parse_paper_reference(raw).map(|parsed| (raw.trim().to_string(), parsed)))
        .collect::<Vec<_>>();
    if references.is_empty() {
        return Ok(None);
    }
    let mut candidates = Vec::new();
    let search_ids = record_ids.iter().collect::<BTreeSet<_>>();
    for (record_id, origin) in record_ids.iter().map(|id| (id, "search")).chain(
        snowball_ids
            .iter()
            .filter(|id| !search_ids.contains(id))
            .map(|id| (id, "snowball")),
    ) {
        if let Some(record) = store.load_canonical_record(record_id)? {
            candidates.push((record, origin));
        }
    }
    let mut found = Vec::new();
    let mut missed = Vec::new();
    for (raw, reference) in &references {
        if let Some((record, origin)) = candidates
            .iter()
            .find(|(record, _)| record_matches_reference(record, reference))
        {
            found.push(json!({
                "reference": raw,
                "recordId": record.id,
                "title": record.title,
                "foundBy": origin,
            }));
            continue;
        }
        let library_record_id = match reference {
            PaperReference::Doi(doi) => store.find_record_id_by_reference(Some(doi), None, None)?,
            PaperReference::Arxiv(id) => store.find_record_id_by_reference(None, Some(id), None)?,
            PaperReference::Title(title) => {
                store.find_record_id_by_reference(None, None, Some(title))?
            }
        };
        let library_record = match library_record_id {
            Some(id) => store.load_canonical_record(&id)?,
            None => None,
        };
        missed.push(match library_record {
            Some(record) => json!({
                "reference": raw,
                "inLibrary": { "recordId": record.id, "title": record.title },
                "diagnosis": "Already in the library from another search, so it is reachable: this search's queries do not match its wording. Compare its title and abstract with the query terms.",
            }),
            None => json!({
                "reference": raw,
                "diagnosis": "Neither retrieved nor in the library. Either the queries miss its vocabulary or no searched source indexes it; look it up directly (LiteratureCitations with its DOI, or a title search) before revising the strategy.",
            }),
        });
    }
    let total = references.len();
    let note = if missed.is_empty() {
        "Every known key paper was retrieved."
    } else {
        "Revise the strategy until the known key papers are retrieved, or record why a miss is acceptable: a strategy that misses known papers will miss unknown ones too."
    };
    Ok(Some(json!({
        "total": total,
        "found": found.len(),
        "recallPercent": found.len() * 100 / total,
        "matches": found,
        "missed": missed,
        "note": note,
    })))
}

#[cfg(test)]
fn casual_search_protocol_draft(
    input: &LiteratureSearchInput,
) -> Result<runtime::SearchProtocolDraft, String> {
    search_protocol_draft(
        input,
        input.max_results.unwrap_or(DEFAULT_RESULT_LIMIT).max(1),
    )
}

/// Build the protocol a `LiteratureSearch` call (or a preview of one) runs.
fn search_protocol_draft(
    input: &LiteratureSearchInput,
    limit: usize,
) -> Result<runtime::SearchProtocolDraft, String> {
    let question = input.query.trim();
    if question.is_empty() {
        return Err("search query is empty".to_string());
    }
    let time_window = input
        .time_window
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    // Rejected here rather than at the first provider request, so a malformed
    // bound never costs a network call or a half-written run.
    parse_time_window(&time_window)?;
    let sort_order = match input.sort_order.as_deref().map(str::trim) {
        None | Some("") => "relevance".to_string(),
        Some(order) => {
            let order = order.to_ascii_lowercase();
            if !matches!(order.as_str(), "relevance" | "date") {
                return Err(format!(
                    "unsupported sortOrder {order:?}; use \"relevance\" or \"date\""
                ));
            }
            order
        }
    };
    let databases = casual_search_sources(&input.sources);
    let mut queries = BTreeMap::new();
    for (source, query) in &input.queries {
        let query = query.trim();
        if query.is_empty() {
            continue;
        }
        let source = canonical_source_name(source);
        if !databases.contains(&source) {
            return Err(format!(
                "queries.{source} names a source this search does not query ({}); add it to sources or drop the entry",
                databases.join(", ")
            ));
        }
        queries.insert(source, query.to_string());
    }
    let clean = |values: &[String]| {
        values
            .iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
    };
    let scope = input
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .map_or_else(
            || "Created by a Chat LiteratureSearch call. Refine this protocol before relying on it for screening, evidence synthesis, or novelty claims.".to_string(),
            str::to_string,
        );
    let mut draft = runtime::SearchProtocolDraft {
        question: question.to_string(),
        scope,
        time_window,
        sort_order,
        databases,
        boolean_query: input
            .boolean_query
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
        queries,
        query_variants: BTreeMap::new(),
        max_results: Some(limit),
        inclusion_criteria: clean(&input.inclusion_criteria),
        exclusion_criteria: clean(&input.exclusion_criteria),
        known_key_papers: clean(&input.known_key_papers),
    };
    plan_protocol_queries(&mut draft)?;
    // One source that cannot compile the question is a coverage gap the run
    // records per source. Failing the whole call for it — which is what the old
    // Scopus/CJK pre-flight did, and Scopus joins the default set whether or not
    // it has a route — threw away the four sources that could have
    // answered. Only a question no requested source can express is an error.
    let expressible = draft.databases.iter().any(|source| {
        draft.queries.contains_key(source)
            || draft
                .query_variants
                .get(source)
                .is_some_and(|variants| !variants.is_empty())
    });
    if !expressible {
        return Err(format!(
            "no requested source can express this query: {}. The metadata indexes carry English titles and abstracts, so restate the question using English academic terms.",
            draft.databases.join(", ")
        ));
    }
    Ok(draft)
}

fn canonical_source_name(source: &str) -> String {
    match source.trim().to_ascii_lowercase().as_str() {
        "semantic_scholar" | "semanticscholar" => "semantic-scholar".to_string(),
        source => source.to_string(),
    }
}

/// Fill in each source's query streams, in the order the caller's intent wins:
/// a query written for that source, then streams the caller already planned,
/// then the `booleanQuery` compiled for that source, then variants planned
/// from the question.
///
/// A caller query used to be shadowed here: variants were always planned from
/// the question, and execution prefers variants, so a hand-built Scopus string
/// reached no provider while a keyword dump of the question sentence did.
fn plan_protocol_queries(draft: &mut runtime::SearchProtocolDraft) -> Result<(), String> {
    let boolean = Some(draft.boolean_query.trim())
        .filter(|expression| !expression.is_empty())
        .map(crate::literature_boolean::parse)
        .transpose()?;
    let question = draft.question.clone();
    for source in draft.databases.clone() {
        let caller_query = draft.queries.iter().any(|(name, query)| {
            (name.eq_ignore_ascii_case(&source) || name.eq_ignore_ascii_case("default"))
                && !query.trim().is_empty()
        });
        if caller_query {
            continue;
        }
        let planned = draft
            .query_variants
            .get(&source)
            .is_some_and(|variants| !variants.is_empty());
        if !planned {
            let compiled = boolean
                .as_ref()
                .map(|expression| {
                    crate::literature_boolean::compile_for_source(expression, &source)
                        .into_iter()
                        .map(|stream| runtime::SearchQueryVariant {
                            kind: stream.kind,
                            query: stream.query,
                            rationale: stream.rationale,
                            max_results: None,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let variants = if compiled.is_empty() {
                plan_source_query_variants(&question, &source)
            } else {
                compiled
            };
            draft.query_variants.insert(source.clone(), variants);
        }
        if let Some(primary) = draft
            .query_variants
            .get(&source)
            .and_then(|variants| variants.first())
        {
            draft
                .queries
                .entry(source.clone())
                .or_insert_with(|| primary.query.clone());
        }
    }
    Ok(())
}

/// The identity of the provider requests a `LiteratureSearch` call will send.
///
/// A search's cost is the set of `(source, compiled query)` pairs it issues,
/// not the sentence the caller typed. Two differently worded questions that
/// compile to the same provider queries are one request; the Deep-02 session
/// spent two of twelve discovery calls proving it, sending
/// `all:(inverse AND reinforcement AND learning)` twice from different prose.
/// `maxResults` is deliberately excluded: asking the same question again for
/// more rows is a continuation, which the duplicate notice already directs
/// callers to do with the previous run's cursor. `timeWindow` and `sortOrder`
/// are *not* excluded — they change which records the provider returns, so the
/// same question under a different bound is a different request. Neither are
/// caller queries, `booleanQuery`, coverage or snowball options: the
/// fingerprint is taken over the very plan execution runs, so two calls that
/// differ only in those are different requests, not duplicates.
#[must_use]
pub fn literature_search_provider_fingerprint(input: &str) -> Option<String> {
    let input = serde_json::from_str::<LiteratureSearchInput>(input).ok()?;
    let options = format!(
        "\u{1f}coverage={}\u{1f}snowball={:?}",
        input
            .coverage
            .as_deref()
            .map(|value| value.trim().to_ascii_lowercase())
            .unwrap_or_default(),
        input.snowball
    );
    // A continuation fetches that run's next page, so continuing the same run
    // twice is the duplicate — not re-asking its question.
    if let Some(run_id) = input
        .continue_run_id
        .as_deref()
        .map(str::trim)
        .filter(|run_id| !run_id.is_empty())
    {
        return Some(format!("continue\u{1f}{run_id}{options}"));
    }
    let draft = search_protocol_draft(&input, 1).ok()?;
    let mut requests = draft
        .databases
        .iter()
        .flat_map(|source| {
            let queries = match draft.query_variants.get(source) {
                Some(variants) if !variants.is_empty() => variants
                    .iter()
                    .map(|variant| variant.query.clone())
                    .collect::<Vec<_>>(),
                _ => draft.queries.get(source).cloned().into_iter().collect(),
            };
            queries
                .into_iter()
                .map(move |query| format!("{source}\u{1f}{}", collapse_whitespace(&query)))
        })
        .collect::<Vec<_>>();
    if requests.is_empty() {
        return None;
    }
    // Order-independent: the same set of provider requests is the same cost
    // regardless of which source the planner happened to emit first.
    requests.sort_unstable();
    requests.dedup();
    let bounds = format!(
        "\u{1f}window={}\u{1f}sort={}",
        collapse_whitespace(input.time_window.as_deref().unwrap_or_default()),
        input
            .sort_order
            .as_deref()
            .unwrap_or("relevance")
            .trim()
            .to_ascii_lowercase()
    );
    Some(requests.join("\u{1e}") + &bounds + &options)
}

/// An in-memory protocol for a plan that has not been saved, so preview
/// renders it through exactly the code execution uses.
fn unsaved_protocol(draft: runtime::SearchProtocolDraft) -> runtime::SearchProtocol {
    let now = runtime::now_iso8601();
    runtime::SearchProtocol {
        schema_version: runtime::LITERATURE_SCHEMA_VERSION,
        id: "unsaved-preview".to_string(),
        revision: 0,
        draft,
        created_at: now.clone(),
        updated_at: now,
    }
}

fn casual_search_sources(sources: &[String]) -> Vec<String> {
    let canonical = |source: &str| match source.trim().to_ascii_lowercase().as_str() {
        "semantic_scholar" | "semanticscholar" => "semantic-scholar".to_string(),
        source => source.to_string(),
    };
    let requested = sources
        .iter()
        .map(|source| canonical(source))
        .collect::<Vec<_>>();
    let engines = planned_engines(&requested);
    let mut resolved = engines
        .into_iter()
        .map(Engine::source_name)
        .map(str::to_string)
        .collect::<Vec<_>>();
    // Tool schemas only admit supported sources, but retain an unexpected
    // caller-provided identifier so the SearchRun records the coverage gap
    // rather than silently changing the requested search.
    for source in requested {
        if !resolved.iter().any(|known| known == &source) {
            resolved.push(source);
        }
    }
    resolved
}

fn parse_time_window(value: &str) -> Result<Option<ParsedTimeWindow>, String> {
    let value = collapse_whitespace(value);
    if value.is_empty() {
        return Ok(None);
    }
    let normalized = value
        .replace(['–', '—'], "..")
        .replace(" to ", "..")
        .replace(" TO ", "..");
    let lower = normalized.to_ascii_lowercase();

    let (from, until) = if let Some(rest) = lower
        .strip_prefix("since ")
        .or_else(|| lower.strip_prefix("from "))
    {
        (Some(rest.trim()), None)
    } else if let Some(rest) = lower
        .strip_prefix("until ")
        .or_else(|| lower.strip_prefix("through "))
        .or_else(|| lower.strip_prefix("before "))
    {
        (None, Some(rest.trim()))
    } else if let Some((left, right)) = normalized.split_once("..") {
        (non_empty_str(left), non_empty_str(right))
    } else if normalized.len() == 9
        && normalized.as_bytes().get(4) == Some(&b'-')
        && normalized[..4]
            .chars()
            .all(|character| character.is_ascii_digit())
        && normalized[5..]
            .chars()
            .all(|character| character.is_ascii_digit())
    {
        (Some(&normalized[..4]), Some(&normalized[5..]))
    } else if let Some((left, right)) = normalized.split_once('/') {
        (non_empty_str(left), non_empty_str(right))
    } else {
        (Some(normalized.as_str()), Some(normalized.as_str()))
    };

    let from_date = from
        .map(|part| normalize_time_boundary(part, false))
        .transpose()?;
    let until_date = until
        .map(|part| normalize_time_boundary(part, true))
        .transpose()?;
    if let (Some(from), Some(until)) = (&from_date, &until_date) {
        if from > until {
            return Err(format!(
                "invalid timeWindow {value:?}: start date must not be after end date"
            ));
        }
    }
    Ok(Some(ParsedTimeWindow {
        from_date,
        until_date,
    }))
}

fn non_empty_str(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn normalize_time_boundary(value: &str, end: bool) -> Result<String, String> {
    let value = value.trim();
    if value.len() == 4 && value.chars().all(|character| character.is_ascii_digit()) {
        let year = value
            .parse::<u32>()
            .map_err(|error| format!("invalid year {value:?}: {error}"))?;
        validate_year(year)?;
        return Ok(format!(
            "{year:04}-{}-{}",
            if end { "12" } else { "01" },
            if end { "31" } else { "01" }
        ));
    }
    if value.len() == 10
        && value.as_bytes().get(4) == Some(&b'-')
        && value.as_bytes().get(7) == Some(&b'-')
    {
        let year = value[..4]
            .parse::<u32>()
            .map_err(|_| format!("invalid ISO date in timeWindow: {value:?}"))?;
        let month = value[5..7]
            .parse::<u32>()
            .map_err(|_| format!("invalid ISO date in timeWindow: {value:?}"))?;
        let day = value[8..10]
            .parse::<u32>()
            .map_err(|_| format!("invalid ISO date in timeWindow: {value:?}"))?;
        validate_year(year)?;
        let max_day = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if is_leap_year(year) => 29,
            2 => 28,
            _ => 0,
        };
        if day == 0 || day > max_day {
            return Err(format!("invalid ISO date in timeWindow: {value:?}"));
        }
        return Ok(value.to_string());
    }
    Err(format!(
        "invalid timeWindow boundary {value:?}; use YYYY, YYYY-YYYY, YYYY-MM-DD..YYYY-MM-DD, since YYYY, or until YYYY"
    ))
}

fn validate_year(year: u32) -> Result<(), String> {
    if (1000..=3000).contains(&year) {
        Ok(())
    } else {
        Err(format!("timeWindow year {year} is outside 1000..=3000"))
    }
}

fn is_leap_year(year: u32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn remote_paper_from_canonical(record: &runtime::CanonicalRecord) -> RemotePaper {
    let source = record
        .provenance
        .first()
        .map(|provenance| provenance.source.clone())
        .unwrap_or_else(|| "canonical_store".to_string());
    RemotePaper {
        id: record.id.clone(),
        title: record.title.clone(),
        authors: record.authors.clone(),
        year: record.year,
        venue: record.venue.clone(),
        doi: record.identifiers.doi.clone(),
        arxiv_id: record.identifiers.arxiv_id.clone(),
        summary: record.abstract_text.clone(),
        url: record.url.clone(),
        pdf_url: record.pdf_url.clone(),
        source,
        published: record.metadata["legacyKernel"]["published"]
            .as_str()
            .map(str::to_string),
        cited_by: record.metadata["legacyKernel"]["citedBy"].as_u64(),
    }
}

/// Traverse the citation graph around one paper.
///
/// A whole class of identification task is defined by a citation edge — "the
/// paper that cites X" — and metadata search cannot answer it: arXiv indexes no
/// reference lists at all, and a keyword query over titles and abstracts has no
/// way to express "cites". Without this, such a task can only be approached by
/// guessing keywords until the wanted paper happens to surface, which is what
/// left one identification run with a 274-paper corpus that never contained the
/// target.
///
/// Results are persisted as a durable `SearchRun` with provider artifacts, the
/// same as a metadata search, so a traversal is as auditable and as citable as
/// any other retrieval.
pub fn run_literature_citations(input: LiteratureCitationsInput) -> Result<String, String> {
    let base = runtime::workspace_root_from_env();
    serde_json::to_string_pretty(&literature_citations_at(&base, input, &|| false)?)
        .map_err(|error| error.to_string())
}

pub fn literature_citations_at(
    base: &Path,
    input: LiteratureCitationsInput,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let anchor = normalize_citation_anchor(&input.paper_id)?;
    let direction = CitationDirection::parse(input.direction.as_deref())?;
    let limit = input.max_results.unwrap_or(DEFAULT_RESULT_LIMIT).max(1);
    let client = http_client()?;

    // Semantic Scholar is primary: it addresses arXiv ids and DOIs directly and
    // pages both directions. OpenAlex is the fallback rather than a merge
    // partner, so a working provider is never delayed by a broken one.
    let mut warnings = Vec::new();
    let semantic_scholar = |warnings: &mut Vec<String>| {
        search_semantic_scholar_citations(
            &client,
            &anchor,
            direction,
            limit,
            input.cursor.as_deref(),
            should_cancel,
        )
        .map(|outcome| ("semantic-scholar", outcome))
        .inspect_err(|error| {
            if !is_cancelled_error(error) {
                warnings.push(format!("semantic-scholar: {error}"));
            }
        })
    };
    let openalex = |warnings: &mut Vec<String>| {
        search_openalex_citations(&client, &anchor, direction, limit, should_cancel)
            .map(|outcome| ("openalex", outcome))
            .inspect_err(|error| {
                if !is_cancelled_error(error) {
                    warnings.push(format!("openalex: {error}"));
                }
            })
    };
    // Without a key, Semantic Scholar's anonymous pool answers 429 (measured
    // 4/4) and only burns retries before the fallback runs, so the gateway
    // OpenAlex goes first. A continuation cursor is a Semantic Scholar offset,
    // and an anchor OpenAlex cannot resolve still needs Semantic Scholar.
    let openalex_first = semantic_scholar_api_key().is_none()
        && input.cursor.is_none()
        && anchor.openalex_id.is_some();
    let outcome = if openalex_first {
        match openalex(&mut warnings) {
            Ok(outcome) => Ok(outcome),
            Err(error) if is_cancelled_error(&error) => Err(error),
            Err(error) => semantic_scholar(&mut warnings)
                .map_err(|fallback| format!("openalex: {error}; semantic-scholar: {fallback}")),
        }
    } else {
        match semantic_scholar(&mut warnings) {
            Ok(outcome) => Ok(outcome),
            Err(error) if is_cancelled_error(&error) => Err(error),
            Err(error) => {
                openalex(&mut warnings).map_err(|fallback| format!("{error}; openalex: {fallback}"))
            }
        }
    }?;
    let (provider, outcome) = outcome;
    warnings.extend(outcome.warnings.clone());

    let question = format!("{} of {}", direction.as_str(), anchor.label);
    let mut store = runtime::open_literature_store_at(base)?;
    let protocol = store.create_protocol(runtime::SearchProtocolDraft {
        question: question.clone(),
        scope: "Citation-graph traversal. Provider citation indexes lag publication and are never complete for recent work; absence here is not evidence that no such paper exists."
            .to_string(),
        time_window: String::new(),
        // A traversal has no query to sort by; results arrive in the provider's
        // own citation order, which `relevance` is the protocol's name for.
        sort_order: "relevance".to_string(),
        databases: vec![provider.to_string()],
        boolean_query: String::new(),
        queries: BTreeMap::from([(provider.to_string(), question.clone())]),
        query_variants: BTreeMap::new(),
        max_results: Some(limit),
        inclusion_criteria: Vec::new(),
        exclusion_criteria: Vec::new(),
        known_key_papers: vec![anchor.label.clone()],
    })?;
    let mut run = store.start_run(&protocol)?;

    let mut artifact_ids = Vec::new();
    for provider_artifact in &outcome.raw_artifacts {
        let artifact = store.write_run_artifact(
            &run.id,
            provider,
            &provider_artifact.kind,
            &provider_artifact.extension,
            &provider_artifact.media_type,
            &provider_artifact.bytes,
        )?;
        artifact_ids.push(artifact.id.clone());
        run.artifact_ids.push(artifact.id);
    }
    let normalized_bytes = serde_json::to_vec_pretty(&json!({
        "anchor": anchor.label,
        "direction": direction.as_str(),
        "provider": provider,
        "papers": outcome.papers,
        "coverage": outcome.coverage,
    }))
    .map_err(|error| error.to_string())?;
    let normalized = store.write_run_artifact(
        &run.id,
        provider,
        "normalised-results",
        "json",
        "application/json",
        &normalized_bytes,
    )?;
    artifact_ids.push(normalized.id.clone());
    run.artifact_ids.push(normalized.id.clone());

    let mut record_ids = BTreeSet::new();
    let mut source_ranks = BTreeMap::<String, BTreeMap<String, u32>>::new();
    for (index, paper) in outcome.papers.iter().enumerate() {
        let value = serde_json::to_value(paper).map_err(|error| error.to_string())?;
        let record = canonical_record_from_remote(&value, &run.id, &normalized.id);
        let persisted = store.upsert_canonical_record(&record)?;
        let record_id = persisted.record.id.clone();
        for merged in &persisted.merged_record_ids {
            record_ids.remove(merged);
            source_ranks.remove(merged);
        }
        let rank = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
        source_ranks
            .entry(record_id.clone())
            .or_default()
            .entry(provider.to_string())
            .and_modify(|current| *current = (*current).min(rank))
            .or_insert(rank);
        record_ids.insert(record_id);
    }
    // A citation traversal has no topical question to re-rank against — the
    // edge itself is the query — so it keeps the provider's own order. Empty
    // terms and features leave the relevance multiplier neutral.
    apply_fused_ranking(
        &mut run,
        &record_ids,
        &source_ranks,
        &BTreeMap::new(),
        &RankingTerms::default(),
        &BTreeMap::new(),
        current_year(),
    );

    run.source_attempts.push(runtime::SourceAttempt {
        source: provider.to_string(),
        request: outcome.request,
        started_at: runtime::now_iso8601(),
        completed_at: Some(runtime::now_iso8601()),
        status: if outcome.coverage.exhausted && warnings.is_empty() {
            runtime::SourceAttemptStatus::Completed
        } else {
            runtime::SourceAttemptStatus::Partial
        },
        hit_count: outcome.hit_count,
        returned_count: u64::try_from(outcome.papers.len()).unwrap_or(u64::MAX),
        coverage: outcome.coverage.clone(),
        quota: outcome.quota,
        failure_code: None,
        failure_message: None,
        coverage_note: outcome.coverage_note.clone(),
        artifact_ids,
    });
    run.status = if outcome.coverage.exhausted && warnings.is_empty() {
        runtime::SearchRunStatus::Completed
    } else {
        runtime::SearchRunStatus::Partial
    };
    run.completed_at = Some(runtime::now_iso8601());
    run.notes.extend(warnings.clone());
    store.finish_run(&mut run)?;

    Ok(json!({
        "anchor": anchor.label,
        "direction": direction.as_str(),
        "provider": provider,
        "searchRun": run,
        "papers": outcome.papers,
        "warnings": warnings,
        "coverage": outcome.coverage,
        "coverageNote": outcome.coverage_note,
        "note": "Citation indexes lag publication and never cover every venue. An empty or short result is a coverage statement about the provider, not evidence that no such paper exists.",
    }))
}

pub fn run_literature_library_upsert(
    input: LiteratureLibraryUpsertInput,
) -> Result<String, String> {
    let base = runtime::workspace_root_from_env();
    let stats = library_upsert_at(&base, &input.papers, input.search.as_ref())?;
    serde_json::to_string_pretty(&stats).map_err(|e| e.to_string())
}

pub fn run_literature_pdf_download_with_cancel(
    input: LiteraturePdfDownloadInput,
    should_cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    let base = runtime::workspace_root_from_env();
    let result = download_pdf_with_open_access_fallback(
        &base,
        &input.url,
        &input.file_name,
        input.paper_id.as_deref(),
        should_cancel,
    )?;
    serde_json::to_string_pretty(&result).map_err(|e| e.to_string())
}

pub fn run_literature_browser_download_task(
    input: LiteratureBrowserDownloadTaskInput,
) -> Result<String, String> {
    let paper = RemotePaper {
        id: input.doi.clone().unwrap_or_else(|| input.url.clone()),
        title: input.title.unwrap_or_else(|| "publisher PDF".to_string()),
        authors: Vec::new(),
        year: None,
        venue: String::new(),
        doi: input.doi,
        arxiv_id: None,
        summary: String::new(),
        url: Some(input.url),
        pdf_url: input.pdf_url,
        source: String::new(),
        published: None,
        cited_by: None,
    };
    let task = browser_download_task_for_paper(&paper)?
        .ok_or_else(|| "no supported publisher browser route found".to_string())?;
    serde_json::to_string_pretty(&task).map_err(|e| e.to_string())
}

pub fn run_literature_search_protocol_create(
    input: LiteratureSearchProtocolCreateInput,
) -> Result<String, String> {
    let base = runtime::workspace_root_from_env();
    serde_json::to_string_pretty(&literature_search_protocol_create_at(&base, input)?)
        .map_err(|error| error.to_string())
}

pub fn literature_search_protocol_create_at(
    base: &Path,
    input: LiteratureSearchProtocolCreateInput,
) -> Result<Value, String> {
    let mut draft = input.protocol;
    parse_time_window(&draft.time_window)?;
    if draft.databases.is_empty() {
        draft.databases = casual_search_sources(&[]);
    }
    draft.max_results = Some(draft.max_results.unwrap_or(DEFAULT_RESULT_LIMIT).max(1));
    plan_protocol_queries(&mut draft)?;
    let mut store = runtime::open_literature_store_at(base)?;
    let protocol = store.create_protocol(draft)?;
    Ok(json!({
        "protocol": protocol,
        "storeRoot": store.root(),
        "next": "Call LiteratureSearchPreview before asking the user to confirm execution."
    }))
}

pub fn run_literature_search_preview(
    input: LiteratureSearchPreviewInput,
) -> Result<String, String> {
    let base = runtime::workspace_root_from_env();
    serde_json::to_string_pretty(&literature_search_preview_at(&base, input)?)
        .map_err(|error| error.to_string())
}

pub fn literature_search_preview_at(
    base: &Path,
    input: LiteratureSearchPreviewInput,
) -> Result<Value, String> {
    let protocol_id = input
        .protocol_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    match (protocol_id, input.search) {
        (Some(protocol_id), None) => {
            let store = runtime::open_literature_store_at(base)?;
            let protocol = store
                .load_protocol(protocol_id)?
                .ok_or_else(|| format!("unknown search protocol: {protocol_id}"))?;
            let mut preview = render_protocol_preview(&protocol)?;
            preview["saved"] = json!(true);
            preview["confirmationRequired"] = json!(true);
            preview["confirmationValue"] = json!("execute");
            Ok(preview)
        }
        (None, Some(search)) => preview_unsaved_search(&search),
        (Some(_), Some(_)) => Err(
            "pass either protocolId (a saved protocol) or search (LiteratureSearch arguments), not both"
                .to_string(),
        ),
        (None, None) => Err(
            "pass protocolId (a saved protocol) or search (the LiteratureSearch arguments to plan)"
                .to_string(),
        ),
    }
}

/// Plan exactly what `LiteratureSearch` would run for these arguments, without
/// saving the protocol or opening a connection.
fn preview_unsaved_search(search: &LiteratureSearchInput) -> Result<Value, String> {
    if search
        .continue_run_id
        .as_deref()
        .is_some_and(|run_id| !run_id.trim().is_empty())
    {
        return Err(
            "a continuation re-runs the saved protocol of its run; preview that protocol by its protocolId instead"
                .to_string(),
        );
    }
    let coverage = CoverageMode::parse(search.coverage.as_deref())?;
    let snowball = search
        .snowball
        .as_ref()
        .map(SnowballPlan::from_input)
        .transpose()?;
    let limit = search.max_results.unwrap_or(DEFAULT_RESULT_LIMIT).max(1);
    let protocol = unsaved_protocol(search_protocol_draft(search, limit)?);
    let mut preview = render_protocol_preview(&protocol)?;
    preview["saved"] = json!(false);
    preview["executeWith"] = json!(
        "Call LiteratureSearch with these same arguments: it saves this protocol and runs exactly this plan."
    );
    preview["coverage"] = match coverage {
        CoverageMode::Bounded => json!({
            "mode": "bounded",
            "maxRecordsPerSource": limit,
        }),
        CoverageMode::Saturate => json!({
            "mode": "saturate",
            "maxPages": MAX_SATURATION_PASSES,
            "maxRecordsPerSource": limit.saturating_mul(MAX_SATURATION_PASSES),
            "stopsWhen": format!(
                "every source is exhausted, a page adds under {SATURATION_MIN_YIELD_PERCENT}% new records, {MAX_SATURATION_PASSES} pages were fetched, or the time budget would be exceeded"
            ),
        }),
    };
    if let Some(plan) = snowball {
        preview["snowball"] = plan.describe();
    }
    if !protocol.draft.known_key_papers.is_empty() {
        preview["knownKeyPapers"] = json!({
            "papers": protocol.draft.known_key_papers,
            "note": "Execution reports which of these the search retrieved.",
        });
    }
    Ok(preview)
}

/// The per-source plan of a protocol: every query stream, its budget, and
/// whether the adapter can run it. Never opens a connection.
fn render_protocol_preview(protocol: &runtime::SearchProtocol) -> Result<Value, String> {
    let protocol = protocol.clone();
    let max_results = protocol
        .draft
        .max_results
        .unwrap_or(DEFAULT_RESULT_LIMIT)
        .max(1);
    let parsed_time_window = parse_time_window(&protocol.draft.time_window)?;
    let sources = effective_protocol_sources(&protocol);
    let plan = sources
        .iter()
        .map(|source| -> Result<Value, String> {
            let availability = adapter_availability(source);
            let query_variants = protocol_query_variants_for(&protocol, source);
            let budgets = variant_budgets(max_results, &query_variants)?;
            let query_variant_plan = query_variants
                .iter()
                .zip(budgets)
                .map(|(variant, budget)| {
                    json!({
                        "kind": variant.kind,
                        "query": variant.query,
                        "rationale": variant.rationale,
                        "maxResults": budget,
                        "willExecute": budget > 0,
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({
                "source": source,
                "query": protocol_query_for(&protocol, source),
                "queryVariants": query_variants,
                "queryVariantPlan": query_variant_plan,
                "maxResults": max_results,
                "timeWindow": {
                    "fromDate": parsed_time_window.as_ref().and_then(|window| window.from_date.clone()),
                    "untilDate": parsed_time_window.as_ref().and_then(|window| window.until_date.clone()),
                },
                "sortOrder": protocol.draft.sort_order,
                "adapterStatus": availability.status,
                "executionMode": availability.execution_mode,
                "coverageNote": availability.coverage_note,
                "quotaPolicy": availability.quota_policy,
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({
        "protocol": protocol,
        "plan": plan,
        "maxResults": max_results,
        "fullExport": {
            "requiresExplicitConfirmation": true,
            "note": "maxResults is versioned with this protocol and applies to unique retained records per source. Every adapter pages within provider limits and records whether the result set was exhausted or truncated."
        },
        "note": "Each supported adapter persists its sanitised request, provider response artifacts, result count, quota headers when exposed, and a restart checkpoint."
    }))
}

pub fn run_literature_search_execute(
    input: LiteratureSearchExecuteInput,
) -> Result<String, String> {
    let base = runtime::workspace_root_from_env();
    serde_json::to_string_pretty(&literature_search_execute_at(&base, input, |_| {})?)
        .map_err(|error| error.to_string())
}

/// Executes a durable run from a Desktop or tool caller. `on_progress` is
/// intentionally observational: persistence never depends on UI delivery.
pub fn literature_search_execute_at(
    base: &Path,
    input: LiteratureSearchExecuteInput,
    on_progress: impl FnMut(&Value),
) -> Result<Value, String> {
    literature_search_execute_at_with_cancel(base, input, on_progress, &|| false)
}

fn search_time_budget() -> Duration {
    std::env::var(SEARCH_TIME_BUDGET_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
        .map_or(DEFAULT_SEARCH_TIME_BUDGET, |budget| {
            budget.max(MIN_SEARCH_TIME_BUDGET)
        })
}

/// One source this pass has decided to fetch, with everything the network step
/// needs and everything the persistence step needs to place its results.
///
/// The two steps are separated so the fetches can run concurrently: the store
/// is single-threaded, and the rank offsets have to be read before any source
/// of this pass writes, or a source's ranks would depend on which sibling
/// finished first.
struct PlannedSource {
    source: String,
    /// Index of this source's `running` attempt in `run.source_attempts`.
    attempt_index: usize,
    query: String,
    variants: Vec<runtime::SearchQueryVariant>,
    cursor: Option<String>,
    source_rank_offset: u32,
    variant_rank_offsets: BTreeMap<String, u32>,
}

/// Same as [`literature_search_execute_at`], but stoppable.
///
/// A large protocol is minutes of provider paging — Scopus alone pages 25 rows
/// at a time and arXiv holds a process-wide two-second request interval — so a
/// caller that cannot interrupt it leaves the user watching a run they no
/// longer want. `should_cancel` is polled before each source, before each query
/// variant, and before each provider page, so a stop takes effect within one
/// in-flight request rather than at the end of the run.
///
/// Cancelling never discards work: every source completed before the stop keeps
/// its checkpointed attempt, records, and cursors, and the run is finished as
/// `Partial` so `continueRunId` can pick it up later.
///
/// `should_cancel` must be `Sync` because the sources of one pass are fetched
/// concurrently and every worker polls the same stop flag.
pub fn literature_search_execute_at_with_cancel(
    base: &Path,
    input: LiteratureSearchExecuteInput,
    mut on_progress: impl FnMut(&Value),
    should_cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Value, String> {
    if input.confirmation.trim() != "execute" {
        return Err(
            "execution requires confirmation: \"execute\" after LiteratureSearchPreview"
                .to_string(),
        );
    }
    let mut store = runtime::open_literature_store_at(base)?;
    let protocol = store
        .load_protocol(&input.protocol_id)?
        .ok_or_else(|| format!("unknown search protocol: {}", input.protocol_id))?;
    let protocol_limit = protocol
        .draft
        .max_results
        .unwrap_or(DEFAULT_RESULT_LIMIT)
        .max(1);
    if let Some(execution_limit) = input.max_results {
        if execution_limit.max(1) != protocol_limit {
            return Err(format!(
                "execution maxResults ({}) does not match the previewed protocol maxResults ({protocol_limit}); create a new protocol revision instead",
                execution_limit.max(1)
            ));
        }
    }
    if input.resume_run_id.is_some() && input.continue_run_id.is_some() {
        return Err("resumeRunId and continueRunId cannot be used together".to_string());
    }
    let limit = protocol_limit;
    let continuation_run = input
        .continue_run_id
        .as_deref()
        .map(|run_id| {
            let previous = store
                .load_run(run_id)?
                .ok_or_else(|| format!("unknown continuation search run: {run_id}"))?;
            if previous.protocol_id != protocol.id
                || previous.protocol_revision != protocol.revision
            {
                return Err(
                    "a continuation can only use the exact protocol revision of its previous run"
                        .to_string(),
                );
            }
            if previous.status == runtime::SearchRunStatus::Running {
                return Err(format!(
                    "search run {run_id} is still running; use resumeRunId instead"
                ));
            }
            if previous.status == runtime::SearchRunStatus::Completed
                || previous.status == runtime::SearchRunStatus::LegacyImported
            {
                return Err(format!(
                    "search run {run_id} is already exhausted and has no continuation"
                ));
            }
            Ok(previous)
        })
        .transpose()?;
    let continuation_attempts = continuation_run
        .as_ref()
        .map(latest_source_attempts)
        .unwrap_or_default();
    let mut run = match input.resume_run_id.as_deref() {
        Some(run_id) => store.resume_run(run_id, &protocol)?,
        None => store.start_run(&protocol)?,
    };
    if let Some(previous) = continuation_run.as_ref() {
        // The network request is a new bounded page, while the continuation
        // SearchRun is the cumulative protocol result. Preserve the prior
        // records and provider ranks so later pages cannot hide or outrank
        // earlier provider results.
        run.record_ids = previous.record_ids.clone();
        run.ranked_records = previous.ranked_records.clone();
        run.notes.push(format!(
            "Continuation of bounded SearchRun {}.",
            previous.id
        ));
    }
    let mut warnings = Vec::new();
    let mut cancelled = false;
    let mut all_record_ids = run.record_ids.iter().cloned().collect::<BTreeSet<_>>();
    let mut record_source_ranks = BTreeMap::<String, BTreeMap<String, u32>>::new();
    let mut record_variant_ranks = BTreeMap::<String, BTreeMap<String, u32>>::new();
    for ranked in &run.ranked_records {
        record_source_ranks.insert(ranked.record_id.clone(), ranked.source_ranks.clone());
        if !ranked.variant_ranks.is_empty() {
            record_variant_ranks.insert(ranked.record_id.clone(), ranked.variant_ranks.clone());
        }
    }
    // Re-ranking needs the record itself, not just its provider positions. This
    // pass fills the map as it persists; a continuation starts from records an
    // earlier page already wrote, which have to be loaded once so a later page
    // cannot silently outrank them for want of a title.
    let ranking_terms = RankingTerms::from_question(&protocol.draft.question);
    // Validated when the protocol was created; a protocol saved before
    // booleanQuery existed simply has none.
    let boolean_expression = Some(protocol.draft.boolean_query.trim())
        .filter(|expression| !expression.is_empty())
        .and_then(|expression| crate::literature_boolean::parse(expression).ok());
    let ranking_year = current_year();
    let mut record_features = BTreeMap::<String, RankingFeatures>::new();
    for record_id in &all_record_ids {
        if let Some(record) = store.load_canonical_record(record_id)? {
            record_features.insert(record_id.clone(), ranking_features(&record));
        }
    }

    // One bounded pass gets a wall-clock budget. Without one, a single
    // unresponsive provider — three 25-second attempts per query variant,
    // across five sources — can hold a chat turn for a quarter of an hour with
    // nothing to show for it. Running out of time is recorded exactly like a
    // user stop, so the run finishes `Partial` and `continueRunId` resumes it.
    let deadline = search_time_budget();
    let pass_started = Instant::now();
    let deadline_reached = AtomicBool::new(false);
    let stop = || {
        if should_cancel() {
            return true;
        }
        if pass_started.elapsed() >= deadline {
            deadline_reached.store(true, Ordering::SeqCst);
            return true;
        }
        false
    };

    // ── Phase 1: decide what this pass will fetch ──────────────────────────
    //
    // Every decision here touches the store, so it stays sequential: its
    // checkpoints are what makes an interrupted pass resumable. Rank offsets
    // are read once, before any source of this pass has written, so each source
    // continues its own previous page instead of being pushed down the ranking
    // by whichever source happened to run before it.
    let mut planned: Vec<PlannedSource> = Vec::new();
    for source in effective_protocol_sources(&protocol) {
        // Stop before opening a new source. Sources already checkpointed above
        // keep their records and cursors, so the run stays continuable.
        if !cancelled && stop() {
            cancelled = true;
        }
        if cancelled {
            on_progress(&json!({
                "searchRunId": run.id,
                "source": source,
                "phase": "cancelled",
                "message": "The user stopped this run before the source was attempted."
            }));
            continue;
        }
        if source_has_completed_attempt(&run, &source) {
            on_progress(&json!({
                "searchRunId": run.id,
                "source": source,
                "phase": "skipped",
                "message": "Source was already checkpointed as a terminal completed or partial attempt."
            }));
            continue;
        }
        let continuation_attempt = continuation_attempts.get(&source);
        if let Some(previous) = continuation_attempt.filter(|attempt| attempt.coverage.exhausted) {
            run.source_attempts.push(runtime::SourceAttempt {
                source: source.clone(),
                request: json!({
                    "continuedFromRunId": continuation_run.as_ref().map(|run| &run.id),
                    "action": "already_exhausted",
                }),
                started_at: runtime::now_iso8601(),
                completed_at: Some(runtime::now_iso8601()),
                status: runtime::SourceAttemptStatus::Completed,
                hit_count: previous.hit_count,
                returned_count: 0,
                coverage: runtime::SearchCoverage {
                    total_hits: previous.coverage.total_hits,
                    fetched: previous.coverage.fetched,
                    unique: previous.coverage.unique,
                    exhausted: true,
                    next_cursor: None,
                    truncated_reason: None,
                },
                quota: Value::Null,
                failure_code: None,
                failure_message: None,
                coverage_note: Some(format!(
                    "No request was made because {source} was exhausted in the previous run."
                )),
                artifact_ids: Vec::new(),
            });
            store.checkpoint_run(&mut run)?;
            on_progress(&json!({
                "searchRunId": run.id,
                "source": source,
                "phase": "skipped",
                "message": "Source was exhausted in the previous bounded page."
            }));
            continue;
        }
        if let Some(previous) = continuation_attempt.filter(|attempt| {
            matches!(attempt.status, runtime::SourceAttemptStatus::Partial)
                && attempt.coverage.next_cursor.is_none()
        }) {
            let reason = previous
                .coverage
                .truncated_reason
                .clone()
                .unwrap_or_else(|| "provider_result_window".to_string());
            warnings.push(format!(
                "{source}: previous partial result has no resumable cursor ({reason})"
            ));
            run.source_attempts.push(runtime::SourceAttempt {
                source: source.clone(),
                request: json!({
                    "continuedFromRunId": continuation_run.as_ref().map(|run| &run.id),
                    "action": "unresumable",
                }),
                started_at: runtime::now_iso8601(),
                completed_at: Some(runtime::now_iso8601()),
                status: runtime::SourceAttemptStatus::Partial,
                hit_count: previous.hit_count,
                returned_count: 0,
                coverage: runtime::SearchCoverage {
                    total_hits: previous.coverage.total_hits,
                    fetched: previous.coverage.fetched,
                    unique: previous.coverage.unique,
                    exhausted: false,
                    next_cursor: None,
                    truncated_reason: Some(reason),
                },
                quota: Value::Null,
                failure_code: Some("continuation_unavailable".to_string()),
                failure_message: Some(
                    "The provider did not expose a cursor beyond its result window.".to_string(),
                ),
                coverage_note: previous.coverage_note.clone(),
                artifact_ids: Vec::new(),
            });
            store.checkpoint_run(&mut run)?;
            continue;
        }
        let continuation_cursor =
            continuation_attempt.and_then(|attempt| attempt.coverage.next_cursor.clone());
        if mark_interrupted_attempts(&mut run, &source) {
            store.checkpoint_run(&mut run)?;
            on_progress(&json!({
                "searchRunId": run.id,
                "source": source,
                "phase": "restarting",
                "message": "An interrupted source attempt was checkpointed and will be retried."
            }));
        }
        let started_at = runtime::now_iso8601();
        let query_variants = protocol_query_variants_for(&protocol, &source);
        let query = query_variants
            .first()
            .map(|variant| variant.query.clone())
            .unwrap_or_else(|| protocol_query_for(&protocol, &source));
        let availability = adapter_availability(&source);
        if availability.status != "available" {
            let missing_credentials = availability.status == "missing_credentials";
            let failure_code = if missing_credentials {
                "credentials_missing"
            } else {
                "adapter_not_implemented"
            };
            let failure_message = if missing_credentials {
                "The requested source is unavailable because its API credential is not configured."
            } else {
                "The source adapter has not been migrated yet."
            };
            warnings.push(format!("{source}: {failure_message}"));
            run.source_attempts.push(runtime::SourceAttempt {
                source,
                request: json!({ "query": query, "maxResults": limit }),
                started_at,
                completed_at: Some(runtime::now_iso8601()),
                status: if missing_credentials {
                    runtime::SourceAttemptStatus::Unauthorised
                } else {
                    runtime::SourceAttemptStatus::Unavailable
                },
                hit_count: continuation_attempt.and_then(|previous| previous.hit_count),
                returned_count: 0,
                coverage: runtime::SearchCoverage {
                    total_hits: continuation_attempt
                        .and_then(|previous| previous.coverage.total_hits),
                    fetched: continuation_attempt
                        .map(|previous| previous.coverage.fetched)
                        .unwrap_or(0),
                    unique: continuation_attempt
                        .map(|previous| previous.coverage.unique)
                        .unwrap_or(0),
                    exhausted: false,
                    next_cursor: continuation_cursor,
                    truncated_reason: Some(failure_code.to_string()),
                },
                quota: Value::Null,
                failure_code: Some(failure_code.to_string()),
                failure_message: Some(failure_message.to_string()),
                coverage_note: Some(availability.coverage_note.to_string()),
                artifact_ids: Vec::new(),
            });
            store.checkpoint_run(&mut run)?;
            continue;
        }

        let source_rank_offset = record_source_ranks
            .values()
            .filter_map(|ranks| ranks.get(&source))
            .copied()
            .max()
            .unwrap_or(0);
        // Each variant keeps its own rank sequence, so a continuation page must
        // start after that variant's furthest known rank rather than after the
        // source-wide maximum.
        let variant_rank_offsets = query_variants
            .iter()
            .map(|variant| {
                let offset = record_variant_ranks
                    .values()
                    .filter_map(|ranks| ranks.get(&variant.kind))
                    .copied()
                    .max()
                    .unwrap_or(0);
                (variant.kind.clone(), offset)
            })
            .collect::<BTreeMap<_, _>>();

        run.source_attempts.push(runtime::SourceAttempt {
            source: source.clone(),
            request: json!({
                "preview": adapter_request_preview(&source, &query, limit),
                "timeWindow": protocol.draft.time_window,
                "cursor": continuation_cursor,
                "continuedFromRunId": continuation_run.as_ref().map(|run| &run.id),
            }),
            started_at: started_at.clone(),
            completed_at: None,
            status: runtime::SourceAttemptStatus::Running,
            hit_count: None,
            returned_count: 0,
            coverage: runtime::SearchCoverage::default(),
            quota: Value::Null,
            failure_code: None,
            failure_message: None,
            coverage_note: None,
            artifact_ids: Vec::new(),
        });
        planned.push(PlannedSource {
            attempt_index: run.source_attempts.len() - 1,
            source,
            query,
            variants: query_variants,
            cursor: continuation_cursor,
            source_rank_offset,
            variant_rank_offsets,
        });
    }
    if !planned.is_empty() {
        store.checkpoint_run(&mut run)?;
    }
    for entry in &planned {
        on_progress(&json!({
            "searchRunId": run.id,
            "source": entry.source,
            "phase": "started",
            "query": entry.query,
        }));
    }

    // ── Phase 2: fetch every planned source at once ────────────────────────
    //
    // The providers are independent services with independent rate limits, so
    // asking them one after another made a pass cost the *sum* of five provider
    // latencies and bought nothing. arXiv keeps its own process-wide two-second
    // request interval, which is what actually paces it; being called from here
    // does not change that.
    let variant_budget_overrides = input.variant_budgets.as_ref();
    let time_window = protocol.draft.time_window.clone();
    let sort_order = protocol.draft.sort_order.clone();
    let mut outcomes: Vec<Result<AdapterSearchOutcome, String>> = Vec::with_capacity(planned.len());
    std::thread::scope(|scope| {
        let workers = planned
            .iter()
            .map(|entry| {
                let time_window = time_window.as_str();
                let sort_order = sort_order.as_str();
                let stop = &stop;
                scope.spawn(move || {
                    search_source_with_audit(
                        &entry.variants,
                        &entry.source,
                        limit,
                        time_window,
                        sort_order,
                        entry.cursor.as_deref(),
                        variant_budget_overrides,
                        stop,
                    )
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            outcomes.push(worker.join().unwrap_or_else(|_| {
                Err("the source worker stopped before it returned a result".to_string())
            }));
        }
    });

    // ── Phase 3: persist, in protocol order ────────────────────────────────
    for (entry, outcome) in planned.iter().zip(outcomes) {
        let source = entry.source.clone();
        let continuation_attempt = continuation_attempts.get(&source);
        match outcome {
            Ok(mut outcome) => {
                let boolean_filtered =
                    local_boolean_filter(&protocol, &source, boolean_expression.as_ref())
                        .map_or(0, |expression| {
                            apply_local_boolean_filter(&mut outcome, expression)
                        });
                let mut artifact_ids = Vec::new();
                for provider_artifact in outcome.raw_artifacts {
                    let artifact = store.write_run_artifact(
                        &run.id,
                        &source,
                        &provider_artifact.kind,
                        &provider_artifact.extension,
                        &provider_artifact.media_type,
                        &provider_artifact.bytes,
                    )?;
                    artifact_ids.push(artifact.id.clone());
                    run.artifact_ids.push(artifact.id);
                }
                let artifact_bytes = serde_json::to_vec_pretty(&json!({
                    "query": entry.query,
                    "source": source,
                    "papers": outcome.papers,
                    // Positionally aligned with `papers`, so the normalised
                    // artifact stays a self-contained audit record of which
                    // query variant produced each paper at which rank.
                    "variantRanks": outcome.variant_ranks,
                    "warnings": outcome.warnings,
                    "request": outcome.request,
                    "hitCount": outcome.hit_count,
                    "coverage": outcome.coverage,
                    "quota": outcome.quota,
                    // Records the provider returned that fail booleanQuery on
                    // their own title and abstract. The raw provider artifacts
                    // above still hold them.
                    "booleanFilterDropped": boolean_filtered,
                }))
                .map_err(|error| error.to_string())?;
                let artifact = store.write_run_artifact(
                    &run.id,
                    &source,
                    "normalised-results",
                    "json",
                    "application/json",
                    &artifact_bytes,
                )?;
                artifact_ids.push(artifact.id.clone());
                run.artifact_ids.push(artifact.id.clone());
                let normalized: Value =
                    serde_json::from_slice(&artifact_bytes).map_err(|error| error.to_string())?;
                let papers = normalized["papers"].as_array().cloned().unwrap_or_default();
                let paper_variant_ranks = normalized["variantRanks"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let mut inserted_or_seen = 0_u64;
                for (source_index, paper) in papers.iter().enumerate() {
                    let record = canonical_record_from_remote(paper, &run.id, &artifact.id);
                    let persisted = store.upsert_canonical_record(&record)?;
                    let record_id = persisted.record.id.clone();
                    // Take the features from the *merged* record rather than
                    // from this observation: a later source can fill in a
                    // citation count or a fuller title that this one lacked.
                    record_features.insert(record_id.clone(), ranking_features(&persisted.record));
                    for merged_record_id in &persisted.merged_record_ids {
                        all_record_ids.remove(merged_record_id);
                        record_features.remove(merged_record_id);
                        if let Some(merged_ranks) = record_source_ranks.remove(merged_record_id) {
                            let target = record_source_ranks.entry(record_id.clone()).or_default();
                            for (ranked_source, rank) in merged_ranks {
                                target
                                    .entry(ranked_source)
                                    .and_modify(|current| *current = (*current).min(rank))
                                    .or_insert(rank);
                            }
                        }
                        if let Some(merged_ranks) = record_variant_ranks.remove(merged_record_id) {
                            let target = record_variant_ranks.entry(record_id.clone()).or_default();
                            for (ranked_variant, rank) in merged_ranks {
                                target
                                    .entry(ranked_variant)
                                    .and_modify(|current| *current = (*current).min(rank))
                                    .or_insert(rank);
                            }
                        }
                    }
                    let page_rank =
                        u32::try_from(source_index.saturating_add(1)).unwrap_or(u32::MAX);
                    let source_rank = entry.source_rank_offset.saturating_add(page_rank);
                    record_source_ranks
                        .entry(record_id.clone())
                        .or_default()
                        .entry(source.clone())
                        .and_modify(|rank| *rank = (*rank).min(source_rank))
                        .or_insert(source_rank);
                    for (variant_kind, variant_page_rank) in paper_variant_ranks
                        .get(source_index)
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                        .filter_map(|(kind, rank)| {
                            rank.as_u64()
                                .and_then(|rank| u32::try_from(rank).ok())
                                .map(|rank| (kind.clone(), rank))
                        })
                    {
                        let variant_rank = entry
                            .variant_rank_offsets
                            .get(&variant_kind)
                            .copied()
                            .unwrap_or(0)
                            .saturating_add(variant_page_rank);
                        record_variant_ranks
                            .entry(record_id.clone())
                            .or_default()
                            .entry(variant_kind)
                            .and_modify(|rank| *rank = (*rank).min(variant_rank))
                            .or_insert(variant_rank);
                    }
                    all_record_ids.insert(record_id);
                    inserted_or_seen = inserted_or_seen.saturating_add(1);
                }
                let source_warnings = outcome.warnings;
                warnings.extend(source_warnings.clone());
                if let Some(previous) = continuation_attempt {
                    outcome.coverage.fetched = previous
                        .coverage
                        .fetched
                        .saturating_add(outcome.coverage.fetched);
                    outcome.coverage.total_hits =
                        outcome.coverage.total_hits.or(previous.coverage.total_hits);
                    outcome.hit_count = outcome.hit_count.or(previous.hit_count);
                    outcome.coverage.unique = u64::try_from(
                        record_source_ranks
                            .values()
                            .filter(|ranks| ranks.contains_key(&source))
                            .count(),
                    )
                    .unwrap_or(u64::MAX);
                }
                if !outcome.coverage.exhausted {
                    warnings.push(format!(
                        "{source}: retrieval was not exhausted ({})",
                        outcome
                            .coverage
                            .truncated_reason
                            .as_deref()
                            .unwrap_or("unknown_reason")
                    ));
                }
                let status = if source_warnings.is_empty() && outcome.coverage.exhausted {
                    runtime::SourceAttemptStatus::Completed
                } else {
                    runtime::SourceAttemptStatus::Partial
                };
                let hit_count = outcome.hit_count;
                {
                    let attempt = run
                        .source_attempts
                        .get_mut(entry.attempt_index)
                        .expect("running attempt exists");
                    attempt.request = outcome.request;
                    attempt.completed_at = Some(runtime::now_iso8601());
                    attempt.status = status;
                    attempt.hit_count = hit_count;
                    attempt.returned_count = inserted_or_seen;
                    attempt.coverage = outcome.coverage;
                    attempt.quota = outcome.quota;
                    attempt.coverage_note = outcome.coverage_note;
                    attempt.artifact_ids = artifact_ids;
                }
                apply_fused_ranking(
                    &mut run,
                    &all_record_ids,
                    &record_source_ranks,
                    &record_variant_ranks,
                    &ranking_terms,
                    &record_features,
                    ranking_year,
                );
                store.checkpoint_run(&mut run)?;
                on_progress(&json!({
                    "searchRunId": run.id,
                    "source": source,
                    "phase": "completed",
                    "returnedCount": inserted_or_seen,
                    "hitCount": hit_count,
                }));
            }
            Err(error) => {
                // A stop is a user decision, not a provider fault: record it
                // under its own code so a cancelled run is never read back as a
                // broken adapter.
                let stopped = is_cancelled_error(&error);
                cancelled |= stopped;
                let failure_code = if stopped {
                    "cancelled"
                } else {
                    "adapter_request_failed"
                };
                let status = if stopped {
                    runtime::SourceAttemptStatus::Partial
                } else {
                    source_failure_status(&error)
                };
                warnings.push(format!("{source}: {error}"));
                let attempt = run
                    .source_attempts
                    .get_mut(entry.attempt_index)
                    .expect("running attempt exists");
                attempt.completed_at = Some(runtime::now_iso8601());
                attempt.status = status;
                attempt.failure_code = Some(failure_code.to_string());
                attempt.failure_message = Some(error.to_string());
                attempt.coverage = runtime::SearchCoverage {
                    total_hits: continuation_attempt
                        .and_then(|previous| previous.coverage.total_hits),
                    fetched: continuation_attempt
                        .map(|previous| previous.coverage.fetched)
                        .unwrap_or(0),
                    unique: continuation_attempt
                        .map(|previous| previous.coverage.unique)
                        .unwrap_or(0),
                    exhausted: false,
                    next_cursor: entry.cursor.clone(),
                    truncated_reason: Some(failure_code.to_string()),
                };
                store.checkpoint_run(&mut run)?;
                on_progress(&json!({
                    "searchRunId": run.id,
                    "source": source,
                    "phase": if stopped { "cancelled" } else { "failed" },
                    "message": error.to_string(),
                }));
            }
        }
    }
    let out_of_time = deadline_reached.load(Ordering::SeqCst);
    apply_fused_ranking(
        &mut run,
        &all_record_ids,
        &record_source_ranks,
        &record_variant_ranks,
        &ranking_terms,
        &record_features,
        ranking_year,
    );
    let latest_attempts = effective_protocol_sources(&protocol)
        .iter()
        .filter_map(|source| {
            run.source_attempts
                .iter()
                .rev()
                .find(|attempt| attempt.source.eq_ignore_ascii_case(source))
        })
        .collect::<Vec<_>>();
    let failures = latest_attempts
        .iter()
        .filter(|attempt| {
            matches!(
                attempt.status,
                runtime::SourceAttemptStatus::Unavailable
                    | runtime::SourceAttemptStatus::Unauthorised
                    | runtime::SourceAttemptStatus::RateLimited
                    | runtime::SourceAttemptStatus::Failed
            )
        })
        .count();
    let incomplete = latest_attempts.iter().any(|attempt| {
        matches!(attempt.status, runtime::SourceAttemptStatus::Partial)
            || !attempt.coverage.exhausted
    });
    run.status = if cancelled {
        // A stop is never `Failed` (the sources that ran are intact) and never
        // `Completed` (the rest never ran). `Partial` is also the only status
        // `continueRunId` accepts, so the run stays resumable.
        runtime::SearchRunStatus::Partial
    } else if !latest_attempts.is_empty() && failures == latest_attempts.len() {
        runtime::SearchRunStatus::Failed
    } else if failures > 0 || incomplete || !warnings.is_empty() {
        runtime::SearchRunStatus::Partial
    } else {
        runtime::SearchRunStatus::Completed
    };
    run.completed_at = Some(runtime::now_iso8601());
    if out_of_time {
        // Recorded as a warning rather than a note so it also reaches the tool
        // result: a caller that reads "partial" has to be able to tell a
        // deadline from a provider outage.
        warnings.push(format!(
            "Execution reached its {}-second time budget. Sources checkpointed before the deadline keep their records and cursors; continue this run, or raise {SEARCH_TIME_BUDGET_ENV}, to finish the remaining coverage.",
            deadline.as_secs()
        ));
    } else if cancelled {
        run.notes.push(
            "Execution was stopped by the user. Sources checkpointed before the stop keep their records and cursors; continue this run to finish the remaining coverage."
                .to_string(),
        );
    }
    run.notes.extend(warnings.clone());
    store.finish_run(&mut run)?;
    let mut record_preview = Vec::new();
    for ranked in run.ranked_records.iter().take(20) {
        if let Some(record) = store.load_canonical_record(&ranked.record_id)? {
            record_preview.push(json!({
                "id": ranked.record_id,
                "title": record.title,
                "authors": record.authors,
                "year": record.year,
                "venue": record.venue,
                "sourceRanks": ranked.source_ranks,
                "fusedScoreMicros": ranked.fused_score_micros,
            }));
        }
    }
    let recall = known_paper_recall(
        &store,
        &protocol.draft.known_key_papers,
        &run.record_ids,
        &BTreeSet::new(),
    )?;
    Ok(json!({
        "searchRun": run,
        "warnings": warnings,
        "cancelled": cancelled,
        "knownPaperRecall": recall,
        "recordPreview": record_preview,
        // Both notes used to direct the model at `ScreenDecision` and
        // `EvidenceCard`. Those types and their `append_*` writers exist in the
        // literature store, but no tool has ever exposed them, so the guidance
        // asked for objects the model had no way to create — it could only
        // hand-write the JSON into a reply and move on believing the screening
        // had been recorded. Describe what this payload is instead, and say
        // where screening evidence actually goes today.
        "recordPreviewNote": "Metadata samples from this SearchRun only. They record what the search returned, not any judgement about it.",
        "next": if cancelled {
            "The user stopped this run. Report the partial coverage as partial, and continue the run with continueRunId if the remaining sources are still wanted."
        } else {
            "Review the run and its canonical records before relying on them. Screening judgements belong in RetrievalEvidence, which binds each verdict to a quoted span; this payload stores none."
        }
    }))
}

/// The expression a source's records must be checked against locally: only
/// for a keyword source whose streams were compiled from `booleanQuery`. A
/// query the caller wrote for that source carries its own semantics and is
/// left alone, and boolean-capable sources already applied the expression over
/// fields (keywords, full text) a local title-and-abstract check cannot see.
fn local_boolean_filter<'a>(
    protocol: &runtime::SearchProtocol,
    source: &str,
    expression: Option<&'a crate::literature_boolean::BoolExpr>,
) -> Option<&'a crate::literature_boolean::BoolExpr> {
    let expression = expression?;
    let compiled = protocol_query_variants_for(protocol, source)
        .iter()
        .any(|variant| variant.kind.starts_with("boolean"));
    (crate::literature_boolean::evaluated_locally(source) && compiled).then_some(expression)
}

/// Keep only records whose title and abstract satisfy the expression; returns
/// how many were dropped. Ranks stay aligned with the records they describe,
/// and the drop is named in the attempt's coverage note.
fn apply_local_boolean_filter(
    outcome: &mut AdapterSearchOutcome,
    expression: &crate::literature_boolean::BoolExpr,
) -> usize {
    let keep = outcome
        .papers
        .iter()
        .map(|paper| {
            crate::literature_boolean::matches_text(
                expression,
                &format!("{} {}", paper.title, paper.summary),
            )
        })
        .collect::<Vec<_>>();
    let dropped = keep.iter().filter(|kept| !**kept).count();
    if dropped == 0 {
        return 0;
    }
    let returned = keep.len();
    let ranks_aligned = outcome.variant_ranks.len() == returned;
    let mut index = 0;
    outcome.papers.retain(|_| {
        index += 1;
        keep[index - 1]
    });
    if ranks_aligned {
        let mut index = 0;
        outcome.variant_ranks.retain(|_| {
            index += 1;
            keep[index - 1]
        });
    } else {
        outcome.variant_ranks.clear();
    }
    outcome.coverage.unique = u64::try_from(outcome.papers.len()).unwrap_or(u64::MAX);
    let note = format!(
        "{dropped} of {returned} records this keyword source returned do not satisfy booleanQuery in their title or abstract and were not kept; the raw provider response retains them."
    );
    outcome.coverage_note = Some(match outcome.coverage_note.take() {
        Some(existing) => format!("{existing} {note}"),
        None => note,
    });
    dropped
}

fn effective_protocol_sources(protocol: &runtime::SearchProtocol) -> Vec<String> {
    let mut sources = protocol
        .draft
        .databases
        .iter()
        .map(|source| source.trim().to_ascii_lowercase())
        .filter(|source| !source.is_empty())
        .collect::<Vec<_>>();
    if sources.is_empty() {
        sources.extend(
            protocol
                .draft
                .queries
                .keys()
                .map(|source| source.to_ascii_lowercase()),
        );
    }
    if sources.is_empty() {
        sources.extend(
            [
                "scopus",
                "openalex",
                "semantic-scholar",
                "crossref",
                "arxiv",
            ]
            .map(str::to_string),
        );
    }
    let mut seen = BTreeSet::new();
    sources.retain(|source| seen.insert(source.clone()));
    sources
}

fn latest_source_attempts(run: &runtime::SearchRun) -> BTreeMap<String, runtime::SourceAttempt> {
    let mut attempts = BTreeMap::new();
    for attempt in run.source_attempts.iter().rev() {
        attempts
            .entry(attempt.source.trim().to_ascii_lowercase())
            .or_insert_with(|| attempt.clone());
    }
    attempts
}

fn protocol_query_for(protocol: &runtime::SearchProtocol, source: &str) -> String {
    protocol
        .draft
        .queries
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(source))
        .map(|(_, query)| query.trim().to_string())
        .or_else(|| {
            protocol
                .draft
                .queries
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("default"))
                .map(|(_, query)| query.trim().to_string())
        })
        .filter(|query| !query.is_empty())
        .unwrap_or_else(|| protocol.draft.question.trim().to_string())
}

fn protocol_query_variants_for(
    protocol: &runtime::SearchProtocol,
    source: &str,
) -> Vec<runtime::SearchQueryVariant> {
    let mut variants = protocol
        .draft
        .query_variants
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(source))
        .map(|(_, variants)| variants.clone())
        .unwrap_or_default();
    if variants.is_empty() {
        variants.push(runtime::SearchQueryVariant {
            kind: "primary".to_string(),
            query: protocol_query_for(protocol, source),
            rationale: "Backwards-compatible protocol query.".to_string(),
            max_results: None,
        });
    }
    let mut seen = BTreeSet::new();
    variants.retain(|variant| {
        !variant.query.trim().is_empty()
            && seen.insert(
                variant
                    .query
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_ascii_lowercase(),
            )
    });
    variants
}

/// Which providers understand boolean grouping in their query parameter.
///
/// Crossref's `query` and Semantic Scholar's relevance `query` are bag-of-words
/// matchers: `OR` reaches them as an ordinary search term, so an expansion
/// written for them is not a second query at all, only a noisier copy of the
/// broad one — measured on Crossref, the broad form returned 4,457,483 works
/// and the expansion 4,751,848 — while still taking a third of the budget.
fn source_supports_boolean(source: &str) -> bool {
    matches!(source, "scopus" | "openalex" | "arxiv")
}

/// Which providers match a quoted string as a phrase rather than as words.
fn source_supports_phrase(source: &str) -> bool {
    matches!(source, "scopus" | "openalex" | "arxiv")
}

/// Which providers carry enough non-English records that asking them in the
/// caller's own language is a complementary stream rather than a dead request.
fn source_indexes_original_language(source: &str) -> bool {
    matches!(source, "openalex" | "crossref")
}

/// How many terms a recall-oriented conjunction may hold.
///
/// Every added term is another clause a record has to satisfy, and a question's
/// later terms are usually its least discriminative. Four is enough to pin the
/// topic without turning the query into an identity check on one paper.
const BROAD_CONJUNCTION_TERMS: usize = 4;

/// Scopus has no ranked bag-of-words mode: every term of its broad stream is a
/// required clause. A long question compiled term for term — thirteen ANDed
/// words — is the narrowest query of the plan rather than the broadest, so the
/// broad Scopus stream keeps only the most specific few.
const SCOPUS_BROAD_CONJUNCTION_TERMS: usize = 6;

/// The most discriminative terms first, capped.
fn leading_specific_terms(terms: &[String], cap: usize) -> Vec<String> {
    arxiv_terms_by_specificity(terms.to_vec())
        .into_iter()
        .take(cap)
        .collect()
}

fn plan_source_query_variants(question: &str, source: &str) -> Vec<runtime::SearchQueryVariant> {
    let source = source.trim().to_ascii_lowercase();
    let normalized = collapse_whitespace(question);
    if source == "arxiv" {
        return plan_arxiv_query_variants(question);
    }
    let compiled = compile_question(&normalized);
    let mut variants = Vec::new();
    if compiled.terms.is_empty() {
        // Nothing survived compilation: a question written in a language the
        // glossary could not translate at all. Only the indexes that carry the
        // caller's own language can answer it — the rest record an explicit
        // coverage gap instead of sending a token that matches nothing.
        if source_indexes_original_language(&source) && !compiled.original_terms.is_empty() {
            variants.push(runtime::SearchQueryVariant {
                kind: "original_language".to_string(),
                query: source_terms_query(&source, &compiled.original_terms, false),
                rationale: "The question could not be translated into the index language, so only sources carrying non-English records are asked."
                    .to_string(),
                max_results: None,
            });
        }
        return variants;
    }

    let broad_terms = leading_specific_terms(&compiled.terms, BROAD_CONJUNCTION_TERMS);
    let broad_query_terms = if source == "scopus" {
        leading_specific_terms(&compiled.terms, SCOPUS_BROAD_CONJUNCTION_TERMS)
    } else {
        compiled.terms.clone()
    };
    variants.push(runtime::SearchQueryVariant {
        kind: "broad_keywords".to_string(),
        query: source_terms_query(&source, &broad_query_terms, false),
        rationale: if compiled.translated {
            let mut rationale = format!(
                "High-recall content terms, translated from the caller's wording ({}).",
                compiled.original_terms.join(" ")
            );
            if !compiled.untranslated.is_empty() {
                // Silently dropping a term the caller wrote is how a search
                // looks thorough and is not. Name what was lost so the caller
                // can restate it.
                rationale.push_str(&format!(
                    " No index-language term is known for {}, so that part of the question was not searched — restate it in English to cover it.",
                    compiled.untranslated.join(", ")
                ));
            }
            rationale
        } else {
            "High-recall content terms with question scaffolding removed.".to_string()
        },
        max_results: None,
    });

    // A conjunction over only the discriminative terms is a genuinely narrower
    // ranking than the provider's own relevance order, so it is worth a stream
    // of its own — but only where the provider can parse one, and only when it
    // is not just the broad query written twice.
    if source_supports_boolean(&source) && compiled.terms.len() > broad_terms.len() {
        variants.push(runtime::SearchQueryVariant {
            kind: "precision_terms".to_string(),
            query: source_terms_query(&source, &broad_terms, true),
            rationale:
                "The most discriminative terms joined conjunctively; a precision supplement, never a replacement for the broad query."
                    .to_string(),
            max_results: None,
        });
    }

    // Quoting an interrogative sentence is a guaranteed miss — measured on
    // OpenAlex it returned zero works — so a phrase stream exists only when the
    // caller actually supplied a phrase, or wrote a title rather than a
    // question. A translated question has no phrase the index could match.
    if !compiled.translated && source_supports_phrase(&source) {
        if let Some(phrase) = compiled.phrase.as_deref() {
            variants.push(runtime::SearchQueryVariant {
                kind: "exact_phrase".to_string(),
                query: source_phrase_query(&source, phrase),
                rationale:
                    "The caller supplied a phrase or a title rather than a question, so an exact-phrase stream can identify the specific work."
                        .to_string(),
                max_results: None,
            });
        }
    }

    if source_supports_boolean(&source) {
        if let Some((term, alias)) = aliased_term(&compiled.terms) {
            variants.push(runtime::SearchQueryVariant {
                kind: "synonym_expansion".to_string(),
                query: source_alias_query(&source, &broad_terms, &term, &alias),
                rationale: format!(
                    "Keeps the topic conjunction and widens only `{term}` to `{alias}`, instead of disjoining every term in the question."
                ),
                max_results: None,
            });
        }
    }

    if compiled.translated && source_indexes_original_language(&source) {
        variants.push(runtime::SearchQueryVariant {
            kind: "original_language".to_string(),
            query: source_terms_query(&source, &compiled.original_terms, false),
            rationale:
                "The caller's own wording, for the records this index carries in that language."
                    .to_string(),
            max_results: None,
        });
    }

    let mut seen = BTreeSet::new();
    variants.retain(|variant| {
        !variant.query.trim().is_empty() && seen.insert(variant.query.trim().to_ascii_lowercase())
    });
    variants
}

/// Render content terms in the query language of one provider.
///
/// `conjunctive` asks for an explicit `AND` between the terms. Scopus is always
/// conjunctive: adjacent words inside `TITLE-ABS-KEY(...)` are a phrase there,
/// so a space-joined term list would silently become an eight-word phrase.
fn source_terms_query(source: &str, terms: &[String], conjunctive: bool) -> String {
    if terms.is_empty() {
        return String::new();
    }
    match source {
        "scopus" => format!("TITLE-ABS-KEY({})", terms.join(" AND ")),
        "semantic-scholar" => {
            collapse_whitespace(&terms.join(" ").replace(['-', '‐', '‑', '–', '—'], " "))
        }
        _ if conjunctive => terms.join(" AND "),
        _ => terms.join(" "),
    }
}

fn source_phrase_query(source: &str, phrase: &str) -> String {
    let phrase = collapse_whitespace(&phrase.replace('"', " "));
    match source {
        "scopus" => format!("TITLE-ABS-KEY(\"{}\")", scopus_phrase(&phrase)),
        "arxiv" => format!("all:\"{phrase}\""),
        _ => format!("\"{phrase}\""),
    }
}

fn source_alias_query(source: &str, core_terms: &[String], term: &str, alias: &str) -> String {
    let core = core_terms
        .iter()
        .filter(|candidate| candidate.as_str() != term)
        .cloned()
        .collect::<Vec<_>>();
    let expansion = format!("({term} OR {alias})");
    let clauses = core
        .into_iter()
        .chain(std::iter::once(expansion))
        .collect::<Vec<_>>()
        .join(" AND ");
    match source {
        "scopus" => format!("TITLE-ABS-KEY({clauses})"),
        "arxiv" => format!("all:({clauses})"),
        _ => clauses,
    }
}

/// arXiv's API indexes metadata, not reference lists or PDF/HTML body text.
/// A casual clue bundle must therefore discover candidates through a few
/// independent, metadata-plausible anchors and reserve citation, appendix, and
/// preprocessing details for the later full-text verification step. Joining
/// every clue with `AND` silently turns those body-only details into a
/// zero-result query.
fn plan_arxiv_query_variants(question: &str) -> Vec<runtime::SearchQueryVariant> {
    let explicit = question.trim();
    if explicit.is_empty() {
        return Vec::new();
    }
    if has_explicit_arxiv_syntax(explicit) {
        return vec![runtime::SearchQueryVariant {
            kind: "explicit_arxiv".to_string(),
            query: explicit.to_string(),
            rationale: "Caller-supplied arXiv field syntax is preserved byte-for-byte; it is not tokenized into a casual-query variant.".to_string(),
            max_results: None,
        }];
    }
    let normalized = collapse_whitespace(explicit);

    // One call must be able to carry both a precise conjunction and a second,
    // materially different one. The Deep-02 post-mortem showed twelve calls
    // buying only eleven distinct arXiv queries because each call compiled to a
    // single three-term conjunction.
    const MAX_DISCOVERY_VARIANTS: usize = 4;
    const TOPIC_CONJUNCTION_TERMS: usize = 3;
    let mut variants = Vec::new();
    let mut seen = BTreeSet::new();

    for identifier in arxiv_named_anchors(&normalized) {
        push_arxiv_discovery_anchor(
            &mut variants,
            &mut seen,
            MAX_DISCOVERY_VARIANTS,
            "named_anchor",
            format!("all:\"{identifier}\""),
            "One named dataset/person/corpus anchor for metadata discovery. Do not require unindexed citation or appendix clues here.",
        );
    }
    for phrase in quoted_arxiv_phrases(&normalized)
        .into_iter()
        .filter(|phrase| is_distinctive_arxiv_phrase(phrase))
    {
        push_arxiv_discovery_anchor(
            &mut variants,
            &mut seen,
            MAX_DISCOVERY_VARIANTS,
            "phrase_anchor",
            format!("all:\"{phrase}\""),
            "One distinctive phrase anchor for metadata discovery. Its relationship to the candidate is verified from full text later.",
        );
    }

    // Ranked most-discriminative first, so the conjunction keeps the terms that
    // actually narrow the search instead of the ones written first.
    let topic_terms = arxiv_topic_terms(&normalized);
    if !topic_terms.is_empty() {
        push_arxiv_discovery_anchor(
            &mut variants,
            &mut seen,
            MAX_DISCOVERY_VARIANTS,
            "topic_anchor",
            format!(
                "all:({})",
                topic_terms
                    .iter()
                    .take(TOPIC_CONJUNCTION_TERMS)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" AND ")
            ),
            "The most discriminative terms of the question. Citation, preprocessing, and recording-quality clues are verification-only because arXiv metadata does not index paper bodies.",
        );
    }
    // A three-way AND on rare terms can legitimately return nothing, and the
    // terms just outside the cut are often the ones that would have matched.
    // Keep the strongest anchor and pair it with the next tier so the second
    // conjunction explores a different region instead of a subset of the first.
    if topic_terms.len() > TOPIC_CONJUNCTION_TERMS {
        let mut alternate = vec![topic_terms[0].clone()];
        alternate.extend(
            topic_terms
                .iter()
                .skip(TOPIC_CONJUNCTION_TERMS)
                .take(TOPIC_CONJUNCTION_TERMS - 1)
                .cloned(),
        );
        push_arxiv_discovery_anchor(
            &mut variants,
            &mut seen,
            MAX_DISCOVERY_VARIANTS,
            "topic_alt_anchor",
            format!("all:({})", alternate.join(" AND ")),
            "The strongest anchor paired with the next tier of terms, so one call covers two materially different conjunctions rather than one.",
        );
    }

    if variants.is_empty() {
        let fallback = arxiv_terms_by_specificity(query_content_terms(&normalized))
            .into_iter()
            .take(TOPIC_CONJUNCTION_TERMS)
            .collect::<Vec<_>>()
            .join(" AND ");
        if !fallback.is_empty() {
            push_arxiv_discovery_anchor(
                &mut variants,
                &mut seen,
                MAX_DISCOVERY_VARIANTS,
                "topic_anchor",
                format!("all:({fallback})"),
                "Compact fallback metadata query.",
            );
        }
    }
    variants
}

fn push_arxiv_discovery_anchor(
    variants: &mut Vec<runtime::SearchQueryVariant>,
    seen: &mut BTreeSet<String>,
    limit: usize,
    kind: &str,
    query: String,
    rationale: &str,
) {
    if variants.len() < limit && seen.insert(query.trim().to_ascii_lowercase()) {
        variants.push(runtime::SearchQueryVariant {
            kind: kind.to_string(),
            query,
            rationale: rationale.to_string(),
            max_results: None,
        });
    }
}

fn has_explicit_arxiv_syntax(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    [
        "all:", "abs:", "ti:", "au:", "cat:", "co:", "jr:", "rn:", "id:",
    ]
    .iter()
    .any(|field| lower.contains(field))
}

fn quoted_arxiv_phrases(query: &str) -> Vec<String> {
    let mut phrases = Vec::new();
    let mut in_quote = false;
    let mut current = String::new();
    for character in query.chars() {
        if character == '"' {
            if in_quote {
                let phrase = collapse_whitespace(&current);
                if phrase.chars().count() >= 3 {
                    phrases.push(phrase);
                }
                current.clear();
            }
            in_quote = !in_quote;
        } else if in_quote {
            current.push(character);
        }
    }
    dedupe_query_atoms(phrases)
}

fn is_distinctive_arxiv_phrase(phrase: &str) -> bool {
    query_content_terms(phrase).len() >= 2 || looks_like_arxiv_named_anchor(phrase)
}

fn arxiv_named_anchors(query: &str) -> Vec<String> {
    let anchors = query
        .split(|character: char| !(character.is_alphanumeric() || character == '-'))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .filter(|token| looks_like_arxiv_named_anchor(token))
        .map(str::to_string)
        .collect::<Vec<_>>();
    dedupe_query_atoms(anchors)
}

fn looks_like_arxiv_named_anchor(token: &str) -> bool {
    let letters = token
        .chars()
        .filter(|character| character.is_ascii_alphabetic())
        .collect::<Vec<_>>();
    if letters.len() < 2 {
        return false;
    }
    let has_upper = letters
        .iter()
        .any(|character| character.is_ascii_uppercase());
    let all_upper = letters
        .iter()
        .all(|character| character.is_ascii_uppercase());
    let has_digit = token.chars().any(|character| character.is_ascii_digit());
    let has_hyphen = token.contains('-');
    let has_internal_upper = token
        .chars()
        .skip(1)
        .any(|character| character.is_ascii_uppercase());
    (all_upper && token.len() >= 2)
        || (has_upper && (has_digit || has_hyphen || has_internal_upper))
}

/// Words that appear in a large fraction of machine-learning abstracts and so
/// remove almost nothing from a conjunction. They stay usable — a query built
/// only from them is still better than no query — but they sort last, after any
/// term that actually narrows the result set.
const LOW_SPECIFICITY_TERMS: &[&str] = &[
    "advances",
    "algorithm",
    "algorithms",
    "analysis",
    "application",
    "applications",
    "approach",
    "approaches",
    "based",
    "better",
    "current",
    "data",
    "deep",
    "different",
    "effective",
    "efficient",
    "existing",
    "framework",
    "general",
    "high",
    "improve",
    "improved",
    "improves",
    "improving",
    "large",
    "latest",
    "learning",
    "low",
    "method",
    "methods",
    "model",
    "models",
    "network",
    "networks",
    "neural",
    "new",
    "novel",
    "paper",
    "performance",
    "problem",
    "problems",
    "progress",
    "recent",
    "research",
    "result",
    "results",
    "small",
    "study",
    "system",
    "systems",
    "task",
    "tasks",
    "toward",
    "towards",
    "train",
    "training",
    "used",
    "uses",
    "using",
    "via",
    "work",
];

/// How much a single term narrows an arXiv metadata search, higher is narrower.
///
/// arXiv exposes no term statistics, so this is a deliberately coarse proxy
/// rather than a real IDF. It answers one question — is this word worth a slot
/// in a three-way `AND`? — with three tiers, and nothing finer. Word length is
/// specifically *not* a signal: `evaluation` is no rarer than `retrieval`, and
/// scoring by length would reshuffle equally common terms on every query and
/// make the compiled request harder to read against the caller's own wording.
fn arxiv_term_specificity(term: &str) -> u8 {
    if LOW_SPECIFICITY_TERMS.contains(&term) {
        return 0;
    }
    // A hyphen or digit marks a compound or versioned technical token —
    // `off-policy`, `sim2real`, `d4rl` — which is nearly always narrower than a
    // plain English word.
    if term.contains('-') || term.chars().any(|character| character.is_ascii_digit()) {
        return 2;
    }
    1
}

/// Order a query's content terms most-discriminative first, preserving the
/// caller's order within a tier.
///
/// The compiler used to keep whichever three terms the caller happened to write
/// first, which deleted exactly the words a clue is built from: a search for
/// "random network ensemble disagreement imitation learning demonstrations
/// bounded" went out as `all:(random AND network AND ensemble)` while
/// `disagreement` and `bounded` — the only terms that distinguish the wanted
/// paper from thousands of others — were dropped before the request was made.
fn arxiv_terms_by_specificity(terms: Vec<String>) -> Vec<String> {
    let mut ranked = terms;
    // Stable, so a caller's own ordering still decides between terms the
    // heuristic cannot separate.
    ranked.sort_by_key(|term| std::cmp::Reverse(arxiv_term_specificity(term)));
    ranked
}

fn arxiv_topic_terms(query: &str) -> Vec<String> {
    const VERIFICATION_ONLY_TERMS: &[&str] = &[
        "actual",
        "appendix",
        "citation",
        "citations",
        "cited",
        "cites",
        "excluded",
        "frame",
        "half",
        "labeled",
        "labelled",
        "nominal",
        "preprocess",
        "preprocessing",
        "punctuation",
        "rate",
        "recording",
        "recordings",
        "reference",
        "references",
        "session",
        "sessions",
        "transcript",
        "transcripts",
        "weakly",
    ];
    let quoted_terms = quoted_arxiv_phrases(query)
        .into_iter()
        .flat_map(|phrase| query_content_terms(&phrase))
        .collect::<BTreeSet<_>>();
    let named_terms = arxiv_named_anchors(query)
        .into_iter()
        .flat_map(|anchor| query_content_terms(&anchor))
        .collect::<BTreeSet<_>>();
    // arXiv indexes English metadata only, so a question written in another
    // language has to reach it through the glossary or not at all — an
    // untranslated CJK term matches nothing and would still occupy a slot in
    // the three-way conjunction.
    let (terms, _) = translate_terms(&query_content_terms(query));
    arxiv_terms_by_specificity(
        terms
            .into_iter()
            .filter(|term| {
                !VERIFICATION_ONLY_TERMS.contains(&term.as_str())
                    && !quoted_terms.contains(term)
                    && !named_terms.contains(term)
            })
            .collect(),
    )
}

fn dedupe_query_atoms(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .filter(|value| seen.insert(value.to_ascii_lowercase()))
        .collect()
}

/// Words that frame a request for literature rather than name its topic.
/// `Which papers study X, including Y?` is about X and Y; left in, `papers`,
/// `study` and `including` became required terms of every conjunctive stream
/// (`all:(time-series AND papers AND continual)`). Only words that are almost
/// never the subject of a search belong here — `survey` and `review` do not,
/// because asking for surveys is a real constraint.
const QUESTION_SCAFFOLDING: &[&str] = &[
    "paper",
    "papers",
    "article",
    "articles",
    "publication",
    "publications",
    "literature",
    "study",
    "studies",
    "studied",
    "studying",
    "including",
    "include",
    "includes",
    "regarding",
    "concerning",
    "related",
    "relevant",
    "find",
    "identify",
    "list",
];

fn is_stopword(term: &str) -> bool {
    STOPWORDS.contains(&term) || QUESTION_SCAFFOLDING.contains(&term)
}

/// Function words that carry no retrieval signal. Removing them is what lets a
/// three-term conjunction spend its slots on the words the question is about.
const STOPWORDS: &[&str] = &[
    "a", "about", "across", "after", "against", "all", "also", "among", "an", "and", "any", "are",
    "as", "at", "be", "been", "before", "being", "both", "but", "by", "can", "could", "did", "do",
    "does", "done", "during", "each", "for", "from", "had", "has", "have", "he", "her", "his",
    "how", "i", "if", "in", "into", "is", "it", "its", "may", "me", "might", "more", "most",
    "much", "must", "my", "no", "not", "of", "on", "only", "or", "other", "our", "over", "same",
    "shall", "she", "should", "so", "some", "such", "than", "that", "the", "their", "them", "then",
    "there", "these", "they", "this", "those", "to", "under", "until", "upon", "us", "use", "very",
    "was", "we", "were", "what", "when", "where", "which", "while", "who", "why", "will", "with",
    "would", "you", "your",
];

/// CJK particles and question scaffolding. The same role as [`STOPWORDS`], and
/// also the anchor points segmentation falls back to: a particle is a reliable
/// term boundary even when the words around it are not in the glossary.
const CJK_STOPWORDS: &[&str] = &[
    "的",
    "了",
    "和",
    "与",
    "及",
    "在",
    "对",
    "中",
    "是",
    "有",
    "为",
    "以",
    "上",
    "下",
    "之",
    "其",
    "该",
    "这",
    "那",
    "等",
    "或",
    "并",
    "而",
    "也",
    "都",
    "被",
    "把",
    "给",
    "从",
    "到",
    "向",
    "于",
    "个",
    "我",
    "你",
    "他",
    "她",
    "它",
    "们",
    "什么",
    "如何",
    "怎样",
    "怎么",
    "是否",
    "能否",
    "可以",
    "进行",
    "使用",
    "基于",
    "关于",
    "通过",
    "一种",
    "一个",
    "哪些",
    "有没有",
    "请",
];

/// Research vocabulary in the language the caller may write in, mapped to the
/// language the metadata indexes actually carry.
///
/// Scopus, OpenAlex, Crossref, Semantic Scholar and arXiv index English titles
/// and abstracts. Chinese has no word delimiters, so an untranslated Chinese
/// question reaches them as one sentence-long token that matches nothing —
/// measured against OpenAlex, the compiled query returned zero works. This is
/// deliberately a research glossary and not a general dictionary: it covers the
/// vocabulary research questions are built from, and the caller is told
/// explicitly which part of the question it could not cover.
///
/// Order does not matter — segmentation always takes the longest entry that
/// matches at a position, so `大语言模型` wins over `模型`.
const CJK_RESEARCH_GLOSSARY: &[(&str, &str)] = &[
    ("大语言模型", "large language model"),
    ("语言模型", "language model"),
    ("检索增强生成", "retrieval augmented generation"),
    ("检索增强", "retrieval augmented"),
    ("深度学习", "deep learning"),
    ("机器学习", "machine learning"),
    ("强化学习", "reinforcement learning"),
    ("迁移学习", "transfer learning"),
    ("联邦学习", "federated learning"),
    ("对比学习", "contrastive learning"),
    ("表示学习", "representation learning"),
    ("监督学习", "supervised learning"),
    ("自监督", "self-supervised"),
    ("半监督", "semi-supervised"),
    ("无监督", "unsupervised"),
    ("卷积神经网络", "convolutional neural network"),
    ("图神经网络", "graph neural network"),
    ("循环神经网络", "recurrent neural network"),
    ("生成对抗网络", "generative adversarial network"),
    ("神经网络", "neural network"),
    ("注意力机制", "attention mechanism"),
    ("注意力", "attention"),
    ("变换器", "transformer"),
    ("知识图谱", "knowledge graph"),
    ("知识蒸馏", "knowledge distillation"),
    ("思维链", "chain of thought"),
    ("多模态", "multimodal"),
    ("扩散模型", "diffusion model"),
    ("大模型", "large model"),
    ("微调", "fine-tuning"),
    ("预训练", "pretraining"),
    ("提示词", "prompt"),
    ("提示", "prompt"),
    ("幻觉", "hallucination"),
    ("对齐", "alignment"),
    ("智能体", "agent"),
    ("多智能体", "multi-agent"),
    ("计算机视觉", "computer vision"),
    ("自然语言处理", "natural language processing"),
    ("语音识别", "speech recognition"),
    ("目标检测", "object detection"),
    ("图像分割", "image segmentation"),
    ("医学影像", "medical imaging"),
    ("可解释性", "interpretability"),
    ("鲁棒性", "robustness"),
    ("泛化", "generalization"),
    ("优化", "optimization"),
    ("算法", "algorithm"),
    ("模型", "model"),
    ("方法", "method"),
    ("框架", "framework"),
    ("架构", "architecture"),
    ("系统", "system"),
    ("网络", "network"),
    ("数据集", "dataset"),
    ("数据", "data"),
    ("实验", "experiment"),
    ("评估", "evaluation"),
    ("评价", "evaluation"),
    ("基准", "benchmark"),
    ("指标", "metric"),
    ("性能", "performance"),
    ("效率", "efficiency"),
    ("准确率", "accuracy"),
    ("精度", "accuracy"),
    ("训练", "training"),
    ("推理", "inference"),
    ("预测", "prediction"),
    ("分类", "classification"),
    ("回归", "regression"),
    ("聚类", "clustering"),
    ("特征", "feature"),
    ("嵌入", "embedding"),
    ("检索", "retrieval"),
    ("搜索", "search"),
    ("排序", "ranking"),
    ("推荐系统", "recommender system"),
    ("推荐", "recommendation"),
    ("问答", "question answering"),
    ("摘要", "summarization"),
    ("翻译", "translation"),
    ("生成", "generation"),
    ("综述", "survey"),
    ("研究", "research"),
    ("分析", "analysis"),
    ("应用", "application"),
    ("挑战", "challenge"),
    ("进展", "advances"),
    ("最新", "recent"),
    ("语义通信", "semantic communication"),
    ("通信", "communication"),
    ("无线", "wireless"),
    ("信道", "channel"),
    ("频谱", "spectrum"),
    ("波束成形", "beamforming"),
    ("天线", "antenna"),
    ("调制", "modulation"),
    ("编码", "coding"),
    ("卫星", "satellite"),
    ("边缘计算", "edge computing"),
    ("云计算", "cloud computing"),
    ("物联网", "internet of things"),
    ("机器人", "robot"),
    ("机械臂", "manipulator"),
    ("导航", "navigation"),
    ("定位", "localization"),
    ("控制", "control"),
    ("规划", "planning"),
    ("感知", "perception"),
    ("自动驾驶", "autonomous driving"),
    ("无人机", "unmanned aerial vehicle"),
    ("风力发电", "wind power"),
    ("风电", "wind power"),
    ("故障诊断", "fault diagnosis"),
    ("异常检测", "anomaly detection"),
    ("时间序列", "time series"),
    ("预测性维护", "predictive maintenance"),
    ("传感器", "sensor"),
    ("信号处理", "signal processing"),
    ("蛋白质", "protein"),
    ("材料", "material"),
    ("量子", "quantum"),
    ("隐私", "privacy"),
    ("安全", "security"),
    ("攻击", "attack"),
    ("防御", "defense"),
    ("压缩", "compression"),
    ("量化", "quantization"),
    ("剪枝", "pruning"),
    ("加速", "acceleration"),
    ("硬件", "hardware"),
    ("芯片", "chip"),
    ("并行", "parallel"),
    ("分布式", "distributed"),
    ("数据库", "database"),
    ("软件", "software"),
    ("代码", "code"),
    ("文献", "literature"),
    ("论文", "paper"),
    ("引用", "citation"),
];

/// One caller question, compiled into the form the providers can answer.
#[derive(Debug, Clone, Default)]
struct CompiledQuestion {
    /// Content terms in the index language, caller order preserved.
    terms: Vec<String>,
    /// The caller's own terms, kept when they differ from `terms` so an index
    /// that does carry non-English records can still be asked in the original
    /// language.
    original_terms: Vec<String>,
    /// A phrase the caller quoted explicitly, or the whole question when it
    /// reads as a title rather than as a question.
    phrase: Option<String>,
    /// True when `terms` is a glossary translation rather than the caller's own
    /// words.
    translated: bool,
    /// Caller content the glossary could not translate. A partial translation
    /// is still worth searching, but the caller has to be told what was lost.
    untranslated: Vec<String>,
}

/// Longest glossary entry that starts at the front of `text`.
fn longest_glossary_prefix(text: &str) -> Option<(&'static str, &'static str)> {
    CJK_RESEARCH_GLOSSARY
        .iter()
        .filter(|(term, _)| text.starts_with(*term))
        .max_by_key(|(term, _)| term.chars().count())
        .copied()
}

fn longest_cjk_stopword_prefix(text: &str) -> Option<&'static str> {
    CJK_STOPWORDS
        .iter()
        .filter(|word| text.starts_with(**word))
        .max_by_key(|word| word.chars().count())
        .copied()
}

/// Split one run of CJK characters into terms.
///
/// Chinese writes no spaces, so the generic tokenizer returns the whole run as
/// a single token. Segmentation takes the longest known research term at each
/// position, treats particles as boundaries, and keeps everything else as one
/// unknown run rather than inventing character n-grams that no index would
/// match anyway.
fn segment_cjk_run(run: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut unknown = String::new();
    let mut rest = run;
    while !rest.is_empty() {
        if let Some((term, _)) = longest_glossary_prefix(rest) {
            if !unknown.is_empty() {
                terms.push(std::mem::take(&mut unknown));
            }
            terms.push(term.to_string());
            rest = &rest[term.len()..];
            continue;
        }
        if let Some(stopword) = longest_cjk_stopword_prefix(rest) {
            if !unknown.is_empty() {
                terms.push(std::mem::take(&mut unknown));
            }
            rest = &rest[stopword.len()..];
            continue;
        }
        let mut characters = rest.chars();
        if let Some(character) = characters.next() {
            unknown.push(character);
            rest = characters.as_str();
        }
    }
    if !unknown.is_empty() {
        terms.push(unknown);
    }
    terms
}

fn query_content_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |term: String, terms: &mut Vec<String>| {
        if !term.is_empty() && seen.insert(term.clone()) {
            terms.push(term);
        }
    };
    for token in query
        .split(|character: char| !(character.is_alphanumeric() || character == '-'))
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        let normalized = token.trim_matches('-').to_lowercase();
        if normalized.is_empty() {
            continue;
        }
        if !contains_cjk(&normalized) {
            if !is_stopword(&normalized) {
                push(normalized, &mut terms);
            }
            continue;
        }
        // A mixed token such as `Transformer模型` splits at the script
        // boundary; each side is then tokenized by its own rules.
        for part in split_script_runs(&normalized) {
            if contains_cjk(&part) {
                for term in segment_cjk_run(&part) {
                    push(term, &mut terms);
                }
            } else if !is_stopword(&part) {
                push(part, &mut terms);
            }
        }
    }
    terms
}

/// Split a token at CJK/non-CJK boundaries, keeping each run intact.
fn split_script_runs(token: &str) -> Vec<String> {
    let mut runs = Vec::new();
    let mut current = String::new();
    let mut current_is_cjk = None;
    for character in token.chars() {
        let is_cjk = contains_cjk(&character.to_string());
        if current_is_cjk != Some(is_cjk) && !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
        current_is_cjk = Some(is_cjk);
        current.push(character);
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

/// Compile the caller's question into provider-facing terms, translating it
/// into the index language when it was not written in one.
fn compile_question(normalized: &str) -> CompiledQuestion {
    let raw_terms = query_content_terms(normalized);
    let phrase = quoted_arxiv_phrases(normalized)
        .into_iter()
        .find(|phrase| is_distinctive_arxiv_phrase(phrase))
        .or_else(|| title_like_phrase(normalized));
    if !raw_terms.iter().any(|term| contains_cjk(term)) {
        return CompiledQuestion {
            terms: raw_terms.clone(),
            original_terms: raw_terms,
            phrase,
            translated: false,
            untranslated: Vec::new(),
        };
    }
    let (terms, untranslated) = translate_terms(&raw_terms);
    CompiledQuestion {
        terms,
        original_terms: raw_terms,
        phrase,
        translated: true,
        untranslated,
    }
}

/// Map segmented terms into the index language, returning the translated terms
/// and the caller terms the glossary could not cover.
///
/// Terms that are already in the index language pass through untouched, so a
/// mixed question such as `Transformer 的 长上下文 能力` keeps `transformer`.
fn translate_terms(terms: &[String]) -> (Vec<String>, Vec<String>) {
    let mut translated = Vec::new();
    let mut untranslated = Vec::new();
    let mut seen = BTreeSet::new();
    for term in terms {
        if !contains_cjk(term) {
            if seen.insert(term.clone()) {
                translated.push(term.clone());
            }
            continue;
        }
        match CJK_RESEARCH_GLOSSARY
            .iter()
            .find(|(source, _)| source == term)
        {
            Some((_, english)) => {
                for word in english.split_whitespace() {
                    if seen.insert(word.to_string()) {
                        translated.push(word.to_string());
                    }
                }
            }
            None => untranslated.push(term.clone()),
        }
    }
    (translated, untranslated)
}

/// A question that reads as a title — no interrogative scaffolding, no question
/// mark, few enough words to be one — is worth sending as an exact phrase,
/// because that is how a caller identifies a specific paper. A real question is
/// not: measured against OpenAlex, quoting a full interrogative sentence
/// returned zero works while its keyword form returned 27,589.
fn title_like_phrase(normalized: &str) -> Option<String> {
    let trimmed = normalized.trim().trim_matches('"').trim();
    if trimmed.is_empty() || trimmed.contains('?') || trimmed.contains('？') {
        return None;
    }
    let words = trimmed.split_whitespace().count();
    if !(2..=12).contains(&words) {
        return None;
    }
    let first = trimmed
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_matches(|character: char| !character.is_alphanumeric())
        .to_ascii_lowercase();
    const INTERROGATIVES: &[&str] = &[
        "how",
        "what",
        "which",
        "who",
        "when",
        "where",
        "why",
        "is",
        "are",
        "do",
        "does",
        "did",
        "can",
        "could",
        "should",
        "would",
        "find",
        "search",
        "compare",
        "explain",
        "summarize",
    ];
    if INTERROGATIVES.contains(&first.as_str()) {
        return None;
    }
    Some(trimmed.to_string())
}

/// Terminology and spelling aliases worth a second, *narrow* query.
///
/// The expansion is `core terms AND (term OR alias)`, never a flat `OR` over
/// every term in the question: measured against OpenAlex, the flat form matched
/// 82,736,946 works — effectively the whole index — while still consuming a
/// third of the source's result budget.
const TERM_ALIASES: &[(&str, &str)] = &[
    ("evaluation", "assessment"),
    ("assessment", "evaluation"),
    ("method", "approach"),
    ("methods", "approaches"),
    ("effect", "impact"),
    ("behavior", "behaviour"),
    ("behaviour", "behavior"),
    ("optimization", "optimisation"),
    ("optimisation", "optimization"),
    ("retrieval", "search"),
    ("search", "retrieval"),
    ("paper", "literature"),
    ("robot", "robotics"),
    ("hallucination", "factuality"),
    ("pretraining", "pre-training"),
    ("fine-tuning", "finetuning"),
    ("multimodal", "multi-modal"),
];

/// The one term in `terms` that has an alias, with that alias.
fn aliased_term(terms: &[String]) -> Option<(String, String)> {
    terms.iter().find_map(|term| {
        TERM_ALIASES
            .iter()
            .find(|(candidate, _)| candidate == term)
            .map(|(_, alias)| (term.clone(), (*alias).to_string()))
    })
}

fn contains_cjk(value: &str) -> bool {
    value.chars().any(|character| {
        matches!(
            character as u32,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        )
    })
}

fn source_has_completed_attempt(run: &runtime::SearchRun, source: &str) -> bool {
    run.source_attempts.iter().rev().any(|attempt| {
        attempt.source.eq_ignore_ascii_case(source)
            && matches!(
                attempt.status,
                runtime::SourceAttemptStatus::Completed | runtime::SourceAttemptStatus::Partial
            )
    })
}

/// The terms a candidate title is scored against.
///
/// A translated question is scored both ways: the index-language terms match
/// the English literature, and the caller's own terms match the records an
/// index carries in that language. Taking the better of the two keeps the
/// `original_language` stream from being re-ranked out of the result it was
/// added to find.
#[derive(Debug, Clone, Default)]
struct RankingTerms {
    index_language: Vec<String>,
    original_language: Vec<String>,
}

impl RankingTerms {
    fn from_question(question: &str) -> Self {
        let compiled = compile_question(&collapse_whitespace(question));
        Self {
            index_language: compiled.terms,
            original_language: compiled.original_terms,
        }
    }

    fn is_empty(&self) -> bool {
        self.index_language.is_empty() && self.original_language.is_empty()
    }
}

/// What re-ranking knows about one candidate.
#[derive(Debug, Clone, Default)]
struct RankingFeatures {
    title: String,
    year: Option<u32>,
    cited_by: Option<u64>,
}

fn ranking_features(record: &runtime::CanonicalRecord) -> RankingFeatures {
    RankingFeatures {
        title: record.title.clone(),
        year: record.year,
        cited_by: record.metadata["legacyKernel"]["citedBy"].as_u64(),
    }
}

/// Citations per year, mapped onto a coarse ladder.
///
/// A smooth curve would claim a precision this number does not have: indexes
/// disagree on counts, coverage of recent work lags by months, and every count
/// is a point-in-time observation copied out of one provider's response. The
/// ladder answers only "is this much more cited than is typical for its age",
/// which is all that is needed to break a tie between provider rank positions.
const IMPACT_LADDER: &[(u64, u32)] = &[
    (1, 100),
    (3, 200),
    (10, 350),
    (30, 500),
    (100, 700),
    (300, 850),
    (1_000, 1_000),
];

fn impact_millis(features: &RankingFeatures, current_year: u32) -> Option<u32> {
    // Absent is unknown, not zero. arXiv publishes no citation count at all, so
    // treating absence as zero would demote every preprint the moment citation
    // weight was introduced.
    let cited_by = features.cited_by?;
    let age_years = features
        .year
        .map_or(1, |year| u64::from(current_year.saturating_sub(year)) + 1)
        .max(1);
    let per_year = cited_by / age_years;
    Some(
        IMPACT_LADDER
            .iter()
            .filter(|(threshold, _)| per_year >= *threshold)
            .map(|(_, score)| *score)
            .next_back()
            .unwrap_or(0),
    )
}

/// Share of the question's content terms that appear in a title, in thousandths.
fn title_coverage_millis(title: &str, terms: &RankingTerms) -> u32 {
    let haystack = format!(
        " {} ",
        collapse_whitespace(
            &title
                .chars()
                .map(|character| if character.is_alphanumeric() {
                    character.to_ascii_lowercase()
                } else {
                    ' '
                })
                .collect::<String>()
        )
    );
    let coverage = |candidates: &[String]| -> u32 {
        if candidates.is_empty() {
            return 0;
        }
        let matched = candidates
            .iter()
            .filter(|term| {
                if contains_cjk(term) {
                    // CJK titles carry no word separators, so the padded form
                    // could never match.
                    return haystack.contains(term.as_str());
                }
                let normalized = collapse_whitespace(
                    &term
                        .chars()
                        .map(|character| {
                            if character.is_alphanumeric() {
                                character
                            } else {
                                ' '
                            }
                        })
                        .collect::<String>(),
                );
                if normalized.is_empty() {
                    return false;
                }
                // `model` and `Models` are the same term to a reader and to the
                // provider's own stemmer, but not to a substring match — and
                // the plural is exactly how titles are usually written. This is
                // deliberately only the `-s` case: coverage is a soft ranking
                // signal, and a real stemmer would conflate words the question
                // meant to distinguish.
                let plural = format!("{normalized}s");
                let singular = normalized.strip_suffix('s').unwrap_or(&normalized);
                haystack.contains(&format!(" {normalized} "))
                    || haystack.contains(&format!(" {plural} "))
                    || haystack.contains(&format!(" {singular} "))
            })
            .count();
        u32::try_from(matched.saturating_mul(1_000) / candidates.len()).unwrap_or(1_000)
    };
    coverage(&terms.index_language).max(coverage(&terms.original_language))
}

/// Reciprocal-rank fusion across sources, then re-ranking by topical relevance.
///
/// Fusion alone is not enough. It combines *rankings*, so its only signal is
/// agreement between providers — and Scopus, OpenAlex, Crossref and arXiv agree
/// far less than they appear to, because they index different corpora. With no
/// agreement to weigh, every source's rank-1 record scores identically and the
/// merged order is a round-robin over the provider lists. Measured on
/// `retrieval augmented generation for large language models`, that put a
/// Wiley volume's front matter first and the field's most-cited survey — 704
/// citations — third, purely because Crossref had listed the front matter first.
///
/// Re-ranking multiplies the fusion score by how well the record answers the
/// question that was asked. Fusion still decides between records the question
/// cannot separate, and a record two providers both returned still outscores
/// one only a single provider found.
fn apply_fused_ranking(
    run: &mut runtime::SearchRun,
    all_record_ids: &BTreeSet<String>,
    source_ranks: &BTreeMap<String, BTreeMap<String, u32>>,
    variant_ranks: &BTreeMap<String, BTreeMap<String, u32>>,
    terms: &RankingTerms,
    features: &BTreeMap<String, RankingFeatures>,
    current_year: u32,
) {
    const RRF_K: u64 = 60;
    const SCORE_SCALE: u64 = 1_000_000_000;
    /// Neutral multiplier, in thousandths. A record with no matching title term
    /// and no citation record keeps exactly its fusion score.
    const RELEVANCE_BASE: u64 = 1_000;
    let mut ranked = all_record_ids
        .iter()
        .map(|record_id| {
            let ranks = source_ranks.get(record_id).cloned().unwrap_or_default();
            let fused_score_micros = ranks.values().fold(0_u64, |score, rank| {
                score.saturating_add(SCORE_SCALE / RRF_K.saturating_add(u64::from(*rank)))
            });
            let record_features = features.get(record_id).cloned().unwrap_or_default();
            let signals = runtime::RankingSignals {
                title_coverage_millis: if terms.is_empty() {
                    0
                } else {
                    title_coverage_millis(&record_features.title, terms)
                },
                impact_millis: impact_millis(&record_features, current_year),
            };
            let multiplier = RELEVANCE_BASE
                .saturating_add(u64::from(signals.title_coverage_millis))
                .saturating_add(u64::from(signals.impact_millis.unwrap_or(0)));
            runtime::SearchRecordRank {
                record_id: record_id.clone(),
                source_ranks: ranks,
                variant_ranks: variant_ranks.get(record_id).cloned().unwrap_or_default(),
                fused_score_micros,
                ranking_score_micros: fused_score_micros
                    .saturating_mul(multiplier)
                    .saturating_div(RELEVANCE_BASE),
                ranking_signals: signals,
            }
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .ranking_score_micros
            .cmp(&left.ranking_score_micros)
            .then_with(|| right.fused_score_micros.cmp(&left.fused_score_micros))
            .then_with(|| {
                let left_best = left
                    .source_ranks
                    .values()
                    .copied()
                    .min()
                    .unwrap_or(u32::MAX);
                let right_best = right
                    .source_ranks
                    .values()
                    .copied()
                    .min()
                    .unwrap_or(u32::MAX);
                left_best.cmp(&right_best)
            })
            .then_with(|| left.record_id.cmp(&right.record_id))
    });
    run.record_ids = ranked
        .iter()
        .map(|ranked| ranked.record_id.clone())
        .collect();
    run.ranked_records = ranked;
}

/// The year re-ranking normalises citation counts against.
fn current_year() -> u32 {
    runtime::now_iso8601()
        .get(0..4)
        .and_then(|year| year.parse().ok())
        .unwrap_or(2026)
}

fn mark_interrupted_attempts(run: &mut runtime::SearchRun, source: &str) -> bool {
    let mut changed = false;
    for attempt in &mut run.source_attempts {
        if attempt.source.eq_ignore_ascii_case(source)
            && attempt.status == runtime::SourceAttemptStatus::Running
        {
            attempt.status = runtime::SourceAttemptStatus::Failed;
            attempt.completed_at = Some(runtime::now_iso8601());
            attempt.failure_code = Some("interrupted".to_string());
            attempt.failure_message = Some(
                "The application stopped before this source attempt completed; a resumed run retried it."
                    .to_string(),
            );
            changed = true;
        }
    }
    changed
}

fn is_cancelled_error(error: &str) -> bool {
    error.contains(CANCELLED_ERROR)
}

fn source_failure_status(error: &str) -> runtime::SourceAttemptStatus {
    let normalized = error.to_ascii_lowercase();
    // Status codes are whole tokens. Errors quote the request URL, and the
    // OpenAlex gateway host (`1312640372-…`) contains "403" as a substring,
    // which filed a TLS failure as missing authorisation.
    let has_code = |code: &str| {
        normalized
            .split(|character: char| !character.is_ascii_alphanumeric())
            .any(|token| token == code)
    };
    if normalized.contains("api key") || has_code("401") || has_code("403") {
        runtime::SourceAttemptStatus::Unauthorised
    } else if has_code("429") || normalized.contains("rate limit") || normalized.contains("quota") {
        runtime::SourceAttemptStatus::RateLimited
    } else {
        runtime::SourceAttemptStatus::Failed
    }
}

fn canonical_record_from_remote(
    paper: &Value,
    search_run_id: &str,
    artifact_id: &str,
) -> runtime::CanonicalRecord {
    let title = record_title(paper);
    let doi = non_empty(record_str(paper, "doi"));
    let arxiv_id = non_empty(record_str(paper, "arxivId"));
    let remote_id = non_empty(record_str(paper, "id"));
    let scopus_id = remote_id
        .as_deref()
        .and_then(|id| id.strip_prefix("scopus:"))
        .map(str::to_string);
    let source = non_empty(record_str(paper, "source")).unwrap_or_else(|| "unknown".to_string());
    let mut source_ids = std::collections::BTreeMap::new();
    if let Some(id) = remote_id.clone() {
        source_ids.insert(source.clone(), id);
    }
    let now = runtime::now_iso8601();
    runtime::CanonicalRecord {
        schema_version: runtime::LITERATURE_SCHEMA_VERSION,
        id: runtime::canonical_record_id(
            doi.as_deref(),
            arxiv_id.as_deref(),
            scopus_id.as_deref(),
            &title,
        ),
        revision: 1,
        normalized_title: runtime::normalized_record_title(&title),
        title,
        authors: paper["authors"]
            .as_array()
            .map(|authors| {
                authors
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        year: paper["year"]
            .as_u64()
            .and_then(|year| u32::try_from(year).ok()),
        venue: record_str(paper, "venue").to_string(),
        abstract_text: record_str(paper, "abstract").to_string(),
        url: non_empty(record_str(paper, "url")),
        pdf_url: non_empty(record_str(paper, "pdfUrl")),
        identifiers: runtime::RecordIdentifiers {
            doi,
            arxiv_id,
            scopus_id,
            source_ids,
        },
        provenance: vec![runtime::RecordProvenance {
            source: source.clone(),
            external_id: remote_id.clone(),
            search_run_id: Some(search_run_id.to_string()),
            artifact_id: Some(artifact_id.to_string()),
            observed_at: now.clone(),
        }],
        observations: vec![runtime::RecordObservation {
            source: source.clone(),
            external_id: remote_id.clone(),
            artifact_id: Some(artifact_id.to_string()),
            observed_at: now.clone(),
            fields: paper.clone(),
        }],
        field_conflicts: Vec::new(),
        metadata: json!({
            "legacyKernel": {
                "source": source,
                "published": paper["published"],
                "citedBy": paper["citedBy"],
            }
        }),
        created_at: now.clone(),
        updated_at: now,
    }
}

// ── Library persistence ─────────────────────────────────────────────────────

pub fn library_path_at(base: &Path) -> PathBuf {
    crate::layout::papers_dir_at(base).join(LIBRARY_FILE)
}

fn legacy_library_path_at(base: &Path) -> PathBuf {
    base.join(PAPERS_DIR).join(LIBRARY_FILE)
}

fn existing_library_path_at(base: &Path) -> PathBuf {
    let managed = library_path_at(base);
    if managed.exists() || managed.with_extension("json.bak").exists() {
        managed
    } else {
        legacy_library_path_at(base)
    }
}

/// Reports the durable local store without treating `papers/library.json` as
/// an independent database.  Opening the store also ensures a newly created
/// project has an initialized SQLite schema before the Desktop renders it.
pub fn library_storage_status_at(base: &Path) -> Result<LiteratureStorageStatus, String> {
    library_storage_status_with(base, true)
}

/// `include_health` runs `PRAGMA quick_check` and `PRAGMA foreign_key_check`,
/// which read every page of the database — seconds on a large library. Status
/// shown as ambient UI (record counts, database size, paths) must ask for the
/// cheap variant and request the integrity report separately.
pub fn library_storage_status_with(
    base: &Path,
    include_health: bool,
) -> Result<LiteratureStorageStatus, String> {
    let store = runtime::open_literature_store_at(base)?;
    let database_path = store.database_path();
    let database_bytes = std::fs::metadata(&database_path)
        .map_err(|error| error.to_string())?
        .len();
    let projection_path = library_path_at(base);
    Ok(LiteratureStorageStatus {
        schema_version: runtime::LITERATURE_SCHEMA_VERSION,
        database_path: database_path.to_string_lossy().to_string(),
        database_bytes,
        canonical_record_count: store.canonical_record_count()?,
        search_run_count: store.search_run_count()?,
        health: include_health.then(|| store.health()).transpose()?,
        latest_backup: store.latest_backup()?,
        projection_path: projection_path.to_string_lossy().to_string(),
        projection_exists: projection_path.exists(),
    })
}

/// Read the complete local Zotero-shaped data plane, including child items,
/// field rows, creator roles, generic relations, saved-search conditions and
/// computed special collections.
pub fn library_model_at(base: &Path) -> Result<runtime::literature::LibraryModelSnapshot, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    store.library_model_snapshot()
}

fn current_library_projection(
    store: &runtime::literature::LiteratureStore,
) -> Result<Value, String> {
    project_legacy_library(
        store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )
}

fn refresh_library_projection(
    base: &Path,
    store: &runtime::literature::LiteratureStore,
) -> Result<Value, String> {
    let projection = current_library_projection(store)?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(projection)
}

/// Apply a local object-level Item patch and return the updated normalized
/// item plus the compatibility projection. This is the write boundary for
/// fields/creators/relations; workflow decisions remain separate.
pub fn library_update_item_at(base: &Path, item_id: &str, patch: &Value) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let item = store.update_library_item(item_id, patch)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = refresh_library_projection(base, &store)?;
    Ok(json!({ "item": item, "projection": projection }))
}

/// Create one local Zotero-shaped parent item from the same standard
/// bibliographic JSON accepted by the import pipeline. The generated item is
/// immediately written to the canonical SQLite store and returned through the
/// compatibility projection so the Desktop can select it without a second
/// import step.
pub fn library_create_item_at(base: &Path, item: &Value) -> Result<Value, String> {
    if !item.is_object() {
        return Err("new library item must be a JSON object".to_string());
    }
    let title = item
        .get("title")
        .and_then(Value::as_str)
        .map(collapse_whitespace)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "new library item needs a title".to_string())?;
    let mut standard = item.clone();
    if standard.get("itemType").and_then(Value::as_str).is_none() {
        standard["itemType"] = Value::String("article".to_string());
    }
    standard["title"] = Value::String(title);
    let (record, mut paper) = canonical_record_from_standard_json(&standard)
        .ok_or_else(|| "could not construct the new library item".to_string())?;
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    if store.load_canonical_record(&record.id)?.is_some() {
        return Err(format!(
            "a library item with the same title or identifier already exists: {}",
            record.title
        ));
    }
    paper["source"] = Value::String("manual".to_string());
    if let Some(tags) = standard.get("tags").filter(|value| value.is_array()) {
        paper["tags"] = tags.clone();
    }
    let result = store.upsert_canonical_record(&record)?;
    store.update_legacy_library_paper(&result.record.id, &paper)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(json!({
        "recordId": result.record.id,
        "inserted": result.inserted,
        "projection": projection,
    }))
}

pub(crate) mod management;
mod reader;
pub use management::{query_library_at, review_library_at, LibraryManageInput, LibraryQuery};
pub use reader::LibraryReader;

pub fn library_trash_items_at(base: &Path, item_ids: &[String]) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let items = store.trash_library_items(item_ids)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = refresh_library_projection(base, &store)?;
    Ok(json!({ "items": items, "projection": projection }))
}

pub fn library_restore_items_at(base: &Path, item_ids: &[String]) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let items = store.restore_library_items(item_ids)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = refresh_library_projection(base, &store)?;
    Ok(json!({ "items": items, "projection": projection }))
}

/// Permanently delete items that the user already moved to the local Trash.
/// The canonical SQLite transaction removes normalized children, while the
/// compatibility projection is rebuilt only after the transaction succeeds.
pub fn library_permanently_delete_items_at(
    base: &Path,
    item_ids: &[String],
) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let deleted_ids = store.permanently_delete_library_items(item_ids)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = refresh_library_projection(base, &store)?;
    Ok(json!({ "deletedIds": deleted_ids, "projection": projection }))
}

/// Read the project's library preferences.
pub fn library_preferences_at(base: &Path) -> Result<runtime::LibraryPreferences, String> {
    runtime::open_literature_store_at(base)?.library_preferences()
}

/// Persist library preferences, returning the normalized values actually
/// stored so the caller never has to guess what a blank field became.
pub fn library_set_preferences_at(
    base: &Path,
    preferences: &runtime::LibraryPreferences,
) -> Result<runtime::LibraryPreferences, String> {
    runtime::open_literature_store_at(base)?.set_library_preferences(preferences)
}

/// One planned or completed attachment rename.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRenamePlanEntry {
    pub record_id: String,
    pub attachment_id: String,
    pub from: String,
    pub to: String,
}

/// An attachment the rename deliberately left alone, with the reason. Skips
/// are as important as renames here: the researcher is about to let us move
/// files they can see in their own file manager.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRenameSkip {
    pub record_id: String,
    pub attachment_id: String,
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRenameReport {
    pub dry_run: bool,
    pub renamed: Vec<AttachmentRenamePlanEntry>,
    pub skipped: Vec<AttachmentRenameSkip>,
}

/// Windows rejects paths past ~260 characters unless long-path support is on,
/// and the workspace root is already deep. Anything longer is skipped rather
/// than silently truncated into a colliding name.
const MAX_ATTACHMENT_PATH_CHARS: usize = 240;

/// Rename local attachments to the project's naming template.
///
/// Only files registered in `library_attachments` are touched: the papers
/// directory also holds researcher-owned files (reviewer reports, analysis
/// output) that we have no business renaming. External links and linked
/// external paths are never moved because we do not own those files.
///
/// `dry_run` performs no filesystem or database writes, so the Desktop can
/// show the full plan before anything moves.
pub fn library_rename_attachments_at(
    base: &Path,
    record_ids: &[String],
    dry_run: bool,
) -> Result<AttachmentRenameReport, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let template = store.library_preferences()?.attachment_name_template;
    let records = store.list_canonical_records()?;
    let selected = record_ids
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
        .collect::<BTreeSet<_>>();
    let records = records
        .into_iter()
        .filter(|record| selected.is_empty() || selected.contains(record.id.as_str()))
        .collect::<Vec<_>>();
    let relations = store.library_relation_snapshot_for(
        records
            .iter()
            .map(|record| record.id.clone())
            .collect::<Vec<_>>(),
    )?;

    let papers_dir = crate::layout::papers_dir_at(base);
    let mut report = AttachmentRenameReport {
        dry_run,
        ..Default::default()
    };
    // Names claimed earlier in this run must block later ones, otherwise two
    // attachments of the same record both resolve to the same free name.
    let mut claimed = BTreeSet::<String>::new();

    for record in &records {
        let Some(item) = relations.items.get(&record.id) else {
            continue;
        };
        let stem = runtime::render_attachment_stem(record, &template);
        for attachment in &item.attachments {
            let skip = |reason: &str| AttachmentRenameSkip {
                record_id: record.id.clone(),
                attachment_id: attachment.id.clone(),
                path: attachment.path.clone().unwrap_or_default(),
                reason: reason.to_string(),
            };
            let Some(relative) = attachment
                .path
                .as_deref()
                .map(str::trim)
                .filter(|path| !path.is_empty())
            else {
                report.skipped.push(skip("attachment has no local file"));
                continue;
            };
            if attachment.external_path.is_some() {
                report
                    .skipped
                    .push(skip("linked external file is not ours to move"));
                continue;
            }
            let source = base.join(relative.replace('\\', "/"));
            if !source.is_file() {
                report.skipped.push(skip("file is missing on disk"));
                continue;
            }
            let extension = source
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let Some(parent) = source.parent().map(Path::to_path_buf) else {
                report.skipped.push(skip("file has no parent directory"));
                continue;
            };
            // Only rename inside the project's own papers directory.
            if !parent.starts_with(&papers_dir) {
                report
                    .skipped
                    .push(skip("file lives outside the papers directory"));
                continue;
            }

            let mut candidate = if extension.is_empty() {
                stem.clone()
            } else {
                format!("{stem}.{extension}")
            };
            let mut attempt = 2;
            loop {
                let destination = parent.join(&candidate);
                let already_here = destination == source;
                let claimed_here = claimed.contains(&destination.to_string_lossy().to_string());
                if already_here && !claimed_here {
                    break;
                }
                if !destination.exists() && !claimed_here {
                    break;
                }
                candidate = if extension.is_empty() {
                    format!("{stem} ({attempt})")
                } else {
                    format!("{stem} ({attempt}).{extension}")
                };
                attempt += 1;
                if attempt > 100 {
                    break;
                }
            }
            let destination = parent.join(&candidate);
            if destination == source {
                report.skipped.push(skip("already named by the template"));
                continue;
            }
            if destination.to_string_lossy().chars().count() > MAX_ATTACHMENT_PATH_CHARS {
                report
                    .skipped
                    .push(skip("resulting path would be too long"));
                continue;
            }
            claimed.insert(destination.to_string_lossy().to_string());

            let new_relative = destination
                .strip_prefix(base)
                .map_err(|_| "renamed attachment escaped the project".to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            report.renamed.push(AttachmentRenamePlanEntry {
                record_id: record.id.clone(),
                attachment_id: attachment.id.clone(),
                from: relative.replace('\\', "/"),
                to: new_relative.clone(),
            });
            if dry_run {
                continue;
            }
            std::fs::rename(&source, &destination)
                .map_err(|error| format!("could not rename {}: {error}", source.display()))?;
            store.relocate_library_attachment(&attachment.id, &new_relative, &candidate)?;
            repoint_legacy_paper_paths(&mut store, &record.id, relative, &new_relative)?;
        }
    }

    if !dry_run && !report.renamed.is_empty() {
        store.mark_legacy_library_bootstrap()?;
        let _ = refresh_library_projection(base, &store)?;
    }
    Ok(report)
}

/// Move a renamed file's path through the compatibility snapshot as well. The
/// projection reads `legacyLibrary.pdf.path` and `legacyLibrary.attachments[]`,
/// so leaving them behind would show the PDF as missing until the next import.
fn repoint_legacy_paper_paths(
    store: &mut runtime::LiteratureStore,
    record_id: &str,
    from: &str,
    to: &str,
) -> Result<(), String> {
    let Some(record) = store.load_canonical_record(record_id)? else {
        return Ok(());
    };
    let mut paper = record.metadata["legacyLibrary"].clone();
    if !paper.is_object() {
        return Ok(());
    }
    let matches = |value: &Value| {
        value
            .as_str()
            .is_some_and(|path| path.replace('\\', "/") == from)
    };
    let mut changed = false;
    if matches(&paper["pdf"]["path"]) {
        paper["pdf"]["path"] = Value::from(to);
        changed = true;
    }
    if let Some(attachments) = paper["attachments"].as_array_mut() {
        for attachment in attachments {
            if matches(&attachment["path"]) {
                attachment["path"] = Value::from(to);
                changed = true;
            }
        }
    }
    if changed {
        store.update_legacy_library_paper(record_id, &paper)?;
    }
    Ok(())
}

/// Replace the normalized Zotero-style collection tree and refresh the
/// compatibility projection used by older Desktop callers.
pub fn library_update_collections_at(base: &Path, collections: &Value) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let normalized = store.update_library_collections(collections)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(json!({
        "collections": normalized,
        "projection": projection,
    }))
}

/// Update only one item's Zotero-style relationships and refresh the
/// compatibility projection. The canonical bibliographic record is never
/// rewritten by this endpoint.
pub fn library_update_relations_at(
    base: &Path,
    record_id: &str,
    relations: &Value,
) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let normalized = store.update_library_relations(record_id, relations)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(json!({
        "recordId": record_id,
        "relations": normalized,
        "projection": projection,
    }))
}

/// Create an explicit, recoverable SQLite backup without treating the legacy
/// JSON projection as data that needs to be copied or restored.
pub fn library_create_backup_at(
    base: &Path,
) -> Result<runtime::literature::LiteratureBackup, String> {
    runtime::open_literature_store_at(base)?.create_backup()
}

/// Search the canonical local store through its SQLite FTS5 index.  Results
/// are projected through the same compatibility shape as `library_load_at`,
/// while ordering is retained from the canonical ranked result set.
pub fn library_full_text_search_at(
    base: &Path,
    query: &str,
    limit: Option<usize>,
) -> Result<Value, String> {
    library_full_text_search_page_at(base, query, limit, Some(0))
}

pub fn library_full_text_search_page_at(
    base: &Path,
    query: &str,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Value, String> {
    library_full_text_search_page_with(base, query, limit, offset, true)
}

/// `include_papers` controls whether the projected records ride along with the
/// ranked ids. Desktop's search box filters an already-loaded library by id, so
/// it asks for ids only rather than shipping a megabyte of records per
/// keystroke; skill and tool callers keep the full projection.
pub fn library_full_text_search_page_with(
    base: &Path,
    query: &str,
    limit: Option<usize>,
    offset: Option<usize>,
    include_papers: bool,
) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    // A project that has never been projected still keeps its papers in the
    // legacy file, so the FTS index would be empty. Pay the one-time import
    // here exactly as the other normalized commands do.
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let page = store.full_text_search_page(
        query,
        limit.unwrap_or(100).clamp(1, 250),
        offset.unwrap_or(0),
    )?;

    // Project only the hits on this page. Reading the whole library here used
    // to make every keystroke cost a full canonical decode plus a projection
    // rewrite, which is what made search unusable on a large library.
    let hit_ids = page
        .hits
        .iter()
        .map(|hit| hit.record_id.clone())
        .collect::<Vec<_>>();
    let records = store.load_canonical_records(&hit_ids)?;
    let relations = store.library_relation_snapshot_for(hit_ids)?;
    let item_visibility = store.library_item_visibility()?;
    let runs = store.list_search_runs(None)?;
    let mut search_ids_by_record = BTreeMap::<String, BTreeSet<String>>::new();
    for run in &runs {
        let search_id = format!("search-run:{}", run.id);
        for record_id in &run.record_ids {
            search_ids_by_record
                .entry(record_id.clone())
                .or_default()
                .insert(search_id.clone());
        }
    }
    // Trashed and legacy-hidden records never appeared in the projection this
    // used to read from, so they must not appear in a search page either.
    let visible = records
        .iter()
        .filter(|record| {
            !item_visibility
                .get(&record.id)
                .is_some_and(|(deleted, trashed)| *deleted || *trashed)
                && record.metadata["legacyLibraryHidden"].as_bool() != Some(true)
        })
        .collect::<Vec<_>>();
    // `paperIds` is the same visible set as `papers`, without the payload.
    let paper_ids = visible
        .iter()
        .map(|record| record.id.clone())
        .collect::<Vec<_>>();
    let papers = if include_papers {
        visible
            .iter()
            .map(|record| {
                project_legacy_paper(
                    record,
                    search_ids_by_record.get(&record.id),
                    relations.items.get(&record.id),
                )
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    drop(store);

    Ok(json!({
        "query": query,
        "hits": page.hits,
        "paperIds": paper_ids,
        "papers": papers,
        "total": page.total,
        "offset": page.offset,
        "limit": page.limit,
        "exhausted": page.exhausted,
        "nextOffset": page.next_offset,
        "strategies": page.strategies,
    }))
}

/// Index the extracted text for one local PDF without exposing it through the
/// legacy JSON projection. Returns false when the file is not attached to a
/// canonical literature record.
pub fn library_index_pdf_text_at(
    base: &Path,
    relative_path: &str,
    text: &str,
) -> Result<bool, String> {
    let normalized_path = relative_path.replace('\\', "/");
    let mut store = runtime::open_literature_store_at(base)?;
    let record_id = store
        .list_canonical_records()?
        .into_iter()
        .find(|record| {
            record.metadata["legacyLibrary"]["pdf"]["path"]
                .as_str()
                .map(|path| path.replace('\\', "/") == normalized_path)
                .unwrap_or(false)
        })
        .map(|record| record.id);
    let Some(record_id) = record_id else {
        return Ok(false);
    };
    store.set_record_pdf_text(&record_id, text)?;
    Ok(true)
}

/// Index extracted PDF text against an already selected canonical record.
/// Desktop callers use this after an explicit paper selection so a freshly
/// attached PDF does not race the delayed compatibility-projection update.
pub fn library_index_pdf_text_for_record_at(
    base: &Path,
    record_id: &str,
    text: &str,
) -> Result<(), String> {
    let record_id = record_id.trim();
    if record_id.is_empty() {
        return Err("PDF text indexing requires a canonical record id".to_string());
    }
    let mut store = runtime::open_literature_store_at(base)?;
    if store.load_canonical_record(record_id)?.is_none() {
        return Err(format!("unknown canonical literature record: {record_id}"));
    }
    store.set_record_pdf_text(record_id, text)
}

/// Index extracted text for any project-local or explicitly linked attachment.
/// The attachment id is required so two supplements on one record cannot
/// overwrite each other's full-text status row.
pub fn library_index_attachment_text_for_record_at(
    base: &Path,
    record_id: &str,
    attachment_id: &str,
    text: &str,
) -> Result<(), String> {
    let record_id = record_id.trim();
    let attachment_id = attachment_id.trim();
    if record_id.is_empty() || attachment_id.is_empty() {
        return Err(
            "attachment text indexing requires a canonical record and attachment id".to_string(),
        );
    }
    let mut store = runtime::open_literature_store_at(base)?;
    if store.load_canonical_record(record_id)?.is_none() {
        return Err(format!("unknown canonical literature record: {record_id}"));
    }
    store.set_record_attachment_text(record_id, attachment_id, text)
}

/// Resolve the canonical literature record associated with a local PDF.  PDF
/// RAG uses this to anchor every vector chunk to the stable literature record
/// instead of treating a file path as an identity.
pub fn library_record_id_for_pdf_at(
    base: &Path,
    relative_path: &str,
) -> Result<Option<String>, String> {
    let normalized_path = relative_path.replace('\\', "/");
    let store = runtime::open_literature_store_at(base)?;
    Ok(store
        .list_canonical_records()?
        .into_iter()
        .find(|record| {
            record.metadata["legacyLibrary"]["pdf"]["path"]
                .as_str()
                .map(|path| path.replace('\\', "/") == normalized_path)
                .unwrap_or(false)
        })
        .map(|record| record.id))
}

/// A canonical, local list of PDFs attached to literature records.  The
/// desktop batch RAG command consumes this instead of scanning directories so
/// orphaned files never become silently searchable literature.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPdfRecord {
    pub paper_id: String,
    pub relative_path: String,
}

/// Flatten canonical bibliographic metadata for the rebuildable lexical RAG
/// projection. The canonical literature database remains authoritative.
pub fn library_record_retrieval_metadata_at(
    base: &Path,
    record_id: &str,
) -> Result<String, String> {
    let store = runtime::open_literature_store_at(base)?;
    let record = store
        .load_canonical_record(record_id)?
        .ok_or_else(|| format!("unknown canonical literature record: {record_id}"))?;
    Ok(format!(
        "paper id: {}\nbibliographic metadata: {}",
        record.id, record.metadata["legacyLibrary"]
    ))
}

pub fn library_pdf_records_at(base: &Path) -> Result<Vec<LibraryPdfRecord>, String> {
    let store = runtime::open_literature_store_at(base)?;
    let hidden = store.hidden_paper_ids()?;
    let mut records = store
        .list_canonical_records()?
        .into_iter()
        .filter(|record| !hidden.contains(&record.id))
        .filter_map(|record| {
            let relative_path = record.metadata["legacyLibrary"]["pdf"]["path"]
                .as_str()?
                .trim()
                .replace('\\', "/");
            (!relative_path.is_empty()).then_some(LibraryPdfRecord {
                paper_id: record.id,
                relative_path,
            })
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        left.relative_path
            .cmp(&right.relative_path)
            .then_with(|| left.paper_id.cmp(&right.paper_id))
    });
    records.dedup_by(|left, right| {
        left.paper_id == right.paper_id && left.relative_path == right.relative_path
    });
    Ok(records)
}

/// List conservative duplicate candidates for the Desktop review panel.
pub fn library_duplicate_candidates_at(
    base: &Path,
) -> Result<Vec<runtime::literature::LiteratureDuplicateCandidate>, String> {
    runtime::open_literature_store_at(base)?.duplicate_candidates()
}

/// Apply a deliberate user-selected duplicate merge and regenerate the legacy
/// JSON projection only after the canonical transaction succeeds.
pub fn library_merge_duplicates_at(
    base: &Path,
    primary_record_id: &str,
    duplicate_record_id: &str,
) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    let primary = store.merge_canonical_records(primary_record_id, duplicate_record_id)?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(json!({ "primaryRecordId": primary.id, "projection": projection }))
}

/// Apply a minimal Desktop change to the canonical store, then refresh the
/// JSON compatibility projection.  The JSON file is never read back as a
/// writable source of truth in this path.
pub fn library_apply_delta_at(
    base: &Path,
    delta: &LiteratureLibraryDelta,
) -> Result<Value, String> {
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    for paper in &delta.upsert_papers {
        let record_id = record_str(paper, "id");
        if record_id.is_empty() {
            return Err("literature delta paper update requires a canonical record id".to_string());
        }
        if store.load_canonical_record(record_id)?.is_none() {
            return Err(format!(
                "unknown canonical record {record_id:?}; use a standard import or search protocol to add records"
            ));
        }
        store.update_legacy_library_paper_snapshot(record_id, paper)?;
    }
    if !delta.hide_paper_ids.is_empty() {
        store.trash_library_items(&delta.hide_paper_ids)?;
    }
    if let Some(metadata) = &delta.projection_metadata {
        if !metadata.is_object() {
            return Err("literature projection metadata must be a JSON object".to_string());
        }
        store.set_legacy_library_projection_meta(metadata)?;
    }
    store.mark_legacy_library_bootstrap()?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(projection)
}

/// Import a standard local bibliography export directly into the canonical
/// SQLite store. All parsers normalise to one internal JSON shape before the
/// identity resolver runs, so imports can never create a parallel library.
pub fn library_import_bibliography_at(
    base: &Path,
    input: &LiteratureBibliographyImportInput,
) -> Result<LiteratureBibliographyImportReport, String> {
    let source_path = PathBuf::from(input.source_path.trim());
    if input.source_path.trim().is_empty() || !source_path.is_file() {
        return Err("select a readable local bibliography export file".to_string());
    }
    let bytes = std::fs::read(&source_path).map_err(|error| error.to_string())?;
    let requested = input
        .format
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let format = if requested.is_empty() {
        match source_path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "json" => "json".to_string(),
            "ris" => "ris".to_string(),
            "bib" | "bibtex" => "bibtex".to_string(),
            _ => {
                return Err(
                    "unsupported bibliography extension; choose JSON, RIS, or BibTeX".to_string(),
                )
            }
        }
    } else {
        requested
    };
    let (format, items) = standard_bibliography_items(&format, &bytes)?;
    let collections = zotero_collection_catalog(&format, &bytes);
    import_standard_items_at(
        base,
        StandardItemImport {
            format,
            items,
            collections,
            source_path,
            attachments: AttachmentImportPolicy::CopyFiles,
            cancel: None,
            all_collections: false,
        },
        &mut |_| {},
    )
    .map(|outcome| outcome.report)
}

/// How an import treats attachment files it can find on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentImportPolicy {
    /// Copy every resolvable file into the project (bibliography exports).
    CopyFiles,
    /// Copy files the source library stores itself; leave files that it only
    /// links to where they are, as linked attachments (Zotero libraries).
    CopyStoredKeepLinked,
    /// Copy nothing; every file is recorded as a linked attachment.
    LinkFiles,
}

/// Standard (Zotero/CSL-shaped) items ready to be written to the library.
pub struct StandardItemImport<'a> {
    pub format: String,
    pub items: Vec<Value>,
    /// Zotero collections by key, as produced by `zotero_collection_value`.
    pub collections: BTreeMap<String, Value>,
    /// The export file, or a path inside the source library's data directory;
    /// relative attachment paths resolve against its parent.
    pub source_path: PathBuf,
    pub attachments: AttachmentImportPolicy,
    pub cancel: Option<&'a std::sync::atomic::AtomicBool>,
    /// Import every collection in `collections`, including empty ones. A file
    /// export lists collections only for its items; a whole library's tree
    /// should arrive intact.
    pub all_collections: bool,
}

/// Progress of a running import: phase, items done, items in the phase.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StandardImportProgress {
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
}

/// What an import wrote, including which local object each source key became.
pub struct StandardImportOutcome {
    pub report: LiteratureBibliographyImportReport,
    /// Source key of a parent item -> canonical record id.
    pub records_by_key: BTreeMap<String, String>,
    /// Source key of a child item -> (kind, local child id, record id).
    pub children_by_key: BTreeMap<String, (String, String, String)>,
    pub cancelled: bool,
}

fn import_cancelled(cancel: Option<&std::sync::atomic::AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
}

/// Write standard items into the canonical store. Shared by file imports and
/// Zotero imports so a library can only ever enter through one identity
/// resolver. Cancelling stops between items and keeps what was written.
pub fn import_standard_items_at(
    base: &Path,
    input: StandardItemImport<'_>,
    progress: &mut dyn FnMut(StandardImportProgress),
) -> Result<StandardImportOutcome, String> {
    let StandardItemImport {
        format,
        items,
        collections: zotero_collections,
        source_path,
        attachments: attachment_policy,
        cancel,
        all_collections,
    } = input;
    let mut cancelled = false;
    let mut children_by_key = BTreeMap::<String, (String, String, String)>::new();
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let mut imported = 0;
    let mut merged = 0;
    let mut skipped = 0;
    let mut attachments = 0;
    let mut notes = 0;
    let mut annotations = 0;
    let mut warnings = Vec::new();
    let mut papers_by_record = BTreeMap::<String, Value>::new();
    let mut record_by_zotero_key = BTreeMap::<String, String>::new();
    let mut child_record_by_zotero_key = BTreeMap::<String, String>::new();
    let mut imported_collections = BTreeMap::<String, Value>::new();
    if all_collections {
        for collection in zotero_collections.values() {
            add_zotero_collection_and_parents(
                collection,
                &zotero_collections,
                &mut imported_collections,
            );
        }
    }
    let mut child_items = Vec::new();

    let parent_total = items
        .iter()
        .filter(|item| {
            !matches!(
                item["itemType"].as_str(),
                Some("attachment" | "note" | "annotation")
            )
        })
        .count();
    let mut parents_done = 0;
    for item in items {
        if matches!(
            item["itemType"].as_str(),
            Some("attachment" | "note" | "annotation")
        ) {
            child_items.push(item);
            continue;
        }
        if import_cancelled(cancel) {
            cancelled = true;
            break;
        }
        parents_done += 1;
        if parents_done % 25 == 0 || parents_done == parent_total {
            progress(StandardImportProgress {
                phase: "items",
                done: parents_done,
                total: parent_total,
            });
        }
        let Some((record, paper)) = canonical_record_from_standard_json(&item) else {
            skipped += 1;
            continue;
        };
        let result = store.upsert_canonical_record(&record)?;
        let mut paper = merge_imported_paper(&result.record.metadata["legacyLibrary"], paper);
        let mut collection_ids = paper["collectionIds"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for collection in zotero_collection_values(&item, &zotero_collections) {
            let collection_id = collection["id"].as_str().unwrap_or_default().to_string();
            if collection_id.is_empty() {
                continue;
            }
            if !collection_ids
                .iter()
                .any(|id| id.as_str() == Some(collection_id.as_str()))
            {
                collection_ids.push(Value::String(collection_id.clone()));
            }
            add_zotero_collection_and_parents(
                &collection,
                &zotero_collections,
                &mut imported_collections,
            );
        }
        paper["collectionIds"] = Value::Array(collection_ids);
        if let Some(tags) = item.get("tags").filter(|tags| tags.is_array()) {
            paper["tags"] = tags.clone();
        }
        let relations = zotero_relation_values(&item);
        if !relations.is_empty() {
            paper["relations"] = Value::Array(relations);
        }
        if let Some(key) = zotero_item_key(&item) {
            record_by_zotero_key.insert(key, result.record.id.clone());
        }
        if result.inserted {
            imported += 1;
        } else {
            merged += 1;
        }
        papers_by_record.insert(result.record.id, paper);
    }

    child_items.sort_by_key(|item| match item["itemType"].as_str() {
        Some("attachment") => 0_u8,
        Some("note") => 1_u8,
        Some("annotation") => 2_u8,
        _ => 3_u8,
    });
    let child_total = child_items.len();
    for (child_index, item) in child_items.into_iter().enumerate() {
        if cancelled || import_cancelled(cancel) {
            cancelled = true;
            break;
        }
        if (child_index + 1) % 25 == 0 || child_index + 1 == child_total {
            progress(StandardImportProgress {
                phase: "attachments",
                done: child_index + 1,
                total: child_total,
            });
        }
        let Some(parent_key) = zotero_parent_key(&item) else {
            skipped += 1;
            warnings.push("Skipped a Zotero child item without a parent record.".to_string());
            continue;
        };
        let record_id = record_by_zotero_key
            .get(&parent_key)
            .or_else(|| child_record_by_zotero_key.get(&parent_key))
            .cloned();
        let Some(record_id) = record_id else {
            skipped += 1;
            warnings.push(format!(
                "Skipped Zotero child item for unavailable parent {parent_key}."
            ));
            continue;
        };
        let Some(paper) = papers_by_record.get_mut(&record_id) else {
            continue;
        };
        match item["itemType"].as_str() {
            Some("attachment") => {
                let attachment = zotero_attachment_value(
                    base,
                    &source_path,
                    &item,
                    attachment_policy,
                    &mut warnings,
                );
                if let Some(attachment) = attachment {
                    if attachment["kind"].as_str() == Some("pdf")
                        && paper["pdf"]["status"].as_str() != Some("downloaded")
                    {
                        if let Some(path) = attachment["path"].as_str() {
                            paper["pdf"] = json!({ "status": "downloaded", "path": path, "bytes": attachment["bytes"] });
                        }
                    }
                    let local_id = attachment["id"].as_str().unwrap_or_default().to_string();
                    append_paper_array_item(paper, "attachments", attachment, "id");
                    if let Some(key) = zotero_item_key(&item) {
                        child_record_by_zotero_key.insert(key.clone(), record_id.clone());
                        children_by_key
                            .insert(key, ("attachment".to_string(), local_id, record_id.clone()));
                    }
                    attachments += 1;
                } else {
                    skipped += 1;
                }
            }
            Some("note") => {
                if let Some(mut note) = zotero_note_value(&item) {
                    if !record_by_zotero_key.contains_key(&parent_key) {
                        note["attachmentId"] =
                            Value::String(format!("zotero-attachment:{parent_key}"));
                    }
                    let local_id = note["id"].as_str().unwrap_or_default().to_string();
                    append_paper_array_item(paper, "notes", note, "id");
                    if let Some(key) = zotero_item_key(&item) {
                        child_record_by_zotero_key.insert(key.clone(), record_id.clone());
                        children_by_key
                            .insert(key, ("note".to_string(), local_id, record_id.clone()));
                    }
                    notes += 1;
                } else {
                    skipped += 1;
                }
            }
            Some("annotation") => {
                if let Some(annotation) = zotero_annotation_value(&item) {
                    let mut annotation = annotation;
                    if !record_by_zotero_key.contains_key(&parent_key) {
                        annotation["attachmentId"] =
                            Value::String(format!("zotero-attachment:{parent_key}"));
                    }
                    let local_id = annotation["id"].as_str().unwrap_or_default().to_string();
                    append_paper_array_item(paper, "pdfAnnotations", annotation, "id");
                    if let Some(key) = zotero_item_key(&item) {
                        child_record_by_zotero_key.insert(key.clone(), record_id.clone());
                        children_by_key
                            .insert(key, ("annotation".to_string(), local_id, record_id.clone()));
                    }
                    annotations += 1;
                } else {
                    skipped += 1;
                }
            }
            _ => {
                skipped += 1;
            }
        }
    }

    for paper in papers_by_record.values_mut() {
        resolve_imported_relation_targets(paper, &record_by_zotero_key);
    }
    let save_total = papers_by_record.len();
    for (save_index, (record_id, paper)) in papers_by_record.into_iter().enumerate() {
        if (save_index + 1) % 25 == 0 || save_index + 1 == save_total {
            progress(StandardImportProgress {
                phase: "saving",
                done: save_index + 1,
                total: save_total,
            });
        }
        store.update_legacy_library_paper(&record_id, &paper)?;
    }
    let mut metadata = store.legacy_library_projection_meta()?;
    let existing_collections = metadata["collections"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let known_collection_ids = existing_collections
        .iter()
        .filter_map(|collection| collection["id"].as_str())
        .collect::<BTreeSet<_>>();
    let added_collections = imported_collections
        .into_iter()
        .filter_map(|(id, collection)| {
            (!known_collection_ids.contains(id.as_str())).then_some(collection)
        })
        .collect::<Vec<_>>();
    let collections = added_collections.len();
    if !added_collections.is_empty() {
        let mut combined = existing_collections;
        combined.extend(added_collections);
        metadata["collections"] = Value::Array(combined);
        store.set_legacy_library_projection_meta(&metadata)?;
    }
    store.mark_legacy_library_bootstrap()?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(StandardImportOutcome {
        report: LiteratureBibliographyImportReport {
            format,
            imported,
            merged,
            skipped,
            attachments,
            notes,
            annotations,
            collections,
            warnings,
            total: projection["papers"].as_array().map_or(0, Vec::len),
        },
        records_by_key: record_by_zotero_key,
        children_by_key,
        cancelled,
    })
}

/// Export records projected from the canonical SQLite store.  This intentionally
/// reads the same projection used by Desktop instead of treating
/// `papers/library.json` as an independently writable bibliography database.
pub fn library_export_bibliography_at(
    base: &Path,
    input: &LiteratureBibliographyExportInput,
) -> Result<LiteratureBibliographyExportReport, String> {
    let library = library_load_at(base)?;
    export_projection(base, &library, input)
}

fn export_projection(
    base: &Path,
    library: &Value,
    input: &LiteratureBibliographyExportInput,
) -> Result<LiteratureBibliographyExportReport, String> {
    let format = normalize_bibliography_export_format(&input.format)?;
    let papers = library["papers"]
        .as_array()
        .ok_or_else(|| "canonical literature projection has no paper list".to_string())?;
    let requested = input
        .record_ids
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
        .map(ToOwned::to_owned)
        .collect::<BTreeSet<_>>();
    if format == "zotero-json" {
        return export_zotero_json_at(base, &requested);
    }
    let selected = papers
        .iter()
        .filter(|paper| {
            requested.is_empty()
                || paper["id"]
                    .as_str()
                    .is_some_and(|id| requested.contains(id))
        })
        .cloned()
        .collect::<Vec<_>>();
    if !requested.is_empty() {
        let found = selected
            .iter()
            .filter_map(|paper| paper["id"].as_str())
            .collect::<BTreeSet<_>>();
        let missing = requested
            .iter()
            .filter(|id| !found.contains(id.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(format!(
                "cannot export unknown literature record(s): {}",
                missing.join(", ")
            ));
        }
    }
    let mut used_keys = BTreeSet::new();
    let entries = selected
        .iter()
        .map(|paper| BibliographyExportEntry {
            paper,
            citation_key: bibliography_citation_key(paper, &mut used_keys),
        })
        .collect::<Vec<_>>();
    let content = match format.as_str() {
        "bibtex" => entries
            .iter()
            .map(|entry| bibtex_entry(entry, false))
            .collect::<Vec<_>>()
            .join("\n\n"),
        "biblatex" => entries
            .iter()
            .map(|entry| bibtex_entry(entry, true))
            .collect::<Vec<_>>()
            .join("\n\n"),
        "ris" => entries.iter().map(ris_entry).collect::<Vec<_>>().join("\n"),
        "csl-json" => {
            serde_json::to_string_pretty(&entries.iter().map(csl_json_entry).collect::<Vec<_>>())
                .map_err(|error| error.to_string())?
        }
        _ => unreachable!("format is validated above"),
    };
    Ok(LiteratureBibliographyExportReport {
        format,
        exported: entries.len(),
        content: if content.is_empty() {
            content
        } else {
            format!("{content}\n")
        },
    })
}

struct BibliographyExportEntry<'a> {
    paper: &'a Value,
    citation_key: String,
}

fn normalize_bibliography_export_format(value: &str) -> Result<String, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "bib" | "bibtex" => Ok("bibtex".to_string()),
        "biblatex" => Ok("biblatex".to_string()),
        "ris" => Ok("ris".to_string()),
        "zotero" | "zotero-json" | "zoterojson" => Ok("zotero-json".to_string()),
        "csl" | "csl-json" | "csljson" | "json" => Ok("csl-json".to_string()),
        _ => Err(
            "choose Zotero JSON, BibTeX, BibLaTeX, RIS, or CSL-JSON for bibliography export"
                .to_string(),
        ),
    }
}

fn export_zotero_json_at(
    base: &Path,
    requested: &BTreeSet<String>,
) -> Result<LiteratureBibliographyExportReport, String> {
    let model = library_model_at(base)?;
    let records = runtime::open_literature_store_at(base)?.list_canonical_records()?;
    let record_by_id = records
        .into_iter()
        .map(|record| (record.id.clone(), record))
        .collect::<BTreeMap<_, _>>();
    let visible_parent_ids = model
        .items
        .iter()
        .filter(|snapshot| {
            snapshot.item.parent_item_id.is_none()
                && !snapshot.item.deleted
                && !snapshot.item.trashed
        })
        .map(|snapshot| snapshot.item.id.clone())
        .collect::<BTreeSet<_>>();
    if !requested.is_empty() {
        let missing = requested
            .iter()
            .filter(|id| !visible_parent_ids.contains(*id))
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(format!(
                "cannot export unknown or hidden literature record(s): {}",
                missing.join(", ")
            ));
        }
    }

    let key_by_item_id = model
        .items
        .iter()
        .map(|snapshot| (snapshot.item.id.clone(), snapshot.item.key.clone()))
        .collect::<BTreeMap<_, _>>();
    let collection_keys = zotero_export_collection_keys(&model.collections);
    let mut children_by_parent = BTreeMap::<String, Vec<usize>>::new();
    for (index, snapshot) in model.items.iter().enumerate() {
        if let Some(parent_id) = snapshot.item.parent_item_id.as_ref() {
            children_by_parent
                .entry(parent_id.clone())
                .or_default()
                .push(index);
        }
    }
    let mut items = Vec::new();
    for parent in model.items.iter().filter(|snapshot| {
        snapshot.item.parent_item_id.is_none()
            && !snapshot.item.deleted
            && !snapshot.item.trashed
            && (requested.is_empty() || requested.contains(&snapshot.item.id))
    }) {
        let record = record_by_id.get(&parent.item.id);
        items.push(zotero_export_parent_item(
            parent,
            record,
            &collection_keys,
            &key_by_item_id,
        ));
        let mut visited = BTreeSet::from([parent.item.id.clone()]);
        append_zotero_export_children(
            &parent.item.id,
            &children_by_parent,
            &model.items,
            &key_by_item_id,
            &parent.item.key,
            &mut visited,
            &mut items,
        );
    }

    let collections = model
        .collections
        .iter()
        .map(|collection| {
            let parent = collection
                .parent_id
                .as_ref()
                .and_then(|parent_id| collection_keys.get(parent_id))
                .cloned()
                .map(Value::String)
                .unwrap_or(Value::Bool(false));
            json!({
                "key": collection_keys
                    .get(&collection.id)
                    .cloned()
                    .unwrap_or_else(|| zotero_collection_key(&collection.id)),
                "name": collection.label,
                "parentCollection": parent,
            })
        })
        .collect::<Vec<_>>();
    let content = serde_json::to_string_pretty(&json!({
        "version": 1,
        "items": items,
        "collections": collections,
    }))
    .map_err(|error| error.to_string())?;
    Ok(LiteratureBibliographyExportReport {
        format: "zotero-json".to_string(),
        exported: visible_parent_ids
            .intersection(if requested.is_empty() {
                &visible_parent_ids
            } else {
                requested
            })
            .count(),
        content: format!("{content}\n"),
    })
}

fn append_zotero_export_children(
    parent_item_id: &str,
    children_by_parent: &BTreeMap<String, Vec<usize>>,
    snapshots: &[runtime::LibraryItemSnapshot],
    key_by_item_id: &BTreeMap<String, String>,
    fallback_parent_key: &str,
    visited: &mut BTreeSet<String>,
    output: &mut Vec<Value>,
) {
    for index in children_by_parent
        .get(parent_item_id)
        .into_iter()
        .flatten()
        .copied()
    {
        let child = &snapshots[index];
        if child.item.deleted || child.item.trashed || !visited.insert(child.item.id.clone()) {
            continue;
        }
        output.push(zotero_export_child_item(
            child,
            key_by_item_id,
            fallback_parent_key,
        ));
        append_zotero_export_children(
            &child.item.id,
            children_by_parent,
            snapshots,
            key_by_item_id,
            fallback_parent_key,
            visited,
            output,
        );
    }
}

fn zotero_export_collection_keys(
    collections: &[runtime::LibraryCollection],
) -> BTreeMap<String, String> {
    let mut used = BTreeSet::new();
    let mut keys = BTreeMap::new();
    for collection in collections {
        let base = zotero_collection_key(&collection.id);
        let mut candidate = base.clone();
        let mut suffix = 2_u32;
        while !used.insert(candidate.clone()) {
            candidate = format!("{base}-{suffix}");
            suffix = suffix.saturating_add(1);
        }
        keys.insert(collection.id.clone(), candidate);
    }
    keys
}

fn zotero_collection_key(id: &str) -> String {
    let source = id
        .strip_prefix("zotero:")
        .or_else(|| id.strip_prefix("collection:"))
        .unwrap_or(id);
    let key = source
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect::<String>();
    if key.is_empty() {
        "COLLECTION".to_string()
    } else {
        key
    }
}

fn canonical_zotero_source(record: Option<&runtime::CanonicalRecord>) -> Value {
    let Some(record) = record else {
        return json!({});
    };
    if let Some(payload) = record.observations.iter().rev().find_map(|observation| {
        observation.fields.as_object().and_then(|fields| {
            fields
                .get("itemType")
                .is_some()
                .then(|| Value::Object(fields.clone()))
        })
    }) {
        return payload;
    }
    record
        .metadata
        .get("legacyLibrary")
        .and_then(Value::as_object)
        .cloned()
        .map(Value::Object)
        .unwrap_or_else(|| json!({}))
}

fn zotero_payload_object(payload: Value) -> serde_json::Map<String, Value> {
    let mut object = payload.as_object().cloned().unwrap_or_default();
    for key in [
        "id",
        "recordId",
        "legacyLibrary",
        "stage",
        "starred",
        "unread",
        "source",
        "addedAt",
        "searchIds",
        "collectionIds",
        "attachments",
        "notes",
        "pdfAnnotations",
        "evidence",
        "answerChains",
        "screenings",
        "pdf",
        "sourcePayload",
    ] {
        object.remove(key);
    }
    object
}

fn zotero_insert_model_fields(
    object: &mut serde_json::Map<String, Value>,
    fields: &BTreeMap<String, String>,
) {
    for (field, value) in fields {
        if matches!(
            field.as_str(),
            "itemType" | "key" | "itemKey" | "parentItem" | "parentItemKey"
        ) {
            continue;
        }
        object.insert(field.clone(), Value::String(value.clone()));
    }
}

fn zotero_export_parent_item(
    snapshot: &runtime::LibraryItemSnapshot,
    record: Option<&runtime::CanonicalRecord>,
    collection_keys: &BTreeMap<String, String>,
    key_by_item_id: &BTreeMap<String, String>,
) -> Value {
    let mut object = zotero_payload_object(canonical_zotero_source(record));
    zotero_insert_model_fields(&mut object, &snapshot.fields);
    if !snapshot.fields.contains_key("title") {
        if let Some(title) = record.map(|record| record.title.clone()) {
            object.insert("title".to_string(), Value::String(title));
        }
    }
    object.insert(
        "itemType".to_string(),
        Value::String(snapshot.item.item_type.clone()),
    );
    object.insert("key".to_string(), Value::String(snapshot.item.key.clone()));
    object.insert(
        "version".to_string(),
        Value::Number(snapshot.item.version.into()),
    );
    object.insert(
        "dateAdded".to_string(),
        Value::String(snapshot.item.date_added.clone()),
    );
    object.insert(
        "dateModified".to_string(),
        Value::String(snapshot.item.date_modified.clone()),
    );
    object.insert(
        "creators".to_string(),
        Value::Array(
            snapshot
                .creators
                .iter()
                .map(zotero_export_creator)
                .collect(),
        ),
    );
    object.insert(
        "tags".to_string(),
        Value::Array(snapshot.tags.iter().map(zotero_export_tag).collect()),
    );
    object.insert(
        "collections".to_string(),
        Value::Array(
            snapshot
                .collection_ids
                .iter()
                .filter_map(|id| {
                    collection_keys
                        .get(id)
                        .cloned()
                        .or_else(|| Some(zotero_collection_key(id)))
                })
                .map(Value::String)
                .collect(),
        ),
    );
    if snapshot.relations.is_empty() {
        object.remove("relations");
    } else {
        object.insert(
            "relations".to_string(),
            zotero_export_relations(&snapshot.relations, key_by_item_id),
        );
    }
    Value::Object(object)
}

fn zotero_export_child_item(
    snapshot: &runtime::LibraryItemSnapshot,
    key_by_item_id: &BTreeMap<String, String>,
    fallback_parent_key: &str,
) -> Value {
    let mut object =
        zotero_payload_object(snapshot.source_payload.clone().unwrap_or_else(|| json!({})));
    zotero_insert_model_fields(&mut object, &snapshot.fields);
    object.insert(
        "itemType".to_string(),
        Value::String(snapshot.item.item_type.clone()),
    );
    object.insert("key".to_string(), Value::String(snapshot.item.key.clone()));
    object.insert(
        "version".to_string(),
        Value::Number(snapshot.item.version.into()),
    );
    let direct_parent_key = snapshot
        .item
        .parent_item_id
        .as_ref()
        .and_then(|id| key_by_item_id.get(id))
        .cloned();
    let source_parent_key = object
        .get("parentItem")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let parent_key = direct_parent_key
        .or(source_parent_key)
        .unwrap_or_else(|| fallback_parent_key.to_string());
    object.insert("parentItem".to_string(), Value::String(parent_key));
    object.insert(
        "dateAdded".to_string(),
        Value::String(snapshot.item.date_added.clone()),
    );
    object.insert(
        "dateModified".to_string(),
        Value::String(snapshot.item.date_modified.clone()),
    );
    Value::Object(object)
}

fn zotero_export_creator(creator: &runtime::LibraryCreator) -> Value {
    let mut value = json!({ "creatorType": creator.creator_type });
    let object = value
        .as_object_mut()
        .expect("creator export object is always an object");
    if creator.field_mode == "oneField" {
        if let Some(name) = creator.name.as_deref().filter(|name| !name.is_empty()) {
            object.insert("name".to_string(), Value::String(name.to_string()));
        }
    } else {
        if let Some(first_name) = creator
            .first_name
            .as_deref()
            .filter(|name| !name.is_empty())
        {
            object.insert(
                "firstName".to_string(),
                Value::String(first_name.to_string()),
            );
        }
        if let Some(last_name) = creator.last_name.as_deref().filter(|name| !name.is_empty()) {
            object.insert("lastName".to_string(), Value::String(last_name.to_string()));
        }
        if !object.contains_key("firstName")
            && !object.contains_key("lastName")
            && creator.name.as_deref().is_some_and(|name| !name.is_empty())
        {
            object.insert(
                "name".to_string(),
                Value::String(creator.name.clone().unwrap_or_default()),
            );
        }
    }
    value
}

fn zotero_export_tag(tag: &runtime::LibraryTag) -> Value {
    let mut value = json!({ "tag": tag.name });
    let object = value
        .as_object_mut()
        .expect("tag export object is always an object");
    if tag.tag_type != 0 {
        object.insert("type".to_string(), Value::Number(tag.tag_type.into()));
    }
    if let Some(color) = tag.color.as_deref().filter(|color| !color.is_empty()) {
        object.insert("color".to_string(), Value::String(color.to_string()));
    }
    value
}

fn zotero_export_relations(
    relations: &[runtime::LibraryItemRelation],
    key_by_item_id: &BTreeMap<String, String>,
) -> Value {
    let mut grouped = BTreeMap::<String, Vec<Value>>::new();
    for relation in relations {
        let target = if relation.target_kind == "item" {
            key_by_item_id
                .get(&relation.target)
                .map(|key| format!("http://zotero.org/users/local/items/{key}"))
                .unwrap_or_else(|| relation.target.clone())
        } else {
            relation.target.clone()
        };
        grouped
            .entry(relation.predicate.clone())
            .or_default()
            .push(Value::String(target));
    }
    Value::Object(
        grouped
            .into_iter()
            .map(|(predicate, targets)| (predicate, Value::Array(targets)))
            .collect(),
    )
}

fn paper_string(paper: &Value, field: &str) -> String {
    paper[field].as_str().unwrap_or_default().trim().to_string()
}

#[derive(Debug, Clone)]
struct PaperCreator {
    role: String,
    label: String,
    literal: bool,
}

fn creator_label(value: &Value) -> Option<(String, bool)> {
    if let Some(label) = value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some((label.to_string(), false));
    }
    let object = value.as_object()?;
    let literal = object
        .get("name")
        .or_else(|| object.get("literal"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(label) = literal {
        return Some((label.to_string(), true));
    }
    let given = object
        .get("firstName")
        .or_else(|| object.get("given"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_default();
    let family = object
        .get("lastName")
        .or_else(|| object.get("family"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_default();
    let label = format!("{given} {family}").trim().to_string();
    (!label.is_empty()).then_some((label, false))
}

fn creator_role(value: &Value, fallback: &str) -> String {
    value
        .get("creatorType")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn paper_creators(paper: &Value) -> Vec<PaperCreator> {
    if let Some(values) = paper.get("creators").and_then(Value::as_array) {
        let creators = values
            .iter()
            .filter_map(|value| {
                let (label, literal) = creator_label(value)?;
                Some(PaperCreator {
                    role: creator_role(value, "author"),
                    label,
                    literal,
                })
            })
            .collect::<Vec<_>>();
        if !creators.is_empty() {
            return creators;
        }
    }
    for field in ["authors", "author"] {
        if let Some(values) = paper.get(field).and_then(Value::as_array) {
            return values
                .iter()
                .filter_map(|value| {
                    let (label, literal) = creator_label(value)?;
                    Some(PaperCreator {
                        role: creator_role(value, "author"),
                        label,
                        literal,
                    })
                })
                .collect();
        }
    }
    Vec::new()
}

fn is_author_creator_role(role: &str) -> bool {
    matches!(
        role.trim().to_ascii_lowercase().as_str(),
        "author" | "bookauthor" | "seriesauthor" | "container-author" | "containerauthor"
    )
}

fn paper_authors(paper: &Value) -> Vec<String> {
    paper_creators(paper)
        .into_iter()
        .filter(|creator| is_author_creator_role(&creator.role))
        .map(|creator| creator.label)
        .collect()
}

fn citation_key_component(value: &str) -> String {
    value
        .chars()
        .filter_map(|character| {
            character
                .is_ascii_alphanumeric()
                .then_some(character.to_ascii_lowercase())
        })
        .collect()
}

fn valid_citation_key(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let key = value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | ':' | '.')
        })
        .collect::<String>();
    if key.is_empty() {
        None
    } else if key
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic())
    {
        Some(key)
    } else {
        Some(format!("ref{key}"))
    }
}

fn bibliography_citation_key(paper: &Value, used: &mut BTreeSet<String>) -> String {
    let author = paper_authors(paper)
        .into_iter()
        .next()
        .unwrap_or_else(|| "reference".to_string());
    let family = author
        .split_once(',')
        .map(|(family, _)| family)
        .or_else(|| author.split_whitespace().last())
        .unwrap_or("reference");
    let year = paper["year"]
        .as_u64()
        .map(|year| year.to_string())
        .unwrap_or_else(|| "nd".to_string());
    let title_word = paper_string(paper, "title")
        .split_whitespace()
        .map(citation_key_component)
        .find(|word| word.len() > 2)
        .unwrap_or_else(|| "work".to_string());
    let base = paper["citationKey"]
        .as_str()
        .and_then(valid_citation_key)
        .unwrap_or_else(|| {
            let family = citation_key_component(family);
            format!(
                "{}{}{}",
                if family.is_empty() { "ref" } else { &family },
                year,
                title_word
            )
        });
    let mut candidate = base.clone();
    let mut suffix = 2_usize;
    while used.contains(&candidate.to_ascii_lowercase()) {
        candidate = format!("{base}{suffix}");
        suffix += 1;
    }
    used.insert(candidate.to_ascii_lowercase());
    candidate
}

fn bibtex_value(value: &str) -> String {
    value
        .replace('\\', "\\textbackslash{}")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace('%', "\\%")
        .replace('&', "\\&")
        .replace('#', "\\#")
        .replace('_', "\\_")
}

fn creator_role_component(role: &str) -> String {
    let component = role
        .chars()
        .filter_map(|character| {
            character
                .is_ascii_alphanumeric()
                .then_some(character.to_ascii_lowercase())
        })
        .collect::<String>();
    if component.is_empty() {
        "unknown".to_string()
    } else {
        component
    }
}

fn bibtex_creator_field(role: &str, biblatex: bool) -> String {
    match role.trim().to_ascii_lowercase().as_str() {
        "author" | "bookauthor" | "seriesauthor" | "container-author" | "containerauthor" => {
            if biblatex && matches!(role.trim().to_ascii_lowercase().as_str(), "bookauthor") {
                "bookauthor".to_string()
            } else {
                "author".to_string()
            }
        }
        "editor" | "bookeditor" | "serieseditor" => "editor".to_string(),
        "translator" => "translator".to_string(),
        "commentator" | "commenter" => "commentator".to_string(),
        "annotator" => "annotator".to_string(),
        "compiler" => "compiler".to_string(),
        "director" => "director".to_string(),
        "producer" => "producer".to_string(),
        "holder" => "holder".to_string(),
        _ => format!("x-creator-{}", creator_role_component(role)),
    }
}

fn bibtex_entry_type(item_type: &str, biblatex: bool) -> &'static str {
    match item_type {
        "article" | "journalArticle" | "magazineArticle" | "newspaperArticle" | "blogPost" => {
            "article"
        }
        "book" => "book",
        "bookSection" => "incollection",
        "conferencePaper" => "inproceedings",
        "thesis" => {
            if biblatex {
                "thesis"
            } else {
                "phdthesis"
            }
        }
        "report" => "techreport",
        "webpage" => {
            if biblatex {
                "online"
            } else {
                "misc"
            }
        }
        "dataset" => {
            if biblatex {
                "dataset"
            } else {
                "misc"
            }
        }
        "preprint" => "article",
        _ => "misc",
    }
}

fn bibtex_entry(entry: &BibliographyExportEntry<'_>, biblatex: bool) -> String {
    let paper = entry.paper;
    let item_type = paper_string(paper, "itemType");
    let mut fields = vec![format!(
        "  title = {{{}}}",
        bibtex_value(&paper_string(paper, "title"))
    )];
    let mut creators_by_field = BTreeMap::<String, Vec<String>>::new();
    for creator in paper_creators(paper) {
        creators_by_field
            .entry(bibtex_creator_field(&creator.role, biblatex))
            .or_default()
            .push(bibtex_value(&creator.label));
    }
    for (field, creators) in creators_by_field {
        fields.push(format!("  {field} = {{{}}}", creators.join(" and ")));
    }
    if let Some(year) = paper["year"].as_u64() {
        fields.push(if biblatex {
            format!("  date = {{{year}}}")
        } else {
            format!("  year = {{{year}}}")
        });
    }
    let venue = paper_string(paper, "venue");
    if !venue.is_empty() {
        let field = match item_type.as_str() {
            "conferencePaper" | "bookSection" => "booktitle",
            "book" => "publisher",
            "thesis" => "school",
            "report" => "institution",
            _ if biblatex => "journaltitle",
            _ => "journal",
        };
        fields.push(format!("  {field} = {{{}}}", bibtex_value(&venue)));
    }
    for (paper_field, bib_field) in [
        ("volume", "volume"),
        ("issue", if biblatex { "number" } else { "number" }),
        ("pages", "pages"),
        ("edition", "edition"),
        ("series", "series"),
        ("language", "language"),
    ] {
        let value = paper_string(paper, paper_field);
        if !value.is_empty() {
            fields.push(format!("  {bib_field} = {{{}}}", bibtex_value(&value)));
        }
    }
    let publisher = paper_string(paper, "publisher");
    if !publisher.is_empty() {
        fields.push(format!("  publisher = {{{}}}", bibtex_value(&publisher)));
    }
    let place = paper_string(paper, "place");
    if !place.is_empty() {
        fields.push(format!(
            "  {} = {{{}}}",
            if biblatex { "location" } else { "address" },
            bibtex_value(&place),
        ));
    }
    for (paper_field, bib_field) in [("doi", "doi"), ("isbn", "isbn"), ("url", "url")] {
        let value = paper_string(paper, paper_field);
        if !value.is_empty() {
            fields.push(format!("  {bib_field} = {{{}}}", bibtex_value(&value)));
        }
    }
    if biblatex {
        let accessed = paper_string(paper, "accessed");
        if !accessed.is_empty() {
            fields.push(format!("  urldate = {{{}}}", bibtex_value(&accessed)));
        }
    }
    let abstract_text = paper_string(paper, "abstract");
    if !abstract_text.is_empty() {
        fields.push(format!("  abstract = {{{}}}", bibtex_value(&abstract_text)));
    }
    let tags = paper["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .collect::<Vec<_>>();
    if !tags.is_empty() {
        fields.push(format!(
            "  keywords = {{{}}}",
            bibtex_value(&tags.join(", "))
        ));
    }
    format!(
        "@{}{{{},\n{}\n}}",
        bibtex_entry_type(&item_type, biblatex),
        entry.citation_key,
        fields.join(",\n")
    )
}

fn ris_type(item_type: &str) -> &'static str {
    match item_type {
        "article" | "journalArticle" => "JOUR",
        "magazineArticle" => "MGZ",
        "newspaperArticle" => "NEWS",
        "book" => "BOOK",
        "bookSection" => "CHAP",
        "conferencePaper" => "CONF",
        "thesis" => "THES",
        "report" => "RPRT",
        "webpage" => "ELEC",
        _ => "GEN",
    }
}

fn ris_creator_tag(role: &str) -> &'static str {
    match role.trim().to_ascii_lowercase().as_str() {
        "author" | "bookauthor" | "seriesauthor" | "container-author" | "containerauthor" => "AU",
        "editor" | "bookeditor" | "serieseditor" => "A2",
        "translator" => "A3",
        _ => "A4",
    }
}

fn ris_entry(entry: &BibliographyExportEntry<'_>) -> String {
    let paper = entry.paper;
    let mut lines = vec![format!(
        "TY  - {}",
        ris_type(&paper_string(paper, "itemType"))
    )];
    lines.push(format!("ID  - {}", entry.citation_key));
    lines.push(format!("TI  - {}", paper_string(paper, "title")));
    lines.extend(
        paper_creators(paper)
            .into_iter()
            .map(|creator| format!("{}  - {}", ris_creator_tag(&creator.role), creator.label)),
    );
    if let Some(year) = paper["year"].as_u64() {
        lines.push(format!("PY  - {year}"));
    }
    let venue = paper_string(paper, "venue");
    if !venue.is_empty() {
        lines.push(format!("JO  - {venue}"));
    }
    for (paper_field, ris_field) in [
        ("volume", "VL"),
        ("issue", "IS"),
        ("publisher", "PB"),
        ("place", "CY"),
        ("edition", "ET"),
        ("language", "LA"),
    ] {
        let value = paper_string(paper, paper_field);
        if !value.is_empty() {
            lines.push(format!("{ris_field}  - {value}"));
        }
    }
    let pages = paper_string(paper, "pages");
    if let Some((start, end)) = pages.split_once('-').or_else(|| pages.split_once('–')) {
        lines.push(format!("SP  - {}", start.trim()));
        lines.push(format!("EP  - {}", end.trim()));
    } else if !pages.is_empty() {
        lines.push(format!("SP  - {pages}"));
    }
    for (paper_field, ris_field) in [
        ("doi", "DO"),
        ("isbn", "SN"),
        ("url", "UR"),
        ("abstract", "AB"),
    ] {
        let value = paper_string(paper, paper_field);
        if !value.is_empty() {
            lines.push(format!("{ris_field}  - {value}"));
        }
    }
    lines.push("ER  - ".to_string());
    lines.join("\n")
}

fn csl_type(item_type: &str) -> &'static str {
    match item_type {
        "article" | "journalArticle" => "article-journal",
        "magazineArticle" => "article-magazine",
        "newspaperArticle" => "article-newspaper",
        "blogPost" => "post-weblog",
        "book" => "book",
        "bookSection" => "chapter",
        "conferencePaper" => "paper-conference",
        "thesis" => "thesis",
        "report" => "report",
        "webpage" => "webpage",
        "dataset" => "dataset",
        "preprint" => "article",
        _ => "article",
    }
}

fn csl_person(author: &str) -> Value {
    let author = author.trim();
    if let Some((family, given)) = author.split_once(',') {
        return json!({ "family": family.trim(), "given": given.trim() });
    }
    let mut parts = author.split_whitespace().collect::<Vec<_>>();
    if parts.len() >= 2 {
        let family = parts.pop().unwrap_or_default();
        return json!({ "family": family, "given": parts.join(" ") });
    }
    json!({ "literal": author })
}

fn csl_creator_variable(role: &str) -> &'static str {
    match role.trim().to_ascii_lowercase().as_str() {
        "author" | "bookauthor" | "seriesauthor" => "author",
        "container-author" | "containerauthor" => "container-author",
        "editor" | "bookeditor" | "serieseditor" => "editor",
        "translator" => "translator",
        "reviewedauthor" => "reviewed-author",
        "director" => "director",
        "producer" => "producer",
        "composer" => "composer",
        "artist" | "illustrator" => "illustrator",
        "performer" => "performer",
        "castmember" => "performer",
        "scriptwriter" | "script-writer" => "script-writer",
        "interviewer" => "interviewer",
        "interviewee" => "interviewee",
        "recipient" => "recipient",
        "presenter" => "contributor",
        "podcaster" | "guest" | "host" => "contributor",
        "commenter" | "commentator" => "contributor",
        _ => "contributor",
    }
}

fn csl_creator_value(creator: &PaperCreator) -> Value {
    if creator.literal {
        json!({ "literal": creator.label })
    } else {
        csl_person(&creator.label)
    }
}

fn csl_json_entry(entry: &BibliographyExportEntry<'_>) -> Value {
    let paper = entry.paper;
    let mut item = serde_json::Map::new();
    item.insert("id".to_string(), Value::String(entry.citation_key.clone()));
    item.insert(
        "citation-key".to_string(),
        Value::String(entry.citation_key.clone()),
    );
    item.insert(
        "type".to_string(),
        Value::String(csl_type(&paper_string(paper, "itemType")).to_string()),
    );
    item.insert(
        "title".to_string(),
        Value::String(paper_string(paper, "title")),
    );
    let creators = paper_creators(paper);
    let mut creators_by_variable = BTreeMap::<String, Vec<Value>>::new();
    let mut creator_roles = Vec::new();
    for creator in &creators {
        let variable = csl_creator_variable(&creator.role);
        creators_by_variable
            .entry(variable.to_string())
            .or_default()
            .push(csl_creator_value(creator));
        creator_roles.push(json!({
            "role": creator.role,
            "variable": variable,
            "name": creator.label,
        }));
    }
    for (variable, values) in creators_by_variable {
        item.insert(variable, Value::Array(values));
    }
    if !creator_roles.is_empty() {
        // CSL has a finite set of contributor variables. Retain the original
        // Zotero creator role as a namespaced extension so custom roles and
        // institution authors can still make a lossless round trip.
        item.insert("x-creator-roles".to_string(), Value::Array(creator_roles));
    }
    if let Some(year) = paper["year"].as_u64() {
        item.insert("issued".to_string(), json!({ "date-parts": [[year]] }));
    }
    let venue = paper_string(paper, "venue");
    if !venue.is_empty() {
        item.insert("container-title".to_string(), Value::String(venue));
    }
    for (paper_field, csl_field) in [
        ("volume", "volume"),
        ("issue", "issue"),
        ("pages", "page"),
        ("publisher", "publisher"),
        ("place", "publisher-place"),
        ("edition", "edition"),
        ("series", "collection-title"),
        ("language", "language"),
    ] {
        let value = paper_string(paper, paper_field);
        if !value.is_empty() {
            item.insert(csl_field.to_string(), Value::String(value));
        }
    }
    for (paper_field, csl_field) in [
        ("doi", "DOI"),
        ("isbn", "ISBN"),
        ("url", "URL"),
        ("abstract", "abstract"),
    ] {
        let value = paper_string(paper, paper_field);
        if !value.is_empty() {
            item.insert(csl_field.to_string(), Value::String(value));
        }
    }
    Value::Object(item)
}

/// Create a local-first record for an already copied PDF. Metadata extraction
/// can enrich it later, but the attachment is immediately durable and linked
/// to one canonical row.
pub fn library_create_pdf_record_at(
    base: &Path,
    title: &str,
    relative_path: &str,
    bytes: u64,
    doi: Option<&str>,
) -> Result<LiteraturePdfRecordImportReport, String> {
    let title = collapse_whitespace(title);
    if title.is_empty() {
        return Err("a PDF record needs a title".to_string());
    }
    let item = json!({
        "itemType": "other",
        "title": title,
        "DOI": doi.map(str::trim).filter(|value| !value.is_empty()),
        "url": Value::Null,
        "tags": [],
    });
    let (record, mut paper) = canonical_record_from_standard_json(&item)
        .ok_or_else(|| "could not construct a PDF record".to_string())?;
    paper["source"] = Value::String("local_pdf".to_string());
    paper["pdf"] = json!({ "status": "downloaded", "path": relative_path, "bytes": bytes });
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? {
        drop(store);
        let _ = library_load_at(base)?;
        store = runtime::open_literature_store_at(base)?;
    }
    let result = store.upsert_canonical_record(&record)?;
    store.update_legacy_library_paper(&result.record.id, &paper)?;
    store.mark_legacy_library_bootstrap()?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&library_path_at(base), &projection)?;
    Ok(LiteraturePdfRecordImportReport {
        record_id: result.record.id,
        inserted: result.inserted,
        merged_record_ids: result.merged_record_ids,
    })
}

fn merge_imported_paper(existing: &Value, imported: Value) -> Value {
    let Some(existing) = existing.as_object() else {
        return imported;
    };
    let Some(mut merged) = imported.as_object().cloned() else {
        return imported;
    };
    // Preserve researcher-authored working data when a re-import updates the
    // same DOI/title. Bibliographic values come from the import; local reading
    // state, files, notes, annotations and evidence must never disappear.
    for key in [
        "attachments",
        "notes",
        "pdfAnnotations",
        "evidence",
        "answerChains",
        "screenings",
        "brief",
        "agentSummary",
        "verdict",
    ] {
        if existing.get(key).is_some_and(|value| !value.is_null()) {
            merged.insert(key.to_string(), existing[key].clone());
        }
    }
    for key in ["stage", "starred", "unread", "addedAt", "pdf"] {
        if existing.get(key).is_some_and(|value| !value.is_null()) {
            merged.insert(key.to_string(), existing[key].clone());
        }
    }
    for key in ["tags", "collectionIds"] {
        let mut values = existing[key].as_array().cloned().unwrap_or_default();
        for value in imported[key].as_array().into_iter().flatten() {
            if !values.contains(value) {
                values.push(value.clone());
            }
        }
        if !values.is_empty() {
            merged.insert(key.to_string(), Value::Array(values));
        }
    }
    let imported_relations_empty = imported
        .get("relations")
        .and_then(Value::as_array)
        .map_or(true, Vec::is_empty);
    if imported_relations_empty {
        if let Some(relations) = existing.get("relations").filter(|value| value.is_array()) {
            merged.insert("relations".to_string(), relations.clone());
        }
    }
    Value::Object(merged)
}

fn append_paper_array_item(paper: &mut Value, field: &str, item: Value, id_field: &str) {
    let id = item[id_field].as_str().unwrap_or_default();
    let mut values = paper[field].as_array().cloned().unwrap_or_default();
    if !id.is_empty() {
        values.retain(|existing| existing[id_field].as_str() != Some(id));
    }
    values.push(item);
    paper[field] = Value::Array(values);
}

fn zotero_item_key(item: &Value) -> Option<String> {
    item["key"]
        .as_str()
        .or_else(|| item["itemKey"].as_str())
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(ToOwned::to_owned)
}

fn zotero_parent_key(item: &Value) -> Option<String> {
    item["parentItem"]
        .as_str()
        .or_else(|| item["parentItemKey"].as_str())
        .or_else(|| item["parent"]["key"].as_str())
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(ToOwned::to_owned)
}

fn zotero_relation_values(item: &Value) -> Vec<Value> {
    let Some(relations) = item.get("relations") else {
        return Vec::new();
    };
    if let Some(values) = relations.as_array() {
        return values.clone();
    }
    let Some(object) = relations.as_object() else {
        return Vec::new();
    };
    let mut normalized = Vec::new();
    for (predicate, targets) in object {
        let targets = targets
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![targets.clone()]);
        for target in targets {
            let Some(target) = target
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            normalized.push(json!({
                "predicate": predicate,
                "target": target,
                "targetKind": "item",
            }));
        }
    }
    normalized
}

fn zotero_relation_target_key(target: &str) -> Option<String> {
    let target = target.trim().trim_end_matches('/');
    let key = target
        .strip_prefix("zotero://item/")
        .or_else(|| target.rsplit_once("/items/").map(|(_, key)| key))
        .unwrap_or(target)
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim();
    (!key.is_empty() && !key.contains('/') && !key.contains(':')).then(|| key.to_string())
}

fn resolve_imported_relation_targets(
    paper: &mut Value,
    record_by_zotero_key: &BTreeMap<String, String>,
) {
    let Some(relations) = paper.get_mut("relations").and_then(Value::as_array_mut) else {
        return;
    };
    for relation in relations {
        let Some(target) = relation["target"].as_str() else {
            continue;
        };
        let Some(target_key) = zotero_relation_target_key(target) else {
            continue;
        };
        let Some(target_item_id) = record_by_zotero_key.get(&target_key) else {
            continue;
        };
        relation["targetItemId"] = Value::String(target_item_id.clone());
        relation["targetKind"] = Value::String("item".to_string());
    }
}

fn zotero_collection_catalog(format: &str, bytes: &[u8]) -> BTreeMap<String, Value> {
    if format != "zotero-json" {
        return BTreeMap::new();
    }
    let Ok(root) = serde_json::from_slice::<Value>(bytes) else {
        return BTreeMap::new();
    };
    let entries = root["collections"]
        .as_array()
        .or_else(|| root["library"]["collections"].as_array())
        .into_iter()
        .flatten();
    entries.filter_map(zotero_collection_value).collect()
}

pub(crate) fn zotero_collection_value(collection: &Value) -> Option<(String, Value)> {
    let id = collection["key"]
        .as_str()
        .or_else(|| collection["id"].as_str())
        .or_else(|| collection["name"].as_str())?
        .trim()
        .to_string();
    let label = collection["name"]
        .as_str()
        .or_else(|| collection["label"].as_str())
        .unwrap_or(&id)
        .trim()
        .to_string();
    if id.is_empty() || label.is_empty() {
        return None;
    }
    let mut value = json!({ "id": format!("zotero:{id}"), "label": label });
    if let Some(parent) = collection["parentCollection"]
        .as_str()
        .or_else(|| collection["parentId"].as_str())
        .map(str::trim)
        .filter(|parent| !parent.is_empty())
    {
        value["parentId"] = Value::String(format!("zotero:{parent}"));
    }
    Some((id, value))
}

fn zotero_collection_values(item: &Value, catalog: &BTreeMap<String, Value>) -> Vec<Value> {
    item["collections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|collection| {
            if let Some(key) = collection
                .as_str()
                .map(str::trim)
                .filter(|key| !key.is_empty())
            {
                return Some(
                    catalog
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| json!({ "id": format!("zotero:{key}"), "label": key })),
                );
            }
            zotero_collection_value(collection).map(|(_, value)| value)
        })
        .collect()
}

fn add_zotero_collection_and_parents(
    collection: &Value,
    catalog: &BTreeMap<String, Value>,
    imported: &mut BTreeMap<String, Value>,
) {
    let mut current = collection.clone();
    let mut seen = BTreeSet::new();
    loop {
        let Some(id) = current["id"].as_str().map(ToOwned::to_owned) else {
            break;
        };
        if !seen.insert(id.clone()) {
            break;
        }
        imported.entry(id).or_insert_with(|| current.clone());
        let Some(parent_key) = current["parentId"]
            .as_str()
            .and_then(|parent| parent.strip_prefix("zotero:"))
        else {
            break;
        };
        let Some(parent) = catalog.get(parent_key) else {
            break;
        };
        current = parent.clone();
    }
}

fn zotero_attachment_source(source_json: &Path, item: &Value) -> Option<PathBuf> {
    let raw = item["path"].as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    if path.is_file() {
        return Some(path);
    }
    let root = source_json.parent()?;
    let relative = raw.strip_prefix("storage:").unwrap_or(raw);
    [
        root.join(raw),
        root.join(relative),
        zotero_item_key(item)
            .map(|key| root.join("storage").join(key).join(relative))
            .unwrap_or_default(),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

fn zotero_attachment_value(
    base: &Path,
    source_json: &Path,
    item: &Value,
    policy: AttachmentImportPolicy,
    warnings: &mut Vec<String>,
) -> Option<Value> {
    let source_key =
        zotero_item_key(item).unwrap_or_else(|| format!("item-{}", runtime::now_iso8601()));
    let raw_path = item["path"]
        .as_str()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(ToOwned::to_owned);
    let label = item["title"]
        .as_str()
        .or_else(|| item["filename"].as_str())
        .filter(|value| !value.trim().is_empty())
        .map(str::trim)
        .map(ToOwned::to_owned)
        .or_else(|| {
            raw_path
                .as_deref()
                .and_then(|path| Path::new(path).file_name())
                .and_then(|name| name.to_str())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| "Zotero attachment".to_string());
    let mime_type = item["contentType"]
        .as_str()
        .or_else(|| item["mimeType"].as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let is_pdf = mime_type
        .as_deref()
        .is_some_and(|value| value.eq_ignore_ascii_case("application/pdf"))
        || label.to_ascii_lowercase().ends_with(".pdf");
    let added_at = item["dateAdded"]
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_else(runtime::now_iso8601);
    let mut attachment = json!({
        "id": format!("zotero-attachment:{source_key}"),
        "key": source_key,
        "label": label,
        "kind": if is_pdf { "pdf" } else { "supplement" },
        "mimeType": mime_type,
        "linkMode": item["linkMode"].as_str().unwrap_or_else(|| {
            if raw_path.is_some() { "linked_file" } else { "imported_url" }
        }),
        "filename": item["filename"],
        "charset": item["charset"],
        "hash": item["hash"],
        "mtime": item["mtime"],
        "lastPageIndex": item["lastPageIndex"],
        "addedAt": added_at,
        "sourcePayload": item,
    });
    let web_url = item["url"]
        .as_str()
        .map(str::trim)
        .filter(|url| url.starts_with("http://") || url.starts_with("https://"));
    if let Some(url) = web_url {
        attachment["url"] = Value::String(url.to_string());
    }
    let source = zotero_attachment_source(source_json, item);
    // `imported_url` is a file Zotero downloaded and stores itself; its URL
    // records where it came from. Only an attachment with no file behind it
    // is a plain web link.
    if source.is_none() && web_url.is_some() {
        attachment["kind"] = Value::String("externalLink".to_string());
        return Some(attachment);
    }
    let linked = matches!(item["linkMode"].as_str(), Some("linked_file"));
    let keep_in_place = match policy {
        AttachmentImportPolicy::CopyFiles => false,
        AttachmentImportPolicy::CopyStoredKeepLinked => linked,
        AttachmentImportPolicy::LinkFiles => true,
    };
    if let (true, Some(source)) = (keep_in_place, source.as_ref()) {
        attachment["externalPath"] = Value::String(source.to_string_lossy().to_string());
        attachment["linkMode"] = Value::String("linked_file".to_string());
        if let Ok(metadata) = std::fs::metadata(source) {
            attachment["bytes"] = Value::from(metadata.len());
        }
        return Some(attachment);
    }
    if let Some(source) = source {
        let file_name = source
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("attachment");
        let destination_name = match sanitize_file_name(&format!("zotero-{source_key}-{file_name}"))
        {
            Ok(name) => name,
            Err(error) => {
                warnings.push(format!(
                    "Could not import Zotero attachment {label}: {error}"
                ));
                return Some(attachment);
            }
        };
        let destination = crate::layout::papers_dir_at(base)
            .join("attachments")
            .join(destination_name);
        if let Some(parent) = destination.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                warnings.push(format!(
                    "Could not create attachment directory for {label}: {error}"
                ));
                return Some(attachment);
            }
        }
        if !destination.exists() {
            if let Err(error) = std::fs::copy(&source, &destination) {
                warnings.push(format!("Could not copy Zotero attachment {label}: {error}"));
                return Some(attachment);
            }
        }
        match std::fs::metadata(&destination) {
            Ok(metadata) => {
                attachment["path"] = Value::String(
                    destination
                        .strip_prefix(base)
                        .unwrap_or(&destination)
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
                attachment["bytes"] = Value::from(metadata.len());
            }
            Err(error) => warnings.push(format!(
                "Could not read imported Zotero attachment {label}: {error}"
            )),
        }
    } else if let Some(path) = raw_path {
        // The export may refer to a linked local Zotero file not included with
        // the JSON. Retain its location visibly instead of discarding it.
        attachment["externalPath"] = Value::String(path);
    }
    Some(attachment)
}

fn zotero_note_value(item: &Value) -> Option<Value> {
    let content = item["note"]
        .as_str()
        .or_else(|| item["noteText"].as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let id = zotero_item_key(item).unwrap_or_else(|| format!("note-{}", runtime::now_iso8601()));
    let created_at = item["dateAdded"]
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_else(runtime::now_iso8601);
    let updated_at = item["dateModified"]
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| created_at.clone());
    Some(json!({
        "id": format!("zotero-note:{id}"),
        "key": id,
        "title": item["title"].as_str(),
        "content": content,
        "createdAt": created_at,
        "updatedAt": updated_at,
        "source": "imported",
        "sourcePayload": item,
        // Zotero notes are HTML; kept verbatim so they can go back unchanged.
        "format": "html",
    }))
}

fn zotero_annotation_value(item: &Value) -> Option<Value> {
    let quote = item["annotationText"].as_str().unwrap_or("").trim();
    let note = item["annotationComment"].as_str().unwrap_or("").trim();
    if quote.is_empty() && note.is_empty() {
        return None;
    }
    let position_page = item["annotationPosition"]
        .as_str()
        .and_then(|position| serde_json::from_str::<Value>(position).ok())
        .and_then(|position| position["pageIndex"].as_u64())
        .map(|page| page.saturating_add(1));
    // The position's page index is the physical page. A page label is what
    // the page prints ("1203" in a journal volume) and only stands in when
    // there is no position.
    let page = position_page
        .or_else(|| {
            item["annotationPageLabel"]
                .as_str()
                .and_then(|value| value.trim().parse::<u64>().ok())
        })
        .unwrap_or(1);
    let id =
        zotero_item_key(item).unwrap_or_else(|| format!("annotation-{}", runtime::now_iso8601()));
    let color = match item["annotationColor"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "#5fb236" => "green",
        "#2ea8e5" => "blue",
        "#a28ae5" => "purple",
        "#ff6666" => "red",
        _ => "yellow",
    };
    let style = match item["annotationType"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "underline" => "underline",
        "strikethrough" | "strikeout" | "strike-through" => "strikethrough",
        _ => "highlight",
    };
    let created_at = item["dateAdded"]
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_else(runtime::now_iso8601);
    let position = match &item["annotationPosition"] {
        Value::String(value) => {
            serde_json::from_str::<Value>(value).unwrap_or_else(|_| Value::String(value.clone()))
        }
        value if !value.is_null() => value.clone(),
        _ => Value::Null,
    };
    Some(json!({
        "id": format!("zotero-annotation:{id}"),
        "key": id,
        "page": page,
        "pageLabel": item["annotationPageLabel"],
        "quote": quote,
        "note": note,
        "kind": "note",
        "color": color,
        "style": style,
        "annotationType": item["annotationType"],
        "position": position,
        "sortIndex": item["annotationSortIndex"],
        "author": item["annotationAuthor"],
        "isExternal": item["isExternal"],
        "createdAt": created_at,
        "sourcePayload": item,
    }))
}

fn standard_bibliography_items(format: &str, bytes: &[u8]) -> Result<(String, Vec<Value>), String> {
    match format {
        "json" | "zotero-json" | "csl-json" => {
            let value: Value = serde_json::from_slice(bytes)
                .map_err(|error| format!("invalid bibliography JSON: {error}"))?;
            let items = value
                .as_array()
                .cloned()
                .or_else(|| value["items"].as_array().cloned())
                .ok_or_else(|| {
                    "a Zotero or CSL-JSON export must contain an item array".to_string()
                })?;
            let resolved = if items.iter().any(|item| item.get("itemType").is_some()) {
                "zotero-json"
            } else {
                "csl-json"
            };
            Ok((resolved.to_string(), items))
        }
        "ris" => Ok((
            "ris".to_string(),
            parse_ris_items(std::str::from_utf8(bytes).map_err(|_| "RIS must be UTF-8 text")?),
        )),
        "bib" | "bibtex" | "biblatex" => Ok((
            "bibtex".to_string(),
            parse_bibtex_items(
                std::str::from_utf8(bytes).map_err(|_| "BibTeX must be UTF-8 text")?,
            ),
        )),
        other => Err(format!("unsupported bibliography format: {other}")),
    }
}

fn parse_ris_items(input: &str) -> Vec<Value> {
    let mut records = Vec::new();
    let mut fields = BTreeMap::<String, Vec<String>>::new();
    let finish = |fields: &mut BTreeMap<String, Vec<String>>, records: &mut Vec<Value>| {
        let title = fields
            .get("TI")
            .or_else(|| fields.get("T1"))
            .and_then(|values| values.first())
            .cloned()
            .unwrap_or_default();
        if title.trim().is_empty() {
            fields.clear();
            return;
        }
        let type_code = fields
            .get("TY")
            .and_then(|values| values.first())
            .map(String::as_str)
            .unwrap_or("");
        let item_type = ris_item_type(type_code);
        let authors = fields
            .get("AU")
            .or_else(|| fields.get("A1"))
            .cloned()
            .unwrap_or_default();
        let mut creators = Vec::new();
        let mut seen_creators = BTreeSet::new();
        for (tag, role) in [
            ("AU", "author"),
            ("A1", "author"),
            ("A2", "editor"),
            ("A3", "translator"),
            ("A4", "contributor"),
        ] {
            for name in fields.get(tag).into_iter().flatten() {
                let name = name.trim();
                if name.is_empty() || !seen_creators.insert((role, name.to_string())) {
                    continue;
                }
                creators.push(json!({
                    "name": name,
                    "creatorType": role,
                }));
            }
        }
        let tags = fields.get("KW").cloned().unwrap_or_default();
        records.push(json!({
            "itemType": item_type,
            "title": title,
            "author": authors,
            "creators": creators,
            "date": fields.get("PY").or_else(|| fields.get("Y1")).and_then(|values| values.first()),
            "publicationTitle": fields.get("JO").or_else(|| fields.get("T2")).or_else(|| fields.get("JF")).and_then(|values| values.first()),
            "DOI": fields.get("DO").and_then(|values| values.first()),
            "ISBN": fields.get("SN").and_then(|values| values.first()),
            "url": fields.get("UR").and_then(|values| values.first()),
            "abstract": fields.get("AB").and_then(|values| values.first()),
            "volume": fields.get("VL").and_then(|values| values.first()),
            "issue": fields.get("IS").and_then(|values| values.first()),
            "pages": match (fields.get("SP").and_then(|values| values.first()), fields.get("EP").and_then(|values| values.first())) {
                (Some(start), Some(end)) => Some(format!("{start}-{end}")),
                (Some(start), None) => Some(start.clone()),
                _ => None,
            },
            "publisher": fields.get("PB").and_then(|values| values.first()),
            "place": fields.get("CY").and_then(|values| values.first()),
            "edition": fields.get("ET").and_then(|values| values.first()),
            "language": fields.get("LA").and_then(|values| values.first()),
            "tags": tags,
        }));
        fields.clear();
    };
    for raw in input.lines() {
        let line = raw.trim_end();
        if line.len() < 6
            || line.as_bytes().get(2) != Some(&b' ')
            || line.as_bytes().get(3) != Some(&b' ')
            || line.as_bytes().get(4) != Some(&b'-')
        {
            continue;
        }
        let key = line[..2].to_ascii_uppercase();
        let value = line[6..].trim().to_string();
        if key == "ER" {
            finish(&mut fields, &mut records);
        } else {
            fields.entry(key).or_default().push(value);
        }
    }
    finish(&mut fields, &mut records);
    records
}

fn ris_item_type(code: &str) -> &'static str {
    match code.trim().to_ascii_uppercase().as_str() {
        "JOUR" | "JFULL" | "EJOUR" => "article",
        "CONF" | "CPAPER" => "conferencePaper",
        "BOOK" | "EBOOK" => "book",
        "CHAP" => "bookSection",
        "THES" | "DISS" => "thesis",
        "RPRT" | "REPORT" => "report",
        "WEB" | "ELEC" => "webpage",
        _ => "other",
    }
}

fn parse_bibtex_items(input: &str) -> Vec<Value> {
    let mut items = Vec::new();
    let bytes = input.as_bytes();
    let mut cursor = 0;
    while let Some(relative) = input[cursor..].find('@') {
        let start = cursor + relative + 1;
        let type_end = input[start..]
            .find(|character: char| character == '{' || character == '(')
            .map(|offset| start + offset);
        let Some(type_end) = type_end else {
            break;
        };
        let entry_type = input[start..type_end].trim().to_ascii_lowercase();
        let opener = bytes[type_end] as char;
        let closer = if opener == '{' { '}' } else { ')' };
        let mut depth = 0_i32;
        let mut end = None;
        for (offset, character) in input[type_end..].char_indices() {
            if character == opener {
                depth += 1;
            }
            if character == closer {
                depth -= 1;
                if depth == 0 {
                    end = Some(type_end + offset);
                    break;
                }
            }
        }
        let Some(end) = end else {
            break;
        };
        let body = &input[type_end + 1..end];
        if let Some(item) = bibtex_item(&entry_type, body) {
            items.push(item);
        }
        cursor = end + 1;
    }
    items
}

fn bibtex_item(entry_type: &str, body: &str) -> Option<Value> {
    // The token before the first comma is the standard BibTeX entry key, not
    // a field. Retaining it is essential for a Zotero/BibTeX -> SomniQ -> TeX
    // round trip: existing \cite{key} commands must keep resolving.
    let (entry_key, fields) = body.split_once(',')?;
    let entry_key = entry_key.trim();
    let mut values = BTreeMap::new();
    for field in split_bibtex_fields(fields) {
        let Some((key, value)) = field.split_once('=') else {
            continue;
        };
        values.insert(
            key.trim().to_ascii_lowercase(),
            unquote_bibtex(value.trim()),
        );
    }
    let title = values.get("title")?.trim();
    if title.is_empty() {
        return None;
    }
    let authors = values
        .get("author")
        .map(|value| {
            value
                .split(" and ")
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut creators = Vec::new();
    for (field, role) in [
        ("author", "author"),
        ("editor", "editor"),
        ("translator", "translator"),
        ("commentator", "commentator"),
        ("annotator", "annotator"),
        ("director", "director"),
        ("producer", "producer"),
        ("holder", "holder"),
    ] {
        if let Some(value) = values.get(field) {
            creators.extend(
                value
                    .split(" and ")
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(|name| json!({ "name": name, "creatorType": role })),
            );
        }
    }
    let tags = values
        .get("keywords")
        .map(|value| {
            value
                .split([',', ';'])
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(json!({
        "itemType": bibtex_item_type(entry_type), "title": title, "author": authors,
        "creators": creators,
        "date": values.get("date").or_else(|| values.get("year")),
        "publicationTitle": values.get("journaltitle").or_else(|| values.get("journal")).or_else(|| values.get("booktitle")).or_else(|| values.get("publisher")),
        "DOI": values.get("doi"), "ISBN": values.get("isbn"), "url": values.get("url"), "abstract": values.get("abstract"),
        "citationKey": values.get("citationkey").or_else(|| values.get("key")).cloned().or_else(|| (!entry_key.is_empty()).then(|| entry_key.to_string())),
        "volume": values.get("volume"), "issue": values.get("number").or_else(|| values.get("issue")), "pages": values.get("pages"),
        "publisher": values.get("publisher"), "place": values.get("location").or_else(|| values.get("address")),
        "edition": values.get("edition"), "series": values.get("series").or_else(|| values.get("collection")),
        "language": values.get("language"), "accessDate": values.get("urldate"), "tags": tags,
    }))
}

fn bibtex_item_type(entry_type: &str) -> &'static str {
    match entry_type {
        "article" => "article",
        "book" | "mvbook" => "book",
        "inbook" | "incollection" => "bookSection",
        "inproceedings" | "conference" | "proceedings" => "conferencePaper",
        "phdthesis" | "mastersthesis" | "thesis" => "thesis",
        "techreport" | "report" => "report",
        "online" | "www" => "webpage",
        "unpublished" | "preprint" => "preprint",
        _ => "other",
    }
}

fn split_bibtex_fields(input: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut start = 0;
    let mut depth = 0_i32;
    let mut quoted = false;
    for (index, character) in input.char_indices() {
        match character {
            '"' if depth == 0 => quoted = !quoted,
            '{' if !quoted => depth += 1,
            '}' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                fields.push(input[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    if !input[start..].trim().is_empty() {
        fields.push(input[start..].trim());
    }
    fields
}

fn unquote_bibtex(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .trim_start_matches('{')
        .trim_end_matches('}')
        .replace(['{', '}'], "")
        .trim()
        .to_string()
}

fn normalized_standard_item_type(item: &Value) -> String {
    let raw = item
        .get("itemType")
        .or_else(|| item.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("article")
        .trim();
    match raw.to_ascii_lowercase().as_str() {
        "article-journal" => "journalArticle".to_string(),
        "article-magazine" => "magazineArticle".to_string(),
        "article-newspaper" => "newspaperArticle".to_string(),
        "paper-conference" => "conferencePaper".to_string(),
        "chapter" => "bookSection".to_string(),
        "post-weblog" => "blogPost".to_string(),
        "webpage" => "webpage".to_string(),
        "dataset" => "dataset".to_string(),
        "report" => "report".to_string(),
        "thesis" => "thesis".to_string(),
        "book" => "book".to_string(),
        "article" => "article".to_string(),
        _ => raw.to_string(),
    }
}

fn standard_creator_values(item: &Value) -> Vec<Value> {
    if let Some(values) = item.get("creators").and_then(Value::as_array) {
        return values.clone();
    }
    let mut creators = Vec::new();
    for (field, role) in [
        ("author", "author"),
        ("container-author", "container-author"),
        ("editor", "editor"),
        ("collection-editor", "seriesEditor"),
        ("translator", "translator"),
        ("reviewed-author", "reviewedAuthor"),
        ("director", "director"),
        ("producer", "producer"),
        ("composer", "composer"),
        ("illustrator", "artist"),
        ("performer", "performer"),
        ("script-writer", "scriptwriter"),
        ("interviewer", "interviewer"),
        ("interviewee", "interviewee"),
        ("recipient", "recipient"),
        ("contributor", "contributor"),
    ] {
        for person in item
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let mut creator = person.as_object().cloned().unwrap_or_else(|| {
                let mut object = serde_json::Map::new();
                object.insert("name".to_string(), person.clone());
                object
            });
            creator
                .entry("creatorType".to_string())
                .or_insert_with(|| Value::String(role.to_string()));
            creators.push(Value::Object(creator));
        }
    }
    if let Some(role_metadata) = item.get("x-creator-roles").and_then(Value::as_array) {
        for metadata in role_metadata {
            let Some(role) = metadata
                .get("role")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|role| !role.is_empty())
            else {
                continue;
            };
            let Some(label) = metadata
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let variable = metadata
                .get("variable")
                .and_then(Value::as_str)
                .unwrap_or("contributor");
            let same_variable = creators.iter().position(|creator| {
                let Some((existing_label, _)) = creator_label(creator) else {
                    return false;
                };
                existing_label == label
                    && csl_creator_variable(&creator_role(creator, "author")) == variable
            });
            if let Some(index) = same_variable {
                if let Some(object) = creators[index].as_object_mut() {
                    object.insert("creatorType".to_string(), Value::String(role.to_string()));
                }
            } else {
                creators.push(json!({
                    "name": label,
                    "creatorType": role,
                }));
            }
        }
    }
    creators
}

/// First plausible four-digit year in a free-form date ("May 2020",
/// "2020/05/01", "15 Mar. 1999"). Zotero keeps dates as typed.
fn year_in_date_text(value: &str) -> Option<u32> {
    let bytes = value.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_digit() {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end - start == 4 {
            if let Ok(year) = value[start..end].parse::<u32>() {
                if (1000..=2999).contains(&year) {
                    return Some(year);
                }
            }
        }
        start = end;
    }
    None
}

fn canonical_record_from_standard_json(item: &Value) -> Option<(runtime::CanonicalRecord, Value)> {
    let title = item["title"]
        .as_str()
        .map(collapse_whitespace)
        .filter(|value| !value.is_empty())?;
    let item_type = normalized_standard_item_type(item);
    if matches!(item_type.as_str(), "attachment" | "note" | "annotation") {
        return None;
    }
    let creator_values = standard_creator_values(item);
    let authors = creator_values
        .iter()
        .filter(|person| {
            person
                .get("creatorType")
                .and_then(Value::as_str)
                .is_none_or(is_author_creator_role)
        })
        .filter_map(|person| {
            person.as_str().map(str::to_string).or_else(|| {
                let family = person["lastName"]
                    .as_str()
                    .or_else(|| person["family"].as_str())
                    .unwrap_or("")
                    .trim();
                let given = person["firstName"]
                    .as_str()
                    .or_else(|| person["given"].as_str())
                    .unwrap_or("")
                    .trim();
                let literal = person["name"]
                    .as_str()
                    .or_else(|| person["literal"].as_str())
                    .unwrap_or("")
                    .trim();
                let joined = if !literal.is_empty() {
                    literal.to_string()
                } else {
                    format!("{given} {family}").trim().to_string()
                };
                (!joined.is_empty()).then_some(joined)
            })
        })
        .collect::<Vec<_>>();
    let doi = non_empty(
        item["DOI"]
            .as_str()
            .or_else(|| item["doi"].as_str())
            .unwrap_or(""),
    );
    let isbn = non_empty(
        item["ISBN"]
            .as_str()
            .or_else(|| item["isbn"].as_str())
            .unwrap_or(""),
    );
    let url = non_empty(
        item["url"]
            .as_str()
            .or_else(|| item["URL"].as_str())
            .unwrap_or(""),
    );
    let year = item["date"]
        .as_str()
        .and_then(year_in_date_text)
        .or_else(|| {
            item["issued"]["date-parts"]
                .get(0)
                .and_then(|part| part.get(0))
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
        });
    let venue = item["publicationTitle"]
        .as_str()
        .or_else(|| item["container-title"].as_str())
        .or_else(|| item["bookTitle"].as_str())
        .or_else(|| item["proceedingsTitle"].as_str())
        .or_else(|| item["conferenceName"].as_str())
        .or_else(|| item["repository"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let abstract_text = item["abstractNote"]
        .as_str()
        .or_else(|| item["abstract"].as_str())
        .unwrap_or("")
        .to_string();
    let date = item["date"]
        .as_str()
        .or_else(|| item["issued"]["raw"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let volume = item["volume"].as_str().unwrap_or("").trim().to_string();
    let issue = item["issue"]
        .as_str()
        .or_else(|| item["number"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let pages = item["pages"]
        .as_str()
        .or_else(|| item["page"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let publisher = item["publisher"].as_str().unwrap_or("").trim().to_string();
    let place = item["place"]
        .as_str()
        .or_else(|| item["publisher-place"].as_str())
        .or_else(|| item["location"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let edition = item["edition"].as_str().unwrap_or("").trim().to_string();
    let series = item["series"]
        .as_str()
        .or_else(|| item["collection-title"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let language = item["language"].as_str().unwrap_or("").trim().to_string();
    let accessed = item["accessDate"]
        .as_str()
        .or_else(|| item["accessed"]["raw"].as_str())
        .or_else(|| item["urldate"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let tags = item["tags"]
        .as_array()
        .map(|tags| {
            tags.iter()
                .filter_map(|tag| {
                    tag.as_str()
                        .map(str::to_string)
                        .or_else(|| tag["tag"].as_str().map(str::to_string))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let now = runtime::now_iso8601();
    let id = runtime::canonical_record_id(doi.as_deref(), None, None, &title);
    let mut observation_fields = item.clone();
    if !creator_values.is_empty() {
        if let Some(object) = observation_fields.as_object_mut() {
            object.insert("creators".to_string(), Value::Array(creator_values.clone()));
        }
    }
    let paper = json!({ "id": id, "title": title, "authors": authors, "creators": creator_values, "year": year, "date": date, "venue": venue, "doi": doi, "url": url, "abstract": abstract_text, "itemType": item_type.clone(), "isbn": isbn, "citationKey": item["citationKey"].as_str().or_else(|| item["citation-key"].as_str()), "volume": volume, "issue": issue, "pages": pages, "publisher": publisher, "place": place, "edition": edition, "series": series, "language": language, "accessed": accessed, "tags": tags, "collectionIds": [], "searchIds": [], "stage": "inbox", "starred": false, "unread": true, "source": "standard_import", "addedAt": now, "pdf": { "status": "none" }, "attachments": [], "evidence": [], "answerChains": [], "pdfAnnotations": [], "notes": [] });
    Some((
        runtime::CanonicalRecord {
            schema_version: runtime::LITERATURE_SCHEMA_VERSION,
            id,
            revision: 1,
            normalized_title: runtime::normalized_record_title(&title),
            title,
            authors,
            year,
            venue,
            abstract_text,
            url,
            pdf_url: None,
            identifiers: runtime::RecordIdentifiers {
                doi,
                arxiv_id: None,
                scopus_id: None,
                source_ids: BTreeMap::new(),
            },
            provenance: vec![runtime::RecordProvenance {
                source: "standard_import".to_string(),
                external_id: None,
                search_run_id: None,
                artifact_id: None,
                observed_at: now.clone(),
            }],
            field_conflicts: Vec::new(),
            observations: vec![runtime::RecordObservation {
                source: "standard_import".to_string(),
                external_id: None,
                artifact_id: None,
                observed_at: now.clone(),
                fields: observation_fields,
            }],
            metadata: json!({ "standard": { "itemType": item_type, "key": zotero_item_key(item), "isbn": isbn, "citationKey": item["citationKey"].as_str().or_else(|| item["citation-key"].as_str()), "date": date, "volume": volume, "issue": issue, "pages": pages, "publisher": publisher, "place": place, "edition": edition, "series": series, "language": language, "accessed": accessed } }),
            created_at: now.clone(),
            updated_at: now,
        },
        paper,
    ))
}

pub fn empty_library() -> Value {
    json!({
        "version": 1,
        "papers": [],
        "searches": [],
        "collections": [],
        "reviewTasks": [],
        "screenRuns": []
    })
}

// Keep the one-time migration separate from materialization. A normal desktop
// read needs neither a compatibility export nor a second full projection.
fn bootstrap_library(base: &Path, store: &mut runtime::LiteratureStore) -> Result<bool, String> {
    if store.has_legacy_library_bootstrap()? {
        return Ok(false);
    }
    let existing_path = existing_library_path_at(base);
    let legacy = load_legacy_library_file(&existing_path)?;
    if existing_path.exists() {
        store.import_legacy_library(&existing_path)?;
    } else {
        store.mark_legacy_library_bootstrap()?;
    }
    Ok(legacy["papers"]
        .as_array()
        .is_some_and(|papers| !papers.is_empty()))
}

pub fn library_load_at(base: &Path) -> Result<Value, String> {
    let path = library_path_at(base);
    let mut store = runtime::open_literature_store_at(base)?;
    let had_legacy_papers = bootstrap_library(base, &mut store)?;
    let projection = current_library_projection(&store)?;
    if projection["papers"]
        .as_array()
        .is_some_and(|papers| !papers.is_empty())
        || had_legacy_papers
    {
        write_library_file(&path, &projection)?;
    }
    Ok(projection)
}

pub fn library_save_at(base: &Path, library: &Value) -> Result<(), String> {
    if !library.is_object() {
        return Err("library must be a JSON object".to_string());
    }
    let path = library_path_at(base);
    let existing_path = existing_library_path_at(base);
    let mut store = runtime::open_literature_store_at(base)?;
    if !store.has_legacy_library_bootstrap()? && existing_path.exists() {
        store.import_legacy_library(&existing_path)?;
    }
    store.sync_legacy_library_snapshot(library)?;
    let projection = project_legacy_library(
        &store,
        &store.legacy_library_projection_meta()?,
        &store.list_canonical_records()?,
        &store.list_search_runs(None)?,
    )?;
    write_library_file(&path, &projection)
}

fn load_legacy_library_file(path: &Path) -> Result<Value, String> {
    let backup = path.with_extension("json.bak");
    if !path.exists() {
        return if backup.exists() {
            read_json_file(&backup)
        } else {
            Ok(empty_library())
        };
    }
    match read_json_file(path) {
        Ok(library) => Ok(library),
        Err(primary_error) if backup.exists() => read_json_file(&backup).map_err(|backup_error| {
            format!("{primary_error}; backup recovery failed: {backup_error}")
        }),
        Err(error) => Err(error),
    }
}

fn write_library_file(path: &Path, library: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let backup = path.with_extension("json.bak");
    let data = serde_json::to_vec_pretty(library).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
    let had_existing = path.exists();
    if had_existing {
        std::fs::copy(&path, &backup).map_err(|e| e.to_string())?;
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    if let Err(error) = std::fs::rename(&tmp, &path) {
        if had_existing {
            let _ = std::fs::copy(&backup, &path);
        }
        return Err(format!(
            "failed to refresh the legacy library projection: {error}"
        ));
    }
    Ok(())
}

fn project_legacy_library(
    store: &runtime::LiteratureStore,
    metadata: &Value,
    records: &[runtime::CanonicalRecord],
    runs: &[runtime::SearchRun],
) -> Result<Value, String> {
    let relations = store.library_relation_snapshot_for(
        records
            .iter()
            .map(|record| record.id.clone())
            .collect::<Vec<_>>(),
    )?;
    let item_visibility = store.library_item_visibility()?;
    let mut library = metadata.as_object().cloned().unwrap_or_default();
    library.insert("version".to_string(), Value::from(1));
    let mut search_ids_by_record = BTreeMap::<String, BTreeSet<String>>::new();
    for run in runs {
        let search_id = format!("search-run:{}", run.id);
        for record_id in &run.record_ids {
            search_ids_by_record
                .entry(record_id.clone())
                .or_default()
                .insert(search_id.clone());
        }
    }
    let mut papers = Vec::new();
    let mut trash = Vec::new();
    for record in records {
        let hidden_by_item = item_visibility
            .get(&record.id)
            .is_some_and(|(deleted, trashed)| *deleted || *trashed);
        let hidden_by_legacy = record.metadata["legacyLibraryHidden"].as_bool() == Some(true);
        let paper = project_legacy_paper(
            record,
            search_ids_by_record.get(&record.id),
            relations.items.get(&record.id),
        )?;
        if hidden_by_item || hidden_by_legacy {
            trash.push(paper);
        } else {
            papers.push(paper);
        }
    }
    library.insert("papers".to_string(), Value::Array(papers));
    library.insert("trash".to_string(), Value::Array(trash));
    let normalized_searches = store.library_saved_searches()?;
    let mut searches = if normalized_searches.is_empty() {
        library
            .get("searches")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else {
        normalized_searches
            .iter()
            .map(project_library_saved_search)
            .collect()
    };
    // Saved searches that mirror a SearchRun are regenerated below from the
    // run itself. A stored copy would be a second home for the same search:
    // the run loop could no longer tell that the run was already represented,
    // so it appended a duplicate, and deleting either copy was undone by the
    // other on the next load.
    searches.retain(|entry| {
        entry["id"]
            .as_str()
            .is_none_or(|id| runtime::search_run_id_for_saved_search(id).is_none())
    });
    let hidden_search_run_ids = library
        .get("hiddenSearchRunIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect::<std::collections::BTreeSet<_>>();
    searches.retain(|entry| {
        !projected_search_run_id(entry).is_some_and(|run_id| hidden_search_run_ids.contains(run_id))
    });
    let known_run_ids = searches
        .iter()
        .filter_map(|entry| projected_search_run_id(entry).map(str::to_string))
        .collect::<std::collections::BTreeSet<_>>();
    for run in runs {
        if known_run_ids.contains(&run.id) || hidden_search_run_ids.contains(&run.id) {
            continue;
        }
        let protocol = store.load_protocol(&run.protocol_id)?;
        searches.push(json!({
            "id": format!("search-run:{}", run.id),
            "searchRunId": run.id,
            "protocolId": run.protocol_id,
            "query": projected_search_query(run, protocol.as_ref()),
            "ranAt": run.started_at,
            "completedAt": run.completed_at,
            "status": run.status,
            "resultCount": run.record_ids.len(),
            "newCount": 0,
            "sources": run.source_attempts.iter().map(|attempt| attempt.source.clone()).collect::<BTreeSet<_>>(),
        }));
    }
    library.insert("searches".to_string(), Value::Array(searches));
    library.insert("collections".to_string(), json!(relations.collections));
    library
        .entry("reviewTasks".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    library
        .entry("screenRuns".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    Ok(Value::Object(library))
}

/// The run a projected saved search stands for, whether the entry carries an
/// explicit `searchRunId` or only the `search-run:<id>` identifier an older
/// projection left behind.
fn projected_search_run_id(entry: &Value) -> Option<&str> {
    entry["searchRunId"]
        .as_str()
        .map(str::trim)
        .filter(|run_id| !run_id.is_empty())
        .or_else(|| {
            entry["id"]
                .as_str()
                .and_then(runtime::search_run_id_for_saved_search)
        })
}

fn project_library_saved_search(search: &runtime::LibrarySavedSearch) -> Value {
    json!({
        "id": search.id,
        "name": search.name,
        "query": search.query,
        "sources": search.sources,
        "dynamic": search.dynamic,
        "version": search.version,
        "conditions": search.conditions,
        "ranAt": search.updated_at,
        "resultCount": 0,
        "newCount": 0,
    })
}

fn projected_search_query(
    run: &runtime::SearchRun,
    protocol: Option<&runtime::SearchProtocol>,
) -> String {
    const QUERY_POINTERS: &[&str] = &[
        "/query",
        "/params/search",
        "/params/query",
        "/params/query.bibliographic",
        "/params/query.title",
        "/preview/query/query",
        "/preview/query/search",
        "/preview/query/search_query",
        "/requests/0/query",
        "/requests/0/query/query",
        "/requests/0/query/search",
        "/requests/0/query/search_query",
    ];
    run.source_attempts
        .iter()
        .rev()
        .find_map(|attempt| {
            QUERY_POINTERS.iter().find_map(|pointer| {
                attempt
                    .request
                    .pointer(pointer)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|query| !query.is_empty())
                    .map(str::to_string)
            })
        })
        .or_else(|| protocol.and_then(projected_protocol_query))
        .unwrap_or_else(|| format!("SearchRun {}", run.id))
}

fn projected_protocol_query(protocol: &runtime::SearchProtocol) -> Option<String> {
    protocol
        .draft
        .queries
        .values()
        .chain(
            protocol
                .draft
                .query_variants
                .values()
                .flat_map(|variants| variants.iter().map(|variant| &variant.query)),
        )
        .chain(std::iter::once(&protocol.draft.question))
        .map(String::as_str)
        .map(str::trim)
        .find(|query| !query.is_empty())
        .map(str::to_string)
}

fn project_legacy_paper(
    record: &runtime::CanonicalRecord,
    projected_search_ids: Option<&BTreeSet<String>>,
    relations: Option<&runtime::LibraryItemRelations>,
) -> Result<Value, String> {
    let mut paper = record.metadata["legacyLibrary"]
        .as_object()
        .cloned()
        .or_else(|| {
            record
                .metadata
                .as_object()
                .cloned()
                .filter(|value| value.contains_key("stage"))
        })
        .unwrap_or_default();
    paper.insert("id".to_string(), Value::String(record.id.clone()));
    paper.insert("title".to_string(), Value::String(record.title.clone()));
    paper.insert("authors".to_string(), json!(record.authors));
    paper.insert("year".to_string(), json!(record.year));
    paper.insert("venue".to_string(), Value::String(record.venue.clone()));
    paper.insert("doi".to_string(), json!(record.identifiers.doi));
    paper.insert("arxivId".to_string(), json!(record.identifiers.arxiv_id));
    paper.insert("url".to_string(), json!(record.url));
    paper.insert(
        "abstract".to_string(),
        Value::String(record.abstract_text.clone()),
    );
    // Rebuild promoted Zotero fields from the newest normalized local
    // observation. The old legacy object is only a compatibility shell; it
    // must not win over a field that the user just cleared or edited.
    for key in [
        "date",
        "year",
        "ISBN",
        "isbn",
        "DOI",
        "doi",
        "URL",
        "url",
        "abstractNote",
        "publicationTitle",
        "container-title",
        "bookTitle",
        "accessDate",
        "accessed",
        "urldate",
        "volume",
        "issue",
        "number",
        "pages",
        "page",
        "publisher",
        "place",
        "publisher-place",
        "location",
        "edition",
        "series",
        "collection-title",
        "language",
        "citationKey",
        "citation-key",
        "rating",
        "metadataFields",
    ] {
        paper.remove(key);
    }
    // The cleanup above deliberately removes stale compatibility aliases.
    // Reinsert the canonical identity fields afterwards so exports keep using
    // the current record identifiers instead of an old projection value.
    paper.insert("year".to_string(), json!(record.year));
    paper.insert("doi".to_string(), json!(record.identifiers.doi));
    paper.insert("url".to_string(), json!(record.url));
    let latest_fields = record
        .observations
        .iter()
        .rev()
        .find_map(|observation| observation.fields.as_object());
    if let Some(fields) = latest_fields {
        if let Some(creators) = fields.get("creators").filter(|value| value.is_array()) {
            paper.insert("creators".to_string(), creators.clone());
        }
        let metadata_fields = fields
            .iter()
            .filter_map(|(key, value)| {
                projected_scalar_text(value).map(|value| (key.clone(), Value::String(value)))
            })
            .collect::<serde_json::Map<_, _>>();
        if !metadata_fields.is_empty() {
            paper.insert("metadataFields".to_string(), Value::Object(metadata_fields));
        }
        let promoted = [
            ("date", "date"),
            ("ISBN", "isbn"),
            ("volume", "volume"),
            ("issue", "issue"),
            ("pages", "pages"),
            ("publisher", "publisher"),
            ("place", "place"),
            ("edition", "edition"),
            ("series", "series"),
            ("language", "language"),
            ("accessDate", "accessed"),
            ("citationKey", "citationKey"),
        ];
        if let Some(rating) = fields
            .get("rating")
            .and_then(projected_scalar_text)
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|v| (1..=5).contains(v))
        {
            paper.insert("rating".into(), json!(rating));
        }
        for (source, target) in promoted {
            if let Some(value) = fields.get(source).and_then(projected_scalar_text) {
                paper.insert(target.to_string(), Value::String(value));
            }
        }
    }
    if let Some(relations) = relations {
        paper.insert("tags".to_string(), json!(relations.tags));
        paper.insert("collectionIds".to_string(), json!(relations.collection_ids));
        paper.insert(
            "attachments".to_string(),
            Value::Array(
                relations
                    .attachments
                    .iter()
                    .map(project_library_attachment)
                    .collect(),
            ),
        );
        paper.insert(
            "notes".to_string(),
            Value::Array(relations.notes.iter().map(project_library_note).collect()),
        );
        paper.insert(
            "pdfAnnotations".to_string(),
            Value::Array(
                relations
                    .annotations
                    .iter()
                    .map(project_library_annotation)
                    .collect(),
            ),
        );
        paper.insert("relations".to_string(), json!(relations.relations));
    }
    if paper
        .get("source")
        .and_then(Value::as_str)
        .map(|source| source.trim().is_empty())
        .unwrap_or(true)
    {
        paper.insert(
            "source".to_string(),
            Value::String(
                record
                    .provenance
                    .first()
                    .map(|provenance| provenance.source.clone())
                    .unwrap_or_else(|| "canonical_store".to_string()),
            ),
        );
    }
    paper
        .entry("tags".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    paper
        .entry("collectionIds".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    let mut search_ids = paper
        .get("searchIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    if let Some(projected_search_ids) = projected_search_ids {
        search_ids.extend(projected_search_ids.iter().cloned());
    }
    paper.insert("searchIds".to_string(), json!(search_ids));
    paper
        .entry("stage".to_string())
        .or_insert_with(|| Value::String("inbox".to_string()));
    paper
        .entry("starred".to_string())
        .or_insert_with(|| Value::Bool(false));
    paper
        .entry("unread".to_string())
        .or_insert_with(|| Value::Bool(true));
    paper
        .entry("addedAt".to_string())
        .or_insert_with(|| Value::String(record.created_at.clone()));
    paper
        .entry("evidence".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    let mut pdf = paper
        .get("pdf")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    pdf.entry("status".to_string())
        .or_insert_with(|| Value::String("none".to_string()));
    if let Some(url) = &record.pdf_url {
        pdf.insert("url".to_string(), Value::String(url.clone()));
    }
    paper.insert("pdf".to_string(), Value::Object(pdf));
    Ok(Value::Object(paper))
}

fn project_library_attachment(attachment: &runtime::LibraryAttachment) -> Value {
    json!({
        "id": attachment.id,
        "label": attachment.label,
        "kind": attachment.kind,
        "path": attachment.path,
        "url": attachment.url,
        "externalPath": attachment.external_path,
        "mimeType": attachment.mime_type,
        "bytes": attachment.bytes,
        "linkMode": attachment.link_mode,
        "filename": attachment.filename,
        "charset": attachment.charset,
        "hash": attachment.hash,
        "mtime": attachment.mtime,
        "lastPageIndex": attachment.last_page_index,
        "sourcePayload": attachment.source_payload,
        "addedAt": attachment.added_at,
    })
}

fn project_library_note(note: &runtime::LibraryNote) -> Value {
    json!({
        "id": note.id,
        "title": note.title,
        "content": note.content,
        "createdAt": note.created_at,
        "updatedAt": note.updated_at,
        "annotationId": note.annotation_id,
        "attachmentId": note.attachment_id,
        "evidenceId": note.evidence_id,
        "source": note.source,
        "sourcePayload": note.source_payload,
        "format": note.format,
    })
}

fn project_library_annotation(annotation: &runtime::LibraryAnnotation) -> Value {
    json!({
        "id": annotation.id,
        "page": annotation.page,
        "pageLabel": annotation.page_label,
        "quote": annotation.quote,
        "note": annotation.note,
        "kind": annotation.kind,
        "color": annotation.color,
        "style": annotation.style,
        "rects": annotation.rects,
        "source": annotation.source,
        "imageFingerprint": annotation.image_fingerprint,
        "sourceId": annotation.source_id,
        "evidenceId": annotation.evidence_id,
        "annotationType": annotation.annotation_type,
        "position": annotation.position,
        "sortIndex": annotation.sort_index,
        "author": annotation.author,
        "isExternal": annotation.is_external,
        "sourcePayload": annotation.source_payload,
        "createdAt": annotation.created_at,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertStats {
    pub search_id: Option<String>,
    pub added: usize,
    pub merged: usize,
    pub total: usize,
    pub library_path: String,
}

/// Refresh the legacy JSON projection for records that have already been
/// committed to the canonical store. This compatibility endpoint deliberately
/// cannot turn arbitrary Chat output into a second ingestion path.
pub fn library_upsert_at(
    base: &Path,
    records: &[Value],
    _search: Option<&UpsertSearch>,
) -> Result<UpsertStats, String> {
    let store = runtime::open_literature_store_at(base)?;
    for record in records {
        let record_id = record_str(record, "id");
        if record_id.is_empty() {
            return Err("LiteratureLibraryUpsert requires canonical record ids; use LiteratureSearch to create a SearchRun first".to_string());
        }
        if store.load_canonical_record(record_id)?.is_none() {
            return Err(format!(
                "record {record_id:?} is not in the canonical literature store; LiteratureLibraryUpsert cannot ingest untracked records. Use LiteratureSearch or a saved SearchProtocol instead."
            ));
        }
    }
    drop(store);
    let library = library_load_at(base)?;
    let total = library["papers"].as_array().map_or(0, Vec::len);
    Ok(UpsertStats {
        search_id: None,
        added: 0,
        merged: records.len(),
        total,
        library_path: library_path_at(base).to_string_lossy().into_owned(),
    })
}

fn record_str<'a>(record: &'a Value, key: &str) -> &'a str {
    record[key].as_str().unwrap_or_default().trim()
}

fn record_title(record: &Value) -> String {
    collapse_whitespace(record_str(record, "title"))
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn projected_scalar_text(value: &Value) -> Option<String> {
    let value = match value {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => return None,
    };
    non_empty(&value)
}

// ── Remote search ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePaper {
    pub id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u32>,
    pub venue: String,
    pub doi: Option<String>,
    pub arxiv_id: Option<String>,
    #[serde(rename = "abstract")]
    pub summary: String,
    pub url: Option<String>,
    pub pdf_url: Option<String>,
    pub source: String,
    pub published: Option<String>,
    pub cited_by: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCount {
    pub source: String,
    pub count: usize,
}

#[derive(Debug)]
pub struct SearchOutcome {
    pub papers: Vec<RemotePaper>,
    pub warnings: Vec<String>,
    pub source_counts: Vec<SourceCount>,
}

/// A source-level adapter result. It carries everything the durable
/// `SearchRun` needs without exposing credentials: exact sanitized requests,
/// raw provider bodies, count/quota metadata, and normalized records.
#[derive(Debug)]
struct AdapterSearchOutcome {
    papers: Vec<RemotePaper>,
    /// Per-variant one-based rank for each entry of `papers`, positionally
    /// aligned with it. Single-stream adapters leave it empty; only the
    /// variant-fusing wrapper knows which query variant produced a paper, and
    /// that attribution would otherwise be lost in the fused ordering.
    variant_ranks: Vec<BTreeMap<String, u32>>,
    request: Value,
    raw_artifacts: Vec<AdapterArtifact>,
    hit_count: Option<u64>,
    quota: Value,
    warnings: Vec<String>,
    coverage_note: Option<String>,
    coverage: runtime::SearchCoverage,
}

#[derive(Debug)]
struct AdapterArtifact {
    kind: String,
    extension: String,
    media_type: String,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
struct AdapterAvailability {
    status: &'static str,
    execution_mode: &'static str,
    coverage_note: &'static str,
    quota_policy: &'static str,
}

/// Whether the source called `source` can run here, through its registered
/// [`LiteratureSource`]; an unregistered name is a recorded coverage gap.
fn adapter_availability(source: &str) -> AdapterAvailability {
    literature_source(source).map_or_else(
        || builtin_availability(source),
        |found| found.availability(),
    )
}

/// The built-in indexes' availability (the [`Engine`] side of the contract).
fn builtin_availability(source: &str) -> AdapterAvailability {
    match source.trim().to_ascii_lowercase().as_str() {
        "scopus" => scopus_availability(scopus_api_key().is_ok(), school_route_signed_in()),
        "openalex" => AdapterAvailability {
            status: "available",
            execution_mode: "confirmed_network_search",
            coverage_note:
                "Open metadata coverage; abstract and OA fields depend on the indexed work record.",
            quota_policy:
                "Captures exposed rate-limit headers; OPENALEX_MAILTO remains request-only.",
        },
        "semantic-scholar" | "semantic_scholar" | "semanticscholar"
            if semantic_scholar_api_key().is_none() =>
        {
            AdapterAvailability {
                status: "missing_credentials",
                execution_mode: "not_available",
                // The anonymous pool is shared across every unauthenticated
                // client on the internet and answers with HTTP 429 rather than
                // results. Spending three retries per query variant on it turned
                // every run partial and produced nothing; recording the gap is
                // both faster and truthful.
                coverage_note: "Semantic Scholar was requested but SEMANTIC_SCHOLAR_API_KEY is not configured; its anonymous pool answers with HTTP 429 instead of results, so the run records an explicit unauthorised source attempt rather than spending retries on it.",
                quota_policy: "Configure SEMANTIC_SCHOLAR_API_KEY in Settings before execution.",
            }
        }
        "semantic-scholar" | "semantic_scholar" | "semanticscholar" => AdapterAvailability {
            status: "available",
            execution_mode: "confirmed_network_search",
            coverage_note: "Metadata and citation coverage from Semantic Scholar.",
            quota_policy: "Uses SEMANTIC_SCHOLAR_API_KEY and captures exposed rate-limit headers.",
        },
        "crossref" => AdapterAvailability {
            status: "available",
            execution_mode: "confirmed_network_search",
            coverage_note:
                "DOI metadata coverage; publisher abstracts and PDF links may be absent.",
            quota_policy: "Captures exposed rate-limit headers when supplied.",
        },
        "arxiv" => AdapterAvailability {
            status: "available",
            execution_mode: "confirmed_network_search",
            coverage_note:
                "Preprint supplement, capped below venue sources to avoid crowding them out.",
            quota_policy: "Captures exposed rate-limit headers when supplied.",
        },
        _ => AdapterAvailability {
            status: "not_implemented",
            execution_mode: "not_available",
            coverage_note: "No registered adapter exists for this source.",
            quota_policy: "Unavailable.",
        },
    }
}

/// Scopus is reachable with an Elsevier key (which works on a subscribing
/// network) or, without one, through the school route for a signed-in account.
fn scopus_availability(has_key: bool, signed_in: bool) -> AdapterAvailability {
    match (has_key, signed_in) {
        (true, true) => AdapterAvailability {
            status: "available",
            execution_mode: "confirmed_network_search",
            coverage_note: "Searches Elsevier directly with SCOPUS_API_KEY, COMPLETE first. A 401/403 response (Elsevier refuses the key outside a subscribing network) is preserved and the rest of the search uses the SomniQ school route.",
            quota_policy: "Uses SCOPUS_API_KEY and captures exposed Elsevier rate-limit headers; each school-route page costs the SomniQ account 1 credit.",
        },
        (true, false) => AdapterAvailability {
            status: "available",
            execution_mode: "confirmed_network_search",
            coverage_note: "Searches Elsevier directly with SCOPUS_API_KEY, COMPLETE first. A 401/403 entitlement response is preserved and followed once by STANDARD; sign in to SomniQ to fall back to the school route instead.",
            quota_policy: "Uses SCOPUS_API_KEY; captures exposed Elsevier rate-limit headers.",
        },
        (false, true) => AdapterAvailability {
            status: "available",
            execution_mode: "confirmed_network_search",
            coverage_note: "Searches Scopus through the SomniQ school route with the signed-in account: STANDARD metadata without abstracts; the same record from another source supplies its abstract.",
            quota_policy: "Each page of up to 200 records costs the SomniQ account 1 credit (Go, Plus, Pro or 千研; monthly allowance first, then balance); refused or failed pages are refunded.",
        },
        (false, false) => AdapterAvailability {
            status: "missing_credentials",
            execution_mode: "not_available",
            coverage_note: "Scopus was requested but there is neither SCOPUS_API_KEY nor a signed-in SomniQ account for the school route; the run will record an explicit unauthorised source attempt.",
            quota_policy: "Sign in to SomniQ, or configure SCOPUS_API_KEY in Settings, before execution.",
        },
    }
}

fn scopus_request_preview(has_key: bool, query: &str, limit: usize) -> Value {
    if has_key {
        json!({
            "method": "GET",
            "url": SCOPUS_ELSEVIER_URL,
            "query": { "query": scopus_query(query), "count": limit.min(SCOPUS_PAGE_MAX), "cursor": "*", "view": "COMPLETE" },
            "authentication": "SCOPUS_API_KEY (redacted)",
            "fallback": "SomniQ school route on 401/403 when signed in, otherwise STANDARD"
        })
    } else {
        json!({
            "method": "POST",
            "url": SCOPUS_SCHOOL_URL,
            "body": {
                "model": SCOPUS_SCHOOL_MODEL,
                "query": scopus_query(query),
                "view": "STANDARD",
                "count": limit.min(SCOPUS_SCHOOL_PAGE_MAX),
                "cursor": "*",
                "include_abstracts": false
            },
            "authentication": "SomniQ API key (redacted)"
        })
    }
}

fn adapter_request_preview(source: &str, query: &str, limit: usize) -> Value {
    match source.trim().to_ascii_lowercase().as_str() {
        "scopus" => scopus_request_preview(scopus_api_key().is_ok(), query, limit),
        "openalex" => json!({
            "method": "GET",
            "url": format!("{}/openalex/works", crate::web::SOMNIQ_RESEARCH_GATEWAY_BASE_URL),
            "query": {
                "search": query,
                "per-page": limit.min(OPENALEX_PAGE_MAX),
                "cursor": "*",
                "select": "id,doi,title,publication_year,publication_date,authorships,primary_location,best_oa_location,open_access,cited_by_count,abstract_inverted_index"
            },
        }),
        "semantic-scholar" | "semantic_scholar" | "semanticscholar" => json!({
            "method": "GET",
            "url": "https://api.semanticscholar.org/graph/v1/paper/search",
            "query": {
                "query": query,
                "limit": limit.min(SEMANTIC_SCHOLAR_PAGE_MAX),
                "offset": 0,
                "fields": "paperId,title,authors,year,venue,abstract,externalIds,url,openAccessPdf,citationCount,publicationDate"
            },
            "authentication": "SEMANTIC_SCHOLAR_API_KEY when configured (redacted)"
        }),
        "crossref" => json!({
            "method": "GET",
            "url": "https://api.crossref.org/works",
            "query": {
                "query": query,
                "rows": limit.min(CROSSREF_PAGE_MAX),
                "cursor": "*",
                "select": "DOI,title,author,issued,container-title,abstract,URL,link,is-referenced-by-count"
            },
        }),
        "arxiv" => json!({
            "method": "GET",
            "url": "https://export.arxiv.org/api/query",
            "query": { "search_query": query, "start": 0, "max_results": limit.min(ARXIV_PAGE_MAX) },
        }),
        _ => json!({ "query": query, "maxResults": limit }),
    }
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(HTTP_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())
}

#[derive(Debug)]
struct ArxivRequestGate {
    minimum_interval: Duration,
    state: Mutex<ArxivRequestGateState>,
    changed: Condvar,
}

#[derive(Debug)]
struct ArxivRequestGateState {
    next_ticket: u64,
    serving_ticket: u64,
    next_start_at: Option<Instant>,
    circuit_open_until: Option<Instant>,
}

impl ArxivRequestGate {
    fn new(minimum_interval: Duration) -> Self {
        Self {
            minimum_interval,
            state: Mutex::new(ArxivRequestGateState {
                next_ticket: 0,
                serving_ticket: 0,
                next_start_at: None,
                circuit_open_until: None,
            }),
            changed: Condvar::new(),
        }
    }

    /// Reserve the next API request start. Tickets make this a real FIFO queue
    /// even when several conversations wake at the same instant.
    fn wait_for_request_start(&self) -> Instant {
        self.wait_for_request_start_inner(false)
            .expect("blocking arXiv gate does not fast-fail an open circuit")
    }

    /// Literature discovery must not let one server-directed 429 pause every
    /// remaining query variant for minutes. Queued requests fail fast once an
    /// earlier request opens the shared circuit, allowing other providers to
    /// complete the broad first pass.
    fn wait_for_request_start_or_open_circuit(&self) -> Result<Instant, Duration> {
        self.wait_for_request_start_inner(true)
    }

    fn wait_for_request_start_inner(
        &self,
        fail_if_circuit_open: bool,
    ) -> Result<Instant, Duration> {
        let mut state = self.state.lock().expect("arXiv request gate lock");
        let ticket = state.next_ticket;
        state.next_ticket = state.next_ticket.saturating_add(1);

        loop {
            let now = Instant::now();
            if ticket == state.serving_ticket && fail_if_circuit_open {
                if let Some(until) = state.circuit_open_until.filter(|until| *until > now) {
                    state.serving_ticket = state.serving_ticket.saturating_add(1);
                    self.changed.notify_all();
                    return Err(until.saturating_duration_since(now));
                }
            }
            let allowed_at = latest_instant(state.next_start_at, state.circuit_open_until);
            if ticket == state.serving_ticket && allowed_at.is_none_or(|at| at <= now) {
                state.serving_ticket = state.serving_ticket.saturating_add(1);
                state.next_start_at = Some(now + self.minimum_interval);
                self.changed.notify_all();
                return Ok(now);
            }

            if ticket == state.serving_ticket {
                // This ticket is at the head of the queue but must honour the
                // request interval or an open 429 circuit. A later 429 wakes
                // it early so it can extend its wait instead of colliding.
                let delay = allowed_at
                    .and_then(|at| at.checked_duration_since(now))
                    .unwrap_or(Duration::ZERO);
                let (next_state, _) = self
                    .changed
                    .wait_timeout(state, delay)
                    .expect("arXiv request gate lock");
                state = next_state;
            } else {
                state = self.changed.wait(state).expect("arXiv request gate lock");
            }
        }
    }

    /// Open or extend the shared circuit after a 429. The next request (from
    /// any conversation) remains queued until the server-directed wait ends.
    fn open_circuit(&self, delay: Duration) {
        let until = Instant::now() + delay;
        let mut state = self.state.lock().expect("arXiv request gate lock");
        if state
            .circuit_open_until
            .is_none_or(|current| current < until)
        {
            state.circuit_open_until = Some(until);
        }
        self.changed.notify_all();
    }
}

fn latest_instant(first: Option<Instant>, second: Option<Instant>) -> Option<Instant> {
    match (first, second) {
        (Some(first), Some(second)) => Some(first.max(second)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

fn arxiv_request_gate() -> &'static ArxivRequestGate {
    ARXIV_REQUEST_GATE.get_or_init(|| ArxivRequestGate::new(ARXIV_MIN_REQUEST_INTERVAL))
}

/// Shared with WebFetch so a direct fetch of the arXiv Atom endpoint cannot
/// bypass the same process-wide request queue used by LiteratureSearch.
pub(crate) fn wait_for_arxiv_api_request_start() {
    arxiv_request_gate().wait_for_request_start();
}

pub(crate) fn open_arxiv_api_circuit(delay: Duration) {
    arxiv_request_gate().open_circuit(delay);
}

#[derive(Debug)]
struct ProviderResponse {
    status: u16,
    headers: Value,
    body: Vec<u8>,
}

fn capture_provider_response(
    response: reqwest::blocking::Response,
) -> Result<ProviderResponse, String> {
    let status = response.status().as_u16();
    let mut headers = serde_json::Map::new();
    for name in [
        "content-type",
        "retry-after",
        "x-ratelimit-limit",
        "x-ratelimit-remaining",
        "x-ratelimit-reset",
        "x-rate-limit-limit",
        "x-rate-limit-remaining",
        "x-rate-limit-reset",
        "x-els-status",
        "x-els-reqid",
    ] {
        if let Some(value) = response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
        {
            headers.insert(name.to_string(), Value::String(value.to_string()));
        }
    }
    let body = response
        .bytes()
        .map_err(|error| error.to_string())?
        .to_vec();
    Ok(ProviderResponse {
        status,
        headers: Value::Object(headers),
        body,
    })
}

fn send_provider_request(
    provider: &str,
    build: impl FnMut() -> reqwest::blocking::RequestBuilder,
) -> Result<ProviderResponse, String> {
    send_provider_request_with(provider, |_| true, build)
}

/// A request that spends account credits. The gateway refunds every non-2xx
/// answer, so 429/5xx answers are retried as usual; a transport failure is
/// retried only when the connection never opened, since a request that may
/// have been delivered could otherwise be charged twice.
fn send_billed_provider_request(
    provider: &str,
    build: impl FnMut() -> reqwest::blocking::RequestBuilder,
) -> Result<ProviderResponse, String> {
    send_provider_request_with(provider, reqwest::Error::is_connect, build)
}

fn send_provider_request_with(
    provider: &str,
    retry_transport: impl Fn(&reqwest::Error) -> bool,
    mut build: impl FnMut() -> reqwest::blocking::RequestBuilder,
) -> Result<ProviderResponse, String> {
    let mut last_error = None;
    for attempt in 0..MAX_HTTP_ATTEMPTS {
        match build().send() {
            Ok(response) => {
                let response = capture_provider_response(response)?;
                let retriable = matches!(response.status, 429 | 500 | 502 | 503 | 504);
                if !retriable || attempt + 1 == MAX_HTTP_ATTEMPTS {
                    return Ok(response);
                }
                // `Retry-After` is defined as delay-seconds *or* an HTTP date;
                // parsing only the first form silently ignored the second and
                // retried immediately into the same limit.
                let retry_after = response
                    .headers
                    .get("retry-after")
                    .and_then(Value::as_str)
                    .and_then(|value| retry_after_delay_header(value, SystemTime::now()));
                // A provider that asks for longer than one bounded pass can wait
                // is telling the caller to come back later, not to sleep here:
                // the attempt is given up so the run records the rate limit and
                // the other sources still finish.
                if retry_after.is_some_and(|delay| delay > MAX_PROVIDER_RETRY_WAIT) {
                    return Ok(response);
                }
                let delay = retry_after.unwrap_or_else(|| {
                    Duration::from_millis(250_u64.saturating_mul(1_u64 << attempt))
                });
                std::thread::sleep(delay);
            }
            Err(error) => {
                if !retry_transport(&error) {
                    return Err(format!(
                        "{provider} request failed and was not retried, as it may already have been delivered: {error}"
                    ));
                }
                last_error = Some(error.to_string());
                if attempt + 1 < MAX_HTTP_ATTEMPTS {
                    std::thread::sleep(Duration::from_millis(
                        250_u64.saturating_mul(1_u64 << attempt),
                    ));
                }
            }
        }
    }
    Err(format!(
        "{provider} request failed after {MAX_HTTP_ATTEMPTS} attempts: {}",
        last_error.unwrap_or_else(|| "unknown transport failure".to_string())
    ))
}

/// arXiv requests cannot use the generic provider retry loop. Every attempt
/// must first enter the process-wide queue, and a 429 must pause the queue
/// itself rather than merely sleeping this one caller.
fn send_arxiv_request(
    mut build: impl FnMut() -> reqwest::blocking::RequestBuilder,
) -> Result<ProviderResponse, String> {
    let max_attempts = ARXIV_RATE_LIMIT_RETRIES.saturating_add(1);
    let mut last_error = None;

    for attempt in 0..max_attempts {
        if let Err(remaining) = arxiv_request_gate().wait_for_request_start_or_open_circuit() {
            return Ok(arxiv_open_circuit_response(remaining));
        }
        match build().send() {
            Ok(response) => {
                let response = capture_provider_response(response)?;
                if response.status == 429 {
                    let retry_after = response.headers.get("retry-after").and_then(Value::as_str);
                    let delay = arxiv_rate_limit_backoff_from_retry_after(retry_after, attempt);
                    // Return the first 429 immediately. The shared circuit
                    // makes queued and later variants fail fast without
                    // hitting arXiv again; other configured sources can still
                    // finish the discovery pass.
                    open_arxiv_api_circuit(delay);
                    return Ok(response);
                }

                let retriable = matches!(response.status, 500 | 502 | 503 | 504);
                if !retriable || attempt + 1 == max_attempts {
                    return Ok(response);
                }
                std::thread::sleep(generic_retry_delay(attempt));
            }
            Err(error) => {
                last_error = Some(error.to_string());
                if attempt + 1 < max_attempts {
                    std::thread::sleep(generic_retry_delay(attempt));
                }
            }
        }
    }

    Err(format!(
        "arXiv request failed after {max_attempts} attempts: {}",
        last_error.unwrap_or_else(|| "unknown transport failure".to_string())
    ))
}

fn arxiv_open_circuit_response(remaining: Duration) -> ProviderResponse {
    let seconds = remaining
        .as_secs()
        .saturating_add(u64::from(remaining.subsec_nanos() > 0));
    ProviderResponse {
        status: 429,
        headers: json!({"retry-after": seconds.to_string()}),
        body: format!(
            "arXiv rate-limit circuit is open; retry after approximately {seconds} seconds"
        )
        .into_bytes(),
    }
}

fn generic_retry_delay(attempt: usize) -> Duration {
    Duration::from_millis(250_u64.saturating_mul(1_u64 << attempt.min(5)))
}

/// Parse both forms accepted by HTTP `Retry-After`: delay-seconds and an HTTP
/// date. The value is never capped; the shared circuit honours the full server
/// requested delay.
fn retry_after_delay_header(raw: &str, now: SystemTime) -> Option<Duration> {
    let raw = raw.trim();
    if let Ok(seconds) = raw.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    httpdate::parse_http_date(raw)
        .ok()
        .map(|deadline| deadline.duration_since(now).unwrap_or(Duration::ZERO))
}

fn arxiv_rate_limit_backoff(retry_after: Option<Duration>, attempt: usize) -> Duration {
    retry_after.unwrap_or_else(|| arxiv_fallback_backoff(attempt, arxiv_backoff_jitter_millis()))
}

pub(crate) fn arxiv_rate_limit_backoff_from_retry_after(
    retry_after: Option<&str>,
    attempt: usize,
) -> Duration {
    arxiv_rate_limit_backoff(
        retry_after.and_then(|value| retry_after_delay_header(value, SystemTime::now())),
        attempt,
    )
}

fn arxiv_fallback_backoff(attempt: usize, jitter_millis: u64) -> Duration {
    let base = ARXIV_FALLBACK_BACKOFFS[attempt.min(ARXIV_FALLBACK_BACKOFFS.len() - 1)];
    base.saturating_add(Duration::from_millis(
        jitter_millis.min(ARXIV_BACKOFF_JITTER_MAX_MILLIS),
    ))
}

fn arxiv_backoff_jitter_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::from(elapsed.subsec_nanos()) % (ARXIV_BACKOFF_JITTER_MAX_MILLIS + 1))
        .unwrap_or_default()
}

fn require_success(response: &ProviderResponse, provider: &str) -> Result<(), String> {
    if (200..300).contains(&response.status) {
        return Ok(());
    }
    let detail = std::str::from_utf8(&response.body)
        .ok()
        .map(str::trim)
        .filter(|body| !body.is_empty())
        .map(|body| body.chars().take(240).collect::<String>())
        .unwrap_or_default();
    let suffix = (!detail.is_empty()).then(|| format!(": {detail}"));
    Err(format!(
        "{provider} HTTP {}{}",
        response.status,
        suffix.unwrap_or_default()
    ))
}

fn provider_artifact(
    kind: &str,
    extension: &str,
    media_type: &str,
    response: &ProviderResponse,
) -> AdapterArtifact {
    AdapterArtifact {
        kind: kind.to_string(),
        extension: extension.to_string(),
        media_type: media_type.to_string(),
        bytes: response.body.clone(),
    }
}

fn response_quota(response: &ProviderResponse) -> Value {
    json!({ "headers": response.headers })
}

/// The metadata engines `LiteratureSearch` can query, in canonical-priority
/// order: the published-venue core (Scopus → OpenAlex → Crossref) runs before
/// arXiv so dedupe keeps the peer-reviewed record and arXiv only supplements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    Scopus,
    OpenAlex,
    SemanticScholar,
    Crossref,
    Arxiv,
}

impl Engine {
    const fn source_name(self) -> &'static str {
        match self {
            Self::Scopus => "scopus",
            Self::OpenAlex => "openalex",
            Self::SemanticScholar => "semantic-scholar",
            Self::Crossref => "crossref",
            Self::Arxiv => "arxiv",
        }
    }

    /// The provider's own spelling, used in caller-facing warnings.
    const fn display_name(self) -> &'static str {
        match self {
            Self::Scopus => "Scopus",
            Self::OpenAlex => "OpenAlex",
            Self::SemanticScholar => "Semantic Scholar",
            Self::Crossref => "Crossref",
            Self::Arxiv => "arXiv",
        }
    }
}

/// What one literature index must provide to sit behind the official
/// Literature plugin's search tools (`LiteratureSearch`, the protocol run):
/// a stable id, whether this computer can reach it, and one bounded,
/// cancellable page of normalized records with the audit material a durable
/// `SearchRun` keeps. Ranking, dedupe, budgets and `MAX_PAPERS` stay with the
/// caller, so every source is held to the same rules and the model still sees
/// one search tool however many sources exist.
///
/// The built-in indexes implement it through [`Engine`]; every dispatch goes
/// through [`literature_sources`], which is where another source registers.
trait LiteratureSource: Sync {
    /// The id used in protocols and in a tool's `sources` argument.
    fn id(&self) -> &'static str;
    /// Other spellings of [`Self::id`] that callers may use.
    fn aliases(&self) -> &'static [&'static str] {
        &[]
    }
    /// The provider's own spelling, for caller-facing warnings.
    fn label(&self) -> &'static str;
    /// Whether this computer can query it now, and how a gap is recorded.
    fn availability(&self) -> AdapterAvailability;
    /// One bounded page of results.
    fn search(
        &self,
        client: &reqwest::blocking::Client,
        request: &SourceRequest<'_>,
    ) -> Result<AdapterSearchOutcome, String>;
}

/// One page request to a [`LiteratureSource`].
struct SourceRequest<'a> {
    query: &'a str,
    limit: usize,
    time_window: Option<&'a ParsedTimeWindow>,
    /// Honoured by sources that sort server-side (Scopus); others ignore it.
    sort_order: &'a str,
    cursor: Option<&'a str>,
    should_cancel: &'a dyn Fn() -> bool,
}

impl LiteratureSource for Engine {
    fn id(&self) -> &'static str {
        self.source_name()
    }

    fn aliases(&self) -> &'static [&'static str] {
        match self {
            Self::SemanticScholar => &["semantic_scholar", "semanticscholar"],
            _ => &[],
        }
    }

    fn label(&self) -> &'static str {
        self.display_name()
    }

    fn availability(&self) -> AdapterAvailability {
        builtin_availability(self.source_name())
    }

    fn search(
        &self,
        client: &reqwest::blocking::Client,
        request: &SourceRequest<'_>,
    ) -> Result<AdapterSearchOutcome, String> {
        let SourceRequest {
            query,
            limit,
            time_window,
            sort_order,
            cursor,
            should_cancel,
        } = *request;
        match self {
            Self::Scopus => search_scopus(
                client,
                query,
                limit,
                time_window,
                sort_order,
                cursor,
                should_cancel,
            ),
            Self::OpenAlex => {
                search_openalex(client, query, limit, time_window, cursor, should_cancel)
            }
            Self::SemanticScholar => {
                search_semantic_scholar(client, query, limit, time_window, cursor, should_cancel)
            }
            Self::Crossref => {
                search_crossref(client, query, limit, time_window, cursor, should_cancel)
            }
            Self::Arxiv => search_arxiv(client, query, limit, time_window, cursor, should_cancel),
        }
    }
}

/// Every registered literature source, in canonical priority order: dedupe
/// keeps the first record, so published-venue indexes come before preprints.
fn literature_sources() -> &'static [&'static dyn LiteratureSource] {
    &[
        &Engine::Scopus,
        &Engine::OpenAlex,
        &Engine::SemanticScholar,
        &Engine::Crossref,
        &Engine::Arxiv,
    ]
}

/// The registered source called `name` (its id or an alias, any case).
fn literature_source(name: &str) -> Option<&'static dyn LiteratureSource> {
    let name = name.trim();
    literature_sources().iter().copied().find(|source| {
        source.id().eq_ignore_ascii_case(name)
            || source
                .aliases()
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    })
}

/// Resolve which engines to run, always in priority order regardless of the
/// order `sources` lists them. Empty `sources` means the full default set,
/// which always includes Scopus: with neither `SCOPUS_API_KEY` nor a signed-in
/// account it is reported as an explicit unauthorised source attempt rather
/// than silently dropping the source, so the run records the coverage gap
/// instead of hiding it.
/// arXiv always runs last as the preprint supplement.
fn planned_engines(sources: &[String]) -> Vec<Engine> {
    let explicit = |name: &str| {
        sources
            .iter()
            .any(|source| source.eq_ignore_ascii_case(name))
    };
    let wants = |name: &str| sources.is_empty() || explicit(name);
    let mut engines = Vec::new();
    if explicit("scopus") || sources.is_empty() {
        engines.push(Engine::Scopus);
    }
    if wants("openalex") {
        engines.push(Engine::OpenAlex);
    }
    if wants("semantic-scholar") || explicit("semantic_scholar") || explicit("semanticscholar") {
        engines.push(Engine::SemanticScholar);
    }
    if wants("crossref") {
        engines.push(Engine::Crossref);
    }
    if wants("arxiv") {
        engines.push(Engine::Arxiv);
    }
    engines
}

/// Blocking remote metadata search, run in canonical-priority order (Scopus →
/// OpenAlex → Crossref → arXiv) so dedupe keeps the published-venue record and
/// arXiv only fills the gaps (e.g. an open PDF link). Empty `sources` means the
/// full default set, which always includes Scopus; with no route to Scopus
/// (no key, signed out) it surfaces as a per-source warning instead of
/// dropping the source.
pub fn search_remote(
    query: &str,
    sources: &[String],
    limit: usize,
) -> Result<SearchOutcome, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("search query is empty".to_string());
    }
    let client = http_client()?;
    let mut papers = Vec::new();
    let mut warnings = Vec::new();
    let mut source_counts = Vec::new();
    let mut run = |label: &str, batch: Result<AdapterSearchOutcome, String>| match batch {
        Ok(batch) => {
            source_counts.push(SourceCount {
                source: label.to_string(),
                count: batch.papers.len(),
            });
            warnings.extend(batch.warnings);
            papers.extend(batch.papers);
        }
        Err(error) => warnings.push(format!("{label}: {error}")),
    };
    let never_cancel = || false;
    for engine in planned_engines(sources) {
        // A source whose credential is not configured is a recorded coverage
        // gap, not three doomed requests. The protocol path already gates on
        // this; this path was still paying for the attempt.
        let availability = engine.availability();
        if availability.status != "available" {
            run(
                engine.display_name(),
                Err(availability.coverage_note.to_string()),
            );
            continue;
        }
        let request = SourceRequest {
            query,
            limit,
            time_window: None,
            sort_order: "relevance",
            cursor: None,
            should_cancel: &never_cancel,
        };
        run(engine.label(), engine.search(&client, &request));
    }
    if papers.is_empty() && !warnings.is_empty() {
        return Err(warnings.join("; "));
    }
    Ok(SearchOutcome {
        papers: dedupe(papers),
        warnings,
        source_counts,
    })
}

// The protocol fields this needs are versioned independently of each other, and
// bundling them into a struct here would only move the same list one call up.
#[allow(clippy::too_many_arguments)]
fn search_source_with_audit(
    variants: &[runtime::SearchQueryVariant],
    source: &str,
    limit: usize,
    time_window: &str,
    sort_order: &str,
    resume_cursor: Option<&str>,
    variant_budget_overrides: Option<&BTreeMap<String, usize>>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let parsed_time_window = parse_time_window(time_window)?;
    let resume_cursors = decode_variant_cursors(resume_cursor, variants);
    let mut prepared_variants = Vec::new();
    let mut seen_queries = BTreeSet::new();
    for variant in variants {
        let query = variant.query.trim();
        if !query.is_empty() && seen_queries.insert(query.to_ascii_lowercase()) {
            prepared_variants.push(variant.clone());
        }
    }
    if prepared_variants.is_empty() {
        return Err("search query is empty".to_string());
    }
    let budgets = apply_variant_budget_overrides(
        variant_budgets(limit, &prepared_variants)?,
        &prepared_variants,
        variant_budget_overrides,
    );
    let mut omitted_variants = Vec::new();
    let mut retired_variants = Vec::new();
    let mut cancelled_variants = Vec::new();
    let mut outcomes = Vec::new();
    let mut failures = Vec::new();
    let mut stopped = false;
    for (variant, variant_limit) in prepared_variants.into_iter().zip(budgets) {
        if stopped {
            // One stop ends the whole source; the streams that already ran keep
            // their cursors below, and these are recorded as never attempted so
            // the audit does not imply they were searched and found nothing.
            cancelled_variants.push(variant);
            continue;
        }
        if variant_limit == 0 {
            // A caller-supplied budget of zero means "this stream already filled
            // its corpus quota", which is a deliberate stop rather than the
            // protocol bound being too small to attempt the variant at all.
            if variant_budget_overrides
                .is_some_and(|overrides| overrides.get(&variant.kind) == Some(&0))
            {
                retired_variants.push(variant);
            } else {
                omitted_variants.push(variant);
            }
            continue;
        }
        let query = variant.query.trim();
        let cursor = resume_cursors.get(&variant.kind).map(String::as_str);
        if cursor == Some(EXHAUSTED_VARIANT_CURSOR) {
            outcomes.push((
                variant.clone(),
                AdapterSearchOutcome {
                    papers: Vec::new(),
                    variant_ranks: Vec::new(),
                    request: json!({
                        "provider": source,
                        "query": query,
                        "cursor": EXHAUSTED_VARIANT_CURSOR,
                        "action": "already_exhausted",
                    }),
                    raw_artifacts: Vec::new(),
                    hit_count: None,
                    quota: Value::Null,
                    warnings: Vec::new(),
                    coverage_note: Some(
                        "This query stream was exhausted in the previous bounded page.".to_string(),
                    ),
                    coverage: runtime::SearchCoverage {
                        exhausted: true,
                        ..runtime::SearchCoverage::default()
                    },
                },
            ));
            continue;
        }
        match search_single_source_with_audit(
            query,
            source,
            variant_limit,
            parsed_time_window.as_ref(),
            sort_order,
            cursor.filter(|value| !value.is_empty()),
            should_cancel,
        ) {
            Ok(outcome) => outcomes.push((variant.clone(), outcome)),
            Err(error) => {
                stopped |= is_cancelled_error(&error);
                failures.push((variant.clone(), error, cursor.map(str::to_string)));
            }
        }
    }
    if outcomes.is_empty() {
        if failures.is_empty() {
            return Err("search query is empty".to_string());
        }
        return Err(failures
            .into_iter()
            .map(|(variant, error, _)| format!("{}: {error}", variant.kind))
            .collect::<Vec<_>>()
            .join("; "));
    }

    const RRF_K: u64 = 60;
    const SCALE: u64 = 1_000_000_000;
    let mut fused = BTreeMap::<String, (RemotePaper, u64, BTreeMap<String, u32>)>::new();
    let mut requests = Vec::new();
    let mut artifacts = Vec::new();
    let mut quotas = Vec::new();
    let mut warnings = Vec::new();
    if !omitted_variants.is_empty() {
        warnings.push(format!(
            "{} query variant(s) were not attempted because protocol maxResults={limit} is smaller than the planned variant count; create a new protocol revision with a larger bound to execute every variant",
            omitted_variants.len()
        ));
        for variant in &omitted_variants {
            requests.push(json!({
                "kind": variant.kind,
                "query": variant.query,
                "action": "not_attempted",
                "reason": "protocol_variant_bound",
            }));
        }
    }
    for variant in &retired_variants {
        requests.push(json!({
            "kind": variant.kind,
            "query": variant.query,
            "action": "not_attempted",
            "reason": "path_quota_reached",
        }));
    }
    for variant in &cancelled_variants {
        requests.push(json!({
            "kind": variant.kind,
            "query": variant.query,
            "action": "not_attempted",
            "reason": "cancelled",
        }));
    }
    let had_failures = !failures.is_empty();
    // A retired or stopped stream still has provider results behind it, so
    // neither its hit count nor its unread pages may be folded away as if the
    // source had been fully traversed.
    let single_successful_stream = outcomes.len() == 1
        && !had_failures
        && omitted_variants.is_empty()
        && retired_variants.is_empty()
        && cancelled_variants.is_empty();
    let mut single_total_hits: Option<u64> = None;
    let mut fetched = 0_u64;
    let mut all_exhausted = failures.is_empty()
        && omitted_variants.is_empty()
        && retired_variants.is_empty()
        && cancelled_variants.is_empty();
    let mut hit_explicit_path_budget = false;
    let mut cursors = serde_json::Map::new();
    let mut coverage_notes = Vec::new();
    for (variant, outcome) in outcomes {
        requests.push(json!({
            "kind": variant.kind,
            "query": variant.query,
            "request": outcome.request,
            "hitCount": outcome.hit_count,
            "coverage": outcome.coverage,
        }));
        artifacts.extend(outcome.raw_artifacts);
        quotas.push(outcome.quota);
        warnings.extend(
            outcome
                .warnings
                .into_iter()
                .map(|warning| format!("{}: {warning}", variant.kind)),
        );
        if single_successful_stream {
            single_total_hits = outcome.hit_count;
        }
        fetched = fetched.saturating_add(outcome.coverage.fetched);
        all_exhausted &= outcome.coverage.exhausted;
        hit_explicit_path_budget |= variant.max_results.is_some() && !outcome.coverage.exhausted;
        if let Some(cursor) = outcome.coverage.next_cursor {
            cursors.insert(variant.kind.clone(), Value::String(cursor));
        } else if outcome.coverage.exhausted {
            cursors.insert(
                variant.kind.clone(),
                Value::String(EXHAUSTED_VARIANT_CURSOR.to_string()),
            );
        }
        if let Some(note) = outcome.coverage_note {
            coverage_notes.push(note);
        }
        // Reciprocal-rank fusion assumes its input rankings are comparably
        // reliable. These are not — a supplement stream's first row is not
        // worth as much as the broad stream's first row — so each stream's
        // contribution is scaled by the same weight that sized its budget.
        let weight = u64::try_from(variant_weight(&variant.kind))
            .unwrap_or(1)
            .clamp(1, MAX_VARIANT_WEIGHT);
        for (index, paper) in outcome.papers.into_iter().enumerate() {
            let key = remote_paper_identity_key(&paper);
            let rank = u64::try_from(index.saturating_add(1)).unwrap_or(u64::MAX);
            let increment = SCALE.saturating_mul(weight)
                / MAX_VARIANT_WEIGHT.saturating_mul(RRF_K.saturating_add(rank));
            let variant_rank = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
            fused
                .entry(key)
                .and_modify(|(_, score, ranks)| {
                    *score = score.saturating_add(increment);
                    ranks
                        .entry(variant.kind.clone())
                        .and_modify(|current| *current = (*current).min(variant_rank))
                        .or_insert(variant_rank);
                })
                .or_insert_with(|| {
                    (
                        paper,
                        increment,
                        BTreeMap::from([(variant.kind.clone(), variant_rank)]),
                    )
                });
        }
    }
    for (variant, error, cursor) in failures {
        let kind = variant.kind;
        warnings.push(format!("{kind}: {error}"));
        requests.push(json!({
            "kind": kind,
            "query": variant.query,
            "error": error,
        }));
        cursors.insert(kind, Value::String(cursor.unwrap_or_default()));
    }
    // A stream retired by a caller quota made no request this pass, so it
    // contributes no fresh cursor. Carry its previous position forward instead
    // of dropping it, so raising the quota later resumes where it stopped
    // rather than re-reading the path from the first page.
    for variant in &retired_variants {
        if let Some(cursor) = resume_cursors.get(&variant.kind) {
            cursors.insert(variant.kind.clone(), Value::String(cursor.clone()));
        }
    }
    // A stream the stop reached before its first request keeps whatever
    // position it already had, so continuing resumes it rather than replaying
    // pages the previous pass already read.
    for variant in &cancelled_variants {
        cursors.insert(
            variant.kind.clone(),
            Value::String(
                resume_cursors
                    .get(&variant.kind)
                    .cloned()
                    .unwrap_or_default(),
            ),
        );
    }
    let mut fused = fused.into_values().collect::<Vec<_>>();
    fused.sort_by(
        |(left_paper, left_score, _), (right_paper, right_score, _)| {
            right_score
                .cmp(left_score)
                .then_with(|| left_paper.title.cmp(&right_paper.title))
        },
    );
    let candidate_unique = fused.len();
    let retained = candidate_unique.min(limit);
    let (papers, variant_ranks): (Vec<_>, Vec<_>) = fused
        .into_iter()
        .take(limit)
        .map(|(paper, _, ranks)| (paper, ranks))
        .unzip();
    let exhausted = all_exhausted && candidate_unique <= limit;
    let mut truncated_reasons = BTreeSet::new();
    if !exhausted {
        if !omitted_variants.is_empty() {
            truncated_reasons.insert("protocol_variant_bound");
        }
        if had_failures {
            truncated_reasons.insert("query_variant_error");
        }
        if candidate_unique > limit {
            truncated_reasons.insert("protocol_max_results");
        } else if !all_exhausted {
            truncated_reasons.insert("provider_has_more_results");
        }
        if hit_explicit_path_budget {
            truncated_reasons.insert("protocol_path_budget");
        }
        if !cancelled_variants.is_empty() || stopped {
            truncated_reasons.insert("cancelled");
        }
        if !retired_variants.is_empty() {
            truncated_reasons.insert("path_quota_reached");
        }
    }
    let total_hits = single_total_hits;
    let has_resumable_cursor = cursors.values().any(|value| {
        value
            .as_str()
            .is_some_and(|cursor| cursor != EXHAUSTED_VARIANT_CURSOR)
    });
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks,
        request: json!({
            "provider": source,
            "queryVariants": requests,
            "timeWindow": time_window,
        }),
        raw_artifacts: artifacts,
        hit_count: total_hits,
        quota: Value::Array(quotas),
        warnings,
        coverage_note: Some(coverage_notes.join(" ")).filter(|note| !note.is_empty()),
        coverage: runtime::SearchCoverage {
            total_hits,
            fetched,
            unique: u64::try_from(retained).unwrap_or(u64::MAX),
            exhausted,
            next_cursor: (!exhausted && has_resumable_cursor)
                .then(|| Value::Object(cursors).to_string()),
            truncated_reason: (!truncated_reasons.is_empty())
                .then(|| truncated_reasons.into_iter().collect::<Vec<_>>().join(",")),
        },
    })
}

/// Relative share of a source's result budget each query stream earns.
///
/// An equal split is only sound when every stream is equally likely to return
/// on-topic records, and they are not: the broad stream carries the topic, a
/// precision conjunction re-ranks a subset of it, and an alias expansion is a
/// widening supplement. Splitting evenly is exactly what let a zero-hit phrase
/// query and a whole-index disjunction take two thirds of every OpenAlex
/// request.
///
/// The weights are ordinal, not tuned: they encode "broad first, supplements
/// after", which is the only claim the planner can actually support.
fn variant_weight(kind: &str) -> usize {
    match kind {
        "broad_keywords" | "primary" | "topic_anchor" | "explicit_arxiv" | "boolean" => 4,
        "named_anchor" | "phrase_anchor" => 3,
        "precision_terms" | "exact_phrase" | "topic_alt_anchor" => 2,
        // Synonym rotations of a caller's boolean expression on a source that
        // cannot parse one: each is a full alternative wording of the design.
        kind if kind.starts_with("boolean_synonyms") => 2,
        _ => 1,
    }
}

/// The largest value [`variant_weight`] returns. Fusion divides by it so a
/// weighted score stays on the same scale as an unweighted one.
const MAX_VARIANT_WEIGHT: u64 = 4;

/// Split one source's result budget across its query streams by weight.
///
/// Every stream that fits gets at least one row before any stream gets a second
/// one: a planned query that is never sent is a coverage gap, and a gap is
/// worse than a small sample. When the bound cannot even cover one row per
/// stream the tail is returned short, which the caller records as an explicitly
/// unattempted variant rather than as an empty result.
fn distribute_variant_budget(total: usize, weights: &[usize]) -> Vec<usize> {
    if total == 0 || weights.is_empty() {
        return Vec::new();
    }
    let count = weights.len().min(total);
    let weights = &weights[..count];
    let weight_total = weights.iter().map(|weight| (*weight).max(1)).sum::<usize>();
    let mut budgets = vec![1_usize; count];
    let remaining = total - count;
    if remaining == 0 || weight_total == 0 {
        return budgets;
    }
    let mut shares = weights
        .iter()
        .enumerate()
        .map(|(index, weight)| {
            let exact = remaining.saturating_mul((*weight).max(1));
            (index, exact / weight_total, exact % weight_total)
        })
        .collect::<Vec<_>>();
    let mut leftover = remaining - shares.iter().map(|(_, whole, _)| *whole).sum::<usize>();
    for (index, whole, _) in &shares {
        budgets[*index] += *whole;
    }
    // Largest remainder, ties resolved by planner order so the broad stream
    // keeps its precedence.
    shares.sort_by(|left, right| right.2.cmp(&left.2).then_with(|| left.0.cmp(&right.0)));
    for (index, _, _) in &shares {
        if leftover == 0 {
            break;
        }
        budgets[*index] += 1;
        leftover -= 1;
    }
    budgets
}

/// Narrows the protocol's per-request variant ceilings with a caller-supplied
/// remaining-quota map.
///
/// The protocol ceiling stays the hard upper bound: an override may only take
/// capacity away, never grant a variant more than the previewed and approved
/// protocol allows. Variants absent from the map keep their protocol ceiling,
/// so a caller can steer a single stream without restating the others.
fn apply_variant_budget_overrides(
    budgets: Vec<usize>,
    variants: &[runtime::SearchQueryVariant],
    overrides: Option<&BTreeMap<String, usize>>,
) -> Vec<usize> {
    let Some(overrides) = overrides else {
        return budgets;
    };
    budgets
        .into_iter()
        .zip(variants)
        .map(|(budget, variant)| match overrides.get(&variant.kind) {
            Some(remaining) => budget.min(*remaining),
            None => budget,
        })
        .collect()
}

/// Explicit path ceilings are part of the previewed protocol. Remaining
/// capacity is shared by unbounded generic variants, preserving the old
/// equal-share behaviour when no path ceiling was specified.
fn variant_budgets(
    total: usize,
    variants: &[runtime::SearchQueryVariant],
) -> Result<Vec<usize>, String> {
    let explicit_total = variants
        .iter()
        .filter_map(|variant| variant.max_results)
        .try_fold(0_usize, |sum, value| sum.checked_add(value))
        .ok_or_else(|| "query variant maxResults overflow".to_string())?;
    if explicit_total > total {
        return Err(format!(
            "query variant maxResults totals {explicit_total}, exceeding source maxResults {total}"
        ));
    }
    let unbounded = variants
        .iter()
        .enumerate()
        .filter_map(|(index, variant)| variant.max_results.is_none().then_some(index))
        .collect::<Vec<_>>();
    let weights = unbounded
        .iter()
        .map(|index| variant_weight(&variants[*index].kind))
        .collect::<Vec<_>>();
    let fallback = distribute_variant_budget(total - explicit_total, &weights);
    let mut budgets = variants
        .iter()
        .map(|variant| variant.max_results.unwrap_or(0))
        .collect::<Vec<_>>();
    for (index, budget) in unbounded.into_iter().zip(fallback) {
        budgets[index] = budget;
    }
    Ok(budgets)
}

fn decode_variant_cursors(
    cursor: Option<&str>,
    variants: &[runtime::SearchQueryVariant],
) -> BTreeMap<String, String> {
    let Some(cursor) = cursor.map(str::trim).filter(|value| !value.is_empty()) else {
        return BTreeMap::new();
    };
    if let Ok(Value::Object(values)) = serde_json::from_str::<Value>(cursor) {
        return values
            .into_iter()
            .filter_map(|(kind, value)| value.as_str().map(|cursor| (kind, cursor.to_string())))
            .collect();
    }
    variants
        .first()
        .map(|variant| BTreeMap::from([(variant.kind.clone(), cursor.to_string())]))
        .unwrap_or_default()
}

fn remote_paper_identity_key(paper: &RemotePaper) -> String {
    if let Some(arxiv_id) = paper.arxiv_id.as_deref() {
        return format!("arxiv:{}", strip_version(arxiv_id));
    }
    // DOIs are case-insensitive and every index reports its own capitalisation,
    // so case has to be folded *before* the arXiv prefix is matched. arXiv
    // registers `10.48550/arXiv.<id>`; matching only the all-lower and all-upper
    // spellings missed the canonical one and filed the same preprint twice.
    let doi = paper
        .doi
        .as_deref()
        .map(|doi| doi.trim().to_ascii_lowercase())
        .filter(|doi| !doi.is_empty());
    if let Some(arxiv_id) = doi
        .as_deref()
        .and_then(|doi| doi.strip_prefix("10.48550/arxiv."))
    {
        return format!("arxiv:{}", strip_version(arxiv_id));
    }
    doi.map(|doi| format!("doi:{doi}"))
        .unwrap_or_else(|| format!("title:{}", normalized_title(&paper.title)))
}

fn search_single_source_with_audit(
    query: &str,
    source: &str,
    limit: usize,
    time_window: Option<&ParsedTimeWindow>,
    sort_order: &str,
    cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("search query is empty".to_string());
    }
    let Some(adapter) = literature_source(source) else {
        return Err(format!("source adapter is not implemented: {source}"));
    };
    let client = http_client()?;
    adapter.search(
        &client,
        &SourceRequest {
            query,
            limit,
            time_window,
            sort_order,
            cursor,
            should_cancel,
        },
    )
}

/// A provider page is the smallest unit a run can stop between: the request
/// itself is already in flight or already paid for, so each adapter checks here
/// before opening the next page.
fn stop_before_next_page(should_cancel: &dyn Fn() -> bool, provider: &str) -> Result<(), String> {
    if should_cancel() {
        return Err(format!("{provider}: {CANCELLED_ERROR}"));
    }
    Ok(())
}

fn search_arxiv(
    client: &reqwest::blocking::Client,
    query: &str,
    limit: usize,
    time_window: Option<&ParsedTimeWindow>,
    cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let query = arxiv_query_with_time_window(query, time_window);
    let mut papers = Vec::new();
    let mut requests = Vec::new();
    let mut artifacts = Vec::new();
    let mut quotas = Vec::new();
    let mut hit_count = None;
    let mut start = cursor
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("0")
        .parse::<usize>()
        .map_err(|error| format!("invalid arXiv cursor: {error}"))?;
    let mut raw_fetched = 0usize;
    let mut exhausted = false;
    let mut warnings = Vec::new();
    while papers.len() < limit {
        // arXiv holds a process-wide two-second request interval, so a page
        // that has not started yet is exactly where a stop should take effect.
        stop_before_next_page(should_cancel, "arXiv")?;
        let page_size = (limit - papers.len()).min(ARXIV_PAGE_MAX);
        let page_start = start;
        // This path is used for every arXiv variant (broad/exact) and every
        // continuation page, so all arXiv API traffic passes the same queue.
        let response = send_arxiv_request(|| {
            client.get("https://export.arxiv.org/api/query").query(&[
                ("search_query", query.clone()),
                ("start", page_start.to_string()),
                ("max_results", page_size.to_string()),
                ("sortBy", "relevance".to_string()),
                ("sortOrder", "descending".to_string()),
            ])
        })?;
        requests.push(json!({
            "method": "GET",
            "url": "https://export.arxiv.org/api/query",
            "query": {
                "search_query": query,
                "start": page_start,
                "max_results": page_size,
                "sortBy": "relevance",
                "sortOrder": "descending"
            }
        }));
        require_success(&response, "arXiv")?;
        quotas.push(response_quota(&response));
        artifacts.push(provider_artifact(
            "provider-response",
            "xml",
            "application/atom+xml",
            &response,
        ));
        let body = std::str::from_utf8(&response.body).map_err(|error| error.to_string())?;
        let page = parse_arxiv_feed_with_count(body)?;
        if let Some(error) = page.api_error {
            // A rejected query is a source failure, not an empty result set.
            return Err(format!("arXiv rejected the query: {error}"));
        }
        hit_count = page.total_results.or(hit_count);
        let entry_count = page.entry_count;
        let parsed = page.papers.len();
        raw_fetched = raw_fetched.saturating_add(entry_count);
        papers.extend(page.papers);
        // Advance by the rows the provider returned, not by the rows that
        // parsed: a dropped entry would otherwise shift every later page back
        // over rows this page already consumed.
        start = start.saturating_add(entry_count);
        if entry_count > parsed {
            warnings.push(format!(
                "{} of {entry_count} entries at start={page_start} had no usable arXiv id or title and were skipped",
                entry_count - parsed
            ));
        }
        exhausted = entry_count < page_size
            || hit_count.is_some_and(|total| u64::try_from(start).unwrap_or(u64::MAX) >= total);
        if exhausted || entry_count == 0 {
            break;
        }
        // Do not sleep locally between pages: `send_arxiv_request` reserves
        // the next shared start, which also coordinates other conversations.
    }
    papers = dedupe_remote_ordered(papers);
    papers.truncate(limit);
    let unique = papers.len();
    let next_cursor = (!exhausted).then(|| start.to_string());
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks: Vec::new(),
        request: json!({ "provider": "arxiv", "requests": requests }),
        raw_artifacts: artifacts,
        hit_count,
        quota: Value::Array(quotas),
        warnings,
        coverage_note: Some(
            "arXiv runs last as a preprint supplement; pages are fetched in relevance order with provider-friendly pacing."
                .to_string(),
        ),
        coverage: runtime::SearchCoverage {
            total_hits: hit_count,
            fetched: u64::try_from(raw_fetched).unwrap_or(u64::MAX),
            unique: u64::try_from(unique).unwrap_or(u64::MAX),
            exhausted,
            next_cursor,
            truncated_reason: (!exhausted).then(|| "protocol_max_results".to_string()),
        },
    })
}

fn arxiv_query_with_time_window(query: &str, time_window: Option<&ParsedTimeWindow>) -> String {
    let Some(window) = time_window else {
        return query.to_string();
    };
    let from = window
        .from_date
        .as_deref()
        .map(|date| date.replace('-', "") + "0000")
        .unwrap_or_else(|| "100001010000".to_string());
    let until = window
        .until_date
        .as_deref()
        .map(|date| date.replace('-', "") + "2359")
        .unwrap_or_else(|| "300012312359".to_string());
    format!("({query}) AND submittedDate:[{from} TO {until}]")
}

/// One parsed page of the arXiv Atom feed.
///
/// `entry_count` is the number of `<entry>` elements the provider actually
/// returned, which is what the `start` offset must advance by. It can exceed
/// `papers.len()` because entries without a usable id or title are dropped, and
/// advancing by the parsed count instead would re-request rows already seen.
#[derive(Debug, Default)]
struct ArxivFeedPage {
    papers: Vec<RemotePaper>,
    total_results: Option<u64>,
    entry_count: usize,
    /// arXiv reports query errors as HTTP 200 with a single error `<entry>`,
    /// so this is the only way to tell a rejected query from an empty result.
    api_error: Option<String>,
}

#[cfg(test)]
fn parse_arxiv_feed(xml: &str) -> Result<Vec<RemotePaper>, String> {
    Ok(parse_arxiv_feed_with_count(xml)?.papers)
}

fn parse_arxiv_feed_with_count(xml: &str) -> Result<ArxivFeedPage, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("invalid Atom feed: {e}"))?;
    let hit_count = doc
        .descendants()
        .find(|node| node.tag_name().name() == "totalResults")
        .and_then(|node| node.text())
        .and_then(|value| value.trim().parse::<u64>().ok());
    let mut papers = Vec::new();
    let mut entry_count = 0usize;
    let mut api_error = None;
    for entry in doc
        .descendants()
        .filter(|node| node.has_tag_name((ATOM_NS, "entry")))
    {
        entry_count = entry_count.saturating_add(1);
        let child_text = |tag: &str| -> String {
            entry
                .children()
                .find(|node| node.has_tag_name((ATOM_NS, tag)))
                .and_then(|node| node.text())
                .map(collapse_whitespace)
                .unwrap_or_default()
        };
        let raw_id = child_text("id");
        let title = child_text("title");
        if raw_id.contains("arxiv.org/api/errors") {
            // arXiv rejected the query (unbalanced quotes or parentheses, an
            // unknown field prefix, a malformed start/max_results). Capture the
            // reason so the caller fails the source attempt instead of
            // recording a clean, exhausted, zero-result search.
            let detail = child_text("summary");
            api_error = Some(
                non_empty(&detail)
                    .or_else(|| non_empty(&title))
                    .unwrap_or_else(|| "the provider rejected this query".to_string()),
            );
            continue;
        }
        let arxiv_id = raw_id
            .rsplit_once("/abs/")
            .map(|(_, id)| strip_version(id))
            .unwrap_or_default();
        if title.is_empty() || arxiv_id.is_empty() {
            continue;
        }
        let authors: Vec<String> = entry
            .children()
            .filter(|node| node.has_tag_name((ATOM_NS, "author")))
            .filter_map(|author| {
                author
                    .children()
                    .find(|node| node.has_tag_name((ATOM_NS, "name")))
                    .and_then(|node| node.text())
                    .map(collapse_whitespace)
            })
            .collect();
        let published = child_text("published");
        let year = published.get(0..4).and_then(|y| y.parse().ok());
        let doi = entry
            .children()
            .find(|node| node.has_tag_name((ARXIV_NS, "doi")))
            .and_then(|node| node.text())
            .map(|value| value.trim().to_lowercase());
        let journal_ref = entry
            .children()
            .find(|node| node.has_tag_name((ARXIV_NS, "journal_ref")))
            .and_then(|node| node.text())
            .map(collapse_whitespace)
            .filter(|value| !value.is_empty());
        let pdf_url = entry
            .children()
            .filter(|node| node.has_tag_name((ATOM_NS, "link")))
            .find(|node| {
                node.attribute("title") == Some("pdf")
                    || node.attribute("type") == Some("application/pdf")
            })
            .and_then(|node| node.attribute("href"))
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://arxiv.org/pdf/{arxiv_id}.pdf"));
        papers.push(RemotePaper {
            id: format!("arxiv:{arxiv_id}"),
            title,
            authors,
            year,
            venue: journal_ref.unwrap_or_else(|| "arXiv".to_string()),
            doi,
            arxiv_id: Some(arxiv_id.clone()),
            summary: child_text("summary"),
            url: Some(format!("https://arxiv.org/abs/{arxiv_id}")),
            pdf_url: Some(pdf_url),
            source: "arXiv".to_string(),
            published: (!published.is_empty())
                .then(|| published.get(0..10).unwrap_or(&published).to_string()),
            cited_by: None,
        });
    }
    Ok(ArxivFeedPage {
        papers,
        total_results: hit_count,
        entry_count,
        api_error,
    })
}

fn search_crossref(
    client: &reqwest::blocking::Client,
    query: &str,
    limit: usize,
    time_window: Option<&ParsedTimeWindow>,
    initial_cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let select = "DOI,title,author,issued,container-title,abstract,URL,link,is-referenced-by-count";
    let mut cursor = initial_cursor
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("*")
        .to_string();
    let mut papers = Vec::new();
    let mut requests = Vec::new();
    let mut artifacts = Vec::new();
    let mut quotas = Vec::new();
    let mut hit_count = None;
    let mut exhausted = false;
    let mut raw_fetched = 0usize;
    while papers.len() < limit {
        stop_before_next_page(should_cancel, "Crossref")?;
        let page_size = (limit - papers.len()).min(CROSSREF_PAGE_MAX);
        let page_cursor = cursor.clone();
        let response = send_provider_request("Crossref", || {
            let mut params = vec![
                ("query", query.to_string()),
                ("rows", page_size.to_string()),
                ("cursor", page_cursor.clone()),
                ("select", select.to_string()),
            ];
            if let Some(filter) = crossref_filter(time_window) {
                params.push(("filter", filter));
            }
            client.get("https://api.crossref.org/works").query(&params)
        })?;
        requests.push(json!({
            "method": "GET",
            "url": "https://api.crossref.org/works",
            "query": {
                "query": query,
                "rows": page_size,
                "cursor": page_cursor,
                "select": select,
                "filter": crossref_filter(time_window),
            }
        }));
        require_success(&response, "Crossref")?;
        quotas.push(response_quota(&response));
        artifacts.push(provider_artifact(
            "provider-response",
            "json",
            "application/json",
            &response,
        ));
        let body: Value = serde_json::from_slice(&response.body).map_err(|e| e.to_string())?;
        hit_count = body["message"]["total-results"].as_u64().or(hit_count);
        let items = body["message"]["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let page_len = items.len();
        raw_fetched = raw_fetched.saturating_add(page_len);
        papers.extend(items.iter().filter_map(crossref_item_to_paper));
        let next = body["message"]["next-cursor"]
            .as_str()
            .map(str::to_string)
            .filter(|next| next != &cursor);
        exhausted = page_len < page_size
            || hit_count
                .is_some_and(|total| u64::try_from(papers.len()).unwrap_or(u64::MAX) >= total)
            || next.is_none();
        if let Some(next) = next {
            cursor = next;
        }
        if exhausted || page_len == 0 {
            break;
        }
    }
    papers = dedupe_remote_ordered(papers);
    papers.truncate(limit);
    let unique = papers.len();
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks: Vec::new(),
        request: json!({ "provider": "crossref", "requests": requests }),
        raw_artifacts: artifacts,
        hit_count,
        quota: Value::Array(quotas),
        warnings: Vec::new(),
        coverage_note: Some(
            "Crossref provides DOI metadata; abstracts and full-text links are only present when the depositor supplied them."
                .to_string(),
        ),
        coverage: runtime::SearchCoverage {
            total_hits: hit_count,
            fetched: u64::try_from(raw_fetched).unwrap_or(u64::MAX),
            unique: u64::try_from(unique).unwrap_or(u64::MAX),
            exhausted,
            next_cursor: (!exhausted).then_some(cursor),
            truncated_reason: (!exhausted).then(|| "protocol_max_results".to_string()),
        },
    })
}

/// Crossref record types that are actual literature.
///
/// Crossref indexes everything a publisher deposits, including a book's front
/// matter and its table of contents. Measured on `retrieval augmented
/// generation large language models`, the unfiltered top four were all
/// `type: "other"` — one Wiley volume's front matter and three of its chapter
/// stubs, each with no abstract and no citations — and they took four of the
/// eight rows the source was allowed to return. Repeating the `type` key is how
/// Crossref expresses a disjunction; the filters of different keys still AND,
/// so a date bound composes with this.
const CROSSREF_CONTENT_TYPES: &[&str] = &[
    "journal-article",
    "proceedings-article",
    "posted-content",
    "book-chapter",
];

fn crossref_filter(time_window: Option<&ParsedTimeWindow>) -> Option<String> {
    let mut filters = CROSSREF_CONTENT_TYPES
        .iter()
        .map(|content_type| format!("type:{content_type}"))
        .collect::<Vec<_>>();
    if let Some(window) = time_window {
        if let Some(from) = &window.from_date {
            filters.push(format!("from-pub-date:{from}"));
        }
        if let Some(until) = &window.until_date {
            filters.push(format!("until-pub-date:{until}"));
        }
    }
    (!filters.is_empty()).then(|| filters.join(","))
}

fn crossref_item_to_paper(item: &Value) -> Option<RemotePaper> {
    let title = item["title"]
        .as_array()
        .and_then(|titles| titles.first())
        .and_then(|value| value.as_str())
        .map(collapse_whitespace)?;
    if title.is_empty() {
        return None;
    }
    let doi = item["DOI"]
        .as_str()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty());
    let authors: Vec<String> = item["author"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|author| {
                    let given = author["given"].as_str().unwrap_or("").trim();
                    let family = author["family"].as_str().unwrap_or("").trim();
                    let name = format!("{given} {family}");
                    let name = name.trim();
                    (!name.is_empty()).then(|| name.to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    let year = item["issued"]["date-parts"][0][0]
        .as_i64()
        .and_then(|value| u32::try_from(value).ok());
    let venue = item["container-title"]
        .as_array()
        .and_then(|titles| titles.first())
        .and_then(|value| value.as_str())
        .map(collapse_whitespace)
        .unwrap_or_default();
    let pdf_url = item["link"].as_array().and_then(|links| {
        links
            .iter()
            .find(|link| link["content-type"].as_str() == Some("application/pdf"))
            .and_then(|link| link["URL"].as_str())
            .map(str::to_string)
    });
    let id = doi
        .as_ref()
        .map(|doi| format!("doi:{doi}"))
        .unwrap_or_else(|| format!("title:{}", normalized_title(&title)));
    Some(RemotePaper {
        id,
        title,
        authors,
        year,
        venue,
        doi,
        arxiv_id: None,
        summary: strip_jats(item["abstract"].as_str().unwrap_or("")),
        url: item["URL"].as_str().map(str::to_string),
        pdf_url,
        source: "Crossref".to_string(),
        published: None,
        cited_by: item["is-referenced-by-count"].as_u64(),
    })
}

fn search_openalex(
    client: &reqwest::blocking::Client,
    query: &str,
    limit: usize,
    time_window: Option<&ParsedTimeWindow>,
    initial_cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let select = "id,doi,title,publication_year,publication_date,authorships,primary_location,\
                  best_oa_location,open_access,cited_by_count,abstract_inverted_index";
    let mailto = std::env::var("OPENALEX_MAILTO")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let works_url = openalex_gateway_url("works")?;
    let mut cursor = initial_cursor
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("*")
        .to_string();
    let mut papers = Vec::new();
    let mut requests = Vec::new();
    let mut artifacts = Vec::new();
    let mut quotas = Vec::new();
    let mut hit_count = None;
    let mut exhausted = false;
    let mut raw_fetched = 0usize;
    while papers.len() < limit {
        stop_before_next_page(should_cancel, "OpenAlex")?;
        let page_size = (limit - papers.len()).min(OPENALEX_PAGE_MAX);
        let page_cursor = cursor.clone();
        let build_params = || {
            let mut params = vec![
                ("search", query.to_string()),
                ("per-page", page_size.to_string()),
                ("cursor", page_cursor.clone()),
                ("select", select.to_string()),
            ];
            if let Some(mailto) = &mailto {
                params.push(("mailto", mailto.clone()));
            }
            if let Some(filter) = openalex_filter(time_window) {
                params.push(("filter", filter));
            }
            params
        };
        let response =
            send_provider_request("OpenAlex", || client.get(&works_url).query(&build_params()))?;
        requests.push(json!({
            "method": "GET",
            "url": works_url,
            "query": {
                "search": query,
                "per-page": page_size,
                "cursor": page_cursor,
                "select": select,
                "mailto": mailto,
                "filter": openalex_filter(time_window),
            },
            "authentication": "SomniQ research gateway",
        }));
        require_success(&response, "OpenAlex")?;
        quotas.push(response_quota(&response));
        artifacts.push(provider_artifact(
            "provider-response",
            "json",
            "application/json",
            &response,
        ));
        let body: Value = serde_json::from_slice(&response.body).map_err(|e| e.to_string())?;
        hit_count = body["meta"]["count"].as_u64().or(hit_count);
        let results = body["results"].as_array().cloned().unwrap_or_default();
        let page_len = results.len();
        raw_fetched = raw_fetched.saturating_add(page_len);
        papers.extend(results.iter().filter_map(openalex_work_to_paper));
        let next = body["meta"]["next_cursor"]
            .as_str()
            .map(str::to_string)
            .filter(|next| !next.is_empty() && next != &cursor);
        exhausted = page_len < page_size
            || hit_count
                .is_some_and(|total| u64::try_from(papers.len()).unwrap_or(u64::MAX) >= total)
            || next.is_none();
        if let Some(next) = next {
            cursor = next;
        }
        if exhausted || page_len == 0 {
            break;
        }
    }
    papers = dedupe_remote_ordered(papers);
    papers.truncate(limit);
    let unique = papers.len();
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks: Vec::new(),
        request: json!({ "provider": "openalex", "requests": requests }),
        raw_artifacts: artifacts,
        hit_count,
        quota: Value::Array(quotas),
        warnings: Vec::new(),
        coverage_note: Some(
            "OpenAlex metadata is index-derived; an absent abstract or OA link is recorded as a coverage gap rather than inferred."
                .to_string(),
        ),
        coverage: runtime::SearchCoverage {
            total_hits: hit_count,
            fetched: u64::try_from(raw_fetched).unwrap_or(u64::MAX),
            unique: u64::try_from(unique).unwrap_or(u64::MAX),
            exhausted,
            next_cursor: (!exhausted).then_some(cursor),
            truncated_reason: (!exhausted).then(|| "protocol_max_results".to_string()),
        },
    })
}

/// OpenAlex needs far less filtering than Crossref: measured on the same query,
/// its unfiltered top eight were all real papers. Only `paratext` — front
/// matter, covers, indexes — is excluded, and one exclusion is deliberate.
/// An allow-list here is actively harmful: `type:article|preprint|review`
/// dropped three of the most relevant results, because OpenAlex files
/// conference papers under their own `conference-paper` type and computer
/// science lives at conferences.
fn openalex_filter(time_window: Option<&ParsedTimeWindow>) -> Option<String> {
    let mut filters = vec!["type:!paratext".to_string()];
    if let Some(window) = time_window {
        if let Some(from) = &window.from_date {
            filters.push(format!("from_publication_date:{from}"));
        }
        if let Some(until) = &window.until_date {
            filters.push(format!("to_publication_date:{until}"));
        }
    }
    (!filters.is_empty()).then(|| filters.join(","))
}

/// OpenAlex returns abstracts as `{ word: [positions...] }` — flatten back
/// into reading order.
fn openalex_abstract(index: &Value) -> String {
    let Some(map) = index.as_object() else {
        return String::new();
    };
    let mut words: Vec<(u64, &str)> = Vec::new();
    for (word, positions) in map {
        if let Some(positions) = positions.as_array() {
            for position in positions {
                if let Some(position) = position.as_u64() {
                    words.push((position, word.as_str()));
                }
            }
        }
    }
    words.sort_by_key(|(position, _)| *position);
    collapse_whitespace(
        &words
            .iter()
            .map(|(_, word)| *word)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn openalex_work_to_paper(work: &Value) -> Option<RemotePaper> {
    let title = collapse_whitespace(work["title"].as_str()?);
    if title.is_empty() {
        return None;
    }
    let doi = work["doi"]
        .as_str()
        .map(|value| {
            value
                .trim()
                .trim_start_matches("https://doi.org/")
                .to_lowercase()
        })
        .filter(|value| !value.is_empty());
    // arXiv-hosted works carry a DataCite DOI (10.48550/arxiv.<id>) or an
    // arxiv.org landing page — recover the id so dedupe can match arXiv hits.
    let arxiv_id = doi
        .as_deref()
        .and_then(|doi| doi.strip_prefix("10.48550/arxiv."))
        .map(str::to_string)
        .or_else(|| {
            work["primary_location"]["landing_page_url"]
                .as_str()
                .and_then(|url| url.split("arxiv.org/abs/").nth(1))
                .map(|id| strip_version(id.trim_end_matches('/')))
        });
    let authors: Vec<String> = work["authorships"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|authorship| authorship["author"]["display_name"].as_str())
                .map(collapse_whitespace)
                .filter(|name| !name.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let short_id = work["id"]
        .as_str()
        .and_then(|url| url.rsplit('/').next())
        .map(str::to_string);
    let id = short_id
        .as_ref()
        .map(|short| format!("openalex:{short}"))
        .unwrap_or_else(|| format!("title:{}", normalized_title(&title)));
    let url = work["doi"]
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            work["primary_location"]["landing_page_url"]
                .as_str()
                .map(str::to_string)
        })
        .or_else(|| work["id"].as_str().map(str::to_string));
    let pdf_url = [
        &work["best_oa_location"]["pdf_url"],
        &work["primary_location"]["pdf_url"],
        &work["open_access"]["oa_url"],
    ]
    .into_iter()
    .find_map(|value| value.as_str())
    .map(str::to_string);
    Some(RemotePaper {
        id,
        title,
        authors,
        year: work["publication_year"]
            .as_u64()
            .and_then(|year| u32::try_from(year).ok()),
        venue: collapse_whitespace(
            work["primary_location"]["source"]["display_name"]
                .as_str()
                .unwrap_or(""),
        ),
        doi,
        arxiv_id,
        summary: openalex_abstract(&work["abstract_inverted_index"]),
        url,
        pdf_url,
        source: "OpenAlex".to_string(),
        published: work["publication_date"].as_str().map(str::to_string),
        cited_by: work["cited_by_count"].as_u64(),
    })
}

fn semantic_scholar_api_key() -> Option<String> {
    std::env::var("SEMANTIC_SCHOLAR_API_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn search_semantic_scholar(
    client: &reqwest::blocking::Client,
    query: &str,
    limit: usize,
    time_window: Option<&ParsedTimeWindow>,
    initial_cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let query = collapse_whitespace(&query.replace(['-', '‐', '‑', '–', '—'], " "));
    let fields = "paperId,title,authors,year,venue,abstract,externalIds,url,openAccessPdf,citationCount,publicationDate";
    let api_key = semantic_scholar_api_key();
    let target = limit.min(SEMANTIC_SCHOLAR_RESULT_WINDOW);
    let mut offset = initial_cursor
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("0")
        .parse::<usize>()
        .map_err(|error| format!("invalid Semantic Scholar cursor: {error}"))?;
    let mut papers = Vec::new();
    let mut requests = Vec::new();
    let mut artifacts = Vec::new();
    let mut quotas = Vec::new();
    let mut hit_count = None;
    let mut exhausted = false;
    let mut raw_fetched = 0usize;
    while papers.len() < target {
        stop_before_next_page(should_cancel, "Semantic Scholar")?;
        let page_size = (target - papers.len()).min(SEMANTIC_SCHOLAR_PAGE_MAX);
        let page_offset = offset;
        let response = send_provider_request("Semantic Scholar", || {
            let mut params = vec![
                ("query", query.clone()),
                ("limit", page_size.to_string()),
                ("offset", page_offset.to_string()),
                ("fields", fields.to_string()),
            ];
            if let Some(year) = semantic_scholar_year_filter(time_window) {
                params.push(("year", year));
            }
            let request = client
                .get("https://api.semanticscholar.org/graph/v1/paper/search")
                .query(&params);
            if let Some(api_key) = &api_key {
                request.header("x-api-key", api_key)
            } else {
                request
            }
        })?;
        requests.push(json!({
            "method": "GET",
            "url": "https://api.semanticscholar.org/graph/v1/paper/search",
            "query": {
                "query": query,
                "limit": page_size,
                "offset": page_offset,
                "fields": fields,
                "year": semantic_scholar_year_filter(time_window),
            },
            "authentication": if api_key.is_some() { "SEMANTIC_SCHOLAR_API_KEY (redacted)" } else { "anonymous" },
        }));
        require_success(&response, "Semantic Scholar")?;
        quotas.push(response_quota(&response));
        artifacts.push(provider_artifact(
            "provider-response",
            "json",
            "application/json",
            &response,
        ));
        let body: Value =
            serde_json::from_slice(&response.body).map_err(|error| error.to_string())?;
        hit_count = body["total"].as_u64().or(hit_count);
        let data = body["data"].as_array().cloned().unwrap_or_default();
        let page_len = data.len();
        raw_fetched = raw_fetched.saturating_add(page_len);
        papers.extend(data.iter().filter_map(semantic_scholar_item_to_paper));
        offset = offset.saturating_add(page_len);
        exhausted = page_len < page_size
            || hit_count.is_some_and(|total| u64::try_from(offset).unwrap_or(u64::MAX) >= total);
        if exhausted || page_len == 0 || offset >= SEMANTIC_SCHOLAR_RESULT_WINDOW {
            break;
        }
    }
    papers = dedupe_remote_ordered(papers);
    papers.truncate(target);
    let unique = papers.len();
    let result_window_reached = !exhausted
        && offset >= SEMANTIC_SCHOLAR_RESULT_WINDOW
        && hit_count.is_none_or(|total| total > offset as u64);
    let truncated_reason = (!exhausted).then(|| {
        if result_window_reached || limit > SEMANTIC_SCHOLAR_RESULT_WINDOW {
            "provider_result_window".to_string()
        } else {
            "protocol_max_results".to_string()
        }
    });
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks: Vec::new(),
        request: json!({ "provider": "semantic-scholar", "requests": requests }),
        raw_artifacts: artifacts,
        hit_count,
        quota: Value::Array(quotas),
        warnings: Vec::new(),
        coverage_note: Some(
            "Semantic Scholar result and citation metadata are point-in-time provider observations."
                .to_string(),
        ),
        coverage: runtime::SearchCoverage {
            total_hits: hit_count,
            fetched: u64::try_from(raw_fetched).unwrap_or(u64::MAX),
            unique: u64::try_from(unique).unwrap_or(u64::MAX),
            exhausted,
            next_cursor: (!exhausted && offset < SEMANTIC_SCHOLAR_RESULT_WINDOW)
                .then(|| offset.to_string()),
            truncated_reason,
        },
    })
}

fn semantic_scholar_year_filter(time_window: Option<&ParsedTimeWindow>) -> Option<String> {
    let window = time_window?;
    match (window.from_year(), window.until_year()) {
        (Some(from), Some(until)) if from == until => Some(from.to_string()),
        (Some(from), Some(until)) => Some(format!("{from}-{until}")),
        (Some(from), None) => Some(format!("{from}-")),
        (None, Some(until)) => Some(format!("-{until}")),
        (None, None) => None,
    }
}

fn semantic_scholar_item_to_paper(item: &Value) -> Option<RemotePaper> {
    let title = item["title"].as_str().map(collapse_whitespace)?;
    if title.is_empty() {
        return None;
    }
    let doi = item["externalIds"]["DOI"]
        .as_str()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    let arxiv_id = item["externalIds"]["ArXiv"]
        .as_str()
        .map(strip_version)
        .filter(|value| !value.is_empty());
    let external_id = item["paperId"]
        .as_str()
        .map(|value| format!("semantic-scholar:{value}"))
        .or_else(|| doi.as_ref().map(|value| format!("doi:{value}")))
        .unwrap_or_else(|| format!("title:{}", normalized_title(&title)));
    let authors = item["authors"]
        .as_array()
        .map(|authors| {
            authors
                .iter()
                .filter_map(|author| author["name"].as_str())
                .map(collapse_whitespace)
                .filter(|author| !author.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(RemotePaper {
        id: external_id,
        title,
        authors,
        year: item["year"]
            .as_u64()
            .and_then(|year| u32::try_from(year).ok()),
        venue: collapse_whitespace(item["venue"].as_str().unwrap_or("")),
        doi,
        arxiv_id,
        summary: collapse_whitespace(item["abstract"].as_str().unwrap_or("")),
        url: item["url"].as_str().map(str::to_string),
        pdf_url: item["openAccessPdf"]["url"].as_str().map(str::to_string),
        source: "Semantic Scholar".to_string(),
        published: item["publicationDate"].as_str().map(str::to_string),
        cited_by: item["citationCount"].as_u64(),
    })
}

// ── Citation traversal ──────────────────────────────────────────────────────

/// How a citation anchor is addressed at each provider.
///
/// The two APIs disagree about identifiers: Semantic Scholar accepts an arXiv
/// id directly, OpenAlex only knows the registered DOI, and arXiv itself has no
/// citation index at all. Resolving once here keeps that per-provider knowledge
/// out of the traversal loop.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CitationAnchor {
    /// Canonical label echoed back to the caller.
    label: String,
    /// `arXiv:2401.00001`, `DOI:10.1145/x`, or an opaque Semantic Scholar id.
    #[allow(clippy::doc_markdown)]
    semantic_scholar_id: String,
    /// OpenAlex single-work selector, when the anchor maps to one.
    openalex_id: Option<String>,
}

fn normalize_citation_anchor(raw: &str) -> Result<CitationAnchor, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("paperId is empty".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let arxiv_id = lower
        .strip_prefix("arxiv:")
        .map(str::trim)
        .map(str::to_string)
        .or_else(|| {
            lower
                .strip_prefix("10.48550/arxiv.")
                .map(str::trim)
                .map(str::to_string)
        })
        .or_else(|| looks_like_bare_arxiv_id(trimmed).then(|| lower.clone()));
    if let Some(arxiv_id) = arxiv_id.map(|id| strip_version(&id)) {
        if arxiv_id.is_empty() {
            return Err(format!("invalid arXiv identifier: {raw:?}"));
        }
        return Ok(CitationAnchor {
            label: format!("arxiv:{arxiv_id}"),
            semantic_scholar_id: format!("arXiv:{arxiv_id}"),
            // arXiv registers a DOI for every submission, which is how the
            // record is reachable in OpenAlex.
            openalex_id: Some(format!("doi:10.48550/arXiv.{arxiv_id}")),
        });
    }
    let doi = lower
        .strip_prefix("doi:")
        .map(str::trim)
        .map(str::to_string)
        .or_else(|| is_doi_like(trimmed).then(|| lower.clone()));
    if let Some(doi) = doi {
        if doi.is_empty() {
            return Err(format!("invalid DOI: {raw:?}"));
        }
        return Ok(CitationAnchor {
            label: format!("doi:{doi}"),
            semantic_scholar_id: format!("DOI:{doi}"),
            openalex_id: Some(format!("doi:{doi}")),
        });
    }
    // An opaque provider id: usable at Semantic Scholar, not resolvable at
    // OpenAlex, and recorded as such rather than guessed at.
    Ok(CitationAnchor {
        label: trimmed.to_string(),
        semantic_scholar_id: trimmed.to_string(),
        openalex_id: None,
    })
}

fn looks_like_bare_arxiv_id(value: &str) -> bool {
    // Modern `NNNN.NNNNN` form; the legacy `cs/9901002` form always arrives
    // with an explicit prefix in practice and is handled by that branch.
    let Some((head, tail)) = value.split_once('.') else {
        return false;
    };
    let tail = tail.split_once('v').map_or(tail, |(digits, _)| digits);
    head.len() == 4
        && head.chars().all(|character| character.is_ascii_digit())
        && (4..=5).contains(&tail.len())
        && tail.chars().all(|character| character.is_ascii_digit())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CitationDirection {
    /// Papers that cite the anchor — the incoming edge.
    Citing,
    /// Papers the anchor cites — its reference list.
    References,
}

impl CitationDirection {
    fn parse(value: Option<&str>) -> Result<Self, String> {
        match value
            .unwrap_or("citing")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "citing" | "citations" | "cited_by" | "citedby" => Ok(Self::Citing),
            "references" | "referenced" | "cites" => Ok(Self::References),
            other => Err(format!(
                "unknown citation direction {other:?}; use \"citing\" or \"references\""
            )),
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Citing => "citing",
            Self::References => "references",
        }
    }

    const fn semantic_scholar_path(self) -> &'static str {
        match self {
            Self::Citing => "citations",
            Self::References => "references",
        }
    }

    /// Which side of the edge carries the other paper's metadata.
    const fn semantic_scholar_field(self) -> &'static str {
        match self {
            Self::Citing => "citingPaper",
            Self::References => "citedPaper",
        }
    }
}

const CITATION_PAGE_MAX: usize = 100;

fn search_semantic_scholar_citations(
    client: &reqwest::blocking::Client,
    anchor: &CitationAnchor,
    direction: CitationDirection,
    limit: usize,
    initial_cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let fields = "paperId,title,authors,year,venue,abstract,externalIds,url,openAccessPdf,citationCount,publicationDate";
    let api_key = semantic_scholar_api_key();
    let url = format!(
        "https://api.semanticscholar.org/graph/v1/paper/{}/{}",
        anchor.semantic_scholar_id,
        direction.semantic_scholar_path()
    );
    let mut offset = initial_cursor
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("0")
        .parse::<usize>()
        .map_err(|error| format!("invalid Semantic Scholar citation cursor: {error}"))?;
    let mut papers = Vec::new();
    let mut requests = Vec::new();
    let mut artifacts = Vec::new();
    let mut quotas = Vec::new();
    let mut raw_fetched = 0usize;
    let mut exhausted = false;
    while papers.len() < limit {
        stop_before_next_page(should_cancel, "Semantic Scholar")?;
        let page_size = (limit - papers.len()).min(CITATION_PAGE_MAX);
        let page_offset = offset;
        let page_url = url.clone();
        let response = send_provider_request("Semantic Scholar", || {
            let request = client.get(&page_url).query(&[
                ("fields", fields.to_string()),
                ("limit", page_size.to_string()),
                ("offset", page_offset.to_string()),
            ]);
            if let Some(api_key) = &api_key {
                request.header("x-api-key", api_key)
            } else {
                request
            }
        })?;
        requests.push(json!({
            "method": "GET",
            "url": url,
            "query": { "fields": fields, "limit": page_size, "offset": page_offset },
            "authentication": if api_key.is_some() { "SEMANTIC_SCHOLAR_API_KEY (redacted)" } else { "anonymous" },
        }));
        require_success(&response, "Semantic Scholar")?;
        quotas.push(response_quota(&response));
        artifacts.push(provider_artifact(
            "provider-response",
            "json",
            "application/json",
            &response,
        ));
        let body: Value =
            serde_json::from_slice(&response.body).map_err(|error| error.to_string())?;
        let edges = body["data"].as_array().cloned().unwrap_or_default();
        let page_len = edges.len();
        raw_fetched = raw_fetched.saturating_add(page_len);
        papers.extend(edges.iter().filter_map(|edge| {
            semantic_scholar_item_to_paper(&edge[direction.semantic_scholar_field()])
        }));
        offset = offset.saturating_add(page_len);
        // `next` is absent on the last page; a short page means the same thing.
        exhausted = body["next"].is_null() || page_len < page_size;
        if exhausted || page_len == 0 {
            break;
        }
    }
    papers = dedupe_remote_ordered(papers);
    papers.truncate(limit);
    let unique = papers.len();
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks: Vec::new(),
        request: json!({ "provider": "semantic-scholar", "requests": requests }),
        raw_artifacts: artifacts,
        hit_count: None,
        quota: Value::Array(quotas),
        warnings: Vec::new(),
        coverage_note: Some(format!(
            "Semantic Scholar {} edges for {}. Citation coverage is a point-in-time provider observation and is never complete for very recent work.",
            direction.as_str(),
            anchor.label
        )),
        coverage: runtime::SearchCoverage {
            total_hits: None,
            fetched: u64::try_from(raw_fetched).unwrap_or(u64::MAX),
            unique: u64::try_from(unique).unwrap_or(u64::MAX),
            exhausted,
            next_cursor: (!exhausted).then(|| offset.to_string()),
            truncated_reason: (!exhausted).then(|| "protocol_max_results".to_string()),
        },
    })
}

fn search_openalex_citations(
    client: &reqwest::blocking::Client,
    anchor: &CitationAnchor,
    direction: CitationDirection,
    limit: usize,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let Some(selector) = anchor.openalex_id.as_deref() else {
        return Err(format!(
            "OpenAlex cannot resolve {:?}; supply an arXiv id or a DOI",
            anchor.label
        ));
    };
    let select = "id,doi,title,publication_year,publication_date,authorships,primary_location,\
                  best_oa_location,open_access,cited_by_count,abstract_inverted_index";
    let mailto = std::env::var("OPENALEX_MAILTO")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let mut requests = Vec::new();
    let mut artifacts = Vec::new();
    let mut quotas = Vec::new();

    // Resolve the anchor to an OpenAlex work id, which is the only form the
    // `cites` filter and the reference list are expressed in.
    stop_before_next_page(should_cancel, "OpenAlex")?;
    let anchor_url = openalex_gateway_url(&format!("works/{selector}"))?;
    let anchor_response = send_provider_request("OpenAlex", || {
        let mut request = client
            .get(&anchor_url)
            .query(&[("select", "id,referenced_works")]);
        if let Some(mailto) = &mailto {
            request = request.query(&[("mailto", mailto.as_str())]);
        }
        request
    })?;
    requests.push(json!({ "method": "GET", "url": anchor_url, "select": "id,referenced_works" }));
    quotas.push(response_quota(&anchor_response));
    artifacts.push(provider_artifact(
        "anchor-response",
        "json",
        "application/json",
        &anchor_response,
    ));
    require_success(&anchor_response, "OpenAlex")?;
    let anchor_work: Value =
        serde_json::from_slice(&anchor_response.body).map_err(|error| error.to_string())?;
    let work_id = anchor_work["id"]
        .as_str()
        .and_then(|id| id.rsplit('/').next())
        .map(str::to_string)
        .ok_or_else(|| format!("OpenAlex returned no work id for {selector}"))?;

    let filter = match direction {
        CitationDirection::Citing => format!("cites:{work_id}"),
        CitationDirection::References => {
            let referenced = anchor_work["referenced_works"]
                .as_array()
                .map(|works| {
                    works
                        .iter()
                        .filter_map(Value::as_str)
                        .filter_map(|work| work.rsplit('/').next())
                        .take(limit.min(CITATION_PAGE_MAX))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if referenced.is_empty() {
                return Err(format!(
                    "OpenAlex lists no referenced works for {}",
                    anchor.label
                ));
            }
            format!("openalex_id:{}", referenced.join("|"))
        }
    };

    stop_before_next_page(should_cancel, "OpenAlex")?;
    let page_size = limit.min(OPENALEX_PAGE_MAX);
    let list_filter = filter.clone();
    let works_url = openalex_gateway_url("works")?;
    let response = send_provider_request("OpenAlex", || {
        let mut request = client.get(&works_url).query(&[
            ("filter", list_filter.clone()),
            ("per-page", page_size.to_string()),
            ("select", select.to_string()),
        ]);
        if let Some(mailto) = &mailto {
            request = request.query(&[("mailto", mailto.as_str())]);
        }
        request
    })?;
    requests.push(json!({
        "method": "GET",
        "url": works_url,
        "query": { "filter": filter, "per-page": page_size, "select": select, "mailto": mailto },
    }));
    quotas.push(response_quota(&response));
    artifacts.push(provider_artifact(
        "provider-response",
        "json",
        "application/json",
        &response,
    ));
    require_success(&response, "OpenAlex")?;
    let body: Value = serde_json::from_slice(&response.body).map_err(|error| error.to_string())?;
    let total = body["meta"]["count"].as_u64();
    let results = body["results"].as_array().cloned().unwrap_or_default();
    let fetched = results.len();
    let mut papers = results
        .iter()
        .filter_map(openalex_work_to_paper)
        .collect::<Vec<_>>();
    papers = dedupe_remote_ordered(papers);
    papers.truncate(limit);
    let unique = papers.len();
    let exhausted = total.is_none_or(|total| u64::try_from(fetched).unwrap_or(u64::MAX) >= total);
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks: Vec::new(),
        request: json!({ "provider": "openalex", "requests": requests }),
        raw_artifacts: artifacts,
        hit_count: total,
        quota: Value::Array(quotas),
        warnings: Vec::new(),
        coverage_note: Some(format!(
            "OpenAlex {} edges for {}. Only the first page is read; raise maxResults or fall back to Semantic Scholar for deeper coverage.",
            direction.as_str(),
            anchor.label
        )),
        coverage: runtime::SearchCoverage {
            total_hits: total,
            fetched: u64::try_from(fetched).unwrap_or(u64::MAX),
            unique: u64::try_from(unique).unwrap_or(u64::MAX),
            exhausted,
            next_cursor: None,
            truncated_reason: (!exhausted).then(|| "provider_first_page_only".to_string()),
        },
    })
}

/// Scopus caps `count` at 25 per request for most entitlements.
const SCOPUS_PAGE_MAX: usize = 25;

/// Upper bound on a probe's sample. A probe answers "does this query hit
/// anything, and does what it hits look right" — it is not a retrieval path.
pub const SCOPUS_PROBE_MAX: usize = 10;

/// One non-persisting Scopus lookup.
///
/// `hit_count` is the provider's own total for the query, so a probe answers
/// "would this query return anything" without paging the result set.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ScopusProbe {
    pub query: String,
    /// `None` when the provider answered without a usable total.
    pub hit_count: Option<u64>,
    pub sample_titles: Vec<String>,
    /// Provider-side notes (entitlement downgrades and similar). A zero that
    /// comes with a warning is a different problem from a zero that does not,
    /// and without this the caller cannot tell them apart.
    pub warnings: Vec<String>,
    /// The query as actually sent, after field-code wrapping. A probe whose
    /// result surprises the caller is usually a probe whose query was rewritten.
    pub sent_query: String,
}

/// Runs `query` against Scopus and returns the hit count with a small sample,
/// writing nothing.
///
/// The persisted path (`LiteratureSearch` and the protocol tools) creates a
/// SearchProtocol, a SearchRun and canonical library records, which makes it
/// unusable for "let the model check its own candidate query before committing
/// to it": a rejected draft would still leave durable artifacts behind, and its
/// `WorkspaceWrite` permission cannot be granted to an autonomous run. This
/// borrows the same adapter and drops everything except the counts.
pub fn scopus_probe(query: &str, limit: usize) -> Result<ScopusProbe, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("probe query cannot be empty".to_string());
    }
    let limit = limit.clamp(1, SCOPUS_PROBE_MAX);
    let client = http_client()?;
    // A probe is a single bounded page, so there is nothing long enough to stop.
    let outcome = search_scopus(&client, query, limit, None, "relevance", None, &|| false)?;
    let sample_titles = outcome
        .papers
        .iter()
        .take(limit)
        .map(|paper| paper.title.clone())
        .filter(|title| !title.trim().is_empty())
        .collect::<Vec<_>>();
    // `search_scopus` leaves `hit_count` at `None` for a zero-result query,
    // because on the retrieval path an absent total means "unknown" and is
    // harmless. A probe exists to answer exactly that case, and reporting it as
    // `null` is indistinguishable from "the probe told us nothing" — which is
    // the one answer a caller must not confuse with "your query is too narrow".
    // A response that carried neither a total nor a record is a zero.
    let hit_count = outcome
        .hit_count
        .or_else(|| (outcome.papers.is_empty()).then_some(0));
    Ok(ScopusProbe {
        query: query.to_string(),
        hit_count,
        sample_titles,
        warnings: outcome.warnings,
        sent_query: scopus_query(query),
    })
}

fn scopus_api_key() -> Result<String, String> {
    std::env::var("SCOPUS_API_KEY")
        .ok()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            "SCOPUS_API_KEY is not set — add the Elsevier API key in Settings or the environment"
                .to_string()
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopusTokenKind {
    Open,
    Close,
    /// `W/n` or `PRE/n`.
    Proximity,
    /// A field code immediately followed by `(`, e.g. `TITLE-ABS-KEY(`.
    Field,
    Other,
}

#[derive(Debug, Clone, Copy)]
struct ScopusToken {
    kind: ScopusTokenKind,
    start: usize,
    end: usize,
}

fn tokenize_scopus(query: &str) -> Vec<ScopusToken> {
    let bytes = query.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        let start = index;
        let kind = match byte {
            b'(' => {
                index += 1;
                ScopusTokenKind::Open
            }
            b')' => {
                index += 1;
                ScopusTokenKind::Close
            }
            // A quoted or braced phrase is one operand even when it contains
            // spaces, parentheses or an operator-looking word.
            b'"' | b'{' => {
                let closing = if byte == b'"' { b'"' } else { b'}' };
                index += 1;
                while index < bytes.len() && bytes[index] != closing {
                    index += 1;
                }
                index = (index + 1).min(bytes.len());
                ScopusTokenKind::Other
            }
            _ => {
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'('
                    && bytes[index] != b')'
                    && bytes[index] != b'"'
                {
                    index += 1;
                }
                let word = &query[start..index];
                if index < bytes.len() && bytes[index] == b'(' {
                    ScopusTokenKind::Field
                } else if is_scopus_proximity_operator(word) {
                    ScopusTokenKind::Proximity
                } else {
                    ScopusTokenKind::Other
                }
            }
        };
        tokens.push(ScopusToken {
            kind,
            start,
            end: index,
        });
    }
    tokens
}

fn is_scopus_proximity_operator(word: &str) -> bool {
    let Some((name, distance)) = word.split_once('/') else {
        return false;
    };
    (name.eq_ignore_ascii_case("W") || name.eq_ignore_ascii_case("PRE"))
        && !distance.is_empty()
        && distance.bytes().all(|byte| byte.is_ascii_digit())
}

/// Index of the token closing the group opened at `open`, if any.
fn scopus_group_end(tokens: &[ScopusToken], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            ScopusTokenKind::Open => depth += 1,
            ScopusTokenKind::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Index of the token opening the group closed at `close`, if any.
fn scopus_group_start(tokens: &[ScopusToken], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..=close).rev() {
        match tokens[index].kind {
            ScopusTokenKind::Close => depth += 1,
            ScopusTokenKind::Open => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parenthesises every `W/n` / `PRE/n` chain that is not already parenthesised.
///
/// Scopus binds a bare proximity operator across neighbouring `OR` terms, so
/// `(time W/3 series OR timeseries OR ...)` does not mean what it reads as: the
/// same group returns 5 records where `(time W/3 series) OR timeseries OR ...`
/// returns over a million. Every query this crate sends is normalised here
/// because a silently collapsed result set is indistinguishable from a topic
/// with no literature — which is exactly how it was read for several rounds of
/// an automated review workflow.
///
/// Adding parentheses around a complete sub-expression cannot change the meaning
/// of a correctly parsed query, so this is safe to apply unconditionally.
fn balance_scopus_proximity(query: &str) -> (String, bool) {
    let tokens = tokenize_scopus(query);
    let mut insertions: Vec<(usize, char)> = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].kind != ScopusTokenKind::Proximity {
            index += 1;
            continue;
        }
        // Expand to the whole chain: `a W/3 b W/3 c` is one expression.
        let Some(first) = scopus_operand_start(&tokens, index) else {
            index += 1;
            continue;
        };
        let mut last = index;
        loop {
            let Some(right) = scopus_operand_end(&tokens, last) else {
                break;
            };
            last = right;
            if tokens
                .get(last + 1)
                .is_some_and(|token| token.kind == ScopusTokenKind::Proximity)
            {
                last += 1;
                continue;
            }
            break;
        }
        let already_wrapped = first > 0
            && tokens[first - 1].kind == ScopusTokenKind::Open
            && scopus_group_end(&tokens, first - 1) == Some(last + 1);
        if !already_wrapped {
            insertions.push((tokens[first].start, '('));
            insertions.push((tokens[last].end, ')'));
        }
        index = last + 1;
    }
    if insertions.is_empty() {
        return (query.to_string(), false);
    }
    // Splice from the right so earlier offsets stay valid.
    insertions.sort_by(|left, right| right.0.cmp(&left.0));
    let mut rewritten = query.to_string();
    for (position, character) in insertions {
        rewritten.insert(position, character);
    }
    (rewritten, true)
}

/// Start token of the operand to the left of the proximity operator at `op`.
fn scopus_operand_start(tokens: &[ScopusToken], op: usize) -> Option<usize> {
    let left = op.checked_sub(1)?;
    match tokens[left].kind {
        ScopusTokenKind::Close => {
            let open = scopus_group_start(tokens, left)?;
            // A field-qualified group (`TITLE(x)`) belongs to its field code.
            Some(match open.checked_sub(1) {
                Some(previous) if tokens[previous].kind == ScopusTokenKind::Field => previous,
                _ => open,
            })
        }
        ScopusTokenKind::Other => Some(left),
        _ => None,
    }
}

/// End token of the operand to the right of the proximity operator at `op`.
fn scopus_operand_end(tokens: &[ScopusToken], op: usize) -> Option<usize> {
    let right = op + 1;
    match tokens.get(right)?.kind {
        ScopusTokenKind::Open => scopus_group_end(tokens, right),
        ScopusTokenKind::Field => scopus_group_end(tokens, right + 1),
        ScopusTokenKind::Other => Some(right),
        _ => None,
    }
}

/// Bare keyword queries become `TITLE-ABS-KEY(...)`; queries that already use
/// Scopus field codes pass through untouched.
fn scopus_query(query: &str) -> String {
    const FIELD_CODES: [&str; 9] = [
        "TITLE-ABS-KEY(",
        "TITLE(",
        "ABS(",
        "KEY(",
        "AUTH(",
        "ALL(",
        "DOI(",
        "SRCTITLE(",
        "AFFIL(",
    ];
    let compact = collapse_whitespace(query);
    if let Some(doi) = scopus_doi_query(&compact) {
        return format!("DOI({doi})");
    }
    let field_probe = compact.to_ascii_uppercase().replace(" (", "(");
    let fielded = FIELD_CODES.iter().any(|code| field_probe.contains(code));
    let wrapped = if fielded {
        compact
    } else {
        format!("TITLE-ABS-KEY({compact})")
    };
    balance_scopus_proximity(&wrapped).0
}

fn scopus_doi_query(query: &str) -> Option<String> {
    let value = query
        .trim()
        .trim_start_matches("doi:")
        .trim_start_matches("DOI:")
        .trim()
        .trim_start_matches("https://doi.org/")
        .trim_start_matches("http://doi.org/")
        .trim();
    let value = value
        .trim_matches(['.', ',', ';', ':', ')', ']', '}', '）'])
        .to_ascii_lowercase();
    is_doi_like(&value).then_some(value)
}

fn is_doi_like(value: &str) -> bool {
    let Some(after_prefix) = value.strip_prefix("10.") else {
        return false;
    };
    let Some((registrant, suffix)) = after_prefix.split_once('/') else {
        return false;
    };
    (4..=9).contains(&registrant.len())
        && registrant.chars().all(|ch| ch.is_ascii_digit())
        && suffix.len() >= 3
}

fn scopus_phrase(query: &str) -> String {
    collapse_whitespace(&query.replace(['"', '“', '”'], " ").replace(['–', '—'], "-"))
}

/// Elsevier's Scopus Search API, called directly with `SCOPUS_API_KEY`.
/// Elsevier grants access by the caller's network: the same key that works on
/// a subscribing campus is refused with 401/403 anywhere else.
const SCOPUS_ELSEVIER_URL: &str = "https://api.elsevier.com/content/search/scopus";

/// Records per school-route request. The school answers with STANDARD
/// metadata, which Elsevier serves 200 to a request; every request spends one
/// unit of an allowance shared by every SomniQ user, so pages stay large.
const SCOPUS_SCHOOL_PAGE_MAX: usize = 200;

/// Neither an Elsevier key nor a signed-in account. Worded so the run files it
/// as an unauthorised attempt rather than a provider failure.
const SCOPUS_NO_ROUTE_MESSAGE: &str = "Scopus needs an Elsevier API key (SCOPUS_API_KEY) or a signed-in SomniQ account for the school route; sign in to SomniQ or configure the key in Settings";

/// The school's Scopus search, billed through the SomniQ account gateway. The
/// school holds the Elsevier entitlement and calls from its campus network, so
/// this route works wherever the desktop is. New API checks that the account's
/// tier includes `scopus-search`, charges its credits (refunding any non-2xx
/// answer) and relays to the research gateway, which calls the school. The
/// gateway's own `/research/scopus/search` answers every public caller 401.
const SCOPUS_SCHOOL_URL: &str = "https://somni.ensuanx.com/v1/alpha/search";

/// New API billing model of the school's Scopus channel. The channel strips it
/// before forwarding the rest of the body to the school.
const SCOPUS_SCHOOL_MODEL: &str = "scopus-search";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopusRoute {
    Elsevier,
    School,
}

impl ScopusRoute {
    const fn label(self) -> &'static str {
        match self {
            Self::Elsevier => "elsevier",
            Self::School => "school",
        }
    }

    const fn page_max(self) -> usize {
        match self {
            Self::Elsevier => SCOPUS_PAGE_MAX,
            Self::School => SCOPUS_SCHOOL_PAGE_MAX,
        }
    }
}

type ScopusCredentialLookup<'a> =
    &'a dyn Fn() -> Result<Option<research_account::ResearchApiCredential>, String>;

/// Where one Scopus search may be sent, and with what.
struct ScopusAccess<'a> {
    elsevier_url: String,
    school_url: String,
    api_key: Option<String>,
    /// The signed-in account's API token the school route is billed to;
    /// `Ok(None)` when signed out. Asked per request so a token rotated during
    /// a long search is picked up.
    credential: ScopusCredentialLookup<'a>,
}

/// The signed-in account's API token, if it was issued by the account gateway
/// that bills the school route. A token from any other service is never sent.
fn school_route_credential() -> Result<Option<research_account::ResearchApiCredential>, String> {
    let Some(provider) = research_account::current_provider() else {
        return Ok(None);
    };
    Ok(provider.api_credential()?.filter(|credential| {
        !credential.api_key.trim().is_empty()
            && research_account::same_origin(&credential.issuer, SCOPUS_SCHOOL_URL)
    }))
}

/// Whether the school route has an account to bill, from local state only.
fn school_route_signed_in() -> bool {
    research_account::current_provider()
        .and_then(|provider| provider.session_issuer())
        .is_some_and(|issuer| research_account::same_origin(&issuer, SCOPUS_SCHOOL_URL))
}

/// New API groups whose tier includes `scopus-search` (`tiers.json` in the
/// Site repository: Go, Plus, Pro and the operators' 千研 group).
const SCOPUS_SCHOOL_GROUPS: &[&str] = &["go", "plus", "pro", "千研"];

/// The group named by New API's "No available channel for model … under
/// group <group> (…)" refusal.
fn no_channel_group(message: &str) -> Option<String> {
    let (_, rest) = message.split_once("under group ")?;
    let group = rest
        .split(|character: char| character.is_whitespace() || character == '(')
        .next()?
        .trim();
    (!group.is_empty()).then(|| group.to_string())
}

/// Explains a school-route refusal. New API answers OpenAI-shaped errors for
/// the account (tier, credits, token) and relays the research channel's own;
/// every non-2xx answer is refunded, so none of them cost a credit.
fn scopus_school_refusal(response: &ProviderResponse, body: Option<&Value>) -> Option<String> {
    let status = response.status;
    let message = body
        .and_then(|body| {
            body["error"]["message"]
                .as_str()
                .or_else(|| body["error"].as_str())
                .or_else(|| body["message"].as_str())
        })
        .unwrap_or_default()
        .chars()
        .take(240)
        .collect::<String>();
    let lower = message.to_ascii_lowercase();
    let out_of_credits = ["insufficient", "quota", "额度不足", "余额不足"]
        .iter()
        .any(|marker| lower.contains(marker));
    let no_channel = lower.contains("no available channel") || message.contains("无可用渠道");
    let explanation = match status {
        401 => "the SomniQ API key was rejected; sign in to SomniQ again".to_string(),
        402 | 403 if out_of_credits => {
            "the SomniQ account has no credits or balance left for Scopus search".to_string()
        }
        403 => format!(
            "this SomniQ API key may not use {SCOPUS_SCHOOL_MODEL}; Scopus needs a Go, Plus, Pro or 千研 membership"
        ),
        503 if no_channel => match no_channel_group(&message) {
            // A paying group without the channel is a gap in the server's
            // configuration, not the member's plan. Kept free of "api key" and
            // auth status codes so the run files it as a provider failure.
            Some(group) if SCOPUS_SCHOOL_GROUPS.contains(&group.as_str()) => format!(
                "the SomniQ server has not enabled the {SCOPUS_SCHOOL_MODEL} channel for the `{group}` membership group yet; this is a server configuration problem, not the account's membership, so upgrading will not help. Use other sources and report it to SomniQ support"
            ),
            _ => format!(
                "this SomniQ API key's group has no {SCOPUS_SCHOOL_MODEL} channel; Scopus needs a Go, Plus, Pro or 千研 membership"
            ),
        },
        429 => "the school's Scopus quota is busy; retry later".to_string(),
        _ => return None,
    };
    Some(if message.is_empty() {
        format!("Scopus school route HTTP {status}: {explanation}")
    } else {
        format!("Scopus school route HTTP {status}: {explanation} ({message})")
    })
}

fn search_scopus(
    client: &reqwest::blocking::Client,
    query: &str,
    limit: usize,
    time_window: Option<&ParsedTimeWindow>,
    sort_order: &str,
    initial_cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    let access = ScopusAccess {
        elsevier_url: SCOPUS_ELSEVIER_URL.to_string(),
        school_url: SCOPUS_SCHOOL_URL.to_string(),
        api_key: scopus_api_key().ok(),
        credential: &school_route_credential,
    };
    search_scopus_with(
        client,
        &access,
        query,
        limit,
        time_window,
        sort_order,
        initial_cursor,
        should_cancel,
    )
}

/// One page of Scopus results, whichever route answered it.
struct ScopusPage {
    papers: Vec<RemotePaper>,
    entries: usize,
    total: usize,
    next_cursor: Option<String>,
    /// The school reports this explicitly; Elsevier leaves it to the cursor.
    has_more: Option<bool>,
}

#[allow(clippy::too_many_arguments)]
fn search_scopus_with(
    client: &reqwest::blocking::Client,
    access: &ScopusAccess<'_>,
    query: &str,
    limit: usize,
    time_window: Option<&ParsedTimeWindow>,
    sort_order: &str,
    initial_cursor: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<AdapterSearchOutcome, String> {
    if contains_cjk(query) {
        return Err(
            "Scopus queries must use English academic terms; Chinese/CJK characters are not sent"
                .to_string(),
        );
    }
    let query = scopus_query_with_time_window(&scopus_query(query), time_window);
    let provider_sort = scopus_sort_parameter(sort_order);
    // With a key Elsevier goes first: on a subscribing campus it answers
    // directly. Without one the school route is the only way in.
    let mut route = if access.api_key.is_some() {
        ScopusRoute::Elsevier
    } else {
        ScopusRoute::School
    };
    let mut switched_to_school = false;
    // COMPLETE view includes abstracts but needs extra entitlement. When the
    // school route is not available either, fall back to the STANDARD view
    // (no abstracts) once and keep using it instead of failing the search.
    let mut view = "COMPLETE";
    let mut school_view: Option<String> = None;
    let mut papers = Vec::new();
    let mut fetched_entries = 0usize;
    let mut cursor = initial_cursor
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("*")
        .to_string();
    let mut hit_count = None;
    let mut raw_artifacts = Vec::new();
    let mut requests = Vec::new();
    let mut quotas = Vec::new();
    let mut warnings = Vec::new();
    let mut exhausted = false;
    // Each route caps its page size, so page through until we reach the
    // requested `limit` or exhaust the result set.
    loop {
        let count = limit.saturating_sub(papers.len()).min(route.page_max());
        if count == 0 {
            break;
        }
        // A large protocol is many requests; without this a stop would only
        // land at the source boundary. Checked after the natural exit so a
        // stop arriving as the last page lands cannot relabel a finished
        // source as interrupted.
        stop_before_next_page(should_cancel, "Scopus")?;
        let page_cursor = cursor.clone();
        let page = match route {
            ScopusRoute::Elsevier => {
                let api_key = access.api_key.clone().unwrap_or_default();
                let request = |view: &str| {
                    let mut params: Vec<(&str, String)> = vec![
                        ("query", query.clone()),
                        ("count", count.to_string()),
                        ("cursor", page_cursor.clone()),
                        ("view", view.to_string()),
                    ];
                    if let Some(provider_sort) = provider_sort {
                        params.push(("sort", provider_sort.to_string()));
                    }
                    client
                        .get(&access.elsevier_url)
                        .header("X-ELS-APIKey", api_key.clone())
                        .header("Accept", "application/json")
                        .query(&params)
                };
                let request_record = |view: &str| {
                    json!({
                        "method": "GET",
                        "url": access.elsevier_url,
                        "route": ScopusRoute::Elsevier.label(),
                        "query": {
                            "query": query,
                            "count": count,
                            "cursor": page_cursor,
                            "view": view,
                            "sortOrder": sort_order,
                            "providerSort": provider_sort,
                        },
                        "authentication": "SCOPUS_API_KEY (redacted)",
                    })
                };
                let mut response = send_provider_request("Scopus", || request(view))?;
                requests.push(request_record(view));
                quotas.push(response_quota(&response));
                raw_artifacts.push(provider_artifact(
                    "provider-response",
                    "json",
                    "application/json",
                    &response,
                ));
                if matches!(response.status, 401 | 403) {
                    // Off campus Elsevier refuses the key whatever the view,
                    // so the school route is preferred over a STANDARD retry
                    // that would be refused the same way on every page.
                    match (access.credential)() {
                        Ok(Some(_)) => {
                            warnings.push(format!(
                                "Elsevier refused SCOPUS_API_KEY (HTTP {}), as it does outside a subscribing network; the provider response is retained and the rest of this search uses the SomniQ school route.",
                                response.status
                            ));
                            route = ScopusRoute::School;
                            switched_to_school = true;
                            continue;
                        }
                        Ok(None) => {}
                        Err(error) => warnings.push(format!(
                            "Elsevier refused SCOPUS_API_KEY (HTTP {}) and the SomniQ school route has no usable account session: {error}",
                            response.status
                        )),
                    }
                }
                if matches!(response.status, 401 | 403) && view == "COMPLETE" {
                    warnings.push(
                        "Scopus COMPLETE was not permitted; the provider response is retained and this run continues with STANDARD metadata."
                            .to_string(),
                    );
                    view = "STANDARD";
                    response = send_provider_request("Scopus", || request(view))?;
                    let mut record = request_record(view);
                    record["fallbackFrom"] = json!("COMPLETE");
                    requests.push(record);
                    quotas.push(response_quota(&response));
                    raw_artifacts.push(provider_artifact(
                        "provider-response",
                        "json",
                        "application/json",
                        &response,
                    ));
                }
                require_success(&response, "Scopus")?;
                let body: Value =
                    serde_json::from_slice(&response.body).map_err(|e| e.to_string())?;
                let results = &body["search-results"];
                let entries = results["entry"].as_array().cloned().unwrap_or_default();
                ScopusPage {
                    // An empty result set arrives as one
                    // `{ "error": "Result set was empty" }` entry — filter_map
                    // drops it because it has no title.
                    papers: entries.iter().filter_map(scopus_entry_to_paper).collect(),
                    entries: entries.len(),
                    total: scopus_total_results(results),
                    next_cursor: results["cursor"]["@next"]
                        .as_str()
                        .or_else(|| results["cursor"]["next"].as_str())
                        .map(str::to_string),
                    has_more: None,
                }
            }
            ScopusRoute::School => {
                let credential = match (access.credential)() {
                    Ok(Some(credential)) => credential,
                    Ok(None) => return Err(SCOPUS_NO_ROUTE_MESSAGE.to_string()),
                    Err(error) => {
                        return Err(format!(
                            "Scopus school route needs a signed-in SomniQ account (or an Elsevier API key): {error}"
                        ))
                    }
                };
                let mut payload = json!({
                    "model": SCOPUS_SCHOOL_MODEL,
                    "query": query,
                    "view": "STANDARD",
                    "count": count,
                    "cursor": page_cursor,
                    // Abstract enrichment costs five credits a page instead of one.
                    "include_abstracts": false,
                });
                if let Some(provider_sort) = provider_sort {
                    payload["sort"] = json!(provider_sort);
                }
                let response = send_billed_provider_request("Scopus", || {
                    client
                        .post(&access.school_url)
                        .bearer_auth(credential.api_key.trim())
                        .header("Accept", "application/json")
                        .json(&payload)
                })?;
                let mut recorded_body = payload.clone();
                recorded_body["sortOrder"] = json!(sort_order);
                requests.push(json!({
                    "method": "POST",
                    "url": access.school_url,
                    "route": ScopusRoute::School.label(),
                    "body": recorded_body,
                    "authentication": "SomniQ API key (redacted)",
                }));
                raw_artifacts.push(provider_artifact(
                    "provider-response",
                    "json",
                    "application/json",
                    &response,
                ));
                let body: Option<Value> = serde_json::from_slice(&response.body).ok();
                quotas.push(json!({
                    "headers": response.headers,
                    "school": body.as_ref().and_then(|body| body.get("quota")).cloned(),
                }));
                if !(200..300).contains(&response.status) {
                    if let Some(refusal) = scopus_school_refusal(&response, body.as_ref()) {
                        return Err(refusal);
                    }
                }
                require_success(&response, "Scopus school route")?;
                let body = body.ok_or_else(|| {
                    "Scopus school route answered with a body that is not JSON".to_string()
                })?;
                let entries = body["entries"].as_array().ok_or_else(|| {
                    let detail = String::from_utf8_lossy(&response.body)
                        .chars()
                        .take(240)
                        .collect::<String>();
                    format!("Scopus school route answered without an `entries` list: {detail}")
                })?;
                if let Some(reported) = body["view"].as_str() {
                    school_view = Some(reported.to_string());
                }
                let pagination = &body["pagination"];
                ScopusPage {
                    papers: entries
                        .iter()
                        .filter_map(scopus_school_entry_to_paper)
                        .collect(),
                    entries: entries.len(),
                    total: scopus_json_count(&body["total_hits"]),
                    next_cursor: pagination["next_cursor"].as_str().map(str::to_string),
                    has_more: pagination["has_more"].as_bool(),
                }
            }
        };
        if page.total > 0 {
            hit_count = Some(page.total as u64);
        }
        let added = page.papers.len();
        papers.extend(page.papers);
        fetched_entries = fetched_entries.saturating_add(page.entries);
        let next_cursor = page
            .next_cursor
            .filter(|next| !next.is_empty() && next != &cursor);
        if let Some(next) = next_cursor.as_ref() {
            cursor = next.clone();
        }
        // Stop at the reported total (when known), a short page (no more rows),
        // a provider that says there is nothing more, or when a page yields
        // nothing usable.
        exhausted = (page.total > 0 && fetched_entries >= page.total)
            || page.entries < count
            || page.has_more == Some(false)
            || next_cursor.is_none();
        if exhausted || added == 0 {
            break;
        }
    }
    papers = dedupe_remote_ordered(papers);
    papers.truncate(limit);
    let unique = papers.len();
    let used_school = route == ScopusRoute::School;
    let reported_view = if used_school {
        school_view.unwrap_or_else(|| "STANDARD".to_string())
    } else {
        view.to_string()
    };
    let coverage_note = if switched_to_school {
        "Elsevier refused SCOPUS_API_KEY from this network, so the remaining pages came through the SomniQ school route (STANDARD metadata without abstracts; the same record from another source supplies its abstract)."
    } else if used_school {
        "Scopus metadata came through the SomniQ school route (STANDARD metadata without abstracts; the same record from another source supplies its abstract)."
    } else if view == "STANDARD" {
        "Scopus COMPLETE entitlement was unavailable; STANDARD fallback may omit abstract fields."
    } else {
        "Scopus COMPLETE metadata was requested; actual fields remain subject to provider entitlement and index coverage."
    };
    Ok(AdapterSearchOutcome {
        papers,
        variant_ranks: Vec::new(),
        request: json!({
            "provider": "scopus",
            "route": if switched_to_school { "elsevier_then_school" } else { route.label() },
            "requests": requests,
            "view": reported_view,
            "fallbackPolicy": if access.api_key.is_some() {
                "elsevier_COMPLETE_then_school_route_on_401_or_403_else_STANDARD"
            } else {
                "school_route"
            },
        }),
        raw_artifacts,
        hit_count,
        quota: Value::Array(quotas),
        warnings,
        coverage_note: Some(coverage_note.to_string()),
        coverage: runtime::SearchCoverage {
            total_hits: hit_count,
            fetched: u64::try_from(fetched_entries).unwrap_or(u64::MAX),
            unique: u64::try_from(unique).unwrap_or(u64::MAX),
            exhausted,
            next_cursor: (!exhausted).then_some(cursor),
            truncated_reason: (!exhausted).then(|| "protocol_max_results".to_string()),
        },
    })
}

fn scopus_sort_parameter(sort_order: &str) -> Option<&'static str> {
    sort_order
        .eq_ignore_ascii_case("publication_date_desc")
        .then_some("-coverDate")
}

fn scopus_query_with_time_window(query: &str, time_window: Option<&ParsedTimeWindow>) -> String {
    let Some(window) = time_window else {
        return query.to_string();
    };
    let mut clauses = vec![format!("({query})")];
    if let Some(from) = window.from_year() {
        clauses.push(format!("PUBYEAR > {}", from.saturating_sub(1)));
    }
    if let Some(until) = window.until_year() {
        clauses.push(format!("PUBYEAR < {}", until.saturating_add(1)));
    }
    clauses.join(" AND ")
}

/// Scopus reports the full match count in `opensearch:totalResults` (a JSON
/// string). Missing/unparseable means "unknown" — pagination then relies on
/// short-page detection instead.
fn scopus_total_results(results: &Value) -> usize {
    scopus_json_count(&results["opensearch:totalResults"])
}

/// A count that may arrive as a JSON number or a numeric string.
fn scopus_json_count(value: &Value) -> usize {
    match value {
        Value::String(value) => value.trim().parse().unwrap_or(0),
        value => usize::try_from(value.as_u64().unwrap_or(0)).unwrap_or(0),
    }
}

/// Maps one entry of the school route's own response format, which flattens
/// Elsevier's `dc:`/`prism:` fields into plain names.
fn scopus_school_entry_to_paper(entry: &Value) -> Option<RemotePaper> {
    let title = collapse_whitespace(entry["title"].as_str()?);
    if title.is_empty() {
        return None;
    }
    let text = |key: &str| {
        entry[key]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let scopus_id = text("scopus_id").map(str::to_string).or_else(|| {
        text("eid")
            .and_then(|eid| eid.rsplit('-').next())
            .map(str::to_string)
    });
    let doi = text("doi").map(str::to_lowercase);
    let authors = entry["authors"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(collapse_whitespace)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let cover_date = text("cover_date").unwrap_or("");
    let year = cover_date
        .get(0..4)
        .and_then(|year| year.parse().ok())
        .or_else(|| match &entry["year"] {
            Value::String(year) => year.trim().parse().ok(),
            year => year.as_u64().and_then(|year| u32::try_from(year).ok()),
        });
    let cited_by = match &entry["citedby_count"] {
        Value::String(value) => value.trim().parse().ok(),
        value => value.as_u64(),
    };
    let url = text("eid")
        .map(|eid| format!("https://www.scopus.com/record/display.uri?eid={eid}&origin=inward"))
        .or_else(|| doi.as_ref().map(|doi| format!("https://doi.org/{doi}")));
    let id = scopus_id
        .map(|id| format!("scopus:{id}"))
        .or_else(|| doi.as_ref().map(|doi| format!("doi:{doi}")))
        .unwrap_or_else(|| format!("title:{}", normalized_title(&title)));
    Some(RemotePaper {
        id,
        title,
        authors,
        year,
        venue: collapse_whitespace(text("publication_name").unwrap_or("")),
        doi,
        arxiv_id: None,
        summary: strip_jats(text("abstract").unwrap_or("")),
        url,
        pdf_url: None,
        source: "Scopus".to_string(),
        published: (!cover_date.is_empty()).then(|| cover_date.to_string()),
        cited_by,
    })
}

fn scopus_entry_to_paper(entry: &Value) -> Option<RemotePaper> {
    let title = collapse_whitespace(entry["dc:title"].as_str()?);
    if title.is_empty() {
        return None;
    }
    let scopus_id = entry["dc:identifier"]
        .as_str()
        .and_then(|raw| raw.rsplit(':').next())
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let doi = entry["prism:doi"]
        .as_str()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty());
    let mut authors: Vec<String> = entry["author"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|author| {
                    author["authname"]
                        .as_str()
                        .or_else(|| author["ce:indexed-name"].as_str())
                })
                .map(collapse_whitespace)
                .filter(|name| !name.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if authors.is_empty() {
        if let Some(creator) = entry["dc:creator"].as_str() {
            let creator = collapse_whitespace(creator);
            if !creator.is_empty() {
                authors.push(creator);
            }
        }
    }
    let cover_date = entry["prism:coverDate"].as_str().unwrap_or("").trim();
    let year = cover_date.get(0..4).and_then(|year| year.parse().ok());
    let cited_by = match &entry["citedby-count"] {
        Value::String(value) => value.trim().parse().ok(),
        value => value.as_u64(),
    };
    let url = entry["link"]
        .as_array()
        .and_then(|links| {
            links
                .iter()
                .find(|link| link["@ref"].as_str() == Some("scopus"))
                .and_then(|link| link["@href"].as_str())
                .map(str::to_string)
        })
        .or_else(|| doi.as_ref().map(|doi| format!("https://doi.org/{doi}")));
    let id = scopus_id
        .map(|id| format!("scopus:{id}"))
        .or_else(|| doi.as_ref().map(|doi| format!("doi:{doi}")))
        .unwrap_or_else(|| format!("title:{}", normalized_title(&title)));
    Some(RemotePaper {
        id,
        title,
        authors,
        year,
        venue: collapse_whitespace(entry["prism:publicationName"].as_str().unwrap_or("")),
        doi,
        arxiv_id: None,
        summary: strip_jats(entry["dc:description"].as_str().unwrap_or("")),
        url,
        // Scopus does not expose direct PDF links through the search API.
        pdf_url: None,
        source: "Scopus".to_string(),
        published: (!cover_date.is_empty()).then(|| cover_date.to_string()),
        cited_by,
    })
}

fn dedupe(papers: Vec<RemotePaper>) -> Vec<RemotePaper> {
    dedupe_remote_ordered(papers)
}

fn dedupe_remote_ordered(papers: Vec<RemotePaper>) -> Vec<RemotePaper> {
    let mut result: Vec<RemotePaper> = Vec::with_capacity(papers.len());
    let mut positions = BTreeMap::<String, usize>::new();
    for paper in papers {
        let key = remote_paper_identity_key(&paper);
        if let Some(index) = positions.get(&key).copied() {
            merge_remote(&mut result[index], paper);
        } else {
            positions.insert(key, result.len());
            result.push(paper);
        }
    }
    result
}

fn merge_remote(existing: &mut RemotePaper, incoming: RemotePaper) {
    if existing.doi.is_none() {
        existing.doi = incoming.doi;
    }
    if existing.arxiv_id.is_none() {
        existing.arxiv_id = incoming.arxiv_id;
    }
    if existing.pdf_url.is_none() {
        existing.pdf_url = incoming.pdf_url;
    }
    if existing.url.is_none() {
        existing.url = incoming.url;
    }
    if existing.year.is_none() {
        existing.year = incoming.year;
    }
    if existing.cited_by.is_none() {
        existing.cited_by = incoming.cited_by;
    }
    if existing.summary.is_empty() {
        existing.summary = incoming.summary;
    }
    if (existing.venue.is_empty() || existing.venue == "arXiv") && !incoming.venue.is_empty() {
        existing.venue = incoming.venue;
    }
    if !existing.source.contains(&incoming.source) {
        existing.source = format!("{} + {}", existing.source, incoming.source);
    }
}

// ── PDF download ────────────────────────────────────────────────────────────

pub fn download_pdf_at(
    base: &Path,
    url: &str,
    file_name: &str,
    paper_id: Option<&str>,
) -> Result<Value, String> {
    download_pdf_at_with_cancel(base, url, file_name, paper_id, &|| false)
}

pub fn download_pdf_at_with_cancel(
    base: &Path,
    url: &str,
    file_name: &str,
    paper_id: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Value, String> {
    if should_cancel() {
        return Err("interrupted by user".to_string());
    }
    let safe_name = sanitize_file_name(file_name)?;
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("PDF URL must be http(s)".to_string());
    }
    let dir = crate::layout::papers_dir_at(base);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(&safe_name);
    if path.exists() {
        return Err(format!(
            "refusing to overwrite existing PDF: {}",
            path.display()
        ));
    }

    let client = reqwest::blocking::Client::builder()
        .cookie_store(true)
        .user_agent(USER_AGENT)
        .connect_timeout(PDF_DOWNLOAD_IDLE_TIMEOUT)
        .timeout(PDF_DOWNLOAD_IDLE_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let mut response = download_pdf_response(&client, url)?;
    if should_cancel() {
        return Err("interrupted by user".to_string());
    }
    if let Some(length) = response.content_length() {
        if length > MAX_PDF_BYTES {
            return Err(format!("PDF is too large ({length} bytes)"));
        }
    }

    let tmp = dir.join(format!("{safe_name}.part-{}", epoch_millis()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|error| error.to_string())?;
    let started = Instant::now();
    let mut bytes = 0_u64;
    let mut signature = Vec::with_capacity(4);
    let mut chunk = [0_u8; PDF_DOWNLOAD_CHUNK_BYTES];
    let download_result = (|| -> Result<(), String> {
        loop {
            if should_cancel() {
                return Err("interrupted by user".to_string());
            }
            if started.elapsed() >= PDF_DOWNLOAD_TOTAL_TIMEOUT {
                return Err(format!(
                    "PDF download timed out after {} seconds",
                    PDF_DOWNLOAD_TOTAL_TIMEOUT.as_secs()
                ));
            }
            let read = response
                .read(&mut chunk)
                .map_err(|error| error.to_string())?;
            if read == 0 {
                break;
            }
            if should_cancel() {
                return Err("interrupted by user".to_string());
            }
            bytes += read as u64;
            if bytes > MAX_PDF_BYTES {
                return Err(format!("PDF is too large ({bytes} bytes)"));
            }
            if signature.len() < 4 {
                let needed = 4 - signature.len();
                signature.extend_from_slice(&chunk[..read.min(needed)]);
            }
            file.write_all(&chunk[..read])
                .map_err(|error| error.to_string())?;
        }
        if !signature.starts_with(b"%PDF") {
            return Err(
                "the URL did not return a PDF (the publisher may not expose a direct link)"
                    .to_string(),
            );
        }
        file.flush().map_err(|error| error.to_string())?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = download_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "failed to move PDF into place without overwrite: {error}"
        ));
    }

    let relative_path = format!(
        "{}/{PAPERS_DIR}/{safe_name}",
        crate::layout::PROJECT_DATA_DIR
    );
    if let Some(paper_id) = paper_id {
        mark_pdf_downloaded(base, paper_id, &relative_path, bytes as usize)?;
    }
    Ok(json!({
        "path": path.to_string_lossy(),
        "relativePath": relative_path,
        "bytes": bytes,
    }))
}

/// Download a PDF, and when the publisher refuses, try the open-access copy of
/// the same work once.
///
/// A refusal is not the end of the road, but it is also not a reason to keep
/// hammering the same link: the retrieval guard only allows one retry, and
/// spending it on the identical request wastes it. The fallback runs only when
/// the open copy is a genuinely different target — an OA record that points
/// back at the URL that was just refused buys nothing — and every terminal
/// message says what is still available instead of implying a retry.
pub fn download_pdf_with_open_access_fallback(
    base: &Path,
    url: &str,
    file_name: &str,
    paper_id: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let direct = match download_pdf_at_with_cancel(base, url, file_name, paper_id, should_cancel) {
        Ok(result) => return Ok(result),
        Err(error) => error,
    };
    if should_cancel() || downloaded_pdf_exists(base, file_name) {
        return Err(direct);
    }
    let Some(doi) = download_doi_hint(base, paper_id) else {
        return Err(direct);
    };
    let Some(open_access_url) = open_access_pdf_url_for_doi(&doi) else {
        return Err(format!(
            "{direct}\nOpen-access fallback: OpenAlex lists no open PDF for {doi}. Use the abstract-level record as evidence instead of downloading this paper."
        ));
    };
    if download_url_key(&open_access_url) == download_url_key(url) {
        return Err(format!(
            "{direct}\nOpen-access fallback: the only open copy OpenAlex lists for {doi} is the URL that was just refused. Download it through a real browser session, or use the abstract-level record as evidence."
        ));
    }
    match download_pdf_at_with_cancel(base, &open_access_url, file_name, paper_id, should_cancel) {
        Ok(mut result) => {
            if let Some(object) = result.as_object_mut() {
                object.insert("source".to_string(), json!("open_access_fallback"));
                object.insert("requestedUrl".to_string(), json!(url));
                object.insert("downloadedUrl".to_string(), json!(open_access_url));
            }
            Ok(result)
        }
        Err(fallback) => Err(format!(
            "{direct}\nOpen-access fallback ({open_access_url}) also failed: {fallback}"
        )),
    }
}

fn downloaded_pdf_exists(base: &Path, file_name: &str) -> bool {
    sanitize_file_name(file_name)
        .is_ok_and(|safe_name| crate::layout::papers_dir_at(base).join(safe_name).exists())
}

/// The DOI this download is about, from the tool input or the library record it
/// names. Without one there is nothing to resolve an open copy against.
fn download_doi_hint(base: &Path, paper_id: Option<&str>) -> Option<String> {
    let paper_id = paper_id.map(str::trim).filter(|id| !id.is_empty())?;
    if let Some(doi) = normalized_doi(paper_id) {
        return Some(doi);
    }
    let library = library_load_at(base).ok()?;
    let paper = library["papers"]
        .as_array()?
        .iter()
        .find(|paper| paper["id"].as_str() == Some(paper_id))?;
    normalized_doi(record_str(paper, "doi"))
}

fn normalized_doi(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value
        .strip_prefix("doi:")
        .or_else(|| value.strip_prefix("DOI:"))
        .unwrap_or(value);
    let value = value
        .strip_prefix("https://doi.org/")
        .or_else(|| value.strip_prefix("http://doi.org/"))
        .unwrap_or(value)
        .trim();
    value.starts_with("10.").then(|| value.to_string())
}

/// The best open-access PDF `OpenAlex` knows for a DOI.
pub fn open_access_pdf_url_for_doi(doi: &str) -> Option<String> {
    let client = http_client().ok()?;
    let mut request = client
        .get(openalex_gateway_url(&format!("works/doi:{doi}")).ok()?)
        .query(&[("select", "best_oa_location,primary_location,open_access")]);
    if let Some(mailto) = std::env::var("OPENALEX_MAILTO")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        request = request.query(&[("mailto", mailto)]);
    }
    let work: Value = request.send().ok()?.error_for_status().ok()?.json().ok()?;
    for location in [
        &work["best_oa_location"]["pdf_url"],
        &work["primary_location"]["pdf_url"],
        &work["open_access"]["oa_url"],
    ] {
        let Some(url) = location.as_str().map(str::trim) else {
            continue;
        };
        if url.starts_with("https://") || url.starts_with("http://") {
            return Some(url.to_string());
        }
    }
    None
}

/// Compare download targets without the version stamps and fragments that make
/// the same publisher link look like two.
fn download_url_key(url: &str) -> String {
    reqwest::Url::parse(url).map_or_else(
        |_| url.trim().trim_end_matches('/').to_string(),
        |mut parsed| {
            parsed.set_query(None);
            parsed.set_fragment(None);
            parsed.to_string().trim_end_matches('/').to_string()
        },
    )
}

pub fn validate_pdf_file(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_PDF_BYTES {
        return Err(format!("PDF is too large ({} bytes)", bytes.len()));
    }
    if !bytes.starts_with(b"%PDF") {
        return Err(format!("{} is not a valid PDF", path.display()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Downloaded-PDF identity
//
// `validate_pdf_file` proves the bytes are a PDF, not that they are the paper
// the caller asked for. A landing page can link the wrong file and a mirror can
// serve another work; before this check both were filed under the requested
// paper and reported as success (computer-use R0 baseline, C7-MISMATCH).
//
// The ladder, first rule that applies wins:
//
// 1. An expected DOI appears in the PDF metadata or front text -> verified.
// 2. An expected (or landing-page) title matches the front text or the
//    metadata title -> verified.
// 3. The PDF declares DOIs and none of them is expected -> mismatch.
// 4. The front text is readable in a trusted title's script yet shares under
//    half of that title's significant words -> mismatch.
// 5. Nothing was expected -> unchecked. Otherwise -> unverified: kept, and the
//    verdict says so, because a scanned or CID-font PDF is not evidence of a
//    wrong paper.
//
// Landing-page titles only ever confirm (rule 2): a heuristic page title must
// not be able to reject a correct PDF. The browser worker runs the same ladder
// before it saves anything (`judgeIdentity` in
// `desktop/src-tauri/resources/literature_playwright_download.cjs`); keep the
// two in step.
// ---------------------------------------------------------------------------

/// Characters of first-page text the identity check reads.
pub const PDF_IDENTITY_FRONT_TEXT_CHARS: usize = 8_000;

/// What a downloaded PDF is expected to be.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpectedPaperIdentity {
    /// Normalised DOIs from the caller, the library record or the landing page.
    #[serde(default)]
    pub dois: Vec<String>,
    /// Bibliographic titles from the caller or the library record. Trusted:
    /// readable text that does not mention one of these is a mismatch.
    #[serde(default)]
    pub titles: Vec<String>,
    /// Titles scraped from the landing page. They can confirm, never reject.
    #[serde(default)]
    pub page_titles: Vec<String>,
}

impl ExpectedPaperIdentity {
    pub fn add_doi(&mut self, raw: &str) {
        if let Some(doi) = normalize_doi(raw) {
            if !self.dois.contains(&doi) {
                self.dois.push(doi);
            }
        }
    }

    pub fn add_title(&mut self, raw: &str) {
        push_identity_title(&mut self.titles, raw);
    }

    pub fn add_page_title(&mut self, raw: &str) {
        push_identity_title(&mut self.page_titles, raw);
    }

    pub fn merge(&mut self, other: &ExpectedPaperIdentity) {
        for doi in &other.dois {
            self.add_doi(doi);
        }
        for title in &other.titles {
            self.add_title(title);
        }
        for title in &other.page_titles {
            self.add_page_title(title);
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dois.is_empty() && self.titles.is_empty() && self.page_titles.is_empty()
    }
}

fn push_identity_title(titles: &mut Vec<String>, raw: &str) {
    let title = collapse_whitespace(raw);
    if title.is_empty()
        || titles
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&title))
    {
        return;
    }
    titles.push(title);
}

/// What the PDF itself says it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfIdentityEvidence {
    /// DOIs from the document information dictionary and XMP metadata.
    pub metadata_dois: Vec<String>,
    /// `/Title` and `dc:title` values.
    pub metadata_titles: Vec<String>,
    /// Text of the first page or two, in reading order as far as it is known.
    pub front_text: String,
}

/// Ordered by strength, so the stronger of two verdicts is the larger one.
/// `Mismatch` is never combined: it rejects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PdfIdentityStatus {
    Mismatch,
    Unchecked,
    Unverified,
    Verified,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfIdentityVerdict {
    pub status: PdfIdentityStatus,
    /// `doi` or `title` when verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_by: Option<String>,
    /// DOIs the PDF declares (metadata and front text).
    #[serde(default)]
    pub found_dois: Vec<String>,
    #[serde(default)]
    pub reason: String,
}

/// Lower-cased bare DOI (`10.<registrant>/<suffix>`) from a DOI, `doi:` form
/// or doi.org URL; `None` when `raw` is not one.
#[must_use]
pub fn normalize_doi(raw: &str) -> Option<String> {
    let mut value = raw.trim().to_lowercase();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi.org/",
        "dx.doi.org/",
        "doi:",
        "doi ",
    ] {
        if let Some(rest) = value.strip_prefix(prefix) {
            value = rest.trim_start().to_string();
            break;
        }
    }
    let value = value.replace("%2f", "/");
    extract_dois(&value)
        .into_iter()
        .next()
        .filter(|doi| value.starts_with(doi.as_str()))
}

/// Every DOI in `text`, lower-cased, trailing punctuation trimmed, in order of
/// first appearance.
#[must_use]
pub fn extract_dois(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    let mut found: Vec<String> = Vec::new();
    let mut from = 0;
    while let Some(offset) = lower[from..].find("10.") {
        let start = from + offset;
        from = start + 3;
        if start > 0 && bytes[start - 1].is_ascii_digit() {
            continue;
        }
        let mut end = start + 3;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        let registrant = lower[start + 3..end].split('.').next().map_or(0, str::len);
        if !(4..=9).contains(&registrant) || end >= bytes.len() || bytes[end] != b'/' {
            continue;
        }
        let suffix_start = end + 1;
        end = suffix_start;
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || b"-._;()/:+".contains(&bytes[end]))
        {
            end += 1;
        }
        let doi = trim_doi_tail(&lower[start..end]);
        if doi.len() > suffix_start - start && !found.iter().any(|known| known == doi) {
            found.push(doi.to_string());
        }
        from = end.max(from);
    }
    found
}

fn trim_doi_tail(doi: &str) -> &str {
    let mut doi = doi;
    loop {
        let trimmed = doi.trim_end_matches(['.', ',', ';', ':', '/']);
        let trimmed = if trimmed.ends_with(')')
            && trimmed.matches('(').count() < trimmed.matches(')').count()
        {
            &trimmed[..trimmed.len() - 1]
        } else {
            trimmed
        };
        if trimmed.len() == doi.len() {
            return doi;
        }
        doi = trimmed;
    }
}

/// `doi` occurs in `squeezed` (lower-cased, whitespace removed) and is not just
/// the prefix of a longer number. Removing whitespace lets a DOI broken across
/// lines still count; text glued after it ("…0001Page 1") still counts too.
fn doi_appears_in(doi: &str, squeezed: &str) -> bool {
    let mut from = 0;
    while let Some(offset) = squeezed[from..].find(doi) {
        let end = from + offset + doi.len();
        if !squeezed[end..].starts_with(|c: char| c.is_ascii_digit()) {
            return true;
        }
        // DOIs start with the ASCII "1", so the next byte is a char boundary.
        from += offset + 1;
    }
    false
}

const IDENTITY_STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "into", "via", "using", "based", "toward", "towards",
    "its", "are", "our", "their", "this", "that", "than", "not", "but", "all", "can", "how",
    "what", "why", "when", "does", "between", "under", "over", "through", "about", "among",
    "within", "without",
];

const IDENTITY_FUNCTION_WORDS: &[&str] = &[
    "the", "and", "of", "in", "to", "for", "with", "is", "are", "we", "this", "that", "on", "by",
    "an", "as",
];

const IDENTITY_LATIN_FOLDS: &[(&str, char)] = &[
    ("àáâãäåāăą", 'a'),
    ("çćĉċč", 'c'),
    ("ďđ", 'd'),
    ("èéêëēĕėęě", 'e'),
    ("ĝğġģ", 'g'),
    ("ĥħ", 'h'),
    ("ìíîïĩīĭįı", 'i'),
    ("ĵ", 'j'),
    ("ķ", 'k'),
    ("ĺļľŀł", 'l'),
    ("ñńņň", 'n'),
    ("òóôõöøōŏő", 'o'),
    ("ŕŗř", 'r'),
    ("śŝşš", 's'),
    ("ţťŧ", 't'),
    ("ùúûüũūŭůűų", 'u'),
    ("ŵ", 'w'),
    ("ýÿŷ", 'y'),
    ("źżž", 'z'),
];

/// Lower-case, fold Latin accents and ligatures, and drop the stand-alone
/// accents PDF text extraction leaves behind ("Schro¨dinger").
fn fold_for_identity(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            '\u{0300}'..='\u{036F}'
            | '\u{00A8}'
            | '\u{00AF}'
            | '\u{00B4}'
            | '\u{00B8}'
            | '\u{02C6}'
            | '\u{02C7}'
            | '\u{02D8}'..='\u{02DD}' => {}
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            c if c.is_ascii() => out.push(c),
            c => out.push(
                IDENTITY_LATIN_FOLDS
                    .iter()
                    .find(|(accented, _)| accented.contains(c))
                    .map_or(c, |(_, base)| *base),
            ),
        }
    }
    out
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{AC00}'..='\u{D7AF}'
    )
}

/// Latin/digit words and CJK character bigrams (CJK has no spaces to split on).
fn identity_tokens(folded: &str) -> Vec<String> {
    fn flush_cjk(run: &mut Vec<char>, tokens: &mut Vec<String>) {
        if run.len() == 1 {
            tokens.push(run[0].to_string());
        }
        for pair in run.windows(2) {
            tokens.push(pair.iter().collect());
        }
        run.clear();
    }
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut cjk = Vec::new();
    for c in folded.chars() {
        if is_cjk_char(c) {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            cjk.push(c);
        } else if c.is_alphanumeric() {
            flush_cjk(&mut cjk, &mut tokens);
            word.push(c);
        } else {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            flush_cjk(&mut cjk, &mut tokens);
        }
    }
    if !word.is_empty() {
        tokens.push(word);
    }
    flush_cjk(&mut cjk, &mut tokens);
    tokens
}

fn is_significant_identity_token(token: &str) -> bool {
    token.chars().any(is_cjk_char)
        || (token.chars().count() >= 3 && !IDENTITY_STOPWORDS.contains(&token))
}

struct IdentityHaystack {
    tokens: BTreeSet<String>,
    squashed: String,
}

impl IdentityHaystack {
    fn new(text: &str) -> Self {
        let folded = fold_for_identity(text);
        Self {
            tokens: identity_tokens(&folded).into_iter().collect(),
            squashed: folded.chars().filter(|c| c.is_alphanumeric()).collect(),
        }
    }
}

struct TitleOverlap {
    /// The whole title, punctuation and spacing ignored, is in the text.
    contained: bool,
    significant: usize,
    fraction: f64,
    cjk: bool,
}

fn title_overlap(title: &str, haystack: &IdentityHaystack) -> TitleOverlap {
    let folded = fold_for_identity(title);
    let squashed: String = folded.chars().filter(|c| c.is_alphanumeric()).collect();
    let cjk_chars = squashed.chars().filter(|c| is_cjk_char(*c)).count();
    let cjk = cjk_chars * 2 > squashed.chars().count();
    let long_enough = squashed.chars().count() >= if cjk_chars > 0 { 6 } else { 12 };
    let mut significant: Vec<String> = identity_tokens(&folded)
        .into_iter()
        .filter(|token| is_significant_identity_token(token))
        .collect();
    significant.sort();
    significant.dedup();
    let present = significant
        .iter()
        .filter(|token| haystack.tokens.contains(*token))
        .count();
    TitleOverlap {
        contained: long_enough && haystack.squashed.contains(&squashed),
        significant: significant.len(),
        fraction: if significant.is_empty() {
            0.0
        } else {
            // A title has a handful of words; neither count nears 2^52.
            f64::from(u32::try_from(present).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(significant.len()).unwrap_or(u32::MAX))
        },
        cjk,
    }
}

fn title_confirms(overlap: &TitleOverlap) -> bool {
    overlap.contained || (overlap.significant >= 3 && overlap.fraction >= 0.8)
}

/// (Latin text readable, CJK text readable). Garbage from CID fonts without a
/// Unicode map has neither English function words nor CJK characters.
fn identity_text_readable(front_text: &str) -> (bool, bool) {
    let folded = fold_for_identity(front_text);
    let tokens = identity_tokens(&folded);
    let function_words = tokens
        .iter()
        .filter(|token| IDENTITY_FUNCTION_WORDS.contains(&token.as_str()))
        .count();
    let words = tokens
        .iter()
        .filter(|token| token.chars().count() >= 3 && token.chars().all(char::is_alphabetic))
        .count();
    let cjk = folded.chars().filter(|c| is_cjk_char(*c)).count();
    (function_words >= 8 && words >= 40, cjk >= 80)
}

/// Run the identity ladder (see the section comment above).
#[must_use]
#[allow(clippy::too_many_lines)] // one rule per block, in ladder order
pub fn judge_pdf_identity(
    expected: &ExpectedPaperIdentity,
    evidence: &PdfIdentityEvidence,
) -> PdfIdentityVerdict {
    let front: String = evidence
        .front_text
        .chars()
        .take(PDF_IDENTITY_FRONT_TEXT_CHARS)
        .collect();
    let mut found_dois: Vec<String> = Vec::new();
    for doi in evidence
        .metadata_dois
        .iter()
        .flat_map(|value| extract_dois(value))
        .chain(extract_dois(&front))
    {
        if !found_dois.contains(&doi) {
            found_dois.push(doi);
        }
    }
    let verdict =
        |status, matched_by: Option<&str>, reason: String, found: &[String]| PdfIdentityVerdict {
            status,
            matched_by: matched_by.map(str::to_string),
            found_dois: found.to_vec(),
            reason,
        };
    if expected.is_empty() {
        return verdict(
            PdfIdentityStatus::Unchecked,
            None,
            "no expected DOI or title was given".to_string(),
            &found_dois,
        );
    }

    let squeezed: String = format!(
        "{front}\n{}\n{}",
        evidence.metadata_dois.join("\n"),
        evidence.metadata_titles.join("\n")
    )
    .to_lowercase()
    .chars()
    .filter(|c| !c.is_whitespace())
    .collect();
    if let Some(doi) = expected
        .dois
        .iter()
        .find(|doi| doi_appears_in(doi, &squeezed))
    {
        return verdict(
            PdfIdentityStatus::Verified,
            Some("doi"),
            format!("the PDF carries DOI {doi}"),
            &found_dois,
        );
    }

    let haystack =
        IdentityHaystack::new(&format!("{front}\n{}", evidence.metadata_titles.join("\n")));
    if let Some(title) = expected
        .titles
        .iter()
        .chain(&expected.page_titles)
        .find(|title| title_confirms(&title_overlap(title, &haystack)))
    {
        return verdict(
            PdfIdentityStatus::Verified,
            Some("title"),
            format!("the PDF's first page carries the title \u{201c}{title}\u{201d}"),
            &found_dois,
        );
    }

    if !expected.dois.is_empty() && !found_dois.is_empty() {
        let shown = found_dois.iter().take(3).cloned().collect::<Vec<_>>();
        return verdict(
            PdfIdentityStatus::Mismatch,
            None,
            format!(
                "the PDF declares DOI {} but {} was expected, and its first page does not carry the expected title",
                shown.join(", "),
                expected.dois.join(" or ")
            ),
            &found_dois,
        );
    }

    let (latin_readable, cjk_readable) = identity_text_readable(&front);
    for title in &expected.titles {
        let overlap = title_overlap(title, &haystack);
        let readable = if overlap.cjk {
            cjk_readable
        } else {
            latin_readable
        };
        if readable && overlap.significant >= 3 && overlap.fraction < 0.5 {
            return verdict(
                PdfIdentityStatus::Mismatch,
                None,
                format!(
                    "the PDF's first page does not carry the expected title \u{201c}{title}\u{201d} (only {:.0}% of its words appear) and has no expected DOI",
                    overlap.fraction * 100.0
                ),
                &found_dois,
            );
        }
    }

    verdict(
        PdfIdentityStatus::Unverified,
        None,
        if latin_readable || cjk_readable {
            "the PDF text neither confirms nor contradicts the expected DOI or title".to_string()
        } else {
            "the PDF has no readable text or metadata naming the paper".to_string()
        },
        &found_dois,
    )
}

/// The identity gate before a downloaded PDF enters the library: `Err` on a
/// mismatch, with a message the caller can show as is.
pub fn validate_pdf_identity(
    expected: &ExpectedPaperIdentity,
    evidence: &PdfIdentityEvidence,
) -> Result<PdfIdentityVerdict, String> {
    let verdict = judge_pdf_identity(expected, evidence);
    if verdict.status == PdfIdentityStatus::Mismatch {
        return Err(pdf_identity_mismatch_message(&verdict.reason));
    }
    Ok(verdict)
}

#[must_use]
pub fn pdf_identity_mismatch_message(reason: &str) -> String {
    format!(
        "identity_mismatch: the downloaded PDF is not the requested paper: {reason}. It was discarded and not added to the library. Resolve the paper's landing page again, or ask the user for the right file; do not retry the same link."
    )
}

/// DOI and title of a library paper, for checking a PDF downloaded for it.
pub fn library_paper_identity_at(
    base: &Path,
    paper_id: &str,
) -> Result<ExpectedPaperIdentity, String> {
    let library = library_load_at(base)?;
    let mut identity = ExpectedPaperIdentity::default();
    if let Some(doi) = paper_id.strip_prefix("doi:") {
        identity.add_doi(doi);
    }
    if let Some(paper) = library["papers"].as_array().and_then(|papers| {
        papers
            .iter()
            .find(|paper| paper["id"].as_str() == Some(paper_id))
    }) {
        if let Some(doi) = paper["doi"].as_str() {
            identity.add_doi(doi);
        }
        if let Some(title) = paper["title"].as_str() {
            identity.add_title(title);
        }
    }
    Ok(identity)
}

pub fn mark_pdf_downloaded_at(
    base: &Path,
    paper_id: &str,
    file_name: &str,
    bytes: usize,
) -> Result<(), String> {
    let safe_name = sanitize_file_name(file_name)?;
    let relative_path = format!(
        "{}/{PAPERS_DIR}/{safe_name}",
        crate::layout::PROJECT_DATA_DIR
    );
    mark_pdf_downloaded(base, paper_id, &relative_path, bytes)
}

pub fn download_best_pdf_for_paper_at(base: &Path, paper: &RemotePaper) -> Result<Value, String> {
    let file_name = preferred_pdf_file_name(paper);
    let mut errors = Vec::new();
    if let Some(pdf_url) = paper.pdf_url.as_deref() {
        match download_pdf_at(base, pdf_url, &file_name, Some(&paper.id)) {
            Ok(result) => return Ok(result),
            Err(error) => errors.push(format!("direct PDF: {error}")),
        }
    }

    match publisher_pdf_url(paper) {
        Ok(Some(url)) => match download_pdf_at(base, &url, &file_name, Some(&paper.id)) {
            Ok(result) => Ok(result),
            Err(error) => {
                errors.push(format!("publisher route: {error}"));
                Err(errors.join("; "))
            }
        },
        Ok(None) => {
            errors.push("no IEEE/ScienceDirect PDF route found".to_string());
            Err(errors.join("; "))
        }
        Err(error) => {
            errors.push(error);
            Err(errors.join("; "))
        }
    }
}

pub fn browser_download_task_for_paper(paper: &RemotePaper) -> Result<Option<Value>, String> {
    Ok(publisher_browser_route(paper)?
        .map(|route| browser_download_task_value(&route, &paper.title, paper.doi.as_deref())))
}

/// One task shape for every browser route, so a bare URL and a full paper
/// record cannot drift into supporting different publishers.
fn browser_download_task_value(
    route: &PublisherBrowserRoute,
    title: &str,
    doi: Option<&str>,
) -> Value {
    let (publisher, page_url, pdf_url, extractor, notes) = match route {
        PublisherBrowserRoute::Ieee { arnumber, page_url } => (
            "IEEE",
            page_url.clone(),
            format!("https://ieeexplore.ieee.org/stampPDF/getPDF.jsp?tp=&arnumber={arnumber}&ref="),
            "",
            "Use a real browser session; direct HTTP may return 502.",
        ),
        PublisherBrowserRoute::ScienceDirect { page_url } => (
            "Elsevier/ScienceDirect",
            page_url.clone(),
            String::new(),
            "sciencedirect_viewpdf",
            "Open the article page in a real browser and extract the ViewPDF/pdfft href.",
        ),
        PublisherBrowserRoute::Mdpi { page_url, pdf_url } => (
            "MDPI",
            page_url.clone(),
            pdf_url.clone(),
            "",
            "Open the article page before downloading: MDPI rejects many direct HTTP PDF requests.",
        ),
    };
    // `title` and `doi` are what the browser download verifies the PDF
    // against, so they must be bibliographic facts or empty, never a guess.
    json!({
        "title": title,
        "doi": doi.unwrap_or_default(),
        "publisher": publisher,
        "page_url": page_url,
        "pdf_url": pdf_url,
        "extractor": extractor,
        "notes": notes,
    })
}

enum PublisherBrowserRoute {
    Ieee { arnumber: String, page_url: String },
    ScienceDirect { page_url: String },
    Mdpi { page_url: String, pdf_url: String },
}

fn publisher_browser_route(paper: &RemotePaper) -> Result<Option<PublisherBrowserRoute>, String> {
    let candidates = publisher_route_candidates(paper)?;
    for candidate in candidates {
        if let Some(arnumber) = parse_ieee_arnumber(&candidate) {
            return Ok(Some(PublisherBrowserRoute::Ieee {
                page_url: format!("https://ieeexplore.ieee.org/document/{arnumber}/"),
                arnumber,
            }));
        }
        if let Some(candidate) = sciencedirect_article_page_url(&candidate) {
            return Ok(Some(PublisherBrowserRoute::ScienceDirect {
                page_url: candidate,
            }));
        }
        if let Some(page_url) = mdpi_article_page_url(&candidate) {
            let pdf_url = format!("{page_url}/pdf");
            return Ok(Some(PublisherBrowserRoute::Mdpi { page_url, pdf_url }));
        }
    }
    Ok(None)
}

/// Browser route for a bare download URL, with no metadata and no network
/// lookups.
///
/// Deliberately host-gated, unlike [`publisher_browser_route`]: that one starts
/// from Crossref/DOI-resolved candidates for a known paper, so a loose match is
/// safe there. Here the only input is whatever URL the caller was handed, and
/// `parse_ieee_arnumber` alone would route any link ending in digits — an arXiv
/// PDF included — to IEEE.
fn publisher_browser_route_for_url(url: &str) -> Option<PublisherBrowserRoute> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host == "ieeexplore.ieee.org" || host.ends_with(".ieeexplore.ieee.org") {
        let arnumber = parse_ieee_arnumber(url)?;
        return Some(PublisherBrowserRoute::Ieee {
            page_url: format!("https://ieeexplore.ieee.org/document/{arnumber}/"),
            arnumber,
        });
    }
    if host == "sciencedirect.com"
        || host.ends_with(".sciencedirect.com")
        || host == "elsevier.com"
        || host.ends_with(".elsevier.com")
    {
        return sciencedirect_article_page_url(url)
            .map(|page_url| PublisherBrowserRoute::ScienceDirect { page_url });
    }
    mdpi_article_page_url(url).map(|page_url| PublisherBrowserRoute::Mdpi {
        pdf_url: format!("{page_url}/pdf"),
        page_url,
    })
}

/// A bare URL carries no bibliographic identity. The file name is the
/// caller's label, not the paper's title, and the browser download verifies
/// the PDF against `title`, so the task leaves it empty instead of letting a
/// stem like `s23073762` reject the right paper.
#[must_use]
pub fn browser_download_task_for_url(url: &str, _file_name: &str) -> Option<Value> {
    let route = publisher_browser_route_for_url(url)?;
    Some(browser_download_task_value(&route, "", None))
}

fn download_pdf_response(
    client: &reqwest::blocking::Client,
    url: &str,
) -> Result<reqwest::blocking::Response, String> {
    let request = client.get(url).header(
        reqwest::header::ACCEPT,
        "application/pdf,application/octet-stream;q=0.9,*/*;q=0.8",
    );
    let request = if let Some(article_url) = mdpi_article_page_url(url) {
        // Some MDPI edge nodes allow the PDF only after a normal article-page
        // visit. Keep the session and navigation context truthful rather than
        // trying to mimic browser-only headers from an HTTP client.
        let _ = client
            .get(&article_url)
            .header(
                reqwest::header::ACCEPT,
                "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8",
            )
            .send();
        request.header(reqwest::header::REFERER, article_url)
    } else {
        request
    };
    let response = request.send().map_err(|error| error.to_string())?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    Err(publisher_access_error(status.as_u16(), url))
}

/// Why a publisher refused a direct PDF request, in terms the caller can act on.
///
/// `error_for_status` produced "HTTP status client error (403 Forbidden)",
/// which reads like a transient fault and invites another identical attempt.
/// An access barrier is not transient: the same client will be refused again,
/// so the message names the barrier and points at the routes that can still
/// work.
fn publisher_access_error(status: u16, url: &str) -> String {
    match status {
        401 | 402 | 403 | 451 => format!(
            "publisher refused the direct PDF request (HTTP {status}) for {url}. This is an access barrier, not a transient failure: repeating the same request cannot succeed. Retry through a real browser session (LiteratureBrowserDownloadTask) or an open-access copy of the same work."
        ),
        429 => format!(
            "publisher rate-limited the PDF request (HTTP 429) for {url}. Wait before retrying, or use an open-access copy of the same work."
        ),
        404 | 410 => format!(
            "the publisher has no PDF at {url} (HTTP {status}). Resolve the article landing page again instead of retrying this link."
        ),
        _ => format!("PDF request failed with HTTP {status} for {url}"),
    }
}

fn mdpi_article_page_url(candidate: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(candidate).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "mdpi.com" && !host.ends_with(".mdpi.com") {
        return None;
    }
    let path = url.path().trim_end_matches('/');
    let article_path = path.strip_suffix("/pdf").unwrap_or(path).to_string();
    if article_path.trim_matches('/').is_empty() {
        return None;
    }
    url.set_path(&article_path);
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string().trim_end_matches('/').to_string())
}

fn preferred_pdf_file_name(paper: &RemotePaper) -> String {
    paper
        .arxiv_id
        .as_deref()
        .unwrap_or(&paper.id)
        .replace(['/', ':'], "-")
}

fn publisher_pdf_url(paper: &RemotePaper) -> Result<Option<String>, String> {
    let client = http_client()?;
    let candidates = publisher_route_candidates_with_client(paper, &client)?;
    for candidate in candidates {
        if let Some(arnumber) = parse_ieee_arnumber(&candidate) {
            return Ok(Some(format!(
                "https://ieeexplore.ieee.org/stampPDF/getPDF.jsp?tp=&arnumber={arnumber}&ref="
            )));
        }
        if let Some(page_url) = sciencedirect_article_page_url(&candidate) {
            return extract_sciencedirect_pdf_url(&client, &page_url).map(Some);
        }
    }
    Ok(None)
}

fn publisher_route_candidates(paper: &RemotePaper) -> Result<Vec<String>, String> {
    let client = http_client()?;
    publisher_route_candidates_with_client(paper, &client)
}

fn publisher_route_candidates_with_client(
    paper: &RemotePaper,
    client: &reqwest::blocking::Client,
) -> Result<Vec<String>, String> {
    let mut candidates = Vec::new();
    if let Some(url) = paper.url.as_deref() {
        candidates.push(url.to_string());
    }
    if let Some(pdf_url) = paper.pdf_url.as_deref() {
        candidates.push(pdf_url.to_string());
    }
    if let Some(doi) = paper.doi.as_deref() {
        if let Ok(mut crossref_candidates) = crossref_route_candidates(client, doi) {
            candidates.append(&mut crossref_candidates);
        }
        if let Ok(resolved) = resolve_doi_url(&client, doi) {
            candidates.push(resolved);
        }
    }
    candidates = dedupe_strings(candidates);
    Ok(candidates)
}

fn crossref_route_candidates(
    client: &reqwest::blocking::Client,
    doi: &str,
) -> Result<Vec<String>, String> {
    let doi = doi
        .trim()
        .trim_start_matches("https://doi.org/")
        .trim_start_matches("http://doi.org/");
    let body: Value = client
        .get(format!("https://api.crossref.org/works/{doi}"))
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?
        .json()
        .map_err(|error| error.to_string())?;
    let message = &body["message"];
    let mut candidates = Vec::new();
    let publisher = message["publisher"].as_str().unwrap_or("");
    let resource = message["resource"]["primary"]["URL"]
        .as_str()
        .or_else(|| message["URL"].as_str())
        .unwrap_or("");
    if !resource.is_empty() {
        candidates.push(resource.to_string());
    }
    if let Some(url) = message["URL"].as_str() {
        candidates.push(url.to_string());
    }
    if let Some(links) = message["link"].as_array() {
        for link in links {
            if let Some(url) = link["URL"].as_str() {
                candidates.push(url.to_string());
            }
        }
    }

    let lowered = format!("{publisher} {resource}").to_ascii_lowercase();
    if lowered.contains("elsevier") || lowered.contains("sciencedirect") {
        if let Some(page_url) = sciencedirect_article_page_url(resource) {
            candidates.push(page_url);
        }
    }
    if lowered.contains("ieee") || lowered.contains("ieeexplore") {
        for candidate in candidates.clone() {
            if let Some(arnumber) = parse_ieee_arnumber(&candidate) {
                candidates.push(format!("https://ieeexplore.ieee.org/document/{arnumber}/"));
                break;
            }
        }
    }
    Ok(dedupe_strings(candidates))
}

fn dedupe_strings(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if !item.trim().is_empty() && !out.iter().any(|existing: &String| existing == &item) {
            out.push(item);
        }
    }
    out
}

fn resolve_doi_url(client: &reqwest::blocking::Client, doi: &str) -> Result<String, String> {
    let doi = doi
        .trim()
        .trim_start_matches("https://doi.org/")
        .trim_start_matches("http://doi.org/");
    client
        .get(format!("https://doi.org/{doi}"))
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())
        .map(|response| response.url().to_string())
}

fn parse_ieee_arnumber(url: &str) -> Option<String> {
    find_digits_after(url, "/document/")
        .or_else(|| find_digits_after(url, "arnumber="))
        .or_else(|| find_digits_before_suffix(url, ".pdf"))
}

fn find_digits_after(value: &str, marker: &str) -> Option<String> {
    let start = value.find(marker)? + marker.len();
    let digits = value[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<String>();
    (!digits.is_empty()).then_some(digits)
}

fn find_digits_before_suffix(value: &str, suffix: &str) -> Option<String> {
    let end = value.find(suffix)?;
    let prefix = &value[..end];
    let digits = prefix
        .chars()
        .rev()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    (!digits.is_empty()).then_some(digits)
}

fn sciencedirect_article_page_url(url: &str) -> Option<String> {
    if url.contains("sciencedirect.com/science/article/pii/") {
        return Some(
            url.split(['?', '#'])
                .next()
                .unwrap_or(url)
                .trim_end_matches('/')
                .to_string(),
        );
    }
    parse_sciencedirect_pii(url)
        .map(|pii| format!("https://www.sciencedirect.com/science/article/pii/{pii}"))
}

fn parse_sciencedirect_pii(url: &str) -> Option<String> {
    for marker in ["/pii/", "retrieve/pii/"] {
        if let Some(start) = url.find(marker).map(|start| start + marker.len()) {
            let pii = url[start..]
                .chars()
                .take_while(|ch| !matches!(ch, '?' | '#' | '/' | '&'))
                .collect::<String>();
            if !pii.is_empty() {
                return Some(pii);
            }
        }
    }
    None
}

fn extract_sciencedirect_pdf_url(
    client: &reqwest::blocking::Client,
    page_url: &str,
) -> Result<String, String> {
    let html = client
        .get(page_url)
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?
        .text()
        .map_err(|error| error.to_string())?;
    find_sciencedirect_pdf_href(&html)
        .map(|href| absolutize_sciencedirect_url(&href))
        .ok_or_else(|| "ScienceDirect page did not expose a ViewPDF/pdfft link".to_string())
}

fn find_sciencedirect_pdf_href(html: &str) -> Option<String> {
    for marker in ["href=\"", "href='", "\"href\":\""] {
        let quote = if marker.ends_with('\'') { '\'' } else { '"' };
        let mut rest = html;
        while let Some(index) = rest.find(marker) {
            let after = &rest[index + marker.len()..];
            if let Some(end) = after.find(quote) {
                let href = html_unescape(&after[..end]);
                if href.contains("/science/article/pii/") && href.contains("/pdfft?") {
                    return Some(href);
                }
                rest = &after[end + 1..];
            } else {
                break;
            }
        }
    }
    None
}

fn absolutize_sciencedirect_url(url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else if url.starts_with('/') {
        format!("{SCIENCEDIRECT_ORIGIN}{url}")
    } else {
        format!("{SCIENCEDIRECT_ORIGIN}/{url}")
    }
}

fn html_unescape(value: &str) -> String {
    value
        .replace("\\/", "/")
        .replace("&amp;", "&")
        .replace("\\u0026", "&")
}

fn mark_pdf_downloaded(
    base: &Path,
    paper_id: &str,
    relative_path: &str,
    bytes: usize,
) -> Result<(), String> {
    let mut library = library_load_at(base)?;
    let Some(papers) = library["papers"].as_array_mut() else {
        return Ok(());
    };
    let Some(paper) = papers
        .iter_mut()
        .find(|paper| paper["id"].as_str() == Some(paper_id))
    else {
        return Ok(());
    };
    if !paper["pdf"].is_object() {
        paper["pdf"] = json!({});
    }
    paper["pdf"]["status"] = Value::from("downloaded");
    paper["pdf"]["path"] = Value::from(relative_path);
    paper["pdf"]["bytes"] = Value::from(bytes);
    let stage = paper["stage"].as_str().unwrap_or_default();
    if matches!(stage, "inbox" | "screened" | "shortlist") {
        paper["stage"] = Value::from("downloaded");
    }
    library_save_at(base, &library)
}

pub fn sanitize_file_name(name: &str) -> Result<String, String> {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|ch| match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' => ch,
            _ => '-',
        })
        .collect();
    let cleaned = cleaned
        .trim_matches(|ch: char| ch == '-' || ch == '.')
        .to_string();
    if cleaned.is_empty() {
        return Err("file name is empty".to_string());
    }
    if cleaned.to_ascii_lowercase().ends_with(".pdf") {
        Ok(cleaned)
    } else {
        Ok(format!("{cleaned}.pdf"))
    }
}

// ── Helpers ─────────────────────────────────────────────────────────────────

fn strip_version(id: &str) -> String {
    let id = id.trim();
    if let Some(pos) = id.rfind('v') {
        let (head, tail) = id.split_at(pos);
        if !head.is_empty() && tail.len() > 1 && tail[1..].chars().all(|ch| ch.is_ascii_digit()) {
            return head.to_string();
        }
    }
    id.to_string()
}

/// Dedupe key for a title. Keeps every Unicode letter and digit: an
/// ASCII-only filter reduced each all-Chinese title to the same empty key, so
/// identifier-less CNKI/Wanfang results collapsed into one paper.
fn normalized_title(title: &str) -> String {
    title
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

fn strip_jats(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut in_tag = false;
    for ch in value.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    collapse_whitespace(&text)
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn epoch_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "tests/literature.rs"]
mod tests;
