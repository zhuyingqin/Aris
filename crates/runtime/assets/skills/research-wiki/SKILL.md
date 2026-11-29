---
name: research-wiki
description: "Persistent per-project knowledge base of papers, ideas, experiments, claims and links. Use for \"知识库\", \"research wiki\", \"add paper\", \"wiki query\", \"查知识库\", or a persistent field map."
argument-hint: [subcommand: init|ingest|sync|query|update|lint|stats]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebFetch
---

# Research Wiki

Subcommand: **$ARGUMENTS**

A per-project knowledge base that compounds across the research lifecycle: every
paper read, idea tested, experiment run and claim checked is compiled once and
kept current, so later stages do not re-derive it (after Karpathy's
[LLM Wiki](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f)).

## Model

| Entity | Directory | Node ID | Represents |
|--------|-----------|---------|------------|
| Paper | `papers/` | `paper:<slug>` | A published or preprint paper |
| Idea | `ideas/` | `idea:<id>` | A research idea (proposed, piloted, archived) |
| Experiment | `experiments/` | `exp:<id>` | A concrete run with a verdict |
| Claim | `claims/` | `claim:<id>` | A theorem or headline with an honest proof status |

Gaps live in `gap_map.md` with stable IDs (`G1`, `G2`, ...).

Edges (`graph/edges.jsonl`, the only store of relationships):

| Type | From → To | Meaning |
|------|-----------|---------|
| `extends` | paper → paper | builds on |
| `contradicts` | paper → paper | disagrees with |
| `supersedes` | paper → paper | newer work replaces older |
| `addresses_gap` | paper/idea/claim → gap | targets a gap |
| `inspired_by` | idea → paper | idea sourced from paper |
| `tested_by` | idea/claim → exp | tested in experiment |
| `supports` / `invalidates` | exp → claim/idea | empirical support / refutation |
| `depends_on` / `refutes` | claim → claim | proof dependency / falsification |
| `uses` | claim → paper | imports a result |

Each page's `## Connections` section is generated from the graph; never edit it
by hand. Use canonical node IDs everywhere, never raw titles.

```
research-wiki/
  index.md          # generated index
  log.md            # append-only audit trail
  gap_map.md        # field gaps G1, G2, ...
  query_pack.md     # generated summary for /idea-creator, ≤ 8000 chars
  papers/ ideas/ experiments/ claims/
  graph/edges.jsonl
```

## Helper

Every operation goes through `research_wiki.py`, resolved per
`../shared-references/wiki-helper-resolution.md`. This skill uses Variant A
(hard-fail if the helper is missing); skills that update the wiki as a side
effect use Variant B (warn and skip, still deliver their own output). Never
hand-write pages the helper creates; `lint` flags drift from its schema. All
wiki files are UTF-8; a wiki written under another encoding (e.g. cp936 on
Chinese Windows) must be converted once, after a backup. The helper names the
offending file.

Before persisting an idea, claim or experiment note, check it is a research
finding and not operational noise. "Tool X failed", "the reviewer can't do Y" or
a transient error would be re-read in every future session as fact; record the
fix or missing configuration instead, or drop it. Failed research ideas are the
opposite case and the most valuable memory.

## Subcommands

### `init`

```bash
python3 "$WIKI_SCRIPT" init research-wiki/
```

Creates the directories, `index.md`, `log.md`, `gap_map.md`, `query_pack.md` and
`graph/edges.jsonl`.

### `ingest "<title>" — arxiv: <id>`

```bash
# arXiv paper: metadata fetched, abstract appended as "## Abstract (original)"
python3 "$WIKI_SCRIPT" ingest_paper research-wiki/ --arxiv-id 2501.12345 \
    [--thesis "One-line claim."] [--tags t1,t2] [--update-on-exist]

# Paper without an arXiv mirror
python3 "$WIKI_SCRIPT" ingest_paper research-wiki/ --title "Attention Is All You Need" \
    --authors "Ashish Vaswani, Noam Shazeer" --year 2017 --venue "NeurIPS" \
    [--external-id-doi "<doi>"] [--thesis "..."]

# Then one edge per relationship you identified
python3 "$WIKI_SCRIPT" add_edge research-wiki/ --from "paper:<slug>" --to "<node_id>" \
    --type extends --evidence "Section 3.2: adapts the encoder block"
```

`ingest_paper` generates the slug (`<first_author_last_name><year>_<keyword>`),
skips an existing paper unless `--update-on-exist`, writes `papers/<slug>.md`
with TODO section scaffolds, rebuilds `index.md` and `query_pack.md`, and
appends to `log.md`. `/wiki-enrich` fills the scaffolds. Paper-reading skills
(`/literature-search`, `/arxiv`, `/openalex`) call it directly in their last
step.

### `sync — arxiv-ids <id1>,<id2>`

Backfill papers read before the wiki existed or missed by a hook:

```bash
python3 "$WIKI_SCRIPT" sync research-wiki/ --arxiv-ids 2310.06770,1706.03762
python3 "$WIKI_SCRIPT" sync research-wiki/ --from-file ids.txt   # one id per line, # comments ok
```

Already-ingested ids are skipped. Callers declare ids explicitly; `sync` does
not scan session history.

### `query "<topic>"`

```bash
python3 "$WIKI_SCRIPT" rebuild_query_pack research-wiki/ [--max-chars 8000]
```

The pack is deterministic and hard-budgeted (8000 chars), built from short
fields only (frontmatter, one-line theses, gap summaries, failure notes):

| Section | Content |
|---------|---------|
| Project direction | Sections of `RESEARCH_BRIEF.md` by heading (Problem, Constraints, Direction, Background, Non-Goals, Domain Knowledge, Existing Results), in priority order; a flat 600-char slice if the brief uses none of them |
| Open gaps | From `gap_map.md`, unresolved first |
| Failed ideas | Always included: the anti-repetition memory |
| Key papers | Ranked by linked gaps, linked ideas and centrality |
| Recent relationships | Edge chains such as limitation → opportunity |

When over budget, low-ranked papers and chain detail are cut first; failed ideas
and top gaps are never cut first.

### `update <node_id> — <field>: <value>`

```
/research-wiki update paper:chen2025 — relevance: core
/research-wiki update idea:001 — outcome: negative
/research-wiki update claim:C1 — status: refuted
```

Edit that frontmatter field, then `rebuild_query_pack` and
`log research-wiki/ "<what changed>"`. Allowed values: idea `stage`
`proposed|active|piloted|archived`, idea `outcome`
`unknown|pending|negative|mixed|positive`, claim `status`
`drafted|unproven|sound-modulo-imports|verified|refuted|retracted`.

### `lint`

Write `LINT_REPORT.md` with suggested fixes for:

1. Orphan pages (no edges).
2. Stale claims: `drafted` or `unproven` for more than 14 days.
3. Contradictions: a claim with both `supports` and `invalidates` edges.
4. Missing connections: papers sharing 2+ tags with no edge.
5. Dead ideas: `proposed` ideas never tested.
6. Sparse pages: 3+ empty or TODO sections (fix with `/wiki-enrich`).

For coverage, `bash "${ARIS_CACHE_DIR:-.}/tools/verify_wiki_coverage.sh" research-wiki/`
(a non-blocking diagnostic) lists arXiv IDs referenced in project artifacts but
not yet ingested; backfill them with `sync`.

### `stats`

```bash
python3 "$WIKI_SCRIPT" stats research-wiki/
```

Reports counts of papers, ideas by outcome, experiments, claims by status,
edges and unresolved gaps, plus the last update time.

## Writers (who records what)

| Event | Writer | Helper call |
|-------|--------|-------------|
| Papers found | `/literature-search`, `/arxiv`, `/openalex` | `ingest_paper` (8–12 most relevant), then `add_edge` per explicit relation |
| Paper bodies | `/wiki-enrich` | edits TODO sections, then `log` and `rebuild_query_pack` |
| Ideas generated | `/idea-creator` | `upsert_idea` for every idea, recommended and eliminated, with `--based-on` and `--target-gaps`; outcome `pending` |
| Experiment verdict | `/result-to-claim` | `add_experiment --slug <exp> --idea idea:<id> --verdict yes|partial|no --confidence high|medium|low --metrics ... --reasoning ... --provenance <run dir> --update-on-exist`; only if that succeeded, `add_edge exp → claim` as `supports` (yes, or partial with the qualification in `--evidence`) or `invalidates` (no); then the idea's `outcome` and, for no/partial, the failure reason |
| Claim born | `/proof-checker` | `add_claim --slug ... --name ... --status <proof status> --provenance <audit trace> --statement ...` |

A claim's `status` is the proof axis only, set by `/proof-checker`. Empirical
support is a separate axis carried by `supports` / `invalidates` edges; never
write `supported` or `invalidated` into a status. `add_edge` does not check
that its nodes exist, so create the experiment node before its edges.

`/idea-creator` reads `query_pack.md` (rebuilt if older than 7 days) as landscape
context: gaps as search seeds, failed ideas as a banlist.

## Re-ideation

Suggest re-running `/idea-creator`, without triggering it, after 5+ new papers,
3+ new failed or mixed ideas, a new contradiction, or a gap no idea addresses.

## Rules

- Append to `log.md` for every mutation; it is the audit trail.
- Never prune failed ideas from the query pack.
- When a reviewer reads the wiki, pass file paths, not summaries of its content.
