---
name: paper-poster-html
description: "Build a conference poster as one HTML/CSS file with measured layout gates, real paper figures, two-hue tokens and a print-ready PDF. Use for \"做海报\", \"学术海报\", \"poster\", \"conference poster\"."
argument-hint: "[paper-dir-or-pdf] [— venue: ICLR, canvas: 185x90cm landscape, venue-colors: true]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, AskUserQuestion, ReadMediaFile, LlmReview
---

# Paper Poster (HTML): Measurement-Gated Posters

Build a poster from: **$ARGUMENTS**

One HTML file styled for the exact print canvas (`@page { size: W H }`), rendered
to PDF by print-emulated Chromium. **Iterate by measuring, not eyeballing** — the
screen preview lies; only print emulation at the right viewport is true. The gate
machinery is vendored from [posterly](https://github.com/Chenruishuo/posterly)
(MIT, © 2026 Ruishuo Chen; see `NOTICE.md`, `LICENSES/posterly-MIT.md`).

The failure this prevents: a poster with 30+ colours, no real paper figures, a
screen-pixel canvas and tiny formulas in oversized boxes, then made worse by a
dozen review rounds that each added a badge or bespoke SVG. So: hard gates run
before any aesthetic opinion; visual fixes come from a closed vocabulary;
two-hue discipline is a machine check; figures are the paper's own, with
provenance.

```
paper → content plan + claim→evidence audit (LlmReview)
      → figures + FIGURE_MANIFEST.json
      → template scaffold → fill → run_gates.py (preflight → style → asset → measure → polish)   ← loop here
      → your visual review (≤ 3 issues × ≤ 3 rounds, fix vocabulary only)
      → final LlmReview on the finished artifacts → verify-final → poster_preview.pdf
```

## Constants

- **SCRIPTS** = `$CACHE_ROOT/skills/paper-poster-html/scripts`,
  **TEMPLATES** = `$CACHE_ROOT/skills/paper-poster-html/templates`, where
  `CACHE_ROOT="${ARIS_CACHE_DIR:-$(ls -dt "$HOME/.config/SomniQ/cache"/*/ 2>/dev/null | head -n 1 | sed 's:/$::')}"`.
  If `$SCRIPTS/run_gates.py` is missing the bundle did not extract: stop and say so
  — the gates are the skill; never improvise replacements.
- **CANVAS** — the venue's official spec, looked up live in Phase 0 (e.g. ICLR 2026
  main 185×90 cm landscape; ICML/NeurIPS often 60×36 in landscape; workshops often
  61×91 cm portrait — specs change yearly).
- **PALETTE** — `templates/tokens/generic.json` (slate-blue `#2D5F8B` accent + gold
  `#C9A24A` + neutrals) for every venue; venue packs only with
  `— venue-colors: true`. Purple accents (hue 250–285) need `— allow-purple: true`.
- **AUTO_PROCEED = false** — wait at each 🚦 checkpoint.
- **OUTPUT_DIR** = `poster_html/`.

## Phase 0 — Resume, dependencies, venue spec

1. Resume from `poster_html/POSTER_STATE.json` if `in_progress` and < 24 h old.
2. Dependencies:

   ```bash
   CACHE_ROOT="${ARIS_CACHE_DIR:-$(ls -dt "$HOME/.config/SomniQ/cache"/*/ 2>/dev/null | head -n 1 | sed 's:/$::')}"
   SCRIPTS="$CACHE_ROOT/skills/paper-poster-html/scripts"
   ls "$SCRIPTS/run_gates.py" || echo "poster scripts missing: reinstall/restart SomniQ"
   python -c "import playwright, fitz, PIL" 2>/dev/null || python -m pip install playwright pymupdf pillow
   ```

   The gates drive Chromium through the Playwright Python package. They use an
   installed **Edge or Chrome** (tried after Playwright's own browser), or
   `POSTER_BROWSER=<path to msedge/chrome executable>`; `python -m playwright
   install chromium` downloads ~150 MB, so ask first. With no Playwright at all,
   produce the plan and scaffold, label everything **"not print verified"**, and do
   not present a final PDF (a draft PDF can still come from the browser directly:
   `"<msedge|chrome>" --headless --disable-gpu --no-pdf-header-footer
   --print-to-pdf="<abs>/poster_html/poster_draft.pdf" "file:///<abs>/poster_html/poster.html"`).
   `verify-final` uses `pdfinfo` or, if absent, PyMuPDF; PNG review renders use
   `pdftoppm` or PyMuPDF.
3. **MathJax**: the templates load `tex-svg.js` from jsDelivr. If the poster has no
   math, delete the two MathJax `<script>` tags. Otherwise the CDN is fine for
   drafts; for the final poster, with the user's OK download it once to
   `poster_html/assets/mathjax/tex-svg.js` and point the `src` there. The measure
   gate fails on unrendered math either way.
4. **Venue spec** (live): search and fetch the venue's poster instructions —
   dimensions, orientation, font floor, logo policy, anonymity, file format. Save
   `{spec, source_url, retrieved}` in `POSTER_STATE.json`; never reuse a cached
   spec silently.

🚦 Show the spec table (canvas, orientation, source URL) and proposed template. Wait.

## Phase 0.5 — Design decisions (one AskUserQuestion, ≤ 4 questions)

Template (see `templates/README.md`); palette (generic / venue pack / custom within
the constraints); logos and venue mark (paths or "none" — never fabricate; respect
the logo policy); QR target (paper / code / project page / none — generate offline
with `python -c "import qrcode; qrcode.make('<url>').save('poster_html/assets/qr/qr.png')"`
or `qrencode`, never a remote QR service). Store as `design_decisions` in
`POSTER_STATE.json` and re-read before any later "improvement".

## Phase 1 — Content plan and claim audit

1. Read the paper (`.tex` preferred, else PDF): title/authors/affiliations, the 3–5
   headline numbers, the core method (equations verbatim), main results and what
   each table/figure shows, takeaways. Write `poster_html/POSTER_CONTENT_PLAN.md`:
   what goes in which column, with a word budget per card.
   - Density (excluding table cells, captions, author line, footer): standard
     **550–850 words**; dense theory+empirical **750–1050**, only with ≥ 2 compact
     components (`eqn-anatomy`, `flow-strip`, `derived-col`, `claim-pills`,
     `keybox--4`). Under 500 on a 4-column landscape reads sparse (unless
     hero/visual-first); over 1100 needs the user's request. Bullets ≤ 8 words.
   - Prefer structure to prose: where the paper has an objective, algorithm,
     theorem mechanism or baseline comparison, use at least two of: loss stack,
     term-by-term equation anatomy, method-flow strip in paper variables, derived-Δ
     column, 4-up keybox, claim/evidence pills. Do not invent an algorithm — with
     only an objective, call it "objective flow" or "loss anatomy".
2. Claim audit — a fresh call with paths only, no summaries:

   ```
   LlmReview:
     prompt: |
       Read poster_html/POSTER_CONTENT_PLAN.md and the paper source at <paths>.
       Produce a claim→evidence table:
       | claim on poster | paper file:line | paper says (verbatim) | match |
       with match ∈ {OK, NUMERIC-MISMATCH, OVERCLAIM, MISSING-PRECONDITION,
       NOT-IN-PAPER, SCOPE-NARROWED}.
   ```

   Save to `poster_html/CLAIM_EVIDENCE.md`. Fix every non-OK row or record it as a
   user-acknowledged trade-off.

🚦 Show the plan and audit summary. Wait.

## Phase 2 — Real paper figures

Source order: (1) the paper's `figures/` (vector PDF/SVG → SVG via
`inkscape`/`pdf2svg` if available, else rasterise at ≥ 2× rendered size); (2) a
PDF-only paper: `python "$SCRIPTS/extract_pdf_figures.py" paper.pdf --out
poster_html/assets/paper_figures contact-sheet`, then `auto` for candidate regions,
🚦 the user confirms crops, then `crop --page P --bbox x0,y0,x1,y1 --name ID
--manifest poster_html/FIGURE_MANIFEST.json` with `--dpi 300`–`450` before the
subcommand (bbox in PDF points); (3) user-supplied bboxes.

Then `python "$SCRIPTS/preprocess_figures.py" <imgs> --autocrop --manifest
poster_html/FIGURE_MANIFEST.json`. `crop` upserts the manifest; add entries by hand
for figures taken from the source tree:

```json
{"schema_version": 1, "source_pdf": {"path": "...", "sha256": "..."},
 "figures": [{"asset_id": "fig_method", "file": "assets/paper_figures/fig_method.png",
   "from_paper": true, "page": 3, "bbox": [72.0, 100.0, 520.0, 380.0], "dpi": 350,
   "sha256": "...", "natural_px": [2178, 1362], "caption_hint": "Figure 2: ..."}]}
```

Embed as `<img src="assets/paper_figures/x.png" data-source="paper" data-asset-id="x">`.

- **At least 2 paper-derived visuals**, or the asset gate fails. Theory-only papers
  may waive the total-area rule (`--waive-total-area`) at a 🚦 checkpoint, never
  silently. No decorative SVG "figures" as substitutes.
- **Area bands** (fraction of body): total 14–22 % (warn < 12 / > 24, fail < 10 /
  > 28); one figure 4–8 % (warn > 10, fail > 13); `figure--duo` 8–12 %; hero
  templates pass `--hero` (centrepiece 30–40 %). Figures that share axes or tell a
  before→after story go in one `figure--duo` card.

## Phase 3 — Scaffold and tokens

Copy `$TEMPLATES/<chosen>.html` to `poster_html/poster.html`; retarget the canvas
(`@page` and `.poster` width/height — same values, two edits); write the chosen
token pack into the `:root` block between `/* ===== DESIGN TOKENS ===== */` and
`/* ===== END DESIGN TOKENS ===== */`; fill content per the plan; embed the manifest
figures. `templates/README.md` covers token application and retargeting;
`templates/COMPONENTS.md` is the component catalogue. `preflight` and `style` must
pass before layout iteration; a fresh scaffold is expected to fail `measure`.

## Phase 4 — Layout gate loop

After every layout change:

```bash
python "$SCRIPTS/run_gates.py" poster_html/poster.html \
  --tokens "$TEMPLATES/tokens/<pack>.json" --manifest poster_html/FIGURE_MANIFEST.json \
  --report poster_html/GATE_REPORT.json
```

Targets: column-bottom spread **< 5 px** (aim < 3); footer gap 30–50 px;
inter-card gap 12–50 px; canvas fill 95–101 %; poster box aligned to the page
within ±2 px. Fix guidance is in the gate output and `COMPONENTS.md`. Do not move
on while a hard gate fails, and never show a reviewer an unmeasured poster.
Balance a short column with more content **from the paper**, not whitespace,
`space-between` or stretched cards.

## Phase 5 — Your visual review

```bash
python "$SCRIPTS/render_preview.py" poster_html/poster.html     # poster_preview.pdf + .png
python -c "import fitz; d=fitz.open('poster_html/poster_preview.pdf'); d[0].get_pixmap(dpi=100).save('poster_html/review_full.png')"
```

Open the full render and 2–4 higher-resolution crops (header, one column,
equations) with `ReadMediaFile`. Score 1–10 on Design 0.35 · Craft 0.30 ·
Functionality 0.20 · Originality 0.15: `SCORE = min(round(1 + 9 × COMPOSITE),
lowest cap)`. Caps: < 2 real paper figures → ≤ 3; fabricated visual claim → ≤ 3;
broken canvas, clipped content or unreadable math → ≤ 4; ≥ 4 visible hue families
or a gradient-heavy header → ≤ 4; large blank cards or columns → ≤ 5. Look for:
would it hang beside a professionally designed poster rather than a patched
dashboard; single-accent discipline; real figures readable and central; print
hierarchy (title → headline stats → figures → detail); column fill; equation
prominence; serif body / sans display; no gradient kitsch; consistent components;
a 60-second narrative.

```
SCORE: N/10   COMPOSITE: 0.xx (four axis scores)   CAPS_TRIGGERED: ...
TOP_ISSUES (max 3), each with ALLOWED_FIX_TYPE: token | component | rebalance | asset | template/canvas
PATCH_LOOP_RISK: low | medium | high
```

Fix → rerun Phase 4 → rescore; ≤ 3 issues per round, ≤ 3 rounds. Score ≥ 9 →
Phase 6. Still < 9 after round 3: stop patching and go back to template, canvas or
content choice (Phase 3), or ask the user. There is no round 4.

**Fix vocabulary (closed).** Allowed: (a) change a `:root` token value; (b) swap,
remove or add a whole component from `COMPONENTS.md`; (c) rebalance content —
move a card, trim or grow text from the paper, resize a figure within its band;
(d) change template or canvas; (e) global edits to an existing component's CSS
that reference only tokens; (f) predefined variants (`.eqn--large`,
`.card--compact`, `.figure--wide`, `.nowrap`, …); (g) asset fixes (re-crop, a
clearer figure from the same paper, re-preprocess). Forbidden: inline styles, new
hex values, bespoke decorative SVG, per-element font-size overrides. A new
component is never born inside this loop — 🚦 checkpoint, add it to
`COMPONENTS.md`, restart from Phase 3.

## Phase 6 — Final independent review

Only after all hard gates pass, polish warnings are zero or waived, and the score
is ≥ 9. Visually inspect `poster_html/poster_preview.png` / `poster_preview.pdf`
yourself (`ReadMediaFile` / `read_pdf_pages`) in Phase 5, then run a fresh
text-only `LlmReview` over the source and gate artifacts (paths only, no executor framing):

```
LlmReview:
  prompt: |
    Review this finished conference poster from its HTML source, paper source,
    and verification logs (`LlmReview` is text-only; visual layout metrics come
    from GATE_REPORT.json). Files: poster_html/poster.html, the paper source at
    <paths>, poster_html/GATE_REPORT.json, poster_html/CLAIM_EVIDENCE.md.
    Check: 1) fidelity and overclaims on the FINAL text; 2) residue (\ref{, TODO,
    raw < in math, missing images, remote URLs); 3) hierarchy & readability in
    poster.html and GATE_REPORT.json (headline numbers prominent, font sizes
    readable at poster distance); 4) coherence of the gate log.
    Recommend fixes; do not edit. Verdict: PASS / NEEDS-REVISION.
```

Any fix goes back through Phases 4–5 before another review. If `LlmReview` is
unavailable, record `REVIEW_UNAVAILABLE` and deliver the poster as unreviewed.

## Phase 7 — Verify and report

```bash
python "$SCRIPTS/poster_check.py" verify-final poster_html/poster_preview.pdf \
  --from-html poster_html/poster.html --max-size-mb 20
```

One page, dimensions match `@page`, ≤ 20 MB; no TODO/residue and no remote assets
(MathJax local or removed). Report: PDF path, final spread px, footer-gap range,
gate summary, waivers, review verdict. Set `POSTER_STATE.json` to `done`.

## State and outputs

`POSTER_STATE.json`: `{phase, venue, canvas{w,h,orientation,source_url,retrieved},
template, token_pack, design_decisions, figures_selected[], visual_rounds,
reviews{audit, final}, status, timestamp}`, written after every phase.

```
poster_html/
├── poster.html               # single-file source of truth
├── poster_preview.pdf / .png # print-emulated render, verify-final checked
├── POSTER_STATE.json, GATE_REPORT.json
├── POSTER_CONTENT_PLAN.md, CLAIM_EVIDENCE.md, FIGURE_MANIFEST.json
└── assets/{paper_figures,logos,qr,mathjax}/
```

Save each `LlmReview` exchange per `../shared-references/review-tracing.md` under
`.aris/traces/paper-poster-html/<date>_run<NN>/`.

## Rules

- No layout claim without `run_gates.py` output; reviewers only see gated posters.
- Numbers come from the paper; figures carry manifest provenance.
- Two hues (accent + gold + neutrals) — the style gate enforces it.
- Content acceptance comes from the independent final review; your own loop drives
  but never acquits.
- `poster_check.py`, `render_preview.py` and `_posterly/` are vendored: keep
  changes minimal and put SomniQ logic in the other scripts.
- Slides instead of a poster → `/paper-slides` or `/paper-talk`. An unstable
  headline → fix the paper first; a poster amplifies whatever story it is given.
