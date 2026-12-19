# Stage: `format` — Jurisdiction Filing Compilation

Compile the finished application into filing format. This stage reformats only —
claim content is identical across jurisdictions and is never changed here.
Section order, claim forms and limits come from
`../shared-references/patent-format-cn.md`, `patent-format-us.md` and
`patent-format-ep.md`.

## Inputs

`patent/CLAIMS.md`, `patent/specification/*.md`, `patent/figures/`,
`patent/INVENTION_DISCLOSURE.md` (metadata). `JURISDICTION` `CN`, `US`, `EP` or
`ALL` decides which outputs are produced.

## CN → `patent/output/CN/`

- **权利要求书.md** — "1. 一种…，其特征在于…" / "2. 根据权利要求1所述的…，其特征在于…";
  continuous numbering; correct 所述 / 包括 usage.
- **说明书.md** — 发明名称, 技术领域, 背景技术, 发明内容 (技术问题 / 技术方案 / 有益效果),
  附图说明, 具体实施方式.
- **说明书摘要.md** — ≤ 300 characters, most representative claim.
- `docx`: python-docx, 宋体 body, 黑体 headings, margins 上下 2.54 cm / 左右 3.17 cm.
  For CN docx with formulas and figures, `/patent-disclosure-skill`'s
  `md_to_docx.py` is an alternative.

## US → `patent/output/US/`

- **claims.md** — sequential numbering, "1. A method for …, comprising:",
  "2. The method of claim 1, wherein …", antecedent basis checked.
- **specification.md** — Title, Cross-Reference (if any), Field, Background,
  Brief Summary, Brief Description of the Drawings, Detailed Description; "FIG. 1".
- **abstract.md** — ≤ 150 words.
- **ads_template.md** — Application Data Sheet skeleton (title, inventor
  placeholders, application type, entity status).

## EP → `patent/output/EP/`

- **claims.md** — two-part form (Rule 43(1)); every independent claim has
  "characterised in that".
- **description.md** — Rule 42 order: Title, Technical Field, Background Art,
  Disclosure of the Invention, Brief Description of Drawings, Description of
  Embodiments, Reference Signs List (mandatory).
- **abstract.md** — ~150 words.

## Consistency check and summary

Every claim present in every format with consistent numbering; numerals match the
specification; no format-specific rule violated; Chinese for CN, English for
US/EP; abstract limits verified. Write `patent/output/OUTPUT_SUMMARY.md` with a
per-jurisdiction file table (`| File | Description | Status |`) and this
checklist. If `docx` is requested and python-docx is missing, fall back to
markdown and say so.
