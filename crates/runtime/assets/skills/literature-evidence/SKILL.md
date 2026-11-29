---
name: literature-evidence
description: Turn human-confirmed literature screening results into page-grounded briefs, evidence notes, and answer chains in the SomniQ Literature workspace.
argument-hint: [evidence-question]
allowed-tools: read_file, LibraryRetrieve, KnowledgeSearch, KnowledgeUpsert
---

# Literature Evidence

Build evidence for: **$ARGUMENTS**.

Evidence starts from human-confirmed screening decisions (`/literature-screen`),
not from raw search results or unreviewed metadata.

## Sequence

1. Select papers accepted by a completed, or explicitly partial, `ScreenRun`.
2. Acquire each PDF through the opt-in Literature download/import surface.
3. Read the relevant pages (`LibraryRetrieve` finds candidate passages in
   indexed PDFs; extract or visually read the page itself). Every factual brief
   section keeps a page number and a verbatim supporting quote.
4. Save evidence notes and question-to-answer chains with their source
   annotations. To record a finding as a knowledge point, use `KnowledgeUpsert`:
   it stores a draft with its evidence anchor, and the user confirms it in the
   review UI.
5. Have the user review the final answer chain before it supports writing or
   claims.

## Integrity

- Search metadata is not evidence; abstract evidence stays labelled
  abstract-only.
- A quote must occur on the cited page; otherwise reject that section rather
  than invent an anchor.
- Keep paper id, PDF path/version, page and annotation linkage visible.
- An unconfirmed screening suggestion never becomes final evidence.

## Profiles

- `--profile review`: paper-by-paper grounded reading.
- `--profile domain-map`: aggregate only human-confirmed evidence cards.
- `--profile wiki`: publish confirmed summaries to `research-wiki/` without
  severing provenance.
