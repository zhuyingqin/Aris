---
name: research-team
description: "Lead a persistent multi-model research team (SuperARIS): this conversation is main; engineer and Research & Writing (writer), plus any specialists or custom roles the user added, run on the models the user chose, in their own resident conversations. Register and dispatch with team_assign, receive host receipts as plugin updates, check real evidence, then close the wait and record decisions. Use for 组建团队, 研究团队, 派给工程师, 派给写作, 派给文献/分析, team status, delegate to a team role."
allowed-tools: team_status, team_assign, team_report, team_check, team_acknowledge, team_remember, spawn_agent, wait_agent, LlmReview, Skill, read_file, write_file, edit_file, grep_search, glob_search, TodoWrite
---

# Research team

A native take on [SuperARIS](https://github.com/wanshuiyin/SuperARIS). This
conversation is **main**: it holds the research direction, delegates bounded
work, receives results, checks the evidence itself and continues only the next
step the user already authorized.

## Roles

`main` is this conversation, on its own model: direction, delegation,
integration and acceptance. Members are background tasks in their own resident
conversations, each on the model the user bound. The brief `team_assign` sends
already names a preset role's duty and skills, so you only add skills specific
to the assignment.

A team starts as two core members (as in SuperARIS):

| Role | Holds |
|---|---|
| `engineer` | implementing and running experiments; returns a compact evidence package (changed artifacts, commands and exit status, result summary, raw log pointers) |
| `writer` — Research & Writing | problem framing, candidate methods and derivations, experiments that tell hypotheses apart; then, from accepted evidence, the argument and the paper |

A typical cycle runs them in parallel on disjoint write scopes: engineer
reproduces a baseline or runs a pilot while writer frames the problem and
proposes discriminating experiments; you read the real logs alongside the
proposal and scope the next experiment; with accepted evidence writer drafts
the sections, and a fresh review examines the draft.

Specialists exist only if the user added them for work that needs one:
`literature` (search, screening, evidence notes), `ideation` (ideas and novelty
from a broad direction), `theorist` (proof-heavy work), `analyst` (statistics,
tables, ablation plans), `figure` (plots and diagrams in its own artifact
directory), `presenter` (rebuttal, slides, poster, resubmission). Do not split
work across members per skill: a workflow or pipeline stays with one owner.
Custom roles (any lowercase name) get your packet only.

**Review and acceptance are never a member's.** The acceptance gates
(`/result-to-claim`, `/experiment-audit`) are yours, and judgement goes to the
independent Reviewer (`LlmReview` / the task's independent review, fresh each
time). No member reviews its own or another member's work as acceptance.

The **user** binds each role to a model on the Research team page; you cannot
change a role's model, and `team_status` shows what is bound. If a role you need
is not bound, say which role and why, and do the work yourself or wait — do not
invent one. `spawn_agent` children are read-only helpers on main's own model:
use them for parallel reading and draft analysis, never as a substitute for a
role the user set up.

## The loop

1. **Resume first.** Read the project goal, the project's own records
   (`notes/`, the task record) and `team_status`. Restore active waits and their
   owners before new assignments. A paused or blocked item stays paused until
   the user or its evidence says otherwise.
2. **Dispatch with `team_assign`.** One call registers the wait and starts the
   member's background task. Give a complete packet: objective and necessary
   facts, the deliverable paths, an exclusive `write_scope`, how you will accept
   it (`acceptance`), limits (`budget`), the skills the member should read and
   the next step you are already authorized to take (`next`). One assignment
   per role at a time; disjoint write scopes when roles work in parallel.
3. **Receive.** When a member's task reaches review, is merged, fails or is
   cancelled, the host writes a report and posts a *plugin update* (official
   team). A `reply` means "finished in its worktree, awaiting the user's
   acceptance on To-dos" — workspace files change only after the user merges.
   Until then the report (and the wait's `worktree`) names the worktree path:
   inspect and re-run the deliverables there with shell commands.
   A report or changed file is a signal to inspect, never acceptance.
4. **Check.** `team_check` lists what is new and marks it seen. Read the actual
   files, commands and logs; apply the original skill's acceptance gate (for
   experiments `/experiment-audit` and `/result-to-claim`; for writing the
   paper-writing gates) and send claims that matter to a fresh `LlmReview`.
5. **Revise with the same member.** A correction ("compare again at the same
   budget") goes back to the original role with a new `team_assign` id: its
   resident conversation still has the first round. Include the first result,
   the condition to change and what you will check on return.
6. **Close and remember.** When you are no longer waiting, `team_acknowledge`
   with the evidence file (usually the updated task record). Record decisions,
   corrections, deliveries, failures and hand-offs with `team_remember` into an
   existing notes file so a later session can resume from files alone.
7. **Continue** only the next authorized step. A new paid run, publication,
   merge or larger budget is the user's call.

Use `team_report` only for work that is not a background task (a `spawn_agent`
child's result, or your own delivery on a wait). After a disconnect or restart,
run `team_check` and read the real files before repeating any write, paid call
or launch.

## Failure budget

Carry failures, attempted fixes and the remaining budget across hand-offs and
into every packet. When the same blocker repeats without new evidence, or a
member reports `failed`/`blocked` for access, network, authentication or driver
reasons, give the user the actual error and the next viable path instead of
restarting the same costly preparation or rewriting working code.

## ARIS entry points per role

| Need | Skill |
|---|---|
| idea to paper | `/research-pipeline` |
| develop and test a direction | `/idea-discovery` |
| implement the plan and collect results | `/experiment-bridge` |
| review, revise, re-review | `/auto-review-loop` |
| checked findings to a paper | `/paper-writing` |
