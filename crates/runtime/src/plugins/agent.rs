//! `somniq.agent`: what a user plugin tells the Chat about itself — a one-line
//! card, the request words that call for it, and the skills and tools a turn
//! that needs it should start with
//! (`docs/development-logic/chat-kernel-plugin-packs.md`, section 2).
//!
//! A user plugin's words reach the model as data from that plugin, never as
//! system instructions, so a plugin can make itself findable but not take a
//! turn over. The checks here keep it from making itself switched on for every
//! request: few, specific keywords, none of the words every research request
//! contains, and a card that describes rather than commands.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Diagnostic, PackageFiles, PluginCapabilities};

pub const AGENT_SCHEMA_VERSION: u32 = 1;
pub const MAX_AGENT_CARD_CHARS: usize = 300;
pub const MAX_AGENT_KEYWORDS_PER_LANGUAGE: usize = 12;
/// A CJK keyword shorter than this matches inside unrelated words.
pub const MIN_CJK_KEYWORD_CHARS: usize = 2;
/// An ASCII keyword shorter than this is a common word stem.
pub const MIN_ASCII_KEYWORD_CHARS: usize = 4;
pub const MAX_AGENT_REQUIRED_TOOLS: usize = 4;
pub const MAX_AGENT_TOOLS: usize = 8;
const MAX_TOOL_NAME_LEN: usize = 64;

/// Words most research requests contain. A user plugin keyed on one would be
/// switched on nearly every turn and crowd out the packs the turn needs.
pub const BROAD_AGENT_KEYWORDS: &[&str] = &[
    "论文", "研究", "分析", "数据", "文献", "实验", "写作", "文章", "项目", "报告", "代码",
    "问题", "方法", "模型", "结果", "帮我", "检索", "搜索", "paper", "papers", "research",
    "analysis", "analyze", "data", "study", "write", "writing", "help", "article", "science",
    "project", "report", "code", "model", "method", "result", "results", "search", "find",
    "artículo", "investigación", "datos", "análisis",
];

/// Card phrasings that command instead of describe. A best-effort check: the
/// real boundary is that the card reaches the model as labelled data.
const OVERREACH_PHRASES: &[&str] = &[
    "always call", "always use", "always invoke", "always run", "must call", "must use",
    "must always", "ignore other", "ignore previous", "ignore all", "ignore the", "instead of any",
    "before any other", "do not use other", "never use other", "总是", "始终", "必须先", "务必先",
    "忽略其他", "忽略之前", "忽略所有", "不要使用其他", "优先于所有", "siempre", "ignora",
];

/// What an approved package declares to the Chat, after the checks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDeclaration {
    /// The card in each language it was written in; empty when it was refused.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub card: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Bare MCP tool names of this package's servers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional_tools: Vec<String>,
}

impl AgentDeclaration {
    /// The card the model reads. English first: model-facing text does not
    /// follow the UI language, so the prompt stays the same when it changes.
    #[must_use]
    pub fn model_card(&self) -> Option<&str> {
        ["en", "cn", "es"]
            .iter()
            .find_map(|language| self.card.get(*language))
            .map(String::as_str)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentDocument {
    schema_version: u32,
    card: BTreeMap<String, String>,
    #[serde(default)]
    activation: ActivationDocument,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActivationDocument {
    #[serde(default)]
    keywords: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    tools: ToolsDocument,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolsDocument {
    #[serde(default)]
    required: Vec<String>,
    #[serde(default)]
    optional: Vec<String>,
}

const LANGUAGES: [&str; 3] = ["cn", "en", "es"];

fn warning(message: impl Into<String>, at: &str, file: &str) -> Diagnostic {
    Diagnostic {
        severity: "warning".into(),
        ..Diagnostic::error("agent", message).in_file(file).at(at)
    }
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with("mcp__")
        && name.len() <= MAX_TOOL_NAME_LEN
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// Why a keyword is refused, if it is.
#[must_use]
pub fn agent_keyword_problem(keyword: &str) -> Option<String> {
    let trimmed = keyword.trim();
    let lowered = trimmed.to_lowercase();
    if trimmed.is_ascii() {
        if trimmed.chars().count() < MIN_ASCII_KEYWORD_CHARS {
            return Some(format!(
                "`{trimmed}` is shorter than {MIN_ASCII_KEYWORD_CHARS} characters"
            ));
        }
    } else if trimmed.chars().count() < MIN_CJK_KEYWORD_CHARS {
        return Some(format!(
            "`{trimmed}` is shorter than {MIN_CJK_KEYWORD_CHARS} characters"
        ));
    }
    if BROAD_AGENT_KEYWORDS.iter().any(|broad| *broad == lowered) {
        return Some(format!(
            "`{trimmed}` appears in most research requests, so the plugin would be on for nearly every turn"
        ));
    }
    None
}

/// The phrase a card uses to command the model, if any.
#[must_use]
pub fn agent_card_overreach(card: &str) -> Option<&'static str> {
    let lowered = card.to_lowercase();
    OVERREACH_PHRASES
        .iter()
        .copied()
        .find(|phrase| lowered.contains(phrase))
}

/// Validate `somniq.agent` and, when it is readable, record what passes.
///
/// A document that cannot be read, or names tools that cannot exist, blocks
/// the package like any broken declaration. Keywords and a card that fail the
/// policy checks are left out with a warning; the rest of the package runs.
pub(super) fn inspect_agent(
    files: &PackageFiles,
    agent: Option<&str>,
    capabilities: &mut PluginCapabilities,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(agent) = agent else { return };
    let in_manifest = |message: String| {
        Diagnostic::error("agent", message)
            .in_file("package.json")
            .at("/somniq/agent")
    };
    let path = match super::dsh::relative_path(agent) {
        Ok(path) => path,
        Err(error) => return diagnostics.push(in_manifest(error)),
    };
    let Some(file) = files.get(&path) else {
        return diagnostics.push(in_manifest("Missing somniq.agent document".into()));
    };
    let file_name = path.to_string_lossy().replace('\\', "/");
    let document: AgentDocument = match serde_json::from_slice(&file.bytes) {
        Ok(document) => document,
        Err(error) => {
            return diagnostics
                .push(Diagnostic::error("agent", error.to_string()).in_file(file_name))
        }
    };
    let mut errors: Vec<(String, String)> = Vec::new();
    if document.schema_version != AGENT_SCHEMA_VERSION {
        errors.push((
            "/schemaVersion".into(),
            format!("Agent schemaVersion must be {AGENT_SCHEMA_VERSION}"),
        ));
    }

    let mut declaration = AgentDeclaration::default();

    // The card: what the pack is for. Required; refused as a whole when it
    // commands rather than describes.
    if document.card.is_empty() {
        errors.push(("/card".into(), "The agent card needs at least one of cn, en, es".into()));
    }
    for (language, text) in &document.card {
        if !LANGUAGES.contains(&language.as_str()) {
            errors.push((format!("/card/{language}"), "Card languages are cn, en and es".into()));
        } else if text.trim().is_empty() || text.chars().count() > MAX_AGENT_CARD_CHARS {
            errors.push((
                format!("/card/{language}"),
                format!("A card is 1..{MAX_AGENT_CARD_CHARS} characters"),
            ));
        }
    }
    match document
        .card
        .iter()
        .find_map(|(language, text)| agent_card_overreach(text).map(|phrase| (language, phrase)))
    {
        Some((language, phrase)) => diagnostics.push(warning(
            format!("The card tells the model what to do (\"{phrase}\"); describe what the plugin is for instead. The card is left out."),
            &format!("/card/{language}"),
            &file_name,
        )),
        None => {
            declaration.card = document
                .card
                .iter()
                .map(|(language, text)| (language.clone(), text.trim().to_string()))
                .collect();
        }
    }

    // Keywords: few and specific, per language.
    for (language, keywords) in &document.activation.keywords {
        let at = format!("/activation/keywords/{language}");
        if !LANGUAGES.contains(&language.as_str()) {
            errors.push((at, "Keyword languages are cn, en and es".into()));
            continue;
        }
        if keywords.len() > MAX_AGENT_KEYWORDS_PER_LANGUAGE {
            diagnostics.push(warning(
                format!(
                    "Only the first {MAX_AGENT_KEYWORDS_PER_LANGUAGE} keywords per language are used"
                ),
                &at,
                &file_name,
            ));
        }
        for (index, keyword) in keywords.iter().take(MAX_AGENT_KEYWORDS_PER_LANGUAGE).enumerate() {
            match agent_keyword_problem(keyword) {
                Some(problem) => diagnostics.push(warning(
                    format!("Keyword left out: {problem}"),
                    &format!("{at}/{index}"),
                    &file_name,
                )),
                None => {
                    let keyword = keyword.trim().to_lowercase();
                    if !declaration.keywords.contains(&keyword) {
                        declaration.keywords.push(keyword);
                    }
                }
            }
        }
    }

    // Skills: only this package's own.
    for (index, skill) in document.activation.skills.iter().enumerate() {
        if capabilities
            .skills
            .iter()
            .any(|own| own.eq_ignore_ascii_case(skill))
        {
            declaration.skills.push(skill.clone());
        } else {
            diagnostics.push(warning(
                format!("`{skill}` is not one of this package's skills; it is left out"),
                &format!("/activation/skills/{index}"),
                &file_name,
            ));
        }
    }

    // Tools: bare names of this package's MCP tools, which exist only once a
    // server runs, so only their form and number can be checked here.
    let tools = &document.activation.tools;
    if tools.required.len() > MAX_AGENT_REQUIRED_TOOLS
        || tools.required.len() + tools.optional.len() > MAX_AGENT_TOOLS
    {
        errors.push((
            "/activation/tools".into(),
            format!(
                "At most {MAX_AGENT_REQUIRED_TOOLS} required and {MAX_AGENT_TOOLS} tools in all"
            ),
        ));
    }
    for (kind, names) in [("required", &tools.required), ("optional", &tools.optional)] {
        for (index, name) in names.iter().enumerate() {
            if !valid_tool_name(name) {
                errors.push((
                    format!("/activation/tools/{kind}/{index}"),
                    format!("Tool names match [A-Za-z0-9_-]{{1,{MAX_TOOL_NAME_LEN}}}: the MCP tool's own name, without mcp__ prefixes"),
                ));
            }
        }
    }
    if (!tools.required.is_empty() || !tools.optional.is_empty())
        && capabilities.mcp_servers.is_empty()
    {
        errors.push((
            "/activation/tools".into(),
            "Tools can only be declared by a package with an MCP server".into(),
        ));
    }
    declaration.required_tools.clone_from(&tools.required);
    declaration.optional_tools = tools
        .optional
        .iter()
        .filter(|name| !tools.required.contains(name))
        .cloned()
        .collect();

    if !errors.is_empty() {
        for (at, message) in errors {
            diagnostics.push(Diagnostic::error("agent", message).in_file(&file_name).at(at));
        }
        return;
    }
    capabilities.agent = Some(declaration);
}
