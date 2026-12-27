---
name: ablation-planner
description: Use when main results pass result-to-claim (claim_supported=yes or partial) and ablation studies are needed for paper submission. "消融实验", "plan ablations".
argument-hint: [method-description-or-claim]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview
---

# Ablation Planner

Design the ablations reviewers will ask for. The reviewer designs them from a reviewer's perspective; the executor checks feasibility and runs them.

## Context: $ARGUMENTS

## When to Use

- Main results pass `/result-to-claim` with `claim_supported` = yes or partial
- The user asks for ablation planning
- `/auto-review-loop` reports missing ablations

## Workflow

### Step 1: Prepare context

Read:
- Method description and components: `idea-stage/docs/research_contract.md` (legacy `docs/research_contract.md`), `refine-logs/FINAL_PROPOSAL.md`, or the project notes
- Current results: `EXPERIMENT_LOG.md`, `refine-logs/EXPERIMENT_TRACKER.md`, or W&B
- Confirmed and intended claims: `/result-to-claim` output or project notes
- Available compute: the server section of the project notes

### Step 2: Reviewer designs the ablations

Send the material as-is; do not pre-filter the component list.

```
LlmReview:
  prompt: |
    You are a rigorous ML reviewer planning ablation studies. Design ablations that
    (1) isolate each novel component, (2) answer questions reviewers will certainly ask,
    (3) test sensitivity to key hyperparameters, (4) compare natural alternative designs.

    Method: [description]
    Components: [removable/replaceable components]
    Current results: [key metrics]
    Claims: [claims and current evidence]

    For each ablation: name (what changes), what_it_tests, expected_if_component_matters,
    priority (1 = must-run … 5 = nice-to-have).
    Also: coverage_assessment, unnecessary_ablations (seem useful, add no insight),
    suggested_order (most information first), estimated_compute (GPU-hours).
```

### Step 3: Normalize into a plan

Append to `refine-logs/EXPERIMENT_PLAN.md`:

```markdown
## Ablation Plan
### Component ablations
| # | Name | What it tests | Expected if it matters | Priority |
### Hyperparameter sensitivity
| # | Parameter | Values | What it tests | Priority |
### Design-choice comparisons
| # | Name | What it tests | Priority |
### Coverage / Unnecessary ablations / Run order / Estimated compute
```

Add one tracker row per ablation run to `refine-logs/EXPERIMENT_TRACKER.md`.

### Step 4: Feasibility (executor)

Check budget against available GPUs, which ablations are config-only vs need code, and which can run in parallel. If the total exceeds the budget, propose cuts and send them back to the reviewer to re-prioritize — don't drop ablations silently.

### Step 5: Run

Config-only ablations first, then those needing code. Smoke-test each, then launch in the suggested order through `/run-experiment` with descriptive names (`ablation-no-module-X`). Record every result in `EXPERIMENT_LOG.md`, including null effects — a component whose removal changes nothing is a finding.

## Rules

- Every ablation has a `what_it_tests` and an `expected_if_component_matters`; no "just try it" runs.
- Component removal/replacement outranks hyperparameter sweeps.
- No ablations of components identical to the baseline.
