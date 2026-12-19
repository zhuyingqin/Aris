---
name: citation-audit
description: "Verify each \\cite is real, correctly attributed and supports its claim; optional double-blind .bib field cross-check. Use for \"审查引用\", \"引用核对\", \"引用交叉核对\", \"check citations\"."
argument-hint: "[paper-directory-or-bib-file] [--uncited] [--crosscheck] [— soft-only]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, Agent
---

# Citation Audit

Verify every `\cite{...}` in a paper on three layers:

1. **Existence** — the paper exists at the claimed arXiv ID / DOI / venue.
2. **Metadata** — authors, year, venue and title match canonical sources (DBLP, arXiv, ACL Anthology, OpenReview, publisher pages).
3. **Context** — the cited paper actually supports the claim it is cited for.

It is the bibliography layer of the integrity stack: `/experiment-audit` (code) → `/result-to-claim` (science) → `/paper-claim-audit` (numbers) → `/citation-audit` (citations). Citation hygiene rules live in `../shared-references/citation-discipline.md`.

Run it once the draft and bib exist, after `/paper-claim-audit`, and before the final `/paper-compile`. Placeholder drafts waste the context checks; re-running without bibliography changes adds no signal.

**What it catches.** The dangerous problems are not obviously fake entries but: wrong-context citations (real paper, claim it does not establish — e.g. citing Self-Refine for "self-feedback produces correlated errors" when it argues the opposite); placeholder or missing/re-ordered authors; arXiv v1/v3 title drift; preprint cited where an official venue exists; inconsistent preprint/conference years; DOIs that do not resolve; off-by-one years on self-citations. Wrong-context matters more than a metadata typo.

## Options

- **Verification & Reviewer** — Real web/DBLP/arXiv/DOI lookups run via `verify_papers.py`, `LiteratureSearch`, or read-only `Agent` workers (which have `WebSearch`/`WebFetch`), never recall. `LlmReview` (omit `model`; uses the reviewer configured in Settings) is a read-only text reviewer without web access: pass it the `.bib` entries, extracted `.tex` contexts, and the lookup evidence files to independently judge claim-to-citation alignment and final verdicts.
- **`--uncited`** — also list bib entries never cited (detect-only; see below).
- **`--crosscheck`** — add the double-blind field-level cross-check (see "Crosscheck mode").
- **`— soft-only`** (also `— soft_only`) — never mutate any `.bib`; findings become sentence-rewrite proposals. Used by `/resubmit-pipeline` Phase 1.
- **Outputs** — `CITATION_AUDIT.md` (report) and `CITATION_AUDIT.json` (ledger) at the paper root.

## Workflow

### Step 1: Discover files

Find the bib file(s) (`references.bib`, `paper.bib`, …; audit each separately) and every `*.tex` with `\cite`-family commands. Skip vendored template/example trees and code inside `verbatim`/`lstlisting`/`\verb`. If the paper uses `\nocite{*}`, every bib entry renders, so treat all entries as cited.

### Step 2: Extract (key, context) pairs

For each citation command record key, file, line and at least one full surrounding sentence; build the inverse map (key → all citing sites). Define `cited_keys` (unique keys cited in the audited `.tex`) and `bib_keys` (keys parsed from the bib). Only `cited_keys` go to the reviewer. With `--uncited`, compute `bib_keys \ cited_keys` here (string operation, no reviewer cost). When a compiled `main.bbl` exists, compare its key set with `cited_keys` (sets, not counts) and investigate any difference.

Save the contexts to `paper/.aris/citation-audit/contexts.txt` (hash key `.aris/citation-audit/contexts.txt`); do not stage under `/tmp`, which the verifier cannot rehash.

### Step 3: Verify online and independently audit each cited entry

First gather existence & metadata evidence online (using `verify_papers.py`, `LiteratureSearch`, and/or parallel read-only `Agent` workers with `WebSearch`/`WebFetch`) and save the lookup records to `paper/.aris/citation-audit/lookups.json`. Then run one fresh `LlmReview` per cited entry (or isolated batch) against those files, `.bib`, and `contexts.txt`:

```
LlmReview:
  prompt: |
    You are auditing a bibliographic entry from the supplied bib entry,
    extracted citing contexts, and online lookup evidence (do not guess from recall).

    ## Bib entry
    @article{key2024example, author = {...}, title = {...}, journal = {...}, year = {...}}

    ## Where this entry is cited in the paper
    [paste extracted contexts]

    ## Lookup evidence (from paper/.aris/citation-audit/lookups.json)
    [paste verifying URL / API metadata / abstract or note that lookup was inconclusive]

    Verify:
    1. EXISTENCE: does the lookup evidence confirm it at the claimed arXiv ID / DOI / venue?
       YES / NO / UNCERTAIN, with the verifying URL.
    2. METADATA: authors, year, venue, title — correct / wrong: should be ... / typo: ...
    3. CONTEXT: per use, does the cited paper support the surrounding claim?
       SUPPORTS / WEAK / WRONG, one sentence each.

    VERDICT: KEEP (clean) / FIX (metadata wrong, uses fine) /
    REPLACE (wrong-context; needs a paper that supports the claim) /
    REMOVE (hallucinated or unsupportable).
    If lookup evidence is missing or inconclusive, say UNCERTAIN rather than guessing.
```

Lookup notes for the reviewer: very recent papers may be missing from DBLP (fall back to arXiv); when preprint and published versions both exist, prefer the published venue and note both; OpenReview records are valid for NeurIPS/ICLR before proceedings; `and others` truncation of 6+ authors is conventional.

### Step 4: Aggregate

Build `CITATION_AUDIT.json` (schema under "Submission artifact"). Per-entry data lives in `details.per_entry`:

```json
"details": {
  "total_entries": 29,
  "counts": { "KEEP": 11, "FIX": 14, "REPLACE": 3, "REMOVE": 1 },
  "per_entry": [
    { "key": "madaan2023selfrefine", "verdict": "FIX", "axis_failures": ["CONTEXT"],
      "uses": [
        {"file": "sections/2.overview.tex", "line": 42, "verdict": "WRONG",
         "note": "Self-Refine demonstrates iterative improvement, not correlated errors"},
        {"file": "sections/6.related.tex", "line": 13, "verdict": "SUPPORTS"} ] }
  ]
}
```

`total_entries` counts audited cited entries (|`cited_keys`|), not the bib size.

### Step 5: Report

Write `CITATION_AUDIT.md`: date, bib file(s), total; a verdict count table; **Priority Fixes** (each REMOVE / REPLACE / FIX with the problem, affected `file:line`, and the action); then the list of KEEP keys. Add the optional sections below when their flags are set.

### Step 6: Apply fixes (interactive)

For each FIX/REPLACE/REMOVE, show the change and affected files and ask Apply / Skip / Defer. With `AUTO_APPLY = true` only FIX (metadata) changes are applied automatically; REPLACE and REMOVE change content claims and always need the user's approval. Under `— soft-only` this step never touches the bib.

### Step 7: Recompile and verify

`latexmk -C && latexmk -pdf -interaction=nonstopmode main.tex` (or `LaTeXCompile`). Confirm no new undefined citations/references and the page count is essentially unchanged.

## Crosscheck mode (`--crosscheck`)

A single reviewer that sees the `.bib` entry tends to anchor on it and rate it "looks correct". This mode targets hand-entry errors that survive that read — dropped or re-ordered authors, wrong year, swapped venue, dead DOI — by diffing the local entry against a record rebuilt by an agent that never saw the `.bib`. It is bibliographic only; the context check stays in Step 3.

1. **Record A (main agent).** For each cited key, extract the bib entry verbatim (brace-matched, no reformatting) and assign an opaque ordinal `dedup_key` (`01`, `02`, … in resolved order). Write `.aris/citation-audit/crosscheck_A.json` and the `dedup_key → cite key` map.
2. **Record B (blind agent).** Spawn a fresh `Agent` whose prompt contains only `dedup_key` + title + first author per entry — never the cite key, bib text or `url` field — and that is told not to read any local file. It re-fetches each record (arXiv `/abs`, DBLP, CrossRef, ACL Anthology, PMLR/NeurIPS proceedings, OpenReview) and, for anything not on arXiv, runs a general web search and opens the landing page its own search finds. Per entry it returns `{dedup_key, found, source_url, bibtex, sources_tried, note}`, using `found:false` plus a note instead of guessing, and recording sources that were down or rate-limited. B sets `blind:true` only if it ran in a fresh context; if the host cannot give it one, it sets `blind:false` and no entry can be certified MATCH/MINOR in step 4. Write `crosscheck_B.json`.
3. **Join.** Join A and B on `dedup_key`; each ordinal must appear exactly once on each side. A missing or duplicate ordinal means re-run that side — never match by position or guess.
4. **Mechanical field diff (main agent).** Compare title (ignoring case/braces/accents), author list **including order**, year, venue (alias table, e.g. NeurIPS ≡ "Advances in Neural Information Processing Systems"), volume/pages, arXiv id, DOI. All equal after normalization → `MATCH`; only preprint-vs-published differs → `MINOR`; anything else, `found != true`, a degraded search, or `blind:false` → `ESCALATE`.
5. **Resolve every ESCALATE by your own fetch.** `WebFetch` the primary source(s): the entry's own `url`/`howpublished` when present, plus the arXiv abstract, DOI resolver or proceedings page the fields point at; for unconfirmed existence also run your own web search. Then decide: source confirms the bib → `MATCH`; same work, only preprint/published differs → `MINOR`; source contradicts an identifying field (authors or their order, year, different event, id, substantive title change) → `MISMATCH` citing the fetched value; fetch inconclusive → `NEEDS_WEBCHECK` for the user. Report a fabrication only when the entry's `url` is absent, dead or contradicting **and** your own search also fails. B's `found:false` is never a finding by itself, and a reference that is absent from arXiv/DBLP (blog, tech report, workshop page) is not evidence of fabrication.
6. **Fold into the audit.** A confirmed `MISMATCH` becomes `FIX` (add `METADATA` to `axis_failures`) or, for a confirmed fabrication, `REMOVE` (`EXISTENCE`). `MINOR` items are listed as optional (preprint→published upgrades are the author's choice and are never auto-applied). Only fixes backed by your own fetch may be applied to the bib, and never under `— soft-only`.

Report a `## Crosscheck (field-level)` section with a side-by-side table (`# | key | ours | web | source | verdict | detail | fix`) and add to the JSON `details.crosscheck: {"counts": {MATCH, MINOR, MISMATCH, NEEDS_WEBCHECK}, "blind": true|false, "entries": [...]}`. If the user asks for a spreadsheet, export the same table to `citation_crosscheck_<date>.xlsx` with `openpyxl`.

## Uncited entries (`--uncited`, opt-in)

Off by default, because shared lab bibs and in-progress edits intentionally carry extra entries. When set:

- `CITATION_AUDIT.md` gains `## Uncited Entries (opt-in)`: each key with `prune` (default) or `check`. Use `check` only with concrete local evidence of intent (a TODO comment naming the key, a `\cite` removed in `git diff`), never from the key string alone.
- JSON `details` gains `uncited_entries: [{"key", "suggestion": "prune"|"check", "note"}]` and `uncited_entries_status: "ok"`.
- Uncited entries are not sent to the reviewer and never change `verdict`, `reason_code` or `summary`; no gate blocks on them.
- If the bib cannot be enumerated but cited entries can still be audited, emit `uncited_entries: []`, `uncited_entries_status: "unavailable"` and a note; treat it as absent. If even cited entries cannot be read, use `BLOCKED` / `bib_unreadable`.

Both fields are omitted when the flag is unset.

## Soft-only mode (`— soft-only`)

For callers under a hard "freeze the bib" constraint (notably `/resubmit-pipeline`). Existence, metadata and context checks and the KEEP/FIX/REPLACE/REMOVE ledger run exactly as normal; only the action layer changes, and no `.bib` file is ever mutated. Refuse any downstream-proposed bib edit while the flag is set (log a one-line refusal in the trace and continue).

| Base verdict | Soft action | Effect |
|---|---|---|
| `KEEP` | `keep_unchanged` | none |
| `FIX` | `keep_metadata_drift_acknowledged` | bib unchanged; note "metadata drift detected but not fixed under --soft-only" for submission-time review |
| `REPLACE` | `soften_citing_sentence` | per `\cite{X}` site, propose a softened sentence that no longer claims what X does not establish |
| `REMOVE` | `drop_cite_in_body_only` | bib entry stays, but every inline `\cite{X}` to the nonexistent paper is removed — rephrase without the load-bearing claim, or re-attribute to an in-bib source that supports it; `bib_entry_action: "leave_as_is_per_soft_only"` |

JSON additions: top-level `soft_only_mode: true`; `details.soft_only_actions` in `per_entry` order, each `{citekey, base_verdict, soft_action, occurrences: [{file, line, current_sentence, proposed_rewrite, rationale}]}` (`occurrences` may be empty for the two keep actions and must list every triggering site otherwise). The MD report gains `## Soft-Only Rewrites (— soft-only mode)` listing each proposal for approval, and FIX/REPLACE/REMOVE rows in the summary carry a `bib frozen by --soft-only` note. Text edits still need the user's approval. The verdict table is unchanged (a wrong-context cite is still `FAIL` / `wrong_context`). It composes with `--uncited` (uncited entries have no sentence to soften).

## Review tracing

Trace every `LlmReview` call per `../shared-references/review-tracing.md` (Policy C), one file per entry, under `.aris/traces/citation-audit/<date>_run<NN>/`. Respect `--- trace:` (default `full`).

## Submission artifact

Always write `paper/CITATION_AUDIT.json`, including when there is nothing to audit; `paper-writing` Phase 6 and `verify_paper_audits.sh` expect it. Follow the schema, path convention and "always emit, never block" rule in `../shared-references/assurance-contract.md`. Hash exactly the bib file, `main.tex`, each `.tex` that supplied contexts, and `.aris/citation-audit/contexts.txt`. Do not feed prior audit outputs (PROOF_AUDIT, PAPER_CLAIM_AUDIT, EXPERIMENT_LOG) to the reviewer.

| Input state | Verdict | `reason_code` |
|---|---|---|
| No `.bib` or no `\cite` usage | `NOT_APPLICABLE` | `no_citations` |
| `.bib` referenced but unreadable / missing | `BLOCKED` | `bib_unreadable` |
| Every entry KEEP | `PASS` | `all_entries_keep` |
| Only FIX (metadata drift) | `WARN` | `metadata_drift` |
| Any REPLACE or REMOVE | `FAIL` | `wrong_context` (or `hallucinated`) |
| Lookups timed out / reviewer call failed | `ERROR` | `reviewer_error` |

`--uncited` never appears in this table. This skill only emits; `paper-writing` Phase 6 plus the verifier decide blocking from the `assurance` level. Optionally render `/render-html "CITATION_AUDIT.md" --json "CITATION_AUDIT.json"`; a render failure does not affect the audit.

## See also

`/paper-claim-audit`, `/experiment-audit`, `/result-to-claim`, `../shared-references/citation-discipline.md`, `../shared-references/reviewer-independence.md`.
