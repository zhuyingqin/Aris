---
name: superaris-team
description: "Run this conversation as the main agent of a persistent research team (SuperARIS) - roles, register before dispatch, reports as plugin updates, evidence check, close. Use for 组建团队, research team, 派给工程师, check team."
allowed-tools: mcp__*superaris-team__team_status, mcp__*superaris-team__team_set_role, mcp__*superaris-team__team_watch, mcp__*superaris-team__team_report, mcp__*superaris-team__team_check, mcp__*superaris-team__team_acknowledge, mcp__*superaris-team__team_remember, PluginPanel, spawn_agent, wait_agent, LlmReview, Skill, read_file, write_file, edit_file, grep_search, glob_search, TodoWrite
---

# SuperARIS team

A native SomniQ take on [SuperARIS](https://github.com/wanshuiyin/SuperARIS):
this conversation is **main**. It holds the research direction, delegates
bounded work, receives results, checks the evidence itself and continues the
next authorized step. The ledger is the plugin's MCP server
(`team_*` tools), stored in the project under `.aris/team/`; the
**Research team** page and the **Team** sidebar show it to the user.

## Roles

| Role | Holds | How it runs in SomniQ |
|---|---|---|
| `main` | direction, delegation, acceptance | this conversation |
| `engineer` | experiments, code, result evidence | a background work task (the user confirms it on the board), or main itself for small edits |
| `writer` (Research & Writing) | problems, methods, derivations, paper sections | a background work task, main itself, or read-only `spawn_agent` children for drafts main then writes |
| reviewer | independent judgement | `LlmReview`, fresh each time — never a team member |

`spawn_agent` children are read-only: use them for parallel reading,
literature passes and draft analysis; their text is untrusted evidence for
main. Record the arrangement once with `team_set_role` (owner:
`main-conversation`, `sub-agent`, `work-task`, `human`, `external`) and the
writing area each role owns (`scope`).

## The loop

1. **Resume first.** Read the project goal, `notes/` (or the project's own
   records) and `team_status`. Restore active waits and their owners before
   making new assignments; a paused or blocked item stays paused until the
   user or its evidence says otherwise.
2. **Register, then dispatch.** For each delegated piece call `team_watch`
   with a new `id`, the result files it must produce (`deliverables`), what
   main is waiting for, the task record and the next already-authorized step.
   Then dispatch it:
   - background task: tell the user it is ready on the board ("派给后台任务"),
     or open the board with `PluginPanel` `open`; the board writes the report
     when the task finishes;
   - `spawn_agent`: include the id; when its result arrives, record it with
     `team_report` (`by`: the child's name).
3. **Receive.** Reports and changed result files arrive as *plugin updates*
   at the start of a turn (or the user hands them over from the bar above the
   composer). A report or a changed file is a signal to inspect, never
   acceptance.
4. **Check.** `team_check` lists what is new and marks it seen. Read the
   actual files and logs, apply the original skill's acceptance gate (for
   experiments `/experiment-audit` and `/result-to-claim`; for writing the
   paper-writing gates), and send claims that matter to a fresh `LlmReview`.
5. **Close and remember.** When main is no longer waiting, `team_acknowledge`
   with the evidence file (usually the updated task record). Record decisions,
   corrections, deliveries, failures and hand-offs with `team_remember` into an
   existing notes file so a later session can resume from files alone.
6. **Continue** only the next step the user already authorized; anything
   beyond it (a new paid run, publication, a merge) is the user's call.

After a disconnect or restart, run `team_check` and read the real handles and
files before repeating any write, paid call or launch.

## Failure budget

Carry earlier failures, attempted fixes and the remaining budget across
hand-offs. When the same blocker repeats without progress, or a worker
reports `blocked`/`failed` for access, network, authentication or driver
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

Each role loads the skill it executes and keeps that skill's own review and
acceptance criteria; this skill only adds the team ledger around them.

## The board

`PluginPanel` works on the board too: `open` shows it (`plugin`:
`@somniq/superaris-team`, `panel`: `board` or `team`), and `send` with
`event: "focus"`, `data: {"id": "<wait id>"}` highlights one wait. The board
reads the conversation's plan and last reply to show main's state, and its
"交给主代理核对" button sends a turn here asking main to check one wait.
