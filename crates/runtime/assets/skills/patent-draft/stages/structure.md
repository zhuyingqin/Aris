# Stage: `structure` — Invention Disclosure

Decompose a raw invention into a formal disclosure.

## Inputs

`$ARGUMENTS`, `patent/INVENTION_BRIEF.md`, `patent/PRIOR_ART_REPORT.md`,
`patent/NOVELTY_ASSESSMENT.md` (whichever exist).

## Step 1: Problem-Solution-Advantage

- **Technical problem (要解决的技术问题)** — derived from the prior-art
  deficiencies in `NOVELTY_ASSESSMENT.md`; technical, not commercial or social:
  "how to [technical objective] given [technical constraint]".
- **Technical solution (技术方案)** — the mechanism, not the result, at the level
  of the intended claim scope; mark which features are known and which inventive.
- **Advantages (有益效果)** — effects that follow from the inventive features,
  argued structurally ("由于采用了…结构，因此…").

## Step 2: Decomposition

| Layer | Definition | Becomes |
|---|---|---|
| Core inventive concept (核心发明构思) | Minimal feature set that makes it patentable — remove one and it is no longer novel | Independent claims |
| Supporting features (支撑性特征) | Make it work well in practice; each independently valuable | Dependent claims |
| Optional features (可选特征) | Parameters, alternatives, implementation details | Embodiments |

## Step 3: Claim categories

Method/process (steps), system/apparatus (components), product (physical
structure), computer-readable medium (software, US), product-by-process (structure
hard to define). Utility models: apparatus only.

## Step 4: Drawing plan

| Figure | Type | Shows | Supports claim elements |
|---|---|---|---|
| FIG. 1 | Block diagram | System architecture | System claim components |
| FIG. 2 | Flowchart | Method steps | Method claim steps |

Reference user figures if provided; otherwise list what is needed.

## Step 5: Dependency map

```
Independent claim 1 (method, broadest): core feature A, core feature B, known feature C (context)
  Claim 2 → narrows A;  Claim 3 → narrows B;  Claim 4 → on 2, adds optional D;  Claim 5 → alternative A
```

## Step 6: Review

```
LlmReview:
  prompt: |
    You are a patent attorney reviewing an invention disclosure.
    INVENTION: [Problem-Solution-Advantage]
    DECOMPOSITION: [core / supporting / optional features]
    CLAIM PLAN: [categories and hierarchy]
    Assess: 1) is the framework applied correctly; 2) is the core concept right —
    anything misplaced between core and supporting; 3) are the claim categories
    sufficient; 4) is the drawing plan adequate for enablement; 5) any claimable
    aspect missed?
```

## Step 7: Output — `patent/INVENTION_DISCLOSURE.md`

Sections: Title · Technical Problem · Technical Solution · Advantages · Feature
Decomposition (core / supporting / optional) · Claimable Subject Matter · Drawing
Plan · Dependency Map · Inventor Information · Target Jurisdiction · Review summary.
