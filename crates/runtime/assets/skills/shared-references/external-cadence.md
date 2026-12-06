# External Cadence

A scheduler (SomniQ `ScheduleCreate` tasks, cron, a periodic wake-up) decides
**when** an agent wakes. It never decides **who** judges or **whether** a result
is accepted. **Schedule the wait, never the verdict.**

## Schedule these (external-world waits)

The agent waits on a fact in the outside world and judges only machine-checkable
completion (`acceptance-gate.md`, Type A):

- job completion / GPU availability (`/monitor-experiment`)
- training-health checks on W&B (`/training-check`)
- queue position for visibility only (never a second poll loop competing with
  `/experiment-queue`'s own scheduler)
- an overnight pipeline heartbeat that detects a stalled phase and nudges it
- a daily literature sweep for new papers in a tracked direction

Offer a scheduled task only when the user wants one; it takes effect after they
confirm. The scheduled body reports status and triggers the next external step;
when the wait ends in a verdict, that verdict step runs once, afterwards.

## Never schedule these (verdict-bearing loops)

`/auto-review-loop`, `/auto-paper-improvement-loop`, `/research-review`,
`/result-to-claim`, `/experiment-audit`, `/paper-claim-audit`, `/citation-audit`,
`/proof-checker`, `/kill-argument`. They already iterate with their own
round-to-round state; a timer reruns a verdict when nothing changed, loses the
previous round's findings, and burns tokens. `/dse-loop` also loops internally;
do not wrap it either (scheduler duplication; its objective stop gate is Type A).

A heartbeat may say "keep going", never "good enough".

## Liveness

A heartbeat dies with its session. For an unattended remote loop, rewrite a small
state file as the first action of every iteration and, on a server with
`watchdog.py`, register it:

```bash
python3 "$WATCHDOG" --register '{"name":"<run_id>","type":"loop","state_file":"<heartbeat file>","stale_after_seconds":21600}'
python3 "$WATCHDOG" --unregister "<run_id>"   # on completion
```

`stale_after_seconds` must comfortably exceed the longest single iteration. The
watchdog only marks `STALE` / `MISSING` / `COMPLETED` in its summary; it never
restarts anything.

## Stall detection and structural pivot

Count, don't vibe: each iteration, record the number of NEW concrete findings
(evidence added, hypothesis falsified, candidate direction), via `iteration_log.py`
when resolved (`integration-contract.md` §2; warn and skip otherwise):

```bash
python3 "$ITER_LOG" note <root> <run_id> <phase> <new_findings> [--direction "..."]
```

It returns `stale_count` and `pivot`. At 2 consecutive zero-finding iterations,
change a **structural** constraint (frame, objective, data, representation), not a
tactical parameter, and pick a direction unlike every one already tried (check
research-wiki Failed Ideas and the ledger). At 4, flag the human and stop nudging.

## Restart instead of patching

For one implementation attempt that keeps failing (build, training script, eval
harness): after 1-2 failed patches on the same failure, discarding the attempt and
rebuilding cleanly from the plan is a normal move, often cheaper than a third patch.
A restart may delete only the attempt's own code, configs and build artifacts,
never the plan/contract (`research_contract.md`, `EXPERIMENT_PLAN.md`,
`PAPER_PLAN.md`), trackers and state files, `.aris/traces/`, collected data or
completed results; when unsure whether a path is attempt or state, it is state.
Escalate to the human when the plan itself looks missing, ambiguous or wrong, or
when two clean rebuilds fail the same way. A restart uses a retry-budget slot.

## Autonomous mode

With the human checkpoint off (`AUTO_PROCEED=true`) or under a heartbeat, do not
stall on a question: resolve routine ambiguity, act, and log the decision and its
reason. Explicit gates (a missing venue/target, a submission or patent step,
anything marked as needing sign-off, paid or external actions) still stop and
wait; if unsure whether a gate is explicit, treat it as explicit.
