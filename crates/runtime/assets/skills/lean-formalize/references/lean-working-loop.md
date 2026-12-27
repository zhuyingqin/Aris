# Lean working loop and final verification

Read this when implementing or repairing an obligation, choosing a representation, or preparing the final audit and handoff. Keep the original target and caller in view and use the project's pinned environment.

## Make the next uncertainty small

| Unknown | Next action |
|---|---|
| Library availability | Find a declaration and try it at the actual goal |
| Representation | Build a constructor and one real downstream use before migrating an API |
| Mathematical argument | Write the missing implication and its justification; switch route only on a real obstruction |
| Lean implementation | Inspect the first causal diagnostic in context |
| Execution cost | Find whether time goes to queueing, downloads, imports, elaboration or checking before changing the proof |

A productive iteration leaves checked source, a sharper missing lemma, a verified obstruction or a representation decision. Tactic variants against the same unexplained failure do not.

## Search the pinned library, then exercise the result

Search the nearby project module, then the installed dependency, e.g.

```sh
rg -n 'card_union|card_image' .lake/packages/mathlib/Mathlib/Data/Finset
```

Neither an empty search nor a hit from a different Mathlib revision settles local availability. Read the source, `#check` the full declaration, then apply it with the caller's real parameters:

```lean
import Mathlib.Data.Finset.Card
#check @Finset.card_union_le

theorem union_bound {α : Type*} [DecidableEq α]
    (s t : Finset α) (hs : s.card ≤ 12) (ht : t.card ≤ 20) :
    (s ∪ t).card ≤ 32 := by
  exact (Finset.card_union_le s t).trans (Nat.add_le_add hs ht)
```

This checks binders, instances, coercions and imports, not just the name. Import what exposes the needed declarations; do not add an umbrella import to hide a missing name. Exploratory `exact?`, `apply?`, `rw?`, `simp?` or LSP goal views help when available; keep an explicit result when it is clearer.

## Choose representations by real use

Before a large rewrite, compare the current representation with a small alternative in a scratch file: construct an actual object and prove a representative consumer. Note where equality is definitional and where a bridge lemma is needed. Prefer a bridge when it makes callers straightforward; change representation when independent consumers keep reconstructing the same data. One failed tactic is not evidence to redesign objects. With two instances on one carrier, check which one an expression uses and fix it locally. A new representation must still pass statement alignment.

## Repair the cause Lean shows

Fix the first causal error before treating later ones as independent. Keep diagnostic experiments out of public proof modules.

| Observation | Inspect | Next action |
|---|---|---|
| Unknown name | namespace, defining module, pinned revision | find the real declaration and import |
| Application mismatch | full type, explicit args, coercions | supply the actual parameters or a proved conversion |
| Instance synthesis fails | requested class, intended carrier | reuse the right instance or state it locally |
| Rewrite misses | elaborated term, equality direction | use the matching equality; `change` only for definitional equality |
| `simp` leaves a goal | remaining proposition | supply the missing mathematical fact |
| Downstream import fails | changed source vs compiled dependency | rebuild the dependency, then the consumer |
| Timeout | slow step vs queue/import/download | isolate the cost before raising limits |

Match automation to the operation: `omega` for linear ℕ/ℤ arithmetic, `ring` for polynomial identities, `linarith` for linear ordered-field constraints (division still needs nonzero facts). No tactic manufactures a missing hypothesis or witness. Prefer local equalities or `simp only` for one proof; add global simp lemmas only when they serve the shared API.

## Change the right level

1. **Implementation** — the argument is fine but a step fails: repair it.
2. **Decomposition** — an intermediate lemma is false, too strong or unreachable: revise the route and reconnect it to the goal.
3. **Method** — the same obstruction defeats the route after local repairs: find a method that avoids it.

Rejecting a sufficient condition rejects that route, not the theorem (|s ∪ t| = |s| + |t| fails for two equal singletons, but the upper-bound route survives). Record a failed route with its obstruction and when it applies; keep useful partial lemmas. A counterexample must satisfy the actual premises. For parallel exploration, give workers approaches that can fail for different reasons; a list of completed child lemmas still needs the parent implication.

## Compilation and performance

Check edits promptly, then build affected dependencies and consumers at integration. `lake env lean Scratch.lean` uses existing compiled imports and does not rebuild changed ones. Serialize competing builds in one checkout and continue independent mathematical work while waiting; a queued check is pending, not failed. For a measured hotspot try explicit intermediate types, a named lemma, a smaller rewrite context or a fixed instance before raising global limits; compare like with like (warm vs cold builds differ). Remove abandoned branches and diagnostic options from the delivered proof.

## Final verification

From the package root, build the module that proves the target and run an audit file:

```sh
lake build ExampleProof.Main
lake env lean ReviewAudit.lean
```

```lean
import ExampleProof.Main

#print ExampleProof.Input
#print ExampleProof.Conclusion
#print ExampleProof.Target
#check @ExampleProof.original_theorem
#print axioms ExampleProof.original_theorem
```

Check the process exit status, not a success-looking line. Compile errors are verification failures and download failures are environment failures; neither is a counterexample. Print every definition that carries mathematical meaning and inspect universes, implicit and instance parameters, domains and quantifier order. Where useful, state a wrapper directly in the original objects and derive it from the exported theorem, then audit both — this exposes missing premises, not a second proof. If the Lean route proves a stronger statement or uses another representation, give the implication back to the original claim.

For a small self-contained file, compiling it together with the type/axiom output is enough; do not build a new project just to create an import.

`#print axioms` follows the dependency chain; source searches for `sorry`, `axiom` or `native_decide` are diagnostics, not substitutes. Unfinished experiments the theorem does not reach do not invalidate it. Compiler-backed decision procedures enlarge the trusted base and their axiom names vary by Lean version — check the pinned version's actual output. If the task requires a kernel-reduced proof, replace such steps; otherwise disclose them.

## Portable handoff

Include only project sources and pinned configuration (`lean-toolchain`, Lake config, `lake-manifest.json`), then rebuild in a fresh extracted directory:

```sh
lake exe cache get          # Mathlib projects only
lake clean exampleproof     # project-only clean; verify behaviour for your Lake version
lake build ExampleProof.Main
lake env lean ReviewAudit.lean
```

Bare `lake clean` can also clean dependencies, and `lake update` is not a reproduction step for a pinned manifest. Exclude machine-specific toolchains, caches and credentials; make sure linked files are included. State what was rebuilt: an incremental build or an import audit against existing artifacts is useful evidence but is not a clean rebuild or an independent reproduction. If a framework audit contract (e.g. `/proof-checker`) requires hashes, follow it; otherwise no extra checksum scheme is needed.
