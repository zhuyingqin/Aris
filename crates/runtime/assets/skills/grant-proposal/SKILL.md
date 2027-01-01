---
name: grant-proposal
description: "Draft a grant proposal (KAKENHI, NSF, NSFC 面上/青年/优青/杰青, ERC, DFG, SNSF, ARC, NWO, generic) from research ideas and literature. Use for \"写基金\", \"基金申请\", \"科研費\", \"申請書\", \"grant proposal\"."
argument-hint: "[research-direction — grant-type] [— style-ref: <source>]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, SomniImage, Agent, Skill
---

# Grant Proposal: From Research Ideas to a Fundable Application

Draft a grant proposal based on: **$ARGUMENTS**

```
/literature-search → /novelty-check → aims + matrix → draft → panel review → revise → GRANT_PROPOSAL.md
```

This is the funding track beside the publish track: after `/idea-discovery`,
either implement and publish (`/experiment-bridge` → `/auto-review-loop` →
`/paper-writing`) or write this proposal first. A grant argues for **future
work** — feasibility and potential — not completed results.

## Constants

- **GRANT_TYPE = `KAKENHI`** — `KAKENHI`, `NSF`, `NSFC`, `ERC`, `DFG`, `SNSF`, `ARC`, `NWO`, `GENERIC`.
- **GRANT_SUBTYPE = `auto`** — e.g. KAKENHI `Start-up`/`Wakate`/`Kiban-B`; NSFC `Youth`/`Excellent-Youth`/`Distinguished`/`Overseas`/`Key`; NSF `CAREER`/`CRII`/`Standard`. Detected from the argument, else the agency's most common type.
- **OUTPUT_FORMAT = `markdown`** (`latex` on request), **OUTPUT_DIR = `grant-proposal/`**.
- **MAX_REVIEW_ROUNDS = 2**. Reviewer = the one configured in SomniQ Settings via `LlmReview` (omit `model`).
- **LANGUAGE = `auto`** — KAKENHI → Japanese, NSFC → Chinese, DFG → English or German, others → English.
- **AUTO_PROCEED = false** — proposals need PI judgment; wait at each 🚦 checkpoint unless the user asks for an autonomous run.

> 💡 `/grant-proposal "topic — NSF CAREER, latex output"` · `/grant-proposal "topic — NSFC Youth, language: English"`

## Optional: style reference (`— style-ref: <source>`)

Off unless passed. Then, before drafting:

```bash
STYLE_HELPER=""
for c in "$HOME/.config/SomniQ/tools/extract_paper_style.py" "${ARIS_CACHE_DIR:-.}/tools/extract_paper_style.py"; do
  [ -f "$c" ] && { STYLE_HELPER="$c"; break; }
done
[ -n "$STYLE_HELPER" ] || { echo "ERROR: extract_paper_style.py not found; --style-ref cannot be satisfied." >&2; exit 1; }
STYLE_STATUS=0
CACHE=$(python3 "$STYLE_HELPER" --source "<source>") || STYLE_STATUS=$?
case "$STYLE_STATUS" in
  0) ;;                                                    # use $CACHE/style_profile.md
  2) echo "warning: style-ref skipped (missing optional dep)" >&2 ;;
  *) echo "error: style-ref failed; aborting proposal" >&2 ; exit 1 ;;
esac
```

Sources: local TeX dir/file, PDF, arXiv id, http(s) URL (clone Overleaf projects
locally first). Use the profile only for paragraph length, figure budget and
citation density; the agency's mandated section order always wins. Never copy
prose, claims, vision statements or budget items from the reference (it may be
someone else's funded proposal), and never give it to the Reviewer.

## Agency specifications

| Agency | Sections | Review criteria | Norms |
|---|---|---|---|
| **KAKENHI** (JSPS) | 研究目的, 研究計画・方法, 準備状況, 人権の保護 (if applicable) | 学術的重要性, 独創性, 研究計画の妥当性, 研究遂行能力 | Sub-types 基盤 A/B/C, 若手, スタート支援, 国際共同, 学術変革, 挑戦的, DC1/DC2. Yearly milestones, budget woven into the plan, 社会的意義, concrete outputs, related KAKEN projects |
| **NSF** | Project Summary (1 p), Project Description (≤ 15 p), References, Biosketch, Budget Justification, Data Management Plan | Intellectual Merit, Broader Impacts | Standard, CAREER, CRII, RAPID, EAGER. Aim-based, preliminary data expected, concrete Broader Impacts, Results from Prior Support |
| **NSFC** (国自然) | 立项依据, 研究内容, 研究目标, 研究方案, 可行性分析, 创新性, 预期成果, 研究基础 | 科学意义, 创新性, 可行性, 研究队伍 | 面上 (scientific problem + accumulation); 青年 ≤35 (independence, potential); 优青 ≤38; 杰青 ≤45 (international-leading); 海外优青 (overseas record + return plan); 重点 (systematic depth). 国际前沿 positioning, detailed feasibility, the PI's own publications; 研究基础 is critical |
| **ERC** | Extended Synopsis (5 p), Part B2 (15 p) | Ground-breaking nature, Methodology, PI track record | Starting (2–7 y post-PhD), Consolidator (7–12), Advanced. High-risk/high-gain, WP/deliverable/milestone table, Gantt |
| **DFG** | State of the Art, Objectives, Work Programme, Bibliography, CV | Quality, Originality, Feasibility, PI qualification | English or German |
| **SNSF** | Summary, Research Plan, Timetable, Budget | Relevance, Originality, Feasibility, Track record | — |
| **ARC** | Project Description, Feasibility, Benefit, Budget | Research quality, Feasibility, Benefit to Australia | — |
| **NWO** | Summary, Proposed Research, Knowledge Utilisation | Quality, Innovative character, Knowledge utilisation | — |
| **GENERIC** | User-supplied: `— GENERIC, sections: Background\|Methods\|Impact, language: English` | User-supplied | — |

## State

Write `grant-proposal/GRANT_STATE.json` at the end of every phase
(`phase`, `grant_type`, `grant_subtype`, `language`, `gap_statement`,
`aims_count`, `status`, `timestamp`). On start: absent or `completed` → fresh;
`in_progress` < 24 h → resume (re-read `GRANT_PROPOSAL.md`, `GRANT_REVIEW.md`);
older → fresh. Set `completed` at the end.

## Workflow

### Phase 0: Inputs and context

Parse the direction, grant type ("科研費" → KAKENHI, "国自然"/"基金" → NSFC, …),
sub-type ("若手", "青年", "CAREER", "优青", …) and overrides. Read whatever exists:
`idea-stage/IDEA_REPORT.md` (or `./IDEA_REPORT.md`), `refine-logs/FINAL_PROPOSAL.md`,
`refine-logs/EXPERIMENT_PLAN.md`, `review-stage/AUTO_REVIEW.md` (prior review
feedback strengthens feasibility), `NARRATIVE_REPORT.md`/`STORY.md`, literature
notes, and the PI's publication list (`publications.md`, `cv.md`, `bio.md`,
`CV.pdf`). No idea at all → suggest `/idea-discovery`. No publication list →
`[TODO: Add publications]` in the PI section.

### Phase 1: Literature and positioning

1. Reuse an existing survey, else run `/literature-search "$ARGUMENTS"`.
2. Find funded projects in the area with WebSearch: KAKEN (kaken.nii.ac.jp), NSF
   Award Search (nsf.gov/awardsearch), NSFC funded-project listings, or general
   search for other agencies. Note competing groups.
3. `/novelty-check "[proposed gap]"` to confirm the gap is real.
4. Write the gap statement — the most important sentence in the proposal:
   "Despite progress in [X], [gap] remains unaddressed because [reason]. This
   proposal addresses it by [approach], which will [impact]."

🚦 Show key findings, competing funded projects and the gap statement; ask
whether the positioning is right. "go" → Phase 2; adjustments → refine and
re-present; "stop" → save to `grant-proposal/DRAFT_NOTES.md`.

### Phase 2: Aims and structure

1. **2–4 specific aims**, each independently valuable (if one fails the others
   still publish), logically connected, mapped to concrete deliverables, and
   feasible in budget and time.
2. **Claims–aims–evidence matrix**:

   | Aim | Key claim | Preliminary evidence | Proposed validation | Risk | Deliverable |
   |---|---|---|---|---|---|

3. **Narrative arc**: Problem → Why now → What we propose → Why it will work
   (pilot data, track record, team) → What we will deliver. (Not the paper arc
   Problem → Method → Results.)
4. **Timeline**: year-by-year (or by quarter) tasks and expected outputs.
5. **Structural review** — `/research-review` with the gap, aims, matrix and
   timeline, persona "[GRANT_TYPE] review panelist": aim independence, arc, risks,
   timeline realism, the single biggest panel concern, ranked fixes. Apply them.

🚦 The most important checkpoint — structure decides everything downstream. Show
gap, aims with risk, timeline and reviewer points. "go" → Phase 3; structural
changes → redesign; "back" → Phase 1; "stop" → save notes.

### Phase 3: Drafting

Write complete prose in the agency's language and tone into
`grant-proposal/GRANT_PROPOSAL.md`, in this order:

1. Specific Aims / Research Objective (write first, refine last)
2. Background / Significance / State of the art
3. Research plan / Methods, per aim, with feasibility arguments
4. Figures
5. Timeline and milestones
6. PI qualification / preparation status
7. Budget justification — narrative only, amounts as `[AMOUNT]`
8. Broader Impacts / societal significance where required

Pull content from the idea, proposal and literature files; cite with keys for the
bibliography. Use `[TODO]` only for PI-specific facts and `[Figure N: …]` where a
figure goes.

**Agency style:**

- **KAKENHI**: formal である調; 「」 for quotations; 研究の学術的背景 → 研究期間内に何をどこまで明らかにするか → 本研究の学術的な特色・独創性; explicit 年次計画; 社会的意義; related KAKEN projects.
- **NSF**: direct English, bold aim headings, a preliminary-data paragraph per aim, concrete outreach/broadening-participation plans, Results from Prior Support when applicable.
- **NSFC**: formal academic Chinese; 立项依据 at 国际前沿; numbered 创新点; 研究基础 cites the PI's own work; 可行性分析 covers technique, team, time and equipment.
- **ERC**: high-risk/high-gain narrative; a self-contained Extended Synopsis; work-package table with deliverables and milestones; Gantt.

**Figures.** 🚦 Offer, then make only those the user picks: (1) overview diagram
of aims, shared resources and outputs (the most important); (2) method or
experimental-paradigm schematic; (3) timeline Gantt. Use `/latex-diagrams`
(TikZ) or matplotlib/SVG for diagrams and Gantt charts (`grant-proposal/figures/`);
`SomniImage` only for illustrative scenes, never for data.

### Phase 4: Panel review

Write `grant-proposal/review_bundle_round_1.md` with the agency criteria (from the
table above), the instructions below and the path to
`grant-proposal/GRANT_PROPOSAL.md`, then keep the call short so the Reviewer reads
the files itself:

```
LlmReview:
  prompt: |
    Read the grant review bundle at grant-proposal/review_bundle_round_1.md and the
    proposal it points to, and follow its instructions.
```

Bundle instructions: act as a [GRANT_TYPE] [GRANT_SUBTYPE] panelist using the
official criteria; per section give a 1–5 score, strongest aspect, most critical
weakness and an actionable fix; overall: fund? (Yes / Yes with revisions / No),
the single most impactful change, any fatal flaw.

For round N, write `review_bundle_round_N.md` with the change log, the changed
sections and the earlier review's CRITICAL/MAJOR items, and ask whether they are
resolved, in the same format. Save all reviews to `grant-proposal/GRANT_REVIEW.md`.

If `LlmReview` is unavailable, record `REVIEW_UNAVAILABLE` in `GRANT_REVIEW.md`
and label the proposal an unreviewed draft.

### Phase 5: Revision and output

Classify feedback as CRITICAL (fatal), MAJOR (fix before submission) or MINOR;
fix CRITICAL and MAJOR, then re-review up to `MAX_REVIEW_ROUNDS`.

```
grant-proposal/
├── GRANT_PROPOSAL.md        # or main.tex + sections/{aims,background,research_plan,timeline,pi_qualification,budget}.tex for latex
├── GRANT_REVIEW.md
├── GRANT_STATE.json
├── figures/
└── references.bib
```

Before declaring done, check: every agency-required section present; gap
statement early; aims independent and connected; yearly milestones and
deliverables; PI section filled or `[TODO]`; budget amounts `[AMOUNT]`; language
matches the agency; no `[TODO]` other than PI facts; references real (uncertain
ones marked `[VERIFY]`); CRITICAL and MAJOR feedback addressed.

🚦 Final summary: type, language, aims, years, review score, output path; remind
the user to add publications, fill `[AMOUNT]` and personal `[TODO]`s; offer
"figures", "review again", "latex" or "done".

## Rules

- **No fabricated budgets, PI facts or citations.** Amounts stay `[AMOUNT]`;
  missing publications stay `[TODO: Add publications]`; references come from the
  literature search.
- **Make the panel's job easy**: bold key sentences, numbered lists, the agency's
  expected elements (KAKENHI 社会的意義, NSF Broader Impacts, NSFC 国际前沿) — their
  absence is a red flag.
- **Preliminary data de-risks**: include pilot results, datasets and prior
  publications that show feasibility.
- If a large write fails, write the file in chunks with `bash` heredocs without
  asking.
- Outputs follow `../shared-references/output-versioning.md`,
  `../shared-references/output-manifest.md` and `../shared-references/output-language.md`.

## Parameters

| Parameter | Default | Passed to |
|---|---|---|
| `grant type` / `grant subtype` | KAKENHI / auto | — |
| `output format` | markdown | — |
| `language` | auto | — |
| `max review rounds` | 2 | — |
| `sources`, `arxiv download` | all, false | `/literature-search` |
| `auto proceed` | false | — |
