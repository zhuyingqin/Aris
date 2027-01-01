# Fan-Out Pattern

When a skill needs breadth (many candidate ideas, sources, attack angles, proof
obligations, draft sections), it may fan generation out across worker agents.
**Workers generate candidates; they never score them.** The verdict stays one
independent step (`LlmReview`) or a deterministic verifier, identical however the
generation was dispatched.

## Limits

```yaml
max_shards: 8          # freeze the full unit list first, then partition
max_concurrency: 4     # spawn_agent workers running at once
shard_max_turns: 8
recursion: false       # a worker never spawns workers
coverage_receipt: required
```

Workers are read-only `spawn_agent` leaves: no delegation, no shell, no writes to
shared files. Each prompt repeats the shard id, the output schema, and that the
worker proposes and never judges. Collect with `wait_agent`. A failed, malformed
or timed-out shard gets at most one sequential retry by the executor itself (no
replacement worker). Without `spawn_agent`, run the same shards one at a time in
the executor; the jury step does not change.

After collection, emit a **coverage receipt**: planned / completed / failed shard
ids, planned / covered / uncovered unit ids, and a mechanically computed
`coverage_complete`. It proves coverage only, never quality.

## Shard output

Structured, not prose: `shard_id` plus a keyed list.

```json
{"shard_id": "lens:scaling-regime",
 "candidates": [{"kind": "idea", "payload": "...", "provenance": "lens:scaling-regime",
                 "dedup_key": "<normalized title or claim stem>"}]}
```

Extraction shards over a fixed input set return `entries[]` with
`source_unit_id`; `dedup_key` is the input's canonical id (a paper id), or for
discovered items (proof obligations) a deterministic id from the source unit and
order (`section-4.2:OB-003`).

## Merge, dedup, then jury

On the executor, before the jury: cluster by `dedup_key`, drop exact duplicates,
collapse near-duplicates into one representative plus a count, sort or cap only
by a declared field the source returned. Dropping or re-ranking a candidate
because the executor thinks it is weak is judgment and belongs to the jury. Dedup
first keeps the expensive reviewer call small.

## When not to fan out

If the deliverable **is** a verdict (`/novelty-check`, `/research-review`,
`/experiment-audit`, a meta-review), fan out only the evidence gathering; the
verdict stays a single independent call. N workers each "assessing novelty" are N
correlated opinions, not a panel.

## Safety

- Workers never write shared state; the executor writes once, after dedup and,
  for durable content, after screening (`injection-hygiene.md`).
- When the jury reviews work built on an earlier artifact (a prior phase's claim,
  a cited number), give it that artifact's path and ask it to check the
  dependency too, so one wrong upstream assertion is not amplified.
- Grant `spawn_agent`/`wait_agent` in `allowed-tools` only to skills whose body
  actually fans out, and cite this file there.
