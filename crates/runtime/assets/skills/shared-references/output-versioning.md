# Output Versioning Protocol

**Scope.** Applies when a fresh workflow run writes a stage output or reruns a
stage. It does **not** apply when the user asks to modify, revise, polish, fix or
continue an existing artifact: then edit that file in place and rebuild derived
outputs at the same path. Do not create `_v2`, `_new`, `_final` or timestamped
siblings unless the user asks for a new version, backup or comparison copy.

When a run would overwrite an existing output:

1. Write `{FILENAME}_{YYYYMMDD_HHmmss}.{ext}` in the same directory (append `_2`,
   `_3` on a same-second collision).
2. Copy the same content to the fixed name `{FILENAME}.{ext}`.
3. Downstream skills read only the fixed name.

Never delete timestamped files; they are the history.

**Timestamp:** `IDEA_REPORT.md`, `IDEA_CANDIDATES.md`, `REF_PAPER_SUMMARY.md`,
`EXPERIMENT_PLAN.md`, `EXPERIMENT_TRACKER.md`, `EXPERIMENT_RESULTS.md`,
`FINAL_PROPOSAL.md`, `PIPELINE_SUMMARY.md`, `AUTO_REVIEW.md` (new loop only),
`paper/main.tex`, `REFINE_STATE.json`, `REVIEW_STATE.json`.

**Do not timestamp:** append-only files (`findings.md`, `research-wiki/log.md`,
`MANIFEST.md`), per-round files (`refine-logs/round_N_*.md`), the `CLAUDE.md`
dashboard.

## Directory layout

```
project/
├── CLAUDE.md            # dashboard, read by all stages
├── findings.md          # cross-stage discovery log (append-only)
├── idea-stage/          # W1: IDEA_REPORT.md, IDEA_CANDIDATES.md, REF_PAPER_SUMMARY.md, docs/research_contract.md
├── refine-logs/         # W1.5: EXPERIMENT_PLAN.md, EXPERIMENT_TRACKER.md, EXPERIMENT_RESULTS.md,
│                        #       FINAL_PROPOSAL.md, PIPELINE_SUMMARY.md, REFINE_STATE.json, round_N_*.md
├── review-stage/        # W2: AUTO_REVIEW.md, REVIEW_STATE.json
├── paper/               # W3: main.tex, roundN/
└── research-wiki/       # persistent knowledge base
```

## Path fallback

Readers try the stage-scoped path first, then the legacy root path
(`idea-stage/IDEA_REPORT.md` → `./IDEA_REPORT.md`; same for `IDEA_CANDIDATES.md`,
`review-stage/AUTO_REVIEW.md`, `review-stage/REVIEW_STATE.json`). Writers always
use the stage-scoped path. If legacy root files exist and the stage directories do
not, you may offer to move them; move only after the user confirms.

## Stale state

Before reading a state file (`REFINE_STATE.json`, `REVIEW_STATE.json`,
`DSE_STATE.json`), check its modification time. If it is older than 24 hours (or
the skill's own threshold), ask whether to continue with it or start fresh; when
starting fresh, keep a timestamped archive copy.
