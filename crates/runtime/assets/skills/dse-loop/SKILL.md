---
name: dse-loop
description: "Autonomous design space exploration for architecture/EDA: run, analyze, tune parameters, repeat until objective or timeout. Use for \"DSE\", \"design space exploration\", \"sweep parameters\", \"参数扫描\"."
argument-hint: [task-description — include program, parameters, objective, and timeout]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, Agent
---

# DSE Loop: Autonomous Design Space Exploration

Explore a design space — run → analyze → pick the next point → repeat — until the objective is met or the budget runs out.

## Context: $ARGUMENTS

**Boundaries:** no `sudo`, no recursive deletes, no deleting or overwriting files you did not create this session (read source files before editing them), no destructive git operations, no killing processes you did not start. If a step needs one of these, stop and ask.

The loop runs itself; don't wrap it in a schedule. Its stop conditions are machine-checkable (metric, budget, patience).

## Constants (override via $ARGUMENTS)

| Constant | Default | Meaning |
|----------|---------|---------|
| `TIMEOUT` | 2h | Total wall-clock budget |
| `MAX_ITERATIONS` | 50 | Cap on design points evaluated |
| `PATIENCE` | 10 | Stop after this many iterations without improvement |
| `OBJECTIVE` | minimize | `minimize` or `maximize` the target metric |

`/dse-loop "task — timeout: 4h, max_iterations: 100, patience: 15"`

Typical tasks: gem5 microarchitecture sweeps (cache, ROB, width → IPC or area×delay), synthesis tuning (yosys/DC passes, target frequency → area at timing closure), RTL parameterization (verilator; widths, FIFO depths), compiler flags (runtime or code size), place-and-route (utilization, aspect ratio), formal verification (BMC depth, engine), memory models (cacti/ramulator).

## Workflow

### Phase 0: Setup

1. **Parse the task:** program to run, parameters and ranges, objective metric and how to extract it, hard constraints (e.g. timing must close), timeout, and a "good enough" criterion if given.
2. **Infer missing ranges** when only parameter names are given:
   - Search the code for the parameter (argparse/click, config files, Makefile variables, `#define`, SystemVerilog `parameter`/`localparam`) to get defaults, types and hints.
   - Apply domain defaults: sizes and depths as powers of 2 around the default; associativity 1–16; widths 1–8; clock period ±50% of default; BMC depth and timeouts geometric; enums enumerated from source; continuous values log-spaced over two orders of magnitude; core/thread counts linear to the hardware max.
   - Start with 3–5 values per parameter. Write the inferred space (parameter, source location, default, range, reasoning) to `dse_results/inferred_params.md`.
   - If the best result sits on a range boundary, extend that range by one step and log the extension.
3. **Read the project** to learn how to run the program, where output lands, and the baseline configuration.
4. **Create `dse_results/`:** `dse_log.csv` (one row per point), `DSE_STATE.json`, `DSE_REPORT.md`, `configs/`, `outputs/`.
5. **Write `dse_results/parse_result.py`** to extract the metric from a run's output; parse programmatically, never by eye. Test it on the baseline.
6. **Run the baseline** (iteration 0) — the point to beat.

### Phase 1: Initial exploration

Pick 5–10 diverse points spanning the ranges (Latin hypercube or a structured sweep), run them (in parallel when independent), log them, and identify which parameters move the objective. Narrow the search to those.

```
iteration,param1,param2,...,metric,constraint_met,timestamp,notes
0,default,default,...,baseline_val,yes,2026-03-13T10:00:00,baseline
```

### Phase 2: Directed search

Choose the strategy to fit the problem: fine grid near the best region (≤3 parameters), coordinate descent (>3), enumeration of promising combinations (categorical), bisection or golden-section between best neighbours (continuous), Pareto-front tracking (multi-objective).

Each iteration:
1. Choose the next point from the trend so far, balancing unexplored regions against the current best; check `dse_log.csv` so no configuration is run twice.
2. Set the parameters (config, CLI args or source constants), run, keep the full output in `dse_results/outputs/iter_N/`.
3. Parse the metric, check constraints, append a row to `dse_log.csv` — failed runs and violations included.
4. Stop on timeout (don't start a run likely to overrun it), max iterations, exhausted patience, or the success criterion. If violations cluster, tighten the bounds.
5. Update `DSE_STATE.json`:
   ```json
   {"iteration": 15, "status": "in_progress", "best_metric": 1.23,
    "best_params": {"cache_size": 32768, "assoc": 4}, "start_time": "2026-03-13T10:00:00",
    "timeout": "2h", "patience_counter": 3}
   ```

A point that violates a constraint is never "best", whatever its metric.

### Phase 3: Refinement (if time remains)

±1 step on each parameter around the best point; which parameters can be relaxed without loss; near-feasible points when a constraint is almost binding.

### Phase 4: Report

`dse_results/DSE_REPORT.md`:

```markdown
# Design Space Exploration Report
**Task** / **Dates** / **Iterations** / **Wall-clock**
## Objective — metric, direction, baseline, best found (% vs baseline)
## Best Configuration
| Parameter | Baseline | Best |
## Search Trajectory
| Iteration | params… | Metric | Notes |   (mark the best with ★)
## Parameter Sensitivity — high/medium/low impact per parameter, one line each
## Pareto Frontier (multi-objective only)
## Stopping Reason — timeout / max_iterations / patience / success_criteria_met
## Recommendations
```

If matplotlib is available, add a convergence curve, a sensitivity bar chart and (multi-objective) a Pareto scatter.

## Crashes

Log the error, skip the point, continue. If the same crash repeats across 3 different configurations, suspect the harness: rewrite the run/parse script cleanly from the task spec (delete only that script, never `dse_log.csv` or `dse_results/`). Before resuming, re-parse one completed iteration's raw output from `dse_results/outputs/iter_N/` with the new parser and confirm it reproduces that row of `dse_log.csv`; if it doesn't, fix the parser or re-parse and flag every affected row — never mix two parsing semantics in one log. If the clean rewrite crashes the same way, stop and report: the spec or environment needs the user.

## State recovery

After context compaction, read `DSE_STATE.json` (iteration, best point, patience) and `dse_log.csv` (full history) and resume at the next iteration. Work autonomously; don't ask permission per iteration.

## Examples

```
/dse-loop "Run gem5 mcf benchmark. Tune: L1D_SIZE, L2_SIZE, ROB_ENTRIES. Objective: maximize IPC. Timeout: 3h"
/dse-loop "Run make synth. Tune: CLOCK_PERIOD [5ns, 4ns, 3ns, 2ns], FLATTEN, ABC_SCRIPT. Objective: minimize area at timing closure. Timeout: 1h"
/dse-loop "Run python run_bmc.py. Tune: BMC_DEPTH, ENGINE, TIMEOUT_PER_PROP. Objective: maximize properties proved. Timeout: 2h"
```
