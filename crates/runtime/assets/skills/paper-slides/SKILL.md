---
name: paper-slides
description: "Build a talk deck (editable PPTX + PDF, optional Beamer) with notes and talk script from a paper, document or topic. Use for \"做PPT\", \"做幻灯片\", \"组会PPT\", \"写演讲稿\", \"make slides\", \"conference talk\"."
argument-hint: "[source: paper dir / pdf / docx / md / topic] [— talk_type: oral, minutes: 15, theme: academic, format: pptx|beamer] [— style-ref: <source>]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, ToolSearch, SomniImage, LaTeXCompile, ReadMediaFile, LlmReview, Agent
---

# Paper Slides: From Source to a Finished Talk

Generate a presentation from: **$ARGUMENTS**

A talk is a temporal story: each slide makes one point, and the audience learns
*why it matters* before *what was done*.

## How decks are built

You write **content**; the bundled builder does **layout**.

1. All visible text, figures, tables, chart data, notes and timing live in
   `slides/slides.json` ([schema](references/deck-schema.md)).
2. `deck_builder.py` renders it into an editable PPTX (theme, measured text
   fitting, aspect-correct figures, native tables/charts, speaker notes) and lints it.
3. `render_deck.py` renders the actual PPTX (PowerPoint or LibreOffice) to page
   images and exports the PDF. You inspect pages and fix `slides.json`, never the PPTX.

Not allowed (each broke a delivered deck before): hand-written python-pptx layout
code with coordinates; regex/text-stripping conversion of Beamer/LaTeX/Markdown
to PPTX (it leaked `[0.2cm]` and `[图表]` and left the cover empty); any placeholder
in a delivered deck (`[图表]`, `TODO`, "此处插入图片") — use a real figure, a native
table/chart, a `process`/`cards` diagram, or drop the slide; hand-editing the PPTX
to hide a builder error.

## Delivery status

Follow [the quality contract](references/quality-contract.md) for evidence
provenance, visual acceptance and the review record. A successful build is a
draft. `completed` / "ready to present" requires every delivered page rendered and
inspected, a current independent review with no unresolved blockers, and a passing
final quality report. Otherwise the state is `needs_revision` or
`draft_pending_review` — say which.

Record main-talk time separately from backups and reserve Q&A inside the slot
unless the user says it is outside. Move detail to notes or backup before
shrinking fonts.

## Constants

- **TALK_TYPE = `oral`** — `oral` (15-20 min), `spotlight` (5-8), `poster-talk` (3-5), `invited` (30-45), `group-meeting` (20-30, with discussion), `lecture` (40-90).
- **TALK_MINUTES = 15** — overrides the type default. An explicit slide count wins and includes cover and backups.
- **FORMAT = `pptx`** — PPTX + PDF exported from it. `beamer` additionally builds a Beamer PDF from the same `slides.json` (only when asked or the venue requires it).
- **THEME = `academic`** — `academic`, `teal`, `crimson`, `graphite`, `violet`, `forest`; a venue (`NeurIPS`, `ICML`, `CVPR`, `ACL`…) picks one.
- **LANGUAGE** — the user's, unless asked otherwise. **SPEAKER_NOTES = true**, **OUTPUT_DIR = `slides/`**.
- **OUTLINE_CHECKPOINT = auto** — stop for outline approval only if the user asked to see it, or a missing decision would change the whole deck (audience, length, language). Otherwise show the outline and continue.

> 💡 `/paper-slides "paper/" — talk_type: oral, minutes: 20, theme: teal, format: pptx`

## Execution policy

Run Phases 0–8 back to back; a deck without inspection, review or script is what
users experience as "incomplete". Do not stop to ask "shall I continue?". Stop
early only for a decision only the user can make (missing source, contradictory
requirements, outline approval they asked for) or a required tool that cannot be
installed — then deliver what exists and state what is pending.

Update the task list (TodoWrite) at each phase change. Re-render and reopen only
pages you changed. If context runs short, finish the phase, write
`SLIDES_STATE.json` with the next phase and resume; do not hand remaining phases
back as a question.

## Tool resolution

```bash
CACHE_ROOT="${ARIS_CACHE_DIR:-$(ls -dt "$HOME/.config/SomniQ/cache"/*/ 2>/dev/null | head -n 1 | sed 's:/$::')}"
DECK_BUILDER="$CACHE_ROOT/skills/paper-slides/tools/deck_builder.py"
DECK_RENDER="$CACHE_ROOT/skills/paper-slides/tools/render_deck.py"
SLIDE_QUALITY_TOOL="$CACHE_ROOT/skills/paper-slides/tools/slide_quality.py"
ls "$DECK_BUILDER" "$DECK_RENDER" || echo "bundled slide tools missing: reinstall/restart SomniQ"
python3 -c "import pptx, PIL" 2>/dev/null || python3 -m pip install python-pptx pillow
python3 -c "import matplotlib" 2>/dev/null || python3 -m pip install matplotlib   # equation layout
python3 -c "import fitz" 2>/dev/null || python3 -m pip install pymupdf           # PDF figures/pages
```

On Windows use `python` if `python3` is unavailable.

## Optional: style reference (`— style-ref: <source>`)

Off unless `— style-ref:` is passed. Then:

```bash
STYLE_HELPER=""
for c in "$HOME/.config/SomniQ/tools/extract_paper_style.py" "${ARIS_CACHE_DIR:-.}/tools/extract_paper_style.py"; do
  [ -f "$c" ] && { STYLE_HELPER="$c"; break; }
done
[ -n "$STYLE_HELPER" ] || { echo "ERROR: extract_paper_style.py not found; --style-ref cannot be satisfied." >&2; exit 1; }
STYLE_STATUS=0
CACHE=$(python3 "$STYLE_HELPER" --source "<source>") || STYLE_STATUS=$?
case "$STYLE_STATUS" in
  0) ;;                                                    # use $CACHE/style_profile.md
  2) echo "warning: style-ref skipped (missing optional dep)" >&2 ;;
  *) echo "error: style-ref failed; aborting slides" >&2 ; exit 1 ;;
esac
```

Use `style_profile.md` only for section budget and density. Never copy titles,
notes or examples from it, and never pass it to the Reviewer.

## Talk type → slide count

| Talk type | Duration | Slides | Content depth |
|---|---|:-:|---|
| `poster-talk` | 3-5 min | 5-8 | Problem, 1 method, 1-2 results, takeaway |
| `spotlight` | 5-8 min | 8-12 | Problem, 2 method, 2-3 results, takeaway |
| `oral` | 15-20 min | 14-20 | Motivation, method detail, experiments, analysis |
| `group-meeting` | 20-30 min | 16-24 + backup | Progress, evidence, open questions, next steps |
| `invited` | 30-45 min | 25-40 | Background, deep method, extensive results |
| `lecture` | 40-90 min | 25-50 | Concepts, examples, cases, exercises, summary |

About 45–75 s per content slide; section/statement slides 10–20 s.

## Workflow

### Phase 0: Setup

1. Resolve tools. Create `slides/` and `slides/figures/`; if a deck already
   exists, copy it to `slides-backup-{timestamp}/` first. Resume if
   `SLIDES_STATE.json` is `in_progress` and < 24 h old.
2. Read **all** of the source before outlining:
   - LaTeX: `main.tex`, `sections/*.tex`, `figures/`.
   - PDF: text plus needed figures via PyMuPDF (`page.get_pixmap(dpi=220, clip=rect)`
     or `doc.extract_image(xref)`) into `slides/figures/`.
   - DOCX/Markdown/notes: text and embedded images.
   - Topic only: research it with literature/web tools; keep sources for notes.
3. Convert every figure to PNG ≥ 200 dpi (builder takes PNG/JPG; SVG for
   diagrams). Look at each with `ReadMediaFile` so you know what each panel shows.

**State**: `SLIDES_STATE.json` → `{"phase": 0, "status": "in_progress", ...}`

### Phase 1: Outline

Write `slides/SLIDE_OUTLINE.md`: one row per slide with id, assertion title,
layout, evidence/figure, visual source, seconds, main/backup.

Oral story: title → (agenda) → motivation/problem (1–2) → key insight → method
(3–5, at least one `process`/figure) → results (3–6, each with figure/chart/table)
→ analysis/ablation → limitations → takeaway → closing → backups.

- One message per content slide, written as its title.
- Pick the form from the content: numbers → `table`/`chart`/`metrics`; steps →
  `process`; parallel ideas → `cards`; comparison → `two_column`; a result plot →
  `figure`/`figure_text`. Plain `bullets` on ≤ 60% of content slides.
- Every result slide names its evidence (figure, table, log) from the current run.
- Count matches the request; times sum to the slot minus Q&A.

Visual source per slide:

| Content | Picture source | Layout |
|---|---|---|
| Measured results, data | Real source figures (cropped to the panel) or native `chart`/`table` from source numbers. Never AI images. | `figure`, `figure_text`, `chart`, `table`, `metrics` |
| Method, architecture, pipeline | SVG via `/figure-spec`, hand-written SVG or matplotlib `.svg`; simple flows as `process` | `figure`, `figure_text`, `process` |
| Cover, section dividers, hook, motivation, application scene | `SomniImage` illustration when available | `title` / `section` / `hero` with `image`, `cards`, `figure_text` |

SomniImage spends the user's gateway quota: 3–5 images per deck, ask before more
than 6; one request per image and never resubmit a failed or timed-out request —
fall back to a text layout and mention it. Prompts describe subject, composition
and mood with **no text, labels, numbers or logos**; reuse one style line for the
deck; `1536x1024` for cover/hero/section, `1024x1024` for cards. Copy the chosen
file from `.somniq/artifacts/somni-images/` into `slides/figures/`, set
`"ai_generated": true`, and inspect it; reject garbled or misleading images.

Show the outline as a compact table and apply `OUTLINE_CHECKPOINT`.

### Phase 2: Author `slides.json`

| Rule | Detail |
|---|---|
| Assertion titles | "Routing cuts RMSE by 22%", not "Results". ≤ 2 lines |
| Short visible text | ≤ 6 bullets, ≤ 2 lines each; Chinese ≤ ~40 字 per bullet; explanation goes in `notes` |
| Concrete | Real numbers with units; bold the key number: `**93.4%**` |
| Readable evidence | One relevant panel per slide (`crop`), or redraw as native `chart`/`table` |
| Notes on every content slide | 2–4 spoken sentences, timing hint, transition |
| Opening hook | Slides 2–3 start from the problem or a question, never "In this paper we…" |
| Takeaway | Final content slide states the one thing to remember |
| No fabrication | Every number traces to the source; cite only works the source cites |
| Maths | Unicode in text (θ, ≤, x⁺); real equations use the `equation` layout |
| No filler | Drop "delve", "cutting-edge", "赋能", "全方位" style words |

Produce the visuals first (SVG diagrams, extracted figures, SomniImage files);
issue independent SomniImage requests in one message when parallel calls are
allowed. If writing `slides.json` in one call fails, write it in parts and
concatenate.

### Phase 3: Build (loop until clean)

```bash
python3 "$DECK_BUILDER" slides/slides.json -o slides/presentation.pptx \
  --report slides/deck_report.json --notes-md slides/speaker_notes.md
```

Exit 1 → fix every `ERROR` in `slides.json` (shorten, split a dense slide, fix
image paths/formats, remove markup residue, fix table/series shapes) and rebuild.
Then fix warnings that matter: `small_text`, `dense_slide`, `small_figure`,
`low_resolution`, `missing_notes`, `monotone_layouts`, `duplicate_title`. A slide
that still overflows is split, not shrunk.

### Phase 4: Render and inspect every page

```bash
python3 "$DECK_RENDER" slides/presentation.pptx --out slides/renders --pdf slides/presentation.pdf
```

Open each `slides/renders/review-NN.png` (2×2 grid) with `ReadMediaFile`, then the
full-size `slide-NN.png` for every figure, table, chart and equation page and
anything doubtful (`contact-sheet.png` is for flow only). Check: title states the
point; nothing clipped or overlapping; figure is from the right run and legible;
table/chart numbers and units match the source; no placeholder, stray markup or
empty evidence area; order and transitions tell the story; cover and closing look
finished.

Fix `slides.json` → rebuild → re-render changed pages. Record each page's verdict
in `SLIDES_STATE.json` (`render_checks`). With no renderer, say PPTX visual
validation is pending; never claim a renderer you did not run.

### Phase 5: Draft content review

Give the Reviewer the outline, `slides.json`, the evidence map and the rendered
page paths:

```
LlmReview:
  prompt: |
    Review this [TALK_TYPE] presentation ([TALK_MINUTES] min) for [AUDIENCE/VENUE].
    Files: slides/SLIDE_OUTLINE.md, slides/slides.json, slides/renders/review-*.png
    Score 1-5: story arc; density/readability; time budget (main + Q&A);
    figure/evidence visibility and correctness; opening hook; takeaway;
    visual completeness (no placeholders, cover/closing finished).
    Top 5 actionable fixes, each naming the slide id.
    Overall: Ready to present? (Yes / Needs revision / Major issues)
```

Apply fixes, rebuild, re-render changed pages; save the review to
`slides/SLIDES_REVIEW.md`. If `LlmReview` is unavailable, record
`REVIEW_UNAVAILABLE`, continue as `draft_pending_review`, and never present a
self-check as independent.

### Phase 6: PDF and optional Beamer

- `pptx`: `slides/presentation.pdf` from Phase 4 is the PDF.
- `beamer`: generate `slides/main.tex` **from `slides.json`** with a small script
  mapping each layout to a frame — never a second hand-maintained copy. `xelatex`
  for CJK; `\documentclass[aspectratio=169]{beamer}`, no navigation symbols, frame
  numbers, theme colours from `slides.json`. Wrap column TikZ in
  `\adjustbox{max width=\linewidth, max totalheight=0.65\textheight}{...}` and
  page-level TikZ in `\resizebox{0.90\textwidth}{!}{...}`; no `\large` inside
  `p{}` cells. Any `Overfull \hbox`/`\vbox` in `main.log` is a blocker. Render
  `main.pdf` with `render_deck.py main.pdf --out slides/renders-beamer` and inspect
  every page.

### Phase 7: Talk script

Generate `slides/TALK_SCRIPT.md` from `slides.json` (same ids and order): a
word-for-word script per slide with `[start – end]` timestamps and transitions,
and a time-budget table (main total vs slot, Q&A reserved). Build the narrative
around the results and what *this* audience needs. Add 6–8 anticipated questions
chosen for the audience (a theory seminar asks which step needs an assumption; a
systems group asks what limits throughput), each answered from the source with
the relevant figure, comparison or assumption cited.

### Phase 8: Final gate

1. Build `slides/QUALITY_MANIFEST.json` per the quality contract (hashes of
   `slides.json`, PPTX, PDF, sources; per-page renders for both formats —
   `render_deck.py presentation.pdf --out slides/renders-pdf` gives PDF pages;
   visual verdicts).
2. Visually inspect the rendered pages yourself (`ReadMediaFile`), record visual
   verdicts in `slides/QUALITY_MANIFEST.json`, and run a fresh `LlmReview` over
   `slides/slides.json`, `slides/QUALITY_MANIFEST.json`, `slides/speaker_notes.md`,
   and `slides/TALK_SCRIPT.md` to audit order, timing, evidence identity, and
   open findings (note: `LlmReview` is text-only and cannot open binary PNG/PDF/PPTX).
   Keep its report and artifact hashes; revise and repeat for blockers within the agreed scope.
3. Check:

   ```bash
   python3 "$SLIDE_QUALITY_TOOL" slides/QUALITY_MANIFEST.json --stage final --report slides/QUALITY_REPORT.json
   ```

   (`--stage draft` while iterating.) Exit 1 blocks completion; fix the cause,
   never edit hashes or verdicts to pass.
4. Only a passing final report sets `phase: 8, status: "completed"`. Otherwise
   deliver the deck with its accurate status and open issues.

### Final summary

```
📊 Deck [completed / draft pending review / needs revision]
- [TALK_TYPE], [N] slides ([M] main + [B] backup), [main time] + Q&A [x] min, theme [THEME]
- Files: slides/presentation.pptx · presentation.pdf · slides.json · speaker_notes.md ·
  TALK_SCRIPT.md · SLIDE_OUTLINE.md · SLIDES_REVIEW.md · renders/
- Rendered with: [renderer]; pages inspected: [N/N]
- Open issues: [...]
To revise: edit slides/slides.json and rerun the builder.
```

Before reporting, confirm: every outline slide is in the PPTX in order and the
count matches; cover and closing present; builder report has 0 errors; every
content slide has notes; main time + Q&A fit the slot; review status is stated
truthfully.

## Related

- Builder decks are polished by editing `slides.json` and rebuilding; for a
  reference-aligned per-page pass, `/slides-polish` does the same through
  `slides.json`. Its python-pptx edits are for decks this builder did not produce.
- `/paper-talk` runs this skill as one stage of the full talk pipeline;
  `/paper-poster-html` makes the poster.

## Parameters

| Parameter | Default | Description |
|---|---|---|
| `talk_type` | oral | poster-talk / spotlight / oral / group-meeting / invited / lecture |
| `minutes` | 15 | talk length |
| `slides` | auto | exact slide count (includes cover + backup) |
| `theme` | academic | academic / teal / crimson / graphite / violet / forest |
| `venue` | — | picks a theme |
| `format` | pptx | pptx / beamer |
| `language` | user's | zh / en |
| `notes` | true | speaker notes |
