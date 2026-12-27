---
name: formula-derivation
description: "Build a coherent derivation line from scattered formulas or theory notes when the target or main object is not yet fixed. Use for \"推导公式\", \"理论主线\", \"把公式理顺\", \"derive formula\", \"organize the theory\"."
argument-hint: "[problem-goal-current-formulas-or-notes]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, Skill
---

# Formula Derivation: Research Theory Line Construction

Build an honest derivation package, not a polished theorem story the notes cannot support.

## Context: $ARGUMENTS

## Constants

- DEFAULT_DERIVATION_DOC = `DERIVATION_PACKAGE.md` in project root
- STATUS = `COHERENT AS STATED | COHERENT AFTER REFRAMING / EXTRA ASSUMPTION | NOT YET COHERENT`

## Goal

Produce exactly one of: (1) a coherent derivation package for the original target; (2) a reframed package with corrected object / assumptions / scope; (3) a blocker report explaining why the notes cannot yet support a coherent derivation.

## Workflow

### Step 1: Gather context

Target file, in priority order: a path the user gave → a derivation draft referenced in local notes → `DERIVATION_PACKAGE.md`. Read it if it exists, plus any theory notes, formula drafts or appendix files the user points to. Extract the target, current formula chain, assumptions, notation, known blockers, and desired output (internal alignment note, paper-style theory draft, or blocker report). If anything is ambiguous, state the interpretation you are using before deriving.

### Step 2: Freeze the target

State what is being explained or derived, whether the immediate goal is an identity/algebra, a proposition, an approximation, or an interpretation, and what the derivation should output. Do not start symbolic manipulation before this is fixed.

### Step 3: Choose the invariant object

Pick the single quantity that organizes the derivation (objective/utility/loss, total cost/energy/welfare, a conserved or state variable, an expected metric or effective rate). If the notes start from a narrower quantity, decide explicitly whether it is the true top-level object, a proxy, a local slice, or an approximation — a convenient proxy must not silently replace the real object.

### Step 4: Normalize assumptions and notation

Restate all assumptions, symbols, regime boundaries and special cases, and which quantities are fixed, adaptive or state-dependent. Identify hidden assumptions, undefined notation, scope ambiguities, and places where exact steps and approximations are already mixed. Keep the user's notation unless coherence requires a cleanup; a cleaner internal formulation is a derivation device, not a replacement for the user's target.

### Step 5: Classify each nontrivial step

- **identity** — exact algebraic reformulation
- **proposition** — a claim that needs conditions
- **approximation** — model simplification or surrogate
- **interpretation** — prose-level meaning of a formula

Signal every transition between categories; never present interpretation as proof.

### Step 6: Build a derivation map

Choose a strategy (definition → substitution → simplification; primitive law → intermediate variable → target; global quantity → perturbation → decomposition; exact model → approximation → closed form; general dynamic object → simplified slice → local theorem → back to the general case). Then map: target, required intermediate identities or lemmas, which assumptions each step uses, where approximations enter, and where special and general regimes diverge or collapse. Derive any decomposition from the chosen global quantity rather than having it appear from a local variable.

### Step 7: Write the derivation document

Update the relevant section of the target file rather than duplicating content. Do not write into paper sections or appendix `.tex` unless the user asks for that target.

Writing rules: define every symbol before use; mark approximations and heuristic lines as such; keep remarks separate from the derivation body; say so when a dynamic or state-dependent object is analyzed through a simpler slice; do not cover gaps with "clearly", "obviously" or "similarly". State each condition where the argument uses it.

### Step 8: Final check

Confirm: the target is explicit; the invariant object is stable throughout; every assumption used is stated; every step carries the right label; the derivation never silently switches objects; special and general cases belong to one theory line; the conclusion states its range of validity and any unresolved step is identified. If the notes still lack a coherent object, stable assumptions, or an honest path from premises to result, downgrade the status and write the blocker report instead.

## Required file structure

```md
# Derivation Package

## Target
## Status
COHERENT AS STATED / COHERENT AFTER REFRAMING / NOT YET COHERENT
## Invariant Object
## Assumptions
## Notation
## Derivation Strategy
## Derivation Map
1. Target depends on ...
2. Intermediate step A uses ...
3. Approximation enters at ...
## Main Derivation
Step 1. ...
## Remarks and Interpretation
```

Add an `Open Risks` section only when a specific unresolved issue remains.

## Output modes

- **Coherent as stated** — finish with the result under the stated assumptions.
- **Close but not coherent** — the exact mismatch, the corrected object / assumption / scope, then the reframed package.
- **Cannot be made coherent honestly** — `Status: NOT YET COHERENT`, the exact blocker (missing object, unstable assumptions, notation conflict, unsupported approximation, theorem-level claim without enough conditions), and what extra assumption, reframe or intermediate derivation would be needed.

## Relationship to other skills

Use this skill for requests like "我不知道怎么起这条推导主线", "这个公式到底该从哪个量出发", "帮我把理论搭顺", "把说明文档变成可写进论文的公式文档", "这几段公式之间逻辑不通". Hand off to `/proof-writer` once the exact claim, assumptions and notation are fixed and the task is to prove or refute it. Use `/lean-formalize` only when the user asks for Lean or a specific precise obligation benefits from formal checking; routine algebra does not need it.

## Chat response

After writing the file, reply briefly with the status, whether the target survived unchanged or was reframed, and which file was updated.

## Key rules

- Do not present a coherent derivation the object, assumptions or scope do not support; prefer reframing over overclaiming.
- Keep one invariant object across special and general cases; treat constant-parameter cases as analysis slices, not the main object.
- Coherence matters more than elegance.
