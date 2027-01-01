---
name: paper-talk
description: "End-to-end conference talk: paper → outline → PPTX + Beamer → per-page polish → claim/citation/anonymity audits → final report. Use for \"做 talk\", \"做 PPT 全流程\", \"做演讲\", \"talk pipeline\"."
argument-hint: "[paper-dir] [— talk_type: oral | spotlight | poster-talk | invited] [— minutes: N] [— assurance: draft | polished | conference-ready] [— reference: <pdf>] [— style: generic | why-rf | <venue>] [— style-ref: <paper-source>] [— effort: lite | balanced | max | beast] [— anonymous]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview, Agent, Skill
---

# Paper Talk: End-to-End Conference Talk Pipeline

From a completed paper to a talk artifact: outline, editable PPTX, Beamer, speaker
notes, talk script, polished visuals and assurance checks.

Pipeline target: **$ARGUMENTS**

This skill orchestrates; each stage's procedure lives in its stage skill:
`/paper-slides` (outline, build, render, script), `/slides-polish` (per-page visual
polish), `/paper-claim-audit` and `/citation-audit` (audits).

## Assurance ladder

| `— assurance:` | Phases | Use when |
|---|---|---|
| `draft` | 0 → 1 → 2 → 5 → 6 | Practice talk, quick first deck |
| `polished` (default) | 0 → 1 → 2 → 3 → 5 → 6 | Seminar, workshop, normal conference talk |
| `conference-ready` (`submission`) | 0 → 1 → 2 → 3 → 4 → 5 → 6 | Top-venue oral/spotlight, or anonymous submission |

`assurance` and `effort` are independent: `effort` sets depth, never whether an
audit runs (see `../shared-references/assurance-contract.md`).

## Pipeline invariants

1. **The paper is read-only.** Nothing under `PAPER_DIR/` is modified.
2. **No new content.** Slide text, notes, script, Q&A, numbers, citations, URLs,
   names, affiliations and placeholders come from `PAPER_DIR/` or the user. The
   Phase-4 audits check this end to end.
3. **Polish follows `/slides-polish`'s invariants** (original kept, notes
   byte-stable, no content edits, no reordering, fresh reviewer per page,
   anonymity fail-closed). If it reports `BLOCKED` because a fix would change
   content, surface that and halt.
4. **References guide style, never text.** A `— reference:` PDF or `— style:`
   preset informs visual weight; `— style-ref:` goes to `/paper-slides` only, never
   to a Reviewer.
5. **A verdict is earned.** Phase 6 downgrades `conference-ready` when any
   required audit or integrity check does not pass.

## Constants

- **PAPER_DIR = `paper/`** (positional override), **OUTPUT_DIR = `slides/`**, **STATE_DIR = `.aris/paper-talk/`**.
- **TALK_TYPE = `spotlight`**, **TALK_MINUTES = 15**, **VENUE = `NeurIPS`** — forwarded to `/paper-slides`.
- **STYLE_PRESET = `generic`** — `why-rf` and venue presets are defined by `/slides-polish`.
- **REFERENCE_VISUAL** — `— reference:` if given, else the Beamer compile `slides/main.pdf`.
- **AUTO_PROCEED = false** — pause for approval at the outline checkpoint; `true` only when the user asks for an unattended run.

## Outputs

```
slides/                              # names fixed by /paper-slides and /slides-polish
├── SLIDE_OUTLINE.md, slides.json
├── presentation.pptx, presentation.pdf, main.tex, main.pdf
├── presentation_pre_polish.pptx, presentation_polished.pptx, presentation_polished.pdf
└── speaker_notes.md, TALK_SCRIPT.md
.aris/paper-talk/
├── PIPELINE_STATE.json, FINAL_REPORT.md
├── audit-input/                     # Phase-4 staging (removed unless — keep-audit-input)
└── audits/{slide_claim_audit,citation_audit,anonymity_scan,export_integrity}.json
```

Audit JSON uses the shared 6-state schema (`PASS`, `WARN`, `FAIL`,
`NOT_APPLICABLE`, `BLOCKED`, `ERROR`) from `../shared-references/assurance-contract.md`.

## Workflow

### Phase 0: Setup

1. `ls $PAPER_DIR/main.tex $PAPER_DIR/main.pdf`; if absent, ask for the compiled paper.
2. Report missing prerequisites: `xelatex`/`latexmk`, a PPTX renderer (PowerPoint
   or `soffice`), `pdftoppm`/PyMuPDF, python-pptx, `LlmReview`.
3. Resolve overrides; write `PIPELINE_STATE.json` (`phase: 0`, overrides, timestamp).
4. If `slides/SLIDE_OUTLINE.md` exists with recent in-progress state, ask: resume or start fresh.

### Phase 1: Outline (checkpoint)

If an outline exists, show its slide count, time budget and claim-per-slide map
and ask to use, modify or regenerate it. Otherwise run `/paper-slides` Phases 0–1
only. Present the outline and wait (unless `AUTO_PROCEED`).

### Phase 2: Baseline deck

```
/paper-slides "<paper-dir>" — talk_type: <T> — minutes: <N> — venue: <V> — format: beamer — notes: true [— style-ref: <src>]
```

`format: beamer` gives `slides/main.pdf`, the default polish reference; PPTX and
Beamer come from the same `slides.json`. Verify `presentation.pptx`, `main.pdf`,
`speaker_notes.md` and `TALK_SCRIPT.md` exist; halt with a diagnostic if not. Do
not rename outputs.

### Phase 3: Visual polish (assurance ≥ polished)

```
/slides-polish "slides/presentation.pptx" — reference: <REFERENCE_VISUAL> — style: <preset> — effort: <effort>
```

Because this is a builder deck, `/slides-polish` applies its fixes through
`slides.json` and rebuilds (its "builder decks" mode). Verify
`presentation_polished.pptx` (and `.pdf` when a renderer exists).

### Phase 4: Assurance checks (conference-ready only)

**4.0 Staging.** The audits expect a paper-shaped directory, so stage one:

```
.aris/paper-talk/audit-input/
├── main.tex          # \input{sections/slide_text} \input{sections/notes} \input{sections/script} \bibliography{references}
├── sections/slide_text.tex   # one \section{Slide K — <title>} per slide: titles, bullets, callouts, \cite{}
├── sections/notes.tex        # speaker_notes.md, one \section per slide
├── sections/script.tex       # TALK_SCRIPT.md, one \section per slide
└── references.bib, results/, figures/   # copies (or links) of the paper's own files
```

Mirror the paper's actual bib name(s).

**4.1 Claims.** `/paper-claim-audit ".aris/paper-talk/audit-input"` — scope is
slides + notes + script, since spoken parts often carry claims the bullets don't.
Move the result to `audits/slide_claim_audit.json`, citing slide K rather than
synthetic sections.

**4.2 Citations.** `/citation-audit ".aris/paper-talk/audit-input"` →
`audits/citation_audit.json`.

**4.3 Anonymity** (anonymous venue or `— anonymous`). Scan slides + notes +
script for real titles where placeholders belong, author names beyond the talk's
author block, real submission counts and deanonymizing URLs →
`audits/anonymity_scan.json`.

### Phase 5: Final export and integrity

`FINAL_PPTX` = `presentation_polished.pptx` if Phase 3 ran, else `presentation.pptx`.

1. Recompile Beamer (`latexmk -xelatex main.tex`, or pdflatex for non-CJK);
   page count equals the outline.
2. Render `FINAL_PPTX` to PDF with `/paper-slides`' `render_deck.py` (or
   `soffice --headless --convert-to pdf`); if neither works, ask the user to export.
3. `audits/export_integrity.json`: PPTX-PDF pages = Beamer pages; declared aspect
   ratio; no blank slide; notes on every slide match the baseline (sha256 against
   `presentation_pre_polish.pptx` when Phase 3 ran); projector-suitable fonts
   (with an East-Asian font for Chinese).

### Phase 6: Final report

Write `.aris/paper-talk/FINAL_REPORT.md`: verdict; artefact paths; slide count and
time vs target; one line per audit; unresolved polish notes; next steps (e.g.
"insert real QR on slide N", "rehearse to confirm the 25-min budget").

`conference-ready` requires Phases 0–5 without halt, every Phase-4 audit `PASS`
(or `NOT_APPLICABLE` when its detector found nothing, e.g. no citations on
slides), export integrity `PASS`, and no anonymity `FAIL` when anonymity is
declared. Any `WARN`/`FAIL`/`BLOCKED`/`ERROR` gives the highest passing level
(`polished` or `draft`) with the failing audit line cited.

## Effort

See `../shared-references/effort-contract.md`. `effort` is forwarded to
`/slides-polish` (`lite` = blockers only … `beast` = second polish round); at
`max`/`beast` the audits read all artefacts in full and `beast` adds an executive
summary to the report.

## Parameter pass-through

```
/paper-talk "paper/" — talk_type: oral — minutes: 25 — assurance: conference-ready \
            — reference: ./refs/why_rf_2025.pdf — style: why-rf — effort: max
```

- `/paper-slides`: paper-dir, talk_type, minutes, venue, aspect, notes, style-ref.
- `/slides-polish`: target PPTX, reference, style, effort.
- `/paper-claim-audit`, `/citation-audit`: the staged slide input, not the paper.

## When not to use

- The paper is not compiled or its claims are not stable → `/paper-writing` first.
- Only visual polish of an existing deck → `/slides-polish`.
- A talk not grounded in a paper → `/paper-slides` directly.
- A poster → `/paper-poster-html`.

`/kill-argument paper/` is a separate story stress-test you can run before Phase 1.
