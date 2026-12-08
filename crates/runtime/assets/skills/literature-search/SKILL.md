---
name: literature-search
description: Find papers and run traceable literature searches (saved SearchRun, known-paper recall). Use for "find papers", "related work", "literature review", "找文献", "文献检索", or a systematic search.
argument-hint: [research-question-or-paper]
allowed-tools: read_file, bash, LibraryRetrieve, KnowledgeSearch, LiteratureSearchPreview, LiteratureSearch, LiteratureCitations, LiteraturePdfDownload, LiteratureBrowserDownloadTask
---

# Literature Search

Search for: **$ARGUMENTS**

Every `LiteratureSearch` or `LiteratureCitations` call saves a `SearchProtocol`
and a `SearchRun` (sanitised requests, provider artifacts, normalized records,
failures) under `.somniq/literature/` and refreshes the library view; do not call
`LiteratureLibraryUpsert` afterwards. Only records from these runs are canonical.
Web results, shell-helper output, or papers recalled from memory stay working
notes until retrieved through `LiteratureSearch`; never hand-write them into
`papers/library.json`, and never cite an identifier no tool returned.

## Pick a mode

- **Lookup** (default): "find papers on X", related work, "what does this paper
  say", a single title or ID, or a `/research-lit` / `/arxiv` call.
- **Systematic**: a systematic or scoping review, an explicit request for a
  reproducible or traceable search, `coverage`/`snowball`, or any large run.

## Lookup

1. **Library first.** `LibraryRetrieve` answers from indexed PDF text already in
   the project (cite `[paperId p.PAGE]`); `KnowledgeSearch` returns
   user-confirmed knowledge points. An empty result means nothing is indexed,
   not that no such work exists. Say so, then search.
2. **One bounded search.** `LiteratureSearch` with an English academic `query`.
   Omit `sources` to get the default core (Scopus, OpenAlex, Crossref) plus the
   arXiv supplement; `maxResults` around 30–50. For a citation edge ("who cites
   X", "what X builds on") call `LiteratureCitations` on the anchor's arXiv id or
   DOI. Fetch more pages with `continuation.continueRunId` only when needed.
   When the task is identifying one specific paper from clues, the runtime asks
   for `RetrievalPlan` → broad search → `RetrievalCorpusSeal` →
   `RetrievalEvidence`; follow its prompts.
3. **Synthesize from returned records only.**

   ```
   | Paper | Year | Venue | Method | Key result | Relevance | Source |
   ```

   Follow with a 3–5 paragraph landscape: themes, consensus vs disagreement,
   gaps. Mark preprints vs peer-reviewed, label abstract-only claims, and list
   sources that failed or were unavailable as coverage gaps.

**Composed mode.** When invoked with `— composed: <report-path>` (for example by
`/idea-discovery`), return the table and narrative for the caller to fold into
that report; write no standalone landscape file. Without the directive, behave
as above. Never infer composed mode from a report merely existing.

## Systematic

1. Design the strategy:
   - the question in English academic terms, scope and time window;
   - concept blocks written once as `booleanQuery`: synonyms joined by `OR`
     inside a block, blocks joined by `AND`, exclusions as `AND NOT`, e.g.
     `([continual learning] OR [lifelong learning]) AND ([time series] OR [time-series]) AND [anomaly detection]`;
   - a `queries` entry only for a source that needs exact provider syntax (it
     overrides `booleanQuery` for that source and is sent verbatim);
   - explicit `inclusionCriteria` / `exclusionCriteria`;
   - `knownKeyPapers` (DOI, arXiv id or exact title): ask the user for two to
     five papers they know belong in the result.
2. Call `LiteratureSearchPreview` with `search` set to exactly those arguments.
   It opens no connection and saves nothing.
3. Show the user each source's compiled query streams, available/unavailable
   adapters, the per-source cap, any saturation or snowball bounds, coverage
   gaps, and Scopus permission or quota caveats.
4. Run `LiteratureSearch` with the same arguments only after the user confirms
   that scope. Do not design and run a systematic search in the same turn unless
   the user already confirmed that exact strategy.
5. Report the `SearchRun` status, per-source attempts, and the
   `knownPaperRecall` block. A login wall, unavailable adapter or partial run is
   not complete coverage; say so.
6. If a known key paper was missed, compare its wording with the query terms
   (`inLibrary` means the paper is reachable and only the query missed it),
   revise, preview again and rerun. Record any accepted miss with its reason.

### Coverage

- A single page (`coverage` omitted) is a bounded sample of at most
  `maxResults` records per source. `continuation.continueRunId` means more
  exist; repeat the same query with it for the next page.
- `coverage: "saturate"` pages every unexhausted source until a page adds under
  10% new records (at most 5 pages). Its `stopReason: low_yield` means new
  material dried up, not that the index is exhausted.
- `snowball` follows citations one hop from explicit seeds, the known key papers
  and the best-ranked results. Its records are mostly off-topic: screen them and
  report them separately from the keyword results.
- Both can fetch several hundred records; preview and confirm first.

### Sources

Adapters: `scopus`, `openalex`, `semantic-scholar`, `crossref`, `arxiv`.
`booleanQuery` is compiled into each source's syntax; Crossref and Semantic
Scholar parse no boolean syntax and receive a few keyword streams rotating
through each concept's synonyms, with any `NOT` clause reported as unsent.

Scopus uses `SCOPUS_API_KEY` with `COMPLETE` view when configured; a `401`/`403`
moves the rest of the search to the SomniQ school route when the user is signed
in, otherwise triggers one `STANDARD` retry. Without a key the school route is
used from the start (STANDARD metadata, no abstracts). Route changes and
downgrades stay visible in the `SearchRun`; report them. Semantic Scholar needs
`SEMANTIC_SCHOLAR_API_KEY`. Never put keys, cookies or authorization values in a
strategy, query or explanation.

## Profiles

- `--profile default`: lookup or systematic as above.
- `--profile communications`: concept-block synonyms for IEEE/ACM venue terms,
  communications, networking, wireless, satellite and transport terminology. A
  query strategy, not a separate workflow.
- `--profile arxiv`: restrict `sources` to `arxiv`. Supports options `— max: N`
  (default 10), `— download` (first result) / `— download: all`, and `— dir: PATH`
  (default `papers/`). A direct arXiv ID (`2301.07041`, `2301.07041v2`, `cs/0601001`)
  skips keyword search and fetches that paper directly. Prefer `LiteratureSearch`
  (`sources: ["arxiv"]`); if raw arXiv API output is needed, run bundled
  `arxiv_fetch.py` (treat helper output as working notes until recorded via
  `LiteratureSearch`). Download PDFs only on request via `LiteraturePdfDownload`
  (never overwrite an existing PDF; delete and warn if `< 10 KB` error page;
  wait 1 s between downloads and retry once after 5 s on HTTP 429). Summarize
  each paper with title, arXiv ID + abs URL, authors, date, categories, abstract,
  2–3 abstract-grounded contributions, and local PDF path if downloaded.
- `--profile scopus`: restrict `sources` to `scopus`, or give `queries.scopus` in
  Scopus syntax. Preview first; report a school-route switch, a
  COMPLETE-to-STANDARD downgrade and coverage gaps.

## After the search

- Cite records by their canonical identifiers. Screening goes to
  `/literature-screen` and page-grounded evidence to `/literature-evidence`; do
  not create screening decisions, evidence cards, novelty verdicts or downloads
  here unless the user asks.
- PDFs: `LiteraturePdfDownload` (never overwrite an existing file); publisher
  PDFs that block direct download: `LiteratureBrowserDownloadTask`.
- If `research-wiki/` exists, ingest the 8–12 most relevant records with
  `research_wiki.py ingest_paper` (commands in `/research-wiki`; resolve the
  helper per `../shared-references/wiki-helper-resolution.md`, Variant B:
  warn and skip, the search result is still delivered).
