---
name: idea-discovery
description: "Workflow 1: from a broad research direction to validated, pilot-tested ideas and a refined plan. Use for \"找idea全流程\", \"idea discovery pipeline\", \"从零开始找方向\", or the full idea workflow."
argument-hint: [research-direction]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebFetch, LiteraturePdfDownload, Skill
---

# Workflow 1: Idea Discovery

Direction: **$ARGUMENTS**

```
/research-lit → /idea-creator → /novelty-check → /research-review → /research-refine → /experiment-plan
   survey        ideas+pilots     confirm novel     outside read       refine method       plan runs
```

This skill sequences the stage skills and keeps one report. Each stage's
procedure, reviewer calls and budgets live in that skill; don't restate or
bypass them here. Deliverables: `idea-stage/IDEA_REPORT.md`,
`idea-stage/docs/research_contract.md`, and for the top idea
`refine-logs/FINAL_PROPOSAL.md`, `refine-logs/EXPERIMENT_PLAN.md`,
`refine-logs/EXPERIMENT_TRACKER.md`. `/research-pipeline` hands these to
`/experiment-bridge` next.

## Constants

- **AUTO_PROCEED = true**: checkpoints are progress updates (see below).
- Pilot budget (passed to `/idea-creator`): **PILOT_MAX_HOURS = 2**,
  **PILOT_TIMEOUT_HOURS = 3**, **MAX_PILOT_IDEAS = 3**,
  **MAX_TOTAL_GPU_HOURS = 8**.
- **ARXIV_DOWNLOAD = false**: when `true`, download the top arXiv PDFs found in
  Phase 1 with `LiteraturePdfDownload`.
- **COMPACT = false**: when `true`, also write `idea-stage/IDEA_CANDIDATES.md`.
- **REF_PAPER = false**: a local PDF, arXiv URL or paper URL to build ideas on.
- **OUTPUT_DIR = `idea-stage/`**.

Override in the arguments, e.g. `— ref paper: https://arxiv.org/abs/2406.04329, compact: true, AUTO_PROCEED: false`.

## Checkpoint rule

Resolve `AUTO_PROCEED` once and pass it to every stage.

- `true`: a checkpoint states the result and the selected next action, then
  continues in the same turn. Do not ask, wait or end the turn.
- `false`: present the options, ask, and end the turn; resume on the user's
  reply.

Never implement auto-proceed as "ask, then continue if there is no reply": once
a turn ends, silence cannot resume it.

## Output hygiene

`idea-stage/IDEA_REPORT.md` is the one canonical report. Pass
`— composed: idea-stage/IDEA_REPORT.md` to `/research-lit`, `/idea-creator` and
`/research-review` so they fold their findings into it instead of writing their
own files. Refinement outputs stay in `refine-logs/` and the report links to
them. Reviewer traces stay under `.aris/traces/`; cite the path. Keep pilot
scripts plus one results file, and delete launcher logs and scratch once their
numbers are in the report. Follow `../shared-references/output-language.md`.

## Phase 0: Brief

If `RESEARCH_BRIEF.md` exists in the project root (or a path is given), it is the
primary context and the argument only sets the direction. Extract: problem and
context; constraints (compute, data, timeline, venue); what was tried and
failed; domain knowledge and non-goals; existing results. Without a brief, use
the argument. If the user wants a brief, write one with those five headings in
1–2 pages, with long material in separate files referenced by path.

## Phase 0.5: Reference paper (only when REF_PAPER is set)

Get the paper (arXiv: `LiteraturePdfDownload`; local PDF: read it; other URL:
`WebFetch`), read the first 5 pages, and write `idea-stage/REF_PAPER_SUMMARY.md`:
title, authors, venue; what they did; key results; limitations and open
questions; improvement directions; and, if a base repo is given, which code
corresponds to the paper. Report the main limitation and directions as a
checkpoint, then continue. Later phases use this summary as context.

## Phase 1: Survey

```
/research-lit "<direction>" — composed: idea-stage/IDEA_REPORT.md
```

Folds a "Literature Landscape" section into the report (the report may not
exist yet; `/idea-creator` creates it next). **Checkpoint:** key findings, gaps
and the selected direction. If the user asks for a different scope, re-run this
phase with it.

## Phase 2: Ideas and pilots

```
/idea-creator "<direction>" — composed: idea-stage/IDEA_REPORT.md
```

Include `REF_PAPER_SUMMARY.md` as context when present; ideas then build on or
improve that paper. `/idea-creator` triages with the reviewer, runs
`/novelty-check` on the reviewer's top picks, pilots the best 2–3 and writes the
ranked ideas.

**Checkpoint:** ideas generated / feasible / piloted, with each top idea's pilot
signal. If the user rejects all of them, collect what is missing and re-run this
phase. Before regenerating, read the already-tried directions (the report's
eliminated ideas and the wiki's failed ideas) and reject candidates too close to
one of them. If the user changes scope, return to Phase 1.

## Phase 3: Novelty confirmation

Run `/novelty-check` for any selected idea whose novelty check is missing or
older than its pilot (for example an idea the user picked, or one the pilot
reshaped). Reuse Phase 2's result otherwise. Record the outcome in a "Novelty
Verification" section. Remove an idea only on an ABANDON that names a published
paper; PROCEED WITH CAUTION continues with its named risk.

## Phase 4: Outside read

```
/research-review "<top idea: method, hypothesis, pilot results, novelty notes>" — composed: idea-stage/IDEA_REPORT.md
```

Ask for the strongest case, the named risks and the cheapest discriminating
next experiment; the core hypothesis is not up for rewriting. Include negative
and failed pilots. The conclusions go into an "Independent Critical Review"
section.

## Phase 4.5: Refine and plan

```
/research-refine "PROBLEM: <anchored problem> | APPROACH: <top idea + pilot results + review>"
/experiment-plan
```

Reviewer risks choose the next tests; they do not add components. If the pilot
was inconclusive, still produce the smallest discriminating next-experiment
plan; a reviewer score alone never downgrades an idea.

**Checkpoint:** problem anchor, method thesis, dominant contribution, must-run
experiment blocks, first three runs. If the user requests changes, run another
`/research-refine` round with the feedback.

## Phase 5: Final report

Finalize `idea-stage/IDEA_REPORT.md`:

```markdown
# Idea Discovery Report

**Direction**: ...  **Date**: ...
**Pipeline**: research-lit → idea-creator → novelty-check → research-review → research-refine → experiment-plan

## Executive Summary
[best idea, key evidence, next step]

## Literature Landscape
## Ranked Ideas
## Novelty Verification
## Independent Critical Review

### Idea 1: [title] — RECOMMENDED
- Pilot: ...
- Novelty: [verdict; closest paper; delta]
- Review: [bottom line; named risks]

### Idea 2: [title] — BACKUP

## Eliminated Ideas
[idea, phase, reason: budget fact / named paper / pilot result]

## Refined Proposal
- `refine-logs/FINAL_PROPOSAL.md`, `refine-logs/EXPERIMENT_PLAN.md`, `refine-logs/EXPERIMENT_TRACKER.md`

## Next Steps
- /experiment-bridge to implement and run the plan
- /auto-review-loop once results exist (or /research-pipeline for the whole flow)
```

The workflow is complete only when the landscape, ranked ideas, novelty
verification and independent review sections each have content and the
`refine-logs/` files exist. Otherwise mark the missing stage `BLOCKED: <stage>`
in the report and say so; do not present it as complete.

**Research contract.** When an idea is RECOMMENDED, write
`idea-stage/docs/research_contract.md`: selected idea and why, problem anchor,
method thesis, core claims each with its success criterion (minimum convincing
evidence), datasets and metrics, budget, and a pointer to the plan.
`/experiment-bridge` implements against it; `/result-to-claim` and
`/ablation-planner` read it as the claims source.

**Compact (COMPACT = true).** Also write `idea-stage/IDEA_CANDIDATES.md`, about
30 lines: a table of the top 3–5 ideas (pilot signal, novelty, review, status)
and the active idea's hypothesis, key evidence and next step. Downstream skills
and session recovery read it instead of the full report.

For a phone/tablet view, `/render-html "idea-stage/IDEA_REPORT.md" --no-review`
is optional; a render failure does not block the workflow.
