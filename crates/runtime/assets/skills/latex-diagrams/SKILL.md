---
name: latex-diagrams
description: "Native TikZ diagrams inside LaTeX papers or Beamer slides, optionally over a generated illustration. Use for LaTeX流程图、问题解释图、算法框架、条件分支、反馈回路 and math diagrams."
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, ToolSearch, SomniImage, LaTeXCompile, ReadMediaFile, LlmReview
---

# LaTeX diagrams for explanation

Produce an explanation whose logic can be read from the diagram, as editable
TikZ source integrated into the user's document. A diagram can show how a
problem is posed, what is known or unknown, where a decision is made, or how a
method transforms its inputs — not only an algorithm pipeline. Data plots and
tables come from plotting code over the real results, never from this skill.
When revising a document, keep
its notation, paths and visual style.

## Choose the medium

| Explanatory need | Construction |
|---|---|
| Exact flow, branches, feedback signals, equations or dense labels | Native TikZ with editable labels and edges |
| Physical scene, spatial intuition or conceptual illustration | `SomniImage` when available and appropriate to the request |
| A scene plus exact variables, labels or causal arrows | Generated illustration with native TikZ/LaTeX overlays |
| Measured results, screenshots or evaluated model samples | Actual data or source assets |

Respect explicit choices (pure TikZ, local-only, a requested generation route).
For image or hybrid figures read
[the image-generation guide](references/image-generation.md): tool use, prompt
design, generation records and integration. A generated image stays a raster
asset; native overlays keep its labels editable.

## Decide the explanation before the geometry

Read the relevant problem or method and the containing document, then write a
short diagram brief (working notes, or the deck's content model):

- the one question the diagram answers and its takeaway;
- known inputs, unknowns, outputs and assumptions;
- named nodes and directed edges, including what each arrow carries or means;
- branch conditions, feedback state, termination conditions, sources.

Draw only what the source supports: no causal arrow, parallel-execution claim,
optimality guarantee or successful experiment added to complete the picture.
Mark illustrative assumptions as such. A training loop distinguishes training
from inference; a feedback arrow names the returned signal or updated state; an
iterative procedure shows its stopping condition and, when the method has one,
its exhausted-budget path. If an essential relation is unknown, show the
uncertainty or ask for the fact.

Choose the form by the question: a pipeline for transformation, labelled
branches for decisions, a loop for interaction, fork/join for independent
checks, paired diagrams for a forward vs. inverse problem. Split into an
overview plus detail views when one diagram gets hard to follow.

## Build from tested patterns

Read [the construction and integration guide](references/construction.md) for
layout, math, CJK and rendering. Adaptable sources:

| Asset | What it explains |
|---|---|
| [pipeline.tex](assets/pipeline.tex) | Observations to candidate parameters; distinguishes a condition from a proof |
| [decision-loop.tex](assets/decision-loop.tex) | Validation, bounded revision, success exit and exhausted-budget exit |
| [feedback-loop.tex](assets/feedback-loop.tex) | Negative feedback with explicit control, measurement and disturbance signals |
| [parallel-checks.tex](assets/parallel-checks.tex) | Two checks of the same candidate supporting different conclusions |

[diagram-styles.tex](assets/diagram-styles.tex) holds the shared TikZ styles;
[examples-beamer.tex](assets/examples-beamer.tex) and
[examples-article.tex](assets/examples-article.tex) are compilable Chinese/math
wrappers for all four snippets. Copy what you need into the user's document
directory, `\input{}` it to keep sources separate, and adapt the semantics —
sample notation is not evidence for the user's method.

Bundled files are extracted under `$ARIS_CACHE_DIR/skills/latex-diagrams/`
(source: `crates/runtime/assets/skills/latex-diagrams/`); check the actual path
rather than guessing a versioned cache directory.

Prefer named nodes, relative positioning, explicit anchors and routed edges.
Keep node labels short; put derivations in nearby equations, captions or notes.
Use math mode for formulas and load the needed TikZ libraries. On overflow,
reflow, shorten labels, change orientation or split before shrinking the whole
diagram.

## Compile, inspect, revise

1. Compile the containing root with `LaTeXCompile` and use its diagnostics for
   minimal repairs.
2. Rasterize the affected PDF pages (`pdftoppm` or PyMuPDF) and read the images
   with `ReadMediaFile`. At final page/column size check labels, math signs,
   branch labels, arrow endpoints, crossings, clipping and reading order. The
   Visual editor's preview is not a TeX renderer. If the model cannot see
   images, say visual inspection is pending.
3. Check the render against the brief (input/output roles, edge direction,
   decision labels, feedback signal, stated limits). Repair concrete issues and
   re-render the affected pages. Use the calling workflow's repair budget; for
   an isolated diagram, at most three repair passes before reporting the
   remaining issue with the editable source. Local repairs never justify
   repeated paid image requests.
4. When the containing workflow requires an independent Reviewer, give it the
   brief, current source and actual renders. A compile pass is an execution
   check, not a review; missing or negative required review keeps the artifact
   a draft.

Deliver links to the containing source, the diagram snippets and the compiled
PDF, with the diagram's takeaway and actual validation status. A PPTX export is
inspected separately; an embedded vector image does not give editable
PowerPoint nodes or connectors.
