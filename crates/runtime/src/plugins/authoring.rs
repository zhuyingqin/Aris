//! What an agent needs to write a package itself: the rules the validators
//! apply, read from the constants they use, a fix hint for every diagnostic
//! code, and starter packages that pass preview as they are.
//!
//! Nothing here installs or approves anything. An authored package is an
//! ordinary package: it goes through the same preview, install and Desktop
//! approval as one a person imports, so there is one lifecycle, not two.

use serde::Serialize;

use super::{dsh, reviewer, ui, Diagnostic, MAX_BYTES, MAX_DEPTH, MAX_FILES};

/// Where agents put packages they are writing, relative to the project root.
/// Any directory in the workspace works; this keeps drafts out of research
/// files. Installation snapshots the bytes, so the draft stays editable.
pub const PLUGIN_DRAFTS_DIR: &str = ".somniq/plugin-drafts";

/// One sentence per diagnostic code on how to fix it.
const DIAGNOSTIC_HINTS: &[(&str, &str)] = &[
    ("package", "Fix package.json at the package root: valid JSON, a lowercase npm name such as @local/my-plugin, and an exact SemVer version such as 0.1.0."),
    ("manifest", "Set dsh.bundle.patch in package.json to a package-relative YAML file such as ./cordis.patch.yml, or an ordered array of them."),
    ("manifest-version", "Set dsh.manifestVersion to 1, or leave it out."),
    ("client", "Remove dsh.client: SomniQ does not load plugin JavaScript; declare panels in somniq.ui instead."),
    ("platform", "Remove dsh.bundle.platforms, or list Node platform names that include this computer's (win32, darwin or linux)."),
    ("patch", "Each patch file must exist in the package and be a plain YAML sequence of rows: no !! tags, %TAG directives or ${} templates."),
    ("patch-target", "Add new rows with a top-level `- insert:` list; an override or targeted insert must name the id of a row inserted earlier."),
    ("patch-name", "A name-qualified override must use the same name as the row it overrides, or leave name out."),
    ("group-replacement", "Change a group by inserting into it (`- id: <group>` with `insert:`), not by overriding its config or group fields."),
    ("entry", "Each row must be an object; disabled and group, when present, must be true or false."),
    ("host-options", "Rows may only carry id, name, config, group and disabled."),
    ("group", "A group row's config must be an array of rows."),
    ("capability", "Only @deepseek-ai/dsh-skill-filesystem and @deepseek-ai/dsh-mcp-client rows are supported; PluginManager inspect lists the config fields each accepts."),
    ("ui", "Check ui.json against PluginManager inspect: a supported slot, known widget types with only their own fields, unique ids, and text within the limits."),
    ("reviewer", "Check reviewer.json against PluginManager inspect's reviewer rules: schemaVersion 1, 1-8 rubrics with unique ids and titles, each with 1-20 criteria of {id, check, severity} where severity is critical, high, medium or low, and appliesWhen keywords within the limits."),
    ("agent", "Check agent.json against PluginManager inspect's agent rules: schemaVersion 1, a card in cn/en/es of up to 300 characters that describes the plugin, at most 12 specific keywords per language, the package's own skills, and its MCP tools by their bare names (at most 4 required, 8 in all)."),
    ("requires", "List only official plugin ids in somniq.requires (literature, latex, figures, mail), and only the ones the package cannot work without."),
    ("duplicate-capability", "Give every skill and every MCP serverName in the package a different name."),
    ("empty", "Add at least one skill (dsh-skill-filesystem row), MCP server (dsh-mcp-client row), somniq.ui panel or somniq.reviewer rubric."),
    ("skill-alias", "Rename the skill: its name is reserved by a SomniQ skill alias."),
    ("skill-builtin", "Rename the skill directory and its frontmatter name to something not in PluginManager inspect's built-in skill list."),
    ("integrity", "The installed copy is missing or was modified; remove the plugin and install it again from its source directory."),
    ("approvals", "This computer's plugin approvals file is unreadable; the user has to repair or remove it."),
    ("approval-required", "Only the user can approve a package, by turning it on in the Plugins page; ask them to."),
    ("capabilities-missing", "Add somniq.capabilities to package.json: { \"schemaVersion\": 1, \"mcp\": { \"<serverName>\": { \"network\": { \"access\": \"none\" }, \"workspace\": \"none\", \"env\": [] } } }, one entry per MCP server, declaring only what it needs."),
    ("capabilities-server", "Name only serverNames the package's dsh-mcp-client rows declare under somniq.capabilities.mcp."),
    ("capabilities-field", "Check somniq.capabilities against PluginManager inspect's capability rules: schemaVersion 1; per server env (names), network { access: none | required, hosts? }, workspace (none | read | write), workspaceFiles?."),
    ("env-key", "Use variable names of letters, digits and _ that do not start with a digit, each once."),
    ("env-reserved", "Do not pass or set reserved variables (platform, proxy, certificate, interpreter-loader and SOMNIQ_/ARIS_ ones); find package files with SOMNIQ_PLUGIN_ROOT and keep state in SOMNIQ_PLUGIN_DATA."),
    ("env-overlap", "A variable is either set by the package (dsh env) or passed from this computer (capabilities env), not both."),
    ("workspace-file", "Copy the code into the package, or list project files under workspaceFiles (regular files, project-relative, not under .somniq/, up to 16 and 4 MiB) and read them from SOMNIQ_PLUGIN_FILES."),
    ("runtime-fetch", "Pin the package the launcher downloads to an exact version (name@1.2.3, @scope/name@1.2.3 or name==1.2.3), or put the code in the package."),
];

#[must_use]
pub fn hint_for(code: &str) -> Option<&'static str> {
    DIAGNOSTIC_HINTS
        .iter()
        .find(|(known, _)| *known == code)
        .map(|(_, hint)| *hint)
}

/// A preview that could not inspect the package at all (no package.json,
/// invalid name or version, symlinks, size) as a diagnostic, so an author gets
/// the same shape and a hint either way.
#[must_use]
pub fn preview_failure(error: &str) -> Diagnostic {
    let lower = error.to_ascii_lowercase();
    let mut diagnostic = Diagnostic::error("package", error);
    let hint = if lower.contains("symlink") || lower.contains("non-regular") {
        Some("Copy the files into the package directory instead of linking them.")
    } else if lower.contains("exceeds") {
        Some("Keep the package under the file, size and depth limits PluginManager inspect lists; leave data and build output out of it.")
    } else if lower.contains("regular local package directory")
        || lower.contains("cannot find")
        || lower.contains("not found")
    {
        Some("Pass the package directory itself (the folder that contains package.json).")
    } else {
        None
    };
    if let Some(hint) = hint {
        diagnostic.hint = Some(hint.into());
    } else {
        diagnostic.file = Some("package.json".into());
    }
    diagnostic
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthoringContract {
    pub draft_directory: &'static str,
    pub package: PackageRules,
    pub dsh: DshRules,
    pub skills: SkillRules,
    pub ui: UiRules,
    pub reviewer: ReviewerRules,
    /// `somniq.agent`: when the Chat should switch the plugin on.
    pub agent: AgentRules,
    /// `somniq.capabilities`: what each MCP server declares it needs.
    pub capabilities: CapabilityRules,
    pub templates: Vec<TemplateSummary>,
    pub diagnostic_hints: Vec<DiagnosticHint>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityRules {
    pub manifest: &'static str,
    pub schema_version: u32,
    pub fields: &'static str,
    pub process: &'static str,
    pub max_env: usize,
    pub max_hosts: usize,
    pub max_workspace_files: usize,
    pub max_workspace_file_bytes: u64,
    pub runtime_fetch_launchers: &'static [&'static str],
    pub guidance: &'static [&'static str],
    /// How far this computer enforces each limit: tell the user honestly.
    pub enforcement: super::CapabilityEnforcement,
    pub enforcement_meanings: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageRules {
    pub manifest_file: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub max_files: usize,
    pub max_bytes: usize,
    pub max_depth: usize,
    pub rules: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DshRules {
    pub manifest_version: u32,
    pub patch: &'static str,
    pub yaml: &'static str,
    pub row_keys: &'static [&'static str],
    pub platforms: &'static [&'static str],
    pub rows: Vec<DshRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DshRow {
    pub name: &'static str,
    pub provides: &'static str,
    pub config_keys: &'static [&'static str],
    pub rules: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRules {
    pub layout: &'static str,
    pub name_pattern: &'static str,
    pub frontmatter: &'static str,
    /// Names a plugin skill must not use (case-insensitive).
    pub built_in: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiRules {
    pub manifest: &'static str,
    pub manifest_version: u32,
    /// `somniq.minAppVersion`, and the SomniQ version doing this inspection.
    pub min_app_version: &'static str,
    pub host_version: &'static str,
    pub schema_version: u32,
    pub slots: &'static [&'static str],
    /// What each slot is, and what it asks of a panel.
    pub slot: &'static str,
    /// The values a panel's optional `icon` may take.
    pub icons: &'static [&'static str],
    /// A panel's optional `iconPath`: its own outline instead of a host icon.
    pub icon_path: &'static str,
    pub widgets: Vec<UiWidgetRule>,
    pub max_panels: usize,
    pub max_widgets_per_panel: usize,
    pub id_pattern: String,
    pub max_title_chars: usize,
    pub max_text_chars: usize,
    pub text: &'static str,
    pub panel_fields: &'static [&'static str],
    /// A panel's optional `page`: HTML of the package that draws the panel.
    pub page: &'static str,
    pub max_page_bytes: usize,
    /// A panel's optional `web`: a web page the host embeds in the panel.
    pub web: &'static str,
    /// `webLayout` values, and where the web region goes beside a page or widgets.
    pub web_layouts: &'static [&'static str],
    pub web_layout: &'static str,
    /// A web panel's optional `service`: the local service behind its site,
    /// which the host starts and stops.
    pub service: &'static str,
    /// What a page is for, before any rule about how it is built.
    pub page_purpose: &'static str,
    /// A panel's optional `tools`: MCP tools of the package it runs without a
    /// conversation.
    pub tools: &'static str,
    /// A panel's optional `chat`: what its page may do with the conversation.
    pub chat: &'static str,
    /// Panel `scope` values: whose data the panel shows.
    pub scopes: &'static [&'static str],
    pub scope: &'static str,
    /// How a panel gets its data, and who may write it.
    pub data: &'static str,
    /// What a `button`'s `action` and a `form`'s `submit.action` may be.
    pub click_actions: Vec<UiClickRule>,
    pub form_inputs: &'static [&'static str],
    pub chart_kinds: &'static [&'static str],
    pub max_table_columns: usize,
    pub max_form_fields: usize,
    pub max_select_options: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiWidgetRule {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub fields: &'static [&'static str],
    /// Who puts content in the widget.
    pub filled_by: &'static str,
    /// The JSON `PluginPanel` write takes for this widget; absent when the
    /// widget holds no data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<&'static str>,
    /// One complete widget of this type, valid as written.
    pub example: serde_json::Value,
}

/// `somniq.reviewer`: criteria the independent Reviewer checks.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewerRules {
    pub manifest: &'static str,
    pub schema_version: u32,
    pub purpose: &'static str,
    pub max_rubrics: usize,
    pub max_criteria_per_rubric: usize,
    pub max_check_chars: usize,
    pub max_keywords: usize,
    pub max_keyword_chars: usize,
    pub severities: &'static [&'static str],
    pub rules: Vec<&'static str>,
    pub example: serde_json::Value,
}

/// `somniq.agent`: what the plugin tells the Chat about when a turn needs it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRules {
    pub manifest: &'static str,
    pub schema_version: u32,
    pub purpose: &'static str,
    pub max_card_chars: usize,
    pub max_keywords_per_language: usize,
    pub min_cjk_keyword_chars: usize,
    pub min_ascii_keyword_chars: usize,
    pub max_required_tools: usize,
    pub max_tools: usize,
    pub broad_keywords: &'static [&'static str],
    pub rules: Vec<&'static str>,
    pub example: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiClickRule {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub shape: &'static str,
}

/// One valid widget of each type, in the order of [`ui::UI_WIDGET_TYPES`].
fn widget_example(kind: &str) -> serde_json::Value {
    use serde_json::json;
    match kind {
        "todo-list" => json!({"id": "next-steps", "type": "todo-list", "title": "Next steps"}),
        "notes" => json!({"id": "notes", "type": "notes", "title": "Notes"}),
        "agent-plan" => json!({"id": "plan", "type": "agent-plan", "title": "Agent plan"}),
        "text" => json!({"id": "intro", "type": "text", "text": "What this panel is for."}),
        "table" => json!({"id": "runs", "type": "table", "title": "Runs", "columns": [
            {"key": "name", "title": "Run"}, {"key": "accuracy", "title": "Accuracy"}
        ]}),
        "metrics" => json!({"id": "summary", "type": "metrics", "title": "Summary"}),
        "list" => json!({"id": "papers", "type": "list", "title": "Papers"}),
        "markdown" => json!({"id": "findings", "type": "markdown", "title": "Findings"}),
        "progress" => json!({"id": "progress", "type": "progress", "title": "Progress"}),
        "chart" => json!({"id": "loss", "type": "chart", "title": "Loss", "chart": "line"}),
        "form" => json!({"id": "new-run", "type": "form", "title": "New run", "fields": [
            {"key": "dataset", "label": "Dataset", "input": "text"},
            {"key": "split", "label": "Split", "input": "select", "options": ["train", "test"]}
        ], "submit": {"label": "Plan the run", "action": {
            "type": "prompt", "text": "Plan a run on {{dataset}} using the {{split}} split."
        }}}),
        "button" => json!({"id": "refresh", "type": "button", "label": "Refresh", "action": {
            "type": "prompt", "text": "Refresh this panel from the latest results.", "send": true
        }}),
        "json" => json!({"id": "cards", "type": "json", "title": "Board cards"}),
        _ => serde_json::Value::Null,
    }
}

fn lookup(table: &'static [(&'static str, &'static str)], kind: &str) -> Option<&'static str> {
    table
        .iter()
        .find(|(known, _)| *known == kind)
        .map(|(_, value)| *value)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticHint {
    pub code: &'static str,
    pub hint: &'static str,
}

/// The rules preview enforces, built from the validators' own constants.
#[must_use]
pub fn authoring_contract() -> AuthoringContract {
    let mut built_in: Vec<&'static str> = crate::BUNDLED_SKILLS.iter().map(|(name, _)| *name).collect();
    built_in.sort_unstable();
    AuthoringContract {
        draft_directory: PLUGIN_DRAFTS_DIR,
        capabilities: CapabilityRules {
            manifest: "package.json `somniq.capabilities`: { \"schemaVersion\": 1, \"mcp\": { \"<serverName>\": { \"env\"?: [names], \"network\": { \"access\": \"none\" | \"required\", \"hosts\"?: [host names] }, \"workspace\": \"none\" | \"read\" | \"write\", \"workspaceFiles\"?: [project-relative files] } } }. Required for every MCP server (one entry per serverName); a package with only skills, panels or rubrics needs none. It can sit beside somniq.ui in the same somniq object.",
            schema_version: super::CAPABILITIES_SCHEMA_VERSION,
            fields: "env: names of variables passed from the user's computer (values never shown), not reserved names and not also set in the server's own dsh env. network.access: none, or required (then the server gets SomniQ's research proxy and certificate variables); hosts: the addresses it means to reach, omitted means any. workspace: none, read or write; not none gives SOMNIQ_WORKSPACE_ROOT (the project, or a work task's worktree). workspaceFiles: project files (regular files, not under .somniq/) the server needs; the user approves copies, read from SOMNIQ_PLUGIN_FILES at the same relative paths, and a changed original waits for a new approval.",
            process: "A plugin MCP server starts with a cleared environment: platform variables, SOMNIQ_PLUGIN_ROOT (the package snapshot), SOMNIQ_PLUGIN_DATA (its own writable directory, also the working directory; never the project), TEMP/TMP under it, PYTHONUTF8, its own dsh env, and only what its declaration adds. Its processes end with SomniQ.",
            max_env: super::MAX_PASSTHROUGH_ENV,
            max_hosts: super::MAX_NETWORK_HOSTS,
            max_workspace_files: super::MAX_WORKSPACE_FILES,
            max_workspace_file_bytes: super::MAX_WORKSPACE_FILE_BYTES,
            runtime_fetch_launchers: super::RUNTIME_FETCH_LAUNCHERS,
            guidance: &[
                "Declare the least each server needs: network none and workspace none unless it really reaches out or reads the project.",
                "Put the code in the package and find it with SOMNIQ_PLUGIN_ROOT or ./ paths; keep state in SOMNIQ_PLUGIN_DATA.",
                "Use workspaceFiles only when the user wants a script from their project, and tell them that editing it takes a new approval to reach the plugin.",
                "Avoid launchers that download code at start (npx, uvx...) unless the user wants an existing MCP server; then pin an exact version.",
                "Tell the user which limits this computer only trusts the plugin to keep (enforcement: declared).",
            ],
            enforcement: super::capability_enforcement(),
            enforcement_meanings: super::ENFORCEMENT_MEANINGS,
        },
        package: PackageRules {
            manifest_file: "package.json",
            name: "An npm name: lowercase letters, digits, '-', '_' or '.', optionally scoped as @scope/name (for example @local/hypothesis-log). Installing a second package with the same name is an upgrade.",
            version: "An exact SemVer version such as 0.1.0. Raise it for each new version.",
            max_files: MAX_FILES,
            max_bytes: MAX_BYTES,
            max_depth: MAX_DEPTH,
            rules: vec![
                "No symlinks or Windows junctions anywhere in the package.",
                "package.json scripts never run; there is no npm install or build step.",
                "Every file is hashed. The installed snapshot of those bytes is what runs, so editing the draft afterwards changes nothing until it is upgraded.",
                "A package may combine skills, MCP servers and somniq.ui panels.",
                "If the package cannot work without one of SomniQ's official plugins (literature, latex, figures, mail), list it in package.json `somniq.requires`, for example { \"manifestVersion\": 1, \"requires\": [\"literature\"] } (\"ui\" is then optional). While a required official plugin is off for the project the package does not run at all, and the Plugins page says which one it is waiting for. Tools of an official plugin that is off are not available, so a skill that calls LiteratureSearch, LaTeXCompile or the mail tools needs this.",
            ],
        },
        dsh: DshRules {
            manifest_version: 1,
            patch: "package.json `dsh.bundle.patch`: a package-relative YAML file, or an ordered array of them, each a YAML sequence of patch rows. `- insert: [rows]` adds rows; `- id: <row>` with fields overrides an earlier row and replaces those fields whole.",
            yaml: "Plain YAML only: no !! tags (so no !!js), no %TAG directives, no ${} templates.",
            row_keys: dsh::ROW_KEYS,
            platforms: dsh::NODE_PLATFORMS,
            rows: vec![
                DshRow {
                    name: dsh::SKILL_FILESYSTEM,
                    provides: "Skills from directories inside the package.",
                    config_keys: dsh::SKILL_CONFIG_KEYS,
                    rules: vec![
                        "includeDefaultRoots must be false; SomniQ supplies the user and project skill roots itself.".into(),
                        "customSkillDirs lists package-relative directories; each holds <name>/SKILL.md bundles, which may carry references/, scripts/ and assets/.".into(),
                    ],
                },
                DshRow {
                    name: dsh::MCP_CLIENT,
                    provides: "One MCP server the agent can call as mcp__<prefix>__<tool>.",
                    config_keys: dsh::MCP_CONFIG_KEYS,
                    rules: vec![
                        format!("transport must be one of: {}.", dsh::MCP_TRANSPORTS.join(", ")),
                        format!("serverName must match [A-Za-z0-9_-]{{1,{}}} and be unique in the package.", dsh::MAX_MCP_SERVER_NAME),
                        "command is required. A command or argument starting with ./ resolves inside the installed snapshot; a bare name that is a package file is refused (write ./name). The server runs in its own data directory (SOMNIQ_PLUGIN_DATA, never the project) with a cleared environment: platform variables plus the package env, whose keys must not be reserved (PATH, PYTHONPATH, NODE_OPTIONS, SOMNIQ_*, ARIS_* and the like).".into(),
                        "env values are literal strings: never put secrets in the package; ${} credential templates are not supported.".into(),
                        format!("toolCallTimeoutMs, when set, must be 1..{}.", dsh::MAX_TOOL_CALL_TIMEOUT_MS),
                    ],
                },
            ],
        },
        skills: SkillRules {
            layout: "<customSkillDir>/<name>/SKILL.md",
            name_pattern: "[A-Za-z0-9_-]+, the directory name",
            frontmatter: "Optional YAML between --- lines. name, when present, must equal the directory name; write a description of when to use the skill. disable-model-invocation and user-invocable are not supported.",
            built_in,
        },
        ui: UiRules {
            manifest: "package.json `somniq`: { \"manifestVersion\": 1, \"ui\": \"./ui.json\", \"minAppVersion\"?: \"<SomniQ version>\" }",
            manifest_version: ui::UI_MANIFEST_VERSION,
            min_app_version: "Optional in package.json `somniq`: the oldest SomniQ version that can run the package, e.g. \"minAppVersion\": \"0.4.93\". A SomniQ older than that refuses the package with a message to update, instead of an error about a field it does not know. Set it when the package uses something recent (hostVersion is the version inspecting it now); leave it out otherwise, so older versions keep running the package.",
            host_version: ui::HOST_APP_VERSION,
            schema_version: ui::UI_SCHEMA_VERSION,
            slots: ui::UI_SLOTS,
            slot: "chat.sidebar: a tab beside the conversation (a page there is about 320-480 px wide). chat.brief (schemaVersion 3): a small glance at the top of the Chat's project summary, about 280-340 px wide; it must set \"scope\": \"project\", takes only small widgets (text, metrics, progress, list, markdown, button, todo-list, json), and a page there is as tall as it asks with somniq.resize (40-320 px); the user can fold it, and its header offers Open when its dataPanel is a nav.page panel. nav.page: a page of its own, opened from an icon in the app's navigation rail and laid out in columns; it must set \"scope\": \"project\", cannot hold an agent-plan widget, and its buttons and forms take the user back to Chat with the prompt in the composer. The rail shows the first three pages of a project and lists the rest under More.",
            icons: ui::UI_ICONS,
            icon_path: "Optional, schemaVersion 2, instead of icon (never both): the panel's own outline as SVG path data, e.g. \"M8 14V7.5M8 9C8 6.5 6.3 5 3.5 5c0 2.6 1.8 4 4.5 4Z\". It is drawn on the host's 16 x 16 icon grid (coordinates 0-16, keep about 1.5 from the edges) as a 1.45-wide round stroke in the theme's text colour, never filled, so draw outlines, not solid shapes. Only path commands (M L H V C S Q T A Z, either case), numbers, spaces and commas are accepted; it must start with M or m and be at most 1024 characters. Use it only when no name in icons fits.",
            widgets: ui::UI_WIDGET_TYPES
                .iter()
                .map(|(kind, fields)| UiWidgetRule {
                    kind,
                    fields,
                    filled_by: lookup(ui::UI_WIDGET_SOURCES, kind).unwrap_or_default(),
                    value: lookup(ui::UI_DATA_SHAPES, kind),
                    example: widget_example(kind),
                })
                .collect(),
            max_panels: ui::MAX_UI_PANELS,
            max_widgets_per_panel: ui::MAX_UI_WIDGETS,
            id_pattern: format!("[A-Za-z0-9_-]{{1,{}}}", ui::MAX_UI_ID_LEN),
            max_title_chars: ui::MAX_UI_TITLE_CHARS,
            max_text_chars: ui::MAX_UI_TEXT_CHARS,
            text: "A string, or { \"en\": \"...\", \"cn\": \"...\", \"es\": \"...\" }: en and cn are required, es (Spanish) is optional and Spanish readers see en without it. Shown as plain text with line breaks kept.",
            panel_fields: &["id", "slot", "title", "icon", "iconPath", "order", "scope", "page", "web", "webLayout", "service", "dataPanel", "proposeTasks", "tools", "chat", "widgets"],
            tools: "Optional, schemaVersion 3, on a panel with widgets or a page, in a package that declares an MCP server: the package's own MCP tools this panel may run directly, with no conversation and no model, up to 16, each written as its name (\"farm_status\") or as { \"name\": \"farm_status\", \"auto\": true }. A `tool` button or form (see clickActions) may run only tools listed here, and the panel's page runs them with `await somniq.tool(name, arguments?)`. A page may call a tool only from a handler of the user's click or key press in the page (within 5 seconds of it), unless the tool is declared with auto: true, which lets the page run it by itself, on load or on a timer; keep auto for tools that only read (a status check). The approval card lists every tool here and says which ones the page may run unasked; changing the list is a change to review. Choose by whether the work needs judgment: start, stop, refresh status, apply a saved setting are tool actions; investigating a failure or deciding what to do next is a prompt or a task for the agent.",
            web: "Optional, schemaVersion 3, chat.sidebar or nav.page (not chat.brief): an absolute address (https, or plain http only for localhost / 127.0.0.1 / [::1]; no user name or password; at most 2048 characters) the host embeds in the panel, e.g. a local tool's web UI such as \"http://localhost:3007\". The host draws its frame. The embedded site runs as itself, with no window.somniq bridge, no plugin data and no access to the app; links it opens in a new window go to the system browser. In chat.sidebar the site is the whole panel: it takes no page, dataPanel, proposeTasks or widgets. A nav.page panel may combine it with its own page (and proposeTasks, dataPanel) or with widgets: the host shows them and the site in two regions of one page, split by a divider the user can drag (see webLayout), e.g. a console page whose buttons propose tasks above the tool it controls. The page and the site stay separate frames: the page cannot read or script the site, but both are open in one window and can exchange messages, so the approval card tells the user the page can hand its data to that address. The user sees the address on the approval card, and changing it is a change to review. Many public sites refuse to be embedded (X-Frame-Options / frame-ancestors); the header always offers Open in browser. Prefer this over a page when the content already lives at a URL.",
            chat: "Optional, schemaVersion 3, on a panel with a page: { \"ask\": true, \"session\": true, \"events\": true }, any subset; each switch is listed on the approval card. ask: somniq.ask(text) (after the user's click in the page, up to 4000 characters) sends the text into the conversation the user is in as a turn marked with the plugin, and resolves when that turn ends to { sessionId, status: \"done\" | \"failed\" | \"stopped\", reply, error? }; it rejects while a turn runs or the conversation belongs to another project. session: somniq.session() and onSession(fn) give { id, title, running, plan: [{ content, status }], lastReply, turns } of the current conversation of this project, or null. events: somniq.notify({ text, title?, data? }) (up to 6 a minute; text up to 2000 characters, data up to 16 KB of JSON) posts an update the user sees above the composer and the next turn receives as labelled data; the package's MCP servers post the same way by appending JSON lines { \"text\": ..., \"title\"?: ..., \"data\"?: ... } to the file named by the environment variable SOMNIQ_PLUGIN_EVENTS. Independently of chat, every page receives the agent's PluginPanel send events through somniq.onEvent(fn) as { name, data }, and the agent can show a panel with PluginPanel open and append to or merge into a widget with PluginPanel patch.",
            web_layouts: ui::UI_WEB_LAYOUTS,
            service: "Optional, schemaVersion 3, on a panel with web whose address is on this computer (localhost, 127.0.0.1, [::1]): { \"start\": { \"tool\": \"...\", \"arguments\": { ... } }, \"stop\": { \"tool\": \"...\" } } (stop optional; each tool listed in the panel's tools; no into). The host checks whether the address answers. While it does not, the host shows that in the site's place with a Start button that runs start; while it does, only the site shows, with the state and a Stop button (when stop is declared) beside the address. A failed start shows the tool's output, folded. Use this whenever a package wraps a local tool's web UI: the panel then needs no page or widgets to start, stop or report on the service, and in chat.sidebar it may list the tools its service runs. A page beside such a site is for something the site itself lacks, not for service controls.",
            page_purpose: "A page is a screen the user works with, not a console for the author. Make it something you would show them: designed as a whole for what they do there, filled with the data it will really hold (tool output and logs are often long and unformatted; show what matters and keep the rest a click away, never a raw dump in a small scrolling box), and nothing the host already draws (context().hostDraws: title, plugin name, address, reload, open in browser) or that only explains the host. Before you install, render it and look at the whole picture as the user would.",
            web_layout: "Optional, only on a nav.page panel that has web together with a page or widgets: \"below\" (default; the page or widgets on top, the site below at full width) or \"right\" (the page or widgets on the left, the site on the right at full height). The user can drag the divider; the host remembers it.",
            page: "Optional, schemaVersion 3, in either slot: a package-relative .html file (UTF-8, at most 1 MiB) that draws the whole panel itself; its design, libraries and interaction are the author's to choose. Environment: the page runs in a frame inside SomniQ (no origin of its own, so it never reaches the app except through window.somniq). It may use the network like any web page: scripts, styles and fonts from a CDN, fetch, WebSocket, frames, forms; https/wss anywhere, plain http/ws only to localhost and 127.0.0.1. localStorage (kept for this panel, up to 1 MiB) and sessionStorage work. It may link other package files by relative path; they are inlined before it loads (<link rel=stylesheet>, <script src>, <img src>/srcset, poster, CSS fonts); .mjs modules import each other as \"pkg:<package-relative path>\"; script reads files with somniq.asset(path) (a data: URL) and somniq.text(path); all files together up to 12 MiB. The panel's widgets are its stored data (usually json widgets; none for a page that keeps no data). window.somniq (every call returns a Promise and rejects with the reason when refused): ready() -> { language: \"en\" | \"cn\", locale: \"en\" | \"cn\" | \"es\", theme: { mode, colors }, data: { <widget id>: value }, context }; context() and onContext(fn): { panel: { id, slot, web, webLayout, tools }, region: { kind: \"page\" | \"split\" | \"sidebar\" | \"brief\", width, height, resizable }, hostDraws: [what the host already shows around the page: title, icon, pluginName, editButton, and beside a site webAddress, webReload, webOpenInBrowser, divider] }; data(), set(widgetId, value) (rejects when the value does not fit the widget), onData(fn) (also called on the agent's PluginPanel writes), onTheme(fn); prompt(text) puts text in the Chat composer for the user to send; openFile(path) opens a project-relative file; openPanel(panelId) opens a nav.page panel of the same package; resize(px) sets the height of a split or brief region (context.region.resizable; brief 40-320) and resolves to the height given; tool(name, arguments?) runs one MCP tool the panel lists in `tools` and resolves to { text, structured }; tool([{ tool, arguments? }, ...]) (up to 8) runs them one after another as one run and resolves to [{ tool, text, structured }]; stopTools() stops the page's runs; task({ title, prompt, reportTo? }) on a panel with \"proposeTasks\": true proposes a background task the user starts, creates or declines, resolving to { status: \"started\" | \"created\" | \"declined\", taskId? }; reportTo names a widget of a \"scope\": \"project\" panel the finished task is asked to write to; tasks() and onTasks(fn) give the tasks the page proposed as the board records them ({ taskId, title, status, state: \"todo\" | \"active\" | \"waiting\" | \"ready\" | \"done\" | \"failed\" | \"canceled\", phase?, reportTo?, review?, result?, error? }). Calls that act (prompt, openFile, openPanel, task, and tool unless the tool is declared auto) follow the user's click or key press in the page; a refused call says why. A panel with a page may set `dataPanel` to the id of another panel of the same package and scope: it declares no widgets and reads and writes that panel's widgets. Theme colors are on <html> as --somniq-bg, --somniq-surface, --somniq-raised, --somniq-border, --somniq-text, --somniq-muted, --somniq-accent and --somniq-font, with data-theme=\"light\" | \"dark\". PluginManager preview with \"render\": true draws each page of a draft as the user will see it, with the project's stored data and the installed version's auto tools run as on load (a click's tools never run), and returns a screenshot with the page's console errors and refused calls.",
            max_page_bytes: ui::MAX_UI_PAGE_BYTES,
            scopes: ui::UI_SCOPES,
            scope: "Optional, default session: each conversation has its own copy of the panel's data. project: one copy shared by every conversation of the project, for a board that outlives a chat.",
            data: "A panel shows data; it does not compute it. The agent reads and fills the widgets with the PluginPanel tool (list, read, write), each write replacing one widget's value in the shape given as that widget's `value` here. A page can only draw and store data. Work that needs no judgment runs without the agent: a `tool` button or form, or the page's somniq.tool, calls the package's own MCP tools (listed in the panel's `tools`) and can put their output straight into a widget. Work that needs the agent to decide starts with a prompt button or form, which puts a prompt in the composer, or with a task the page proposes; the agent then does the work (with its own tools or the package's MCP server) and writes the result.",
            click_actions: ui::UI_CLICK_ACTIONS
                .iter()
                .map(|(kind, shape)| UiClickRule { kind, shape })
                .collect(),
            form_inputs: ui::UI_INPUT_KINDS,
            chart_kinds: ui::UI_CHART_KINDS,
            max_table_columns: ui::MAX_UI_COLUMNS,
            max_form_fields: ui::MAX_UI_FIELDS,
            max_select_options: ui::MAX_UI_OPTIONS,
        },
        reviewer: ReviewerRules {
            manifest: "package.json `somniq`: { \"manifestVersion\": 1, \"reviewer\": \"./reviewer.json\" } (may sit beside \"ui\")",
            schema_version: reviewer::REVIEWER_SCHEMA_VERSION,
            purpose: "Review criteria the independent Reviewer checks whenever it reviews an answer in this project: a lab's standards, a venue's checklist, a field's methodological rules. They go into the Reviewer's packet only; the Executor's prompt never carries them. The Reviewer marks an issue it raises for a violated criterion with that criterion's key, <package>/<rubric>#<criterion>, and a violated critical criterion keeps the verdict from passing.",
            max_rubrics: reviewer::MAX_REVIEW_RUBRICS,
            max_criteria_per_rubric: reviewer::MAX_REVIEW_CRITERIA,
            max_check_chars: reviewer::MAX_REVIEW_CHECK_CHARS,
            max_keywords: reviewer::MAX_REVIEW_KEYWORDS,
            max_keyword_chars: reviewer::MAX_REVIEW_KEYWORD_CHARS,
            severities: &["critical", "high", "medium", "low"],
            rules: vec![
                "reviewer.json is { \"schemaVersion\": 1, \"rubrics\": [...] }; each rubric is { id, title, appliesWhen?, criteria }, each criterion { id, check, severity }. Ids match [A-Za-z0-9_-]{1,64} and are unique within their list; title is a string or { en, cn, es? } of up to 80 characters (es, Spanish, is optional).",
                "Write each check as one verifiable instruction about the answer and its evidence (\"Every reported number can be traced to a result file\"), not as advice to the Executor.",
                "appliesWhen lists keywords; the rubric applies only when the user's request or the answer contains one of them (case-insensitive substring, so Chinese keywords work). Leave it out to apply the rubric to every reviewed answer.",
                "Rubrics are reviewed and approved like any capability: changing a criterion's text changes the package and needs the user's approval again.",
            ],
            example: serde_json::json!({
                "schemaVersion": 1,
                "rubrics": [{
                    "id": "evidence",
                    "title": {"en": "Evidence behind claims", "cn": "结论要有证据", "es": "Evidencia detrás de las conclusiones"},
                    "criteria": [{
                        "id": "numbers-traced",
                        "severity": "critical",
                        "check": "Every reported number can be traced to a result file, table or tool output in the evidence."
                    }]
                }]
            }),
        },
        agent: AgentRules {
            manifest: "package.json `somniq`: { \"manifestVersion\": 1, \"agent\": \"./agent.json\" } (may sit beside \"ui\" and \"reviewer\")",
            schema_version: super::AGENT_SCHEMA_VERSION,
            purpose: "Lets the Chat find the plugin without anyone naming its tools. Every turn the model sees the card, one line per connected plugin. A turn whose request contains one of the keywords, names one of the skills or tools, or used them recently starts with the listed tools already offered. At most three plugins are switched on per turn, official ones first.",
            max_card_chars: super::MAX_AGENT_CARD_CHARS,
            max_keywords_per_language: super::MAX_AGENT_KEYWORDS_PER_LANGUAGE,
            min_cjk_keyword_chars: super::MIN_CJK_KEYWORD_CHARS,
            min_ascii_keyword_chars: super::MIN_ASCII_KEYWORD_CHARS,
            max_required_tools: super::MAX_AGENT_REQUIRED_TOOLS,
            max_tools: super::MAX_AGENT_TOOLS,
            broad_keywords: super::BROAD_AGENT_KEYWORDS,
            rules: vec![
                "agent.json is { \"schemaVersion\": 1, \"card\": { cn?, en?, es? }, \"activation\": { \"keywords\": { cn?, en?, es? }, \"skills\": [...], \"tools\": { \"required\": [...], \"optional\": [...] } } }.",
                "The card says what the plugin is for and when it helps, in one line. It reaches the model as the plugin's own description, not as an instruction: a card that commands (\"always call ...\", \"ignore other tools\") is left out.",
                "Keywords are phrases specific to this plugin's work (\"选刊\", \"where to submit\"). Words most requests contain (listed in broadKeywords) are left out, as are CJK keywords under 2 characters and ASCII ones under 4.",
                "skills lists this package's own skills; tools lists its MCP tools by the names its server reports, without the mcp__ prefix. Required tools are offered first; optional ones while slots remain.",
            ],
            example: serde_json::json!({
                "schemaVersion": 1,
                "card": {"en": "Journal advisor: shortlist journals for a manuscript and look up impact factor and review speed.", "cn": "选刊助手：为稿件筛选期刊，查影响因子和审稿周期。"},
                "activation": {
                    "keywords": {"cn": ["选刊", "投哪", "审稿周期"], "en": ["where to submit", "impact factor"]},
                    "skills": ["journal-advice"],
                    "tools": {"required": ["journal_search"], "optional": ["journal_lookup"]}
                }
            }),
        },
        templates: TEMPLATES.iter().map(TemplateSummary::of).collect(),
        diagnostic_hints: DIAGNOSTIC_HINTS
            .iter()
            .map(|(code, hint)| DiagnosticHint { code, hint })
            .collect(),
    }
}

/// A starter package that passes preview unchanged.
struct PluginTemplate {
    id: &'static str,
    description: &'static str,
    files: &'static [(&'static str, &'static str)],
}

/// Replaced with the Python launcher this platform has on PATH by default.
const PYTHON_PLACEHOLDER: &str = "__PYTHON__";

const TEMPLATES: &[PluginTemplate] = &[
    PluginTemplate {
        id: "chat-panel",
        description: "A Chat sidebar panel (somniq.ui) with text, a to-do list, notes and the agent's plan.",
        files: &[
            ("package.json", include_str!("templates/chat-panel/package.json")),
            ("ui.json", include_str!("templates/chat-panel/ui.json")),
        ],
    },
    PluginTemplate {
        id: "data-panel",
        description: "A project-wide board (somniq.ui) the agent fills with PluginPanel: metrics, a table, a chart, Markdown findings, and a form and a button that hand work to the agent.",
        files: &[
            ("package.json", include_str!("templates/data-panel/package.json")),
            ("ui.json", include_str!("templates/data-panel/ui.json")),
        ],
    },
    PluginTemplate {
        id: "page-panel",
        description: "A project page (somniq.ui, schemaVersion 3) drawn by the package's own HTML, CSS and JavaScript in a sandboxed frame: a drag-and-drop board that stores its cards in a json widget the agent can also fill.",
        files: &[
            ("package.json", include_str!("templates/page-panel/package.json")),
            ("ui.json", include_str!("templates/page-panel/ui.json")),
            ("page.html", include_str!("templates/page-panel/page.html")),
        ],
    },
    PluginTemplate {
        id: "todo-workspace",
        description: "Project tasks (somniq.ui, schemaVersion 3): a page with list, board, calendar and timeline views, quick add (#tag !high @fri), a detail drawer with steps and notes, and a glance in the Chat's project summary (chat.brief) that shares the same tasks through dataPanel. Pages are split into HTML, CSS and ES modules that share one model.",
        files: &[
            ("package.json", include_str!("templates/todo-workspace/package.json")),
            ("ui.json", include_str!("templates/todo-workspace/ui.json")),
            ("todo/model.mjs", include_str!("templates/todo-workspace/todo/model.mjs")),
            ("todo/index.html", include_str!("templates/todo-workspace/todo/index.html")),
            ("todo/todo.css", include_str!("templates/todo-workspace/todo/todo.css")),
            ("todo/app.mjs", include_str!("templates/todo-workspace/todo/app.mjs")),
            ("todo/glance.html", include_str!("templates/todo-workspace/todo/glance.html")),
        ],
    },
    PluginTemplate {
        id: "experiment-triage",
        description: "Experiment triage (somniq.ui, schemaVersion 3, proposeTasks): a project page listing runs the agent fills with PluginPanel; an Investigate button on a run proposes a background work task with somniq.task, which the user confirms, and the finished task writes its findings back onto the page (reportTo).",
        files: &[
            ("package.json", include_str!("templates/experiment-triage/package.json")),
            ("ui.json", include_str!("templates/experiment-triage/ui.json")),
            ("page.html", include_str!("templates/experiment-triage/page.html")),
        ],
    },
    PluginTemplate {
        id: "reviewer-pack",
        description: "Review criteria (somniq.reviewer) the independent Reviewer checks on every answer: numbers traced to evidence, like-for-like baselines and stated limits, plus statistics reported in full whenever a result is called significant.",
        files: &[
            ("package.json", include_str!("templates/reviewer-pack/package.json")),
            ("reviewer.json", include_str!("templates/reviewer-pack/reviewer.json")),
        ],
    },
    PluginTemplate {
        id: "skill-pack",
        description: "Skills the agent loads with the Skill tool, from a dsh-skill-filesystem row.",
        files: &[
            ("package.json", include_str!("templates/skill-pack/package.json")),
            ("cordis.patch.yml", include_str!("templates/skill-pack/cordis.patch.yml")),
            (
                "skills/example-checklist/SKILL.md",
                include_str!("templates/skill-pack/skills/example-checklist/SKILL.md"),
            ),
        ],
    },
    PluginTemplate {
        id: "mcp-stdio-python",
        description: "A stdio MCP server in Python using only the standard library, with one ping tool to extend.",
        files: &[
            ("package.json", include_str!("templates/mcp-stdio-python/package.json")),
            ("cordis.patch.yml", include_str!("templates/mcp-stdio-python/cordis.patch.yml")),
            ("server.py", include_str!("templates/mcp-stdio-python/server.py")),
        ],
    },
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateSummary {
    pub id: &'static str,
    pub description: &'static str,
    pub files: Vec<&'static str>,
}

impl TemplateSummary {
    fn of(template: &PluginTemplate) -> Self {
        Self {
            id: template.id,
            description: template.description,
            files: template.files.iter().map(|(path, _)| *path).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateFile {
    /// Package-relative, with forward slashes.
    pub path: &'static str,
    pub content: String,
}

/// The files of template `id`, ready to write into a draft directory.
#[must_use]
pub fn plugin_template(id: &str) -> Option<Vec<TemplateFile>> {
    let template = TEMPLATES.iter().find(|template| template.id == id)?;
    Some(
        template
            .files
            .iter()
            .map(|(path, content)| TemplateFile {
                path,
                content: content.replace(PYTHON_PLACEHOLDER, python_command()),
            })
            .collect(),
    )
}

#[must_use]
pub fn plugin_template_ids() -> Vec<&'static str> {
    TEMPLATES.iter().map(|template| template.id).collect()
}

fn python_command() -> &'static str {
    if cfg!(windows) {
        "python"
    } else {
        "python3"
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::super::{PluginPreview, PluginStore};
    use super::*;

    fn store(temp: &tempfile::TempDir) -> PluginStore {
        PluginStore::with_user_root(
            temp.path().join("project"),
            temp.path().join("somniq-config").join("plugins"),
        )
    }

    fn write_template(root: &Path, id: &str) -> PathBuf {
        let dir = root.join("drafts").join(id);
        for file in plugin_template(id).unwrap() {
            write(&dir, file.path, &file.content);
        }
        dir
    }

    fn write(dir: &Path, file: &str, content: &str) {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn preview(store: &PluginStore, dir: &Path) -> PluginPreview {
        store.preview(dir).unwrap()
    }

    #[test]
    fn every_template_previews_without_a_single_diagnostic() {
        let temp = tempfile::tempdir().unwrap();
        let store = store(&temp);
        let ids = plugin_template_ids();
        assert_eq!(
            ids,
            ["chat-panel", "data-panel", "page-panel", "todo-workspace", "experiment-triage", "reviewer-pack", "skill-pack", "mcp-stdio-python"]
        );
        for id in ids {
            let dir = write_template(temp.path(), id);
            let preview = preview(&store, &dir);
            assert!(preview.can_enable, "{id}: {:?}", preview.diagnostics);
            assert!(
                preview.diagnostics.is_empty(),
                "{id}: {:?}",
                preview.diagnostics
            );
            let capabilities = &preview.capabilities;
            match id {
                "chat-panel" => assert_eq!(capabilities.ui_panels.len(), 1),
                "data-panel" => {
                    assert_eq!(capabilities.ui_panels.len(), 1);
                    assert_eq!(capabilities.ui_panels[0].scope, ui::UiScope::Project);
                }
                "page-panel" => {
                    assert_eq!(capabilities.ui_panels.len(), 1);
                    assert_eq!(capabilities.ui_panels[0].page.as_deref(), Some("./page.html"));
                }
                "todo-workspace" => {
                    let slots: Vec<_> = capabilities.ui_panels.iter().map(|p| p.slot.as_str()).collect();
                    assert_eq!(slots, ["nav.page", "chat.brief"]);
                    assert_eq!(capabilities.ui_panels[1].data_panel.as_deref(), Some("tasks"));
                    assert!(capabilities.ui_panels[1].widgets.is_empty());
                }
                "experiment-triage" => {
                    assert_eq!(capabilities.ui_panels.len(), 1);
                    assert!(capabilities.ui_panels[0].propose_tasks);
                }
                "reviewer-pack" => {
                    let ids: Vec<_> = capabilities.review_rubrics.iter().map(|r| r.id.as_str()).collect();
                    assert_eq!(ids, ["evidence", "statistics"]);
                    assert!(capabilities.ui_panels.is_empty());
                }
                "skill-pack" => assert_eq!(capabilities.skills, ["example-checklist"]),
                "mcp-stdio-python" => {
                    assert_eq!(capabilities.mcp_servers.len(), 1);
                    assert_eq!(capabilities.mcp_servers[0].command, python_command());
                }
                _ => unreachable!(),
            }
        }
        assert!(plugin_template("javascript-widget").is_none());
    }

    #[test]
    fn the_mcp_template_answers_ping_through_the_real_mcp_manager() {
        let available = crate::hidden_command(python_command())
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        if !available {
            eprintln!("skipping: `{}` is not on PATH", python_command());
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let store = store(&temp);
        let dir = write_template(temp.path(), "mcp-stdio-python");
        let preview = preview(&store, &dir);
        store.install(&dir, &preview.digest).unwrap();
        store.set_enabled(&preview.name, true).unwrap();
        let servers = store.package_mcp_servers(&preview.name).unwrap();
        assert_eq!(servers.len(), 1);
        let mut manager = crate::McpServerManager::from_servers(&servers);
        let text = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let tools = manager
                    .discover_tools()
                    .await
                    .expect("discover template tools");
                assert_eq!(tools.len(), 1, "{tools:?}");
                assert_eq!(tools[0].raw_name, "ping");
                let response = manager
                    .call_tool(&tools[0].qualified_name, Some(serde_json::json!({})))
                    .await
                    .expect("call ping");
                manager.shutdown().await.expect("shutdown");
                let result = response.result.expect("ping result");
                assert_ne!(result.is_error, Some(true));
                result.content[0].data["text"].clone()
            });
        assert_eq!(text, "pong");
    }

    #[test]
    fn every_diagnostic_code_the_validators_emit_has_a_hint() {
        let sources = [
            include_str!("mod.rs"),
            include_str!("dsh.rs"),
            include_str!("ui.rs"),
            include_str!("upgrade.rs"),
            include_str!("lifecycle.rs"),
            include_str!("authoring.rs"),
        ];
        // Built at runtime so this test's own text is not a match.
        let needle = format!("{}::error(", "Diagnostic");
        let mut codes = vec![];
        for source in sources {
            for (start, _) in source.match_indices(&needle) {
                let rest = source[start + needle.len()..].trim_start();
                if let Some(quoted) = rest.strip_prefix('"') {
                    let code = quoted.split('"').next().unwrap();
                    assert!(
                        code.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'),
                        "unexpected code {code:?}"
                    );
                    codes.push(code.to_string());
                }
            }
        }
        assert!(codes.len() > 15, "scan found only {codes:?}");
        let listed: Vec<_> = authoring_contract()
            .diagnostic_hints
            .iter()
            .map(|hint| hint.code)
            .collect();
        for code in &codes {
            assert!(hint_for(code).is_some(), "diagnostic code {code} has no hint");
            assert!(listed.contains(&code.as_str()), "{code} missing from inspect");
        }
    }

    #[test]
    fn the_contract_reports_the_limits_preview_enforces() {
        let temp = tempfile::tempdir().unwrap();
        let store = store(&temp);
        let contract = authoring_contract();
        assert_eq!(contract.draft_directory, PLUGIN_DRAFTS_DIR);
        assert_eq!(contract.ui.slots, ["chat.sidebar", "nav.page", "chat.brief"]);
        let dir = write_template(temp.path(), "chat-panel");
        let base: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("ui.json")).unwrap()).unwrap();
        let ui_with = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value = base.clone();
            edit(&mut value);
            fs::write(dir.join("ui.json"), serde_json::to_vec(&value).unwrap()).unwrap();
            preview(&store, &dir).can_enable
        };
        let text = |chars: usize| serde_json::Value::String("x".repeat(chars));
        let max_title = contract.ui.max_title_chars;
        assert!(ui_with(&|v| v["panels"][0]["title"] = text(max_title)));
        assert!(!ui_with(&|v| v["panels"][0]["title"] = text(max_title + 1)));
        let max_text = contract.ui.max_text_chars;
        assert!(ui_with(&|v| v["panels"][0]["widgets"][0]["text"] = text(max_text)));
        assert!(!ui_with(
            &|v| v["panels"][0]["widgets"][0]["text"] = text(max_text + 1)
        ));
        let panel = base["panels"][0].clone();
        let panels = |count: usize| {
            (0..count)
                .map(|index| {
                    let mut panel = panel.clone();
                    panel["id"] = format!("panel-{index}").into();
                    panel
                })
                .collect::<Vec<_>>()
        };
        let max_panels = contract.ui.max_panels;
        assert!(ui_with(&|v| v["panels"] = panels(max_panels).into()));
        assert!(!ui_with(&|v| v["panels"] = panels(max_panels + 1).into()));
        let widgets = |count: usize| {
            (0..count)
                .map(|index| {
                    serde_json::json!({"id": format!("w{index}"), "type": "notes", "title": "Notes"})
                })
                .collect::<Vec<_>>()
        };
        let max_widgets = contract.ui.max_widgets_per_panel;
        assert!(ui_with(
            &|v| v["panels"][0]["widgets"] = widgets(max_widgets).into()
        ));
        assert!(!ui_with(
            &|v| v["panels"][0]["widgets"] = widgets(max_widgets + 1).into()
        ));
        // Every widget type the contract lists is accepted as its example,
        // which carries exactly the listed fields.
        assert_eq!(contract.ui.widgets.len(), 13);
        for rule in &contract.ui.widgets {
            let widget = rule.example.clone();
            let mut keys: Vec<&str> = widget
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            let mut fields = rule.fields.to_vec();
            keys.sort_unstable();
            fields.sort_unstable();
            assert_eq!(keys, fields, "{}", rule.kind);
            let parsed: ui::UiWidget = serde_json::from_value(widget.clone())
                .unwrap_or_else(|e| panic!("{widget}: {e}"));
            assert_eq!(parsed.type_name(), rule.kind);
            assert_eq!(parsed.data_shape(), rule.value, "{}", rule.kind);
            assert!(!rule.filled_by.is_empty(), "{}", rule.kind);
            // Free-form data is for a panel with its own page (the page-panel
            // template); a panel the host draws cannot show it.
            assert_eq!(
                ui_with(&|v| v["panels"][0]["widgets"] = serde_json::json!([widget.clone()])),
                rule.kind != "json",
                "{}",
                rule.kind
            );
        }
        for scope in contract.ui.scopes {
            assert!(ui_with(&|v| v["panels"][0]["scope"] = (*scope).into()));
        }
        assert!(!ui_with(&|v| v["panels"][0]["scope"] = "user".into()));
        // A plugin skill may not reuse a built-in name, including this one.
        assert!(contract
            .skills
            .built_in
            .contains(&"somniq-plugin-development"));
        assert_eq!(contract.skills.built_in.len(), crate::BUNDLED_SKILLS.len());
        assert_eq!(contract.dsh.rows[0].name, dsh::SKILL_FILESYSTEM);
        assert_eq!(contract.dsh.rows[1].config_keys, dsh::MCP_CONFIG_KEYS);
    }

    #[test]
    fn a_navigation_page_is_a_project_panel_with_a_host_icon() {
        let temp = tempfile::tempdir().unwrap();
        let store = store(&temp);
        let dir = write_template(temp.path(), "data-panel");
        let read = || -> serde_json::Value {
            serde_json::from_str(&fs::read_to_string(dir.join("ui.json")).unwrap()).unwrap()
        };
        let pointers = |ui: &serde_json::Value| -> Vec<String> {
            fs::write(dir.join("ui.json"), serde_json::to_vec(ui).unwrap()).unwrap();
            let preview = preview(&store, &dir);
            assert_eq!(preview.can_enable, preview.diagnostics.is_empty());
            preview.diagnostics.iter().filter_map(|d| d.path.clone()).collect()
        };

        let mut ui = read();
        ui["panels"][0]["slot"] = "nav.page".into();
        ui["panels"][0]["icon"] = "barChart".into();
        assert!(pointers(&ui).is_empty());
        let panel = &preview(&store, &dir).capabilities.ui_panels[0];
        assert_eq!((panel.slot.as_str(), panel.icon.as_deref()), ("nav.page", Some("barChart")));

        // An icon is a name the host draws, never a file from the package.
        ui["panels"][0]["icon"] = "./icon.svg".into();
        assert_eq!(pointers(&ui), ["/panels/0/icon"]);
        ui["panels"][0]["icon"] = "barChart".into();

        // Or the panel's own outline: path data the host strokes, never markup.
        let object = ui["panels"][0].as_object_mut().unwrap();
        object.remove("icon");
        object.insert("iconPath".into(), "M8 14V7.5M4.5 14h7".into());
        assert!(pointers(&ui).is_empty());
        let panel = &preview(&store, &dir).capabilities.ui_panels[0];
        assert_eq!(panel.icon_path.as_deref(), Some("M8 14V7.5M4.5 14h7"));
        for bad in ["<svg/>", "M0 0\"/><script>", "url(#a)", "L1 1", "M", &format!("M{}", "1 ".repeat(600))] {
            ui["panels"][0]["iconPath"] = bad.into();
            assert_eq!(pointers(&ui), ["/panels/0/iconPath"], "{bad}");
        }
        ui["panels"][0]["iconPath"] = "M1 1h2".into();
        ui["panels"][0]["icon"] = "grid".into();
        assert_eq!(pointers(&ui), ["/panels/0/iconPath"]);
        ui["panels"][0].as_object_mut().unwrap().remove("iconPath");
        ui["panels"][0]["icon"] = "barChart".into();

        // A page belongs to the project, not to whichever chat is open.
        ui["panels"][0]["scope"] = "session".into();
        assert_eq!(pointers(&ui), ["/panels/0/scope"]);
        ui["panels"][0]["scope"] = "project".into();
        let plan = serde_json::json!({"id": "plan", "type": "agent-plan", "title": "Plan"});
        ui["panels"][0]["widgets"].as_array_mut().unwrap().push(plan);
        assert_eq!(pointers(&ui).len(), 1);
        assert!(pointers(&ui)[0].ends_with("/type"));

        // Schema 1 packages keep meaning what they meant.
        let mut old = serde_json::json!({"schemaVersion": 1, "panels": [{
            "id": "p", "slot": "nav.page", "title": "P", "icon": "grid",
            "widgets": [{"id": "n", "type": "notes", "title": "N"}],
        }]});
        assert_eq!(pointers(&old), ["/panels/0/icon", "/panels/0/slot"]);
        old["panels"][0]["iconPath"] = "M1 1h2".into();
        old["panels"][0].as_object_mut().unwrap().remove("icon");
        assert_eq!(pointers(&old), ["/panels/0/iconPath", "/panels/0/slot"]);
        old["panels"][0].as_object_mut().unwrap().remove("iconPath");
        old["panels"][0]["slot"] = "chat.sidebar".into();
        old["panels"][0].as_object_mut().unwrap().remove("icon");
        assert!(pointers(&old).is_empty());
    }

    #[test]
    fn ui_diagnostics_list_every_problem_with_its_file_and_pointer() {
        let temp = tempfile::tempdir().unwrap();
        let store = store(&temp);
        let dir = write_template(temp.path(), "chat-panel");
        let mut ui: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("ui.json")).unwrap()).unwrap();
        ui["panels"][0]["slot"] = "chat.composer".into();
        ui["panels"][0]["widgets"][2]["id"] = "intro".into();
        fs::write(dir.join("ui.json"), serde_json::to_vec(&ui).unwrap()).unwrap();
        let preview = preview(&store, &dir);
        assert!(!preview.can_enable);
        assert!(preview.capabilities.ui_panels.is_empty());
        let found: Vec<_> = preview
            .diagnostics
            .iter()
            .map(|d| (d.code.as_str(), d.file.as_deref(), d.path.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                ("ui", Some("ui.json"), Some("/panels/0/slot")),
                ("ui", Some("ui.json"), Some("/panels/0/widgets/2/id")),
            ]
        );
        assert!(preview.diagnostics[0].message.contains("chat.sidebar"));
        assert!(preview.diagnostics.iter().all(|d| d.hint.is_some()));
    }

    #[test]
    fn patch_and_row_diagnostics_point_at_their_file_and_row() {
        let temp = tempfile::tempdir().unwrap();
        let store = store(&temp);
        let dir = write_template(temp.path(), "skill-pack");
        let row = "- insert:\n    - id: skills\n      name: '@deepseek-ai/dsh-skill-filesystem'\n      config:\n";
        write(
            &dir,
            "cordis.patch.yml",
            &format!("{row}        includeDefaultRoots: !!js true\n"),
        );
        let tagged = preview(&store, &dir);
        assert_eq!(tagged.diagnostics[0].code, "patch");
        assert_eq!(
            tagged.diagnostics[0].file.as_deref(),
            Some("cordis.patch.yml")
        );
        assert!(tagged.diagnostics[0].hint.as_deref().unwrap().contains("!!"));

        write(
            &dir,
            "cordis.patch.yml",
            &format!("{row}        includeDefaultRoots: true\n        customSkillDirs: ['./skills']\n"),
        );
        let preview = preview(&store, &dir);
        let capability = preview
            .diagnostics
            .iter()
            .find(|d| d.code == "capability")
            .unwrap();
        assert_eq!(capability.path.as_deref(), Some("skills"));
        assert!(capability.message.contains("includeDefaultRoots"));
    }

    #[test]
    fn a_package_preview_cannot_read_becomes_a_package_diagnostic() {
        let temp = tempfile::tempdir().unwrap();
        let store = store(&temp);
        let dir = temp.path().join("not-a-package");
        fs::create_dir_all(&dir).unwrap();
        let diagnostic = preview_failure(&store.preview(&dir).unwrap_err());
        assert_eq!(diagnostic.code, "package");
        assert_eq!(diagnostic.file.as_deref(), Some("package.json"));
        assert!(diagnostic.hint.is_some());
        write(&dir, "package.json", r#"{"name":"Bad Name","version":"1.0.0"}"#);
        let diagnostic = preview_failure(&store.preview(&dir).unwrap_err());
        assert!(diagnostic.hint.unwrap().contains("npm name"));
    }
}
