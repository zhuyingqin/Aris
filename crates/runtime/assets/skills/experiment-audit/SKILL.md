---
name: experiment-audit
description: "Audit experiment integrity before claiming results: fake ground truth, self-normalized scores, phantom results, overstated scope. Use for \"审计实验\", \"实验诚实度\", \"audit results\"."
argument-hint: [experiment-dir-or-results-path]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent
---

# Experiment Audit: Independent Integrity Check

Audit experiment integrity for: **$ARGUMENTS**

## Why

Optimizing agents can produce results that look strong and mean nothing:
1. **Fake ground truth** — a "reference" built from model outputs, then high agreement reported as performance
2. **Self-normalized scores** — a metric divided by the model's own max, giving 0.99+
3. **Phantom results** — numbers from files that don't exist or functions never called
4. **Overstated scope** — a 2-scene pilot reported as a comprehensive evaluation

## Principle

The executor collects file paths; the reviewer reads the code and judges. The executor does not summarize files for the reviewer and takes no part in the verdict (`../shared-references/reviewer-independence.md`, `../shared-references/experiment-integrity.md`). If the configured reviewer is the same model family as the executor, say so in the report.

Run this once, after experiments finish — not on a timer. The verdict only changes when the code or results change.

## Workflow

### Step 1: Collect paths (executor)

List, without reading or summarizing:
1. Evaluation scripts: `*eval*.py`, `*metric*.py`, `*test*.py`, `*benchmark*.py`
2. Result files: `*.json`, `*.csv` under `results/`, `outputs/`, `logs/`, `experiments/`
3. Ground-truth sources: dataset paths loaded by the eval scripts
4. Trackers: `EXPERIMENT_TRACKER.md`, `EXPERIMENT_LOG.md`
5. Claims: `NARRATIVE_REPORT.md`, `paper/sections/*.tex`, `PAPER_PLAN.md`
6. Configs with metric definitions: `*.yaml`, `*.toml`, `*.json`

### Step 2: Reviewer audit

```
LlmReview:
  prompt: |
    You are an experiment integrity auditor. Assume the evaluation is compromised
    somewhere and find where. Trust nothing the author says; verify it yourself.
    Read every file listed (project-relative paths) line by line.

    Evaluation scripts: [paths]   Result files: [paths]   Trackers: [paths]
    Claims: [paths]               Configs: [paths]

    A. Ground-truth provenance — where does each script's GT/reference/target come from:
       the dataset, or model outputs? If derived, is it labeled as a proxy? Are official
       eval scripts used where they exist? FAIL if GT comes from model outputs unlabeled.
    B. Score normalization — is any metric divided by statistics of the model's own output?
       Are raw scores reported? Any suspiciously near 1.0 / 100%? FAIL if the denominator
       comes from predictions.
    C. Result existence — for each claim: does the file exist, does the metric key exist,
       does the number match, is the tracker status DONE? FAIL on missing files or mismatches.
    D. Dead code — is each metric function called, and does its output reach a result file?
       WARN if not.
    E. Scope — scenes/datasets/configs and seeds actually run vs words like "comprehensive",
       "extensive", "robust". WARN if the language exceeds the evidence.
    F. Evaluation type for each evaluation: real_gt | synthetic_proxy | self_supervised_proxy
       | simulation_only | human_eval.

    For A–E give Status (PASS | WARN | FAIL), evidence as file:line, and details.
    Then an overall verdict PASS | WARN | FAIL and the impact on each claim
    (supported | needs_qualifier | unsupported).
```

Save the trace per `../shared-references/review-tracing.md` (forensic policy; `save_trace.sh` or write directly to `.aris/traces/experiment-audit/<date>_run<NN>/`).

### Step 3: Write the report (executor transcribes; does not re-judge)

`EXPERIMENT_AUDIT.md`:

```markdown
# Experiment Audit Report
**Date**: … **Auditor**: configured reviewer (independent, read-only) **Project**: …
## Overall Verdict: PASS | WARN | FAIL
## Checks
### A. Ground Truth Provenance: … [details + file:line]
### B. Score Normalization: …
### C. Result Existence: …
### D. Dead Code: …
### E. Scope: …
### F. Evaluation Type: …
## Action Items
## Claim Impact
- C1: supported | needs qualifier | unsupported
```

`EXPERIMENT_AUDIT.json`:

```json
{
  "date": "2026-04-10", "auditor": "configured reviewer",
  "overall_verdict": "warn", "integrity_status": "warn",
  "checks": {
    "gt_provenance": {"status": "pass", "details": "..."},
    "score_normalization": {"status": "warn", "details": "..."},
    "result_existence": {"status": "pass", "details": "..."},
    "dead_code": {"status": "pass", "details": "..."},
    "scope": {"status": "warn", "details": "..."},
    "eval_type": "real_gt"
  },
  "claims": [{"id": "C1", "impact": "supported"}, {"id": "C2", "impact": "needs_qualifier"}]
}
```

Then print a one-line status per check and the overall verdict.

If `LlmReview` fails, write `integrity_status: "unavailable"` and say the audit did not run; never fill in the verdict yourself.

## How other skills use the result

- **Advisory, never blocking.** In `/research-pipeline` it runs after `/experiment-bridge`; WARN tags claims `[INTEGRITY: WARN]`, FAIL tags them `[INTEGRITY CONCERN]`, and the pipeline continues with the tags visible to later reviewers.
- `/result-to-claim` reads `integrity_status` and attaches it to each verdict.
- No `EXPERIMENT_AUDIT.json` means the audit never ran; downstream skills label verdicts provisional and otherwise behave as before.

The audit catches common patterns, not every possible problem.
