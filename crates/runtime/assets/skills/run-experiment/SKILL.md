---
name: run-experiment
description: Deploy and run ML experiments locally, on a paired SomniQ computer, or on an SSH GPU server, including multi-seed batches. Use when user says "run experiment", "跑实验", "deploy to server", "跑多 seed".
argument-hint: [experiment-description]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, ComputeNodes, ComputeJobSubmit, NotebookRun, NotebookSweep, Agent
---

# Run Experiment

Deploy and run: $ARGUMENTS

## Step 1: Pick the route

Read the server/environment section of the project notes (`CLAUDE.md` or `AGENTS.md`; example at the end). If nothing is recorded and the choice matters, ask the user.

| Route | Use when | How |
|---|---|---|
| Notebook | the experiment is a notebook under `notebooks/` | `NotebookRun` with `parameters` for one run; `NotebookSweep` for seeds × a small grid on the local kernel (records `experiments/runs.json`) |
| Compute Job | this computer or a paired SomniQ computer, and the run fits a turn's wait | `ComputeNodes` to list workers, then `ComputeJobSubmit` (`targetNodeId`: `local`, `remote`, `auto` or a node id; workload `command` / `python` / `notebook`; `artifactGlobs`; `timeoutSecs`) |
| Local background | multi-hour run on this machine | `bash` with `run_in_background: true`, output `tee`'d to a log |
| SSH server | `gpu: remote` in the project notes | Steps 3–5 |

A Compute Job packages the project without credentials, VCS data or dependency caches, so inputs must live in the project or already be on the worker. It returns stdout, stderr, exit status, metrics and a SHA-256 artifact manifest; keep the manifest path in the tracker as run evidence.

## Step 2: Environment — reuse before rebuilding

- Use the conda/venv, code directory and working command the user already confirmed. Missing notes are missing bookkeeping, not a reason to rebuild.
- If no validation is recorded for this environment and execution path, run one small real task in it (imports, input paths, writes an output file) and record the command and actual output in the project notes. Reuse that record until the environment or execution path changes; prose or log edits don't count as a change.
- When installing, put packages that others tend to drag to a wrong version (e.g. `torch==<pin>`) in an earlier `pip install` call than the rest — one pip call per phase.
- **Stop rule:** after two targeted repairs of the same environment problem with no new progress, stop and return the exact command and error to the user (or the calling skill), keeping the attempt count in the tracker across calls. Missing permissions, authentication, network access or a compatible driver are prerequisites for the user to supply, not a reason to rewrite the training script.

## Step 3: GPU check

```bash
ssh <server> nvidia-smi --query-gpu=index,memory.used,memory.total --format=csv,noheader   # remote
nvidia-smi --query-gpu=index,memory.used,memory.total --format=csv,noheader                # local
python -c "import torch; print(torch.backends.mps.is_available())"                         # Mac
```

A GPU is free when `memory.used < 500 MiB`. Never assign a GPU blindly.

## Step 4: Sync code (SSH only)

Prefer the project's own deploy command or file list. Otherwise rsync from the project source root (not the home directory), including the configs and small resources the command actually reads:

```bash
rsync -avz --prune-empty-dirs \
  --exclude='.*' --exclude='__pycache__/' --exclude='/venv/' --exclude='/env/' \
  --exclude='data/' --exclude='datasets/' --exclude='weights/' \
  --exclude='checkpoints/' --exclude='outputs/' --exclude='wandb/' \
  --include='*/' --include='*.py' \
  --include='/configs/<needed>.json' \
  --exclude='*' "<local_src>/" "<server>:<remote_dst>/"
```

Keep exclusions before includes; add project-private paths to the exclusions. With `code_sync: git`, commit and push locally, then `ssh <server> "cd <remote_dst> && git pull"`.

A clean sync is not a launch check: run the smallest real experiment from the remote code directory and inspect its log and result file.

## Step 5: Launch

**SSH** — one screen session per job, bound to one GPU:
```bash
ssh <server> "screen -dmS <exp_name> bash -c '\
  eval \"\$(<conda_path>/conda shell.bash hook)\" && conda activate <env> && \
  CUDA_VISIBLE_DEVICES=<gpu_id> python <script> <args> 2>&1 | tee <log_file>'"
```

**Local** — `CUDA_VISIBLE_DEVICES=<gpu_id> python <script> <args> 2>&1 | tee <log_file>` (MPS is picked up automatically on Mac).

**W&B** (only when `wandb: true`): make sure the script calls `wandb.init(project=..., name=..., config=...)`, logs `train/loss`, `train/lr`, `eval/*` and throughput, and calls `wandb.finish()`. Check `wandb status` on the target; if it is not logged in, ask the user to run `wandb login` there.

## Step 6: Verify and report

Confirm the job is alive (`ssh <server> "screen -ls"`, the background pid, or the Compute Job status) and that the log is growing. Report the route, GPU, session/pid or job id, exact command, log path and estimated wall-clock time. Point to `/monitor-experiment` for progress.

## Batches (multi-seed sweeps, grids, ≥10 jobs)

- **Manifest:** expand the grid (seeds × configs) into one row per job in `refine-logs/EXPERIMENT_TRACKER.md` with id, args, GPU and `expected_output`. Update the status (`pending → running → completed | failed_oom | stuck`) on every change so a new session resumes from the file.
- **Waves:** one job per free GPU. Start the next wave only when the current wave's processes have exited, their screens are gone, GPU memory is back under the threshold, and the next wave's preconditions (e.g. a teacher checkpoint) exist.
- **Completion** means the expected output file exists, not that the screen ended. A screen whose python process is gone without the output file is a failure; kill the screen.
- **OOM** (`CUDA out of memory` in the log): mark `failed_oom`, kill the session, wait ~2 minutes, retry on a free GPU; after 3 attempts mark `stuck`.
- **Dependent phases** (teacher → student) wait until every prerequisite job is terminal. A `stuck` prerequisite leaves its dependents without inputs — check before launching them.
- **The same non-OOM failure across several jobs:** rewrite the launch or wrapper script you generated once, cleanly. Never edit the user's source, the manifest's results or collected outputs to get past it; if the rewrite fails the same way, stop and report.
- **Resume:** re-read the tracker, re-check each `running` job's session and output, continue `pending` jobs, never relaunch `completed` ones.

## Rules

- Release the machine: once results are downloaded, kill the screen sessions you started so GPUs are free.
- Launch independent jobs in parallel on different GPUs.

## Project notes example

```markdown
## Remote Server
- gpu: remote                 # or: local
- SSH: `ssh my-gpu-server`
- GPU: 4x A100 (80GB)
- Conda: `eval "$(/opt/conda/bin/conda shell.bash hook)" && conda activate research`
- Code dir: `/home/user/experiments/`
- code_sync: rsync            # or: git
- wandb: false                # true → add W&B logging
- wandb_project: my-project
- wandb_entity: my-team
- validated: 2026-11-20 `python sanity.py` → wrote results/sanity.json
```
