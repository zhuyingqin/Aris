---
name: analyze-results
description: Analyze ML experiment results, compute statistics, generate comparison tables and insights. Use when user says "analyze results", "compare", "分析结果", or needs to interpret experimental data.
argument-hint: [results-path-or-description]
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, Agent
---

# Analyze Experiment Results

Analyze: $ARGUMENTS

## Workflow

### Step 1: Locate results
Find the relevant JSON/CSV files (`results/`, `figures/`, `experiments/runs.json`, or project-specific output directories) and parse them into structured data.

### Step 2: Read the measurements in context
Identify the metric, its units and the run conditions. For comparisons, align dataset and settings and show both values. Report differences in the metric's units (percentage points for rates); use relative change only when the baseline and metric make the ratio meaningful.

### Step 3: Statistics
- Multiple seeds: report mean ± std (and n); note whether the gap exceeds seed variance.
- Parameter sweeps: describe the trend (monotonic, U-shaped, plateau).
- Flag outliers and suspicious results (e.g. scores near 100%, a run that differs from its config).

### Step 4: Answer the research question
Lead with the measured result and name the file or run it came from. Use a table when comparing configurations or seeds. Keep a measured trend separate from a proposed explanation. Suggest a follow-up experiment when it would resolve a question the data leaves open.

If a finding changes a conclusion in the project notes or experiment report, propose the corresponding update.
