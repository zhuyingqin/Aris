# Stage: `spec` — Specification Writing

Write the remaining specification sections. The specification supports the
claims; it is not a paper. Section rules and language rules are in
`../shared-references/patent-writing-principles.md`; per-jurisdiction phrasing,
order and limits in `../shared-references/patent-format-cn.md`, `patent-format-us.md` and
`patent-format-ep.md`.

## Inputs

`patent/CLAIMS.md` (primary), `patent/INVENTION_DISCLOSURE.md`,
`patent/PRIOR_ART_REPORT.md` (for the background), `patent/figures/`.

## Sections (`patent/specification/`)

1. **`title.md` (发明名称)** — matches the broadest claim; no trademarks, "new",
   "improved" or "novel"; CN "一种[领域]的[技术主题]", typically < 25 characters.
2. **`technical_field.md` (技术领域)** — 1–2 paragraphs: "The present invention
   relates to [field], and more particularly to [area]." / "本发明涉及[技术领域]，具体涉及[具体领域]。"
3. **`background.md` (背景技术)** — not a literature review: the closest prior
   approaches (2–3 paragraphs) and their specific technical deficiencies; never
   concede the prior art is better; cite patent numbers only for known prior art.
4. **`summary.md` (发明内容)** — mirrors the disclosure:
   - 技术问题: "本发明要解决的技术问题是…"
   - 技术方案: "为解决上述技术问题，本发明采用的技术方案是：…" — supports every claim
     element, starting from the broadest claim; no formulas, derivations or circuit
     models here (they go in 具体实施方式).
   - 有益效果: "本发明的有益效果是：…" — qualitative, derived from structure; no
     numerical results.
5. **`drawings_description.md` (附图说明)** — from the `figures` stage (run it now
   if the user has figures and it has not run); with no figures, describe the
   figures the claims need.
6. **`detailed_description.md` (具体实施方式)** — from the `embodiments` stage (run
   it now if missing).
7. **`abstract.md` (摘要)** — field, problem, core solution, key advantage; CN
   ≤ 300 characters with the most representative claim; US ≤ 150 words with no
   legal phrasing; EP ~150 words with no statements of merit.

## Claim support check

| Claim | Element | Section | Paragraph | Numeral |
|---|---|---|---|---|

Add description for any unsupported element before review.

## Review

```
LlmReview:
  prompt: |
    You are a patent examiner reviewing a specification for completeness.
    Files: patent/CLAIMS.md and patent/specification/*.md.
    Check: 1) written-description support for every claim element; 2) enablement
    for a POSITA; 3) numeral consistency between figures and text; 4) subjective,
    undefined relative or result-to-be-achieved language; 5) claim features that
    need another embodiment; 6) whether background deficiencies are technical and
    specific.
```

## Output

`patent/specification/SPECIFICATION_INDEX.md`: a section table
`| Section | File | Word count | Status |` and a claim-support table
`| Claim | Elements supported | Elements missing |`.
