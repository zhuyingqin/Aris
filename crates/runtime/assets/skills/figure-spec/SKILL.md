---
name: figure-spec
description: "Deterministic, editable SVG architecture/workflow/pipeline figures from a JSON FigureSpec. Use for \"架构图\", \"workflow 图\", \"pipeline 图\", \"确定性矢量图\", \"figure spec\", \"draw architecture\"."
argument-hint: "[description-of-diagram]"
allowed-tools: read_file, write_file, edit_file, bash, ReadMediaFile, LlmReview
---

# FigureSpec: Deterministic JSON → SVG Figures

Render architecture diagrams, workflow pipelines, audit cascades and system topologies from a structured JSON spec into editable SVG. Use it when node positions, groupings and connections carry meaning and the figure must be reproducible (same spec + renderer version + fonts → identical SVG). For other figure kinds see the routing table in `/paper-figure`.

The renderer validates the schema, clips edges correctly for rect/rounded/circle/ellipse/diamond shapes, estimates CJK label widths for multi-line labels, and runs fully locally (no network, no API key).

## Renderer

The implementation is this skill's `scripts/figure_renderer.py` (`tools/figure_renderer.py` is a compatibility copy). Resolve it:

```bash
FIGURE_RENDERER=""
for candidate in \
  "$HOME/.config/SomniQ/skills/figure-spec/scripts/figure_renderer.py" \
  "$HOME/.config/SomniQ/tools/figure_renderer.py" \
  "${ARIS_CACHE_DIR:-.}/skills/figure-spec/scripts/figure_renderer.py" \
  "${ARIS_CACHE_DIR:-.}/tools/figure_renderer.py" \
  "tools/figure_renderer.py"; do
  [ -f "$candidate" ] && { FIGURE_RENDERER="$candidate"; break; }
done
[ -n "$FIGURE_RENDERER" ] || { echo "ERROR: figure_renderer.py not found (~/.config/SomniQ/, \$ARIS_CACHE_DIR/, ./tools/). Reinstall SomniQ so bundled helpers extract." >&2; exit 1; }

python3 "$FIGURE_RENDERER" schema                         # authoritative schema
python3 "$FIGURE_RENDERER" validate <spec.json>
python3 "$FIGURE_RENDERER" render <spec.json> --output <out.svg>
```

## Workflow

### Step 1: Understand the diagram

From `$ARGUMENTS` (a description, or `PAPER_PLAN.md` / `NARRATIVE_REPORT.md`) identify the purpose (architecture, workflow, pipeline, cascade, topology), the entities (boxes), the relationships (uses, produces, calls, verifies), any named groupings, and whether the shape is stacked layers, a left-to-right flow or a hub. Draw only relationships the source supports.

### Step 2: Draft the spec

Canvas: single column ≈ 500×350, full width ≈ 900×500, tall topology ≈ 700×700.

```json
{
  "canvas": {"width": 900, "height": 300},
  "nodes": [
    {"id": "collect", "label": "Collect\nsamples", "x": 120, "y": 150, "shape": "rounded"},
    {"id": "check",   "label": "Passes?",          "x": 450, "y": 150, "shape": "diamond"},
    {"id": "report",  "label": "Report",           "x": 780, "y": 150}
  ],
  "edges": [
    {"from": "collect", "to": "check", "label": "candidates"},
    {"from": "check", "to": "report", "label": "yes"},
    {"from": "check", "to": "collect", "label": "no", "style": "dashed", "curve": true}
  ],
  "groups": [
    {"label": "Validation", "node_ids": ["check"], "fill": "#F0F9FF", "stroke": "#BAE6FD"}
  ]
}
```

Save the spec as `figures/specs/<name>.json`.

### Step 3: Validate, render, convert

```bash
python3 "$FIGURE_RENDERER" validate figures/specs/fig_arch.json
python3 "$FIGURE_RENDERER" render figures/specs/fig_arch.json --output figures/fig_arch.svg
rsvg-convert -f pdf figures/fig_arch.svg -o figures/fig_arch.pdf
```

If `rsvg-convert` is missing (common on Windows), use `python -c "import cairosvg,sys; cairosvg.svg2pdf(url=sys.argv[1], write_to=sys.argv[2])" figures/fig_arch.svg figures/fig_arch.pdf` or `inkscape --export-type=pdf`; if neither is available, deliver the SVG and say the PDF conversion is pending. Fix validation errors (missing field, duplicate id, overlap, bad hex colour) in the JSON.

### Step 4: Visual check

Look at the rendered output (`ReadMediaFile` on a PNG/PDF render): no overlapping nodes or group borders, consistent and unclipped labels, arrows meeting nodes cleanly with legible edge labels, groups framing their members, categories distinct in colour and grayscale. Edit the spec — never the generated SVG — and re-render.

### Step 5: Reviewer check (high-stakes figures)

```
LlmReview:
  prompt: |
    Review this architecture/workflow figure for a technical paper.
    Spec: <path to spec.json>   Rendered SVG: <path to fig.svg>
    (Note: `LlmReview` reads text/SVG only; binary PNG renders are inspected by the Executor in Step 4.)
    Score 1-10 and list concrete fixes for:
    1. Clarity — can a reader understand the system from the figure alone?
    2. Readability — font sizes, label placement, visual hierarchy
    3. Semantic accuracy — do the relationships match the described system?
```

Iterate while all three axes are below 7 and each round fixes a concrete issue, within the caller's budget. Save each review per `../shared-references/review-tracing.md` (`.aris/traces/figure-spec/<date>_run<NN>/`; respect `— trace:`, default `full`).

## Schema quick reference

**Nodes:** `id`, `label` (`\n` for line breaks), `x`, `y` (centre) required; `width`/`height` (default 120×50), `shape` (`rect` / `rounded` default / `circle` / `ellipse` / `diamond`), `fill`/`stroke` (`#RRGGBB`, default from palette), `text_color` (`#333333`), `font_size` (14).

**Edges:** `from`, `to` required (same id = self-loop); `label`, `style` (`solid` / `dashed` / `dotted`), `color` (`#555555`), `curve` (`false`).

**Groups:** `{"label": "...", "node_ids": [...], "fill": "#EFF6FF", "stroke": "#BFDBFE"}` — background rectangles framing peer nodes.

## Design patterns

- **Layered architecture** — one group per row, inter-layer arrows with semantic labels (`uses↓`, `produces↑`).
- **Hub-and-spoke** — central node, solid arrows for primary relations, dashed for feedback.
- **Pipeline with feedback** — left-to-right main flow; feedback edges `curve: true` below it.
- **Audit cascade** — horizontal stages, each its own group; inputs from the top, outputs to the right.

Avoid: groups as containment hierarchy or nested groups (they render as stacked rectangles), diagonals crossing three or more rows (re-layout instead), and mixed font sizes for the same node role.

## Output

- `figures/<name>.svg` (editable vector), `figures/<name>.pdf` for LaTeX, `figures/specs/<name>.json` for reproducibility.
- In `/paper-writing`, this skill is the default Phase 2b generator (`illustration: figurespec`).
