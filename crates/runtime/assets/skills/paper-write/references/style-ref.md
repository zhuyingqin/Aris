# Style reference (`— style-ref: <source>`)

Shared by `/paper-plan`, `/paper-write` and `/paper-writing`. Opt-in: without `— style-ref` in `$ARGUMENTS`, nothing here applies.

It steers **structure** toward a reference paper — section ordering and count, subsection and theorem density, figure budget, caption length, sentence cadence, math display ratio, citation style. Original idea: @zhangpelf in [#217](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/217).

## Run the helper first

Before outlining (paper-plan), drafting (paper-write) or Phase 1 (paper-writing):

```bash
STYLE_HELPER=""
for candidate in "$HOME/.config/SomniQ/tools/extract_paper_style.py" "${ARIS_CACHE_DIR:-.}/tools/extract_paper_style.py" "tools/extract_paper_style.py"; do
  [ -f "$candidate" ] && { STYLE_HELPER="$candidate"; break; }
done
[ -n "$STYLE_HELPER" ] || { echo "ERROR: extract_paper_style.py not found (~/.config/SomniQ/tools/, \$ARIS_CACHE_DIR/tools/, ./tools/); --style-ref cannot be satisfied." >&2; exit 1; }
STYLE_STATUS=0
CACHE=$(python3 "$STYLE_HELPER" --source "<source>") || STYLE_STATUS=$?
case "$STYLE_STATUS" in
  0) ;;                                                   # use $CACHE/style_profile.md
  2) echo "warning: style-ref skipped (missing optional dependency)" >&2 ;;
  *) echo "error: style-ref failed (exit $STYLE_STATUS); aborting" >&2; exit 1 ;;
esac
```

Sources: a local TeX directory or file, a local PDF, an arXiv id (`2501.12345` or `arxiv:2501.12345`), or an http(s) URL. Overleaf URLs/ids are rejected — clone with `/overleaf-sync setup <id>` and pass the local clone path. The helper's docstring holds the full contract.

## Rules

- `style_profile.md` is structural guidance only. Never copy prose, claims, examples, section names, terminology, author names or numbers from anything reachable through the cache; the user's narrative is the only source of substance.
- Forward `— style-ref` only to writer-side steps (`/paper-plan`, `/paper-figure`, `/paper-write`, the fix phase of `/auto-paper-improvement-loop`). Never pass it, the cache, or `GAP_REPORT.md` to reviewers or auditors (`/proof-checker`, `/paper-claim-audit`, `/citation-audit`, `/kill-argument`, review calls) — see `../../shared-references/reviewer-independence.md`.

## GAP_REPORT.md (written by `/paper-plan`)

When the helper succeeded and the project has assets (`figures/`, `results/`, `data/`, `tables/`, `sec/`, `NARRATIVE_REPORT.md`, `CLAIMS_FROM_RESULTS.md`), write `GAP_REPORT.md` next to `PAPER_PLAN.md` before drafting the outline:

1. Read the exemplar's section list and per-section feature counts (figures, theorems, tables, citations, sentences) from `$CACHE/style_profile.md`.
2. Inventory the user's assets (figure files, result files, existing `sec/*.tex`, the narrative, `references.bib` size).
3. Classify every slot the exemplar implies (ablation table, scaling curve, failure analysis, proof block, …) as `covered` / `partial` / `missing`.

```markdown
# GAP_REPORT — exemplar vs user assets
- **Exemplar source:** <path / arXiv id / URL>
- **Generated:** <UTC ISO-8601>
- **Style profile:** <relative path to style_profile.md>

| Exemplar slot | Exemplar feature | User evidence | Status | Slot ID |
|---|---|---|---|---|
| §5 Experiments | ablation table (3 axes × 4 levels) | no ablation file in `results/` | missing | `GAP_S5_ABLATION` |
| §2 Related | citation density ≥ 60 | `references.bib` has 35 entries | partial | `GAP_S2_CITES` |

Coverage: covered N · partial M · missing K
```

Slot IDs are `GAP_<SECTION>_<FEATURE>`, upper-case, stable across regenerations while assets are unchanged. The report surfaces deficits only: it never fills them with inferred evidence, never proposes experiment commands (that is `/experiment-bridge`), and never quotes exemplar text or numbers. If profile extraction failed or the project has no assets, skip the file.

## DATA_NEEDED markers (written by `/paper-write`)

For each `missing` slot, do not invent numbers, figure references or qualitative claims. Put a comment at the exact spot the content would go:

```latex
% DATA_NEEDED: GAP_S5_ABLATION — ablation table comparing X across the 3 axes implied by the exemplar
```

For a `partial` slot, write what the evidence supports and place the marker at the gap in the same paragraph. Slot IDs and descriptions come verbatim from `GAP_REPORT.md` — never invented or made more confident. LaTeX comments are invisible in the PDF but searchable (`grep -rn "DATA_NEEDED" paper/`) for triage or `/experiment-bridge`. These markers are the one permitted exception to the no-placeholder rule; `/paper-claim-audit` can use the Slot IDs to flag claims resting on missing evidence.
