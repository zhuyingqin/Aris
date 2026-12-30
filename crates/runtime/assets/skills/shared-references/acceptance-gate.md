# Acceptance Gate

**A loop can DRIVE; it cannot ACQUIT.** A "keep going until X" skill
(`/auto-review-loop`, `/dse-loop`, `/experiment-bridge` auto-debug,
`/auto-paper-improvement-loop`) may freely schedule the next config, recompile,
rerun a failed job or spawn search workers. It may not declare its own work good:
the paper ready, the proof valid, the claim supported, the idea novel, the review
satisfied. This is `reviewer-independence.md` and `experiment-integrity.md`
applied to the verdict a loop makes on itself every round.

## Two gate types

Ask of every stop/accept gate: **could a script with no taste answer it?**

- **Type A — execution/objective (the executor may self-judge).** Exit code 0; a
  file exists; LaTeX compiled; N/N jobs finished; tests passed; no NaN in the loss
  log; the harness emitted a parseable number; the reviewer was invoked and its
  JSON exists; every checklist row was attempted; a round/time/patience budget is
  exhausted. Prefer reading the exit code, file or counter over "I believe it
  finished".
- **Type B — quality/correctness/sufficiency (needs the independent reviewer).**
  "Good enough to submit", "the proof holds", "the claim is supported", "the idea
  is novel", "the weaknesses are addressed", "the fix is correct" (as opposed to
  "the test now passes"), and any score the executor assigned itself. Route it to
  `LlmReview` with file paths; the loop continues or stops on the reviewer's
  verdict, saved as an artifact (`integration-contract.md` §3), not on the
  executor's reading of it.

A compound condition is split, never averaged: "stop when submission-ready" = A
(all audits emitted JSON) + A (verifier exit 0) + B (the reviewer judges the paper
ready). `/dse-loop` may stop on "best config within budget" (A); "and this result
is publishable" leaves the loop and goes through `/result-to-claim` (B).

## Rules for a loop skill

1. List every stop/accept gate, including early exits and the final "are we done".
2. Classify each A or B; state the provenance in the SKILL in one line
   ("STOP gate = Type B, judged by LlmReview").
3. If removing the reviewer would still let the loop decide to stop-accept, the
   loop is self-acquitting.
4. Breadth is not a jury: N agreeing executor workers, or the same review rerun
   five times, is one opinion with error bars. Fan-out generates; one independent
   verdict judges (`fan-out-pattern.md`).
5. A deterministic verifier is a valid acquitter for exactly what it checks
   (`verify_papers.py`, a passing test suite, `verify_paper_audits.sh`).
6. Same-model may always **reject** (a screen that blocks a capture or flags a
   claim); only the independent reviewer may **accept** into load-bearing state.

## What a PASS means

A pass from an independent reviewer is a second opinion that did not find the flaw
the author's own model would miss. It is not ground truth and does not establish
novelty or acceptance at a venue. It lowers risk; the human still owns updated
literature, venue taste and ground truth.
