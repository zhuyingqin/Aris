---
name: lean-formalize
description: "Develop, continue or audit a Lean proof: align the statement, connect lemmas to actual inputs, check transitive axioms, hand off reproducibly. Use when Lean is requested (\"Lean 形式化\", \"formalize in Lean\")."
argument-hint: "[statement, proof file, Lean project, or audit request]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, WebSearch, WebFetch, LlmReview, Agent, Skill
---

# Lean Formalize

Turn the user's mathematical statement into a checked Lean theorem whose meaning matches the original. A compiled conditional lemma is progress; completion is about the original statement and the trust basis actually used.

## Context: $ARGUMENTS

## When to use Lean

Use this skill when the user asks for Lean, when continuing an existing Lean proof, or when formal checking resolves a concrete uncertainty in a central claim (a long dependency chain, a delicate reduction, coverage of a finite classification). Name the obligation it will help resolve. Difficulty alone is not a reason to formalize; ordinary derivations and short proofs stay in `/formula-derivation` or `/proof-writer`. Respect the user's chosen proof method and scale.

**Environment.** Work in the existing Lean project: read `lean-toolchain`, `lakefile.lean`/`lakefile.toml`, `lake-manifest.json` and the latest progress note; keep the pinned toolchain and dependencies and resolve APIs against them. If Lean/`lake` is not installed, say so and ask before installing a toolchain or downloading Mathlib caches (external downloads need the user's approval).

## Core workflow

```text
original statement + Lean definitions
  → A: independent statement-alignment review
  → obligations, representations, lemma interfaces
  → implement ↔ B: adversarial review of key arguments and connections
  → actual inputs connected; original theorem assembled
  → executed type / definition / transitive-axiom audit
  → C: independent review of the final exported result
  → reproducible handoff and progress note
```

For substantial new projects A/B/C are part of the work. On continuation, reuse checks on unchanged claims and revisit only affected ones. Small routine formalizations get checks proportional to the claim; an explicit user request for review still applies.

## Scope and entry

Follow the requested scope — implement, continue, audit, or package. An audit inspects and reports; it does not silently repair or weaken the target. Implementation develops the mathematics as well as the Lean: search the pinned library and relevant literature, try alternative routes, discharge missing lemmas, and continue through the remaining interfaces to top-level assembly rather than stopping at the first successful compile. If the mathematical argument itself is missing, isolate that obligation and develop it with `/proof-writer` (which returns the argument to this run and does not call back into this skill). Automation cannot discharge an unproved premise, and an open problem is not promised to be solvable.

| Current input | First useful action |
|---|---|
| Only a statement | Fix definitions and quantifiers, then a proof route and its first hard obligation |
| A prose proof | Identify nontrivial dependencies and Lean representations; expose missing arguments before coding |
| A partial Lean project | Inspect the target and its actual callers, read the last useful build/error record, continue at the highest unclosed connection |
| An audit request | Read definitions and exported types, run the checks in step 5, report |
| A finished proof to hand off | Check the entry point and evidence, then package sources and commands (step 6) |

Name the main module, exported declaration and next obligation early. Tool/API problems and missing mathematics need different next steps.

## 1. Fix meaning before implementation

Record (or point to) a short specification: objects, domains, quantifiers, original hypotheses and conclusion; why convenient representations are equivalent to the original objects; user constraints on computation, certificates and foundations; the intended Lean declarations. Separate original hypotheses from properties introduced by a reduction, and note where finiteness, nonemptiness, decidability, normalization or index conventions change the statement. Check plausible vacuity and quantifier failures in the actual theorem.

The user's original statement stays the baseline until the user changes the goal; a working spec rewritten to fit the code does not change it. If a repair only yields a stronger assumption or weaker conclusion, name the proved variant and the original obligation still open. A stronger proved result establishes the original once the implication is supplied.

**Checkpoint A.** Send the Lean definitions and proposed target — without the intended prose, declaration-name hints or prior verdicts — to a fresh `LlmReview`:

```
Translate these Lean definitions and this target into a precise mathematical
statement, including hidden/instance parameters and quantifier order. Identify
domains on which it is vacuously true. Do not infer the intended theorem from
declaration names. State anything needed to interpret the source that is
missing from the packet.
```

Then compare the translation with the original statement yourself (follow up with the original and any discrepancy if needed). Fix representation mismatches before building downstream proofs; resolve genuinely ambiguous source mathematics with the user.

## 2. Design the connections, then build

Map the path from an arbitrary original input to the conclusion. For each substantial interface record: declaration/obligation · what it assumes · where the actual inputs come from · evidence or remaining gap. Distinguish three facts that may each need a proof: (1) a formula or certificate computes the desired value; (2) the actual object realizes that formula or certificate; (3) the computed fact implies the original conclusion. A structure that stores the desired properties as fields, a supplied bound, or an assumption equivalent to the conclusion does not discharge the obligation to construct that input — `Certificate x → Desired x` is useful only once `Certificate x` is built for every needed input.

Conditional lemmas are fine as marked development interfaces. Keep incomplete experiments off the target's dependency chain; any `sorry` is visible unfinished work and cannot survive the final audit.

**Loop** (details and diagnostics in [references/lean-working-loop.md](references/lean-working-loop.md)):
1. Pick the missing connection or lemma that most changes what the main theorem can prove; state its exact Lean interface and its caller's obligations.
2. Search the pinned library and project; `#check` unfamiliar declarations and try them at the real goal.
3. Implement the lemma and an actual use site; compile the module, then the downstream target after integration.
4. Fix the first causal error. An API/elaboration mismatch is a local fix; an unavailable assumption needs a derivation, a different argument, or an explicitly recorded open obligation.
5. If finite reduction gets expensive, consider a general counting lemma, recurrence or smaller checked certificate; do not enlarge the trust basis just to make a tactic finish.
6. At each new load-bearing argument or interface, run **checkpoint B**.
7. Update the ledger (declaration, caller, evidence, remaining premise) and move on.

Repeated unchanged builds or model calls are not progress. After a concrete failure, try another justified representation or route; record a retired route with its exact obstruction (rejecting a route does not refute the theorem). For parallel work via `Agent` (read-only in SomniQ), split along stable lemma signatures and research/proof-sketch subproblems, give each worker assumptions, conclusion, and dependencies, forbid redefining shared objects, and have the Executor apply each verified edit and run `lake build` at its real caller.

**Checkpoint B.** Batch related obligations into one fresh `LlmReview` with the lemma and proof attempt, definitions, the caller that supplies its assumptions, relevant counts/certificates/formulas, and what changed since the last review:

```
Try to break this lemma or its use at the listed caller. Check the supplied
assumptions against the original input, not just the lemma's own statement.
A proposed counterexample must satisfy the premises and violate the
conclusion; otherwise label it a candidate. For computation, check coverage
and the encoding-to-mathematics connection. Return the smallest specific gap
or counterexample you can justify, or say none was found in what you read.
```

Verify any proposed gap or counterexample yourself, repair the argument and affected callers, compile, and send the changed obligation for a follow-up that quotes the earlier objection. A reviewer suggestion to weaken the theorem is an explicit scope change, never a quiet way to close the task.

## 3. Computation with a proved interpretation

Distinguish finite examples, exhaustive computation over a proved domain, checked certificates, and symbolic proof. A bounded search is evidence only about the inputs searched. Exhaustive verification proves the claim only when coverage, the encoding correspondence and the procedure are themselves in the proved dependency chain under the declared foundations — a comment saying a list is exhaustive does not make it so. Use exact arithmetic where exactness matters, and document conventions that matter (ordered vs unordered pairs, multiplicities, indices, zero cases, rounding). Do not introduce axioms or compiler-backed decision procedures to make an incomplete kernel proof look complete; equally, one project's ban on `native_decide` is not universal. Disclose any extra trust assumption and whether this task permits it.

## 4. Review discipline

A/B/C are mathematical checks, not votes. Give each first reviewer the original sources, not your conclusion; use fresh calls for A and C. `LlmReview` uses the reviewer configured in Settings (omit `model`); record which model actually answered when the result reports it. If the user requires specific reviewer families, track each one separately; one that is unavailable leaves that checkpoint pending while proof work continues. A same-family opinion is provisional.

Ask the reviewer to report the files/declarations and build/axiom logs it actually read (note: `LlmReview` is read-only and cannot run commands; Executor runs `lake build` / `#print axioms` and captures the logs for the reviewer to inspect), each objection with location, failing step, a verified witness or derivation when possible, and downstream effect, plus the minimum correction. Keep raw responses separate from your disposition (accept / partially accept / reject with a mathematical reason) in one short table in the progress log. An unread artifact, empty response or failed call is no verdict; a plan review is not a final-code review; reading logs is not running a build. Do not resubmit unchanged artifacts for more agreement, and do not count or average opinions — a contradiction is a question to resolve. Wording-only changes do not restart mathematical review; a changed argument, trust basis or claim does. Neither a reviewer score nor running out of rounds completes a proof.

When invoked from `/proof-checker`, return the checked scope and evidence to that run and do not invoke it again; `PROOF_AUDIT.json` and paper acceptance stay there.

## 5. Verify the actual final target

Commands and the audit file template are in [references/lean-working-loop.md](references/lean-working-loop.md#final-verification).

- **The proposition has a proof** — inspect the exported declaration's actual type, not its keyword or name. Defining the target proposition, proving `Target → Target`, or proving a different proposition does not discharge it.
- **Statement alignment** — the expanded type and definitions express the original claim, with no internal certificate-validity, coverage or success premise left for the user to supply unless the original claim had it.
- **Actual assembly** — reductions, cases and witnesses are connected back to the original conclusion with every caller hypothesis discharged.
- **Executed verification** — build the module that proves the target and print its type and `#print axioms`; for a multi-module project also import the real entry point from a separate audit file. Save commands, exit status and output. A successful build of a different root does not count.
- **Trust accounting** — no `sorryAx` or unapproved axiom on the target's dependency chain; explain the actual axioms against the intended basis (`propext`, `Classical.choice`, `Quot.sound` are normal in classical developments).
- **Reproducibility** — pinned sources and environment plus commands another reader can run.
- **Checkpoint C** — a fresh `LlmReview` with the original statement, final definitions, top-level proof and reductions, build target and Executor-captured logs, expanded type and axiom output (and the prose proof if it is part of the delivery): "Audit this final assembly against the original statement. Follow the actual declarations and their uses — reductions, domain coverage, witness construction, extra premises at calls. Check the printed type and axiom basis from the captured build logs. Separate mathematical or semantic defects from missing reproduction records or exposition issues. State exactly which files and logs you read." Repair concrete defects, rerun the affected checks, and request a scoped re-review.

Kernel checking proves the encoded statement under the reported foundations; it does not certify a separate prose or HTML exposition, which needs its own correspondence check.

## 6. Persist and hand off

Reuse the project's existing spec, ledger and progress files; add files only for a real reader or execution need. Report distinct facts rather than one PASS: the original theorem (checked / partial / changed claim only / disproved by a verified counterexample, with declaration name and remaining obligation); statement alignment and trust basis; what reproduction actually happened (incremental build, clean rebuild, someone else's run); and reviews (who read what, who ran code, what is still pending).

Continuation note:

```text
Original target and source:
Exported declaration / main module:
Closed connections and build evidence:
Next unclosed obligation (or: complete):
A/B/C reviews — scope, reviewer, raw record, open issue:
Next action:
```

On resume, determine state from the actual artifacts rather than an old narrative, and check what changed before repeating work. If a `research-wiki/` is active, update the affected claim through the `/research-wiki` workflow with precise scope and evidence. For delivery, provide the statement, proof sources, pinned toolchain and Lake configuration, the audit entry point, logs with exit codes, and the known trust boundary; use `/render-html` if a single-file reading edition helps. A theorem or hypothesis changed in any prose edition is a claim change and needs alignment and affected review again.
