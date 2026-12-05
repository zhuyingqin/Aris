---
name: paper-claim-audit
description: "Zero-context check that every number, comparison and scope claim in the paper matches raw result files. Use for \"审查论文数据\", \"论文数字核对\", \"check paper claims\", \"verify numbers\", or before submission."
argument-hint: "[paper-directory]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Paper Claim Audit: Zero-Context Evidence Verification

Verify that every claim in the paper matches raw evidence for: **$ARGUMENTS**

The executor ran the experiments and wrote the paper, so it "knows" what the results should be. That produces drift such as 84.7% reported as 85.3%, best seed reported as the mean, a metric from a different config, or "improves by 15%" when the delta is 12.8%. A reviewer with no prior context catches these because it only compares paper text against raw files.

| Skill | Question it answers |
|-------|-------------------|
| `/experiment-audit` | Is the experiment code honest? |
| `/result-to-claim` | Does the data scientifically support the claim? |
| **`/paper-claim-audit`** | **Does the paper report the data truthfully and precisely?** |

## Zero-context rule

The auditor receives only file paths to (a) the paper `.tex` files and (b) raw result/config files. It never receives `EXPERIMENT_LOG.md`, `EXPERIMENT_TRACKER.md`, `AUTO_REVIEW*.md`, `NARRATIVE_REPORT.md`, `PAPER_PLAN.md`, `findings.md`, any other executor-written summary, prior audit results, or conversation history. This is stricter than `../shared-references/reviewer-independence.md`. Every run is a new `LlmReview` call (omit `model`; the reviewer configured in Settings is used).

## Workflow

### Step 1: Collect files (executor)

Locate files without reading or interpreting them.

- **Claims:** `paper/main.tex`, `paper/sections/*.tex`, `paper/tables/*.tex`.
- **Evidence:** `results/*.{json,jsonl,csv,tsv}`, `outputs/*.{json,csv}`, `wandb-summary.json`, `**/metrics.json`, `**/eval_results.json`, and configs (`**/config.yaml`, `**/args.json`).
- **Exclude:** every summary file listed in the zero-context rule.

### Step 2: Fresh reviewer audit

```
LlmReview:
  prompt: |
    You are a paper-to-evidence auditor with ZERO prior context about this
    research. Read only the files below and verify that every number in the
    paper matches the raw evidence.

    Paper files: [list .tex paths]
    Result files: [list .json/.csv/.yaml paths]

    A. Extract every quantitative claim (number, percentage, comparison, scope
       statement): location, exact text, value.
    B. Trace each to raw data: which file, exact value there, match status.
    C. Check these failure modes:
       1. Number inflation — only standard rounding to displayed precision is allowed.
       2. Best-seed cherry-pick — does the paper say mean / best / median?
       3. Config mismatch — compared methods must share hyperparameters, data, splits.
       4. Aggregation mismatch — count actual runs vs claimed seeds.
       5. Delta error — recompute every relative improvement.
       6. Caption-table mismatch — caption vs actual content.
       7. Scope overclaim — "consistently outperforms" vs actual evaluation breadth.

    Per claim report: claim_id, location, paper_text, paper_value,
    evidence_file, evidence_value, status (exact_match | rounding_ok |
    ambiguous_mapping | missing_evidence | config_mismatch |
    aggregation_mismatch | number_mismatch | scope_overclaim |
    unsupported_claim), details if not exact_match.
    Overall verdict: PASS | WARN | FAIL
```

Rounding rule: 84.7% → 84.7% or 85% is fine; 84.7% → 85.3% is not.

### Step 3: Write the report (executor)

Write `paper/PAPER_CLAIM_AUDIT.md`:

```markdown
# Paper Claim Audit Report

**Date**: [today]   **Auditor**: fresh zero-context reviewer   **Paper**: [title]

## Overall Verdict: [PASS | WARN | FAIL]

## Claims Verified: [N] — exact_match [n], rounding_ok [n], ambiguous_mapping [n], missing_evidence [n], mismatch [n]

## Issues Found
### [FAIL/WARN] Claim #N: [description]
- **Location** / **Paper says** / **Evidence shows** / **Status** / **Fix**

## All Claims
| # | Location | Paper Value | Evidence Value | Status |
|---|----------|-------------|---------------|--------|
```

and `paper/PAPER_CLAIM_AUDIT.json` (below). Then print a short summary (counts + verdict + report path). Optionally render an HTML view with `/render-html "paper/PAPER_CLAIM_AUDIT.md" --json "paper/PAPER_CLAIM_AUDIT.json"`; a render failure does not affect the audit.

## When to run

After `/paper-write`, again after `/auto-paper-improvement-loop` if numbers changed, and before submission. `/auto-paper-improvement-loop` reads mismatched claims from `PAPER_CLAIM_AUDIT.json` as priority fixes. Re-running without changes to the paper or results adds no signal.

## Review tracing

Trace every `LlmReview` call per `../shared-references/review-tracing.md` (Policy C) under `.aris/traces/paper-claim-audit/<date>_run<NN>/`. Respect `--- trace:` (default `full`).

## Submission artifact

Always write `paper/PAPER_CLAIM_AUDIT.json`, including on detector-negative and error paths; `paper-writing` Phase 6 and `verify_paper_audits.sh` expect it. Use the schema, `audited_input_hashes` path convention (paper-dir-relative keys, absolute paths for files outside the paper dir) and "always emit, never block" rule in `../shared-references/assurance-contract.md`. Hash exactly the `.tex` and result/config files this run passed to the reviewer.

`details`: `{ "total_claims": <int>, "mismatches": [per-claim issue records], "result_files": [raw files consulted] }`.

| Input state | Verdict | `reason_code` |
|---|---|---|
| No numeric claims in paper | `NOT_APPLICABLE` | `no_numeric_claims` |
| Numeric claims, no raw result files | `BLOCKED` | `no_raw_evidence` |
| All claims reconcile | `PASS` | `all_numbers_match` |
| Rounding drift only | `WARN` | `rounding_drift` |
| Any material mismatch (number, config, aggregation) | `FAIL` | `claim_mismatch` |
| Reviewer call failed or malformed | `ERROR` | `reviewer_error` |

This skill only emits; `paper-writing` Phase 6 plus the verifier decide whether a verdict blocks finalization. Standalone: `PASS` continue; `WARN` flag "check numbers before submission"; `FAIL` do not mark the draft submission-ready.
