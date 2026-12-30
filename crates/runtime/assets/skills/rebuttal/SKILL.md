---
name: rebuttal
description: "Workflow 4: grounded, venue-compliant rebuttal with coverage, provenance and commitment gates, plus follow-ups. Use for \"rebuttal\", \"reply to reviewers\", \"OpenReview response\", \"写rebuttal\"."
argument-hint: [paper-path-or-review-bundle]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Workflow 4: Rebuttal

Prepare and maintain a grounded, venue-compliant rebuttal for: **$ARGUMENTS**

## Scope

Handles text-only rebuttals under strict character/word limits (e.g. ICML single document), per-reviewer threads (OpenReview style), multiple reviewers with shared and specific concerns, and follow-up rounds — with no fabrication, no overpromising, and full issue coverage.

It does not run experiments unless `AUTO_EXPERIMENT = true`, generate new theorem claims, edit or upload a revised PDF, or submit to OpenReview / CMT / HotCRP. New results, derivations, or commitments the user supplies are used as **user-confirmed evidence**.

Lifecycle: idea-discovery → experiment-bridge → auto-review-loop (pre-submission) → paper-writing → **rebuttal** (post-submission).

## Constants

- **VENUE = `ICML`**, **RESPONSE_MODE = `TEXT_ONLY`**.
- **VENUE_MODE = `single_document`** — or `per_reviewer_thread` when each reviewer thread renders independently. Confirm if unclear; it shapes Phases 4 and 7.
- **REVIEWER** = `LlmReview` (configured in Settings; omit `model`) for internal stress tests. Mechanics follow the **Review Round Protocol** in `../auto-review-loop/SKILL.md`.
- **MAX_INTERNAL_DRAFT_ROUNDS = 2** — draft → lint → revise.
- **STRESS_TEST_ROUNDS_BASE = 1** — one round on the full response set, plus focused rounds for `pivotal` reviewers until no new substantive issues; hard cap 5.
- **MAX_FOLLOWUP_ROUNDS = 3** per reviewer thread.
- **AUTO_EXPERIMENT = false** — when `true`, run `/experiment-bridge` for evidence gaps; otherwise present the gaps to the user.
- **QUICK_MODE = false** — when `true`, stop after Phase 3 with `ISSUE_BOARD.md` + `STRATEGY_PLAN.md`.
- **REBUTTAL_DIR = `rebuttal/`**

> Override: `/rebuttal "paper/" — venue: NeurIPS, character limit: 5000`

## Required Inputs

Paper source (PDF, LaTeX, or summary); raw reviews with reviewer IDs; venue rules (name, character/word limit, text-only or revised PDF, rendering mode); current stage (initial or follow-up). If venue rules, limit, or rendering mode are missing, stop and ask before drafting.

## Safety Gates

Do not finalize unless all three pass:

1. **Provenance** — every factual statement maps to `paper`, `review`, `user_confirmed_result`, `user_confirmed_derivation`, or `future_work`.
2. **Commitment** — every promise maps to `already_done`, `approved_for_rebuttal`, or `future_work_only`.
3. **Coverage** — every concern ends `answered`, `deferred_intentionally`, or `needs_user_input`.

Never invent experiments, numbers, derivations, citations, or links; never promise what the user has not approved; with weak evidence, say less. Any added reference goes through `/paper-write`'s DBLP → CrossRef → `[VERIFY]` chain.

## Workflow

### Phase 0: Resume or Initialize

If `rebuttal/REBUTTAL_STATE.md` exists, resume from its recorded phase; otherwise create `rebuttal/` and the output documents. Load paper, reviews, venue rules, and user-confirmed evidence.

### Phase 1: Validate and Normalize

Check venue rules are explicit; copy all reviews verbatim into `rebuttal/REVIEWS_RAW.md`; record metadata in `REBUTTAL_STATE.md`; ask if anything is ambiguous.

### Phase 2: Atomize Concerns → `rebuttal/ISSUE_BOARD.md`

Per atomic concern:
- `issue_id` (R1-C2), `reviewer`, `round`, `raw_anchor` (short quote)
- `issue_type`: assumptions / theorem_rigor / novelty / empirical_support / baseline_comparison / complexity / practical_significance / clarity / reproducibility / other
- `severity`: critical / major / minor; `reviewer_stance`: positive / swing / negative / unknown
- `reviewer_priority`: standard / **pivotal** (low or borderline rating, addressable concerns, enough confidence to move the decision)
- `response_mode`: direct_clarification / grounded_evidence / nearest_work_delta / assumption_hierarchy / narrow_concession / future_work_boundary / structural_distinction
  - `structural_distinction` answers "your method reduces to / is subsumed by X": agree on the local reduction, then show the structural feature your parameterization keeps that X does not, backed by a concrete mechanism (theorem dependency, derivation step, empirical consequence). Never use it without that mechanism.
- `status`: open / answered / deferred / needs_user_input

### Phase 3: Strategy → `rebuttal/STRATEGY_PLAN.md`

1. 2–4 global themes that resolve shared concerns.
2. A response mode per issue.
3. Budget: `single_document` ≈ 10–15% opener, 75–80% per-reviewer, 5–10% closing; `per_reviewer_thread` uses per-thread targets.
4. Mark pivotal reviewer(s) and give them extra drafting and stress-test budget.
5. List blocked claims (ungrounded or unapproved); if blockers remain, pause for the user.

`QUICK_MODE` stops here with a summary: issues per reviewer, shared vs unique concerns, priorities, evidence gaps.

### Phase 3.5: Evidence Sprint (`AUTO_EXPERIMENT = true` only)

For issues tagged `grounded_evidence` with `evidence_source: needs_experiment`: write `rebuttal/REBUTTAL_EXPERIMENT_PLAN.md` (what to run, success criterion, GPU-hours), run `/experiment-bridge` on it, record results in `rebuttal/REBUTTAL_EXPERIMENTS.md`, and tag them `user_confirmed_result`. Failed or inconclusive runs switch the issue to `narrow_concession` or `future_work_boundary`. Skip and flag anything that cannot finish before the deadline.

### Phase 4: Draft

- `single_document` → `rebuttal/REBUTTAL_DRAFT_v1.md`: short opener (thanks + 2–4 global resolutions), numbered per-reviewer responses, short closing (resolved / remaining / why accept). Also `rebuttal/PASTE_READY.txt` with its exact character count.
- `per_reviewer_thread` → one standalone `rebuttal/Reviewer_<ID>_response.md` per reviewer: acknowledge their main thrust, numbered W#/Q# responses, optional shared setup paragraph. No global opener and no "see Reviewer X". When several threads need the same setup/metric text, write it once in `SETUP_METRICS_BLOCK.md` (≤ 150 words) and reuse it verbatim.

Per issue: direct answer → grounded evidence → implication for the paper.

Content heuristics: evidence over assertion; global narrative first (single document); concrete numbers for counter-intuitive points; name the closest prior work and the exact delta in novelty disputes; for theory, separate core from technical assumptions; answer friendly reviewers too.

Defensive moves:
- **Minimum sufficient evidence** — usually one number that maps to *that* reviewer's ask; cut metrics others care about.
- **Pre-registered calibration** — when a threshold or hold-out was fixed before inspecting outputs, say so ("set on hold-out before any generated sample was inspected"). Only when true.
- **Surface non-obvious design choices** (compute-matched ≠ epoch-matched, unusual seed protocol, restricted parameter subset) with numbers, before a hostile reviewer finds them.
- **Concede without surrendering** — accept the local point, then state what remains true and the theorem, mechanism, result, or scope condition that keeps the contribution.

Also write `rebuttal/REVISION_PLAN.md`, the single source of truth for every paper revision the draft promises:
1. Header — title, venue, limit, round, links to the board, plan, and draft.
2. Overall checklist — one atomic edit per line with its `issue_id`, e.g. `- [ ] (R1-C2) Add assumption hierarchy table to §3.1 — commitment: approved_for_rebuttal — status: pending`.
3. The same items grouped by paper location and by severity.
4. Commitment counts (`already_done` / `approved_for_rebuttal` / `future_work_only`) and blocking `needs_user_input` items.
5. Out-of-scope log — concerns that trigger no edit, one-line reason each.

Every draft promise implying an edit must appear in the plan and every plan item must map to an issue and to the draft; on later rounds update checkboxes in place.

### Phase 5: Lints

1. **Coverage** — every issue has a draft anchor.
2. **Provenance** — every factual sentence has a source.
3. **Commitment** — promises approved; draft and `REVISION_PLAN.md` match both ways.
4. **Tone** — flag aggressive, submissive, or evasive phrasing.
5. **Consistency** — no contradictions across replies.
6. **Limit** — exact count; compress redundancy → friendly replies → opener → wording; never drop a critical answer.
7. **Thread-local context** (`per_reviewer_thread`) — each file intelligible alone.
8. **Design-choice scan** — for each experimental claim, could a hostile reviewer find an undisclosed design choice? If so, add a one-line caveat to the setup.

### Phase 6: Stress Test

```
LlmReview:
  prompt: |
    Stress-test this rebuttal. Read: rebuttal/REVIEWS_RAW.md,
    rebuttal/ISSUE_BOARD.md, [draft file(s)], venue rules: [...], paper: [path].
    1. Unanswered or weakly answered concerns?
    2. Unsupported factual statements?
    3. Risky or unapproved promises?
    4. Tone problems?
    5. Which paragraph is most likely to backfire with the meta-reviewer?
    6. Minimal grounded fixes only; do not invent evidence.
    Verdict: safe to submit / needs revision
```

Run the base round, then focused rounds on each pivotal response until no new substantive issues (cap 5). Save each to `rebuttal/MCP_STRESS_TEST_round<N>.md`; the highest number is the final state. Revise any remaining hard blocker before finalizing.

### Phase 7: Finalize

- `single_document`: `rebuttal/PASTE_READY.txt` (plain text, exact count, within the limit) and `rebuttal/REBUTTAL_DRAFT_rich.md` (fuller explanations, `[OPTIONAL — cut if over limit]` sections; useful for follow-ups).
- `per_reviewer_thread`: the per-reviewer files, `SETUP_METRICS_BLOCK.md` if used, and optionally a venue-compliant supplementary figure PDF when the venue allows anonymous figure links (choose a host and style the venue accepts).

Then update `REBUTTAL_STATE.md`, refresh `REVISION_PLAN.md` to match the final draft, and present: counts vs limit (or per-file word counts), the rich draft, checklist counts (pending / approved / deferred), remaining risks, and lines needing manual approval. Optional: `/render-html "rebuttal/REBUTTAL_DRAFT_rich.md"` (non-blocking; never render `PASTE_READY.txt`).

### Phase 8: Follow-Up Rounds

Append new comments verbatim to `rebuttal/FOLLOWUP_LOG.md`; link them to existing issues or create new ones; draft a **delta reply** only; update `REVISION_PLAN.md` in place; rerun the lints. A follow-up stress test is a new `LlmReview` call that quotes the earlier critique. Escalate technically, not rhetorically; concede when the reviewer is right; stop arguing when the reviewer is immovable and there is no new evidence.

## Key Rules

- Keep reviews and stress-test outputs verbatim.
- Structure follows `VENUE_MODE`; the limit is a hard constraint.
- Narrow honest concessions beat broad denials; answer unwinnable points once and move on.
