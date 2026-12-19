---
name: patent-draft
description: "Write a patent application stage by stage: disclosure, claims, figures, embodiments, spec, examiner review, CN/US/EP format. Use for \"撰写权利要求\", \"撰写说明书\", \"附图说明\", \"draft claims\"."
argument-hint: "[input-path] [— stage: structure|claims|figures|embodiments|spec|review|format]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, Agent
---

# Patent Draft: Stage-by-Stage Application Writing

Write the requested part of a patent application: **$ARGUMENTS**

Each stage reads the previous stage's artifact and writes its own.
`/patent-pipeline` runs all seven with checkpoints; call this skill directly to
run or redo one stage.

## Stages

| `— stage:` | Does | Reads | Writes |
|---|---|---|---|
| `structure` | Problem-Solution-Advantage, core/supporting/optional features, claim plan | `INVENTION_BRIEF.md`, `PRIOR_ART_REPORT.md`, `NOVELTY_ASSESSMENT.md` | `patent/INVENTION_DISCLOSURE.md` |
| `claims` | Claims hierarchy — the legal scope | `INVENTION_DISCLOSURE.md`, `PRIOR_ART_REPORT.md` | `patent/CLAIMS.md` |
| `figures` | Reference numerals and 附图说明 for the user's figures | user figures, `CLAIMS.md` | `patent/figures/figure_descriptions.md`, `numeral_index.md` |
| `embodiments` | Detailed description (how to make and use) | `CLAIMS.md`, `numeral_index.md` | `patent/specification/detailed_description.md` |
| `spec` | Remaining specification sections + claim-support check | `CLAIMS.md`, `INVENTION_DISCLOSURE.md` | `patent/specification/*.md` |
| `review` | Examiner-style review, 2 rounds | `patent/` | `patent/PATENT_REVIEW.md` |
| `format` | CN / US / EP filing format | `patent/` | `patent/output/<JURISDICTION>/` |

Without `— stage:`, infer it from the arguments and from which artifacts exist
(no disclosure → `structure`; disclosure but no claims → `claims`; and so on down
the table), and say which stage you inferred.

## Reading a stage

Each stage's procedure is its own file, so only the running stage enters
context. Read `${ARIS_CACHE_DIR}/skills/patent-draft/stages/<stage>.md` (a user
copy under `~/.config/SomniQ/skills/patent-draft/stages/` takes precedence) and
follow it:

- `${ARIS_CACHE_DIR:-.}/skills/patent-draft/stages/structure.md`
- `${ARIS_CACHE_DIR:-.}/skills/patent-draft/stages/claims.md`
- `${ARIS_CACHE_DIR:-.}/skills/patent-draft/stages/figures.md`
- `${ARIS_CACHE_DIR:-.}/skills/patent-draft/stages/embodiments.md`
- `${ARIS_CACHE_DIR:-.}/skills/patent-draft/stages/spec.md`
- `${ARIS_CACHE_DIR:-.}/skills/patent-draft/stages/review.md`
- `${ARIS_CACHE_DIR:-.}/skills/patent-draft/stages/format.md`

If none resolves, the bundled assets did not extract: say so and stop.

## Constants

- `JURISDICTION = auto` — inherited from `/patent-pipeline` or detected: `CN`, `US`, `EP`, `ALL`.
- `PATENT_TYPE = invention` — or `utility_model` (实用新型).
- `LANGUAGE = auto` — CN → Chinese, US/EP → English.
- `OUTPUT_DIR = patent/`; `OUTPUT_FORMAT = markdown` (`docx` for filing drafts).
- `MAX_REVISION_ROUNDS = 3` per stage.
- Reviewer: the one configured in SomniQ Settings, via `LlmReview` (omit `model`).

## References

- `../shared-references/patent-writing-principles.md` — written description,
  enablement, antecedent basis, language rules, numeral convention, pitfalls.
- `../shared-references/patent-format-cn.md`, `patent-format-us.md`,
  `patent-format-ep.md` — claim forms, section order, word limits per
  jurisdiction. Load only the ones the stage needs.

## Rules for every stage

Stage files add their own rules; these are stated only here.

- **Claims are the point.** Specification, figures and abstract exist to support
  and enable the claims.
- **No empirical content anywhere** — no results, accuracy, detection rates,
  response times or performance comparisons. A patent teaches how to make and use,
  not how well it performs.
  - WRONG: "传感器对直径超过150μm的金属颗粒实现了100%的检测精度"
  - RIGHT: "当不锈钢颗粒通过间隙传感区域时，谐振频率下降。颗粒直径越大，频率偏移幅度越大。"
- **One term, one numeral, per concept**, throughout the application.
- **Never fabricate** prior art, patent numbers, citations or embodiments; every
  element comes from the invention or the user's materials. Mark uncertain
  references `[VERIFY]`.
- **No subjective language** ("excellent", "superior", "novel", "improved").
- **Utility model (实用新型)**: CN only, apparatus/device claims only — no method
  or product-by-process claims.
- **Never mix jurisdiction formats** (no "其特征在于" in US claims).
- **Drafts for attorney review**, not filings.
- **Review independence**: if `LlmReview` is unavailable, record
  `REVIEW_UNAVAILABLE` in the stage output and continue only as an explicitly
  unreviewed draft — never substitute your own judgement as the review.
- If a large `write_file` fails, write in chunks with a `bash` heredoc.
