# Output Manifest Protocol

Keep a `MANIFEST.md` in the project root **only when a run produces more than 15
artifacts**. Below that, do not create one: a manifest for a handful of files is a
duplicate index that has to be kept in sync (`output-composition.md`). Above it,
append one row per output file.

## Format

If `MANIFEST.md` does not exist, create it with:

```markdown
# Research Output Manifest

| Timestamp | Skill | File | Stage | Description |
|-----------|-------|------|-------|-------------|
```

Example rows:

```
| 2025-06-15 14:30 | /idea-creator | idea-stage/IDEA_REPORT_20250615_143022.md | idea-discovery | 12 ideas for "LLM reasoning" |
| 2025-06-15 14:30 | /idea-creator | idea-stage/IDEA_REPORT.md | idea-discovery | latest copy |
```

Stage values: `idea-discovery` (idea-creator, idea-discovery, novelty-check,
research-review), `implementation` (research-refine, experiment-plan,
experiment-bridge, run-experiment), `review` (auto-review-loop), `paper`
(paper-writing, paper-write, paper-compile).

## Prerequisite check

When a skill depends on a file from an earlier stage, look at the stage-scoped
path, then the legacy root path (`output-versioning.md` § Path fallback). If
neither exists, warn ("Expected {file} from {skill}; run {skill} first?") and
continue; the user may have it elsewhere.
