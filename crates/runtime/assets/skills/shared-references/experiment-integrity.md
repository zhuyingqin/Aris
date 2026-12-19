# Experiment Integrity Protocol

**The model that writes experiment code does not judge experiment integrity.** The
executor collects file paths; the independent reviewer (`LlmReview`, via
`/experiment-audit`) reads the code and results directly
(`reviewer-independence.md`).

## Prohibited patterns

1. **Fake ground truth.** No "reference" built from model or baseline outputs, no
   pseudo-GT shaped like the predictions. Use dataset-provided GT and official
   evaluation scripts; a proxy is allowed only when labeled `synthetic_proxy`.
2. **Score normalization fraud.** No dividing by the model's own max/min to reach
   0.99+, no rescaling that hides weak results. Normalize across all methods
   including baselines, and report raw and normalized scores side by side.
3. **Phantom results.** Every reported number traces to an existing output file
   produced by code that actually ran; a tracker item marked DONE is done.
4. **Inflated scope.** A 2-scene pilot is "pilot (N=2)", not "comprehensive" or
   "robust". State exact N for scenes, seeds and configurations.

## Evaluation types (declare one)

| Type | Label | Claim ceiling |
|------|-------|---------------|
| Real GT | `real_gt` | Full performance claims |
| Synthetic proxy | `synthetic_proxy` | "Proxy consistency" only |
| Self-supervised | `self_supervised_proxy` | Relative improvement only |
| Simulation | `simulation_only` | "In simulation" qualifier |
| Human eval | `human_eval` | Subject to inter-rater statistics |

A cheap deterministic pre-check for phantom evidence is in `evidence-precheck.md`.
