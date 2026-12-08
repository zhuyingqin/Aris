---
name: novelty-check
description: Verify research idea novelty against recent literature. Use when user says "查新", "novelty check", "有没有人做过", "check novelty", or wants to check an idea is novel before implementing.
argument-hint: [method-or-idea-description]
allowed-tools: read_file, write_file, glob_search, grep_search, bash, LibraryRetrieve, LiteratureSearch, LiteratureCitations, WebSearch, WebFetch, LlmReview
---

# Novelty Check

Check whether this method or idea has already been done: **$ARGUMENTS**

## Phase A: Core claims

List the 3–5 technical claims that carry the claimed delta: what the method is,
what problem it solves, its mechanism, and what separates it from obvious
baselines.

## Phase B: Search

For each claim, with at least 3 query formulations:

1. `LibraryRetrieve` for papers already in the project.
2. `LiteratureSearch` (default sources; add a 2024+ `timeWindow` for recent work)
   and `LiteratureCitations` forward from the closest anchor paper.
3. `WebSearch` for what the indexes miss: very recent arXiv (last 6 months),
   venue proceedings (ICLR, NeurIPS, ICML, ACL...), project pages.
4. `WebFetch` the abstract and related-work section of each potentially
   overlapping paper.

Every paper you will cite comes from a returned record or a fetched page. A
candidate you could not confirm stays in the report tagged `[UNVERIFIED]`; with
`bash`, `verify_papers.py` can check it (see
`../shared-references/citation-discipline.md` § Pre-Search Verification
Protocol). Never supply an arXiv ID, DOI or title from memory.

## Phase C: Independent review

Write a dossier (e.g. `idea-stage/novelty_<slug>.md`) with the method
description, the core claims, every candidate paper with its overlap, the
questions "Is this novel? What is the closest prior work? What is the delta?",
and the verdict limits below, verbatim. Call `LlmReview` with the dossier path
(include its content inline if the reviewer cannot read project files). Save the
trace per `../shared-references/review-tracing.md`.

```
=== NOVELTY VERDICT LIMITS (these bound how you judge, never how widely you search) ===
Search exhaustively; judge calibrated. Two failures waste months equally:
passing an idea a published paper already contains, and killing a viable idea
because the territory has neighbors.
1. Proximity is information, not a verdict. Someone working nearby goes in the
   report; it is not by itself a reason to reject.
2. ABANDON has exactly one qualification: a specific published paper already
   contains this result — name that paper. No named paper, no ABANDON.
3. Crowded-but-deltaed is PROCEED: state the delta in one sentence a reviewer
   could verify. Thin or contested delta is PROCEED WITH CAUTION — say what
   would make it carry, not why it should die. If you cannot name the specific
   thing that makes the delta thin, the verdict is PROCEED.
4. Concurrent or competing work is not a veto. That is a race — report it and
   let the user decide whether to run it.
5. A direct attack on a central problem is legitimate novelty when nobody has
   executed it well. "This area is hot" does not mean "this area is taken."
6. This check is an early gate, not the last one. A wrongly passed idea dies
   cheaply later; a wrongly killed idea is never seen again. When torn between
   two verdicts, choose the more permissive one.
Say plainly when an idea clears the check. Do not manufacture overlap.
```

## Phase D: Report

The report is judged under the same limits.

```markdown
## Novelty Check Report

### Proposed Method
[1-2 sentences]

### Core Claims
1. [Claim] — Closest: [paper] — What stays unknown or different: [delta]

### Closest Prior Work
| Paper | Year | Venue | Overlap | Key Difference | Verified |
|-------|------|-------|---------|----------------|----------|

### Overall Assessment
- Score: X/10 (5 = clear neighbors but a defensible delta worth a pilot;
  1-3 only when a named published paper already contains the result)
- Recommendation: PROCEED / PROCEED WITH CAUTION / ABANDON
- Key differentiator:
- Risk: what a reviewer would cite as prior work
- Concurrent work (last 6 months):

### Suggested Positioning
[The delta in one sentence a reviewer could verify]
```

Judge the idea as a whole: novelty can live in the combination or in the
finding even when each claim alone is close to prior work. "Applying X to Y"
earns novelty by what the application reveals. Check the experimental setting as
well as the method, and say so when the method is known but the finding would be
new.
