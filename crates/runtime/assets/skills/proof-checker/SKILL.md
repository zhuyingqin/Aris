---
name: proof-checker
description: "Verify and fix a LaTeX proof: obligation ledger, independent reviewer audit, counterexample pass, full-derivation fixes, re-review, audit report. Use for \"检查证明\", \"审证明\", \"verify proof\", \"proof check\"."
argument-hint: "[path-to-tex-file or proof-description] [--deep-fix] [--restatement-check]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Proof Checker: Rigorous Mathematical Verification & Fixing

Verify a proof through independent adversarial review, fix the gaps found, re-review until the acceptance gate holds or rounds run out, and record every proof obligation.

## Context: $ARGUMENTS

## Constants

- MAX_REVIEW_ROUNDS = 3
- Reviewer: `LlmReview` (omit `model`; uses the reviewer configured in SomniQ Settings — see `../shared-references/reviewer-routing.md`). The executor reads the proof, builds the ledger and implements fixes; the reviewer critiques. Send the actual math (or file paths), never a summary.
- AUDIT_DOC: `PROOF_AUDIT.md` at the paper directory root next to `main.tex` (cumulative log; `paper/PROOF_AUDIT.md` under `/paper-writing`)
- SKELETON_DOC: `PROOF_SKELETON.md` (obligation ledger)
- REPORT_TEX: `proof_audit_report.tex` (before/after PDF)
- STATE_FILE: `PROOF_CHECK_STATE.json` (recovery; if it shows an unfinished run, resume from the recorded phase)

### Acceptance gate

The proof passes only when all hold:
1. No open FATAL or CRITICAL issue.
2. Every theorem/lemma has explicit hypotheses, a proof with every interchange justified, and every application discharges its hypotheses in the ledger.
3. Every big-O/Θ/o statement declares its parameter dependence and uniformity scope.
4. The counterexample pass ran on all key lemmas (attempts logged even when none succeed).

Reviewer agreement and an unsuccessful counterexample search do not by themselves discharge an obligation; a derivation, a cited result with verified conditions, or a checked formal proof does.

## Issue taxonomy

| Group | Categories |
|---|---|
| **A. Logic & structure** | UNJUSTIFIED_ASSERTION (claim with no proof/reference) · UNPROVEN_SUBCLAIM ("clearly"/"by symmetry" hiding a lemma) · QUANTIFIER_ERROR (∀/∃ order, missing "for sufficiently small κ") · IMPLICATION_REVERSAL · CASE_INCOMPLETE (singular covariance, zero weight, non-unique argmin) · CIRCULAR_DEPENDENCY · LOGICAL_GAP |
| **B. Analysis & measure** | ILLEGAL_INTERCHANGE (limit/E/derivative/integral swapped without DCT/MCT/Fubini) · NONUNIFORM_CONVERGENCE · MISSING_DOMINATION · INTEGRABILITY_GAP · REGULARITY_GAP · STOCHASTIC_MODE_CONFUSION (a.s. / in prob. / L² / in expectation) |
| **C. Model & parameters** | MISSING_DERIVATION (quantity used, never derived) · HIDDEN_ASSUMPTION · INSUFFICIENT_ASSUMPTION (counterexample exists, e.g. moments admitting two-point laws) · DIMENSION_TRACKING · NORMALIZATION_MISMATCH · CONSTANT_DEPENDENCE_HIDDEN ("C" depends on d, n, K) |
| **D. Scope & claims** | SCOPE_OVERCLAIM · REFERENCE_MISMATCH (cited theorem's hypotheses unverified at point of use) |

## Severity

**Status** (what is wrong): INVALID (false as written) · UNJUSTIFIED (may be true, not established) · UNDERSTATED (true only with stronger assumptions) · OVERSTATED (true only with weaker conclusion) · UNCLEAR (ambiguous notation/definition drift).
**Impact**: GLOBAL (breaks the main theorem or core chain) · LOCAL (side result) · COSMETIC.

| Label | Definition |
|---|---|
| **FATAL** | INVALID + GLOBAL |
| **CRITICAL** | INVALID + LOCAL, or UNJUSTIFIED + GLOBAL |
| **MAJOR** | UNJUSTIFIED + LOCAL, or UNDERSTATED/OVERSTATED + GLOBAL |
| **MINOR** | clarity / notation / bookkeeping that does not change claims |

## Side conditions for common theorems

Whenever one of these is applied, every listed condition must be verified at that point:

| Theorem | Required conditions |
|---|---|
| DCT | a.e. pointwise convergence + integrable dominating function |
| MCT | monotone increasing + non-negative |
| Fubini / Tonelli | product measurability + integrability (Fubini) or non-negativity (Tonelli) |
| Leibniz rule | continuity of integrand + dominating function for the derivative |
| Implicit function theorem | C¹ + non-singular Jacobian |
| Taylor with remainder | sufficient differentiability + stated remainder form |
| Jensen | convexity + integrability |
| Cauchy–Schwarz | correct inner-product space + integrability of both factors |
| Weyl / Davis–Kahan | symmetry/Hermiticity + perturbation-bound conditions |
| Analytic continuation | connected domain + identity-theorem conditions |
| WLOG reduction | invariance under the claimed symmetry + reduction is lossless |

## Workflow

### Phase 0: Preparation

Locate the main `.tex` file(s); read the whole proof; list every theorem, lemma, proposition, corollary, definition and assumption; read reference material; build a section map with line numbers and key claims; identify the main theorem and its assumptions.

### Phase 0.5: Proof-obligation ledger

Write `PROOF_SKELETON.md` with:

1. **Dependency DAG** — nodes are definitions, assumptions, lemmas, theorems; edges are "uses". Detect cycles, including semantic ones (a lemma using a corollary that quietly depends on it).
2. **Assumption ledger** — for each result, every hypothesis with the `file:line` where the paper claims to discharge it, or `UNVERIFIED` when it cites no location. This records where a discharge is claimed, not whether it is valid. Also note which assumptions are actually used versus merely stated.
3. **Typed symbol table** — e.g. `κ : scalar ∈ (0,1), depends on (d, α_t, Σ, μ)`; `B^even : matrix ∈ ℝ^{(L+1)×(L+1)}, symmetric PSD`. Flag symbols whose meaning or type changes.
4. **Canonical quantified statements** — each result restated with explicit quantifiers, domains and limit order, e.g. `∀K ≥ 3, ∀π ∈ Π_K \ E_K, ∃κ_0 > 0 ∀κ ∈ (0, κ_0): h = Θ(κ^α) [uniform in π on compacts]`. If that is impossible, mark it `UNCLEAR — needs disambiguation`.
5. **Micro-claims** — each nontrivial step in sequent form: context ⊢ goal, the justification rule, its side conditions, and where the paper claims to discharge them.
6. **Limit-order map** — every asymptotic statement with its limit, the parameters held fixed, and its uniformity scope; flag ambiguity.

For a long paper the ledger can be extracted in parallel: freeze source units (theorem/lemma/proof blocks with stable anchors) in source order, split them into at most 8 shards, and give each `Agent` its unit IDs and the output schema `{shard_id, assigned_unit_ids, covered_unit_ids, entries, errors}`, with obligation IDs derived from the unit ID (e.g. `THM-3:OB-004`). Shards extract only — they never mark a step proved or sound; validity is the reviewer's call in Phases 1 and 3. Retry a failed shard once yourself, sequentially. Build the DAG, cycle check and cross-section symbol consistency only after every source unit is covered; an uncovered unit makes the check `BLOCKED`. Coverage shows that every unit was read, not that every obligation was found.

### Optional: Lean for a specific obligation

When the user asks for Lean, or one obligation warrants formal checking, delegate that obligation and its original hypotheses to `/lean-formalize`. Record the checked scope, exported declaration, statement-alignment evidence, build output and transitive-axiom audit, then resume. A proved sublemma closes only its own obligation. The overall audit, acceptance decision and `PROOF_AUDIT.json` stay here; the Lean task returns evidence and does not start another `/proof-checker` run. Routine checks do not need Lean.

### Phase 1: First review

Send the complete proof (or its file paths) with this checklist:

```
LlmReview:
  prompt: |
    You are performing a rigorous mathematical proof review. For every theorem,
    lemma and proposition, check all of the following.

    A. DEFINITIONS: symbols whose meaning is ambiguous or changes.
    B. HYPOTHESIS DISCHARGE: for each APPLICATION of a lemma/theorem, list each
       hypothesis and whether and where it is verified.
    C. INEQUALITIES: direction, missing absolute values, missing conditions
       (convexity, PSD, integrability).
    D. INTERCHANGES: every limit/derivative/expectation/integral swap, the
       justifying theorem (DCT/MCT/Fubini/Leibniz), conditions verified/missing.
    E. PROBABILITY MODE: a.s. / in prob. / in expectation / w.h.p.; are
       transitions justified?
    F. UNIFORMITY & CONSTANTS: for every O(·), o(·), Θ(·), ≲, uniform over
       which parameters; hidden parameter dependence.
    G. EDGE CASES: try to break each key lemma with a 1D, low-rank or
       extreme-parameter construction.
    H. DEPENDENCIES: cycles or forward references to unproven results.

    Per issue: id; status (INVALID / UNJUSTIFIED / UNDERSTATED / OVERSTATED /
    UNCLEAR); impact (GLOBAL / LOCAL / COSMETIC); category [taxonomy];
    location; statement (what the proof claims); why_invalid; counterexample
    (YES + description / NO / CANDIDATE + attempt); affects (downstream
    results); minimal_fix.

    [FULL PROOF CONTENT OR FILE PATHS]
```

With `--deep-fix`, append the block in "Deep-fix mode" after the per-issue format (additive; the checklist and format above stay as they are). Parse the response into a structured issue list in `PROOF_AUDIT.md`.

### Phase 1.5: Counterexample red team

For every CRITICAL or MAJOR issue, and every key lemma that introduces a new inequality, an identifiability/uniqueness claim, a curvature/PSD/strong-convexity assertion, a uniform-in-parameter claim, or a convergence-mode upgrade, try to break it:

| Strategy | Description |
|---|---|
| Dimensional collapse | d = 1 or 2, K = 2, small n |
| Degeneracy | singular covariance, tiny weight, overlapping or identical components |
| Extremal distributions | two-point ±a, bounded non-sub-Gaussian, heavy tails |
| Adversarial scaling | parameters that make neglected terms dominate |
| Numeric falsification | encode the lemma as a function and brute-force a small domain |

Label "counterexample found" only when verified algebraically; otherwise "candidate — needs verification". Log every attempt in `PROOF_AUDIT.md`.

### Phase 2: Fixes (FATAL → CRITICAL → MAJOR → MINOR)

1. **Choose a strategy** and log it: ADD_DERIVATION, STRENGTHEN_ASSUMPTION, WEAKEN_CLAIM, or ADD_REFERENCE (cite a known result and verify its conditions). Changing a theorem statement is a scope decision; propagate any strengthened assumption to the main theorem.
2. **Derive the fix** completely; a new lemma gets full theorem–proof form. Fix exactly what is broken.
3. **Edit the `.tex`**, preserving existing `\label`s.
4. **Record it:**

```markdown
### Fix N: [SHORT TITLE]
**Issue**: [id] [CATEGORY] — [description]
**Severity / Status / Impact**: ...
**Fix strategy**: ADD_DERIVATION / STRENGTHEN_ASSUMPTION / WEAKEN_CLAIM / ADD_REFERENCE
**Location**: Section X, lines Y–Z
**BEFORE** / **WHY WRONG** (with counterexample if any) / **AFTER** / **KEY EQUATION**
**PROOF OBLIGATIONS ADDED** / **DOWNSTREAM EFFECTS**
```

5. **Compile** (`LaTeXCompile`, or `pdflatex -interaction=nonstopmode <file>.tex`) and check for errors and undefined references.

### Phase 3: Re-review

`LlmReview` keeps no memory, so each round is a fresh call that restates the reviewer's Phase 1 issue list verbatim plus the locations of the fixes, and asks for the same checklist on the current text. This in-run restatement is the deliberate exception to the "no prior feedback" rule in `../shared-references/reviewer-independence.md`: the reviewer needs it to judge whether a fix closed its gap. Check the acceptance gate; if it fails, repeat Phases 2–3 up to MAX_REVIEW_ROUNDS.

### Phase 3.5: Global closure

- **Statement–conclusion match** — the proof ends with exactly the stated claim (quantifiers, constants, uniformity).
- **All obligations discharged** — every DAG node is proved or is an assumption stated in the theorem.
- **Case coverage** — cases partition the domain and include boundary/degenerate cases.
- **Induction** — base case, step, correct use of the hypothesis, strictly decreasing measure.
- **WLOG** — every reduction has a micro-claim proving it lossless.
- **No silent strengthening** — strengthened assumptions appear in the main theorem.

**Blind second review.** For each fix that resolved a FATAL or CRITICAL issue, send only the fixed section to a fresh `LlmReview` with no prior critique: "Blind review of the following proof section. You have not seen any prior review. Check every step for correctness, hidden assumptions, illegal interchanges and counterexamples." New issues re-enter Phase 2.

**Regression.** Re-check DAG acyclicity, rerun the counterexample pass on every lemma downstream of a modified result, and write an assumption-delta report (what became stronger or weaker).

### Phase 3.6: Restatement regression (`--restatement-check`, opt-in)

Runs only with the flag, between Phase 3.5 and 3.9. It catches drift between a canonical theorem and its restatements elsewhere (abstract, introduction, "Key Contributions"/"Summary" lists, tables, captions, discussion) — e.g. a partly conditional theorem summarized as unconditional, `O(d²K²)` written as `O(K²)` in a table, a squared envelope shown first-order in a remark, a dropped "for $n \ge n_0$".

1. Collect every labeled `theorem`/`lemma`/`proposition`/`corollary` block: `(label, statement, file:lines)`.
2. For each label, collect candidates: every `\ref`/`\cref`/`\Cref` with two surrounding sentences, table rows naming the label, informal name or constants, contribution/summary bullets, and abstract/introduction paraphrases.
3. Normalize spacing macros and math delimiters, then classify drift as `conditional_loss`, `scope_change`, `quantifier_loss`, `regime_envelope_change`, `constant_change` or `variable_rename`.
4. Report each as `details.restatement_drift`; default severity MAJOR, MINOR if purely cosmetic, CRITICAL only when another proof uses the restated version as if canonical (then it may also be mirrored into `issues`).

This phase is advisory: it fixes nothing automatically and does not change `issues` or the verdict rule. If the scan cannot complete (unreadable `.tex`, duplicate label, no labeled theorem block), emit `restatement_drift: []` and `restatement_check_status: "unavailable"` with a note; every other phase runs normally.

### Phase 3.9: Unrecoverable proof

If the gate still fails after MAX_REVIEW_ROUNDS, write a Proof Unrecoverable Report instead of declaring success: the minimal set of blocking FATAL/CRITICAL issues; salvage options ranked (weaken claim, strengthen assumptions, add lemmas, restructure); which parts remain reusable; recommended next steps.

### Phase 4: Audit report

Generate `proof_audit_report.tex`: an overview table (two-axis severity, category, fix strategy, status); the before → after logic chain; per fix the original step, why it was wrong, counterexample if any, the full derivation and remaining subtleties; the proof-obligation diff; a summary of what is now proven, still assumed, and open; colored boxes (BEFORE red, AFTER green, WHY WRONG orange, KEY INSIGHT blue, WARNING yellow). Compile twice. Optionally render `PROOF_AUDIT.md` with `/render-html "PROOF_AUDIT.md" --json "PROOF_AUDIT.json"`; a render failure does not affect the audit.

### Phase 5: State

```json
{ "status": "completed", "rounds": 2, "fatal_fixed": 0, "critical_fixed": 3,
  "major_fixed": 2, "minor_fixed": 1, "counterexamples_found": 1,
  "counterexample_candidates": 2, "acceptance_gate": "PASS", "timestamp": "..." }
```

## Deep-fix mode (`--deep-fix`, opt-in)

The default `minimal_fix` is a short pointer, which suits most runs; repair-grade plans cost far more reviewer output. Use the flag when the fix will be applied in the same session, when a previous `minimal_fix` was too vague ("redo the Schur step"), or for algebra-heavy proofs. Append to the Phase 1 prompt:

```
    ## DEEP-FIX OUTPUT
    For each issue also give a deep_fix_plan an executor can apply in one edit pass:
    - issue_id
    - corrected_statement: LaTeX, paste-ready, explicit quantifiers, regime
      conditions and uniformity scope
    - changed_equations: [{before, after}] in LaTeX
    - downstream_labels: \label keys that must be re-checked or rewritten
    - minimal_tex_patch_plan: ordered [{file, anchor_old (unique snippet),
      replacement_new}]
    - closure_tests: 2-5 checks to run after applying (e.g. "limit case γ→0
      reduces to identity", "dimension count matches")

    ## ALGEBRA / TYPE SANITY
    If an issue uses Schur, Young, Cauchy-Schwarz, Hölder, a quadratic form,
    an operator norm or power counting, add algebra_sanity:
    - dimension_table {symbol: type}
    - power_count per side (mismatch = INVALID)
    - zero_coupling_check at γ=0 or the analogous degenerate point
    - constant_dependence_diff: constants whose (d, K, n, ...) dependence changes

    The executor applies this plan literally, so vague prose is not acceptable.
    If you cannot give a precise plan for an issue, omit its deep-fix block
    rather than giving a vague one, and do not add deep-fix-only categories to
    the standard issue list.
```

Deep-fix output is advisory and never changes `issues`, `verdict`, `reason_code` or `summary`. If the deep-fix part is refused, truncated, malformed or timed out while the normal review is valid, emit `deep_fix_plans: []`, `deep_fix_status: "unavailable"` and a `deep_fix_note`. If the augmented call fails so the normal review is lost, retry once with the unaugmented prompt only when the error shows the call never ran (schema/validation or capability error); after a timeout, rate limit or server error the review may have run, so go straight to `ERROR`.

## Output files

| File | Content | When |
|---|---|---|
| `PROOF_SKELETON.md` | DAG, assumption ledger, symbols, micro-claims | Phase 0.5 |
| `PROOF_AUDIT.md` | Cumulative round-by-round log | Each round |
| `PROOF_AUDIT.json` | Submission verdict | Always |
| `proof_audit_report.tex/.pdf` | Before/after report | Phase 4 |
| `PROOF_CHECK_STATE.json` | Recovery state | Phase 5 |

Trace every `LlmReview` call per `../shared-references/review-tracing.md` (Policy C) under `.aris/traces/proof-checker/<date>_run<NN>/`.

## Submission artifact

Always write `PROOF_AUDIT.json` at the paper directory root (`paper/PROOF_AUDIT.json` under `/paper-writing`), including for papers with no theorems; `paper-writing` Phase 6 and `verify_paper_audits.sh` expect it. Follow the schema, `audited_input_hashes` path convention and "always emit, never block" rule in `../shared-references/assurance-contract.md`; hash exactly the theorem-bearing `.tex` files reviewed.

```json
"details": {
  "theorems_audited": <int>,
  "issues": [ { "id": "T1-H3", "severity": "FATAL|CRITICAL|MAJOR|MINOR",
                "category": "...", "location": "sections/4.theory.tex:L182", "note": "..." } ],
  // only with --deep-fix:
  "deep_fix_plans": [ { "issue_id", "corrected_statement", "changed_equations",
                        "downstream_labels", "minimal_tex_patch_plan", "closure_tests",
                        "algebra_sanity" /* only for Schur/Young/CS/Hölder/quadratic/operator-norm/power-count issues */ } ],
  "deep_fix_status": "ok" | "unavailable",
  // only with --restatement-check:
  "restatement_drift": [ { "label", "canonical_location", "restatement_location",
                           "drift_type", "canonical_excerpt", "restatement_excerpt",
                           "severity", "note" } ],
  "restatement_check_status": "ok" | "unavailable"
}
```

Flag-specific fields are omitted when their flag is unset; consumers treat absent and `"unavailable"` the same and never block on them.

| Input state | Verdict | `reason_code` |
|---|---|---|
| No theorems / lemmas / proofs | `NOT_APPLICABLE` | `no_theorems` |
| Theorems present, source unreadable (or ledger coverage incomplete) | `BLOCKED` | `source_unreadable` |
| All obligations discharged | `PASS` | `all_proofs_complete` |
| Only MINOR issues | `WARN` | `minor_gaps` |
| Any FATAL or CRITICAL issue | `FAIL` | `critical_gap` |
| Reviewer call failed or malformed | `ERROR` | `reviewer_error` |

MAJOR issues alone map to `WARN` or `FAIL` at the reviewer's discretion, with the justification in `summary` and `details.issues`. Neither flag changes this table.

**Review independence.** Each top-level invocation starts clean: no review text from an earlier invocation and no other audit outputs (PAPER_CLAIM_AUDIT, CITATION_AUDIT, EXPERIMENT_LOG) enter the prompt. Within a run, Phase 3 restates the Phase 1 issues and the Phase 3.5 blind review sees only the fixed section. This skill only emits; `paper-writing` Phase 6 plus the verifier decide blocking from the `assurance` level.

## Rigor rules not stated above

- Every "clearly" / "it follows" / "by standard arguments" becomes a micro-claim.
- "For sufficiently small κ" must say whether κ₀ depends on K, π, d.
- Try to break a gap before trying to fix it.
- If a fix makes a result conditional, the report says so; "proven" and "assumed" stay in separate sections and open problems are listed.

## Examples

```
/proof-checker "neurips_2025.tex"
/proof-checker "check the GMM generalization proof, focus on dimension dependence"
/proof-checker "paper/main.tex --deep-fix"
/proof-checker "paper/main.tex --restatement-check"
/proof-checker "paper/main.tex --deep-fix --restatement-check"
```
