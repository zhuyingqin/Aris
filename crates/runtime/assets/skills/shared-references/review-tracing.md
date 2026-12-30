# Review Tracing Protocol

Save the full prompt/response of every `LlmReview` call that reviews, scores,
audits, critiques or gates work. `LlmReview` keeps no history of its own, so the
trace is the only way to check reviewer independence (did the executor pass paths
or summaries?), to replay a review, and to explain a surprising verdict. Do not
trace generation calls that are not reviews.

## Directory

```
.aris/traces/<skill-name>/<YYYY-MM-DD>_run<NN>/
  ├── run.meta.json
  ├── 001-<purpose>.request.json
  ├── 001-<purpose>.response.md
  ├── 001-<purpose>.meta.json
  └── 002-...
```

`<purpose>` is a short kebab-case label (`round-1-review`, `critique`, `audit`,
`patch-gate`); run numbers start at `01`.

## How to trace (Policy C, `integration-contract.md` §2)

```bash
TRACE_HELPER=""
for candidate in "$HOME/.config/SomniQ/tools/save_trace.sh" "${ARIS_CACHE_DIR:-.}/tools/save_trace.sh" "tools/save_trace.sh"; do
  [ -f "$candidate" ] && { TRACE_HELPER="$candidate"; break; }
done
if [ -n "$TRACE_HELPER" ]; then
  bash "$TRACE_HELPER" --skill "<skill-name>" --purpose "<purpose>" --model "<reviewer model>" \
    --prompt-file "<prompt file>" --response-file "<response file>"   # or --prompt / --response inline
else
  echo "WARN: save_trace.sh not resolved; writing trace files directly." >&2
  # Write the four files below yourself. Never skip: audit artifacts cite trace_path.
fi
```

## File schemas

`run.meta.json`:
```json
{"skill": "auto-review-loop", "run_id": "2026-04-15_run01", "started_at": "2026-04-15T14:30:00+08:00",
 "executor": "somniq", "project_dir": "/path/to/project"}
```

`NNN-<purpose>.request.json`:
```json
{"call_number": 1, "purpose": "round-1-review", "timestamp": "2026-04-15T14:31:00+08:00",
 "tool": "LlmReview", "model": "<reviewer model actually used>",
 "files_referenced": ["paper/sections/3_method.tex", "results/table1.csv"], "prompt": "<full prompt>"}
```

`NNN-<purpose>.response.md`: the reviewer's full response, verbatim.

`NNN-<purpose>.meta.json`:
```json
{"call_number": 1, "purpose": "round-1-review", "timestamp": "2026-04-15T14:33:00+08:00",
 "model": "<reviewer model actually used>", "duration_ms": 142000, "status": "ok"}
```

Use `"status": "error"` for failed calls and keep the raw error text.

## Modes

`--- trace: full` (default) saves everything; `meta` saves metadata only (for
sensitive projects); `off` disables tracing.

After writing a trace, append one line to `.aris/meta/events.jsonl`:

```json
{"event":"review_trace","skill":"auto-review-loop","purpose":"round-1-review","trace_path":".aris/traces/auto-review-loop/2026-04-15_run01/","status":"ok"}
```

## Debugging with traces

When a verdict is surprising (a score drops after a fix round, a claim verdict
contradicts an earlier one, the reviewer "forgets" a concern), read the traces
before calling the reviewer again: `diff` the two rounds' `.response.md`, grep for
where the assessment turned (`however|but|concern|missing`), and check that the
evidence was actually in the files the request pointed at. Cite the paragraph
where the judgment changed; quote a dropped concern verbatim in the next prompt.
Re-running without reading the trace buys a new opinion, not an explanation.

## Privacy

`.aris/traces/` is project-local and belongs in `.gitignore`. Traces may contain
confidential research content; use `--- trace: off` when required.
