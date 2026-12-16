---
name: training-check
description: Periodically check WandB metrics during training to catch problems early (NaN, loss divergence, plateaus). Use when training is running and you want automated health checks, "检查训练".
argument-hint: [wandb-run-path]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LlmReview
---

# Training Check

Read training metrics while a run is in progress so a broken run is stopped early instead of discovered at the end.

## Context: $ARGUMENTS

## Constants

- **Run path:** `entity/project/run_id`, from the argument or the project notes (`wandb_entity`, `wandb_project`).
- **CHECK_INTERVAL:** 10 min, widened while healthy (10 → 20 → 30 → 60 min cap), reset to 10 after any anomaly.

This skill checks training **quality**. Process health (session alive, GPU busy) belongs to `../../tools/watchdog.py` or `/monitor-experiment`.

## Workflow

### Step 1: Read metrics

```python
import wandb
run = wandb.Api().run("<entity>/<project>/<run_id>")
history = run.history()
```

If W&B is unreachable, read the log instead: `ssh <server> "tail -100 /path/to/training.log"`. If both are unreachable, report the connectivity problem and try at the next interval — do not assume the run is broken.

Look at: training-loss trend, eval metrics, NaN/Inf, spikes (>10× normal variance), LR schedule, gradient norm.

### Step 2: Judge

| Signal | Judgment |
|--------|----------|
| NaN/Inf in loss; loss rising for many steps; eval clearly worse than baseline | **Stop** |
| Loss falling, metrics improving | **Continue**, widen the interval |
| Loss flat, metrics noisy, or slightly behind baseline but early | **Unsure** → Step 3 |

Judge trends over several checkpoints; a single spike is normal.

### Step 3: Reviewer (only when unsure)

```
LlmReview:
  prompt: |
    TRAINING HEALTH CHECK — ambiguous metrics.
    Run: <entity>/<project>/<run_id>, step X / Y
    Training loss (last 10 checkpoints): [values]
    Eval metrics (last 3 evals): [values]
    Baseline reference: [numbers and source]
    Concern: [what is ambiguous]
    Reply with exactly one of: STOP | CONTINUE | WAIT (not enough data, check again sooner).
```

### Step 4: Act

- **Stop:** kill the training session; record the W&B URL, key metrics and reason in the project notes.
- **Continue:** nothing; widen the interval.
- **Wait:** nothing; keep the short interval.

## Scheduling

To run this periodically, offer the user a `ScheduleCreate` interval task (`"Run /training-check for <entity>/<project>/<run_id>"`, target `this_session`); it takes effect only after they confirm the card. When the interval should widen, update the task with `ScheduleEdit`; delete it when training ends.
