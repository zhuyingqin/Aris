---
name: auto-paper-improvement-loop
description: "Improve a compiled paper via fresh `LlmReview` review → fix → recompile, 2 rounds. Use for \"改论文\", \"improve paper\", \"论文润色循环\", \"auto improve\", or iterative paper polishing."
argument-hint: "[paper-directory] [— style-ref: <source>] [— edit-whitelist <path>]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Auto Paper Improvement Loop: Review → Fix → Recompile

Improve the paper at: **$ARGUMENTS**

Runs after Workflow 3 (`/paper-plan` → `/paper-figure` → `/paper-write` → `/paper-compile`). Unlike `/auto-review-loop`, which iterates on the **research** (experiments, data, narrative), this loop iterates on **paper quality**: theoretical consistency, claim calibration, missing content, presentation.

## Constants

- **MAX_ROUNDS = 2** — round 1 typically fixes structure (≈4→6/10), round 2 presentation (≈6→7/10); more rounds rarely help writing-only edits. Effort overrides per `../shared-references/effort-contract.md`.
- **REVIEWER** = `LlmReview` (configured in Settings; omit `model`). Mechanics follow the **Review Round Protocol** in `../auto-review-loop/SKILL.md`.
- **REVIEWER_BIAS_GUARD = true** — every round is a **context-naive** review: only the current `.tex` and PDF, no prior review text, no "since last round / we fixed / after applying" language. A fix that is not visible in the files does not count. (Carrying round context once inflated a real 3/10 to a fake 8/10; fresh reviews recovered the 3/10.) Set `false` only to debug the legacy behaviour, which replays the previous review verbatim.
- **REVIEW_LOG = `PAPER_IMPROVEMENT_LOG.md`** in the paper directory.
- **HUMAN_CHECKPOINT = false** — when `true`, pause after each review (go / custom instructions / skip N / stop, as in `/auto-review-loop`).
- **EDIT_WHITELIST = null** — see below.

> Override: `/auto-paper-improvement-loop "paper/" — human checkpoint: true`

## Optional: Style Reference (`— style-ref: <source>`)

Default off. When given, run the helper before Round 1:

```bash
STYLE_HELPER=""
for candidate in "$HOME/.config/SomniQ/tools/extract_paper_style.py" "${ARIS_CACHE_DIR:-.}/tools/extract_paper_style.py" "tools/extract_paper_style.py"; do
  [ -f "$candidate" ] && { STYLE_HELPER="$candidate"; break; }
done
[ -n "$STYLE_HELPER" ] || { echo "ERROR: extract_paper_style.py not found (reinstall SomniQ); --style-ref cannot be satisfied" >&2; exit 1; }
STYLE_STATUS=0
CACHE=$(python3 "$STYLE_HELPER" --source "<source>") || STYLE_STATUS=$?
case "$STYLE_STATUS" in
  0) ;;                                                        # use $CACHE/style_profile.md in the fix phase
  2) echo "warning: style-ref skipped (missing optional dep)" >&2 ;;
  *) echo "error: style-ref failed; aborting loop" >&2; exit 1 ;;
esac
```

Sources: local TeX dir/file, PDF, arXiv id, http(s) URL. For Overleaf, clone with `/overleaf-sync setup <id>` and pass the local path.

The profile only breaks ties on *how* to apply a reviewer's fix (section order, paragraph length, figure density) — never *whether*. Never copy prose, claims, examples, or terminology from it, and never pass the style ref or its cache to the reviewer: the reviewer sees only the paper.

## Optional: Edit Whitelist (`— edit-whitelist <path>`, alias `— edit_whitelist`)

Default off. Callers such as `/resubmit-pipeline` use it to enforce text-only microedits. YAML or JSON, all keys optional:

```yaml
allowed_paths: [sec/*.tex, main.tex]
forbidden_paths: ["**/*.bib", "**/*.sty", "**/*.bst", "../OldSubmission/**"]
forbidden_operations: [new_cite, new_bibitem, new_theorem_env, numerical_claim]
forbidden_deletions: [delete_existing_cite, delete_theorem_env]
requires_user_approval_for: [rewrite_abstract, rewrite_intro_first_para, delete_section]
max_edits_per_round: 30      # accepted edits; excess is deferred to the next round with a warning
rationale: "Resubmit mode: text-only microedits."
```

- Load at start (YAML, then JSON). If loading fails, abort — never proceed unconstrained. Echo `rationale` into an "Edit Whitelist" preamble in the log.
- Paths are matched relative to the paper directory with `fnmatch` semantics (`**` = any depth). An edit is allowed iff it matches `allowed_paths` (when non-empty) and no `forbidden_paths` (which wins on overlap).
- Operation detectors run on **added lines** only:

| Operation | Detector |
|---|---|
| `new_cite` | `\\cite[a-zA-Z]*\{[^}]+\}` |
| `new_bibitem` | `\\bibitem\{[^}]+\}` |
| `new_theorem_env` | `\\begin\{(theorem\|lemma\|proposition\|corollary)\*?\}` |
| `numerical_claim` | a `\b\d+(\.\d+)?%?\b` token absent from the replaced lines |

  `forbidden_deletions` apply the cite/theorem detectors to removed lines; `requires_user_approval_for` pauses for an explicit OK.
- A rejected edit never aborts the round. Log it under `## Rejected by edit_whitelist (Round N)` as `file`, `reason: path | operation`, `pattern` (glob or operation + matched text), `reviewer_concern`. At round end print `Edit whitelist rejected N edits this round (M path, K operation).` and include the list in the human checkpoint if enabled.

## State Persistence

After each round overwrite `PAPER_IMPROVEMENT_STATE.json` (`current_round`, `last_score`, `status`, `timestamp`). On start, resume only if `status` is `in_progress` and the timestamp is within 24 hours (reread the log too); otherwise start fresh. Set `completed` at the end.

## Workflow

### Step 0: Preserve the original

`cp paper/main.pdf paper/main_round0_original.pdf`

### Step 1: Review (each round)

Visually inspect `paper/main.pdf` and rendered figures yourself (`read_pdf_pages` / `ReadMediaFile`) for overflow, clipped labels, and layout issues, and record any visual observations in `paper/.aris/visual_check.md`. List all section `.tex` files, `.bib`, SVG figures, compile logs, and `paper/.aris/visual_check.md`, then call `LlmReview` (text-only read-only reviewer; do not rely on it to open binary PDFs/PNGs):

```
LlmReview:
  prompt: |
    You are reviewing a [VENUE] paper. This is a fresh, zero-context review:
    judge the current LaTeX source, bibliography, SVG figures, compile log,
    and the Executor's visual inspection log.
    Files: [section .tex files], [bib files], [SVG figure files], paper/.aris/visual_check.md.
    Read the LaTeX source (content/logic/tables/captions) and visual_check.md (layout/rendering).

    Act as a senior [VENUE] reviewer. Provide:
    1. Overall score (1-10; 6 = weak accept, 7 = accept)
    2. Summary (2-3 sentences)
    3. Strengths (ranked)
    4. Weaknesses (ranked CRITICAL > MAJOR > MINOR), each CRITICAL/MAJOR
       with a specific, actionable fix
    5. Missing references
    6. Visual review: figure readability (labels, grayscale), caption-figure
       match, layout (orphaned headers, figures far from references), table
       formatting, consistent color scheme
    7. Verdict: ready for submission? Yes / Almost / No

    Judge claim calibration in both directions: ask for narrowing only where
    scope or modality exceeds the evidence; flag stacked hedges, self-defence
    ("we do not claim"), instruction confessions, and generic caveats outside
    Limitations as defects. Also flag narrative defects: progress-report
    structure ("we first tried A, then B"), a story built on a metric the method
    loses, results narrated as defeats instead of explained as tradeoffs,
    experiments with no argumentative duty, an abstract/introduction that opens
    on background instead of problem -> gap -> idea -> strongest result, and a
    conclusion ending on self-negation. A genuine weakness is stated neutrally
    in Limitations; never suggest deleting unfavorable numbers.
    [Review Round Protocol reviewer instructions]
```

Save the raw review verbatim to the log. If `HUMAN_CHECKPOINT = true`, present score, verdict, and weaknesses by severity and wait.

### Step 2: Implement fixes

Order: CRITICAL (assumption mismatches, contradictions) → MAJOR (overclaims, missing content, notation) → MINOR (time permitting). Apply the edit-whitelist gate to every edit when set.

Calibrate claims to evidence and state them directly; generic caveats belong in Limitations; writing instructions are never manuscript content; tone edits must not change facts, negation, modality, scope, comparison direction, or numbers.

| Issue | Fix |
|---|---|
| Assumption–model mismatch | Rewrite the assumption to match the model; add a bridging proposition |
| Genuine overclaim | Narrow the claim to the supported scope/modality — not a softer synonym |
| Supported claim wrapped in caution | Remove redundant hedges; keep qualifiers that make it true |
| Scattered generic caveats | Consolidate into Limitations |
| Story built on a losing metric / results narrated as defeats | Reframe around what the paper wins; explain gaps as tradeoffs only when evidence supports it; keep every number |
| Experiment with no argumentative duty | Cut, shorten, move to appendix, or redesign it to prove something |
| Missing metrics | Add a quantitative table with honest caveats — from existing results only |
| Theorem not self-contained | Add an "Interpretation" paragraph listing dependencies |
| Notation confusion | Rename globally; add a Notation paragraph |
| Missing references | Add via `/paper-write`'s DBLP → CrossRef → `[VERIFY]` chain |
| Theory–practice gap | Frame theory as idealized; add a synthetic-validation subsection (method, not invented numbers) |
| Proof gap | Run `/proof-checker` if `PROOF_AUDIT.md` is missing; fix FATAL/CRITICAL |
| Number mismatch | Run `/paper-claim-audit` if `PAPER_CLAIM_AUDIT.md` is missing; fix mismatches |
| Clutter / passive voice | `/paper-write` Step 5 five-pass audit |
| Keyword drift | Same term for the same thing in every section |

When renaming notation or changing a claim's scope, update every restatement (abstract, intro, method, experiments, theory, conclusion, tables, captions) to the same scope — consistency means matching scope, not copying disclaimers everywhere.

### Step 3: Recompile

```bash
cd paper && latexmk -C && latexmk -pdf -interaction=nonstopmode -halt-on-error main.tex && cp main.pdf main_round<N>.pdf
```

Require 0 errors, 0 undefined references, 0 undefined citations.

### Step 4: Restatement regression check (after every recompile)

Fix rounds reintroduce drift between theorem statements and their appendix restatements (a multi-case split in the main text vs. single-case in the appendix, renamed variables). Compare theorem/lemma/proposition/corollary **statements** (not proofs), main body = files before `\appendix` in `main.tex`, matched by label (else type + order), after normalizing:

```python
import re
def normalize(s):
    s = re.sub(r'%.*', '', s)
    s = re.sub(r'\\label\{[^}]*\}', '', s)
    s = re.sub(r'\\(?:ref|eqref|cref|Cref|cite[a-zA-Z]*)\{[^}]*\}', '', s)
    s = re.sub(r'\\(?:emph|textbf|textit|mathrm|mathbf|mathsf|mathcal|operatorname)\{([^{}]*)\}', r'\1', s)
    s = re.sub(r'\\begin\{[^}]+\}|\\end\{[^}]+\}', '', s)
    return re.sub(r'\s+', ' ', s).strip().lower()
```

Any change in hypotheses, case splits, quantifier order, or defined-object names blocks completion. For drift beyond main↔appendix (abstract, summary tables, contribution lists) or classified drift signatures, also run `/proof-checker --restatement-check`.

### Step 5: Round 2

Repeat Step 1 (a fresh review of the revised files), Step 2, Step 3 (`main_round2.pdf`), and Step 4. Typical round-2 work: synthetic validation of theory, re-checking calibration in both directions (do not re-soften supported claims), formalizing informal arguments, making Limitations specific where a material limit is missing.

### Step 5.5: Kill argument (final round, theory/scope-heavy papers)

If the source has ≥5 theorem-class environments or the title/abstract makes scope/generality claims, run `/kill-argument "$PAPER_DIR"` before the final fixes and read `KILL_ARGUMENT.json`:

- Each point that is `still_unresolved`, or `partially_answered` at `critical`, is deduplicated against the current weakness list; novel ones join the fix list with `recommended_fix` as the action.
- Downgrade an existing weakness on `answered_by_current_text` only after checking the cited file:line yourself.
- `NOT_APPLICABLE` → skip. `BLOCKED`/`ERROR` → log the reason and continue without merging.
- Record the report and merge decisions in the log (and the checkpoint, if enabled).

### Step 6: Format check

Rerun the final compile with `-file-line-error`, then:

```bash
PAGES=$(pdfinfo paper/main.pdf | awk '/^Pages:/ {print $2}')        # vs venue limit
grep -Rho "\\\\label{[^}]*}" paper/main.tex paper/sections 2>/dev/null | sort | uniq -d   # duplicate labels
grep -n "Overfull \\\\hbox" paper/main.log                                               # classify by source file
```

Blocking: any duplicate label; any main-body overfull; appendix overfull > 10pt or visibly clipping; bibliography overfull > 20pt or clipping; page count over the limit. Unclassifiable warnings count as main body. Fix equations with `aligned`/`split`/`multline`, tables by resizing or splitting, text by rephrasing (never global `\sloppy`), bibliography by fixing malformed entries/URLs, and length by moving content to the appendix or compressing tables/figures. Underfull boxes are warnings unless they visibly damage layout.

### Step 7: Document and report

`PAPER_IMPROVEMENT_LOG.md`: a score-progression table (round, score, verdict, key changes), then per round the verbatim review in `<details>`, the fixes implemented, whitelist rejections, kill-argument merges, and the PDF list (`main_round0_original.pdf`, `main_round1.pdf`, `main_round2.pdf`; `main.pdf` = final).

Report to the user: score progression, CRITICAL/MAJOR/MINOR fixed per round, final page count, remaining issues.

## Key Rules

- Keep every PDF version and the full raw review text.
- Never fabricate results; synthetic validation describes methodology, not invented numbers. Never add claims the evidence does not support.
- Whitelist rejections are always logged, never silently dropped.
