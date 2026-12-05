# Stage: `review` — Examiner Review

Two rounds of review by an independent Reviewer acting as a **patent examiner**
(not a paper reviewer). The review is advisory; real prosecution may differ.

## Inputs

`patent/CLAIMS.md`, `patent/specification/`, `patent/figures/numeral_index.md`,
`patent/PRIOR_ART_REPORT.md`, `patent/INVENTION_DISCLOSURE.md`. Before calling the
Reviewer, identify the core inventive concept, claim scope, known prior art and
jurisdiction so the request names them.

## Round 1 — office action

```
LlmReview:
  prompt: |
    You are a senior patent examiner at the [USPTO/CNIPA/EPO]. Examine this
    application and issue a detailed office action.
    Files: patent/CLAIMS.md, patent/specification/*.md, patent/figures/numeral_index.md,
    patent/PRIOR_ART_REPORT.md.
    Standards: [US: 35 USC 101/102/103/112 | CN: Articles 22, 26 | EP: Articles 54, 56, 83, 84].
    Cover:
    1. Clarity (112(b)/Art 84): definite terms, functional language, antecedent basis.
    2. Written description: support for all claim scope.
    3. Enablement (112(a)/Art 83): can a POSITA practise it; missing algorithm or
       structure for functional claims.
    4. Novelty (102/Art 54): closest single reference; any anticipation.
    5. Non-obviousness (103/Art 56): combinations and motivation to combine.
    6. Claim scope: independent claims valuable; dependents meaningful fallbacks;
       any too broad or too narrow.
    7. Specification quality: subjective/relative/result language, numeral
       consistency, missing embodiments.
    Format: GROUNDS OF REJECTION per issue (cite statute), SUGGESTED AMENDMENTS,
    OVERALL PATENTABILITY SCORE 1-10.
```

## Fixes

- **CRITICAL** (102 rejection, 112 indefiniteness, missing enablement): fix before
  continuing — amend claims or add specification support.
- **MAJOR** (103 obviousness, weak scope, missing support): fix or argue.
- **MINOR** (language, numerals, form): fix if time permits, otherwise list.

Show each change as old → new with how it answers the objection.

## Round 2 — follow-up

A fresh `LlmReview` call that quotes the Round-1 office action, lists the changes
with rationale and points to the revised files, asking: are the rejections
overcome, did the amendments introduce new issues, what is the updated score,
what grounds remain?

## Output — `patent/PATENT_REVIEW.md`

Application summary; per round the office-action summary, an issue table
`| # | Type | Severity | Claim/Section | Issue | Citation | Fix applied |` and the
score; remaining issues; readiness checklist (CRITICAL resolved, MAJOR resolved or
argued, amendments supported, ready for `format`). Below 5/10 after Round 2,
recommend significant rework before filing.
