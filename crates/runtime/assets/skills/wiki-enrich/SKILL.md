---
name: wiki-enrich
description: "Fill the TODO sections of research-wiki/papers/<slug>.md pages left as scaffolds by ingest. Use for 'enrich wiki', 'fill paper TODOs', 'wiki body 補完', '把 paper 摘要寫進 wiki', 'research-wiki 自動填'."
argument-hint: [target: slug|missing|all] [--source library|alphaxiv|deepxiv|arxiv|auto] [--force] [--max N]
allowed-tools: read_file, edit_file, glob_search, grep_search, bash, LibraryRetrieve, WebFetch
---

# Wiki Enrich: Fill Paper Pages

Target: **$ARGUMENTS**

`ingest_paper` writes each paper page as a scaffold: frontmatter, optional
`## Abstract (original)`, and TODO placeholders. This skill reads each scaffold,
fetches the paper's content, and writes the TODO sections as short, faithful
prose, so the wiki is maintained by the model rather than left empty.

## Options

- **Target** (default `missing`): `missing` = pages with at least one TODO
  marker; `<slug>` = one page; `all` = every page (usually with `--force`).
- **`--source`** (default `auto`): pin one source from the chain below.
- **`--max N`** (default 20): papers per run.
- **`--force`**: overwrite sections that already have content. Protected
  sections are never touched (see below).

## Pre-flight

```bash
[ -d research-wiki/ ] || { echo "ERROR: research-wiki/ not found. Run /research-wiki init first." >&2; exit 1; }
```

Resolve `$WIKI_SCRIPT` per `../shared-references/wiki-helper-resolution.md`,
Variant A (hard-fail). This skill edits wiki state and must not run blind.

## Sections

Fillable (marker `_TODO._`; One-line thesis uses `_TODO: fill in after reading._`):

| Section | Length | What to write |
|---------|--------|---------------|
| One-line thesis | 1 sentence, ≤25 words | What they built, proved or improved |
| Problem / Gap | 1–2 sentences | The problem and why prior work fell short |
| Method | 2–4 sentences | Named technique, key idea, difference from baselines |
| Key Results | 1–3 bullets | Headline numbers with units verbatim |
| Assumptions | 1–3 bullets | Workload, hardware, model class, data distribution taken for granted |
| Limitations / Failure Modes | 1–3 bullets | What the paper admits or what is structurally absent |
| Reusable Ingredients | 1–3 bullets | Techniques, datasets, insights portable elsewhere; the most valuable section for `/idea-creator` |
| Open Questions | 1–2 bullets | Questions the paper raises but does not answer |
| Claims | 1 line | Claim node IDs from `claim:` edges in `graph/edges.jsonl` pointing to this paper; if none, `_No claims tracked yet — populate via /proof-checker._` |
| Relevance to This Project | 1–2 sentences | From `RESEARCH_BRIEF.md`, the project notes, or `gap_map.md`; if none exist, `_Project context not yet set — populate RESEARCH_BRIEF.md or gap_map.md to enable this section._` and report it |

Protected, never edited: the YAML frontmatter, `## Connections` (generated from
the graph) and `## Abstract (original)` (source data from arXiv).

## Workflow

1. **Candidates.**

   ```bash
   case "$TARGET" in
     all) PAPERS=( research-wiki/papers/*.md ) ;;
     missing|"") PAPERS=( $(grep -lE "^_TODO(\._?|: fill in after reading\._?)$" research-wiki/papers/*.md 2>/dev/null) ) ;;
     *) P="research-wiki/papers/${TARGET}.md"; [ -f "$P" ] || { echo "ERROR: paper not found: $P" >&2; exit 1; }; PAPERS=( "$P" ) ;;
   esac
   PAPERS=( "${PAPERS[@]:0:${MAX:-20}}" )
   ```

   An empty list prints "Nothing to enrich." and exits normally.

2. **Per paper, one at a time.** Read the page: `node_id`, `title`,
   `external_ids.arxiv`, any existing abstract. On the first paper, read and
   cache the project context (`graph/edges.jsonl`, `RESEARCH_BRIEF.md`, project
   notes, `gap_map.md`). Mark which fillable sections still carry their marker;
   without `--force`, sections with content are skipped. If none remain, log
   "skip: <slug> (already enriched)".

3. **Fetch.** Take the first source that returns more than 200 characters of
   usable text:

   | Order | Source (log label) | How |
   |-------|--------------------|-----|
   | 1 | `library` | `LibraryRetrieve` with the title when the PDF is in the project library; cite pages as `[paperId p.PAGE]` in Key Results and Limitations |
   | 2 | `alphaxiv-overview` | `WebFetch https://www.alphaxiv.org/overview/<arxiv_id>.md` |
   | 3 | `alphaxiv-abs` | `WebFetch https://www.alphaxiv.org/abs/<arxiv_id>.md` |
   | 4 | `deepxiv-brief` | `python3 "$DEEPXIV_FETCHER" paper-brief <arxiv_id>` when `deepxiv_fetch.py` resolves (same chain as the wiki helper) and the `deepxiv` CLI exists |
   | 5 | `arxiv-api-abstract` | `WebFetch http://export.arxiv.org/api/query?id_list=<arxiv_id>` |
   | 6 | `page-abstract-fallback` | the page's own `## Abstract (original)` |

   A 404, "Paper not found" or a redirect to a homepage is a miss. With no arXiv
   id, no library match and no abstract, log "skip: <slug> (no source)" and
   continue. A rate-limited source falls through to the next one.

4. **Write.** Replace each marker with its body using `edit_file`, matching the
   header and marker together so each edit is unique. Write only what the source
   says: prefer `_Not stated in source._` to a guess. Start with the substance
   (no "This paper presents..."), keep technical terms verbatim, and use the
   source's numbers instead of "significant". Follow the project language per
   `../shared-references/output-language.md`.

5. **Log provenance.**

   ```bash
   python3 "$WIKI_SCRIPT" log research-wiki/ "wiki-enrich: enriched paper:<slug> from <source> (filled N/M sections)"
   ```

6. **After the batch**, run `python3 "$WIKI_SCRIPT" rebuild_query_pack research-wiki/`
   once and report: processed, enriched (sections filled), skipped with reasons,
   failed with reasons, and the count per source label. If 5+ papers were
   enriched, suggest `/idea-creator "topic"`; do not run it.

Re-running without `--force` only touches TODO sections, so the skill is safe to
schedule. A source that later proves unreliable can be traced through the
per-paper log entries.
