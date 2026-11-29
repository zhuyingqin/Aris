---
name: research-review
description: "Deep critical review of research via `LlmReview`, optionally as a standardized LaTeX review report. Use for \"review my research\", \"get external review\", \"审稿报告\", \"LaTeX review report\"."
argument-hint: [topic-or-scope]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent
---

# Research Review via `LlmReview`

Run a multi-round critical review of research work with the independent reviewer. Formal manuscript reviews use the bundled LaTeX template so every report has the same structure, scoring language, issue taxonomy, and appendix layout.

## Context: $ARGUMENTS

## Constants

- `REVIEWER = LlmReview` — configured in SomniQ Settings; omit `model`. Call mechanics (fresh call per round, paths not narrative, reviewer instructions, raw-response saving, tracing, failure handling) follow the **Review Round Protocol** in `../auto-review-loop/SKILL.md`.
- `LATEX_REPORT_TEMPLATE = templates/research_review_report.tex`
- `LATEX_REPORT_ENGINE = xelatex` (prefer `latexmk -xelatex`) — required for mixed Chinese/English.
- `DEFAULT_REPORT_DIR = .aris/reviews/<paper-slug>/`

## Output Modes

- **Quick critical review** — Markdown review document.
- **Formal manuscript review report** — `.tex` from the template, compiled to PDF when a LaTeX engine exists; otherwise save the source and say compilation was not run.
- **Template maintenance** — when the user asks to change the report format, edit this skill and the template, not an ad hoc report. Don't mix template changes with report content unless asked.
- **Composed** (`— composed: <report-path>`, for orchestrators that keep one canonical report) — do not write a standalone review file; fold the conclusions (consensus, claims matrix, prioritized TODOs) into that report and cite the trace path. Never infer composed mode from a file merely existing.

## Workflow

### Step 1: Gather Context

Read the narrative docs (`STORY.md`, `README.md`, drafts, rebuttals, supplements), notes and experiment history, and result logs. Identify the core claims, method, evidence, known weaknesses, target venue, and review questions. For manuscript reports also locate the LaTeX/PDF source, code/data availability, the cited-paper list, and any literature-search artifacts.

Write `RESEARCH_REVIEW_REQUEST.md`: the review questions, venue, and the paths of the primary artifacts and raw results the reviewer should read. It points to evidence; it does not summarize it.

### Step 2: Initial Review

```
LlmReview:
  prompt: |
    Read the review brief at RESEARCH_REVIEW_REQUEST.md and the files it lists.
    Act as a senior reviewer for [venue; default NeurIPS/ICML]. Identify:
    1. Logical gaps or unjustified claims
    2. Missing experiments that would strengthen the story
    3. Narrative weaknesses
    4. Whether the contribution is sufficient for the venue
    Start from the assumption that the work is broken somewhere and find where.
    Verify claims against the files yourself; executor notes are not evidence.
    For each problem, propose the minimum fix (experiment, analysis, rewrite,
    or citation). Say plainly when something is correct; do not manufacture
    findings. If, after genuinely trying to break it, the work holds up, say so.
```

### Step 3: Iterative Dialogue

Each follow-up is a new `LlmReview` call that quotes the earlier answer (or points to an updated brief such as `RESEARCH_REVIEW_ROUND_2.md`) and asks one targeted question. Respond to criticisms with evidence or counterarguments; accept valid ones. Useful follow-ups:

- "If we reframe X as Y, does that change your assessment?"
- "What is the minimum experiment to satisfy concern Z?"
- "Design the minimal additional experiment package with the highest acceptance lift per GPU week. Our compute: [...]. Give configurations, datasets, metrics, and how to read success/failure."
- "Turn this into a paper outline with section-by-section claims, figure/table plan, and where each claim is supported."
- "Give a results-to-claims matrix: what claim is allowed under each outcome of experiments X and Y?"
- "Write a mock [venue] review: Summary, Strengths, Weaknesses, Questions, Score, Confidence, What Would Move Toward Accept."

### Step 4: Converge

Stop when the core claims and their evidence requirements are clear, a concrete experiment or revision plan exists, and the narrative and likely objections are settled.

### Step 5: Document

**Quick review** — a self-contained Markdown document: round-by-round criticisms and responses, final consensus, claims matrix, prioritized TODOs with compute estimates, and the outline if discussed. Update project notes with the conclusions.

**Formal LaTeX report:**

1. Copy the template to `.aris/reviews/<paper-slug>/<YYYY-MM-DD>_review_report.tex` unless the user names another path.
2. Fill the metadata commands: title, short name, venue, manuscript id, reviewer name, date, recommendation, score, confidence, review scope.
3. Fill the sections below in order. Omit one only when it truly does not apply; when evidence is missing, leave a one-sentence "not evaluated" note.
4. Tie every criticism to a manuscript section, equation, table, figure, experiment, cited paper, or trace excerpt.
5. Compile with `latexmk -xelatex -interaction=nonstopmode -halt-on-error <report>.tex`, or two `xelatex` passes.

## Required LaTeX Report Sections

Keep section names stable unless the user asks for a venue-specific format.

1. **摘要与审稿结论** — manuscript, scope, top evidence, recommendation, confidence, 3–5 decisive reasons.
2. **稿件信息与审查范围** — title, venue, manuscript id, reviewed files, code/data/supplement availability, literature sources, reviewer backend, known limitations.
3. **文献检索与创新性审查** — search strategy, date, databases, query families, screening rules, hit/selected counts, closest prior work. No novelty claim without verified citations.
4. **论文主张与创新点评估** — claims table: evidence, overlap with prior work, support level, required fixes.
5. **方法与逻辑审查** — formulation, assumptions, pipeline, loss/objective consistency, implied ablations, chapter-to-chapter reasoning.
6. **理论与数学审查** — definitions, notation, theorem validity, proof gaps, optimization/complexity/convergence claims.
7. **实验与实证严谨性审查** — datasets, splits, baselines, metrics, statistics, sensitivity, compute, reproducibility, claim support.
8. **写作、图表与可读性审查** — structure, language, terminology, figure/table quality, missing explanations, venue style.
9. **外部 LLM 审查摘要** — only if `LlmReview` was used: reviewer model, strongest independent criticisms, disagreements, effect on the decision.
10. **综合评价与修改清单** — strengths; major/moderate/minor issues; prioritized revisions; recommendation; review limitations.
11. **附录 A: 文献检索记录** — queries, selected references, bib keys, verification notes.
12. **附录 B: 证据矩阵** — each major criticism → source evidence → required author action.
13. **附录 C: 外部审查追踪摘要** — trace path and short excerpts; no unbounded raw transcripts.

## Issue Taxonomy

Each issue carries: **Severity** (Major / Moderate / Minor), **Evidence** (location or trace reference), **Impact** (on acceptance, correctness, novelty, reproducibility, or readability), **Required action** (minimum response or experiment), **Confidence** (High / Medium / Low).

## Key Rules

- If `LlmReview` is unavailable, stop and say so. Run a self-review only if the user explicitly accepts one, and label it as not independent.
- Focus on actionable feedback: which experiment, analysis, rewrite, or citation fixes the problem.
- Do not fabricate literature-search counts, citations, DOI metadata, reviewer traces, or results; mark missing evidence.
