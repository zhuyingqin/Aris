# Stage: `figures` — Figure Descriptions and Reference Numerals

Describe the figures the user already has and assign reference numerals. This
stage never draws or modifies figures (data plots are `/paper-figure`'s job).

## Inputs

User figures (PNG, JPG, SVG, PDF) in `patent/figures/`, `figures/` or the project
root, plus any listed in the brief or disclosure; `patent/INVENTION_DISCLOSURE.md`;
`patent/CLAIMS.md`.

## Steps

1. **Discover** the figures and list their paths. Figures the claims need but the
   user has not provided → `[MISSING FIGURE: <what it must show>]`.
2. **Analyse** each image (open it with `read_file`): components, connections, and
   step order for flowcharts/sequences.
3. **Assign numerals** by series — FIG. 1 → 100–199, FIG. 2 → 200–299, … A
   component shown in several figures keeps its first numeral. Every component
   gets one.
4. **Drawing descriptions (附图说明)**, one sentence each, consistent form:
   - CN: "图1是[发明名称]的系统结构示意图；图2是[发明名称]的方法流程图；"
   - US/EP: "FIG. 1 is a block diagram illustrating the system architecture according to one embodiment;"
5. **Cross-check claims**: every claim element maps to a figure and numeral, else
   flag `[MISSING NUMERAL: <component> in FIG. X]` or a missing figure.

## Output

- `patent/figures/figure_descriptions.md` — per figure, a formal paragraph using its numerals.
- `patent/figures/numeral_index.md` — `| Numeral | Component | Figure(s) | Claim element |`
  (e.g. `100 | System | FIG. 1 | Claim X preamble`, `202 | Receiving step | FIG. 2 | Claim 1, step 1`),
  plus the claim-coverage table with `Covered` / `[MISSING]`.
