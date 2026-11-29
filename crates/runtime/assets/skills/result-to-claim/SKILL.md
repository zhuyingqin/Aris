---
name: result-to-claim
description: Use when experiments complete to judge which claims the results support, which they don't, and what evidence is missing, then route to pivot, supplement or confirm. "结果能支撑什么结论".
argument-hint: [experiment-description-or-wandb-run]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview
---

# Result-to-Claim Gate

Experiments produce numbers; this gate decides what they mean. The executor collects evidence and routes; the independent reviewer judges. Run it once per new set of results — re-running without new results adds nothing.

## Context: $ARGUMENTS

## When to Use

- A set of main experiments (not just sanity checks) has completed
- Before committing to claims in a paper or rebuttal
- When results are ambiguous and need an outside judgment

## Workflow

### Step 1: Collect results

From whatever exists: W&B (`wandb.Api().run("<entity>/<project>/<run_id>").history()`), `EXPERIMENT_LOG.md`, `refine-logs/EXPERIMENT_RESULTS.md`, `refine-logs/EXPERIMENT_TRACKER.md` (which runs are DONE), training logs, and the intended claims in `idea-stage/docs/research_contract.md` (legacy `docs/research_contract.md`).

Assemble: experiments run (method, dataset, config), main metrics and deltas vs baselines, the claim each experiment tests, and known confounds.

### Step 1.5: Evidence pre-check (no model call)

For every claim that cites a number and a result file, check mechanically that the evidence exists: run bundled `tools/evidence_check.py` (per `../shared-references/evidence-precheck.md`) or, if unavailable, `grep_search` / load the JSON/CSV and look up the key. Record per claim: `verified | value_not_found | path_missing | unparseable`.

- `value_not_found` or `path_missing` → the claim has no evidence: `claim_supported: no`, `integrity_status: evidence_not_found`. Don't send it to the reviewer to defend.
- `unparseable` (no usable value or source) → goes to the reviewer normally.
- `verified` only means the number exists; whether it supports the claim is the reviewer's call.

### Step 2: Reviewer judgment

Send the remaining claims:

```
LlmReview:
  prompt: |
    RESULT-TO-CLAIM EVALUATION — judge whether these results support the intended claim.

    Intended claim: [claim]
    Experiments: [method, dataset, metrics per experiment]
    Results: [key numbers, deltas, variance/significance]
    Baselines: [numbers and source — reproduced or from paper]
    Known caveats: [confounds, limited datasets, missing comparisons]
    Evidence pre-check: [<id> → verified | unparseable] — verified means the number is in
      its file; you still judge support.
    Integrity audit: [integrity_status from EXPERIMENT_AUDIT.json, or "not run"]
    Evidence files (project-relative): [paths]

    Return:
    1. claim_supported: yes | partial | no
    2. what_results_support
    3. what_results_dont_support
    4. missing_evidence
    5. suggested_claim_revision (strengthen, weaken, reframe)
    6. next_experiments_needed
    7. confidence: high | medium | low

    One positive result on one dataset does not support a general claim.
```

Save the trace per `../shared-references/review-tracing.md` (forensic policy).

**If `LlmReview` fails:** write `CLAIMS_FROM_RESULTS.md` whose first line is `verdict: REVIEW_UNAVAILABLE`, record the same in `findings.md`, and stop. The executor does not substitute its own judgment, and downstream steps (wiki edges, `/ablation-planner`, paper claims) don't consume this run. Pre-check rejections from Step 1.5 still stand — rejecting missing evidence needs no reviewer.

### Step 3: Record the verdict

Attach the integrity status if `EXPERIMENT_AUDIT.json` exists (`../shared-references/experiment-integrity.md`):
- `fail` → append `[INTEGRITY CONCERN] — see EXPERIMENT_AUDIT.md` and set confidence to low
- `warn` → append `[INTEGRITY: WARN]`
- no audit → `integrity_status: unavailable`, label the verdict "provisional — no integrity audit" (not blocking)

Write `CLAIMS_FROM_RESULTS.md` (read by `/paper-plan`): first line `verdict: yes | partial | no` for the primary claim, then one block per claim with the seven fields, `integrity_status`, and the evidence paths. Record the verdict and reasoning in `findings.md` whatever the outcome. Treat `confidence: low` as inconclusive — add experiments rather than commit to the claim. Never round `partial` up to `yes`.

### Step 4: Route

- **`no`** — write a postmortem in `findings.md` (what was tested, what failed, hypotheses, what not to retry), update the pipeline status in the project notes, then pivot to the next idea in `IDEA_CANDIDATES.md` or try an alternative approach.
- **`partial`** — narrow the working claim to what is supported, record the gap, run supplementary experiments, and re-run this gate. After repeated `partial` on the same claim, decide between narrowing the scope and switching ideas.
- **`yes`** — record the confirmed claim; if ablations are incomplete, run `/ablation-planner`; otherwise ready for writing.

### Step 5: Research wiki (only if `research-wiki/` exists)

Resolve the helper per `../shared-references/wiki-helper-resolution.md` (Variant B — warn and skip):

```bash
WIKI_SCRIPT=""
for candidate in "$HOME/.config/SomniQ/tools/research_wiki.py" "${ARIS_CACHE_DIR:-.}/tools/research_wiki.py" "tools/research_wiki.py"; do
  [ -f "$candidate" ] && { WIKI_SCRIPT="$candidate"; break; }
done
[ -n "$WIKI_SCRIPT" ] || echo "WARN: research_wiki.py not found; wiki edges/query-pack/log skipped." >&2
```

1. Record the experiment node via `python3 "$WIKI_SCRIPT" add_experiment research-wiki/ ...` (or write `research-wiki/experiments/<exp_id>.md` with `node_id: exp:<id>`, `idea_id`, date, hardware, duration, metrics, verdict, confidence, one-line reasoning) first. Add edges only once this page exists, so none dangle.
2. Per claim: update the claim page status (`supported` / `partial` / `invalidated`) and, with the helper, `python3 "$WIKI_SCRIPT" add_edge research-wiki/ --from "exp:<id>" --to "claim:<cid>" --type supports|invalidates --evidence "<metric or why>"`.
3. Update `research-wiki/ideas/<idea_id>.md`: outcome positive | mixed | negative; fill "Failure / Risk Notes" and "Lessons Learned" when negative, "Actual Outcome" and "Reusable Components" when positive.
4. With the helper: `rebuild_query_pack research-wiki/` and `log research-wiki/ "result-to-claim: exp:<id> verdict=<v> for idea:<idea_id>"`.
5. If 3 or more ideas have failed or been partial since the last `/idea-creator` run, suggest re-running it.
