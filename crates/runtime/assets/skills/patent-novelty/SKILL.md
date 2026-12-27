---
name: patent-novelty
description: "Prior-art search across patents and literature, then a legal novelty / inventive-step assessment. Use for \"现有技术检索\", \"专利检索\", \"专利查新\", \"可专利性评估\", \"prior art search\", \"patentability check\"."
argument-hint: "[invention-description-or-brief-path] [— stage: search|assess|all]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, Agent
---

# Patent Novelty: Prior-Art Search + Patentability Assessment

Assess whether an invention is patentable: **$ARGUMENTS**

| Stage | Does | Writes |
|---|---|---|
| `search` | Patent databases + academic literature | `patent/PRIOR_ART_REPORT.md` |
| `assess` | Tests the invention against that prior art under patent law | `patent/NOVELTY_ASSESSMENT.md` |

Default `— stage: all` runs both; `assess` alone needs an existing
`PRIOR_ART_REPORT.md`. `/patent-pipeline` runs this as its Phase 1.

## Constants

- `MAX_PATENT_RESULTS = 20`, `MAX_PAPER_RESULTS = 15` analysed in detail.
- `SEARCH_YEARS = 10`.
- `PATENT_DATABASES = google-patents, espacenet`.
- Reviewer: the one configured in SomniQ Settings, via `LlmReview` (omit `model`).
- The standard is always **legal** patentability, never research novelty.

## Inputs and references

`$ARGUMENTS`; `patent/INVENTION_BRIEF.md` (or `./INVENTION_BRIEF.md`);
`patent/PRIOR_ART_REPORT.md` for `assess`. Load
`../shared-references/prior-art-databases.md` (search templates, IPC/CPC),
`../shared-references/patent-writing-principles.md` (novelty and
non-obviousness) and `../shared-references/patent-format-us.md` (102/103 framework).

Public searches use generic technical terms, not unpublished draft text.

## Stage 1 — `search`

1. **Concepts**: core inventive concept (1–2 sentences), technical problem, 4–6
   key technical features, predicted IPC/CPC classes (e.g. G06N, G06F).
2. **Patents**:
   - Google Patents via `WebSearch` (`site:patents.google.com [keywords]`,
     `[keywords] patent`) with primary and problem keywords, in English always and
     also in Chinese for CN inventions.
   - Espacenet via `WebFetch` of worldwide.espacenet.com results, including by
     predicted class.
   - Known assignees/inventors in the area.
   - For each relevant hit, fetch the page for title, abstract, representative
     claims, filing date, assignee, status and classes.
   - For CNIPA bibliographic search, `/patent-disclosure-skill` (检索 package) can
     query 公布公告 when the user asks for it.
3. **Literature**: Google Scholar via `WebSearch`; arXiv and venues via
   `/literature-search`. Record title, authors, venue, year, key contribution.
   Papers are valid prior art for novelty and inventive step.
4. **Classify** each reference: relevance; overlap risk HIGH (anticipates one or
   more claim elements) / MEDIUM (related but different) / LOW (same field);
   anticipating, relevant or background. Group by approach or class. Keep expired
   patents — still prior art.
5. **Freedom to operate (preliminary)**: patents whose claims may cover the
   invention, expired patents, areas of significant overlap. Say that a
   professional FTO analysis is needed before filing.

**`patent/PRIOR_ART_REPORT.md`**: invention summary; search strategy (keywords,
classes, databases, date range); patent table
`| # | Patent No. | Title | Date | Assignee | IPC/CPC | Key teaching | Overlap risk |`;
non-patent table `| # | DOI/link | Title | Authors/Venue | Year | Key contribution | Relevance |`;
landscape by approach or class; FTO assessment; recommendations (scope
adjustments, strongest novelty areas, references to watch). Never invent patent
numbers; mark uncertain ones `[VERIFY]`.

## Stage 2 — `assess`

Patent novelty is absolute — any public disclosure before the priority date,
worldwide — and asks whether **one** reference teaches **every** claim element.
"Nobody has published this exact thing" is not the test.

1. **Claim elements**: the features that make the invention novel, which are
   known and which inventive, and preliminary language for 2–3 independent claims
   (method + system).
2. **Anticipation**: a matrix of claim elements × references
   (`Yes/No + evidence`). ANTICIPATED if one reference discloses all elements;
   otherwise NOT ANTICIPATED.
3. **Obviousness** (if novel): combinations of 2–3 references — primary (closest),
   secondary (teaching the missing elements) and a motivation to combine (explicit
   suggestion, same field/problem, design incentive, known improvement technique).
   Obviousness needs both the combination and the motivation.

   | Combination | Primary | Secondary | Missing elements | Motivation | Obvious? |
   |---|---|---|---|---|---|

4. **Examiner review**:

   ```
   LlmReview:
     prompt: |
       You are a senior patent examiner at the [USPTO/CNIPA/EPO]. Examine this
       invention for patentability.
       Files: patent/INVENTION_BRIEF.md (invention + preliminary claims below),
       patent/PRIOR_ART_REPORT.md.
       Preliminary claims: [claims]
       Analyse: 1) anticipation by any single reference; 2) obviousness of any
       combination; 3) whether the claims are broad enough to be valuable;
       4) amendments for any rejected claim. Cite specific references.
   ```

   If `LlmReview` is unavailable, record `REVIEW_UNAVAILABLE` and mark the
   assessment unreviewed.
5. **Per jurisdiction**: US 35 USC 102/103 — novelty / non-obviousness PASS/FAIL
   with the citing reference or combination; CN 专利法第22条 — 新颖性 / 创造性
   通过/未通过; EP Art. 54/56 EPC — novelty / inventive step (problem-solution)
   PASS/FAIL.

**`patent/NOVELTY_ASSESSMENT.md`**: invention summary; overall PATENTABLE /
PATENTABLE WITH AMENDMENTS / NOT PATENTABLE; anticipation matrix; obviousness
analysis; examiner review summary; recommended claim amendments; risk factors for
prosecution. The assessment is advisory — never conclude patentability merely
because no identical patent turned up.
