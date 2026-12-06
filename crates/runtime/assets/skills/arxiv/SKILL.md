---
name: arxiv
description: Search, download, and summarize arXiv papers. Use when user says "search arxiv", "download paper", "fetch arxiv", "get paper pdf", or wants arXiv papers saved to the local paper library.
argument-hint: [query-or-arxiv-id]
allowed-tools: read_file, bash, LiteratureSearch, LiteraturePdfDownload
---

# arXiv Search & Download

Query or arXiv ID: $ARGUMENTS

In SomniQ `/arxiv` resolves to `/literature-search --profile arxiv`; this file
documents the arXiv-specific rules both paths follow.

## Options

- `— max: N`: results to list (default 10).
- `— download`: download the first result's PDF; `— download: all`: every result.
- `— dir: PATH`: PDF directory (default `papers/`).

An argument matching an arXiv ID (`2301.07041`, `2301.07041v2`, `cs/0601001`)
skips the search and fetches that paper.

## Search

Preferred: `LiteratureSearch` with `{ "query": "...", "sources": ["arxiv"], "maxResults": N }`.
It records a canonical SearchRun and updates the library view (no
`LiteratureLibraryUpsert` afterwards).

Shell alternative, when the user wants raw arXiv API output: resolve the bundled
helper and run it.

```bash
ARXIV_FETCHER=""
for c in "$HOME/.config/SomniQ/tools/arxiv_fetch.py" "${ARIS_CACHE_DIR:-.}/tools/arxiv_fetch.py" "tools/arxiv_fetch.py"; do
  [ -f "$c" ] && { ARXIV_FETCHER="$c"; break; }
done
python3 "$ARXIV_FETCHER" search "QUERY" --max 10        # or: search "id:ARXIV_ID" --max 1
python3 "$ARXIV_FETCHER" download ARXIV_ID --dir papers/
```

If the helper does not resolve, use the tool path; do not hand-roll API code.
Helper output is a working note, not a canonical record: re-run the query
through `LiteratureSearch` before it enters the project library.

Present results as:

```text
| # | arXiv ID | Title | Authors | Date | Category |
```

## Download

`LiteraturePdfDownload` with `{ "url": "https://arxiv.org/pdf/<ID>.pdf", "fileName": "<ID>", "paperId": "arxiv:<ID>" }`,
or the helper's `download` command.

- Never overwrite an existing PDF; report "already exists".
- A file under 10 KB is an error page: delete it and warn.
- Wait 1 second between downloads; on HTTP 429 retry once after 5 seconds.

## Summarize

Per paper: title, arXiv ID with abs URL, full author list, date, categories,
abstract, 2–3 key contributions taken from the abstract, local PDF path if
downloaded. Show the arXiv ID prominently.

## Wiki and follow-ups

If `research-wiki/` exists, ingest each returned paper with
`research_wiki.py ingest_paper research-wiki/ --arxiv-id <id>` (see
`/research-wiki`; helper resolution per
`../shared-references/wiki-helper-resolution.md`, Variant B). Backfill misses
later with `sync --arxiv-ids <id1>,<id2>`.

End with: papers found, files downloaded, SearchRun recorded, papers
wiki-ingested, warnings (rate limit, small file, already exists). Suggest
`/research-lit "topic"` for a multi-source review and `/novelty-check "idea"`.
If arXiv is unreachable, say so and suggest `/research-lit` instead.
