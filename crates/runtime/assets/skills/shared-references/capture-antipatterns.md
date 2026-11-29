# Capture Anti-patterns

Durable knowledge (research-wiki idea / claim / experiment nodes, lessons) is
re-read in every later session, so operational noise stored there hardens into a
self-cited falsehood. A research finding about what failed (research-wiki Failed
Ideas) is worth keeping; transient tooling state is not.

| Do not store | Example | Store instead |
|---|---|---|
| Environment-specific failure | "pip failed: No module named torch", "command not found" | The fix, the missing dependency, the correct config |
| Transient error | "got a 429", "CUDA OOM", "connection refused" | Nothing, or the retry/backoff that worked |
| Negative tool-capability claim | "the reviewer can't handle long files", "LiteratureSearch is broken" | The workaround, or "needs flag X" |
| Single-run narrative | "in run 47 the loss spiked at step 300" | Only the class-level rule it implies ("LR > 3e-4 diverges on this model") |

**Store how to fix it, never "X can't do Y".** A negative claim about your own
tools is the most harmful capture: it keeps being cited long after the cause is
gone. Research findings about a model or method ("fails on OOD inputs") are fine.

## Screen

`capture_filter.py` (resolve per `integration-contract.md` §2; Policy B) flags the
mechanical classes: raw error text, transient errors, and "is broken / can't"
phrasing about a few named review backends (MCP servers, W&B). Negative claims
about other tools (SomniQ's own included) and single-run narratives are your
judgment.

```bash
python3 "$CAPTURE_FILTER" note.md    # exit 1 + reasons if an anti-pattern is found; - reads stdin
```

On a flag, rewrite the note to the fix or drop it. The screen may reject on its
own; passing it is not acceptance: a note that becomes a load-bearing claim still
goes through the independent reviewer (`acceptance-gate.md`).
