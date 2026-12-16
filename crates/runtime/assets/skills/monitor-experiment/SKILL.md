---
name: monitor-experiment
description: Monitor running experiments, check progress, collect results. Use when user says "check results", "is it done", "monitor", "实验跑完没", or wants experiment output.
argument-hint: [server-alias or screen-name]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash
---

# Monitor Experiment Results

Monitor: $ARGUMENTS

## Workflow

### Step 1: What is running

- **SSH:** `ssh <server> "screen -ls"`
- **Local background job:** read its log at the `persistedOutputPath` reported at launch.
- **Compute Job / notebook runs:** the `ComputeJobSubmit` result (stdout, exit status, artifact manifest) or `experiments/runs.json`.
- **Batches:** the status column of `refine-logs/EXPERIMENT_TRACKER.md` (see `/run-experiment` → Batches).

### Step 2: Collect output

```bash
ssh <server> "screen -S <name> -X hardcopy /tmp/screen_<name>.txt && tail -50 /tmp/screen_<name>.txt"
ssh <server> "ls -lt <results_dir>/*.json 2>/dev/null | head -20"
ssh <server> "cat <results_dir>/<latest>.json"
```

If hardcopy fails, read the `tee` log instead.

### Step 3: W&B (only when `wandb: true`)

```bash
ssh <server> "python3 -c \"
import wandb, json
api = wandb.Api()
for r in api.runs('<entity>/<project>', per_page=10):
    print(r.id, r.state, r.name, r.summary.get('eval/loss', 'N/A'))
run = api.run('<entity>/<project>/<run_id>')
print(json.dumps(list(run.scan_history(keys=['train/loss','eval/loss','train/lr'], page_size=50))[-10:], indent=2))
print(json.dumps(dict(run.summary), indent=2, default=str))
\""
```

Look at convergence, latest eval metrics, the LR schedule, GPU memory and run state. Include `https://wandb.ai/<entity>/<project>/runs/<run_id>` in the summary.

### Step 4: Summarize

```
| Experiment | Metric | Delta vs Baseline | Status |
|-----------|--------|-------------------|--------|
| Baseline  | X.XX   | —                 | done   |
| Method A  | X.XX   | +Y.Y              | done   |
```

Show raw numbers before interpretation, compare against the baseline with the same config, and say which runs are still in progress (iteration counts, progress bars). Flag NaN, divergence or a negative delta; check the training log for errors before concluding anything.

## Rules

- Waiting on a run is a fine thing to schedule (a periodic check via `ScheduleCreate`, only when the user asks for it). Each check judges only machine-checkable completion — exit status, output file present, epoch logged — never result quality. Run any verdict step (`/result-to-claim`, `/experiment-audit`) once, after the wait clears.
- Once all runs on a server are finished and results are downloaded, kill leftover screen sessions so the GPUs are released.
