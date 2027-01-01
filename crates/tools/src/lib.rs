pub mod collaboration;
mod data_query;
mod workspace_batch;
mod workspace_patch;
mod revision_refs;
pub use data_query::{small_table_profile, SmallTableProfile};
use std::collections::{BTreeMap, BTreeSet};
pub mod figures;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, OnceLock, Weak,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Bundled skills are compiled into the runtime crate and re-exported
use runtime::BUNDLED_SKILLS;

use api::AuthSource;
use aris_executor::{
    AnthropicRuntimeClient as SharedAnthropicRuntimeClient, NoopStreamObserver, StreamObserver,
};
use runtime::{
    abort_large_write, append_file_with_context_expected, append_write_chunk, begin_large_write,
    commit_large_write, edit_file_with_context_expected, get_file_change, glob_search_with_cancel,
    list_file_changes, multi_edit_file_with_context_expected,
    read_file_with_images, record_text_file_change, revert_file_change,
    write_file_with_context_expected, write_files_with_context_expected, ApiRequest,
    BashCommandInput, BatchWriteRequest, ConversationRuntime, FileChangeGetInput,
    FileChangeListInput, FileChangeOperation, FileChangeRecord, FileChangeRevertInput,
    FileMutationContext, GrepSearchInput, MultiEditOperation, PermissionMode, PermissionPolicy,
    Session, StructuredPatchHunk, TokenUsage, ToolError, ToolExecution, ToolExecutor,
    ToolInvocation, MAX_FILE_TOOL_PAYLOAD_BYTES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// A transport/safety bound, deliberately measured in bytes rather than model
/// tokens. Output-token limits already bound what a model can emit; rejecting
/// complete valid JSON again at 9,000 estimated tokens made 23 KB Chinese
/// documents fail for no filesystem reason. Truly large output uses the staged
/// transaction tools and never exposes a partial destination.
const MAX_FILE_TOOL_PAYLOAD_CHARS: usize = MAX_FILE_TOOL_PAYLOAD_BYTES;
const MAX_BATCH_READ_FILES: usize = 16;
const MAX_BATCH_WRITE_FILES: usize = 16;
/// Shared wording for every `expected_revision` field.
///
/// A revision token can only come from a tool result, so a model holding no
/// current one has exactly two options: re-read, or fabricate. Spelling out
/// every supplier — including the one a shell command produces — keeps the
/// second option from looking like a shortcut, since an invented sha256 fails
/// the check every time and costs a whole extra round trip.
///
/// A macro rather than a `const` so the surrounding per-tool wording can stay a
/// single `concat!`-ed literal.
macro_rules! expected_revision_source_doc {
    () => {
        "Copy revisionRef (session shortcut) or revision verbatim from this path's latest read, mutation or shell changes[path]. Never guess; reread if missing or stale."
    };
}
// This threshold protects genuinely small edits from a three-call staged
// protocol, but must remain below realistic model/proxy output ceilings. A
// 9-32 KiB source file can exceed one model response even though the file tool
// transport itself accepts much more.
const MIN_STAGED_WRITE_ESTIMATED_BYTES: usize = 8 * 1024;
const TOOL_PROGRESS_NEAR_TIMEOUT_RATIO: f64 = 0.80;
const WORKSPACE_AUDIT_MAX_FILE_BYTES: u64 = 2_000_000;
const WORKSPACE_AUDIT_MAX_FILES: usize = 8_000;
const WORKSPACE_AUDIT_EXTENSIONS: &[&str] = &[
    "bib", "c", "cc", "conf", "cpp", "cs", "css", "csv", "go", "h", "hpp", "html", "ipynb", "java",
    "js", "json", "jsx", "kt", "latex", "lua", "md", "mjs", "mmd", "py", "r", "rs", "scss", "sh",
    "sql", "svg", "tex", "toml", "ts", "tsx", "txt", "yaml", "yml",
];
const WORKSPACE_AUDIT_IGNORED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".somniq",
    ".aris",
    ".next",
    ".nuxt",
    ".turbo",
    ".venv",
    "build",
    "coverage",
    "dist",
    "node_modules",
    "target",
    "__pycache__",
];

/// Per-output-directory compile guards. A weak registry avoids retaining a
/// lock forever after a project directory is no longer in use.
static LATEX_OUTPUT_DIRECTORY_LOCKS: OnceLock<Mutex<BTreeMap<PathBuf, Weak<Mutex<()>>>>> =
    OnceLock::new();

pub mod knowledge;
pub mod layout;
pub mod literature;
mod literature_boolean;
pub mod notebook;
pub mod pdf_rag;
pub mod process_secrets;
pub mod research_account;
pub mod runs;
pub mod sweep;
pub mod web;
pub mod zotero;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub required_permission: PermissionMode,
}

/// Classify shared built-ins by side-effect safety. Unknown and stateful tools
/// stay serial; only known independent reads opt into parallel batches.
#[must_use]
pub fn tool_execution(name: &str) -> ToolExecution {
    match name {
        "read_file"
        | "read_docx"
        | "read_odt"
        | "read_files"
        | "ReadMediaFile"
        | "read_pdf_pages"
        | "WorkspaceLayout"
        | "change_list"
        | "change_get"
        | "glob_search"
        | "grep_search"
        | "session_search"
        | "WebFetch"
        | "WebSearch"
        | "LiteratureSearch"
        | "LiteratureCitations"
        | "LiteratureSearchPreview"
        | "LibraryRetrieve"
        | "KnowledgeSearch"
        | "LlmReview"
        | "Sleep"
        | "StructuredOutput"
        | "WorkspaceBatch" => ToolExecution::Parallel,
        _ => ToolExecution::Serial,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolProgress {
    #[serde(rename = "elapsedMs")]
    pub elapsed_ms: u64,
    #[serde(rename = "timeoutMs")]
    pub timeout_ms: Option<u64>,
    pub pid: Option<u32>,
    #[serde(rename = "stdoutTail")]
    pub stdout_tail: Option<String>,
    #[serde(rename = "stderrTail")]
    pub stderr_tail: Option<String>,
    #[serde(rename = "nearTimeout")]
    pub near_timeout: bool,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolRunContext {
    pub tool_use_id: Option<String>,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    /// Model-aware upper bound for one tool result. Tools with their own
    /// pagination may use this to keep an unconsumed result inside the active
    /// context even when the caller requested a larger page.
    pub max_output_tokens: Option<usize>,
    /// Immutable Desktop project binding for this tool call. It is optional so
    /// CLI/library callers retain their normal process environment behavior.
    pub project_execution_context: Option<runtime::ProjectExecutionContext>,
}

impl ToolRunContext {
    #[must_use]
    pub fn new(tool_use_id: impl Into<Option<String>>) -> Self {
        Self {
            tool_use_id: tool_use_id.into(),
            session_id: None,
            turn_id: None,
            max_output_tokens: None,
            project_execution_context: None,
        }
    }

    fn mutation_context(&self, tool_name: &str) -> FileMutationContext {
        let mut context =
            FileMutationContext::from_env(tool_name).with_tool_use_id(self.tool_use_id.clone());
        if self
            .session_id
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            context.session_id = self.session_id.clone();
        }
        if self
            .turn_id
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            context.turn_id = self.turn_id.clone();
        }
        context
    }
}

fn docx_range_schema() -> Value {
    json!({"type":"object","properties":{"start":{"type":"integer","minimum":0},"end":{"type":"integer","minimum":1},"expected_text":{"type":"string"}},"required":["start","end","expected_text"],"additionalProperties":false})
}

fn docx_tabs_schema() -> Value {
    json!({"type":"array","minItems":1,"maxItems":16,"items":{"type":"object","properties":{"position_pt":{"type":"number","exclusiveMinimum":0,"maximum":1584},"alignment":{"type":"string","enum":["left","right","center","decimal"]}},"required":["position_pt","alignment"],"additionalProperties":false}})
}

fn docx_structure_schema() -> Value {
    let anchor = json!({"paragraph_id":{"type":"string"},"expected_text":{"type":"string"}});
    let variant = |action: &str, fields: Value, anchored: bool| {
        let mut properties = fields.as_object().unwrap().clone();
        if anchored {
            properties.extend(anchor.as_object().unwrap().clone());
        }
        properties.insert("action".into(), json!({"type":"string","enum":[action]}));
        let required: Vec<_> = properties.keys().cloned().collect();
        json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
    };
    let mut operations = vec![
        variant("insert_blank_page", json!({}), true),
        variant(
            "insert_breaks",
            json!({"breaks":{"type":"array","minItems":1,"maxItems":256,"items":{
            "type":"object","properties":{"offset":{"type":"integer","minimum":0},"kind":{"type":"string","enum":["tab","line","page"]}},
            "required":["offset","kind"],"additionalProperties":false}}}),
            true,
        ),
        variant(
            "insert_table",
            json!({"position":{"type":"string","enum":["before","after"]},
            "rows":{"type":"integer","minimum":1,"maximum":128},"columns":{"type":"integer","minimum":1,"maximum":32}}),
            true,
        ),
        variant(
            "insert_image",
            json!({"offset":{"type":"integer","minimum":0},"image_path":{"type":"string"},
            "image_revision":{"type":"string"},"width_pt":{"type":"number","minimum":1,"maximum":1584}}),
            true,
        ),
        variant(
            "text_to_table",
            json!({"paragraphs":{"type":"array","minItems":1,"maxItems":128,"items":{
            "type":"object","properties":anchor,"required":["paragraph_id","expected_text"],"additionalProperties":false}},
            "delimiter":{"type":"string","minLength":1,"maxLength":1}}),
            false,
        ),
        variant(
            "page_numbers",
            json!({"alignment":{"type":"string","enum":["left","center","right"]}}),
            false,
        ),
        variant(
            "repeat_table_header",
            json!({"header_rows":{"type":"integer","minimum":1,"maximum":16}}),
            true,
        ),
        variant(
            "section_orientation",
            json!({"section_index":{"type":"integer","minimum":0},"orientation":{"type":"string","enum":["portrait","landscape"]}}),
            false,
        ),
        variant("remove_personal_metadata", json!({}), false),
        variant("accept_revisions", json!({}), false),
        variant(
            "fill_content_control",
            json!({"control_id":{"type":"string"},"expected_text":{"type":"string"},"text":{"type":"string","maxLength":16384}}),
            false,
        ),
        variant(
            "insert_table_of_contents",
            json!({"levels":{"type":"integer","minimum":1,"maximum":9}}),
            true,
        ),
        variant(
            "bibliography_reference",
            json!({"marker":{"type":"string"},"after_paragraph_id":{"type":"string"},
            "after_expected_text":{"type":"string"},"bookmark":{"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,39}$"},
            "number":{"type":"integer","minimum":1,"maximum":100000},"entry":{"type":"string","minLength":1,"maxLength":16384}}),
            true,
        ),
    ];
    for operation in &mut operations {
        if operation["properties"]["action"]["enum"][0] == "page_numbers" {
            operation["properties"]["skip_first_page"] = json!({"type":"boolean","default":false,"description":"Hide the cover page number while preserving its header."});
            operation["properties"]["start_at"] = json!({"type":"integer","minimum":1,"maximum":100000,"description":"First visible page number; use 1 with skip_first_page for body numbering 1,2,..."});
        }
    }
    json!({"type":"object","properties":{
        "path":{"type":"string"},"expected_source_revision":{"type":"string"},"output_path":{"type":"string"},
        "expected_revision":{"type":"string"},"render_pdf":{"type":"boolean","default":true},
        "operations":{"type":"array","minItems":1,"maxItems":64,"items":{"anyOf":operations}}
    },"required":["path","expected_source_revision","output_path","operations"],"additionalProperties":false})
}

pub fn mvp_tool_specs() -> Vec<ToolSpec> {
    let specs = vec![
        ToolSpec {
            name: "bash",
            description: concat!(
                "Execute a POSIX shell command in the current workspace for shell semantics, package managers, build/test runners, scripts, and process control. Requires Bash/sh; never falls back to cmd.exe or PowerShell. On Windows prefer the PowerShell tool unless POSIX syntax is required. ",
                "Edit files with the file tools rather than shell redirection, heredocs or sed/awk in-place edits, unless a bulk mechanical rewrite is safer. ",
                "When a command does change workspace files, the result lists them under `changes`, and each entry carries the `revision` the file now has: pass that value as expected_revision for your next file-tool edit of that path instead of re-reading or inventing one. ",
                "Foreground commands default to a 120000 ms timeout; pass a larger timeout for legitimately long work. ",
                "Use run_in_background for long-running services and watchers instead of a shell `&`: it returns a pid, keeps the process stoppable in the project summary, and writes stdout/stderr to persistedOutputPath. An identical running service on the same port is reused. ",
                "Chain commands only when they depend on each other."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "timeout": { "type": "integer", "minimum": 1, "description": "Timeout in milliseconds for foreground commands. Defaults to 120000." },
                    "description": { "type": "string" },
                    "run_in_background": { "type": "boolean" },
                    "dangerouslyDisableSandbox": {
                        "type": "boolean",
                        "description": "Request that this single command bypass the sandbox. Honored only when the runtime config has `sandbox.strictMode != true`. When `sandbox.strictMode: true` is set by the user, this field is ignored and the runtime emits a warning. Default false."
                    }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::DangerFullAccess,
        },
        ToolSpec {
            name: "read_file",
            description: "Read saved workspace text, quality-labelled PDF, DOCX paragraphs or PPTX slides with notes (offset/limit count slides). No unsaved Word/WPS changes. If locked, use a saved copy and keep the editor open. DOCX offset/limit count paragraphs and return the read_docx schema with protected equation boundaries; use edit_docx for changes. The result includes a sha256 revision; pass it as expected_revision to any mutation based on this read. Large text files without offset/limit return a safe outline preview; use offset and limit to read one section window at a time. Reuse current read or mutation results. Request only missing ranges, refresh=true for an explicit disk recheck. For several known windows use read_files; for unknown edit sites use WorkspaceBatch search_context when available.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "refresh": { "type": "boolean" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1 }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "read_docx",
            description: "Read a DOCX saved file snapshot as indexed paragraphs, including body, tables, headers, footers and notes, without opening or closing Word/WPS. Unsaved editor changes are not included; if locked, use a saved copy and keep the editor open. Returns a sha256 revision, exact editable text segments and protected native-equation boundaries. offset/limit count paragraphs; follow nextOffset. Formula placeholders are not formula contents or editable text. Use edit_docx for precise changes, never paragraph.text assignment or raw ZIP/XML string rewrites. Legacy .doc files require conversion of a copy to DOCX first.",
            input_schema: json!({
                "type": "object", "properties": {
                    "path": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }, "required": ["path"], "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "edit_docx",
            description: "Apply 1-64 ordered exact text edits to an existing DOCX. Copy paragraph_id and expected_revision from the latest read_docx or DOCX read_file result. Each old_string must be unique within an editable segment. Matches may span formatting runs but cannot cross equations, links, bookmarks or objects. Replacement text inherits the first matched run's formatting; other runs, native equations and package parts remain intact. Fields, tracked changes, managed content controls and signed documents require a specialised editor and are rejected. The batch is atomic, audited and reversible through change_revert. This tool edits text, not equation XML or paragraph structure.",
            input_schema: json!({
                "type": "object", "properties": {
                    "path": { "type": "string" },
                    "expected_revision": { "type": "string", "description": "Copy the exact revision from the latest read_docx/read_file result; reread after a conflict." },
                    "edits": { "type": "array", "minItems": 1, "maxItems": 64, "items": {
                        "type": "object", "properties": {
                            "paragraph_id": { "type": "string" },
                            "old_string": { "type": "string", "minLength": 1 },
                            "new_string": { "type": "string" }
                        }, "required": ["paragraph_id", "old_string", "new_string"], "additionalProperties": false
                    }}
                }, "required": ["path", "expected_revision", "edits"], "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "export_docx",
            description: "Generate a new editable DOCX from a saved Markdown source using local Pandoc and a Word reference template. Read the source first and pass its revision. An existing output requires its current expected_revision; otherwise use a new candidate filename. The built-in research template supplies A4/CJK styles; supply reference_doc for institutional or journal requirements. Pandoc's reference body is ignored. Local raster images are embedded from allowed read paths with revisions; remote image URLs are rejected, so save them locally first. Unsupported formulas or other warnings fail before replacing output. Never use this to round-trip an existing DOCX. Local PDF rendering is attempted by default; rendered pages still need independent visual review. Missing engines return explicit status; configure SOMNIQ_PANDOC and SOMNIQ_LIBREOFFICE.",
            input_schema: json!({"type":"object","properties":{
                "source_path":{"type":"string"}, "expected_source_revision":{"type":"string"},
                "output_path":{"type":"string"}, "reference_doc":{"type":"string"},
                "expected_revision":{"type":"string"}, "render_pdf":{"type":"boolean","default":true}
            },"required":["source_path","expected_source_revision","output_path"],"additionalProperties":false}),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "format_docx",
            description: "Format main-document paragraphs or exact character ranges through python-docx. Copy paragraph_id/revision from read_docx; use a candidate output_path. range uses zero-based Unicode code-point offsets [start,end) plus exact expected_text, limited to plain direct text runs; range and run_filter accept only character properties. run_filter=italic selects effective italic runs including inherited styles. Supports fonts/size, color RGB, sub/superscript, strikethrough, existing paragraph styles, alignment, native tab_stops, spacing and keep/widow controls. Tab stops position text only: insert native tabs separately with edit_docx_structure. compact_empty_paragraph shrinks plain whitespace-only body paragraphs AND their paragraph marks to 1 pt and disables grid snapping; cannot combine with size/spacing/style controls. Preserves text, objects, math and other package parts. Fields, tracked changes, controls and signatures are rejected. Existing output requires expected_revision. Requires local python-docx (SOMNIQ_PYTHON). Audited and reversible. Inspect every PDF page; Word/WPS verification stays unverified.",
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string"}, "expected_source_revision":{"type":"string"},
                "output_path":{"type":"string"}, "expected_revision":{"type":"string"},
                "render_pdf":{"type":"boolean","default":true},
                "operations":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","properties":{
                    "paragraph_id":{"type":"string"}, "style":{"type":"string"},
                    "font_name":{"type":"string"}, "east_asia_font":{"type":"string"},
                    "font_size_pt":{"type":"number","minimum":5,"maximum":72},
                    "alignment":{"type":"string","enum":["left","center","right","justify"]},
                    "line_spacing":{"type":"number","minimum":0.5,"maximum":4},
                    "space_before_pt":{"type":"number","minimum":0,"maximum":144},
                    "space_after_pt":{"type":"number","minimum":0,"maximum":144},
                    "first_line_indent_pt":{"type":"number","minimum":-144,"maximum":144},
                    "keep_with_next":{"type":"boolean"}, "widow_control":{"type":"boolean"},
                    "compact_empty_paragraph":{"type":"boolean"},
                    "range":docx_range_schema(),
                    "run_filter":{"type":"string","enum":["italic"]},
                    "subscript":{"type":"boolean"},"superscript":{"type":"boolean"},
                    "strikethrough":{"type":"boolean"},"color":{"type":"string","pattern":"^[0-9A-Fa-f]{6}$"},
                    "tab_stops":docx_tabs_schema()
                },"required":["paragraph_id"],"additionalProperties":false}}
            },"required":["path","expected_source_revision","output_path","operations"],"additionalProperties":false}),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "edit_docx_structure",
            description: "Apply bounded native structure edits using python-docx to a versioned DOCX candidate. Read paragraph IDs/text and documentStructure first; use exact snapshot anchors, zero-based Unicode offsets, and reread IDs after edits. insert_breaks inserts tab/line/page breaks; insert_blank_page makes a separate empty page after a body paragraph. insert_table inserts an empty native table; insert_image embeds a versioned local image. text_to_table converts contiguous unquoted delimited paragraphs, preserving emphasis; use a real tab delimiter when cell values contain commas. page_numbers adds PAGE fields to empty footers; skip_first_page=true,start_at=1 hides the cover number and numbers body pages 1,2,... while preserving headers. repeat_table_header selects the first row through an exact paragraph anchor. section_orientation uses the observed zero-based section_index. fill_content_control uses observed control_id/expected_text for plain text or an existing dropdown choice, preserving controls/options; locked/bound controls are refused. accept_revisions accepts supported inline run revisions into a separate candidate; structural/move revisions are refused. Perform revision acceptance or control filling in a separate snapshot before other edits. remove_personal_metadata clears core author/last modifier and application company/manager; it does not comprehensively sanitize comments or other hidden data. insert_table_of_contents replaces one exact placeholder with a populated, updatable native TOC using private local LibreOffice UNO (SOMNIQ_LIBREOFFICE_PYTHON). bibliography_reference inserts a linked native REF field and numbered entry. Untargeted math, media, package parts, fields and protected objects are preserved. Audited and reversible; render evidence still needs page inspection and target-editor verification.",
            input_schema: docx_structure_schema(),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "remove_odt_highlight",
            description: "Remove all ODT text highlighting via odfpy while preserving ODT format, text, other styles and package members. Supply exact source revision from read_odt; use a candidate .odt output. Existing output requires expected_revision. Local odfpy 1.4.1 and lxml required (SOMNIQ_PYTHON). Rejects encrypted/signed/scripted files and external embedded resources. Audited and reversible; default local LibreOffice PDF rendering returns pending visual review and unverified Word/WPS compatibility.",
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string"},"expected_source_revision":{"type":"string"},
                "output_path":{"type":"string"},"expected_revision":{"type":"string"},
                "render_pdf":{"type":"boolean","default":true}
            },"required":["path","expected_source_revision","output_path"],"additionalProperties":false}),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "read_odt",
            description: "Read a local ODT text snapshot and exact revision before native highlight removal. No conversion or editor UI. Returns paragraph text and a revision token for remove_odt_highlight.",
            input_schema: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "delete_docx_paragraphs",
            description: "Atomically delete 1-128 explicitly selected plain body paragraphs from a DOCX candidate through python-docx. Copy paragraph_id and exact expected_text from the latest read_docx and supply expected_source_revision. Use for removing duplicate records; do not replace their text with empty strings, which leaves blank paragraphs/pages. Deletions use the original snapshot IDs for the entire batch; reread IDs after a successful structural edit. Rejects table-cell paragraphs, fields, native math, drawings, links, references, breaks, section carriers, numbering, tracked changes, controls and signatures. Other document children and package parts remain intact. Existing output requires expected_revision. Default rendering produces page evidence, not independent visual approval. Audited and reversible with change_revert.",
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string"}, "expected_source_revision":{"type":"string"},
                "output_path":{"type":"string"}, "expected_revision":{"type":"string"},
                "render_pdf":{"type":"boolean","default":true},
                "deletions":{"type":"array","minItems":1,"maxItems":128,"items":{
                    "type":"object","properties":{"paragraph_id":{"type":"string"},"expected_text":{"type":"string"}},
                    "required":["paragraph_id","expected_text"],"additionalProperties":false}}
            },"required":["path","expected_source_revision","output_path","deletions"],"additionalProperties":false}),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "export_docx_pdf",
            description: "Export an exact saved DOCX revision to a deliverable PDF using local LibreOffice. Read the source first and supply expected_source_revision. Defaults to the same directory and file stem with .pdf; set output_path for an explicit destination. Existing PDF requires its current expected_revision, otherwise choose a new candidate. Publishes the exact rendered PDF bytes with document/PDF hashes and page count through the versioned binary ledger; conversion/cancellation/version failures preserve existing output. Audited and reversible with change_revert. Uses the same offline preflight, isolated profile and owned processes as render_docx. Inspect every page; Word/WPS compatibility and independent visual approval remain unverified.",
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string"},"expected_source_revision":{"type":"string"},
                "output_path":{"type":"string"},"expected_revision":{"type":"string"}
            },"required":["path","expected_source_revision"],"additionalProperties":false}),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "render_docx",
            description: "Render an exact saved DOCX revision to PDF with local LibreOffice using an isolated profile and owned processes. Returns document/PDF hashes, actual page count and evidence paths. Open the PDF in the document viewer to inspect every page; ReadMediaFile accepts page images, not PDFs. A rendered state proves conversion only: visualReview remains pending and Word/WPS compatibility remains unverified. Automatic rendering rejects linked external content, macros and embedded objects. Does not open, attach to, or terminate the user's Word/WPS session. Configure SOMNIQ_LIBREOFFICE if unavailable.",
            input_schema: json!({"type":"object","properties":{
                "path":{"type":"string"},"expected_revision":{"type":"string"}
            },"required":["path","expected_revision"],"additionalProperties":false}),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "read_xlsx",
            description: "Read a bounded, read-only XLSX worksheet window. Returns sheet names, raw stored values, formulas, merged ranges, cell types and a revision. It never evaluates formulas, follows external links, or changes the workbook; use sheet/range/offset/limit to inspect more. Check formula values against Excel when exact recalculation matters.",
            input_schema: json!({"type":"object","properties":{"path":{"type":"string"},"sheet":{"type":"string"},"range":{"type":"string","description":"A1 or A1:F100"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["path"],"additionalProperties":false}),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "read_files",
            description: "Read up to 16 independent text/PDF/DOCX file windows in one call. Results preserve request order and report per-file errors without discarding successful reads. Prefer this over repeated read_file calls when the paths or windows are already known; each successful item has the same revision-bearing payload as read_file. DOCX windows count paragraphs.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "requests": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_BATCH_READ_FILES,
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "refresh": { "type": "boolean" },
                                "offset": { "type": "integer", "minimum": 0 },
                                "limit": { "type": "integer", "minimum": 1 }
                            },
                            "required": ["path"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["requests"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "ReadMediaFile",
            description: "Read an image or other supported media file and attach its bytes as a native multimodal content block. Use this after creating or editing an image, and reread the result before judging it. Text/PDF files belong to read_file; rendered PDF pages come from read_pdf_pages.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "read_pdf_pages",
            description: "View up to 4 local PDF, DOCX or PPTX pages for scans, broken text, figures or layout. For text use read_file first (PPTX offset/limit count slides). Office previews need a local converter and may reflow. embedded=true instead reads original embedded PNG/JPEG images by image index, not page, without conversion. ocr=true adds fallible local OCR; check numbers against images. Never install packages or write scripts as a substitute.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "pages": {
                        "type": "string",
                        "description": "1-based pages such as \"3\", \"1-4\" or \"2,5,7-8\". Defaults to the first 4 pages. Pages beyond the first 4 requested are listed as remaining for a later call."
                    },
                    "dpi": {
                        "type": "integer", "minimum": 72, "maximum": 200, "default": 130,
                        "description": "Render resolution. Raise it for small print or dense formulas."
                    },
                    "region": { "type": "array", "minItems": 4, "maxItems": 4, "items": { "type": "integer", "minimum": 0, "maximum": 1000 }, "description": "Crop before OCR: [left,top,right,bottom] per 1000." },
                    "embedded": { "type": "boolean", "default": false },
                    "ocr": { "type": "boolean", "default": false }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "WorkspaceLayout",
            description: "Return SomniQ's workspace path policy. User-facing deliverables stay at an existing path, a conventional visible project path, or an explicit export destination; .somniq/ is reserved for application-owned state and work-task staging, not a general output folder.",
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "write_file",
            description: concat!(
                "Write a complete text file in the workspace: a new file, a full replacement, or generated content. Read an existing target first; for localized changes use edit_file. ",
                "Update an existing artifact in place (no _v2/_new/_final or timestamped siblings unless asked) and keep project source, tests, configuration and docs in the visible project tree. For a new user-facing deliverable with no destination given and no clear project convention, ask where to export it. Never default a user-facing deliverable to .somniq/ (application state). Only the work-task runtime may stage output in .somniq/task-output/. ",
                "Pass expected_revision=`absent` for a new path, or the exact revision returned by read_file; a mismatch rejects the write. Complete valid payloads are accepted up to the byte safety limit; if the content cannot fit in one tool call, use begin_large_write → append_write_chunk → commit_large_write."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string", "maxLength": MAX_FILE_TOOL_PAYLOAD_CHARS },
                    "expected_revision": { "type": "string", "description": concat!("Use `absent` for a new path, or the sha256 revision of the existing file. ", expected_revision_source_doc!()) }
                },
                "required": ["path", "content", "expected_revision"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "write_files",
            description: "Write 1-16 complete text files in one ordered call. Prefer this when several independent small files are already fully known. Every payload and expected revision is preflighted before the first write, so a stale or invalid item rejects the batch without publishing predictable partial work. Each successful file keeps its own audit record. Do not use this when a later file depends on inspecting an earlier result.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "files": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_BATCH_WRITE_FILES,
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "content": { "type": "string", "maxLength": MAX_FILE_TOOL_PAYLOAD_CHARS },
                                "expected_revision": { "type": "string", "description": concat!("Use `absent` for a new path, or the sha256 revision of the existing file. ", expected_revision_source_doc!()) }
                            },
                            "required": ["path", "content", "expected_revision"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["files"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "append_file",
            description: concat!(
                "Append a modest text suffix to a workspace file without returning the full file; do not use it to assemble a long generated artifact at its final path. Use the staged large-write transaction for that. ",
                "The target must already exist: appending to a missing path fails rather than creating it, so a mistyped path surfaces immediately instead of quietly producing a second file that later chunks keep filling. Set create_if_missing=true only when the file may legitimately not exist yet. ",
                "Keep project-owned files in the visible project tree. Never put a user-facing deliverable under .somniq/, which holds application state. ",
                "Pass the exact read_file revision, or `absent` only with create_if_missing=true. The read/check/append sequence is serialized and the completed result is atomically replaced."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string", "maxLength": MAX_FILE_TOOL_PAYLOAD_CHARS },
                    "create_if_missing": { "type": "boolean", "description": "Create the target file if it does not exist. Defaults to false, so a mistyped path fails loudly instead of silently creating a second file. Pass true only when appending to a file that may legitimately not exist yet." },
                    "expected_revision": { "type": "string", "description": concat!("Use the target file's sha256 revision, or `absent` with create_if_missing=true. ", expected_revision_source_doc!()) }
                },
                "required": ["path", "content", "expected_revision"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "begin_large_write",
            description: "Begin an atomic staged whole-file write when the estimated final UTF-8 size is at least 8 KiB and the complete content cannot fit safely in one model tool call. This threshold reflects model/proxy output limits, not the much larger filesystem transport limit. Smaller complete files must use write_file, or write_files for several independent files. Pass `absent` for a new destination or the revision returned by read_file for an existing one. This creates only SomniQ temporary state; it does not touch the destination.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "expected_revision": { "type": "string", "description": concat!("Use `absent` for a new destination, or the sha256 revision of the existing file. ", expected_revision_source_doc!()) },
                    "estimated_bytes": { "type": "integer", "minimum": MIN_STAGED_WRITE_ESTIMATED_BYTES, "description": "Estimated final UTF-8 byte length. Values below 8 KiB must use write_file/write_files." }
                },
                "required": ["path", "expected_revision", "estimated_bytes"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "append_write_chunk",
            description: "Append one ordered UTF-8 chunk to a staged large write. Start sequence at 0 and increment by one. Retrying an already accepted sequence with identical content is idempotent; different content is rejected.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "write_id": { "type": "string" },
                    "sequence": { "type": "integer", "minimum": 0 },
                    "content": { "type": "string", "maxLength": MAX_FILE_TOOL_PAYLOAD_CHARS }
                },
                "required": ["write_id", "sequence", "content"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "commit_large_write",
            description: "Validate every staged chunk and UTF-8 boundary, recheck the destination revision, then publish the entire staged file with one atomic replacement and one audit record. A failure leaves the destination unchanged and the staging transaction available to inspect or abort.",
            input_schema: json!({
                "type": "object",
                "properties": { "write_id": { "type": "string" } },
                "required": ["write_id"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "abort_large_write",
            description: "Discard one exact staged large-write transaction without changing its destination.",
            input_schema: json!({
                "type": "object",
                "properties": { "write_id": { "type": "string" } },
                "required": ["write_id"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "edit_file",
            description: concat!(
                "Replace text directly in a workspace file; use it for small and medium edits to existing artifacts. ",
                "Take old_string from the current file contents; it must be unique unless replace_all is set. ",
                "CRLF/LF line-ending differences are matched automatically and the file's existing endings are preserved on write. ",
                "For two or more known replacements in the same file, prefer one multi_edit call; keep edit_file for a single replacement or when the next edit genuinely depends on inspecting a result. ",
                "Two mutations of the same path in one response conflict (the second carries a stale revision), so put same-file edits in one multi_edit. ",
                "Prefer the shortest stable unique span over copying a whole table or section. ",
                "Pass the revision returned by the source read; a stale revision is rejected. The result carries change metadata and a numeric diff summary; set include_content=true only when the complete updated file is needed."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "old_string": { "type": "string", "description": "Exact current text to replace, without the Unicode replacement character `�`." },
                    "new_string": { "type": "string", "description": "Replacement text." },
                    "replace_all": { "type": "boolean" },
                    "include_content": { "type": "boolean", "description": "Opt in to returning the complete updated file content. Defaults to false." },
                    "expected_revision": { "type": "string", "description": concat!("Exact current sha256 revision of the file. ", expected_revision_source_doc!()) }
                },
                "required": ["path", "old_string", "new_string", "expected_revision"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "multi_edit",
            description: concat!(
                "For edits across files prefer WorkspacePatch when available. Apply 1-64 ordered replacements to one existing file. edits is an array of {old_string,new_string}, not a string. ",
                "Each edit sees prior edits. Validation is atomic; unchanged matches are skipped. ",
                "old_string must be unique unless replace_all is true. The batch is written once and recorded as one auditable change. ",
                "Use short stable unique spans; split independent rows or paragraphs into separate edits. Text containing the Unicode replacement character `�` (a sign of lossy decoding) is rejected. ",
                "Use the latest observed revision for this path. Returns a bounded diff."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "expected_revision": { "type": "string", "description": concat!("Exact current sha256 revision of the file. ", expected_revision_source_doc!()) },
                    "edits": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 64,
                        "items": {
                            "type": "object",
                            "properties": {
                                "old_string": { "type": "string", "description": "Exact current text to replace." },
                                "new_string": { "type": "string", "description": "Replacement text." },
                                "replace_all": { "type": "boolean" }
                            },
                            "required": ["old_string", "new_string"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["path", "expected_revision", "edits"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "change_list",
            description: "List audited file changes recorded by ARIS for the current workspace/session. Use this to inspect what GPT-created file mutations can be traced or reverted.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1 }
                },
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "change_get",
            description: "Fetch one audited file change by change_id, including exact hunks and before/after hashes.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "change_id": { "type": "string" },
                    "session_id": { "type": "string" }
                },
                "required": ["change_id"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "change_revert",
            description: "Revert one audited file change if the current file still matches the recorded after-hash. Returns a conflict instead of overwriting newer edits.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "change_id": { "type": "string" },
                    "session_id": { "type": "string" }
                },
                "required": ["change_id"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "glob_search",
            description: "Find files by glob pattern.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "grep_search",
            description: "Search text by regex. Optional glob includes files or excludes via !**/dir/**.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string" },
                    "glob": { "type": "string" },
                    "output_mode": { "type": "string" },
                    "-B": { "type": "integer", "minimum": 0 },
                    "-A": { "type": "integer", "minimum": 0 },
                    "-C": { "type": "integer", "minimum": 0 },
                    "context": { "type": "integer", "minimum": 0 },
                    "-n": { "type": "boolean" },
                    "-i": { "type": "boolean" },
                    "type": { "type": "string" },
                    "head_limit": { "type": "integer", "minimum": 1 },
                    "offset": { "type": "integer", "minimum": 0 },
                    "multiline": { "type": "boolean" }
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "memory",
            description: "Manage compact, durable hot memory. Save stable facts and user preferences here; use session_search for task history and Skills for reusable procedures.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["add", "replace", "remove", "list", "pending"]
                    },
                    "target": {
                        "type": "string",
                        "enum": ["memory", "user"],
                        "description": "Use user for identity/preferences; memory for stable environment and project facts."
                    },
                    "content": { "type": "string" },
                    "old_text": { "type": "string" },
                    "scope": {
                        "type": "string",
                        "enum": ["global", "project"],
                        "description": "Global applies everywhere; project applies only to the active workspace."
                    },
                    "source": {
                        "type": "string",
                        "description": "Short provenance label. Defaults to assistant_tool."
                    },
                    "expires_at": {
                        "type": "string",
                        "description": "Optional expiry date in YYYY-MM-DD format."
                    },
                },
                "required": ["action"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "session_search",
            description: "Search or browse persisted conversation history. Use this for prior task progress, completed work, decisions, and past discussions instead of saving temporary history to hot memory.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "session_id": {
                        "type": "string",
                        "description": "Read a specific session by id."
                    },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20 },
                    "window": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 30,
                        "description": "Messages before and after each search hit."
                    },
                    "time_start": {
                        "type": "string",
                        "pattern": "^\\d{4}-\\d{2}-\\d{2}$",
                        "description": "Optional inclusive source-date lower bound (YYYY-MM-DD)."
                    },
                    "time_end": {
                        "type": "string",
                        "pattern": "^\\d{4}-\\d{2}-\\d{2}$",
                        "description": "Optional inclusive source-date upper bound (YYYY-MM-DD)."
                    },
                    "prefer_recent": {
                        "type": "boolean",
                        "description": "Use a bounded recency tie-break for changed or updated facts."
                    }
                },
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "WebFetch",
            description:
                "Fetch one public HTTP(S) URL with bounded redirects and response size, persist a content-addressed raw/Markdown evidence snapshot, and return one prompt-ranked DOM-to-Markdown window. Headings, tables, code and links are preserved. PDFs are fetched directly and read via text-layer extraction, so paper and supplementary-material URLs need no separate download step; scanned image-only PDFs return extraction.complete=false and require the literature/PDF reader instead. If coverage.exhausted is false, continue with only coverage.nextCursor; continuation reads the signed local snapshot and retains the original url, prompt and limits. Search snapshot.markdownPath with the existing grep_search/read_file tools when looking for a different passage instead of fetching the URL again. Textual bodies past the decode ceiling are truncated with extraction.complete=false rather than rejected. HTTP errors, unsupported binary content, invalid cursors, and private-network targets fail explicitly.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "format": "uri" },
                    "prompt": { "type": "string" },
                    "maxChars": {
                        "type": "integer",
                        "minimum": 200,
                        "maximum": 50000,
                        "description": "Hard character ceiling for one model-visible Markdown window. Defaults to 50,000, matching Kimi CLI's ordinary tool-result ceiling; maxTokens and the active model budget may produce a smaller window. Full evidence stays in the project-local snapshot."
                    },
                    "maxTokens": {
                        "type": "integer",
                        "minimum": 256,
                        "maximum": 25000,
                        "description": "Estimated-token ceiling for one window. Defaults to 10,000 and is capped by the desktop model budget; 25,000 matches Claude Code's default MCP output ceiling."
                    },
                    "allowPrivateNetwork": {
                        "type": "boolean",
                        "description": "Explicitly allow localhost/private-network targets. Defaults to false."
                    },
                    "cursor": {
                        "type": "string",
                        "description": "Tamper-evident coverage.nextCursor from the previous WebFetch response. Pass it by itself for continuation; if url, prompt, maxChars or maxTokens are also supplied, they must match the signed original request. Continuation reads the immutable captured snapshot without another network request."
                    }
                },
                "anyOf": [
                    { "required": ["url", "prompt"] },
                    { "required": ["cursor"] }
                ],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "WebSearch",
            description: "Run one bounded, auditable general-web search (Desktop auto/all: account-billed DeepSeek, one query per call; see `providers`). It returns a ranked result window without pagination or an exhaustive total, so reformulate explicitly when more evidence is needed. Choose maxResults from 1 to 50 for this batch; this is not a total search cap. Review retrievalControl for relevance, authority, recency, diversity and corroboration. For academic paper discovery or identification, call LiteratureSearch before WebSearch unless the user explicitly requests web/search-engine/site search; use WebSearch for missing scholarly coverage or official/full-text entry points. Explicit legacy providers and headless auto retain their query variants, pagination and fallback; zhihu is a Chinese community supplement whose results require separate corroboration for primary or academic claims. Account access, rate-limit and quota errors are reported directly.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "minLength": 2,
                        "maxLength": 128,
                        "description": "One concise general-web discovery anchor or legal source query. DeepSeek allows at most 128 Unicode characters including domain operators. For academic paper discovery, call LiteratureSearch first unless the user explicitly requested web/search-engine/site search."
                    },
                    "allowed_domains": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "blocked_domains": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "maxResults": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "LLM-selected result budget for this batch, from 1 to 50. Use a small batch for focused facts and a larger batch for broad or high-stakes research. This is not a total retrieval limit: continue with nextCursor until the current evidence is sufficient. Legacy callers that omit it fall back to 12."
                    },
                    "cursor": {
                        "type": "string",
                        "description": "Opaque nextCursor from the previous response. Query, filters, providers and maxResults must remain unchanged."
                    },
                    "providers": {
                        "type": "array",
                        "items": {
                            "type": "string",
                            "enum": ["auto", "all", "deepseek", "custom", "bocha", "brave", "exa", "zhihu", "duckduckgo"]
                        },
                        "description": "Defaults to the account-billed DeepSeek search in Desktop (auto/all). Use deepseek explicitly for the same route. Each successful request with results costs 1 credit; monthly allowance is used first. Other providers remain available for explicit selection."
                    },
                    "language": {
                        "type": "string",
                        "description": "Optional search-language hint, such as en or zh."
                    }
                },
                "required": ["query", "maxResults"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "LiteratureSearch",
            description: "Preferred first discovery tool when the user asks to find, identify, compare, or survey academic papers — the one external scholarly search, from a quick lookup to a systematic search. It queries Scopus, OpenAlex, Semantic Scholar, Crossref and arXiv; use WebSearch only for missing coverage, official/full-text entry points, or an explicit web-search request. If the papers may already be in the project library, call LibraryRetrieve first — it answers from indexed full text without a network request. Every call saves a project-local SearchProtocol and a durable SearchRun with canonical records, request/response artifacts, quotas and failures, then refreshes the library view; do not call LiteratureLibraryUpsert afterwards. A quick search needs only `query`. A systematic search carries its design in the same call: write the concept blocks once as `booleanQuery` (compiled into each source's own syntax), or give `queries` per source when one needs exact provider syntax; record `inclusionCriteria`/`exclusionCriteria`; list `knownKeyPapers` so the result reports which of them were retrieved (revise the strategy when one is missed). `coverage: \"saturate\"` keeps paging until new pages stop adding records, and `snowball` follows citations one hop from seed papers — both are bounded, but can fetch several hundred records, so preview first and confirm the scope with the user before a large run. To show the plan without any request, call LiteratureSearchPreview with `search` set to these same arguments. A partial result returns `continuation.continueRunId`; repeat the same query with it to fetch the next page. Write `query`, `booleanQuery` and `queries` in English academic terms: the indexes carry English titles and abstracts (a built-in glossary translates common Chinese terms in `query` as a fallback and reports what it could not). Scopus uses SCOPUS_API_KEY when configured and otherwise the SomniQ school route for the signed-in account; Semantic Scholar requires SEMANTIC_SCHOLAR_API_KEY; a source without its credential is recorded as an explicit coverage gap rather than silently dropped.",
            input_schema: literature_search_input_schema(),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "RetrievalPlan",
            description: "Lock the candidate-identification clue plan exactly once before external retrieval. Extract 4-6 concise, independently testable clues from the user's question; mark which clues are required. After this, run a broad first-pass metadata search across materially different query formulations and all allowed sources. Screening and per-paper fetches open after RetrievalCorpusSeal freezes that candidate set. Keep a dataset, corpus, author or paper the user did not name as a search hypothesis, not a clue. This is Executor state, not a search.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clues": {
                        "type": "array",
                        "minItems": 4,
                        "maxItems": 6,
                        "items": {
                            "type": "object",
                            "properties": {
                                "clue": {
                                    "type": "string",
                                    "minLength": 4,
                                    "maxLength": 200
                                },
                                "required": { "type": "boolean" }
                            },
                            "required": ["clue", "required"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["clues"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "RetrievalCorpusSeal",
            description: "Finish the broad first-pass discovery stage and freeze its candidate set before target-based screening. Call it after the planned, materially different metadata queries across the available sources (at least two discovery attempts). After sealing, discovery searches are closed and verification is limited to the frozen set; report inconclusive screening as uncertainty rather than reopening discovery.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "coverageNote": {
                        "type": "string",
                        "minLength": 10,
                        "maxLength": 1000,
                        "description": "Concise account of query formulations and sources covered in the first pass, including unavailable or rate-limited sources."
                    }
                },
                "required": ["coverageNote"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "RetrievalEvidence",
            description: "Record the Executor's auditable judgment for one frozen candidate/stable-clue cell after RetrievalCorpusSeal. Every decisive judgment must include a short verbatim quote that the runtime can locate inside the cited candidate-bound WebFetch/snapshot window. supports needs a quote that states the clue explicitly; resemblance or topic overlap is inconclusive. This is Executor state, not independent review.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "candidateId": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Exact candidateId from candidateEvidence.updates.candidates or RetrievalLedger rows."
                    },
                    "clueId": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Exact stable clueId locked by RetrievalPlan."
                    },
                    "verdict": {
                        "type": "string",
                        "enum": ["supports", "contradicts", "inconclusive", "excludes"]
                    },
                    "directness": {
                        "type": "string",
                        "enum": ["explicit", "partial", "contextual"],
                        "description": "Whether the quoted source directly states the clue, only partially bears on it, or merely shares context. supports requires explicit."
                    },
                    "evidenceId": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Exact evidenceId emitted by the runtime for this candidate."
                    },
                    "note": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 500,
                        "description": "Short explanation of how the cited evidence bears on this clue; do not claim more than the window shows."
                    },
                    "quote": {
                        "type": "string",
                        "minLength": 8,
                        "maxLength": 1200,
                        "description": "Short verbatim source span. Required for supports, contradicts, and excludes; optional for inconclusive when the inspected window contains no decisive passage."
                    }
                },
                "required": ["candidateId", "clueId", "verdict", "directness", "evidenceId", "note"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "RetrievalLedger",
            description: "Read the full candidate-clue evidence matrix on demand. Normal search/fetch results return only a compact delta and summary. Pass candidateId to inspect one candidate; omit it to read the complete current-turn matrix.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "candidateId": {
                        "type": "string",
                        "minLength": 1
                    }
                },
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "LiteratureCitations",
            description: "Traverse the citation graph around one known paper: `citing` returns papers that cite it, `references` returns the papers it cites. Use this whenever the target is defined by a citation edge — \"the paper that cites X\", \"what did X build on\", forward tracking from a seed paper — because no keyword search can express `cites`, and arXiv indexes no reference lists at all. Identify the anchor first (arXiv id or DOI), then traverse. Results are persisted as a durable SearchRun with provider artifacts and canonical records, exactly like LiteratureSearch. Semantic Scholar is primary and OpenAlex is the fallback. Citation indexes lag publication and never cover every venue, so a short or empty result is a statement about provider coverage, never proof that no such paper exists.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "paperId": {
                        "type": "string",
                        "minLength": 3,
                        "description": "Anchor paper: `arxiv:2401.00001`, a bare arXiv id, `doi:10.1145/x`, a bare DOI, or a Semantic Scholar paper id."
                    },
                    "direction": {
                        "type": "string",
                        "enum": ["citing", "references"],
                        "description": "`citing` (default) walks the incoming edge — papers that cite the anchor. `references` walks the anchor's own reference list."
                    },
                    "maxResults": { "type": "integer", "minimum": 1, "description": "Unique-result target (default 50). Pages within provider limits and reports truncation explicitly." },
                    "cursor": { "type": "string", "minLength": 1, "description": "Continue a previous traversal from the `coverage.nextCursor` it reported." }
                },
                "required": ["paperId"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LiteratureSearchProtocolCreate",
            description: "Compatibility alias kept for older skills; prefer LiteratureSearch, which saves the same protocol (question, scope, booleanQuery, per-source queries, time window, criteria, known papers) and runs it in one call, and LiteratureSearchPreview with `search` to plan without saving. This only saves a plan; it never opens a connection.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "protocol": {
                        "type": "object",
                        "properties": {
                            "question": { "type": "string", "minLength": 2 },
                            "scope": { "type": "string" },
                            "timeWindow": { "type": "string" },
                            "databases": { "type": "array", "items": { "type": "string" } },
                            "booleanQuery": { "type": "string" },
                            "queries": { "type": "object", "additionalProperties": { "type": "string" } },
                            "queryVariants": {
                                "type": "object",
                                "additionalProperties": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "kind": { "type": "string", "minLength": 1 },
                                            "query": { "type": "string", "minLength": 1 },
                                            "rationale": { "type": "string" },
                                            "maxResults": { "type": "integer", "minimum": 0, "description": "Durable ceiling for this one query stream. The per-variant ceilings may not exceed the protocol's maxResults; streams that omit it share the remainder by weight, broad-first." }
                                        },
                                        "required": ["kind", "query"],
                                        "additionalProperties": false
                                    }
                                }
                            },
                            "maxResults": { "type": "integer", "minimum": 1, "description": "Versioned per-source unique-result bound used by both preview and execution." },
                            "inclusionCriteria": { "type": "array", "items": { "type": "string" } },
                            "exclusionCriteria": { "type": "array", "items": { "type": "string" } },
                            "knownKeyPapers": { "type": "array", "items": { "type": "string" } }
                        },
                        "required": ["question"],
                        "additionalProperties": false
                    }
                },
                "required": ["protocol"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LiteratureSearchPreview",
            description: "Show exactly what a literature search would send — every source, each compiled query stream and its result budget, adapter availability, and any saturation or snowball bounds — without opening a connection or saving anything. Pass `search` with the arguments you would give LiteratureSearch to review a strategy (for instance a booleanQuery's per-source compilation) before running it, or `protocolId` to inspect a saved protocol. Use it to show the user a systematic or large search before running it.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "protocolId": { "type": "string", "minLength": 1, "description": "A saved SearchProtocol id." },
                    "search": literature_search_input_schema()
                },
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "LiteratureSearchExecute",
            description: "Compatibility alias kept for older skills; prefer LiteratureSearch (with `continueRunId` for further pages). Executes a saved SearchProtocol and persists a checkpointed SearchRun, canonical records, sanitised request details, raw provider-response artifacts, quotas and source failures. The `confirmation` field must be exactly `execute`. A `resumeRunId` resumes one interrupted running operation; a `continueRunId` starts a new bounded page from a terminal partial run's per-source cursors.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "protocolId": { "type": "string", "minLength": 1 },
                    "confirmation": { "type": "string", "enum": ["execute"] },
                    "maxResults": { "type": "integer", "minimum": 1, "description": "Compatibility assertion only; when supplied it must exactly match the protocol's previewed maxResults." },
                    "resumeRunId": { "type": "string", "minLength": 1 },
                    "continueRunId": { "type": "string", "minLength": 1 }
                },
                "required": ["protocolId", "confirmation"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LiteratureLibraryQuery",
            description: "Read the local paper library (文献库). list/count/aggregate accept filter and trash; get returns full records for itemIds. hasPdf means a linked path, use health for missing or invalid PDFs, index and metadata issues. duplicates suggests pairs, citations checks explicit TeX/Bib keys (heuristic), collections/searches/history list local groups, runs and changes. export returns bibliography text for explicit itemIds, never writes a file.",
            input_schema: literature::management::query_schema(),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "LiteratureLibraryManage",
            description: "Manage local papers (文献库整理、回收站). Prefer LiteratureLibraryQuery for IDs. trash/restore use itemIds; createCollection/renameCollection require collectionId and label; organize edits tags, memberships, rating, stage or reading flags via changes, and verified metadata via changes.fields for one record; merge only a suggested primaryId/duplicateId pair. backup snapshots SQLite. Default preview. confirm=true requests desktop user approval, never grants it. Preview trash with skipProtected:true to separate eligible from protected items. Check skipped, protectedBy and scanIssues. Only request approval for eligible IDs. Protected papers require manual review. Never edit SQLite, invoke the CLI to bypass approval or delete PDFs.",
            input_schema: literature::management::manage_schema(),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LiteratureLibraryUpsert",
            description: "Compatibility-only refresh of the `.somniq/papers/library.json` projection. Every supplied paper must already exist in the canonical literature store under its canonical id; this tool rejects untracked records and never creates a search or imports raw results. LiteratureSearch already persists and projects its results, so normally this tool is unnecessary.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "papers": {
                        "type": "array",
                        "items": { "type": "object" },
                        "description": "Existing canonical records, identified by the exact `id` returned by LiteratureSearch or a saved protocol execution."
                    },
                    "search": {
                        "type": "object",
                        "properties": {
                            "query": { "type": "string" },
                            "sources": { "type": "array", "items": { "type": "string" } }
                        },
                        "required": ["query"],
                        "additionalProperties": false,
                        "description": "Deprecated compatibility field; ignored because saved-search provenance belongs to SearchRun."
                    }
                },
                "required": ["papers"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LiteraturePdfDownload",
            description: "Download a paper PDF into `.somniq/papers/` (verifies the response is a real PDF). When paperId is given, the paper's pdf status and stage are updated in `.somniq/papers/library.json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "format": "uri" },
                    "fileName": { "type": "string", "description": "Target file name, e.g. the arXiv id. Sanitised; .pdf is appended when missing." },
                    "paperId": { "type": "string", "description": "Library paper id (e.g. arxiv:2602.01491) to mark as downloaded." }
                },
                "required": ["url", "fileName"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LiteratureBrowserDownloadTask",
            description: "Build a browser-download task for publisher PDFs that direct HTTP downloads cannot handle, especially MDPI, IEEE Xplore, and Elsevier ScienceDirect. Pass the URL fields directly from LiteratureSearch; do not pass a nested paper record. The desktop uses this route through its bundled Playwright browser runtime.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "format": "uri", "description": "Publisher landing-page or PDF URL from LiteratureSearch." },
                    "pdfUrl": { "type": "string", "format": "uri", "description": "Optional exact PDF URL from LiteratureSearch." },
                    "title": { "type": "string", "description": "Optional title retained in the returned task." },
                    "doi": { "type": "string", "description": "Optional DOI retained in the returned task." }
                },
                "required": ["url"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "LibraryRetrieve",
            description: "Search the full text of the PDFs already in this project's library, before any network search. Every paper the user has downloaded and indexed is searchable here by passage, so a question whose answer is inside a paper they already have is answered without a provider request — and with the exact page to cite. Returns ranked passages with their paperId, page number and text, drawn from the indexed document text, retrieval cards, figure/table captions and reference lists. Cite passages as [paperId p.PAGE]. An empty result means the library has nothing indexed for the query, not that no such work exists: fall back to KnowledgeSearch for confirmed knowledge points, then LiteratureSearch for new papers. Papers that were never opened in the Literature view have no indexed text and cannot appear here.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "minLength": 2, "description": "What to find in the indexed papers. Passage-level retrieval, so a specific claim, method name or term works better than a whole research question." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "Maximum passages to return (default 10)." }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "KnowledgeSearch",
            description: "Search the project's confirmed knowledge base (papers/knowledge.db) BEFORE re-searching literature or answering from memory. Returns user-confirmed knowledge points — each with its original question, answer, condensed statement, supporting evidence (paperId, page, quote, stable anchor ids) and 1-hop relations to other points. Cite evidence as [paperId p.PAGE] so the user can jump to the exact PDF page. Only confirmed knowledge is returned; if nothing matches, fall back to literature search.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "minLength": 1 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "KnowledgeUpsert",
            description: "Propose knowledge points into the project knowledge base (papers/knowledge.db). Points are always recorded as DRAFTS — this tool cannot confirm them. Confirmation happens only through the user's review UI ('AI generates, human filters'). Every point must keep its original question and answer plus a condensed statement, and carry at least one evidence anchor (paperId + page + quote). Drafts are not retrievable until the user confirms them.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "points": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "question": { "type": "string" },
                                "answer": { "type": "string" },
                                "statement": { "type": "string" },
                                "kind": { "type": "string" },
                                "sourcePaperId": { "type": "string" },
                                "evidence": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "paperId": { "type": "string" },
                                            "page": { "type": "integer" },
                                            "quote": { "type": "string" },
                                            "role": { "type": "string" },
                                            "annotationId": { "type": "string" },
                                            "evidenceId": { "type": "string" }
                                        },
                                        "required": ["paperId"],
                                        "additionalProperties": false
                                    }
                                },
                                "relations": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "dstId": { "type": "string" },
                                            "kind": { "type": "string" }
                                        },
                                        "required": ["dstId", "kind"],
                                        "additionalProperties": false
                                    }
                                }
                            },
                            "required": ["question", "answer", "statement"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["points"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LaTeXCompile",
            description: "Compile a LaTeX `.tex` root document inside the current workspace to PDF using the local TeX Live toolchain. It resolves the root file safely, selects a Unicode-capable engine for CJK/fontspec sources, handles Windows TeX paths, retries stale latexmk caches, and returns structured diagnostics plus the output PDF path. Prefer this over shelling out to pdflatex/latexmk from bash/PowerShell/REPL. For a concrete source diagnostic, make one minimal edit and rerun this tool. For a timeout or unlocated failure, inspect the compiler log before changing source; do not batch speculative source rewrites.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "inputPath": {
                        "type": "string",
                        "description": "Workspace-relative or in-workspace absolute path to the .tex root source file."
                    },
                    "outputPath": {
                        "type": "string",
                        "description": "Optional workspace-relative or in-workspace absolute output PDF path. Defaults to the input path with .pdf extension."
                    },
                    "compiler": {
                        "type": "string",
                        "enum": ["latexmk", "xelatex", "pdflatex", "lualatex"],
                        "description": "Optional compiler override. Defaults to latexmk, then xelatex, pdflatex, and lualatex fallback."
                    },
                    "timeoutMs": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Total compile timeout in milliseconds, shared by all passes and retries. Defaults to 600000 (10 minutes), independently of shell commands; SOMNIQ_LATEX_COMPILE_TIMEOUT_MS overrides the default."
                    }
                },
                "required": ["inputPath"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LaTeXRender",
            description: "Render a data-driven LaTeX source from a stable .tex template and a JSON data file before compiling it with LaTeXCompile. Use {{field}} for safely TeX-escaped values and {{#each rows}}...{{/each}} for arrays; keep LaTeX structure in the template and prose/table values in JSON. This prevents data characters such as &, %, _, and # from changing TeX structure. The template is never overwritten.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "templatePath": {
                        "type": "string",
                        "description": "Workspace-relative or in-workspace absolute .tex template path."
                    },
                    "dataPath": {
                        "type": "string",
                        "description": "Workspace-relative or in-workspace absolute JSON data path."
                    },
                    "outputPath": {
                        "type": "string",
                        "description": "Workspace-relative or in-workspace absolute generated .tex path. Must differ from templatePath."
                    }
                },
                "required": ["templatePath", "dataPath", "outputPath"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "NotebookExecute",
            description: "Execute code against a live Jupyter kernel bound to a notebook and capture its outputs (stdout/stderr, execute results, errors, and rich display data). Source notebooks should live under notebooks/; legacy experiments/*.ipynb paths still work. Provide cell_index to run a specific 0-based cell of the .ipynb and write its outputs + execution count back into the file (set write_back=false to skip persisting), or provide code to evaluate a snippet REPL-style without touching the file. The kernel is keyed by notebook_path and persists state across calls, so variables defined in one execute are visible to the next; it auto-starts on first use. Use this to run cells edited with NotebookEdit and iterate on errors. This kernel is separate from the one the user's editor runs: variables the user defined by running cells themselves are NOT visible here, and vice versa. If the user refers to state they created interactively, re-run the cells that produce it rather than assuming it exists.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "notebook_path": { "type": "string" },
                    "cell_index": { "type": "integer", "minimum": 0 },
                    "code": { "type": "string" },
                    "kernel": { "type": "string" },
                    "timeout_secs": { "type": "integer", "minimum": 1 },
                    "write_back": { "type": "boolean" }
                },
                "required": ["notebook_path"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::DangerFullAccess,
        },
        ToolSpec {
            name: "NotebookKernel",
            description: "Manage the Jupyter kernel for a notebook. action=status reports whether the notebook's kernel is running; action=list shows all running kernels; action=start launches it; action=restart clears all in-memory kernel state and starts fresh; action=shutdown stops it; action=interrupt raises KeyboardInterrupt in the running cell without losing kernel state (use to stop a runaway cell). notebook_path is required for every action except list.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "list", "start", "restart", "shutdown", "interrupt"]
                    },
                    "notebook_path": { "type": "string" },
                    "kernel": { "type": "string" }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "NotebookRun",
            description: "Run a whole notebook end to end against its kernel, executing every non-empty code cell in order and writing outputs back into the file. Source notebooks should live under notebooks/; parameterized executed copies and run artifacts land under experiments/runs/. Pass parameters (an object of name→value) to inject a papermill-style override cell before the first cell runs — use this to run the same notebook with different inputs. stop_on_error (default true) halts at the first failing cell. Returns per-cell status plus the worst overall status. The kernel is keyed by notebook_path and auto-starts.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "notebook_path": { "type": "string" },
                    "parameters": { "type": "object" },
                    "stop_on_error": { "type": "boolean" },
                    "timeout_secs": { "type": "integer", "minimum": 1 },
                    "kernel": { "type": "string" }
                },
                "required": ["notebook_path"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::DangerFullAccess,
        },
        ToolSpec {
            name: "NotebookSweep",
            description: "Run a parameter sweep of a notebook locally: expand seeds × the cartesian product of params (each name→array of values) into one run per grid point, execute each sequentially with the values injected, and record every run in experiments/runs.json (executed notebooks land under experiments/runs/<id>/). Source notebooks should live under notebooks/. Use for multi-seed / small grids on the local kernel; for heavy grids hand off to a GPU server with /run-experiment (its Batches section). seeds is injected as `seed`; provide either seeds, params, or both.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "notebook": { "type": "string" },
                    "seeds": { "type": "array", "items": { "type": "integer" } },
                    "params": { "type": "object" },
                    "stop_on_error": { "type": "boolean" },
                    "timeout_secs": { "type": "integer", "minimum": 1 },
                    "kernel": { "type": "string" }
                },
                "required": ["notebook"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::DangerFullAccess,
        },
        ToolSpec {
            name: "TodoWrite",
            description: "Update the structured task list for the current session. Keep todos at phase/milestone level rather than creating one item per file edit or tool call. Update only when a phase changes status or the plan materially changes; do not resend an unchanged list. After creating an execution plan, continue the authorized work through its remaining steps before ending the turn. Mark a step completed only after doing and verifying it. If blocked, waiting for user input/permission, or delivering a planning-only request, keep unfinished steps open and explain why execution is paused.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": { "type": "string" },
                                "activeForm": { "type": "string" },
                                "status": {
                                    "type": "string",
                                    "enum": ["pending", "in_progress", "completed"]
                                }
                            },
                            "required": ["content", "activeForm", "status"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["todos"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "LlmReview",
            description: "Request independent critical review using the user's configured Reviewer. Desktop Chat prefers a fresh, isolated, read-only Reviewer sub-agent that can inspect project files. Web reviewers, explicit oneshot mode and hosts without a Chat agent tree use a single request. Each call is self-contained; include the review questions, evidence and requested output format. Prefer omitting `model`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "prompt": {
                        "type": "string",
                        "description": "A self-contained review request with context, review questions, requested output format and project-relative evidence paths. Include the material inline when project read tools are unavailable."
                    },
                    "model": {
                        "type": "string",
                        "description": "Optional Reviewer model override. Omit it: SomniQ uses the Reviewer model the user chose in Settings, which is what keeps the review independent of you. Pass a model only when the user named a Reviewer model in this conversation, and never pass your own model."
                    }
                },
                "required": ["prompt"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "Skill",
            description: "Load a local skill definition and its instructions.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "skill": { "type": "string" },
                    "args": { "type": "string" }
                },
                "required": ["skill"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "ToolSearch",
            description: concat!(
                "Find tools by keyword (+term requires it). With routing, request all missing schemas together using `select:name_a,name_b` (up to 16). ",
                "One expansion per turn; broad results are candidates. Use only visible definitions on the next request. Permissions still apply."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "`select:tool_a,tool_b` for exact names, or capability keywords. Exact names always rank first." },
                    "max_results": { "type": "integer", "minimum": 1, "description": "Ranked keyword matches to return. Defaults to 8; `select:` has a separate limit of 16." }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "NotebookEdit",
            description: "Replace, insert, or delete a cell in a Jupyter notebook.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "notebook_path": { "type": "string" },
                    "cell_id": { "type": "string" },
                    "new_source": { "type": "string" },
                    "cell_type": { "type": "string", "enum": ["code", "markdown"] },
                    "edit_mode": { "type": "string", "enum": ["replace", "insert", "delete"] }
                },
                "required": ["notebook_path"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "Sleep",
            description: "Wait for a specified duration without holding a shell process.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "duration_ms": { "type": "integer", "minimum": 0 }
                },
                "required": ["duration_ms"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "SendUserMessage",
            description: "Send a message to the user.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "message": { "type": "string" },
                    "attachments": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "status": {
                        "type": "string",
                        "enum": ["normal", "proactive"]
                    }
                },
                "required": ["message", "status"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "Config",
            description: "Get or set ARIS-Code settings.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "setting": { "type": "string" },
                    "value": {
                        "type": ["string", "boolean", "number"]
                    }
                },
                "required": ["setting"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        ToolSpec {
            name: "StructuredOutput",
            description: "Return structured output in the requested format.",
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": true
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        ToolSpec {
            name: "REPL",
            description: concat!(
                "Execute code in a REPL-like subprocess for computation, data wrangling, and text/byte-level analysis (counting characters, inspecting encodings, transforming structured data). ",
                "Run external build tools and CLI programs with bash/PowerShell, and compile LaTeX with LaTeXCompile. ",
                "stdout/stderr are decoded as UTF-8 with a GB18030/GBK fallback for Windows console output; still prefer ASCII-safe prints when the exact byte layout matters."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string" },
                    "language": { "type": "string" },
                    "timeout_ms": { "type": "integer", "minimum": 1 }
                },
                "required": ["code", "language"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::DangerFullAccess,
        },
        ToolSpec {
            name: "PowerShell",
            description: concat!(
                "Execute a PowerShell command using pwsh or Windows PowerShell, never cmd.exe. Preferred shell tool on Windows. Use PowerShell syntax; avoid &&/|| for Windows PowerShell compatibility and check exit codes explicitly for dependent commands. ",
                "Edit files with the file tools rather than redirection, here-strings or Set-Content/Add-Content, unless a bulk mechanical rewrite is safer. ",
                "Foreground commands default to a 120000 ms timeout; pass a larger timeout for legitimately long work. ",
                "Use run_in_background for long-running services and watchers instead of a shell `&`: it returns a pid, keeps the process stoppable in the project summary, and writes stdout/stderr to persistedOutputPath. An identical running service on the same port is reused. ",
                "Chain commands only when they depend on each other."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "timeout": { "type": "integer", "minimum": 1, "description": "Timeout in milliseconds for foreground commands. Defaults to 120000." },
                    "description": { "type": "string" },
                    "run_in_background": { "type": "boolean" }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::DangerFullAccess,
        },
    ];

    // General-web search remains before scholarly discovery in the default
    // registry because most conversations are not paper searches. The runtime
    // enforces LiteratureSearch first for paper-identification requests.
    specs
        .into_iter()
        .chain([workspace_batch::spec(), workspace_patch::spec()])
        .chain(data_query::specs())
        .chain(collaboration::tool_specs())
        .collect()
}

/// Input schema of `LiteratureSearch`, shared with the `search` argument of
/// `LiteratureSearchPreview` so a preview always accepts exactly what the
/// search would run.
fn literature_search_input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": { "type": "string", "minLength": 2, "description": "The research question or topic, in English academic terms. Always required; it names the protocol and ranks results, and a continuation must repeat it." },
            "sources": {
                "type": "array",
                "items": { "type": "string", "enum": ["scopus", "openalex", "semantic-scholar", "crossref", "arxiv"] },
                "description": "Engines to query (listing order is ignored; results follow Scopus → OpenAlex → Semantic Scholar → Crossref → arXiv priority). Empty or omitted means the full bounded set."
            },
            "maxResults": { "type": "integer", "minimum": 1, "description": "Per-source unique-result target per page (default 50). It is persisted in the protocol; adapters paginate within provider limits and report truncation explicitly." },
            "timeWindow": { "type": "string", "description": "Publication-date bound applied by every adapter: `2020..2025`, `since 2023`, `until 2019`, or explicit dates `2024-06-01..2024-12-31`. Omit for no bound." },
            "sortOrder": { "type": "string", "enum": ["relevance", "date"], "description": "Provider ordering; defaults to relevance. Use `date` only when the user asked for the newest work rather than the most relevant." },
            "booleanQuery": { "type": "string", "description": "One provider-independent boolean expression, compiled into every source's syntax: terms in [brackets] or \"quotes\", upper-case AND / OR / AND NOT, parentheses for concept blocks. Example: ([continual learning] OR [lifelong learning]) AND ([time series] OR [time-series]) AND [anomaly detection]. Sources that parse no boolean syntax (Crossref, Semantic Scholar) receive a few keyword streams rotating through each block's synonyms." },
            "queries": {
                "type": "object",
                "additionalProperties": { "type": "string" },
                "description": "Optional per-source queries in that provider's own syntax, keyed by source. Each is sent exactly as written and overrides booleanQuery for its source."
            },
            "scope": { "type": "string", "description": "What is in and out of scope, recorded in the protocol." },
            "inclusionCriteria": { "type": "array", "items": { "type": "string" } },
            "exclusionCriteria": { "type": "array", "items": { "type": "string" } },
            "knownKeyPapers": { "type": "array", "items": { "type": "string" }, "description": "Papers a good strategy must retrieve: DOI, arXiv id, or exact title. The result reports each as found or missed." },
            "continueRunId": { "type": "string", "minLength": 1, "description": "Fetch the next bounded page of a previous partial run of this same query (from `continuation.continueRunId`). Other fields are taken from that run's protocol." },
            "coverage": { "type": "string", "enum": ["bounded", "saturate"], "description": "`bounded` (default): one page per source. `saturate`: keep paging unexhausted sources, up to 5 pages, until a page adds under 10% new records; the result names why it stopped." },
            "snowball": {
                "type": "object",
                "description": "One-hop citation chasing after the search. Seeds: `seeds`, then any knownKeyPapers given as DOI/arXiv id, then the `topRecords` best-ranked results (default 5 when no explicit seeds). At most 10 seeds.",
                "properties": {
                    "seeds": { "type": "array", "items": { "type": "string" }, "description": "Seed papers as DOI or arXiv id." },
                    "topRecords": { "type": "integer", "minimum": 0, "maximum": 10 },
                    "direction": { "type": "string", "enum": ["citing", "references", "both"], "description": "Default both." },
                    "maxPerSeed": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Default 25." }
                },
                "additionalProperties": false
            }
        },
        "required": ["query"],
        "additionalProperties": false
    })
}

/// Identity of the external request a tool call will actually issue, for tools
/// that compile their input into something else before sending it.
///
/// Shared by every executor so retrieval de-duplication counts provider
/// requests rather than prose. See `ToolExecutor::provider_request_fingerprint`.
#[must_use]
pub fn provider_request_fingerprint(tool_name: &str, input: &str) -> Option<String> {
    match tool_name {
        "LiteratureSearch" => literature::literature_search_provider_fingerprint(input),
        _ => None,
    }
}

pub fn execute_tool(name: &str, input: &Value) -> Result<String, String> {
    execute_tool_with_cancel(name, input, &|| false)
}

pub fn execute_tool_with_context(
    name: &str,
    input: &Value,
    context: ToolRunContext,
) -> Result<String, String> {
    execute_tool_with_cancel_and_progress_with_context(name, input, &|| false, |_| {}, context)
}

pub fn execute_tool_with_cancel(
    name: &str,
    input: &Value,
    should_cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    execute_tool_with_cancel_and_progress(name, input, should_cancel, |_| {})
}

pub fn execute_tool_with_cancel_and_progress(
    name: &str,
    input: &Value,
    should_cancel: &dyn Fn() -> bool,
    mut on_progress: impl FnMut(ToolProgress),
) -> Result<String, String> {
    execute_tool_with_cancel_and_progress_with_context(
        name,
        input,
        should_cancel,
        &mut on_progress,
        ToolRunContext::default(),
    )
}

pub fn execute_tool_with_cancel_and_progress_with_context(
    name: &str,
    input: &Value,
    should_cancel: &dyn Fn() -> bool,
    mut on_progress: impl FnMut(ToolProgress),
    context: ToolRunContext,
) -> Result<String, String> {
    let project_context = context.project_execution_context.clone();
    let mut execute = || {
        execute_tool_with_cancel_and_progress_in_context(
            name,
            input,
            should_cancel,
            &mut on_progress,
            &context,
        )
    };
    match project_context {
        Some(project_context) => runtime::with_project_execution_context(&project_context, execute),
        None => execute(),
    }
}

fn execute_tool_with_cancel_and_progress_in_context(
    name: &str,
    input: &Value,
    should_cancel: &dyn Fn() -> bool,
    mut on_progress: impl FnMut(ToolProgress),
    context: &ToolRunContext,
) -> Result<String, String> {
    let output = match name {
        "bash" => from_value::<BashCommandInput>(input)
            .and_then(|input| run_bash(input, should_cancel, &mut on_progress, context)),
        "read_file" => from_value::<ReadFileInput>(input).and_then(|request| {
            run_read_file(request, &runtime::FileContext::new(context.session_id.as_deref()))
        }),
        "read_xlsx" => {
            let path = input.get("path").and_then(Value::as_str).ok_or_else(|| "path required".to_owned())?;
            let sheet = input.get("sheet").and_then(Value::as_str);
            let range = input.get("range").and_then(Value::as_str);
            let offset = input.get("offset").and_then(Value::as_u64).map(|v| v as usize);
            let limit = input.get("limit").and_then(Value::as_u64).map(|v| v as usize);
            to_pretty_json(runtime::pdf_render::read_workbook(path, sheet, range, offset, limit).map_err(runtime::document_safety::document_read_error)? )
        },
        "read_docx" => from_value::<ReadFileInput>(input).and_then(|input| {
            to_pretty_json(
                runtime::docx::read_docx(&input.path, input.offset, input.limit)
                    .map_err(runtime::document_safety::document_read_error)?,
            )
        }),
        "export_docx" => from_value::<runtime::document_export::DocxExportInput>(input)
            .and_then(|input| {
                to_pretty_json(
                    runtime::document_export::export_docx(
                        &input,
                        &context.mutation_context("export_docx"),
                        should_cancel,
                    )
                    .map_err(io_to_string)?,
                )
            }),
        "format_docx" => from_value::<runtime::document_export::DocxFormatInput>(input)
            .and_then(|input| {
                to_pretty_json(
                    runtime::document_export::format_docx(
                        &input,
                        &context.mutation_context("format_docx"),
                        should_cancel,
                    )
                    .map_err(io_to_string)?,
                )
            }),
        "read_odt" => input.get("path").and_then(Value::as_str).ok_or_else(|| "path required".to_owned())
            .and_then(|path| to_pretty_json(runtime::document_export::read_odt(path).map_err(|e| e.to_string())?)),
        "edit_docx_structure" => from_value::<runtime::document_export::DocxStructureInput>(input)
            .and_then(|input| to_pretty_json(runtime::document_export::edit_docx_structure(
                &input, &context.mutation_context("edit_docx_structure"), should_cancel,
            ).map_err(|e| e.to_string())?)),
        "remove_odt_highlight" => from_value::<runtime::document_export::OdtHighlightInput>(input)
            .and_then(|input| to_pretty_json(runtime::document_export::remove_odt_highlight(
                &input, &context.mutation_context("remove_odt_highlight"), should_cancel,
            ).map_err(|e| e.to_string())?)),
        "delete_docx_paragraphs" => from_value::<runtime::document_export::DocxDeleteParagraphsInput>(input)
            .and_then(|input| {
                to_pretty_json(runtime::document_export::delete_docx_paragraphs(
                    &input, &context.mutation_context("delete_docx_paragraphs"), should_cancel,
                ).map_err(io_to_string)?)
            }),
        "export_docx_pdf" => from_value::<runtime::document_export::DocxPdfExportInput>(input)
            .and_then(|input| {
                to_pretty_json(runtime::document_export::export_docx_pdf(
                    &input, &context.mutation_context("export_docx_pdf"), should_cancel,
                ).map_err(io_to_string)?)
            }),
        "render_docx" => from_value::<runtime::document_export::DocxRenderInput>(input)
            .and_then(|input| {
                to_pretty_json(
                    runtime::document_export::render_docx(&input, should_cancel)
                        .map_err(io_to_string)?,
                )
            }),
        "edit_docx" => from_value::<EditDocxInput>(input).and_then(|input| {
            validate_file_tool_payload_bytes(
                "edit_docx",
                &serde_json::to_string(&input.edits).map_err(|e| e.to_string())?,
            )?;
            to_pretty_json(
                runtime::docx::edit_docx(
                    &input.path,
                    &input.expected_revision,
                    &input.edits,
                    &context.mutation_context("edit_docx"),
                )
                .map_err(io_to_string)?,
            )
        }),
        "WorkspaceBatch" => workspace_batch::run(input, context, should_cancel),
        "WorkspacePatch" => workspace_patch::run(input, context, should_cancel),
        "DataQuery" | "DataPublish" => data_query::run(name, input, context, should_cancel),
        "read_files" => from_value::<ReadFilesInput>(input).and_then(|requests| run_read_files(requests, context)),
        "ReadMediaFile" => from_value::<ReadFileInput>(input).and_then(run_read_media_file),
        "read_pdf_pages" => from_value::<runtime::pdf_render::ReadPdfPagesInput>(input)
            .and_then(|input| {
                to_pretty_json(
                    runtime::pdf_render::read_pdf_pages(&input, should_cancel)
                        .map_err(io_to_string)?,
                )
            }),
        "WorkspaceLayout" => to_pretty_json(layout::layout_json()),
        "write_file" => {
            from_value::<WriteFileInput>(input).and_then(|input| run_write_file(input, context))
        }
        "write_files" => {
            from_value::<WriteFilesInput>(input).and_then(|input| run_write_files(input, context))
        }
        "append_file" => {
            from_value::<AppendFileInput>(input).and_then(|input| run_append_file(input, context))
        }
        "begin_large_write" => from_value::<BeginLargeWriteInput>(input)
            .and_then(|input| run_begin_large_write(input, context)),
        "append_write_chunk" => from_value::<AppendWriteChunkInput>(input)
            .and_then(|input| run_append_write_chunk(input, context)),
        "commit_large_write" => from_value::<LargeWriteIdInput>(input)
            .and_then(|input| run_commit_large_write(input, context)),
        "abort_large_write" => from_value::<LargeWriteIdInput>(input)
            .and_then(|input| run_abort_large_write(input, context)),
        "edit_file" => {
            from_value::<EditFileInput>(input).and_then(|input| run_edit_file(input, context))
        }
        "multi_edit" => {
            parse_multi_edit(input).and_then(|input| run_multi_edit(input, context))
        }
        "change_list" => from_value::<FileChangeListInput>(input).and_then(run_change_list),
        "change_get" => from_value::<FileChangeGetInput>(input).and_then(run_change_get),
        "change_revert" => from_value::<FileChangeRevertInput>(input)
            .and_then(|input| run_change_revert(input, context)),
        "glob_search" => from_value::<GlobSearchInputValue>(input)
            .and_then(|input| run_glob_search(input, should_cancel)),
        "grep_search" => from_value::<GrepSearchInput>(input)
            .and_then(|input| {
                let files = runtime::FileContext::new(context.session_id.as_deref());
                to_pretty_json(files.grep(&input, should_cancel).map_err(io_to_string)?)
            }),
        "memory" => from_value::<MemoryInput>(input).and_then(run_memory),
        "session_search" => from_value::<SessionSearchInput>(input).and_then(run_session_search),
        "WebFetch" => from_value::<web::WebFetchInput>(input)
            .and_then(|input| web::run_web_fetch(input, should_cancel, context)),
        "WebSearch" => from_value::<web::WebSearchInput>(input)
            .and_then(|input| web::run_web_search(input, should_cancel)),
        "LiteratureSearch" => from_value::<literature::LiteratureSearchInput>(input)
            .and_then(|input| literature::run_literature_search_with_cancel(input, should_cancel)),
        "LiteratureCitations" => from_value::<literature::LiteratureCitationsInput>(input)
            .and_then(literature::run_literature_citations),
        "RetrievalPlan" => to_pretty_json(json!({
            "status": "pending_runtime_record",
            "message": "The conversation runtime must validate and lock this turn's clue plan."
        })),
        "RetrievalCorpusSeal" => to_pretty_json(json!({
            "status": "pending_runtime_record",
            "message": "The conversation runtime must freeze the completed first-pass candidate corpus."
        })),
        "RetrievalEvidence" => to_pretty_json(json!({
            "status": "pending_runtime_record",
            "message": "The conversation runtime must validate and attach this update to its current candidate ledger."
        })),
        "RetrievalLedger" => to_pretty_json(json!({
            "status": "pending_runtime_read",
            "message": "The conversation runtime must return its current candidate ledger."
        })),
        "LiteratureSearchProtocolCreate" => {
            from_value::<literature::LiteratureSearchProtocolCreateInput>(input)
                .and_then(literature::run_literature_search_protocol_create)
        }
        "LiteratureSearchPreview" => from_value::<literature::LiteratureSearchPreviewInput>(input)
            .and_then(literature::run_literature_search_preview),
        "LiteratureSearchExecute" => from_value::<literature::LiteratureSearchExecuteInput>(input)
            .and_then(literature::run_literature_search_execute),
        "LiteratureLibraryQuery" => from_value::<literature::LibraryQuery>(input)
            .and_then(|request| literature::query_library_at(&runtime::workspace_root_from_env(), request))
            .map(|result| result.to_string()),
        "LiteratureLibraryManage" => from_value::<literature::LibraryManageInput>(input)
            .and_then(|request| literature::review_library_at(&runtime::workspace_root_from_env(), request,
                |_| Err("Library edits require interactive desktop approval".into())))
            .map(|result| result.to_string()),
        "LiteratureLibraryUpsert" => from_value::<literature::LiteratureLibraryUpsertInput>(input)
            .and_then(literature::run_literature_library_upsert),
        "LiteraturePdfDownload" => from_value::<literature::LiteraturePdfDownloadInput>(input)
            .and_then(|input| {
                literature::run_literature_pdf_download_with_cancel(input, should_cancel)
            }),
        "LiteratureBrowserDownloadTask" => {
            from_value::<literature::LiteratureBrowserDownloadTaskInput>(input)
                .and_then(literature::run_literature_browser_download_task)
        }
        "LibraryRetrieve" => from_value::<pdf_rag::LibraryRetrieveInput>(input)
            .and_then(pdf_rag::run_library_retrieve),
        "KnowledgeSearch" => from_value::<knowledge::KnowledgeSearchInput>(input)
            .and_then(knowledge::run_knowledge_search),
        "KnowledgeUpsert" => from_value::<knowledge::KnowledgeUpsertInput>(input)
            .and_then(knowledge::run_knowledge_upsert),
        "LaTeXCompile" => from_value::<LatexCompileInput>(input)
            .and_then(|input| run_latex_compile(input, should_cancel, &mut on_progress)),
        "LaTeXRender" => {
            from_value::<LatexRenderInput>(input).and_then(|input| run_latex_render(input, context))
        }
        "NotebookExecute" => from_value::<notebook::NotebookExecuteInput>(input)
            .and_then(|input| notebook::run_notebook_execute(input, should_cancel)),
        "NotebookKernel" => from_value::<notebook::NotebookKernelInput>(input)
            .and_then(notebook::run_notebook_kernel),
        "NotebookRun" => from_value::<notebook::NotebookRunInput>(input)
            .and_then(|input| notebook::run_notebook_run(input, should_cancel)),
        "NotebookSweep" => from_value::<sweep::SweepSpec>(input)
            .and_then(|spec| sweep::run_notebook_sweep(spec, should_cancel)),
        "TodoWrite" => {
            from_value::<TodoWriteInput>(input).and_then(|input| run_todo_write(input, context))
        }
        "LlmReview" => from_value::<LlmReviewInput>(input).and_then(run_llm_review),
        "Skill" => from_value::<SkillInput>(input).and_then(run_skill),
        name if collaboration::is_tool(name) => Err("collaboration requires a session-bound AgentControl host; unmanaged Agent execution has been removed".into()),
        "ToolSearch" => from_value::<ToolSearchInput>(input).and_then(run_tool_search),
        "NotebookEdit" => from_value::<NotebookEditInput>(input).and_then(run_notebook_edit),
        "Sleep" => {
            from_value::<SleepInput>(input).and_then(|input| run_sleep(input, should_cancel))
        }
        "SendUserMessage" | "Brief" => from_value::<BriefInput>(input).and_then(run_brief),
        "Config" => from_value::<ConfigInput>(input).and_then(run_config),
        "StructuredOutput" => {
            from_value::<StructuredOutputInput>(input).and_then(run_structured_output)
        }
        "REPL" => {
            from_value::<ReplInput>(input).and_then(|input| run_repl(input, should_cancel, context))
        }
        "PowerShell" => from_value::<PowerShellInput>(input)
            .and_then(|input| run_powershell(input, should_cancel, &mut on_progress, context)),
        _ => Err(format!("unsupported tool: {name}")),
    }?;
    Ok(revision_refs::annotate(context, name, output))
}

fn from_value<T: for<'de> Deserialize<'de>>(input: &Value) -> Result<T, String> {
    serde_json::from_value(input.clone()).map_err(|error| error.to_string())
}

fn run_bash(
    input: BashCommandInput,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
    context: &ToolRunContext,
) -> Result<String, String> {
    refuse_plugin_store_command(&input.command)?;
    run_json_with_workspace_audit("bash", context, || {
        serde_json::to_value(
            runtime::execute_bash_with_cancel_and_progress(input, should_cancel, |progress| {
                on_progress(managed_progress_to_tool_progress(progress));
            })
            .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())
    })
}

fn managed_progress_to_tool_progress(progress: runtime::ManagedCommandProgress) -> ToolProgress {
    let near_timeout = progress.timeout_ms.is_some_and(|timeout| {
        timeout > 0
            && (progress.elapsed_ms as f64) >= (timeout as f64 * TOOL_PROGRESS_NEAR_TIMEOUT_RATIO)
    });
    let message = if near_timeout {
        "Still running; close to timeout".to_string()
    } else {
        "Still running".to_string()
    };
    ToolProgress {
        elapsed_ms: progress.elapsed_ms,
        timeout_ms: progress.timeout_ms,
        pid: Some(progress.pid),
        stdout_tail: (!progress.stdout_tail.is_empty()).then_some(progress.stdout_tail),
        stderr_tail: (!progress.stderr_tail.is_empty()).then_some(progress.stderr_tail),
        near_timeout,
        message,
    }
}

#[allow(clippy::needless_pass_by_value)]
fn run_read_file(input: ReadFileInput, files: &runtime::FileContext) -> Result<String, String> {
    if Path::new(&input.path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pptx"))
    {
        return to_pretty_json(
            runtime::pdf_render::read_slides(&input.path, input.offset, input.limit)
                .map_err(runtime::document_safety::document_read_error)?,
        );
    }
    if Path::new(&input.path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("docx"))
    {
        return to_pretty_json(
            runtime::docx::read_docx(&input.path, input.offset, input.limit)
                .map_err(runtime::document_safety::document_read_error)?,
        );
    }
    let mut result = files.read_with_images(&input.path, input.offset, input.limit, input.refresh)
        .map_err(runtime::document_safety::document_read_error)?;
    if let runtime::ReadFileResult::Text(ref mut output) = result {
        if let Some(meta) = output.pdf_extraction.as_ref() {
            if matches!(
                meta.quality,
                runtime::PdfTextQuality::NoText | runtime::PdfTextQuality::Unconfirmed
            ) && meta.page_count.is_some()
                && runtime::pdf_render::bundled_ocr_available()
                && input.offset.is_none()
                && input.limit.is_none()
            {
                let mut candidate_pages = meta.pages_without_text.clone();
                candidate_pages.extend(meta.suspicious_pages.iter().copied());
                candidate_pages.sort_unstable();
                candidate_pages.dedup();
                let pages = candidate_pages
                    .into_iter()
                    .take(4)
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                if !pages.is_empty() {
                    if let Ok(ocr) = runtime::pdf_render::read_pdf_pages(
                        &runtime::pdf_render::ReadPdfPagesInput {
                            path: input.path.clone(),
                            pages: Some(pages),
                            dpi: None,
                            ocr: true,
                            embedded: false,
                            region: None,
                        },
                        &|| false,
                    ) {
                        let mut text = String::new();
                        for page in ocr.pages {
                            if let Some(value) = page.ocr_text {
                                if !text.is_empty() {
                                    text.push_str("\n\n");
                                }
                                text.push_str(&format!("[OCR page {}]\n{}", page.page, value));
                            }
                        }
                        if !text.is_empty() {
                            output.file.content = format!("{}\n\n{}", output.file.content, text);
                            output.pdf_extraction.as_mut().unwrap().method = format!(
                                "{}+RapidOCRLite",
                                output.pdf_extraction.as_ref().unwrap().method
                            );
                            output.pdf_extraction.as_mut().unwrap().verification_hint.push_str(" Machine OCR is fallible; verify figures, digits and formulas against rendered pages.");
                        }
                    }
                }
            }
        }
    }
    to_pretty_json(result)
}

#[allow(clippy::needless_pass_by_value)]
fn run_read_files(input: ReadFilesInput, context: &ToolRunContext) -> Result<String, String> {
    if input.requests.is_empty() {
        return Err("read_files requires at least one request".to_string());
    }
    if input.requests.len() > MAX_BATCH_READ_FILES {
        return Err(format!(
            "read_files accepts at most {MAX_BATCH_READ_FILES} requests per call"
        ));
    }

    let files = runtime::FileContext::new(context.session_id.as_deref());
    let results = parallel_windows(input.requests, |request| {
        let path = request.path.clone();
        match run_read_file(request, &files) {
            Ok(output) => {
                let value = serde_json::from_str::<Value>(&output).unwrap_or(Value::String(output));
                json!({ "path": path, "ok": true, "result": value })
            }
            Err(error) => json!({ "path": path, "ok": false, "error": error }),
        }
    });
    let succeeded = results
        .iter()
        .filter(|result| result.get("ok").and_then(Value::as_bool) == Some(true))
        .count();
    to_pretty_json(json!({
        "requested": results.len(),
        "readMetrics": files.metrics(),
        "succeeded": succeeded,
        "failed": results.len().saturating_sub(succeeded),
        "results": results
    }))
}

/// Both batch tools preserve request order, per-window errors, and the project
/// binding. No writer ever runs here. Callers cap the input at 16 windows.
fn parallel_windows<T: Send>(items: Vec<T>, read: impl Fn(T) -> Value + Sync) -> Vec<Value> {
    // A script wave already runs up to four native workers. Keep nested
    // windows on this worker to share its scope, deadline and FileContext.
    if runtime::data_script::workspace_active() {
        return items.into_iter().map(read).collect();
    }
    let project = runtime::active_project_execution_context();
    std::thread::scope(|scope| {
        let read = &read;
        items
            .into_iter()
            .map(|item| {
                let project = project.clone();
                scope.spawn(move || match project {
                    Some(binding) => {
                        runtime::with_project_execution_context(&binding, || read(item))
                    }
                    None => read(item),
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| json!({"ok":false,"error":"read worker panicked"}))
            })
            .collect()
    })
}

#[allow(clippy::needless_pass_by_value)]
fn run_read_media_file(input: ReadFileInput) -> Result<String, String> {
    let output =
        to_pretty_json(read_file_with_images(&input.path, None, None).map_err(io_to_string)?)?;
    let parsed =
        serde_json::from_str::<serde_json::Value>(&output).map_err(|error| error.to_string())?;
    if parsed.get("type").and_then(Value::as_str) != Some("image") {
        return Err(format!(
            "ReadMediaFile only accepts supported image media; `{}` was returned as another file type",
            parsed.get("type").and_then(Value::as_str).unwrap_or("unknown")
        ));
    }
    Ok(output)
}

fn validate_file_tool_payload_bytes(tool: &str, content: &str) -> Result<(), String> {
    if content.len() <= MAX_FILE_TOOL_PAYLOAD_BYTES {
        return Ok(());
    }
    Err(format!(
        "{tool} content is {} bytes, above the {MAX_FILE_TOOL_PAYLOAD_BYTES}-byte per-call safety limit. Use begin_large_write, ordered append_write_chunk calls, and commit_large_write. No destination file was changed.",
        content.len()
    ))
}

fn compact_write_output(output: runtime::WriteFileOutput, staged: bool) -> Result<String, String> {
    let (added_lines, removed_lines) = patch_line_counts(&output.structured_patch);
    to_pretty_json(json!({
        "ok": true,
        "type": output.kind,
        "filePath": output.file_path,
        "bytes": output.bytes,
        "lines": output.lines,
        "revision": output.revision,
        "changeId": output.change_id,
        "staged": staged,
        "diff_summary": {
            "hunks": output.structured_patch.len(),
            "addedLines": added_lines,
            "removedLines": removed_lines,
        }
    }))
}

fn patch_line_counts(patch: &[StructuredPatchHunk]) -> (usize, usize) {
    let added = patch.iter().map(|hunk| hunk.new_lines).sum();
    let removed = patch.iter().map(|hunk| hunk.old_lines).sum();
    (added, removed)
}

#[allow(clippy::needless_pass_by_value)]
fn run_write_file(mut input: WriteFileInput, context: &ToolRunContext) -> Result<String, String> {
    revision_refs::expand(context, &input.path, &mut input.expected_revision)?;
    validate_file_tool_payload_bytes("write_file", &input.content)?;
    compact_write_output(
        write_file_with_context_expected(
            &input.path,
            &input.content,
            Some(&input.expected_revision),
            &context.mutation_context("write_file"),
        )
        .map_err(io_to_string)?,
        false,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_write_files(mut input: WriteFilesInput, context: &ToolRunContext) -> Result<String, String> {
    if input.files.is_empty() || input.files.len() > MAX_BATCH_WRITE_FILES {
        return Err(format!(
            "write_files requires 1-{MAX_BATCH_WRITE_FILES} files; received {}. No files were changed.",
            input.files.len()
        ));
    }

    // The runtime already normalizes aliases and preflights every revision
    // *under the destination locks*. Do not read every file again up here.
    for file in &mut input.files {
        revision_refs::expand(context, &file.path, &mut file.expected_revision)?;
        validate_file_tool_payload_bytes("write_files", &file.content)?;
    }
    let requests = input
        .files
        .into_iter()
        .map(|file| BatchWriteRequest {
            path: file.path,
            content: file.content,
            expected_revision: file.expected_revision,
        })
        .collect::<Vec<_>>();
    let output =
        write_files_with_context_expected(&requests, &context.mutation_context("write_files"))
            .map_err(io_to_string)?;
    let mut results = Vec::with_capacity(output.files.len());
    for output in output.files {
        let (added_lines, removed_lines) = patch_line_counts(&output.structured_patch);
        results.push(json!({
            "ok": true,
            "type": output.kind,
            "filePath": output.file_path,
            "bytes": output.bytes,
            "lines": output.lines,
            "revision": output.revision,
            "changeId": output.change_id,
            "diff_summary": {
                "hunks": output.structured_patch.len(),
                "addedLines": added_lines,
                "removedLines": removed_lines,
            }
        }));
    }
    to_pretty_json(json!({
        "ok": true,
        "atomicPreflight": true,
        "rollbackOnPublishFailure": true,
        "batchId": output.batch_id,
        "written": results.len(),
        "results": results,
    }))
}

#[allow(clippy::needless_pass_by_value)]
fn run_append_file(mut input: AppendFileInput, context: &ToolRunContext) -> Result<String, String> {
    revision_refs::expand(context, &input.path, &mut input.expected_revision)?;
    validate_file_tool_payload_bytes("append_file", &input.content)?;
    let output = append_file_with_context_expected(
        &input.path,
        &input.content,
        // Defaulting to `true` made a mistyped path succeed: instead of an
        // error, a second file appeared and the call reported `created:
        // true`, which nothing forces the caller to read. In the documented
        // long-artifact flow the scaffold is written first, so the target
        // always exists and this default is never the one that is wanted —
        // its only practical effect was turning typos into silent successes.
        input.create_if_missing.unwrap_or(false),
        Some(&input.expected_revision),
        &context.mutation_context("append_file"),
    )
    .map_err(io_to_string)?;
    let (added_lines, removed_lines) = patch_line_counts(&output.structured_patch);
    to_pretty_json(json!({
        "ok": true,
        "type": output.kind,
        "filePath": output.file_path,
        "created": output.created,
        "appendedChars": output.appended_chars,
        "appendedBytes": output.appended_bytes,
        "totalChars": output.total_chars,
        "totalLines": output.total_lines,
        "revision": output.revision,
        "changeId": output.change_id,
        "diff_summary": {
            "hunks": output.structured_patch.len(),
            "addedLines": added_lines,
            "removedLines": removed_lines,
        }
    }))
}

#[allow(clippy::needless_pass_by_value)]
fn run_begin_large_write(
    mut input: BeginLargeWriteInput,
    context: &ToolRunContext,
) -> Result<String, String> {
    revision_refs::expand(context, &input.path, &mut input.expected_revision)?;
    if input.estimated_bytes < MIN_STAGED_WRITE_ESTIMATED_BYTES {
        return Err(format!(
            "estimated final size is {} bytes, below the {MIN_STAGED_WRITE_ESTIMATED_BYTES}-byte staged-write threshold. Use write_file or write_files; no staging transaction was created.",
            input.estimated_bytes
        ));
    }
    to_pretty_json(
        begin_large_write(
            &input.path,
            &input.expected_revision,
            &context.mutation_context("begin_large_write"),
        )
        .map_err(io_to_string)?,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_append_write_chunk(
    input: AppendWriteChunkInput,
    context: &ToolRunContext,
) -> Result<String, String> {
    validate_file_tool_payload_bytes("append_write_chunk", &input.content)?;
    to_pretty_json(
        append_write_chunk(
            &input.write_id,
            input.sequence,
            &input.content,
            &context.mutation_context("append_write_chunk"),
        )
        .map_err(io_to_string)?,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_commit_large_write(
    input: LargeWriteIdInput,
    context: &ToolRunContext,
) -> Result<String, String> {
    compact_write_output(
        commit_large_write(
            &input.write_id,
            &context.mutation_context("commit_large_write"),
        )
        .map_err(io_to_string)?,
        true,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_abort_large_write(
    input: LargeWriteIdInput,
    context: &ToolRunContext,
) -> Result<String, String> {
    to_pretty_json(
        abort_large_write(
            &input.write_id,
            &context.mutation_context("abort_large_write"),
        )
        .map_err(io_to_string)?,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_edit_file(mut input: EditFileInput, context: &ToolRunContext) -> Result<String, String> {
    revision_refs::expand(context, &input.path, &mut input.expected_revision)?;
    let output = edit_file_with_context_expected(
        &input.path,
        &input.old_string,
        &input.new_string,
        input.replace_all.unwrap_or(false),
        Some(&input.expected_revision),
        &context.mutation_context("edit_file"),
    )
    .map_err(io_to_string)?;
    let added_lines = output
        .structured_patch
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.starts_with('+'))
        .count();
    let removed_lines = output
        .structured_patch
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.starts_with('-'))
        .count();
    let mut result = json!({
        "ok": true,
        "changeId": output.change_id,
        "revision": output.revision,
        "diff_summary": {
            "filePath": output.file_path,
            "replacements": output.replacements,
            "replaceAll": output.replace_all,
            "hunks": output.structured_patch.len(),
            "addedLines": added_lines,
            "removedLines": removed_lines,
        },
    });
    if input.include_content.unwrap_or(false) {
        result["content"] = Value::String(output.updated_file);
    }
    to_pretty_json(result)
}

// Keep malformed edit payloads out of error messages: they can contain a
// whole manuscript. Locate the failing operation without guessing its text.
fn parse_multi_edit(input: &Value) -> Result<MultiEditInput, String> {
    let Some(edits) = input.get("edits").and_then(Value::as_array) else {
        return Err("edits must be an array of {old_string,new_string}, not encoded text".into());
    };
    from_value(input).map_err(|error| {
        for (index, item) in edits.iter().enumerate() {
            for field in ["old_string", "new_string"] {
                if !item.get(field).is_some_and(Value::is_string) {
                    return format!("edit {}: missing or invalid string `{field}`", index + 1);
                }
            }
            if item
                .get("replace_all")
                .is_some_and(|v| !v.is_null() && !v.is_boolean())
            {
                return format!("edit {}: replace_all must be boolean", index + 1);
            }
        }
        error
    })
}

#[allow(clippy::needless_pass_by_value)]
fn run_multi_edit(mut input: MultiEditInput, context: &ToolRunContext) -> Result<String, String> {
    revision_refs::expand(context, &input.path, &mut input.expected_revision)?;
    let edits = input
        .edits
        .into_iter()
        .map(|edit| MultiEditOperation {
            old_string: edit.old_string,
            new_string: edit.new_string,
            replace_all: edit.replace_all.unwrap_or(false),
        })
        .collect::<Vec<_>>();
    to_pretty_json(
        multi_edit_file_with_context_expected(
            &input.path,
            &edits,
            Some(&input.expected_revision),
            &context.mutation_context("multi_edit"),
        )
        .map_err(io_to_string)?,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_change_list(input: FileChangeListInput) -> Result<String, String> {
    to_pretty_json(list_file_changes(input).map_err(io_to_string)?)
}

#[allow(clippy::needless_pass_by_value)]
fn run_change_get(input: FileChangeGetInput) -> Result<String, String> {
    to_pretty_json(get_file_change(input).map_err(io_to_string)?)
}

#[allow(clippy::needless_pass_by_value)]
fn run_change_revert(
    input: FileChangeRevertInput,
    context: &ToolRunContext,
) -> Result<String, String> {
    to_pretty_json(
        revert_file_change(input, &context.mutation_context("change_revert"))
            .map_err(io_to_string)?,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_glob_search(
    input: GlobSearchInputValue,
    should_cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    to_pretty_json(
        glob_search_with_cancel(&input.pattern, input.path.as_deref(), should_cancel)
            .map_err(io_to_string)?,
    )
}

#[allow(clippy::needless_pass_by_value)]
fn run_memory(input: MemoryInput) -> Result<String, String> {
    use runtime::HotMemoryTarget;

    let workspace = runtime::workspace_root_from_env();
    let project_scope = runtime::project_scope(&workspace);
    let scope = match input.scope.as_deref().unwrap_or("project") {
        "global" => "global".to_string(),
        "project" => project_scope.clone(),
        other => return Err(format!("unsupported memory scope `{other}`")),
    };
    let source = input.source.as_deref().unwrap_or("assistant_tool");
    let target = input
        .target
        .as_deref()
        .unwrap_or("memory")
        .parse::<HotMemoryTarget>()?;

    if matches!(input.action.as_str(), "add" | "replace" | "remove")
        && runtime::memory_write_approval_enabled()
    {
        let pending = runtime::new_pending_write(
            &input.action,
            target,
            input.content,
            input.old_text,
            source,
            &scope,
            input.expires_at,
        );
        return to_pretty_json(runtime::stage_memory_write(pending)?);
    }

    let result = match input.action.as_str() {
        "add" => to_pretty_json(runtime::add_hot_memory(
            target,
            input.content.as_deref().unwrap_or_default(),
            source,
            &scope,
            input.expires_at.as_deref(),
        )?),
        "replace" => to_pretty_json(runtime::replace_hot_memory(
            target,
            input.old_text.as_deref().unwrap_or_default(),
            input.content.as_deref().unwrap_or_default(),
            source,
            &scope,
            input.expires_at.as_deref(),
        )?),
        "remove" => to_pretty_json(runtime::remove_hot_memory(
            target,
            input.old_text.as_deref().unwrap_or_default(),
            &scope,
        )?),
        "list" => to_pretty_json(runtime::load_hot_memory(&workspace)?),
        "pending" => to_pretty_json(runtime::list_pending_for_scope(&project_scope)?),
        other => Err(format!("unsupported memory action `{other}`")),
    };
    result
}

#[allow(clippy::needless_pass_by_value)]
fn run_session_search(input: SessionSearchInput) -> Result<String, String> {
    let time_start_ms = input
        .time_start
        .as_deref()
        .map(runtime::session_search_date_millis)
        .transpose()?;
    let time_end_ms = input
        .time_end
        .as_deref()
        .map(runtime::session_search_date_millis)
        .transpose()?
        .map(|start_of_day| start_of_day.saturating_add(86_400_000 - 1));
    to_pretty_json(runtime::search_sessions_filtered(
        &runtime::sessions_dir_from_env(),
        input.query.as_deref(),
        input.session_id.as_deref(),
        input.limit.unwrap_or(3).clamp(1, 20),
        input.window.unwrap_or(5).clamp(1, 30),
        runtime::SessionSearchFilter {
            time_start_ms,
            time_end_ms,
            prefer_recent: input.prefer_recent.unwrap_or(false),
        },
    )?)
}

fn run_todo_write(input: TodoWriteInput, context: &ToolRunContext) -> Result<String, String> {
    to_pretty_json(execute_todo_write(input, context)?)
}

fn run_skill(input: SkillInput) -> Result<String, String> {
    to_pretty_json(execute_skill(input)?)
}

fn run_tool_search(input: ToolSearchInput) -> Result<String, String> {
    to_pretty_json(execute_tool_search(input))
}

fn run_notebook_edit(input: NotebookEditInput) -> Result<String, String> {
    to_pretty_json(execute_notebook_edit(input)?)
}

fn run_sleep(input: SleepInput, should_cancel: &dyn Fn() -> bool) -> Result<String, String> {
    to_pretty_json(execute_sleep(input, should_cancel)?)
}

fn run_brief(input: BriefInput) -> Result<String, String> {
    to_pretty_json(execute_brief(input)?)
}

fn run_config(input: ConfigInput) -> Result<String, String> {
    to_pretty_json(execute_config(input)?)
}

fn run_structured_output(input: StructuredOutputInput) -> Result<String, String> {
    to_pretty_json(execute_structured_output(input))
}

fn run_latex_compile(
    input: LatexCompileInput,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> Result<String, String> {
    to_pretty_json(execute_latex_compile(input, should_cancel, on_progress)?)
}

fn run_latex_render(input: LatexRenderInput, context: &ToolRunContext) -> Result<String, String> {
    run_json_with_workspace_audit("LaTeXRender", context, || {
        serde_json::to_value(execute_latex_render(input)).map_err(|error| error.to_string())
    })
}

/// Shell tools cannot be confined by path, so a command that names the
/// project's plugin store is refused before it runs (see
/// `runtime::plugins::command_names_plugin_store` for what this does not catch).
fn refuse_plugin_store_command(command: &str) -> Result<(), String> {
    if runtime::plugins::command_names_plugin_store(command) {
        Err(runtime::plugins::PLUGIN_STORE_REFUSAL.to_string())
    } else {
        Ok(())
    }
}

fn run_repl(
    input: ReplInput,
    should_cancel: &dyn Fn() -> bool,
    context: &ToolRunContext,
) -> Result<String, String> {
    refuse_plugin_store_command(&input.code)?;
    run_json_with_workspace_audit("REPL", context, || {
        serde_json::to_value(execute_repl(input, should_cancel)?).map_err(|error| error.to_string())
    })
}

fn run_powershell(
    input: PowerShellInput,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
    context: &ToolRunContext,
) -> Result<String, String> {
    refuse_plugin_store_command(&input.command)?;
    run_json_with_workspace_audit("PowerShell", context, || {
        serde_json::to_value(
            execute_powershell_with_cancel(input, should_cancel, on_progress)
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())
    })
}

fn to_pretty_json<T: serde::Serialize>(value: T) -> Result<String, String> {
    serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
}

#[allow(clippy::needless_pass_by_value)]
fn io_to_string(error: std::io::Error) -> String {
    error.to_string()
}

fn is_symlink(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

#[derive(Debug, Clone)]
struct WorkspaceTextSnapshot {
    files: BTreeMap<PathBuf, String>,
}

#[derive(Debug, Clone)]
struct AuditedWorkspaceChange {
    record: FileChangeRecord,
    before: Option<String>,
    after: Option<String>,
}

fn run_json_with_workspace_audit(
    tool_name: &str,
    context: &ToolRunContext,
    run: impl FnOnce() -> Result<Value, String>,
) -> Result<String, String> {
    let before = capture_workspace_text_snapshot().ok();
    let mut output = run()?;
    if let Some(mut before) = before {
        if let Ok(after) = scan_workspace_text(Some(&mut before)) {
            let changes = record_workspace_snapshot_changes(tool_name, context, before, after);
            inject_workspace_audit_changes(&mut output, &changes, context);
        }
    }
    to_pretty_json(output)
}

fn capture_workspace_text_snapshot() -> std::io::Result<WorkspaceTextSnapshot> {
    scan_workspace_text(None)
}

// Verify bytes even on same-size, same-mtime saves. The second pass drops
// unchanged entries immediately instead of retaining two full content maps.
fn scan_workspace_text(
    mut before: Option<&mut WorkspaceTextSnapshot>,
) -> std::io::Result<WorkspaceTextSnapshot> {
    let root = workspace_root_for_audit()?;
    let mut files = BTreeMap::new();
    let mut scratch = String::new();
    let mut seen = 0;
    collect_workspace_text_files(&root, &mut seen, &mut |path, size| {
        use std::io::Read;
        scratch.clear();
        scratch.reserve(size);
        if fs::File::open(&path)
            .and_then(|mut file| file.read_to_string(&mut scratch))
            .is_err()
        {
            return false;
        }
        let canonical = runtime::canonicalize(&path).unwrap_or(path);
        if let Some(previous) = before.as_deref_mut() {
            if previous.files.get(&canonical) == Some(&scratch) {
                previous.files.remove(&canonical);
                return true;
            }
        }
        files.insert(canonical, std::mem::take(&mut scratch));
        true
    })?;
    Ok(WorkspaceTextSnapshot { files })
}

fn workspace_root_for_audit() -> std::io::Result<PathBuf> {
    runtime::canonicalize(runtime::workspace_root_from_env())
}

fn collect_workspace_text_files(
    dir: &Path,
    seen: &mut usize,
    visit: &mut impl FnMut(PathBuf, usize) -> bool,
) -> std::io::Result<()> {
    if *seen >= WORKSPACE_AUDIT_MAX_FILES {
        return Ok(());
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return Ok(()),
        Err(error) => return Err(error),
    };

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            if should_skip_audit_dir(&path) {
                continue;
            }
            collect_workspace_text_files(&path, seen, visit)?;
            if *seen >= WORKSPACE_AUDIT_MAX_FILES {
                break;
            }
            continue;
        }
        if !file_type.is_file() || !is_auditable_text_path(&path) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.len() > WORKSPACE_AUDIT_MAX_FILE_BYTES {
            continue;
        }
        if visit(path, metadata.len() as usize) {
            *seen += 1;
        }
        if *seen >= WORKSPACE_AUDIT_MAX_FILES {
            return Ok(());
        }
    }
    Ok(())
}

fn should_skip_audit_dir(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    WORKSPACE_AUDIT_IGNORED_DIRS
        .iter()
        .any(|ignored| name.eq_ignore_ascii_case(ignored))
}

fn is_auditable_text_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            WORKSPACE_AUDIT_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
        .unwrap_or(false)
}

fn record_workspace_snapshot_changes(
    tool_name: &str,
    context: &ToolRunContext,
    mut before: WorkspaceTextSnapshot,
    mut after: WorkspaceTextSnapshot,
) -> Vec<AuditedWorkspaceChange> {
    let mut paths = before.files.keys().cloned().collect::<BTreeSet<_>>();
    paths.extend(after.files.keys().cloned());

    let mutation_context = context.mutation_context(tool_name);
    let mut changes = Vec::new();
    for path in paths {
        let before_content = before.files.remove(&path);
        let after_content = after.files.remove(&path);
        if before_content == after_content {
            continue;
        }
        let operation = match (before_content.as_ref(), after_content.as_ref()) {
            (None, Some(_)) => FileChangeOperation::Create,
            (Some(_), None) => FileChangeOperation::Delete,
            (Some(_), Some(_)) => FileChangeOperation::Update,
            (None, None) => continue,
        };
        let original = before_content.as_deref().unwrap_or("");
        let updated = after_content.as_deref().unwrap_or("");
        let structured_patch = make_audit_patch(original, updated);
        let unified_diff = make_audit_unified_diff(&display_audit_path(&path), original, updated);
        let Ok(record) = record_text_file_change(
            &mutation_context,
            &path,
            operation,
            before_content.as_deref(),
            after_content.as_deref(),
            structured_patch,
            unified_diff,
            None,
        ) else {
            continue;
        };
        if let Some(record) = record {
            changes.push(AuditedWorkspaceChange {
                record,
                before: before_content,
                after: after_content,
            });
        }
    }
    changes
}

fn inject_workspace_audit_changes(
    output: &mut Value,
    changes: &[AuditedWorkspaceChange],
    context: &ToolRunContext,
) {
    if changes.is_empty() {
        return;
    }
    let Some(object) = output.as_object_mut() else {
        return;
    };

    let changes_entry = object.entry("changes").or_insert_with(|| json!({}));
    if !changes_entry.is_object() {
        *changes_entry = json!({});
    }
    let Some(changes_object) = changes_entry.as_object_mut() else {
        return;
    };

    let mut change_ids = Vec::new();
    for change in changes {
        let path = change.record.path.clone();
        change_ids.push(Value::String(change.record.change_id.clone()));
        let mut result = audited_change_json(change);
        revision_refs::attach(context, &path, &mut result);
        changes_object.insert(path, result);
    }
    if changes.len() == 1 {
        object.insert(
            "changeId".to_string(),
            Value::String(changes[0].record.change_id.clone()),
        );
    }
    object.insert("changeIds".to_string(), Value::Array(change_ids));
}

/// A shell command that rewrites a file invalidates every revision token the
/// model is holding for it, and `bash` used to report the change without
/// issuing a replacement token. The only remaining supplier was a full
/// `read_file`, so a model that skipped the re-read had nothing valid to pass
/// as `expected_revision` — and a fabricated 64-hex token fails the check every
/// time. The post-command snapshot already holds the exact bytes now on disk,
/// so hand back the revision they hash to.
fn audited_change_json(change: &AuditedWorkspaceChange) -> Value {
    match (change.before.as_ref(), change.after.as_ref()) {
        (None, Some(after)) => json!({
            "type": "add",
            "content": after,
            "changeId": change.record.change_id,
            "revision": runtime::content_revision(after.as_bytes()),
        }),
        (Some(before), None) => json!({
            "type": "delete",
            "content": before,
            "changeId": change.record.change_id,
            "revision": runtime::ABSENT_FILE_REVISION,
        }),
        (Some(_), Some(after)) => json!({
            "type": "update",
            "unified_diff": change.record.unified_diff,
            "changeId": change.record.change_id,
            "revision": runtime::content_revision(after.as_bytes()),
        }),
        (None, None) => json!({}),
    }
}

fn make_audit_patch(original: &str, updated: &str) -> Vec<StructuredPatchHunk> {
    if original == updated {
        return Vec::new();
    }

    let original_lines = original.lines().collect::<Vec<_>>();
    let updated_lines = updated.lines().collect::<Vec<_>>();
    let mut start = 0usize;
    while start < original_lines.len()
        && start < updated_lines.len()
        && original_lines[start] == updated_lines[start]
    {
        start += 1;
    }

    let mut old_end = original_lines.len();
    let mut new_end = updated_lines.len();
    while old_end > start
        && new_end > start
        && original_lines[old_end - 1] == updated_lines[new_end - 1]
    {
        old_end -= 1;
        new_end -= 1;
    }

    let mut lines = Vec::new();
    for line in &original_lines[start..old_end] {
        lines.push(format!("-{line}"));
    }
    for line in &updated_lines[start..new_end] {
        lines.push(format!("+{line}"));
    }

    vec![StructuredPatchHunk {
        old_start: start + 1,
        old_lines: old_end.saturating_sub(start),
        new_start: start + 1,
        new_lines: new_end.saturating_sub(start),
        lines,
    }]
}

fn make_audit_unified_diff(file_path: &str, original: &str, updated: &str) -> String {
    let hunks = make_audit_patch(original, updated);
    if hunks.is_empty() {
        return String::new();
    }

    let mut diff = format!("--- {file_path}\n+++ {file_path}");
    for hunk in hunks {
        diff.push('\n');
        diff.push_str(&format!(
            "@@ -{} +{} @@",
            audit_unified_range(hunk.old_start, hunk.old_lines),
            audit_unified_range(hunk.new_start, hunk.new_lines),
        ));
        for line in hunk.lines {
            diff.push('\n');
            diff.push_str(&line);
        }
    }
    diff
}

fn audit_unified_range(start: usize, lines: usize) -> String {
    if lines == 1 {
        start.to_string()
    } else {
        format!("{start},{lines}")
    }
}

fn display_audit_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[derive(Debug, Clone, Deserialize)]
struct ReadFileInput {
    #[serde(default)]
    refresh: bool,
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EditDocxInput {
    path: String,
    expected_revision: String,
    edits: Vec<runtime::docx::DocxTextEdit>,
}

#[derive(Debug, Deserialize)]
struct ReadFilesInput {
    requests: Vec<ReadFileInput>,
}

#[derive(Debug, Deserialize)]
struct WriteFileInput {
    path: String,
    content: String,
    expected_revision: String,
}

#[derive(Debug, Deserialize)]
struct WriteFilesInput {
    files: Vec<WriteFileInput>,
}

#[derive(Debug, Deserialize)]
struct AppendFileInput {
    path: String,
    content: String,
    create_if_missing: Option<bool>,
    expected_revision: String,
}

#[derive(Debug, Deserialize)]
struct BeginLargeWriteInput {
    path: String,
    expected_revision: String,
    estimated_bytes: usize,
}

#[derive(Debug, Deserialize)]
struct AppendWriteChunkInput {
    write_id: String,
    sequence: usize,
    content: String,
}

#[derive(Debug, Deserialize)]
struct LargeWriteIdInput {
    write_id: String,
}

#[derive(Debug, Deserialize)]
struct EditFileInput {
    path: String,
    old_string: String,
    new_string: String,
    replace_all: Option<bool>,
    include_content: Option<bool>,
    expected_revision: String,
}

#[derive(Debug, Deserialize)]
struct MultiEditInput {
    path: String,
    edits: Vec<MultiEditItemInput>,
    expected_revision: String,
}

#[derive(Debug, Deserialize)]
struct MultiEditItemInput {
    old_string: String,
    new_string: String,
    replace_all: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct GlobSearchInputValue {
    pattern: String,
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MemoryInput {
    action: String,
    target: Option<String>,
    content: Option<String>,
    old_text: Option<String>,
    scope: Option<String>,
    source: Option<String>,
    expires_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SessionSearchInput {
    query: Option<String>,
    session_id: Option<String>,
    limit: Option<usize>,
    window: Option<usize>,
    time_start: Option<String>,
    time_end: Option<String>,
    prefer_recent: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct TodoWriteInput {
    todos: Vec<TodoItem>,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
struct TodoItem {
    content: String,
    #[serde(rename = "activeForm")]
    active_form: String,
    status: TodoStatus,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Debug, Deserialize)]
struct SkillInput {
    skill: String,
    args: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ToolSearchInput {
    query: String,
    max_results: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct NotebookEditInput {
    notebook_path: String,
    cell_id: Option<String>,
    new_source: Option<String>,
    cell_type: Option<NotebookCellType>,
    edit_mode: Option<NotebookEditMode>,
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum NotebookCellType {
    Code,
    Markdown,
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum NotebookEditMode {
    Replace,
    Insert,
    Delete,
}

#[derive(Debug, Deserialize)]
struct SleepInput {
    duration_ms: u64,
}

#[derive(Debug, Deserialize)]
struct BriefInput {
    message: String,
    attachments: Option<Vec<String>>,
    status: BriefStatus,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum BriefStatus {
    Normal,
    Proactive,
}

#[derive(Debug, Deserialize)]
struct ConfigInput {
    setting: String,
    value: Option<ConfigValue>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ConfigValue {
    String(String),
    Bool(bool),
    Number(f64),
}

#[derive(Debug, Deserialize)]
#[serde(transparent)]
struct StructuredOutputInput(BTreeMap<String, Value>);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LatexCompileInput {
    input_path: String,
    output_path: Option<String>,
    compiler: Option<String>,
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LatexRenderInput {
    template_path: String,
    data_path: String,
    output_path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatexCompileOutput {
    pub success: bool,
    pub input_path: String,
    pub output_path: String,
    pub engine: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub interrupted: bool,
    pub timed_out: bool,
    pub duration_ms: u128,
    pub return_code_interpretation: Option<String>,
    pub diagnostics: Vec<LatexDiagnostic>,
    pub repair_guidance: Option<String>,
    pub pdf_state: LatexPdfState,
    pub root_source_hash: String,
    pub pdf_hash: Option<String>,
    pub compiled_at_unix_ms: u128,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatexDiagnostic {
    pub severity: String,
    pub code: String,
    pub message: String,
    pub file_path: Option<String>,
    pub line: Option<u32>,
}

/// Provenance state for the PDF selected after a LaTeX compile attempt.
/// `stale` is deliberately distinct from `partial`: it means a PDF exists but
/// was not produced or changed by this invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LatexPdfState {
    Fresh,
    Partial,
    Stale,
    Missing,
}

/// Desktop and agent callers share this compile request. Agents keep the
/// strict default (`continue_on_error: false`) through their tool schema.
#[derive(Debug, Clone)]
pub struct LatexCompileRequest {
    pub input_path: PathBuf,
    pub output_path: PathBuf,
    pub compiler: Option<String>,
    /// Overrides the engine `latexmk` is asked for. Detection reads the source
    /// (`% !TeX program`, unicode packages), which is right often enough to be
    /// the default and wrong often enough to need a way out.
    pub engine: Option<String>,
    pub timeout_ms: Option<u64>,
    pub clean_cache: bool,
    pub continue_on_error: bool,
}

const DEFAULT_LATEX_COMPILE_TIMEOUT_MS: u64 = 600_000;
const LATEX_COMPILE_TIMEOUT_ENV: &str = "SOMNIQ_LATEX_COMPILE_TIMEOUT_MS";

fn latex_compile_timeout_ms(timeout: Option<u64>) -> u64 {
    timeout
        .filter(|value| *value > 0)
        .or_else(|| {
            runtime::execution_env_var_os(LATEX_COMPILE_TIMEOUT_ENV)
                .and_then(|value| value.to_str()?.trim().parse::<u64>().ok())
                .filter(|value| *value > 0)
        })
        .unwrap_or(DEFAULT_LATEX_COMPILE_TIMEOUT_MS)
}

/// One budget for the whole build, including engine fallback and cache recovery.
struct LatexCompileBudget {
    started: Instant,
    timeout: Duration,
}

impl LatexCompileBudget {
    fn remaining(&self) -> Duration {
        self.timeout.saturating_sub(self.started.elapsed())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LatexRenderOutput {
    template_path: String,
    data_path: String,
    output_path: String,
    rendered_chars: usize,
}

#[derive(Debug, Deserialize)]
struct ReplInput {
    code: String,
    language: String,
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct PowerShellInput {
    command: String,
    timeout: Option<u64>,
    description: Option<String>,
    run_in_background: Option<bool>,
}

#[derive(Debug, Serialize)]
struct TodoWriteOutput {
    #[serde(rename = "oldTodos")]
    old_todos: Vec<TodoItem>,
    #[serde(rename = "newTodos")]
    new_todos: Vec<TodoItem>,
    #[serde(rename = "verificationNudgeNeeded")]
    verification_nudge_needed: Option<bool>,
}

#[derive(Debug, Serialize)]
struct SkillOutput {
    skill: String,
    path: String,
    args: Option<String>,
    description: Option<String>,
    prompt: String,

    /// v0.4.8: per-skill slice of `runtime::ExtractionReport`. `None` for
    /// filesystem skills (no bundled helpers) or when startup eager-extract
    /// was bypassed (test code).
    #[serde(rename = "helperReport", skip_serializing_if = "Option::is_none")]
    helper_report: Option<SkillHelperReport>,
}

#[derive(Debug, Serialize)]
struct SkillHelperReport {
    /// Absolute path to the cache root (set as `$ARIS_CACHE_DIR` at startup).
    /// `None` iff `runtime::ExtractionReport.hard_error` — helpers unavailable.
    #[serde(rename = "cacheDir", skip_serializing_if = "Option::is_none")]
    cache_dir: Option<String>,

    /// True iff `cache_dir.is_some() && failed_helpers.is_empty()`.
    /// False under partial failure even if `cache_dir` is set.
    #[serde(rename = "cacheUsable")]
    cache_usable: bool,

    /// Helpers visible to this skill (shared `tools/*` + skill-local +
    /// always-extracted `shared-references/*`). Absolute paths.
    #[serde(rename = "availableHelpers")]
    available_helpers: Vec<HelperEntry>,

    /// Helpers from BUNDLED_RESOURCES that failed to extract.
    /// v0.4.8 scope: extraction-failure slice. NOT "SKILL.md references that
    /// aren't bundled" — that static inference is deferred to v0.5.0.
    #[serde(rename = "failedHelpers")]
    failed_helpers: Vec<HelperEntry>,
}

#[derive(Debug, Serialize)]
struct HelperEntry {
    /// Bundle key (e.g., "tools/arxiv_fetch.py", "skills/render-html/scripts/render_html.py").
    key: String,
    /// Absolute path where the helper lives, or where it would have lived if missing.
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct ToolSearchOutput {
    matches: Vec<String>,
    query: String,
    normalized_query: String,
    #[serde(rename = "total_deferred_tools")]
    total_deferred_tools: usize,
    #[serde(rename = "pending_mcp_servers")]
    pending_mcp_servers: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
struct NotebookEditOutput {
    new_source: String,
    cell_id: Option<String>,
    cell_type: Option<NotebookCellType>,
    language: String,
    edit_mode: String,
    error: Option<String>,
    notebook_path: String,
    original_file: String,
    updated_file: String,
}

#[derive(Debug, Serialize)]
struct SleepOutput {
    duration_ms: u64,
    message: String,
}

#[derive(Debug, Serialize)]
struct BriefOutput {
    message: String,
    attachments: Option<Vec<ResolvedAttachment>>,
    #[serde(rename = "sentAt")]
    sent_at: String,
}

#[derive(Debug, Serialize)]
struct ResolvedAttachment {
    path: String,
    size: u64,
    #[serde(rename = "isImage")]
    is_image: bool,
}

#[derive(Debug, Serialize)]
struct ConfigOutput {
    success: bool,
    operation: Option<String>,
    setting: Option<String>,
    value: Option<Value>,
    #[serde(rename = "previousValue")]
    previous_value: Option<Value>,
    #[serde(rename = "newValue")]
    new_value: Option<Value>,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct StructuredOutputResult {
    data: String,
    structured_output: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize)]
struct ReplOutput {
    language: String,
    stdout: String,
    stderr: String,
    #[serde(rename = "exitCode")]
    exit_code: i32,
    #[serde(rename = "durationMs")]
    duration_ms: u128,
}

pub(crate) fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn read_json_file(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&raw)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))
}

fn execute_todo_write(
    input: TodoWriteInput,
    context: &ToolRunContext,
) -> Result<TodoWriteOutput, String> {
    validate_todos(&input.todos)?;
    let store_path = todo_store_path(context)?;
    let old_todos = if store_path.exists() {
        serde_json::from_str::<Vec<TodoItem>>(
            &std::fs::read_to_string(&store_path).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?
    } else {
        Vec::new()
    };

    let all_done = input
        .todos
        .iter()
        .all(|todo| matches!(todo.status, TodoStatus::Completed));
    // Keep the terminal snapshot for auditability and cross-turn restoration.
    // A later TodoWrite call replaces it with the new plan.
    let persisted = input.todos.clone();

    let payload = serde_json::to_string_pretty(&persisted).map_err(|error| error.to_string())?;
    runtime::write_file_atomically(&store_path, payload.as_bytes())
        .map_err(|error| error.to_string())?;

    let verification_nudge_needed = (all_done
        && input.todos.len() >= 3
        && !input
            .todos
            .iter()
            .any(|todo| todo.content.to_lowercase().contains("verif")))
    .then_some(true);

    Ok(TodoWriteOutput {
        old_todos,
        new_todos: input.todos,
        verification_nudge_needed,
    })
}

/// Whether the official plugin a bundled skill needs is on for this run.
fn bundled_skill_plugin_enabled(plugin: &str) -> bool {
    runtime::execution_current_dir()
        .map(|cwd| runtime::plugins::PluginStore::for_execution(cwd).builtin_enabled(plugin))
        .unwrap_or(true)
}

fn execute_skill(input: SkillInput) -> Result<SkillOutput, String> {
    let requested = input
        .skill
        .trim()
        .trim_start_matches('/')
        .trim_start_matches('$');
    let resolution = runtime::registered_skill(requested)
        .filter(|resolution| resolution.lifecycle == runtime::SkillLifecycle::Active);
    let resolved = resolution
        .as_ref()
        .map_or(requested, |resolution| resolution.canonical_name);

    // Try filesystem search roots first (user overrides take priority)
    if let Ok(skill_path) = resolve_skill_path(requested) {
        let raw_prompt = with_activated_skill_profile(
            std::fs::read_to_string(&skill_path).map_err(|e| e.to_string())?,
            resolution.as_ref(),
        );
        let description = parse_skill_description(&raw_prompt);
        let helper_report = build_helper_report(resolved);
        // Active filesystem skill dir = parent of SKILL.md. Used by the
        // resolver chain's Layer 1 (`<active_skill_dir>/tools/<helper>`).
        let active_skill_dir = skill_path
            .parent()
            .map(|p| forward_slash(&p.display().to_string()));
        let prompt = inject_resolver_preamble(
            &raw_prompt,
            helper_report.as_ref(),
            active_skill_dir.as_deref(),
        );
        let prompt = inject_managed_skill_runtime(&prompt, skill_path.parent());
        return Ok(SkillOutput {
            skill: input.skill,
            path: forward_slash(&skill_path.display().to_string()),
            args: input.args,
            description,
            prompt,
            helper_report,
        });
    }

    // Fallback: bundled skills compiled into the binary.
    // No per-skill extraction here — startup eager extract (runtime::extract_bundle)
    // already materialised every BUNDLED_RESOURCES entry into the cache. We just
    // surface a per-skill slice of the report so the model knows where helpers live.
    for (name, content) in BUNDLED_SKILLS {
        if name.eq_ignore_ascii_case(resolved) {
            if let Some(plugin) = runtime::plugins::bundled_skill_plugin(name)
                .filter(|plugin| !bundled_skill_plugin_enabled(plugin))
            {
                return Err(format!(
                    "Skill `{name}` belongs to the official {} plugin (`{plugin}`), which the user \
                     has turned off. Tell the user they can turn it on in Settings > Plugins; do not \
                     rebuild the skill from copies, earlier tool output or other files.",
                    runtime::plugins::builtin_title(plugin)
                ));
            }
            let content = with_activated_skill_profile((*content).to_string(), resolution.as_ref());
            let description = parse_skill_description(&content);
            let helper_report = build_helper_report(name);
            // Bundled skills have no on-disk skill dir; Layer 1 doesn't apply.
            let prompt = inject_resolver_preamble(&content, helper_report.as_ref(), None);
            let prompt = with_pack_tools_note(prompt, name);
            return Ok(SkillOutput {
                skill: input.skill,
                path: format!("<bundled:{name}>"),
                args: input.args,
                description,
                prompt,
                helper_report,
            });
        }
    }

    Err(format!("unknown skill: {requested}"))
}

/// A skill of an official plugin pack works through that pack's tools. The
/// pack may be on standby this turn (the request did not call for it), so its
/// tools may be missing from the tool list: name them, so the model loads them
/// instead of improvising without them.
fn with_pack_tools_note(prompt: String, skill: &str) -> String {
    let Some(activation) = runtime::plugins::bundled_skill_plugin(skill)
        .and_then(runtime::plugins::builtin_manifest)
        .and_then(|manifest| manifest.activation)
    else {
        return prompt;
    };
    let tools = activation
        .required
        .iter()
        .chain(activation.optional)
        .copied()
        .collect::<Vec<_>>();
    if tools.is_empty() {
        return prompt;
    }
    format!(
        "{prompt}\n\n> SomniQ: this skill works through these tools: {}. Request missing schemas together via ToolSearch (`select:{}`); check which definitions are visible before use.",
        tools.join(", "),
        tools.join(",")
    )
}

/// Normalise a path string to forward slashes. The cache and active-skill paths
/// flow into SKILL.md prompts and from there into the model's `bash` tool
/// invocations. POSIX-shell + git-bash + WSL all tolerate `/` even on Windows;
/// raw backslashes from `Path::display()` confuse the shell escaping.
fn forward_slash(p: &str) -> String {
    p.replace('\\', "/")
}

/// Build the per-skill slice of the process-global `ExtractionReport`.
///
/// Helpers in scope: shared (`tools/*`), always-extracted refs
/// (`shared-references/*`), and skill-local (`skills/<skill_name>/*`).
fn build_helper_report(skill_name: &str) -> Option<SkillHelperReport> {
    let report = runtime::extraction_report()?;

    let cache_dir = report
        .used_dir
        .as_ref()
        .map(|p| forward_slash(&p.display().to_string()));

    let skill_prefix = format!("skills/{skill_name}/");
    let in_scope = |key: &str| -> bool {
        key.starts_with("tools/")
            || key.starts_with("shared-references/")
            || key.starts_with(&skill_prefix)
    };

    let make_path = |key: &str| -> String {
        report
            .used_dir
            .as_ref()
            .map(|d| forward_slash(&d.join(key).display().to_string()))
            .unwrap_or_default()
    };

    let available_helpers: Vec<HelperEntry> = report
        .extracted
        .iter()
        .filter(|k| in_scope(k))
        .map(|k| HelperEntry {
            key: k.clone(),
            path: make_path(k),
            error: None,
        })
        .collect();

    let failed_helpers: Vec<HelperEntry> = report
        .failed
        .iter()
        .filter(|e| in_scope(&e.key))
        .map(|e| HelperEntry {
            key: e.key.clone(),
            path: make_path(&e.key),
            error: Some(e.error.clone()),
        })
        .collect();

    let cache_usable = cache_dir.is_some() && failed_helpers.is_empty();

    Some(SkillHelperReport {
        cache_dir,
        cache_usable,
        available_helpers,
        failed_helpers,
    })
}

/// Prepend a hard resolver preamble to the SKILL.md prompt so the model knows
/// how to resolve helper paths. This is the bridge while SKILL.md bodies (T15)
/// still use legacy `tools/<helper>` hardcoded paths.
///
/// `active_skill_dir` should be `Some(dirname(skill_md))` for filesystem skills,
/// `None` for bundled skills (Layer 1 omitted).
fn inject_resolver_preamble(
    prompt: &str,
    report: Option<&SkillHelperReport>,
    active_skill_dir: Option<&str>,
) -> String {
    let Some(report) = report else {
        return prompt.to_string();
    };
    let Some(cache_dir) = &report.cache_dir else {
        // No usable cache — preamble omitted; SKILL.md must rely on
        // project-workspace fallback at layer 4.
        return prompt.to_string();
    };

    let mut preamble = String::with_capacity(1024 + prompt.len());
    preamble.push_str("# Helper resolution (ARIS-Code v0.4.8+)\n\n");
    preamble.push_str("When invoking a bundled helper script, resolve its path via this fallback chain (in order, first hit wins):\n\n");
    let mut layer = 1u32;
    if let Some(dir) = active_skill_dir {
        preamble.push_str(&format!(
            "{layer}. `{dir}/tools/<helper>` (active filesystem skill dir, where this SKILL.md lives)\n"
        ));
        layer += 1;
    }
    preamble.push_str(&format!(
        "{layer}. `~/.config/SomniQ/<bundle-key>` (user-customised location; e.g. `~/.config/SomniQ/tools/foo.py` for shared helpers, `~/.config/SomniQ/skills/<name>/<rel>` for skill-local)\n"
    ));
    layer += 1;
    preamble.push_str(&format!(
        "{layer}. `{cache_dir}/<bundle-key>` (bundled fallback for this binary; also accessible as `$ARIS_CACHE_DIR/<bundle-key>`)\n"
    ));
    layer += 1;
    preamble.push_str(&format!(
        "{layer}. `<project_root>/tools/<helper>` (legacy compat with main-branch SomniQ layouts)\n\n"
    ));

    if report.available_helpers.is_empty() {
        preamble.push_str("No bundled helpers extracted for this skill.\n");
    } else {
        preamble.push_str("Bundled helpers available for this skill (cache layer):\n");
        for entry in &report.available_helpers {
            preamble.push_str(&format!("- `{}` → `{}`\n", entry.key, entry.path));
        }
    }
    if !report.failed_helpers.is_empty() {
        preamble.push_str(
            "\nWarning: the following bundled helpers failed to extract and may be unavailable:\n",
        );
        for entry in &report.failed_helpers {
            preamble.push_str(&format!(
                "- `{}` — {}\n",
                entry.key,
                entry.error.as_deref().unwrap_or("unknown error")
            ));
        }
    }
    preamble.push_str("\n---\n\n");
    preamble.push_str(prompt);
    preamble
}

/// Apply host-owned execution settings for a managed filesystem Skill without
/// modifying its upstream `SKILL.md`.  Installers may place this small manifest
/// beside the Skill to select an isolated Python and an auditable artifact
/// root.  An invalid manifest is ignored; the Skill remains ordinary local
/// user content rather than gaining partially trusted host instructions.
fn inject_managed_skill_runtime(prompt: &str, skill_dir: Option<&std::path::Path>) -> String {
    let Some(skill_dir) = skill_dir else {
        return prompt.to_string();
    };
    let Ok(raw) = std::fs::read_to_string(skill_dir.join(".somniq-runtime.json")) else {
        return prompt.to_string();
    };
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return prompt.to_string();
    };
    let Some(python) = manifest.get("python").and_then(serde_json::Value::as_str) else {
        return prompt.to_string();
    };
    let Some(artifact_root) = manifest
        .get("artifactRoot")
        .and_then(serde_json::Value::as_str)
    else {
        return prompt.to_string();
    };
    if python.trim().is_empty()
        || artifact_root.trim().is_empty()
        || python.chars().any(char::is_control)
        || artifact_root.chars().any(char::is_control)
    {
        return prompt.to_string();
    }

    let python_path = std::path::PathBuf::from(python);
    let python = forward_slash(python);
    let runtime_state = if python_path.is_file() {
        format!(
            "Use `{python}` as the exact interpreter for every Python command in this Skill, including commands written as `python3` or `python`."
        )
    } else {
        format!(
            "The required managed interpreter `{python}` is missing. Stop before running this Skill and ask the user to repair it from Extensions > Skills."
        )
    };
    format!(
        "# SomniQ managed Skill runtime\n\n{runtime_state}\nCreate all new working projects and exported artifacts under `<project_root>/{artifact_root}/<run-id>/` unless the user explicitly selected another project-local destination. Keep the upstream integrity checks, phase gates, and attribution requirements unchanged.\n\n---\n\n{prompt}"
    )
}

fn validate_todos(todos: &[TodoItem]) -> Result<(), String> {
    if todos.is_empty() {
        return Err(String::from("todos must not be empty"));
    }
    // Allow multiple in_progress items for parallel workflows
    if todos.iter().any(|todo| todo.content.trim().is_empty()) {
        return Err(String::from("todo content must not be empty"));
    }
    if todos.iter().any(|todo| todo.active_form.trim().is_empty()) {
        return Err(String::from("todo activeForm must not be empty"));
    }
    Ok(())
}

fn todo_store_path(context: &ToolRunContext) -> Result<std::path::PathBuf, String> {
    if let Some(path) = runtime::execution_env_var_os("CLAWD_TODO_STORE") {
        let base = std::path::PathBuf::from(path);
        if let Some(session_id) = context
            .session_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            if !session_id.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            }) {
                return Err("invalid session id for TodoWrite storage".to_string());
            }
            let directory = base
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default()
                .join("tasks");
            std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
            return Ok(directory.join(format!("{}.json", session_id)));
        }
        return Ok(base);
    }
    let cwd = runtime::execution_current_dir().map_err(|error| error.to_string())?;
    Ok(cwd.join(".clawd-todos.json"))
}

fn skill_search_roots() -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();

    // 1. ~/.config/SomniQ/skills/ (SomniQ user-level, highest priority)
    roots.push(runtime::aris_user_skills_dir());

    // 2. Project-level .somniq/skills/
    if let Ok(cwd) = runtime::execution_current_dir() {
        roots.push(runtime::aris_project_skills_dir(&cwd));
    }

    // 3. Legacy Claude Code skills are opt-in compatibility only.
    if runtime::legacy_claude_skills_enabled() {
        roots.push(runtime::claude_user_skills_dir());

        if let Ok(cwd) = runtime::execution_current_dir() {
            roots.push(runtime::claude_project_skills_dir(&cwd));
        }
    }

    // 4. CODEX_HOME/skills (explicit legacy compat)
    if let Ok(codex_home) = std::env::var("CODEX_HOME") {
        roots.push(std::path::PathBuf::from(codex_home).join("skills"));
    }

    roots
}

/// Roots of the approved plugins for this run, searched after every other
/// root AND after the skills compiled into the binary. A plugin adds skills;
/// it never replaces a local, user, compatibility or built-in one.
fn plugin_skill_roots() -> Vec<std::path::PathBuf> {
    runtime::execution_current_dir()
        .ok()
        .map(|cwd| {
            runtime::plugins::PluginStore::for_execution(cwd)
                .active_skill_roots()
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

fn is_bundled_skill(name: &str) -> bool {
    BUNDLED_SKILLS
        .iter()
        .any(|(bundled, _)| bundled.eq_ignore_ascii_case(name))
}

/// `root/<skill>/SKILL.md`, matching the directory name case-insensitively and
/// never through a symlink.
fn find_skill_in_root(root: &std::path::Path, requested: &str) -> Option<std::path::PathBuf> {
    let direct = root.join(requested).join("SKILL.md");
    if direct.exists() && !is_symlink(&direct) {
        return Some(direct);
    }
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        // Reject symlinks to prevent directory traversal
        if is_symlink(&entry.path()) {
            continue;
        }
        let path = entry.path().join("SKILL.md");
        if !path.exists() || is_symlink(&path) {
            continue;
        }
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(requested)
        {
            return Some(path);
        }
    }
    None
}

fn resolve_skill_path(skill: &str) -> Result<std::path::PathBuf, String> {
    let requested = skill.trim().trim_start_matches('/').trim_start_matches('$');
    if requested.is_empty() {
        return Err(String::from("skill must not be empty"));
    }
    // The literature registry only redirects activated aliases. Staged entries
    // remain discoverable for migration reporting without changing a user's
    // existing legacy workflow prematurely.
    let requested = runtime::activated_canonical_skill_name(requested).unwrap_or(requested);
    // Reject path traversal attempts
    if requested.contains("..") || requested.contains('/') || requested.contains('\\') {
        return Err(format!("invalid skill name: {requested}"));
    }

    if let Some(path) = skill_search_roots()
        .iter()
        .find_map(|root| find_skill_in_root(root, requested))
    {
        return Ok(path);
    }
    // Callers fall back to the compiled copy of a built-in, which must win
    // over any plugin, so plugin roots are not even consulted for its name.
    if !is_bundled_skill(requested) {
        if let Some(path) = plugin_skill_roots()
            .iter()
            .find_map(|root| find_skill_in_root(root, requested))
        {
            return Ok(path);
        }
    }

    Err(format!("unknown skill: {requested}"))
}

/// A discovered skill with parsed frontmatter metadata.
#[derive(Debug, Clone, Serialize)]
pub struct SkillMeta {
    pub name: String,
    pub description: Option<String>,
    pub argument_hint: Option<String>,
    pub allowed_tools: Option<String>,
    pub path: std::path::PathBuf,
}

/// Discover all available skills from all search roots.
pub fn discover_skills() -> Vec<SkillMeta> {
    let mut seen = std::collections::HashSet::new();
    // Keep the directory name alongside the parsed metadata: the directory is
    // the invocable identity everywhere (`resolve_skill_path`, `BUNDLED_SKILLS`
    // and the alias registry all key on it), while frontmatter `name:` is only
    // a display label and is allowed to disagree.
    let mut skills: Vec<(String, SkillMeta)> = Vec::new();

    let collect = |root: &std::path::Path,
                   seen: &mut std::collections::HashSet<String>,
                   skills: &mut Vec<(String, SkillMeta)>,
                   plugin: bool| {
        let Ok(entries) = std::fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            // Reject symlinks to prevent directory traversal
            if is_symlink(&entry.path()) {
                continue;
            }
            let skill_md = entry.path().join("SKILL.md");
            if !skill_md.exists() || is_symlink(&skill_md) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            // First-found wins (ARIS user > ARIS project > explicit compat >
            // bundled > plugin); a plugin never lists under a built-in's name.
            if seen.contains(&name) || (plugin && is_bundled_skill(&name)) {
                continue;
            }
            seen.insert(name.clone());

            let content = std::fs::read_to_string(&skill_md).unwrap_or_default();
            let meta = parse_skill_frontmatter(&name, &content, skill_md);
            skills.push((name, meta));
        }
    };

    for root in skill_search_roots() {
        collect(&root, &mut seen, &mut skills, false);
    }

    // Bundled skills as fallback (user overrides already took priority above)
    for (name, content) in BUNDLED_SKILLS {
        if seen.contains(*name) {
            continue;
        }
        seen.insert(name.to_string());
        let meta = parse_skill_frontmatter(
            name,
            content,
            std::path::PathBuf::from(format!("<bundled:{name}>")),
        );
        skills.push(((*name).to_string(), meta));
    }

    for root in plugin_skill_roots() {
        collect(&root, &mut seen, &mut skills, true);
    }

    project_activated_aliases(&mut skills);

    let mut skills = skills.into_iter().map(|(_, meta)| meta).collect::<Vec<_>>();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// Rewrite the listing entry of every activated legacy alias to describe what
/// the alias actually runs.
///
/// `resolve_skill_path` redirects an Active alias to its canonical skill before
/// it ever touches the filesystem, so an alias directory's own `SKILL.md` can
/// never execute. Listing that file's frontmatter advertised `/scopus-search`
/// as an elsapy export pipeline and `/arxiv` as an arXiv download workflow when
/// invoking either one runs the canonical protocol workflow instead.
fn project_activated_aliases(skills: &mut [(String, SkillMeta)]) {
    let canonical_by_dir = skills
        .iter()
        .map(|(dir, meta)| (dir.to_ascii_lowercase(), meta.clone()))
        .collect::<std::collections::HashMap<_, _>>();

    for (dir, meta) in skills.iter_mut() {
        let Some(resolution) = runtime::registered_skill(dir).filter(|resolution| {
            resolution.lifecycle == runtime::SkillLifecycle::Active
                && !resolution
                    .requested_name
                    .eq_ignore_ascii_case(resolution.canonical_name)
        }) else {
            continue;
        };
        let Some(canonical) = canonical_by_dir.get(&resolution.canonical_name.to_ascii_lowercase())
        else {
            // Without the canonical skill the alias cannot run at all; leave the
            // entry untouched rather than inventing a redirect that would fail.
            continue;
        };
        // The registry and `resolve_skill_path` both key on the directory, so
        // the directory name is the one a user can actually type.
        meta.name.clone_from(dir);
        meta.description = Some(
            format!(
                "Alias of /{} (profile: {}). {}",
                resolution.canonical_name,
                resolution.profile.unwrap_or("default"),
                canonical.description.as_deref().unwrap_or_default(),
            )
            .trim_end()
            .to_string(),
        );
        meta.argument_hint.clone_from(&canonical.argument_hint);
        meta.allowed_tools.clone_from(&canonical.allowed_tools);
        meta.path.clone_from(&canonical.path);
    }
}

/// Return the raw `SKILL.md` markdown for a skill by name, resolving filesystem
/// skills first (ARIS user > ARIS project > explicit compat roots) and falling back to the bundled
/// copy. Used by external UIs (e.g. the desktop app) to preview a skill without
/// executing it. Returns `None` if no skill of that name exists.
pub fn skill_markdown(name: &str) -> Option<String> {
    let resolution = runtime::registered_skill(name)
        .filter(|resolution| resolution.lifecycle == runtime::SkillLifecycle::Active);
    let resolved_name = resolution
        .as_ref()
        .map_or(name, |resolution| resolution.canonical_name);
    if let Ok(path) = resolve_skill_path(name) {
        if let Ok(content) = std::fs::read_to_string(&path) {
            return Some(with_activated_skill_profile(content, resolution.as_ref()));
        }
    }
    for (bundled_name, content) in BUNDLED_SKILLS {
        if bundled_name.eq_ignore_ascii_case(resolved_name) {
            return Some(with_activated_skill_profile(
                (*content).to_string(),
                resolution.as_ref(),
            ));
        }
    }
    None
}

fn with_activated_skill_profile(
    mut content: String,
    resolution: Option<&runtime::RegisteredSkillResolution>,
) -> String {
    let Some(resolution) = resolution.filter(|resolution| {
        !resolution
            .requested_name
            .eq_ignore_ascii_case(resolution.canonical_name)
    }) else {
        return content;
    };
    content.push_str(&format!(
        "\n\n## Activated compatibility profile\n\nThis invocation used the legacy alias `{}`. Run the canonical `{}` workflow with profile `{}` and preserve the alias-specific behavior described by that profile.\n",
        resolution.requested_name,
        resolution.canonical_name,
        resolution.profile.unwrap_or("default"),
    ));
    content
}

/// Parse YAML frontmatter from a SKILL.md file.
/// Expects `---` delimited YAML block at the top with fields like
/// name, description, argument-hint, allowed-tools.
fn parse_skill_frontmatter(dir_name: &str, content: &str, path: std::path::PathBuf) -> SkillMeta {
    let mut name = dir_name.to_string();
    let mut description = None;
    let mut argument_hint = None;
    let mut allowed_tools = None;

    // Check if content starts with YAML frontmatter
    let trimmed = content.trim_start();
    if trimmed.starts_with("---") {
        if let Some(end) = trimmed[3..].find("---") {
            let yaml_block = &trimmed[3..3 + end];
            for line in yaml_block.lines() {
                let line = line.trim();
                if let Some(val) = line.strip_prefix("name:") {
                    let val = val.trim().trim_matches('"').trim_matches('\'');
                    if !val.is_empty() {
                        name = val.to_string();
                    }
                } else if let Some(val) = line.strip_prefix("description:") {
                    let val = val.trim().trim_matches('"').trim_matches('\'');
                    if !val.is_empty() {
                        description = Some(val.to_string());
                    }
                } else if let Some(val) = line.strip_prefix("argument-hint:") {
                    let val = val.trim().trim_matches('"').trim_matches('\'');
                    if !val.is_empty() {
                        argument_hint = Some(val.to_string());
                    }
                } else if let Some(val) = line.strip_prefix("allowed-tools:") {
                    let val = val.trim().trim_matches('"').trim_matches('\'');
                    if !val.is_empty() {
                        allowed_tools = Some(val.to_string());
                    }
                }
            }
        }
    }

    // Fallback: try old-style description: line anywhere in content
    if description.is_none() {
        description = parse_skill_description(content);
    }

    SkillMeta {
        name,
        description,
        argument_hint,
        allowed_tools,
        path,
    }
}

#[derive(Clone)]
struct SubagentToolExecutor {
    allowed_tools: BTreeSet<String>,
    project_execution_context: Option<runtime::ProjectExecutionContext>,
}

impl SubagentToolExecutor {
    fn new(allowed_tools: BTreeSet<String>) -> Self {
        Self {
            allowed_tools,
            project_execution_context: None,
        }
    }
}

impl ToolExecutor for SubagentToolExecutor {
    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError> {
        if !self.allowed_tools.contains(tool_name) {
            return Err(ToolError::new(format!(
                "tool `{tool_name}` is not enabled for this sub-agent"
            )));
        }
        let value = serde_json::from_str(input)
            .map_err(|error| ToolError::new(format!("invalid tool input JSON: {error}")))?;
        match self.project_execution_context.as_ref() {
            Some(context) => runtime::with_project_execution_context(context, || {
                execute_tool(tool_name, &value).map_err(ToolError::new)
            }),
            None => execute_tool(tool_name, &value).map_err(ToolError::new),
        }
    }

    fn execution(&self, tool_name: &str) -> ToolExecution {
        tool_execution(tool_name)
    }

    fn provider_request_fingerprint(&self, tool_name: &str, input: &str) -> Option<String> {
        provider_request_fingerprint(tool_name, input)
    }

    fn execute_batch(&mut self, invocations: &[ToolInvocation]) -> Vec<Result<String, ToolError>> {
        if invocations.len() <= 1 {
            return invocations
                .iter()
                .map(|invocation| {
                    self.execute_with_id(
                        &invocation.tool_use_id,
                        &invocation.tool_name,
                        &invocation.input,
                    )
                })
                .collect();
        }
        // This executor is also used directly by sub-agents.  Do not assume
        // their callers have already partitioned the batch: stateful tools
        // (writes, shell, compilation, etc.) must retain their call order.
        let mut results = (0..invocations.len()).map(|_| None).collect::<Vec<_>>();
        let mut index = 0;
        while index < invocations.len() {
            if self.execution(&invocations[index].tool_name) == ToolExecution::Serial {
                let invocation = &invocations[index];
                results[index] = Some(self.execute_with_id(
                    &invocation.tool_use_id,
                    &invocation.tool_name,
                    &invocation.input,
                ));
                index += 1;
                continue;
            }

            let start = index;
            while index < invocations.len()
                && self.execution(&invocations[index].tool_name) == ToolExecution::Parallel
            {
                index += 1;
            }
            let parallel_results = std::thread::scope(|scope| {
                invocations[start..index]
                    .iter()
                    .map(|invocation| {
                        let mut executor = self.clone();
                        scope.spawn(move || {
                            executor.execute_with_id(
                                &invocation.tool_use_id,
                                &invocation.tool_name,
                                &invocation.input,
                            )
                        })
                    })
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|handle| {
                        handle.join().unwrap_or_else(|_| {
                            Err(ToolError::new("parallel tool worker panicked"))
                        })
                    })
                    .collect::<Vec<_>>()
            });
            for (offset, result) in parallel_results.into_iter().enumerate() {
                results[start + offset] = Some(result);
            }
        }

        results
            .into_iter()
            .map(|result| result.expect("every tool invocation must produce a result"))
            .collect()
    }
}

fn final_assistant_text(summary: &runtime::TurnSummary) -> String {
    runtime::assistant_text_from_turn_summary(summary)
}

#[allow(clippy::needless_pass_by_value)]
fn execute_tool_search(input: ToolSearchInput) -> ToolSearchOutput {
    let searchable = searchable_tool_specs();
    let query = input.query.trim().to_string();
    let max_results = input.max_results.unwrap_or(DEFAULT_TOOL_SEARCH_RESULTS);
    let normalized_query = normalize_tool_search_query(&query);
    let candidates = searchable
        .iter()
        .map(|spec| ToolSearchCandidate {
            name: spec.name,
            description: spec.description,
        })
        .collect::<Vec<_>>();
    let matches = rank_tool_search_candidates(&query, &candidates, max_results);

    ToolSearchOutput {
        matches,
        query,
        normalized_query,
        total_deferred_tools: searchable.len(),
        pending_mcp_servers: None,
    }
}

/// Every kernel tool except `ToolSearch` itself is searchable.
///
/// Which tools are visible is decided per turn by dynamic routing, so a static
/// "always loaded" exclusion list would make exactly the routed-away core tools
/// (`write_file`, `edit_file`, `multi_edit`, …) impossible to recover: the model
/// would search for the tool it needs and be told it does not exist.
fn searchable_tool_specs() -> Vec<ToolSpec> {
    mvp_tool_specs()
        .into_iter()
        .filter(|spec| spec.name != "ToolSearch")
        .collect()
}

/// Default number of ranked matches a `ToolSearch` call returns.
///
/// A keyword search should surface a whole family for selection.
pub const DEFAULT_TOOL_SEARCH_RESULTS: usize = 8;

/// A `select:` list has its own bound, independent of the keyword limit.
pub const MAX_TOOL_SEARCH_SELECTION: usize = 16;

/// The tool the model named outright always outranks a keyword or description
/// hit. Underscore normalization is a fuzzy aid for spelling variants; it must
/// never let a loosely related tool displace an exact name.
const TOOL_SEARCH_TIER_EXACT_NAME: i32 = 400;
const TOOL_SEARCH_TIER_CAPABILITY: i32 = 300;
const TOOL_SEARCH_TIER_NAME_SUBSTRING: i32 = 200;
const TOOL_SEARCH_TIER_DESCRIPTION: i32 = 100;

/// One searchable tool, as seen by [`rank_tool_search_candidates`].
#[derive(Debug, Clone, Copy)]
pub struct ToolSearchCandidate<'a> {
    pub name: &'a str,
    pub description: &'a str,
}

/// How many matches a query may return.
#[must_use]
pub fn tool_search_result_limit(query: &str, max_results: usize) -> usize {
    let max_results = max_results.max(1);
    if query.trim().to_lowercase().starts_with("select:") {
        MAX_TOOL_SEARCH_SELECTION
    } else {
        max_results
    }
}

/// Rank tools for a `ToolSearch` query, best match first.
///
/// Shared by the kernel catalog and by Chat's catalog (kernel + discovered MCP
/// tools) so both produce one consistent ordering instead of two lists that are
/// concatenated and truncated.
#[must_use]
pub fn rank_tool_search_candidates(
    query: &str,
    candidates: &[ToolSearchCandidate<'_>],
    max_results: usize,
) -> Vec<String> {
    let lowered = query.trim().to_lowercase();
    let max_results = tool_search_result_limit(&lowered, max_results);
    if let Some(selection) = lowered.strip_prefix("select:") {
        return selection
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(canonical_tool_token)
            .filter(|wanted| !wanted.is_empty())
            .filter_map(|wanted| {
                candidates
                    .iter()
                    // An MCP tool is selected by the name the model writes
                    // (`browser_click`), not by its `mcp__server__` prefix.
                    .find(|candidate| canonical_tool_token(candidate.name) == wanted)
                    .or_else(|| {
                        candidates.iter().find(|candidate| {
                            wanted.len() >= 4 && canonical_tool_segment(candidate.name) == wanted
                        })
                    })
                    .map(|candidate| candidate.name.to_string())
            })
            .take(max_results)
            .collect();
    }

    let mut required = Vec::new();
    let mut optional = Vec::new();
    for term in lowered.split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，')) {
        if let Some(rest) = term.strip_prefix('+') {
            if !rest.is_empty() {
                required.push(rest);
            }
        } else if !term.is_empty() {
            optional.push(term);
        }
    }
    let terms = required
        .iter()
        .chain(optional.iter())
        .copied()
        .collect::<Vec<_>>();

    if terms.is_empty() {
        return Vec::new();
    }
    let mut scored = candidates
        .iter()
        .filter_map(|candidate| {
            let index = ToolSearchIndex::new(candidate);
            if required.iter().any(|term| index.match_tier(term).is_none()) {
                return None;
            }
            let term_tiers = terms
                .iter()
                .map(|term| index.match_tier(term))
                .collect::<Vec<_>>();
            let matched_terms = term_tiers.iter().filter(|tier| tier.is_some()).count();
            if matched_terms == 0 {
                return None;
            }
            let tier = term_tiers
                .iter()
                .flatten()
                .copied()
                .max()
                .unwrap_or_default();
            // The position of the term that earned the best tier, not of any
            // term that happened to match. `edit_file` mentions `write_file` in
            // its description; that must not make it answer term 0 first.
            let first_term = term_tiers
                .iter()
                .position(|term_tier| *term_tier == Some(tier))
                .unwrap_or_default();
            // Keep ordinary keyword/description matches (including custom
            // catalogs) while preferring the corresponding compound action.
            let compound = matches!(
                (candidate.name, lowered.as_str()),
                (
                    "WorkspacePatch",
                    "batch edit" | "batch replace" | "batch update"
                ) | ("WorkspaceBatch", "batch search" | "batch find")
            );
            Some((
                tier,
                !compound,
                first_term,
                matched_terms,
                candidate.name.to_string(),
            ))
        })
        .collect::<Vec<_>>();

    // Strongest tier first, then compound action and query term order, so
    // `write_file edit_file multi_edit` answers in exactly that order. Match
    // count and name only break remaining ties.
    scored.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
            .then_with(|| right.3.cmp(&left.3))
            .then_with(|| left.4.cmp(&right.4))
    });
    scored
        .into_iter()
        .map(|(_, _, _, _, name)| name)
        .take(max_results)
        .collect()
}

/// Precomputed lowercase/canonical forms of one candidate, so a multi-term
/// query does not re-normalize the same name and description per term.
struct ToolSearchIndex {
    name_lower: String,
    canonical_name: String,
    canonical_segment: String,
    description_lower: String,
    canonical_description: String,
}

impl ToolSearchIndex {
    fn new(candidate: &ToolSearchCandidate<'_>) -> Self {
        Self {
            name_lower: candidate.name.to_lowercase(),
            canonical_name: canonical_tool_token(candidate.name),
            canonical_segment: canonical_tool_segment(candidate.name),
            description_lower: candidate.description.to_lowercase(),
            canonical_description: normalize_tool_search_query(candidate.description),
        }
    }

    // Search-only vocabulary. Never synthesize tool names, add aliases to
    // provider schemas, or let an MCP suffix inherit a kernel capability.
    fn capability(&self, term: &str) -> bool {
        let action = term.strip_suffix("文件").unwrap_or(term);
        let batch = action
            .strip_prefix("批量")
            .or_else(|| action.strip_prefix("跨文件"))
            .or_else(|| action.strip_prefix("多文件"));
        match self.name_lower.as_str() {
            "workspacepatch" => {
                matches!(
                    term,
                    "batch" | "跨文件" | "多文件" | "批量" | "批量文件" | "修改" | "编辑" | "替换"
                ) || matches!(
                    batch,
                    Some("改" | "修改" | "替换" | "编辑" | "更新" | "写入")
                )
            }
            "workspacebatch" => {
                matches!(
                    term,
                    "batch" | "跨文件" | "多文件" | "批量" | "批量文件" | "搜索" | "查找"
                ) || matches!(
                    batch,
                    Some("搜索" | "查找" | "检索" | "查询" | "读取" | "读")
                )
            }
            "read_file" => matches!(action, "读" | "读取" | "查看"),
            "read_files" => matches!(term, "读取多个文件" | "批量读取" | "批量读取文件"),
            "grep_search" => matches!(action, "搜索" | "查找" | "检索" | "搜索内容"),
            "edit_file" => matches!(action, "编辑" | "替换" | "修改" | "更新"),
            "write_file" => matches!(action, "创建" | "新建" | "写入"),
            _ => false,
        }
    }

    fn match_tier(&self, term: &str) -> Option<i32> {
        let canonical_term = canonical_tool_token(term);
        // A full name or an MCP trailing segment always wins over aliases.
        if !canonical_term.is_empty()
            && (self.canonical_name == canonical_term
                || (canonical_term.len() >= 4 && self.canonical_segment == canonical_term))
        {
            return Some(TOOL_SEARCH_TIER_EXACT_NAME);
        }
        if self.capability(term) {
            return Some(TOOL_SEARCH_TIER_CAPABILITY);
        }
        if self.name_lower.contains(term)
            || (canonical_term.len() >= 3 && self.canonical_name.contains(&canonical_term))
        {
            return Some(TOOL_SEARCH_TIER_NAME_SUBSTRING);
        }
        (self.description_lower.contains(term)
            || (canonical_term.len() >= 4 && self.canonical_description.contains(&canonical_term)))
        .then_some(TOOL_SEARCH_TIER_DESCRIPTION)
    }
}

fn normalize_tool_search_query(query: &str) -> String {
    query
        .trim()
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|term| !term.is_empty())
        .map(|term| {
            if term.is_ascii() {
                canonical_tool_token(term)
            } else {
                term.to_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Spelling-insensitive form of a tool name or query token: `write_file`,
/// `writeFile`, `write-file` and `WriteFileTool` all canonicalize to
/// `writefile`. Used for matching only; it never renames a tool.
#[must_use]
pub fn canonical_tool_token(value: &str) -> String {
    let mut canonical = value
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect::<String>();
    if let Some(stripped) = canonical.strip_suffix("tool") {
        canonical = stripped.to_string();
    }
    canonical
}

/// Canonical form of the trailing `__` segment of a tool name, which is the
/// part of an MCP name (`mcp__playwright__browser_navigate`) the model and the
/// user actually say.
#[must_use]
pub fn canonical_tool_segment(name: &str) -> String {
    canonical_tool_token(name.rsplit("__").next().unwrap_or(name))
}

fn iso8601_now() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}

#[allow(clippy::too_many_lines)]
fn execute_notebook_edit(input: NotebookEditInput) -> Result<NotebookEditOutput, String> {
    let path = std::path::PathBuf::from(&input.notebook_path);
    if path.extension().and_then(|ext| ext.to_str()) != Some("ipynb") {
        return Err(String::from(
            "File must be a Jupyter notebook (.ipynb file).",
        ));
    }

    let original_file = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let mut notebook: serde_json::Value =
        serde_json::from_str(&original_file).map_err(|error| error.to_string())?;
    let language = notebook
        .get("metadata")
        .and_then(|metadata| metadata.get("kernelspec"))
        .and_then(|kernelspec| kernelspec.get("language"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("python")
        .to_string();
    let cells = notebook
        .get_mut("cells")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| String::from("Notebook cells array not found"))?;

    let edit_mode = input.edit_mode.unwrap_or(NotebookEditMode::Replace);
    let target_index = match input.cell_id.as_deref() {
        Some(cell_id) => Some(resolve_cell_index(cells, Some(cell_id), edit_mode)?),
        None if matches!(
            edit_mode,
            NotebookEditMode::Replace | NotebookEditMode::Delete
        ) =>
        {
            Some(resolve_cell_index(cells, None, edit_mode)?)
        }
        None => None,
    };
    let resolved_cell_type = match edit_mode {
        NotebookEditMode::Delete => None,
        NotebookEditMode::Insert => Some(input.cell_type.unwrap_or(NotebookCellType::Code)),
        NotebookEditMode::Replace => Some(input.cell_type.unwrap_or_else(|| {
            target_index
                .and_then(|index| cells.get(index))
                .and_then(cell_kind)
                .unwrap_or(NotebookCellType::Code)
        })),
    };
    let new_source = require_notebook_source(input.new_source, edit_mode)?;

    let cell_id = match edit_mode {
        NotebookEditMode::Insert => {
            let resolved_cell_type = resolved_cell_type.expect("insert cell type");
            let new_id = make_cell_id(cells.len());
            let new_cell = build_notebook_cell(&new_id, resolved_cell_type, &new_source);
            let insert_at = target_index.map_or(cells.len(), |index| index + 1);
            cells.insert(insert_at, new_cell);
            cells
                .get(insert_at)
                .and_then(|cell| cell.get("id"))
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
        }
        NotebookEditMode::Delete => {
            let removed = cells.remove(target_index.expect("delete target index"));
            removed
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
        }
        NotebookEditMode::Replace => {
            let resolved_cell_type = resolved_cell_type.expect("replace cell type");
            let cell = cells
                .get_mut(target_index.expect("replace target index"))
                .ok_or_else(|| String::from("Cell index out of range"))?;
            cell["source"] = serde_json::Value::Array(source_lines(&new_source));
            cell["cell_type"] = serde_json::Value::String(match resolved_cell_type {
                NotebookCellType::Code => String::from("code"),
                NotebookCellType::Markdown => String::from("markdown"),
            });
            match resolved_cell_type {
                NotebookCellType::Code => {
                    if !cell.get("outputs").is_some_and(serde_json::Value::is_array) {
                        cell["outputs"] = json!([]);
                    }
                    if cell.get("execution_count").is_none() {
                        cell["execution_count"] = serde_json::Value::Null;
                    }
                }
                NotebookCellType::Markdown => {
                    if let Some(object) = cell.as_object_mut() {
                        object.remove("outputs");
                        object.remove("execution_count");
                    }
                }
            }
            cell.get("id")
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
        }
    };

    let updated_file =
        serde_json::to_string_pretty(&notebook).map_err(|error| error.to_string())?;
    std::fs::write(&path, &updated_file).map_err(|error| error.to_string())?;

    Ok(NotebookEditOutput {
        new_source,
        cell_id,
        cell_type: resolved_cell_type,
        language,
        edit_mode: format_notebook_edit_mode(edit_mode),
        error: None,
        notebook_path: path.display().to_string(),
        original_file,
        updated_file,
    })
}

fn require_notebook_source(
    source: Option<String>,
    edit_mode: NotebookEditMode,
) -> Result<String, String> {
    match edit_mode {
        NotebookEditMode::Delete => Ok(source.unwrap_or_default()),
        NotebookEditMode::Insert | NotebookEditMode::Replace => source
            .ok_or_else(|| String::from("new_source is required for insert and replace edits")),
    }
}

fn build_notebook_cell(cell_id: &str, cell_type: NotebookCellType, source: &str) -> Value {
    let mut cell = json!({
        "cell_type": match cell_type {
            NotebookCellType::Code => "code",
            NotebookCellType::Markdown => "markdown",
        },
        "id": cell_id,
        "metadata": {},
        "source": source_lines(source),
    });
    if let Some(object) = cell.as_object_mut() {
        match cell_type {
            NotebookCellType::Code => {
                object.insert(String::from("outputs"), json!([]));
                object.insert(String::from("execution_count"), Value::Null);
            }
            NotebookCellType::Markdown => {}
        }
    }
    cell
}

fn cell_kind(cell: &serde_json::Value) -> Option<NotebookCellType> {
    cell.get("cell_type")
        .and_then(serde_json::Value::as_str)
        .map(|kind| {
            if kind == "markdown" {
                NotebookCellType::Markdown
            } else {
                NotebookCellType::Code
            }
        })
}

#[allow(clippy::needless_pass_by_value)]
fn execute_sleep(
    input: SleepInput,
    should_cancel: &dyn Fn() -> bool,
) -> Result<SleepOutput, String> {
    let started = Instant::now();
    let duration = Duration::from_millis(input.duration_ms);
    while started.elapsed() < duration {
        if runtime::is_interrupted() || should_cancel() {
            return Err(String::from("interrupted by user"));
        }
        let remaining = duration.saturating_sub(started.elapsed());
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
    Ok(SleepOutput {
        duration_ms: input.duration_ms,
        message: format!("Slept for {}ms", input.duration_ms),
    })
}

fn execute_brief(input: BriefInput) -> Result<BriefOutput, String> {
    if input.message.trim().is_empty() {
        return Err(String::from("message must not be empty"));
    }

    let attachments = input
        .attachments
        .as_ref()
        .map(|paths| {
            paths
                .iter()
                .map(|path| resolve_attachment(path))
                .collect::<Result<Vec<_>, String>>()
        })
        .transpose()?;

    let message = match input.status {
        BriefStatus::Normal | BriefStatus::Proactive => input.message,
    };

    Ok(BriefOutput {
        message,
        attachments,
        sent_at: iso8601_timestamp(),
    })
}

fn resolve_attachment(path: &str) -> Result<ResolvedAttachment, String> {
    let resolved = runtime::canonicalize(path).map_err(|error| error.to_string())?;
    let metadata = std::fs::metadata(&resolved).map_err(|error| error.to_string())?;
    Ok(ResolvedAttachment {
        path: resolved.display().to_string(),
        size: metadata.len(),
        is_image: is_image_path(&resolved),
    })
}

fn is_image_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg")
    )
}

fn execute_config(input: ConfigInput) -> Result<ConfigOutput, String> {
    let setting = input.setting.trim();
    if setting.is_empty() {
        return Err(String::from("setting must not be empty"));
    }
    let Some(spec) = supported_config_setting(setting) else {
        return Ok(ConfigOutput {
            success: false,
            operation: None,
            setting: None,
            value: None,
            previous_value: None,
            new_value: None,
            error: Some(format!("Unknown setting: \"{setting}\"")),
        });
    };

    let path = config_file_for_scope(spec.scope)?;
    let mut document = read_json_object(&path)?;

    if let Some(value) = input.value {
        let normalized = normalize_config_value(spec, value)?;
        let previous_value = get_nested_value(&document, spec.path).cloned();
        set_nested_value(&mut document, spec.path, normalized.clone());
        write_json_object(&path, &document)?;
        Ok(ConfigOutput {
            success: true,
            operation: Some(String::from("set")),
            setting: Some(setting.to_string()),
            value: Some(normalized.clone()),
            previous_value,
            new_value: Some(normalized),
            error: None,
        })
    } else {
        Ok(ConfigOutput {
            success: true,
            operation: Some(String::from("get")),
            setting: Some(setting.to_string()),
            value: get_nested_value(&document, spec.path).cloned(),
            previous_value: None,
            new_value: None,
            error: None,
        })
    }
}

fn execute_structured_output(input: StructuredOutputInput) -> StructuredOutputResult {
    StructuredOutputResult {
        data: String::from("Structured output provided successfully"),
        structured_output: input.0,
    }
}

fn execute_repl(input: ReplInput, should_cancel: &dyn Fn() -> bool) -> Result<ReplOutput, String> {
    runtime::document_safety::ensure_document_command_safe(&input.code).map_err(io_to_string)?;
    if input.code.trim().is_empty() {
        return Err(String::from("code must not be empty"));
    }
    if repl_invokes_latex_compiler(&input.code) {
        return Err(String::from(
            "REPL must not invoke pdflatex/xelatex/lualatex/latexmk. Use LaTeXCompile so Windows paths, engine selection, cache recovery, diagnostics, and repair guardrails stay consistent.",
        ));
    }
    let runtime = resolve_repl_runtime(&input.language)?;
    let started = Instant::now();
    let mut command = runtime::hidden_command(runtime.program);
    command.args(runtime.args).arg(&input.code);
    apply_child_utf8_env(&mut command);
    let output = runtime::run_managed_command_with_cancel(
        &mut command,
        format!(
            "REPL {}: {}",
            input.language,
            truncate_process_label(&input.code)
        ),
        input.timeout_ms.map(Duration::from_millis),
        true,
        should_cancel,
    )
    .map_err(|error| error.to_string())?;

    Ok(ReplOutput {
        language: input.language,
        stdout: runtime::decode_process_text(&output.stdout),
        stderr: repl_stderr(&output),
        exit_code: output.status.code().unwrap_or(1),
        duration_ms: started.elapsed().as_millis(),
    })
}

fn repl_invokes_latex_compiler(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    let names_tex_compiler = ["latexmk", "pdflatex", "xelatex", "lualatex"]
        .iter()
        .any(|compiler| lower.contains(compiler));
    if !names_tex_compiler {
        return false;
    }
    [
        "subprocess.",
        "os.system",
        "os.popen",
        "command::new",
        "processbuilder",
        "shell=true",
        "shell = true",
        "system(",
        "popen(",
        "spawn(",
        "run(",
    ]
    .iter()
    .any(|signal| lower.contains(signal))
        || lower.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with('!')
                && ["latexmk", "pdflatex", "xelatex", "lualatex"]
                    .iter()
                    .any(|compiler| line.contains(compiler))
        })
}

fn repl_stderr(output: &runtime::ManagedCommandOutput) -> String {
    let stderr = runtime::decode_process_text(&output.stderr);
    if output.timed_out {
        append_process_status_message(stderr, "REPL exceeded timeout")
    } else if output.interrupted {
        append_process_status_message(stderr, "REPL interrupted by user")
    } else {
        stderr
    }
}

struct ReplRuntime {
    program: &'static str,
    args: &'static [&'static str],
}

fn resolve_repl_runtime(language: &str) -> Result<ReplRuntime, String> {
    match language.trim().to_ascii_lowercase().as_str() {
        "python" | "py" => Ok(ReplRuntime {
            program: detect_first_command(&["python3", "python"])
                .ok_or_else(|| String::from("python runtime not found"))?,
            args: &["-c"],
        }),
        "javascript" | "js" | "node" => Ok(ReplRuntime {
            program: detect_first_command(&["node"])
                .ok_or_else(|| String::from("node runtime not found"))?,
            args: &["-e"],
        }),
        "sh" | "shell" | "bash" => Ok(ReplRuntime {
            program: detect_first_command(&["bash", "sh"])
                .ok_or_else(|| String::from("shell runtime not found"))?,
            args: &["-lc"],
        }),
        other => Err(format!("unsupported REPL language: {other}")),
    }
}

fn detect_first_command(commands: &[&'static str]) -> Option<&'static str> {
    commands
        .iter()
        .copied()
        .find(|command| runtime::command_exists(command))
}

#[derive(Clone, Copy)]
enum ConfigScope {
    Global,
    Settings,
}

#[derive(Clone, Copy)]
struct ConfigSettingSpec {
    scope: ConfigScope,
    kind: ConfigKind,
    path: &'static [&'static str],
    options: Option<&'static [&'static str]>,
}

#[derive(Clone, Copy)]
enum ConfigKind {
    Boolean,
    String,
}

fn supported_config_setting(setting: &str) -> Option<ConfigSettingSpec> {
    Some(match setting {
        "theme" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::String,
            path: &["theme"],
            options: None,
        },
        "editorMode" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::String,
            path: &["editorMode"],
            options: Some(&["default", "vim", "emacs"]),
        },
        "verbose" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::Boolean,
            path: &["verbose"],
            options: None,
        },
        "preferredNotifChannel" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::String,
            path: &["preferredNotifChannel"],
            options: None,
        },
        "autoCompactEnabled" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::Boolean,
            path: &["autoCompactEnabled"],
            options: None,
        },
        "autoMemoryEnabled" => ConfigSettingSpec {
            scope: ConfigScope::Settings,
            kind: ConfigKind::Boolean,
            path: &["autoMemoryEnabled"],
            options: None,
        },
        "autoDreamEnabled" => ConfigSettingSpec {
            scope: ConfigScope::Settings,
            kind: ConfigKind::Boolean,
            path: &["autoDreamEnabled"],
            options: None,
        },
        "fileCheckpointingEnabled" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::Boolean,
            path: &["fileCheckpointingEnabled"],
            options: None,
        },
        "showTurnDuration" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::Boolean,
            path: &["showTurnDuration"],
            options: None,
        },
        "terminalProgressBarEnabled" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::Boolean,
            path: &["terminalProgressBarEnabled"],
            options: None,
        },
        "todoFeatureEnabled" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::Boolean,
            path: &["todoFeatureEnabled"],
            options: None,
        },
        "model" => ConfigSettingSpec {
            scope: ConfigScope::Settings,
            kind: ConfigKind::String,
            path: &["model"],
            options: None,
        },
        "alwaysThinkingEnabled" => ConfigSettingSpec {
            scope: ConfigScope::Settings,
            kind: ConfigKind::Boolean,
            path: &["alwaysThinkingEnabled"],
            options: None,
        },
        "permissions.defaultMode" => ConfigSettingSpec {
            scope: ConfigScope::Settings,
            kind: ConfigKind::String,
            path: &["permissions", "defaultMode"],
            options: Some(&["default", "plan", "acceptEdits", "dontAsk", "auto"]),
        },
        "language" => ConfigSettingSpec {
            scope: ConfigScope::Settings,
            kind: ConfigKind::String,
            path: &["language"],
            options: None,
        },
        "teammateMode" => ConfigSettingSpec {
            scope: ConfigScope::Global,
            kind: ConfigKind::String,
            path: &["teammateMode"],
            options: Some(&["tmux", "in-process", "auto"]),
        },
        _ => return None,
    })
}

fn normalize_config_value(spec: ConfigSettingSpec, value: ConfigValue) -> Result<Value, String> {
    let normalized = match (spec.kind, value) {
        (ConfigKind::Boolean, ConfigValue::Bool(value)) => Value::Bool(value),
        (ConfigKind::Boolean, ConfigValue::String(value)) => {
            match value.trim().to_ascii_lowercase().as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => return Err(String::from("setting requires true or false")),
            }
        }
        (ConfigKind::Boolean, ConfigValue::Number(_)) => {
            return Err(String::from("setting requires true or false"))
        }
        (ConfigKind::String, ConfigValue::String(value)) => Value::String(value),
        (ConfigKind::String, ConfigValue::Bool(value)) => Value::String(value.to_string()),
        (ConfigKind::String, ConfigValue::Number(value)) => json!(value),
    };

    if let Some(options) = spec.options {
        let Some(as_str) = normalized.as_str() else {
            return Err(String::from("setting requires a string value"));
        };
        if !options.iter().any(|option| option == &as_str) {
            return Err(format!(
                "Invalid value \"{as_str}\". Options: {}",
                options.join(", ")
            ));
        }
    }

    Ok(normalized)
}

fn config_file_for_scope(scope: ConfigScope) -> Result<PathBuf, String> {
    let cwd = runtime::execution_current_dir().map_err(|error| error.to_string())?;
    Ok(match scope {
        ConfigScope::Global => config_home_dir()?.join("settings.json"),
        ConfigScope::Settings => cwd.join(".claude").join("settings.local.json"),
    })
}

fn config_home_dir() -> Result<PathBuf, String> {
    if let Ok(path) = std::env::var("CLAUDE_CONFIG_HOME") {
        return Ok(PathBuf::from(path));
    }
    let home = Ok::<String, String>(runtime::home_dir())?;
    Ok(PathBuf::from(home).join(".claude"))
}

fn read_json_object(path: &Path) -> Result<serde_json::Map<String, Value>, String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => {
            if contents.trim().is_empty() {
                return Ok(serde_json::Map::new());
            }
            serde_json::from_str::<Value>(&contents)
                .map_err(|error| error.to_string())?
                .as_object()
                .cloned()
                .ok_or_else(|| String::from("config file must contain a JSON object"))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Map::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn write_json_object(path: &Path, value: &serde_json::Map<String, Value>) -> Result<(), String> {
    let body = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    runtime::write_file_atomically(path, body).map_err(|error| error.to_string())
}

fn get_nested_value<'a>(
    value: &'a serde_json::Map<String, Value>,
    path: &[&str],
) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let mut current = value.get(*first)?;
    for key in rest {
        current = current.as_object()?.get(*key)?;
    }
    Some(current)
}

fn set_nested_value(root: &mut serde_json::Map<String, Value>, path: &[&str], new_value: Value) {
    let (first, rest) = path.split_first().expect("config path must not be empty");
    if rest.is_empty() {
        root.insert((*first).to_string(), new_value);
        return;
    }

    let entry = root
        .entry((*first).to_string())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(serde_json::Map::new());
    }
    let map = entry.as_object_mut().expect("object inserted");
    set_nested_value(map, rest, new_value);
}

fn iso8601_timestamp() -> String {
    if let Ok(output) = runtime::hidden_command("date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
    {
        if output.status.success() {
            return String::from_utf8_lossy(&output.stdout).trim().to_string();
        }
    }
    iso8601_now()
}

fn execute_powershell_with_cancel(
    input: PowerShellInput,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<runtime::BashCommandOutput> {
    let _ = &input.description;
    runtime::document_safety::ensure_document_command_safe(&input.command)?;
    let shell = detect_powershell_shell()?;
    execute_shell_command(
        shell,
        &input.command,
        input.timeout,
        input.run_in_background,
        should_cancel,
        on_progress,
    )
}

fn execute_latex_render(input: LatexRenderInput) -> Result<LatexRenderOutput, String> {
    let workspace = canonical_workspace_root()?;
    let template_path = resolve_existing_workspace_path(&input.template_path, &workspace)?;
    let data_path = resolve_existing_workspace_path(&input.data_path, &workspace)?;
    let output_path = resolve_output_workspace_path(&input.output_path, &workspace)?;
    if !latex_path_has_extension(&template_path, "tex") {
        return Err("LaTeXRender templatePath must point to a .tex file".to_string());
    }
    if !latex_path_has_extension(&data_path, "json") {
        return Err("LaTeXRender dataPath must point to a .json file".to_string());
    }
    if !latex_path_has_extension(&output_path, "tex") {
        return Err("LaTeXRender outputPath must end with .tex".to_string());
    }
    if template_path == output_path {
        return Err(
            "LaTeXRender outputPath must differ from templatePath so the template stays stable"
                .to_string(),
        );
    }

    let template = std::fs::read_to_string(&template_path).map_err(|error| {
        format!(
            "could not read LaTeX template {}: {error}",
            template_path.display()
        )
    })?;
    let data_text = std::fs::read_to_string(&data_path)
        .map_err(|error| format!("could not read LaTeX data {}: {error}", data_path.display()))?;
    let data: Value = serde_json::from_str(&data_text)
        .map_err(|error| format!("LaTeXRender dataPath must contain valid JSON: {error}"))?;
    if !data.is_object() {
        return Err("LaTeXRender dataPath must contain a JSON object at its root".to_string());
    }
    let rendered = render_latex_template(&template, &data, None, None)?;
    std::fs::write(&output_path, rendered.as_bytes()).map_err(|error| {
        format!(
            "could not write rendered LaTeX {}: {error}",
            output_path.display()
        )
    })?;

    Ok(LatexRenderOutput {
        template_path: workspace_relative_display(&template_path, &workspace),
        data_path: workspace_relative_display(&data_path, &workspace),
        output_path: workspace_relative_display(&output_path, &workspace),
        rendered_chars: rendered.chars().count(),
    })
}

fn render_latex_template(
    template: &str,
    root: &Value,
    current: Option<&Value>,
    index: Option<usize>,
) -> Result<String, String> {
    let mut output = String::new();
    let mut cursor = 0;
    while let Some(relative_start) = template[cursor..].find("{{#each ") {
        let start = cursor + relative_start;
        output.push_str(&render_latex_values(
            &template[cursor..start],
            root,
            current,
            index,
        )?);
        let marker_end = template[start..]
            .find("}}")
            .map(|offset| start + offset)
            .ok_or_else(|| "LaTeXRender found an unterminated {{#each ...}} marker".to_string())?;
        let path = template[start + "{{#each ".len()..marker_end].trim();
        if path.is_empty() {
            return Err("LaTeXRender {{#each ...}} requires a JSON array path".to_string());
        }
        let body_start = marker_end + 2;
        let (body_end, after_block) = find_latex_each_end(template, body_start)?;
        let values = resolve_latex_template_value(root, current, index, path)?;
        let rows = values
            .as_array()
            .ok_or_else(|| format!("LaTeXRender {{#each {path}}} expected a JSON array"))?;
        for (row_index, row) in rows.iter().enumerate() {
            output.push_str(&render_latex_template(
                &template[body_start..body_end],
                root,
                Some(row),
                Some(row_index),
            )?);
        }
        cursor = after_block;
    }
    output.push_str(&render_latex_values(
        &template[cursor..],
        root,
        current,
        index,
    )?);
    Ok(output)
}

fn find_latex_each_end(template: &str, body_start: usize) -> Result<(usize, usize), String> {
    let mut cursor = body_start;
    let mut depth = 1_u32;
    while cursor < template.len() {
        let next_open = template[cursor..]
            .find("{{#each ")
            .map(|offset| cursor + offset);
        let next_close = template[cursor..]
            .find("{{/each}}")
            .map(|offset| cursor + offset);
        match (next_open, next_close) {
            (_, None) => {
                return Err("LaTeXRender found {{#each ...}} without {{/each}}".to_string())
            }
            (Some(open), Some(close)) if open < close => {
                let marker_end = template[open..]
                    .find("}}")
                    .map(|offset| open + offset)
                    .ok_or_else(|| {
                        "LaTeXRender found an unterminated nested {{#each ...}} marker".to_string()
                    })?;
                depth += 1;
                cursor = marker_end + 2;
            }
            (_, Some(close)) => {
                depth -= 1;
                if depth == 0 {
                    return Ok((close, close + "{{/each}}".len()));
                }
                cursor = close + "{{/each}}".len();
            }
        }
    }
    Err("LaTeXRender found {{#each ...}} without {{/each}}".to_string())
}

fn render_latex_values(
    fragment: &str,
    root: &Value,
    current: Option<&Value>,
    index: Option<usize>,
) -> Result<String, String> {
    let mut output = String::new();
    let mut cursor = 0;
    while let Some(relative_start) = fragment[cursor..].find("{{") {
        let start = cursor + relative_start;
        output.push_str(&fragment[cursor..start]);
        let marker_end = fragment[start + 2..]
            .find("}}")
            .map(|offset| start + 2 + offset)
            .ok_or_else(|| "LaTeXRender found an unterminated {{field}} marker".to_string())?;
        let path = fragment[start + 2..marker_end].trim();
        if path.starts_with('#') || path.starts_with('/') {
            return Err(format!(
                "LaTeXRender unexpected template marker {{{{{path}}}}}"
            ));
        }
        if path == "@index" {
            let index = index.ok_or_else(|| {
                "LaTeXRender {{@index}} is only valid inside {{#each ...}}".to_string()
            })?;
            output.push_str(&index.to_string());
            cursor = marker_end + 2;
            continue;
        }
        let value = resolve_latex_template_value(root, current, index, path)?;
        output.push_str(&latex_escape_template_value(value)?);
        cursor = marker_end + 2;
    }
    output.push_str(&fragment[cursor..]);
    Ok(output)
}

fn resolve_latex_template_value<'a>(
    root: &'a Value,
    current: Option<&'a Value>,
    index: Option<usize>,
    path: &str,
) -> Result<&'a Value, String> {
    let (base, fields) = if path == "this" {
        (
            current.ok_or_else(|| {
                "LaTeXRender {{this}} is only valid inside {{#each ...}}".to_string()
            })?,
            "",
        )
    } else if let Some(fields) = path.strip_prefix("this.") {
        (
            current.ok_or_else(|| {
                "LaTeXRender {{this.*}} is only valid inside {{#each ...}}".to_string()
            })?,
            fields,
        )
    } else {
        (root, path)
    };
    let mut value = base;
    for field in fields.split('.').filter(|field| !field.is_empty()) {
        value = value
            .as_object()
            .and_then(|object| object.get(field))
            .ok_or_else(|| format!("LaTeXRender could not resolve JSON field `{path}`"))?;
    }
    let _ = index;
    Ok(value)
}

fn latex_escape_template_value(value: &Value) -> Result<String, String> {
    let text = match value {
        Value::Null => String::new(),
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Array(_) | Value::Object(_) => {
            return Err(
                "LaTeXRender markers must resolve to a scalar; use {{#each ...}} for arrays"
                    .to_string(),
            )
        }
    };
    Ok(text
        .chars()
        .map(|character| match character {
            '\\' => r"\textbackslash{}".to_string(),
            '{' => r"\{".to_string(),
            '}' => r"\}".to_string(),
            '$' => r"\$".to_string(),
            '&' => r"\&".to_string(),
            '#' => r"\#".to_string(),
            '%' => r"\%".to_string(),
            '_' => r"\_".to_string(),
            '~' => r"\textasciitilde{}".to_string(),
            '^' => r"\textasciicircum{}".to_string(),
            other => other.to_string(),
        })
        .collect())
}

/// The Typeset choices a build of this workspace should honour whoever starts
/// it: the main document and the engine the user picked in Desktop. They used
/// to live only in the WebView's local storage, so the agent's LaTeXCompile
/// built a chapter on its own, or a Chinese paper with pdflatex, and then
/// "fixed" sources that were never wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatexProjectSettings {
    /// Workspace-relative path of the root document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_document: Option<String>,
    /// `pdflatex`, `xelatex` or `lualatex`; absent means detect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
}

pub fn latex_project_settings_path(workspace: &Path) -> PathBuf {
    layout::project_data_dir_at(workspace)
        .join("typeset")
        .join("settings.json")
}

/// Missing or unreadable settings are simply "no choices made".
pub fn read_latex_project_settings(workspace: &Path) -> LatexProjectSettings {
    std::fs::read(latex_project_settings_path(workspace))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatexProjectSettings>(&bytes).ok())
        .map(|mut settings| {
            settings.main_document = settings
                .main_document
                .map(|path| path.trim().to_string())
                .filter(|path| !path.is_empty());
            settings.engine = settings
                .engine
                .filter(|engine| matches!(engine.as_str(), "pdflatex" | "xelatex" | "lualatex"));
            settings
        })
        .unwrap_or_default()
}

pub fn write_latex_project_settings(
    workspace: &Path,
    settings: &LatexProjectSettings,
) -> Result<(), String> {
    let path = latex_project_settings_path(workspace);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let body = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
    runtime::write_file_atomically(&path, &body).map_err(|error| error.to_string())
}

/// Whether a `.tex` file is a document of its own rather than a chapter.
fn latex_file_declares_documentclass(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| {
        runtime::decode_process_text(&bytes)
            .lines()
            .map(latex_line_without_comment)
            .any(|line| line.contains("\\documentclass") || line.contains("\\documentstyle"))
    })
}

/// What a compile of `input_path` should build. A chapter (no
/// `\documentclass`) cannot be built alone, so it builds the main document
/// the user set in Typeset, with a note saying so.
fn latex_compile_target(
    input_path: &Path,
    workspace: &Path,
    settings: &LatexProjectSettings,
) -> (PathBuf, Option<String>) {
    if latex_file_declares_documentclass(input_path) {
        return (input_path.to_path_buf(), None);
    }
    let Some(main) = settings
        .main_document
        .as_deref()
        .and_then(|main| resolve_existing_workspace_path(main, workspace).ok())
        .filter(|main| main != input_path && latex_file_declares_documentclass(main))
    else {
        return (input_path.to_path_buf(), None);
    };
    let note = format!(
        "{} has no \\documentclass; compiled the project's main document {} instead (Typeset main document setting).",
        workspace_relative_display(input_path, workspace),
        workspace_relative_display(&main, workspace),
    );
    (main, Some(note))
}

fn execute_latex_compile(
    input: LatexCompileInput,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> Result<LatexCompileOutput, String> {
    let workspace = canonical_workspace_root()?;
    let mut input_path = resolve_existing_workspace_path(&input.input_path, &workspace)?;
    if !input_path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("tex"))
    {
        return Err("LaTeXCompile inputPath must point to a .tex file".to_string());
    }
    let settings = read_latex_project_settings(&workspace);
    let (target, settings_note) = latex_compile_target(&input_path, &workspace, &settings);
    input_path = target;
    let output_path = match input.output_path.as_deref() {
        Some(path) => resolve_output_workspace_path(path, &workspace)?,
        None => input_path.with_extension("pdf"),
    };
    if !output_path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
    {
        return Err("LaTeXCompile outputPath must end with .pdf".to_string());
    }
    let mut output = compile_latex_document(
        LatexCompileRequest {
            input_path: input_path.clone(),
            output_path: output_path.clone(),
            // The engine chosen in Typeset applies unless the call names a
            // compiler itself.
            engine: input
                .compiler
                .is_none()
                .then(|| settings.engine.clone())
                .flatten(),
            compiler: input.compiler,
            timeout_ms: input.timeout_ms,
            clean_cache: false,
            continue_on_error: false,
        },
        &workspace,
        should_cancel,
        on_progress,
    )?;
    if let Some(note) = settings_note {
        output.stdout = format!("{note}\n{}", output.stdout);
    }
    output.input_path = workspace_relative_display(&input_path, &workspace);
    output.output_path = workspace_relative_display(&output_path, &workspace);
    Ok(output)
}

/// Wait for another build writing the same folder to finish — answering the
/// Stop button and the time budget meanwhile. A Desktop compile queued behind
/// the agent's used to sit in "Compiling…" until that build ended, whatever
/// the user pressed. `Err(true)` means the budget ran out, `Err(false)` that
/// the caller cancelled.
fn wait_for_latex_output_directory<'lock>(
    lock: &'lock Mutex<()>,
    budget: &LatexCompileBudget,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> Result<std::sync::MutexGuard<'lock, ()>, bool> {
    let mut last_report: Option<Instant> = None;
    loop {
        match lock.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        if should_cancel() {
            return Err(false);
        }
        if budget.remaining().is_zero() {
            return Err(true);
        }
        if last_report.is_none_or(|reported| reported.elapsed() >= Duration::from_secs(1)) {
            last_report = Some(Instant::now());
            on_progress(ToolProgress {
                elapsed_ms: budget.started.elapsed().as_millis() as u64,
                timeout_ms: Some(budget.timeout.as_millis() as u64),
                pid: None,
                stdout_tail: None,
                stderr_tail: Some(
                    "Waiting for another LaTeX build of this folder to finish…".to_string(),
                ),
                near_timeout: false,
                message: "Waiting for another build".to_string(),
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The result of a compile that was cancelled or ran out of time before it
/// could start, so callers handle it like any other interrupted build.
fn latex_compile_never_started(
    input_path: &Path,
    output_path: &Path,
    expected_pdf: &Path,
    timed_out: bool,
    timeout_ms: u64,
    started: Instant,
) -> LatexCompileOutput {
    let (stderr, interpretation) = if timed_out {
        (
            format!("LaTeXCompile exceeded timeout of {timeout_ms} ms while waiting for another build of this folder"),
            "timeout",
        )
    } else {
        (
            "LaTeXCompile interrupted by user while waiting for another build of this folder"
                .to_string(),
            "interrupted",
        )
    };
    let diagnostics = extract_latex_diagnostics("", &stderr, false, Some(interpretation));
    let repair_guidance = Some(latex_repair_guidance(&diagnostics));
    LatexCompileOutput {
        success: false,
        input_path: input_path.display().to_string(),
        output_path: output_path.display().to_string(),
        engine: String::new(),
        stdout: String::new(),
        stderr,
        exit_code: None,
        interrupted: true,
        timed_out,
        duration_ms: started.elapsed().as_millis(),
        return_code_interpretation: Some(interpretation.to_string()),
        diagnostics,
        repair_guidance,
        pdf_state: if expected_pdf.is_file() || output_path.is_file() {
            LatexPdfState::Stale
        } else {
            LatexPdfState::Missing
        },
        root_source_hash: String::new(),
        pdf_hash: latex_file_hash(output_path),
        compiled_at_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    }
}

fn latex_output_directory_lock(output_dir: &Path) -> Arc<Mutex<()>> {
    let key = runtime::canonicalize(output_dir).unwrap_or_else(|_| output_dir.to_path_buf());
    let mut locks = LATEX_OUTPUT_DIRECTORY_LOCKS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    lock
}

/// Compile a TeX root with one shared engine-selection, cache-recovery,
/// cancellation, diagnostic, and provenance path for the desktop and Agent.
/// Paths must already have been validated by the caller.
pub fn compile_latex_document(
    request: LatexCompileRequest,
    workspace: &Path,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> Result<LatexCompileOutput, String> {
    let input_path = request.input_path;
    let output_path = request.output_path;
    let output_dir = output_path
        .parent()
        .ok_or_else(|| "outputPath must include a file name".to_string())?;
    let source_dir = input_path
        .parent()
        .ok_or_else(|| "inputPath must include a file name".to_string())?;
    std::fs::create_dir_all(output_dir).map_err(|error| error.to_string())?;
    let expected_pdf = output_dir
        .join(
            input_path
                .file_stem()
                .ok_or_else(|| "inputPath must include a file name".to_string())?,
        )
        .with_extension("pdf");
    // The budget starts now, not once the folder is free: waiting behind
    // another build is part of how long this compile takes.
    let timeout_ms = latex_compile_timeout_ms(request.timeout_ms);
    let started = Instant::now();
    let budget = LatexCompileBudget {
        started,
        timeout: Duration::from_millis(timeout_ms),
    };
    // TeX writes auxiliary files and its PDF directly into `output_dir`. Keep
    // the whole artifact lifecycle (including the final copy/fingerprint) to a
    // single writer so two foreground compiles cannot consume each other's PDF.
    let output_directory_lock = latex_output_directory_lock(output_dir);
    let _output_directory_guard = match wait_for_latex_output_directory(
        &output_directory_lock,
        &budget,
        should_cancel,
        on_progress,
    ) {
        Ok(guard) => guard,
        Err(timed_out) => {
            return Ok(latex_compile_never_started(
                &input_path,
                &output_path,
                &expected_pdf,
                timed_out,
                timeout_ms,
                started,
            ));
        }
    };
    // Capture the complete discoverable project input set before launching TeX
    // (and after any wait, so edits made meanwhile are not "changed during the
    // build"). The manifest is both the provenance hash shown to users and the
    // guard against accepting a PDF assembled while an editor was writing.
    let input_snapshot = latex_input_snapshot(&input_path, workspace);
    let compile_input_hash = latex_input_manifest_hash(&input_snapshot, workspace);
    let expected_pdf_before = latex_output_fingerprint(&expected_pdf);
    let final_log_path = expected_pdf.with_extension("log");
    let compile_started_at = SystemTime::now();
    let cache_note = if request.clean_cache {
        let removed = remove_known_latex_cache_files(&input_path, output_dir)?;
        Some(format!(
            "LaTeX cache cleared ({removed} auxiliary file(s) removed) before recompiling."
        ))
    } else {
        None
    };
    let (engine, output) = run_latex_compile_process(
        request.compiler.as_deref(),
        request.engine.as_deref(),
        &input_path,
        source_dir,
        output_dir,
        &budget,
        workspace,
        request.continue_on_error,
        should_cancel,
        on_progress,
    )?;
    if expected_pdf.is_file() && expected_pdf != output_path {
        std::fs::copy(&expected_pdf, &output_path).map_err(|error| error.to_string())?;
    }

    let stdout = cache_note.map_or_else(
        || runtime::decode_process_text(&output.stdout),
        |note| format!("{note}\n{}", runtime::decode_process_text(&output.stdout)),
    );
    let mut stderr = runtime::decode_process_text(&output.stderr);
    let mut return_code_interpretation = None;
    if output.timed_out {
        stderr = append_process_status_message(
            stderr,
            &format!("LaTeXCompile exceeded timeout of {timeout_ms} ms"),
        );
        return_code_interpretation = Some("timeout".to_string());
    } else if output.interrupted {
        stderr = append_process_status_message(stderr, "LaTeXCompile interrupted by user");
        return_code_interpretation = Some("interrupted".to_string());
    } else if let Some(code) = output.status.code().filter(|code| *code != 0) {
        return_code_interpretation = Some(format!("exit_code:{code}"));
    }

    let mut success = !output.interrupted
        && !output.timed_out
        && output.status.success()
        && output_path.is_file();
    if !output.interrupted && !output.timed_out && output.status.success() && !output_path.is_file()
    {
        success = false;
        stderr = append_process_status_message(stderr, "LaTeXCompile produced no output PDF");
        return_code_interpretation = Some("missing_output".to_string());
    }
    let inputs_changed = latex_input_snapshot_changed(&input_snapshot);
    if inputs_changed {
        stderr = append_process_status_message(
            stderr,
            "LaTeX project inputs changed during compilation; the generated PDF is available but marked stale. Recompile the stable project state.",
        );
        return_code_interpretation = Some("inputs_changed".to_string());
    }
    let pdf_state = latex_pdf_state_after_compile(
        inputs_changed,
        success,
        request.continue_on_error,
        output.interrupted,
        output.timed_out,
        expected_pdf_before.as_ref(),
        latex_output_fingerprint(&expected_pdf).as_ref(),
        output_path.is_file(),
    );
    let final_log = latex_log_written_since(&final_log_path, compile_started_at);
    let diagnostics = extract_latex_diagnostics_from(
        &stdout,
        &stderr,
        final_log.as_deref(),
        Some(source_dir),
        success,
        return_code_interpretation.as_deref(),
    );
    let repair_guidance = (!success).then(|| latex_repair_guidance(&diagnostics));

    Ok(LatexCompileOutput {
        success,
        input_path: input_path.display().to_string(),
        output_path: output_path.display().to_string(),
        engine,
        stdout,
        stderr,
        exit_code: output.status.code(),
        interrupted: output.interrupted,
        timed_out: output.timed_out,
        duration_ms: started.elapsed().as_millis(),
        return_code_interpretation,
        diagnostics,
        repair_guidance,
        pdf_state,
        root_source_hash: compile_input_hash,
        pdf_hash: latex_file_hash(&output_path),
        compiled_at_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LatexOutputFingerprint {
    length: u64,
    modified: Option<SystemTime>,
}

fn latex_output_fingerprint(path: &Path) -> Option<LatexOutputFingerprint> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(LatexOutputFingerprint {
        length: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn latex_pdf_state(
    success: bool,
    _continue_on_error: bool,
    interrupted: bool,
    timed_out: bool,
    before: Option<&LatexOutputFingerprint>,
    after: Option<&LatexOutputFingerprint>,
    output_exists: bool,
) -> LatexPdfState {
    if success {
        LatexPdfState::Fresh
    } else if !interrupted && !timed_out && before != after && output_exists {
        // This run wrote the PDF even though something reported failure — with
        // halt-on-error that is a later step (BibTeX, biber, makeindex), since
        // a halted TeX pass writes no PDF. It is this build's output with
        // problems, not a leftover: calling it stale hid it behind "showing
        // the last verified PDF" and turned SyncTeX off.
        LatexPdfState::Partial
    } else if output_exists {
        LatexPdfState::Stale
    } else {
        LatexPdfState::Missing
    }
}

fn latex_pdf_state_after_compile(
    inputs_changed: bool,
    success: bool,
    continue_on_error: bool,
    interrupted: bool,
    timed_out: bool,
    before: Option<&LatexOutputFingerprint>,
    after: Option<&LatexOutputFingerprint>,
    output_exists: bool,
) -> LatexPdfState {
    if inputs_changed {
        if output_exists {
            LatexPdfState::Stale
        } else {
            LatexPdfState::Missing
        }
    } else {
        latex_pdf_state(
            success,
            continue_on_error,
            interrupted,
            timed_out,
            before,
            after,
            output_exists,
        )
    }
}

/// The `.log` this compile's last engine pass wrote; `None` when the engine
/// never got that far (a missing binary, a crash) and stdout is all there is.
fn latex_log_written_since(path: &Path, since: SystemTime) -> Option<String> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    // Coarse filesystem clocks can stamp a file written right after `since`
    // a little before it.
    if modified + Duration::from_secs(2) < since {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(runtime::decode_process_text(&bytes))
}

fn latex_file_hash(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    Some(format!("{:x}", hasher.finalize()))
}

fn latex_source_without_comment(line: &str) -> &str {
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if character == '%' && !escaped {
            return &line[..index];
        }
        escaped = character == '\\' && !escaped;
        if character != '\\' {
            escaped = false;
        }
    }
    line
}

fn latex_source_command_arguments(line: &str, command: &str) -> Vec<String> {
    let needle = format!("\\{command}");
    let mut rest = line;
    let mut arguments = Vec::new();
    while let Some(index) = rest.find(&needle) {
        rest = &rest[index + needle.len()..];
        let mut trimmed = rest.trim_start();
        while let Some(optional) = trimmed.strip_prefix('[') {
            let Some(end) = optional.find(']') else {
                break;
            };
            trimmed = optional[end + 1..].trim_start();
        }
        let Some(argument) = trimmed.strip_prefix('{') else {
            continue;
        };
        let Some(end) = argument.find('}') else {
            continue;
        };
        arguments.push(argument[..end].trim().to_string());
        rest = &argument[end + 1..];
    }
    arguments
}

fn latex_source_command_pairs(line: &str, command: &str) -> Vec<(String, String)> {
    let needle = format!("\\{command}");
    let mut rest = line;
    let mut pairs = Vec::new();
    while let Some(index) = rest.find(&needle) {
        rest = &rest[index + needle.len()..];
        let mut trimmed = rest.trim_start();
        while let Some(optional) = trimmed.strip_prefix('[') {
            let Some(end) = optional.find(']') else {
                break;
            };
            trimmed = optional[end + 1..].trim_start();
        }
        let Some(first) = trimmed.strip_prefix('{') else {
            continue;
        };
        let Some(first_end) = first.find('}') else {
            continue;
        };
        let after_first = first[first_end + 1..].trim_start();
        let Some(second) = after_first.strip_prefix('{') else {
            rest = after_first;
            continue;
        };
        let Some(second_end) = second.find('}') else {
            rest = second;
            continue;
        };
        pairs.push((
            first[..first_end].trim().to_string(),
            second[..second_end].trim().to_string(),
        ));
        rest = &second[second_end + 1..];
    }
    pairs
}

fn latex_dependency_variants(base: &Path, value: &str, extensions: &[&str]) -> Vec<PathBuf> {
    let value = value
        .trim()
        .trim_matches(['\'', '"'])
        .trim_start_matches("file:");
    if value.is_empty() || value.contains('#') {
        return Vec::new();
    }
    let value = value.replace('\\', "/");
    let path = base.join(value);
    if path.extension().is_some() || extensions.is_empty() {
        return vec![path];
    }
    extensions
        .iter()
        .map(|extension| path.with_extension(extension))
        .collect()
}

fn latex_discover_dependencies(source_path: &Path, compile_root_dir: &Path) -> Vec<PathBuf> {
    let Ok(source) = std::fs::read(source_path) else {
        return Vec::new();
    };
    let source = String::from_utf8_lossy(&source);
    let source_dir = source_path.parent().unwrap_or(compile_root_dir);
    let bases = if source_dir == compile_root_dir {
        vec![compile_root_dir]
    } else {
        vec![compile_root_dir, source_dir]
    };
    let mut dependencies = Vec::new();
    for line in source.lines().map(latex_source_without_comment) {
        for command in ["input", "include", "subfile"] {
            for argument in latex_source_command_arguments(line, command) {
                for base in &bases {
                    dependencies.extend(latex_dependency_variants(base, &argument, &["tex"]));
                }
            }
        }
        for command in ["import", "subimport"] {
            for (directory, file) in latex_source_command_pairs(line, command) {
                let joined = Path::new(&directory).join(file);
                let joined = joined.to_string_lossy();
                for base in [source_dir, compile_root_dir] {
                    dependencies.extend(latex_dependency_variants(base, &joined, &["tex"]));
                }
            }
        }
        for argument in latex_source_command_arguments(line, "includegraphics") {
            for base in &bases {
                dependencies.extend(latex_dependency_variants(
                    base,
                    &argument,
                    &["pdf", "png", "jpg", "jpeg", "eps", "svg"],
                ));
            }
        }
        for command in ["bibliography", "addbibresource"] {
            for argument in latex_source_command_arguments(line, command) {
                for item in argument.split(',') {
                    for base in &bases {
                        dependencies.extend(latex_dependency_variants(base, item, &["bib"]));
                    }
                }
            }
        }
        for argument in latex_source_command_arguments(line, "bibliographystyle") {
            for base in &bases {
                dependencies.extend(latex_dependency_variants(base, &argument, &["bst"]));
            }
        }
        for argument in latex_source_command_arguments(line, "documentclass") {
            for base in &bases {
                dependencies.extend(latex_dependency_variants(base, &argument, &["cls"]));
            }
        }
        for argument in latex_source_command_arguments(line, "usepackage") {
            for package in argument.split(',') {
                for base in &bases {
                    dependencies.extend(latex_dependency_variants(base, package, &["sty"]));
                }
            }
        }
    }
    dependencies
}

fn latex_input_snapshot(input_path: &Path, workspace: &Path) -> BTreeMap<PathBuf, String> {
    let Some(root_dir) = input_path.parent() else {
        return BTreeMap::new();
    };
    // Normalized once, because this containment test fails *silently*: a
    // verbatim root never prefixes a normalized child, so every dependency
    // would be dropped and the empty manifest would report a stale PDF as
    // up to date rather than raising anything.
    let workspace = runtime::plain_path(workspace);
    let mut pending = vec![input_path.to_path_buf()];
    let mut snapshot = BTreeMap::new();
    while let Some(path) = pending.pop() {
        let Ok(path) = runtime::canonicalize(&path) else {
            continue;
        };
        if !path.starts_with(&workspace) || snapshot.contains_key(&path) {
            continue;
        }
        let Some(hash) = latex_file_hash(&path) else {
            continue;
        };
        snapshot.insert(path.clone(), hash);
        let parse_dependencies = path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "tex" | "sty" | "cls" | "bbx" | "cbx"
                )
            });
        if parse_dependencies {
            pending.extend(
                latex_discover_dependencies(&path, root_dir)
                    .into_iter()
                    .filter(|dependency| dependency.is_file()),
            );
        }
    }
    snapshot
}

fn latex_input_manifest_hash(snapshot: &BTreeMap<PathBuf, String>, workspace: &Path) -> String {
    // Same normalization as the snapshot: a root in the other spelling would
    // strip nothing, quietly hashing absolute paths and making the manifest
    // differ between two machines holding identical sources.
    let workspace = runtime::plain_path(workspace);
    let mut hasher = Sha256::new();
    for (path, hash) in snapshot {
        let relative = path.strip_prefix(&workspace).unwrap_or(path);
        hasher.update(relative.to_string_lossy().replace('\\', "/").as_bytes());
        hasher.update([0]);
        hasher.update(hash.as_bytes());
        hasher.update([0]);
    }
    format!("{:x}", hasher.finalize())
}

fn latex_input_snapshot_changed(snapshot: &BTreeMap<PathBuf, String>) -> bool {
    snapshot
        .iter()
        .any(|(path, expected_hash)| latex_file_hash(path).as_ref() != Some(expected_hash))
}

#[allow(clippy::too_many_arguments)]
fn run_latex_compile_process(
    compiler: Option<&str>,
    engine_override: Option<&str>,
    input_path: &Path,
    source_dir: &Path,
    output_dir: &Path,
    budget: &LatexCompileBudget,
    workspace: &Path,
    continue_on_error: bool,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> Result<(String, runtime::ManagedCommandOutput), String> {
    let preferred_engine = match engine_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(engine) => LatexEnginePreference::parse(engine)?,
        None => preferred_latex_engine(input_path),
    };
    if let Some(compiler) = compiler.map(str::trim).filter(|value| !value.is_empty()) {
        if !matches!(compiler, "latexmk" | "xelatex" | "pdflatex" | "lualatex") {
            return Err(format!(
                "unsupported LaTeX compiler `{compiler}`; expected latexmk, xelatex, pdflatex, or lualatex"
            ));
        }
        if compiler == "latexmk" {
            let (engine, output) = run_latexmk_with_retries(
                preferred_engine,
                input_path,
                source_dir,
                output_dir,
                budget,
                workspace,
                continue_on_error,
                should_cancel,
                on_progress,
            )
            .map_err(|error| format!("LaTeX command `latexmk` failed to start: {error}"))?;
            return Ok((engine, output));
        }
        let output = run_latex_engine(
            compiler,
            input_path,
            source_dir,
            output_dir,
            budget,
            workspace,
            continue_on_error,
            should_cancel,
            on_progress,
        )
        .map_err(|error| format!("LaTeX command `{compiler}` failed to start: {error}"))?;
        return Ok((compiler.to_string(), output));
    }

    match run_latexmk_with_retries(
        preferred_engine,
        input_path,
        source_dir,
        output_dir,
        budget,
        workspace,
        continue_on_error,
        should_cancel,
        on_progress,
    ) {
        Ok((engine, output)) => return Ok((engine, output)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("LaTeX command `latexmk` failed to start: {error}")),
    }

    let mut not_found = vec!["latexmk".to_string()];
    for compiler in preferred_engine.fallback_engines() {
        match run_latex_engine(
            compiler,
            input_path,
            source_dir,
            output_dir,
            budget,
            workspace,
            continue_on_error,
            should_cancel,
            on_progress,
        ) {
            Ok(output) => {
                // Detection guessed pdflatex but a package refused it (fontspec,
                // xeCJK, unicode-math): rebuild once with XeLaTeX, as the
                // latexmk path already does.
                if *compiler == "pdflatex"
                    && !output.interrupted
                    && !output.timed_out
                    && latex_output_needs_unicode_engine(&output)
                {
                    match run_latex_engine(
                        "xelatex",
                        input_path,
                        source_dir,
                        output_dir,
                        budget,
                        workspace,
                        continue_on_error,
                        should_cancel,
                        on_progress,
                    ) {
                        Ok(retried) => return Ok(("xelatex".to_string(), retried)),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(format!(
                                "LaTeX command `xelatex` failed to start: {error}"
                            ));
                        }
                    }
                }
                return Ok(((*compiler).to_string(), output));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                not_found.push((*compiler).to_string());
            }
            Err(error) => {
                return Err(format!(
                    "LaTeX command `{compiler}` failed to start: {error}"
                ));
            }
        }
    }

    Err(format!(
        "LaTeX command not found. Tried: {}. Install TeX Live and ensure latexmk/xelatex/pdflatex/lualatex are on PATH.",
        not_found.join(", ")
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_latexmk_with_retries(
    preferred_engine: LatexEnginePreference,
    input_path: &Path,
    source_dir: &Path,
    output_dir: &Path,
    budget: &LatexCompileBudget,
    workspace: &Path,
    continue_on_error: bool,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<(String, runtime::ManagedCommandOutput)> {
    let mut engine = preferred_engine;
    let mut output = run_latexmk(
        engine,
        input_path,
        source_dir,
        output_dir,
        budget,
        workspace,
        continue_on_error,
        should_cancel,
        on_progress,
    )?;
    if output.interrupted || output.timed_out {
        return Ok((engine.latexmk_label().to_string(), output));
    }
    if engine == LatexEnginePreference::PdfLatex && latex_output_needs_unicode_engine(&output) {
        engine = LatexEnginePreference::XeLatex;
        output = run_latexmk(
            engine,
            input_path,
            source_dir,
            output_dir,
            budget,
            workspace,
            continue_on_error,
            should_cancel,
            on_progress,
        )?;
    }
    if !output.interrupted && !output.timed_out && latexmk_output_reports_stale_failure(&output) {
        let removed = remove_known_latex_cache_files(input_path, output_dir)
            .map_err(std::io::Error::other)?;
        let mut retry = run_latexmk(
            engine,
            input_path,
            source_dir,
            output_dir,
            budget,
            workspace,
            continue_on_error,
            should_cancel,
            on_progress,
        )?;
        let note =
            format!("LaTeXCompile removed {removed} stale auxiliary file(s) and retried latexmk.");
        retry.stdout = join_process_bytes(note.into_bytes(), retry.stdout);
        output = retry;
    }
    Ok((engine.latexmk_label().to_string(), output))
}

#[allow(clippy::too_many_arguments)]
fn run_latexmk(
    engine: LatexEnginePreference,
    input_path: &Path,
    source_dir: &Path,
    output_dir: &Path,
    budget: &LatexCompileBudget,
    workspace: &Path,
    continue_on_error: bool,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<runtime::ManagedCommandOutput> {
    let mut process = runtime::hidden_command("latexmk");
    let source_dir = tex_tool_path(source_dir);
    let output_dir = tex_tool_path(output_dir);
    process
        .arg(engine.latexmk_arg())
        .arg("-interaction=nonstopmode")
        .arg("-file-line-error")
        .arg("-synctex=1")
        .arg(format!("-outdir={}", output_dir.display()));
    if !continue_on_error {
        process.arg("-halt-on-error");
    }
    process
        .arg(tex_input_name(input_path))
        .current_dir(source_dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    run_latex_process(
        &mut process,
        "latexmk",
        input_path,
        workspace,
        budget,
        should_cancel,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_latex_engine(
    engine: &str,
    input_path: &Path,
    source_dir: &Path,
    output_dir: &Path,
    budget: &LatexCompileBudget,
    workspace: &Path,
    continue_on_error: bool,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<runtime::ManagedCommandOutput> {
    // Without latexmk nothing else drives the auxiliary tools, so this does
    // the minimum latexmk would: one pass, the bibliography and index, then
    // enough passes to settle references. (It used to run the engine twice
    // and stop, so a biblatex/BibTeX document "compiled" with every citation
    // printed as `[?]` and an empty reference list.)
    let run = |on_progress: &mut dyn FnMut(ToolProgress)| -> std::io::Result<runtime::ManagedCommandOutput> {
        run_single_latex_engine(
            engine,
            input_path,
            source_dir,
            output_dir,
            budget,
            workspace,
            continue_on_error,
            should_cancel,
            on_progress,
        )
    };
    let first = run(on_progress)?;
    if first.interrupted || first.timed_out || !first.status.success() {
        return Ok(first);
    }
    let mut stderr = first.stderr;
    let mut auxiliary_stdout = Vec::new();
    let mut output_pipe_held = first.output_pipe_held;
    let mut output_truncated = first.output_truncated;
    let mut auxiliary_ran = false;
    for tool in latex_auxiliary_tools(input_path, source_dir, output_dir) {
        match run_latex_auxiliary_tool(
            &tool,
            input_path,
            workspace,
            budget,
            should_cancel,
            on_progress,
        ) {
            Ok(output) => {
                auxiliary_ran = true;
                output_pipe_held |= output.output_pipe_held;
                output_truncated |= output.output_truncated;
                auxiliary_stdout = join_process_bytes(auxiliary_stdout, output.stdout);
                stderr = join_process_bytes(stderr, output.stderr);
                if output.interrupted || output.timed_out {
                    return Ok(runtime::ManagedCommandOutput {
                        stdout: auxiliary_stdout,
                        stderr,
                        output_pipe_held,
                        output_truncated,
                        ..output
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                stderr = join_process_bytes(
                    stderr,
                    format!(
                        "`{}` was not found on PATH, so the {} was not built.\n",
                        tool.program, tool.purpose
                    )
                    .into_bytes(),
                );
            }
            Err(error) => return Err(error),
        }
    }
    let mut remaining = if auxiliary_ran { 2 } else { 1 };
    let mut rerun_available = true;
    let last = loop {
        let output = run(on_progress)?;
        remaining -= 1;
        if output.interrupted || output.timed_out || !output.status.success() {
            break output;
        }
        if remaining == 0 {
            if rerun_available && latex_output_requests_rerun(&output.stdout) {
                rerun_available = false;
                remaining = 1;
            } else {
                break output;
            }
        }
        output_pipe_held |= output.output_pipe_held;
        output_truncated |= output.output_truncated;
        stderr = join_process_bytes(stderr, output.stderr);
    };
    // Only the last pass's log is the document's state: earlier passes report
    // "Citation undefined" and "Rerun" notices that the later ones resolved.
    Ok(runtime::ManagedCommandOutput {
        stdout: join_process_bytes(auxiliary_stdout, last.stdout),
        stderr: join_process_bytes(stderr, last.stderr),
        status: last.status,
        interrupted: last.interrupted,
        timed_out: last.timed_out,
        output_pipe_held: output_pipe_held || last.output_pipe_held,
        output_truncated: output_truncated || last.output_truncated,
        adopted_background_pid: last.adopted_background_pid,
    })
}

/// A bibliography or index processor the direct-engine path has to run.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LatexAuxiliaryTool {
    program: &'static str,
    purpose: &'static str,
    args: Vec<std::ffi::OsString>,
    current_dir: PathBuf,
    env: Vec<(&'static str, std::ffi::OsString)>,
}

/// What the first engine pass asked for. biblatex's biber backend writes a
/// `.bcf` and `\abx@aux@…` records into the `.aux` (checked so a stale `.bcf`
/// from an earlier biblatex build does not win); classic BibTeX — including
/// biblatex's `backend=bibtex` — leaves `\bibdata{…}` in the `.aux`.
fn latex_auxiliary_tools(
    input_path: &Path,
    source_dir: &Path,
    output_dir: &Path,
) -> Vec<LatexAuxiliaryTool> {
    let Some(stem) = input_path.file_stem() else {
        return Vec::new();
    };
    let named = |extension: &str| {
        let mut name = stem.to_os_string();
        name.push(".");
        name.push(extension);
        output_dir.join(name)
    };
    let source = tex_tool_path(source_dir);
    let output = tex_tool_path(output_dir);
    let aux = fs::read(named("aux"))
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let mut tools = Vec::new();
    if aux.contains("\\bibdata{") {
        // BibTeX writes beside the `.aux`, so it runs in the output folder and
        // finds the author's `.bib`/`.bst` through the kpathsea search path.
        let separator = if cfg!(windows) { ";" } else { ":" };
        let search_path = |variable: &'static str| {
            let mut value = source.clone().into_os_string();
            value.push(separator);
            if let Some(existing) = std::env::var_os(variable).filter(|value| !value.is_empty()) {
                value.push(existing);
            }
            (variable, value)
        };
        tools.push(LatexAuxiliaryTool {
            program: "bibtex",
            purpose: "bibliography",
            args: vec![stem.to_os_string()],
            current_dir: output.clone(),
            env: vec![search_path("BIBINPUTS"), search_path("BSTINPUTS")],
        });
    } else if aux.contains("\\abx@aux@") && named("bcf").is_file() {
        // biber resolves `\addbibresource` paths against its working folder,
        // which is where the author wrote them from.
        tools.push(LatexAuxiliaryTool {
            program: "biber",
            purpose: "bibliography",
            args: vec![
                "--input-directory".into(),
                output.clone().into_os_string(),
                "--output-directory".into(),
                output.clone().into_os_string(),
                stem.to_os_string(),
            ],
            current_dir: source,
            env: Vec::new(),
        });
    }
    if named("idx").is_file() {
        let mut index = stem.to_os_string();
        index.push(".idx");
        tools.push(LatexAuxiliaryTool {
            program: "makeindex",
            purpose: "index",
            args: vec![index],
            current_dir: output,
            env: Vec::new(),
        });
    }
    tools
}

fn run_latex_auxiliary_tool(
    tool: &LatexAuxiliaryTool,
    input_path: &Path,
    workspace: &Path,
    budget: &LatexCompileBudget,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<runtime::ManagedCommandOutput> {
    let mut process = runtime::hidden_command(tool.program);
    process
        .args(&tool.args)
        .current_dir(&tool.current_dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (variable, value) in &tool.env {
        process.env(variable, value);
    }
    run_latex_process(
        &mut process,
        tool.program,
        input_path,
        workspace,
        budget,
        should_cancel,
        on_progress,
    )
}

/// The notices LaTeX and its packages print when another pass would change
/// the output (labels, outlines, biblatex's own rerun request).
fn latex_output_requests_rerun(stdout: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stdout);
    ["Rerun to get", "Please rerun LaTeX", "Rerun LaTeX"]
        .iter()
        .any(|notice| text.contains(notice))
}

#[allow(clippy::too_many_arguments)]
fn run_single_latex_engine(
    engine: &str,
    input_path: &Path,
    source_dir: &Path,
    output_dir: &Path,
    budget: &LatexCompileBudget,
    workspace: &Path,
    continue_on_error: bool,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<runtime::ManagedCommandOutput> {
    let mut process = runtime::hidden_command(engine);
    let source_dir = tex_tool_path(source_dir);
    let output_dir = tex_tool_path(output_dir);
    process
        .arg("-interaction=nonstopmode")
        .arg("-file-line-error")
        .arg("-synctex=1")
        .arg(format!("-output-directory={}", output_dir.display()));
    if !continue_on_error {
        process.arg("-halt-on-error");
    }
    process
        .arg(tex_input_name(input_path))
        .current_dir(source_dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    run_latex_process(
        &mut process,
        engine,
        input_path,
        workspace,
        budget,
        should_cancel,
        on_progress,
    )
}

fn run_latex_process(
    process: &mut std::process::Command,
    compiler: &str,
    input_path: &Path,
    workspace: &Path,
    budget: &LatexCompileBudget,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<runtime::ManagedCommandOutput> {
    // TeX wraps its terminal and .log output at 79 columns by default, which
    // splits long (CJK) paths and citation keys mid-token: `file:line:` and
    // "on input line N" then stop parsing, or a wrapped "2." is read as a line
    // number. kpathsea takes these from the environment; latexmk passes them on.
    process
        .env("max_print_line", "10000")
        .env("error_line", "254")
        .env("half_error_line", "238");
    runtime::run_managed_command_with_cancel_and_progress(
        process,
        format!(
            "LaTeX compile ({compiler}): {}",
            truncate_process_label(&workspace_relative_display(input_path, workspace))
        ),
        Some(budget.remaining()),
        true,
        should_cancel,
        |progress| on_progress(managed_progress_to_tool_progress(progress)),
    )
}

fn join_process_bytes(mut first: Vec<u8>, second: Vec<u8>) -> Vec<u8> {
    if first.is_empty() {
        return second;
    }
    if !second.is_empty() {
        if !first.ends_with(b"\n") {
            first.push(b'\n');
        }
        first.extend(second);
    }
    first
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LatexEnginePreference {
    PdfLatex,
    XeLatex,
    LuaLatex,
}

impl LatexEnginePreference {
    /// The engine names the UI offers, plus the TeX-level spellings a
    /// `% !TeX program` line uses.
    fn parse(engine: &str) -> Result<Self, String> {
        match engine.trim().to_ascii_lowercase().as_str() {
            "pdflatex" | "pdftex" => Ok(Self::PdfLatex),
            "xelatex" | "xetex" => Ok(Self::XeLatex),
            "lualatex" | "luatex" => Ok(Self::LuaLatex),
            other => Err(format!(
                "unsupported LaTeX engine `{other}`; expected pdflatex, xelatex, or lualatex"
            )),
        }
    }

    fn latexmk_arg(self) -> &'static str {
        match self {
            Self::PdfLatex => "-pdf",
            Self::XeLatex => "-xelatex",
            Self::LuaLatex => "-lualatex",
        }
    }

    fn latexmk_label(self) -> &'static str {
        match self {
            Self::PdfLatex => "latexmk -pdf",
            Self::XeLatex => "latexmk -xelatex",
            Self::LuaLatex => "latexmk -lualatex",
        }
    }

    fn fallback_engines(self) -> &'static [&'static str] {
        match self {
            Self::PdfLatex => &["pdflatex", "xelatex", "lualatex"],
            Self::XeLatex => &["xelatex", "lualatex", "pdflatex"],
            Self::LuaLatex => &["lualatex", "xelatex", "pdflatex"],
        }
    }
}

fn preferred_latex_engine(input_path: &Path) -> LatexEnginePreference {
    // Bytes, not `read_to_string`: a GBK-encoded root failed to read, which
    // silently meant pdflatex — even with `% !TeX program = xelatex` on top.
    let Ok(bytes) = std::fs::read(input_path) else {
        return LatexEnginePreference::PdfLatex;
    };
    let source = runtime::decode_process_text(&bytes);
    if let Some(engine) = latex_magic_comment_engine(&source) {
        return engine;
    }
    // Theses keep their preamble in `\input{preamble}`, a local `.sty` or the
    // university's `.cls`; ctex/fontspec there decide the engine just the same.
    let mut sources = vec![source];
    sources.extend(latex_preamble_dependency_sources(input_path, &sources[0]));
    if sources
        .iter()
        .any(|source| latex_source_uses_luatex(source))
    {
        return LatexEnginePreference::LuaLatex;
    }
    if sources
        .iter()
        .any(|source| latex_source_uses_unicode_engine(source))
    {
        return LatexEnginePreference::XeLatex;
    }
    LatexEnginePreference::PdfLatex
}

/// Project-local files the root's preamble pulls in: `\input`/`\include`d
/// `.tex`, and `.sty`/`.cls` that sit beside the root (TeX tree packages are
/// not read). Followed two levels deep and capped, so a large project costs a
/// handful of small reads.
fn latex_preamble_dependency_sources(input_path: &Path, root_source: &str) -> Vec<String> {
    let Some(folder) = input_path.parent() else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    let mut pending = vec![(root_source.to_string(), 0_usize)];
    while let Some((source, depth)) = pending.pop() {
        let preamble = source
            .find("\\begin{document}")
            .map_or(source.as_str(), |end| &source[..end]);
        let mut candidates = Vec::new();
        for line in preamble.lines().map(latex_line_without_comment) {
            for command in ["input", "include"] {
                for argument in latex_command_arguments(line, command) {
                    let name = argument.trim();
                    candidates.push(if name.to_ascii_lowercase().ends_with(".tex") {
                        name.to_string()
                    } else {
                        format!("{name}.tex")
                    });
                }
            }
            for command in ["usepackage", "RequirePackage"] {
                for argument in latex_command_arguments(line, command) {
                    candidates.extend(
                        argument
                            .split(',')
                            .map(|name| format!("{}.sty", name.trim())),
                    );
                }
            }
            for argument in latex_command_arguments(line, "documentclass") {
                candidates.push(format!("{}.cls", argument.trim()));
            }
        }
        for candidate in candidates {
            let named = Path::new(&candidate)
                .file_stem()
                .is_some_and(|stem| !stem.is_empty() && !stem.to_string_lossy().starts_with('.'));
            if sources.len() >= 12 || !named {
                continue;
            }
            let path = folder.join(&candidate);
            if !path.is_file() || !seen.insert(path.clone()) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let text = runtime::decode_process_text(&bytes);
            if depth < 1 {
                pending.push((text.clone(), depth + 1));
            }
            sources.push(text);
        }
    }
    sources
}

fn latex_magic_comment_engine(source: &str) -> Option<LatexEnginePreference> {
    source.lines().take(40).find_map(|line| {
        let lower = line.to_ascii_lowercase();
        if !(lower.contains("tex") && lower.contains("program")) {
            return None;
        }
        if lower.contains("lualatex") || lower.contains("luatex") {
            Some(LatexEnginePreference::LuaLatex)
        } else if lower.contains("xelatex") || lower.contains("xetex") {
            Some(LatexEnginePreference::XeLatex)
        } else if lower.contains("pdflatex") || lower.contains("pdftex") {
            Some(LatexEnginePreference::PdfLatex)
        } else {
            None
        }
    })
}

fn latex_source_uses_luatex(source: &str) -> bool {
    latex_source_uses_any_package(source, &["luacode", "luatexja", "luaotfload"])
        || latex_source_contains_any_command(source, &["directlua"])
}

fn latex_source_uses_unicode_engine(source: &str) -> bool {
    latex_source_uses_any_package(
        source,
        &[
            "fontspec",
            "xeCJK",
            "ctex",
            "unicode-math",
            "polyglossia",
            "mathspec",
            "xltxtra",
            "xunicode",
        ],
    ) || latex_source_uses_any_documentclass(
        source,
        &["ctexart", "ctexbook", "ctexrep", "ctexbeamer"],
    ) || latex_source_contains_any_command(
        source,
        &[
            "setmainfont",
            "setsansfont",
            "setmonofont",
            "setCJKmainfont",
            "setCJKsansfont",
            "setCJKmonofont",
            "CJKfontspec",
        ],
    )
}

fn latex_source_uses_any_package(source: &str, packages: &[&str]) -> bool {
    source.lines().map(latex_line_without_comment).any(|line| {
        ["usepackage", "RequirePackage"].iter().any(|command| {
            latex_command_arguments(line, command)
                .into_iter()
                .any(|argument| {
                    argument.split(',').any(|package| {
                        packages
                            .iter()
                            .any(|name| package.trim().eq_ignore_ascii_case(name))
                    })
                })
        })
    })
}

fn latex_source_uses_any_documentclass(source: &str, classes: &[&str]) -> bool {
    source.lines().map(latex_line_without_comment).any(|line| {
        latex_command_arguments(line, "documentclass")
            .into_iter()
            .any(|argument| {
                classes
                    .iter()
                    .any(|name| argument.trim().eq_ignore_ascii_case(name))
            })
    })
}

fn latex_source_contains_any_command(source: &str, commands: &[&str]) -> bool {
    source.lines().map(latex_line_without_comment).any(|line| {
        let lower = line.to_ascii_lowercase();
        commands
            .iter()
            .any(|command| lower.contains(&format!("\\{}", command.to_ascii_lowercase())))
    })
}

fn latex_line_without_comment(line: &str) -> &str {
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if character == '%' && !escaped {
            return &line[..index];
        }
        escaped = character == '\\' && !escaped;
        if character != '\\' {
            escaped = false;
        }
    }
    line
}

fn latex_command_arguments<'a>(line: &'a str, command: &str) -> Vec<&'a str> {
    let needle = format!("\\{command}");
    line.match_indices(&needle)
        .filter_map(|(offset, _)| {
            let tail = &line[offset + needle.len()..];
            let start = tail.find('{')?;
            let content = &tail[start + 1..];
            let end = content.find('}')?;
            Some(&content[..end])
        })
        .collect()
}

fn latex_path_has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

fn latex_output_needs_unicode_engine(output: &runtime::ManagedCommandOutput) -> bool {
    let combined = format!(
        "{}\n{}",
        runtime::decode_process_text(&output.stdout),
        runtime::decode_process_text(&output.stderr)
    )
    .to_ascii_lowercase();
    latex_text_needs_unicode_engine(&combined)
}

/// Package refusals that only XeTeX/LuaTeX can answer (lower-cased text).
fn latex_text_needs_unicode_engine(lower: &str) -> bool {
    (lower.contains("fontspec") && lower.contains("requires either xetex or luatex"))
        || lower.contains("the xecjk package only supports xetex")
        || lower.contains("cannot be run with pdflatex")
        || lower.contains("use xelatex or lualatex instead")
}

fn latexmk_output_reports_stale_failure(output: &runtime::ManagedCommandOutput) -> bool {
    let combined = format!(
        "{}\n{}",
        runtime::decode_process_text(&output.stdout),
        runtime::decode_process_text(&output.stderr)
    )
    .to_ascii_lowercase();
    combined.contains("gave an error in previous invocation of latexmk")
}

fn known_latex_cache_paths(input_path: &Path, output_dir: &Path) -> Vec<PathBuf> {
    let stem = input_path
        .file_stem()
        .unwrap_or_else(|| input_path.as_os_str())
        .to_string_lossy();
    [
        "aux",
        "bbl",
        "bcf",
        "blg",
        "fdb_latexmk",
        "fls",
        "lof",
        "log",
        "lot",
        "nav",
        "out",
        "run.xml",
        "snm",
        "synctex.gz",
        "toc",
        "vrb",
        "xdv",
        "auxlock",
        "figlist",
        "makefile",
        "idx",
        "ind",
        "ilg",
        "glo",
        "gls",
        "glg",
        "ist",
        "loa",
        "lol",
        "synctex(busy)",
    ]
    .into_iter()
    .map(|suffix| output_dir.join(format!("{stem}.{suffix}")))
    .chain(included_chapter_aux_files(input_path, output_dir))
    .collect()
}

/// `\include{chapters/intro}` gives each chapter its own `.aux` (under the
/// output folder, mirroring the source layout), and a corrupt chapter `.aux`
/// is the classic reason a build only recovers after a cache clear. Only an
/// `.aux` with a matching `.tex` source is touched.
fn included_chapter_aux_files(input_path: &Path, output_dir: &Path) -> Vec<PathBuf> {
    let Some(source_dir) = input_path.parent() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut pending = vec![(output_dir.to_path_buf(), 0_usize)];
    while let Some((directory, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 3 && !entry.file_name().to_string_lossy().starts_with('.') {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            let is_chapter_aux = kind.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("aux"))
                && path.strip_prefix(output_dir).is_ok_and(|relative| {
                    source_dir.join(relative).with_extension("tex").is_file()
                });
            if is_chapter_aux {
                found.push(path);
            }
        }
    }
    found
}

fn remove_known_latex_cache_files(input_path: &Path, output_dir: &Path) -> Result<usize, String> {
    let mut removed = 0;
    for path in known_latex_cache_paths(input_path, output_dir) {
        if path.is_file() {
            std::fs::remove_file(&path).map_err(|error| {
                format!("failed to remove LaTeX cache {}: {error}", path.display())
            })?;
            removed += 1;
        }
    }
    // minted keeps highlighted code in `_minted-<stem>` (`_minted` in v3); a
    // stale copy survives every other kind of clean.
    let stem = input_path
        .file_stem()
        .unwrap_or_else(|| input_path.as_os_str())
        .to_string_lossy();
    for name in [format!("_minted-{stem}"), "_minted".to_string()] {
        let directory = output_dir.join(name);
        if directory.is_dir() {
            std::fs::remove_dir_all(&directory).map_err(|error| {
                format!(
                    "failed to remove LaTeX cache {}: {error}",
                    directory.display()
                )
            })?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn tex_input_name(input_path: &Path) -> &std::ffi::OsStr {
    input_path
        .file_name()
        .unwrap_or_else(|| input_path.as_os_str())
}

/// TeX engines are handed the ordinary spelling of a path, never the
/// extended-length one. Workspace resolution already strips it, so this is the
/// backstop for a path that reached the compiler from anywhere else.
fn tex_tool_path(path: &Path) -> PathBuf {
    runtime::plain_path(path)
}

fn extract_latex_diagnostics(
    stdout: &str,
    stderr: &str,
    success: bool,
    return_code_interpretation: Option<&str>,
) -> Vec<LatexDiagnostic> {
    extract_latex_diagnostics_from(
        stdout,
        stderr,
        None,
        None,
        success,
        return_code_interpretation,
    )
}

/// Diagnostics for one compile.
///
/// TeX's own messages are read from `final_log` — the `.log` the last engine
/// pass wrote — when there is one: latexmk's stdout concatenates every pass,
/// so "Citation undefined" and "Rerun" notices that a later pass resolved used
/// to be reported against a document that no longer had them. BibTeX/biber
/// output never reaches the `.log` and is always read from stdout.
///
/// `project_dir` is the compile root's folder. Builds pass an absolute
/// `-output-directory`, and TeX then names the project's own files by
/// absolute path (`C:\paper/chapters/intro.tex:3:`); those are reported as
/// `./chapters/intro.tex`, relative to that folder like every other path.
fn extract_latex_diagnostics_from(
    stdout: &str,
    stderr: &str,
    final_log: Option<&str>,
    project_dir: Option<&Path>,
    success: bool,
    return_code_interpretation: Option<&str>,
) -> Vec<LatexDiagnostic> {
    let mut diagnostics = extract_latex_diagnostics_raw(
        stdout,
        stderr,
        final_log,
        project_dir,
        success,
        return_code_interpretation,
    );
    for diagnostic in &mut diagnostics {
        if let Some(path) = diagnostic.file_path.take() {
            diagnostic.file_path =
                Some(latex_project_relative_path(&path, project_dir).unwrap_or(path));
        }
    }
    diagnostics
}

/// A log path as the project knows it: relative paths as TeX printed them,
/// absolute ones under `project_dir` as `./relative`; `None` for anything
/// else (the TeX tree's own classes and packages).
fn latex_project_relative_path(path: &str, project_dir: Option<&Path>) -> Option<String> {
    let normalized = path.replace('\\', "/");
    if !latex_log_path_is_absolute(&normalized) {
        return Some(normalized);
    }
    let folder = tex_tool_path(project_dir?)
        .to_string_lossy()
        .replace('\\', "/");
    let folder = folder.trim_end_matches('/');
    let prefix = format!("{folder}/");
    // ASCII-only case folding keeps byte offsets valid for the slice below.
    let inside = if cfg!(windows) {
        normalized
            .to_ascii_lowercase()
            .starts_with(&prefix.to_ascii_lowercase())
    } else {
        normalized.starts_with(&prefix)
    };
    inside.then(|| format!("./{}", &normalized[prefix.len()..]))
}

fn extract_latex_diagnostics_raw(
    stdout: &str,
    stderr: &str,
    final_log: Option<&str>,
    project_dir: Option<&Path>,
    success: bool,
    return_code_interpretation: Option<&str>,
) -> Vec<LatexDiagnostic> {
    let combined = match final_log {
        Some(log) => format!("{log}\n{stderr}"),
        None => format!("{stdout}\n{stderr}"),
    };
    let lines = combined.lines().collect::<Vec<_>>();
    let mut diagnostics = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let line = line.trim();
        if let Some((file_path, source_line, message)) = parse_latex_file_line_diagnostic(line) {
            push_latex_diagnostic(
                &mut diagnostics,
                LatexDiagnostic {
                    severity: "error".to_string(),
                    code: latex_diagnostic_code(&message).to_string(),
                    message,
                    file_path: Some(file_path),
                    line: Some(source_line),
                },
            );
            continue;
        }
        let Some(message) = line
            .strip_prefix('!')
            .map(str::trim)
            .filter(|message| !message.is_empty())
        else {
            continue;
        };
        let source_line = lines[index + 1..]
            .iter()
            .take(4)
            .find_map(|next| parse_latex_log_line_number(next.trim()));
        push_latex_diagnostic(
            &mut diagnostics,
            LatexDiagnostic {
                severity: "error".to_string(),
                code: latex_diagnostic_code(message).to_string(),
                message: message.to_string(),
                file_path: None,
                line: source_line,
            },
        );
    }
    for diagnostic in bibliography_tool_diagnostics(stdout) {
        push_latex_diagnostic(&mut diagnostics, diagnostic);
    }
    // A failed latexmk invocation can still emit ordinary warnings. Keep the
    // compile failure visible as an error instead of making the UI report
    // "Errors 0" for a build that did not succeed.
    if !success
        && !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == "error")
    {
        let (code, message) = match return_code_interpretation {
            Some("timeout") => (
                "compile_timeout",
                "LaTeX compilation timed out before a source error was reported.".to_string(),
            ),
            Some("interrupted") => (
                "compile_interrupted",
                "LaTeX compilation was cancelled before a source error was reported.".to_string(),
            ),
            status => (
                "compile_failed",
                status.map_or_else(
                    || "LaTeX compilation failed without a parseable source diagnostic.".to_string(),
                    |status| format!("LaTeX compilation failed ({status}) without a parseable source diagnostic."),
                ),
            ),
        };
        diagnostics.push(LatexDiagnostic {
            severity: "error".to_string(),
            code: code.to_string(),
            message,
            file_path: None,
            line: None,
        });
    }
    // Warnings and bad boxes name no file of their own; TeX's file stack (the
    // `(./chapter.tex … )` nesting in the log) says which input was being read.
    let mut files = LatexLogFileStack::default();
    for (index, raw_line) in lines.iter().enumerate() {
        let line = raw_line.trim();
        let current_file = files.current_project_file(project_dir);
        if let Some(message) = latex_warning_message(line) {
            // Package warnings continue on `(pkg)`-prefixed lines, and the
            // "on input line N" often sits on the last of them.
            let input_line = latex_warning_input_line(line).or_else(|| {
                lines[index + 1..]
                    .iter()
                    .take(4)
                    .map(|next| next.trim())
                    .take_while(|next| next.starts_with('('))
                    .find_map(latex_warning_input_line)
            });
            push_latex_diagnostic(
                &mut diagnostics,
                LatexDiagnostic {
                    severity: "warning".to_string(),
                    code: "latex_warning".to_string(),
                    message,
                    file_path: input_line.and(current_file.clone()),
                    line: input_line,
                },
            );
        } else if let Some((message, box_line)) = latex_bad_box(line) {
            push_latex_diagnostic(
                &mut diagnostics,
                LatexDiagnostic {
                    severity: "info".to_string(),
                    code: "bad_box".to_string(),
                    message,
                    file_path: box_line.and(current_file.clone()),
                    line: box_line,
                },
            );
        }
        files.read_line(raw_line);
    }
    diagnostics
}

/// The input-file nesting TeX prints into its log: `(` + a path when it opens
/// a file, `)` when it closes one. Parentheses that open no file (message text
/// such as `(Font)` or `(hyperref)`) are counted so their `)` does not pop a
/// file — the same rule Overleaf's log parser uses.
#[derive(Default)]
struct LatexLogFileStack {
    files: Vec<String>,
    other_parens: usize,
}

impl LatexLogFileStack {
    fn read_line(&mut self, line: &str) {
        let characters = line.char_indices().collect::<Vec<_>>();
        let mut position = 0;
        while position < characters.len() {
            let (offset, character) = characters[position];
            if character == '(' {
                if let Some((path, consumed)) = latex_log_opened_file(&line[offset + 1..]) {
                    self.files.push(path);
                    // Skip past the path so a `(` inside it is not re-read.
                    let end = offset + 1 + consumed;
                    while position < characters.len() && characters[position].0 < end {
                        position += 1;
                    }
                    continue;
                }
                self.other_parens += 1;
            } else if character == ')' {
                if self.other_parens > 0 {
                    self.other_parens -= 1;
                } else {
                    self.files.pop();
                }
            }
            position += 1;
        }
    }

    /// The innermost open file that belongs to the project (see
    /// [`latex_project_relative_path`]): classes and packages from the TeX
    /// tree are not something the editor can open, and a warning raised while
    /// one is being read still belongs to the line of the document using it.
    fn current_project_file(&self, project_dir: Option<&Path>) -> Option<String> {
        self.files
            .iter()
            .rev()
            .find_map(|path| latex_project_relative_path(path, project_dir))
    }
}

fn latex_log_path_is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/')
        || path.starts_with('\\')
        || (bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// The file a `(` in the log opens, and how many bytes of `rest` it spans.
fn latex_log_opened_file(rest: &str) -> Option<(String, usize)> {
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        let path = &quoted[..end];
        return latex_log_looks_like_file(path).then(|| (path.to_string(), end + 2));
    }
    let end = rest
        .find(|character: char| character.is_whitespace() || character == '(' || character == ')')
        .unwrap_or(rest.len());
    let path = &rest[..end];
    latex_log_looks_like_file(path).then(|| (path.to_string(), end))
}

fn latex_log_looks_like_file(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && (1..=8).contains(&extension.len())
        && extension
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
        && (path.starts_with("./")
            || path.starts_with("../")
            || latex_log_path_is_absolute(path)
            || !path.contains(' '))
}

/// `Overfull \hbox (12.0pt too wide) in paragraph at lines 12--14`.
fn latex_bad_box(line: &str) -> Option<(String, Option<u32>)> {
    if !(line.starts_with("Overfull \\") || line.starts_with("Underfull \\")) {
        return None;
    }
    let source_line = ["at lines ", "at line "].iter().find_map(|marker| {
        let start = line.find(marker)? + marker.len();
        line[start..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()
    });
    Some((line.to_string(), source_line))
}

/// BibTeX and biber report problems in their own formats, which never reach
/// the TeX log: a malformed `.bib` used to surface only as `compile_failed`.
fn bibliography_tool_diagnostics(stdout: &str) -> Vec<LatexDiagnostic> {
    let mut diagnostics = Vec::new();
    let lines = stdout.lines().map(str::trim).collect::<Vec<_>>();
    for (index, line) in lines.iter().enumerate() {
        // BibTeX: "I was expecting a `,' or a `}'---line 5 of file refs.bib"
        // (sometimes the message is on the previous line and this one starts
        // with "---line").
        if let Some(at) = line.find("---line ") {
            let rest = &line[at + "---line ".len()..];
            let number = rest
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>();
            if let (Ok(number), Some(file)) =
                (number.parse::<u32>(), rest.split(" of file ").nth(1))
            {
                let message = if at > 0 {
                    line[..at].trim().to_string()
                } else {
                    index
                        .checked_sub(1)
                        .map(|previous| lines[previous].to_string())
                        .unwrap_or_else(|| "BibTeX error".to_string())
                };
                diagnostics.push(LatexDiagnostic {
                    severity: "error".to_string(),
                    code: "bibliography_error".to_string(),
                    message,
                    file_path: Some(file.trim().to_string()),
                    line: Some(number),
                });
                continue;
            }
        }
        if let Some(message) = line.strip_prefix("I couldn't open database file ") {
            diagnostics.push(LatexDiagnostic {
                severity: "error".to_string(),
                code: "bibliography_error".to_string(),
                message: format!("BibTeX could not open database file {}", message.trim()),
                file_path: None,
                line: None,
            });
        } else if let Some(message) = line.strip_prefix("Warning--") {
            diagnostics.push(LatexDiagnostic {
                severity: "warning".to_string(),
                code: "bibliography_warning".to_string(),
                message: format!("BibTeX: {}", message.trim()),
                file_path: None,
                line: None,
            });
        } else if let Some(message) = line.strip_prefix("ERROR - ") {
            diagnostics.push(LatexDiagnostic {
                severity: "error".to_string(),
                code: "bibliography_error".to_string(),
                message: format!("biber: {}", message.trim()),
                file_path: None,
                line: None,
            });
        } else if let Some(message) = line.strip_prefix("WARN - ") {
            diagnostics.push(LatexDiagnostic {
                severity: "warning".to_string(),
                code: "bibliography_warning".to_string(),
                message: format!("biber: {}", message.trim()),
                file_path: None,
                line: None,
            });
        }
    }
    diagnostics
}

fn latex_repair_guidance(diagnostics: &[LatexDiagnostic]) -> String {
    if diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == "error" && !diagnostic.code.starts_with("compile_")
    }) {
        return "Fix only the primary source diagnostic with the smallest source change, preserve the current diff, then rerun LaTeXCompile. Do not invoke a TeX compiler from REPL.".to_string();
    }
    if diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "compile_timeout")
    {
        return "The compile exceeded its time budget without reporting a source error. Inspect the raw compiler log for a slow or stalled TeX/bibliography process. If more time is needed, increase timeoutMs (or SOMNIQ_LATEX_COMPILE_TIMEOUT_MS for Desktop) and recompile unchanged. Missing .toc/.lof/.lot/.bbl files alone are generated-file notices, not source errors. Do not make speculative source edits.".to_string();
    }
    if diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "compile_interrupted")
    {
        return "Compilation was cancelled. Recompile unchanged when ready; cancellation does not identify a source error.".to_string();
    }
    "Inspect the raw compiler log and TeX toolchain before editing source; no concrete source error was reported. Recompile once the failure is understood.".to_string()
}

fn latex_warning_message(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let warning_index = lower.find("warning:")?;
    let message = line[warning_index + "warning:".len()..].trim();
    (!message.is_empty()).then(|| message.to_string())
}

fn latex_warning_input_line(line: &str) -> Option<u32> {
    let lower = line.to_ascii_lowercase();
    let marker = "on input line ";
    let start = lower.find(marker)? + marker.len();
    lower[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

/// Files a `-file-line-error` report can name.
const LATEX_FILE_LINE_EXTENSIONS: &[&str] = &[
    ".tex", ".ltx", ".sty", ".cls", ".clo", ".bbl", ".def", ".cfg", ".fd", ".aux", ".toc", ".tikz",
];

fn parse_latex_file_line_diagnostic(line: &str) -> Option<(String, u32, String)> {
    for (index, character) in line.char_indices() {
        if character != ':' {
            continue;
        }
        let rest = &line[index + 1..];
        let digits = rest
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        if digits.is_empty() || !rest[digits.len()..].starts_with(':') {
            continue;
        }
        let file_path = line[..index].trim();
        // Errors raised while TeX reads a class, package or the generated
        // bibliography (`./main.bbl:23:`) are reported the same way; requiring
        // ".tex" dropped them, leaving only "no parseable source diagnostic".
        let lower = file_path.to_ascii_lowercase();
        if !LATEX_FILE_LINE_EXTENSIONS
            .iter()
            .any(|extension| lower.ends_with(extension))
        {
            continue;
        }
        let message = rest[digits.len() + 1..].trim();
        if message.is_empty() {
            continue;
        }
        return Some((
            file_path.to_string(),
            digits.parse().ok()?,
            message.to_string(),
        ));
    }
    None
}

fn parse_latex_log_line_number(line: &str) -> Option<u32> {
    let number = line
        .strip_prefix("l.")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>();
    number.parse().ok()
}

fn latex_diagnostic_code(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains("extra alignment") || lower.contains("misplaced alignment") {
        "table_alignment"
    } else if lower.contains("missing $") || lower.contains("math mode") {
        "math_mode"
    } else if lower.contains("undefined control sequence") {
        "undefined_control_sequence"
    } else if lower.contains("file `") && lower.contains("not found") {
        "missing_file"
    } else if lower.contains("can't write on file") {
        // Windows: a PDF viewer still holding the previous build open.
        "output_locked"
    } else if lower.contains("emergency stop") {
        "emergency_stop"
    } else {
        "latex_error"
    }
}

/// Caps per severity rather than one shared count of 8: a document with a
/// dozen harmless warnings used to crowd out the one error that matters, and
/// the error/warning badges in the PDF bar showed the cap, not the document.
fn push_latex_diagnostic(diagnostics: &mut Vec<LatexDiagnostic>, diagnostic: LatexDiagnostic) {
    let limit = match diagnostic.severity.as_str() {
        "error" => 10,
        "warning" => 20,
        _ => 10,
    };
    let same_severity = diagnostics
        .iter()
        .filter(|existing| existing.severity == diagnostic.severity)
        .count();
    if same_severity < limit && !diagnostics.contains(&diagnostic) {
        diagnostics.push(diagnostic);
    }
}

fn canonical_workspace_root() -> Result<PathBuf, String> {
    let root = runtime::workspace_root_from_env();
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    runtime::canonicalize(&root).map_err(|error| error.to_string())
}

fn resolve_existing_workspace_path(path: &str, workspace: &Path) -> Result<PathBuf, String> {
    let candidate = lexically_normalize_path(&workspace_path_candidate(path, workspace)?);
    let canonical = runtime::canonicalize(&candidate).map_err(|error| {
        format!(
            "could not resolve workspace path `{}`: {error}",
            candidate.display()
        )
    })?;
    ensure_workspace_child(&canonical, workspace)?;
    if !canonical.is_file() {
        return Err(format!("{} is not a file", canonical.display()));
    }
    Ok(canonical)
}

fn resolve_output_workspace_path(path: &str, workspace: &Path) -> Result<PathBuf, String> {
    let candidate = lexically_normalize_path(&workspace_path_candidate(path, workspace)?);
    let parent = candidate
        .parent()
        .ok_or_else(|| "outputPath must include a file name".to_string())?;
    let parent = canonicalize_path_allow_missing(parent)?;
    ensure_workspace_child(&parent, workspace)?;
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let file_name = candidate
        .file_name()
        .ok_or_else(|| "outputPath must include a file name".to_string())?;
    Ok(parent.join(file_name))
}

fn workspace_path_candidate(path: &str, workspace: &Path) -> Result<PathBuf, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("path cannot be empty".to_string());
    }
    let input = Path::new(path);
    if input.is_absolute() {
        return Ok(input.to_path_buf());
    }

    let mut normalized = PathBuf::new();
    for component in input.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(part) => normalized.push(part),
            std::path::Component::ParentDir => {
                if !normalized.pop() {
                    return Err(format!("path `{path}` escapes the current workspace"));
                }
            }
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                return Err(format!("path `{path}` is not a workspace-relative path"));
            }
        }
    }
    Ok(workspace.join(normalized))
}

fn canonicalize_path_allow_missing(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return runtime::canonicalize(path).map_err(|error| error.to_string());
    }

    let mut missing = Vec::new();
    let mut ancestor = path;
    while !ancestor.exists() {
        let file_name = ancestor.file_name().ok_or_else(|| {
            format!(
                "could not resolve missing path ancestor for `{}`",
                path.display()
            )
        })?;
        missing.push(file_name.to_os_string());
        ancestor = ancestor.parent().ok_or_else(|| {
            format!(
                "could not resolve missing path ancestor for `{}`",
                path.display()
            )
        })?;
    }

    let mut canonical = runtime::canonicalize(ancestor).map_err(|error| error.to_string())?;
    for component in missing.iter().rev() {
        canonical.push(component);
    }
    Ok(lexically_normalize_path(&canonical))
}

fn lexically_normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            std::path::Component::RootDir => normalized.push(component.as_os_str()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::Normal(value) => normalized.push(value),
        }
    }
    normalized
}

/// Both sides are normalized before comparing so the verdict cannot depend on
/// which spelling the caller happened to hold. A `\\?\` root tested against a
/// plain child — or the reverse — makes `starts_with` false for a file that is
/// plainly inside the workspace, and the rejection that follows is both wrong
/// and, quoted into a shell, unusable.
fn ensure_workspace_child(path: &Path, workspace: &Path) -> Result<(), String> {
    let path = runtime::plain_path(path);
    let workspace = runtime::plain_path(workspace);
    if path.starts_with(&workspace) {
        Ok(())
    } else {
        Err(format!(
            "path `{}` is outside the current workspace `{}`",
            path.display(),
            workspace.display()
        ))
    }
}

fn workspace_relative_display(path: &Path, workspace: &Path) -> String {
    path.strip_prefix(workspace)
        .unwrap_or(path)
        .display()
        .to_string()
        .replace('\\', "/")
}

fn detect_powershell_shell() -> std::io::Result<&'static str> {
    if runtime::command_exists("pwsh") {
        Ok("pwsh")
    } else if runtime::command_exists("powershell") {
        Ok("powershell")
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "PowerShell executable not found (expected `pwsh` or `powershell` in PATH)",
        ))
    }
}

#[allow(clippy::too_many_lines)]
fn execute_shell_command(
    shell: &str,
    command: &str,
    timeout: Option<u64>,
    run_in_background: Option<bool>,
    should_cancel: &dyn Fn() -> bool,
    on_progress: &mut dyn FnMut(ToolProgress),
) -> std::io::Result<runtime::BashCommandOutput> {
    let command_arg = powershell_command_arg(command);
    if run_in_background.unwrap_or(false) {
        let cwd = runtime::execution_current_dir()?;
        let service_key = runtime::background_service_key(&cwd, command);
        if let Some(process) = runtime::reusable_background_service(&service_key) {
            let log_path = process.log_path.clone();
            return Ok(runtime::BashCommandOutput {
                stdout: format!(
                    "Reused running background service {} for this workspace, command, and port.",
                    process.pid
                ),
                stderr: String::new(),
                raw_output_path: log_path.clone(),
                interrupted: false,
                is_image: None,
                background_task_id: Some(process.pid.to_string()),
                backgrounded_by_user: Some(true),
                assistant_auto_backgrounded: Some(false),
                dangerously_disable_sandbox: None,
                return_code_interpretation: None,
                no_output_expected: Some(false),
                structured_content: Some(vec![json!({
                    "type": "background_service_reused",
                    "pid": process.pid,
                    "persistedOutputPath": log_path
                })]),
                persisted_output_path: process.log_path,
                persisted_output_size: None,
                sandbox_status: None,
            });
        }
        let mut process = runtime::hidden_command(shell);
        process
            .arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-Command")
            .arg(&command_arg)
            .stdin(std::process::Stdio::null());
        apply_child_utf8_env(&mut process);
        let log = runtime::background_log::create(&cwd, command);
        match &log {
            Some(log) => {
                process.stdout(log.stdout()?).stderr(log.stderr()?);
            }
            None => {
                process
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
            }
        }
        let log_path = log
            .as_ref()
            .map(runtime::background_log::BackgroundLog::display);
        let pid = runtime::spawn_managed_background_service(
            &mut process,
            format!("PowerShell background: {}", truncate_process_label(command)),
            log_path.clone(),
            service_key,
        )?;
        return Ok(runtime::BashCommandOutput {
            stdout: String::new(),
            stderr: String::new(),
            raw_output_path: log_path.clone(),
            interrupted: false,
            is_image: None,
            background_task_id: Some(pid.to_string()),
            backgrounded_by_user: Some(true),
            assistant_auto_backgrounded: Some(false),
            dangerously_disable_sandbox: None,
            return_code_interpretation: None,
            no_output_expected: Some(true),
            structured_content: None,
            persisted_output_path: log_path,
            persisted_output_size: Some(0),
            sandbox_status: None,
        });
    }

    let mut process = runtime::hidden_command(shell);
    process
        .arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-Command")
        .arg(&command_arg);
    process
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    apply_child_utf8_env(&mut process);

    let timeout_ms = runtime::resolve_foreground_shell_timeout_ms(timeout);
    let output = runtime::run_managed_command_with_cancel_and_progress(
        &mut process,
        format!("PowerShell: {}", truncate_process_label(command)),
        Some(Duration::from_millis(timeout_ms)),
        true,
        should_cancel,
        |progress| on_progress(managed_progress_to_tool_progress(progress)),
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.output_pipe_held {
        stderr = append_process_status_message(
            stderr,
            runtime::background_pipe_note(output.output_truncated),
        );
    }
    if let Some(pid) = output.adopted_background_pid {
        stderr = append_process_status_message(stderr, &runtime::adopted_background_note(pid));
    }
    if output.timed_out {
        return Ok(runtime::BashCommandOutput {
            stdout,
            stderr: append_process_status_message(
                stderr,
                &format!("Command exceeded timeout of {timeout_ms} ms"),
            ),
            raw_output_path: None,
            interrupted: true,
            is_image: None,
            background_task_id: None,
            backgrounded_by_user: None,
            assistant_auto_backgrounded: None,
            dangerously_disable_sandbox: None,
            return_code_interpretation: Some(String::from("timeout")),
            no_output_expected: Some(false),
            structured_content: None,
            persisted_output_path: None,
            persisted_output_size: None,
            sandbox_status: None,
        });
    }
    if output.interrupted {
        return Ok(runtime::BashCommandOutput {
            stdout,
            stderr: append_process_status_message(stderr, "Command interrupted by user"),
            raw_output_path: None,
            interrupted: true,
            is_image: None,
            background_task_id: None,
            backgrounded_by_user: None,
            assistant_auto_backgrounded: None,
            dangerously_disable_sandbox: None,
            return_code_interpretation: Some(String::from("interrupted")),
            no_output_expected: Some(false),
            structured_content: None,
            persisted_output_path: None,
            persisted_output_size: None,
            sandbox_status: None,
        });
    }

    Ok(runtime::BashCommandOutput {
        stdout,
        stderr,
        raw_output_path: None,
        interrupted: false,
        is_image: None,
        background_task_id: None,
        backgrounded_by_user: None,
        assistant_auto_backgrounded: None,
        dangerously_disable_sandbox: None,
        return_code_interpretation: output
            .status
            .code()
            .filter(|code| *code != 0)
            .map(|code| format!("exit_code:{code}")),
        no_output_expected: Some(output.stdout.is_empty() && output.stderr.is_empty()),
        structured_content: None,
        persisted_output_path: None,
        persisted_output_size: None,
        sandbox_status: None,
    })
}

/// PowerShell already reads native output as UTF-8 (see
/// [`powershell_command_arg`]), but a Python child still wrote in the console
/// code page: characters outside GBK raised `UnicodeEncodeError`, and the GBK
/// bytes that did get through were decoded as UTF-8 into `�`. The REPL had
/// the same failure. Both now get the bash tool's UTF-8 child environment.
fn apply_child_utf8_env(process: &mut std::process::Command) {
    if cfg!(windows) {
        runtime::apply_windows_utf8_env(process);
    }
}

fn powershell_command_arg(command: &str) -> String {
    #[cfg(windows)]
    {
        format!(
            "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
             $OutputEncoding = [Console]::OutputEncoding; {command}"
        )
    }

    #[cfg(not(windows))]
    {
        command.to_string()
    }
}

fn append_process_status_message(stderr: String, message: &str) -> String {
    if stderr.trim().is_empty() {
        message.to_string()
    } else {
        format!("{}\n{message}", stderr.trim_end())
    }
}

fn truncate_process_label(value: &str) -> String {
    const MAX: usize = 120;
    if value.chars().count() <= MAX {
        value.to_string()
    } else {
        let head = value.chars().take(MAX).collect::<String>();
        format!("{head}...")
    }
}

fn resolve_cell_index(
    cells: &[serde_json::Value],
    cell_id: Option<&str>,
    edit_mode: NotebookEditMode,
) -> Result<usize, String> {
    if cells.is_empty()
        && matches!(
            edit_mode,
            NotebookEditMode::Replace | NotebookEditMode::Delete
        )
    {
        return Err(String::from("Notebook has no cells to edit"));
    }
    if let Some(cell_id) = cell_id {
        cells
            .iter()
            .position(|cell| cell.get("id").and_then(serde_json::Value::as_str) == Some(cell_id))
            .ok_or_else(|| format!("Cell id not found: {cell_id}"))
    } else {
        Ok(cells.len().saturating_sub(1))
    }
}

fn source_lines(source: &str) -> Vec<serde_json::Value> {
    if source.is_empty() {
        return vec![serde_json::Value::String(String::new())];
    }
    source
        .split_inclusive('\n')
        .map(|line| serde_json::Value::String(line.to_string()))
        .collect()
}

fn format_notebook_edit_mode(mode: NotebookEditMode) -> String {
    match mode {
        NotebookEditMode::Replace => String::from("replace"),
        NotebookEditMode::Insert => String::from("insert"),
        NotebookEditMode::Delete => String::from("delete"),
    }
}

fn make_cell_id(index: usize) -> String {
    format!("cell-{}", index + 1)
}

fn parse_skill_description(contents: &str) -> Option<String> {
    for line in contents.lines() {
        if let Some(value) = line.strip_prefix("description:") {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

// ─── LlmReview Tool ──────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct LlmReviewInput {
    prompt: String,
    model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmReviewRun {
    pub text: String,
    pub usages: Vec<TokenUsage>,
}

struct ReviewerCancelObserver {
    cancelled: Arc<AtomicBool>,
}

impl StreamObserver for ReviewerCancelObserver {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

fn reviewer_stream_observer(cancelled: Option<Arc<AtomicBool>>) -> Box<dyn StreamObserver> {
    cancelled.map_or_else(
        || Box::new(NoopStreamObserver) as Box<dyn StreamObserver>,
        |cancelled| Box::new(ReviewerCancelObserver { cancelled }) as Box<dyn StreamObserver>,
    )
}

/// Execute a Reviewer request that can be cancelled by the owning desktop
/// chat turn. Provider streaming loops poll the observer even when the
/// Reviewer emits no user-visible deltas.
pub fn execute_llm_review_observed_with_cancel(
    prompt: String,
    model: Option<String>,
    cancelled: Arc<AtomicBool>,
) -> Result<LlmReviewRun, String> {
    if cancelled.load(Ordering::SeqCst) {
        return Err("interrupted by user".to_string());
    }
    run_llm_review_observed(LlmReviewInput { prompt, model }, Some(cancelled))
}

/// Route a model name to its OpenAI-compatible reviewer endpoint and API key
/// env var. Returns (key_env, default_base_url, provider_tag).
/// The provider_tag lets us compare against `ARIS_REVIEWER_PROVIDER` to detect
/// mismatches (e.g. executor requested `gpt-5.5` but user configured `kimi`).
fn route_openai_compat_model(model: &str) -> (&'static str, String, &'static str) {
    if model.contains("gemini") {
        (
            "GEMINI_API_KEY",
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions".to_string(),
            "gemini",
        )
    } else if model.contains("glm") || model.contains("GLM") {
        (
            "GLM_API_KEY",
            "https://open.bigmodel.cn/api/paas/v4/chat/completions".to_string(),
            "glm",
        )
    } else if model.starts_with("MiniMax") || model.starts_with("minimax") {
        ("MINIMAX_API_KEY", minimax_chat_completions_url(), "minimax")
    } else if model.contains("kimi") || model.contains("moonshot") {
        (
            "KIMI_API_KEY",
            "https://api.moonshot.cn/v1/chat/completions".to_string(),
            "kimi",
        )
    } else if model.contains("deepseek") {
        (
            "DEEPSEEK_API_KEY",
            "https://api.deepseek.com/v1/chat/completions".to_string(),
            "deepseek",
        )
    } else {
        // Default: OpenAI (also covers gpt, o3, o4)
        (
            "OPENAI_API_KEY",
            "https://api.openai.com/v1/chat/completions".to_string(),
            "openai",
        )
    }
}

fn minimax_chat_completions_url() -> String {
    let base = std::env::var("ARIS_MINIMAX_BASE_URL")
        .or_else(|_| std::env::var("MINIMAX_BASE_URL"))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "https://api.minimaxi.com/v1".to_string());
    openai_chat_completions_url(&base)
}

fn openai_chat_completions_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

/// True iff the given env var is set to a non-empty value.
fn env_non_empty(name: &str) -> bool {
    std::env::var(name).ok().filter(|k| !k.is_empty()).is_some()
}

/// Decide which model LlmReview should use for an OpenAI-compatible call.
///
/// The executor tool-call may specify a `model` override. Earlier versions of
/// ARIS always honored that override, which caused two failure modes when the
/// executor guessed wrong:
///
/// 1. The override routed to an API key env var that wasn't set (e.g. executor
///    specified `model="gpt-4o"` but the user configured Kimi as reviewer and
///    only `KIMI_API_KEY` is present).
/// 2. The override routed to a different provider than the user configured,
///    and — if that provider's key happened to be set for an unrelated reason —
///    the request silently hit the wrong reviewer.
///
/// v0.4.4 falls back to `configured_model` whenever the override is unusable
/// (key missing) or routes to a different provider than `configured_model`.
/// Provider consistency is derived from `configured_model` itself — we do NOT
/// read `ARIS_REVIEWER_PROVIDER` because `/reviewer <model>` updates the model
/// env var but leaves the provider env var stale, which would block legitimate
/// overrides (e.g. `/reviewer gpt-5.5` after `/setup Gemini`).
fn resolve_reviewer_model<'a>(input_model: Option<&'a str>, configured_model: &'a str) -> &'a str {
    let Some(requested) = input_model.filter(|s| !s.is_empty()) else {
        return configured_model;
    };

    if requested == configured_model {
        return requested;
    }

    let (requested_key_env, _, requested_provider) = route_openai_compat_model(requested);
    let (_, _, configured_provider) = route_openai_compat_model(configured_model);

    // Both must match: key available AND provider consistent with configured.
    if !env_non_empty(requested_key_env) || requested_provider != configured_provider {
        return configured_model;
    }

    requested
}

fn resolve_anthropic_compat_reviewer_model<'a>(
    input_model: Option<&'a str>,
    configured_model: &'a str,
    reviewer_provider: Option<&str>,
) -> &'a str {
    let Some(requested) = input_model.filter(|s| !s.is_empty()) else {
        return configured_model;
    };
    if requested == configured_model {
        return requested;
    }

    if reviewer_provider == Some("deepseek") {
        let (_, _, requested_provider) = route_openai_compat_model(requested);
        if requested_provider != "deepseek" {
            return configured_model;
        }
    }

    requested
}

fn run_llm_review(input: LlmReviewInput) -> Result<String, String> {
    run_llm_review_observed(input, None).map(|run| run.text)
}

fn run_llm_review_observed(
    input: LlmReviewInput,
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<LlmReviewRun, String> {
    prepare_llm_review(input.model)?.run_with(&input.prompt, cancelled)
}

/// A Reviewer endpoint resolved from the reviewer environment.
///
/// Resolving reads the process environment; running does not. A caller that
/// re-applies the reviewer environment before each review can therefore
/// resolve under a lock and send several reviews side by side.
#[derive(Clone)]
pub struct PreparedLlmReview {
    protocol: ReviewerProtocol,
    api_key: String,
    base_url: String,
    model: String,
    figure_transport: Option<aris_executor::OpenAiTransport>,
    send_routing_session_header: bool,
}

#[derive(Clone, Copy)]
enum ReviewerProtocol {
    OpenAiCompat,
    AnthropicCompat,
}

impl PreparedLlmReview {
    /// An explicit OpenAI-compatible connection. Unlike `prepare_llm_review`,
    /// it reads no process environment, so callers can pick a per-task model
    /// without changing the Reviewer that chat review resolves.
    pub fn openai_compatible(api_key: String, base_url: String, model: String) -> Self {
        Self {
            protocol: ReviewerProtocol::OpenAiCompat,
            api_key,
            base_url,
            model,
            figure_transport: None,
            send_routing_session_header: false,
        }
    }
    /// Propagate session metadata to this connection, never a model rule.
    pub fn with_routing_session_header(mut self, enabled: bool) -> Self {
        self.send_routing_session_header = enabled;
        self
    }
    pub fn freeze_for_figures(mut self) -> Self {
        if matches!(self.protocol, ReviewerProtocol::OpenAiCompat) {
            self.figure_transport = Some(aris_executor::selected_openai_transport(
                aris_executor::OpenAiTransport::Auto,
                &openai_executor_base_url(&self.base_url),
                &self.model,
            ));
        }
        self
    }
    fn figure_transport(&self) -> aris_executor::OpenAiTransport {
        self.figure_transport.unwrap_or_else(|| {
            aris_executor::selected_openai_transport(
                aris_executor::OpenAiTransport::Auto,
                &openai_executor_base_url(&self.base_url),
                &self.model,
            )
        })
    }
    /// A separate Reviewer connection and context, with actual multimodal
    /// content and a single submission. Existing text-review callers are intact.
    pub fn run_figure_request(
        &self,
        session_id: &str,
        request: ApiRequest,
        budget: u32,
        cancelled: Arc<AtomicBool>,
    ) -> Result<aris_executor::bounded::ModelReply, String> {
        aris_executor::bounded::perform(
            |observer| match self.protocol {
                ReviewerProtocol::OpenAiCompat => aris_executor::OpenAIRuntimeClient::new(
                    aris_executor::OpenAIExecutorConfig {
                        api_key: self.api_key.clone(),
                        base_url: openai_executor_base_url(&self.base_url),
                    },
                    self.model.clone(),
                    false,
                    Vec::new(),
                    observer,
                )
                .map(|client| {
                    aris_executor::ExecutorClient::OpenAI(
                        client
                            .with_transport(self.figure_transport())
                            .with_routing_session_header(self.send_routing_session_header)
                            .with_single_request(budget),
                    )
                }),
                ReviewerProtocol::AnthropicCompat => SharedAnthropicRuntimeClient::new(
                    AuthSource::BearerToken(self.api_key.clone()),
                    anthropic_executor_base_url(&self.base_url),
                    false,
                    self.model.clone(),
                    false,
                    Vec::new(),
                    budget,
                    observer,
                )
                .map(|client| {
                    aris_executor::ExecutorClient::Anthropic(client.with_single_request(budget))
                }),
            },
            session_id,
            request,
            cancelled,
        )
    }

    pub fn figure_identity(&self) -> runtime::figures::ModelIdentity {
        let (provider, base, transport) = match self.protocol {
            ReviewerProtocol::OpenAiCompat => (
                "openai-compatible",
                openai_executor_base_url(&self.base_url),
                self.figure_transport().as_config_value(),
            ),
            ReviewerProtocol::AnthropicCompat => (
                "anthropic-compatible",
                anthropic_executor_base_url(&self.base_url),
                "anthropic_messages",
            ),
        };
        let endpoint = base;
        let signature = runtime::figures::hash(
            format!(
                "reviewer|{}|{}|{}|session-header={}|somniq-figure-vision-v2-light-reasoning",
                self.model, endpoint, transport, self.send_routing_session_header
            )
            .as_bytes(),
        );
        runtime::figures::ModelIdentity {
            model: self.model.clone(),
            provider: provider.into(),
            endpoint,
            transport: transport.into(),
            signature,
        }
    }

    /// The model this connection talks to.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Where this connection goes and with which model, never the credential.
    /// A conversation started on one connection must not be carried on by
    /// another that points somewhere else, so callers compare signatures.
    #[must_use]
    pub fn signature(&self) -> String {
        let protocol = match self.protocol {
            ReviewerProtocol::OpenAiCompat => "openai",
            ReviewerProtocol::AnthropicCompat => "anthropic",
        };
        format!("{protocol}|{}|{}", self.base_url, self.model)
    }

    /// A client for a Reviewer conversation that goes on over several requests,
    /// offering `tool_specs` to the model. It reaches the same endpoint, with the
    /// same credential and model, as [`Self::run`]; only the tools differ.
    /// `observer` is polled for cancellation while a request is in flight.
    pub fn chat_client(
        &self,
        tool_specs: Vec<aris_executor::ExecutorToolSpec>,
        observer: Box<dyn StreamObserver>,
    ) -> Result<aris_executor::ExecutorClient, String> {
        let enable_tools = !tool_specs.is_empty();
        let client = match self.protocol {
            ReviewerProtocol::OpenAiCompat => aris_executor::OpenAIRuntimeClient::new(
                aris_executor::OpenAIExecutorConfig {
                    api_key: self.api_key.clone(),
                    base_url: openai_executor_base_url(&self.base_url),
                },
                self.model.clone(),
                enable_tools,
                tool_specs,
                observer,
            )
            .map(|client| {
                aris_executor::ExecutorClient::OpenAI(
                    client.with_routing_session_header(self.send_routing_session_header),
                )
            }),
            ReviewerProtocol::AnthropicCompat => SharedAnthropicRuntimeClient::new(
                AuthSource::BearerToken(self.api_key.clone()),
                anthropic_executor_base_url(&self.base_url),
                false,
                self.model.clone(),
                enable_tools,
                tool_specs,
                8192,
                observer,
            )
            .map(aris_executor::ExecutorClient::Anthropic),
        };
        client.map_err(|error| format!("Reviewer executor setup failed: {error}"))
    }

    /// Send one review request. Honors cancellation before and during the call.
    pub fn run(&self, prompt: &str, cancelled: Arc<AtomicBool>) -> Result<LlmReviewRun, String> {
        if cancelled.load(Ordering::SeqCst) {
            return Err("interrupted by user".to_string());
        }
        self.run_with(prompt, Some(cancelled))
    }

    fn run_with(
        &self,
        prompt: &str,
        cancelled: Option<Arc<AtomicBool>>,
    ) -> Result<LlmReviewRun, String> {
        match self.protocol {
            ReviewerProtocol::OpenAiCompat => call_openai_compat_reviewer(
                &self.api_key,
                &self.base_url,
                &self.model,
                prompt,
                cancelled,
                self.send_routing_session_header,
            ),
            ReviewerProtocol::AnthropicCompat => call_anthropic_compat_reviewer(
                &self.api_key,
                &self.base_url,
                &self.model,
                prompt,
                cancelled,
            ),
        }
    }
}

/// Resolve the configured Reviewer endpoint, model and credential from the
/// reviewer environment without sending anything.
pub fn prepare_llm_review(model: Option<String>) -> Result<PreparedLlmReview, String> {
    let input = LlmReviewInput {
        prompt: String::new(),
        model,
    };
    let env_reviewer_model = std::env::var("ARIS_REVIEWER_MODEL")
        .ok()
        .filter(|s| !s.is_empty());

    // Check for user-configured reviewer provider and base URL
    let reviewer_provider = std::env::var("ARIS_REVIEWER_PROVIDER")
        .ok()
        .filter(|s| !s.is_empty());
    if matches!(
        reviewer_provider.as_deref(),
        Some("none" | "disabled" | "off")
    ) {
        return Err(
            "LlmReview: reviewer is disabled in SomniQ settings. Configure a reviewer before using LlmReview."
                .to_string(),
        );
    }

    let configured_model = env_reviewer_model.as_deref().unwrap_or("gpt-5.5");
    let custom_base_url = std::env::var("ARIS_REVIEWER_BASE_URL")
        .ok()
        .filter(|s| !s.is_empty());

    // Custom OpenAI-compatible reviewer mode. Uses ARIS_REVIEWER_AUTH_TOKEN as
    // the API key and ARIS_REVIEWER_BASE_URL for the endpoint. Routes through
    // the same OpenAI-compat call path — no third routing path added.
    if matches!(reviewer_provider.as_deref(), Some("custom" | "opencode")) {
        let key = process_secrets::secret_var("ARIS_REVIEWER_AUTH_TOKEN").ok_or_else(|| {
            "LlmReview: ARIS_REVIEWER_AUTH_TOKEN not set (needed for custom reviewer)".to_string()
        })?;
        // For Custom reviewer, refuse to fall back to gpt-5.5 — that would
        // silently send the user's request to the wrong model on their custom
        // proxy. Require explicit model from input or ARIS_REVIEWER_MODEL.
        let model = input
            .model
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(env_reviewer_model.as_deref())
            .ok_or_else(|| {
                "LlmReview: custom reviewer has no model configured. \
                 Set ARIS_REVIEWER_MODEL or run /setup → reviewer → Custom and \
                 provide a model name."
                    .to_string()
            })?;
        let base = custom_base_url.ok_or_else(|| {
            "LlmReview: ARIS_REVIEWER_BASE_URL not set (needed for custom reviewer)".to_string()
        })?;
        let managed_base = std::env::var("ARIS_REVIEWER_ROUTING_SESSION_BASE_URL").ok();
        let send_routing_session_header = api::connection_uses_routing_session_header(
            reviewer_provider.as_deref().unwrap_or_default(),
            &base,
            managed_base.as_deref(),
        );
        return Ok(PreparedLlmReview {
            protocol: ReviewerProtocol::OpenAiCompat,
            api_key: key,
            base_url: base,
            model: model.to_string(),
            figure_transport: None,
            send_routing_session_header,
        });
    }

    // Anthropic-compatible reviewer mode (e.g., Claude via proxy, DeepSeek).
    // This path uses ARIS_REVIEWER_AUTH_TOKEN (Bearer) and ignores the openai-compat
    // key routing. We still honor an explicit input.model override here because
    // the target endpoint decides which Anthropic-format model name it accepts.
    if reviewer_provider.as_deref() == Some("anthropic-compat")
        || reviewer_provider.as_deref() == Some("deepseek")
    {
        let key = process_secrets::secret_var("ARIS_REVIEWER_AUTH_TOKEN")
            .or_else(|| {
                std::env::var("ANTHROPIC_AUTH_TOKEN")
                    .ok()
                    .filter(|k| !k.is_empty())
            })
            .ok_or_else(|| {
                "LlmReview: ARIS_REVIEWER_AUTH_TOKEN not set (needed for anthropic-compat reviewer)"
                    .to_string()
            })?;
        let model = input.model.as_deref().filter(|s| !s.is_empty());
        let model = resolve_anthropic_compat_reviewer_model(
            model,
            configured_model,
            reviewer_provider.as_deref(),
        );
        let default_base = if reviewer_provider.as_deref() == Some("deepseek") {
            "https://api.deepseek.com/anthropic"
        } else {
            "https://api.anthropic.com"
        };
        let base = custom_base_url.unwrap_or_else(|| default_base.to_string());
        return Ok(PreparedLlmReview {
            protocol: ReviewerProtocol::AnthropicCompat,
            api_key: key,
            base_url: base,
            model: model.to_string(),
            figure_transport: None,
            send_routing_session_header: false,
        });
    }

    // OpenAI-compat path: resolve model with fallback, then route to its endpoint.
    let _ = reviewer_provider; // kept for future use; resolution derives provider from model
    let model = resolve_reviewer_model(input.model.as_deref(), configured_model);
    let (key_env, default_base_url, _) = route_openai_compat_model(model);

    // Use custom base URL if provided, appending /chat/completions if needed
    let base_url = if let Some(ref custom) = custom_base_url {
        let trimmed = custom.trim_end_matches('/');
        if trimmed.ends_with("/chat/completions") {
            trimmed.to_string()
        } else if trimmed.ends_with("/v1") {
            format!("{trimmed}/chat/completions")
        } else {
            format!("{trimmed}/v1/chat/completions")
        }
    } else {
        default_base_url.to_string()
    };

    let key = process_secrets::secret_var(key_env)
        .ok_or_else(|| format!("LlmReview: {key_env} not set (needed for model '{model}')"))?;

    let managed_base = std::env::var("ARIS_REVIEWER_ROUTING_SESSION_BASE_URL").ok();
    let send_routing_session_header =
        api::connection_uses_routing_session_header("", &base_url, managed_base.as_deref());
    Ok(PreparedLlmReview {
        protocol: ReviewerProtocol::OpenAiCompat,
        api_key: key,
        base_url,
        model: model.to_string(),
        figure_transport: None,
        send_routing_session_header,
    })
}

// Reviewer settings historically stored full endpoint URLs. The shared
// executor expects provider base URLs and appends the concrete route itself.
fn openai_executor_base_url(base_url_or_endpoint: &str) -> String {
    let trimmed = base_url_or_endpoint.trim().trim_end_matches('/');
    if let Some(base) = trimmed.strip_suffix("/chat/completions") {
        base.trim_end_matches('/').to_string()
    } else if trimmed.ends_with("/v1") || trimmed.ends_with("/openai") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/v1")
    }
}

fn anthropic_executor_base_url(base_url_or_endpoint: &str) -> String {
    let trimmed = base_url_or_endpoint.trim().trim_end_matches('/');
    if let Some(base) = trimmed.strip_suffix("/v1/messages") {
        base.trim_end_matches('/').to_string()
    } else if let Some(base) = trimmed.strip_suffix("/v1") {
        base.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

fn run_reviewer_turn(
    client: aris_executor::ExecutorClient,
    prompt: &str,
) -> Result<LlmReviewRun, String> {
    let mut runtime = ConversationRuntime::new(
        Session::new(),
        client,
        SubagentToolExecutor::new(BTreeSet::new()),
        PermissionPolicy::new(PermissionMode::ReadOnly),
        Vec::new(),
    );
    let summary = runtime
        .run_turn(prompt.to_string(), None)
        .map_err(|error| format!("LlmReview request failed: {error}"))?;
    let text = final_assistant_text(&summary).trim().to_string();
    if text.is_empty() {
        Err("LlmReview: empty reviewer response".to_string())
    } else {
        let usages = summary
            .assistant_messages
            .iter()
            .filter_map(|message| message.usage)
            .collect();
        Ok(LlmReviewRun { text, usages })
    }
}

fn call_anthropic_compat_reviewer(
    api_key: &str,
    base_url: &str,
    model: &str,
    prompt: &str,
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<LlmReviewRun, String> {
    let client = SharedAnthropicRuntimeClient::new(
        AuthSource::BearerToken(api_key.to_string()),
        anthropic_executor_base_url(base_url),
        false,
        model.to_string(),
        false,
        Vec::new(),
        8192,
        reviewer_stream_observer(cancelled),
    )
    .map(aris_executor::ExecutorClient::Anthropic)
    .map_err(|error| format!("LlmReview executor setup failed: {error}"))?;
    run_reviewer_turn(client, prompt)
}

fn call_openai_compat_reviewer(
    api_key: &str,
    base_url: &str,
    model: &str,
    prompt: &str,
    cancelled: Option<Arc<AtomicBool>>,
    send_routing_session_header: bool,
) -> Result<LlmReviewRun, String> {
    let client = aris_executor::OpenAIRuntimeClient::new(
        aris_executor::OpenAIExecutorConfig {
            api_key: api_key.to_string(),
            base_url: openai_executor_base_url(base_url),
        },
        model.to_string(),
        false,
        Vec::new(),
        reviewer_stream_observer(cancelled),
    )
    .map(|client| {
        aris_executor::ExecutorClient::OpenAI(
            client.with_routing_session_header(send_routing_session_header),
        )
    })
    .map_err(|error| format!("LlmReview executor setup failed: {error}"))?;
    run_reviewer_turn(client, prompt)
}

#[cfg(test)]
#[path = "tests/lib.rs"]
mod tests;
