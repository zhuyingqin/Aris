---
name: research-refine
description: 'Turn a vague research direction into a problem-anchored, focused, implementable method plan via iterative independent review. Use for "refine my approach", "帮我细化方案", "打磨idea", "细化研究方案".'
argument-hint: "[PROBLEM: ... | APPROACH: ...]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LibraryRetrieve, LiteratureSearch, WebSearch, WebFetch, LlmReview
---

# Research Refine: Problem-Anchored Method Refinement

Refine and concretize: **$ARGUMENTS**

Use this when the problem is visible but the technical route is fuzzy. The goal
is a **problem → focused method → minimal validation** document concrete enough
to implement, sharp enough to be a paper, and current enough for the
foundation-model era. It is not a bloated proposal or a benchmark shopping list.

Principles, applied in every round:

1. **Keep the original problem.** Freeze a Problem Anchor and copy it verbatim
   into every proposal and refinement.
2. **The smallest adequate mechanism wins.** Prefer reuse of strong existing
   backbones over invention; add only what the bottleneck requires.
3. **One paper, one dominant contribution**, plus at most one supporting one.
4. **Modern leverage is a prior, not a decoration.** Use LLM / VLM / diffusion /
   RL / distillation / inference-time scaling when it fits the bottleneck, with
   a concrete role; never as a buzzword.

```
Phase 0  freeze Problem Anchor
Phase 1  ground in papers → technical gap → sharpest route → initial proposal
Phase 2  independent review (LlmReview)
Phase 3  anchor + simplicity check → revise → full rewritten proposal
Phase 4  re-review; repeat 3–4 while a substantive issue remains (≤ MAX_ROUNDS)
Phase 5  final proposal, review summary, report  →  /experiment-plan
```

## Constants

- **MAX_ROUNDS = 5** review/revise rounds.
- **SCORE_THRESHOLD**: unset unless the user asks for `threshold: N`. Scores are
  recorded every round but are advisory; an explicit threshold is stored in
  `REFINE_STATE.json`.
- **OUTPUT_DIR = `refine-logs/`**. **MAX_LOCAL_PAPERS = 15** for grounding.
- **MAX_CORE_EXPERIMENTS = 3**, **MAX_PRIMARY_CLAIMS = 2**,
  **MAX_NEW_TRAINABLE_COMPONENTS = 2** (soft caps; exceed only if the paper
  breaks otherwise).

Override in the arguments, e.g. `— max rounds: 3, threshold: 8`.

## State and resume

After each phase write `refine-logs/REFINE_STATE.json` (overwrite):

```json
{"phase": "anchor|proposal|review|refine|done", "round": 1, "last_score": 6.5,
 "last_verdict": "REVISE", "threshold": null, "status": "in_progress", "timestamp": "<ISO 8601>"}
```

`phase` is the last completed phase. On start: no file, `status: completed`, or
an `in_progress` file older than 24 hours means a fresh start (delete the stale
file). Otherwise resume: read the `round-*.md` files and
`refine-logs/score-history.md`, tell the user "Resuming after phase X, round N",
and continue with the next phase (`anchor` → Phase 1, `proposal` → Phase 2,
`review` → Phase 3, `refine` → Phase 4).

Files: `round-0-initial-proposal.md`, `round-N-review.md`,
`round-N-refinement.md` (each a full anchored proposal, not a diff),
`score-history.md`, and at the end `REVIEW_SUMMARY.md`, `FINAL_PROPOSAL.md`,
`REFINEMENT_REPORT.md`.

## Phase 0: Problem Anchor

- **Bottom-line problem**: the technical problem that must be solved.
- **Must-solve bottleneck**: the specific weakness of current methods.
- **Non-goals**.
- **Constraints**: compute, data, time, tooling, venue, deployment.
- **Success condition**: the evidence that would make the user say "yes, this
  addresses the actual problem".

Later feedback that would change the problem is **drift**: push back or adapt
deliberately, and log it.

## Phase 1: Initial proposal

**1.1 Ground.** Read `papers/` and `literature/` first (`LibraryRetrieve` for
indexed PDFs); search recent top-venue and arXiv work only if that is not
enough (`LiteratureSearch`, `WebSearch`). Read method sections, training setups
and failure modes, not just abstracts. Answer: what mechanism current methods
use, where they fail on this problem, which recent techniques genuinely apply,
which objectives or interfaces are reusable.

**1.2 Make the gap operational.** Where the baseline breaks; why naive fixes
(more context, data, prompting, memory, more modules) are not enough; the
smallest intervention that could fix it; any frontier-native alternative; the
core mechanism claim that could survive top-venue review; the minimum evidence
for it.

**1.3 Choose the route.** If both are plausible, compare Route A (smallest
mechanism on the bottleneck) and Route B (frontier-native, only if it gives a
cleaner or stronger story): which makes the stronger paper under the
constraints, has the cleaner novelty story, avoids sprawl. If both are weak,
rethink the framing rather than combining them.

**1.4 Concretize the method.** A proposal that only says "add a module" or "use
a planner" is not concrete. Cover the one-sentence thesis, contribution focus,
complexity budget (reused / new / deliberately excluded), system graph,
representation, training recipe (data, supervision, losses, stages), inference
path, the exact role of any frontier primitive (planner, teacher, critic, reward
model, generator prior, search controller, distillation source), failure modes
with diagnostics, and why it is more than a renamed module.

**1.5 Minimal claim-driven validation.** For each core claim: the claim, the
necessary baseline or ablation, the decisive metric, the expected direction. One
block must test the Problem Anchor directly; add a deletion/simplification check
if complexity is a risk and a necessity check for a central frontier primitive.
Default to 1–3 blocks; the full roadmap belongs to `/experiment-plan`.

**1.6 Write** `refine-logs/round-0-initial-proposal.md`:

```markdown
# Research Proposal: [Title]

## Problem Anchor
- Bottom-line problem / Must-solve bottleneck / Non-goals / Constraints / Success condition

## Technical Gap
## Method Thesis
- One-sentence thesis / Why smallest adequate intervention / Why timely now

## Contribution Focus
- Dominant contribution / Optional supporting contribution / Explicit non-contributions

## Proposed Method
### Complexity Budget (reused, new trainable, excluded on purpose)
### System Overview
### Core Mechanism (input/output, architecture or policy, training signal, why it is the novelty)
### Optional Supporting Component (only if necessary; why it is not sprawl)
### Modern Primitive Usage (which, exact role, why better than the old-school option)
### Integration Point (what is frozen, what is trained, inference order)
### Training Plan
### Failure Modes and Diagnostics
### Novelty and Elegance Argument (closest work, exact difference)

## Claim-Driven Validation Sketch
### Claim 1: minimal experiment, baselines/ablations, metric, expected evidence

## Experiment Handoff Inputs
- Must-prove claims / Must-run ablations / Critical datasets and metrics / Highest-risk assumptions

## Compute & Timeline Estimate
```

## Phase 2: Independent review (round 1)

Reviewer calls follow the Review Round Protocol in
`../auto-review-loop/SKILL.md`: one self-contained `LlmReview` call per round
(the reviewer keeps no memory), file paths rather than executor summaries, raw
response saved verbatim, trace saved. Write
`refine-logs/round_1_review_bundle.md` with the instructions below and the path
of `round-0-initial-proposal.md`, then call `LlmReview` with the bundle path.

```
You are a senior ML reviewer for a top venue reviewing an early-stage,
method-first proposal. Read the proposal at <path>, Problem Anchor first.

Do not reward extra modules, contribution sprawl or a benchmark checklist.
Stress-test whether the method (1) still solves the anchored problem, (2) is
concrete enough to implement, (3) is one focused, elegant contribution, (4) uses
foundation-model-era techniques where they are the natural fit. Prefer the
smallest adequate mechanism; penalize parallel contributions; suggest a modern
route only when it clearly makes a better paper; ask for experiments only when
they are needed to prove the core claims. A suggestion that would change the
problem being solved is drift: label it as such.

Score 1-10: Problem Fidelity (15%), Method Specificity (25%), Contribution
Quality (25%), Frontier Leverage (15%), Feasibility (10%), Validation Focus (5%),
Venue Readiness (5%), and an OVERALL weighted score.
For each dimension below 7: the weakness, a concrete method-level fix
(interface, loss, recipe, integration point, deletion), priority
CRITICAL/IMPORTANT/MINOR.
Then: Simplification Opportunities (1-3, or NONE), Modernization Opportunities
(1-3, or NONE), Drift Warning (NONE or the drift), Verdict:
- READY: Problem Anchor preserved, one focused dominant contribution, and no
  outstanding issue that would change the method, its feasibility or the
  validation plan.
- REVISE: name each specific issue and the decision or revision it calls for.
- RETHINK: the core mechanism or framing is fundamentally off.
If calibration anchors are provided (known-good / known-bad past proposals, e.g.
accepted and rejected ideas from research-wiki), score them first and name the
one this proposal sits closest to.
```

Save the raw response in `refine-logs/round-1-review.md` (inside `<details>`),
append the scores to `score-history.md`
(`| Round | 7 dimensions | Overall | Verdict |`), update the state file.

## Phase 3: Revise

**Stop rule (after every review).** On READY with no unresolved drift or
substantive issue, go to Phase 5. A high score with a substantive issue still
gets revised. If the user set a threshold and a READY proposal scores below it,
record the score and the unmet target in the final report instead of asking for
another score on the same proposal. At MAX_ROUNDS, stop and report the latest
verdict and open issues.

Otherwise write `refine-logs/round-N-refinement.md`:

```markdown
# Round N Refinement

## Problem Anchor
[verbatim from round 0]

## Anchor Check
- Original bottleneck / Why the revised method still addresses it / Suggestions rejected as drift

## Simplicity Check
- Dominant contribution now / Components removed or merged / Suggestions rejected as unnecessary complexity / Why this is still the smallest adequate route

## Changes Made
### 1. [section]
- Reviewer said / Action / Reasoning / Impact on core method

## Revised Proposal
[full proposal, Problem Anchor through Validation Sketch]
```

Per item of feedback: valid → sharpen, simplify, or modernize if the paper
improves; debatable → revise and give the evidence; wrong, drifting or
over-complicating → push back with evidence from the papers and the anchor. Do
not add parallel contributions to chase the score. Before adding a requested
module, check whether a better interface, distillation signal, reward model or
inference policy on an existing backbone gives the same gain.

## Phase 4: Re-review (round 2+)

A new `LlmReview` call with `refine-logs/round_N_review_bundle.md`: the path of
`round-N-refinement.md`, the previous round's open issues copied verbatim from
its raw response, the list of changes, and this request:

```
Check first whether the Problem Anchor is preserved, then whether the method is
more concrete, focused and current. Re-score the same 7 dimensions and overall;
state whether the dominant contribution is sharper or still broad, whether the
method is simpler or still overbuilt, and whether frontier leverage is
appropriate or forced. Focus new critique on missing mechanism, weak training
signal, weak integration point, pseudo-novelty or unnecessary complexity. Apply
the same verdict rule; for each remaining issue, say what would change in the
method or validation. Same output format.
```

Save as `round-N-review.md`, update `score-history.md` and the state file, then
apply the Phase 3 stop rule.

## Phase 5: Final outputs

- **`FINAL_PROPOSAL.md`**: the clean final proposal only, with no review
  chatter. Write the best current version even if the verdict is not READY.
- **`REVIEW_SUMMARY.md`**: problem, initial approach, date, rounds used, final
  score and verdict, the Problem Anchor, a round-by-round table
  (`| Round | Main concerns | What was simplified/modernized | Solved? | Remaining risk |`),
  and final status: anchor (preserved / corrected / unresolved), focus (tight /
  slightly broad / diffuse), modernity (frontier-aware / intentionally
  conservative / old-school), strongest parts, remaining weaknesses.
- **`REFINEMENT_REPORT.md`**: the score evolution from `score-history.md`, method
  evolution highlights (main simplification, main mechanism upgrade, main
  modernization or reason to stay simple), the pushback/drift log
  (`| Round | Reviewer said | Response | Outcome |`), any unmet user threshold,
  remaining weaknesses, all raw reviewer responses in `<details>` blocks, and
  next steps: READY → `/experiment-plan`, then `/experiment-bridge`; REVISE →
  address the listed weaknesses and re-run `/research-refine`; RETHINK →
  revisit the mechanism, possibly with `/idea-creator`.

Tell the user: rounds, final score and verdict, anchor/focus/modernity status,
key method upgrades, remaining concerns, the three file paths, and the suggested
next step. Set the state file to `{"phase": "done", "status": "completed"}`.

Follow `../shared-references/output-versioning.md` and
`../shared-references/output-language.md`.

## Rules

- Describe only expected evidence and planned experiments; never report results
  that were not run.
- Be specific about compute and data assumptions; "we'll train a model" is not a
  plan.
- Save every raw review, anchor check, simplicity check and method change.
