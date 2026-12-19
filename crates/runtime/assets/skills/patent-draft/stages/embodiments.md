# Stage: `embodiments` — Detailed Description

Embodiments teach a person skilled in the art (POSITA) how to make and use the
invention without undue experimentation. An embodiment is a recipe, not a test
report.

## Constants

- `MIN_EMBODIMENTS = 1`, `MAX_EMBODIMENTS = 3` (more strengthen enablement).
- `EMBODIMENT_STYLE = detailed` (or `outline`).

## Inputs

`patent/INVENTION_DISCLOSURE.md`, `patent/CLAIMS.md`, user figures,
`patent/figures/numeral_index.md` if present.

## Step 1: Plan

| Embodiment | Covers claims | Type | Key variations |
|---|---|---|---|
| 1 | 1, X | Best mode / preferred (required for US) | primary implementation |
| 2 | 2, 3 | Alternative | other parameters/materials |

## Step 2: Write

- Open with "In one embodiment, …".
- **Method**: each step in order with numerals ("As shown in FIG. 2, at step 202,
  the processor 102 receives the input data…"), parameters, ranges, conditions and
  each decision point.
- **System/apparatus**: each component, its connections, then its operation step
  by step ("Referring to FIG. 1, the system 100 comprises a processor 102, …").
- **Variations** support broader claim reading: "In some embodiments, the
  processor 102 may be a GPU, an FPGA, or an ASIC."; "Other values within [X, Y]
  are also contemplated." Frame parameters as exemplary, not limiting.
- **Software/algorithm inventions**: algorithmic description or pseudocode (not
  source code), flowchart tied to figures, data structures, interfaces.

Numerals: first mention "the processor (102)" (CN: "印刷电路板（101）"), afterwards
"the processor 102"; numbers match the figure series and the numeral index.

## Converting a paper into an embodiment

Take only what was built, the materials/parameters used and how it operates.
Drop test methodology, repeated experiments, calibration or accuracy evaluation,
comparisons with reference methods, results tables and measurement graphs — and
do not copy experimental sections verbatim. Describe behaviour qualitatively
("颗粒直径越大，频率偏移幅度越大"), never as measured performance.

## Step 3: Claim support check

| Claim element | Embodiment | Numeral | Paragraph |
|---|---|---|---|

Add description for any element without support.

## Output

`patent/specification/detailed_description.md` — self-contained embodiments that
cross-reference each other for alternatives.
