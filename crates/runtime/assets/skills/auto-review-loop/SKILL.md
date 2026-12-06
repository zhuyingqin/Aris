---
name: auto-review-loop
description: "Autonomous multi-round research review loop: independent `LlmReview` review → fix → re-review until the verdict passes or max rounds. Use for \"auto review loop\", \"review until it passes\", \"自动审稿循环\"."
argument-hint: [topic-or-scope]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Auto Review Loop: Autonomous Research Improvement

Iterate review → fix → re-review until the independent reviewer returns an acceptable verdict or the round budget runs out.

## Context: $ARGUMENTS

## Constants

- **MAX_ROUNDS = 4** — Resolve via `../shared-references/effort-contract.md` (lite=2, balanced=4, max=6, beast=8); an explicit numeric override wins. Upper bound, not a quota.
- **REVIEWER = `LlmReview`** — the reviewer configured in SomniQ Settings; omit `model`. Calling rules: `../shared-references/reviewer-routing.md`.
- **OUTPUT_DIR = `review-stage/`** — log `AUTO_REVIEW.md`, state `REVIEW_STATE.json` *(legacy projects: fall back to `./AUTO_REVIEW.md`, `./REVIEW_STATE.json`)*.
- **HUMAN_CHECKPOINT = false** — when `true`, pause after each review for the user's go/skip/stop.
- **COMPACT = false** — when `true`, recover from `findings.md` + `EXPERIMENT_LOG.md` instead of full logs, and append one line per key finding to `findings.md` each round.
- **REVIEWER_DIFFICULTY = medium** — `medium`: standard review. `hard`: adds the issue ledger (`REVIEWER_MEMORY.md`), adversarial verification of numbers against raw files, and one rebuttal/ruling per round.

> Override: `/auto-review-loop "topic" — compact: true, human checkpoint: true, difficulty: hard`

Do not wrap this skill in a scheduled or recurring task: it loops internally, and a timer re-runs the verdict without new evidence. Schedule the external wait instead (experiments finish → run this once).

## Review Round Protocol (shared)

This is the canonical review mechanic. `/research-review`, `/kill-argument`, `/auto-paper-improvement-loop`, `/rebuttal` and `/resubmit-pipeline` reference it and only state their differences.

1. **Fresh call.** Each round is one self-contained `LlmReview` call; the reviewer keeps no memory between calls. Anything it should know about earlier rounds must be in this round's packet.
2. **Packet = paths, not narrative** (`../shared-references/reviewer-independence.md`). Give: role and venue; scope and acceptance criteria; paths to the claims/draft, code, and **raw** result files; for round 2+, the open issues copied verbatim from the ledger (the reviewer's own words) plus the changed-file list and a diff path. Do not send executor summaries, interpretations, or "we fixed X" claims — the reviewer verifies resolution from the files. When the packet is long, write it to `review-stage/ROUND_<N>_PACKET.md` and send the path. If the reviewer runs in single-request mode (no project read tools), inline the material. Skills that require a context-naive reviewer omit prior issues and diffs entirely.
3. **Reviewer instructions** (include in every packet):
   ```
   Start from the assumption that the work is broken somewhere and find where.
   Verify claims against the files yourself; executor notes are not evidence.
   Report anything actually wrong, then propose the minimum fix that resolves it:
   no speculative machinery, extra metrics, or corner cases this work cannot hit.
   Separate blocking defects from optional improvements. Do not raise the
   acceptance criteria between rounds. A resolved issue reopens only with new
   evidence. Say plainly when something is correct; do not manufacture findings.
   ```
4. **Verdict schema** — require JSON:
   ```json
   {"verdict": "ready | almost | not_ready", "score": 6.5,
    "blocking_issues": [{"id": "R1", "evidence": "file/result reference", "severity": "blocking",
                         "minimum_fix": "concrete action", "status": "open"}],
    "optional_improvements": [], "resolved_issue_ids": []}
   ```
   `score` is advisory. Keep issue IDs stable across rounds; `blocking_issues` lists only open blocking issues.
5. **Record.** Save the full raw response verbatim before parsing, and save a trace per `../shared-references/review-tracing.md` (`save_trace.sh`, or write `.aris/traces/<skill>/<date>_run<NN>/` directly; respect `— trace:`, default `full`).
6. **Fix, then verify.** Implement fixes before re-reviewing; never re-review on a promise. Log each fix with its issue ID, the files changed, and the evidence that it took effect (compile log, rerun output, result file). That log is for the user; the next reviewer judges from the files. If the score regresses, diff the two raw responses and find the criterion that flipped before changing anything.
7. **Failure.** If `LlmReview` errors, follow the failure table in `reviewer-routing.md`. Never substitute a self-review or fabricate a verdict.

## State Persistence

Overwrite `review-stage/REVIEW_STATE.json` at the end of every round:

```json
{"round": 2, "status": "in_progress", "difficulty": "medium", "max_rounds": 4,
 "last_score": 5.0, "last_verdict": "not_ready", "issue_ledger": [],
 "termination_reason": null, "pending_experiments": ["screen_name_1"],
 "timestamp": "2026-03-13T21:00:00"}
```

## Output Protocols

Follow `../shared-references/output-versioning.md`, `../shared-references/output-manifest.md`, and `../shared-references/output-language.md`.

## Workflow

### Initialization

1. Read `REVIEW_STATE.json`:
   - absent → fresh start;
   - `completed` → report its final status; start a new budget only if the user explicitly asks for a new run;
   - `in_progress` → resume regardless of age: restore round, `max_rounds`, verdict, ledger, and pending experiments (legacy state without a budget gets the configured limit, round count kept), reread `AUTO_REVIEW.md`, check pending experiments, continue at round + 1, and log "Recovered from context compaction. Resuming at Round N."
2. Read project narrative, notes, prior reviews, and recent results (compact files when `COMPACT = true`).
3. Create/update `AUTO_REVIEW.md` with a header and timestamp.

### Loop (up to MAX_ROUNDS)

#### Phase A: Review

Build the packet and call `LlmReview` per the protocol above, opening with `[Round N/MAX_ROUNDS of autonomous review loop]` and the role "senior ML reviewer (NeurIPS/ICML level)".

**Hard mode additions:** include `REVIEWER_MEMORY.md` (the ledger) and ask the reviewer to (a) check that every reported number matches the raw output files, (b) check that metrics are computed against ground truth, not model output, (c) look for cherry-picked results, missing ablations, or suspicious hyperparameters, and (d) list which claims it verified and which it could not. Prior suspicion is not evidence.

#### Phase B: Parse Assessment

Validate the schema, then apply exact enum matching (never substring matching). This is the single termination rule:

- `ready` with no blocking issues → finish, verdict `ready`.
- `almost` with no blocking issues → finish, list optional improvements; do not claim fully submission-ready.
- `not_ready`, or any open blocking issue → revise within the remaining budget.
- Inconsistent or malformed output (`ready`/`almost` with blocking issues, `not_ready` with none, unknown verdict, missing fields) → one clarification call per round that resends the original evidence and schema; still invalid → end with `review_error`.
- Budget exhausted, external prerequisite unavailable, or two consecutive rounds with no progress and no materially different evidence-backed approach → end that branch, finish unblocked work, and report unresolved issues without claiming the review passed.

#### Phase B.5: Ledger Update (hard only)

Update `REVIEWER_MEMORY.md`:

| ID | Evidence | Severity | Minimum fix | Status | Resolution evidence |
|----|----------|----------|-------------|--------|---------------------|

Full raw reviews stay in `AUTO_REVIEW.md`; the ledger carries only evidence-backed issues and their resolution.

#### Phase B.6: Rebuttal (hard only)

The executor may contest up to 3 issues, each as Accept / Partially Accept / Reject with an argument and evidence paths. It must be honest: point out a reviewer's factual misreading or argue scope/effort, never misrepresent results. Send one ruling call per round containing the original assessment, the rebuttal, and the evidence paths; the reviewer verifies the cited files itself, rules SUSTAINED / OVERRULED / PARTIALLY SUSTAINED per point, and returns the full updated JSON. Reapply Phase B to that JSON. The executor cannot close a blocking issue by rebuttal alone.

#### Human Checkpoint (if enabled)

Show score, verdict, top blocking issues, and proposed fixes. Accept "go" (all fixes), custom instructions (merge with the reviewer's fixes), "skip 1,3", or "stop" (go to Termination).

#### Phase C: Implement Fixes

Work open blocking issues in priority order, doing only what each minimum fix needs: code changes, experiments (remote GPU via `/run-experiment`), analysis, documentation. Optional improvements do not trigger another round.

- Skip fixes needing excessive compute or unavailable data/models; flag them for the user.
- Prefer reframing or analysis over new experiments when either resolves the concern.
- Add a metric only when it settles a specific blocking issue that existing results cannot.
- Before conceding an issue, try two materially different approaches (alternative baseline or hyperparameters; a weaker theorem or alternative argument). Then concede narrowly and state the bounded damage. Don't spend attempts on known-unavailable data, access, or compute.
- If an experiment runs > 30 minutes, launch it and continue other fixes.
- New citations follow `/paper-write`'s DBLP → CrossRef → `% [VERIFY]` chain; never write BibTeX from memory.

#### Phase D: Wait for Results

Monitor launched experiments, collect results, and run `/training-check` if W&B is configured. Flag training-quality problems in the next packet.

#### Phase E: Document Round

Append to `AUTO_REVIEW.md`:

```markdown
## Round N (timestamp)
- Verdict / score: [verdict] / X/10 — blocking: [IDs]
<details><summary>Reviewer raw response</summary>

[verbatim, untruncated]
</details>
<details><summary>Rebuttal and ruling (hard only)</summary>

[rebuttal; per-point ruling; score X → Y]
</details>

### Fixes (issue ID → files changed → verification evidence)
### Results
### Status: continuing to round N+1 / stopping
```

Write `REVIEW_STATE.json`; append to `findings.md` when `COMPACT = true` (`- [Round N] [positive/negative/unexpected]: finding (metric: X → Y)`). Update project notes every round.

### Termination

1. Set `REVIEW_STATE.json` `status: completed` with the actual `last_verdict` (or null) and `termination_reason` (`ready`, `almost`, `max_rounds`, `no_progress`, `blocked`, `review_error`, `user_stop`). "Completed" means the loop ended, not that review passed. Keep the round count and ledger.
2. Write the final summary to `AUTO_REVIEW.md`, including a `## Method Description` section (1–2 paragraphs on the final method and data flow, used later for architecture figures).
3. When the parent workflow asks for claims and results exist, run `/result-to-claim` → `CLAIMS_FROM_RESULTS.md`. Not after `user_stop` or to extend an exhausted loop. If it is unavailable, say no claim file was produced; if its output is `REVIEW_UNAVAILABLE`, keep it as-is and mark the claims unadjudicated.
4. Without a valid `ready`/`almost`: list remaining blockers with effort estimates and recommend continuing manually or pivoting.
5. Optional: `/render-html "review-stage/AUTO_REVIEW.md" --no-review --state review-stage/REVIEW_STATE.json` for a readable view (non-blocking).

## Key Rules

- Include negative results and failed experiments; never hide weaknesses to win a verdict.
- The review log must be self-contained.
