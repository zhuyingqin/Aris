---
name: research-pipeline
description: "End-to-end research: idea discovery → experiments → independent review → paper (optional). Use when user says \"全流程\", \"full pipeline\", \"从找idea到投稿\", \"end-to-end research\"."
argument-hint: [research-direction] [— resume]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, Agent, Skill
---

# Full Research Pipeline: Idea → Experiments → Submission

End-to-end workflow for: **$ARGUMENTS**

```
/idea-discovery → /experiment-bridge → /experiment-audit → /auto-review-loop → /paper-writing (optional)
   Workflow 1        Workflow 1.5         (advisory)          Workflow 2           Workflow 3
```

This skill sequences the stage skills and carries state between them. Each stage's procedure, gates and budgets live in its own skill; don't restate or bypass them here.

## Constants

- **AUTO_PROCEED = true** — selection checkpoints are informational (see below). `false` → ask and end the turn at each checkpoint.
- **ARXIV_DOWNLOAD = false** — passed to `/idea-discovery` → `/research-lit`.
- **HUMAN_CHECKPOINT = false** — passed to `/auto-review-loop` (pause after each review round).
- **REVIEWER_DIFFICULTY = medium** — `medium` | `hard` | `nightmare`, passed to `/auto-review-loop`.
- **CODE_REVIEW = true**, **BASE_REPO = false**, **COMPACT = false** — passed to `/experiment-bridge` (`COMPACT` also to `/idea-discovery`).
- **AUTO_WRITE = false** — run `/paper-writing` after Stage 4; otherwise stop with `NARRATIVE_REPORT.md`.
- **VENUE = (unset)** — `ICLR`, `NeurIPS`, `ICML`, `CVPR`, `ACL`, `AAAI`, `ACM`, `IEEE_CONF`, `IEEE_JOURNAL`. Needed only when Stage 5 begins; never guessed.

> Override: `/research-pipeline "topic" — AUTO_PROCEED: false, difficulty: nightmare, code review: false, auto_write: true, venue: NeurIPS`

## Checkpoint rule

Resolve `AUTO_PROCEED` once and pass it to every nested workflow.

- **`true`:** a checkpoint is a progress update, not a question. State the result and the chosen next action, then continue in the same turn. Don't ask, sleep or wait for silence.
- **`false`:** present the options, ask, and end the turn; resume only on an explicit reply.

Never implement "ask, then continue if nobody answers" — once the turn ends, silence cannot resume the run.

## Run state and resume

Keep `refine-logs/PIPELINE_STATE.json`:

```json
{"run_id": "<direction-slug>-<date>", "phases": {
  "idea-discovery": "pending", "experiment-bridge": "pending", "auto-review-loop": "pending",
  "summary": "pending", "paper-writing": "pending"}, "gates": {}}
```

Status per phase: `pending → running → done → accepted` (or `skipped`/`failed`). `done` means the stage wrote its artifact; `accepted` only when its gate passed, with the evidence recorded in `gates` (review trace path, verdict, or deterministic check):

| Phase | Accepted when |
|-------|---------------|
| idea-discovery | an idea is selected with novelty check and review recorded in `idea-stage/IDEA_REPORT.md` |
| experiment-bridge | the must-run jobs actually completed and their result files exist |
| auto-review-loop | the loop's own termination rule ended in `ready` or `almost` |
| summary | `NARRATIVE_REPORT.md` written |
| paper-writing | `/paper-writing`'s submission checks passed |

On `— resume`, read the file and start at the first phase that is not `accepted`/`skipped`; re-check the gate of any `done` phase before moving past it. With `AUTO_WRITE = false`, mark `paper-writing` `skipped` after `summary` is accepted.

An unattended schedule driving this run may restart a stalled stage (dead process, no progress), but never decides that work is good enough — every quality verdict comes from that stage's own reviewer gate.

## Stages

### Stage 1: Idea discovery

```
/idea-discovery "$ARGUMENTS" — AUTO_PROCEED: $AUTO_PROCEED
```

Produces `idea-stage/IDEA_REPORT.md` plus, for the top idea, `refine-logs/FINAL_PROPOSAL.md` and `refine-logs/EXPERIMENT_PLAN.md`. (`RESEARCH_BRIEF.md` in the project root is picked up there.)

**Gate 1 — idea selection.** Show the top ideas with pilot signal and novelty status.
- `AUTO_PROCEED = true`: "Selected Idea 1 — [title]. Continuing to Stage 2." and continue.
- `AUTO_PROCEED = false`: recommend one and end the turn. The user may approve, pick another, ask for changes (re-run `/idea-discovery` with the feedback), reject all (re-run with an adjusted direction), or stop (state stays in `IDEA_REPORT.md`).

Stages 2–3 spend GPU time and review rounds; set `AUTO_PROCEED = false` for a human decision before that.

### Stage 2: Experiments

```
/experiment-bridge "$CHOSEN_IDEA_TITLE" — code review: $CODE_REVIEW, base repo: $BASE_REPO, compact: $COMPACT
```

It implements the plan, reviews the code, runs sanity then the full suite through `/run-experiment` (batches included), collects results into `refine-logs/EXPERIMENT_RESULTS.md` and the tracker, and plans ablations when results are positive. Wait for its handoff.

Then run `/experiment-audit` once. It is advisory: WARN/FAIL tags travel with the claims into Stage 3; the pipeline does not stop.

### Stage 3: Review loop

```
/auto-review-loop "$ARGUMENTS — [chosen idea], difficulty: $REVIEWER_DIFFICULTY, human checkpoint: $HUMAN_CHECKPOINT — generate claims from results"
```

The loop owns its reviewer calls, round budget and termination rule, and at the end runs `/result-to-claim` → `CLAIMS_FROM_RESULTS.md`. Output: `review-stage/AUTO_REVIEW.md`. If it ends without `ready`/`almost`, report the actual verdict, termination reason and open blockers; don't restart it or describe the review as passed. A `verdict: REVIEW_UNAVAILABLE` claims file stays unadjudicated.

### Stage 4: Summary and writing handoff

Write `NARRATIVE_REPORT.md` from the chosen idea, the implementation, experiment configs and final results, `AUTO_REVIEW.md` and `CLAIMS_FROM_RESULTS.md`. It contains: problem and core claim; method summary; key quantitative results with the evidence file for each claim and its integrity tag; figure/table inventory (existing vs to be made); limitations and open items.

Append the pipeline report:

```markdown
# Research Pipeline Report
**Direction** / **Chosen idea** / **Dates**
## Journey
- Ideas: generated X → filtered Y → piloted Z → chose 1
- Implementation: …
- Experiments: N runs, total GPU-hours
- Review: N rounds, final verdict, termination reason, advisory score
- Integrity audit: PASS / WARN / FAIL / not run
## Writing handoff
- NARRATIVE_REPORT.md; venue (or "not set"); manual figures needed
## Remaining TODOs
```

### Stage 5: Paper writing (only if `AUTO_WRITE = true`)

Otherwise print: `/paper-writing "NARRATIVE_REPORT.md" — venue: <VENUE>, AUTO_PROCEED: $AUTO_PROCEED` and finish.

The venue binds here. If it is missing — or manual figures are still needed — ask when `AUTO_PROCEED = false`; when `true`, record "paper writing deferred (venue not set / manual figures: …)", leave the phase pending, and finish cleanly for a later resume. Then:

```
/paper-writing "NARRATIVE_REPORT.md" — venue: $VENUE, AUTO_PROCEED: $AUTO_PROCEED
```

When it finishes, add to the report the final PDF path, improvement scores and remaining issues.

Follow `../shared-references/output-versioning.md`, `../shared-references/output-manifest.md` and `../shared-references/output-language.md` for all outputs.

## Rules

- Track GPU-hours across the whole run and flag when nearing the user's limit.
- If a stage fails (no viable idea, experiments crash, review stuck), report what happened and the options; don't force the next stage.

| Stage | Typical duration |
|-------|------------------|
| 1. Idea discovery | 30–60 min |
| 2. Experiments | 30–120 min + run time |
| 3. Review loop | 1–4 h, depending on experiments |
