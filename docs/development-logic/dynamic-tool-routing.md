# Dynamic tool routing

Ordinary Desktop Chat keeps a complete executable tool catalog but sends only
a bounded, task-relevant schema projection to the model. This reduces repeated
request-prefix cost without changing what the permission system authorizes.

## Invariants

- Routing controls model visibility only. The full tool catalog remains the
  source for execution and permission checks.
- Autonomous workflow stages keep their existing explicit allowlists and do
  not use dynamic routing.
- `ToolSearch` is always part of the core projection and is never evicted.
  An explicit selection, exact name or single match can expand the native
  projection before the next provider request in the **same** user turn.
  Only one expansion that changes the projection is allowed per turn.
- Unknown names returned by a tool are ignored; routing can activate only names
  that were present in the turn's original catalog.
- Except for `ToolSearch` itself, the whole current catalog is searchable. Visibility is decided
  per turn, so a permanent exclusion list would make exactly the routed-away
  core tools (`write_file`, `edit_file`, …) unrecoverable.
- Every initial decision is written to the wire trace as `tool.routing`.
  Provider `llm.tools_snapshot` events record the schemas actually sent.

## Rollout and rollback

`ARIS_DYNAMIC_TOOL_ROUTING` is resolved once when the process starts:

- `on` (default): send the routed subset and allow ToolSearch expansion.
- `shadow`: compute and trace the proposed subset, but send the full catalog.
- `off`: retain the legacy full-catalog behavior.

The cold plan targets 20 tools. It includes core file/search/continuity tools and adds profiles for
code changes, browser/UI work, research, web retrieval, compute, media, mail,
and explicit agent/skill or Oracle requests.

## Budget

Two separate bounds:

- **20** slots for initial guesses. Carry-forward, cache reuse and collaboration
  companions may occupy additional slots up to the live limit.
- **24** live tools at any point in the turn, including everything `ToolSearch`
  activates afterwards. The headroom lets one search land a whole capability
  family before anything has to be evicted.

Allocation order inside the initial 20: pinned core → tools the prompt names
outright → the *required* bundle of every matched intent → the secondary core
set → optional extras round-robin across intents. Required-before-optional is
what keeps a mixed request ("fix the UI, then verify in the browser") from
having its second half starved by the first.

Each intent declares what it cannot execute without:

| intent | required |
| --- | --- |
| create a file | `write_file` |
| modify a file | `read_file`, `edit_file`, `multi_edit` |
| multi-file investigation | `read_files`, `glob_search`, `grep_search` |
| locate text across documents | `WorkspaceBatch` |
| independent edits across documents | `WorkspaceBatch`, `WorkspacePatch` (reuse current anchors when known) |
| browser acceptance | `*browser_navigate`, `*browser_snapshot`, `*browser_click`, `*browser_evaluate` |

## Search and eviction

`ToolSearch` ranks the current kernel + MCP catalog together. Exact names
(including an MCP trailing segment) outrank local bilingual capabilities,
name substrings and descriptions. `+term` requires that term. An empty
re-ranking is authoritative: do not restore blocked kernel hits. A keyword
search defaults to eight candidates; `select:name_a,name_b` returns up to
16 names in request order regardless of the keyword limit.

A broad ranking lists candidates without spending the expansion. An exact
selection, a matching literal name, or a single returned match can request
native schemas. On a real change both provider adapters project the **current**
registered definitions and the runtime updates its overhead estimate. No schema
is trusted from a result or duplicated into history. This trades at most one
mid-turn tool-prefix invalidation for the ability to call newly discovered
tools, including with providers requiring native declarations. No-op requests,
implicit hints and calls to hidden tools do not change the prefix.

The live count cap is hard for expansions. Pins and admitted names are protected
from the soft token budget. Evict optional tools by LRU, breaking unused ties
from the tail of the initial schema list. A second expansion or overflow is
reported as deferred for the next turn; carry-forward is subject to the new
catalog and budget. Executing a hidden tool does not republish it automatically.
PDF page-view suggestions are implicit hints, not searches. None of these
operations grants execution permission, skips hooks or changes the review role.

## Observability

`tool.routing` records the initial plan. Successful routed searches distinguish
`matches` (candidates), `available` (matching visible definitions), `activated`
(newly published), `deactivated`, `deferred_until_next_turn`, `active_tool_count`
and `next_step`. `pending_mcp_servers` lists configured servers that failed to
provide tools. Only real changes emit `ToolRoutingChanged`; newly deferred
names emit `ToolRoutingDeferred`. Check provider snapshots, not just search
results, for what was actually sent. See the [offline replay](workspace-edit-efficiency.md).
