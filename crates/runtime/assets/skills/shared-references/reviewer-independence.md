# Reviewer Independence Protocol

**Content reaches the reviewer unfiltered. The executor points to files and sets
the task; the reviewer reads and judges on its own.** If the executor summarizes
or interprets first, the reviewer judges the executor's framing instead of the
work, and the correlated blind spots that independent review exists to break come
back.

Applies to every `LlmReview` call that critiques, scores, audits or gates work.

## May be passed

- Role and review objective ("review as a NeurIPS reviewer", "score 1-10 on clarity")
- File paths for the reviewer to read itself
- Structural metadata ("experiments are in `experiments/`") and venue constraints
- In a follow-up round: the reviewer's own earlier response, quoted verbatim, and
  the list of changed files or the diff

## Must not be passed

- The executor's summary, paraphrase or extracted key findings
- The executor's interpretation, conclusions or recommendations
- Claims about what was fixed ("I fixed X, Y, Z"); give the diff instead
- Leading questions ("Is this trade-off reasonable?") or assertions of strengths
- Upstream conclusions presented as settled: when the work rests on an earlier
  phase's claim, give the path to that artifact and ask the reviewer to check it

## Pattern

```
LlmReview:
  prompt: |
    Review this project as a senior ML reviewer. Read the files yourself:
    - Proposal: /path/to/PROPOSAL.md
    - Results: /path/to/EXPERIMENT_LOG.md
    - Draft: /path/to/paper/main.tex
    Score 1-10 on novelty, soundness, clarity, significance, with reasons.
```

Wrong: "The main contribution is a loss that improves by 15%; I noticed the
ablation is incomplete; here is my summary... Is this publishable?"

Experiments follow the same rule (`experiment-integrity.md`); loops follow it at
their stop gate (`acceptance-gate.md`).
