# Integration Contract

When one skill delegates to another, or to persistent project state, the coupling
is engineered, not assumed. **SKILL.md prose can describe an integration; it
cannot guarantee one.** Prose-only "MUST invoke X" fails under context pressure
and the caller cannot tell. Two real failures share this cause: `/paper-writing`
at `effort: beast` silently skipped all three submission audits because each
phase's detector could return negative; and `/research-wiki init` produced an
empty `papers/` because no paper-reading skill had a working ingest hook.

Any integration whose silent failure would damage the research result provides
the six components below.

## 1. Activation predicate

One explicit test, observable outside the model: a file exists, an argument is
set, an environment variable is present. ✅ `if [ -d research-wiki/ ]`,
✅ `assurance == submission`; ❌ "if the user seems to want this".

## 2. Canonical helper

The logic lives in exactly one script under `tools/` (or one skill's `scripts/`),
and every caller invokes that entrypoint. SomniQ bundles the helpers and extracts
them to a versioned cache at startup; the runtime's **"Helper resolution"**
preamble names the concrete absolute path for this process and is authoritative.
The chain:

1. `<skill-dir>/tools/<helper>` (filesystem skills only)
2. `~/.config/SomniQ/tools/<helper>` (user override, wins over the bundle)
3. `$ARIS_CACHE_DIR/tools/<helper>` (the bundled copy; always present in a normal install)
4. `<project>/tools/<helper>` (legacy layouts)

```bash
# Lookup only; safe with or without set -e / set -u. Do not cd to the git root first.
HELPER=""
for candidate in "$HOME/.config/SomniQ/tools/<helper>" "${ARIS_CACHE_DIR:-.}/tools/<helper>" "tools/<helper>"; do
  [ -f "$candidate" ] && { HELPER="$candidate"; break; }
done
```

Use a semantic variable name (`AUDIT_VERIFIER`, `TRACE_HELPER`, `WIKI_SCRIPT`) so
one skill can resolve several helpers. Skill-local helpers (`figure-spec`,
`render-html`) use the same chain with the suffix `skills/<name>/scripts/<helper>`.
Never hard-code `python3 tools/<helper>` from a skill. If the same 3+ lines of
procedure appear in more than two SKILL.md files, make them a helper.

### Failure policy (each caller picks one)

- **A. Load-bearing gate.** Unresolved helper blocks the gate it serves, e.g.
  `verify_paper_audits.sh` under `assurance: submission`: report
  `submission-ready: no` and still deliver the Final Report with actual audit
  status and blockers.
- **B. Optional side-effect.** Warn and skip; the primary output is still
  delivered (e.g. `research_wiki.py ingest_paper` from a caller skill).
- **C. Forensic record.** Unresolved means write the artifacts directly per their
  schema, never skip (e.g. `save_trace.sh`; see `review-tracing.md`).
- **D1. First-success cascade.** Try sources in priority order, accept the first
  success, record which one; wrap each call in `if ...; then` so a failure
  cascades under `set -e`.
- **D2. Multi-source aggregate.** Call every resolved source, warn per failure,
  proceed if at least one contributed, record `sources_used` in the output.
- **E. Diagnostic.** Capture the exit code into a report; do not propagate it as a
  gate (e.g. `verify_wiki_coverage.sh`).

### Helper policies

| Helper | Policy | Notes |
|---|---|---|
| `verify_paper_audits.sh` | A | Exit code is the source of truth for submission readiness |
| `save_trace.sh` | C | Traces back audit `trace_path` and the independence audit |
| `research_wiki.py` | A in `/research-wiki`; B in caller skills | See `wiki-helper-resolution.md` |
| `verify_wiki_coverage.sh` | E | Coverage gaps are not load-bearing |
| `verify_papers.py` | D1 | If unresolved or failing, emit `verified_papers.json` with every candidate `status=unverified, method=none` and a WARN (`citation-discipline.md`) |
| `arxiv_fetch.py`, `semantic_scholar_fetch.py`, `deepxiv_fetch.py`, `exa_search.py`, `openalex_fetch.py` | D2 when aggregating, D1 when one source suffices | Record which sources contributed |
| `extract_paper_style.py` | A when `— style-ref:` is given | The requested style transfer cannot happen without it |
| `paper_illustration_image2.py` (`preflight`/`finalize`/`verify`) | A, skill-local | Canonical copy under `skills/paper-illustration-image2/scripts/`; `tools/` keeps a shim |
| `figure_renderer.py` | A, skill-local | Canonical copy under `skills/figure-spec/scripts/`; `tools/` keeps a shim |
| `overleaf_audit.sh` | E | Reports sync drift |
| `evidence_check.py` | B | Pre-check before the claim jury (`evidence-precheck.md`) |
| `capture_filter.py` | B | Screen before durable wiki captures (`capture-antipatterns.md`) |
| `threat_scan.py` | B | Injection screen for re-injected content (`injection-hygiene.md`) |
| `iteration_log.py` | B | Stall ledger for unattended loops (`external-cadence.md`) |
| `watchdog.py` | — | Optional process-health monitor on a remote server (tmux/screen sessions, loop state files); detect-only, never a gate |

Add a row here in the same change that makes a skill call a new helper.

## 3. Concrete artifact

Success leaves something a third party can inspect: ✅ `paper/PROOF_AUDIT.json`
with the verdict schema, ✅ `research-wiki/papers/<slug>.md` plus a `log.md` line;
❌ "the model said it ran".

## 4. Visible checklist (long workflows)

Inside a multi-phase workflow, render a checkbox block at the start of the phase
so each row is confronted before claiming done:

```
📋 Submission audits required before submission-ready certification:
   [ ] 1. /proof-checker     → paper/PROOF_AUDIT.json
   [ ] 2. /paper-claim-audit → paper/PAPER_CLAIM_AUDIT.json
   [ ] 3. /citation-audit    → paper/CITATION_AUDIT.json
   [ ] 4. /kill-argument     → paper/KILL_ARGUMENT.json
   [ ] 5. bash "$AUDIT_VERIFIER" paper/ --assurance submission   (resolved per §2)
   [ ] 6. submission-ready: yes only if the verifier exits 0; always deliver the Final Report
```

Skip for one-shot invocations (`/arxiv 2501.12345`).

## 5. Backfill command

A command that takes the missed inputs explicitly and applies them retroactively:
✅ `research_wiki.py sync --arxiv-ids 2501.12345,1706.03762` or `--from-file ids.txt`.
Scanning traces for IDs is at most a labeled best-effort secondary mode.

## 6. Verifier (only when load-bearing)

If silent failure would ship wrong numbers, unsupported claims or bad citations, an
external process validates the §3 artifacts against a schema and its exit code is
the downstream gate (`verify_paper_audits.sh`: exit 1 blocks submission-ready
certification, not report delivery). A diagnostic that only reports
(`verify_wiki_coverage.sh`) is useful but is not a gate.

## Refuse in review

"Optional and automatic" (pick one); "the skill will intelligently decide" (no
predicate); "copy these 10 lines into each caller" (no helper); "the reviewer can
see from the logs" (no artifact); "users should remember to" (no backfill);
"trust the model to self-report completion" when the failure is load-bearing (no
verifier).

## Current integrations

| Integration | Predicate | Helper | Artifact | Backfill | Verifier |
|---|---|---|---|---|---|
| Submission audits | `paper/.aris/assurance.txt` = `submission` | 4 audit skills + `verify_paper_audits.sh` | `paper/{PROOF,PAPER_CLAIM,CITATION}_AUDIT.json`, `paper/KILL_ARGUMENT.json`, `paper/.aris/audit-verifier-report.json` | Rerun the failed audit | `verify_paper_audits.sh` |
| Research wiki ingest | `research-wiki/` exists | `research_wiki.py ingest_paper` | `research-wiki/papers/<slug>.md` + `log.md` | `research_wiki.py sync --arxiv-ids …` | `verify_wiki_coverage.sh` (diagnostic) |
| Image2 illustration | `paper_illustration_image2.py preflight` returns `ok=true` | `paper_illustration_image2.py` | `figures/ai_generated/figure_final.png`, `latex_include.tex`, `review_log.json` | `... finalize --best-image <png>` | `... verify` (skill-local gate) |

See also `assurance-contract.md` (the submission gate under this contract) and
`reviewer-independence.md`.
