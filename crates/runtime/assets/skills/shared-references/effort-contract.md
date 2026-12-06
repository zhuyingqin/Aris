# Effort Contract

Every ARIS skill accepts `— effort: lite | balanced | max | beast` (default
`balanced`). Effort changes breadth, depth and iteration counts; it never changes
review quality or integrity rules. The loop procedure (gather → reason → act →
verify → repeat) is what effort scales, not any single prompt.

## Never changed by effort

Citation verification, reviewer independence, experiment integrity, sanity
checks, and mandatory audit emission at `assurance: submission`
(`assurance-contract.md`). `AUTO_PROCEED` and `difficulty` are the user's choice,
orthogonal to effort. The reviewer model is set in Settings, not by effort.

## Levels

| Level | Tokens | Wall-clock | Implied `assurance` | Use |
|-------|--------|-----------|---------------------|-----|
| `lite` | ~0.4x | ~0.5x | `draft` | Quick exploration, tight budget |
| `balanced` | 1x | 1x | `draft` | Normal workflow |
| `max` | ~2.5x | ~2x | `submission` | Serious submission prep |
| `beast` | ~5-8x | ~3-4x | `submission` | Top-venue sprint; still finite limits |

## Per-skill profiles

| Skill | Dimension | lite | balanced | max | beast |
|-------|-----------|------|----------|-----|-------|
| research-lit | papers found | 6-8 | 10-15 | 18-25 | 40-50 |
| research-lit | query variants | 2 | 5 | 8 | 15 |
| research-lit | deep reads | 3 | 5-8 | 8 | 15 |
| idea-creator | ideas / pilots | 4-6 / 1-2 | 8-12 / 2-3 | 12-16 / 3-4 | 20-30 / 5-6 |
| novelty-check | claims / closest works | 2-3 / top-3 | 3-4 / top-5 | 4-6 / top-8 | all / top-10 |
| research-refine | rounds / papers | 3 / 8 | 5 / 15 | 7 / 24 | 10 / 30 |
| experiment-plan | core exps / seeds / baseline families | 3 / 1 / 2 | 5 / 3 / 3 | 7 / 5 / 4 | 10 / 5 / 5 |
| experiment-bridge | scope | sanity + main | + basic ablation | + top ablation + robustness | full suite + cross-validation |
| run-experiment | launches | smoke + main | + multi-seed | + dry run + manifest | full config + multi-GPU |
| monitor-experiment | depth | latest log | + JSON | + W&B + anomaly | + trend + alerts |
| analyze-results | findings | 3 | 5 | 8 | full + stat tests |
| ablation-planner | ablations | 2-3 | 4-5 | 6-8 | 10 |
| auto-review-loop | rounds / blocking fixes per round | 2 / 1-2 | 4 / 3-4 | 6 / 4-6 | 8 / all open |
| research-review | passes | 1 | 1 + follow-up | 1 + 2 follow-ups | 2 independent + compare |
| experiment-audit | depth | skip | basic 4 checks | full 6 checks | line-by-line + reproduce |
| paper-plan | outline reviews / cites per section | 0 / 2-3 | 1 / 4-5 | 2 / 5-8 | 3 / 8+ |
| paper-figure | caption reviews | 1 | 1 | 2 | 3 |
| paper-write | abstract variants / related-work depth | 1 / shallow | 1 / standard | 2 / deep | 3 / exhaustive |
| paper-compile | fix attempts | 2 | 3 | 4 | 5 |
| auto-paper-improvement-loop | rounds | 1 | 2 | 3 | 5 |
| paper-illustration | render iterations | 2 | 3 | 5 | 7 |
| rebuttal | draft rounds / stress tests | 1 / 0-1 | 2 / 1 | 3 / 2 | 5 / 3 |

## In a skill

Declare `- **EFFORT = balanced** — Override: — effort: max` in Constants, derive the
numeric constants from it, and print the configuration at start:

```
⚡ [effort: max] papers=25, ideas=16, rounds=6
```

Precedence: explicit concrete knob (`review_rounds: 2`) > explicit dimension
override > effort level > skill default. `assurance` resolves independently:
explicit `assurance:` > effort-implied default > `draft`.

## Iteration boundaries

Round and repair counts are upper bounds, not quotas; explicit overrides must be
finite positive integers. Stop early when the acceptance criteria are met. After
two consecutive attempts on the same issue without new evidence or measurable
progress, reassess: continue only with a materially different, evidence-backed
approach (including discarding the attempt and rebuilding from the plan,
`external-cadence.md`), otherwise stop that branch and report its status. Do not
reset counters after compaction or a helper call. Keep doing other unblocked work,
and never turn an exhausted budget into a passing verdict.

Compile repair rounds exclude the initial build, and a build tool's internal passes
count as one build. Fix errors, unresolved references, missing content and visible
clipping; report harmless residual warnings instead of chasing zero warnings,
unless the user requires it.
