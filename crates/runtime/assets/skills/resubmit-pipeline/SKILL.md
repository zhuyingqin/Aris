---
name: resubmit-pipeline
description: "Workflow 5: text-only resubmit of a paper to a new venue: no new experiments, bib edits or framework changes; prior submissions untouched. Use for \"resubmit pipeline\", \"重投流程\", \"resubmit to <venue>\"."
argument-hint: "[paper-base-dir] [— target-venue: <name>] [— review-corpus: <path>]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Resubmit Pipeline: Text-Only Microedit Mode

Compose a polished paper into a new venue under text-only constraints: **$ARGUMENTS**

## Why This Exists

Resubmit differs from first-submission writing: proofs, experiments, and bibliography are done; the goal is to absorb the previous venue's reviews **without** new experiments, new citations, or framework changes, under tight time; prior submission directories are read-only; and the page limit may shrink. `/rebuttal` writes a response document, not in-paper edits; `/auto-paper-improvement-loop` is the per-round engine but needs someone to pick the base manuscript, migrate the format, set the edit whitelist, queue the reviewer concerns, and decide what must not change. This skill is that orchestration.

**Use when** a paper rejected at venue A goes to venue B within ~1–2 weeks and you have the polished source, B's style files, and A's reviews. **Don't use** when the paper still needs experiments (`/experiment-bridge` → `/auto-review-loop`), structural rewrites (`/paper-writing`), or when you want the rebuttal text itself (`/rebuttal`). If reviews demand new theorems or a new framework, stop with `BLOCKED: out_of_scope_microedit` and ask the user.

## Constants

- **REVIEWER** = `LlmReview` (configured in Settings) for every reviewer call, via the stage skills.
- **ROUNDS = 2** (the improvement loop's default). A 3rd round needs explicit user approval at the round-2 checkpoint; never auto-extend.
- **EFFORT = max** (override `— effort: balanced` when time is very short).
- **ASSURANCE_LEVEL = submission** (`— assurance: draft` relaxes mandatory gates).
- **EDIT_WHITELIST_PATH** = `$NEW_VENUE_DIR/.aris/edit_whitelist.yaml` (generated in Phase 0; user may supply another).
- **NEVER_OVERWRITE = true** — prior submission directories are immutable.

## Inputs

1. **`paper-base-dir`** — polished paper in venue A's format: `main.tex`, `sec/` or `sections/`, `references.bib`, compiled `main.pdf`.
2. **`— target-venue: <name>`** — `iclr`, `icml`, `neurips`, `aaai`, `ijcai`, `colm`, `tmlr`, `uai`, or `other` (+ `— target-style-dir: <path>`). Style files are expected at `<paper-base-dir>/templates/<venue>.{sty,tex,bst}` or a recognized template directory.
3. **`— review-corpus: <path>`** — prior reviews as `.txt`/`.md`, ideally one per reviewer. Missing → `BLOCKED: missing_review_corpus`.

Optional: `— rounds: <int>`, `— assurance: draft`, `— effort: balanced`, `— skip-anonymity-scan` (non-double-blind venues only, e.g. TMLR; otherwise WARN), `— overleaf-target: <project-id>`.

## Pipeline

### Phase 0: Physical Isolation (no edits to existing files)

The new submission is a **sibling** of all prior venue directories.

```bash
NEW_VENUE_DIR="$(dirname "$PAPER_BASE_DIR")/$(echo "$TARGET_VENUE" | sed 's/.*/\u&/')"
# plain mkdir fails if the directory exists — never overwrite a prior submission
mkdir "$NEW_VENUE_DIR" 2>/dev/null || { echo "ERROR: $NEW_VENUE_DIR exists; pick another target or rename it" >&2; exit 1; }
mkdir -p "$NEW_VENUE_DIR/.aris"
```

Composition — copy, never symlink, never `\input{../...}` (symlinks break Overleaf export; cross-directory inputs mutate the shared pool):

1. **`main.tex`** — written fresh from `templates/<venue>.tex`; copy only `\title{}`, `\author{}`, the abstract include, and the section inputs from the base `main.tex`.
2. **`sec/`**, macro files (`math_commands.tex`, …), and **`Figure/`** — `cp -r` into the new directory. Copy `Figure/` in rather than setting `\graphicspath{{../Figure/}}`, which resolves `Figure/foo.pdf` to `../Figure/Figure/foo.pdf`.
3. **Bibliography** — `\bibliographystyle{<venue-bst>}` + `\bibliography{../references}` directly in the new `main.tex`; never `\input` a file that already contains its own `\bibliography{}`.
4. **`.aris/assurance.txt`** containing `submission`, and **`.aris/edit_whitelist.yaml`**:

```yaml
allowed_paths: ["sec/*.tex", "main.tex", "appendix.tex"]
forbidden_paths: ["**/*.bib", "**/*.sty", "**/*.bst", "../*Submission/**", "../*Camera/**", "templates/**"]
forbidden_operations: [new_cite, new_bibitem, new_theorem_env, numerical_claim]
rationale: "Resubmit mode: text-only microedits, paper structure frozen by user constraint."
```

(Schema and detectors: `../auto-paper-improvement-loop/SKILL.md` § Edit Whitelist.)

### Phase 0.5: Health Check + Anonymity Scan (no text edits)

```bash
cd "$NEW_VENUE_DIR" && latexmk -C && latexmk -pdf -interaction=nonstopmode -halt-on-error main.tex 2>&1 | tee compile.log
PAGES=$(pdfinfo main.pdf | awk '/^Pages:/ {print $2}')
LIMIT=$(grep -oE "page_limit: [0-9]+" "templates/$TARGET_VENUE.tex" | awk '{print $2}')
echo "Pages: $PAGES, Limit: $LIMIT"
```

Compile failure → `BLOCKED: phase_0_5_compile_failed` (usual causes: a missing macro, an undefined venue command, `\graphicspath`). Over the limit → queue the Page-Shrink Heuristic for Phase 2.

**Anonymity scan** (double-blind venues; all five layers block equally, because each reveals lab or prior-venue identity):

1. Surface identifiers — author surnames, affiliations, institutions, lab codenames, grant IDs.
2. Self-citation phrasing — `\b(we|our|my|I)\s+(showed|proved|demonstrated|prior work|earlier paper|previous paper)\b` naming the authors' own work → rewrite in third person ("X et al. [year] show…").
3. Acknowledgments and funding — comment out for double-blind.
4. Cross-rebuttal references ("addressing reviewer N's concern from venue X") — remove entirely.
5. Internal links — repo URLs, Slack/wiki links, identifying dataset codenames.

Any hit → `BLOCKED: anonymity_scan_failed` with a per-hit list; the user approves fixes or accepts the risk before Phase 1. Also list leftover `\revise{}`, `\fix{}`, `\new{}`, `\todo{}`, `\textcolor{red}{}` markers for the user to keep or strip.

Output: `BASELINE.md` (page count, anonymity summary, marker list, overfull-hbox count).

### Phase 1: Audit (detect-only)

Run in parallel on `$NEW_VENUE_DIR`:

| Skill | Purpose | Artifact |
|---|---|---|
| `/proof-checker main.tex --restatement-check` | gaps in theorems prior reviewers attacked; main vs. restatement consistency | `PROOF_AUDIT.{json,md}` |
| `/paper-claim-audit` | every number matches proofs/result files | `PAPER_CLAIM_AUDIT.{json,md}` |
| `/citation-audit — soft-only` | wrong-context citations as sentence-rewrite proposals, never bib edits | `CITATION_AUDIT.{json,md}` |

`— soft-only` is required: without it citation-audit proposes bib mutations, which this pipeline forbids.

Atomize each prior review into `KNOWN_WEAKNESSES.md` with stable IDs:

```yaml
- id: W1
  severity: major            # critical | major | minor
  type: scope                # assumption | novelty | scope | rigor | experiment-coverage | framing
  source: reviewer_2_venue_a
  concern: "Theorem 3 states a generic result but the proof only handles a specific regime."
  addressability: text-fixable   # text-fixable | partial | unaddressable-under-constraints
  recommended_fix: "Narrow Theorem 3 to the restricted regime; add a scope qualifier in the abstract."
```

Any critical concern that needs new experiments, theorems, or framework changes → `BLOCKED: out_of_scope_microedit`.

### Phase 2: Microedits via the Improvement Loop

Snapshot, then invoke the loop once with the whitelist and per-round checkpoints:

```bash
rsync -a --exclude='.aris' --exclude='*.pdf' --exclude='*.aux' "$NEW_VENUE_DIR/" "$NEW_VENUE_DIR/.aris/snapshots/round-0/"
/auto-paper-improvement-loop "$NEW_VENUE_DIR/" — edit-whitelist "$NEW_VENUE_DIR/.aris/edit_whitelist.yaml" — assurance: submission — effort: "$EFFORT" — human checkpoint: true
```

Each round's review packet also lists `KNOWN_WEAKNESSES.md` and the three audit reports as paths (prior reviewers' and auditors' findings, not executor narrative — still no fix summaries), with the addendum: "This is a text-only resubmit under a binding edit whitelist. Every proposed fix must cite a W<n> ID or an audit finding ID." Unmapped fixes are not applied.

**Per-round diff gate** (mandatory — small softenings in successive rounds compound into a framing change). At each round checkpoint:

```bash
diff -ruN "$NEW_VENUE_DIR/.aris/snapshots/round-$((ROUND-1))" "$NEW_VENUE_DIR" > "$NEW_VENUE_DIR/.aris/round-$ROUND-diff.txt"
```

Inspect the diff against the whitelist; rerun `/proof-checker --restatement-check` if theorem environments were touched and `/paper-claim-audit` if numbers changed; then snapshot `round-$ROUND`. Snapshots work whether or not the paper is a git repo.

**Convergence** — stop when all hold: no new CRITICAL/MAJOR text-fixable findings versus the deduplicated weakness list; page count ≤ limit; proof, claim, and citation audits all `PASS` or `NOT_APPLICABLE`. If any still fails after `ROUNDS`, ask the user whether to run one more round.

Output: `PAPER_IMPROVEMENT_LOG.md` with per-round diffs, whitelist rejections, and convergence status.

### Phase 3: Adversarial Gate

Run `/kill-argument $NEW_VENUE_DIR/` (no extra flags; `assurance` decides whether `FAIL` blocks). Its output is residual-risk triage, not rewrite orders — a hostile reviewer may demand changes the user banned. For each `still_unresolved` or `partially_answered` point at `critical`: a text-only fix within allowed paths goes to an extra-round queue; anything else goes to a user-escalation queue marked "outside text-only constraint". Run one extra Phase 2 round only if the queue is non-empty and the user's budget allows; otherwise present the escalation queue with a short note on what cannot be fixed under the constraints.

### Phase 4: Final Compile, Diff Report, Overleaf

1. `/paper-compile $NEW_VENUE_DIR/main.tex --venue $TARGET_VENUE` → `COMPILE_REPORT.json` (page limit, fonts, bib, overflow). Overflow → Page-Shrink Heuristic.
2. `/paper-claim-audit $NEW_VENUE_DIR/` once more, so no microedit slipped in an unbacked number.
3. `DIFF_REPORT.md`: `diff -u` of `main.tex` and every `sec/*.tex` against the base, for the user to skim before export.
4. With `— overleaf-target`, use `/overleaf-sync setup <id>` (user confirms in their terminal; token stays in the keychain) and `/overleaf-sync push` (confirmation-gated). Otherwise tell the user to set it up or zip-export.

## Page-Shrink Heuristic

Ordered least to most risky; stop as soon as the limit is met; every step stays inside the whitelist:

1. Compress the conclusion / future work (≈0.3–0.7 pages).
2. Tighten abstract and intro wording ("in this paper, we" → "we") (≈0.2–0.4).
3. Move non-essential figures to the appendix (≈0.5–1 per figure).
4. Move proof sketches and extended remarks to the appendix, keeping statements plus a one-line intuition (≈0.5–2).
5. Turn citation-by-citation related work into a comparison table (≈0.3–0.5).

Never remove experiments, main-text theorems, or citations. Still over → `BLOCKED: page_shrink_failed_under_constraints`; the user relaxes a constraint or picks another venue.

## Master Ledger: `RESUBMIT_REPORT.{md,json}`

Mandatory at `assurance: submission`, schema per `../shared-references/assurance-contract.md`: source dir, target venue and style files, start/end times; pointers to every artifact (`BASELINE.md`, the three audits, `KNOWN_WEAKNESSES.md`, `PAPER_IMPROVEMENT_LOG.md`, `KILL_ARGUMENT.json`, `COMPILE_REPORT.json`, `DIFF_REPORT.md`); SHA256 of every consumed input; all reviewer trace paths (`.aris/traces/<phase>/<date>_run<NN>/`); `audit_skill: resubmit-pipeline`, `verdict`, `reason_code`; a timestamped log of every checkpoint decision; and every user override with its rationale. `verify_paper_audits.sh` checks the four audit artifacts, not this ledger.

## Verdicts

| Verdict | reason_code | Trigger | Recovery |
|---|---|---|---|
| `PASS` | `clean_resubmit` | all gates pass; PDF within limit | submit |
| `WARN` | `partially_addressed_concerns` | gates pass; some weaknesses unaddressable | submit with the list |
| `FAIL` | `kill_argument_unresolved_critical` | critical point unfixable under text-only constraints | relax constraints, escalate, or change venue |
| `NOT_APPLICABLE` | `not_a_resubmit` | no prior reviews / looks like a fresh draft | use `/paper-writing` |
| `USER_DECISION` | `awaiting_phase_<N>_checkpoint` | paused at an anonymity, round-diff, escalation, or page-shrink checkpoint | user answers; decision logged |
| `BLOCKED` | `phase_0_setup_blocked` | target dir exists or templates missing | resolve and rerun |
| `BLOCKED` | `phase_0_5_compile_failed` | initial compile fails | fix compile first |
| `BLOCKED` | `anonymity_scan_failed` | identity hits awaiting approval | approve fixes or skip (non-double-blind only) |
| `BLOCKED` | `missing_review_corpus` | no prior reviews | provide them |
| `BLOCKED` | `page_shrink_failed_under_constraints` | still over the limit | relax a constraint or change venue |
| `BLOCKED` | `out_of_scope_microedit` | critical concern needs experiments/theorems/framework change | full Workflow 1.5 + 3 |
| `ERROR` | `audit_failure` / `loop_failure` | a sub-skill errored | inspect its report, retry |

Only `FAIL` and unrecoverable `BLOCKED` block submission.

## Output Contract

The new venue directory is the deliverable (the base directory is untouched): `main.tex`, `sec/`, `main.pdf`, `RESUBMIT_REPORT.{md,json}`, `BASELINE.md`, `KNOWN_WEAKNESSES.md`, the three audit reports, `PAPER_IMPROVEMENT_LOG.md`, `KILL_ARGUMENT.{json,md}`, `COMPILE_REPORT.json`, `DIFF_REPORT.md`, and under `.aris/`: `edit_whitelist.yaml`, `round-N-diff.txt`, snapshots, and traces.
