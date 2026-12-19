---
name: paper-plan
description: "Turn review conclusions and experiment results into a structured paper outline (PAPER_PLAN.md) with a claims-evidence matrix. Use for \"写大纲\", \"paper outline\", \"plan the paper\", \"论文规划\"."
argument-hint: "[topic-or-narrative-doc] [— style-ref: <source>]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, Agent
---

# Paper Plan: From Review Conclusions to Paper Outline

Generate a structured, section-by-section paper outline from: **$ARGUMENTS**

## Constants

- **TARGET_VENUE = `ICLR`** — override with `— venue: NeurIPS`. Supported: `ICLR`, `NeurIPS`, `ICML`, `CVPR`, `ACL`, `AAAI`, `ACM`, `IEEE_JOURNAL`, `IEEE_CONF`.
- **MAX_PAGES** — from the venue table in `/paper-write`. ML venues count the main body to the end of the Conclusion (ICLR/NeurIPS 9, ICML 8, AAAI 7 + references unless the current CFP says otherwise); IEEE venues count everything including references (Transactions ≈ 12–14, Letters ≈ 4–5, conferences ≈ 5–8).
- **REVIEWER_MODEL** — the reviewer configured in SomniQ Settings, via `LlmReview` (omit `model`).

## Inputs

1. `NARRATIVE_REPORT.md` or `STORY.md` — narrative with claims and evidence
2. `review-stage/AUTO_REVIEW.md` (fallback `./AUTO_REVIEW.md`) — review-loop conclusions
3. Experiment results — JSON in `figures/`/`results/`, logs, tables
4. `idea-stage/IDEA_REPORT.md` (fallback `./IDEA_REPORT.md`)
5. Compact files when present (preferred, they save context): `idea-stage/IDEA_CANDIDATES.md`, `findings.md`, `EXPERIMENT_LOG.md`

If none exist, ask the user to describe the contribution in 3–5 sentences.

Read `../shared-references/writing-principles.md` when framing the one-sentence contribution, Abstract, Introduction, Related Work or hero figure, and `../shared-references/venue-checklists.md` before freezing the outline for a venue.

**Style reference** (opt-in, only with `— style-ref: <source>`): follow `../paper-write/references/style-ref.md` — run the helper before outlining, use `style_profile.md` for structure only, and write `GAP_REPORT.md` as specified there. Never pass either file to the reviewer.

## Workflow

### Step 1: Claims and evidence

Start from `CLAIMS_FROM_RESULTS.md` (from `/result-to-claim`) when it exists — its claims are already mapped to evidence — and merge in claims from the narrative. If it says its claims were never adjudicated (e.g. a `verdict: REVIEW_UNAVAILABLE` line), use it only as notes: under `— assurance: submission` (implied by `— effort: max|beast`; see `../shared-references/assurance-contract.md`) stop and ask for `/result-to-claim` to be rerun; otherwise continue and tag those claims `[unadjudicated]`.

Extract: 3–5 core claims, the one-sentence contribution, the evidence for each claim (experiments, metrics, figures), known weaknesses from review, and the suggested framing. If `EXPERIMENT_AUDIT.json` flags an evaluation (`integrity_status: fail`), mark the claims resting on it.

Build the backbone — every claim maps to evidence, every experiment supports a claim:

```markdown
| Claim | Evidence | Status | Section |
|-------|----------|--------|---------|
| [claim 1] | [exp A, metric B] | Supported | §3.2 |
| [claim 2] | [exp C] | Partially supported | §4.1 |
| [claim 3] | — | Needs experiment | — |
```

Plan it as a launch: lead with the strongest supported contribution, give each experiment an argumentative role (shows the method works, isolates the mechanism, shows value in the target setting, or rules out an alternative), and bind assumptions to the claims they qualify instead of collecting a disclaimer list. Mark evidence gaps honestly rather than overclaiming.

### Step 2: Paper type and structure

The paper tells one technical story; by the end of the Introduction the **What**, **Why** and **So What** are explicit, and the title, abstract, introduction and hero figure carry the main claim before the method. Choose 5–8 sections to fit the content; page budgets must sum to MAX_PAGES. Typical shapes (9-page budget):

| Type | Sections (pages) |
|------|------------------|
| Empirical / diagnostic | Intro 1.5 · Related 1 · Method/Setup 1.5 · Experiments 3 · Analysis 1 · Conclusion 0.5 |
| Method | Intro 1.5 · Related 1 · Method 2 · Experiments 2.5 · Ablation/Analysis 1 · Conclusion 0.5 |
| Theory + experiments | Intro 1.5 · Related 1 · Preliminaries 1.5 · Experiments 1.5 · Theory A 1.5 · Theory B 1.5 · Conclusion 0.5 |

Theory papers also plan proof-sketch locations, which proofs go to the appendix, and a table of prior bounds vs. ours.

### Step 3: Section-by-section plan

```markdown
### §0 Abstract
- What we achieve / why it matters or is hard / how / evidence / most remarkable result
- 150–250 words; self-contained

### §1 Introduction
- Hook (1–2 sentences) · gap and why prior work falls short · one-sentence contribution
- Approach overview · key questions · 2–4 numbered, falsifiable contributions (matching the matrix)
- Results preview · hero figure (what it compares and shows) · 3–5 key citations
- Front-loading check: does a skim reader get the main claim before the method?

### §2 Related Work
- 2–4 subtopics organized by method family / assumption / question, not paper by paper
- How this paper differs from each · at least 1 full page of synthesis

### §3 Method / Setup / Preliminaries
- Notation · problem formulation · method or design · formal statements · proof-sketch locations

### §4 Experiments
- Each figure/table: type, what comparison it shows, which claim it supports, data source

### §5 Conclusion
- Contributions restated (not copied) · limitations that matter for interpretation · 1–2 concrete future directions
```

### Step 4: Figure plan

```markdown
| ID | Type | Description | Data Source / Route | Priority |
|----|------|-------------|---------------------|----------|
| Fig 1 | Hero / architecture | System overview + comparison | method description → /latex-diagrams | HIGH |
| Fig 2 | Line plot | Training curves | figures/exp_A.json | HIGH |
| Table 1 | Comparison table | Main results vs. baselines | figures/main_results.json | HIGH |
```

Name the generator for each non-data figure: `/latex-diagrams` (TikZ) for flows, architectures and method explanations, `SomniImage` for a physical scene or conceptual illustration, or a real asset the user supplies. Describe the hero figure in detail: which methods it compares, what visual difference it should show, a draft caption stating the comparison, and why it lets a skim reader understand the paper before the method.

### Step 5: Citation plan

List the citations each section needs (`§1: [p1], [p2] — motivation`, `§2: [p4]–[p10] by subtopic`, `§3: [p11] baseline`). Take them from existing `.bib` files or search; never write BibTeX from memory, prefer published versions over preprints, and mark anything unconfirmed `[VERIFY]` — `/paper-write` Step 4 fetches and verifies the entries.

### Step 6: Reviewer check

```
LlmReview:
  prompt: |
    Review this paper outline for a [VENUE] submission.
    [full outline including the claims-evidence matrix]
    Score 1-10 on:
    1. Logical flow — does the story build naturally?
    2. Claim-evidence alignment — is every claim backed?
    3. Missing experiments or analysis
    4. Positioning relative to prior work
    5. Page-budget feasibility (MAX_PAGES, counted as the venue counts)
    6. Front matter — are the abstract, introduction and hero figure strong
       enough for skim-reading reviewers?
    For each weakness give the minimum specific fix ("add X", not "consider
    more experiments").
```

Apply the feedback before finalizing.

### Step 7: Output

Write `PAPER_PLAN.md` in the project root:

```markdown
# Paper Plan
**Title**: [working title]
**One-sentence contribution**: [...]
**Venue**: [...]   **Type**: [empirical/theory/method]   **Date**: [today]
**Page budget**: [MAX_PAGES] ([how the venue counts])
**Section count**: [N] (= the section files /paper-write will create)

## Claims-Evidence Matrix
## Structure
## Figure Plan
## Citation Plan
## Reviewer Feedback
## Next Steps
- [ ] figures  - [ ] /paper-write  - [ ] /paper-compile
```

Leave the author block anonymous or as a placeholder. If content exceeds the page budget, say what moves to the appendix.

## Output Protocols

- [Output Versioning](../shared-references/output-versioning.md) — write the timestamped file, then copy to the fixed name
- [Output Manifest](../shared-references/output-manifest.md) — log every output in MANIFEST.md
- [Output Language](../shared-references/output-language.md) — respect the project's language setting

## Acknowledgements

Claim-evidence mapping from [Research-Paper-Writing-Skills](https://github.com/Master-cai/Research-Paper-Writing-Skills); citation verification from [claude-scholar](https://github.com/Galaxy-Dawn/claude-scholar) and [Imbad0202/academic-research-skills](https://github.com/Imbad0202/academic-research-skills); framing overlay adapted from Orchestra Research's paper-writing guidance.
