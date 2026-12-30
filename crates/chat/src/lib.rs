use std::collections::{BTreeMap, BTreeSet};
pub mod figures;
pub mod efficiency;
mod table_routing;
mod script_sdk;
mod workspace_routing;
use workspace_routing::workspace_group;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, OnceLock,
};
use std::time::{Duration, Instant};

use api::AuthSource;
use runtime::{
    is_interrupted, scoped_mcp_config_hash, ManagedMcpTool, McpServerManager, PermissionMode,
    PermissionPolicy, PromptBuildError, Session, ToolError, ToolExecution, ToolExecutor,
    ToolInvocation, ToolMedia, ToolOutput, TurnSummary,
};
use serde_json::{Map, Value};

pub const DEFAULT_MODEL: &str = "claude-opus-4-7";
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

const DEFAULT_BROWSER_TOOL_TIMEOUT_SECS: u64 = 120;
const DEFAULT_BROWSER_TOOL_MAX_RUNTIME_SECS: u64 = 600;
const MIN_BROWSER_TOOL_TIMEOUT_SECS: u64 = 30;
const MAX_BROWSER_TOOL_TIMEOUT_SECS: u64 = 1_800;
const BROWSER_WAIT_COMPLETION_GRACE_SECS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct McpToolTimeoutPolicy {
    idle_timeout: Duration,
    hard_timeout: Duration,
}

/// Return the non-renewable maximum runtime shown by desktop heartbeats.
#[must_use]
pub fn mcp_tool_max_runtime(tool_name: &str, input: &str) -> Option<Duration> {
    mcp_tool_timeout_policy(tool_name, input).map(|policy| policy.hard_timeout)
}

fn mcp_tool_timeout_policy(tool_name: &str, input: &str) -> Option<McpToolTimeoutPolicy> {
    let idle_secs = std::env::var("ARIS_BROWSER_TOOL_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_BROWSER_TOOL_TIMEOUT_SECS)
        .clamp(MIN_BROWSER_TOOL_TIMEOUT_SECS, MAX_BROWSER_TOOL_TIMEOUT_SECS);
    let hard_secs = std::env::var("ARIS_BROWSER_TOOL_MAX_RUNTIME_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_BROWSER_TOOL_MAX_RUNTIME_SECS)
        .clamp(MIN_BROWSER_TOOL_TIMEOUT_SECS, MAX_BROWSER_TOOL_TIMEOUT_SECS);
    mcp_tool_timeout_policy_with_defaults(tool_name, input, idle_secs, hard_secs)
}

#[cfg(test)]
fn mcp_tool_timeout_with_default(
    tool_name: &str,
    input: &str,
    default_secs: u64,
) -> Option<Duration> {
    mcp_tool_timeout_policy_with_defaults(
        tool_name,
        input,
        default_secs,
        DEFAULT_BROWSER_TOOL_MAX_RUNTIME_SECS,
    )
    .map(|policy| policy.idle_timeout)
}

fn mcp_tool_timeout_policy_with_defaults(
    tool_name: &str,
    input: &str,
    default_idle_secs: u64,
    default_hard_secs: u64,
) -> Option<McpToolTimeoutPolicy> {
    let mut segments = tool_name.split("__");
    let is_browser_tool = segments.next() == Some("mcp")
        && segments.next().is_some()
        && segments
            .next()
            .is_some_and(|raw_name| raw_name.starts_with("browser_"));
    if !is_browser_tool {
        return None;
    }

    let mut idle_secs =
        default_idle_secs.clamp(MIN_BROWSER_TOOL_TIMEOUT_SECS, MAX_BROWSER_TOOL_TIMEOUT_SECS);
    let mut hard_secs = default_hard_secs
        .clamp(MIN_BROWSER_TOOL_TIMEOUT_SECS, MAX_BROWSER_TOOL_TIMEOUT_SECS)
        .max(idle_secs);
    if tool_name.ends_with("__browser_wait_for") {
        let explicit_wait_secs = serde_json::from_str::<Value>(input)
            .ok()
            .and_then(|value| value.get("time").and_then(Value::as_f64))
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map(|seconds| seconds.ceil() as u64);
        if let Some(wait_secs) = explicit_wait_secs {
            idle_secs = idle_secs.max(
                wait_secs
                    .saturating_add(BROWSER_WAIT_COMPLETION_GRACE_SECS)
                    .min(MAX_BROWSER_TOOL_TIMEOUT_SECS),
            );
            hard_secs = hard_secs.max(idle_secs);
        }
    }
    Some(McpToolTimeoutPolicy {
        idle_timeout: Duration::from_secs(idle_secs),
        hard_timeout: Duration::from_secs(hard_secs),
    })
}

#[derive(Debug, Clone)]
pub struct CommonSystemPromptOptions {
    pub workspace: PathBuf,
    pub current_date: String,
    pub os_name: String,
    pub os_version: String,
    pub model_id: Option<String>,
    pub product_surface: String,
    pub language: String,
    pub include_language_preference: bool,
    pub extra_sections: Vec<String>,
}

impl CommonSystemPromptOptions {
    #[must_use]
    pub fn new(workspace: PathBuf, model_id: Option<String>) -> Self {
        Self {
            workspace,
            current_date: runtime::today_iso(),
            os_name: std::env::consts::OS.to_string(),
            os_version: "unknown".to_string(),
            model_id,
            product_surface: "research automation runtime".to_string(),
            language: std::env::var("ARIS_LANGUAGE").unwrap_or_else(|_| "cn".to_string()),
            include_language_preference: true,
            extra_sections: Vec::new(),
        }
    }
}

pub fn build_common_system_prompt(
    options: CommonSystemPromptOptions,
) -> Result<Vec<String>, PromptBuildError> {
    let mut prompt = runtime::load_system_prompt(
        options.workspace,
        options.current_date,
        options.os_name,
        options.os_version,
        options.model_id.as_deref(),
    )?;
    prompt.push(model_identity_section(
        options.model_id.as_deref(),
        &options.product_surface,
    ));
    if options.include_language_preference {
        prompt.push(language_preference_section(&options.language));
    }
    prompt.push(llm_review_override_section());
    prompt.extend(options.extra_sections);
    Ok(prompt)
}

#[must_use]
fn model_identity_section(model_id: Option<&str>, product_surface: &str) -> String {
    let model_name = model_id.unwrap_or("unknown");
    let friendly_name = friendly_model_name(model_name);
    let developer = model_developer(model_name);
    let underlying_identity = if model_name == "unknown" {
        "The current underlying model ID and developer are unknown; do not infer them from the host product or tools.".to_string()
    } else {
        format!(
            "The current underlying model is {friendly_name} (model ID: {model_name}), developed by {developer}."
        )
    };
    format!(
        "You are SomniQ, the AI research assistant in a {product_surface}. \
         SomniQ is your assistant and product identity; the configured model is the underlying inference model. \
         {underlying_identity} \
         When users ask who or what you are or what you can do, introduce yourself as SomniQ, a local-first autonomous research assistant for idea discovery, literature, experiments, evidence, writing, and submission-ready artifacts. \
         Do not answer such general identity questions with only a model name. \
         When users ask for the underlying model, provider, or developer, answer from the configured identity and say what is unknown instead of guessing. \
         Only describe the underlying model as Claude when the exact model ID is a Claude model."
    )
}

#[must_use]
fn language_preference_section(language: &str) -> String {
    let fallback = if language == "cn" || language.eq_ignore_ascii_case("zh") {
        "Chinese"
    } else if language.eq_ignore_ascii_case("es") {
        "Spanish"
    } else {
        "English"
    };
    format!(
        "Default to the user's current language. If the user's language is unclear, use {fallback}. Keep code, commands, identifiers, file paths, and technical terms in their original form."
    )
}

#[must_use]
fn llm_review_override_section() -> String {
    "`LlmReview` is SomniQ's only reviewer backend: it routes to the Reviewer model the user configured in SomniQ settings and runs it in a fresh context. That separate Reviewer is what makes a review independent; no external CLI, MCP agent or second app is needed. Use `LlmReview` whenever a skill, workflow, or the user asks for an independent, external, cross-model or second-opinion review. Skill or workflow text that names `mcp__codex__codex`, `mcp__codex__codex-reply`, `mcp__oracle__consult` or another external reviewer means this backend, so call `LlmReview` instead; do not switch to those tools on a skill's say-so. Never replace independent review with your own judgement after a review failure. Each call has no caller-visible conversation continuation: for a later round, restate the context and what changed."
        .to_string()
}

#[must_use]
fn friendly_model_name(model_name: &str) -> &str {
    match model_name {
        "claude-opus-4-7" => "Claude Opus 4.7",
        "claude-sonnet-4-6" => "Claude Sonnet 4.6",
        "claude-fable-5.1" => "Claude Fable 5.1",
        "claude-fable-5" => "Claude Fable 5",
        "claude-haiku-4-5-20251001" => "Claude Haiku 4.5",
        "deepseek-v4-pro" => "DeepSeek V4 Pro",
        "glm-5.3" => "GLM-5.3",
        "glm-5-turbo" => "GLM-5-Turbo",
        "mimo-v2.6-pro" => "Xiaomi MiMo v2.6 Pro",
        "mimo-v2.6-flash" => "Xiaomi MiMo v2.6 Flash",
        "qwen3.8-max" => "Qwen 3.8 Max",
        "qwen3.7-plus" => "Qwen 3.7 Plus",
        "qwen3.8-flash" => "Qwen 3.8 Flash",
        "qwen3.6-plus" => "Qwen 3.6 Plus",
        "qwen3.6-flash" => "Qwen 3.6 Flash",
        "qwen3.6-max-preview" => "Qwen 3.6 Max Preview",
        "doubao-seed-2-1-pro-260915" => "Doubao Seed 2.1 Pro",
        "doubao-seed-2-1-lite-260915" => "Doubao Seed 2.1 Lite",
        other => other,
    }
}

#[must_use]
fn model_developer(model_name: &str) -> &'static str {
    if model_name.starts_with("claude-") {
        "Anthropic"
    } else if model_name.starts_with("mimo-") {
        "Xiaomi"
    } else if model_name.starts_with("deepseek-") {
        "DeepSeek"
    } else if model_name.starts_with("qwen-") || model_name.starts_with("qwen3.") {
        "Alibaba"
    } else if model_name.starts_with("doubao-") {
        "ByteDance"
    } else if model_name.starts_with("gpt-")
        || model_name.starts_with("o1")
        || model_name.starts_with("o3")
        || model_name.starts_with("o4")
    {
        "OpenAI"
    } else if model_name.starts_with("gemini-") {
        "Google"
    } else if model_name.starts_with("GLM") || model_name.starts_with("glm") {
        "Zhipu"
    } else if model_name.starts_with("MiniMax") || model_name.starts_with("minimax") {
        "MiniMax"
    } else if model_name.starts_with("kimi-") || model_name.starts_with("moonshot-") {
        "Moonshot"
    } else {
        "unknown provider"
    }
}

#[must_use]
fn max_tokens_for_model(model: &str) -> u32 {
    if model.contains("sonnet") || model.contains("opus") || model.contains("fable") {
        // Anthropic documents a 128k maximum completion for its current
        // 1M-context Sonnet, Opus, and Fable models.
        128_000
    } else if model.contains("gpt") || model.contains("o3") || model.contains("o4") {
        16_384
    } else {
        64_000
    }
}

/// Model generations whose vendor documents a ~1M-token window even though
/// the rest of their family is smaller. Shared by the budget and the advertised
/// window below so the two cannot drift apart. Matched on a lowercased name.
///
/// Verified against vendor docs on 2026-11-19:
/// - Gemini and DeepSeek V4/V4.1 (`deepseek-v4*`, plus `deepseek-flash`, the
///   current DeepSeek API id for V4.1 Flash): 1M.
/// - GLM-5.2 and GLM-5.3 (including 5.3 Flash/FlashX): 1M context, 128K
///   output. GLM-5, GLM-5.1, GLM-5-Turbo and the 4.x line remain 200K.
/// - Qwen 3.6 Plus/Flash and the 3.7/3.8 lines (the managed gateway serves
///   `qwen3.8-flash`): 1M. `qwen3.6-max-preview` and older Qwen stay ~256K.
/// - Xiaomi MiMo V2 Pro, V2.5 and V2.6: 1M.
/// - Doubao Seed 2.1 Pro (the `260915` snapshot), 2.1 Lite and Seed Evolving:
///   1024K. Earlier Seed snapshots, including 2.1 Pro `260628`, are 256K.
fn has_documented_million_token_window(m: &str) -> bool {
    m.contains("gemini")
        || m.contains("deepseek-v4")
        || m.contains("deepseek-flash")
        || m.contains("glm-5.2")
        || m.contains("glm-5.3")
        || m.contains("qwen3.6-plus")
        || m.contains("qwen3.6-flash")
        || m.contains("qwen3.7")
        || m.contains("qwen3.8")
        || m.contains("mimo-v2-pro")
        || m.contains("mimo-v2.5")
        || m.contains("mimo-v2.6")
        || m.contains("doubao-seed-2-1-pro-260915")
        || m.contains("doubao-seed-2-1-lite")
        || m.contains("doubao-seed-evolving")
}

pub const GPT_COMPACTION_DEFAULT_K: usize = 350;
pub const GPT_COMPACTION_MIN_K: usize = 100;

fn uses_gpt_400k_window(m: &str) -> bool {
    m.contains("gpt-5") || m.contains("gpt-6") || m.contains("gpt-4.1")
}

/// The desktop preference can lower the gateway budget for this family only.
/// Keep the model default for absent, stale or malformed preferences.
pub fn configured_compaction_budget(model: &str, gpt_k: Option<usize>) -> usize {
    let default = context_compaction_threshold_for_model(model);
    if uses_gpt_400k_window(&model.to_ascii_lowercase()) {
        if let Some(k) = gpt_k.filter(|k| (GPT_COMPACTION_MIN_K..=GPT_COMPACTION_DEFAULT_K).contains(k)) {
            return default.min(k * 1_000);
        }
    }
    default
}

/// Token budget at which the conversation should start compacting, per model
/// family. This must sit comfortably below the model's *guaranteed* usable
/// context window, leaving headroom for the system prompt + tool schemas
/// (which `estimate_session_tokens` does not count) and for output.
///
/// The previous flat ~100k starved large-window models: MiniMax and Gemini
/// expose ~1M-token windows, so compacting at 100k discarded ~90% of usable
/// context. Budgets are intentionally explicit per family (like
/// `max_tokens_for_model`) so the safety margin is easy to reason about.
#[must_use]
pub fn context_compaction_threshold_for_model(model: &str) -> usize {
    let m = model.to_ascii_lowercase();
    if m.contains("minimax-m3") || m.contains("minimax_m3") {
        // MiniMax M3 exposes a 1M-token context window. Keep a generous
        // 200k reserve for the system prompt, tool schemas, reasoning, and
        // output while allowing long-running research sessions to stay live.
        return 800_000;
    }
    if m.contains("minimax-m2") || m.contains("minimax_m2") {
        // MiniMax M2.x API routes expose a much smaller ~204.8k window.
        return 160_000;
    }
    if m.contains("minimax") {
        // Keep long research sessions intact while compacting before repeated
        // tool diagnostics turn a repair loop into multi-minute model calls.
        return 320_000;
    }
    if has_documented_million_token_window(&m) {
        // ~1M window → compact near the top, reserving ~150k for prompt+output.
        850_000
    } else if uses_gpt_400k_window(&m) {
        // Measured against the new-api gateway with gpt-5.6-luna (needle test,
        // 2026-07-25): 329,863 and 358,708 prompt tokens are accepted with the
        // needle at the head of the conversation still recalled verbatim, while
        // ~395k and ~450k are rejected — consistent with a 400k total window
        // shared by input, reasoning, and output. The wall is on tokens, not
        // request bytes: the 450k rejection carried a *smaller* body (1.34 MB)
        // than the 330k request that passed (1.4 MB). Budget sits below the
        // measured pass point, leaving room for `max_tokens_for_model` (16,384),
        // reasoning tokens, and the ~4.4k prefix this route injects per request.
        //
        // OpenAI's own API documents 1.05M for gpt-5.4+ and the gpt-6 line
        // (checked 2026-11-19). The budget deliberately stays at the gateway
        // figure: the model name alone cannot tell the two routes apart, a
        // budget above the gateway's wall turns every long session into a
        // rejected request, and above 272k input the official route bills the
        // whole request at a surcharge.
        GPT_COMPACTION_DEFAULT_K * 1_000
    } else if m.contains("kimi-k3") {
        // Kimi K3 exposes a 1M-token window. Reserve sufficient room for the
        // system prompt, tool schemas, and a long completion.
        850_000
    } else if m.contains("kimi")
        || m.contains("moonshot")
        || m.contains("qwen")
        || m.contains("mimo")
        || m.contains("doubao-seed")
    {
        // ~256k window (non-K3 Kimi/Moonshot, pre-3.6 Qwen and Qwen Max
        // Preview, MiMo V2 Omni, older Doubao Seed snapshots). The 1M
        // generations are matched above.
        200_000
    } else if m.contains("deepseek") {
        // ~64k window — small, so the fixed prompt/output reserve bites harder.
        40_000
    } else if m.contains("claude-sonnet") || m.contains("claude-opus") || m.contains("claude-fable")
    {
        // Sonnet 4.6, Opus 4.6+ and Fable 5 have a 1M context window by
        // default. Preserve room for the 128k maximum completion, system
        // prompt and tools while avoiding prematurely discarding research
        // continuity.
        850_000
    } else if m.contains("claude") || m.contains("glm") {
        // Older Claude and GLM (GLM-5, 5.1, 5-Turbo, 4.x) have a ~200k
        // context floor. Keep a stable reserve for prompt and output.
        160_000
    } else if m.contains("gpt-4o") || m.contains("gpt-4-turbo") {
        // 128k total window. The generic GPT budget below (160k) sat above
        // it, so these models hit the provider's limit before compacting.
        100_000
    } else if m.contains("gpt") || m.contains("o1") || m.contains("o3") || m.contains("o4") {
        // o-series ~200k.
        160_000
    } else {
        100_000
    }
}

/// The nominal context window advertised for a model family, used only for
/// gauge/telemetry display and the context-warning payload — never for gating
/// (compaction and warning thresholds run off
/// [`context_compaction_threshold_for_model`]). Kept next to the budget, in the
/// same family order and matching semantics (`contains` on a lowercased name),
/// so the advertised window and the budget share one source of truth; a unit
/// test asserts `budget <= window` for every family so an inversion like the
/// former qwen/glm "budget above window" cannot reappear. Callers that need a
/// `u64` (e.g. the desktop engine) wrap this rather than maintaining a second
/// table.
#[must_use]
pub fn context_window_for_model(model: &str) -> usize {
    let m = model.to_ascii_lowercase();
    if m.contains("minimax-m3") || m.contains("minimax_m3") {
        // MiniMax M3 supports a 1M-token context window.
        1_000_000
    } else if m.contains("minimax-m2") || m.contains("minimax_m2") {
        // MiniMax M2.x hosted API context window.
        204_800
    } else if m.contains("minimax") || has_documented_million_token_window(&m) {
        // ~1M window.
        1_000_000
    } else if uses_gpt_400k_window(&m) {
        // 400k total window, measured (see the budget above) rather than
        // assumed from the proxy route.
        400_000
    } else if m.contains("kimi-k3") {
        // Kimi K3 exposes a 1M-token window.
        1_000_000
    } else if m.contains("kimi")
        || m.contains("moonshot")
        || m.contains("qwen")
        || m.contains("mimo")
        || m.contains("doubao-seed")
    {
        // ~256k window (non-K3 Kimi/Moonshot, pre-3.6 Qwen and Qwen Max
        // Preview, MiMo V2 Omni, older Doubao Seed snapshots).
        256_000
    } else if m.contains("deepseek") {
        // ~64k window.
        64_000
    } else if m.contains("claude") {
        // Sonnet, Opus and Fable use the Claude Code 1M-context route; Haiku
        // retains its guaranteed 200k context window.
        if m.contains("opus") || m.contains("sonnet") || m.contains("fable") {
            1_000_000
        } else {
            200_000
        }
    } else if m.contains("glm") {
        // GLM-5, 5.1, 5-Turbo and 4.x are ~200k; GLM-5.2/5.3 are matched as
        // 1M above.
        200_000
    } else if m.contains("gpt-4o") || m.contains("gpt-4-turbo") {
        128_000
    } else if m.contains("gpt") || m.contains("o1") || m.contains("o3") || m.contains("o4") {
        // o-series ~200k.
        200_000
    } else {
        128_000
    }
}

#[derive(Debug, Clone)]
pub struct ChatToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub required_permission: PermissionMode,
}

/// Schema slots sent with the first provider request of a turn.
pub const MAX_ROUTED_TOOLS: usize = 20;

/// Live schema cap. Leave room above the cold plan for one explicit
/// ToolSearch expansion before the runtime needs to evict optional tools.
pub const MAX_ACTIVE_TOOLS: usize = 24;

/// Always visible, never evicted: without `ToolSearch` the model cannot recover
/// anything, and the read/search set is what every task starts from.
///
/// The edit pair is pinned for the same reason `bash` is. `bash`'s own
/// description tells the model to change files with `edit_file`/`multi_edit`
/// and not with heredocs or in-place `sed`, so a core set that ships the shell
/// without the editors states a rule the model cannot follow: every edit then
/// has to be smuggled through `bash`, which is both more turns and a worse
/// failure mode (a broken heredoc corrupts the file instead of failing the
/// call). Creating files stays intent-routed — `write_file` is needed far less
/// often than the editors, and the slots are better spent rotating.
///
/// `Skill` is pinned because the system prompt's skill list says a matching
/// skill MUST be invoked before doing the work. Deferring the one tool that
/// obeys that rule cost every skill-driven turn a ToolSearch round trip, or
/// tempted the model to imitate the skill's checklist instead.
const PINNED_CORE_TOOLS: &[&str] = &[
    "ToolSearch",
    "read_file",
    "read_files",
    "glob_search",
    "grep_search",
    "bash",
    "edit_file",
    "multi_edit",
    "Skill",
];

/// The shell the system prompt tells the model to prefer on this platform. On
/// Windows the environment section says to use `PowerShell` and that `bash`
/// needs a POSIX shell that may be missing, so shipping `bash` alone stated a
/// rule the model could only follow after a ToolSearch. `bash` stays pinned
/// too: Git Bash is common there and many skills are written for it.
fn platform_shell_tools() -> &'static [&'static str] {
    if cfg!(windows) {
        &["PowerShell"]
    } else {
        &[]
    }
}

/// Visible from the first request but evictable once the turn's real shape is
/// known.
const SECONDARY_CORE_TOOLS: &[&str] = &["AskUserQuestion", "session_search", "memory", "TodoWrite"];

/// Collaboration tools that must travel together whenever sub-agent spawning is
/// active. Shipping `spawn_agent` without `followup_task`/`wait_agent`/`list_agents`
/// forces an extra mid-turn `ToolSearch` (invalidating the prompt prefix cache)
/// as soon as the 4-agent cap is reached or a child finishes.
const COLLABORATION_COMPANION_TOOLS: &[&str] = &["followup_task", "wait_agent", "list_agents"];

/// Internal user-role prompts injected by the runtime rather than typed by the
/// user. Skipping them keeps recent-turn counting aligned with actual user
/// exchanges when deriving carry-forward tools from a persisted session.
const INTERNAL_TURN_PREFIXES: &[&str] = &[
    "This session is being continued from a previous conversation",
    "Continue the unfinished task from the exact point where the previous response stopped",
    "Your latest assistant message is empty",
    "Your previous response contained no visible text",
    "This message is a direct compaction task, not part of the conversation.",
    "Runtime delivery checkpoint reached.",
    "[Inter-agent message from ",
];

fn is_internal_session_user_message(message: &runtime::ConversationMessage) -> bool {
    if message.role != runtime::MessageRole::User {
        return false;
    }
    message.blocks.iter().any(|block| match block {
        runtime::ContentBlock::Text { text } => {
            let trimmed = text.trim_start();
            INTERNAL_TURN_PREFIXES
                .iter()
                .any(|prefix| trimmed.starts_with(prefix))
        }
        _ => false,
    })
}

/// Derive recently used tool names directly from persisted session messages.
///
/// Desktop's in-memory carry-forward map is cleared on restart and after idle
/// gaps, which used to reset active tools back to the bare core set mid-task.
/// Scanning the last `max_recent_turns` real user turns recovers the MCP and
/// collaboration tools the conversation was actively using without duplicating
/// state across Desktop surfaces.
#[must_use]
pub fn derive_session_tool_carry_forward(
    session: &Session,
    max_recent_turns: usize,
) -> BTreeSet<String> {
    if max_recent_turns == 0 {
        return BTreeSet::new();
    }
    let mut derived = BTreeSet::new();
    let mut user_turns_seen = 0usize;
    for message in session.messages.iter().rev() {
        if message.role == runtime::MessageRole::Assistant {
            for block in &message.blocks {
                if let runtime::ContentBlock::ToolUse { name, .. } = block {
                    if name != "ToolSearch" {
                        derived.insert(name.clone());
                    }
                }
            }
        } else if message.role == runtime::MessageRole::User
            && !is_internal_session_user_message(message)
        {
            user_turns_seen += 1;
            if user_turns_seen >= max_recent_turns {
                break;
            }
        }
    }
    derived
}

/// Skills the last `max_recent_turns` real user turns invoked. A pack whose
/// skill was in use stays switched on, so a follow-up ("the lines are too
/// busy") still sees the skills it was working with.
#[must_use]
pub fn derive_session_skill_carry_forward(
    session: &Session,
    max_recent_turns: usize,
) -> BTreeSet<String> {
    let mut derived = BTreeSet::new();
    if max_recent_turns == 0 {
        return derived;
    }
    let mut user_turns_seen = 0usize;
    for message in session.messages.iter().rev() {
        if message.role == runtime::MessageRole::Assistant {
            for block in &message.blocks {
                if let runtime::ContentBlock::ToolUse { name, input, .. } = block {
                    if name != "Skill" {
                        continue;
                    }
                    if let Some(skill) = serde_json::from_str::<Value>(input)
                        .ok()
                        .and_then(|input| input.get("skill").and_then(Value::as_str).map(str::to_string))
                    {
                        derived.insert(skill.trim_start_matches('/').to_string());
                    }
                }
            }
        } else if message.role == runtime::MessageRole::User
            && !is_internal_session_user_message(message)
        {
            user_turns_seen += 1;
            if user_turns_seen >= max_recent_turns {
                break;
            }
        }
    }
    derived
}

/// Upper bound on pins, so the LRU always keeps rotating slots for whatever the
/// turn turns out to need.
const MAX_PINNED_TOOLS: usize = MAX_ACTIVE_TOOLS - 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolRoutingMode {
    Off,
    Shadow,
    Active,
}

impl ToolRoutingMode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Shadow => "shadow",
            Self::Active => "active",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRoutingPlan {
    pub mode: ToolRoutingMode,
    pub profile: String,
    pub catalog_names: BTreeSet<String>,
    pub active_names: BTreeSet<String>,
    /// Initial visibility requested by this turn, independent of the LRU pin cap.
    /// Includes admitted candidates for intents with no required tools.
    pub intent_names: BTreeSet<String>,
    /// Subset of `active_names` the runtime's bounded LRU may never evict.
    pub pinned_names: BTreeSet<String>,
    pub deferred_names: BTreeSet<String>,
    pub reasons: Vec<String>,
    /// Packs switched on for this turn, strongest source first.
    pub packs: Vec<ActivePack>,
}

impl ToolRoutingPlan {
    /// The routing decision as the conversation runtime consumes it.
    #[must_use]
    pub fn runtime_routing(&self) -> runtime::DynamicToolRouting {
        runtime::DynamicToolRouting {
            catalog: self.catalog_names.clone(),
            active: self.active_names.clone(),
            pinned: self.pinned_names.clone(),
            max_active: MAX_ACTIVE_TOOLS,
        }
    }
}

/// One intent's tool bundle. `required` is what the intent cannot be executed
/// without and is allocated before any group's `optional` extras, so a prompt
/// that triggers several intents does not let the first one exhaust the budget.
struct ToolGroup {
    profile: String,
    reason: String,
    required: Vec<String>,
    optional: Vec<String>,
}

/// How a pack came to be switched on for a turn, strongest first. This order
/// is also the order packs claim slots in, and what yields when more packs
/// match than [`MAX_ACTIVE_PACKS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PackSource {
    /// The request names one of its tools or skills.
    Named,
    /// The request contains one of its keywords.
    Keyword,
    /// A recent turn used one of its tools or skills. Such a pack brings no
    /// new tools: what it used is carried already, and adding more would
    /// re-cut the cached tool array.
    Carried,
}

impl PackSource {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Named => "named",
            Self::Keyword => "keyword",
            Self::Carried => "carried",
        }
    }
}

/// A pack switched on for this turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivePack {
    pub id: String,
    pub origin: runtime::plugins::PackOrigin,
    pub source: PackSource,
}

/// At most this many packs are switched on per turn
/// (`docs/development-logic/chat-kernel-plugin-packs.md`, D6). Each brings
/// tools and descriptions; a request matching more is rare and the weakest
/// signal yields.
pub const MAX_ACTIVE_PACKS: usize = 3;

/// Resolve the rollout mode once per process. Dynamic routing is enabled by
/// default for ordinary desktop chat; operators can use `shadow` to audit the
/// proposed subset without changing requests, or `off` for immediate rollback.
#[must_use]
pub fn dynamic_tool_routing_mode() -> ToolRoutingMode {
    static MODE: OnceLock<ToolRoutingMode> = OnceLock::new();
    *MODE.get_or_init(|| {
        match std::env::var("ARIS_DYNAMIC_TOOL_ROUTING")
            .unwrap_or_else(|_| "on".to_string())
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "off" | "0" | "false" => ToolRoutingMode::Off,
            "shadow" | "audit" => ToolRoutingMode::Shadow,
            _ => ToolRoutingMode::Active,
        }
    })
}

/// Choose a conservative initial model-visible subset. This is only a schema
/// projection: every name still remains in the executable permission catalog,
/// and a targeted ToolSearch can add missing schemas on the next model request.
///
/// Equivalent to [`route_chat_tools_with_carry_forward`] for a session's first
/// turn. Later turns should pass what the previous turn ended up using.
#[must_use]
pub fn route_chat_tools(
    user_text: &str,
    tool_specs: &[ChatToolSpec],
    mode: ToolRoutingMode,
) -> ToolRoutingPlan {
    route_chat_tools_with_carry_forward(user_text, tool_specs, mode, &BTreeSet::new())
}

/// Route this turn's tools, starting from the names the session has already
/// paid to publish.
///
/// `carry_forward` is the previous turn's active set plus anything it executed
/// while deferred. Honouring it is what keeps the tool array — and therefore
/// the provider's prompt prefix cache — stable across a conversation. Planning
/// each turn from its prompt text alone looks harmless but silently re-cuts the
/// array every turn: one measured session dropped four tools the previous turn
/// had used and admitted two it never called, and paid a full re-cache for the
/// privilege.
///
/// Carry-forward is a floor on visibility, never a ceiling on the budget: it is
/// applied before intent extras so that a turn which needs new tools can still
/// get them, and the whole set stays under `MAX_ROUTED_TOOLS`.
#[must_use]
pub fn route_chat_tools_with_carry_forward(
    user_text: &str,
    tool_specs: &[ChatToolSpec],
    mode: ToolRoutingMode,
    carry_forward: &BTreeSet<String>,
) -> ToolRoutingPlan {
    route_chat_tools_with_packs(
        user_text,
        tool_specs,
        mode,
        carry_forward,
        &runtime::plugins::official_agent_packs(),
        &BTreeSet::new(),
    )
}

/// Route this turn's tools and decide which connected packs it switches on.
///
/// `packs` are the packs connected to this project, official first; the
/// Chat knows them only through these declarations. `carried_skills` are the
/// skills recent turns invoked. A pack switched on brings its tools as one
/// more intent group, after the Chat's own.
#[must_use]
pub fn route_chat_tools_with_packs(
    user_text: &str,
    tool_specs: &[ChatToolSpec],
    mode: ToolRoutingMode,
    carry_forward: &BTreeSet<String>,
    packs: &[runtime::plugins::AgentPack],
    carried_skills: &BTreeSet<String>,
) -> ToolRoutingPlan {
    let catalog_names = tool_specs
        .iter()
        .map(|spec| spec.name.clone())
        .collect::<BTreeSet<_>>();
    let lowered = routing_text(&user_text.to_lowercase());
    let (pack_groups, active_packs) =
        pack_tool_groups(&lowered, &catalog_names, packs, carry_forward, carried_skills);
    if mode == ToolRoutingMode::Off
        || catalog_names.len() <= MAX_ROUTED_TOOLS
        || !catalog_names.contains("ToolSearch")
    {
        let (profile, reason) = if mode == ToolRoutingMode::Off {
            ("off", "routing disabled")
        } else if !catalog_names.contains("ToolSearch") {
            (
                "fallback-no-tool-search",
                "safe fallback without ToolSearch",
            )
        } else {
            ("small-catalog", "full catalog retained")
        };
        return ToolRoutingPlan {
            mode,
            profile: profile.to_string(),
            catalog_names: catalog_names.clone(),
            active_names: catalog_names.clone(),
            intent_names: catalog_names.clone(),
            // Nothing was routed away, so nothing may be evicted either.
            pinned_names: catalog_names,
            deferred_names: BTreeSet::new(),
            reasons: vec![reason.to_string()],
            packs: active_packs,
        };
    }

    let mut profiles = vec!["core".to_string()];
    let mut reasons = Vec::new();
    let mut active_names = BTreeSet::new();
    let mut pinned_names = BTreeSet::new();

    for name in resolve_named(&catalog_names, PINNED_CORE_TOOLS)
        .into_iter()
        .chain(resolve_named(&catalog_names, platform_shell_tools()))
    {
        pinned_names.insert(name.clone());
        active_names.insert(name);
    }

    // A tool the user named outright is the strongest signal there is, so it is
    // pinned rather than merely activated.
    let mentioned = catalog_names
        .iter()
        .filter(|name| mentions_tool(&lowered, name))
        .cloned()
        .collect::<Vec<_>>();
    if !mentioned.is_empty() {
        reasons.push(format!("named tools: {}", mentioned.join(", ")));
        for name in mentioned {
            // The cap holds even against a prompt that lists more tool names
            // than the whole budget.
            if active_names.len() >= MAX_ROUTED_TOOLS && !active_names.contains(&name) {
                break;
            }
            if pinned_names.len() < MAX_PINNED_TOOLS {
                pinned_names.insert(name.clone());
            }
            active_names.insert(name);
        }
    }

    let claimed = pack_groups
        .iter()
        .flat_map(|group| group.required.iter().chain(&group.optional))
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut groups = intent_tool_groups(&lowered, &catalog_names, &claimed);
    if let Some(batch) = workspace_group(&lowered, &catalog_names, carry_forward) {
        groups.insert(0, batch);
    }
    groups.extend(pack_groups);
    for group in &groups {
        if !profiles.contains(&group.profile) {
            profiles.push(group.profile.clone());
        }
        reasons.push(group.reason.clone());
    }
    for pack in active_packs.iter().filter(|pack| pack.source == PackSource::Carried) {
        reasons.push(format!("{} pack carried from a recent turn", pack.id));
    }

    // Every matched intent gets its must-have tools before any intent gets its
    // extras. Otherwise the first intent in the list drains the budget and a
    // mixed request ("fix the UI, then verify in the browser") arrives without
    // the tools for its second half.
    for group in &groups {
        for name in &group.required {
            if active_names.len() >= MAX_ROUTED_TOOLS && !active_names.contains(name) {
                break;
            }
            active_names.insert(name.clone());
            if pinned_names.len() < MAX_PINNED_TOOLS {
                pinned_names.insert(name.clone());
            }
        }
    }
    // Pins have their own, smaller limit. A named tool or a required group
    // member beyond it is still real demand, not a speculative extra.
    let mut intent_names = active_names.clone();
    // Everything the session already published, against the *live* ceiling
    // rather than the first-request one. Keeping a tool that was in last turn's
    // array is free — the schema bytes were already sent and cached — while
    // dropping it re-cuts the array and re-bills the entire transcript. So this
    // outranks the speculative extras below and may push the initial set past
    // `MAX_ROUTED_TOOLS`, which is a budget for guessing, not for facts.
    let exclude_patch = workspace_routing::read_only(&lowered);
    let carried = carry_forward
        .iter()
        .filter(|name| !exclude_patch || *name != "WorkspacePatch")
        .filter(|name| catalog_names.contains(*name))
        .filter(|name| !active_names.contains(*name))
        .take(MAX_ACTIVE_TOOLS.saturating_sub(active_names.len()))
        .cloned()
        .collect::<Vec<_>>();
    if !carried.is_empty() {
        reasons.push(format!(
            "carried from previous turn: {}",
            carried.join(", ")
        ));
        active_names.extend(carried);
    }
    if active_names.contains("spawn_agent") || active_names.contains("Agent") {
        let companions = resolve_named(&catalog_names, COLLABORATION_COMPANION_TOOLS)
            .into_iter()
            .filter(|name| !active_names.contains(name))
            .take(MAX_ACTIVE_TOOLS.saturating_sub(active_names.len()))
            .collect::<Vec<_>>();
        if !companions.is_empty() {
            reasons.push(format!("collaboration companions: {}", companions.join(", ")));
            active_names.extend(companions);
        }
    }
    for name in resolve_named(&catalog_names, SECONDARY_CORE_TOOLS) {
        if active_names.len() >= MAX_ROUTED_TOOLS {
            break;
        }
        active_names.insert(name);
    }
    let widest_group = groups
        .iter()
        .map(|group| group.optional.len())
        .max()
        .unwrap_or_default();
    'extras: for index in 0..widest_group {
        for group in &groups {
            let Some(name) = group.optional.get(index) else {
                continue;
            };
            if active_names.len() >= MAX_ROUTED_TOOLS && !active_names.contains(name) {
                break 'extras;
            }
            active_names.insert(name.clone());
        }
    }

    // Compute, research and some packs have only optional tools. Treat their
    // admitted candidates as demand or a warm core could hide the whole group.
    for group in groups.iter().filter(|group| group.required.is_empty()) {
        intent_names.extend(
            group.optional.iter().filter(|n| active_names.contains(*n)).cloned(),
        );
    }
    let deferred_names = catalog_names
        .difference(&active_names)
        .cloned()
        .collect::<BTreeSet<_>>();
    ToolRoutingPlan {
        mode,
        profile: profiles.join("+"),
        intent_names,
        catalog_names,
        active_names,
        pinned_names,
        deferred_names,
        reasons,
        packs: active_packs,
    }
}

/// Which connected packs this request switches on, and the tool group each
/// brings.
///
/// A pack declaring tools of which the catalog has none is not connected this
/// turn (its plugin is off). A pack named or matched by keyword brings its
/// declared tools; one only carried from a recent turn brings none.
fn pack_tool_groups(
    lowered: &str,
    catalog: &BTreeSet<String>,
    packs: &[runtime::plugins::AgentPack],
    carry_forward: &BTreeSet<String>,
    carried_skills: &BTreeSet<String>,
) -> (Vec<ToolGroup>, Vec<ActivePack>) {
    let mut matched = Vec::new();
    for (index, pack) in packs.iter().enumerate() {
        let required = resolve_pack_tools(catalog, &pack.required);
        let optional = resolve_pack_tools(catalog, &pack.optional);
        if pack.tools().next().is_some() && required.is_empty() && optional.is_empty() {
            continue;
        }
        let names_tool = required
            .iter()
            .chain(&optional)
            .any(|name| mentions_tool(lowered, name));
        let names_skill = pack
            .skills
            .iter()
            .any(|skill| skill.len() >= 4 && contains_term(lowered, &skill.to_lowercase()));
        let source = if names_tool || names_skill {
            PackSource::Named
        } else if pack
            .keywords
            .iter()
            .any(|keyword| contains_term(lowered, &keyword.to_lowercase()))
        {
            PackSource::Keyword
        } else if required.iter().chain(&optional).any(|name| carry_forward.contains(name))
            || pack.skills.iter().any(|skill| {
                carried_skills
                    .iter()
                    .any(|carried| carried.eq_ignore_ascii_case(skill))
            })
        {
            PackSource::Carried
        } else {
            continue;
        };
        matched.push((source, index, required, optional));
    }
    // Stable: within one source, connected order (official first) decides.
    matched.sort_by_key(|(source, index, ..)| (*source, *index));
    matched.truncate(MAX_ACTIVE_PACKS);
    // Groups claim slots in connected order, as the Chat's own groups do.
    matched.sort_by_key(|(_, index, ..)| *index);
    let mut groups = Vec::new();
    let mut active = Vec::new();
    for (source, index, required, optional) in matched {
        let pack = &packs[index];
        active.push(ActivePack {
            id: pack.id.clone(),
            origin: pack.origin,
            source,
        });
        if source != PackSource::Carried && !(required.is_empty() && optional.is_empty()) {
            groups.push(ToolGroup {
                profile: pack.id.clone(),
                reason: pack.reason.clone(),
                required,
                optional,
            });
        }
    }
    active.sort_by_key(|pack| pack.source);
    (groups, active)
}

/// A pack's tool names as this catalog spells them, in declared order. A pack
/// spells its tools exactly (a user plugin's are qualified as
/// `mcp__<server>__<tool>` by the plugin store), so another server's tool of
/// the same bare name is never picked up.
fn resolve_pack_tools(catalog: &BTreeSet<String>, names: &[String]) -> Vec<String> {
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    let mut resolved: Vec<String> = Vec::new();
    for name in resolve_named(catalog, &names) {
        if !resolved.contains(&name) {
            resolved.push(name);
        }
    }
    resolved
}

const RESUME_PREAMBLE: &str = "this session is being continued from a previous conversation";
/// The compactor's `## Current Focus` goal line. Deliberately stops before the
/// colon: the same field is emitted as `- Active user goal: …` and, once the
/// compacted range no longer contains a user message of its own, as
/// `- Active user goal from prior compacted state: …`. Anchoring on the colon
/// matched only the first, so every second-and-later resume fell back to
/// routing on the whole document.
const RESUME_GOAL_PREFIX: &str = "- active user goal";
/// The compactor's third spelling of the same field. It means the goal is
/// *empty*, not that the document has none to offer — falling through to the
/// full text here would route on section headers (`## Current Focus` supplies
/// the web intent's `current`) and on preserved tool-failure traces.
const RESUME_NO_GOAL_LINE: &str = "- no explicit user request found";
/// A verbatim request carried in the pinned block. That block keeps the
/// session's *first* request forever by design, so only the last such line can
/// stand for the current intent: taking all of them kept a months-old research
/// ask pinning `LiteratureSearch` onto every later CSS turn.
const RESUME_PINNED_REQUEST_PREFIX: &str = "- user request:";

/// Fixed sentences the desktop appends to a message that carries a file.
///
/// Only the prose is dropped. The `[Attached image: …]` marker itself stays:
/// its file name is something the user chose, so it is a legitimate signal,
/// and it was never the thing that misrouted a turn.
const ATTACHMENT_NOTICES: &[&str] = &[
    "the image is included directly in this message.",
    "inspect it directly instead of searching the workspace for it.",
    "use the local path only when a tool requires a file path.",
];

/// The part of a turn's prompt that should steer routing, lowercased.
///
/// `user_text` is not only what the user typed. The desktop appends attachment
/// boilerplate to every message carrying a file, and a turn resumed after
/// compaction arrives as a whole summary document. Both were routing real turns
/// on words nobody chose: "…when a tool req**ui**res a file path" supplied the
/// `ui` that loaded the browser bundle, and "instead of **search**ing the
/// workspace" supplied the `search` that loaded the literature one — on a turn
/// whose actual request was to recolor a logo.
fn routing_text(lowered: &str) -> String {
    let resumed = resume_goal_lines(lowered);
    strip_attachment_boilerplate(resumed.as_deref().unwrap_or(lowered))
}

/// A resume prompt's own statement of what the user wants, which the template
/// marks as authoritative. Routing on the whole document instead would take its
/// signal from preserved tool traces and section headers.
fn resume_goal_lines(lowered: &str) -> Option<String> {
    if !lowered.contains(RESUME_PREAMBLE) {
        return None;
    }
    let mut goals = Vec::new();
    let mut latest_pinned_request = None;
    let mut stated_no_goal = false;
    for line in lowered.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix(RESUME_GOAL_PREFIX) {
            // Whichever spelling this is, the goal is what follows the first
            // colon — either immediately, or after "from prior compacted state".
            if let Some((_, goal)) = rest.split_once(':') {
                goals.push(goal);
            }
        } else if trimmed.starts_with(RESUME_NO_GOAL_LINE) {
            stated_no_goal = true;
        } else if let Some(request) = trimmed.strip_prefix(RESUME_PINNED_REQUEST_PREFIX) {
            latest_pinned_request = Some(request);
        }
    }
    // The pinned block is a fallback, not a supplement: it speaks for the turn
    // only when `## Current Focus` named no goal of its own.
    if goals.is_empty() {
        goals.extend(latest_pinned_request);
    }
    (!goals.is_empty() || stated_no_goal).then(|| goals.join("\n"))
}

fn strip_attachment_boilerplate(text: &str) -> String {
    let mut cleaned = text.to_string();
    for notice in ATTACHMENT_NOTICES {
        if cleaned.contains(notice) {
            cleaned = cleaned.replace(notice, " ");
        }
    }
    cleaned
}

/// Tool bundles for every intent the prompt matches, in allocation priority
/// order.
/// The Chat's own intents. `claimed` are the tools this turn's packs route in
/// their declared order; the evidence extras leave those to them.
fn intent_tool_groups(
    lowered: &str,
    catalog: &BTreeSet<String>,
    claimed: &BTreeSet<String>,
) -> Vec<ToolGroup> {
    let mut groups = Vec::new();
    let terms = lowered
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .collect::<Vec<_>>();
    if let Some(group) = table_routing::group(lowered, catalog) {
        groups.push(group);
    }
    if terms.contains(&"odt") {
        groups.push(ToolGroup {
            profile: "documents".into(),
            reason: "ODT document intent".into(),
            required: resolve_named(catalog, &["read_odt", "remove_odt_highlight"]),
            optional: resolve_named(catalog, &["change_get", "change_list", "change_revert"]),
        });
    }
    // Scanned review reports and PDFs with broken font maps are common; the
    // page view must be at hand before read_file reports an unreadable layer.
    let office_visual = (terms.contains(&"docx") || terms.contains(&"word") || terms.contains(&"ppt"))
        && contains_any(lowered, &["预览", "排版", "图片", "截图", "视觉", "看图", "ocr", "layout", "preview", "image"]);
    if terms.contains(&"pdf") || terms.contains(&"pptx") || office_visual
        || contains_any(lowered, &["扫描件", "扫描版", "scanned"]) {
        groups.push(ToolGroup {
            profile: "documents".into(),
            reason: "Document page view".into(),
            required: resolve_named(catalog, &["read_pdf_pages"]),
            optional: vec![],
        });
    }
    let word_document = terms.iter().any(|term| matches!(*term, "doc" | "docx"))
        || contains_any(
            lowered,
            &["公文格式", "word排版", "word 排版", "文档格式", "文档排版",
              "重复表头", "跨页表头", "自动目录", "接受修订", "内容控件", "隐藏作者",
              "文档脱敏", "封面页码", "封面不编号", "正文从1", "正文从 1",
              "报价单", "报销单", "会议纪要", "合同价款"],
        )
        || (lowered.contains("文档")
            && contains_any(lowered, &["字体", "行距", "段落", "两页", "2页"]))
        || (terms.contains(&"word")
            && contains_any(
                lowered,
                &[
                    "document", "file", "edit", "formula", "equation", "export", "convert",
                    "office", "文档", "文件", "编辑", "修改", "改稿", "公式", "导出", "转换",
                    "排版", "准确",
                ],
            ));
    if word_document {
        groups.push(ToolGroup {
            profile: "documents".into(),
            reason: "Word document intent".into(),
            required: resolve_named(
                catalog,
                &[
                    "read_docx",
                    "edit_docx",
                    "export_docx",
                    "format_docx",
                    "render_docx",
                    "delete_docx_paragraphs",
                    "export_docx_pdf",
                    "edit_docx_structure",
                ],
            ),
            optional: resolve_named(catalog, &["change_get", "change_list", "change_revert"]),
        });
    }
    let drawing_intent = contains_any(
        lowered,
        &["draw", "paint", "生成图", "绘图", "画图", "画一", "画个"],
    ) || (contains_any(
        lowered,
        &[
            "image",
            "illustration",
            "picture",
            "图片",
            "图像",
            "插画",
            "的图",
            "张图",
        ],
    ) && contains_any(
        lowered,
        &[
            "generate", "create", "edit", "生成", "画", "绘", "修改", "编辑",
        ],
    ));
    if drawing_intent {
        // Prefer the configured API before generic file creation/media extras.
        // A request mentioning GPT alone does not select webpage automation.
        let webpage = contains_any(lowered, &["oracle", "webpage", "网页", "image assist"]);
        let preferred = if webpage {
            resolve_named(catalog, &["ChatGptWebImage"])
        } else {
            resolve_named(catalog, &["SomniImage"])
        };
        groups.push(ToolGroup {
            profile: "drawing".into(),
            reason: "image intent with configured drawing tool".into(),
            required: preferred,
            optional: resolve_named(catalog, &["ReadMediaFile"]),
        });
    }
    // "Every morning, summarise…" with only the shell in view became a Windows
    // Task Scheduler job SomniQ could not see. A recurrence word alone ("每天的
    // 数据", "daily returns") is data, not a request, so it needs an action too.
    if schedule_intent(lowered) {
        groups.push(ToolGroup {
            profile: "schedule".into(),
            reason: "scheduled task intent".into(),
            required: resolve_named(catalog, &["ScheduleCreate", "ScheduleList", "ScheduleEdit"]),
            optional: resolve_named(catalog, &["ScheduleView"]),
        });
    }
    // Writing a SomniQ plugin is preview-driven: without `PluginManager` the
    // model can write a package but never learn whether it would load.
    if contains_any(
        lowered,
        &[
            "plugin",
            "插件",
            "sidebar panel",
            "侧栏面板",
            "mcp tool",
            "mcp server",
            "mcp 工具",
            "包成工具",
            "包装成工具",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "plugins".into(),
            reason: "plugin authoring intent".into(),
            required: resolve_named(catalog, &["PluginManager", "write_file"]),
            optional: resolve_named(catalog, &["read_file", "edit_file", "PluginPanel"]),
        });
    }
    // A plugin panel shows what the agent writes to it; its buttons and forms
    // send prompts that name the tool. ("面板" alone is also panel data.)
    if contains_any(
        lowered,
        &[
            "pluginpanel",
            "sidebar panel",
            "plugin panel",
            "dashboard",
            "侧栏面板",
            "插件面板",
            "看板",
            "更新面板",
            "刷新面板",
            "面板里",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "plugin-panels".into(),
            reason: "plugin panel data intent".into(),
            required: resolve_named(catalog, &["PluginPanel"]),
            optional: vec![],
        });
    }
    if contains_any(
        lowered,
        &[
            "create",
            "new file",
            "generate",
            "scaffold",
            "draft",
            "新建",
            "创建",
            "生成",
            "新增",
            "写一个",
            "写个",
            "做一个",
            "做个",
            "弄一个",
            "加一个",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "code".into(),
            reason: "create-file intent".into(),
            required: resolve_named(catalog, &["write_file", "write_files"]),
            optional: resolve_named(
                catalog,
                &[
                    "append_file",
                    "begin_large_write",
                    "append_write_chunk",
                    "commit_large_write",
                ],
            ),
        });
    }
    // The verbs people actually type for "change this file". The English half
    // was the only half that worked: a turn spent entirely on edits ("你删一下",
    // "弄成透明", "到2026就停") matched nothing here and ran on the read-only
    // core, so every edit went through a `bash` heredoc.
    if contains_any(
        lowered,
        &[
            "fix",
            "implement",
            "edit",
            "change",
            "refactor",
            "build",
            "rebuild",
            "update",
            "modify",
            "rename",
            "replace",
            "remove",
            "delete",
            "修改",
            "修复",
            "实现",
            "添加",
            "重构",
            "更新",
            "调整",
            "优化",
            "改",
            "删",
            "去掉",
            "换",
            "替换",
            // Compounds, not the bare verbs. `加`, `停` and `弄` are common
            // enough as syllables that they matched ordinary prose ("加州理工"
            // routed a complexity question to the editors), and because a
            // group's `required` is allocated before any group's `optional`, a
            // stray match does not merely add tools — it takes them. One
            // incidental `加` in a literature request cost that turn two of
            // the literature tools it had asked for.
            "加上",
            "加个",
            "增加",
            "停在",
            "停止",
            "停下",
            "就停",
            "弄成",
            "弄为",
            "弄好",
            "弄到",
            "重命名",
            "移动",
            "放到",
            "对齐",
            "统一",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "code".into(),
            reason: "modify-file intent".into(),
            // Editing an existing file is read-then-edit; `multi_edit` is the
            // form two or more known replacements must take.
            required: resolve_named(catalog, &["read_file", "edit_file", "multi_edit"]),
            optional: resolve_named(
                catalog,
                &[
                    "write_file",
                    "write_files",
                    "append_file",
                    "change_list",
                    "change_get",
                    "change_revert",
                ],
            ),
        });
    }
    if contains_any(
        lowered,
        &[
            "investigate",
            "audit",
            "trace",
            "review",
            "where",
            "why",
            "which file",
            "调查",
            "排查",
            "审计",
            "为什么",
            "在哪",
            "查找",
            "定位",
            "梳理",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "investigate".into(),
            reason: "multi-file investigation intent".into(),
            required: resolve_named(catalog, &["read_files", "glob_search", "grep_search"]),
            optional: resolve_named(catalog, &["session_search", "WorkspaceLayout", "bash"]),
        });
    }
    if contains_any(
        lowered,
        &[
            "deploy",
            "publish",
            "rollout",
            "部署",
            "上线",
            "发布",
            // Not bare `服务器`: "启动开发服务器看一下" is not a deployment, and
            // it was pinning the confirmation tool on ordinary local work.
            // `部署` already covers "部署到服务器".
            "传到服务器",
            "推送到",
        ],
    ) {
        // Shipping is the outward-facing, hard-to-reverse step of a coding
        // turn, so the tool that asks before taking it must not be an evictable
        // extra. `bash` and the readers are already core; the point of this
        // group is to pin the confirmation path.
        groups.push(ToolGroup {
            profile: "deploy".into(),
            reason: "deployment intent".into(),
            required: resolve_named(catalog, &["AskUserQuestion"]),
            optional: resolve_named(catalog, &["bash", "read_file", "change_list"]),
        });
    }
    if contains_any(
        lowered,
        &[
            "browser",
            "webpage",
            "page",
            "frontend",
            "react",
            "css",
            "ui",
            "playwright",
            "e2e",
            "acceptance",
            "浏览器",
            "网页",
            "页面",
            "界面",
            "验收",
        ],
    ) {
        // Observe, act, verify: navigate and snapshot are useless without a way
        // to act, and clicking is unverifiable without a way to read state back.
        let required = resolve_suffixes(
            catalog,
            &[
                "browser_navigate",
                "browser_snapshot",
                "browser_click",
                "browser_evaluate",
            ],
        );
        let reason = if required.is_empty() {
            // Visible in the `tool.routing` trace: the intent was recognized but
            // MCP discovery produced no browser backend for this turn.
            "browser or UI intent without any discovered browser tool"
        } else {
            "browser or UI intent"
        };
        groups.push(ToolGroup {
            profile: "browser".into(),
            reason: reason.into(),
            required,
            optional: resolve_suffixes(
                catalog,
                &[
                    "browser_type",
                    "browser_fill_form",
                    "browser_fill",
                    "browser_take_screenshot",
                    "browser_wait_for",
                    "browser_press_key",
                    "browser_select_option",
                    "browser_console_messages",
                    "browser_network_requests",
                    "browser_resize",
                    "browser_drag",
                ],
            ),
        });
    }
    // Local evidence is core (`ProjectEvidenceSearch`, `Retrieval*`), and so
    // are scholarly MCP servers a user connected. External literature search
    // belongs to a pack declaring the same words; when one is on it routes the
    // evidence tools it also lists, in its own order, and this group adds only
    // what it left.
    if contains_any(
        lowered,
        &[
            "research",
            "literature",
            "paper",
            "citation",
            "evidence",
            "search",
            "研究",
            "文献",
            "论文",
            "引用",
            "证据",
            "检索",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "research".into(),
            reason: "research evidence intent".into(),
            required: Vec::new(),
            optional: resolve_contains(catalog, &["arxiv", "scopus", "evidence", "retrieval", "zotero"])
                .into_iter()
                .filter(|name| !claimed.contains(name))
                .collect(),
        });
    }
    // The system prompt makes `LlmReview` the only route to an independent,
    // external or cross-model review, so a turn that asks for one gets it up
    // front. Deliberately narrow: "review the code" or "审查" alone is ordinary
    // reading work, not a request for a second model.
    if contains_any(
        lowered,
        &[
            "independent review",
            "external review",
            "llm review",
            "cross-model",
            "second opinion",
            "peer review",
            "reviewer",
            "独立审查",
            "独立评审",
            "外部审查",
            "外部评审",
            "交叉审查",
            "交叉评审",
            "评审",
            "审稿",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "review".into(),
            reason: "independent review intent".into(),
            required: resolve_named(catalog, &["LlmReview"]),
            optional: Vec::new(),
        });
    }
    if contains_any(
        lowered,
        &[
            "http://",
            "https://",
            "website",
            "online",
            "latest",
            "news",
            "current",
            "web search",
            "网站",
            "网上",
            "联网",
            "最新",
            "新闻",
            "搜索",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "web".into(),
            reason: "web intent".into(),
            required: resolve_named(catalog, &["WebSearch", "WebFetch"]),
            optional: Vec::new(),
        });
    }
    if contains_any(
        lowered,
        &[
            "data",
            "analysis",
            "compute",
            "python",
            "notebook",
            "experiment",
            "数据",
            "分析",
            "计算",
            "实验",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "compute".into(),
            reason: "compute intent".into(),
            required: Vec::new(),
            optional: resolve_contains(catalog, &["compute", "repl", "notebook", "experiment"]),
        });
    }
    if contains_any(
        lowered,
        &[
            "image", "audio", "video", "pdf", "图片", "图像", "音频", "视频",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "media".into(),
            reason: "media intent".into(),
            required: Vec::new(),
            optional: resolve_contains(catalog, &["image", "media", "audio", "video", "pdf"]),
        });
    }
    if contains_any(
        lowered,
        &[
            "agent",
            "delegate",
            "parallel",
            "subtask",
            "collaboration",
            "智能体",
            "委派",
            "并行",
            "子任务",
            "续派",
            "协作",
            "跨模块",
            "后端恢复",
            "前端状态同步",
        ],
    ) {
        groups.push(ToolGroup {
            profile: "delegation".into(),
            reason: "independent investigation or child continuation intent".into(),
            required: resolve_named(catalog, &tools::collaboration::ACTIONS),
            optional: resolve_named(catalog, &["Skill"]),
        });
    }
    if contains_any(lowered, &["skill", "技能"]) {
        groups.push(ToolGroup {
            profile: "skills".into(),
            reason: "skill intent".into(),
            required: Vec::new(),
            optional: resolve_named(catalog, &["Skill"]),
        });
    }
    if contains_any(lowered, &["chatgpt", "oracle", "咨询", "网页账号"]) {
        groups.push(ToolGroup {
            profile: "oracle".into(),
            reason: "configured consultation intent".into(),
            required: Vec::new(),
            optional: catalog
                .iter()
                .filter(|name| name.to_lowercase().starts_with("chatgptweb"))
                .cloned()
                .collect(),
        });
    }
    groups
}

/// Catalog names for an ordered wish list, spelling-insensitively and skipping
/// anything this turn's catalog does not actually contain.
fn resolve_named(catalog: &BTreeSet<String>, names: &[&str]) -> Vec<String> {
    names
        .iter()
        .filter_map(|wanted| {
            let wanted = tools::canonical_tool_token(wanted);
            catalog
                .iter()
                .find(|name| tools::canonical_tool_token(name) == wanted)
                .cloned()
        })
        .collect()
}

/// Catalog names ending in each suffix, in suffix order. MCP tools arrive as
/// `mcp__<server>__browser_click`, so the suffix is the stable part.
fn resolve_suffixes(catalog: &BTreeSet<String>, suffixes: &[&str]) -> Vec<String> {
    let mut resolved: Vec<String> = Vec::new();
    for suffix in suffixes {
        for name in catalog {
            if name.ends_with(suffix) && !resolved.contains(name) {
                resolved.push(name.clone());
            }
        }
    }
    resolved
}

fn resolve_contains(catalog: &BTreeSet<String>, terms: &[&str]) -> Vec<String> {
    catalog
        .iter()
        .filter(|name| {
            let lowered = name.to_lowercase();
            terms.iter().any(|term| lowered.contains(term))
        })
        .cloned()
        .collect()
}

/// Whether the prompt names this tool outright, in any of the spellings a
/// person actually types. Deliberately literal: canonicalizing the whole prompt
/// would drop CJK characters and fuse unrelated ASCII runs into false hits.
fn mentions_tool(lowered_text: &str, name: &str) -> bool {
    if table_routing::declined(lowered_text, name)
        || (name == "WorkspacePatch" && workspace_routing::read_only(lowered_text))
    {
        return false;
    }
    let candidates = [name, name.rsplit("__").next().unwrap_or(name)];
    candidates.iter().any(|candidate| {
        let candidate = candidate.to_lowercase();
        if candidate.len() < 4 {
            return false;
        }
        lowered_text.contains(&candidate)
            || (candidate.contains('_')
                && (lowered_text.contains(&candidate.replace('_', " "))
                    || lowered_text.contains(&candidate.replace('_', "-"))))
    })
}

fn contains_any(text: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| contains_term(text, term))
}

/// A request to have something done later or repeatedly. Explicit scheduling
/// words are enough; a bare recurrence ("every day", "每周") also needs a verb
/// asking for work, since on its own it usually describes data.
fn schedule_intent(lowered: &str) -> bool {
    if contains_any(
        lowered,
        &[
            "定时", "计划任务", "任务计划", "提醒我", "每隔", "周期性",
            "scheduled task", "schedule a", "schedule it", "schedule this", "on a schedule",
            "remind me", "cron", "tarea programada", "recuérdame", "programa una", "programar una",
        ],
    ) {
        return true;
    }
    let recurrence = contains_any(
        lowered,
        &[
            "每天", "每日", "每周", "每月", "每小时", "每晚", "每早", "工作日",
            "every day", "every morning", "every evening", "every night", "every week",
            "every hour", "every month", "every monday", "every weekday", "daily", "weekly",
            "hourly", "monthly", "cada día", "cada hora", "cada semana", "cada mes",
            "todos los días", "diariamente", "semanalmente",
        ],
    );
    recurrence
        && contains_any(
            lowered,
            &[
                "帮我", "给我", "自动", "运行", "执行", "检查", "汇总", "总结", "提醒", "发送",
                "automatically", "remind", "run", "check", "send", "summar", "report",
                "automáticamente", "revisa", "envía", "resume", "recuerda",
            ],
        )
}

/// Whether `term` occurs in `text` as the start of a word rather than buried
/// inside a longer one.
///
/// Bare substring matching routed real turns on text the user never wrote: the
/// attachment boilerplate's "when a tool req**ui**res a file path" matched the
/// browser keyword `ui`, and a CSS tweak arrived with the browser and
/// literature bundles loaded while the file editors stayed deferred. Anchoring
/// the start kills every such infix hit while keeping English inflection
/// ("update" still matches "updated"), which a full word boundary would drop.
///
/// Two deliberate exceptions:
/// - A term containing non-ASCII characters keeps plain substring semantics.
///   CJK is written without separators, so there is no boundary to test.
/// - Terms of two ASCII characters (`ui`) also have to end at a boundary.
///   Anchoring the start already rules out `requires`, but not `uid` or
///   `ui_state`, and a two-letter stem has no inflection worth preserving.
///   Three letters does: `fix` has to keep matching `fixes`.
fn contains_term(text: &str, term: &str) -> bool {
    if !term.is_ascii() {
        return text.contains(term);
    }
    let anchor_start = term.starts_with(is_keyword_char);
    let anchor_end = term.len() <= 2 && term.ends_with(is_keyword_char);
    if !anchor_start && !anchor_end {
        return text.contains(term);
    }
    text.match_indices(term).any(|(start, matched)| {
        let start_ok = !anchor_start
            || text[..start]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_keyword_char(ch));
        let end_ok = !anchor_end
            || text[start + matched.len()..]
                .chars()
                .next()
                .is_none_or(|ch| !is_keyword_char(ch));
        start_ok && end_ok
    })
}

/// What counts as "still the same word" for [`contains_term`]. ASCII only: a
/// CJK character next to an ASCII keyword is a boundary, not a continuation.
fn is_keyword_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

const TOOL_SCHEMA_WRAPPER_OVERHEAD_TOKENS: usize = 128;

fn single_tool_schema_tokens(tool: &ChatToolSpec) -> usize {
    let schema = serde_json::json!({
        "type": "function",
        "function": {
            "name": tool.name,
            "description": tool.description,
            "parameters": tool.input_schema,
        }
    });
    let serialized = serde_json::to_string(&schema).unwrap_or_default();
    runtime::estimate_text_tokens(&serialized)
}

fn per_tool_schema_overhead_tokens(
    tool_specs: &[ChatToolSpec],
    enable_tools: bool,
) -> BTreeMap<String, usize> {
    if !enable_tools || tool_specs.is_empty() {
        return BTreeMap::new();
    }
    tool_specs
        .iter()
        .map(|tool| (tool.name.clone(), single_tool_schema_tokens(tool)))
        .collect()
}

#[cfg(test)]
fn tool_schema_context_overhead_tokens(tool_specs: &[ChatToolSpec], enable_tools: bool) -> usize {
    if !enable_tools || tool_specs.is_empty() {
        return 0;
    }
    let schema = tool_specs
        .iter()
        .map(|tool| {
            serde_json::json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.input_schema,
                }
            })
        })
        .collect::<Vec<_>>();
    let serialized = serde_json::to_string(&schema).unwrap_or_default();
    // Account for the provider's tool wrapper and tool-choice directive in
    // addition to the serialized schemas. This is deliberately small and is
    // not a context-budget change; it closes the request material that used to
    // be invisible to the session-only estimator.
    runtime::estimate_text_tokens(&serialized).saturating_add(TOOL_SCHEMA_WRAPPER_OVERHEAD_TOKENS)
}

impl From<tools::ToolSpec> for ChatToolSpec {
    fn from(spec: tools::ToolSpec) -> Self {
        Self {
            name: spec.name.to_string(),
            description: spec.description.to_string(),
            input_schema: spec.input_schema,
            required_permission: spec.required_permission,
        }
    }
}

#[derive(Debug)]
pub struct McpToolExecutor<T> {
    inner: T,
    runtime: Option<tokio::runtime::Runtime>,
    manager: Option<McpServerManager>,
    tool_names: BTreeSet<String>,
    /// Every tool name this Chat turn can reach, with its description, so
    /// `ToolSearch` ranks the real catalog instead of the kernel's subset.
    search_tools: BTreeMap<String, String>,
    /// Configured MCP servers that produced no tools this turn.
    unavailable_servers: Vec<String>,
    cancel_flag: Option<Arc<AtomicBool>>,
    timeout_policy_override: Option<McpToolTimeoutPolicy>,
}

impl<T> ToolExecutor for McpToolExecutor<T>
where
    T: ToolExecutor,
{
    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError> {
        self.execute_with_id("", tool_name, input)
    }

    fn execute_with_id(
        &mut self,
        tool_use_id: &str,
        tool_name: &str,
        input: &str,
    ) -> Result<String, ToolError> {
        match self.execute_output_with_id(tool_use_id, tool_name, input) {
            Ok(output) if output.reported_error => Err(ToolError::new(output.text)),
            Ok(output) => Ok(output.text),
            Err(error) => Err(error),
        }
    }

    fn execute_output_with_id(
        &mut self,
        tool_use_id: &str,
        tool_name: &str,
        input: &str,
    ) -> Result<ToolOutput, ToolError> {
        if tool_name == "ToolSearch" {
            let mut output = self
                .inner
                .execute_output_with_id(tool_use_id, tool_name, input)?;
            output.text = merge_mcp_tool_search_results(
                output.text,
                input,
                &self.search_tools,
                &self.unavailable_servers,
            );
            return Ok(output);
        }
        if !self.tool_names.contains(tool_name) {
            return self
                .inner
                .execute_output_with_id(tool_use_id, tool_name, input);
        }

        if self.cancel_requested() {
            return Err(ToolError::interrupted_by_user());
        }

        let arguments = serde_json::from_str(input)
            .map_err(|error| ToolError::new(format!("invalid MCP tool input JSON: {error}")))?;
        let browser_acceptance_tool = browser_acceptance_snapshot_name(tool_name, &self.tool_names);
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| ToolError::new("MCP runtime is not available"))?;
        let manager = self
            .manager
            .as_mut()
            .ok_or_else(|| ToolError::new("MCP manager is not available"))?;
        enum McpCallOutcome<T> {
            Response(Result<T, ToolError>),
            Cancelled,
            IdleTimedOut(Duration),
            HardTimedOut(Duration),
        }
        let cancel_flag = self.cancel_flag.clone();
        let timeout_policy = self
            .timeout_policy_override
            .or_else(|| mcp_tool_timeout_policy(tool_name, input));
        let outcome = runtime.block_on(async {
            if let Some(policy) = timeout_policy {
                // The idle lease starts after the MCP server is initialized
                // and tools/call is about to be sent. Bootstrap time is still
                // covered by the absolute ceiling, but cannot consume the
                // entire no-progress allowance before the tool even starts.
                let last_progress = Arc::new(Mutex::new(None::<Instant>));
                let call_progress = last_progress.clone();
                tokio::select! {
                    result = manager.call_tool_with_progress(tool_name, Some(arguments), move || {
                        if let Ok(mut progress_at) = call_progress.lock() {
                            *progress_at = Some(Instant::now());
                        }
                    }) => {
                        McpCallOutcome::Response(result.map_err(|error| ToolError::new(error.to_string())))
                    }
                    () = wait_for_mcp_cancel(cancel_flag) => McpCallOutcome::Cancelled,
                    () = wait_for_mcp_idle_timeout(last_progress, policy.idle_timeout) => {
                        McpCallOutcome::IdleTimedOut(policy.idle_timeout)
                    }
                    () = tokio::time::sleep(policy.hard_timeout) => {
                        McpCallOutcome::HardTimedOut(policy.hard_timeout)
                    }
                }
            } else {
                tokio::select! {
                    result = manager.call_tool(tool_name, Some(arguments)) => {
                        McpCallOutcome::Response(result.map_err(|error| ToolError::new(error.to_string())))
                    }
                    () = wait_for_mcp_cancel(cancel_flag) => McpCallOutcome::Cancelled,
                }
            }
        });
        let response = match outcome {
            McpCallOutcome::Response(result) => result?,
            McpCallOutcome::Cancelled => {
                if let (Some(runtime), Some(manager)) =
                    (self.runtime.as_ref(), self.manager.as_mut())
                {
                    let _ = runtime.block_on(manager.shutdown());
                }
                return Err(ToolError::interrupted_by_user());
            }
            McpCallOutcome::IdleTimedOut(timeout) => {
                if let (Some(runtime), Some(manager)) =
                    (self.runtime.as_ref(), self.manager.as_mut())
                {
                    let _ = runtime.block_on(manager.shutdown());
                }
                return Err(ToolError::timed_out_after(
                    format!(
                        "MCP browser tool `{tool_name}` produced no progress for {}s. The MCP server was restarted so the conversation can recover. For an intentional long wait, use `browser_wait_for` with its `time` argument; for long-running computation, use a background-capable tool.",
                        timeout.as_secs()
                    ),
                    timeout,
                ));
            }
            McpCallOutcome::HardTimedOut(timeout) => {
                if let (Some(runtime), Some(manager)) =
                    (self.runtime.as_ref(), self.manager.as_mut())
                {
                    let _ = runtime.block_on(manager.shutdown());
                }
                return Err(ToolError::timed_out_after(
                    format!(
                        "MCP browser tool `{tool_name}` exceeded its {}s maximum runtime despite progress signals. The MCP server was restarted so the conversation can recover.",
                        timeout.as_secs()
                    ),
                    timeout,
                ));
            }
        };

        if let Some(error) = response.error {
            return Err(ToolError::new(format!(
                "MCP tool `{tool_name}` failed: {} ({})",
                error.message, error.code
            )));
        }
        let result = response
            .result
            .ok_or_else(|| ToolError::new(format!("MCP tool `{tool_name}` returned no result")))?;
        let mut output = mcp_result_to_tool_output(result)?;
        if let Some(snapshot_tool) = browser_acceptance_tool {
            attach_browser_acceptance(
                &mut output,
                tool_name,
                &snapshot_tool,
                runtime,
                manager,
                self.cancel_flag.clone(),
            );
        }
        Ok(output)
    }

    fn execution(&self, tool_name: &str) -> ToolExecution {
        if tool_name == "ToolSearch" || self.tool_names.contains(tool_name) {
            ToolExecution::Serial
        } else {
            self.inner.execution(tool_name)
        }
    }

    fn execute_script_batch(&mut self, calls: &[runtime::data_script::ScriptCall]) -> Vec<Result<ToolOutput, ToolError>> {
        // Closed local protocol: never resolve an MCP alias for a child.
        self.inner.execute_script_batch(calls)
    }

    fn execute_output_batch(
        &mut self,
        invocations: &[ToolInvocation],
    ) -> Vec<Result<ToolOutput, ToolError>> {
        if invocations.iter().all(|invocation| {
            invocation.tool_name != "ToolSearch" && !self.tool_names.contains(&invocation.tool_name)
        }) {
            return self.inner.execute_output_batch(invocations);
        }
        // An MCP call is stateful and stays serial, but its presence should
        // not turn independent local read-only calls into a serial batch.
        let parallel_local = invocations
            .iter()
            .enumerate()
            .filter(|(_, invocation)| {
                invocation.tool_name != "ToolSearch"
                    && !self.tool_names.contains(&invocation.tool_name)
                    && self.inner.execution(&invocation.tool_name) == ToolExecution::Parallel
            })
            .map(|(index, invocation)| (index, invocation.clone()))
            .collect::<Vec<_>>();
        let mut results = (0..invocations.len()).map(|_| None).collect::<Vec<_>>();
        if parallel_local.len() > 1 {
            let batch = parallel_local
                .iter()
                .map(|(_, invocation)| invocation.clone())
                .collect::<Vec<_>>();
            for ((index, _), result) in parallel_local
                .into_iter()
                .zip(self.inner.execute_output_batch(&batch))
            {
                results[index] = Some(result);
            }
        }
        for (index, invocation) in invocations.iter().enumerate() {
            if results[index].is_none() {
                results[index] = Some(self.execute_output_with_id(
                    &invocation.tool_use_id,
                    &invocation.tool_name,
                    &invocation.input,
                ));
            }
        }
        results
            .into_iter()
            .map(|result| result.expect("every tool invocation must produce a result"))
            .collect()
    }

    fn is_cancelled(&self) -> bool {
        self.cancel_requested() || self.inner.is_cancelled()
    }
}

impl<T> McpToolExecutor<T> {
    fn cancel_requested(&self) -> bool {
        is_interrupted()
            || self
                .cancel_flag
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }
}

const BROWSER_ACCEPTANCE_TIMEOUT: Duration = Duration::from_secs(30);

fn browser_acceptance_snapshot_name(
    tool_name: &str,
    tool_names: &BTreeSet<String>,
) -> Option<String> {
    const MUTATIONS: &[&str] = &[
        "browser_click",
        "browser_drag",
        "browser_file_upload",
        "browser_fill",
        "browser_fill_form",
        "browser_go_back",
        "browser_handle_dialog",
        "browser_navigate",
        "browser_press_key",
        "browser_select_option",
        "browser_type",
    ];
    let mutation = MUTATIONS
        .iter()
        .find(|suffix| tool_name.ends_with(**suffix))?;
    let prefix = tool_name.strip_suffix(mutation)?;
    let snapshot = format!("{prefix}browser_snapshot");
    tool_names.contains(&snapshot).then_some(snapshot)
}

fn browser_output_has_state_evidence(output: &ToolOutput) -> bool {
    if !output.media.is_empty() {
        return true;
    }
    let lowered = output.text.to_ascii_lowercase();
    [
        "page url:",
        "page state",
        "accessibility snapshot",
        "browser snapshot",
    ]
    .iter()
    .any(|marker| lowered.contains(marker))
}

fn attach_browser_acceptance(
    output: &mut ToolOutput,
    action_tool: &str,
    snapshot_tool: &str,
    runtime: &tokio::runtime::Runtime,
    manager: &mut McpServerManager,
    cancel_flag: Option<Arc<AtomicBool>>,
) {
    if output.reported_error {
        return;
    }
    if browser_output_has_state_evidence(output) {
        output.text.push_str(&format!(
            "\n\nBrowser acceptance: action `{action_tool}` is verified by the page-state evidence returned with the action."
        ));
        return;
    }

    enum AcceptanceOutcome {
        Response(
            Result<
                runtime::JsonRpcResponse<runtime::McpToolCallResult>,
                runtime::McpServerManagerError,
            >,
        ),
        Cancelled,
        TimedOut,
    }
    let outcome = runtime.block_on(async {
        tokio::select! {
            result = manager.call_tool(snapshot_tool, Some(serde_json::json!({}))) => AcceptanceOutcome::Response(result),
            () = wait_for_mcp_cancel(cancel_flag) => AcceptanceOutcome::Cancelled,
            () = tokio::time::sleep(BROWSER_ACCEPTANCE_TIMEOUT) => AcceptanceOutcome::TimedOut,
        }
    });
    let acceptance = match outcome {
        AcceptanceOutcome::Response(Ok(response)) => {
            if let Some(error) = response.error {
                format!(
                    "acceptance snapshot failed: {} ({})",
                    error.message, error.code
                )
            } else if let Some(result) = response.result {
                match mcp_result_to_tool_output(result) {
                    Ok(snapshot) if !snapshot.reported_error && browser_output_has_state_evidence(&snapshot) => {
                        output.media.extend(snapshot.media);
                        format!("verified by automatic `{snapshot_tool}` after the action.\n\n{}", snapshot.text)
                    }
                    Ok(snapshot) => format!(
                        "automatic `{snapshot_tool}` returned without recognizable page-state evidence.\n\n{}",
                        snapshot.text
                    ),
                    Err(error) => format!("acceptance snapshot could not be decoded: {error}"),
                }
            } else {
                "acceptance snapshot returned no result".to_string()
            }
        }
        AcceptanceOutcome::Response(Err(error)) => {
            format!("acceptance snapshot failed: {error}")
        }
        AcceptanceOutcome::Cancelled => "acceptance snapshot was cancelled".to_string(),
        AcceptanceOutcome::TimedOut => format!(
            "acceptance snapshot timed out after {}s",
            BROWSER_ACCEPTANCE_TIMEOUT.as_secs()
        ),
    };
    output.text.push_str(&format!(
        "\n\n## Browser acceptance\nAction `{action_tool}` completed; {acceptance}"
    ));
}

async fn wait_for_mcp_idle_timeout(last_progress: Arc<Mutex<Option<Instant>>>, timeout: Duration) {
    loop {
        let elapsed = last_progress
            .lock()
            .ok()
            .and_then(|progress_at| progress_at.as_ref().map(Instant::elapsed));
        let Some(elapsed) = elapsed else {
            tokio::time::sleep(Duration::from_millis(25)).await;
            continue;
        };
        let Some(remaining) = timeout.checked_sub(elapsed) else {
            return;
        };
        tokio::time::sleep(remaining).await;
    }
}

/// Convert MCP's heterogeneous content blocks into the runtime's transport
/// neutral representation. Image bytes stay in `ToolMedia`; only textual
/// blocks and structured JSON are rendered into the context string.
fn mcp_result_to_tool_output(result: runtime::McpToolCallResult) -> Result<ToolOutput, ToolError> {
    let mut text_parts = Vec::new();
    let mut media = Vec::new();

    for content in result.content {
        match content.kind.as_str() {
            "text" => {
                if let Some(text) = content.data.get("text").and_then(Value::as_str) {
                    text_parts.push(text.to_string());
                }
            }
            "image" => {
                let media_type = content
                    .data
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("image/png")
                    .to_string();
                let data = content
                    .data
                    .get("data")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let Some(data) = data.filter(|data| !data.trim().is_empty()) {
                    media.push(ToolMedia::Image { media_type, data });
                }
            }
            "resource" => {
                let Some(resource) = content.data.get("resource").and_then(Value::as_object) else {
                    continue;
                };
                if let Some(text) = resource.get("text").and_then(Value::as_str) {
                    text_parts.push(text.to_string());
                }
                let media_type = resource
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("image/png")
                    .to_string();
                if media_type.starts_with("image/") {
                    if let Some(data) = resource
                        .get("blob")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .filter(|data| !data.trim().is_empty())
                    {
                        media.push(ToolMedia::Image { media_type, data });
                    }
                }
            }
            other => {
                text_parts.push(format!("[MCP content: {other}]"));
            }
        }
    }

    if let Some(structured) = result.structured_content {
        text_parts.push(format!("Structured content:\n{}", structured));
    }
    if text_parts.is_empty() && !media.is_empty() {
        text_parts.push("MCP tool returned image content attached to this result.".to_string());
    }

    Ok(ToolOutput {
        text: text_parts.join("\n\n"),
        media,
        reported_error: result.is_error.unwrap_or(false),
        evidence_text: None,
    })
}

async fn wait_for_mcp_cancel(cancel_flag: Option<Arc<AtomicBool>>) {
    loop {
        if is_interrupted()
            || cancel_flag
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::SeqCst))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Re-rank a kernel `ToolSearch` result against the catalog this Chat turn
/// actually has.
///
/// The kernel searches its own tool list; Chat additionally holds every
/// discovered MCP tool. Ranking the union in one pass — rather than appending
/// MCP hits after kernel hits and truncating — is what lets a single call for
/// `browser` return the whole family instead of one tool per call.
fn merge_mcp_tool_search_results(
    output: String,
    input: &str,
    search_tools: &BTreeMap<String, String>,
    unavailable_servers: &[String],
) -> String {
    let Ok(input) = serde_json::from_str::<Value>(input) else {
        return output;
    };
    let query = input
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let max_results = input
        .get("max_results")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(tools::DEFAULT_TOOL_SEARCH_RESULTS);
    let candidates = search_tools
        .iter()
        .filter(|(name, _)| name.as_str() != "ToolSearch")
        .map(|(name, description)| tools::ToolSearchCandidate { name, description })
        .collect::<Vec<_>>();
    let matches = tools::rank_tool_search_candidates(&query, &candidates, max_results);

    let Ok(mut value) = serde_json::from_str::<Value>(&output) else {
        return output;
    };
    let Some(object) = value.as_object_mut() else {
        return output;
    };
    // An empty re-ranking is authoritative too: the kernel may have found
    // only tools removed by the host. Do not leak their names or count.
    object.insert("matches".into(), serde_json::json!(matches));
    object.insert("total_deferred_tools".into(), Value::from(candidates.len()));
    if unavailable_servers.is_empty() {
        object.remove("pending_mcp_servers");
    } else {
        // Naming the servers that failed to start stops the model from
        // searching repeatedly for a tool that cannot appear this turn.
        object.insert(
            "pending_mcp_servers".to_string(),
            Value::Array(
                unavailable_servers
                    .iter()
                    .map(|server| Value::String(server.clone()))
                    .collect(),
            ),
        );
    }
    serde_json::to_string_pretty(&value).unwrap_or(output)
}

impl<T> Drop for McpToolExecutor<T> {
    fn drop(&mut self) {
        if let (Some(runtime), Some(manager)) = (self.runtime.as_ref(), self.manager.as_mut()) {
            let _ = runtime.block_on(manager.shutdown());
        }
    }
}

#[derive(Debug)]
pub struct McpToolBundle<T> {
    pub executor: McpToolExecutor<T>,
    pub tool_specs: Vec<ChatToolSpec>,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
struct CachedMcpDiscovery {
    discovered_at: Instant,
    tools: Vec<ManagedMcpTool>,
    failures: Vec<(String, String)>,
}

const MCP_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(45);
const MCP_DISCOVERY_CACHE_TTL: Duration = Duration::from_secs(300);

fn mcp_discovery_cache() -> &'static Mutex<BTreeMap<String, CachedMcpDiscovery>> {
    static CACHE: OnceLock<Mutex<BTreeMap<String, CachedMcpDiscovery>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn mcp_discovery_cache_key(feature_config: &runtime::RuntimeFeatureConfig) -> String {
    let cwd = runtime::execution_env_var_os("ARIS_WORKSPACE_ROOT")
        .map(PathBuf::from)
        .or_else(|| runtime::execution_current_dir().ok())
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let servers = feature_config
        .mcp()
        .servers()
        .iter()
        .map(|(name, config)| format!("{name}:{}", scoped_mcp_config_hash(config)))
        .collect::<Vec<_>>()
        .join("|");
    format!("{cwd}|{servers}")
}

fn discover_mcp_tools_cached(
    manager: &mut McpServerManager,
    feature_config: &runtime::RuntimeFeatureConfig,
    mcp_runtime: &tokio::runtime::Runtime,
) -> (Vec<ManagedMcpTool>, Vec<(String, String)>) {
    let cache_key = mcp_discovery_cache_key(feature_config);
    let cached = mcp_discovery_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(&cache_key).cloned())
        .filter(|entry| entry.discovered_at.elapsed() < MCP_DISCOVERY_CACHE_TTL);
    if let Some(cached) = cached {
        manager.preload_discovered_tools(&cached.tools);
        return (cached.tools, cached.failures);
    }

    let (tools, failures) =
        mcp_runtime.block_on(manager.discover_tools_resilient_with_timeout(MCP_DISCOVERY_TIMEOUT));
    if let Ok(mut cache) = mcp_discovery_cache().lock() {
        cache.insert(
            cache_key,
            CachedMcpDiscovery {
                discovered_at: Instant::now(),
                tools: tools.clone(),
                failures: failures.clone(),
            },
        );
    }
    (tools, failures)
}

pub fn clear_mcp_discovery_cache() {
    if let Ok(mut cache) = mcp_discovery_cache().lock() {
        cache.clear();
    }
}

#[must_use]
pub fn chat_tool_specs<S>(tool_specs: Vec<S>) -> Vec<ChatToolSpec>
where
    S: Into<ChatToolSpec>,
{
    let mut specs = tool_specs.into_iter().map(Into::into).collect::<Vec<_>>();
    script_sdk::describe(&mut specs);
    specs
}

pub fn attach_mcp_tools_with_cancel<T>(
    inner: T,
    mut tool_specs: Vec<ChatToolSpec>,
    feature_config: &runtime::RuntimeFeatureConfig,
    allowed_tools: Option<&BTreeSet<String>>,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> McpToolBundle<T> {
    let mut manager = McpServerManager::from_servers(feature_config.mcp().servers());
    let mut warnings = manager
        .unsupported_servers()
        .iter()
        .map(|server| {
            format!(
                "MCP server `{}` is unavailable: {}",
                server.server_name, server.reason
            )
        })
        .collect::<Vec<_>>();
    let mut tool_names = BTreeSet::new();
    let mut unavailable_servers = manager
        .unsupported_servers()
        .iter()
        .map(|server| server.server_name.clone())
        .collect::<Vec<_>>();
    let mut search_tools = tool_specs
        .iter()
        .map(|spec| (spec.name.clone(), spec.description.clone()))
        .collect::<BTreeMap<_, _>>();

    if feature_config.mcp().servers().is_empty() {
        return McpToolBundle {
            executor: McpToolExecutor {
                inner,
                runtime: None,
                manager: None,
                tool_names,
                search_tools,
                unavailable_servers,
                cancel_flag,
                timeout_policy_override: None,
            },
            tool_specs,
            warnings,
        };
    }

    let mcp_runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            warnings.push(format!("could not start MCP runtime: {error}"));
            unavailable_servers.extend(
                feature_config
                    .mcp()
                    .servers()
                    .iter()
                    .map(|(name, _)| name.clone()),
            );
            return McpToolBundle {
                executor: McpToolExecutor {
                    inner,
                    runtime: None,
                    manager: None,
                    tool_names,
                    search_tools,
                    unavailable_servers,
                    cancel_flag,
                    timeout_policy_override: None,
                },
                tool_specs,
                warnings,
            };
        }
    };

    let (discovered, failures) =
        discover_mcp_tools_cached(&mut manager, feature_config, &mcp_runtime);
    warnings.extend(failures.into_iter().map(|(server, error)| {
        unavailable_servers.push(server.clone());
        format!("could not discover MCP server `{server}`: {error}")
    }));
    for managed in discovered {
        if allowed_tools.is_some_and(|allowed| !allowed.contains(&managed.qualified_name)) {
            continue;
        }
        let description = managed.tool.description.unwrap_or_else(|| {
            format!(
                "MCP tool `{}` from server `{}`.",
                managed.raw_name, managed.server_name
            )
        });
        let input_schema = managed.tool.input_schema.unwrap_or_else(|| {
            serde_json::json!({
                "type": "object",
                "additionalProperties": true
            })
        });
        tool_names.insert(managed.qualified_name.clone());
        search_tools.insert(managed.qualified_name.clone(), description.clone());
        tool_specs.push(ChatToolSpec {
            name: managed.qualified_name,
            description,
            input_schema,
            required_permission: PermissionMode::DangerFullAccess,
        });
    }
    unavailable_servers.sort();
    unavailable_servers.dedup();

    McpToolBundle {
        executor: McpToolExecutor {
            inner,
            runtime: Some(mcp_runtime),
            manager: Some(manager),
            tool_names,
            search_tools,
            unavailable_servers,
            cancel_flag,
            timeout_policy_override: None,
        },
        tool_specs,
        warnings,
    }
}

#[must_use]
fn executor_tool_specs_for_tools(
    tool_specs: Vec<ChatToolSpec>,
) -> Vec<aris_executor::ExecutorToolSpec> {
    tool_specs
        .into_iter()
        .map(|spec| {
            aris_executor::ExecutorToolSpec::new(spec.name, spec.description, spec.input_schema)
        })
        .collect()
}

#[must_use]
pub fn permission_policy_for_tools(
    tool_specs: Vec<ChatToolSpec>,
    active_mode: PermissionMode,
) -> PermissionPolicy {
    permission_policy_for_tools_with(tool_specs, active_mode, |spec| spec.required_permission)
}

#[must_use]
fn permission_policy_for_tools_with<F>(
    tool_specs: Vec<ChatToolSpec>,
    active_mode: PermissionMode,
    mut required_mode: F,
) -> PermissionPolicy
where
    F: FnMut(&ChatToolSpec) -> PermissionMode,
{
    tool_specs
        .into_iter()
        .fold(PermissionPolicy::new(active_mode), |policy, spec| {
            let required = required_mode(&spec);
            policy.with_tool_requirement(spec.name, required)
        })
}

#[derive(Debug, Clone)]
pub enum ChatExecutorConfig {
    Anthropic {
        auth: AuthSource,
        base_url: String,
        send_betas: bool,
    },
    OpenAiCompatible {
        api_key: String,
        base_url: String,
        /// Propagate the session to OpenCode or the configured account gateway.
        /// This connection setting does not identify the selected upstream or
        /// classify any model as OpenCode.
        send_routing_session_header: bool,
        /// Which endpoint to use. `Auto` keeps the historical base-URL-derived
        /// choice; an explicit `Responses` preference still falls back to
        /// chat/completions at runtime when the gateway rejects the endpoint.
        transport: aris_executor::OpenAiTransport,
        /// Model ids this gateway is known to serve, when the caller knows
        /// them. Empty means *unknown*, not *none*: only a non-empty list is
        /// treated as authoritative, so a directly configured provider keeps
        /// working without one.
        known_models: Vec<String>,
    },
}

impl ChatExecutorConfig {
    /// Same credentials and endpoint, with any explicit endpoint preference
    /// reset to [`aris_executor::OpenAiTransport::Auto`].
    ///
    /// Transport is a per-model capability, so reusing one model's connection
    /// for another model (the compaction summarizer) must not carry the
    /// original model's probed verdict along with it.
    #[must_use]
    pub fn with_inferred_transport(self) -> Self {
        match self {
            Self::OpenAiCompatible {
                api_key,
                base_url,
                send_routing_session_header,
                transport: _,
                known_models,
            } => Self::OpenAiCompatible {
                api_key,
                base_url,
                send_routing_session_header,
                transport: aris_executor::OpenAiTransport::Auto,
                known_models,
            },
            other => other,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SummarizerConfig {
    pub provider: String,
    pub model: Option<String>,
    pub executor_config: ChatExecutorConfig,
}

/// The gateway's own model list, but only when this executor points at that
/// gateway.
///
/// The managed sign-in records the models it is entitled to; a directly
/// configured OpenAI-compatible provider in the same settings file must not
/// inherit them, or the summarizer would judge its model names against a
/// completely different service.
fn managed_models_for_gateway(obj: &Map<String, Value>, base_url: &str) -> Vec<String> {
    if !is_managed_newapi_gateway(obj, base_url) {
        return Vec::new();
    }
    obj.get("managed_models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn is_managed_newapi_gateway(obj: &Map<String, Value>, base_url: &str) -> bool {
    obj.get("newapi_executor_base_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_some_and(|managed| {
            managed
                .trim_end_matches('/')
                .eq_ignore_ascii_case(base_url.trim().trim_end_matches('/'))
        })
}

pub fn resolve_settings_executor_config(
    obj: &Map<String, Value>,
) -> Result<(String, String, ChatExecutorConfig), String> {
    let get = |key: &str| {
        obj.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };

    let stored_provider = get("executor_provider").unwrap_or_else(|| "anthropic".to_string());
    let model = get("executor_model").unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let configured_base_url = get("executor_base_url");
    let provider =
        normalize_settings_executor_provider(stored_provider, configured_base_url.as_deref());

    match provider.as_str() {
        "anthropic" | "anthropic-compat" => {
            let base_url = configured_base_url
                .clone()
                .unwrap_or_else(api::read_base_url);
            let send_betas = configured_base_url.is_none() && api::read_send_betas();
            let auth = match get("executor_api_key") {
                Some(key) if provider == "anthropic-compat" => AuthSource::BearerToken(key),
                Some(key) => AuthSource::ApiKey(key),
                None => api::resolve_startup_auth_source(|| Ok(None)).map_err(|_| {
                    "No Anthropic API key configured. Add it on the Settings page.".to_string()
                })?,
            };
            Ok((
                model,
                provider,
                ChatExecutorConfig::Anthropic {
                    auth,
                    base_url,
                    send_betas,
                },
            ))
        }
        _ => {
            let api_key = get("executor_api_key").ok_or_else(|| {
                format!(
                    "No API key configured for provider '{provider}'. Add it on the Settings page."
                )
            })?;
            let base_url = if provider == "opencode" {
                get("executor_base_url")
                    .ok_or("Set the endpoint of this fixed OpenCode connection")?
            } else {
                get("executor_base_url").unwrap_or_else(|| DEFAULT_OPENAI_BASE_URL.to_string())
            };
            let send_routing_session_header = api::connection_uses_routing_session_header(
                &provider,
                &base_url,
                obj.get("newapi_executor_base_url").and_then(Value::as_str),
            );
            // Absent/unknown → `Auto`, i.e. the historical behaviour. A
            // per-model override lives on the verified-executor entry and is
            // merged into this object before it reaches here.
            let transport = get("executor_transport")
                .map(|raw| aris_executor::OpenAiTransport::from_config_value(&raw))
                .unwrap_or_default();
            Ok((
                model,
                provider,
                ChatExecutorConfig::OpenAiCompatible {
                    api_key,
                    base_url: base_url.clone(),
                    send_routing_session_header,
                    transport,
                    known_models: managed_models_for_gateway(obj, &base_url),
                },
            ))
        }
    }
}

fn normalize_settings_executor_provider(provider: String, base_url: Option<&str>) -> String {
    if provider != "anthropic" {
        return provider;
    }
    let Some(base_url) = base_url.map(|value| value.trim().to_lowercase()) else {
        return provider;
    };
    if base_url.contains("minimaxi.com/anthropic") || base_url.contains("deepseek.com/anthropic") {
        "anthropic-compat".to_string()
    } else {
        provider
    }
}

fn build_executor_client_with_trace(
    config: ChatExecutorConfig,
    model: String,
    enable_tools: bool,
    tool_specs: Vec<aris_executor::ExecutorToolSpec>,
    observer: Box<dyn aris_executor::StreamObserver>,
    trace_sink: Option<Arc<dyn aris_executor::ExecutorTraceSink>>,
) -> Result<aris_executor::ExecutorClient, String> {
    match config {
        ChatExecutorConfig::Anthropic {
            auth,
            base_url,
            send_betas,
        } => {
            let mut client = aris_executor::AnthropicRuntimeClient::new(
                auth,
                base_url,
                send_betas,
                model.clone(),
                enable_tools,
                tool_specs,
                max_tokens_for_model(&model),
                observer,
            )?;
            if let Some(trace_sink) = trace_sink {
                client = client.with_trace_sink(trace_sink);
            }
            Ok(aris_executor::ExecutorClient::Anthropic(client))
        }
        ChatExecutorConfig::OpenAiCompatible {
            api_key,
            base_url,
            send_routing_session_header,
            transport,
            known_models: _,
        } => {
            let mut client = aris_executor::OpenAIRuntimeClient::new(
                aris_executor::OpenAIExecutorConfig { api_key, base_url },
                model,
                enable_tools,
                tool_specs,
                observer,
            )?
            .with_transport(transport)
            .with_routing_session_header(send_routing_session_header);
            if let Some(trace_sink) = trace_sink {
                client = client.with_trace_sink(trace_sink);
            }
            Ok(aris_executor::ExecutorClient::OpenAI(client))
        }
    }
}

/// Pick the model used to generate compaction summaries, or `None` to fall
/// back to the deterministic text-assembly summary. Precedence:
/// 1. `configured` — the explicit Settings value (`summarizer_model`).
/// 2. `ARIS_SUMMARIZER_MODEL` env var.
/// 3. a default drawn only from models known to exist on this connection: the
///    executor itself when it is a cheap tier, Haiku for larger Claude chats,
///    or a same-vendor cheap model the gateway lists. Otherwise the
///    deterministic fallback; a model name is never guessed.
///
/// At any layer, a value of `off`/`none`/`disabled` turns the LLM summary off,
/// and `auto`/`default` forces the per-provider default. A specific model id is
/// used as-is against the same provider auth. Empty/absent falls through.
#[must_use]
pub fn resolve_summarizer_model(
    config: &ChatExecutorConfig,
    model: &str,
    configured: Option<&str>,
) -> Option<String> {
    if let Some(value) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        return summarizer_choice(config, model, value);
    }
    if let Ok(env_model) = std::env::var("ARIS_SUMMARIZER_MODEL") {
        let trimmed = env_model.trim();
        if trimmed.is_empty() {
            return None;
        }
        return summarizer_choice(config, model, trimmed);
    }
    default_summarizer_model(config, model)
}

/// Reasoning level for compaction summaries when nothing overrides it.
///
/// A summary restates what is already in the transcript, so it gains little
/// from deep reasoning, and it is not the chat's request: inheriting the chat's
/// `max` made `gpt-5.6-luna` think for 24-162 s before writing anything, on
/// every one of a compaction's Map-Reduce calls, so one compaction ran 7-15
/// minutes.
pub const DEFAULT_SUMMARIZER_REASONING_LEVEL: &str = "low";

/// The level summaries ask for: `ARIS_SUMMARIZER_REASONING_EFFORT` when set,
/// else [`DEFAULT_SUMMARIZER_REASONING_LEVEL`]. Narrowed per model like any
/// other level, so a model without levels still sends none.
#[must_use]
pub fn summarizer_reasoning_level() -> String {
    std::env::var("ARIS_SUMMARIZER_REASONING_EFFORT")
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_SUMMARIZER_REASONING_LEVEL.to_string())
}

/// The summarizer's observer: it streams nothing to the chat, but stops when
/// the turn's own observer is cancelled.
fn summarizer_observer(
    cancel_probe: Option<aris_executor::CancelProbe>,
) -> Box<dyn aris_executor::StreamObserver> {
    match cancel_probe {
        Some(probe) => Box::new(aris_executor::CancelProbeObserver(probe)),
        None => Box::new(aris_executor::NoopStreamObserver),
    }
}

fn resolve_summarizer_client_with_trace(
    chat_config: &ChatExecutorConfig,
    chat_model: &str,
    configured_model: Option<&str>,
    configured_provider: Option<SummarizerConfig>,
    cancel_probe: Option<aris_executor::CancelProbe>,
    trace_sink: Option<Arc<dyn aris_executor::ExecutorTraceSink>>,
) -> Option<aris_executor::ExecutorClient> {
    let reasoning_level = summarizer_reasoning_level();
    if let Some(configured_provider) = configured_provider {
        let model = resolve_summarizer_model(
            &configured_provider.executor_config,
            configured_provider.model.as_deref().unwrap_or(chat_model),
            configured_model
                .or(configured_provider.model.as_deref())
                .or(Some("auto")),
        )?;
        return build_executor_client_with_trace(
            configured_provider.executor_config,
            model,
            false,
            Vec::new(),
            summarizer_observer(cancel_probe),
            trace_sink,
        )
        .ok()
        .map(|client| client.with_reasoning_level(&reasoning_level));
    }

    resolve_summarizer_model(chat_config, chat_model, configured_model).and_then(|summary_model| {
        build_executor_client_with_trace(
            // Reuses the executor's credentials and endpoint, but the summary
            // runs a *different* model whose endpoint capability was never
            // probed — so the executor's explicit transport preference must not
            // carry over. `Auto` infers it for the summary model instead.
            chat_config.clone().with_inferred_transport(),
            summary_model,
            false,
            Vec::new(),
            summarizer_observer(cancel_probe),
            trace_sink,
        )
        .ok()
        .map(|client| client.with_reasoning_level(&reasoning_level))
    })
}

fn summarizer_choice(config: &ChatExecutorConfig, model: &str, value: &str) -> Option<String> {
    match value.to_ascii_lowercase().as_str() {
        "off" | "none" | "disabled" => None,
        "auto" | "default" => default_summarizer_model(config, model),
        _ => Some(value.to_string()),
    }
}

fn default_summarizer_model(config: &ChatExecutorConfig, model: &str) -> Option<String> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    // The default is only ever a model known to exist on this connection: the
    // executor's own model, or one the gateway listed. It is never a name
    // inferred from the family. `gpt-5*` used to imply `gpt-5-mini`, which the
    // managed gateway never served (three retries and a degraded summary on
    // every compaction) and which OpenAI retires on its own schedule; any such
    // table goes stale the same way. An explicit setting can still name
    // whatever the operator knows to be there.
    match config {
        ChatExecutorConfig::Anthropic { .. } => {
            if advertises_cheap_tier(model) {
                Some(model.to_string())
            } else if model.to_ascii_lowercase().contains("claude") {
                Some("claude-haiku-4-5-20251001".to_string())
            } else {
                // An Anthropic-compatible endpoint serving another vendor
                // (MiniMax, DeepSeek) has no Haiku to call.
                None
            }
        }
        ChatExecutorConfig::OpenAiCompatible { known_models, .. } => {
            // With no catalog the executor's own model is the only one known
            // to exist, so a flagship gets the deterministic summary rather
            // than a second large call. Where the gateway told us what it
            // serves, look there: returning `None` is not a neutral default.
            // It disables LLM summarization for the whole session without a
            // single request or log line, and every compaction then ships the
            // deterministic summary, which is the one that lists ANSI-coloured
            // build output as "key files".
            cheap_model_from_catalog(model, known_models)
        }
    }
}

/// Words a served model name uses to advertise itself as the small, cheap tier.
///
/// Matched as whole delimiter-separated segments, never as substrings:
/// `MiniMax-M3` is a flagship that happens to start with the letters of "mini",
/// and `gemini-*` contains them too. A substring test picks both as the cheap
/// tier and quietly routes summarization to an expensive model.
///
/// `luna` is OpenAI's name for the tier `nano` used to be (`gpt-5.6-luna`,
/// `gpt-6-luna`); the mid tier `terra` is deliberately absent.
const CHEAP_MODEL_MARKERS: &[&str] = &["mini", "flash", "lite", "small", "nano", "haiku", "luna"];

fn advertises_cheap_tier(name: &str) -> bool {
    name.to_ascii_lowercase()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|segment| CHEAP_MODEL_MARKERS.contains(&segment))
}

/// Pick a summarization model out of the gateway's own catalog.
///
/// Preference order: the executor itself when it is already a cheap tier, then
/// a cheap model from the same vendor. A cross-vendor catalog entry is not
/// evidence that the executor endpoint accepts it. Among several same-vendor
/// candidates the closest relative wins (`gpt-5.4-mini` over `gpt-4.1-mini` for
/// `gpt-5.5`), then the name, so the choice is stable. The name is returned as
/// the catalog spells it.
fn cheap_model_from_catalog(model: &str, known_models: &[String]) -> Option<String> {
    if advertises_cheap_tier(model) {
        return Some(model.to_string());
    }
    let vendor = model_vendor_prefix(model);
    if vendor.is_empty() {
        return None;
    }
    known_models
        .iter()
        .map(|name| name.trim())
        .filter(|name| {
            !name.is_empty() && advertises_cheap_tier(name) && model_vendor_prefix(name) == vendor
        })
        .min_by(|left, right| {
            shared_prefix_len(model, right)
                .cmp(&shared_prefix_len(model, left))
                .then_with(|| left.cmp(right))
        })
        .map(ToString::to_string)
}

fn shared_prefix_len(left: &str, right: &str) -> usize {
    left.bytes()
        .zip(right.bytes())
        .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
        .count()
}

/// The leading vendor-ish token of a model name: `deepseek` from
/// `deepseek-v4.1-flash`, `gpt` from `gpt-5.6-sol`.
fn model_vendor_prefix(model: &str) -> String {
    model
        .trim()
        .to_ascii_lowercase()
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect()
}

/// Optional interactive hard limits, resolved once per process. Ordinary Chat
/// has progress audits but no default time or request ceiling.
///
/// Chat is where a runaway turn actually costs the user something, so this is
/// where the operator override is honoured. Cached rather than read per turn:
/// `std::env::var` racing another thread's `set_var` is undefined behaviour, and
/// the budget is not meant to change mid-session anyway.
fn turn_iteration_budget() -> usize {
    static VALUE: OnceLock<usize> = OnceLock::new();
    *VALUE.get_or_init(runtime::max_turn_iterations_from_env)
}

fn turn_duration_budget() -> Option<std::time::Duration> {
    static VALUE: OnceLock<Option<std::time::Duration>> = OnceLock::new();
    *VALUE.get_or_init(runtime::max_turn_duration_from_env)
}

pub fn build_conversation_runtime<T>(
    session: Session,
    executor_config: ChatExecutorConfig,
    model: String,
    enable_tools: bool,
    tool_specs: Vec<ChatToolSpec>,
    observer: Box<dyn aris_executor::StreamObserver>,
    tool_executor: T,
    permission_policy: PermissionPolicy,
    system_prompt: Vec<String>,
    feature_config: runtime::RuntimeFeatureConfig,
    summarizer_model: Option<String>,
    summarizer_config: Option<SummarizerConfig>,
) -> Result<runtime::ConversationRuntime<aris_executor::ExecutorClient, T>, String>
where
    T: ToolExecutor,
{
    build_conversation_runtime_with_trace(
        session,
        executor_config,
        model,
        enable_tools,
        tool_specs,
        observer,
        tool_executor,
        permission_policy,
        system_prompt,
        feature_config,
        summarizer_model,
        summarizer_config,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_conversation_runtime_with_trace<T>(
    session: Session,
    executor_config: ChatExecutorConfig,
    model: String,
    enable_tools: bool,
    tool_specs: Vec<ChatToolSpec>,
    observer: Box<dyn aris_executor::StreamObserver>,
    tool_executor: T,
    permission_policy: PermissionPolicy,
    system_prompt: Vec<String>,
    feature_config: runtime::RuntimeFeatureConfig,
    summarizer_model: Option<String>,
    summarizer_config: Option<SummarizerConfig>,
    trace_sink: Option<Arc<dyn aris_executor::ExecutorTraceSink>>,
) -> Result<runtime::ConversationRuntime<aris_executor::ExecutorClient, T>, String>
where
    T: ToolExecutor,
{
    let per_tool_overhead = per_tool_schema_overhead_tokens(&tool_specs, enable_tools);
    let executor_tool_specs = executor_tool_specs_for_tools(tool_specs);
    let context_compaction_threshold = context_compaction_threshold_for_model(&model);
    let single_threshold = uses_gpt_400k_window(&model.to_ascii_lowercase());
    // Best-effort cheap-model summarizer for compaction. Built before the main
    // client consumes `executor_config`/`model`; it reuses the same provider
    // auth with a small model and no tools. Any construction failure is
    // swallowed so compaction falls back to the text-assembly summary. It
    // watches the turn observer's cancellation, so Stop ends a summary that is
    // still waiting on the provider instead of letting it run to completion.
    let summarizer = resolve_summarizer_client_with_trace(
        &executor_config,
        &model,
        summarizer_model.as_deref(),
        summarizer_config,
        observer.cancel_probe(),
        trace_sink.clone(),
    );
    let client = build_executor_client_with_trace(
        executor_config,
        model,
        enable_tools,
        executor_tool_specs,
        observer,
        trace_sink,
    )?;
    let mut runtime = runtime::ConversationRuntime::new_with_features(
        session,
        client,
        tool_executor,
        permission_policy,
        system_prompt,
        feature_config,
    )
    .with_tool_schema_overhead_tokens(
        per_tool_overhead,
        if enable_tools {
            TOOL_SCHEMA_WRAPPER_OVERHEAD_TOKENS
        } else {
            0
        },
    )
    .with_max_iterations(turn_iteration_budget())
    .with_max_turn_duration(turn_duration_budget())
    .with_compaction_budget(context_compaction_threshold);
    if single_threshold {
        runtime = runtime.without_early_compaction();
    }
    if let Some(summarizer) = summarizer {
        runtime = runtime.with_summarizer(summarizer);
    }
    Ok(runtime)
}

#[must_use]
pub fn final_assistant_text(summary: &TurnSummary) -> String {
    runtime::assistant_text_from_turn_summary(summary)
}

#[cfg(test)]
#[path = "tests/lib.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/pack_routing.rs"]
mod pack_routing_tests;

#[cfg(test)]
#[path = "tests/workspace.rs"]
mod workspace_tests;
