---
name: literature-screen
description: Screen a saved SomniQ literature SearchRun in durable 40-paper Reviewer batches with explicit scope, checkpoints, coverage, and human confirmation.
argument-hint: [review-question]
allowed-tools: read_file
---

# Literature Screen

Screen the active project's canonical literature library for: **$ARGUMENTS**.

Screening runs in the Desktop Literature surface. It consumes papers linked to a
saved SearchRun (from `/literature-search`) and persists a `ScreenRun` manifest.
Never edit `papers/library.json` directly.

## Sequence

1. Open the project's Literature page and choose **New review task**.
2. Enter the review question and choose either one saved SearchRun or the whole
   project library. Do not infer scope from matching query text.
3. Review the inclusion/exclusion criteria before screening starts.
4. Run title/abstract screening. The Desktop splits candidates into stable
   chunks of at most 40 papers and checkpoints before and after each chunk.
5. Inspect the persisted `ScreenRun`: each chunk reports its paper ids, expected
   count, Reviewer count, heuristic fallback count, missing indices, status and
   any error.
6. Have the user confirm or revise boundary decisions before they are used
   downstream (`/literature-evidence`).

## Integrity

- Keep paper ids and chunk order stable across retries.
- A chunk is complete only when every expected index has one usable decision.
  Partial model output is `partial`. Missing rows may use the explicit heuristic
  fallback, but its count stays visible and is never described as Reviewer
  coverage.
- Reviewer quotes must match the supplied abstract; otherwise use a
  deterministic abstract excerpt and label the decision accordingly.
- Changing criteria creates a new screening run; earlier decisions remain as
  history and are not rewritten.

## Profiles

- `--profile title-abstract`: default, from canonical metadata.
- `--profile full-text`: only once PDFs are present and page-level evidence is
  available; abstract-only judgments are never full-text screening.
