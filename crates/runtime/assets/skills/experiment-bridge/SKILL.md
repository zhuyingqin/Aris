---
name: experiment-bridge
description: "Workflow 1.5: implement EXPERIMENT_PLAN.md, review the code, run it, collect initial results. Use when user says \"实现实验\", \"implement experiments\", \"从计划到跑实验\", \"deploy the plan\"."
argument-hint: [experiment-plan-path-or-topic]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Workflow 1.5: Experiment Bridge

Implement and run experiments from plan: **$ARGUMENTS**

```
refine-logs/EXPERIMENT_PLAN.md  →  implement → code review → sanity → deploy → collect  →  /auto-review-loop
refine-logs/EXPERIMENT_TRACKER.md            (LlmReview)    (/run-experiment, /monitor-experiment)
refine-logs/FINAL_PROPOSAL.md
```

Deployment and monitoring details live in `/run-experiment` and `/monitor-experiment`; this skill decides what to run and when.

## Constants

- **CODE_REVIEW = true** — the reviewer checks experiment code before any GPU time is spent.
- **AUTO_DEPLOY = true** — deploy after implementation + review. `false` → stop at the deploy checkpoint and end the turn until the user replies.
- **SANITY_FIRST = true** — run the smallest sanity experiment before the rest.
- **MAX_PARALLEL_RUNS = 4** — bounded by free GPUs.
- **BASE_REPO = false** — a GitHub URL to clone into `base_repo/` and build on; otherwise reuse project code or write from scratch.
- **COMPACT = false** — read `idea-stage/IDEA_CANDIDATES.md` instead of the full report, and append results to `EXPERIMENT_LOG.md`.

> Override: `/experiment-bridge "EXPERIMENT_PLAN.md" — compact: true, base repo: https://github.com/org/project`

## Inputs

`refine-logs/EXPERIMENT_PLAN.md` (best), `refine-logs/EXPERIMENT_TRACKER.md`, `refine-logs/FINAL_PROPOSAL.md`, `idea-stage/IDEA_CANDIDATES.md` or `idea-stage/IDEA_REPORT.md` (fall back to the project root). If none exist, ask the user what to implement.

## Workflow

### Phase 1: Parse the plan

Extract the milestone order (sanity → baseline → main → ablation → polish); per block the dataset/split, compared systems, metrics, setup (backbone, hyperparameters, seeds), success criterion and MUST-RUN vs NICE-TO-HAVE; the GPU-hour budget; and from `FINAL_PROPOSAL.md` exactly what to implement. Report milestone count, must-run/nice-to-have counts and estimated GPU-hours, then continue.

**Research contract:** if `idea-stage/docs/research_contract.md` is missing (idea chosen outside `/idea-discovery`, or an older run), write it now from the selected idea and the plan: problem, method thesis, claims with their success criteria, datasets and metrics, budget. `/result-to-claim` and `/ablation-planner` read it as the claims source.

### Phase 2: Implement

With `BASE_REPO`, `git clone <BASE_REPO> base_repo/`, read its README and entry points, and extend it.

For each milestone in order:
1. Reuse existing scripts, models and loaders; extend, don't duplicate.
2. Write what's missing: training scripts with every hyperparameter in argparse, evaluation computing the planned metrics, data loading, baselines, fixed controllable seeds, results saved as JSON/CSV, logging (W&B if configured).
3. **Evaluation uses the dataset's ground truth** — never another model's output — and the same ground truth for every method; use the benchmark's official eval script when one exists.
4. Self-check: plan hyperparameters all exposed, seeds fixed, results parseable, code matches `FINAL_PROPOSAL.md`.

### Phase 2.5: Code review (CODE_REVIEW = true)

```
LlmReview:
  prompt: |
    Review this experiment implementation for correctness.
    ## Plan: [key sections of EXPERIMENT_PLAN.md]
    ## Method: [from FINAL_PROPOSAL.md]
    ## Code: [project-relative paths of the experiment scripts]

    Check: (1) the code implements the described method; (2) every planned hyperparameter
    is reflected; (3) logic bugs — wrong loss, data split, missing eval; (4) metrics computed
    correctly; (5) evaluation uses dataset ground truth, not another model's output;
    (6) OOM risk, numerical instability, missing seeds.

    Report what is actually wrong here, including rare cases this repo really produces.
    Keep fixes in scope: no speculative machinery (flags, compat layers, wrappers) without
    a failing path it fixes. Say plainly when something is correct; don't manufacture findings.
    Label each issue CRITICAL / MAJOR / MINOR with the exact fix.
```

No CRITICAL → Phase 3. CRITICAL → fix and re-review (max 2 rounds). If `LlmReview` fails, record "code review unavailable" in the tracker and continue.

### Phase 3: Sanity run (SANITY_FIRST = true)

Run the sanity experiment via `/run-experiment` and wait for it. Verify the loop runs, metrics are computed and saved, memory is within bounds, and output matches the expected format.

Environment failures (access, auth, network, driver, install) follow the stop rule in `/run-experiment` Step 2 and are not fixed by editing training code. For code failures, budget **2 patches** on the same failure, then **up to 2 clean reimplements** (4 total):

1. Read the traceback, stderr and log files.
2. Diagnose: OOM → smaller batch or gradient checkpointing; ImportError → install; FileNotFoundError → path or data; CUDA error → GPU availability or model size; NaN → learning rate or preprocessing.
3. Fix and re-run.
4. From the second attempt on, send the failing code and full error log to `LlmReview` for a root-cause diagnosis; apply it and re-run.
5. Two patches failed on the same error → rewrite the failing script cleanly from the plan and research contract. Delete only scripts this phase generated; the plan, tracker, user-authored source, data and results stay.
6. Budget exhausted, or two reimplements fail the same way → stop and report every attempt and log. Identical failures after clean rebuilds usually mean the plan or environment is wrong; say so.

### Phase 4: Deploy

**Checkpoint (AUTO_DEPLOY = false):** list each milestone's run count and GPU-hours, the total against budget, and ask whether to deploy; end the turn.

Deploy milestone by milestone through `/run-experiment` (≥10 jobs or seed grids use its **Batches** section, with per-job status in `EXPERIMENT_TRACKER.md`), up to `MAX_PARALLEL_RUNS` at once, and track with `/monitor-experiment`. Flag any run exceeding 2× its estimated time and move on; warn when GPU-hours approach the plan's budget.

### Phase 5: Collect results

1. Parse output files for the key metrics.
2. If W&B is configured, run `/training-check` on completed or long runs.
3. Update `refine-logs/EXPERIMENT_TRACKER.md` (status, notes, evidence path).
4. Check each run against its success criterion.
5. Write `refine-logs/EXPERIMENT_RESULTS.md`:

```markdown
# Initial Experiment Results
**Date**: … **Plan**: refine-logs/EXPERIMENT_PLAN.md
## Results by Milestone
### M0: Sanity — PASSED / FAILED
### M1: Baselines
| Run | System | Key Metric | Evidence file | Status |
### M2: Main Method …   ### M3: Ablations …
## Summary
- [X/Y] must-run completed; main result: positive / negative / inconclusive
- Ready for /auto-review-loop: YES / NO
```

**COMPACT = true:** append each completed run to `EXPERIMENT_LOG.md` — run id, timestamp, system, key config, primary metric, verdict, reproduce command.

### Phase 5.5: Ablations

If the main results (M2) are positive, run `/ablation-planner`; it appends ablation blocks to the plan and tracker. If they are negative or inconclusive, skip and say so in the summary.

### Phase 6: Handoff

Report scripts implemented, runs deployed and on how many GPUs, must-run and nice-to-have completion, the main result in one sentence, the results and tracker paths, and the next step `/auto-review-loop "[topic]"`. Release any machine you hold (see `/run-experiment` → Rules).

Follow `../shared-references/output-versioning.md`, `../shared-references/output-manifest.md` and `../shared-references/output-language.md` for all outputs.

## Rules

- Follow the plan. Note missing experiments; don't add them.
- Never deploy the full suite before the sanity stage passes.
- The tracker reflects real status after every run.
