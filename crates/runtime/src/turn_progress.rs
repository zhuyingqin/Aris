//! Turn-local progress, separate from hard request/time limits and compaction.
//! A long, productive turn needs no change of behavior, just an audit trail.
use std::time::Duration;

use crate::event_sink::EventType;
use crate::evidence_ledger::NO_NEW_EVIDENCE_BLOCK_CALLS;

const AUDIT_STEPS: usize = 40;
const AUDIT_INTERVAL: Duration = Duration::from_secs(20 * 60);
const REMIND_AFTER: usize = 3;
const DIAGNOSE_AFTER: usize = 8;
// Count only consecutive batches without a new successful observation. A
// single slow tool, retry or permission wait never consumes this window.
const PAUSE_AFTER: usize = 16;

#[derive(Default)]
pub(crate) struct TurnProgress {
    completed_steps: usize,
    last_audit_step: usize,
    last_audit_time: Duration,
    steps_without_progress: usize,
    refused_steps: usize,
    waiting_on_job: bool,
    reminded: bool,
    diagnosed: bool,
}

impl TurnProgress {
    /// Count provider responses, not retries, tool calls or streaming chunks.
    pub(crate) fn model_step(&mut self) {
        self.completed_steps += 1;
    }

    /// A batch is one step. Novel successful observations count; rewriting a
    /// plan, discovering a schema or returning a different error does not.
    pub(crate) fn observe_tools(&mut self, progress: bool, all_refused: bool) {
        if progress {
            self.steps_without_progress = 0;
            self.reminded = false;
            self.diagnosed = false;
        } else {
            self.steps_without_progress += 1;
        }
        if all_refused {
            self.refused_steps += 1;
        } else {
            self.refused_steps = 0;
        }
    }

    /// At most one strategy reminder per stalled stretch. The evidence ledger already
    /// covers duplicate results; this also catches plans that just change text.
    pub(crate) fn take_reminder(&mut self) -> Option<&'static str> {
        if !self.diagnosed && self.steps_without_progress >= DIAGNOSE_AFTER {
            self.diagnosed = true;
            self.reminded = true;
            return Some("Progress check: still no new evidence. Diagnose the blocker now. Do not poll or rewrite plans. Try a materially different authorized approach, or report the missing input or external dependency and stop.");
        }
        if self.reminded || self.steps_without_progress < REMIND_AFTER {
            return None;
        }
        self.reminded = true;
        Some("Progress check: recent steps yielded no new successful evidence. Compare the outstanding request with verified results. Change approach and take a concrete authorized action rather than repeating a plan or failure. If genuinely blocked, identify what is needed.")
    }

    /// Remember a concrete background job only across repeated polls and
    /// resulting preflight refusals. Do not grant an unlimited polling loop.
    pub(crate) fn observe_job(&mut self, tool_name: &str, output: &str, refused: bool) {
        if refused {
            return;
        }
        self.waiting_on_job = tool_name == "JobStatus"
            && serde_json::from_str::<serde_json::Value>(output).is_ok_and(|value| {
                let job = &value["job"];
                job["jobId"].as_str().is_some_and(|id| !id.is_empty())
                    && job["state"]["state"] == "running"
            });
    }

    pub(crate) fn waiting_on_job(&self) -> bool {
        self.waiting_on_job
    }

    /// Repeated preflight refusals can pause a turn earlier than the general
    /// stall window. A single slow call or an approval wait is not a batch.
    pub(crate) fn stuck_on_refusals(&self) -> bool {
        // Give the model a full evidence-guard window to switch to another
        // invocation after blocking begins. One executable call resets it.
        self.refused_steps >= NO_NEW_EVIDENCE_BLOCK_CALLS
    }

    pub(crate) fn stalled(&self) -> bool {
        self.steps_without_progress >= PAUSE_AFTER
    }

    pub(crate) fn audit(&mut self, elapsed: Duration, tool_calls: usize) -> Option<EventType> {
        let steps = self.completed_steps - self.last_audit_step;
        if steps == 0
            || (steps < AUDIT_STEPS
                && elapsed.saturating_sub(self.last_audit_time) < AUDIT_INTERVAL)
        {
            return None;
        }
        self.last_audit_step = self.completed_steps;
        self.last_audit_time = elapsed;
        Some(EventType::TurnProgress {
            completed_steps: self.completed_steps,
            elapsed_seconds: elapsed.as_secs(),
            tool_calls,
            steps_without_progress: self.steps_without_progress,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_audits_even_a_slow_step_without_using_a_delivery_budget() {
        let mut progress = TurnProgress::default();
        progress.model_step();
        progress.observe_tools(true, false);
        assert!(progress.audit(Duration::from_secs(1199), 1).is_none());
        assert!(matches!(
            progress.audit(Duration::from_secs(1200), 1),
            Some(EventType::TurnProgress {
                completed_steps: 1,
                elapsed_seconds: 1200,
                steps_without_progress: 0,
                ..
            })
        ));
        // Network retries are not new steps, even after another 20 minutes.
        assert!(progress.audit(Duration::from_secs(2400), 1).is_none());
        progress.model_step();
        assert!(progress.audit(Duration::from_secs(2401), 2).is_some());
        assert!(progress.take_reminder().is_none());
        assert!(!progress.stuck_on_refusals());
    }

    #[test]
    fn progress_rearms_reminders_and_clears_the_stall_window() {
        let mut progress = TurnProgress::default();
        for _ in 0..2 {
            progress.observe_tools(false, true);
        }
        progress.observe_tools(true, false);
        progress.observe_tools(false, true);
        assert!(progress.take_reminder().is_none());
        assert!(!progress.stuck_on_refusals());
        for _ in 0..100 {
            progress.observe_tools(false, false);
        }
        assert!(progress.take_reminder().is_some());
        assert!(progress.take_reminder().is_none());
        assert!(!progress.stuck_on_refusals());
        assert!(progress.stalled());
        progress.observe_tools(true, false);
        assert!(!progress.stalled());
        for _ in 0..3 {
            progress.observe_tools(false, false);
        }
        assert!(progress.take_reminder().is_some());
    }
}
