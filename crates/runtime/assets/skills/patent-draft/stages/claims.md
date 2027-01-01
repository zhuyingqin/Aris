# Stage: `claims` — Claims Drafting

Claims define the legal scope; everything else supports them.

## Inputs

`patent/INVENTION_DISCLOSURE.md`, `patent/PRIOR_ART_REPORT.md`,
`patent/NOVELTY_ASSESSMENT.md` (suggested amendments), target jurisdiction.
Load the format file(s) for the jurisdiction (`../shared-references/patent-format-*.md`).

## Constants

- `CLAIM_STYLE = auto` — CN two-part (其特征在于), EP two-part (characterised in that), US open (comprising). `ALL` → separate CN, US and EP sets.
- `MIN_INDEPENDENT_CLAIMS = 2` (typically method + system; utility model: 1 apparatus claim).
- `MAX_TOTAL_CLAIMS = 20` (USPTO base fee).

## Step 1: Independent claims

For each category in the disclosure:

- **Method (broadest)**: preamble with category and purpose; the core inventive
  features; only as many known features as context needs; open transition
  ("comprising"/"包括"); elements separated by semicolons or lines; jurisdiction
  form (CN 前序部分 + 其特征在于 + 特征部分; US preamble + comprising; EP preamble +
  known features + characterised in that + inventive features).
- **System/apparatus**: mirror the method structurally (each step becomes a
  component or "module configured to…"), same known/inventive split.

Claims recite structural features or method steps only — not signals, detection
principles or measured results ("产生负脉冲信号" is a result; "所述开口谐振环的开口处
形成用于检测通过流体中颗粒物的间隙传感区域" is a feature).

Check each independent claim: single sentence (US/EP) or proper CN form;
antecedent basis ("a" then "the", "一个" then "所述"); no undefined relative terms;
no result-to-be-achieved limitation; preamble adds no needless limitation; every
element necessary; broadest scope defensible over the prior art — not broader,
not narrower.

## Step 2: Dependent claims

5–10 per independent claim that narrow core features (implementations,
parameters, ranges), cover preferred embodiments, give fallback positions and
cover alternatives. Each adds a real limitation, cites an earlier claim by number
and is useful on its own as a fallback. Forms: CN "根据权利要求X所述的[主题]，其特征在于…";
US "The [method] of claim X, wherein…" (multiple dependents use "or" only);
EP "The [method] according to claim X, characterised in that…".

CN numbering is continuous 1, 2, 3, … with independent and dependent claims
intermixed (claim 1 product, 2–3 depend on 1, 4 method, 5 depends on 4), never
grouped by type.

## Step 3: Claim-to-specification map

| Claim element | Must be described in spec | Reference numeral |
|---|---|---|

Elements without support become requirements for the `embodiments`/`spec` stages.

## Step 4: Examiner review and revision

```
LlmReview:
  prompt: |
    You are a senior patent examiner at the [USPTO/CNIPA/EPO].
    Files: patent/CLAIMS.md (draft), patent/PRIOR_ART_REPORT.md, patent/INVENTION_DISCLOSURE.md.
    For each claim check: clarity (112(b)/Art 84); written-description support;
    anticipation (102/Art 54); obviousness (103/Art 56); breadth of independent
    claims; value of dependent claims as fallbacks; antecedent basis;
    functional/result language. For each issue give claim and element, the
    problem with the statute, and a fix. Give a PATENTABILITY SCORE 1-10.
```

Fix CRITICAL (anticipation, obviousness, indefiniteness), then MAJOR (scope,
support, weak fallbacks), then MINOR (antecedent basis, form). Re-review with a
fresh call that quotes the previous findings, up to `MAX_REVISION_ROUNDS`.

## Step 5: Output — `patent/CLAIMS.md`

Independent claims, dependent claims ("Claim 2 (depends on 1)"), a summary table
`| Claim | Type | Depends on | Key limitation | Prior-art avoidance |`, and the
examiner review summary with how each finding was addressed.
