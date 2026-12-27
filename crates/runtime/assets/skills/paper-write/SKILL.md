---
name: paper-write
description: "Draft a LaTeX paper section by section from PAPER_PLAN.md, with verified BibTeX and a writing-quality pass. Use for \"写论文\", \"write paper\", \"draft LaTeX\", \"开始写\"."
argument-hint: "[venue-or-section] [— style-ref: <source>]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LiteratureSearch, LlmReview, Agent
---

# Paper Write: Section-by-Section LaTeX Generation

Draft a LaTeX paper based on: **$ARGUMENTS**

## Constants

- **TARGET_VENUE = `ICLR`** — one of the venues in the table below; sets template, citation style and page counting.
- **ANONYMOUS = true** — anonymous author block. Set `false` for camera-ready and for most IEEE venues (not double-blind).
- **MAX_PAGES** — from `PAPER_PLAN.md`, else the venue table.
- **DBLP_BIBTEX = true** — fetch real BibTeX (Step 4) instead of writing entries; `false` = search manually and mark unverified entries `% [VERIFY]`.
- **REVIEWER_MODEL** — the reviewer configured in SomniQ Settings, via `LlmReview` (omit `model`).

### Venues

| Venue | Template (`templates/`) | Style file | Citations | Main-body limit | References count? |
|-------|------------------------|------------|-----------|-----------------|-------------------|
| ICLR | `iclr2026.tex` | `iclr2026_conference.sty` (`\iclrfinalcopy` for camera-ready) | natbib `\citep`/`\citet` | 9 pp to end of Conclusion | No |
| NeurIPS | `neurips2025.tex` | `neurips_2025.sty` (`[preprint]` / `[final]`) | natbib | 9 pp | No |
| ICML | `icml2025.tex` | `icml2025.sty` (`[accepted]` for camera-ready) | natbib | 8 pp | No |
| CVPR/ICCV/ECCV, ACL/EMNLP/NAACL, AAAI, ACM | adapt the ICLR template to the official kit | official `.sty`/`.cls` | natbib (ACM: `acmart` defaults) | CVPR 8, ACL 8 (long) / 4 (short), AAAI 7 + refs — check the current CFP | No |
| IEEE journal (T-PAMI, JSAC, TWC, TCOM, TSP, TIP, Letters) | `ieee_journal.tex` | bundled `IEEEtran.cls` + `IEEEtran.bst`, `[journal]` | `cite` package `\cite{}` (numeric) | Transactions ≈ 12–14, Letters ≈ 4–5 pages total | **Yes** |
| IEEE conference (ICC, GLOBECOM, INFOCOM, ICASSP) | `ieee_conference.tex` | `IEEEtran.cls`, `[conference]` | `\cite{}` | 5–8 pages total | **Yes** |

Venue `.sty` files for ML conferences are not bundled: download them from the venue's author kit (the template header names the URL). Never mix natbib and `cite` commands. IEEE author blocks use `\IEEEauthorblockN`/`\IEEEauthorblockA` (conference) or `\author{Name~\IEEEmembership{Member,~IEEE}}` (journal).

## Inputs

1. `PAPER_PLAN.md` — claims-evidence matrix, section plan, figure plan (from `/paper-plan`); if missing, ask for `/paper-plan` or a brief outline.
2. `NARRATIVE_REPORT.md` — primary source of content.
3. `figures/` and `figures/latex_includes.tex` (from the figures phase).
4. Existing `.bib` files.
5. `EXPERIMENT_AUDIT.json` (if present): where `integrity_status` is `fail`, the affected claims must not be stated as established — narrow them or add the audit's concern next to the claim.

Read `../shared-references/writing-principles.md` before the Abstract, Introduction and Related Work or when prose turns generic, and `../shared-references/venue-checklists.md` for the submission pass.

**Style reference** (opt-in, only with `— style-ref: <source>`): follow [references/style-ref.md](references/style-ref.md) — run the helper before drafting, use the profile as structural guidance only, and emit `% DATA_NEEDED` markers for slots `GAP_REPORT.md` lists as missing.

## Project structure

```
paper/
├── main.tex              # master file, \input{}s the sections
├── <style>.sty / IEEEtran.cls + IEEEtran.bst
├── math_commands.tex     # shared notation
├── references.bib        # only cited entries
├── sections/
│   ├── 0_abstract.tex  1_introduction.tex  2_related_work.tex
│   ├── 3_method.tex    4_experiments.tex   5_conclusion.tex
│   └── A_appendix.tex
└── figures/              # copied from the project's figures/
```

Section files follow the plan (5–8 sections, e.g. `4_theory.tex … 7_conclusion.tex`).

## Workflow

### Step 0: Back up and clean

If `paper/` exists, copy it to `paper-backup-<timestamp>/` first. When the section structure changes, delete section files `main.tex` no longer `\input`s.

### Step 1: Initialize

Create `paper/`, copy the venue template (it already loads amsmath, hyperref, cleveref after hyperref, booktabs, theorem environments with the `\crefname{assumption}` fix, and an anonymous author block), and create the section files the plan lists. Author block in anonymous mode: `\author{Anonymous Authors}`. Never generate author names, emails or affiliations.

### Step 2: math_commands.tex

Start from `templates/math_commands.tex` (`\R`, `\E`, `\argmin`, `\argmax`, …) and add the paper's own notation.

### Step 3: Write each section

For each section in order: read its plan entry (claims, evidence, citations), pull content and numbers from `NARRATIVE_REPORT.md`, write complete compilable LaTeX (no "TBD" or "see supplementary" placeholders), insert figures/tables from `figures/latex_includes.tex`, and cite with the venue's commands. Re-read the plan's one-sentence contribution before the front matter: the Abstract and Introduction must make it obvious before the method.

#### Confident prose, honest limits

This contract applies to every drafting and revision step (`/paper-writing` and `/auto-paper-improvement-loop` rely on it):

1. **Calibrate, then state directly.** Match each claim to its evidence's actual scope and modality and state that claim plainly. Assumptions and statistical qualifications that make it true stay attached to it; stacked hedges and throat-clearing do not. An unsupported claim is narrowed to what the evidence supports or cut — never softened with a synonym.
2. **One Limitations section.** Generic caveats ("further research is needed", "may not generalize") live there only. State a limitation where it changes how a result is read (e.g. name the hardware for a latency claim).
3. **Instructions are not content.** "Do not mention X" means omit X, not "we do not address X". Never expose drafting instructions, reviewer feedback or revision history in the manuscript. Replace self-defence ("we do not claim…") with a positive statement of what the paper establishes, keeping any real boundary it carried.
4. **Tone edits never change facts** — negation, modality, scope, assumptions, comparison direction, aggregation, numbers, formulas or citations.
5. **One causal spine:** gap → question → insight → method → evidence → implication. The method should follow from the insight; each major experiment tests a consequence of it; the conclusion states exactly what the evidence establishes.
6. **A launch, not a progress report.** Organize around the strongest genuine advantage (new capability, mechanism, wider applicability, lower cost, better tradeoff). If the results cannot carry the original story, rebuild the story around the strongest evidence.
7. **Pick the contest the paper wins** — frame comparisons around the task, dimension or constraint the method is for, and say which contest it wins. Tables stay complete. Explain unfavorable numbers as a goal difference or deliberate tradeoff only where the evidence supports that; otherwise state them neutrally, narrow the claim and keep material ones in Limitations. Never invent a tradeoff or turn a local observation into a verdict on the method.
8. **Every experiment has a job:** show the method works, show the gain comes from the key mechanism, show value in the target setting, or rule out the likeliest alternative explanation. Otherwise cut, shorten, move to the appendix or redesign it. Order results by argument, not by when they ran, and put each control/ablation next to the claim it tests.

#### Section guidelines

- **Abstract** — what, why hard, how, evidence, strongest result (`writing-principles.md`); self-contained; opens with the specific contribution, not field background; one concrete number; 150–250 words (check the venue); no citations or undefined acronyms; no `\begin{abstract}` (it is in `main.tex`).
- **Introduction** — 1–1.5 pages: hook, gap ("However, …"), approach overview, 2–4 specific falsifiable contributions, the strongest result previewed early, the hero figure if space allows, a short roadmap. The method should start by page 2–3.
- **Related Work** — at least one full page (3–4 synthesizing paragraphs) organized by method family, assumption class or question with `\paragraph{…}`; each paragraph ends with how this paper differs. No paper-by-paper lists.
- **Method / Preliminaries** — notation early (`math_commands.tex`), `definition`/`theorem` environments, algorithm pseudocode where useful; theory papers put proof sketches in the body, full proofs in the appendix, and a table of prior bounds vs. ours. 1.5–2 pages.
- **Experiments** — setup (datasets, baselines, metrics, implementation), main result first, then ablations/analysis; every Introduction claim has evidence here and each experiment says what the reader should notice. 2.5–3 pages.
- **Conclusion** — contributions rephrased (not copied), Limitations in the venue's required format (material constraints on interpreting the results), 1–2 concrete future directions, ethics/reproducibility statements if the venue requires them. 0.5 page; no new self-negation in the last paragraph.
- **Appendix** — full proofs, extra experiments and ablations, implementation details and hyperparameters, extra visualizations.

### Step 3.5: Theory consistency pass (theory papers)

Applies when the plan labels the paper theory/analysis or the draft has ≥ 5 `theorem`/`lemma`/`proposition`/`corollary` environments.

- **Full proofs:** look for a standalone proof source (`*proof*`, `*appendix*`, `*full*`, `*supplement*`). If one exists, ask `Inline full proofs from {file}? [Y/n]` (default Y). On yes, import the statements and proofs into the appendix, preserving labels and structure, with the main-body statement as canonical. Never leave "see supplementary proof document" or "proof omitted" placeholders when a full proof exists, and never reference a proof document that does not exist.
- **Restatement audit:** compare every appendix restatement with its main-body version — hypotheses, case splits, quantifiers, domains, notation, defined terms (e.g. `stationary` vs `terminal`), not the proof bodies. Fix mismatches or add an explicit notation bridge before Step 4.

### Step 4: Bibliography

`references.bib` contains exactly the cited entries, each real and verified:

1. Collect every key from `\cite…{}` commands in `main.tex` and the section files.
2. Reuse entries from existing project `.bib` files.
3. For a missing key with **DBLP_BIBTEX = true**, fetch publisher metadata — never write BibTeX from memory:
   - find the paper's DOI or arXiv id (the plan/narrative, `LiteratureSearch` when available, `WebSearch`);
   - **DBLP** (best venue/pages data): `curl -s "https://dblp.org/search/publ/api?q=TITLE+AUTHOR&format=json&h=3"`, then `curl -s "https://dblp.org/rec/<key>.bib"`;
   - **DOI** (CrossRef or DataCite; arXiv DOI = `10.48550/arXiv.<id>`): `curl -sLH "Accept: application/x-bibtex" "https://doi.org/<doi>"`;
   - if neither yields a record (DBLP sometimes answers automated clients with a bot-check page — that counts as no record), keep the entry only with a `% [VERIFY]` comment.
4. Prefer the published version over the arXiv preprint; every entry has author, title, year and venue; keys follow `{firstauthor}{year}{keyword}` (e.g. `ho2020denoising`); one key per paper.
5. Run the hygiene check and act on every finding:

   ```bash
   python3 "${ARIS_CACHE_DIR:-.}/skills/paper-write/scripts/check_bib.py" paper/
   ```

   `MISSING` → add the entry; `DEAD` → delete it (an entry is dead when no `\cite` in `paper/` uses it); `DUPLICATE` → keep one key; `INCOMPLETE` → fill from the fetched record; `MISMATCH` → correct year/author from the matched record; `VERIFY` → re-fetch or keep with `% [VERIFY]`. Never invent metadata to silence a finding. Use `--offline` when lookups are unavailable. For stricter fallback rules see `../shared-references/citation-discipline.md`.

Other skills (`/auto-review-loop`, `/paper-plan`) defer to this chain for new citations.

### Step 5: Scientific writing quality pass

Five passes after drafting (after Sainani, *Writing in the Sciences*):

1. **Clutter** — "due to the fact that" → because, "in order to" → to, "a number of" → several, "it is worth/important to note that" → delete, "have an effect on" → affect, "give rise to" → cause; remove redundancies ("completely eliminate"); remove AI-isms (delve, pivotal, landscape, tapestry, underscore, noteworthy, intriguingly).
2. **Active voice and verbs** — find the actor ("was observed" → "we observed") and revive nominalizations ("made an investigation" → "investigated"). Passive is fine for established facts, methods where the agent is irrelevant, or venue style.
3. **Sentence architecture** — split sentences over 40 words; keep subject and verb close; old information first, the key point last; one job per paragraph; no runs of sentences opening with "This"/"We"; each paragraph's first sentence connects to the previous. Vary paragraph shape — if every paragraph runs problem → method → benefit → summary, break the mold.
4. **Keyword consistency (banana rule)** — a term defined in the Method keeps the same name in Results, tables and captions; flag every synonym swap; define each acronym at first use and drop convenience acronyms.
5. **Numbers and citations** — N in the Abstract matches Table 1; percentages match raw numbers; consistent significant figures; figures agree with tables; statistics cited via secondary sources get the primary source.

### Step 6: Reviewer check

```
LlmReview:
  prompt: |
    Review this [VENUE] paper draft (main body, excluding appendix).
    1. Does each Introduction claim have supporting evidence?
    2. Is the writing clear, concise, free of AI-isms?
    3. Logical gaps or unclear explanations?
    4. Does it fit [MAX_PAGES] pages (to the end of the Conclusion)?
    5. Is Related Work at least one page and synthesizing?
    6. Theory papers: are the proof sketches adequate?
    7. Are figures/tables clearly described and referenced?
    8. Would a skim reader get the contribution from the title, abstract,
       introduction and Figure 1?
    Judge claim calibration in both directions: recommend narrowing only where
    scope or modality exceeds the evidence; do not ask for extra hedges around a
    supported result. Flag stacked hedges, self-defence ("we do not claim"),
    instruction confessions ("we do not address X") and generic caveats outside
    Limitations as defects. Tone fixes must never change facts, negation,
    modality, scope, comparison direction or numbers.
    For each issue give severity (CRITICAL/MAJOR/MINOR), location and fix.
    [full draft text, or the paths of main.tex and the section files]
```

Apply CRITICAL and MAJOR fixes; list MINOR ones for the user.

### Step 7: Reverse outline test

Read the first sentence of every paragraph in order: together they should tell the story, cover every claim in the claims-evidence matrix, and tie every experiment/figure to a stated claim. Rewrite paragraphs whose topic sentence does not advance it.

### Step 8: Final checks

- [ ] Every `\ref` has a `\label`; every citation key is in `references.bib`; numbering is right
- [ ] No author information in anonymous mode
- [ ] Main body within MAX_PAGES (counting per the venue table)
- [ ] No TODO/FIXME/XXX; every `[VERIFY]` resolved or reported; `DATA_NEEDED` markers only for `GAP_REPORT.md` slots
- [ ] Abstract self-contained; title specific; Related Work ≥ 1 page
- [ ] `check_bib.py` reports no `MISSING`, `DEAD`, `DUPLICATE` or `MISMATCH`
- [ ] Every `.tex` in `sections/` is `\input` by `main.tex`, with consistent numbering
- [ ] Venue-required sections/checklists present (`venue-checklists.md`)
- [ ] A skim reader recovers the main claim from title, abstract, introduction and Figure 1/captions
- [ ] The source compiles (`/paper-compile`), modulo missing figures

## Acknowledgements

Methodology from [Research-Paper-Writing-Skills](https://github.com/Master-cai/Research-Paper-Writing-Skills); citation verification from [claude-scholar](https://github.com/Galaxy-Dawn/claude-scholar) and [Imbad0202/academic-research-skills](https://github.com/Imbad0202/academic-research-skills); writing overlay adapted from Orchestra Research's paper-writing guidance.
