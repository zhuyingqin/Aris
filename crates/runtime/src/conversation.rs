use crate::data_script::{Outcome as ScriptOutcome, Scratch, ScriptCall, ScriptTool};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::{Display, Formatter};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Condvar, Mutex, OnceLock,
};
use std::time::Duration;

use crate::compact::{
    assemble_compacted_session_with_usage, bound_fallback_summary, estimate_session_tokens,
    estimate_text_tokens, extract_prior_compaction_summary, get_compact_continuation_message,
    plan_compaction, summarize_messages, CompactionConfig, CompactionResult,
    CompactionSummarySource, CompactionTokenEstimateSource,
};
use crate::config::RuntimeFeatureConfig;
use crate::event_sink::{
    now_iso8601, CompactionPhase, EventSink, EventType, NoopEventSink, RuntimeEvent, TurnOutcome,
};
use crate::evidence_ledger::{
    evidence_guard_mode, EvidenceGuardMode, EvidenceLedger, EvidenceNovelty,
};
use crate::file_ops::ReadImageOutput;
use crate::hooks::{HookRunResult, HookRunner};
use crate::permissions::{PermissionOutcome, PermissionPolicy, PermissionPrompter};
use crate::retrieval_guard::{
    RetrievalAnswerGate, RetrievalGuard, RetrievalGuardCheckpoint, RetrievalPreflight,
};
use crate::session::{ContentBlock, ConversationMessage, MessageRole, Session};
use crate::task_plan::{is_plan_continuation_request, TaskPlanCompletion};
use crate::turn_progress::TurnProgress;
use crate::usage::{TokenUsage, UsageTracker};
use sha2::{Digest, Sha256};

const DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD: u32 = 200_000;
const AUTO_COMPACTION_THRESHOLD_ENV_VAR: &str = "CLAUDE_CODE_AUTO_COMPACT_INPUT_TOKENS";
const DEFAULT_CONTEXT_COMPACTION_ESTIMATED_TOKENS_THRESHOLD: usize = 150_000;
const CONTEXT_COMPACTION_THRESHOLD_ENV_VAR: &str = "ARIS_CONTEXT_COMPACT_TOKENS";
const MAIN_LINE_CHECK_ENV_VAR: &str = "ARIS_MAIN_LINE_CHECK";
// Interactive hard limits are opt-in. Elapsed time and useful steps are
// progress observations, not a reason to withdraw tools from a working turn.
const MAX_TURN_ITERATIONS_ENV_VAR: &str = "ARIS_MAX_TURN_ITERATIONS";
const MAX_TURN_SECONDS_ENV_VAR: &str = "ARIS_MAX_TURN_SECONDS";
const DEFAULT_AUTONOMOUS_MAX_TURN_ITERATIONS: usize = 300;
const AUTONOMOUS_MAX_TURN_ITERATIONS_ENV_VAR: &str = "ARIS_AUTONOMOUS_MAX_TURN_ITERATIONS";
const DEFAULT_AUTONOMOUS_MAX_TURN_SECONDS: u64 = 2 * 60 * 60;
const AUTONOMOUS_MAX_TURN_SECONDS_ENV_VAR: &str = "ARIS_AUTONOMOUS_MAX_TURN_SECONDS";
/// Model requests a turn may still make after its delivery checkpoint: one to
/// save what it has, one more if a save needs a second step, one to deliver.
const MAX_DELIVERY_CHECKPOINT_ATTEMPTS: usize = 3;
/// Tool calls allowed after the checkpoint, only to save work the turn already
/// has (write a file, record data through a plugin, update the plan). A
/// checkpoint that refused every tool once landed between verifying results
/// and writing them, and the verified results were lost (debug export 134).
const MAX_DELIVERY_SAVE_CALLS: usize = 3;
/// Share of a turn's iteration or time budget after which the model is told,
/// once, to stop opening new work and save what it has.
const DELIVERY_NOTICE_RATIO: f64 = 0.8;
pub(crate) const DELIVERY_CHECKPOINT_PROMPT_PREFIX: &str = "Runtime delivery checkpoint reached.";
const BUDGET_NOTICE_PREFIX: &str = "Runtime budget notice: this turn has ";
const BUDGET_NOTICE_SUFFIX: &str = " left before its delivery checkpoint. Do not open new lines of work. Save the results you have already verified now (write or edit files, record data through plugin tools, update TodoWrite); after the checkpoint only a few saving calls are allowed. Unfinished work can continue in a later turn.";
const DELIVERY_CHECKPOINT_TOOL_RESULT: &str =
    "Runtime delivery checkpoint reached. Do not start new work: searching, fetching, shell commands, sub-agents and questions are refused. You may make up to 3 more tool calls only to save results you already have (write or edit a file, record data through a plugin tool, update TodoWrite). Then deliver the current result, clearly separating completed verification from remaining or unverified work.";
const DELIVERY_CHECKPOINT_NEW_WORK_REFUSED: &str =
    "Runtime delivery checkpoint: this tool starts new work and is refused. Save the results you already have, then deliver.";
const DELIVERY_CHECKPOINT_SAVES_USED: &str =
    "Runtime delivery checkpoint: the allowance for saving is used up. Deliver the current result now.";
const DELIVERY_CHECKPOINT_PLACEHOLDER: &str =
    "This turn reached its delivery checkpoint. Work completed so far is preserved, but some requested work or verification may remain unfinished.";
/// Opens the attribution header of a message another agent delivered into a
/// running turn. Compaction and active-turn detection recognise it by this
/// prefix so a delivery is never mistaken for something the user typed.
pub(crate) const INTER_AGENT_MESSAGE_PREFIX: &str = "[Inter-agent message";
const INTERRUPTED_MESSAGE: &str = "interrupted by user";
const AUTO_COMPACT_SESSION_ESTIMATE_RATIO: f64 = 0.90;
/// Always-on cap applied to a tool result the moment it is produced. A tool
/// can return arbitrary megabytes; this bounds it once before it ever enters
/// the session. Generous on purpose — a normal large file read should survive.
const MAX_TOOL_RESULT_CHARS: usize = 64_000;
const MAX_TOOL_MEDIA_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOOL_MEDIA_PER_RESULT: usize = 4;
const MAX_TOOL_MEDIA_TOTAL_BYTES: usize = 32 * 1024 * 1024;
/// Gated cap: how far an *already-consumed* tool result is shrunk, and only
/// once the session crosses the compaction threshold. Never applied while the
/// session is comfortably within budget.
const MAX_CONSUMED_TOOL_RESULT_CHARS: usize = 16_000;
/// Gated cap: completed tool-call inputs above this are replaced with a
/// placeholder, again only under context pressure.
const MAX_CONTEXT_TOOL_INPUT_CHARS: usize = 8_000;
const MAX_CONTEXT_USER_TEXT_CHARS: usize = 120_000;
const MAX_CONTEXT_ASSISTANT_TEXT_CHARS: usize = 64_000;
/// During an overflow recovery, preserve only a short, safe tail of the
/// active tool loop. Keeping the whole loop makes a single long-running task
/// impossible to compact: every completed tool exchange after the user's last
/// prompt is otherwise treated as untouchable.
const MAX_OVERFLOW_PRESERVED_MESSAGES: usize = 8;
/// Even emergency overflow recovery should retain the immediately preceding
/// exchange when it can do so safely. A later retry may compact more
/// aggressively if those two turns still do not fit.
const MIN_OVERFLOW_PRESERVED_USER_TURNS: usize = 2;
const MAX_OUTPUT_LIMIT_CONTINUATIONS: usize = 8;
const MAX_PARALLEL_TOOL_BATCH: usize = 8;
/// Long autonomous turns need continuity checkpoints well before the provider
/// rejects an oversized request. This is deliberately a soft budget: it
/// summarizes older completed exchanges but never stops a healthy tool call.
/// Nothing fires below `DEFAULT_SOFT_CHECKPOINT_CONTEXT_RATIO` of the budget;
/// past it, this interval re-arms a checkpoint that token growth alone would not.
const DEFAULT_SOFT_CHECKPOINT_TOOL_CALL_INTERVAL: usize = 40;
const SOFT_CHECKPOINT_TOOL_CALLS_ENV_VAR: &str = "ARIS_SOFT_CHECKPOINT_TOOL_CALLS";
const DEFAULT_SOFT_CHECKPOINT_CONTEXT_RATIO: f64 = 0.60;
const SOFT_CHECKPOINT_CONTEXT_RATIO_ENV_VAR: &str = "ARIS_SOFT_CHECKPOINT_CONTEXT_RATIO";
const DEFAULT_SOFT_CHECKPOINT_TOKEN_GROWTH_RATIO: f64 = 0.20;
const SOFT_CHECKPOINT_TOKEN_GROWTH_RATIO_ENV_VAR: &str = "ARIS_SOFT_CHECKPOINT_TOKEN_GROWTH_RATIO";
/// How many times a single turn may force-compact and retry after the provider
/// rejects the request for exceeding the model's context window. Bounded so an
/// irreducible oversized turn surfaces the error instead of looping forever.
const MAX_CONTEXT_OVERFLOW_RETRIES: usize = 3;
const MAX_TRANSIENT_REQUEST_RETRIES: usize = 3;
/// Images a model request carries, newest first. Every image a tool returned
/// used to ride along on every later request: a deck review that viewed 16
/// page renders sent 1 MB per call, the provider slowed past the gateway's
/// upstream timeout, and each identical resend timed out again (HTTP 408,
/// 2026-11-16, deepseek-v4.1-flash). Older images are viewed already; the
/// request keeps a note in their place and the session keeps the pixels.
const MAX_REQUEST_IMAGES: usize = 6;
/// After a timeout the same request would time out again: retry lighter.
const TIMEOUT_RETRY_REQUEST_IMAGES: usize = 2;
/// Fraction of the compaction budget a request must reach before an opaque
/// gateway 5xx is treated as an unlabelled context-window rejection rather than
/// a transient fault. See the escalation in the conversation loop.
const OPAQUE_OVERFLOW_MIN_BUDGET_RATIO: f64 = 0.5;
const CONTINUATION_PROMPT_PREFIX: &str =
    "Continue the unfinished task from the exact point where the previous response stopped";
/// How many times a turn that ended with no visible output at all (blank /
/// whitespace-only text, reasoning that came back empty, a filtered or proxy
/// `" "` finish, or a post-compaction "nothing to add" reply) may nudge the
/// model to actually respond before giving up. Bounded so a model that is
/// genuinely done — or repeatedly filtered — does not loop forever.
const MAX_BLANK_RESPONSE_CONTINUATIONS: usize = 2;
const BLANK_RESPONSE_PROMPT_PREFIX: &str = "Your latest assistant message is empty";
const LEGACY_BLANK_RESPONSE_PROMPT_PREFIX: &str =
    "Your previous response contained no visible text";
/// Shown as the assistant's reply when, after retries, the model still
/// produced nothing visible. Guarantees the turn returns non-empty text
/// instead of finishing silently with an empty bubble.
const BLANK_RESPONSE_PLACEHOLDER: &str = "[ARIS: the model returned an empty response and did not continue after automatic retries. It may have treated the task as already complete, or the output was filtered. Try rephrasing, or ask it to proceed.]";
/// The browser service has its own 30-second request deadline. Repeating an
/// identical request after that deadline elapsed only recreates the same wait,
/// so retain the failed identity for the rest of the user turn.
const BROWSER_BACKEND_TIMEOUT_MARKER: &str = "browserbackend.calltool";
static NEXT_COMPACTION_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

type SharedCompactionSummary = Option<(String, Option<u32>)>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CompactionFlightKey {
    session_id: String,
    slice_hash: [u8; 32],
}

#[derive(Debug, Clone)]
enum CompactionFlightState {
    Running,
    Finished(SharedCompactionSummary),
    /// The leader was cancelled before it had an answer. Its "no summary" is
    /// not one, so waiters try again (one of them as the new leader) instead
    /// of degrading to the deterministic summary.
    Abandoned,
}

#[derive(Debug)]
struct CompactionFlight {
    state: Mutex<CompactionFlightState>,
    ready: Condvar,
}

impl CompactionFlight {
    fn new() -> Self {
        Self {
            state: Mutex::new(CompactionFlightState::Running),
            ready: Condvar::new(),
        }
    }
}

static IN_FLIGHT_COMPACTIONS: OnceLock<Mutex<HashMap<CompactionFlightKey, Arc<CompactionFlight>>>> =
    OnceLock::new();

fn in_flight_compactions() -> &'static Mutex<HashMap<CompactionFlightKey, Arc<CompactionFlight>>> {
    IN_FLIGHT_COMPACTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

struct CompactionFlightLeader {
    key: CompactionFlightKey,
    flight: Arc<CompactionFlight>,
    published: bool,
}

impl CompactionFlightLeader {
    fn finish(mut self, result: SharedCompactionSummary) -> SharedCompactionSummary {
        self.publish(CompactionFlightState::Finished(result.clone()));
        self.published = true;
        result
    }

    fn abandon(mut self) {
        self.publish(CompactionFlightState::Abandoned);
        self.published = true;
    }

    fn publish(&self, outcome: CompactionFlightState) {
        {
            let mut state = self
                .flight
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *state = outcome;
            self.flight.ready.notify_all();
        }
        let mut flights = in_flight_compactions()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if flights
            .get(&self.key)
            .is_some_and(|current| Arc::ptr_eq(current, &self.flight))
        {
            flights.remove(&self.key);
        }
    }
}

impl Drop for CompactionFlightLeader {
    fn drop(&mut self) {
        if !self.published {
            self.publish(CompactionFlightState::Finished(None));
        }
    }
}

/// Run `run` for `key` unless another runtime is already summarizing the same
/// slice, in which case wait for and share its answer.
///
/// `run` returns `None` when it was cancelled; that caller gets `None` back and
/// anyone waiting on it runs the summary itself.
fn run_compaction_singleflight(
    key: CompactionFlightKey,
    run: impl FnOnce() -> Option<SharedCompactionSummary>,
) -> Option<SharedCompactionSummary> {
    loop {
        let (flight, is_leader) = {
            let mut flights = in_flight_compactions()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(flight) = flights.get(&key) {
                (Arc::clone(flight), false)
            } else {
                let flight = Arc::new(CompactionFlight::new());
                flights.insert(key.clone(), Arc::clone(&flight));
                (flight, true)
            }
        };

        if is_leader {
            let leader = CompactionFlightLeader {
                key,
                flight,
                published: false,
            };
            return match run() {
                Some(result) => Some(leader.finish(result)),
                None => {
                    leader.abandon();
                    None
                }
            };
        }

        let mut state = flight
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            match &*state {
                CompactionFlightState::Running => {
                    state = flight
                        .ready
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
                CompactionFlightState::Finished(result) => return Some(result.clone()),
                // The abandoned flight is already out of the table.
                CompactionFlightState::Abandoned => break,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiRequest {
    pub system_prompt: Vec<String>,
    pub messages: Vec<ConversationMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantEvent {
    TextDelta(String),
    ToolUse {
        id: String,
        name: String,
        input: String,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    Usage(TokenUsage),
    StopReason(String),
    MessageStop,
}

pub trait ApiClient {
    fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError>;

    /// Restrict the tool schemas sent on subsequent provider requests.
    ///
    /// The executor and permission policy still retain the full catalog; this
    /// only changes model visibility. `None` restores the client's complete
    /// configured tool set. Stateless/test clients may ignore the hint.
    fn set_active_tools(&mut self, _tool_names: Option<&BTreeSet<String>>) {}

    /// Attach the stable identity of the conversation that owns this client.
    /// Provider adapters may use it for routing/cache affinity headers. The
    /// default keeps providers without session-aware transport unchanged.
    fn set_session_id(&mut self, _session_id: &str) {}

    /// Opaque per-window affinity hint for adapters whose default cache key
    /// depends on the first user message. Never changes the request content.
    fn set_prompt_cache_scope(&mut self, _scope: u128) {}

    /// Ask providers that only cache up to explicitly marked blocks to mark
    /// the stable part of the final user message: its first block (a shared
    /// preamble) and every block except the last (reusable evidence). Used by
    /// single-turn tasks that put reusable context first and the variable
    /// request last. Providers with automatic prefix caching ignore it.
    fn set_prompt_cache_prefix(&mut self, _enabled: bool) {}

    /// Notifies the client that the session was just compacted, removing
    /// `removed_count` messages from the head. Implementations that keep
    /// per-message-index state (e.g. OpenAI executor's reasoning-content
    /// replay cache keyed by `usize` message index) must clear or remap
    /// that state — otherwise post-compaction replay aims at stale indices
    /// and the assistant sees re-injected reasoning aimed at the wrong turn.
    ///
    /// Default no-op for stateless clients (Anthropic uses thinking blocks
    /// in the session itself; no out-of-band cache).
    fn on_session_compacted(&mut self, _removed_count: usize) {}

    /// Optional lightweight clone for parallel read-only side requests such as
    /// Map-phase compaction chunks. Implementations that cannot safely run
    /// concurrently return `None` and callers fall back to serial execution.
    fn clone_for_parallel(&self) -> Option<Box<dyn ApiClient + Send>> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolExecution {
    Serial,
    Parallel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolInvocation {
    pub tool_use_id: String,
    pub tool_name: String,
    pub input: String,
}

/// The transport-neutral result of a tool call. Text remains the canonical
/// diagnostic/context channel, while media is carried as a separate content
/// block so a screenshot is not forced through JSON or counted as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub text: String,
    pub media: Vec<ToolMedia>,
    /// A tool may report failure while still returning useful evidence (for
    /// example a Playwright screenshot plus a failed assertion).
    pub reported_error: bool,
    /// Optional pristine text used only for evidence fingerprinting and
    /// artifact persistence. Wrappers that compact output before returning it
    /// can retain the original here without putting it into model context.
    pub evidence_text: Option<String>,
}

impl ToolOutput {
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            media: Vec::new(),
            reported_error: false,
            evidence_text: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolMedia {
    Image { media_type: String, data: String },
}

pub trait ToolExecutor {
    /// Opt in only in hosts whose entry point handles the isolated worker.
    fn begin_data_script(&mut self, _id: &str) -> Result<(), ToolError> {
        Err(ToolError::new("DataScript unavailable in this session"))
    }

    /// An opted-in local host must explicitly bind file reads to a project.
    fn script_workspace(&self) -> Option<&std::path::Path> {
        None
    }

    fn execute_script_batch(&mut self, calls: &[ScriptCall]) -> Vec<Result<ToolOutput, ToolError>> {
        calls.iter().map(|call| call.execute(self)).collect()
    }

    fn execute_script_child(
        &mut self,
        id: &str,
        tool: ScriptTool,
        input: &str,
    ) -> Result<ToolOutput, ToolError> {
        self.execute_output_with_id(id, tool.name(), input)
    }

    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError>;

    fn execute_output(&mut self, tool_name: &str, input: &str) -> Result<ToolOutput, ToolError> {
        self.execute(tool_name, input).map(ToolOutput::text)
    }

    fn execute_with_id(
        &mut self,
        _tool_use_id: &str,
        tool_name: &str,
        input: &str,
    ) -> Result<String, ToolError> {
        self.execute(tool_name, input)
    }

    fn execute_output_with_id(
        &mut self,
        tool_use_id: &str,
        tool_name: &str,
        input: &str,
    ) -> Result<ToolOutput, ToolError> {
        self.execute_with_id(tool_use_id, tool_name, input)
            .map(ToolOutput::text)
    }

    /// Whether this tool may overlap adjacent calls from the same assistant
    /// message. The conservative default keeps existing/custom executors safe;
    /// shared built-ins explicitly opt read-only tools into parallel batches.
    fn execution(&self, _tool_name: &str) -> ToolExecution {
        ToolExecution::Serial
    }

    /// A stable identity for the request this call will actually send to an
    /// external provider, when that differs from the tool input.
    ///
    /// Retrieval de-duplication otherwise keys on the tool input, which is the
    /// wrong unit for any tool that compiles its input into a provider query:
    /// two differently worded `LiteratureSearch` calls can compile to the same
    /// arXiv query and both be paid for. Only the executor knows the compiler,
    /// so it reports the compiled identity here and the runtime keys on that.
    /// Returning `None` — the default — keeps the input-based key.
    fn provider_request_fingerprint(&self, _tool_name: &str, _input: &str) -> Option<String> {
        None
    }

    /// Execute an ordered group of independent calls. Implementations may run
    /// them concurrently, but results must retain the input order so provider
    /// `tool_use`/`tool_result` pairing stays deterministic.
    fn execute_batch(&mut self, invocations: &[ToolInvocation]) -> Vec<Result<String, ToolError>> {
        invocations
            .iter()
            .map(|invocation| {
                self.execute_with_id(
                    &invocation.tool_use_id,
                    &invocation.tool_name,
                    &invocation.input,
                )
            })
            .collect()
    }

    fn execute_output_batch(
        &mut self,
        invocations: &[ToolInvocation],
    ) -> Vec<Result<ToolOutput, ToolError>> {
        self.execute_batch(invocations)
            .into_iter()
            .map(|result| result.map(ToolOutput::text))
            .collect()
    }

    fn is_cancelled(&self) -> bool {
        false
    }
}

/// A message another party delivered to this conversation while it was
/// running: a sub-agent's result, a follow-up from a supervising agent, a
/// controller notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnInput {
    /// Identity of the delivery. It appears in the attribution header, so a
    /// transcript can be lined up with the delivery log, and it is what makes
    /// "delivered exactly once" checkable.
    pub id: String,
    /// Who wrote it, for example an agent path such as `/root/scout_1`.
    pub from: String,
    /// What it is (`result`, `message`, `task`). Rendered, never interpreted.
    pub kind: String,
    pub text: String,
}

/// Where a running turn picks up mail from other parties.
///
/// The runtime asks once per iteration, before it builds the next provider
/// request, so a delivery joins the very next request instead of waiting for
/// the turn to end. It does **not** ask once the turn has produced its final
/// answer: late mail stays with the source and is offered again at the start of
/// the next turn, so an answer the user has already read is never extended
/// underneath them.
pub trait TurnInputSource: Send {
    /// Remove and return everything that is ready, oldest first.
    ///
    /// Must not block. Each input must be handed out at most once: the runtime
    /// appends what it receives to the session and never gives it back.
    fn take_ready(&mut self) -> Vec<TurnInput>;

    /// Commit delivered inputs together with the canonical conversation before
    /// a provider request. Durable mailbox sources acknowledge only after this.
    fn checkpoint(&mut self, _session: &Session) -> Result<(), RuntimeError> { Ok(()) }

    /// In-turn append-only checkpoints, invalidated by compaction or turn end.
    fn checkpoint_step(&mut self, session: &Session) -> Result<(), RuntimeError> {
        self.checkpoint(session)
    }
}

/// The model-visible form of one delivered input. It is a `User`-role message,
/// because that is the only role a mid-turn message can have, so the header
/// states plainly that the text is another agent's and not the user's.
fn render_turn_input(input: &TurnInput) -> String {
    format!(
        "{INTER_AGENT_MESSAGE_PREFIX} from {} ({}, id {}) - written by another agent, not by the user]\n{}",
        header_field(&input.from),
        header_field(&input.kind),
        header_field(&input.id),
        input.text,
    )
}

/// One header field with everything that could end or fake the header removed.
fn header_field(value: &str) -> String {
    let cleaned = value
        .chars()
        .map(|character| {
            if character.is_control() || matches!(character, '[' | ']' | '(' | ')' | ',') {
                '_'
            } else {
                character
            }
        })
        .take(80)
        .collect::<String>();
    if cleaned.trim().is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// Whether `message` is mail another agent delivered into a turn rather than
/// something the user said. Both are `User`-role messages in a session, so any
/// code that treats the last `User` message as "the user's request" must ask
/// this first.
#[must_use]
pub fn is_inter_agent_message(message: &ConversationMessage) -> bool {
    message.role == MessageRole::User
        && message.blocks.iter().any(|block| {
            matches!(block, ContentBlock::Text { text } if text.starts_with(INTER_AGENT_MESSAGE_PREFIX))
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError {
    message: String,
    interrupted: bool,
    timed_out: bool,
    timeout_ms: Option<u64>,
}

impl ToolError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            interrupted: false,
            timed_out: false,
            timeout_ms: None,
        }
    }

    #[must_use]
    pub fn interrupted_by_user() -> Self {
        Self {
            message: "interrupted by user".to_string(),
            interrupted: true,
            timed_out: false,
            timeout_ms: None,
        }
    }

    #[must_use]
    pub fn timed_out(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            interrupted: false,
            timed_out: true,
            timeout_ms: None,
        }
    }

    #[must_use]
    pub fn timed_out_after(message: impl Into<String>, timeout: Duration) -> Self {
        Self {
            message: message.into(),
            interrupted: false,
            timed_out: true,
            timeout_ms: Some(timeout.as_millis().try_into().unwrap_or(u64::MAX)),
        }
    }

    #[must_use]
    pub fn is_interrupted(&self) -> bool {
        self.interrupted
    }

    #[must_use]
    pub fn is_timed_out(&self) -> bool {
        self.timed_out
    }

    #[must_use]
    pub fn timeout_ms(&self) -> Option<u64> {
        self.timeout_ms
    }
}

impl Display for ToolError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ToolError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeError {
    message: String,
    /// Set when the failure was specifically "model not available on this
    /// account" (Anthropic 404 `not_found_error`). The compaction summarizer
    /// treats it as permanent instead of retrying. `new()` leaves it false.
    model_unavailable: bool,
    /// Set when the provider rejected the request because the prompt exceeds
    /// the model's context window (e.g. a 400 "context window exceeds limit").
    /// The conversation loop reads this to force-compact and retry instead of
    /// failing the whole turn. `new()` leaves it false.
    context_overflow: bool,
}

impl RuntimeError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            model_unavailable: false,
            context_overflow: false,
        }
    }

    /// Construct an error flagged as "model unavailable": retrying the same
    /// model cannot succeed.
    #[must_use]
    pub fn model_unavailable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            model_unavailable: true,
            context_overflow: false,
        }
    }

    /// Construct an error flagged as "context window exceeded" so the
    /// conversation loop can force-compact the session and retry the request.
    #[must_use]
    pub fn context_overflow(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            model_unavailable: false,
            context_overflow: true,
        }
    }

    /// Whether this error is a "model unavailable on this account" failure.
    #[must_use]
    pub fn is_model_unavailable(&self) -> bool {
        self.model_unavailable
    }

    /// Whether the provider rejected the request for exceeding the model's
    /// context window.
    #[must_use]
    pub fn is_context_overflow(&self) -> bool {
        self.context_overflow
    }

    /// Whether the turn ended because the caller cancelled it, which is a stop
    /// the caller asked for rather than a failure.
    #[must_use]
    pub fn is_interrupted(&self) -> bool {
        self.message == INTERRUPTED_MESSAGE
    }
}

impl Display for RuntimeError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RuntimeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    pub assistant_messages: Vec<ConversationMessage>,
    pub tool_results: Vec<ConversationMessage>,
    pub iterations: usize,
    pub usage: TokenUsage,
    pub auto_compaction: Option<AutoCompactionEvent>,
    /// Why the turn reached its delivery checkpoint (`iteration_budget` or
    /// `duration_budget`), or `None` when it finished on its own. A turn that
    /// stopped here may have work left, so an unattended run can be resumed
    /// rather than treated as finished.
    pub delivery_checkpoint: Option<String>,
    /// Settlement of the work, not just success of the transport.
    pub outcome: TurnOutcome,
    /// First fragment when the closing answer spans a provider length stop.
    /// None means only the closing message is a delivery, not earlier drafts.
    pub answer_start: Option<usize>,
}

/// Only the closing answer, including explicit output-limit continuations.
///
/// Reasoning is used only for the turn's closing message, and only when that
/// message has no text and requests no tool — the provider that streamed its
/// answer as `reasoning_content`. An earlier thinking-only step, typically
/// `[Thinking, ToolUse]` from a reasoning model, is chain of thought; letting it
/// fall back here put every step's reasoning into the "answer" the independent
/// Reviewer judged and that a review revision wrote back into the session.
#[must_use]
pub fn assistant_text_from_turn_summary(summary: &TurnSummary) -> String {
    let last_index = summary.assistant_messages.len().saturating_sub(1);
    summary
        .assistant_messages
        .iter()
        .enumerate()
        .skip(summary.answer_start.unwrap_or(last_index))
        .filter_map(|(index, message)| {
            if message.blocks.iter().any(|b| matches!(b, ContentBlock::ToolUse { .. })) {
                return None;
            }
            let text = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("");
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_string());
            }
            let closes_turn = index == last_index
                && !message
                    .blocks
                    .iter()
                    .any(|block| matches!(block, ContentBlock::ToolUse { .. }));
            if !closes_turn {
                return None;
            }
            let thinking = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Thinking { thinking, .. } => Some(thinking.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("");
            let thinking = thinking.trim();
            (!thinking.is_empty()).then(|| thinking.to_string())
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoCompactionEvent {
    pub removed_message_count: usize,
    pub tokens_after: usize,
    pub token_estimate_source: CompactionTokenEstimateSource,
}

pub struct ConversationRuntime<C, T> {
    session: Session,
    api_client: C,
    tool_executor: T,
    permission_policy: PermissionPolicy,
    system_prompt: Vec<String>,
    max_iterations: usize,
    /// Wall-clock budget for one turn, or `None` for unlimited. Separate from
    /// `max_iterations` because the two runaway shapes are different: many cheap
    /// iterations, or few very slow ones.
    max_turn_duration: Option<std::time::Duration>,
    usage_tracker: UsageTracker,
    hook_runner: HookRunner,
    auto_compaction_input_tokens_threshold: u32,
    early_compaction: bool,
    context_compaction_estimated_tokens_threshold: usize,
    /// Prompt text and tool schemas are sent on every request but are not part
    /// of the persisted session. Include their estimated size in proactive
    /// compaction decisions so the local estimate tracks provider input more
    /// closely.
    context_overhead_estimated_tokens: usize,
    /// Non-tool-schema portion of `context_overhead_estimated_tokens` (system
    /// prompt plus any fixed additional overhead).
    base_context_overhead_estimated_tokens: usize,
    /// Per-tool serialized schema token estimates keyed by tool name. When
    /// dynamic tool routing is active, only the currently active tool subset is
    /// summed into `context_overhead_estimated_tokens`.
    tool_schema_tokens_by_name: BTreeMap<String, usize>,
    /// Fixed provider wrapper overhead when at least one tool schema is sent.
    tool_schema_wrapper_overhead_tokens: usize,
    schema_budget: Option<usize>,
    event_sink: Box<dyn EventSink>,
    /// Mail from other agents, folded into the turn between provider requests.
    /// See [`TurnInputSource`]. `None` leaves the loop exactly as it was.
    turn_input_source: Option<Box<dyn TurnInputSource>>,
    usage_listener: Option<Box<dyn FnMut(TokenUsage, Duration) + Send>>,
    /// Optional cheap-model client used to produce a real LLM summary when the
    /// session is compacted. Same concrete type as `api_client` (in practice a
    /// second `ExecutorClient` pointed at a small model). `None` falls back to
    /// the deterministic text-assembly summary.
    summarizer: Option<C>,
    /// A permanent provider/model rejection disables further summary calls in
    /// this runtime. The desktop also remembers it for the rest of the session.
    summarizer_circuit_open: bool,
    summarizer_failure_event_pending: bool,
    /// A summary request in this turn saw the turn cancelled. The compaction
    /// is abandoned with the session untouched, and the turn loop treats the
    /// flag as the Stop it was: the executor clears the process-wide interrupt
    /// when it reports one, so that flag alone may already read false.
    compaction_cancelled: bool,
    /// Stable identity used to coalesce concurrent attempts to summarize the
    /// same archived slice. Desktop supplies its real chat/session id; direct
    /// runtimes receive a process-unique fallback to avoid cross-session reuse.
    compaction_session_id: String,
    /// Whether to inject the in-band main-line reminder. See
    /// [`Self::maybe_focus_nudge`].
    focus_nudge_enabled: bool,
    /// Tool-call count in the current window at which the last reminder fired,
    /// so one long stretch is reminded periodically rather than every
    /// iteration. Cleared when a new user turn starts a fresh window.
    last_focus_nudge_tool_calls: Option<usize>,
    tool_recovery: crate::tool_recovery::ToolRecoveryState,
    /// Deterministic per-turn retrieval convergence and source-scope state.
    retrieval_guard: RetrievalGuard,
    /// Whether that state is consulted at all. See [`Self::without_retrieval_guard`].
    retrieval_guard_enabled: bool,
    /// A stopped desktop turn is rebuilt as a fresh runtime object. Preserve
    /// the already-locked research ledger for exactly its next user message
    /// when the caller has identified that message as a continuation.
    resume_retrieval_on_next_user_message: bool,
    /// Lets the desktop retain a session-scoped checkpoint after each
    /// canonicalized tool result, before a slow cancelled worker unwinds.
    retrieval_checkpoint_listener: Option<Box<dyn FnMut(RetrievalGuardCheckpoint) + Send>>,
    /// Presentation must receive the same post-guard result the next model
    /// request receives. The desktop attaches its UI projection here instead
    /// of publishing the raw executor output.
    tool_result_listener: Option<Box<dyn FnMut(&ContentBlock) + Send>>,
    /// Browser backend calls that timed out in this user turn. An exact retry
    /// is stopped before it begins; a changed, narrower request is still free
    /// to run.
    browser_timeout_requests: HashSet<String>,
    /// Optional per-turn model-visible subset of the full executable catalog.
    /// ToolSearch can expand it between provider iterations without widening
    /// the permission policy.
    dynamic_tool_routing: Option<DynamicToolRoutingState>,
    /// Deterministic novelty ledger for completed tool results in the current
    /// turn. It resets on each runtime turn and is independent of retrieval's
    /// domain-specific evidence protocol.
    evidence_ledger: EvidenceLedger,
    evidence_guard_mode: EvidenceGuardMode,
    evidence_observed_tool_uses: HashSet<String>,
    /// Tool results this turn whose evidence the ledger had not seen before:
    /// what counts as progress for the unfinished-plan check.
    evidence_new_tool_uses: HashSet<String>,
    request_context: crate::request_context::RequestContext,
}

/// A turn's model-visible tool projection, as the caller computes it.
#[derive(Debug, Clone, Default)]
pub struct DynamicToolRouting {
    /// Every name the executor is authorized to run this turn.
    pub catalog: BTreeSet<String>,
    /// The subset sent with the first provider request.
    pub active: BTreeSet<String>,
    /// Names the LRU may never evict.
    pub pinned: BTreeSet<String>,
    /// Hard ceiling on the live active set. `0` means "no ceiling".
    pub max_active: usize,
}

#[derive(Debug, Clone)]
struct DynamicToolRoutingState {
    catalog: BTreeSet<String>,
    active: BTreeSet<String>,
    pinned: BTreeSet<String>,
    max_active: usize,
    // Only initially visible tools can tie for "never used": activation
    // touches every new name. A larger position is cheaper to evict.
    initial_positions: BTreeMap<String, usize>,
    /// Monotonic use counter per tool; absent means "not used yet this turn".
    last_used: BTreeMap<String, u64>,
    tick: u64,
    /// Executed tools and deferred discoveries carry forward separately.
    used_this_turn: BTreeSet<String>,
    pending_next_turn: BTreeSet<String>,
    /// Only a targeted search that actually changes visibility spends this.
    search_expanded: bool,
}

impl DynamicToolRoutingState {
    fn touch(&mut self, name: &str) {
        self.tick += 1;
        self.last_used.insert(name.to_string(), self.tick);
    }

    #[cfg(test)]
    fn activate(&mut self, names: Vec<String>) -> (Vec<String>, Vec<String>) {
        self.activate_budgeted(names, &BTreeMap::new(), None)
    }

    /// Admit in request order up to the hard count cap. Pins and admitted
    /// names survive the soft token budget; evict only optional schemas.
    fn activate_budgeted(
        &mut self,
        names: Vec<String>,
        costs: &BTreeMap<String, usize>,
        budget: Option<usize>,
    ) -> (Vec<String>, Vec<String>) {
        let mut requested = self.pinned.clone();
        let mut activated = Vec::new();
        let mut expanded = names;
        if expanded.iter().any(|name| {
            matches!(name.as_str(), "spawn_agent" | "Agent") && self.catalog.contains(name)
        }) {
            expanded.extend(["followup_task", "wait_agent", "list_agents"].map(str::to_owned));
        }
        for name in expanded {
            if !self.catalog.contains(&name) || requested.contains(&name) {
                continue;
            }
            if self.max_active > 0 && requested.len() >= self.max_active {
                break;
            }
            requested.insert(name.clone());
            if self.active.insert(name.clone()) {
                self.pending_next_turn.remove(&name);
                activated.push(name.clone());
            }
            self.touch(&name);
        }
        if activated.is_empty() {
            return (activated, Vec::new());
        }
        let mut evicted = Vec::new();
        while (self.max_active > 0 && self.active.len() > self.max_active)
            || budget.is_some_and(|cap| {
                self.active
                    .iter()
                    .filter_map(|n| costs.get(n))
                    .sum::<usize>()
                    > cap
            })
        {
            let victim = self
                .active
                .iter()
                .filter(|name| !requested.contains(*name))
                .min_by(|left, right| {
                    self.last_used
                        .get(*left)
                        .copied()
                        .unwrap_or_default()
                        .cmp(&self.last_used.get(*right).copied().unwrap_or_default())
                        .then_with(|| {
                            self.initial_positions
                                .get(*right)
                                .cmp(&self.initial_positions.get(*left))
                        })
                        .then_with(|| left.cmp(right))
                })
                .cloned();
            let Some(victim) = victim else {
                break;
            };
            self.active.remove(&victim);
            self.last_used.remove(&victim);
            evicted.push(victim);
        }
        (activated, evicted)
    }
}

struct ScriptHost<'a, 'p, C, T> {
    runtime: &'a mut ConversationRuntime<C, T>,
    parent_id: &'a str,
    prompter: &'a mut Option<&'p mut dyn PermissionPrompter>,
    tool_calls: &'a mut usize,
}

impl<C: ApiClient, T: ToolExecutor> crate::data_script::Host for ScriptHost<'_, '_, C, T> {
    fn cancelled(&self) -> bool {
        self.runtime.cancellation_requested()
    }

    fn parent_id(&self) -> &str {
        self.parent_id
    }

    fn workspace(&self) -> Option<&std::path::Path> {
        self.runtime.tool_executor.script_workspace()
    }

    fn session(&self) -> &str {
        &self.runtime.compaction_session_id
    }

    fn allow_scratch(&self) -> bool {
        self.runtime.permission_policy.active_mode() != crate::PermissionMode::Prompt
            && self.runtime.hook_runner == HookRunner::default()
    }

    fn invoke(&mut self, calls: &[ScriptCall]) -> Vec<ScriptOutcome> {
        self.runtime.execute_script_wave(calls, self.prompter)
    }

    fn record(
        &mut self,
        tool: ScriptTool,
        index: usize,
        input: &str,
        table: Option<&str>,
        failed: bool,
    ) {
        *self.tool_calls = self.tool_calls.saturating_add(1);
        self.runtime.emit_event(EventType::DataScriptQuery {
            tool_name: tool.name().into(),
            parent_id: self.parent_id.to_owned(),
            child_id: tool.id(self.parent_id, index),
            input_hash: crate::content_revision(input.as_bytes()),
            is_error: failed,
            table_id: table.map(str::to_owned),
        });
    }
}

impl<C, T> ConversationRuntime<C, T>
where
    C: ApiClient,
    T: ToolExecutor,
{
    #[must_use]
    pub fn new(
        session: Session,
        api_client: C,
        tool_executor: T,
        permission_policy: PermissionPolicy,
        system_prompt: Vec<String>,
    ) -> Self {
        Self::new_with_features(
            session,
            api_client,
            tool_executor,
            permission_policy,
            system_prompt,
            RuntimeFeatureConfig::default(),
        )
    }

    #[must_use]
    pub fn new_with_features(
        session: Session,
        mut api_client: C,
        tool_executor: T,
        permission_policy: PermissionPolicy,
        system_prompt: Vec<String>,
        feature_config: RuntimeFeatureConfig,
    ) -> Self {
        let usage_tracker = UsageTracker::from_session(&session);
        let context_overhead_estimated_tokens = estimate_text_tokens(&system_prompt.join("\n\n"));
        let compaction_session_id = default_compaction_session_id();
        api_client.set_session_id(&compaction_session_id);
        Self {
            session,
            api_client,
            tool_executor,
            permission_policy,
            system_prompt,
            // Constants, not an environment read: this constructor runs on
            // every turn, and `std::env::var` racing another thread's
            // `set_var` is undefined behaviour. Surfaces that expose the
            // override apply it with the builder methods below.
            max_iterations: usize::MAX,
            max_turn_duration: None,
            usage_tracker,
            hook_runner: HookRunner::from_feature_config(&feature_config),
            auto_compaction_input_tokens_threshold: auto_compaction_threshold_from_env(),
            early_compaction: true,
            context_compaction_estimated_tokens_threshold: context_compaction_threshold_from_env(),
            context_overhead_estimated_tokens,
            base_context_overhead_estimated_tokens: context_overhead_estimated_tokens,
            tool_schema_tokens_by_name: BTreeMap::new(),
            tool_schema_wrapper_overhead_tokens: 0,
            schema_budget: None,
            event_sink: Box::new(NoopEventSink),
            turn_input_source: None,
            usage_listener: None,
            summarizer: None,
            summarizer_circuit_open: false,
            summarizer_failure_event_pending: false,
            compaction_cancelled: false,
            compaction_session_id,
            focus_nudge_enabled: focus_nudge_enabled_from_env(),
            last_focus_nudge_tool_calls: None,
            tool_recovery: crate::tool_recovery::ToolRecoveryState::default(),
            retrieval_guard: RetrievalGuard::default(),
            retrieval_guard_enabled: true,
            resume_retrieval_on_next_user_message: false,
            retrieval_checkpoint_listener: None,
            tool_result_listener: None,
            browser_timeout_requests: HashSet::new(),
            dynamic_tool_routing: None,
            evidence_ledger: EvidenceLedger::default(),
            evidence_guard_mode: evidence_guard_mode(),
            evidence_observed_tool_uses: HashSet::new(),
            evidence_new_tool_uses: HashSet::new(),
            request_context: Default::default(),
        }
    }

    /// Enable dynamic schema routing for this runtime. Every collection holds
    /// names from the already-authorized tool catalog; unknown active and
    /// pinned names are discarded defensively.
    #[must_use]
    pub fn with_dynamic_tool_routing(mut self, routing: DynamicToolRouting) -> Self {
        let DynamicToolRouting {
            catalog,
            mut active,
            mut pinned,
            max_active,
        } = routing;
        active.retain(|name| catalog.contains(name));
        pinned.retain(|name| active.contains(name));
        self.api_client.set_active_tools(Some(&active));
        self.dynamic_tool_routing = Some(DynamicToolRoutingState {
            catalog,
            active,
            pinned,
            max_active,
            initial_positions: BTreeMap::new(),
            last_used: BTreeMap::new(),
            tick: 0,
            used_this_turn: BTreeSet::new(),
            pending_next_turn: BTreeSet::new(),
            search_expanded: false,
        });
        self.refresh_context_overhead();
        self
    }

    #[must_use]
    pub fn with_evidence_guard_mode(mut self, mode: EvidenceGuardMode) -> Self {
        self.evidence_guard_mode = mode;
        self
    }

    /// Ephemeral recall and task-specific cues belong only to this turn.
    pub fn set_turn_context(&mut self, text: Option<String>) {
        self.request_context.turn = text.filter(|text| !text.trim().is_empty());
    }

    /// Reuse the original position only for an identical, freshly rendered
    /// catalog. Never put memory, task instructions or permissions here.
    pub fn set_catalog_context(&mut self, text: Option<String>, prior: Option<crate::CatalogAnchor>) {
        self.request_context.catalog = text.filter(|text| !text.trim().is_empty());
        self.request_context.anchor = prior;
    }

    #[must_use]
    pub fn catalog_anchor(&self) -> Option<crate::CatalogAnchor> {
        self.request_context.anchor
    }

    /// Turn off the retrieval guard for a runtime that has no retrieval tools.
    ///
    /// The guard classifies a turn from the user text and, on a candidate
    /// research turn, prefixes the answer with a coverage verdict. That is
    /// right for a research answer and wrong for a toolless utility turn whose
    /// prompt merely *quotes* a research request — chat-title and intent
    /// inference both quote one, and both need the bare model output. Such a
    /// turn cannot retrieve anything, so it has no coverage to declare.
    #[must_use]
    pub fn without_retrieval_guard(mut self) -> Self {
        self.retrieval_guard_enabled = false;
        self
    }

    /// Enable or disable the in-band main-line reminder. Defaults to the
    /// `ARIS_MAIN_LINE_CHECK` environment variable (on unless set to `off`,
    /// `0`, or `false`).
    #[must_use]
    pub fn with_focus_nudge(mut self, enabled: bool) -> Self {
        self.focus_nudge_enabled = enabled;
        self
    }

    /// Attach a cheap-model client to generate real LLM summaries on
    /// compaction. Without it, compaction uses the text-assembly summary.
    #[must_use]
    pub fn with_summarizer(mut self, summarizer: C) -> Self {
        let mut summarizer = summarizer;
        summarizer.set_session_id(&self.compaction_session_id);
        self.summarizer = Some(summarizer);
        self
    }

    /// Route provider requests under `routing_id` without changing the
    /// compaction identity. Independent single-turn tasks that belong to one
    /// job share it so gateways keep them on the account holding their cache.
    #[must_use]
    pub fn with_routing_session_id(mut self, routing_id: &str) -> Self {
        if !routing_id.trim().is_empty() {
            self.api_client.set_session_id(routing_id);
            if let Some(summarizer) = self.summarizer.as_mut() {
                summarizer.set_session_id(routing_id);
            }
        }
        self
    }

    /// See [`ApiClient::set_prompt_cache_prefix`].
    #[must_use]
    pub fn with_prompt_cache_prefix(mut self, enabled: bool) -> Self {
        self.api_client.set_prompt_cache_prefix(enabled);
        self
    }

    /// Scope only the main client. A summarizer has its own prompt and must
    /// never inherit the conversation's cache bucket, even on the same model.
    #[must_use]
    pub fn with_prompt_cache_scope(mut self, scope: u128) -> Self {
        self.api_client.set_prompt_cache_scope(scope);
        self
    }

    /// Attach the durable session identity used by compaction single-flight
    /// deduplication. Empty values keep the process-unique fallback.
    #[must_use]
    pub fn with_compaction_session_id(mut self, session_id: impl Into<String>) -> Self {
        let session_id = session_id.into();
        if !session_id.trim().is_empty() {
            self.api_client.set_session_id(&session_id);
            if let Some(summarizer) = self.summarizer.as_mut() {
                summarizer.set_session_id(&session_id);
            }
            self.compaction_session_id = session_id;
        }
        self
    }

    /// Attach an event sink for passive logging. Default is `NoopEventSink`.
    #[must_use]
    pub fn with_event_sink(mut self, sink: Box<dyn EventSink>) -> Self {
        self.event_sink = sink;
        self
    }

    /// Let other agents deliver mail into this conversation's turns. Without a
    /// source the runtime never looks for any.
    #[must_use]
    pub fn with_turn_input_source(mut self, source: Box<dyn TurnInputSource>) -> Self {
        self.turn_input_source = Some(source);
        self
    }

    /// Restore a research ledger for the next user message only. Callers must
    /// set this only for an explicit continuation of a cancelled task.
    #[must_use]
    pub fn with_retrieval_continuation(
        mut self,
        checkpoint: Option<RetrievalGuardCheckpoint>,
        resume: bool,
    ) -> Self {
        if resume {
            if let Some(checkpoint) = checkpoint {
                self.retrieval_guard.resume_from_checkpoint(&checkpoint);
                self.resume_retrieval_on_next_user_message = true;
            }
        }
        self
    }

    /// Restore an interrupted research ledger for a status/result report. The
    /// turn may read RetrievalLedger but the guard rejects every execution or
    /// mutation tool, so asking "any results?" cannot resume the search.
    #[must_use]
    pub fn with_retrieval_summary(
        mut self,
        checkpoint: Option<RetrievalGuardCheckpoint>,
        summarize: bool,
    ) -> Self {
        if summarize {
            if let Some(checkpoint) = checkpoint {
                self.retrieval_guard.resume_from_checkpoint(&checkpoint);
                self.retrieval_guard.prepare_summary();
                self.resume_retrieval_on_next_user_message = true;
            }
        }
        self
    }

    /// Receive the current research checkpoint after a canonical tool result.
    #[must_use]
    pub fn with_retrieval_checkpoint_listener(
        mut self,
        listener: impl FnMut(RetrievalGuardCheckpoint) + Send + 'static,
    ) -> Self {
        self.retrieval_checkpoint_listener = Some(Box::new(listener));
        self
    }

    /// One callback per provider response, before parsing, cancellation,
    /// tool execution or any later request can fail. Independent of tracing.
    #[must_use]
    pub fn with_usage_listener(mut self, listener: impl FnMut(TokenUsage, Duration) + Send + 'static) -> Self {
        self.usage_listener = Some(Box::new(listener));
        self
    }

    /// Receive each canonical tool result after retrieval guards and hooks
    /// have completed their transformations.
    #[must_use]
    pub fn with_tool_result_listener(
        mut self,
        listener: impl FnMut(&ContentBlock) + Send + 'static,
    ) -> Self {
        self.tool_result_listener = Some(Box::new(listener));
        self
    }

    #[must_use]
    pub fn retrieval_checkpoint(&self) -> Option<RetrievalGuardCheckpoint> {
        self.retrieval_guard.checkpoint()
    }

    #[must_use]
    pub fn with_max_iterations(mut self, max_iterations: usize) -> Self {
        self.max_iterations = max_iterations;
        self
    }

    /// Charge a review revision against its parent task instead of starting
    /// a fresh allowance. A zero remainder must not start another revision.
    pub fn charge_revision_budget(&mut self, iterations: usize, elapsed: Duration) -> bool {
        if self.max_iterations != usize::MAX {
            self.max_iterations = self.max_iterations.saturating_sub(iterations);
        }
        self.max_turn_duration = self.max_turn_duration.map(|limit| limit.saturating_sub(elapsed));
        self.max_iterations > 0 && !self.max_turn_duration.is_some_and(|limit| limit.is_zero())
    }

    /// Override the per-turn wall-clock budget. `None` disables it.
    #[must_use]
    pub fn with_max_turn_duration(mut self, duration: Option<std::time::Duration>) -> Self {
        self.max_turn_duration = duration;
        self
    }

    #[must_use]
    pub fn with_auto_compaction_input_tokens_threshold(mut self, threshold: u32) -> Self {
        self.auto_compaction_input_tokens_threshold = threshold;
        self
    }

    #[must_use]
    pub fn with_context_compaction_estimated_tokens_threshold(mut self, threshold: usize) -> Self {
        self.context_compaction_estimated_tokens_threshold = threshold.max(1);
        self
    }

    /// Keep the API prompt signal and the request estimate on one budget.
    #[must_use]
    pub fn with_compaction_budget(self, tokens: usize) -> Self {
        let tokens = tokens.max(1);
        self.with_context_compaction_estimated_tokens_threshold(tokens)
            .with_auto_compaction_input_tokens_threshold(u32::try_from(tokens).unwrap_or(u32::MAX))
    }

    /// Wait until the budget itself before summarizing during a tool loop.
    /// Provider rejection recovery remains independent of this preference.
    #[must_use]
    pub fn without_early_compaction(mut self) -> Self {
        self.early_compaction = false;
        self
    }

    /// Supply per-tool serialized schema token estimates so overhead tracking
    /// matches the actual active tool subset whenever dynamic tool routing is
    /// enabled, rather than counting every deferred tool in the full catalog.
    #[must_use]
    pub fn with_tool_schema_overhead_tokens(
        mut self,
        per_tool_tokens: BTreeMap<String, usize>,
        wrapper_overhead_tokens: usize,
    ) -> Self {
        self.tool_schema_tokens_by_name = per_tool_tokens;
        self.tool_schema_wrapper_overhead_tokens = wrapper_overhead_tokens;
        self.refresh_context_overhead();
        self
    }

    /// Break LRU ties from the tail of the first request's schema array.
    /// The caller supplies only the order, not visibility or permissions.
    #[must_use]
    pub fn with_initial_schema_order(mut self, order: Vec<String>) -> Self {
        if let Some(routing) = &mut self.dynamic_tool_routing {
            routing.initial_positions = order
                .into_iter()
                .filter(|name| routing.active.contains(name))
                .enumerate()
                .map(|(i, name)| (name, i))
                .collect();
        }
        self
    }

    #[must_use]
    pub fn with_schema_budget(mut self, budget: Option<usize>) -> Self {
        self.schema_budget = budget.map(|b| b.saturating_sub(self.tool_schema_wrapper_overhead_tokens));
        self
    }

    pub fn active_schema_names(&self) -> Option<&BTreeSet<String>> {
        self.dynamic_tool_routing.as_ref().map(|routing| &routing.active)
    }

    fn refresh_context_overhead(&mut self) {
        let tool_tokens = if self.tool_schema_tokens_by_name.is_empty() {
            0
        } else if let Some(routing) = &self.dynamic_tool_routing {
            let active_sum: usize = routing
                .active
                .iter()
                .filter_map(|name| self.tool_schema_tokens_by_name.get(name))
                .copied()
                .sum();
            let wrapper = if routing.active.is_empty() {
                0
            } else {
                self.tool_schema_wrapper_overhead_tokens
            };
            active_sum.saturating_add(wrapper)
        } else {
            let full_sum: usize = self.tool_schema_tokens_by_name.values().copied().sum();
            full_sum.saturating_add(self.tool_schema_wrapper_overhead_tokens)
        };
        self.context_overhead_estimated_tokens = self
            .base_context_overhead_estimated_tokens
            .saturating_add(tool_tokens);
    }

    pub fn run_turn(
        &mut self,
        user_input: impl Into<String>,
        prompter: Option<&mut dyn PermissionPrompter>,
    ) -> Result<TurnSummary, RuntimeError> {
        let user_text = user_input.into();
        self.run_turn_message(ConversationMessage::user_text(user_text), prompter)
    }

    pub fn run_turn_message(
        &mut self,
        user_message: ConversationMessage,
        prompter: Option<&mut dyn PermissionPrompter>,
    ) -> Result<TurnSummary, RuntimeError> {
        self.compaction_cancelled = false;
        self.emit_event(EventType::TurnStarted);
        let result = self.run_turn_message_inner(user_message, prompter).and_then(|summary| {
            if let Some(source) = self.turn_input_source.as_mut() { source.checkpoint(&self.session)?; }
            Ok(summary)
        });
        self.request_context.finish(&self.session, result.is_ok());
        let (outcome, last_message) = match &result {
            Ok(summary) => (summary.outcome.clone(), last_assistant_text(summary)),
            Err(error) if error.is_interrupted() => (TurnOutcome::Interrupted, None),
            Err(error) => (
                TurnOutcome::Failed {
                    message: error.to_string(),
                },
                None,
            ),
        };
        self.emit_event(EventType::TurnFinished {
            outcome,
            last_message,
        });
        result
    }

    fn emit_event(&mut self, event_type: EventType) {
        self.event_sink.emit(&RuntimeEvent {
            timestamp: now_iso8601(),
            session_id: String::new(),
            event_type,
        });
    }

    fn run_turn_message_inner(
        &mut self,
        mut user_message: ConversationMessage,
        mut prompter: Option<&mut dyn PermissionPrompter>,
    ) -> Result<TurnSummary, RuntimeError> {
        self.session.seal_uncertain_tool_calls();
        bound_incoming_user_message(&mut user_message);
        let user_text = user_message
            .blocks
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        // A bare "continue" resumes the earlier task, so its unfinished plan
        // is this turn's plan until the executor writes a new one. Read the
        // history before this message joins it.
        let carried_plan = if is_plan_continuation_request(&user_message) {
            TaskPlanCompletion::resume(&self.session)
        } else {
            TaskPlanCompletion::default()
        };
        self.request_context.begin(&self.session);
        self.session.messages.push(user_message);

        if self.resume_retrieval_on_next_user_message {
            self.resume_retrieval_on_next_user_message = false;
        } else if self.retrieval_guard_enabled {
            self.retrieval_guard.start_turn(&user_text);
        }

        // Emit user prompt event
        let is_slash = user_text.trim_start().starts_with('/');
        self.event_sink.emit(&RuntimeEvent {
            timestamp: now_iso8601(),
            session_id: String::new(),
            event_type: EventType::UserPrompt {
                preview: user_text,
                is_slash_command: is_slash,
            },
        });

        // A new user turn opens a fresh focus window, so the previous turn's
        // reminder must not suppress this turn's first one.
        self.last_focus_nudge_tool_calls = None;
        self.tool_recovery.reset();
        self.browser_timeout_requests.clear();
        self.evidence_ledger = EvidenceLedger::default();
        self.evidence_observed_tool_uses.clear();
        self.evidence_new_tool_uses.clear();
        if let Some(routing) = self.dynamic_tool_routing.as_mut() {
            // A non-desktop host may reuse a runtime across user turns.
            routing.used_this_turn.clear();
            routing.search_expanded = false;
            let pending = std::mem::take(&mut routing.pending_next_turn);
            if !pending.is_empty() {
                self.activate_tools(pending.into_iter().collect());
            }
        }

        let mut assistant_messages = Vec::new();
        let mut tool_results = Vec::new();
        let mut iterations = 0;
        let mut output_limit_continuations = 0;
        let mut context_overflow_retries = 0;
        let mut transient_request_retries = 0;
        let mut request_image_limit = MAX_REQUEST_IMAGES;
        let mut blank_response_continuations = 0;
        let mut task_plan_completion = carried_plan;
        let mut auto_compaction = None;
        let mut turn_tool_calls = 0_usize;
        let mut script_scratch = Scratch::default();
        let mut last_soft_checkpoint_tool_calls = 0_usize;
        let mut last_soft_checkpoint_tokens = 0_usize;
        let soft_checkpoint_tool_call_interval = soft_checkpoint_tool_call_interval_from_env();
        let soft_checkpoint_context_ratio = soft_checkpoint_context_ratio_from_env();
        let soft_checkpoint_token_growth_ratio = soft_checkpoint_token_growth_ratio_from_env();
        let turn_started = std::time::Instant::now();
        let mut progress = TurnProgress::default();
        let mut request_reminder: Option<String> = None;
        let mut delivery_checkpoint_active = false;
        let mut delivery_checkpoint_attempts = 0_usize;
        let mut delivery_save_calls = 0_usize;
        let mut delivery_notice_sent = false;
        let mut delivery_checkpoint_reason = None;
        let mut outcome = TurnOutcome::Completed;
        let mut answer_start = None;
        // Whether this turn is still working and may take delivered mail. It
        // closes once the model has produced visible answer text and reopens
        // only if the same turn then does more work (a tool call).
        let mut accepts_turn_input = true;
        // The model-facing view of old tool results is frozen for this turn.
        // New results are appended and may receive only deterministic local
        // projection; they never cause an older result to be folded later in
        // the same turn.
        let mut frozen_tool_result_views = BTreeMap::new();
        let mut tool_result_projection_frozen = false;

        loop {
            // Check for Ctrl+C or caller-provided cancellation between iterations.
            if self.cancellation_requested() {
                return Err(Self::interrupted_error());
            }
            if delivery_checkpoint_active
                && delivery_checkpoint_attempts >= MAX_DELIVERY_CHECKPOINT_ATTEMPTS
            {
                answer_start = None;
                let placeholder = ConversationMessage::assistant(vec![ContentBlock::Text {
                    text: DELIVERY_CHECKPOINT_PLACEHOLDER.to_string(),
                }]);
                self.session.messages.push(placeholder.clone());
                assistant_messages.push(placeholder);
                break;
            }
            iterations += 1;
            let iteration_budget_reached =
                !delivery_checkpoint_active && iterations > self.max_iterations;
            let duration_budget_reached = !delivery_checkpoint_active
                && self
                    .max_turn_duration
                    .is_some_and(|budget| turn_started.elapsed() >= budget);
            if iteration_budget_reached || duration_budget_reached {
                let reason = if iteration_budget_reached {
                    "iteration_budget"
                } else {
                    "duration_budget"
                };
                let checkpoint_tokens = self.estimated_request_tokens();
                self.event_sink.emit(&RuntimeEvent {
                    timestamp: now_iso8601(),
                    session_id: String::new(),
                    event_type: EventType::ContextCheckpoint {
                        reason: reason.to_string(),
                        iteration: iterations,
                        tool_calls: turn_tool_calls,
                        tokens_before: checkpoint_tokens,
                        tokens_after: checkpoint_tokens,
                        context_overhead_tokens: self.context_overhead_estimated_tokens,
                        removed_messages: 0,
                    },
                });
                delivery_checkpoint_active = true;
                delivery_checkpoint_reason = Some(reason.to_string());
                outcome = TurnOutcome::BudgetLimited;
                answer_start = None;
            }
            if delivery_checkpoint_active {
                delivery_checkpoint_attempts += 1;
            } else if let Some(audit) = progress.audit(turn_started.elapsed(), turn_tool_calls) {
                self.emit_event(audit);
            }

            // A delivery checkpoint is the turn wrapping up, so it takes no new
            // work either. Mail then stays queued for the next turn, as it does
            // after a final answer.
            if accepts_turn_input && !delivery_checkpoint_active {
                self.take_turn_inputs()?;
            }

            let mut estimated_tokens = self.estimated_request_tokens();
            if !self.early_compaction {
                // Try normal turn-aware preservation at the selected threshold
                // before the overflow path shortens tool history more aggressively.
                if estimated_tokens >= self.context_compaction_estimated_tokens_threshold {
                    if let Some(event) =
                        self.soft_checkpoint(iterations, turn_tool_calls, "context_budget")
                    {
                        estimated_tokens = event.tokens_after;
                        merge_auto_compaction_event(&mut auto_compaction, event);
                    }
                }
            } else if !delivery_checkpoint_active {
                let token_threshold = ((self.context_compaction_estimated_tokens_threshold as f64)
                    * soft_checkpoint_context_ratio)
                    .round() as usize;
                let token_growth = ((self.context_compaction_estimated_tokens_threshold as f64)
                    * soft_checkpoint_token_growth_ratio)
                    .round() as usize;
                // Both triggers need real context pressure. A tool-call count alone
                // says nothing about how full the window is: forty small calls on a
                // 1M-token model used to compact the whole session at a few percent
                // of its budget, discarding verbatim history for no gain.
                let under_pressure = estimated_tokens >= token_threshold.max(1);
                let calls_due = under_pressure
                    && turn_tool_calls.saturating_sub(last_soft_checkpoint_tool_calls)
                        >= soft_checkpoint_tool_call_interval;
                let tokens_due = turn_tool_calls > 0
                    && under_pressure
                    && (last_soft_checkpoint_tokens == 0
                        || estimated_tokens.saturating_sub(last_soft_checkpoint_tokens)
                            >= token_growth.max(1));
                if calls_due || tokens_due {
                    let reason = if calls_due {
                        "tool_call_interval"
                    } else {
                        "context_growth"
                    };
                    if let Some(event) = self.soft_checkpoint(iterations, turn_tool_calls, reason) {
                        estimated_tokens = event.tokens_after;
                        merge_auto_compaction_event(&mut auto_compaction, event);
                    }
                    last_soft_checkpoint_tool_calls = turn_tool_calls;
                    last_soft_checkpoint_tokens = estimated_tokens;
                }
            }

            if !self.compaction_cancelled
                && estimated_tokens >= self.context_compaction_estimated_tokens_threshold
            {
                if let Some(event) = self.shrink_over_budget_request() {
                    merge_auto_compaction_event(&mut auto_compaction, event);
                }
            }
            // A Stop that landed while a compaction above was summarizing ends
            // the turn here, not after a request for the uncompacted history.
            if self.compaction_cancelled {
                return Err(Self::interrupted_error());
            }

            let mut messages = self.session.messages.clone();
            // Use canonical indices before any request-only filtering.
            self.request_context.attach(&mut messages);
            project_legacy_delivery_controls(&mut messages);
            limit_request_images(&mut messages, request_image_limit);
            // Request copy only: the session keeps the full change echoes the
            // UI renders diffs from. Freeze the old model view once per turn;
            // recomputing folding on every provider iteration would rewrite an
            // already-sent prefix when a new batch of tool results arrives.
            if !tool_result_projection_frozen {
                frozen_tool_result_views =
                    crate::tool_result_projection::freeze_tool_result_views(&mut messages);
                tool_result_projection_frozen = true;
            } else {
                crate::tool_result_projection::apply_frozen_tool_result_views(
                    &mut messages,
                    &mut frozen_tool_result_views,
                );
            }
            crate::visible_reads::project(&mut messages);
            // Runtime instructions are not user history. Apply them only to
            // this request copy, including retries, never to the next turn.
            if delivery_checkpoint_active {
                messages.push(ConversationMessage::user_text(DELIVERY_CHECKPOINT_TOOL_RESULT));
            } else if let Some(note) = &request_reminder {
                if let Some(ContentBlock::ToolResult { output, .. }) = messages
                    .iter_mut()
                    .rev()
                    .take_while(|message| message.role != MessageRole::Assistant)
                    .flat_map(|message| message.blocks.iter_mut().rev())
                    .find(|block| matches!(block, ContentBlock::ToolResult { .. }))
                {
                    *output = append_tool_result_note(std::mem::take(output), note);
                }
            }
            let request = ApiRequest {
                system_prompt: self.system_prompt.clone(),
                messages,
            };
            let request_started = std::time::Instant::now();
            let events = match self.api_client.stream(request) {
                Ok(events) => events,
                // Safety limit: the provider rejected the request because the
                // prompt exceeds the model's context window. Our local token
                // estimate can sit well under the budget while the real window
                // is much smaller (small-context proxies/models), so the
                // proactive `shrink_over_budget_request` pass never fires.
                // Force-compact and retry instead of failing the whole turn.
                // Bounded so an irreducible single oversized turn still
                // surfaces the original error rather than looping forever.
                Err(error) if error.is_context_overflow() => {
                    context_overflow_retries += 1;
                    if context_overflow_retries > MAX_CONTEXT_OVERFLOW_RETRIES {
                        return Err(error);
                    }
                    match self.force_compact_for_overflow() {
                        Some(event) => {
                            if event.removed_message_count > 0 {
                                merge_auto_compaction_event(&mut auto_compaction, event);
                            }
                            continue;
                        }
                        None => return Err(error),
                    }
                }
                Err(error) if is_transient_runtime_error(&error) => {
                    transient_request_retries += 1;
                    if transient_request_retries > MAX_TRANSIENT_REQUEST_RETRIES {
                        // Last resort before failing the turn: some gateways
                        // relay an upstream context-window rejection as a bare
                        // 5xx whose body carries no context/length/token
                        // keyword at all, so `is_context_overflow` cannot see
                        // it and the strict branch above never fires. Measured
                        // on the new-api route (2026-07-25): a gpt-5.6 request
                        // at ~395k tokens returns HTTP 502
                        // `bad_response_status_code`, deterministically and
                        // identically on every retry. Escalate to a compaction
                        // only after the ordinary retries are exhausted and the
                        // request is genuinely large, so a passing upstream blip
                        // on a small session never costs the user context.
                        if is_opaque_gateway_failure(&error) && self.request_is_near_budget() {
                            context_overflow_retries += 1;
                            if context_overflow_retries <= MAX_CONTEXT_OVERFLOW_RETRIES {
                                if let Some(event) = self.force_compact_for_overflow() {
                                    if event.removed_message_count > 0 {
                                        merge_auto_compaction_event(&mut auto_compaction, event);
                                        transient_request_retries = 0;
                                        continue;
                                    }
                                }
                            }
                        }
                        return Err(error);
                    }
                    if is_timeout_runtime_error(&error) {
                        request_image_limit = request_image_limit.min(TIMEOUT_RETRY_REQUEST_IMAGES);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(350));
                    continue;
                }
                Err(error) => return Err(error),
            };
            transient_request_retries = 0;
            if let Some(listener) = self.usage_listener.as_mut() {
                // A stream may contain several cumulative usage updates.
                if let Some(usage) = events.iter().rev().find_map(|event| match event {
                    AssistantEvent::Usage(usage) => Some(*usage),
                    _ => None,
                }) {
                    listener(usage, request_started.elapsed());
                }
            }
            let (assistant_message, usage, stop_reason) = build_assistant_message(events)?;
            progress.model_step();
            request_reminder = None;
            if let Some(usage) = usage {
                self.usage_tracker.record(usage);
            }
            let pending_tool_uses = assistant_message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::ToolUse { id, name, input } => {
                        Some((id.clone(), name.clone(), input.clone()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            turn_tool_calls = turn_tool_calls.saturating_add(pending_tool_uses.len());
            if pending_tool_uses.is_empty() {
                // Visible answer text without a tool call: the user is already
                // reading it. Whatever arrives from here on belongs to the next
                // turn rather than to an answer that has been shown.
                if assistant_message_has_answer_text(&assistant_message) {
                    accepts_turn_input = false;
                }
            } else {
                // More work in the same turn: the next request is a fresh
                // chance to take what arrived while the tools ran.
                accepts_turn_input = true;
            }

            self.session.messages.push(assistant_message.clone());
            assistant_messages.push(assistant_message);

            if pending_tool_uses.is_empty() {
                if stop_reason
                    .as_deref()
                    .is_some_and(is_recoverable_stop_reason)
                {
                    answer_start.get_or_insert(assistant_messages.len() - 1);
                    output_limit_continuations += 1;
                    if output_limit_continuations > MAX_OUTPUT_LIMIT_CONTINUATIONS {
                        return Err(RuntimeError::new(format!(
                            "assistant output remained truncated after {MAX_OUTPUT_LIMIT_CONTINUATIONS} automatic continuation attempts"
                        )));
                    }
                    self.session.messages.push(ConversationMessage::user_text(
                        continuation_prompt(stop_reason.as_deref().unwrap_or("output_limit")),
                    ));
                    continue;
                }
                // Blank-output guard: the turn ended with no visible text,
                // thinking, or tool activity at all. This is the silent-stop
                // path — a whitespace-only reply, reasoning that came back
                // empty, a filtered/proxy `" "` finish, or a post-compaction
                // "nothing to add" reply. Rather than returning an empty
                // bubble with no error, nudge the model to respond; only after
                // repeated failure do we stop, and even then with a visible
                // explanation so the turn is never silent.
                if assistant_messages
                    .last()
                    .is_none_or(|message| !message_has_visible_output(message))
                {
                    blank_response_continuations += 1;
                    if blank_response_continuations > MAX_BLANK_RESPONSE_CONTINUATIONS {
                        answer_start = None;
                        if !delivery_checkpoint_active { outcome = TurnOutcome::Blocked; }
                        let placeholder =
                            ConversationMessage::assistant(vec![ContentBlock::Text {
                                text: BLANK_RESPONSE_PLACEHOLDER.to_string(),
                            }]);
                        self.session.messages.push(placeholder.clone());
                        assistant_messages.push(placeholder);
                        break;
                    }
                    self.session.messages.push(ConversationMessage::user_text(
                        blank_response_continuation_prompt(),
                    ));
                    continue;
                }
                if !delivery_checkpoint_active {
                    if let Some(check) = task_plan_completion.next_check() {
                        answer_start = None;
                        output_limit_continuations = 0;
                        self.session.messages.push(ConversationMessage::user_text(format!(
                            "{CONTINUATION_PROMPT_PREFIX} (incomplete_task_plan).\n{check}",
                        )));
                        accepts_turn_input = true;
                        continue;
                    }
                }
                if !delivery_checkpoint_active && task_plan_completion.has_pending() {
                    outcome = TurnOutcome::NeedsContinuation;
                }
                let answer_text = assistant_message_text(
                    assistant_messages
                        .last()
                        .expect("the current assistant message was just appended"),
                );
                let gate = if self.retrieval_guard_enabled {
                    self.retrieval_guard.gate_final_answer(&answer_text)
                } else {
                    RetrievalAnswerGate::Allow
                };
                match gate {
                    RetrievalAnswerGate::Allow => {}
                    // The retrieval guard no longer sends a drafted answer back
                    // for more verification. It labels the answer with the
                    // coverage the run established, which is why the only
                    // outcome left is a rewritten message.
                    RetrievalAnswerGate::Replace { answer } => {
                        self.session.messages.pop();
                        assistant_messages.pop();
                        let replacement =
                            ConversationMessage::assistant(vec![ContentBlock::Text {
                                text: answer,
                            }]);
                        self.session.messages.push(replacement.clone());
                        assistant_messages.push(replacement);
                    }
                }
                break;
            }

            // A tool step supersedes any partial prose before it. IDs need
            // only be unique inside one batch, not over a multi-hour turn.
            answer_start = None;
            output_limit_continuations = 0;
            blank_response_continuations = 0;
            self.evidence_observed_tool_uses.clear();
            self.evidence_new_tool_uses.clear();
            // After the checkpoint the model may save what it has, but not
            // restart work: calls that start new work, and any beyond the save
            // allowance, are answered with a refusal so provider history stays
            // valid. The saves themselves run through the ordinary path below.
            let mut checkpoint_refusals = Vec::new();
            let pending_tool_uses = if delivery_checkpoint_active {
                let mut allowed = Vec::new();
                for (tool_use_id, tool_name, input) in pending_tool_uses {
                    let refusal = if starts_new_work(&tool_name, &input) {
                        Some(DELIVERY_CHECKPOINT_NEW_WORK_REFUSED)
                    } else if delivery_save_calls >= MAX_DELIVERY_SAVE_CALLS {
                        Some(DELIVERY_CHECKPOINT_SAVES_USED)
                    } else {
                        None
                    };
                    match refusal {
                        Some(output) => checkpoint_refusals.push(ContentBlock::ToolResult {
                            tool_use_id,
                            tool_name,
                            output: output.to_string(),
                            is_error: true,
                        }),
                        None => {
                            delivery_save_calls += 1;
                            allowed.push((tool_use_id, tool_name, input));
                        }
                    }
                }
                allowed
            } else {
                pending_tool_uses
            };
            if pending_tool_uses.is_empty() && !checkpoint_refusals.is_empty() {
                let result_message = ConversationMessage {
                    role: MessageRole::Tool,
                    blocks: std::mem::take(&mut checkpoint_refusals),
                    usage: None,
                };
                if let Some(listener) = self.tool_result_listener.as_mut() {
                    for block in &result_message.blocks {
                        listener(block);
                    }
                }
                self.session.messages.push(result_message.clone());
                tool_results.push(result_message);
                continue;
            }

            // When the user cancels mid-tool-loop we must NOT throw away the
            // results of tools that already ran. Dropping them leaves the
            // freshly-pushed assistant message (which holds the `tool_use`
            // blocks) without matching `tool_result`s — a malformed history the
            // provider rejects on the next request, and the visible symptom the
            // user sees as "the model forgot it just read the file". Instead we
            // collect every executed result, synthesize an interrupted result
            // for the tool we were on plus any not-yet-reached tools (so every
            // `tool_use` is answered), flush the complete tool message into the
            // session, and only then surface the interrupt.
            // Persist tool intents before execution. A crash can then be
            // distinguished from an unstarted task without replaying effects.
            if let Some(source) = self.turn_input_source.as_mut() {
                source.checkpoint_step(&self.session)?;
            }
            let mut turn_tool_results = checkpoint_refusals;
            let mut all_evidence_refusals = !delivery_checkpoint_active;
            // How many of `turn_tool_results` the listener has already seen.
            // Results are announced as each group finishes, not once the whole
            // message is done: a slow call further down must not keep a
            // finished one looking "running" in the UI.
            let mut announced_tool_results = 0usize;
            let mut pending_iter = pending_tool_uses.into_iter().peekable();
            let mut interrupted = false;
            let mut browser_timeout_loop_stop = None;
            while let Some((tool_use_id, tool_name, input)) = pending_iter.next() {
                if self.cancellation_requested() {
                    turn_tool_results.push(Self::interrupted_tool_result(tool_use_id, tool_name));
                    for (tool_use_id, tool_name, _input) in pending_iter.by_ref() {
                        turn_tool_results
                            .push(Self::interrupted_tool_result(tool_use_id, tool_name));
                    }
                    interrupted = true;
                    break;
                }

                let first = ToolInvocation {
                    tool_use_id,
                    tool_name,
                    input,
                };
                let execution = if first.tool_name == "DataScript"
                    || self.retrieval_guard.requires_serial_tool_execution(&first.tool_name, &first.input)
                {
                    ToolExecution::Serial
                } else {
                    self.tool_executor.execution(&first.tool_name)
                };
                let mut group = vec![first];
                if execution == ToolExecution::Parallel {
                    while group.len() < MAX_PARALLEL_TOOL_BATCH
                        && pending_iter.peek().is_some_and(|(_, name, input)| {
                            name != "DataScript"
                                && self.tool_executor.execution(name) == ToolExecution::Parallel
                                && !self
                                    .retrieval_guard
                                    .requires_serial_tool_execution(name, input)
                        })
                    {
                        let (tool_use_id, tool_name, input) =
                            pending_iter.next().expect("peeked parallel tool call");
                        group.push(ToolInvocation {
                            tool_use_id,
                            tool_name,
                            input,
                        });
                    }
                }

                let mut ordered_blocks = vec![None; group.len()];
                let evidence_inputs = group
                    .iter()
                    .map(|invocation| (invocation.tool_use_id.clone(), invocation.input.clone()))
                    .collect::<HashMap<_, _>>();
                let mut executable = Vec::new();
                for (index, mut invocation) in group.into_iter().enumerate() {
                    match self.prepare_tool_invocation(
                        &mut invocation,
                        &mut prompter,
                        &mut browser_timeout_loop_stop,
                    ) {
                        Ok(hook) => {
                            all_evidence_refusals = false;
                            executable.push((index, invocation, hook));
                        }
                        Err(output) => {
                            // Only our own preflight can count as a refusal;
                            // never infer one from an executed tool's output.
                            all_evidence_refusals &= is_evidence_refusal(&output);
                            ordered_blocks[index] = Some(vec![ContentBlock::ToolResult {
                                tool_use_id: invocation.tool_use_id,
                                tool_name: invocation.tool_name,
                                output,
                                is_error: true,
                            }]);
                        }
                    }
                }

                let invocations = executable
                    .iter()
                    .map(|(_, invocation, _)| invocation.clone())
                    .collect::<Vec<_>>();
                if self.cancellation_requested() {
                    for (index, invocation, _) in executable {
                        ordered_blocks[index] = Some(vec![Self::interrupted_tool_result(
                            invocation.tool_use_id,
                            invocation.tool_name,
                        )]);
                    }
                    for blocks in ordered_blocks.into_iter().flatten() {
                        turn_tool_results.extend(blocks);
                    }
                    for (tool_use_id, tool_name, _input) in pending_iter.by_ref() {
                        turn_tool_results
                            .push(Self::interrupted_tool_result(tool_use_id, tool_name));
                    }
                    interrupted = true;
                    break;
                }
                // Publish scratch writes only after the parent post-hook succeeds.
                let mut staged_scratch = None;
                let mut results = match invocations.as_slice() {
                    [script] if script.tool_name == "DataScript" => {
                        let mut staged = script_scratch.clone();
                        let result = self.execute_data_script(
                            script, &mut prompter, &mut turn_tool_calls, &mut staged,
                        );
                        staged_scratch = Some(staged);
                        vec![result]
                    }
                    _ => {
                        if !invocations.is_empty() {
                            script_scratch = Scratch::default();
                        }
                        self.tool_executor.execute_output_batch(&invocations)
                    }
                }
                .into_iter();
                let mut group_interrupted = false;
                for (index, invocation, pre_hook_result) in executable {
                    let execution_result = results.next().unwrap_or_else(|| {
                        Err(ToolError::new(
                            "tool executor returned fewer batch results than requested",
                        ))
                    });
                    let interrupt_id = invocation.tool_use_id.clone();
                    let interrupt_name = invocation.tool_name.clone();
                    match self.finish_tool_invocation(
                        invocation,
                        &pre_hook_result,
                        execution_result,
                    ) {
                        Ok(blocks) => {
                            if let Some(staged) = staged_scratch.take() {
                                if matches!(
                                    blocks.first(),
                                    Some(ContentBlock::ToolResult { is_error: false, .. })
                                ) {
                                    script_scratch = staged;
                                }
                            }
                            ordered_blocks[index] = Some(blocks);
                        }
                        Err(error) if error.is_interrupted() => {
                            ordered_blocks[index] = Some(vec![Self::interrupted_tool_result(
                                interrupt_id,
                                interrupt_name,
                            )]);
                            group_interrupted = true;
                        }
                        Err(error) => {
                            ordered_blocks[index] = Some(vec![ContentBlock::ToolResult {
                                tool_use_id: interrupt_id,
                                tool_name: interrupt_name,
                                output: error.to_string(),
                                is_error: true,
                            }]);
                        }
                    }
                }
                for blocks in ordered_blocks.into_iter().flatten() {
                    for block in &blocks {
                        if let ContentBlock::ToolResult {
                            tool_use_id,
                            tool_name,
                            output,
                            is_error,
                        } = block
                        {
                            if self.evidence_observed_tool_uses.contains(tool_use_id) {
                                continue;
                            }
                            let input = evidence_inputs
                                .get(tool_use_id)
                                .map(String::as_str)
                                .unwrap_or("{}");
                            if self.observe_tool_evidence(tool_name, input, output, *is_error)
                                == Some(EvidenceNovelty::New)
                            {
                                self.evidence_new_tool_uses.insert(tool_use_id.clone());
                            }
                        }
                    }
                    turn_tool_results.extend(blocks);
                }
                // Publish earlier groups promptly; the final group is exposed
                // only after the matching tool results are checkpointed.
                if pending_iter.peek().is_some() {
                    announce_tool_results(
                        &mut self.tool_result_listener,
                        &turn_tool_results[announced_tool_results..],
                    );
                    announced_tool_results = turn_tool_results.len();
                }
                if group_interrupted || self.cancellation_requested() {
                    for (tool_use_id, tool_name, _input) in pending_iter.by_ref() {
                        turn_tool_results
                            .push(Self::interrupted_tool_result(tool_use_id, tool_name));
                    }
                    interrupted = true;
                    break;
                }
            }
            if !turn_tool_results.is_empty() {
                let mut advanced = false;
                for block in &turn_tool_results {
                    let novel = self.counts_as_progress(block);
                    if let ContentBlock::ToolResult { tool_name, output, is_error, .. } = block {
                        let refused = *is_error && is_evidence_refusal(output);
                        progress.observe_job(tool_name, if *is_error { "" } else { output }, refused);
                    }
                    task_plan_completion.observe(block, novel);
                    advanced |= novel && matches!(block,
                        ContentBlock::ToolResult { tool_name, is_error: false, .. }
                        if !matches!(tool_name.as_str(), "TodoWrite" | "ToolSearch"));
                }
                progress.observe_tools(advanced, all_evidence_refusals);
                let budget_notice = if delivery_checkpoint_active || delivery_notice_sent {
                    None
                } else {
                    self.delivery_notice(iterations, turn_started.elapsed())
                };
                if budget_notice.is_some() {
                    delivery_notice_sent = true;
                    request_reminder = budget_notice;
                } else if !delivery_checkpoint_active {
                    request_reminder = progress.take_reminder().map(str::to_owned);
                }
                // Carried on the last tool result rather than as its own
                // message: a `Tool` message converts to an Anthropic `user`
                // message, so a separate user message here would send two in a
                // row, and a bare text block on a `Tool` message is dropped
                // outright by the OpenAI converters. Appending to the output
                // reuses the path hook feedback already travels, which every
                // executor carries.
                let nudge = [
                    (self.evidence_guard_mode != EvidenceGuardMode::Off)
                        .then(|| self.evidence_ledger.take_nudge())
                        .flatten(),
                    self.maybe_focus_nudge(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n\n");
                // Keep runtime reminders out of user-facing tool receipts.
                let original_results = (!nudge.is_empty() && self.tool_result_listener.is_some())
                    .then(|| turn_tool_results[announced_tool_results..].to_vec());
                if !nudge.is_empty() {
                    if let Some(ContentBlock::ToolResult { output, .. }) = turn_tool_results
                        .iter_mut()
                        .rev()
                        .find(|block| matches!(block, ContentBlock::ToolResult { .. }))
                    {
                        *output = append_tool_result_note(std::mem::take(output), &nudge);
                    }
                }
                let result_message = ConversationMessage {
                    role: MessageRole::Tool,
                    blocks: turn_tool_results,
                    usage: None,
                };
                self.session.messages.push(result_message.clone());
                // Do not wait for the next model iteration: Stop can arrive
                // as soon as the renderer sees a completed write. A cancelled
                // owner can still save via the controller's guarded error path.
                if let Some(source) = self.turn_input_source.as_mut() {
                    if let Err(error) = source.checkpoint_step(&self.session) {
                        if !interrupted && !self.cancellation_requested() {
                            return Err(error);
                        }
                        interrupted = true;
                    }
                }
                let receipts = original_results.as_deref()
                    .unwrap_or(&result_message.blocks[announced_tool_results..]);
                announce_tool_results(&mut self.tool_result_listener, receipts);
                tool_results.push(result_message);
            }
            if let Some(message) = browser_timeout_loop_stop {
                return Err(RuntimeError::new(message));
            }
            // The interrupted turn is now fully recorded in the session
            // (assistant tool_use + complete tool_result message); surface the
            // interrupt to the caller.
            if interrupted {
                return Err(Self::interrupted_error());
            }
            if !delivery_checkpoint_active && (progress.stuck_on_refusals() || progress.stalled()) {
                outcome = TurnOutcome::Blocked;
                let explanation = if progress.waiting_on_job() {
                    outcome = TurnOutcome::NeedsContinuation;
                    "Paused polling: the last JobStatus reported a running job. Check its progress on the Tasks page before resuming."
                } else if progress.stuck_on_refusals() {
                    "Paused: repeated tool requests were all refused. Change approach before resuming."
                } else {
                    "Paused: repeated tool steps produced no new successful evidence. Check outstanding work, permissions or background jobs before resuming."
                };
                let message = ConversationMessage::assistant(vec![ContentBlock::Text {
                    text: explanation.into(),
                }]);
                self.session.messages.push(message.clone());
                assistant_messages.push(message);
                break;
            }
        }

        if let Some(event) = self.maybe_auto_compact() {
            merge_auto_compaction_event(&mut auto_compaction, event);
        }

        Ok(TurnSummary {
            assistant_messages,
            tool_results,
            iterations,
            usage: self.usage_tracker.cumulative_usage(),
            auto_compaction,
            delivery_checkpoint: delivery_checkpoint_reason,
            outcome,
            answer_start,
        })
    }

    pub fn compact(&mut self, mut config: CompactionConfig) -> CompactionResult {
        // Token/turn-aware preservation for non-overflow compaction: preserve
        // the newest slice of the budget (bounded by the session's own size so a
        // small manual compaction still removes something) and never fewer than
        // the last two user turns. Overflow keeps its aggressive message tail.
        if config.source != crate::compact::CompactionSource::Overflow
            && config.preserve_target_tokens.is_none()
        {
            config.preserve_target_tokens = Some(self.compaction_preserve_target_tokens());
        }
        if self.compaction_cancelled {
            return self.uncompacted_result();
        }
        let Some(plan) = plan_compaction(&self.session, &config) else {
            return self.uncompacted_result();
        };
        let require_shrink = config.source == crate::compact::CompactionSource::Auto
            && !self.early_compaction;
        self.compact_planned(config, plan, require_shrink)
    }

    fn compact_planned(
        &mut self,
        config: CompactionConfig,
        plan: crate::compact::CompactionPlan,
        require_shrink: bool,
    ) -> CompactionResult {
        let overflow = config.source == crate::compact::CompactionSource::Overflow;
        // A minimal pinned block for the overflow path — bounded to a share of
        // the shrink budget (never more than half when the budget is comfortable,
        // with a small floor so the latest request still survives a tiny budget)
        // so it keeps the active task without re-inflating the emergency shrink.
        let overflow_pinned = if overflow {
            let budget = fallback_summary_content_budget(&plan);
            let pin_cap = (budget / 2).max(OVERFLOW_MIN_PIN_CHARS);
            crate::compact::minimal_pinned_block(&plan.removed, pin_cap)
        } else {
            None
        };

        let summarizing = self.summarizer.is_some();
        if summarizing {
            self.emit_event(EventType::CompactionProgress {
                phase: CompactionPhase::Started,
            });
        }
        let llm_summary = self.llm_summarize(
            &plan.removed,
            config.instruction.as_deref(),
            overflow_pinned.as_deref(),
            overflow,
        );
        if summarizing {
            self.emit_event(EventType::CompactionProgress {
                phase: CompactionPhase::Finished,
            });
        }
        // Stopped mid-summary: keep the session exactly as it was. A
        // deterministic summary here would replace history that the next turn
        // can still summarize properly.
        if self.compaction_cancelled {
            return self.uncompacted_result();
        }
        let (mut summary, summary_source, summary_output_tokens) = if let Some((summary, usage)) =
            llm_summary
        {
            (summary, CompactionSummarySource::Llm, usage)
        } else {
            // Name the cause while it is still known. "No summarizer model was
            // resolved" issues no request, so downstream a wire log cannot tell
            // it apart from a provider failure — and the user only sees a
            // summary that reads like scraped terminal output.
            let reason = if self.summarizer_failure_event_pending {
                self.summarizer_failure_event_pending = false;
                "summarizer_model_unavailable"
            } else if self.summarizer_circuit_open {
                "summarizer_circuit_open"
            } else if self.summarizer.is_none() {
                "no_summarizer_model_configured"
            } else {
                "summarizer_call_failed"
            };
            self.event_sink.emit(&RuntimeEvent {
                timestamp: now_iso8601(),
                session_id: String::new(),
                event_type: EventType::CompactionSummaryFallback {
                    reason: reason.to_string(),
                },
            });
            let summary = summarize_messages(&plan.removed);
            let summary = if overflow {
                let reserve = overflow_pinned
                    .as_ref()
                    .map_or(0, |block| block.chars().count());
                bound_fallback_summary(
                    summary,
                    fallback_summary_content_budget(&plan).saturating_sub(reserve),
                )
            } else {
                summary
            };
            (summary, CompactionSummarySource::Fallback, None)
        };

        // Guarantee the pinned critical facts survive verbatim. Overflow uses the
        // minimal budget-reserved block; every other path uses the full block.
        // The provider-reported summary tokens predate this injection, so pass
        // the added text's cost to the assembler separately (keeping the reported
        // `summary_output_tokens` pure) so `tokens_after` is not underestimated.
        let before_tokens = estimate_text_tokens(&summary);
        if overflow {
            if let Some(block) = &overflow_pinned {
                summary = crate::compact::insert_pinned_block(summary, block);
            }
        } else {
            summary = crate::compact::inject_pinned_context(summary, &plan.removed);
        }
        let extra_summary_tokens = estimate_text_tokens(&summary).saturating_sub(before_tokens);

        let result = assemble_compacted_session_with_usage(
            &self.session,
            summary,
            summary_source,
            summary_output_tokens,
            extra_summary_tokens,
            &plan,
        );
        // Compare like-for-like estimates before touching the session, its
        // archive or the provider cache. Provider usage omits some injected text.
        if require_shrink && estimate_session_tokens(&result.compacted_session) >= plan.tokens_before {
            return self.uncompacted_result();
        }
        self.request_context.compacted(result.removed_message_count);
        self.session = result.compacted_session.clone();
        self.api_client
            .on_session_compacted(result.removed_message_count);
        result
    }

    /// The result of a compaction that removed nothing.
    fn uncompacted_result(&self) -> CompactionResult {
        let tokens = estimate_session_tokens(&self.session);
        CompactionResult {
            summary: String::new(),
            formatted_summary: String::new(),
            compacted_session: self.session.clone(),
            removed_message_count: 0,
            preserved_message_count: self.session.messages.len(),
            tokens_before: tokens,
            tokens_after: tokens,
            summary_source: CompactionSummarySource::Skipped,
            summary_output_tokens: None,
            token_estimate_source: CompactionTokenEstimateSource::Heuristic,
        }
    }

    #[must_use]
    pub fn estimated_tokens(&self) -> usize {
        estimate_session_tokens(&self.session)
    }

    #[must_use]
    pub fn usage(&self) -> &UsageTracker {
        &self.usage_tracker
    }

    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    #[must_use]
    pub fn into_session(self) -> Session {
        self.session
    }

    fn cancellation_requested(&self) -> bool {
        crate::is_interrupted() || self.compaction_cancelled || self.tool_executor.is_cancelled()
    }

    /// Fold everything the source has ready into the session as one message,
    /// one block per delivery, so the next provider request carries it.
    fn take_turn_inputs(&mut self) -> Result<(), RuntimeError> {
        let Some(source) = self.turn_input_source.as_mut() else {
            return Ok(());
        };
        let inputs = source.take_ready();
        if inputs.is_empty() {
            return source.checkpoint_step(&self.session);
        }
        let mut message = ConversationMessage {
            role: MessageRole::User,
            blocks: inputs
                .iter()
                .map(|input| ContentBlock::Text {
                    text: render_turn_input(input),
                })
                .collect(),
            usage: None,
        };
        // The sender is another model, so its text is bounded the way a
        // user-typed message is.
        bound_incoming_user_message(&mut message);
        self.session.messages.push(message);
        source.checkpoint_step(&self.session)
    }

    fn interrupted_error() -> RuntimeError {
        if crate::is_interrupted() {
            crate::clear_interrupt();
        }
        RuntimeError::new(INTERRUPTED_MESSAGE)
    }

    // Both model calls and DataScript queries must pass the same guards in
    // the same order. No child gets its own provider message or UI card.
    fn prepare_tool_invocation(
        &mut self,
        invocation: &mut ToolInvocation,
        prompter: &mut Option<&mut dyn PermissionPrompter>,
        browser_timeout_loop_stop: &mut Option<String>,
    ) -> Result<HookRunResult, String> {
        if self
            .browser_timeout_requests
            .contains(&browser_timeout_request_key(
                &invocation.tool_name,
                &invocation.input,
            ))
        {
            let message = browser_timeout_loop_message(&invocation.tool_name);
            *browser_timeout_loop_stop = Some(message.clone());
            return Err(message);
        }
        if let Some(blocked) = (self.evidence_guard_mode == EvidenceGuardMode::Block)
            .then(|| {
                self.evidence_ledger
                    .block_repeated_invocation(&invocation.tool_name, &invocation.input)
            })
            .flatten()
        {
            return Err(serde_json::to_string_pretty(&serde_json::json!({
                "status": "blocked",
                "reason": "no_new_evidence_loop",
                "message": blocked.message,
                "consecutiveNoNewEvidence": blocked.consecutive_no_new,
                "identicalInvocations": blocked.identical_invocations,
                "identicalOutcomes": blocked.identical_outcomes,
            }))
            .unwrap_or_else(|_| blocked.message));
        }
        // Read the compiled provider identity before borrowing the
        // guard mutably; only the executor knows the compiler.
        let provider_fingerprint = self
            .tool_executor
            .provider_request_fingerprint(&invocation.tool_name, &invocation.input);
        match self.retrieval_guard.before_tool_with_fingerprint(
            &invocation.tool_name,
            &invocation.input,
            provider_fingerprint.as_deref(),
        ) {
            RetrievalPreflight::Execute { input } => invocation.input = input,
            RetrievalPreflight::Block { output } => {
                self.retrieval_guard.observe_blocked_tool();
                return Err(output);
            }
        }
        if let Some(output) = self
            .tool_recovery
            .before_tool(&invocation.tool_name, &invocation.input)
        {
            return Err(output);
        }
        let permission_outcome = if let Some(prompt) = prompter.as_mut() {
            self.permission_policy.authorize(
                &invocation.tool_name,
                &invocation.input,
                Some(*prompt),
            )
        } else {
            self.permission_policy
                .authorize(&invocation.tool_name, &invocation.input, None)
        };
        if let PermissionOutcome::Deny { reason } = permission_outcome {
            return Err(reason);
        }
        let hook = self
            .hook_runner
            .run_pre_tool_use(&invocation.tool_name, &invocation.input);
        if hook.is_denied() {
            let message = format!("PreToolUse hook denied tool `{}`", invocation.tool_name);
            return Err(format_hook_message(&hook, &message));
        }
        Ok(hook)
    }

    fn execute_data_script(
        &mut self,
        parent: &ToolInvocation,
        prompter: &mut Option<&mut dyn PermissionPrompter>,
        tool_calls: &mut usize,
        scratch: &mut Scratch,
    ) -> Result<ToolOutput, ToolError> {
        // Even Allow/DangerFullAccess cannot enable a script in another
        // surface (Reviewer, plugin, computer, autonomous workflow, etc.).
        if !self.permission_policy.registered("DataScript")
            || !ScriptTool::ALL.iter().any(|tool| {
                self.permission_policy.required_mode_for(tool.name()) == crate::PermissionMode::ReadOnly
            })
        {
            return Err(ToolError::new(
                "DataScript and a read-only child must both be enabled",
            ));
        }
        self.tool_executor.begin_data_script(&parent.tool_use_id)?;
        crate::data_script::run(
            &parent.input,
            &mut ScriptHost {
                runtime: self,
                parent_id: &parent.tool_use_id,
                prompter,
                tool_calls,
            },
            scratch,
        )
    }

    fn execute_script_wave(
        &mut self,
        calls: &[ScriptCall],
        prompter: &mut Option<&mut dyn PermissionPrompter>,
    ) -> Vec<ScriptOutcome> {
        // Authorize every logical call, including duplicates. Only identical
        // post-preflight requests in this wave can share a native execution.
        let mut unique = Vec::new();
        let mut slots = HashMap::new();
        let mut prepared = Vec::new();
        for original in calls {
            let mut call = original.clone();
            let tool = call.tool;
            let input = &original.invocation.input;
            let hook = original.scoped(|| {
                let allowed = |name: &str| {
                    self.permission_policy.required_mode_for(name)
                        == crate::PermissionMode::ReadOnly
                };
                if !allowed(tool.name()) || !tool.permitted_children(input, allowed) {
                    return Err(ToolError::new("script child not registered as read-only"));
                }
                if self.cancellation_requested() {
                    return Err(ToolError::interrupted_by_user());
                }
                if crate::data_script::deadline_reached() {
                    return Err(ToolError::timed_out("DataScript deadline"));
                }
                let hook = self
                    .prepare_tool_invocation(&mut call.invocation, prompter, &mut None)
                    .map_err(|reason| {
                        self.observe_tool_evidence(tool.name(), input, &reason, true);
                        ToolError::new(reason)
                    })?;
                if call.invocation.input != *input {
                    return Err(ToolError::new("script input changed after validation"));
                }
                let key = (tool.name(), input.as_str());
                if call.mergeable() {
                    if let Some(&slot) = slots.get(&key) {
                        return Ok((hook, slot, true));
                    }
                    slots.insert(key, unique.len());
                }
                unique.push(call.clone());
                Ok((hook, unique.len() - 1, false))
            });
            prepared.push((call, hook));
        }
        let outputs = self.tool_executor.execute_script_batch(&unique);
        prepared
            .into_iter()
            .map(|(call, admission)| match admission {
                Err(error) => ScriptOutcome {
                    result: Err(error),
                    executed: false,
                    shared: false,
                },
                Ok((hook, slot, shared)) => {
                    let result = outputs
                        .get(slot)
                        .cloned()
                        .unwrap_or_else(|| Err(ToolError::new("missing script result")));
                    let result = call.scoped(|| {
                        self.finish_script_child(call.invocation.clone(), &hook, result)
                    });
                    ScriptOutcome {
                        result,
                        executed: !shared,
                        shared,
                    }
                }
            })
            .collect()
    }

    fn finish_script_child(
        &mut self,
        call: ToolInvocation,
        hook: &HookRunResult,
        result: Result<ToolOutput, ToolError>,
    ) -> Result<String, ToolError> {
        // Pass only the validated JSON page to JS. Hook annotations belong
        // to the host. In particular never give it the payload of a denial.
        let page = result.as_ref().ok().map(|out| out.text.clone());
        let blocks = self.finish_tool_invocation(call, hook, result)?;
        match blocks.first() {
            Some(ContentBlock::ToolResult {
                is_error: false, ..
            }) => page.ok_or_else(|| ToolError::new("missing script result")),
            Some(ContentBlock::ToolResult { output, .. }) if page.is_none() => {
                Err(ToolError::new(output))
            }
            _ => Err(ToolError::new("script child failed or was blocked by a hook")),
        }
    }

    fn finish_tool_invocation(
        &mut self,
        invocation: ToolInvocation,
        pre_hook_result: &HookRunResult,
        execution_result: Result<ToolOutput, ToolError>,
    ) -> Result<Vec<ContentBlock>, ToolError> {
        let ToolInvocation {
            tool_use_id,
            tool_name,
            input,
        } = invocation;
        self.note_dynamic_tool_use(&tool_name);
        let (tool_output, mut is_error) = match execution_result {
            // `Ok` means the tool ran, not that the work succeeded: a non-zero
            // exit or a raised cell comes back here as a successful call whose
            // payload describes a failure. Classify rather than rewrite, so
            // stdout — often where the diagnostic actually is — survives.
            // Surfaces that already classified (desktop Chat converts before
            // returning) arrive on the `Err` arm and are unaffected.
            Ok(tool_output) => {
                let tool_output =
                    crate::pdf_render::lift_pdf_page_media(&tool_name, tool_output);
                let is_error = tool_output.reported_error
                    || crate::tool_outcome::tool_output_reports_failure(
                        &tool_name,
                        &tool_output.text,
                    );
                (tool_output, is_error)
            }
            Err(error) if error.is_interrupted() => return Err(error),
            Err(error) => (
                ToolOutput {
                    text: error.to_string(),
                    media: Vec::new(),
                    reported_error: true,
                    evidence_text: None,
                },
                true,
            ),
        };
        let evidence_output = tool_output
            .evidence_text
            .as_deref()
            .unwrap_or(&tool_output.text)
            .to_string();
        let mut output = self
            .tool_recovery
            .observe(&tool_name, &input, tool_output.text, is_error);
        // The same identity `before_tool` keyed on, so a transient failure
        // releases the exact entry it reserved and the retry is not refused as
        // a duplicate.
        let provider_fingerprint = self
            .tool_executor
            .provider_request_fingerprint(&tool_name, &input);
        output = self.retrieval_guard.observe_tool_with_fingerprint(
            &tool_name,
            &input,
            output,
            is_error,
            provider_fingerprint.as_deref(),
        );
        if let Some(checkpoint) = self.retrieval_guard.checkpoint() {
            if let Some(listener) = self.retrieval_checkpoint_listener.as_mut() {
                listener(checkpoint);
            }
        }
        // `read_file` on a recognized image format returns a JSON blob carrying
        // the base64 payload. Hooks and char-bounding operate on a short summary;
        // the raw image is reattached as its own content block below.
        let read_file_image = ((tool_name == "read_file" || tool_name == "ReadMediaFile")
            && !is_error)
            .then(|| parse_read_file_image(&output))
            .flatten();
        if let Some(image) = &read_file_image {
            output = read_file_image_summary(image);
        }
        output = merge_hook_feedback(pre_hook_result.messages(), output, false);

        let post_hook_result = self
            .hook_runner
            .run_post_tool_use(&tool_name, &input, &output, is_error);
        if post_hook_result.is_denied() {
            is_error = true;
        }
        output = merge_hook_feedback(
            post_hook_result.messages(),
            output,
            post_hook_result.is_denied(),
        );
        if tool_name == "ToolSearch" && !is_error {
            output = self.activate_tool_search_matches(&input, output);
        }
        // A PDF whose text layer is missing or damaged names `read_pdf_pages`
        // as the way forward. Defer its schema to the next user turn instead
        // of cutting the provider's schema head in the middle of this turn.
        if !is_error
            && matches!(tool_name.as_str(), "read_file" | "read_files")
            && crate::pdf_text::output_needs_page_view(&output)
        {
            let deferred = self.defer_tools([crate::pdf_render::READ_PDF_PAGES_TOOL.to_string()]);
            if !deferred.is_empty() {
                output.push_str("\n\nRuntime: read_pdf_pages will be available next turn.");
            }
        }
        if self.observe_tool_evidence(&tool_name, &input, &evidence_output, is_error)
            == Some(EvidenceNovelty::New)
        {
            self.evidence_new_tool_uses.insert(tool_use_id.clone());
        }
        self.evidence_observed_tool_uses.insert(tool_use_id.clone());
        if read_file_image.is_none() && !crate::data_script::workspace_active() {
            let artifact_threshold = self.tool_output_artifact_threshold_chars();
            let artifact = crate::tool_output_artifact::ensure_tool_output_artifact(
                &tool_use_id,
                &tool_name,
                &evidence_output,
                &output,
                artifact_threshold,
            );
            output = match artifact {
                Some(artifact) => crate::tool_output_artifact::project_tool_output(
                    output,
                    &artifact,
                    artifact_threshold,
                ),
                None => bound_tool_result(output, MAX_TOOL_RESULT_CHARS),
            };
        }

        let media = normalize_tool_media(tool_output.media);

        if is_error && is_browser_backend_timeout(&output) {
            self.browser_timeout_requests
                .insert(browser_timeout_request_key(&tool_name, &input));
        }

        if tool_name == "Skill" {
            let skill_name = serde_json::from_str::<serde_json::Value>(&input)
                .ok()
                .and_then(|value| {
                    value
                        .get("skill")
                        .and_then(|skill| skill.as_str().map(String::from))
                })
                .unwrap_or_default();
            let skill_args = serde_json::from_str::<serde_json::Value>(&input)
                .ok()
                .and_then(|value| {
                    value
                        .get("args")
                        .and_then(|args| args.as_str().map(String::from))
                })
                .unwrap_or_default();
            self.event_sink.emit(&RuntimeEvent {
                timestamp: now_iso8601(),
                session_id: String::new(),
                event_type: EventType::SkillInvoke {
                    skill_name,
                    args: skill_args,
                },
            });
        }
        self.event_sink.emit(&RuntimeEvent {
            timestamp: now_iso8601(),
            session_id: String::new(),
            event_type: EventType::ToolCall {
                tool_name: tool_name.clone(),
                input_summary: if crate::data_script::workspace_active()
                    || matches!(tool_name.as_str(), "DataScript" | "DataQuery")
                {
                    crate::content_revision(input.as_bytes())
                } else {
                    input.chars().take(200).collect()
                },
                is_error,
            },
        });

        let mut blocks = vec![ContentBlock::ToolResult {
            tool_use_id,
            tool_name,
            output,
            is_error,
        }];
        if !is_error {
            if let Some(image) = read_file_image {
                blocks.push(ContentBlock::Image {
                    media_type: image.media_type,
                    data: image.base64,
                });
            }
            blocks.extend(media.into_iter().map(|media| match media {
                ToolMedia::Image { media_type, data } => ContentBlock::Image { media_type, data },
            }));
        } else {
            // Keep diagnostic screenshots available even when the MCP tool
            // reports an assertion/error status. The text channel remains
            // marked as an error, but visual evidence is still actionable.
            blocks.extend(media.into_iter().map(|media| match media {
                ToolMedia::Image { media_type, data } => ContentBlock::Image { media_type, data },
            }));
        }
        Ok(blocks)
    }

    /// Publish catalog tools' schemas for the following requests. Returns
    /// `(activated, evicted)`; empty when dynamic routing is off.
    fn activate_tools(&mut self, names: Vec<String>) -> (Vec<String>, Vec<String>) {
        let Some(routing) = self.dynamic_tool_routing.as_mut() else {
            return (Vec::new(), Vec::new());
        };
        let (activated, evicted) =
            routing.activate_budgeted(names, &self.tool_schema_tokens_by_name, self.schema_budget);
        if activated.is_empty() && evicted.is_empty() {
            return (activated, evicted);
        }
        // Both provider adapters project their *current* native definitions by
        // name. Never install a schema supplied by a tool result or prior turn.
        self.api_client.set_active_tools(Some(&routing.active));
        let active_tool_count = routing.active.len();
        self.refresh_context_overhead();
        self.event_sink.emit(&RuntimeEvent {
            timestamp: now_iso8601(),
            session_id: String::new(),
            event_type: EventType::ToolRoutingChanged {
                activated: activated.clone(),
                deactivated: evicted.clone(),
                active_tool_count,
            },
        });
        (activated, evicted)
    }

    /// A broad ranking is not a request to load every candidate. Publish at
    /// most one targeted expansion per turn, before the next provider request.
    fn activate_tool_search_matches(&mut self, input: &str, output: String) -> String {
        use serde_json::{json, Value};
        let Some(routing) = self.dynamic_tool_routing.as_ref() else {
            return output;
        };
        // Successful hooks can append feedback after the JSON. Inspect the
        // receipt only after all policy decisions; preserve the feedback verbatim.
        let mut records = serde_json::Deserializer::from_str(&output).into_iter::<Value>();
        let (Ok(input), Some(Ok(mut value))) =
            (serde_json::from_str::<Value>(input), records.next())
        else {
            return output;
        };
        let (Some(query), Some(raw)) = (input["query"].as_str(), value["matches"].as_array())
        else {
            return output;
        };
        let query = query.trim().to_ascii_lowercase();
        let mut seen = BTreeSet::new();
        let matches: Vec<_> = raw
            .iter()
            .filter_map(Value::as_str)
            .filter(|name| routing.catalog.contains(*name) && seen.insert(*name))
            .map(str::to_owned)
            .collect();
        let requested = if query.starts_with("select:") || matches.len() == 1 {
            matches.clone()
        } else {
            // A bare exact name may also match descriptions of other tools.
            matches
                .iter()
                .filter(|name| {
                    name.eq_ignore_ascii_case(&query)
                        || name
                            .rsplit_once("__")
                            .is_some_and(|(_, tail)| tail.eq_ignore_ascii_case(&query))
                })
                .cloned()
                .collect()
        };
        let expand = !routing.search_expanded
            && !query.is_empty()
            && requested.iter().any(|name| !routing.active.contains(name));
        let (activated, evicted) = if expand {
            self.activate_tools(requested.clone())
        } else {
            (Vec::new(), Vec::new())
        };
        let deferred = self.defer_tools(requested);
        let routing = self
            .dynamic_tool_routing
            .as_mut()
            .expect("routing is installed");
        routing.search_expanded |= !activated.is_empty();
        let available: Vec<_> = matches
            .iter()
            .filter(|name| routing.active.contains(*name))
            .collect();
        value["next_step"] = json!(if !deferred.is_empty() {
            "Some schemas could not fit or the turn expansion was used. Do not retry deferred names this turn."
        } else if available.len() < matches.len() && !routing.search_expanded {
            "Request missing definitions together with ToolSearch query select:name_a,name_b."
        } else if available.is_empty() {
            "No matching definition is visible. Do not guess tool arguments."
        } else {
            "Call available tools directly using their native definitions on the next request. Permissions still apply."
        });
        value["matches"] = json!(matches);
        value["available"] = json!(available);
        value["activated"] = json!(activated);
        value["deactivated"] = json!(evicted);
        value["deferred_until_next_turn"] = json!(deferred);
        value["active_tool_count"] = json!(routing.active.len());
        let mut receipt = value.to_string();
        receipt.push_str(&output[records.byte_offset()..]);
        receipt
    }

    /// Remember discovered tools for the next turn without changing the
    /// provider-facing schema in the current turn.
    fn defer_tools<I>(&mut self, names: I) -> Vec<String>
    where
        I: IntoIterator<Item = String>,
    {
        let Some(routing) = self.dynamic_tool_routing.as_mut() else {
            return Vec::new();
        };
        let deferred = names
            .into_iter()
            .filter(|name| routing.catalog.contains(name) && !routing.active.contains(name))
            .collect::<Vec<_>>();
        let newly_deferred: Vec<_> = deferred
            .iter()
            .filter(|name| routing.pending_next_turn.insert((*name).clone()))
            .cloned()
            .collect();
        if !newly_deferred.is_empty() {
            let active_tool_count = routing.active.len();
            self.event_sink.emit(&RuntimeEvent {
                timestamp: now_iso8601(),
                session_id: String::new(),
                event_type: EventType::ToolRoutingDeferred {
                    deferred: newly_deferred,
                    active_tool_count,
                },
            });
        }
        deferred
    }

    /// Direct execution and implicit hints never rewrite the provider prefix.
    /// Only a targeted ToolSearch may pay that cost during the current turn.
    fn note_dynamic_tool_use(&mut self, tool_name: &str) {
        let Some(routing) = self.dynamic_tool_routing.as_mut() else {
            return;
        };
        if !routing.catalog.contains(tool_name) {
            return;
        }
        routing.used_this_turn.insert(tool_name.to_string());
        routing.touch(tool_name);
    }

    /// Only executed tools and still-deferred discoveries carry forward.
    #[must_use]
    pub fn dynamic_tool_routing_carry_forward(&self) -> BTreeSet<String> {
        self.dynamic_tool_routing
            .as_ref()
            .map(|routing| {
                routing
                    .used_this_turn
                    .union(&routing.pending_next_turn)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Synthetic `tool_result` for a `tool_use` that was cancelled before it
    /// produced output. Keeps every `tool_use` answered so the recorded
    /// assistant/tool message pair is a valid conversation the provider accepts
    /// when the turn is resumed.
    fn interrupted_tool_result(tool_use_id: String, tool_name: String) -> ContentBlock {
        ContentBlock::ToolResult {
            tool_use_id,
            tool_name,
            output: "Tool execution was interrupted by the user before it produced a result."
                .to_string(),
            is_error: true,
        }
    }

    /// The in-band main-line reminder for this iteration, if one is due.
    ///
    /// A compaction summary can only speak at a compaction boundary, which
    /// arrives roughly once per filled context — far too slow for a stretch of
    /// work that narrows over twenty or thirty tool calls inside one context.
    /// This is the same judgement delivered at the iteration boundary instead,
    /// which is where a person watching would have spoken up.
    ///
    /// It deliberately does not stop the turn: the counters establish that the
    /// work is narrow, not that it is wrong, and a long stretch on one file is
    /// frequently correct. The model is asked to state what the work serves and
    /// carry on.
    fn maybe_focus_nudge(&mut self) -> Option<String> {
        if !self.focus_nudge_enabled {
            return None;
        }
        let signals = crate::focus_trace::FocusSignals::from_messages(&self.session.messages);
        let nudge = signals.nudge()?;
        // Fire on the first crossing, then only after another stretch of work,
        // so a genuinely long investigation is reminded again without a
        // reminder attached to every tool result.
        if !crate::focus_trace::focus_nudge_due(
            self.last_focus_nudge_tool_calls,
            signals.tool_calls,
        ) {
            return None;
        }
        self.last_focus_nudge_tool_calls = Some(signals.tool_calls);
        Some(nudge)
    }

    /// Novelty is also used for stall detection when preflight blocking is off.
    fn observe_tool_evidence(
        &mut self,
        tool_name: &str,
        input: &str,
        output: &str,
        is_error: bool,
    ) -> Option<EvidenceNovelty> {
        if is_error && is_evidence_refusal(output) {
            // The refusal describes the ledger; it is not evidence gathered
            // from the requested tool and must not reset the stalled streak.
            return None;
        }
        let observation = self
            .evidence_ledger
            .observe(tool_name, input, output, is_error);
        if self.evidence_guard_mode == EvidenceGuardMode::Off {
            return Some(observation.novelty);
        }
        self.event_sink.emit(&RuntimeEvent {
            timestamp: now_iso8601(),
            session_id: String::new(),
            event_type: EventType::EvidenceObservation {
                tool_name: observation.tool_name,
                novelty: observation.novelty.as_str().to_string(),
                fingerprint: observation.fingerprint,
                consecutive_no_new: observation.consecutive_no_new,
                unique_evidence: observation.unique_evidence,
                total_observations: observation.total_observations,
            },
        });
        Some(observation.novelty)
    }

    /// Whether a tool result moved the work forward, for the unfinished-plan
    /// check: a result whose evidence this turn had not seen. Re-reading a
    /// file or repeating a search that returns the same thing is not progress.
    fn counts_as_progress(&self, block: &ContentBlock) -> bool {
        let ContentBlock::ToolResult { tool_use_id, .. } = block else {
            return false;
        };
        self.evidence_new_tool_uses.contains(tool_use_id)
    }

    /// Told once when a turn has used most of its iteration or time budget, so
    /// the model saves what it has before the delivery checkpoint arrives.
    fn delivery_notice(&self, iterations: usize, elapsed: std::time::Duration) -> Option<String> {
        #[allow(clippy::cast_precision_loss)]
        let by_iterations = self.max_iterations != usize::MAX
            && iterations as f64 >= self.max_iterations as f64 * DELIVERY_NOTICE_RATIO;
        let by_time = self
            .max_turn_duration
            .is_some_and(|budget| elapsed.as_secs_f64() >= budget.as_secs_f64() * DELIVERY_NOTICE_RATIO);
        if !by_iterations && !by_time {
            return None;
        }
        let remaining = self.max_turn_duration.map_or_else(String::new, |budget| {
            let left = budget.saturating_sub(elapsed).as_secs().div_ceil(60);
            format!(", about {left} minute(s)")
        });
        let requests = if self.max_iterations == usize::MAX {
            String::new()
        } else {
            format!("{} model request(s)", self.max_iterations.saturating_sub(iterations))
        };
        Some(format!("{BUDGET_NOTICE_PREFIX}{requests}{remaining}{BUDGET_NOTICE_SUFFIX}")
            .replace("has , about", "has about"))
    }

    fn tool_output_artifact_threshold_chars(&self) -> usize {
        // Keep one result below roughly 5% of the configured context budget.
        // Four characters per token is deliberately approximate; the same
        // estimate is already used by compaction, and the min/max bounds keep
        // tiny and very large models predictable.
        self.context_compaction_estimated_tokens_threshold
            .saturating_mul(4)
            .saturating_div(20)
            .clamp(
                crate::tool_output_artifact::MIN_TOOL_OUTPUT_ARTIFACT_THRESHOLD_CHARS,
                crate::tool_output_artifact::TOOL_OUTPUT_ARTIFACT_THRESHOLD_CHARS,
            )
    }

    fn maybe_auto_compact(&mut self) -> Option<AutoCompactionEvent> {
        // Compare the *latest* request's real prompt size against the budget —
        // that is how full the context window actually is right now. The old
        // code summed `cumulative_usage().input_tokens` across every request;
        // because each turn re-sends the whole history, that sum balloons far
        // faster than real occupancy and forced compaction after only a few
        // turns (catastrophic for large-window models like MiniMax/Gemini).
        let session_tokens = self.estimated_request_tokens();
        let near_budget_threshold = ((self.context_compaction_estimated_tokens_threshold as f64)
            * AUTO_COMPACT_SESSION_ESTIMATE_RATIO)
            .round() as usize;
        let real_prompt_over_budget = self.usage_tracker.current_turn_usage().prompt_tokens()
            >= self.auto_compaction_input_tokens_threshold;
        let session_over_budget =
            session_tokens >= self.context_compaction_estimated_tokens_threshold;
        let session_near_budget = session_tokens >= near_budget_threshold.max(1);
        if !session_over_budget && !(real_prompt_over_budget && session_near_budget) {
            return None;
        }

        self.compact_now(CompactionConfig {
            max_estimated_tokens: 0,
            source: crate::compact::CompactionSource::Auto,
            instruction: None,
            ..CompactionConfig::default()
        })
    }

    fn shrink_over_budget_request(&mut self) -> Option<AutoCompactionEvent> {
        // Snapshot before the lossy shrink so the archive keeps pristine content
        // (search can then recover full tool I/O even though the live copies are
        // shrunk to fit the window).
        let pristine = self.session.messages.clone();

        // Step 1 — cheap, lossy: shrink already-consumed tool results and the
        // inputs of completed tool calls. Frequently enough on its own.
        compact_context_history(&mut self.session, true);
        if self.estimated_request_tokens() < self.context_compaction_estimated_tokens_threshold {
            return None;
        }

        // Step 2 — summarize older tool exchanges while preserving a short,
        // safe tail of the active turn.
        let preserve = overflow_preserve_message_count(&self.session);
        let event = self.compact_now(CompactionConfig::overflow(preserve))?;
        self.restore_pristine_archive(&pristine, event.removed_message_count);
        Some(event)
    }

    fn soft_checkpoint(
        &mut self,
        iteration: usize,
        tool_calls: usize,
        reason: &str,
    ) -> Option<AutoCompactionEvent> {
        if self.compaction_cancelled {
            return None;
        }
        // Keep recent turns verbatim before considering emergency shortening.
        let mut config = CompactionConfig {
            max_estimated_tokens: 0,
            source: crate::compact::CompactionSource::Auto,
            instruction: None,
            ..CompactionConfig::default()
        };
        config.preserve_target_tokens = Some(self.compaction_preserve_target_tokens());
        let plan = plan_compaction(&self.session, &config)?;
        // Require real non-summary content to be removed before paying for a
        // summarizer call and breaking the provider's prompt prefix cache.
        let non_summary_removed_tokens: usize = plan
            .removed
            .iter()
            .filter(|message| !crate::compact::is_compaction_continuation_message(message))
            .map(crate::compact::estimate_message_tokens)
            .sum();
        let min_non_summary_tokens =
            ((self.context_compaction_estimated_tokens_threshold as f64) * 0.03)
                .round()
                .min(4_000.0) as usize;
        if non_summary_removed_tokens < min_non_summary_tokens.max(1) {
            return None;
        }
        let tokens_before = plan.tokens_before.saturating_add(self.context_overhead_estimated_tokens);
        let result = self.compact_planned(config, plan, true);
        if result.removed_message_count == 0 {
            return None;
        }
        let tokens_after = self.estimated_request_tokens();
        self.event_sink.emit(&RuntimeEvent {
            timestamp: now_iso8601(),
            session_id: String::new(),
            event_type: EventType::ContextCheckpoint {
                reason: reason.to_string(),
                iteration,
                tool_calls,
                tokens_before,
                tokens_after,
                context_overhead_tokens: self.context_overhead_estimated_tokens,
                removed_messages: result.removed_message_count,
            },
        });
        Some(AutoCompactionEvent {
            tokens_after,
            removed_message_count: result.removed_message_count,
            token_estimate_source: result.token_estimate_source,
        })
    }

    /// Aggressively shrink the session after the provider rejected the request
    /// for exceeding the model's context window. Unlike
    /// `shrink_over_budget_request`, this ignores the local token-estimate
    /// threshold — the model's real window can be far smaller than our default
    /// budget — and always tries to reduce.
    ///
    /// Returns `Some` when the request was made smaller (so the caller should
    /// retry): with `removed_message_count > 0` when older messages were
    /// summarized, or `removed_message_count == 0` when only the lossy
    /// tool-history shrink reduced the prompt. Returns `None` when nothing more
    /// can be removed (an irreducible single oversized turn), so the caller
    /// surfaces the original error.
    fn force_compact_for_overflow(&mut self) -> Option<AutoCompactionEvent> {
        let before = self.estimated_request_tokens();

        // Snapshot before the lossy shrink so the archive keeps pristine content.
        let pristine = self.session.messages.clone();

        // Step 1 — lossy shrink of already-consumed tool inputs/results.
        compact_context_history(&mut self.session, false);

        // Step 2 — an overflow is proof that preserving the whole active tool
        // loop is unsafe. Keep only a valid tail; the earlier part is carried
        // forward in the summary.
        let preserve = overflow_preserve_message_count(&self.session);
        if let Some(event) = self.compact_now(CompactionConfig::overflow(preserve)) {
            self.restore_pristine_archive(&pristine, event.removed_message_count);
            return Some(event);
        }

        // No older messages could be summarized, but the lossy step may have
        // shrunk the prompt enough to fit. Signal progress (count 0) so the
        // caller retries; only give up when nothing changed at all.
        if self.estimated_request_tokens() < before {
            Some(AutoCompactionEvent {
                removed_message_count: 0,
                tokens_after: self.estimated_request_tokens(),
                token_estimate_source: CompactionTokenEstimateSource::Heuristic,
            })
        } else {
            None
        }
    }

    /// Compact the session now: split via `plan_compaction`, summarize the
    /// removed messages (real LLM summary when a summarizer is attached, else
    /// the deterministic text assembly), then replace the session with the
    /// compacted form. Returns `None` when there is nothing to compact. Shared
    /// by all three compaction entry points so they get identical quality.
    /// Replace the just-written compaction record's archived messages with their
    /// pristine (pre-shrink) versions. The overflow paths lossily shrink tool I/O
    /// in place before compacting; without this the archive — and therefore
    /// session search — would only ever see the truncated copies. Message count
    /// and order are unchanged by the shrink, so `pristine[..removed_count]` maps
    /// exactly onto the removed range.
    fn restore_pristine_archive(&mut self, pristine: &[ConversationMessage], removed_count: usize) {
        let take = removed_count.min(pristine.len());
        if take == 0 {
            return;
        }
        if let Some(record) = self.session.compactions.last_mut() {
            record.messages = pristine[..take].to_vec();
        }
    }

    fn compact_now(&mut self, config: CompactionConfig) -> Option<AutoCompactionEvent> {
        let result = self.compact(config);
        let removed_message_count = result.removed_message_count;
        if removed_message_count == 0 {
            return None;
        }
        Some(AutoCompactionEvent {
            removed_message_count,
            tokens_after: self.estimated_request_tokens(),
            token_estimate_source: result.token_estimate_source,
        })
    }

    fn estimated_request_tokens(&self) -> usize {
        estimate_session_tokens(&self.session)
            .saturating_add(self.context_overhead_estimated_tokens)
            .saturating_add(self.request_context.tokens)
    }

    /// Whether the pending request is large enough that an otherwise
    /// unexplained upstream rejection is more likely a context-window overflow
    /// than a passing fault. Deliberately loose: this only gates a last-resort
    /// escalation that has already survived every transient retry.
    fn request_is_near_budget(&self) -> bool {
        let floor = ((self.context_compaction_estimated_tokens_threshold as f64)
            * OPAQUE_OVERFLOW_MIN_BUDGET_RATIO) as usize;
        self.estimated_request_tokens() >= floor.max(1)
    }

    /// Number of tokens of the newest messages to preserve verbatim on a
    /// non-overflow compaction. Targets a fraction of the per-model budget so
    /// the compacted session lands near ~60% of budget, but is capped by the
    /// session's own size so a small manual compaction still removes something.
    /// The per-turn floor (>= 2 user turns) is enforced downstream in
    /// `plan_compaction`.
    fn compaction_preserve_target_tokens(&self) -> usize {
        let fraction = compact_preserve_fraction_from_env();
        let by_budget =
            ((self.context_compaction_estimated_tokens_threshold as f64) * fraction) as usize;
        let by_session = ((estimate_session_tokens(&self.session) as f64) * fraction) as usize;
        by_budget.min(by_session)
    }

    /// Produce a validated LLM summary of `removed`, or `None` to fall back to
    /// the deterministic text assembly. Best-effort: a missing summarizer, any
    /// client error, or a summary that fails the quality gate yields `None` and
    /// never fails the turn.
    ///
    /// The transcript is never truncated from the front. When it fits one
    /// summarizer call it is summarized directly (with a MUST-PRESERVE
    /// preamble); when it does not, it is split at message boundaries and
    /// summarized hierarchically (Map-Reduce, recursing the Reduce) so an
    /// arbitrarily large transcript is condensed without dropping content.
    fn llm_summarize(
        &mut self,
        removed: &[ConversationMessage],
        instruction: Option<&str>,
        overflow_pinned: Option<&str>,
        overflow: bool,
    ) -> Option<(String, Option<u32>)> {
        if self.summarizer.is_none() {
            return None;
        }
        let segments = build_transcript_segments(removed);
        if segments.is_empty() {
            return None;
        }
        let key = CompactionFlightKey {
            session_id: self.compaction_session_id.clone(),
            slice_hash: compaction_slice_hash(&segments, instruction),
        };
        run_compaction_singleflight(key, || {
            let summary = self.llm_summarize_segments(
                removed,
                &segments,
                instruction,
                overflow_pinned,
                overflow,
            );
            (!self.compaction_cancelled).then_some(summary)
        })
        .flatten()
    }

    fn llm_summarize_segments(
        &mut self,
        removed: &[ConversationMessage],
        segments: &[String],
        instruction: Option<&str>,
        overflow_pinned: Option<&str>,
        overflow: bool,
    ) -> Option<(String, Option<u32>)> {
        let preamble = crate::compact::pinned_preamble(removed, overflow_pinned, overflow);
        let coverage = crate::compact::coverage_target(removed);
        let mut remaining_calls = MAX_SUMMARY_CALLS;
        self.map_reduce_summarize(
            segments,
            &preamble,
            coverage.as_deref(),
            instruction,
            0,
            &mut remaining_calls,
        )
    }

    /// Recursively summarize `segments` into one validated `<summary>`. When they
    /// fit a single call, summarize directly; otherwise Map each chunk and
    /// recurse the Reduce over the partial summaries (hierarchical Map-Reduce),
    /// so an arbitrarily large transcript is summarized without the old
    /// "too many chunks → lossy deterministic fallback" cliff. Bounded by
    /// `MAX_MAP_REDUCE_DEPTH` and a total-call budget; exhausting either returns
    /// `None` so the caller uses the deterministic summary (still pinned and
    /// archived), not a dropped-content one.
    fn map_reduce_summarize(
        &mut self,
        segments: &[String],
        preamble: &str,
        coverage: Option<&str>,
        instruction: Option<&str>,
        depth: usize,
        remaining_calls: &mut usize,
    ) -> Option<(String, Option<u32>)> {
        let total_chars = segments.iter().map(|s| s.chars().count()).sum::<usize>();
        let pass = if depth == 0 {
            SummaryPass::Single
        } else {
            SummaryPass::Reduce
        };
        if total_chars <= MAX_SUMMARY_INPUT_CHARS {
            let body = segments.join("\n\n");
            let request = build_summary_request(preamble, &body, instruction, pass);
            let escalated = coverage.map(|target| {
                build_summary_request(
                    &escalated_coverage_preamble(preamble, target),
                    &body,
                    instruction,
                    pass,
                )
            });
            return self.summarize_once(
                &request,
                escalated.as_ref(),
                true,
                coverage,
                remaining_calls,
            );
        }
        if depth >= MAX_MAP_REDUCE_DEPTH {
            return None;
        }
        let chunks = chunk_segments(segments, MAX_SUMMARY_INPUT_CHARS);
        // A single chunk that is still over budget cannot be reduced further
        // here (hard-splitting already ran inside chunk_segments); bail to the
        // deterministic fallback rather than loop.
        if chunks.len() <= 1 {
            return None;
        }
        let mut partial_summaries = Vec::with_capacity(chunks.len());
        let parallel_workers = self.clone_summarizer_workers(chunks.len());
        if parallel_workers.len() >= 2 {
            let mut workers = parallel_workers;
            for batch in chunks.chunks(workers.len()) {
                if self.cancellation_requested() {
                    self.compaction_cancelled = true;
                    return None;
                }
                let budget_per_chunk = (*remaining_calls / batch.len()).min(2);
                if budget_per_chunk == 0 {
                    return None;
                }
                let requests = batch
                    .iter()
                    .map(|chunk| build_summary_request("", chunk, None, SummaryPass::Map))
                    .collect::<Vec<_>>();
                let active_workers = &mut workers[..batch.len()];
                let outcomes = std::thread::scope(|scope| {
                    let mut handles = Vec::with_capacity(batch.len());
                    for (worker, request) in active_workers.iter_mut().zip(&requests) {
                        handles.push(scope.spawn(move || {
                            summarize_once_with_client(
                                worker.as_mut(),
                                request,
                                None,
                                false,
                                None,
                                budget_per_chunk,
                                crate::is_interrupted,
                            )
                        }));
                    }
                    handles
                        .into_iter()
                        .map(|handle| {
                            handle
                                .join()
                                .unwrap_or(SummarizeOnceOutcome::Failed { attempts: 1 })
                        })
                        .collect::<Vec<_>>()
                });
                let mut batch_failed = false;
                for outcome in outcomes {
                    match outcome {
                        SummarizeOnceOutcome::Success {
                            summary, attempts, ..
                        } => {
                            *remaining_calls = remaining_calls.saturating_sub(attempts);
                            partial_summaries.push(summary);
                        }
                        SummarizeOnceOutcome::Cancelled { attempts } => {
                            *remaining_calls = remaining_calls.saturating_sub(attempts);
                            self.compaction_cancelled = true;
                            return None;
                        }
                        SummarizeOnceOutcome::PermanentError { attempts } => {
                            *remaining_calls = remaining_calls.saturating_sub(attempts);
                            self.summarizer = None;
                            self.summarizer_circuit_open = true;
                            self.summarizer_failure_event_pending = true;
                            return None;
                        }
                        SummarizeOnceOutcome::Failed { attempts } => {
                            *remaining_calls = remaining_calls.saturating_sub(attempts);
                            batch_failed = true;
                        }
                    }
                }
                if batch_failed || self.cancellation_requested() {
                    if self.cancellation_requested() {
                        self.compaction_cancelled = true;
                    }
                    return None;
                }
            }
        } else {
            for chunk in &chunks {
                let request = build_summary_request("", chunk, None, SummaryPass::Map);
                let (summary, _) =
                    self.summarize_once(&request, None, false, None, remaining_calls)?;
                partial_summaries.push(summary);
            }
        }
        self.map_reduce_summarize(
            &partial_summaries,
            preamble,
            coverage,
            instruction,
            depth + 1,
            remaining_calls,
        )
    }

    fn clone_summarizer_workers(&self, chunk_count: usize) -> Vec<Box<dyn ApiClient + Send>> {
        let Some(summarizer) = self.summarizer.as_ref() else {
            return Vec::new();
        };
        let target = chunk_count.min(MAX_PARALLEL_MAP_CHUNKS);
        if target < 2 {
            return Vec::new();
        }
        let mut workers = Vec::with_capacity(target);
        for _ in 0..target {
            let Some(worker) = summarizer.clone_for_parallel() else {
                return Vec::new();
            };
            workers.push(worker);
        }
        workers
    }

    /// Run one summarizer request with a bounded retry, applying the
    /// deterministic quality gate. Rejects truncated (`stop_reason`),
    /// structurally broken, degenerate, or (for the final summary) low-fidelity
    /// output that shares no vocabulary with the latest user request. `is_final`
    /// applies the stricter final checks; Map chunks only need to be non-empty
    /// and untruncated. Decrements `remaining_calls` per attempt.
    fn summarize_once(
        &mut self,
        request: &ApiRequest,
        escalated: Option<&ApiRequest>,
        is_final: bool,
        coverage: Option<&str>,
        remaining_calls: &mut usize,
    ) -> Option<(String, Option<u32>)> {
        if *remaining_calls == 0 {
            return None;
        }
        if self.cancellation_requested() {
            self.compaction_cancelled = true;
            return None;
        }
        let max_attempts = (*remaining_calls).min(2);
        let outcome = {
            let tool_executor = &self.tool_executor;
            let cancel_probe = || crate::is_interrupted() || tool_executor.is_cancelled();
            let Some(summarizer) = self.summarizer.as_mut() else {
                return None;
            };
            summarize_once_with_client(
                summarizer,
                request,
                escalated,
                is_final,
                coverage,
                max_attempts,
                cancel_probe,
            )
        };
        match outcome {
            SummarizeOnceOutcome::Success {
                summary,
                output_tokens,
                attempts,
            } => {
                *remaining_calls = remaining_calls.saturating_sub(attempts);
                Some((summary, output_tokens))
            }
            SummarizeOnceOutcome::Cancelled { attempts } => {
                *remaining_calls = remaining_calls.saturating_sub(attempts);
                self.compaction_cancelled = true;
                None
            }
            SummarizeOnceOutcome::PermanentError { attempts } => {
                *remaining_calls = remaining_calls.saturating_sub(attempts);
                self.summarizer = None;
                self.summarizer_circuit_open = true;
                self.summarizer_failure_event_pending = true;
                None
            }
            SummarizeOnceOutcome::Failed { attempts } => {
                *remaining_calls = remaining_calls.saturating_sub(attempts);
                if self.cancellation_requested() {
                    self.compaction_cancelled = true;
                }
                None
            }
        }
    }
}

enum SummarizeOnceOutcome {
    Success {
        summary: String,
        output_tokens: Option<u32>,
        attempts: usize,
    },
    Cancelled {
        attempts: usize,
    },
    PermanentError {
        attempts: usize,
    },
    Failed {
        attempts: usize,
    },
}

fn summarize_once_with_client<F>(
    client: &mut dyn ApiClient,
    request: &ApiRequest,
    escalated: Option<&ApiRequest>,
    is_final: bool,
    coverage: Option<&str>,
    max_attempts: usize,
    is_cancelled: F,
) -> SummarizeOnceOutcome
where
    F: Fn() -> bool,
{
    let mut current = request;
    let mut attempts = 0usize;
    for _ in 0..max_attempts {
        if is_cancelled() {
            return SummarizeOnceOutcome::Cancelled { attempts };
        }
        attempts += 1;
        let events = match client.stream(current.clone()) {
            Ok(events) => events,
            Err(error) if error.is_interrupted() => {
                return SummarizeOnceOutcome::Cancelled { attempts };
            }
            Err(error) if is_permanent_summarizer_error(&error) => {
                return SummarizeOnceOutcome::PermanentError { attempts };
            }
            Err(_) => continue,
        };
        let (text, output_tokens, stop_reason) = collect_summary_output(&events);
        if text.trim().is_empty() {
            continue;
        }
        if stop_reason
            .as_deref()
            .is_some_and(is_recoverable_stop_reason)
        {
            continue;
        }
        let Some(summary) = normalize_summary(text.trim()) else {
            continue;
        };
        if !summary_structurally_ok(&summary, is_final) {
            continue;
        }
        if !summary_covers(&summary, coverage) {
            current = escalated.unwrap_or(request);
            continue;
        }
        return SummarizeOnceOutcome::Success {
            summary,
            output_tokens,
            attempts,
        };
    }
    SummarizeOnceOutcome::Failed { attempts }
}

fn is_permanent_summarizer_error(error: &RuntimeError) -> bool {
    if error.is_model_unavailable() {
        return true;
    }
    let message = error.to_string().to_ascii_lowercase();
    (message.contains("requested model") && message.contains("not supported"))
        || message.contains("model_not_found")
        || message.contains("model not found")
        || message.contains("unknown model")
        || message.contains("unsupported model")
        || (message.contains("model") && message.contains("does not exist"))
}

fn is_browser_backend_timeout(output: &str) -> bool {
    let normalized = output.to_ascii_lowercase();
    normalized.contains(BROWSER_BACKEND_TIMEOUT_MARKER) && normalized.contains("timeout")
}

fn browser_timeout_request_key(tool_name: &str, input: &str) -> String {
    let normalized_input = serde_json::from_str::<serde_json::Value>(input)
        .map(|value| canonical_tool_input(&value))
        .unwrap_or_else(|_| input.trim().to_string());
    let mut hasher = Sha256::new();
    hasher.update(tool_name.as_bytes());
    hasher.update([0]);
    hasher.update(normalized_input.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Canonicalize JSON object key order so a model cannot recreate a failed
/// browser call merely by emitting the same arguments in a different order.
fn canonical_tool_input(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(value) => value.to_string(),
        serde_json::Value::String(value) => serde_json::to_string(value).unwrap_or_default(),
        serde_json::Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(canonical_tool_input)
                .collect::<Vec<_>>()
                .join(",")
        ),
        serde_json::Value::Object(values) => {
            let mut entries = values
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(key).unwrap_or_default(),
                        canonical_tool_input(value)
                    )
                })
                .collect::<Vec<_>>();
            entries.sort_unstable();
            format!("{{{}}}", entries.join(","))
        }
    }
}

fn browser_timeout_loop_message(tool_name: &str) -> String {
    format!(
        "`{tool_name}` already timed out in the browser backend for this exact request. \
         The retry was stopped to avoid another 30-second wait. Do not repeat it unchanged; \
         split the request, make the query more specific, use another source, or report the partial result."
    )
}

fn default_compaction_session_id() -> String {
    std::env::var("ARIS_SESSION_ID")
        .ok()
        .filter(|session_id| !session_id.trim().is_empty())
        .unwrap_or_else(|| {
            format!(
                "runtime-{}",
                NEXT_COMPACTION_RUNTIME_ID.fetch_add(1, Ordering::Relaxed)
            )
        })
}

fn compaction_slice_hash(segments: &[String], instruction: Option<&str>) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for segment in segments {
        hasher.update(segment.len().to_le_bytes());
        hasher.update(segment.as_bytes());
    }
    if let Some(instruction) = instruction.map(str::trim).filter(|value| !value.is_empty()) {
        hasher.update([1]);
        hasher.update(instruction.len().to_le_bytes());
        hasher.update(instruction.as_bytes());
    } else {
        hasher.update([0]);
    }
    hasher.finalize().into()
}

/// System prompt steering the summarizer model toward a continuation-ready
/// `<summary>` block rather than chit-chat.
const SUMMARY_SYSTEM_PROMPT: &str = r#"You are compacting a long coding-assistant conversation to free up context.
Output one <summary>...</summary> block and nothing else.

The summary must preserve the information needed to continue development or research after earlier messages are removed.
Prefer concrete paths, commands, errors, decisions, constraints, and current task state over generic narration.
Do not invent details. If something is unknown, omit it.
Keep research identifiers exact: paper titles, authors and years, DOIs, arXiv IDs, citation keys, dataset and model names, and numeric results with their units, settings, and the file or tool output they came from. Never invent, merge, or round a citation or a number; mark one you are unsure of as unverified.
Lines marked [reasoning, not shown to the user] are the assistant's private deliberation. Use them only to understand intent and where work stopped; never record a hypothesis from them as an established fact, result, or decision.
If the transcript contains a previous context-compaction continuation or summary, merge its useful Current Focus, Active Issues, Code State, Commands & Test Results, Research State, User Intent, and Important Context forward into the new summary. Do not treat the wrapper text itself as a user request.
Ignore Aris-generated continuation prompts such as "Continue the unfinished task..." or "Your latest assistant message is empty" when identifying the user's active goal.
If a custom compaction instruction is supplied, prioritize it above the default compression priorities while still preserving the active task state and safety constraints.
If the transcript contains a TodoWrite result, preserve its latest structured task statuses and unfinished items.
Record what was ruled out, not only what was achieved: a failed approach is as expensive to lose as a result, because the resumed conversation would retry it. Keep a dead end a dead end; do not soften it into a pending issue.
Do not judge whether the work served the project's main line — you cannot see it. Report the observable shape of the work and leave the judgement to the resumed conversation, which has the main line in its own context.
Keep the entire <summary> concise (aim for under 10,000 characters): condense already-completed or superseded earlier sub-tasks to one line each, deduplicate repeated file/hash listings, and reserve detail for the active goal, unresolved issues, dead ends, and concrete state needed for the next step.

Inside <summary>, use this exact structure:

## Current Focus
- Active user goal: [most recent non-internal user request, or the active goal from a prior compaction summary.]
- Where work stopped: [latest assistant/tool state that matters.]
- Immediate next step: [what should happen next.]

## Main-line Check
- What this stretch of work was actually spent on: [the concrete sub-problem, and how long it ran.]
- User endorsement: [quote or cite where the user asked for this sub-investigation, or state plainly that it was self-directed and never confirmed.]
- Convergence: [whether the work was getting closer to a result or repeating itself.]

## Environment
- [Repository/workspace, platform, branch, tools, configs, or model/provider setup.]

## Completed Tasks
- [Task]: [Outcome.]

## Active Issues
- [Issue]: [Status and next steps.]

## Dead Ends
- [Approach tried]: [How it failed, and why it should not be retried unchanged.]

## Todo State
- [Latest structured task status, if available.]

## Forward Plan
- [Concrete next step, settled decision, or foreseeable obstacle.]

## Code State
### [Critical file name]
[Current purpose/state. Include latest important functions or snippets only when useful.]

## Commands & Test Results
- [Command]: [Result.]

## Research State
Leave this section out when the conversation involves no literature, data, experiments, or writing.
- Sources: [title — authors, year — DOI / arXiv ID / citation key — what it was used to support; mark unverified ones.]
- Results: [metric = value (units, setting, source file or tool output).]
- Claims & evidence: [claim — supporting source or result — verified / unverified / contradicted.]
- Drafts & artifacts: [paper sections, figures, tables, and their file paths, with status.]

## User Intent & Constraints
- [Stable user requirements, preferences, and constraints.]

## Important Context
- [Facts that would be expensive or risky to lose.]
"#;

/// Map-phase system prompt: condense ONE slice of a longer conversation into a
/// faithful partial `<summary>`. Deliberately mentions "compacting a long
/// coding-assistant conversation" so summary-aware clients recognize it, but
/// drops the rigid full-section contract the final pass enforces.
const MAP_SUMMARY_SYSTEM_PROMPT: &str = r#"You are compacting a long coding-assistant conversation to free up context.
This is ONE SLICE of the transcript. Output one <summary>...</summary> block and nothing else.
Preserve the concrete facts from THIS slice: file paths, commands, errors, decisions, constraints, user requests, and current task state. Do not invent details; if something is unknown, omit it.
Keep research identifiers exact — paper titles, authors and years, DOIs, arXiv IDs, citation keys, and numeric results with their units and source — and never invent, merge, or round one.
Lines marked [reasoning, not shown to the user] are private deliberation: use them for intent only, never as established facts.
This partial summary will be merged with the summaries of the other slices, so keep it self-contained and factual rather than narrative.
"#;

/// Which pass of the summarization pipeline a request represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SummaryPass {
    /// The whole removed transcript fits one call.
    Single,
    /// One chunk of an over-budget transcript (Map phase).
    Map,
    /// Combine the Map partial summaries into one final summary (Reduce phase).
    Reduce,
}

/// Upper bound on the characters fed to a *single* summarizer call, so no one
/// request overflows the (small) summarizer's window. This is a per-call
/// budget, not a whole-transcript cap: a transcript larger than this is split
/// across calls (Map-Reduce), never truncated from the front. ~120k chars is
/// well under a 200k-token Haiku window.
const MAX_SUMMARY_INPUT_CHARS: usize = 120_000;

/// Maximum recursion depth for hierarchical Map-Reduce. Each level shrinks the
/// material by roughly the per-call budget, so a few levels cover enormous
/// transcripts; exhausting it falls back to the deterministic summary.
const MAX_MAP_REDUCE_DEPTH: usize = 3;

/// Total summarizer-call budget for one compaction (attempts included), a
/// safety valve so a pathologically large transcript cannot issue an unbounded
/// number of cheap-model calls. Exhausting it falls back to the deterministic
/// summary.
const MAX_SUMMARY_CALLS: usize = 24;

/// Maximum number of Map chunks summarized concurrently when the summarizer
/// client supports parallel clones. Bounded so a large transcript gets a 3–4x
/// latency speedup without bursting provider rate limits.
const MAX_PARALLEL_MAP_CHUNKS: usize = 4;

/// How reasoning appears in a summarizer transcript. The summary prompts refer
/// to this exact text.
const SUMMARY_REASONING_LABEL: &str = "[reasoning, not shown to the user]";

/// Per-block cap on the reasoning a summarizer sees.
const MAX_SUMMARY_REASONING_CHARS: usize = 2_000;
/// Per-block caps on serialized tool inputs and outputs fed into the
/// summarizer so a handful of large JSON payloads cannot bloat a transcript
/// into 7–8 Map-Reduce slices. Head and tail are both kept so leading metadata
/// and trailing errors/totals/artifact paths survive.
const MAX_SUMMARY_TOOL_USE_CHARS: usize = 3_000;
const MAX_SUMMARY_TOOL_RESULT_CHARS: usize = 8_000;

fn bound_tool_block_for_summary(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    let head_len = (max_chars * 2) / 3;
    let tail_len = max_chars.saturating_sub(head_len);
    let head: String = text.chars().take(head_len).collect();
    let tail: String = text.chars().skip(total.saturating_sub(tail_len)).collect();
    let omitted = total.saturating_sub(head_len + tail_len);
    format!("{head}\n...[truncated {omitted} chars for summary]...\n{tail}")
}

/// The last `max_chars` characters of `text`, marked when anything was cut.
fn char_tail(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    let tail = text.chars().skip(total - max_chars).collect::<String>();
    format!("…{tail}")
}

/// Floor for the overflow pinned block's char budget, so the latest user request
/// survives even when the shrink budget is tiny. Bounded overall by
/// `minimal_pinned_block`'s per-request cap, so it can exceed a tiny budget by at
/// most this much — negligible against the (large) transcript an overflow removes.
const OVERFLOW_MIN_PIN_CHARS: usize = 450;

/// Build a summarizer request for one pass. `preamble` is the
/// pinned-context block (empty for Map chunks); `body` is the transcript slice
/// (Single/Map) or the concatenated partial summaries (Reduce).
fn build_summary_request(
    preamble: &str,
    body: &str,
    instruction: Option<&str>,
    pass: SummaryPass,
) -> ApiRequest {
    let system_prompt = match pass {
        SummaryPass::Map => MAP_SUMMARY_SYSTEM_PROMPT,
        SummaryPass::Single | SummaryPass::Reduce => SUMMARY_SYSTEM_PROMPT,
    };
    let body_label = match pass {
        SummaryPass::Reduce => "Partial summaries to merge into a single final summary:",
        SummaryPass::Single | SummaryPass::Map => "Conversation transcript to compact:",
    };
    let custom_instruction = instruction
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| format!("\n\nCustom compaction instruction from the user:\n{value}\n"))
        .unwrap_or_default();
    ApiRequest {
        system_prompt: vec![system_prompt.to_string()],
        messages: vec![ConversationMessage {
            role: MessageRole::User,
            blocks: vec![ContentBlock::Text {
                text: format!(
                    "This message is a direct compaction task, not part of the conversation. Do not call tools.{custom_instruction}{preamble}\n{body_label}\n\n{body}"
                ),
            }],
            usage: None,
        }],
    }
}

/// Flatten removed messages into role-tagged transcript segments, one per
/// message. Flattening (vs. forwarding structured tool blocks) sidesteps
/// dangling tool_use/tool_result pairs, which otherwise make providers return
/// an empty stream. Message granularity lets the chunker split on safe
/// boundaries instead of mid-message.
fn build_transcript_segments(removed: &[ConversationMessage]) -> Vec<String> {
    let mut segments = Vec::with_capacity(removed.len());
    for message in removed {
        if is_legacy_delivery_control(message) {
            continue;
        }
        if message.role == MessageRole::User {
            let canonical_prior = message.blocks.iter().find_map(|block| match block {
                ContentBlock::Text { text } => extract_prior_compaction_summary(text),
                _ => None,
            });
            if let Some(summary) = canonical_prior {
                let cleaned = crate::compact::strip_pinned_section(&summary);
                if !cleaned.is_empty() {
                    segments.push(format!("user: {cleaned}"));
                }
                continue;
            }
        }
        let role = match message.role {
            MessageRole::System => "system",
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::Tool => "tool",
        };
        let mut segment = String::new();
        for block in &message.blocks {
            let line = match block {
                ContentBlock::Text { text } => text.clone(),
                // Labelled, because the summarizer cannot otherwise tell a
                // rejected hypothesis from something the assistant told the
                // user; bounded, because one turn's reasoning can outweigh the
                // whole visible exchange. The tail is kept: it is the part
                // that led to the next action.
                ContentBlock::Thinking { thinking, .. } if !thinking.trim().is_empty() => {
                    format!(
                        "{SUMMARY_REASONING_LABEL} {}",
                        char_tail(thinking.trim(), MAX_SUMMARY_REASONING_CHARS)
                    )
                }
                ContentBlock::Thinking { .. } => String::new(),
                ContentBlock::ToolUse { name, input, .. } => format!(
                    "[tool_use {name}] {}",
                    bound_tool_block_for_summary(input, MAX_SUMMARY_TOOL_USE_CHARS)
                ),
                ContentBlock::ToolResult {
                    tool_name,
                    output,
                    is_error,
                    ..
                } => format!(
                    "[tool_result {tool_name}{}] {}",
                    if *is_error { " error" } else { "" },
                    bound_tool_block_for_summary(historical_tool_output(output), MAX_SUMMARY_TOOL_RESULT_CHARS)
                ),
                ContentBlock::Image { media_type, .. } => format!("[image {media_type}]"),
            };
            if !line.trim().is_empty() {
                if !segment.is_empty() {
                    segment.push('\n');
                }
                segment.push_str(role);
                segment.push_str(": ");
                segment.push_str(line.trim());
            }
        }
        if !segment.is_empty() {
            segments.push(segment);
        }
    }
    segments
}

/// Greedily pack transcript segments into chunks of at most `per_call_chars`,
/// never splitting a message except as a last resort (a single message larger
/// than the whole budget). Order is preserved so earlier context stays earlier.
fn chunk_segments(segments: &[String], per_call_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    for segment in segments {
        let segment_chars = segment.chars().count();
        if segment_chars > per_call_chars {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
            }
            chunks.extend(hard_split_chars(segment, per_call_chars));
            continue;
        }
        if !current.is_empty() && current.chars().count() + 1 + segment_chars > per_call_chars {
            chunks.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(segment);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Last-resort split of a single oversized segment into `max_chars`-sized
/// pieces on char boundaries.
fn hard_split_chars(text: &str, max_chars: usize) -> Vec<String> {
    text.chars()
        .collect::<Vec<_>>()
        .chunks(max_chars.max(1))
        .map(|piece| piece.iter().collect::<String>())
        .collect()
}

/// Collect the summarizer's text, reported output tokens, and stop reason from
/// its event stream. The stop reason drives the quality gate's truncation
/// check.
fn collect_summary_output(events: &[AssistantEvent]) -> (String, Option<u32>, Option<String>) {
    let mut text = String::new();
    let mut output_tokens = None;
    let mut stop_reason = None;
    for event in events {
        match event {
            AssistantEvent::TextDelta(delta) => text.push_str(delta),
            AssistantEvent::Usage(usage) if usage.output_tokens > 0 => {
                output_tokens = Some(usage.output_tokens);
            }
            AssistantEvent::StopReason(reason) => stop_reason = Some(reason.clone()),
            _ => {}
        }
    }
    (text, output_tokens, stop_reason)
}

/// Normalize summarizer output into a closed `<summary>...</summary>` block, or
/// `None` when it is structurally broken. A `<summary>` opened without a close
/// (or vice versa) signals a truncated/garbled response and is rejected.
fn normalize_summary(text: &str) -> Option<String> {
    let has_open = text.contains("<summary>");
    let has_close = text.contains("</summary>");
    match (has_open, has_close) {
        (true, true) => Some(text.to_string()),
        (false, false) => Some(format!("<summary>\n{text}\n</summary>")),
        _ => None,
    }
}

/// Minimum inner length for a final summary; below this it is treated as
/// content-free/degenerate and rejected.
const MIN_FINAL_SUMMARY_CHARS: usize = 40;

/// Structural half of the quality gate. For a final summary (single-call or
/// Reduce), require a substantive body carrying the canonical structure anchor.
/// Map chunks skip this (they are partial by design). Truncation and
/// empty-output are checked by the caller for every pass.
fn summary_structurally_ok(summary: &str, is_final: bool) -> bool {
    if !is_final {
        return true;
    }
    let inner = extract_summary_inner(summary);
    inner.chars().count() >= MIN_FINAL_SUMMARY_CHARS && inner.contains("## Current Focus")
}

/// Fidelity half of the quality gate: when a `coverage` target (the latest user
/// request) is supplied, the model's own summary must share distinctive
/// vocabulary with it. Catches a structurally-valid but content-irrelevant
/// summary that ignored the transcript; lenient (a single shared token passes)
/// so it never rejects a faithful paraphrase. A coverage failure is recoverable
/// — the caller retries once with an escalated instruction before degrading.
fn summary_covers(summary: &str, coverage: Option<&str>) -> bool {
    match coverage {
        Some(target) => summary_covers_request(extract_summary_inner(summary), target),
        None => true,
    }
}

/// Preamble for the escalated retry after a coverage failure: explicitly demands
/// the summary restate the user's most recent request, giving a terse or overly
/// abstract model one more chance before the deterministic fallback.
fn escalated_coverage_preamble(preamble: &str, target: &str) -> String {
    let request = target.chars().take(200).collect::<String>();
    format!(
        "{preamble}\nYour previous summary did not cover the user's most recent request. Restate and address it explicitly in Current Focus: \"{request}\"\n"
    )
}

/// Whether `summary_inner` shares at least one distinctive token with the latest
/// user request. Lenient by design — the goal is only to reject a summary that
/// shares *no* vocabulary with the request (a generic/degenerate response),
/// while the deterministic pinned-context injection guarantees the request text
/// itself is present regardless.
fn summary_covers_request(summary_inner: &str, request: &str) -> bool {
    let tokens = distinctive_tokens(request);
    if tokens.len() < 3 {
        return true; // too short to check reliably
    }
    let inner_lower = summary_inner.to_lowercase();
    tokens.iter().any(|token| inner_lower.contains(token))
}

/// Distinctive tokens of a request: alphanumeric words longer than 4 chars, plus
/// individual CJK characters (each carries meaning and is not space-delimited).
fn distinctive_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for word in text.split(|character: char| !character.is_alphanumeric()) {
        if word.chars().count() > 4 && !word.chars().any(is_cjk_char) {
            tokens.push(word.to_lowercase());
        }
    }
    for character in text.chars().filter(|character| is_cjk_char(*character)) {
        tokens.push(character.to_string());
    }
    tokens.sort();
    tokens.dedup();
    tokens.truncate(40);
    tokens
}

fn is_cjk_char(character: char) -> bool {
    matches!(character as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

fn extract_summary_inner(summary: &str) -> &str {
    match (summary.find("<summary>"), summary.find("</summary>")) {
        (Some(open), Some(close)) if close > open => &summary[open + "<summary>".len()..close],
        _ => summary,
    }
}

const DEFAULT_COMPACT_PRESERVE_FRACTION: f64 = 0.55;
const COMPACT_PRESERVE_FRACTION_ENV_VAR: &str = "ARIS_COMPACT_PRESERVE_FRACTION";

/// Fraction of the (budget- and session-bounded) token target preserved
/// verbatim on a non-overflow compaction. Tunable so operators can trade
/// context retention against compaction aggressiveness; clamped to (0, 1).
fn compact_preserve_fraction_from_env() -> f64 {
    std::env::var(COMPACT_PRESERVE_FRACTION_ENV_VAR)
        .ok()
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        .filter(|fraction| *fraction > 0.0 && *fraction < 1.0)
        .unwrap_or(DEFAULT_COMPACT_PRESERVE_FRACTION)
}

#[must_use]
pub fn auto_compaction_threshold_from_env() -> u32 {
    parse_auto_compaction_threshold(
        std::env::var(AUTO_COMPACTION_THRESHOLD_ENV_VAR)
            .ok()
            .as_deref(),
    )
}

#[must_use]
fn parse_auto_compaction_threshold(value: Option<&str>) -> u32 {
    value
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .filter(|threshold| *threshold > 0)
        .unwrap_or(DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD)
}

/// The in-band main-line reminder is on unless explicitly switched off. It only
/// speaks past the [`crate::focus_trace`] thresholds, so leaving it on costs
/// nothing on ordinary turns.
#[must_use]
pub fn focus_nudge_enabled_from_env() -> bool {
    std::env::var(MAIN_LINE_CHECK_ENV_VAR)
        .ok()
        .is_none_or(|value| {
            !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "off" | "0" | "false" | "no"
            )
        })
}

/// Interactive hard ceilings are optional. Absent or zero means no ceiling.
/// Read once by the interactive surfaces, not by the per-turn constructor.
#[must_use]
pub fn max_turn_iterations_from_env() -> usize {
    std::env::var(MAX_TURN_ITERATIONS_ENV_VAR)
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
        .filter(|&limit| limit > 0)
        .unwrap_or(usize::MAX)
}

#[must_use]
pub fn max_turn_duration_from_env() -> Option<Duration> {
    std::env::var(MAX_TURN_SECONDS_ENV_VAR)
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
        .filter(|&seconds| seconds > 0)
        .map(Duration::from_secs)
}

/// Autonomous work has independent, finite defaults.
#[must_use]
pub fn autonomous_max_turn_iterations_from_env() -> usize {
    match std::env::var(AUTONOMOUS_MAX_TURN_ITERATIONS_ENV_VAR)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
    {
        Some(0) => usize::MAX,
        Some(limit) => limit,
        None => DEFAULT_AUTONOMOUS_MAX_TURN_ITERATIONS,
    }
}

#[must_use]
pub fn autonomous_max_turn_duration_from_env() -> Option<std::time::Duration> {
    let seconds = match std::env::var(AUTONOMOUS_MAX_TURN_SECONDS_ENV_VAR)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
    {
        Some(0) => return None,
        Some(seconds) => seconds,
        None => DEFAULT_AUTONOMOUS_MAX_TURN_SECONDS,
    };
    Some(std::time::Duration::from_secs(seconds))
}

#[must_use]
pub fn soft_checkpoint_tool_call_interval_from_env() -> usize {
    std::env::var(SOFT_CHECKPOINT_TOOL_CALLS_ENV_VAR)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|value| (10..=200).contains(value))
        .unwrap_or(DEFAULT_SOFT_CHECKPOINT_TOOL_CALL_INTERVAL)
}

#[must_use]
pub fn soft_checkpoint_context_ratio_from_env() -> f64 {
    parse_bounded_ratio(
        std::env::var(SOFT_CHECKPOINT_CONTEXT_RATIO_ENV_VAR)
            .ok()
            .as_deref(),
        DEFAULT_SOFT_CHECKPOINT_CONTEXT_RATIO,
        0.30,
        0.90,
    )
}

#[must_use]
pub fn soft_checkpoint_token_growth_ratio_from_env() -> f64 {
    parse_bounded_ratio(
        std::env::var(SOFT_CHECKPOINT_TOKEN_GROWTH_RATIO_ENV_VAR)
            .ok()
            .as_deref(),
        DEFAULT_SOFT_CHECKPOINT_TOKEN_GROWTH_RATIO,
        0.05,
        0.50,
    )
}

fn parse_bounded_ratio(value: Option<&str>, default: f64, min: f64, max: f64) -> f64 {
    value
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= min && *value <= max)
        .unwrap_or(default)
}

#[must_use]
pub fn context_compaction_threshold_from_env() -> usize {
    std::env::var(CONTEXT_COMPACTION_THRESHOLD_ENV_VAR)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|threshold| *threshold > 0)
        .unwrap_or(DEFAULT_CONTEXT_COMPACTION_ESTIMATED_TOKENS_THRESHOLD)
}

fn build_assistant_message(
    events: Vec<AssistantEvent>,
) -> Result<(ConversationMessage, Option<TokenUsage>, Option<String>), RuntimeError> {
    let mut text = String::new();
    let mut blocks = Vec::new();
    let mut finished = false;
    let mut usage = None;
    let mut stop_reason = None;

    for event in events {
        match event {
            AssistantEvent::TextDelta(delta) => {
                if text.is_empty() {
                    text = delta;
                } else {
                    text.push_str(&delta);
                }
            }
            AssistantEvent::ToolUse { id, name, input } => {
                flush_text_block(&mut text, &mut blocks);
                blocks.push(ContentBlock::ToolUse { id, name, input });
            }
            AssistantEvent::Thinking {
                thinking,
                signature,
            } => {
                flush_text_block(&mut text, &mut blocks);
                blocks.push(ContentBlock::Thinking {
                    thinking,
                    signature,
                });
            }
            AssistantEvent::Usage(value) => usage = Some(value),
            AssistantEvent::StopReason(reason) => stop_reason = Some(reason),
            AssistantEvent::MessageStop => {
                finished = true;
            }
        }
    }

    if blocks.is_empty()
        && text.is_empty()
        && stop_reason
            .as_deref()
            .is_some_and(is_recoverable_stop_reason)
    {
        text = "[The previous response was truncated before it produced a complete content or tool-call block. SomniQ will continue automatically.]".to_string();
    }
    flush_text_block(&mut text, &mut blocks);

    if !finished {
        return Err(RuntimeError::new(
            "assistant stream ended without a message stop event",
        ));
    }
    if blocks.is_empty() {
        // Some providers/proxies finish a filtered or otherwise empty answer
        // with only a stop reason (`end_turn`, `stop`, or no reason at all)
        // and `message_stop`. Treat that as a blank answer so the conversation
        // loop can issue its bounded continuation prompt. Returning an error
        // here bypasses the blank-response guard and makes the desktop turn
        // appear to stop after compaction.
        blocks.push(ContentBlock::Text {
            text: String::new(),
        });
    }
    if assistant_output_looks_degenerate(&blocks) {
        return Err(RuntimeError::new(
            "assistant output degenerated into repeated text; stopping to avoid context corruption",
        ));
    }

    Ok((
        ConversationMessage::assistant_with_usage(blocks, usage),
        usage,
        stop_reason,
    ))
}

/// Tools that open new work rather than save what a turn already has: external
/// retrieval, sub-agents, shells and notebooks, browsers and desktop control,
/// questions to the user, and loading more tools or skills. After the delivery
/// checkpoint these are refused; anything else (writing or editing a file,
/// TodoWrite, a plugin tool that records data, reading back what was saved)
/// may still run within the save allowance.
fn starts_new_work(tool_name: &str, input: &str) -> bool {
    if crate::retrieval_guard::is_retrieval_call(tool_name, input) {
        return true;
    }
    if matches!(
        tool_name,
        "spawn_agent"
            | "Agent"
            | "followup_task"
            | "wait_agent"
            | "send_message"
            | "bash"
            | "PowerShell"
            | "REPL"
            | "NotebookExecute"
            | "NotebookRun"
            | "NotebookSweep"
            | "LlmReview"
            | "SomniImage"
            | "ChatGptWebImage"
            | "Sleep"
            | "ScheduleCreate"
            | "ScheduleEdit"
            | "AskUserQuestion"
            | "ToolSearch"
            | "Skill"
            | "WebSearch"
            | "WebFetch"
    ) {
        return true;
    }
    let mut segments = tool_name.split("__");
    let browser = segments.next() == Some("mcp")
        && segments.next().is_some()
        && segments.next().is_some_and(|raw| raw.starts_with("browser_"));
    browser || tool_name.starts_with("computer_")
}

fn is_recoverable_stop_reason(reason: &str) -> bool {
    matches!(
        reason.to_ascii_lowercase().as_str(),
        "max_tokens"
            | "length"
            | "max_output"
            | "max_output_tokens"
            | "stream_truncated"
            | "stream_error_after_partial_output"
    )
}

fn continuation_prompt(reason: &str) -> String {
    format!(
        "{CONTINUATION_PROMPT_PREFIX} ({reason}). Do not repeat completed work. If a tool call was truncated, retry it with a smaller payload or split the work into multiple tool calls."
    )
}

fn blank_response_continuation_prompt() -> String {
    format!(
        "{BLANK_RESPONSE_PROMPT_PREFIX}. If this followed tool results, provide only the missing user-facing conclusion; do not repeat earlier visible answer text. If the task is already complete, state the result or a brief confirmation. Otherwise continue the work now. Do not reply with an empty or whitespace-only message."
    )
}

/// Whether a terminal assistant message carries visible answer content.
/// ToolUse/ToolResult blocks deliberately do not count as an answer.
fn message_has_visible_output(message: &ConversationMessage) -> bool {
    message.blocks.iter().any(|block| match block {
        ContentBlock::Text { text } => !text.trim().is_empty(),
        ContentBlock::Thinking { thinking, .. } => !thinking.trim().is_empty(),
        ContentBlock::Image { .. } => true,
        ContentBlock::ToolUse { .. } | ContentBlock::ToolResult { .. } => false,
    })
}

/// Whether the message carries text the user can read as an answer. Reasoning
/// alone is not an answer.
fn assistant_message_has_answer_text(message: &ConversationMessage) -> bool {
    message
        .blocks
        .iter()
        .any(|block| matches!(block, ContentBlock::Text { text } if !text.trim().is_empty()))
}

/// The last assistant text of a finished turn: the answer a supervising agent
/// receives as the turn's result.
fn last_assistant_text(summary: &TurnSummary) -> Option<String> {
    let text = assistant_text_from_turn_summary(summary);
    (!text.is_empty()).then_some(text)
}

fn assistant_message_text(message: &ConversationMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn merge_auto_compaction_event(
    target: &mut Option<AutoCompactionEvent>,
    event: AutoCompactionEvent,
) {
    match target {
        Some(existing) => {
            existing.removed_message_count = existing
                .removed_message_count
                .saturating_add(event.removed_message_count);
            existing.tokens_after = event.tokens_after;
            existing.token_estimate_source = event.token_estimate_source;
        }
        None => *target = Some(event),
    }
}

/// A provider or gateway gave up waiting on this request (HTTP 408/504, or a
/// local header/stream timeout). Resending it unchanged usually times out again.
fn is_timeout_runtime_error(error: &RuntimeError) -> bool {
    let lower = error.to_string().to_ascii_lowercase();
    lower.contains("timeout")
        || lower.contains("timed out")
        || contains_http_status(&lower, 408)
        || contains_http_status(&lower, 504)
}

/// Keep only the newest `keep` images in an outgoing request. An omitted image
/// leaves a note in the tool result it belonged to (or in its place inside a
/// user message), so the model knows it saw that image and how to see it again.
/// Only the request copy changes; the session keeps every image.
fn limit_request_images(messages: &mut [ConversationMessage], keep: usize) -> usize {
    let mut seen = 0_usize;
    let mut omitted = 0_usize;
    for message in messages.iter_mut().rev() {
        let mut idx = message.blocks.len();
        while idx > 0 {
            idx -= 1;
            let ContentBlock::Image { media_type, .. } = &message.blocks[idx] else {
                continue;
            };
            seen += 1;
            if seen <= keep {
                continue;
            }
            let note = format!(
                "[An earlier {media_type} image here was already viewed and is omitted from this request to keep it fast. Re-open the file (ReadMediaFile) if you need to look at it again.]"
            );
            let owner = message.blocks[..idx]
                .iter()
                .rposition(|block| matches!(block, ContentBlock::ToolResult { .. }));
            match owner {
                Some(owner) => {
                    if let ContentBlock::ToolResult { output, .. } = &mut message.blocks[owner] {
                        output.push_str("\n\n");
                        output.push_str(&note);
                    }
                    message.blocks.remove(idx);
                }
                None => message.blocks[idx] = ContentBlock::Text { text: note },
            }
            omitted += 1;
        }
    }
    omitted
}

fn is_transient_runtime_error(error: &RuntimeError) -> bool {
    if error.is_context_overflow() || error.is_model_unavailable() {
        return false;
    }
    let lower = error.to_string().to_ascii_lowercase();
    lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("connection")
        || lower.contains("network")
        || lower.contains("dns")
        || lower.contains("reset")
        || lower.contains("eof")
        || lower.contains("broken pipe")
        || lower.contains("temporarily unavailable")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || contains_http_status(&lower, 429)
        || contains_http_status(&lower, 500)
        || contains_http_status(&lower, 502)
        || contains_http_status(&lower, 503)
        || contains_http_status(&lower, 504)
}

/// A gateway relaying an upstream failure it could not classify. new-api emits
/// `{"error":{"message":"openai_error","type":"bad_response_status_code",...}}`
/// for anything the upstream rejected without a recognisable body — including
/// context-window overflows, which therefore carry no context/length/token
/// keyword for `is_context_window_exceeded_error` to match.
fn is_opaque_gateway_failure(error: &RuntimeError) -> bool {
    error
        .to_string()
        .to_ascii_lowercase()
        .contains("bad_response_status_code")
}

fn contains_http_status(message: &str, status: u16) -> bool {
    let status = status.to_string();
    message
        .split(|character: char| !character.is_ascii_digit())
        .any(|token| token == status)
}

fn active_turn_message_count(session: &Session) -> usize {
    session
        .messages
        .iter()
        .rposition(|message| {
            message.role == MessageRole::User
                && !is_internal_continuation_message(message)
                // Mail delivered mid-turn is part of the turn it joined, not the
                // start of a new one.
                && !is_inter_agent_message(message)
        })
        .map_or(session.messages.len(), |index| {
            session.messages.len() - index
        })
}

fn is_internal_continuation_message(message: &ConversationMessage) -> bool {
    message.blocks.iter().any(|block| {
        matches!(
            block,
            ContentBlock::Text { text }
                if text.starts_with(CONTINUATION_PROMPT_PREFIX)
                    || text.starts_with(BLANK_RESPONSE_PROMPT_PREFIX)
                    || text.starts_with(LEGACY_BLANK_RESPONSE_PROMPT_PREFIX)
        )
    })
}

fn overflow_preserve_message_count(session: &Session) -> usize {
    let active_turn = active_turn_message_count(session);
    let recent_turns =
        recent_complete_user_turn_message_count(session, MIN_OVERFLOW_PRESERVED_USER_TURNS);
    active_turn
        .max(recent_turns)
        .clamp(1, MAX_OVERFLOW_PRESERVED_MESSAGES)
}

/// Number of trailing messages that span `turns` complete, substantive user
/// turns. Returns zero when the session contains fewer than that many turns so
/// an irreducible single-turn overflow can still use the aggressive active-tail
/// fallback.
fn recent_complete_user_turn_message_count(session: &Session, turns: usize) -> usize {
    if turns == 0 {
        return 0;
    }
    let mut found = 0usize;
    let mut count = 0usize;
    for message in session.messages.iter().rev() {
        count += 1;
        if message.role == MessageRole::User && !crate::compact::is_internal_user_message(message) {
            found += 1;
            if found >= turns {
                return count;
            }
        }
    }
    0
}

fn fallback_summary_content_budget(plan: &crate::compact::CompactionPlan) -> usize {
    let preserved_tokens = plan
        .preserved
        .iter()
        .map(crate::compact::estimate_message_tokens)
        .sum::<usize>();
    let fixed_continuation_tokens = estimate_text_tokens(&get_compact_continuation_message(
        "<summary></summary>",
        true,
        !plan.preserved.is_empty(),
    ));
    // A deterministic summary can cost at most one token per character for
    // CJK text. Limit it to half of the remaining space, which guarantees a
    // context-pressure compaction actually shrinks whenever the preserved tail
    // plus fixed framing leave any room at all.
    plan.tokens_before
        .saturating_sub(preserved_tokens.saturating_add(fixed_continuation_tokens))
        / 2
}

/// Removes retry-only prompts that were appended by the runtime after a
/// partial or empty response. They are useful only while recovering the
/// current request; persisting one after a later failure can make the next
/// real user message look like a continuation of stale work.
pub fn strip_trailing_internal_continuation_messages(session: &mut Session) {
    while session
        .messages
        .last()
        .is_some_and(is_internal_continuation_message)
    {
        session.messages.pop();
    }
}

fn bound_incoming_user_message(message: &mut ConversationMessage) {
    for block in &mut message.blocks {
        if let ContentBlock::Text { text } = block {
            if text.chars().count() > MAX_CONTEXT_USER_TEXT_CHARS {
                *text = bound_context_text(
                    std::mem::take(text),
                    MAX_CONTEXT_USER_TEXT_CHARS,
                    "user text",
                );
            }
        }
    }
}

fn compact_context_history(session: &mut Session, preserve_latest_tool_result: bool) {
    let unconsumed_tool_index = preserve_latest_tool_result
        .then(|| {
            session
                .messages
                .last()
                .filter(|message| message.role == MessageRole::Tool)
                .map(|_| session.messages.len().saturating_sub(1))
        })
        .flatten();

    for (message_index, message) in session.messages.iter_mut().enumerate() {
        if Some(message_index) == unconsumed_tool_index {
            continue;
        }
        for block in &mut message.blocks {
            match block {
                ContentBlock::ToolUse { input, .. }
                    if input.chars().count() > MAX_CONTEXT_TOOL_INPUT_CHARS =>
                {
                    let original_chars = input.chars().count();
                    *input = format!(
                        r#"{{"_aris_compacted":"completed tool input omitted from context","original_chars":{original_chars}}}"#
                    );
                }
                ContentBlock::ToolResult { output, .. }
                    if output.chars().count() > MAX_CONSUMED_TOOL_RESULT_CHARS =>
                {
                    *output =
                        bound_tool_result(std::mem::take(output), MAX_CONSUMED_TOOL_RESULT_CHARS);
                }
                ContentBlock::Text { text }
                    if message.role == MessageRole::Assistant
                        && text.chars().count() > MAX_CONTEXT_ASSISTANT_TEXT_CHARS =>
                {
                    *text = bound_context_text(
                        std::mem::take(text),
                        MAX_CONTEXT_ASSISTANT_TEXT_CHARS,
                        "assistant text",
                    );
                }
                _ => {}
            }
        }
    }
}

fn bound_tool_result(output: String, max_chars: usize) -> String {
    bound_context_text(output, max_chars, "tool result")
}

/// Recognizes `read_file_with_images`' JSON output for an image path
/// (`ReadFileResult::Image`). A plain text/PDF `read_file` result has no
/// top-level `mediaType`/`base64`/`bytes` fields, so it never matches here.
fn parse_read_file_image(output: &str) -> Option<ReadImageOutput> {
    crate::file_ops::parse_image_tool_output(output)
}

/// Apply bounded, per-result media limits without serializing image bytes into
/// the text tool result. Invalid/oversized images are omitted individually so
/// any textual diagnostics and other valid screenshots remain available.
fn normalize_tool_media(media: Vec<ToolMedia>) -> Vec<ToolMedia> {
    let mut total = 0usize;
    media
        .into_iter()
        .take(MAX_TOOL_MEDIA_PER_RESULT)
        .filter_map(|item| match item {
            ToolMedia::Image { media_type, data } => {
                let bytes = data.len().saturating_mul(3) / 4;
                if bytes > MAX_TOOL_MEDIA_BYTES
                    || total.saturating_add(bytes) > MAX_TOOL_MEDIA_TOTAL_BYTES
                    || media_type.trim().is_empty()
                    || data.trim().is_empty()
                {
                    return None;
                }
                total = total.saturating_add(bytes);
                Some(ToolMedia::Image { media_type, data })
            }
        })
        .collect()
}

fn read_file_image_summary(image: &ReadImageOutput) -> String {
    format!(
        "Read `{}` as an image ({}, {} bytes). The image content is attached to this turn as an image block.",
        image.file_path, image.media_type, image.bytes
    )
}

fn bound_context_text(output: String, max_chars: usize, label: &str) -> String {
    let total = output.chars().count();
    if total <= max_chars {
        return output;
    }
    let marker = format!(
        "\n\n[SomniQ truncated this {label} for context safety: {total} chars total. Use a narrower query, pagination, or a file artifact to inspect the omitted content.]\n\n"
    );
    let available = max_chars.saturating_sub(marker.chars().count());
    let head_chars = available.saturating_mul(3) / 4;
    let tail_chars = available.saturating_sub(head_chars);
    let head = output.chars().take(head_chars).collect::<String>();
    let tail = output
        .chars()
        .rev()
        .take(tail_chars)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    format!("{head}{marker}{tail}")
}

fn assistant_output_looks_degenerate(blocks: &[ContentBlock]) -> bool {
    if blocks.iter().any(|block| {
        matches!(
            block,
            ContentBlock::ToolUse { .. }
                | ContentBlock::ToolResult { .. }
                | ContentBlock::Image { .. }
        )
    }) {
        return false;
    }
    let text = blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            ContentBlock::Thinking { thinking, .. } => Some(thinking.as_str()),
            ContentBlock::Image { .. }
            | ContentBlock::ToolUse { .. }
            | ContentBlock::ToolResult { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    repeated_token_output(&text) || repeated_char_output(&text)
}

fn repeated_token_output(text: &str) -> bool {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut total = 0_usize;
    for raw in text.split_whitespace() {
        let token = raw
            .trim_matches(|ch: char| !ch.is_alphanumeric())
            .to_ascii_lowercase();
        if token.is_empty() || token.chars().count() > 32 || !token.chars().any(char::is_alphabetic)
        {
            continue;
        }
        total += 1;
        *counts.entry(token).or_default() += 1;
    }
    if total < 80 || counts.len() > 4 {
        return false;
    }
    counts
        .values()
        .copied()
        .max()
        .is_some_and(|max_count| max_count.saturating_mul(100) >= total.saturating_mul(90))
}

fn repeated_char_output(text: &str) -> bool {
    let mut counts = BTreeMap::<char, usize>::new();
    let mut total = 0_usize;
    for ch in text.chars().filter(|ch| !ch.is_whitespace()) {
        total += 1;
        *counts.entry(ch).or_default() += 1;
    }
    if total < 240 || counts.len() > 4 {
        return false;
    }
    counts
        .iter()
        .filter(|(ch, _)| ch.is_alphabetic())
        .map(|(_, count)| *count)
        .max()
        .is_some_and(|max_count| max_count.saturating_mul(100) >= total.saturating_mul(92))
}

fn flush_text_block(text: &mut String, blocks: &mut Vec<ContentBlock>) {
    if !text.is_empty() {
        blocks.push(ContentBlock::Text {
            text: std::mem::take(text),
        });
    }
}

fn format_hook_message(result: &HookRunResult, fallback: &str) -> String {
    if result.messages().is_empty() {
        fallback.to_string()
    } else {
        result.messages().join("\n")
    }
}

/// Append a runtime-generated note to a tool result. The note carries its own
/// attribution, so unlike hook feedback it needs no label.
/// Hand the tool results the listener has not seen yet to it, in order.
fn announce_tool_results(
    listener: &mut Option<Box<dyn FnMut(&ContentBlock) + Send>>,
    results: &[ContentBlock],
) {
    if let Some(listener) = listener.as_mut() {
        for block in results {
            if matches!(block, ContentBlock::ToolResult { .. }) {
                listener(block);
            }
        }
    }
}

// Older builds persisted delivery controls as user messages and appended
// notices to tool results. Keep the audit log intact. Match only the exact
// generated forms, never user prose that quotes or mentions a checkpoint.
fn is_legacy_delivery_control(message: &ConversationMessage) -> bool {
    message.role == MessageRole::User
        && matches!(message.blocks.as_slice(), [ContentBlock::Text { text }]
            if text == DELIVERY_CHECKPOINT_TOOL_RESULT)
}

pub(crate) fn historical_tool_output(output: &str) -> &str {
    if matches!(output, DELIVERY_CHECKPOINT_NEW_WORK_REFUSED | DELIVERY_CHECKPOINT_SAVES_USED) {
        return "This tool did not run because a previous turn had reached its limit.";
    }
    if let Some(prefix) = output.strip_suffix(BUDGET_NOTICE_SUFFIX) {
        let (body, note) = prefix.rsplit_once("\n\n").unwrap_or(("", prefix));
        if note.starts_with(BUDGET_NOTICE_PREFIX) {
            return body;
        }
    }
    output
}

fn project_legacy_delivery_controls(messages: &mut Vec<ConversationMessage>) {
    let Some(turn_start) = messages.iter().rposition(|message| {
        message.role == MessageRole::User && !crate::compact::is_internal_user_message(message)
    }) else {
        return;
    };
    let mut previous_was_tool = false;
    let mut index = 0;
    messages.retain_mut(|message| {
        index += 1;
        if index > turn_start {
            return true;
        }
        let expired = previous_was_tool && is_legacy_delivery_control(message);
        previous_was_tool = message.role == MessageRole::Tool;
        if previous_was_tool {
            for block in &mut message.blocks {
                if let ContentBlock::ToolResult { output, .. } = block {
                    let projected = historical_tool_output(output);
                    if projected != output {
                        *output = projected.to_owned();
                    }
                }
            }
        }
        !expired
    });
}

fn is_evidence_refusal(output: &str) -> bool {
    output.contains("no_new_evidence_loop") && serde_json::from_str::<serde_json::Value>(output)
        .is_ok_and(|v| v["status"] == "blocked" && v["reason"] == "no_new_evidence_loop")
}

fn append_tool_result_note(output: String, note: &str) -> String {
    if output.trim().is_empty() {
        return note.to_string();
    }
    format!("{output}\n\n{note}")
}

fn merge_hook_feedback(messages: &[String], output: String, denied: bool) -> String {
    if messages.is_empty() {
        return output;
    }

    let mut sections = Vec::new();
    if !output.trim().is_empty() {
        sections.push(output);
    }
    let label = if denied {
        "Hook feedback (denied)"
    } else {
        "Hook feedback"
    };
    sections.push(format!("{label}:\n{}", messages.join("\n")));
    sections.join("\n\n")
}

type ToolHandler = Box<dyn FnMut(&str) -> Result<String, ToolError>>;

#[derive(Default)]
pub struct StaticToolExecutor {
    handlers: BTreeMap<String, ToolHandler>,
}

impl StaticToolExecutor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn register(
        mut self,
        tool_name: impl Into<String>,
        handler: impl FnMut(&str) -> Result<String, ToolError> + 'static,
    ) -> Self {
        self.handlers.insert(tool_name.into(), Box::new(handler));
        self
    }
}

impl ToolExecutor for StaticToolExecutor {
    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError> {
        self.handlers
            .get_mut(tool_name)
            .ok_or_else(|| ToolError::new(format!("unknown tool: {tool_name}")))?(input)
    }
}

#[cfg(test)]
#[path = "tests/conversation.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/turn_input.rs"]
mod turn_input_tests;
