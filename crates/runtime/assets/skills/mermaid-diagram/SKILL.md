---
name: mermaid-diagram
description: "Write standalone Mermaid diagram files (.mmd + .md, rendered PNG) for flowcharts, sequence, class, state, ER, Gantt and 17 more types. Use for \"mermaid\", \"流程图\", \"时序图\", \"mermaid diagram\"."
argument-hint: "[diagram description or requirements]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, ReadMediaFile, WebFetch
---

# Mermaid Diagram Generator

Generate Mermaid diagram files for: **$ARGUMENTS**

A quick diagram inside a chat answer only needs a fenced `mermaid` block (Chat renders it). Use this skill when the user wants diagram **files**. For other figure kinds see the routing table in `/paper-figure`.

## Workflow

### Step 1: Understand the request and pick the type

Identify every component, connection and data flow the user asked for, then choose the type:

| Type | Use for |
|------|---------|
| Flowchart (`flowchart` / `graph`) | Processes, decisions, steps |
| Sequence | Interactions, messaging, API calls |
| Class | Class structure, inheritance, associations |
| State | State machines, transitions |
| ER | Database design |
| Gantt / Timeline | Project plans, milestones |
| Pie / XY chart / Sankey / Radar / Treemap / Quadrant | Proportions, simple charts, flows, multi-axis comparison, hierarchies, 2×2 analysis |
| Mindmap | Hierarchies, knowledge maps |
| Git graph | Branches and merges |
| Requirement / C4 / Architecture / Block / Packet | Traceability, system architecture, components, protocol layouts |
| Kanban / User journey / ZenUML | Task boards, UX flows, code-style sequences |

Use your Mermaid knowledge; fetch current docs with `WebFetch` (mermaid.js.org) when a type or option is unfamiliar. Themes, directives, layout direction and global configuration go in the diagram's front matter or `%%{init: ...}%%` directive.

### Step 2: Write two files

```bash
mkdir -p figures
```

- `figures/<name>.mmd` — raw Mermaid code only (no Markdown fence).
- `figures/<name>.md` — a title, one-sentence description, and the **identical** code inside a ```` ```mermaid ```` fence.

Name files in kebab-case after the content (`auth-flow`, `system-architecture`, `database-er`).

Code rules:

- Semantic node ids (`authServer`, `userDB`), not `A`, `B`, `C`.
- Line breaks in labels with `<br/>` — `\n` renders literally.
- Quote labels containing special characters.
- Add styling (`classDef`, `style`) only where it improves readability.

### Step 3: Render

```bash
if command -v mmdc >/dev/null 2>&1; then
    mmdc -i figures/<name>.mmd -o figures/<name>.png -b transparent \
        && echo "rendered figures/<name>.png"
else
    npx -y @mermaid-js/mermaid-cli@latest -i figures/<name>.mmd -o figures/<name>.png -b transparent \
        && echo "rendered figures/<name>.png"
fi
```

`npx` downloads mermaid-cli (and a headless Chromium) on first use. If neither path works offline or in this environment, say rendering was unavailable rather than claiming the syntax was verified.

On a render error, fix the reported problem in **both** files and re-render. Continue only while a concrete error remains and the next change addresses it; respect any user-set round or budget limit.

### Step 4: Review the rendered PNG

Open the PNG (`ReadMediaFile`) and check it against the request:

- every requested component and label is present and correct;
- each arrow has the intended source, target and direction;
- layout, text and data flow are readable at the intended viewing size;
- `.mmd` holds raw Mermaid and `.md` wraps the same code.

Fix concrete semantic or readability problems in both files, re-render, and re-check the affected area. Stop when the diagram meets the request and no material issue remains — do not iterate for a score or cosmetic preference. If a material issue remains at the limit, or rendering was unavailable, report it.

### Step 5: Report

List `figures/<name>.mmd`, `figures/<name>.md` and `figures/<name>.png` (if rendered), the re-render command (`mmdc -i figures/<name>.mmd -o figures/<name>.png`), and any unresolved issue.

## Layout for `architecture-beta`

Treat the diagram as an invisible grid and route edges through `junction` nodes to control placement instead of connecting services directly:

```
junction j_lb_r
lb:R -- L:j_lb_r
junction j_scim_l
j_lb_r:T -- B:j_scim_l
j_scim_l:R --> L:scim
junction j_webapi_l
j_lb_r:B -- T:j_webapi_l
j_webapi_l:R --> L:webapi
```

For a component with no real relationship (a deploy tool, a monitor), anchor it with a junction and the `{group}` modifier so the layout does not imply a false edge:

```
junction j_acd_t
j_algolia_proc_b{group}:B -- T:j_acd_t
j_acd_t:B -- T:acd
```

## Academic style (paper/slide diagrams)

- White background; 3–5 coordinated colours, readable in grayscale (e.g. inputs `#10B981`, encoders `#2563EB`, fusion `#7C3AED`, outputs `#EA580C`).
- Left-to-right flow for pipelines; subtle background boxes for groups; similar components at similar sizes.
- Arrows dark (`#333333`), thick enough to survive printing, labelled with what flows, without crossings.
- No rainbow palettes, hairline arrows, shadows, 3D effects or decorative icons; text large enough to read when printed.

## Math labels (KaTeX)

Mermaid ≥ 10.9 renders KaTeX in **flowchart** labels (nodes and edges) and **sequence** diagrams (participants, messages, notes). Use it when the request involves formulas, Greek letters, sub/superscripts or matrices; otherwise use plain text.

- Wrap math in `$$…$$` **inside a quoted label**: `A["$$x^2$$"] -->|"$$\sqrt{x+3}$$"| B("$$\frac{1}{2}$$")`.
- Mix text and math: `layer1["Linear layer $$W_1 x + b_1$$"]`; use `\text{}` for words inside math.
- Break long formulas with `\\` or simplify; verify the render, since some KaTeX may not display in every environment.

```
flowchart TD
    Q["$$Q \in \mathbb{R}^{n \times d_k}$$"]
    K["$$K \in \mathbb{R}^{n \times d_k}$$"]
    V["$$V \in \mathbb{R}^{n \times d_v}$$"]
    scores["$$\frac{QK^T}{\sqrt{d_k}}$$"]
    softmax["$$\text{softmax}(\cdot)$$"]
    weighted["$$\alpha V$$"]
    output["$$\text{Attention}(Q,K,V)$$"]
    Q --> scores
    K --> scores
    scores --> softmax
    softmax --> weighted
    V --> weighted
    weighted --> output
```
