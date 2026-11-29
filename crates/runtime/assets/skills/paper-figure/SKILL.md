---
name: paper-figure
description: "Generate data-driven paper plots and LaTeX comparison tables from experiment results, and route diagrams to the right skill. Use for \"画图\", \"作图\", \"generate figures\", \"paper figures\"."
argument-hint: "[figure-plan-or-data-path]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, ToolSearch, SomniImage, ReadMediaFile, LlmReview, Agent
---

# Paper Figure: Publication-Quality Plots from Experiment Data

Generate all figures and tables for a paper based on: **$ARGUMENTS**

## Figure routing

This is the one routing table for paper figures; the diagram skills point here.

| Figure kind | Route |
|-------------|-------|
| Data plots (line, bar, scatter, heatmap, box/violin, multi-panel) and comparison tables | **this skill** (matplotlib scripts + LaTeX tables) |
| Flowcharts, decision trees, feedback loops, method/math explanations inside a LaTeX paper or Beamer deck | `/latex-diagrams` (native TikZ) |
| Formal architecture / workflow / pipeline figures as editable, deterministic SVG | `/figure-spec` (JSON → SVG) |
| Mermaid source files (flowchart, sequence, class, state, ER, Gantt, …) | `/mermaid-diagram` |
| Physical scene or conceptual illustration | `SomniImage` when available, optionally with TikZ overlays — follow `../latex-diagrams/references/image-generation.md` |
| HTML view of a Markdown/JSON report | `/render-html` |
| Generated-sample grids, photographs, screenshots, qualitative results | Real source assets only — never fabricate them to fill a figure plan |

Preserve figures already in `figures/` unless a revision was requested; generate only their inclusion snippet. Mark a figure pending only for an actual missing input, rendering or review issue.

## Constants

- **STYLE = `publication`** — `publication` (print), `poster` (larger fonts), `slide` (bold colours)
- **DPI = 300**, **FORMAT = `pdf`** (vector; `png` only as fallback)
- **COLOR_PALETTE = `tab10`** — or `Set2`, `colorblind`
- **FONT_SIZE = 10** — matches typical conference body text
- **FIG_DIR = `figures/`**
- **REVIEWER_MODEL** — the reviewer configured in SomniQ Settings, via `LlmReview` (omit `model`)

## Inputs

1. `PAPER_PLAN.md` — figure plan table (from `/paper-plan`)
2. Experiment data — JSON/CSV/logs in `figures/`, `results/` or the project root
3. Existing figures to preserve

Without a plan, scan for data files and ask which figures to generate.

## Workflow

### Step 1: Read the figure plan

Parse the Figure Plan table (`| ID | Type | Description | Data Source | Priority |`) and sort each entry by the routing table: data plot, table, diagram (hand to the named skill), or real asset.

### Step 2: Shared plotting style

```python
# paper_plot_style.py — shared across all figure scripts
import matplotlib
import matplotlib.pyplot as plt
matplotlib.rcParams.update({
    'font.size': FONT_SIZE, 'font.family': 'serif',
    'font.serif': ['Times New Roman', 'Times', 'DejaVu Serif'],
    'axes.labelsize': FONT_SIZE, 'axes.titlesize': FONT_SIZE + 1,
    'xtick.labelsize': FONT_SIZE - 1, 'ytick.labelsize': FONT_SIZE - 1,
    'legend.fontsize': FONT_SIZE - 1,
    'figure.dpi': DPI, 'savefig.dpi': DPI,
    'savefig.bbox': 'tight', 'savefig.pad_inches': 0.05,
    'axes.grid': False, 'axes.spines.top': False, 'axes.spines.right': False,
    'text.usetex': False,  # True only if a TeX install is available
    'mathtext.fontset': 'stix',
})
COLORS = plt.cm.tab10.colors

def save_fig(fig, name, fmt=FORMAT):
    fig.savefig(f'{FIG_DIR}/{name}.{fmt}')
    print(f'Saved: {FIG_DIR}/{name}.{fmt}')
```

### Step 3: Choose the figure type

| Data pattern | Type | Width |
|--------------|------|-------|
| X = time/steps, Y = metric | Line plot | 0.48\textwidth |
| Methods × 1 metric | Bar chart | 0.48\textwidth |
| Methods × several metrics | Grouped bar | 0.95\textwidth |
| Two continuous variables | Scatter | 0.48\textwidth |
| Matrix / grid (attention, confusion) | Heatmap | 0.48\textwidth |
| Distribution comparison | Box / violin | 0.48\textwidth |
| Multi-dataset results | Multi-panel (subfigures) | 0.95\textwidth |
| Prior-work / bounds comparison | LaTeX table | full width |

### Step 4: One script per figure

Each figure gets its own `gen_figN_<name>.py` that reads the data file (never hardcode numbers):

```python
# gen_fig2_training_curves.py
from paper_plot_style import *
import json
with open('figures/exp_results.json') as f:
    data = json.load(f)
fig, ax = plt.subplots(figsize=(5, 3.5))
ax.plot(data['steps'], data['baseline_loss'], label='Baseline', color=COLORS[0])
ax.plot(data['steps'], data['ours_loss'], label='Ours', color=COLORS[1])
ax.set_xlabel('Training steps'); ax.set_ylabel('Cross-entropy loss')
ax.legend(frameon=False)
save_fig(fig, 'fig2_training_curves')
```

Bar charts: label bar values with `ax.text(...)` at `FONT_SIZE-1`. Comparison tables are standalone `TABLE_<name>.tex` files using `booktabs` (`\toprule/\midrule/\bottomrule`), a self-contained caption that defines every symbol, `\label{tab:...}`, and the paper's citation command (`\citet` for natbib venues, `\cite` for IEEE).

### Step 5: Run and render-check

```bash
for script in gen_fig*.py; do python "$script"; done
```

Confirm every output exists and is non-empty. Then open each **rendered** PDF/PNG (`ReadMediaFile`; rasterize PDFs with `pdftoppm` or PyMuPDF if needed) — not the script — and fix clipped labels, legends covering data, and text unreadable at final print size before the review.

### Step 6: LaTeX include snippets

Write every inclusion to `figures/latex_includes.tex`:

```latex
% === Fig 2: Training Curves ===
\begin{figure}[t]
    \centering
    \includegraphics[width=0.48\textwidth]{figures/fig2_training_curves.pdf}
    \caption{Training loss of the baseline and our method on <dataset>; $n=3$ seeds, shaded band = std.}
    \label{fig:training_curves}
\end{figure}
```

### Step 7: Reviewer check

```
LlmReview:
  prompt: |
    Review these figure/table plans for a [VENUE] submission.
    For each figure: is the caption informative and self-contained? Does the
    figure type fit the data? Is the comparison fair and clear? Are baselines or
    ablations missing? Would a different visualization work better?
    [list all figures with captions, descriptions and data sources]
```

### Step 8: Quality checklist

**Correctness — always binds** (check against the data, not just the render):

- [ ] Rows excluded or flagged in the source are dropped or drawn visibly distinct (named in the key) and never feed a plotted mean/CI
- [ ] Every caption or claim-like text holds for **every** plotted row; otherwise qualify it ("on 3 of 4 benchmarks") or make it descriptive
- [ ] Arms measured under different N / budget / protocol are not drawn as peers — separate them or state the difference in the caption
- [ ] Every panel with a summary mark states n and the unit of replication
- [ ] The Step 5 render-check was done on the rendered file
- [ ] Vector PDF output; no title inside the figure (titles live in `\caption{}`)

**Guidance — defaults** (a deliberate, stated alternative may override):

- [ ] Fonts readable at print size; serif font matches the paper body
- [ ] Colours distinguishable in grayscale and for colour-blind readers
- [ ] Legend does not overlap data; axis labels are words with units, not variable names (`emp_rate`)
- [ ] Width fits one column (0.48\textwidth) or full width (0.95\textwidth)
- [ ] No decorative elements (backgrounds, 3D, chart junk); consistent fonts, colours and line widths across figures

## Output

```
figures/
├── paper_plot_style.py       # shared style
├── gen_fig2_training_curves.py
├── fig2_training_curves.pdf
├── latex_includes.tex        # inclusion snippets for all figures
└── TABLE_*.tex               # standalone tables
```

Every figure is reproducible from its script and data file; re-run one script when its data changes.

## Acknowledgements

Type × style matrix inspired by [baoyu-skills](https://github.com/jimliu/baoyu-skills); publication defaults from [pedrohcgs/claude-code-my-workflow](https://github.com/pedrohcgs/claude-code-my-workflow); decision tree from [Imbad0202/academic-research-skills](https://github.com/Imbad0202/academic-research-skills); correctness/guidance split after Anthropic's Claude Science `figure-style` skill (Apache-2.0).
