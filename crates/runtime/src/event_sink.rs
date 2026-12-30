//! EventSink trait for passive event logging.
//!
//! The runtime emits events (tool calls, skill invocations, errors) to an
//! injected `EventSink`. The default `NoopEventSink` discards everything.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// A single event emitted by the runtime.
#[derive(Debug, Clone)]
pub struct RuntimeEvent {
    pub timestamp: String,
    pub session_id: String,
    pub event_type: EventType,
}

#[derive(Debug, Clone)]
pub enum EventType {
    ToolCall {
        tool_name: String,
        /// Truncated summary of input (never full content)
        input_summary: String,
        is_error: bool,
    },
    DataScriptQuery {
        tool_name: String,
        parent_id: String,
        child_id: String,
        input_hash: String,
        table_id: Option<String>,
        is_error: bool,
    },
    EvidenceObservation {
        tool_name: String,
        novelty: String,
        fingerprint: Option<String>,
        consecutive_no_new: usize,
        unique_evidence: usize,
        total_observations: usize,
    },
    /// Passive audit of a continuing turn. Not a compaction or delivery stop.
    TurnProgress {
        completed_steps: usize,
        elapsed_seconds: u64,
        tool_calls: usize,
        steps_without_progress: usize,
    },
    ContextCheckpoint {
        reason: String,
        iteration: usize,
        tool_calls: usize,
        /// Whole-request estimates: messages *plus* the system prompt and tool
        /// schemas. The `SessionCompactionRecord` for the same checkpoint counts
        /// messages only, so the two differ by exactly `context_overhead_tokens`
        /// — recorded here so a reader can reconcile them instead of reading two
        /// unequal numbers for one event as a contradiction.
        tokens_before: usize,
        tokens_after: usize,
        context_overhead_tokens: usize,
        removed_messages: usize,
    },
    SkillInvoke {
        skill_name: String,
        args: String,
    },
    UserPrompt {
        /// Only populated in "content" logging mode; otherwise empty
        preview: String,
        is_slash_command: bool,
    },
    SessionStart {
        model: String,
    },
    SessionEnd,
    /// A compaction shipped the deterministic summary instead of an LLM one.
    ///
    /// The degraded summary is visible in the transcript, but nothing used to
    /// say *why* — and the most common cause, "no summarizer model was ever
    /// resolved for this provider", makes zero requests and so leaves no trace
    /// at all in a wire log. A user looking at a summary that lists ANSI escape
    /// codes as key files has no way to distinguish that from a provider
    /// outage.
    CompactionSummaryFallback {
        reason: String,
    },
    /// A compaction started or stopped asking the summarizer model.
    ///
    /// One summary can take minutes, and a compaction inside a turn's tool
    /// loop otherwise looks exactly like a turn waiting on the chat model.
    /// `Finished` follows every `Started`, also when the summary failed or was
    /// cancelled.
    CompactionProgress {
        phase: CompactionPhase,
    },
    /// The model-visible tool array changed mid-turn.
    ///
    /// Emitted because the turn-start routing snapshot is not the whole story:
    /// a `ToolSearch` can grow the live set past what that snapshot recorded,
    /// and every such change re-cuts the head of the prompt. Without this event
    /// a diagnostics bundle reports the turn-start count as both the minimum
    /// and the maximum and the re-cache looks like it came from nowhere.
    ToolRoutingChanged {
        activated: Vec<String>,
        deactivated: Vec<String>,
        active_tool_count: usize,
    },
    /// A tool was discovered during a turn but will only be published at the
    /// next turn boundary, preserving the current provider prompt prefix.
    ToolRoutingDeferred {
        deferred: Vec<String>,
        active_tool_count: usize,
    },
    /// A user turn began: the user message is in the session and the first
    /// provider request is about to be built.
    ///
    /// Together with [`EventType::TurnFinished`] this is the runtime's own
    /// statement of where a turn starts and ends. Agent supervision derives an
    /// agent's status purely from these two events instead of keeping a second,
    /// separately mutated state that the runtime could disagree with.
    TurnStarted,
    /// A turn ended, by completing, failing or being interrupted. Emitted
    /// exactly once for every [`EventType::TurnStarted`].
    TurnFinished {
        outcome: TurnOutcome,
        /// The last non-empty assistant text of a completed turn, which is the
        /// answer a supervising agent receives as the turn's result.
        last_message: Option<String>,
    },
}

/// Which edge of a summarizing compaction an
/// [`EventType::CompactionProgress`] marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionPhase {
    Started,
    Finished,
}

impl CompactionPhase {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Finished => "finished",
        }
    }
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnOutcome {
    Completed,
    NeedsContinuation,
    BudgetLimited,
    Blocked,
    /// The caller cancelled the turn. Not a fault: the session and any partial
    /// work are preserved and the agent stays available.
    Interrupted,
    Failed {
        message: String,
    },
}

impl TurnOutcome {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::NeedsContinuation => "needs_continuation",
            Self::BudgetLimited => "budget_limited",
            Self::Blocked => "blocked",
            Self::Interrupted => "interrupted",
            Self::Failed { .. } => "failed",
        }
    }
}

impl fmt::Display for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DataScriptQuery { .. } => write!(f, "data_script_query"),
            Self::ToolCall { tool_name, .. } => write!(f, "tool_call:{tool_name}"),
            Self::EvidenceObservation {
                tool_name, novelty, ..
            } => write!(f, "tool_evidence:{tool_name}:{novelty}"),
            Self::TurnProgress { completed_steps, .. } => write!(f, "turn_progress:{completed_steps}"),
            Self::ContextCheckpoint { reason, .. } => write!(f, "context_checkpoint:{reason}"),
            Self::SkillInvoke { skill_name, .. } => write!(f, "skill_invoke:{skill_name}"),
            Self::UserPrompt { .. } => write!(f, "user_prompt"),
            Self::SessionStart { model } => write!(f, "session_start:{model}"),
            Self::SessionEnd => write!(f, "session_end"),
            Self::ToolRoutingChanged {
                active_tool_count, ..
            } => write!(f, "tool_routing_changed:{active_tool_count}"),
            Self::ToolRoutingDeferred {
                active_tool_count, ..
            } => write!(f, "tool_routing_deferred:{active_tool_count}"),
            Self::CompactionSummaryFallback { reason } => {
                write!(f, "compaction_summary_fallback:{reason}")
            }
            Self::CompactionProgress { phase } => {
                write!(f, "compaction_progress:{}", phase.as_str())
            }
            Self::TurnStarted => write!(f, "turn_started"),
            Self::TurnFinished { outcome, .. } => write!(f, "turn_finished:{}", outcome.as_str()),
        }
    }
}

/// Trait for receiving runtime events.
pub trait EventSink: Send {
    fn emit(&mut self, event: &RuntimeEvent);
}

/// Discards all events. Zero overhead.
pub struct NoopEventSink;

impl EventSink for NoopEventSink {
    fn emit(&mut self, _event: &RuntimeEvent) {}
}

/// Delivers every event to each of several sinks, in the order they were added.
///
/// A runtime has exactly one sink, so a caller that needs more than one
/// observer (the desktop's own logging next to an agent's lifecycle reporting)
/// joins them here. One sink cannot starve or reorder another: each sees every
/// event, one after the other, on the thread that emitted it.
#[derive(Default)]
pub struct TeeEventSink {
    sinks: Vec<Box<dyn EventSink>>,
}

impl TeeEventSink {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a sink; it receives events after every sink added before it.
    #[must_use]
    pub fn with(mut self, sink: Box<dyn EventSink>) -> Self {
        self.sinks.push(sink);
        self
    }
}

impl EventSink for TeeEventSink {
    fn emit(&mut self, event: &RuntimeEvent) {
        for sink in &mut self.sinks {
            sink.emit(event);
        }
    }
}

/// Current UTC date as `YYYY-MM-DD`. Used to inject the real "today" into
/// system prompts (e.g. `ProjectContext::current_date`) — replacing the
/// previously hard-coded `DEFAULT_DATE` constant that froze on the day the
/// constant was last edited and made models refuse later real-world dates
/// as "future/prompt injection".
#[must_use]
pub fn today_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = secs / 86400;
    let (year, month, day) = days_to_ymd(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Generate an ISO 8601 UTC timestamp.
#[must_use]
pub fn now_iso8601() -> String {
    iso8601_from_epoch_secs(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
}

/// Seconds since the Unix epoch, for timestamp arithmetic.
#[must_use]
pub fn epoch_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Render an epoch second count in the same fixed-width UTC form as
/// [`now_iso8601`].
///
/// Fixed width matters beyond looks: two timestamps produced here compare
/// correctly with plain string ordering, which is how lease expiry is checked
/// without pulling in a date parser.
#[must_use]
pub fn iso8601_from_epoch_secs(secs: u64) -> String {
    // Simple UTC timestamp without chrono dependency
    let days = secs / 86400;
    let time_of_day = secs % 86400;
    let hours = time_of_day / 3600;
    let minutes = (time_of_day % 3600) / 60;
    let seconds = time_of_day % 60;
    // Approximate date calculation (good enough for logging)
    let (year, month, day) = days_to_ymd(days);
    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}Z")
}

fn days_to_ymd(days_since_epoch: u64) -> (u64, u64, u64) {
    // Algorithm from http://howardhinnant.github.io/date_algorithms.html
    let z = days_since_epoch + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Recording {
        name: &'static str,
        seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl EventSink for Recording {
        fn emit(&mut self, event: &RuntimeEvent) {
            self.seen
                .lock()
                .expect("log")
                .push(format!("{}:{}", self.name, event.event_type));
        }
    }

    #[test]
    fn a_tee_sink_gives_every_sink_every_event_in_order() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut tee = TeeEventSink::new()
            .with(Box::new(Recording {
                name: "first",
                seen: seen.clone(),
            }))
            .with(Box::new(NoopEventSink))
            .with(Box::new(Recording {
                name: "second",
                seen: seen.clone(),
            }));
        let event = |event_type| RuntimeEvent {
            timestamp: now_iso8601(),
            session_id: String::new(),
            event_type,
        };

        tee.emit(&event(EventType::TurnStarted));
        tee.emit(&event(EventType::SessionEnd));

        assert_eq!(
            *seen.lock().expect("log"),
            vec![
                "first:turn_started",
                "second:turn_started",
                "first:session_end",
                "second:session_end",
            ]
        );
        TeeEventSink::new().emit(&event(EventType::TurnStarted));
    }
}
