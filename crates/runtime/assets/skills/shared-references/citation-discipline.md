# Citation Discipline

Use when the built-in DBLP/CrossRef step in `paper-write` is not enough: ambiguous
title/author/year/venue, several candidate papers, unclean DBLP/CrossRef results,
checking that a specific claim really comes from the cited paper, or cleaning a
bibliography. Submission-time audits live in `/citation-audit` (bibliography) and
`/paper-claim-audit` (numbers).

**Never generate a citation from memory.** The dangerous error is the plausible
one: real authors with a fake title, a real title with the wrong year, a real arXiv
ID with the wrong venue, a non-existent DOI, or preprint and published versions
merged into one entry. If a citation cannot be verified from a trusted source or
project material, mark it unresolved and tell the user.

## Sources

| Source | Best for | Caveat |
|--------|----------|--------|
| `LiteratureSearch` / `LibraryRetrieve` | Discovery and the project library | Still verify metadata before citing |
| DBLP | CS/ML venue metadata, `.bib` | Preprints better covered by arXiv |
| CrossRef | DOI lookup, BibTeX by content negotiation | Only as good as the DOI registration |
| Semantic Scholar | Search, abstracts, citation graph | Rate limited without a key |
| arXiv | Preprints | Not publication metadata |
| OpenAlex | Second source for cross-checks | Structure differs from DBLP |

Google Scholar hits found by hand are not structured, trustworthy metadata.

## Workflow

1. **Search** specifically (title + first author, method + dataset + author, exact
   title phrases). Record title, authors, year, DOI, arXiv ID, venue. With several
   similar candidates, add nothing until author order, year and title match.
2. **Pre-search verification** (below) on candidate lists.
3. **Verify existence** in two sources (S2 + CrossRef, DBLP + DOI, arXiv + S2,
   DBLP + OpenAlex): matching title, first author, year (or explainable), and
   DOI/arXiv ID.
4. **Retrieve BibTeX programmatically**: DBLP `.bib`, else DOI content negotiation,
   else complete by hand only from already-trusted metadata.
   ```bash
   curl -s "https://dblp.org/search/publ/api?q=TITLE+AUTHOR&format=json&h=3"
   curl -s "https://dblp.org/rec/{key}.bib"
   curl -sLH "Accept: application/x-bibtex" "https://doi.org/{doi}"
   ```
5. **Validate the claim.** Before "X first proved…", "Y showed…", "prior work
   found…", confirm the paper says it (title/abstract/intro, or the relevant
   section, table, theorem or figure). Same topic is not the same statement; do not
   inherit claims from someone else's related work.
6. **Add** the entry: correct type, complete authors, checked year/venue, key in
   project style, not a duplicate.

If DBLP and DOI both fail and two sources cannot confirm the paper, leave a visible
placeholder instead of guessing:

```latex
% TODO: verify before submission
\cite{PLACEHOLDER_author2024_verify}
```
```bibtex
% [VERIFY] could not confirm DOI / venue / exact title
```

Report unresolved citations before finalization.

## Pre-Search Verification Protocol

A fast filter between search and full verification that catches hallucinated
references before they reach idea-creator, novelty-check, surveys or writing.
Implemented by `verify_papers.py` (Policy D1, `integration-contract.md` §2); run by
`/research-lit` (mandatory) and required by `/idea-creator` and `/novelty-check`
on the papers they cite.

- **Layers:** arXiv batch lookup (up to 40 IDs/request; the ID must match exactly,
  so `2501.1234` never matches `2501.12345`) → CrossRef DOI → Semantic Scholar
  fuzzy title match (word overlap ≥ 0.6) when there is no arXiv ID and no working
  DOI. Set `SEMANTIC_SCHOLAR_API_KEY` to use a key (calls are paced at 1/s either way).
- **Per paper:** `verified` (a layer confirmed it), `unverified` (all applicable
  layers answered cleanly with no match), `verify_pending` (transient failure, rate
  limit, HTTP 406, or a 401/403 refusal; not counted as hallucination and re-asked
  on the next run), `error` (entry has no arXiv ID, DOI or title).
- **Top-level verdict:** `PASS` (hallucination rate ≤ 0.20 and nothing pending),
  `WARN` (above threshold or anything pending), `BLOCKED` (inputs/outputs missing),
  `ERROR` (tool crashed). Above 20 % unverified, surface `high_hallucination_rate`
  and narrow the query before continuing.
- **Keep, don't drop:** unverified papers stay in the output tagged `[UNVERIFIED]`;
  verified ones are tagged ✅ with the method (`arxiv` / `crossref` / `s2` /
  `s2_fallback_from_doi`).
- **Cache:** `<project>/.aris/cache/verify_papers.json`, 30-day TTL, keyed
  `arxiv:<id>` → `doi:<lowercase>` → `title:<sha1>[:16]`. `ARIS_VERIFY_EMAIL`
  (optional) is sent as the CrossRef/arXiv contact for the polite rate-limit pool.

```bash
VERIFY_PAPERS=""
for candidate in "$HOME/.config/SomniQ/tools/verify_papers.py" "${ARIS_CACHE_DIR:-.}/tools/verify_papers.py" "tools/verify_papers.py"; do
  [ -f "$candidate" ] && { VERIFY_PAPERS="$candidate"; break; }
done
verify_ok=false
if [ -n "$VERIFY_PAPERS" ] && python3 "$VERIFY_PAPERS" --input candidate_papers.json --output verified_papers.json; then
  verify_ok=true
fi
if [ "$verify_ok" = "false" ]; then
  echo "WARN: verify_papers.py unresolved or failed; tagging every candidate [UNVERIFIED]." >&2
  python3 - <<'PY'
import json
cands = json.load(open('candidate_papers.json', encoding='utf-8'))
json.dump({'verdict': 'WARN', 'reason_code': 'verify_papers_unavailable',
           'summary': 'verify_papers.py unresolved or failed; all candidates tagged [UNVERIFIED].',
           'papers': [dict(p, status='unverified', method='none') for p in cands]},
          open('verified_papers.json', 'w', encoding='utf-8'), indent=2, ensure_ascii=False)
PY
fi
```

`candidate_papers.json` is a list of `{"id", "arxiv_id", "doi", "title"}` (any of
the last three may be null).

## BibTeX rules

- Keep the venue template's backend (BibTeX vs BibLaTeX); compatibility beats
  modernization.
- Keys: `firstauthor_year_keyword` (`vaswani_2017_attention`) unless the project
  already has a style.
- Only cited entries; no duplicates or abandoned keys. When one paper has two keys,
  keep one, update every `\cite`, delete the other.
- Prefer the published version when it exists and venue metadata matters; keep the
  arXiv version when unpublished, when the community cites the preprint, or when
  the specific version matters.
- Types: `@inproceedings` (booktitle), `@article` (journal, volume, number, pages),
  `@misc` with `eprint`, `archiveprefix = {arXiv}`, `primaryclass` for preprints.
- Compile errors usually come from missing commas, unmatched braces, unescaped
  special characters or unsafe Unicode in names.

## Output discipline

- Verification lives in the trace and the audit artifact (`CITATION_AUDIT.json`),
  not in prose. Never write "all citations verified" or "no retraction flags" in a
  paper or report; readers see it in citations that resolve.
- A style/consistency lint runs once: fix what it lists in one pass and move on.
  Quality convergence belongs to the review loops, not to a lint loop.

## Final checklist

- [ ] Confirmed in two trustworthy sources; DOI or arXiv ID checked
- [ ] BibTeX retrieved programmatically or completed from trusted metadata
- [ ] Entry type, full author list, year and venue checked; key matches style
- [ ] The cited claim is supported by the paper itself
- [ ] Remaining uncertainty is marked `[VERIFY]` or with a placeholder
