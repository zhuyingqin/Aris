---
name: paper-writing
description: "Workflow 3: narrative report → polished PDF via plan, acceptance contract, figures, LaTeX, compile, audits and improvement loop. Use for \"写论文全流程\", \"write paper pipeline\", \"从报告到PDF\", \"paper writing\"."
argument-hint: "[narrative-report-path-or-topic] [— venue: X] [— effort: lite|balanced|max|beast] [— assurance: draft|submission] [— style-ref: <source>]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Workflow 3: Paper Writing Pipeline

Orchestrate a complete paper writing workflow for: **$ARGUMENTS**

```
/paper-plan → contract → figures → /paper-write → /paper-compile
   → audits → /auto-paper-improvement-loop → final audits → Final Report
```

Each phase is a stage skill; this pipeline sequences them, passes options, and owns the checkpoints, the acceptance contract and the submission gate. It does not restate the stage skills — invoke them.

## Constants

- **VENUE = `ICLR`** — any venue in the `/paper-write` table; sets template, citation style and page counting.
- **MAX_IMPROVEMENT_ROUNDS = 2**
- **AUTO_PROCEED = true** — `false` pauses for approval after every phase.
- **HUMAN_CHECKPOINT = false** — passed to `/auto-paper-improvement-loop` (pause after each review round).
- **ILLUSTRATION = `tikz`** — Phase 2b generator: `tikz` (`/latex-diagrams`), `image` (the `SomniImage` tool, optionally with TikZ labels via `/latex-diagrams`), or `false` (diagrams supplied manually). Different figures may use different generators.
- **REVIEWER_MODEL** — the reviewer configured in SomniQ Settings, used through `LlmReview` (omit `model`); every call is a fresh, independent context.

> `/paper-writing "NARRATIVE_REPORT.md" — venue: NeurIPS, illustration: tikz, human checkpoint: true`

## Inputs

1. `NARRATIVE_REPORT.md` (best) — claims, experiments, results, figure descriptions
2. A research direction + results — draft the narrative first
3. An existing `PAPER_PLAN.md` — skip Phase 1 but still run Phase 1.5

**Style reference** (`— style-ref: <source>`, opt-in): run the helper per `../paper-write/references/style-ref.md` before Phase 1, then forward `— style-ref` to writer-side phases only (1, 2/2b, 3, and the fix phase of 5). Never pass it to reviewer/auditor phases (4.5, 4.7, 5.5, 5.6, 5.8, the Phase 1.5 reviewer, or the loop's reviewer).

## Phase 0: Assurance setup

Resolve once, before Phase 1 (first match wins): explicit `— assurance: draft|submission`; else `— effort: max|beast` → `submission`, `lite|balanced` → `draft`; else `draft`.

```bash
mkdir -p paper/.aris && echo "<level>" > paper/.aris/assurance.txt
```

- **draft** — audits run when their content detector fires; missing artifacts do not block.
- **submission** — the four audits (`/proof-checker`, `/paper-claim-audit`, `/citation-audit`, `/kill-argument`) always emit their JSON artifact (`PASS/WARN/FAIL/NOT_APPLICABLE/BLOCKED/ERROR`, never a silent skip), and Phase 6 certifies only through `verify_paper_audits.sh`. Full contract: `../shared-references/assurance-contract.md`. `— effort: beast, assurance: draft` is legal (depth without the gate) but not for real submissions.

Announce: `📋 Assurance: <level> (from <source>)`.

## Phase 1: Plan

Invoke `/paper-plan "$ARGUMENTS"`. Output: `PAPER_PLAN.md`.

Checkpoint — title, sections, figures (auto vs. manual), venue and page budget. Proceed when the user approves or `AUTO_PROCEED=true`; otherwise revise and re-present.

## Phase 1.5: Acceptance contract (before any writing)

The plan says what the paper contains; the contract says what "done" means, negotiated adversarially before the first section is written and graded at the end.

1. **Propose** `PAPER_ACCEPTANCE_CONTRACT.md` from the plan and narrative: **10–20 assertions**, each checkable by reading the final PDF plus results files — every headline claim names its evidence file/table; every abstract number traces to a results file; scope qualifiers the title/abstract must carry; figures that must exist and what each shows; section-level completeness (e.g. the latency claim names the hardware); venue constraints (page limit, anonymization). "Writing is clear" is not an assertion; "every acronym is defined at first use" is. Fewer than ~10 rubber-stamps; more than ~20 stalls on trivia.
2. **Reviewer pushes back:**

   ```
   LlmReview:
     prompt: |
       You are negotiating the acceptance contract for a paper BEFORE it is written.
       Read: <path>/PAPER_PLAN.md, <path>/PAPER_ACCEPTANCE_CONTRACT.md,
       <path>/NARRATIVE_REPORT.md and the results/ files it cites.
       Push back on the contract, not the plan: (a) untestable or vague
       assertions — demand a checkable rewrite; (b) missing assertions — plan
       claims no assertion covers, numbers without a traceability assertion,
       foreseeable overclaims without a scope assertion; (c) assertions the
       evidence cannot satisfy — flag them now. Keep demands proportionate and
       say plainly what is already fine.
       End with exactly one line: CONTRACT_ACCEPTED: yes  or  CONTRACT_ACCEPTED: no
       followed, if no, by numbered revision demands.
   ```

   A missing or malformed verdict line counts as `no`; ask for a corrected verdict without spending a round.
3. **Iterate** up to **3 rounds**: revise per the demands and send a new `LlmReview` call that quotes the previous demands and the revised contract.
4. **Contested fallback:** if round 3 still says `no`, record the unresolved demands verbatim under `## Disputed` and set `status: contested`. This overrides `AUTO_PROCEED` for this one decision: ask the user for a tie-break. If nobody answers (unattended run), continue — Phase 6 then grades only the undisputed assertions and the Final Report must say `Submission-ready: no` with the dispute reproduced.

The file records `status: accepted | contested` and the round count. Once accepted it is **frozen**: Phases 2–5 implement against it and never edit it. If writing shows an assertion is genuinely wrong (not merely inconvenient), raise it at a checkpoint. The contract is a writer-side gate — never give it to `/paper-claim-audit`, whose independence is the point.

## Phase 2: Figures

For every data plot and comparison table in the figure plan, write a plotting script (matplotlib) or LaTeX table over the real result files, save the outputs under `figures/` with the scripts beside them, and collect each figure's include snippet in `figures/latex_includes.tex`. Keep figures already in `figures/` unless a revision was requested. Never fabricate generated samples, photographs or screenshots to fill the plan.

**Phase 2b** (skip if `illustration: false`): for each architecture, pipeline or explanatory figure in the plan, invoke the generator the plan names (`/latex-diagrams`, or the `SomniImage` tool for a scene or conceptual illustration), honouring `illustration:` as the default choice.

Checkpoint — data plots, diagrams (with generator), figures the user must supply. If any are needed, wait for them before Phase 3.

## Phase 3: LaTeX writing

Invoke `/paper-write "PAPER_PLAN.md"`. Its *Confident prose, honest limits* contract governs every drafting and revision step in this pipeline. Output: `paper/` with `main.tex`, `sections/*.tex`, `references.bib`, `math_commands.tex`.

Checkpoint — sections written, unique citation keys, stale files removed, `[VERIFY]` items outstanding.

## Phase 4: Compilation

Invoke `/paper-compile "paper/"` (repair budget per `../shared-references/effort-contract.md`). The build must succeed before Phase 5.

Checkpoint — status, pages (main body + references + appendix), within limit, undefined references/citations. If over the page limit, propose specific cuts before the improvement loop.

## Phase 4.5: Proof verification (theory papers)

If the paper has `theorem`, `lemma` or `proof` environments, run `/proof-checker "paper/"`. Fix FATAL/CRITICAL issues before Phase 5; MAJOR/MINOR may go to the loop. (At `submission`, it emits `NOT_APPLICABLE` otherwise.)

## Phase 4.7: Claim audit

If result files exist (`results/`, `outputs/` JSON/CSV), run `/paper-claim-audit "paper/"`. Fix `FAIL` mismatches before Phase 5; flag `WARN` for manual checking.

## Phase 5: Improvement loop

Invoke `/auto-paper-improvement-loop "paper/"` (with `human checkpoint` if set). Each round: a fresh review of the recompiled draft — no fix summaries or carried-over context — then fixes and a recompile, saving `main_round0_original.pdf`, `main_round1.pdf`, `main_round2.pdf` and `PAPER_IMPROVEMENT_LOG.md`. Calibration cuts both ways: narrow genuine overclaims, state supported claims directly, consolidate generic caveats into Limitations, and add a limitation only when a material one is missing. The loop's final format check enforces overfull-box and page-limit thresholds.

## Phase 5.5: Final claim audit

Re-run `/paper-claim-audit` whenever the paper has numeric claims and raw result files exist — the loop can change numbers or scope without noticing.

```bash
NUMERIC_CLAIMS=$(rg -n -e '[0-9]+(\.[0-9]+)?\s*(%|\\%|±|\\pm|x|×)' \
  -e '(accuracy|BLEU|F1|AUC|mAP|top-1|top-5|error|loss|perplexity|speedup|improvement)' \
  paper/main.tex paper/sections 2>/dev/null || true)
RAW_RESULT_FILES=$(find results outputs experiments figures -type f \
  \( -name '*.json' -o -name '*.jsonl' -o -name '*.csv' -o -name '*.tsv' -o -name '*.yaml' -o -name '*.yml' \) 2>/dev/null | head -200)
```

Both present → run it and fix `FAIL` before the report. Numeric claims without raw files → stop and warn the user. No numeric claims → skip.

## Phase 5.6: Kill-argument review

Run `/kill-argument "paper/"` when the paper is theory-heavy or its title/abstract makes scope or generality claims — it tests whether the paper as a whole survives the strongest rejection paragraph, which local audits cannot.

```bash
THEORY_ENV_COUNT=$(rg -c '\\begin\{(theorem|lemma|proposition|corollary)\}' paper/main.tex paper/sections 2>/dev/null | awk -F: '{s+=$2} END {print s+0}')
SCOPE_HINT=$(rg -i 'general(ization)?|broad|universal|across|any [A-Za-z]+ model|holds for' paper/sections/0*abstract* 2>/dev/null | head -1)
```

| Assurance | Detector (≥ 5 theory environments or a scope hint) | Behavior |
|---|---|---|
| submission | yes | Mandatory. `FAIL`, `BLOCKED` or `ERROR` blocks certification; `WARN` needs explicit user acknowledgment |
| submission | no | Write `KILL_ARGUMENT.json` with `verdict: NOT_APPLICABLE`, `reason_code: not_theory_or_scope_paper` (the verifier requires the record) |
| draft | yes | Advisory; run only with `— kill-argument: true` |
| draft | no | Skip |

Unresolved critical points go into the next improvement-loop round.

## Phase 5.8: Citation audit

If `references.bib` has cited entries, run `/citation-audit "paper/"`: existence, metadata, and whether each cited paper supports the claim it is attached to. `REPLACE`/`REMOVE` verdicts need user approval (they change content claims); `FIX` verdicts are applied with confirmation, then recompile.

## Phase 6: Submission gate and Final Report

### 6.0 Gate

Re-derive the assurance level from `$ARGUMENTS` with the Phase 0 rule — do not trust `paper/.aris/assurance.txt` alone. If the file is missing or disagrees, overwrite it and say so in one line. `draft` → go to 6.1.

At `submission`, print and work through this checklist; the verifier's exit code, not memory of the conversation, says whether audits ran:

```
📋 Submission audits required for submission-ready certification:
   [ ] 0. PAPER_ACCEPTANCE_CONTRACT.md: grade every assertion against the final PDF
          and results files → satisfied / violated / disputed-at-negotiation
   [ ] 1. /proof-checker      → paper/PROOF_AUDIT.json
   [ ] 2. /paper-claim-audit  → paper/PAPER_CLAIM_AUDIT.json
   [ ] 3. /citation-audit     → paper/CITATION_AUDIT.json
   [ ] 4. /kill-argument      → paper/KILL_ARGUMENT.json (Phase 5.6, incl. NOT_APPLICABLE)
   [ ] 5. bash "$AUDIT_VERIFIER" paper/ --assurance submission
   [ ] 6. submission-ready only if row 0 has no violated undisputed assertion AND the verifier exits 0
```

Each audit is its own skill run with a fresh reviewer and no prior audit output as context (`../shared-references/reviewer-independence.md`); each always writes its JSON (`NOT_APPLICABLE` when its detector is negative; `/paper-claim-audit` writes `BLOCKED` when numeric claims lack raw files). A violated undisputed contract assertion blocks certification until fixed or explicitly waived by the user (record waivers in the contract). Without a contract (a run that predates Phase 1.5), mark row 0 "no contract". The verifier reads only the audit JSONs, not the contract — rows 0 and 5 are separate gates.

```bash
AUDIT_VERIFIER=""
for candidate in "$HOME/.config/SomniQ/tools/verify_paper_audits.sh" "${ARIS_CACHE_DIR:-.}/tools/verify_paper_audits.sh" "tools/verify_paper_audits.sh"; do
  [ -f "$candidate" ] && { AUDIT_VERIFIER="$candidate"; break; }
done
[ -n "$AUDIT_VERIFIER" ] || { echo "verify_paper_audits.sh not found (~/.config/SomniQ/tools/, \$ARIS_CACHE_DIR/tools/, ./tools/); submission-ready: no" >&2; exit 1; }
bash "$AUDIT_VERIFIER" paper/ --assurance submission
```

Resolution order per `../shared-references/integration-contract.md` §2.

- **Exit 0** — all mandatory audits present, schema-valid, fresh, no blocking verdict. Read `overall_assurance` in `paper/.aris/audit-verifier-report.json` if present: `provisional` (same-family or legacy review) means `Submission-ready: provisional`, never presented as independently accepted.
- **Non-zero or verifier missing** — `Submission-ready: no`; link the report if it exists (else quote the actual tool error) and give the remedy per row: `MISSING` → run that audit; `STALE` → paper changed after the audit, rerun it; `BLOCKING_VERDICT` (FAIL/BLOCKED/ERROR) → fix, then rerun; `SCHEMA_INVALID` → rerun the audit.

Rerun audits and the verifier only after their inputs change, within the task budget; a recheck must pass before claiming readiness. The gate never keeps the conversation running: always deliver the current artifacts, actual audit status and unresolved blockers.

### 6.1 Final Report (always written)

Fill each phase with its actual status; link only artifacts that exist and label missing outputs or unavailable scores — never turn a failed or skipped phase into a success.

```markdown
# Paper Writing Pipeline Report
**Input**: [...]   **Venue**: [...]   **Date**: [today]
**Assurance**: [draft | submission]
**Submission-ready**: [yes | provisional | no]   <!-- yes iff submission AND contract row 0 clean AND verifier exit 0 AND overall_assurance != provisional -->

| Phase | Status | Output |
|-------|--------|--------|
| 0 Assurance | [completed/blocked/failed/skipped] | paper/.aris/assurance.txt |
| 1 Plan | … | PAPER_PLAN.md |
| 1.5 Acceptance contract | [accepted/contested/no contract] ([N] rounds) | PAPER_ACCEPTANCE_CONTRACT.md |
| 2 Figures | … | figures/ ([N] auto + [M] manual) |
| 3 Writing | … | paper/sections/*.tex ([N] sections, [M] citations) |
| 4 Compile | … | paper/main.pdf ([X] pages) |
| 4.5 Proof audit | [PASS/WARN/FAIL/NOT_APPLICABLE/BLOCKED/ERROR] | PROOF_AUDIT.{md,json} |
| 5 Improvement | … | [score0]/10 → [score2]/10 |
| 5.5 Claim audit | [verdict] | PAPER_CLAIM_AUDIT.{md,json} |
| 5.6 Kill argument | [verdict] | KILL_ARGUMENT.{md,json} |
| 5.8 Citation audit | [verdict] | CITATION_AUDIT.{md,json} |
| 6.0 Verifier | [per-audit status]; exit [code / unavailable] (N/A for draft) | .aris/audit-verifier-report.json |

## Improvement Scores
| Round | Score | Key changes |
## Deliverables
- paper/main.pdf, main_round0_original.pdf, main_round1.pdf, main_round2.pdf, PAPER_IMPROVEMENT_LOG.md, the audit files above
## Remaining Issues
- [unaddressed review items, contract disputes, outstanding [VERIFY] entries]
## Next Steps
- [ ] Visual check of the PDF  - [ ] Supply missing manual figures  - [ ] Submit via OpenReview / CMT / HotCRP
```

## Rules

- Run the phases in order; with `AUTO_PROCEED=false`, present each phase's result and wait.
- Keep every round's PDF for comparison.
- The output is English LaTeX for venue submission. Follow [Output Versioning](../shared-references/output-versioning.md), [Output Manifest](../shared-references/output-manifest.md) and [Output Language](../shared-references/output-language.md).

Upstream workflows: `/idea-discovery` → experiments (`/run-experiment`) → `/auto-review-loop` → `/paper-writing`; `/research-pipeline` covers the first stretch end to end.
