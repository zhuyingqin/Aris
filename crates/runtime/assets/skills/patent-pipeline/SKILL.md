---
name: patent-pipeline
description: "Full patent pipeline: prior art → novelty → claims → specification → examiner review → CN/US/EP filing drafts (invention or utility model). Use for \"写专利\", \"专利申请\", \"patent pipeline\", \"draft patent\"."
argument-hint: "[invention-description — jurisdiction]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, Agent, Skill
---

# Patent Pipeline: From Invention to Filing Drafts

Draft a complete patent application based on: **$ARGUMENTS**

This skill only orchestrates. Each procedure has one owner:

| Owner | Does |
|---|---|
| `/patent-novelty` | `search` → `PRIOR_ART_REPORT.md`; `assess` → `NOVELTY_ASSESSMENT.md` |
| `/patent-draft` | `structure` → `claims` → `figures` → `embodiments` → `spec` → `review` → `format`, and the rules that hold for every stage |
| `/patent-disclosure-skill` | Chinese-practice work outside this pipeline: 专利挖掘与交底书, 交底书 → 申请文件四件套 (with Word/figure tooling), CNIPA 著录检索, 专利解读, 审查意见答复 |

Any stage can be re-run alone, e.g. `/patent-draft "patent/" — stage: claims`.
Patents protect an invention's legal scope; they do not report results. This is
the patent track beside the publish (`/paper-writing`) and funding
(`/grant-proposal`) tracks after `/idea-discovery`.

## Constants

- **JURISDICTION = `CN`** — `CN` (CNIPA), `US` (USPTO), `EP` (EPO) or `ALL`.
- **PATENT_TYPE = `invention`** — or `utility_model` (实用新型).
- **LANGUAGE = `auto`** — CN → Chinese, US/EP → English.
- **OUTPUT_DIR = `patent/`**, **OUTPUT_FORMAT = `markdown`** (`docx` for filing drafts).
- **MAX_REVIEW_ROUNDS = 2**. Reviewer: the one configured in SomniQ Settings via `LlmReview`.
- **AUTO_PROCEED = false** — patents need inventor judgment; wait at each 🚦
  checkpoint unless the user asks for an autonomous run. Stage skills inherit
  this and wait at their own checkpoints too.

> 💡 `/patent-pipeline "invention — US, utility model"` · `/patent-pipeline "invention — ALL, language: Chinese"`

| | Invention (发明专利) | Utility model (实用新型, CN only) |
|---|---|---|
| Protection | 20 years | 10 years |
| Subject matter | Methods, systems, products, compositions, processes | Shape, structure or their combination |
| Examination | Substantive | Formal only |
| Inventive step | High (创造性) | Lower |
| Typical grant time | CN 2–4 y, US 2–3 y, EP 3–5 y | 6–8 months |
| Claims | Method + system + product | Apparatus/device only |

## State

Write `patent/PATENT_STATE.json` after every phase (`phase`, `jurisdiction`,
`patent_type`, `language`, `invention_title`, `claims_count`, `status`,
`timestamp`). On start: absent or `completed` → fresh; `in_progress` < 24 h →
resume from the saved phase (re-read the outputs); older → fresh.

## Workflow

### Phase 0: Inputs

Detect jurisdiction ("中国" → CN, "USPTO" → US, "EPO" → EP, "ALL"), patent type
("实用新型" → utility_model) and overrides. Read whatever exists:
`INVENTION_BRIEF.md`, `IDEA_REPORT.md` (extract the patentable aspects),
`refine-logs/FINAL_PROPOSAL.md`, `NARRATIVE_REPORT.md`, and user figures (PNG, JPG,
SVG, PDF). A conversational description is turned into
`patent/INVENTION_BRIEF.md`. With no description at all, ask the user to describe
the invention or fill in the brief; with no figures, plan which drawings are
needed.

If the user really wants a Chinese 交底书 first, or already has one and wants the
四件套, use `/patent-disclosure-skill` instead of this pipeline.

### Phase 1: Prior art and novelty

```
/patent-novelty "patent/INVENTION_BRIEF.md"
```

🚦 Show: patent and non-patent references found, the closest prior art and why,
the verdict (PATENTABLE / PATENTABLE WITH AMENDMENTS / NOT PATENTABLE) and key
risks. "go" → Phase 2; adjustments → refine the scope and re-check; "stop" → save
to `patent/DRAFT_NOTES.md`.

### Phase 2: Structure and claims

```
/patent-draft "patent/INVENTION_BRIEF.md" — stage: structure
/patent-draft "patent/INVENTION_DISCLOSURE.md" — stage: claims
```

🚦 Show: core inventive concept, claim categories, independent + dependent count,
the first ~50 words of claim 1, and the examiner score. Claims define the legal
scope — wait for approval or changes ("broaden claim 1", "more dependents").

### Phase 3: Specification

```
/patent-draft "patent/CLAIMS.md" — stage: figures        # only with user figures
/patent-draft "patent/CLAIMS.md" — stage: embodiments
/patent-draft "patent/CLAIMS.md" — stage: spec
```

🚦 Show: title, sections, embodiment count, numerals mapped, abstract length vs
the jurisdiction limit, claim-support status. Wait.

### Phase 4: Examiner review

```
/patent-draft "patent/" — stage: review
```

Record the round scores in `PATENT_STATE.json`.

### Phase 5: Filing format

```
/patent-draft "patent/" — stage: format
```

Outputs under `patent/output/CN|US|EP/`: claims (权利要求书 / Claims), description
(说明书 / Specification / Description) and abstract (说明书摘要 / Abstract), plus a
US ADS skeleton.

**Final report**: title, jurisdiction, type, language, claim counts; a score table
(prior-art completeness, novelty verdict, examiner rounds 1–2, final); output file
table; next steps — attorney review, professional prior-art search (this one is
preliminary), formal drawings if needed, filing, expected examination time.
Set `status: "completed"`.

Never fabricate prior art or patent numbers anywhere in the pipeline; the output
is a set of drafts for attorney review. Drafting rules live in `/patent-draft`.
