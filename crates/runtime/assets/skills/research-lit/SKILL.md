---
name: research-lit
description: Search and analyze research papers, find related work, summarize key ideas. Use when user says "find papers", "related work", "literature review", "文献综述", or "what does this paper say".
argument-hint: [paper-topic-or-url]
allowed-tools: read_file, LibraryRetrieve, KnowledgeSearch, LiteratureSearch, LiteratureCitations, LiteraturePdfDownload
---

# Research Literature Review

Topic: $ARGUMENTS

`/research-lit` is the entry point for literature work. In SomniQ it is an
activated alias: invoking it runs `/literature-search` (profile `default`), so
this file only maps the stages. Each stage's mechanics live in its own skill.

| Stage | Skill | What it owns |
|-------|-------|--------------|
| Find | `/literature-search` | Library-first lookup (`LibraryRetrieve`, `KnowledgeSearch`), bounded `LiteratureSearch` / `LiteratureCitations`, related-work table + landscape, systematic protocol with preview and known-paper recall, composed mode |
| Screen | `/literature-screen` | Title/abstract or full-text screening of a saved SearchRun in 40-paper Reviewer batches |
| Ground | `/literature-evidence` | Page-quoted briefs, evidence notes and answer chains from confirmed screening |
| Remember | `/research-wiki`, `/wiki-enrich` | Persistent paper/idea/claim graph and filled paper pages |
| Single source | `/arxiv`, `/openalex` | Source-specific lookups and helpers |

Callers such as `/idea-discovery` and `/idea-creator` invoke `/research-lit`
for the survey stage and may pass `— composed: <report-path>`.
