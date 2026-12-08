use super::*;
use serde_json::json;

fn payload(value: serde_json::Value) -> String {
    serde_json::to_string_pretty(&value).expect("json")
}

#[test]
fn a_nonzero_shell_exit_reports_failure() {
    assert!(tool_output_reports_failure(
        "bash",
        &payload(json!({
            "stdout": "",
            "stderr": "ModuleNotFoundError: No module named 'torch'",
            "interrupted": false,
            "returnCodeInterpretation": "exit_code:1"
        }))
    ));
    assert!(!tool_output_reports_failure(
        "bash",
        &payload(json!({
            "stdout": "ok",
            "stderr": "",
            "interrupted": false,
            "returnCodeInterpretation": null
        }))
    ));
}

/// `returnCodeInterpretation` carries more than exit codes, and a cancelled
/// command sets `interrupted` without one.
#[test]
fn timeouts_and_interrupts_report_failure_too() {
    for interpretation in ["timeout", "interrupted", "missing_output", "inputs_changed"] {
        assert!(
            tool_output_reports_failure(
                "PowerShell",
                &payload(json!({ "returnCodeInterpretation": interpretation }))
            ),
            "{interpretation}"
        );
    }
    assert!(tool_output_reports_failure(
        "bash",
        &payload(json!({ "interrupted": true }))
    ));
}

#[test]
fn a_raised_or_timed_out_notebook_cell_reports_failure() {
    assert!(tool_output_reports_failure(
        "NotebookExecute",
        &payload(json!({
            "status": "error",
            "cellIndex": 3,
            "outputs": [{ "type": "error", "ename": "RuntimeError", "evalue": "CUDA out of memory" }]
        }))
    ));
    assert!(tool_output_reports_failure(
        "NotebookExecute",
        &payload(json!({ "status": "timeout", "cellIndex": 3 }))
    ));
    assert!(!tool_output_reports_failure(
        "NotebookExecute",
        &payload(json!({
            "status": "ok",
            "cellIndex": 3,
            "outputs": [{ "type": "stream", "name": "stdout", "text": "loss 0.12" }]
        }))
    ));
}

/// `stop_on_error: false` leaves the run's terminal status `ok` while cells
/// raised, and a sweep reports per-run statuses rather than one.
#[test]
fn notebook_failures_are_seen_through_per_cell_and_per_run_statuses() {
    assert!(tool_output_reports_failure(
        "NotebookRun",
        &payload(json!({
            "status": "ok",
            "outputs": [{ "type": "error", "ename": "KeyError", "evalue": "label" }]
        }))
    ));
    assert!(tool_output_reports_failure(
        "NotebookSweep",
        &payload(json!({
            "sweepId": "sweep-1",
            "runs": [
                { "id": "a", "status": "ok" },
                { "id": "b", "status": "error" }
            ]
        }))
    ));
    assert!(!tool_output_reports_failure(
        "NotebookSweep",
        &payload(json!({ "sweepId": "sweep-2", "runs": [{ "id": "a", "status": "ok" }] }))
    ));
}

#[test]
fn a_nonzero_repl_exit_reports_failure() {
    assert!(tool_output_reports_failure(
        "REPL",
        &payload(json!({ "language": "python", "stderr": "AssertionError", "exitCode": 1 }))
    ));
    assert!(!tool_output_reports_failure(
        "REPL",
        &payload(json!({ "language": "python", "stdout": "4", "exitCode": 0 }))
    ));
}

/// Classification is an allow-list, not a scan for the word "error": a
/// successful build log mentioning errors it fixed is not a failed run, and
/// guessing produces the false alarms that teach a model to ignore the signal.
#[test]
fn non_execution_tools_and_unparseable_output_are_never_guessed_at() {
    assert!(!tool_output_reports_failure(
        "read_file",
        &payload(json!({ "content": "error: this is just file content" }))
    ));
    assert!(!tool_output_reports_failure(
        "WebSearch",
        &payload(json!({ "status": "error" }))
    ));
    assert!(!tool_output_reports_failure("bash", "not json at all"));
}

/// A search whose every source was refused still returns a well-formed
/// `SearchRun`, so the call succeeded while the retrieval did not. Left
/// unclassified, the repeat counter could not see a model re-running the same
/// dead search and the desktop showed a clean result for it.
#[test]
fn a_literature_run_that_failed_every_source_reports_failure() {
    assert!(tool_output_reports_failure(
        "LiteratureSearch",
        &payload(json!({
            "searchRun": { "id": "run-1", "status": "failed" },
            "papers": [],
        }))
    ));
    assert!(tool_output_reports_failure(
        "LiteratureCitations",
        &payload(json!({ "searchRun": { "status": "failed" } }))
    ));
}

/// One rate-limited source out of five is a coverage gap the payload already
/// reports, not a failed tool call — marking it would make the flag meaningless
/// for the case it exists to catch.
#[test]
fn a_partial_literature_run_is_a_coverage_gap_not_a_failure() {
    for status in ["partial", "completed", "running"] {
        assert!(
            !tool_output_reports_failure(
                "LiteratureSearch",
                &payload(json!({ "searchRun": { "status": status } }))
            ),
            "{status} must not be classified as a failed call"
        );
    }
    assert!(!tool_output_reports_failure(
        "LiteratureSearch",
        &payload(json!({ "papers": [] }))
    ));
}

/// A web search that reached no provider at all is the same class of silent
/// failure as a dead literature run: the call succeeds, the retrieval did not.
#[test]
fn a_web_search_whose_every_provider_refused_reports_failure() {
    assert!(tool_output_reports_failure(
        "WebSearch",
        &payload(json!({
            // The overall status stays "partial" here: it reports exhaustion,
            // not success, which is why the verdict has to be read per source.
            "status": "partial",
            "sourceAttempts": [
                { "provider": "brave", "status": "failed", "error": "429" },
                { "provider": "exa", "status": "failed", "error": "401" },
            ],
            "results": [],
        }))
    ));
}

#[test]
fn a_web_search_that_reached_any_provider_is_not_a_failed_call() {
    assert!(!tool_output_reports_failure(
        "WebSearch",
        &payload(json!({
            "status": "partial",
            "sourceAttempts": [
                { "provider": "brave", "status": "failed", "error": "429" },
                { "provider": "exa", "status": "completed" },
            ],
        }))
    ));
    for status in ["completed", "partial", "skipped"] {
        assert!(
            !tool_output_reports_failure(
                "WebSearch",
                &payload(json!({ "sourceAttempts": [{ "status": status }] }))
            ),
            "{status} must not be classified as a failed call"
        );
    }
    // A payload with no attempts at all says nothing; guessing would produce
    // exactly the false alarms this module refuses to make.
    assert!(!tool_output_reports_failure(
        "WebSearch",
        &payload(json!({ "status": "completed", "sourceAttempts": [] }))
    ));
}
#[test]
fn docx_candidates_preserve_render_failure_signals_without_treating_pending_review_as_failure() {
    for tool in [
        "export_docx",
        "format_docx",
        "render_docx",
        "delete_docx_paragraphs",
        "export_docx_pdf",
        "edit_docx_structure",
        "remove_odt_highlight",
    ] {
        assert!(crate::classifies_failures(tool));
        for state in ["failed", "unavailable", "cancelled"] {
            let payload =
                serde_json::json!({"filePath":"candidate.docx", "evidence":{"state":state}});
            assert!(crate::tool_output_reports_failure(
                tool,
                &payload.to_string()
            ));
            assert!(crate::tool_output_reports_failure(
                tool,
                &serde_json::json!({"state":state}).to_string()
            ));
        }
        for state in ["rendered", "not_requested"] {
            let payload = serde_json::json!({"evidence":{"state":state,"visualReview":"pending","targetEditorVerification":"unverified"}});
            assert!(!crate::tool_output_reports_failure(
                tool,
                &payload.to_string()
            ));
        }
    }
}

#[test]
fn a_compute_job_that_did_not_succeed_reports_failure() {
    for status in ["failed", "timed_out", "cancelled", "lost"] {
        assert!(
            tool_output_reports_failure(
                "ComputeJobSubmit",
                &payload(json!({ "job": { "status": status }, "stdout": "" }))
            ),
            "{status} should be a failed call"
        );
    }
    assert!(!tool_output_reports_failure(
        "ComputeJobSubmit",
        &payload(json!({ "job": { "status": "succeeded" }, "stderr": "error: warning text" }))
    ));
}
