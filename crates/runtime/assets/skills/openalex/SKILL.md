---
name: openalex
description: Search papers via the OpenAlex API for open citation data, affiliations, funding and OA status. Use when user says "openalex search", "search openalex", "open citation graph", or needs that metadata.
argument-hint: [search-query]
allowed-tools: read_file, write_file, bash, LiteratureSearch
---

# OpenAlex Academic Search

Search query: $ARGUMENTS

OpenAlex is an open graph of 250M+ works across all disciplines. Use it when the
question needs what other sources lack: institutional affiliations, funders, an
open citation graph, topic/keyword metadata or open-access status. For a
reproducible multi-source search use `/literature-search`; for a related-work
review use `/research-lit`; for preprints use `/arxiv`.

Two paths:

- **Canonical record**: `LiteratureSearch` with `{ "query": "...", "sources": ["openalex"] }`
  saves a SearchRun and updates the project library. Use it when the results
  should enter the library, or when no shell is available.
- **Full OpenAlex metadata** (affiliations, funding, OA status, filters below):
  the bundled `openalex_fetch.py` helper. Its output is a working note; re-run
  the query through `LiteratureSearch` before it enters the library.

## Options

`— max: N` (default 10) · `— year: 2023` or `2020-2023` · `— type: article|preprint|book|book-chapter|dataset|dissertation`
· `— open-access` · `— min-citations: N` · `— sort: relevance|citations|date` (default relevance)

## Run the helper

Needs Python with `requests` (`pip install requests`). Optional environment
variables, read by the helper from its own process environment:
`OPENALEX_API_KEY` (free key, higher limits) and `OPENALEX_EMAIL` (polite pool,
faster responses). They must be set in the environment SomniQ starts with; an
`export` inside one tool shell does not reach later calls.

```bash
OPENALEX_FETCHER=""
for c in "$HOME/.config/SomniQ/tools/openalex_fetch.py" "${ARIS_CACHE_DIR:-.}/tools/openalex_fetch.py" "tools/openalex_fetch.py"; do
  [ -f "$c" ] && { OPENALEX_FETCHER="$c"; break; }
done
[ -n "$OPENALEX_FETCHER" ] || { echo "ERROR: openalex_fetch.py not found; reinstall SomniQ or use LiteratureSearch with sources [\"openalex\"]." >&2; exit 1; }

python3 "$OPENALEX_FETCHER" search "QUERY" --max 10 --sort relevance \
  [--year 2023] [--type article] [--open-access] [--min-citations 20] [--json]
python3 "$OPENALEX_FETCHER" work "10.1109/TWC.2024.1234567"   # by DOI
python3 "$OPENALEX_FETCHER" work "W2741809807"                # by OpenAlex ID
```

Each work carries `title`, `authors`, `publication_year`, `venue`, `venue_type`,
`cited_by_count`, `is_oa`, `oa_status`, `oa_url`, `doi`, `openalex_id`,
`abstract`, `topics` (top 3), `keywords` (top 5) and `type`.

## Present

```
| # | Title | Venue | Year | Citations | OA | Summary |
```

Under the table give, per paper: DOI, OpenAlex ID, OA status with PDF link,
topics, and the abstract (or its first 200 characters). Report rate-limit or
network failures plainly; without a key the daily quota is small.

Citation counts differ between providers and OpenAlex lags for recent CS
papers; say which source a count came from. Suggest follow-ups as relevant:
`/arxiv "<id>"` for a preprint, `/research-lit "topic"` for a combined review,
`/novelty-check "idea"`.

If `research-wiki/` exists, ingest relevant papers with
`research_wiki.py ingest_paper` using `--title/--authors/--year/--venue/--external-id-doi`
(see `/research-wiki`; helper per `../shared-references/wiki-helper-resolution.md`, Variant B).
