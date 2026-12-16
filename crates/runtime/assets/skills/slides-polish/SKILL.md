---
name: slides-polish
description: "Per-page Reviewer pass + targeted PPTX/Beamer layout fixes for a talk deck (fonts, overflow, italic leaks, drift vs a reference). Use for \"polish slides\", \"slides 排版不对\", \"PPTX 字体太小\", \"per-page review\"."
argument-hint: "[slides-dir-or-pptx] — reference: <ref-pdf> [— style: generic | why-rf | neurips | icml | iclr | cvpr] [— effort: lite | balanced | max | beast] [— interactive]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent
---

# Slides Polish: Per-Page Review + Targeted Layout Fixes

Polish an existing deck — PPTX and/or Beamer (`.tex` + `.pdf`) — by reviewing
each page against a reference visual and applying surgical layout fixes until
every slide reads at the reference's visual weight.

Polish: **$ARGUMENTS**

## Scope and invariants

Layout and typography only. These hold at every effort level:

1. **No content edits** — no new or changed claims, numbers, citations, URLs,
   names, affiliations, results, equations or figure content, and no
   paraphrasing. If a Reviewer fix would change content, stop and report it.
2. **No slide addition, removal or reordering** unless the user passes an
   explicit flag (`— add-slide-K-after-J`, `— drop-slide-K`).
3. **Original is never overwritten.** Snapshot to `<stem>_pre_polish.<ext>`;
   edit `<stem>_polished.<ext>` (then `_polished_v2`, …).
4. **Speaker notes stay byte-identical** to the snapshot (checked in Phase 4).
5. **A reference is required.** No reference PDF → ask; a style preset is not a
   substitute.
6. **Fresh Reviewer per call** (`LlmReview`, never seeded with earlier fix lists;
   `../shared-references/reviewer-independence.md`).
7. **Anonymity fails closed.** Reject any fix that fills a placeholder with a
   real title, count or URL and surface it for human review
   (`../shared-references/experiment-integrity.md`).

Content changes belong to `/paper-slides` Phases 1–2. A redesign (template,
colours, aspect ratio) means rebuilding, not polishing. Under 5 slides, hand-edit.

## Constants

- **REFERENCE_VISUAL** — the PDF to align with. For a PPTX, the Beamer compile of the same talk is ideal.
- **STYLE_PRESET = `generic`** — influences colours and element library; the reference PDF is the visual ground truth.
- **PPTX_SCALE_HINT = `1.6×`** — Beamer pt → PPTX pt starting point at 13.33"×7.5" (range 1.5–1.8×); always validated visually.
- **INTERACTIVE = false** — `— interactive` pauses before each fix.

## Prerequisites (checked in Phase 0, not auto-installed)

- `python-pptx`; `pdftoppm -r 150 -png <pdf> <stem>` (or `mutool draw`) so you can visually inspect rendered pixels via `ReadMediaFile` / `read_pdf_pages`. Missing renderer → ask the user to install; do not polish from text alone.
- PPTX → PDF: `/paper-slides`' `render_deck.py`, or `soffice --headless --convert-to pdf`; otherwise ask the user to export.
- Beamer side: `xelatex`/`pdflatex` + `latexmk`; fixes may need `microtype`, `array`, `tcolorbox`, `ctex`/`xeCJK`, `tikz`.
- `LlmReview` (text-only independent reviewer: audits `INSPECT_<stem>.json`, `slides.json`/`.tex`, and your structured visual inspection notes; binary `.png`/`.pdf`/`.pptx` files are inspected visually by the Executor first). If `LlmReview` is unavailable, stop with `REVIEW_UNAVAILABLE`; this skill is review-driven.

## Builder decks (from `/paper-slides`)

If `slides.json` sits beside the PPTX, the deck came from the deterministic
builder. Run the same review loop, but apply each fix to a working copy
`slides/slides_polished.json` (layout, variant, `crop`, emphasis, theme — never
text; a slide that only fits when split needs the user's `— add-slide` flag),
rebuild with `deck_builder.py slides/slides_polished.json -o
slides/presentation_polished.pptx`, and re-render with `render_deck.py`. Skip
python-pptx shape edits and the font-scaling table — the builder already enforces
font floors, fit and figure aspect.

## State

```
<deck-dir>/<stem>.pptx, <stem>_pre_polish.pptx, <stem>_polished.pptx, <stem>_polished.pdf
.aris/slides-polish/<deck-stem>/
├── POLISH_STATE.json        # phase, per-slide status, version pointer (resume if in_progress < 24 h)
├── INSPECT_<stem>.json      # shape inventory
├── TRIAGE.md                # per-slide PASS / NEEDS-WORK / BLOCKER
├── POLISH_CHANGELOG.md      # one line per fix
└── traces/slide_KK.json     # prompt, response, applied diff, post-fix status
```

Traces follow `../shared-references/review-tracing.md`; the triage call is traced too.

## Workflow

### Phase 0: Inventory, inspect, triage

1. Locate inputs and check prerequisites; confirm the reference has at least as
   many pages as the deck (mismatch → ask).
2. Snapshot the original. Render deck → PDF → PNG per page (and the reference).
3. Inspect: write `INSPECT_<stem>.json` with `inspect_pptx.py` (create it in the
   state dir from the contract below if absent).
4. Inspect the rendered page PNGs yourself (`ReadMediaFile` / `read_pdf_pages`), save objective per-slide visual observations to `<state-dir>/VISUAL_NOTES.md`, then triage with one fresh `LlmReview` call over the text artifacts (`INSPECT_<stem>.json`, `slides.json`/`.tex`, and `VISUAL_NOTES.md`):

```
LlmReview:
  prompt: |
    Triage. Using <state-dir>/INSPECT_<stem>.json, source <slides.json or .tex>,
    and <state-dir>/VISUAL_NOTES.md (Executor's visual notes comparing rendered
    deck PNGs against the reference), give one line for each of N slides:
      Slide K | PASS | NEEDS-WORK | BLOCKER — <one-sentence reason>
    Look for: visual-weight mismatch, text-frame overflow, page-number overlap,
    awkward title wraps, italic leaks, CJK tofu boxes, callout colour discipline,
    anonymity leaks. Do not rewrite content, do not propose scaling for slides
    that read fine, ignore speaker notes.
    End with: "K BLOCKERS, K NEEDS-WORK, K PASS."
```

Save to `TRIAGE.md` and show it before deep work.

#### Inspector contract

```
python3 inspect_pptx.py --pptx <input.pptx> --out <state-dir>/INSPECT_<stem>.json
# exit 0 ok, 2 python-pptx missing, 3 parse failure
```

Recurse into groups; include table cells and placeholders; geometry in inches
(`EMU_PER_INCH = 914400`, 4 decimals); colours as 6-char uppercase hex;
`notes_text_hash = sha256(notes_text)`. Per slide: `index`, `page_number_text`,
`has_notes`, `notes_text_hash`, `shapes[]`; per shape: `id`, `name`,
`shape_path` (group ids → leaf), `parent_group_ids`, `type`
(`TEXT_FRAME|PICTURE|AUTO_SHAPE|GROUP|TABLE|CONNECTOR|PLACEHOLDER`),
`placeholder_type`, `table_cell {row,col}`, `text`, `runs[] {text, font_pt, bold,
italic, color_rgb}`, `bbox_in {left,top,width,height}`, `fill_rgb`, `line_rgb`,
`image_size_px`. Top level: `slide_count`, `slide_size_in`, `slides[]`.

### Phase 1: Per-page review + fix loop

For each `NEEDS-WORK`/`BLOCKER` slide (every slide at `max`), one fresh call;
apply the fix (subject to `INTERACTIVE`), save, move on. Per-page calls converge
in 1–2 rounds where one batch review does not.

```
LlmReview:
  prompt: |
    SLIDE K review. Audit slide K against the reference style.
    Text artifacts: inventory <INSPECT slide K>, source <slides.json or main.tex>,
    and Executor's visual comparison notes for page K vs reference page K.
    Title: "<title>". Style anchor: <preset>.
    Give: 1) PASS / NEEDS-WORK / BROKEN; 2) what works (1-2); 3) what drifts
    vs the reference (1-3); 4) concrete python-pptx (or .tex / slides.json) fixes
    with before/after, identifying shapes by unique text substring, not index.
    If a fix would change content (claims, numbers, placeholder text), report it
    instead of proposing it.
    End: VERDICT: PASS | NEEDS-WORK | BROKEN. Under 500 words.
```

Apply each fix to the `_polished` copy: locate the shape by
`text_frame.text` substring and **require a unique match** (no match or several
→ abort that edit and ask for a disambiguator: kind, bbox or longer needle);
recurse into groups; edit size/position/colour/italic/spacing; save atomically
(tmp + rename); append `Slide K | <change> | <reason>` to the changelog. Every 3
slides save `<stem>_polished_checkpoint_KK.pptx`.

### Phase 2: Beamer-side polish (if Beamer source present)

Same loop on a `main_polished.tex` copy, recompiled with `xelatex` and
re-rendered. Known fixes:

- **Frame title rule**: put `\hrule height 0.55pt` inside the title
  `beamercolorbox` after the text; a bare `\rule{}` outside renders top-right.
- **Section label**: `\newcommand{\sectionlabel}[1]{{\sffamily\fontsize{8}{10}\selectfont\textcolor{<accent>}{\textls[200]{\MakeUppercase{#1}}}}}` (needs `microtype`). Never put `\textcolor` inside it — `\MakeUppercase` breaks the colour name.
- **Narrow card columns**: `>{\raggedright\arraybackslash}p{Xcm}` (needs `array`) to avoid rivers and hyphenation.
- **Banner**: a real `tcolorbox`, not coloured centred text.
- **Em-dash**: `\textemdash{}` or `\,---\,` instead of a bare `—`.
- **CJK + math**: `\usepackage[fontset=fandol]{ctex}` or explicit EA fonts.
- **TikZ in a column overflows** (`Overfull \hbox`): fixed widths exceed ~7.6 cm; wrap in `\resizebox{\linewidth}{!}{...}` or `\adjustbox{max width=\linewidth}{...}` (`\linewidth`, not `\textwidth`).
- **Full-width TikZ**: `\resizebox{0.90\textwidth}{!}{}` — 0.95 clips at frame borders.
- **Labels for nested tikzpictures**: put the label inside the inner picture with a named anchor (`\node[below=4pt of <node>, font=\scriptsize]{...}`), not at guessed outer coordinates.
- **`\large` in `p{}` cells** (`Overfull \vbox`): drop to `\normalsize`/`\small`.

### Phase 3: PPTX-side polish

Scale fonts first, then fix frames — bumping fonts without resizing frames
creates overflow.

**3a. Font scaling** (starting points from Beamer sizes):

| Beamer pt | PPTX pt | Role |
|---|---|---|
| 8–8.5 | 14–18 small caps | section labels |
| 10 italic | 14 italic | grey cues |
| 11 | 22–24 | body |
| 12 | 16 (cap) | page number |
| 14 | 22–24 | sub-headers |
| 16 | 24–28 | callout body |
| 17–22 | 28–36 | hero numbers |
| 22 | 40–44 | frame title |
| 28 | 36–44 | hero text |
| 42 | 80–100 plain black | cover wordmark |

Page numbers never exceed 16 pt. Re-triage after scaling; some slides need
1.5×, some 1.8×.

**3b. Frame fixes.** Two recurring failures after a bump: a title glyph taller
than its frame bleeds into the subtitle (raise the frame height and move the next
element down); a bullet wraps with its last noun alone (widen the frame, narrow
the neighbouring column).

**3c. PPTX pitfalls.**

- Resize images with `height = width × (img_h_px / img_w_px)`.
- A banner is a separate filled rectangle behind the text frame.
- No curved-arrow primitive: approximate with two straight connectors or an `add_freeform` Bezier, and log the approximation.
- Italic leaking across runs: scope italic to one run.
- CJK text needs an East-Asian font hint (`<a:ea typeface="Microsoft YaHei"/>` on Windows, `PingFang SC` on macOS) or it renders as tofu.
- Bare `—` collapses spacing: use `" — "`.
- Keep labels inside the slide (`left > 0.4in`, `top > 0.4in`); PPTX clips silently.
- Placeholders for under-review work stay generic ("Withheld for anonymous review", "[anonymized]").

### Phase 4: Verify and re-triage

1. Re-render deck → PDF → PNG and rerun the triage prompt. Goal: 0 BLOCKER,
   ≤ 2 NEEDS-WORK; otherwise loop Phase 1 for those slides.
2. Every slide's notes match `_pre_polish` by `notes_text_hash`.
3. Scan the final deck for names, URLs or counts absent from the original; if
   found, fail closed and report.
4. Emit `<stem>_polished.pptx` (+ `.pdf`) and the changelog
   (`Slide  2 hook | body L=0.45 W=8.30; cards 28→19pt | wrap fix`), each line
   reversible via its checkpoint.

## Style presets

- **`generic`**: black plus one accent (`#2563EB`); no callout fills beyond one neutral background where it carries meaning.
- **`why-rf`** (academic-minimalist): frame title 40–44 pt sans bold with a 0.55 pt full-width accent rule; body 22–26 pt; card title 20–26 pt bold; section label 16–18 pt small caps, wide tracking, accent colour; grey italic cue 12–14 pt; page number 14–16 pt grey bottom-right; cover title plain black 80–100 pt. Palette, used sparingly: accent `#2E75B6`, dark accent `#1F4E79`, light callout `#DEEBF7`, disclosure yellow `#FFF4CC`, safety red `#C00000` (disclaimers only), grey `#808080`, text `#1F1F1F`. Elements: `chorebox` (white, thin top rule, label + title + body), `eqbox` (light full-width banner for a load-bearing assumption/conclusion), `yellowstrip` (honest disclosures), `redbox` (safety only), `banner`. Fewer boxes than a "designerly" template; cosmetic cards become bullets.
- **`neurips` / `icml` / `iclr` / `cvpr`**: `/paper-slides` theme colours; same rules.

## Effort

See `../shared-references/effort-contract.md`.

| `effort` | Behaviour |
|---|---|
| `lite` | Triage + BLOCKER fixes only (~30% cost) |
| `balanced` (default) | Triage + per-page review of NEEDS-WORK and BLOCKER slides |
| `max` | Per-page review of every slide (~2.5×) |
| `beast` | `max` + a second round after re-triage for remaining minor wraps (~5×) |
