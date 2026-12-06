# Assurance Contract

Audits emit machine-readable verdicts. The `assurance` axis decides whether those
verdicts are advisory (`draft`) or load-bearing (`submission`). Used by
`paper-writing`, `paper-claim-audit`, `citation-audit`, `proof-checker`,
`kill-argument`, and the external verifier `verify_paper_audits.sh` (resolved per
`integration-contract.md` §2).

## Why a separate axis from `effort`

`effort` controls depth and cost; `assurance` controls whether skipping an audit is
allowed. They were once conflated, and `effort: beast` produced a "draft-quality"
paper with all three submission audits silently skipped because each was gated on
a content detector.

| `effort` | implied `assurance` |
|----------|---------------------|
| `lite`, `balanced` (default) | `draft` |
| `max`, `beast` | `submission` |

Either can be overridden: `— effort: balanced, assurance: submission` means normal
depth with every audit required; `— effort: beast, assurance: draft` is legal but
not for real submissions.

- **`draft`:** audits run when their detector matches; skipping is allowed; Phase 6
  produces a report regardless.
- **`submission`:** every mandatory audit emits one of the six verdicts below;
  `paper-writing` Phase 6 runs the verifier; the Final Report is tagged
  `submission-ready: yes` only when the verifier exits 0. The report is always
  delivered.

## Verdicts

| Verdict | Meaning | Blocks submission? |
|---------|---------|--------------------|
| `PASS` | All checks passed | No |
| `WARN` | Issues found, none disqualifying | No |
| `FAIL` | Disqualifying issues found | **Yes** |
| `NOT_APPLICABLE` | The audit ran and found nothing to audit (no theorems, no `\cite`, no numeric claims) | No |
| `BLOCKED` | The audit applies but prerequisites are missing (numbers but no `results/`; citations but no `.bib`) | **Yes** |
| `ERROR` | The invocation failed (network, timeout, malformed reviewer output, reviewer unavailable) | **Yes** |

`NOT_APPLICABLE` is a written record that the check happened; a silent skip leaves
none. `BLOCKED` means a load-bearing claim cannot be verified, which is why it
blocks.

## Audit artifact schema

Each mandatory audit writes a JSON artifact (optionally with a Markdown sibling):

```json
{
  "audit_skill": "paper-claim-audit",
  "verdict": "PASS",
  "reason_code": "all_numbers_match",
  "summary": "Verified 23 numeric claims against 4 result files; no mismatches.",
  "audited_input_hashes": {
    "main.tex": "sha256:a3f8...",
    "sections/5.evidence.tex": "sha256:b2d1...",
    "/abs/path/results/run_2026_04_19.json": "sha256:c9e4..."
  },
  "trace_path": ".aris/traces/paper-claim-audit/2026-04-21_run01/",
  "reviewer_model": "<model LlmReview actually ran>",
  "executor_model": "<executor model, optional>",
  "generated_at": "2026-04-21T14:23:01Z",
  "details": {}
}
```

- `audited_input_hashes`: SHA-256 of every consumed file. Keys are paths relative
  to the paper directory passed to the verifier (never prefixed `paper/`), or
  absolute paths for files outside it. The verifier rehashes and flags `STALE` on
  any change.
- `trace_path`: the reviewer prompt/response trace (`review-tracing.md`); required
  and must be non-empty.
- `reviewer_model`: the reviewer that produced the verdict, so independence can be
  checked. A deterministic check records `deterministic:<tool>`, but the four
  semantic audits (proof, claims, citations, kill-argument) need a model review.
- Required fields: everything above except `executor_model` and `details`.

A PASS is a second opinion from an independent reviewer, not ground truth: it
lowers risk, it does not transfer accountability (`acceptance-gate.md`).

## Verifier contract

`verify_paper_audits.sh <paper-dir> [--assurance draft|submission]` is the single
source of truth for "are the mandatory audits complete and current?" It locates
each expected artifact, validates the required fields and verdict, rehashes
`audited_input_hashes`, checks `trace_path`, writes
`<paper-dir>/.aris/audit-verifier-report.json`, and exits 1 at `submission` on any
missing artifact, schema problem, `STALE`, `FAIL`, `BLOCKED` or `ERROR`. A crash of
its own analyzer counts as blocking, never as a pass.

Non-zero exit blocks submission-ready certification, not the Final Report. Always
deliver the current artifacts, verdicts, unresolved blockers and what would resolve
them; a missing verifier cannot certify readiness. Retry only after relevant inputs
change and within budget, otherwise finish with `submission-ready: no`. When inputs
go stale, rerun only the audits whose inputs or dependencies changed.

## Child audits: always emit, never block

`paper-claim-audit`, `citation-audit` and `proof-checker` always write a verdict
artifact, including on detector-negative and error paths, and never stop the
parent themselves. The parent (`paper-writing` Phase 6 plus the verifier) decides
blocking from the assurance level; that decision lives only there.

## Examples (`effort: beast` ⇒ `submission`)

- **Theory paper:** proof-checker, paper-claim-audit, citation-audit all PASS/WARN
  → verifier green → `submission-ready: yes`.
- **Position paper:** proof-checker and paper-claim-audit `NOT_APPLICABLE`,
  citation-audit PASS → green, with a note that nothing numeric or theoretical was
  audited.
- **Empirical paper without raw results:** paper-claim-audit `BLOCKED`
  (`no_raw_evidence`) → verifier exit 1 → `submission-ready: no`, naming the
  missing `results/` (or `— assurance: draft`).
- **Edited after auditing:** the changed `.tex` hash marks the claim audit `STALE`
  → `submission-ready: no` until that audit is rerun.
