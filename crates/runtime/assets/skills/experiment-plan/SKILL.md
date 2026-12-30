---
name: experiment-plan
description: 'Turn a refined proposal into a claim-driven experiment roadmap: ablation matrix, evaluation protocol, run order, compute budget. Use after `research-refine`, or for "实验计划", "experiment plan".'
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, Agent
---

# Experiment Plan: Claim-Driven, Paper-Oriented Validation

Refine and concretize: **$ARGUMENTS**

## Overview

Use this once the method is stable and the question becomes: **which experiments, in what order, defend the paper?** The output is a compact **claim → evidence → run order** roadmap, not a benchmark wishlist. It should show that:

1. the method solves the anchored problem
2. the dominant contribution is real and focused
3. extra complexity is unnecessary
4. any frontier-model component (LLM / VLM / Diffusion / RL) is genuinely useful, not decorative

## Constants

- **OUTPUT_DIR = `refine-logs/`**
- **MAX_PRIMARY_CLAIMS = 2** — one dominant claim plus at most one supporting claim.
- **MAX_CORE_BLOCKS = 5** — keep the must-run story compact.
- **MAX_BASELINE_FAMILIES = 3** — a few strong baselines beat many weak ones.
- **DEFAULT_SEEDS = 3** — when stochastic variance matters and budget allows.

## Workflow

### Phase 0: Load the proposal

Read, if present: `refine-logs/FINAL_PROPOSAL.md`, `refine-logs/REVIEW_SUMMARY.md`, `refine-logs/REFINEMENT_REPORT.md`. Otherwise derive from the prompt. Extract the problem anchor, dominant and optional supporting contribution, critical reviewer concerns, data/compute/timeline constraints, and which frontier primitive (if any) is central.

### Phase 1: Freeze the claims

- **Primary claim** — the mechanism-level contribution
- **Supporting claim** — only if it directly strengthens the main story
- **Anti-claim to rule out** — e.g. "the gain only comes from more parameters / a larger search space", "the modern component is decoration"
- **Minimum convincing evidence** for each claim, as a strong reviewer would judge it

### Phase 2: Storyline

Start from these blocks and delete those not needed:

1. **Main anchor result** — does the method solve the actual bottleneck?
2. **Novelty isolation** — does the dominant contribution itself matter?
3. **Simplicity check** — compare against an overbuilt variant or a tempting extra component the paper rejects.
4. **Frontier necessity check** — compare the chosen modern primitive against the strongest simpler alternative. If the proposal is intentionally non-frontier, say so and skip this block.
5. **Failure analysis / qualitative diagnosis** — what does the method still miss?

Place each block in **main paper**, **appendix**, or **cut**. If a stronger modern baseline exists, use it instead of padding the list.

### Phase 3: Specify each block

Claim tested · why the block exists · dataset/split/task · compared systems (strongest baselines, ablations, variants only) · metrics (decisive first) · setup (backbone, frozen vs trainable, key hyperparameters, budget, seeds) · success criterion · failure interpretation · table/figure target · priority (MUST-RUN / NICE-TO-HAVE).

### Phase 4: Run order

Milestones: **M0 sanity** (data pipeline, metric correctness, quick overfit/toy split) → **M1 baselines** → **M2 main method** → **M3 decision ablations** (novelty, simplicity, frontier) → **M4 polish** (robustness, qualitative, appendix). For each: compute cost, turnaround, stop/go gate, risk and mitigation. Keep must-run separate from nice-to-have.

### Phase 5: Write outputs

**`refine-logs/EXPERIMENT_PLAN.md`:**

```markdown
# Experiment Plan
**Problem**: … **Method Thesis**: … **Date**: …

## Claim Map
| Claim | Why It Matters | Minimum Convincing Evidence | Linked Blocks |

## Paper Storyline
- Main paper must prove: / Appendix can support: / Intentionally cut:

## Experiment Blocks
### Block 1: [Name]
- Claim tested / Why / Dataset-split-task / Compared systems / Metrics / Setup /
  Success criterion / Failure interpretation / Table-figure target / Priority

## Run Order and Milestones
| Milestone | Goal | Runs | Decision Gate | Cost | Risk |

## Compute and Data Budget
- Total GPU-hours / Data preparation / Human evaluation / Biggest bottleneck

## Risks and Mitigations

## Final Checklist
- [ ] Main tables covered  - [ ] Novelty isolated  - [ ] Simplicity defended
- [ ] Frontier contribution justified or not claimed  - [ ] Must-run separated from nice-to-have
```

**`refine-logs/EXPERIMENT_TRACKER.md`:**

```markdown
| Run ID | Milestone | Purpose | System / Variant | Split | Metrics | Priority | Status | Notes |
|--------|-----------|---------|------------------|-------|---------|----------|--------|-------|
| R001   | M0        | sanity  | ...              | ...   | ...     | MUST     | TODO   | ...   |
```

Then tell the user the must-run blocks, the highest-risk assumption, the first three runs, and both file paths.

Follow `../shared-references/output-versioning.md`, `../shared-references/output-manifest.md` and `../shared-references/output-language.md` for all outputs.

## Rules

- Every experiment must change a reviewer belief; otherwise cut it. Design the main table first, then only the ablations that defend it.
- Reuse the proposal's constraints; do not invent budgets or data.
- This skill plans evidence — it never states results.

## Next

`/experiment-bridge` implements and runs this plan; `/auto-review-loop` iterates on the results.
