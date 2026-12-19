---
name: kill-argument
description: "Adversarial review: a fresh reviewer writes the strongest ~200-word rejection memo; a second adjudicates it point by point. Use for \"kill argument\", \"hostile review\", \"reviewer-2 simulation\", \"对抗审稿\"."
argument-hint: [paper-directory]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview
---

# Kill Argument: Adversarial Attack → Adjudication

Stress-test the headline claims of the paper at **$ARGUMENTS** against the strongest possible rejection argument.

## Why This Exists

Score-based reviews (`/research-review`, `/auto-paper-improvement-loop`) produce balanced weakness lists and rarely commit to the one paragraph that would make an area chair reject. Asking a reviewer to *write the rejection memo* forces that commitment; in practice it has surfaced scope gaps (a "general" result that is mostly conditional, an irrelevant baseline) that several 7–8/10 review rounds missed. A second, independent reviewer then rules on each point from the current text alone.

Use it after standard review rounds have stabilized, during rebuttal preparation to predict reviewer 2, and especially for theory papers whose title may oversell the theorem. For empirical papers without theorems or scope claims, use `/research-review` instead.

## Constants

- **REVIEWER** = `LlmReview` (configured in Settings; omit `model`). Mechanics follow the **Review Round Protocol** in `../auto-review-loop/SKILL.md`, with one difference: both calls are **context-naive** — no prior reviews, fix lists, improvement logs, or executor explanations enter either prompt, and Thread 2 sees nothing from Thread 1 except the attack memo.
- **ATTACK_LENGTH** ≈ 200 words (max 250), one coherent argument, not a list.
- **DECOMPOSITION** = 3–7 atomic rejection points.
- **CLASSIFICATION** = `answered_by_current_text` / `partially_answered` / `still_unresolved` (not "fixed", which implies a patch history and biases toward optimism).
- **OUTPUT** = `KILL_ARGUMENT.md` + `KILL_ARGUMENT.json` in the paper directory. Detect-only: this skill never edits the paper.

## Workflow

### Step 1: Inventory

Find the LaTeX entry (`grep -lE '^\\documentclass' *.tex`), all `.tex`/`.bib` files, figures, and the compiled PDF. If no PDF exists, say so in both prompts.

### Step 2: Attack memo (Thread 1)

```
LlmReview:
  prompt: |
    You are simulating a hostile NeurIPS / ICLR / ICML reviewer. This is a
    kill-argument check: do NOT give a balanced review; construct the single
    strongest argument for rejecting this paper.

    Files: <entry .tex>, all section and macro files, <main.pdf if present>.
    Read the source yourself. Use no prior reviews, fix lists, or summaries.

    Write the worst-case rejection memo a senior area chair would produce,
    ~200 words (max 250). Pick the most damaging combination of:
    1. Theorem validity — are the central theorems proved as stated?
    2. Assumption-vs-claim mismatch — does the body retreat to a narrower
       object than the title/abstract advertise?
    3. Missing proof obligations — is a lemma the headline depends on
       (concentration, generic position, prefactor envelope) invoked but unproved?
    4. Limit-order ambiguity — are limits in K/n/d/eps composed in a way the
       paper does not commit to?
    5. Claim-vs-evidence gap — is the evidence too narrow for the stated breadth?
    6. Scope overclaim — does the title/abstract sell more than the body proves?

    One argument, developed; cite file:line or equation numbers when accusing.
    Dispassionate, uncompromising, no hedging, no acknowledging mitigations —
    the defense gets the next pass. Output only the memo.
```

Save the memo verbatim.

**Optional (`beast` effort only): axis probes.** Run the six axes as six separate fresh calls, each asking for the strongest ~120-word thrust on that axis alone. These are evidence, not the verdict. Then one more fresh call reads the paper plus the six probes and commits to a single ~200-word memo fusing at most two axes. Step 3 consumes only that committed memo. Adds ~7 calls; use for a final high-stakes pass.

### Step 3: Adjudication (Thread 2)

```
LlmReview:
  prompt: |
    You are an independent area-chair adjudicator, not the paper's defender.
    Rule, from the current source files alone, whether each point of a hostile
    reviewer's memo stands. Use no prior reviews or fix lists.

    Files: [same as Step 2]
    The rejection memo:
    > <attack memo verbatim>

    Decompose the memo into 3-7 atomic rejection points. For each:
    ### Point P_n: <short label>
    **Attack claim**: <~30 words>
    **Verdict**: answered_by_current_text | partially_answered | still_unresolved
    **Evidence (or lack of)**: <file:line, ~50 words>
    **Severity if unresolved**: critical | major | minor
    **If unresolved, recommended fix**: <one actionable sentence>

    Then:
    ## Summary — counts per verdict
    ## Net assessment — would the paper survive a senior AC reading this memo,
       given only the current source? If partial/unresolved points hit the
       headline, say so.
    ## Top action items (max 3, priority order)

    Keep severity honest; do not minimize. An author-chosen position (e.g. a
    deliberate title scope) is partially_answered with a note that it is
    intentional and whether it is sustainable under the attack — never
    answered_by_current_text merely because it is intentional. No flattery.
```

### Step 4: Write the reports

`KILL_ARGUMENT.md`: title, date, reviewer (configured reviewer, two fresh calls), verdict + `reason_code`, net assessment, attack memo verbatim, per-point adjudication verbatim, top action items, and a recommendation — a research-level `still_unresolved` critical point goes into Limitations as an open problem; a writing-level one is queued for the next `/auto-paper-improvement-loop` round.

`KILL_ARGUMENT.json`, per the audit artifact schema in `../shared-references/assurance-contract.md`:

```json
{
  "audit_skill": "kill-argument",
  "verdict": "PASS | WARN | FAIL | NOT_APPLICABLE | BLOCKED | ERROR",
  "reason_code": "<from table>",
  "summary": "<~80 chars>",
  "audited_input_hashes": {"main.tex": "sha256:<...>", "sec/<file>.tex": "sha256:<...>",
                           "references.bib": "sha256:<...>", "main.pdf": "sha256:<...>"},
  "trace_path": ".aris/traces/kill-argument/<date>_run<NN>/",
  "reviewer_model": "<configured reviewer>",
  "generated_at": "<UTC ISO-8601>",
  "details": {
    "attack_memo": "<verbatim>",
    "decomposed_points": [{"id": "P_1", "label": "", "attack_claim": "", "verdict": "",
                           "evidence": "", "severity_if_unresolved": "", "recommended_fix": ""}],
    "counts": {"answered_by_current_text": 0, "partially_answered": 0, "still_unresolved": 0},
    "net_assessment": "", "top_action_items": []
  }
}
```

Hash every consumed `.tex`, `references.bib`, and `main.pdf` (paper-relative paths); `verify_paper_audits.sh` rehashes them and flags `STALE` after later edits.

**Verdict mapping** — computed here from the per-point results, never taken from the adjudicator (that would be self-grading). Exactly one row applies:

| Verdict | reason_code | Trigger |
|---|---|---|
| `FAIL` | `unresolved_critical` | ≥1 `still_unresolved` at `critical` |
| `WARN` | `unresolved_major_or_minor` | ≥1 `still_unresolved`, none `critical` |
| `WARN` | `partial_critical_or_repeated_major` | 0 `still_unresolved`, ≥1 `partially_answered` at `critical` or `major` |
| `PASS` | `defense_survives_with_minor_partial_only` | 0 `still_unresolved`, ≥1 `partially_answered`, all `minor` |
| `PASS` | `defense_survives` | 0 `still_unresolved`, 0 `partially_answered` |
| `NOT_APPLICABLE` | `not_theory_or_scope_paper` | <2 theorem/lemma/proposition/corollary environments and no scope/generality claims in the abstract |
| `NOT_APPLICABLE` | `headline_unstable` | title or abstract changed within the last 2 commits |
| `BLOCKED` | `paper_compile_failed` | no PDF and `main.tex` does not compile clean |
| `BLOCKED` | `source_files_missing` | no `main.tex` or no section files |
| `ERROR` | `reviewer_call_failed` | `LlmReview` failed |
| `ERROR` | `decomposition_parse_failed` | adjudication lacks parseable per-point structure |
| `ERROR` | `trace_save_failed` | trace write failed |

### Step 5: Summarize to the user

One-sentence attack thrust, verdict counts (naming any critical `still_unresolved` points), verdict + reason, top 3 actions, report path. Optional: `/render-html "<paper-dir>/KILL_ARGUMENT.md" --json "<paper-dir>/KILL_ARGUMENT.json"` (non-blocking).

## Use From Other Skills

`/auto-paper-improvement-loop` Step 5.5, `/paper-writing`, and `/resubmit-pipeline` Phase 3 invoke this skill and read `KILL_ARGUMENT.json`; the caller decides what to fix. Run it once on a stable draft — not on a timer, not mid-experiment, not while the headline is still changing.

Save both threads' raw responses as traces (`.aris/traces/kill-argument/<date>_run<NN>/`).
