# Output Composition Protocol

A skill running **under an orchestrator** (`/idea-discovery`, `/research-pipeline`,
`/grant-proposal`, ...) folds its findings into the orchestrator's single canonical
deliverable instead of scattering overlapping files. Run on its own, the same
skill writes its files exactly as its SKILL.md documents.

## Signal (explicit, fail-safe)

- **Composed** if and only if the arguments contain `— composed: <canonical-path>`,
  e.g. `— composed: idea-stage/IDEA_REPORT.md` (the file may not exist yet).
- `— standalone` or `— composed: false` forces standalone and wins any conflict.
- **No directive ⇒ standalone.** An existing report on disk (say, a leftover
  `IDEA_REPORT.md`) never implies composed mode; guessing would swallow a
  standalone user's output.

## Composed mode

1. Hand unique findings to the orchestrator for inlining (a section, appendix or a
   linked file it manages) instead of writing standalone summaries such as
   `LIT_LANDSCAPE.md` or `RESEARCH_REVIEW.md`.
2. Delete mid-phase scratch files once their content is inlined.
3. Audit trails stay where they belong: review traces in `.aris/traces/`
   (`review-tracing.md`); the report cites the trace path.
4. Keep reusable artifacts (a pilot script, a small results file); discard
   disposable ones (launcher logs, smoke files, redundant `*_summary.json`) once
   their numbers are in the report.

## Orchestrator duties

Own exactly one canonical deliverable and pass `— composed: <path>` to each
sub-skill it wants folded; inline what they return (or link stage directories it
manages, such as `refine-logs/`); skip `MANIFEST.md` below its threshold
(`output-manifest.md`). At the end the deliverable's directory holds the report
(and its `.html`), reusable scripts and results, managed stage directories, and
nothing else that duplicates the report.

`output-versioning.md` governs *how* a written file is versioned; this protocol
decides *whether* a sub-skill writes one at all. `output-language.md` applies in
both modes.
