---
name: distributed-verification
description: "Spread a verification task over this computer and the user's paired computers (Remote Control) with the multi-machine plugin: multi-seed and parameter sweeps (sweep) and cross-machine reproduction checks (replicate), with a shared source snapshot, automatic reassignment when a machine drops, and a summary that compares artifacts, metrics and environments. Use for 多机, 多台电脑, 分布式验证, 跨机复现, 多种子, 参数扫描, run on other computers, replicate on another machine, multi-seed sweep."
allowed-tools: cluster_status, cluster_run, cluster_wait, cluster_cancel, read_file, write_file, edit_file, glob_search, grep_search, bash, TodoWrite
---

# Distributed verification

The multi-machine plugin runs one task as a **batch** of **shards** on this
computer and on computers the user paired under Settings → Remote control.
Each shard is an ordinary compute job; the project is snapshotted once, so
every shard runs exactly the same code.

## When to use it

- **sweep** — the same script over a grid: seeds, learning rates, dataset
  splits, ablation switches. Use it when the runs are independent and there are
  more of them than this computer can run at once.
- **replicate** — the same unchanged job on 2–16 *different* machines, then a
  comparison of artifact digests and metrics. Use it to check that a result is
  not an artefact of one machine, one environment or one lucky run before you
  claim it.

Do not use it for a single quick run (use the ordinary compute tools) or for
work that needs GPUs the paired machines may not have.

## Steps

1. `cluster_status` — which machines are online, their free slots and CPUs. If
   too few are online, tell the user which ones to connect instead of starting
   a batch that will wait.
2. Make the job report what you will compare:
   - print `SOMNIQ_METRIC name=value` lines (e.g. `SOMNIQ_METRIC acc=0.913`), or
     write `somniq-metrics.json` (a flat object) in the working directory;
   - write result files under one folder and list it in `artifactGlobs`
     (e.g. `results/**`).
   - For a sweep, read parameters from `{name}` placeholders in `args` or from
     `SOMNIQ_PARAM_<NAME>`; `SOMNIQ_SHARD_INDEX` / `SOMNIQ_SHARD_COUNT` are set
     too. Never hard-code the seed.
3. `cluster_run` — the user approves the batch on a card showing the shards,
   machines, command and snapshot size. It returns at once with a batch id.
4. Continue other work. A plugin update arrives when the batch finishes; then
   `cluster_wait` returns the summary (or call it earlier with a timeout).
5. Read the summary as **evidence, not acceptance**:
   - Failed / timed-out shards include a stderr tail — diagnose before
     re-running; the plugin never retries a failure of the code itself.
   - `lost` means a machine was unreachable after the shard was moved twice.
   - For `replicate`: `consistent`, `diverged` (with each difference) or
     `insufficient` (fewer than two replicas succeeded). Check
     `environmentsDiffer`: different Python or packages can explain a
     divergence; say so rather than hiding it. Floating-point jobs usually
     need `metricTolerance` (e.g. 0.001) — choose it before running, never
     after seeing the numbers.
6. Record what ran (batch id, summary file `.somniq/compute/batches/<id>/summary.json`)
   in the experiment notes, and hand claims to the independent Reviewer as
   usual. A batch never replaces review.

## Limits

- At most 256 shards per batch; per-shard timeout defaults to 30 minutes.
- The snapshot excludes `.git`, `.venv`, `node_modules`, build outputs, `.env*`
  and key files (max 256 MiB). Data a job needs must be in the project or
  downloaded by the job.
- Remote machines use their own default Python; the environment fingerprint in
  the summary shows what each used.
