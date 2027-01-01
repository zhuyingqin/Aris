## v0.5.2 (2026-12-31)

- **Journal Advisor** - install the standalone plugin to search by title, ISSN, acronym or research topic using your SomniQ account. Go, Plus and Pro members pay 1 credit (0.01) per successful search, including searches with no results. Opening the page and inspecting a result are free.
- **Data protection** - the catalog stays on the server. Searches return a small ranked selection without bulk export, offline snapshots or automatic background queries. Only the search terms and filters you submit are sent; no manuscript or project files are uploaded.
- **Plugins** - download the official plugin packages separately from this release. Search services are excluded from the chat model picker.

## v0.5.1 (2026-12-30)

- **Read-only agent programs** — combine file searches, reads and table queries in a single DataScript. Independent reads can run four at a time, identical requests share execution, and consecutive scripts can reuse version-checked results within a turn.
- **Workspace edits** — locate related changes across files, reuse unchanged text snapshots and apply revision-checked patches with per-file results. Writes and independent review remain separate from scripts.
- **Research and literature** — improve library management, citation and reading settings, local library tooling, document extraction and OCR. Add journal advisor preparation and verification tools.
- **Desktop workflows** — update account access controls, computer-use and screenshot handling, chat rendering, model settings and usage reporting.

## v0.4.100 (2026-12-27)

- **Research continuity and review flow** — improved long-running task progress, session continuity, independent review routing, and recovery handling across the shared runtime and desktop.
- **Document and PDF workflows** — added more reliable PDF rendering/text extraction, visual document reading support, and evidence/document export improvements.
- **Desktop chat and extensions** — refined composer, reasoning, token-usage details, project navigation, plugin panels, and model settings, including OCR model configuration and bundled OCR resources.
- **Reliability and tests** — expanded runtime, tools, Tauri, and frontend coverage for the new workflow and document capabilities.
# ARIS-Code Changelog

## v0.4.99 (2026-12-19)

- **Local research tables** — Chat can filter, deduplicate and aggregate
  CSV and JSON data with DataQuery. Results retain source versions, row
  references and exclusions. Exporting evidence requires a separate action.
- **DataScript enabled by default in ordinary Chat** — multi-table comparisons
  and custom statistics can run in a separate, resource-limited JavaScript
  process. Scripts can query declared tables, with no direct network or file
  access. Intermediate pages stay local. Returned values and error summaries
  may be sent to the model. Set `ARIS_DATA_SCRIPT=0` before launch to disable
  scripting while retaining DataQuery.
- **Token usage and long conversations** — inspect request-level usage,
  cache reads and estimated cost in Chat. Tool and skill budgets and more
  stable prompt ordering help reuse cached context across turns and compaction.
- **Desktop improvements** — updated Chat controls and waiting feedback,
  model-specific thinking settings, the literature library, official plugin
  cards and the Patents & copyright workspace.

## v0.4.98 (2026-12-16)

- **Chat kernel and plugin packs** — official plugins and skill packs declare
  when they apply instead of being hard-coded in the Chat. Each turn switches
  on at most three packs (a named tool or skill first, then keywords, then
  skills recent turns used); the system prompt keeps one capability card per
  pack and the switched-on packs' skill descriptions travel with the turn.
  The skill text sent every turn drops from 14,589 to 2,690 characters. User
  plugins can declare the same in `agent.json`.
  - Patent and software-copyright skills move into a new official plugin
    `ip` (intellectual property, off by default). While it is off, its skills
    are refused with the plugin's name and where to turn it on, and the
    patent starter card in a new chat is replaced by a research-materials
    card.
  - Removed skills: research-wiki and wiki-enrich (they duplicated the
    literature library and knowledge base), and paper-figure, figure-spec and
    mermaid-diagram (figures go through latex-diagrams and SomniImage), with
    their helper scripts. Skills now call cross-model checks "independent
    review" through `LlmReview` instead of naming codex or gemini.
- **Somni image size and quality** — Settings › Models › Somni image gets a
  default resolution and a default quality; Figure studio panels pick their
  own size (up to 2K) and quality, frozen in the panel manifest. Sizes are
  checked against GPT Image rules before anything is paid for, and xhigh/max
  quality is offered only for gpt-image-2.5 and later.
  - When the returned image is smaller than requested, the chat card and the
    task panel show requested → actual size.
  - A cancel that arrives after the image was generated saves the image
    first and says where it is.
  - Chat reference images are scaled to a 2048 px long side before upload.
- **Multi-machine compute** — the cluster page and Remote control show each
  computer's CPU, memory, GPU and disk load (only peers on 0.4.98 or later
  are asked). Leases detect a lost machine and reconnect, shards can retry,
  and shards are placed by CPU, memory and GPU needs.
  - Work from other computers runs at low priority under a memory cap, and
    the owner comes first: "only while idle" and "pause on battery" hand
    running shards back without charging them.
  - Joining a pairing through the managed gateway proves the account; the
    account credential is sent only to the managed gateway, never to a
    gateway named inside a pairing link.
- **Remote control** — a paired phone can send one JPEG (at most 60 KiB)
  with a chat message; the image is part of the idempotent request.
- **Computer use review fixes** — a UWP frame is judged by the app it hosts
  (protected when that cannot be resolved); elements of protected processes
  are skipped with their subtrees, and a window embedding a protected child
  window cannot be captured; processes running above the helper's integrity
  level are protected. Approvals are bound to the session and tool call, and
  a timed-out helper is restarted. In computer-use mode plugin pages receive
  neither the plan nor the last reply and cannot ask the chat.
- **Project brief card** — redesigned around the current focus and goal with
  details one click away; drift from the main line comes first, the
  placeholder mission is hidden, the Reviewer switch sits in the header and a
  bar shows context usage.
- **Models and composer** — GPT-6 Astra reasoning levels start at low (it
  requires reasoning); the composer and model menu use fills and spacing
  instead of outlines.
- **Cleanup** — file edits and the change ledger build patches through one
  shared module; three-way merge of external changes and session-file
  scanning drop their duplicated loops; the unused literature `MathText`
  component and PDF find-highlight layer are removed.

## v0.4.97 (2026-12-07)

- **Multi-machine compute (official `cluster` plugin, off by default)** — one
  verification job (seeds, parameter sweeps, test shards, cross-machine
  replication) is split into shards and run on this computer plus online
  paired computers.
  - `cluster_status` / `cluster_run` / `cluster_wait` / `cluster_cancel`
    tools, an approval card in Chat and a "Multi-machine compute" page with
    each shard's machine, status and duration.
  - A scheduler queues shards by free slots instead of refusing; a machine
    that drops out has its shards marked Lost and reassigned, and late results
    from it are discarded. Batches resume from their ledger after a restart.
  - Replicate mode compares artifact digests and metrics across machines and
    records each machine's environment fingerprint (Python, packages).
  - Paired computers get a separate "accept batch jobs" switch.
  - Local compute jobs run in a Job Object, so processes a script detaches no
    longer keep a job running forever; `ComputeJobSubmit` reports anything but
    `succeeded` as a failed tool call.
- **Zotero import** — import the personal Zotero library from the running
  app (local API) or from a read-only copy of `zotero.sqlite` when Zotero is
  closed. Collections, notes (kept as HTML, shown as plain text), annotations
  and attachments arrive through the same identity resolver as file imports;
  stored files are copied and linked files stay linked. Import shows
  progress, can be cancelled, and re-importing refreshes the mapping instead
  of duplicating items. No Zotero code is used.
- **Literature fixes** — library writes are pinned to the project the
  Literature page was opened in; full-text index deletes use a rowid map
  instead of scanning the whole index.
- **Research team roles** — the team starts with two core members (engineer,
  research & writing) and six specialists can be added on demand from a new
  Add role panel; no member holds an acceptance gate, which stays with the
  independent Reviewer.
- **Chat and navigation** — "New task" opens in the header's project even
  when it has no conversation yet; the navigation rail shows up to eight
  plugins and the More menu lists the rest.
- **AtomGit installer mirror (CI)** — a new `Sync installers to AtomGit`
  workflow copies the Windows and macOS installers of each published release
  to an AtomGit release and verifies every upload by downloading it back.
  The in-app updater is unchanged.

## v0.4.96 (2026-12-06)

- **Tools no longer hang, and Stop stops them** — a grep in a large non-git
  folder could walk node_modules and read multi-GB files for minutes.
  - grep and glob share a search budget: Stop interrupts them, they give up
    after 45 seconds, skip files over 16 MiB and binary files, skip dependency
    folders, and stop once `head_limit` is reached. Results carry a `note`
    when the search was cut short. glob no longer walks outside the readable
    roots, and an empty `git ls-files` falls back to a directory walk.
  - Notebook tools honour Stop; a timed-out cell interrupts its kernel and
    later cells do not run.
- **Parallel tool batches work again** — read-only calls in one model message
  run together (broken since 0.4.60). A batch that mixes local and MCP calls
  runs the parallel-safe local calls together.
  - Each batch's results show as soon as that batch finishes.
  - A new `chat-tool-start` event lets the chat tell "Waiting" (an earlier
    call in the batch is still running; hover explains) from "Running".
  - After Stop, calls that never returned show "Interrupted", including
    grouped tool cards and the folded activity line, instead of "Succeeded".
  - Late tool events go back to the turn that owns them by tool id.
- **UI fixes**
  - The turn-finished bubble moved to the top-right under the header so it no
    longer covers the composer's model chip and send button.
  - The empty Scheduled tasks page shows one create button instead of three;
    the empty list offers Templates, and the heading says there are no tasks.
  - On narrow windows the Scheduled heading no longer sits under the floating
    chat-list button.
- **First-run tour and small screens** — the main window is built hidden,
  shrunk to the screen's work area, centred, and maximised when the
  configured size does not fit, so it no longer opens larger than a 1366×768
  or high-scaling screen. The tour has seven steps (welcome, project,
  composer, starters, permission, modules, settings), places its card by its
  measured size, and can be replayed from the avatar menu.
- **Dead code removed (over 15k lines)** — the unused `remote` module, the
  OAuth PKCE/callback flow, meta JSONL logging, unregistered Tauri commands
  (memory governance update/delete, Typeset history, literature RAG search and
  annotation export) and their frontend wrappers, about 10k lines of unused
  CSS and i18n keys, the old New Task dialog, the bundled mail connectors,
  and the unused `@tauri-apps/plugin-updater` npm package. Audit notes are in
  `docs/audits/`.

## v0.4.95 (2026-12-05)

- **Smaller model requests** — tool results are trimmed in the copy sent to
  the model only. The saved session, the chat diff cards and the audit log
  keep the full output.
  - File-change echoes are shortened: edit and write tools no longer resend
    diffs or file contents the model just wrote. Shell commands keep a bounded
    head of each change. Change ids and revisions are always kept.
  - Older tool results are folded once newer ones supersede them: the newest
    10 stay whole, and older large results become a short preview plus the
    path of their full output saved under `.somniq/tmp/tool-output`. The fold
    line moves in batches of 8 so the prompt cache keeps matching. Skill,
    ToolSearch, AskUserQuestion and TodoWrite results are never folded.
    `ARIS_FOLD_CONSUMED_TOOL_RESULTS=0` turns folding off.
  - On recent real sessions this cuts the tool-result text resent to the model
    by roughly half.
- **Research team official plugin (first version)** — roles bind a model to a
  standing session. Work is dispatched through To-do tasks and received by the
  host. Comes with a Team page and a `research-team` skill.
- **Turn-finished notice** — when a chat turn ends or fails in a session you
  are not looking at, SomniQ plays a short sound, shows a bubble and flashes
  the taskbar. A system notification is also sent when the window is in the
  background. Configurable in General settings.
- **Chat activity fold** — runs of thinking and routine tool steps (three or
  more) collapse into one line. The step still running stays visible. Status
  colours apply only to the card's own title row.
- **Plugin web panels** — the host can start and stop a plugin's local service
  instead of a hand-written control page. The preview render now uses real
  plugin data.
- The computer-use switch in the composer is icon-only until it is turned on.
- Dependency updates: `tauri-plugin-notification`, `@tauri-apps/plugin-dialog`
  2.9, `webview2-com` 0.39 and `windows` 0.62.

## v0.4.94 (2026-11-28)

- **Queued messages are easier to see in Chat** — while a turn runs, the send
  button stays where it always is and queues the message for after the turn
  (greyed only while the box is empty). Stop sits beside it as a quieter
  outlined button with a turning arc. The input says "Enter queues it for
  after this turn", queued messages are numbered, and plugin updates sit in the
  same tray as the queue inside the input card, so both always match its
  width. "Hand to SomniQ" on plugin updates now queues while a turn runs
  instead of being disabled.
- **Long bulk work runs as a job** — a job ledger with a host-driven per-item
  loop that stops on progress rather than on attempt counts. A `JobStart`
  approval card in Chat and a jobs area on the To-dos page show and control
  each job. Checkpoints no longer block the write that finishes an item.
- **Scheduled tasks from Chat** — `ScheduleCreate` / `ScheduleList` /
  `ScheduleView` / `ScheduleEdit` with an approval card, so the model no
  longer creates Windows scheduled tasks by hand.
- **Plugins and Chat talk to each other** — pages can ask the chat, read the
  session and post updates (`chat.ask`, `chat.session`, `chat.events`).
  `PluginPanel` can patch, open and send. Pending plugin updates are shown
  above the input and handed to the next turn.
- **Plugin pages: design constraints lifted** — pages may use the network and
  `localStorage`, see their host context, size split views by content, and
  the host probes web panels and reloads them once reachable. Authoring
  previews render the page and return a screenshot to the model.
- **Skills synced with upstream** — skill bodies trimmed (about 859 KB → 498
  KB) and the system prompt shortened by about 21k characters per turn. New
  `lean-formalize` and `paper-poster-html` skills, shared references and helper
  tools (`evidence_check.py`, `threat_scan.py`, …).
- **Prompt-cache and compaction** — sub-agent collaboration tools travel
  together so reaching the agent cap no longer triggers a mid-turn
  `ToolSearch`. Recent tools are derived from the saved session. Normal
  compaction no longer re-summarizes an existing summary when nothing new
  would be removed.
- **Window header session controls**, shared context menus in the literature
  sidebar (viewport clamping, keyboard navigation), Typeset explorer and
  history fixes, and screenshot pin improvements.
- **Example plugins**: `elsevier-journals` and `research-suite/superaris-team`.
- Removed the unused `@xterm/*` and `mathlive` dependencies. Shell scripts are
  checked out with LF line endings.

## v0.4.93 (2026-11-25)

- **Computer-use mode (first version)** — a per-chat "Computer use" switch in
  the Chat composer. It is off again after a restart and cannot be changed while
  a turn is running. In this mode the model gets only a fixed allow-list of
  tools: reading project files, asking the user, and five new window tools.
  Anything else is refused under every permission mode. MCP servers and project
  hooks do not start, and the host refuses blocked tools a second time. The
  window tools (`computer_request_access`, `computer_snapshot`,
  `computer_find`, `computer_screenshot`, `computer_release`) can only read one
  window the user picks on an approval card. The card names the model and
  endpoint that will receive the content. Password fields are never read.
  Messaging, mail, meeting, remote-desktop and other AI clients cannot be
  picked. Access ends with the turn. While a turn runs, each monitor shows a
  "SomniQ is controlling this computer" bar with a Stop button, and the window
  being read gets a red frame. Every grant and read is kept in the session log.
  The helper `somniq-computer.exe` (new `crates/computer`, Windows) is bundled
  by `npm run build:resources`.
- **Plugin capabilities** — packages declare what their servers need:
  environment variables by name, network access, and project files. Plugin
  processes now get only what was declared and approved. They do not inherit
  shell proxies, and network plugins use SomniQ's own proxy setting. Declared
  project files are run from a copy. Commands that download code at run time
  (`npx`, `uvx`, `pipx run`, …) are labelled. Upgrade and rollback reviews list
  every capability change, with a warning on anything that widens access.
  Unused package snapshots are cleaned up after 30 days.
- **Plugin fixes from the full audit** — Python bytecode is no longer written
  into reviewed snapshots. A package can declare a minimum app version. Page
  saves detect conflicting edits. Page actions that run tools need a click.
  Plugin panels can run a plugin's own tools directly (buttons, `tool` actions,
  `somniq.tool`) without going through the chat. Web panels can share the
  screen with pages.
- **Model requests** — output deadlines now count real output. Keep-alive
  chunks (SSE comments, empty deltas, `response.in_progress`) no longer keep a
  silent request alive. Each request also has a total time limit: 30 minutes,
  or 60 for single-submission artifact jobs. Set it with
  `ARIS_REQUEST_MAX_DURATION_SECS`; `0` turns it off. A request that used its
  whole time limit is not re-sent. After 10 minutes without output, the wait
  notice says the request looks stuck instead of "still reasoning", and
  context compaction shows its own progress instead of counting as a model
  wait.
- **Downloaded PDFs are checked against the requested paper** — before a PDF is
  filed, its DOI or title must match the paper that was asked for. A landing
  page that links the wrong file, or a mirror that serves another work, is now
  reported as a mismatch and the file is deleted. Before, such files were
  filed as the requested paper.
- **External images in chat** — Markdown images from other hosts and network
  paths (`\\server\…`, `//host/…`, including percent-encoded forms) are not
  loaded. A note shows the host instead.
- **Context compaction** — summaries now ask for low reasoning effort instead
  of the chat's own setting. At `max`, `gpt-5.6-luna` thought for up to 2.5
  minutes before each of a compaction's 4–6 summary calls, so one compaction
  took 7–15 minutes. `ARIS_SUMMARIZER_REASONING_EFFORT` changes the level.
  Stop now ends a compaction that is still summarizing and leaves the chat
  history unchanged; before, the summary kept running after Stop and its
  result was thrown away. Compaction between tool steps also shows
  "Compacting context" instead of a model wait.

## v0.4.92 (2026-11-25)

- **Chat history search** — past chats are indexed by character pairs, so
  Chinese text without word breaks is found reliably. A search takes about
  40–80 ms instead of about 440 ms. Deleting a chat removes it from the index
  immediately.
- **Lessons from failures** — after a turn in which a failed tool call was
  later fixed, a background call to a cheap model writes a short lesson. It
  uses the Reviewer connection when one is set, otherwise the Executor's
  cheap tier. When a tool fails, at most three lessons are appended to the
  tool result. A lesson must be for the same kind of error and share at least
  three specific words with the error. Paths, stock error wording, the
  desktop's "Recovery hint" line and English function words are not counted.
  Lessons are marked when recalled, unhelpful or stale. A lesson is deleted
  with the only chat it came from, and an hourly cleanup keeps at most 2,000.
  Settings → Memory lists the lessons. `memory_lessons_enabled` turns
  lessons off.
- **Automatic recall off by default** — past-chat excerpts are no longer added
  to every turn. In a blind review of 400 replayed real turns, 11% of the
  excerpts were useful. The model can still search history with
  `session_search`. `memory_recall_placement` (`system`, `user` or
  `alternate`) turns the block back on, and it no longer includes the current
  chat. Background memory screening (v2) is also off by default.
- **LaTeX compile** — without latexmk, compiles now run BibTeX or biber and
  makeindex when the document needs them, then rerun until references settle
  (at most four passes). Diagnostics come from the last pass's log and point
  to the right chapter file, including `\include`d ones. They also include
  BibTeX/biber errors and bad boxes. Chinese logs no longer crash the error
  summary, and `Font shape … undefined` warnings are no longer reported as a
  missing package. Waiting for an earlier compile can be cancelled, and
  Ctrl+S during a compile is queued. The Agent's LaTeXCompile uses the main
  document and engine chosen in the editor (`.somniq/typeset/settings.json`).
- **LaTeX editor** — toolbar edits can be undone, and one undo history spans
  the Visual and Code views. Compile errors show inline in the right file.
  F12 or Ctrl+click goes to a label, citation or included file. F2 renames a
  label in every file. Completion offers the document's own macros and
  environments. Citation checks use the document's own `.bib`, and duplicate
  labels across files are reported. Math previews use the document's
  `\newcommand` macros. `.bib`, `.sty` and `.cls` files open from the file
  tree in Code view.
- **Visual editor** — tables with comments, `\multicolumn` or row options can
  no longer be broken by structure edits. Visual mode now handles subfigures,
  float captions, `description` lists, footnote numbers, `\url`,
  `\textcolor` and citation variants. On a 6,800-line document a full
  rebuild takes about 115 ms (was 330 ms), and per-keystroke checks take
  about 2 ms (were about 35 ms).
- **Track changes** — Code view can record insertions and deletions. Each
  change, or all at once, can be accepted or rejected. Records are saved under
  `.somniq/typeset/tracked/` and follow renamed files.
- **Comments** — comments take replies, are highlighted in the source, open
  from a hover card and export to Markdown.
- **History** — project history compares two versions line by line. Papers,
  slides, posters and reports under `.somniq/` are now included in history and
  in project search. An AI edit to them now goes through change-set review.
- **PDF sidebar** — an outline tree that highlights the current section, and
  page thumbnails.
- **Templates** — new documents can start from IEEE (two layouts), ACM,
  Elsevier, LNCS or REVTeX, or from a Chinese or English thesis split into
  chapters. A document with a Chinese title starts with ctex and XeLaTeX.
- **Project files** — renaming a file keeps its comments, history and
  tracked changes. Deleted files go to `.somniq/trash` for 30 days. Files can
  be dragged in from the system, and a clashing name gets `-2`. Files changed
  outside the app refresh the tree. Search and replace stay inside the
  current folder and keep GBK files in GBK. Pasted images are saved in
  `figures/` next to the main document. Project zips leave out hidden folders,
  `.env` files and private keys. The demo-only "Review and revisions" panel
  is gone.
- **Scheduled tasks** — a folder containing a file Windows Git cannot store
  (such as a stray `nul`) no longer fails every task. A task that creates such
  a file no longer fails when committing. Snapshots of large folders no longer
  stall for minutes on Git's background repack.
- **Scopus (school route)** — when a paid membership group has no Scopus
  channel on the server, the error says the server is misconfigured instead of
  telling the member to upgrade.
- **Binary uploads** — pasted images and clipboard copies keep working when a
  page has fallen back from Tauri's custom-protocol IPC to `postMessage`.

## v0.4.91 (2026-11-19)

- **Context windows** — models that ship a 1M-token window inside a smaller
  family are no longer compacted at the family's floor: GLM-5.2 and GLM-5.3
  (was 200k), Qwen 3.6 Plus/Flash and the 3.7/3.8 lines including the managed
  `qwen3.8-flash` (was 256k), MiMo V2 Pro/V2.5/V2.6 and Doubao Seed 2.1 (were
  treated as unknown, 128k), and `deepseek-flash` (was 64k). `gpt-4o` and
  `gpt-4-turbo` now compact below their 128k window; the previous 160k budget
  sat above it. GPT-5.x and GPT-6 keep the 400k figure measured on the
  account gateway.
- **Model lists** — the model pickers and provider defaults list models that
  are currently served: GLM-5.3, MiMo v2.6, Qwen 3.7/3.8, Doubao Seed 2.1,
  Kimi K3.1 Pro, Gemini 4 Argon and 3.8 Flash, MiniMax M3.1 Flash, and the
  GPT-6 line. Retired or deprecated ids (Kimi K2.5, MiniMax M2.7, Gemini 2.5,
  MiMo v2.5, the 4k Doubao models, GPT-5.4 and GPT-4o) are removed. A model
  already saved in Settings is left as it is.
- **Compaction summaries** — the default summary model is only ever a model
  known to exist: the conversation's own model when it is a cheap tier, or a
  same-vendor cheap model the account gateway lists. Names are no longer
  inferred from the family (`gpt-5*` used to imply `gpt-5-mini`), and an
  Anthropic-compatible endpoint serving another vendor is no longer sent a
  Claude Haiku request. GPT sessions on the account gateway now get a model
  summary from its Luna tier. A directly configured flagship without a model
  list uses the built-in summary unless a summary model is set in Settings.
- **Queued messages** — a message sent while a chat is still answering waits
  in a queue and starts when the chat is idle. A stopped or failed turn pauses
  the queue until the user resumes it. The queue is not kept across restarts.
- **Chats keep their model** — a chat saved before chats remembered their own
  model is pinned to the model it last ran on, instead of following whichever
  default another conversation last selected.
- **Web panels** — a plugin panel can embed a web page (`ui.json` schema 3,
  `"web": "<address>"`): `https`, or `http` on localhost only. The host draws
  the frame, no package code runs, and the page gets no plugin bridge or data.
  The approval card shows the address; changing it needs approval again.
- **Links open in the browser** — `target="_blank"` links and `window.open`
  now open in the system browser. They were silently dropped on Windows.
- **Plugins for all projects** — an approved, enabled package can be turned on
  for every project on this computer and switched off per project. A global
  package is upgraded, rolled back or removed from the project it came from.
- **Panel icons** — 59 built-in panel icons (was 24), and a package may supply
  one SVG path (`iconPath`, schema 2) that the host draws itself. Navigation,
  the plugin page header, the Chat side panel and project glances show the
  same icon.
- **Plugin process isolation** — a plugin's MCP server starts with a cleared
  environment (base platform variables and the package's own `env` only), its
  own data directory as working directory, and temp files under it. Packages
  cannot set `SOMNIQ_*` variables, must write `./` for files they ship, and
  cannot place reviewer criteria where the Executor can read them. Actions on
  the plugin page are refused when the package changed since the page loaded.
  File and shell tools cannot write the plugin trust store.

## v0.4.90 (2026-11-17)

- **Spanish** — the interface is available in Chinese, English and Spanish.
  Every page, the Workflows page (previously Chinese-only), the
  app's own error and status messages, and the Code tab's VS Code UI follow the
  language chosen in Settings. Plugin manifests may add `es` text; plugin pages
  receive `locale` (`en`, `cn` or `es`) from `somniq.ready()`. Manifests that
  use `es` are not accepted by older app versions.
- **Scanned and garbled PDFs** — a new `read_pdf_pages` tool renders PDF pages
  to images the model reads directly, with optional OCR text. It uses the PDF
  and OCR engines built into Windows (no installation), else Poppler or MuPDF
  with Tesseract. When `read_file` finds no usable text layer it hands the
  model this tool instead of leaving it to install libraries or write scripts,
  and the model is told to report an unreadable document to the user rather
  than work through failing shell commands.
- **Requests stay light** — a model request carries only the six most recent
  images (two when retrying after a timeout); older images stay in the session.
  Long image-heavy turns no longer grow until the gateway times out.
- **Slides** — the `paper-slides` deck builder embeds SVG figures, adds a
  full-bleed illustration layout and illustrated cover, section and card
  slides.
- **Research plugin examples** — nine example packages under
  `examples/plugins/research-suite/` (reading cards, comparison matrix,
  literature watch, manuscript checks, claim checker, submission profiles,
  reviewer response, review rubric). Data-panel prompts may be localized.
- **Sign-in** — the login page links to password recovery.
- **Reviewer packs** — a plugin can add review criteria (`somniq.reviewer`) to
  the independent Reviewer. They apply by keyword, reach only the Reviewer's
  packet, and are used by Chat review, work-task review and workflow approval
  gates. The controller records which rubrics were sent and which were left out
  for length, reconciles each criterion's result with the Reviewer's issues
  (an unmentioned criterion is "not reported", never "met"), and turns a pass
  into a revision when a critical criterion was violated. The review panel and
  the task board show the record.
- **Plugin pages hand work to the background** — a page panel with
  `"proposeTasks": true` can propose a work task (`somniq.task`); the app shows
  the proposal and only the user's click creates or starts it. The task records
  which page asked, and the page follows it with `somniq.tasks` /
  `somniq.onTasks`: state, Reviewer verdict, summary, changed files and
  deliverables, read from the board rather than from what the task wrote back.
  New templates: `reviewer-pack`, `experiment-triage`.
- **Responsive literature and file work** — PDF import with OCR, image OCR,
  attachment reading, PDF bytes, folder duplication and Typeset project export
  run off the window's thread. OCR and PDF tools have timeouts and can be
  canceled (`literature_ocr_cancel`); PDF bytes travel as binary.
- **Safer persistence** — the experiment run library (`runs.json`), `config.json`,
  and the remote/OAuth credential files are replaced atomically under a lock,
  so concurrent updates are not lost and a crash cannot leave them missing. An
  unreadable `config.json` is kept aside before it would be overwritten.
- **Fixes** — work-task create, edit and delete now notify every view of the
  board; credentials are dropped when a web request is redirected to another
  origin; the slide builder (`paper-slides`) gains a deterministic
  `slides.json` deck builder; dead code found in the 2026-11-14 audit removed.
- **CI** — a Windows desktop job covers plugins, the review loop and its rubric
  record, work-task review, workflow gates, plugin page tasks, the run library
  and bounded subprocesses.

## v0.4.89 (2026-11-14)

- **Official plugins** — Literature, LaTeX, Figures and Mail are switchable
  official plugins. A global switch and a per-project override decide whether
  each one's page, tools, skills, settings and background work load; a project
  file may only ask for one to be off. Mail is off by default. Each run keeps
  the switch state it started with.
- **Settings and pages** — Literature settings have their own Settings page,
  hidden while the plugin is off. Typeset, Figures and Mail mount as official
  plugin page contributions; the PDF reader moved to a shared `pdf/` module
  that the Chat side viewer and the library both use.
- **User plugins and official plugins** — a user package can declare
  `somniq.requires`; it does not run while a required official plugin is off,
  and the Plugins page and approval card say which one it waits for. The
  model's file tools refuse the project plugin store, and shell, PowerShell and
  REPL commands that name it are refused before they run.
- **Research workflow fixes** — the Scopus school route is billed through the
  managed gateway, "continue" keeps the active task plan, plugin continuation
  carries the plan, the brief starts collapsed and local file errors are
  classified.
- **Windows release** — manifests and lockfiles target 0.4.89. GitHub-hosted
  Actions remain blocked by the account billing lock, so the Windows x64
  installer is built locally.

## v0.4.88 (2026-11-11)

- **Native Word work in Chat** — generate new DOCX files with local Pandoc,
  edit exact text and formatting while preserving non-target package content,
  and render final revisions through LibreOffice. Version checks, candidate
  publication, audit records and undo cover document writes.
- **Daily office documents** — convert tab-separated quotations to native
  tables, repeat table headers, skip cover numbering, change a selected section's
  orientation, populate supported content controls, accept supported inline
  revisions and clear explicitly scoped personal properties. Native contents
  indexes are calculated by LibreOffice and remain updatable.
- **Agent document workflows** — Chinese office requests expose the production
  document tools. Product guidance preserves formatting and later instructions,
  rereads structural anchors and distinguishes rendering from visual/editor
  approval. Ten natural-language cases use the shared Chat runtime; fourteen
  direct document cases retain their own checks and evidence.
- **Dependencies and validation scope** — Pandoc, LibreOffice and Python with
  python-docx/odfpy are separately installed local engines; native TOC calculation
  also needs LibreOffice's Python UNO support. Word/WPS, independent visual review
  and legacy binary .doc remain unverified. Known input-glyph and Agent narrative
  counting defects are retained in the acceptance reports.
- **Windows release** — manifests and lockfiles target 0.4.88. The locally built
  x64 installer is provided with SHA-256 checksums. The November 13 updater repair
  adds a verified signature and latest.json to the unchanged installer, promotes
  0.4.88 to GitHub Latest and synchronizes the signed Windows update to the China
  mirror. The manifest retains the installer's original build timestamp so an
  installed 0.4.88 does not repeatedly offer the identical installer.

## v0.4.87 (2026-11-10)

- **Project plugins from a conversation** — create, diagnose, install and edit
  local plugin packages in Chat, with explicit desktop approval before enabling
  executable capabilities. Packages share one lifecycle, keep version history
  and support upgrade review and rollback. Each run keeps a frozen plugin set.
- **Plugin pages and research panels** — project pages, compact Chat glances,
  tables, metrics, charts and editable notes keep research state close to the
  conversation. Custom pages run in sandboxed frames and communicate through
  the host's declared interfaces. Starter packages cover panels, pages, skills,
  task planning and Python MCP tools.
- **Reliable scheduled research work** — calendar, recurrence and Cron rules
  use explicit time zones, idempotent dispatch and delivery history. Work tasks
  also isolate changes for ordinary project folders through a private shadow
  repository, preserving review and acceptance without adding a Git repository
  to the user's folder.
- **Research continuity and independent review** — unfinished task plans keep
  their turn moving, Reviewer calls use fresh isolated child sessions, and
  project turns can read their own sub-agent reports. Chat submission locks,
  question input and Windows file writes handle their recovery paths.
- **Reading, writing and Chat polish** — select PDF text, fold LaTeX
  environments, copy rendered formulas as source, and keep visual tables,
  equations and diagram previews synchronized. Chat localizes tool states and
  presents routine inspection more quietly.
- **Release consistency** — desktop and shared Rust manifests and lockfiles
  target 0.4.87. The release workflow can build Windows x64 and macOS universal
  installers, signed updater payloads and the combined manifest from a selected
  branch, retaining the result as a draft for review.

## v0.4.86 (2026-10-22)

- **Membership payments in the desktop app** — purchase Go, Plus or Pro with
  the website's live account prices and Alipay desktop cashier. The client
  verifies the order and opens the official cashier in the system browser.
  Returning to the app refreshes membership and credits from the account service;
  retrying a failed browser launch reopens the same order.
- **Buy and upgrade from the account menu** — Free accounts get Buy membership;
  paid accounts get Upgrade membership, with a direct link to the payment panel.
  The panel identifies the current plan, defaults to the next tier where
  available, and explains full-month billing and the new period. Pro uses a
  lighter lavender palette with readable text in both themes.
- **Recoverable figure model choices** — the figure workspace keeps model
  names and choices available when saved Executor and Reviewer selections
  conflict. Tasks remain blocked until different models are selected, so the
  independent review requirement is preserved while users fix the selection.
- **Release consistency** — version 0.4.86 across desktop and shared Rust
  manifests, lockfiles and README badges, retaining Windows x64 and macOS
  universal installers, signed updater payloads and a combined update manifest.

## v0.4.85 (2026-10-20)

- **Model prices beside model selection** — Chat and model settings show compact
  price badges using DeepSeek's peak rate as the fixed 1× comparison. DeepSeek
  shows 0.5× off peak while other models keep the same peak denominator.
  Each Chat category sorts models by numeric multiplier from low to high,
  preserves equal-price order, and keeps unknown prices last. Single-model
  categories, highlight-only selection and per-request labels of 0.1 keep the
  picker consistent; detailed pricing remains available on hover.
- **Account sessions recover from access-token expiry** — account, model,
  pricing and usage requests renew short-lived access tokens and retry once.
  Refresh-cookie rotation is serialized, and temporary credential-store write
  failures retain the latest credential in backend memory for a later retry.
  Model-key failures preserve account sign-in; confirmed revoked sessions still
  sign out. Credentials remain in backend memory and the OS credential store.
- **Copy original images from Chat and previews** — image context menus resolve
  the original file, preserve PNG bytes and transparency, and convert other
  supported formats at their natural size. Enlarged previews share the same
  copy flow, including duplicate-write protection and visible retry errors.
- **Clear client upgrade requests** — SomniQ service requests identify the app
  version consistently. A server's upgrade-required response opens the update
  notice instead of appearing as a generic network or authentication error.
- **Release consistency** — desktop and shared Rust manifests, lockfiles and
  README badges target 0.4.85. Windows x64 and macOS universal installers retain
  signed updater payloads and a combined update manifest.

## v0.4.84 (2026-10-19)

- **DeepSeek search through the SomniQ account** — WebSearch now uses New API's
  managed DeepSeek search route, with account authentication and the published
  one-credit price for successful nonempty searches. Each batch sends one
  request without automatic query expansion or retries. Account-scoped caching,
  explicit permission/quota errors and bounded result-window reporting preserve
  the search evidence. WebFetch continues to retrieve and parse original pages
  locally, without calling DeepSeek Fetch.
- **Account-managed connections and protected credentials** — Desktop uses the
  signed-in account for model and research services. Third-party key entry and
  connection testing are removed; legacy settings are cleaned during migration.
  The managed model key stays in the operating-system credential store and
  process memory, rather than config files or agent subprocess environments.
  Executor and independent Reviewer model selection remain separate.
- **Allowance refresh follows real activity** — opening the account menu,
  completing a chat or drawing, and retrying a failed refresh read the server's
  confirmed allowance. Overlapping requests coalesce without losing completion
  events, and late responses cannot restore a signed-out account.
- **Reliable thinking and tool continuation** — Claude thinking requests follow
  the model's manual/adaptive protocol and supported effort levels. Required
  OpenAI-compatible reasoning content survives tool calls, compaction and
  session reloads. Summaries label internal reasoning rather than presenting it
  as a user-visible conclusion.
- **Safer Chat input and reading** — confirming macOS input-method candidates
  no longer submits the draft or activates a suggestion. Long sent messages
  have a persistent expand/collapse preview while copy and edit retain the full
  text. Account menus remain usable when the embedded Code controls reconnect.
- **LaTeX builds and library navigation** — compilation uses a shared ten-minute
  default budget with a saved per-project override. All passes consume the same
  budget; timeouts and cancellation keep diagnostics without triggering source
  repair or another build. The library preserves nested source folders, saved
  expansion, search navigation and document actions.
- **Release consistency** — updated SomniQ icons accompany version 0.4.84 across
  desktop and shared Rust manifests, lockfiles and README badges. Windows x64
  and macOS universal packages retain signed updater artifacts and a combined
  update manifest.

## v0.4.83 (2026-10-17)

- **Scopus works off campus** — Scopus searches can go through the SomniQ
  school route (`somni.ensuanx.com/research/scopus/search`), where the school
  holds the Elsevier entitlement and searches from its campus network. The route
  presents the signed-in SomniQ account and reads the school's own response
  format. Without an Elsevier key it is used from the start; with a key Elsevier
  is tried first, and a 401/403 moves the rest of that search to the school route.
  Signed out, the previous COMPLETE-to-STANDARD retry is kept.
- **Scopus availability follows the account** — Scopus counts as available with
  an Elsevier key or a signed-in account, and Settings marks the key as optional.
  School-route pages request up to 200 STANDARD records without abstract
  enrichment, to spare the shared institutional allowance; abstracts come from
  other sources for the same record. Each run records the route used, route
  switches and the school's remaining allowance. Account tokens are sent only to
  the host that issued them.
- **Version consistency** — desktop manifests, shared Rust packages, lockfiles
  and README badges use 0.4.83.

## v0.4.82 (2026-10-16)

- **Images open in an image viewer** — Chat's View image references open a
  zoomable image preview with loading and read-error states. Image file links
  use the image side panel; closing the preview restores focus to Chat.
- **Explanatory diagrams and stronger slide delivery** — bundled TikZ/Beamer
  examples cover pipelines, branches, parallel checks and feedback loops.
  Existing SomniImage generation supports conceptual illustrations alongside
  editable labels and precise vector diagrams. Slide delivery checks track a
  single content source, editable PPTX/PDF exports, rendered pages, evidence
  provenance and the independent review verdict.
- **Persistent agent collaboration** — up to two read-only child agents keep
  separate sessions, permissions, execution traces and recoverable mailboxes.
  Project Summary provides compact task navigation into the corresponding
  conversation and timeline, with explicit stop and continuation controls.
  The independent Reviewer remains separate from delegated agents.
- **Stable Chat reading and composition** — streaming reasoning and long replies
  preserve reading position. Composer controls adapt to the actual panel width;
  local file names, workflow labels and reasoning-continuation errors are clearer.
  Required reasoning fields survive compression and tool continuation.
- **Figure workspace improvements** — reusable scientific styles, responsive
  resizable panels, recoverable drafts and clearer editing controls accompany
  the Figure entry directly below Chat. Code opens with explicit workspace trust.
- **Reliable local documents and Windows commands** — PDFs bundle the character maps
  needed by the offline renderer. Saved DOCX reads preserve an open
  editor and report exclusive locks safely. Windows tools identify their shell
  and provide PowerShell recovery when a POSIX shell is unavailable.
- **Version consistency** — desktop manifests, shared Rust packages, lockfiles
  and README badges use 0.4.82. Windows x64 and macOS universal installers retain
  signed updater artifacts and the combined update manifest.

## v0.4.81 (2026-10-08)

- **Chat opens at the latest message** — returning to a kept-alive Chat waits
  for loaded history and a visible viewport before aligning the final turn.
  Delayed row measurements retain bottom alignment; scrolling into history
  preserves the reader's position when new messages arrive.
- **PDF evidence carries an explicit quality ceiling** — shared local reads and
  WebFetch use a mature extractor and label incomplete or questionable text.
  Unconfirmed text cannot become verification evidence. Formula, quotation and
  numeric checks still require original-page verification.
- **Current requests retain their authority** — saved project summaries provide
  context without blocking an explicitly requested task. Known path, quoting,
  regular-expression and edit-anchor failures provide concrete recovery hints;
  unchanged deterministic failures have a bounded retry limit.
- **Precise, reversible DOCX text editing** — Chat routes Word requests to
  indexed paragraph reads and revision-checked exact edits. Native equations,
  untouched formatting and package parts survive local text changes. Atomic
  batches, review snapshots and byte-exact undo integrate with the shared
  change ledger; protected document structures report an explicit limitation.
- **Editable native Word equations** — the bundled converters preserve command
  names, accents, limits, delimiters and matrix structure. Native OMML is the
  default requirement; unsupported conversion fails without replacing the old
  document. Image/text fallback requires an explicit option. Structural checks
  cover a nine-equation document; Word/LibreOffice page rendering remains a
  separate acceptance check.
- **Version consistency** — manifests, product lockfiles and README badges use
  0.4.81. The release workflow builds Windows/macOS installers, updater signatures
  and the combined update manifest.

## v0.4.80 (2026-10-07)

- **SomniFig research figure workspace** — generate or import a reference,
  preview it, and explicitly continue to editable SVG reconstruction. The
  Executor and independent Reviewer share the project's configured models.
  Local canvas edits, immutable versions and SVG/PNG/PDF exports preserve
  the reference and review evidence.
- **Edit SVG through conversation** — request changes to labels, arrows and
  layout against the current saved SVG. Successive turns retain applied
  requirements and create new versions, followed by independent review.
  The SVG source editor now highlights tags, attributes, strings and comments,
  with line numbers, search and undo/redo. Unsaved work and version conflicts
  are protected; failed, cancelled or unresolved requests are not replayed.
- **PNG editing with preserved history** — select a region or the whole image
  and describe the change. The Executor prepares the image instruction, while
  local composition protects pixels outside the selection. Small dimension
  differences are aligned; larger changes can be previewed and explicitly
  adopted without sending another image request.
- **Reliable model routing and waits** — account-gateway and explicit OpenCode
  connections retain separate Executor/Reviewer routing sessions from the first
  request. SVG output limits follow Chat, and figure requests allow longer waits
  for initial responses while retaining cancellation and recorded request state.
- **Consistent figure editing** — shared theme and typography, responsive panels,
  compact task titles and grouped SVG styles that survive ungrouping,
  undo/redo and save/reopen. The standard application navigation remains available.
- **Version consistency** — desktop and shared Rust manifests, lockfiles and
  README badges use 0.4.80. The release workflow builds Windows/macOS installers,
  updater signatures and the combined update manifest.

## v0.4.79 (2026-10-05)

- **Native Code workspace controls** — module, project and account menus now
  use VSCodium status-bar controls and Quick Pick. Project actions also appear
  in the Explorer title bar and command palette. The desktop keeps its header
  until the editor acknowledges the current navigation snapshot, restores it on
  disconnect and keeps the top-left module menu available during reconnection.
  Unsaved editor and notebook contents retain their save/cancel protection
  before project changes. Localized menus receive display-only account data;
  account credentials remain in the desktop.
- **Reliable file opening from Chat** — Code file links retain the target
  while the editor starts or reconnects, retry after unsuccessful queueing and
  preserve the newest request when several files are clicked. Relative paths
  resolve against the project selected at click time, including paths with
  spaces, Chinese characters and UNC locations.
- **Shared navigation protocol** — shell state, readiness and user actions
  use the shared Rust protocol, with generated TypeScript types and regression
  checks for drift. The native bridge reports whether file-open commands were
  successfully queued, and desktop navigation validates current module/project
  identifiers before applying actions.
- **Consistent editor colors and desktop layout** — VSCodium button labels and
  badges follow the selected accent contrast, and hover feedback preserves its
  hue. Code navigation and Chat controls receive layout refinements; the
  embedded workbench no longer reserves space for a duplicate top-left logo.
- **Version consistency** — desktop manifests, shared Rust packages, product
  lockfiles and README badges now use 0.4.79. The release workflow generates
  Windows/macOS installers, updater signatures and release notes.

## v0.4.78 (2026-10-04)

- **Profile and account in one place** — balances, subscription quota and call
  details now live in Profile alongside recorded local activity. Legacy Account
  links resolve to Profile. Switching Settings pages preserves call-log pages
  and activity views without starting duplicate requests.
- **Faster activity statistics and clearer charts** — the last successful local
  aggregate appears immediately on return or restart, with shared background
  refreshes while Profile is visible. Daily activity retains its heatmap;
  weekly and cumulative views use accessible bar and line charts with exact
  values. Failed refreshes preserve recorded statistics and show retry feedback.
- **Settings that preserve edits** — model and literature-service fields save
  automatically, serialize pending writes and retain newer drafts. Model and
  secret fields have accessible labels and clear reveal controls. Shortcut feedback
  follows the selected language, and environment checks and Python-path changes
  prevent overlapping operations.
- **Consistent Settings pages** — model, environment, update and appearance
  controls use compact shared sections with clearer actions and feedback.
  Chat-background settings include wallpaper thumbnails and a responsive live
  conversation preview; removed layout rules no longer affect other pages.
- **Recognizable desktop navigation** — unified vector icons use a 20px base
  size, including a distinctive TeX mark for the LaTeX editor.
- **Lean release resources** — resource preparation removes retired Typst and
  Tectonic binaries and version markers while preserving MCP launchers.
- **Version consistency** — desktop manifests, shared Rust packages, product
  lockfiles and README badges now use 0.4.78. GitHub release notes and signed
  updater metadata are generated by the existing release workflow.

## v0.4.77 (2026-10-04)

- **Somni account drawing** — the conversation model builds a complete prompt
  before calling the new `SomniImage` tool. Drawing models have their own
  selector in Settings and remain separate from Executor and Reviewer models.
  Generation and reference-image editing reuse the current Somni account.
  native desktop dispatch now handles the image tool and keeps paid calls
  serial. GPT drawing requests activate the API; explicit Oracle, webpage or
  Image Assist requests retain their chosen route.
  Validated images and records of prompts, models, hashes and usage stay in the
  project. Chat previews and the image canvas show actual output metadata and
  preserve reference lineage. Requests support cancellation and are not
  automatically resubmitted after failure. Live generation through the gateway
  has been verified; multipart editing is covered by transport tests.
- **A dedicated Update page** — check, download, install and restart for desktop
  updates in one Settings page. The same page manages the Oracle webpage
  runtime, pinned to the supported 0.21.4 version, with installation and update
  feedback.
- **Reliable Oracle account recovery** — managed webpage requests own their
  browser descendants and release them on termination, including when the MCP
  parent exits first. Stale debugging-port logs no longer revive an old browser
  connection. Recovery remains scoped to the assigned isolated profile and
  preserves sign-in data; manual login and verification remain available.
- **Recorded local activity in Profile** — aggregate usage across projects,
  deduplicate tool and skill calls from durable and archived history, and
  distinguish complete turn duration from request latency. Profile includes
  a 53-week UTC heatmap, model totals and coverage feedback. Refresh preserves
  the previous successful snapshot on failure and caches summaries without
  retaining conversation content.
- **Clearer image-help readiness** — computers that opted into image help show
  missing components, incompatible runtime versions and unbound accounts, with
  install/update actions and immediate availability refresh after recovery.
- **Consistent Settings layout and copy** — compact cards, stable switches,
  nested skills and account pages, search inputs and advanced forms now follow
  the shared layout in light/dark themes and narrow windows. Labels and feedback
  consistently follow the selected language while preserving settings drafts.
- **PDF preview reliability** — preserve bytes from ArrayBuffers created in
  another JavaScript context, so loading and cross-reference repair do not
  receive empty input. A PDF produced by a build with errors retains a visible
  warning in the compact preview toolbar.
- **Version consistency** — desktop manifests, Rust packages and lockfiles,
  README badges and signed updater metadata use 0.4.77.

## v0.4.76 (2026-10-03)

- **Keep each Chat bound to its own project** — sends, slash commands,
  goals, tasks, history recovery, event replay, context rewind and independent
  review restoration now resolve the owning project, including background
  preparation while another project is active. Switching projects keeps
  concurrent conversations and their saved replies isolated.
- **One literature search entry with auditable coverage** —
  `LiteratureSearch` accepts Boolean queries, explicit per-source queries,
  protocol scope and criteria, known key papers, continuation, saturation and
  bounded citation snowballing. Preview uses the same plan without opening a
  connection; compatibility aliases retain saved protocols and runs. Explicit
  source queries reach their provider, Boolean expressions are compiled for
  each database, and results report known-paper recall and stop reasons.
- **Consistent literature access** — all paid membership tiers include external
  and systematic literature retrieval. Planning remains available without a
  retrieval entitlement, and the free tier retains its local library.
- **Appearance settings and continuous Chat backgrounds** — choose accent
  colors, surface tones, fonts, reading size/width, density, corners, shadows
  and reduced motion. Built-in backgrounds and local images support cover,
  contain and tile modes across main Chat, history, side Chat, companion
  windows and Typeset Chat. Preferences synchronize between windows and can
  be imported, exported or reset.
- **Settings and small-window layout** — reorganized settings pages retain
  connection editing state, report preference-save failures and follow the
  selected system theme. Chat input, reading widths, history and Typeset panels
  adapt consistently to larger fonts and narrow windows while keeping drafts.
- **Configurable screenshot shortcut** — set or restore the global capture
  shortcut in Settings, with validation, persisted configuration and clear
  registration feedback. Pending captures remain associated with their Chat.
- **macOS signing** — the release workflow imports an optional stable signing
  identity, checks the app signature and preserves bundle metadata in its ZIP.
  Ad-hoc signing remains the fallback when the identity is unavailable; it
  preserves permissions across launches, while updates can require new grants.
- **Version consistency** — the desktop application, shared Rust workspace,
  product lockfiles and README version badges now use 0.4.76. Release notes
  are drawn from this changelog alongside the generated GitHub comparison.

## v0.4.71 (2026-09-19)

- **Chat transcript virtualisation: scrollbar that does not
  jump** — `desktop/src/chat/transcriptMetrics.ts` (new) gives
  every block kind a per-kind height estimate so an unmeasured
  virtualizer row starts within a line or two of its real
  height instead of an order of magnitude off. The constants
  are the rendered chrome of each block:
  `TURN_CHROME = 48`, `COLLAPSED_TOOL_ROW = 34`,
  `RUNNING_TOOL_ROW = 120`, `TOOL_IMAGE_BLOCK = 240`,
  `ATTACHMENT_ROW = 30`, `NOTICE_ROW = 34`, `REVIEW_ROW = 52`,
  `PERMISSION_CARD = 96`, `COLLAPSED_THINKING_ROW = 32`,
  `LINE_HEIGHT = 23`, `TEXT_COLUMNS = 92`. The flat-estimate
  scrollbar is what the reader was seeing as a "jumping
  scrollbar"; this ships the per-kind table that makes the
  scrollbar a true reflection of measured + estimated height.
- **Disclosure state survives virtualisation** —
  `desktop/src/chat/disclosureState.ts` (new) keeps the
  expand/collapse state of tool cards, tool groups,
  permission cards, and the edited-files review in a
  process-local `Map<blockId, boolean>` bounded to 4 000
  entries (oldest-first eviction). A virtualized row used to
  be unmounted once it passed the overscan margin, so
  scrolling out and back remounted it collapsed — losing the
  reader's expansion AND shrinking the row's measured height
  from (say) 1 200px to 200px, yanking everything below it
  upward. Keyed by block id, so a row remounts at exactly the
  height it had.
- **Late-render height cache for images and Mermaid** —
  `desktop/src/chat/renderSizeCache.ts` (new) records the
  last-rendered height of content that cannot know its own
  size until it has rendered once: images (no intrinsic size
  until the bytes arrive) and Mermaid diagrams (rendered
  asynchronously, then scaled to fit the column). Replaying
  the previous height as `min-height` means the row measures
  its final height on first paint instead of growing into it.
  Heights depend on the column width — stable within a
  session, not across window resizes — so a stale value is
  only ever a starting point. `MermaidDiagram.tsx` is the
  first consumer; `ChatImagePreview.tsx` ships the matching
  surface.
- **`ChatThread.tsx` virtualiser rewrite** —
  `desktop/src/chat/ChatThread.tsx` (+361 / −) integrates
  the three modules above into the transcript. The previous
  flat-estimate scrollbar, the row unmount/remount expand
  loss, and the image/Mermaid row height re-grow are all
  resolved at this surface. `tests/ChatThread.test.tsx`
  (+159) covers the new behaviour.
- **Chat UI polish** — `desktop/src/chat/ChatMessage.tsx`
  (+15), `model.ts` (+3), `useChatSessions.ts` (+12),
  `desktop/src/types.ts` (+8), `styles.css` (+34 / −)
  carry the small surface fixes the virtualisation pass
  depends on.
- **Runtime hardening pass** —
  `crates/chat/src/lib.rs` + tests, plus
  `crates/runtime/src/{compact,conversation,focus_trace,lib}.rs`
  and the matching tests pin the runtime surface the chat
  rewrite depends on.
- **Tauri surface wiring** —
  `desktop/src-tauri/src/{engine,sessions,system_prompt}.rs`
  and the matching tests (`tests/engine.rs`,
  `tests/sessions.rs`) wire the IPC + state changes the
  chat rewrite and runtime hardening expose.
- **Design doc: TencentDB-Agent-Memory three-layer
  derivation** — `docs/development-logic/tencentdb-three-layer-derivation.md`
  (new) is a source-read of
  `TencentCloud/TencentDB-Agent-Memory` (pinned at
  `0b7bc097f9`, branch `feat/server_team`, 2026-09-17).
  The headline finding: it is actually four layers, not
  three — L0 is the raw JSONL log (no LLM call), and L1/L2/L3
  are the derived projections. The doc records the L0 →
  L1 → L2 → L3 pipeline, which hook fires each transition,
  and which `agent_end` / `context_limit` / `compaction`
  events drive each layer, all from the upstream source —
  no deployment, no run, no effect claim.
- **Version bumps** — `desktop/package.json`,
  `desktop/src-tauri/tauri.conf.json`, and
  `desktop/src-tauri/Cargo.toml` move to 0.4.71.

## v0.4.70 (2026-09-17)

- **Tauri auto-updater: dual-endpoint China / Global** —
  `desktop/src-tauri/src/updater.rs` (157 lines, new) wires
  `tauri_plugin_updater` against two endpoints:
  `https://somni.chat/releases/latest.json` for the China
  mirror and
  `https://github.com/zhuyingqin/Aris/releases/latest/download/latest.json`
  for Global. The plugin emits `AppUpdateInfo`,
  `AppUpdateInstallResult`, and `AppUpdateProgress` (the last
  via `tauri::ipc::Channel` so the desktop can render a live
  progress bar without polling). `desktop/src-tauri/src/lib.rs`
  (+3), `engine.rs` (+8), and the matching capability diff in
  `capabilities/default.json` register the commands and
  permissions; `desktop/src/api/tauri.ts` (+57) exposes the
  IPC surface; `App.tsx` (+6), `SvgIcon.tsx` (+49), and
  `settings/AboutSettings.tsx` (+4) carry the UI hook into
  the titlebar and the About page.
- **In-app ImageLightbox (no more OS-default hand-off)** —
  `desktop/src/ImageLightbox.{tsx,css}` and `imageFiles.ts`
  (new) keep image previews inside SomniQ with the zoom /
  100% / fit controls the LaTeX figure preview already
  offers. The system viewer is demoted to an explicit action;
  previously every figure, screenshot, or paper supplement
  launched a separate program on top of the app. Wired into
  `chat/ChatImagePreview.tsx` (+ tests).
- **Tool output Tauri command surface** —
  `desktop/src-tauri/src/tool_output.rs` (+39, new) and
  `tests/tool_output.rs` (+42, new) are the Tauri command
  layer over the v0.4.69 `crates/runtime/src/tool_output_artifact.rs`.
- **Independent review controller hardening** —
  `desktop/src/chat/useIndependentReview.ts` and its test
  carry the controller changes the audit
  `[[project_independent_review_loop_analysis]]` flagged;
  combined with `crates/runtime/src/retrieval_guard.rs`
  (plus its test) which now matches the
  `[[project_retrieval_guard_refusal_contract]]` (counts +
  clearable, candidate_workflow fail-open, retrieval_role
  is the sole outbound allowlist).
- **Runtime paths module + tests** —
  `crates/runtime/src/paths.rs` (+110, new) and
  `tests/paths.rs` (+67, new) centralise the runtime path
  helpers that file_ops, tool_output_artifact, and the
  evidence ledger all reach for. `crates/runtime/build.rs`
  (+2) ships the matching build-script wiring.
- **soft-copyright skill: 中国软件著作权登记材料** —
  `crates/runtime/assets/skills/soft-copyright/` ships the
  bundled runtime skill: `SKILL.md` (183) plus
  `scripts/check-fields.cjs`,
  `scripts/gen-source-listing.cjs`,
  `scripts/render-pdf.cjs`, `scripts/verify-pdf.cjs`,
  `scripts/config.example.json`, two `references/` notes,
  and an `assets/` HTML form template. The skill produces
  the 中国版权保护中心 application-form field content
  (each field already adjusted to the word limit), the
  60-page source-code listing PDF (first 30 + last 30
  pages, 50 lines per page), the 60-page user manual PDF,
  and the inclusion listing. Trigger keywords: 写软著,
  软件著作权, 软著登记, 申请软著, software copyright
  registration, 软著材料. The `docs/copyright/` mirror
  carries the same content for the docs site
  (`README.md`, scripts, references, plus an `out/.gitignore`
  so generated PDFs do not get committed).
- **Patent A1 application materials** —
  `patent/` lands the A1 evidence-ledger patent dossier in
  the repo (see `[[project_patent_a1_evidence_ledger]]`):
  `README.md` (the only authoritative description, LaTeX is
  the single source of truth per project convention),
  `PATENT_STATE.json` for `/patent-pipeline` resume,
  `docs/CNIPA-TEMPLATE.md` reference, the `tex/` sources,
  the `references/`, and the `output/CNIPA/` build artefacts
  (权利要求书 / 说明书 / 摘要附图 / 现有技术检索记录 /
  发明构建书 / 合订本 PDFs plus `build-manifest.json` /
  `layout-check.json` / `drawings-layout-check.json`).
- **Extensions page overhaul** —
  `desktop/src/extensions/Extensions.tsx` (+208 / −),
  `Extensions.test.tsx` (+6), `i18n.ts` (+17), and
  `desktop/src/styles.css` (+672) ship the rewritten
  extensions surface that pairs with the v0.4.68 screenshot
  subsystem and the v0.4.69 evidence ledger.
- **Profile / sessions / workflow / usage_log + memory +
  retrieval_guard hardening** —
  `desktop/src-tauri/src/profile.rs` (+ tests/profile.rs +
  tests/usage_log.rs), `sessions.rs`, `workflow.rs`,
  `memory.rs`, `usage_log.rs` carry the Tauri-side changes
  that align with the runtime hardening pass. Session +
  retrieval guard + memory (research_memory + hot_memory +
  cache tests + session tests) follow.
- **Literature + Chat runtime polish** —
  `desktop/src/literature/Literature.tsx` (+ tests), the
  chat runtime hardening pass (`crates/chat/src/lib.rs`
  + tests + `useChatRun` and image preview consumers), and
  the executor tests for OpenAI transport complete the
  surface.
- **Site + sync_release** —
  `site/scripts/sync_release.cjs` (+34) and
  `site/src/i18n.ts` (+6) carry the matching marketing-site
  sync and translations.
- **Version bumps** — `desktop/package.json`,
  `desktop/src-tauri/tauri.conf.json`, and
  `desktop/src-tauri/Cargo.toml` move to 0.4.70.

## v0.4.69 (2026-09-13)

- **Evidence ledger: per-turn tool-loop novelty tracking** —
  `crates/runtime/src/evidence_ledger.rs` (new module) tracks
  whether each tool call returned a *new* observation or another
  copy of one the turn already has. Tool-call count is not
  progress: several differently phrased calls can keep
  returning the same page, status, empty result, or failure.
  The ledger uses deterministic `sha256` fingerprints of the
  tool name + arguments + outcome, exposes
  `EvidenceGuardMode`, and nudges the model after
  `NO_NEW_EVIDENCE_NUDGE_CALLS = 4` calls without new evidence
  and blocks after `NO_NEW_EVIDENCE_BLOCK_CALLS = 6`. Polling
  patterns (3+ identical invocations or 3+ identical outcomes)
  also block. The ledger never judges whether the evidence is
  good; it only records whether it is new.
- **Tool output artifact: project-local persistence for large
  results** — `crates/runtime/src/tool_output_artifact.rs`
  (new module) keeps tool outputs above
  `TOOL_OUTPUT_ARTIFACT_THRESHOLD_CHARS = 32_000` under
  `.somniq/tmp/tool-output` keyed by `sha256`, and replaces
  them in the transcript with a bounded
  `TOOL_OUTPUT_REFERENCE_PREVIEW_CHARS = 12_000` preview plus
  the file path the model can read selectively. The transcript
  stays a working projection; the durable copy lives outside
  the conversation state so context-window pressure no longer
  forces the model to lose the page it just spent a turn
  fetching. `crates/runtime/src/tests/tool_output_artifact.rs`
  pins the round-trip.
- **Runtime hardening pass** — `crates/runtime/src/atomic_file.rs`,
  `bash.rs`, `compact.rs`, `conversation.rs`, `event_sink.rs`,
  `file_ops.rs`, `focus_trace.rs`, `lib.rs`, `mcp_stdio.rs`,
  `process_registry.rs`, `tool_outcome.rs` (plus tests for
  `compact`, `conversation`, `file_ops`, `process_registry`)
  carry the matching surface fixes the two new modules depend
  on. `focus_trace.rs` is new wiring that names the production
  evidence sources the evidence ledger records. The changes
  are deliberately scoped to the existing module surfaces —
  no new public API outside `evidence_ledger.rs` and
  `tool_output_artifact.rs`.
- **Chat event wire trace + event versioning** —
  `desktop/src-tauri/src/chat_events.rs` is the rewritten
  chat event emitter with `EVENT_VERSION = 1`, per-session
  `EventSeqState` registries (`EVENT_SEQS`, `WIRE_SEQS`),
  and a rotation policy of `DEFAULT_WIRE_TRACE_ROTATIONS = 3`
  capped at `MAX_WIRE_TRACE_ROTATIONS = 10` with a
  `DEFAULT_WIRE_TRACE_MAX_BYTES = 50 MiB` budget and
  `DEFAULT_WIRE_TRACE_MAX_STRING_CHARS = 64_000`. `engine.rs`,
  `lib.rs`, `state.rs`, `system_prompt.rs`, and
  `tests/chat_events.rs` carry the matching wiring.
- **Typeset visual editor → PDF render-window sync** —
  `desktop/src/typeset/pdfGeometry.ts` (+14) introduces
  `stablePdfRenderRange` (retains the pressed page while a
  drag-scroll expands into later pages; compacts to the visible
  window once the pointer gesture ends). `PdfPage.tsx` (+26),
  `TypesetVisualEditor.tsx` (+118), `TypesetPdfPreview.tsx`
  (+63), and the matching `Typeset.css` rewrite (-21 / re-add)
  wire the editor ↔ preview sync. `pdfRenderWindow.test.ts`
  (new) pins the stability contract;
  `TypesetVisualEditorSync.test.tsx` (new) exercises the
  CodeMirror transaction path the sync rides on.
- **OpenAI executor + chat runtime + tools polish** —
  `crates/executor/src/openai.rs` (+ lib.rs + tests/lib.rs),
  `crates/chat/src/lib.rs` (+ tests), and
  `crates/tools/src/lib.rs` (+ tests/lib/{file_ops,misc,skill})
  carry the small surface fixes the runtime hardening and the
  evidence ledger depend on.
- **Design docs** — four new notes under
  `docs/development-logic/`:
  `batched-io-browser-acceptance-service-reuse.md`,
  `dynamic-tool-routing.md`, `evidence-ledger.md`, and
  `working-context-and-tool-artifacts.md`. `docs/mcp.md`
  (+21) is the matching MCP integration reference.
- **Version bumps** — `desktop/package.json`,
  `desktop/src-tauri/tauri.conf.json`, and
  `desktop/src-tauri/Cargo.toml` move to 0.4.69.

## v0.4.68 (2026-09-12)

- **Global-hotkey region screenshot → chat composer** —
  `desktop/src-tauri/src/screenshot.rs` (1227 lines) wires
  `CmdOrCtrl+Shift+A` to a full-monitor capture followed by a
  borderless overlay webview that shows the just-frozen pixels;
  the user drags a rectangle and the crop lands in the chat
  composer as an image attachment via the `chat-screenshot`
  event. The capture happens *before* the overlay appears, so
  what the user selects is exactly what was on screen when the
  hotkey fired and the overlay chrome can never end up inside
  its own screenshot. The overlay windows are labelled
  `screenshot-overlay-<index>` and gated by
  `capabilities/screenshot-overlay.json` /
  `screenshot-pin.json`; a 2-second `OVERLAY_READY_TIMEOUT`
  exists so a broken frontend leaves the user an overlay they
  can Escape rather than an invisible window that swallows the
  hotkey.
- **Screenshot UI: overlay + pin + toolbar + annotations** —
  `desktop/src/screenshot/ScreenshotOverlay.tsx` (717) renders
  the frozen capture and the selection rect;
  `ScreenshotPin.tsx` (135) ships the pin surface; the new
  `ScreenshotToolbar.tsx` (241) carries the crop controls.
  `desktop/src/screenshot/annotations.ts` (292) and
  `screenshotSelection.ts` (234) with their tests
  (`annotations.test.ts`, `screenshotSelection.test.ts`)
  formalise the geometry primitives; `decodeImage.ts`,
  `overlayMain.tsx`, `screenshotPreview.ts`, and
  `usePendingScreenshot.ts` carry the small surfaces the
  overlay needs. Vite now has two entries (`main` and
  `overlay`) so the overlay paints without parsing the
  workspace bundle first.
- **Work-task overhaul: artifacts module + generation/staging
  plumbing** — `desktop/src-tauri/src/work_task/artifacts.rs`
  (398 lines, new) stages standalone deliverables a task
  produces (reports, decks, exports) inside the task's
  isolated checkout without committing them; the contents are
  copied into SomniQ's managed library when the run settles.
  `commands.rs` (+356), `engine.rs` (+1270), `model.rs`
  (+634), `store.rs` (+180), `worktree.rs` (+341) carry the
  matching command surface, ticker, model, store, and
  worktree lifecycle changes; `tests/work_task.rs` covers the
  new flow. The 0.4.67 generation race fix (`run_seq`) is
  preserved end-to-end through the artifacts import.
- **Tools `layout.rs` v1→v2 path policy** —
  `crates/tools/src/layout.rs` distinguishes user-facing
  deliverables from application-owned state in the JSON
  payload itself (the old `version: 1` flat `rules` table is
  gone). The new payload has `outputPolicy`
  (`projectModification`, `standaloneDeliverable`,
  `workTaskStaging`, `runtimeData`), `managedInternalRoots`
  with explicit `kind`/`directory`/`policy` entries, and the
  new `TASK_OUTPUT_DIR = "task-output"` constant + helper
  `task_output_dir_at(base)`. The model is told never to
  default a paper/report/slide/poster/export to `.somniq/` —
  it must either follow a visible project convention, pick an
  explicit user-supplied destination, or ask.
- **Typeset visual editor reads `\newtheorem{...}` declarations**
  — `desktop/src/typeset/theoremEnvironments.ts` (229) and
  `sectionNumbering.ts` (19) replace the visual editor's
  hardcoded amsthm list with a parser of
  `\newtheorem{env}{Heading}[counter]` /
  `\newtheorem*{env}{Heading}` declarations. Numbers are only
  emitted for environments whose declaration was actually
  found; guessing a counter layout for an undeclared
  `theorem` would print a number the PDF disagrees with.
  `Typeset.tsx` (+12), `TypesetVisualEditor.tsx` (+52),
  `visualDecorations.ts` (+189), and
  `tests/TypesetVisualEditor.test.ts` (+124) pin the new
  behaviour. Pure functions only: no CodeMirror, no React,
  no file access in the parser itself.
- **Chat composer + thread overhaul (image + sidebar)** —
  `desktop/src/chat/ChatComposer.tsx`,
  `ChatImagePreview.tsx`, `ChatSidebar.tsx`,
  `ChatThread.tsx`, `ChatMessage.tsx`, `Chat.tsx`,
  `chatRunHelpers.ts`, `useChatComposer.ts`, `i18n.ts` and
  their tests (`Chat.test.tsx`, `ChatComposer.test.tsx`,
  `ChatImagePreview.test.tsx`, `ChatSidebar.test.tsx`,
  `ChatThread.test.tsx`, `chatRunHelpers.test.ts`) carry the
  surface changes the screenshot subsystem needs: image
  attachments flow from the `chat-screenshot` event through
  the composer, sidebar reflects the new task dialog state,
  and the thread renders inline previews.
- **Task Review Panel** —
  `desktop/src/tasks/TaskReviewPanel.tsx` (315 lines, new) is
  the review surface the work-task generation/artifact changes
  feed into.
- **Engine + scheduled + system_prompt + codeserver + files
  surface fixes** — `desktop/src-tauri/src/engine.rs`,
  `scheduled.rs`, `system_prompt.rs`, `codeserver.rs`,
  `files.rs`, `lib.rs` and their tests (`tests/engine.rs`,
  `tests/codeserver.rs`, `tests/files.rs`,
  `tests/system_prompt.rs`) wire the global-hotkey registration
  and the screenshot capability surface the desktop Tauri
  runtime needs. `desktop/src-tauri/capabilities/default.json`
  is the matching capability diff.
- **Design docs** —
  `docs/development-logic/work-task-runtime-implementation-plan.md`
  is the new design note for the work-task overhaul;
  `docs/development-logic/vscode-code-tab.md` (+13) pins the
  vite multi-entry addition.
- **Version bumps** — `desktop/package.json`,
  `desktop/src-tauri/tauri.conf.json`, and
  `desktop/src-tauri/Cargo.toml` move to 0.4.68. `Cargo.lock`
  picks up `xcap` and its transitive deps.

## v0.4.67 (2026-09-10)

- **Work-task engine: generation race fix + worktree isolation** —
  `desktop/src-tauri/src/work_task/engine.rs` (+261) introduces
  a `run_seq` per launch that is carried through to the settle:
  a settle that finds a different `run_seq` on disk writes
  nothing. This is the whole cancel-race story the v0.4.66 release
  flagged — a cancel that lands while a turn is finishing bumps
  the generation, so the completing turn resolves into a no-op
  instead of dragging a card the user just dropped back into
  review. `desktop/src-tauri/src/work_task/worktree.rs` (+171)
  adds the matching Git worktree lifecycle: each task gets its
  own checkout + branch (`somniq/task/<task-id>`) under
  `<config>/desktop-runtime/work-trees/<project-id>/<task-id>`,
  outside the repository, so `git status` in the user's checkout
  never shows them and the agent can write freely without
  prompting. `work_task/commands.rs` (+35) and
  `tests/work_task.rs` (+60) pin the surface; `engine.rs` (+16)
  on the Tauri side re-exports the new ticker.
- **OpenAI executor: OpenCode Go routing-session header cache** —
  `crates/executor/src/openai.rs` (+113) and `tests/openai.rs`
  (+254) add a static `OnceLock<Mutex<HashSet>>` registry of
  `(gateway, model)` pairs that need the OpenCode routing
  `X-Session-Id` header. The registry is populated from
  OpenCode's explicit `MissingSessionID` response so a generic
  OpenAI-compatible gateway fronting OpenCode stops failing the
  first turn of every new client. Only OpenCode's explicit
  failure is matched — generic 400s mentioning a missing session
  are ignored so unrelated gateways don't get the header they
  never asked for.
- **Build script: comctl32 v6 manifest dependency for `cargo test`**
  — `desktop/src-tauri/build.rs` (+33) emits
  `/MANIFESTDEPENDENCY` for `Microsoft.Windows.Common-Controls`
  6.0.0.0 via `rustc-link-arg` so the desktop test binaries
  bind against the same comctl32 version the app binary already
  declares (the v0.4.x test-binary `STATUS_ENTRYPOINT_NOT_FOUND`
  crash). The flag goes through the catch-all `rustc-link-arg`,
  not `rustc-link-arg-tests`, so it reaches the lib target in
  test mode (where `cargo test --lib` links); `rustc-link-arg-tests`
  would only have reached integration targets.
- **Chat runtime + API client polish** —
  `crates/chat/src/lib.rs` (+31), `tests/lib.rs` (+32),
  `crates/api/src/client.rs` (+15), `lib.rs` (+8),
  `tests/client.rs` (+21) carry the small surface fixes the
  work-task engine depends on (turn-id plumbing, IPC params).
- **Task board UI integration** —
  `desktop/src/tasks/boardColumns.ts` (+11), `i18n.ts` (+12),
  and `boardColumns.test.ts` (+8) wire the new work-task
  statuses (running / settled / dropped) into the board
  columns; `desktop/src/chat/Chat.tsx` (+4) carries the
  matching new-task dialog wiring the v0.4.66 chat fix
  requires.
- **Version bumps** — `desktop/package.json`,
  `desktop/src-tauri/tauri.conf.json`, and
  `desktop/src-tauri/Cargo.toml` move to 0.4.67 (Cargo.toml
  was previously stranded at 0.4.65).

## v0.4.66 (2026-09-10)

- **Literature progress events become testable** —
  `desktop/src-tauri/src/literature.rs` introduces a `ProgressSink`
  enum with `Tauri(AppHandle)` and a `cfg(test)` `Recorder`
  variant. The streaming command no longer holds an `AppHandle`
  directly and calls `app.emit`; it goes through the sink so the
  terminal-phase contract (the failure of which leaves the UI
  spinning forever on a request that already finished) is
  reachable from a test. The new `tests/literature.rs` (+236 / −)
  pins every phase transition: queued, started, per-batch
  progress, completed, errored, and the reset on `run_id`
  collisions. A second host (server build serving browsers over
  WebSocket) becomes a one-variant addition.
- **Work-task engine + git worktree** — `desktop/src-tauri/src/
  engine.rs` ships `run_work_task_turn`, the single entry point
  the work-task engine uses for an unattended turn. Unlike
  `run_background_prompt` it redirects the workspace and swaps
  the blocking permission prompt for an immediate decision, so an
  autonomous turn can write files without hanging or touching the
  user's checkout. `desktop/src-tauri/src/work_task/worktree.rs`
  (+147 / −) owns the per-turn workspace + branch lifecycle and
  the new `git_worktree_pre_rebase_check` guard that fails a
  turn cleanly when the source branch has moved forward.
- **API client stream parsing + retry headers** —
  `crates/api/src/client.rs` (+73) and `crates/api/src/lib.rs`
  carry the streaming-response parser behind a single
  `parse_sse_stream` function, and the retry layer reads
  `Retry-After` / `X-RateLimit-Reset` from the response header
  set. The new `crates/api/src/tests/client.rs` (+62 / −) pins
  both paths.
- **Chat: task dialog + Git workspace panel** —
  `desktop/src/chat/ChatComposer.tsx` (+211 / −) gains the new
  work-task dialog (the "new task" entry point the Composer
  toolbar exposes), wired through a new `gitWorkspace` snapshot.
  `desktop/src/git/GitWorkspace.tsx` ships the matching panel
  surface: current branch, upstream, ahead / behind, file-tree
  root, init / refresh / branch-create / branch-switch.
- **Knowledge desktop surface** — `desktop/src-tauri/src/
  knowledge.rs` (+76 / −) carries the knowledge-base query
  Tauri command + the matching tests (`tests/knowledge.rs`
  +134). Sits next to the literature surface; both go through
  the same off-main-thread pool.
- **Conversation: model retry state surface** —
  `crates/runtime/src/conversation.rs` (+17 / −) and
  `crates/executor/src/openai.rs` (+50 / −) carry the per-turn
  retry state the previous release's `model_retry_event_payload`
  test now asserts against: phase, attempt, max_attempts,
  backoff_ms. The payload contract keeps content free.
- **Skill registry: tests + Zhihu integration** —
  `crates/tools/src/lib.rs` (+49 /) and the matching
  `tests/lib/skill.rs` (+51) add the registry's per-skill
  ability-fallback path (a skill can declare the secondary
  providers it falls back to when the primary is unavailable)
  and the Zhihu-language coverage test.

## v0.4.65 (2026-09-07)

- **macOS PDF reader rendering fix** — PDF canvas rendering no longer fails
  when WebKit/PDF.js text-layer or annotation extraction is unavailable.
- **macOS adaptation updates** — native window behavior and platform-specific
  controls continue to be isolated from Windows behavior.

## v0.4.64 (2026-09-07)

- **Shared mutation ledger feeds the Typeset review surface** —
  `desktop/src-tauri/src/change_review.rs` is the new projection
  of the runtime change ledger for Desktop review surfaces: it
  exposes `AuditedTurn` (session/turn/change_ids) and the
  `file_chains` helper that connects exact snapshot endpoints
  within a turn and path. Ledger appends can race after writes,
  so arrival order is not mutation order; ambiguous endpoints
  and intervening edits stay separate rather than guessing.
  `desktop/src-tauri/src/typeset_audit.rs` (+925 lines) wires
  the same ids into the existing Typeset ChangeSet review
  workflow — audited Chat sources for ChangeSet are scoped
  operations, never synthetic global project revisions. New
  `crates/runtime/src/file_ops.rs` (+137) and
  `crates/runtime/src/change_ledger.rs` (+109) give the kernel
  immutable change ids and file-change queries that both
  sides reference; `crates/api/src/client.rs` (+22) and
  `crates/chat/src/lib.rs` (+30) carry the matching client +
  controller plumbing.
- **Typeset review workflow hardening** —
  `desktop/src/typeset/Typeset.tsx` (+417), `Typeset.css` (+197),
  `TypesetExternalChangeReview.tsx` (+79), `externalChangeDiff.ts`
  (refactored), `outlineModel.ts` (-66, replaced), and the new
  `typesetPaths.ts` module ship the next review iteration.
  `desktop/src/typeset/tests/Typeset.test.tsx` (+456) and
  `TypesetExternalChangeReview.test.tsx` (+99) pin the new
  behaviour, alongside the smaller `TypesetAiPanel.test.tsx`,
  `TypesetChangeSetMenu.test.tsx`, `TypesetVisualEditor.test.ts`,
  `TypesetCss.test.ts`, `externalChangeDiff.test.ts`,
  `latexFigure.test.ts`, `latexText.test.ts`, and
  `pdfTextMatch.test.ts` updates.
- **Textdiff + typeset_state tightening** —
  `desktop/src-tauri/src/textdiff.rs` (+112) and
  `typeset_state.rs` (+86) extend the noise-tolerance path the
  v0.4.63 release shipped, so the ambient save events the
  v0.4.63 note called out no longer leak into the review queue.
  `desktop/src-tauri/src/tests/textdiff.rs` (+63) and
  `tests/engine.rs` (+34) pin the round-trip.
- **Chat controller refactor + tool summary refresh** —
  `desktop/src/chat/ChatMessage.tsx` (+31), `ChatThread.tsx`
  (+25), `useChatRun.ts` and `Chat.tsx` carry the controller
  pass; `desktop/src/chat/toolSummaries.ts` (+298 / -) ships
  the new tool result rendering the refactor enables.
  `desktop/src/chat/tests/ChatMessage.test.tsx` (+203) pins it.
- **Literature PDF reader hardening** —
  `desktop/src/literature/PdfReader.tsx` (+120), `i18n.ts`
  (+2), and `tests/PdfReader.test.tsx` (+58) cover the new
  reader behaviour end-to-end.
- **Editor LaTeX completion + PDF runtime polish** —
  `desktop/src/editor/latexComplete.ts` (+2),
  `desktop/src/pdf/runtime.ts` (+14), `runtime.test.ts` (+2),
  `desktop/src/settings/settingsProviderCatalog.ts` (+10), and
  `desktop/src/styles.css` (+4) carry the small surface fixes
  the Typeset rework depends on.
- **Memory quality review + edit-history design note** —
  `docs/development-logic/memory-quality-review-2026-09-06.md`
  records the v0.4.64 review of the memory pipeline (no source
  changes in this release; the three `codex/memory-quality-repair`
  commits stay on that branch for a follow-up PR). The
  existing `edit-history-rollback.md` design note gets a
  +19-line update that pins the v0.4.64 ChangeSet ↔ audit
  ledger mapping.
- **Devserver bundle fix re-applied** —
  `desktop/src-tauri/src/bin/devserver.rs` is removed again.
  The v0.4.62 follow-up `89ffe19e` fixed this once; the file
  had been recreated as untracked work. Deleting it restores
  the `[[example]] devserver` declaration in `Cargo.toml` as
  the single source of truth and prevents the bundle
  collision the v0.4.62 release log records.
- **Version bumps** — `desktop/package.json`,
  `desktop/src-tauri/tauri.conf.json`, and
  `desktop/src-tauri/Cargo.toml` move to 0.4.64.

## v0.4.63 (2026-09-05)

- **Typeset autosave + draft versioning wired through the editor** —
  `desktop/src/typeset/Typeset.tsx` ships the autosave path the
  v0.4.62 release notes flagged as missing: a 45-second typing-pause
  autosaves the dirty draft to disk, opening a different .tex file
  autosaves the current draft first, Ctrl+S writes the opened content
  version and preserves the draft on a conflict, and a write that
  arrived while the user was offline is queued as an external change
  the next time they switch back. Detection and acceptance go
  through `desktop/src-tauri/src/textdiff.rs` and
  `desktop/src-tauri/src/typeset_state.rs` so a recovered PDF can
  carry the "compiled with errors" label the previous build failed
  with, and so a single chapter inclusion is numbered from the
  document, not from the open file. New `desktop/src/typeset/tests/
  Typeset.test.tsx` (+323 / −) pins the behaviour against the
  `TEXTDIFF_NOISE` text-diff module; tests now use the same diff
  primitive the editor uses in production.
- **Visual decorations + spell-check surface** —
  `desktop/src/editor/editorDecorations.ts` (+134 / −) gains the
  visual-mode decoration pass the spell-check toggle drives, and
  `desktop/src/typeset/visualDecorations.ts` (+31) ships the
  matching render hook. Spell checking is now scoped to the visual
  surface: toggling it on the Code surface would squiggle every
  macro, so the toggle hides instead. `desktop/src/typeset/ToolIcon.tsx`
  picks up the new iconography.
- **Typeset change-set menu + external-change review + AiPanel polish**
  — `desktop/src/typeset/TypesetChangeSetMenu.tsx` and
  `TypesetExternalChangeReview.tsx` ship the new menu surface the
  external-change review populates. `desktop/src/typeset/TypesetAiPanel.tsx`
  picks up the matching copy + interaction updates. The
  review-panel tests (`TypesetChangeSetMenu.test.tsx`,
  `TypesetExternalChangeReview.test.tsx`,
  `TypesetVisualEditor.test.ts`) cover the surface end-to-end.
- **Textdiff noise tolerance + tex driver pinning** —
  `desktop/src-tauri/src/textdiff.rs` pins the noise-tolerance
  threshold for ambient save events (private desktops, OS-level
  auto-save) so they do not trigger a conflict-review dialog.
  `desktop/src-tauri/src/tests/textdiff.rs` pins the new behaviour.
- **Cargo.toml: remove `devserver` example binary that broke the
  bundle** — the v0.4.56 embedded-VS-Code release accidentally
  created `src/bin/devserver.rs`, which Cargo auto-detected as a
  bin target that collided with the existing `[[example]] devserver`.
  Cargo merged them but the Tauri bundler still scanned
  `src/bin/` for binary targets and tried to bundle a
  `devserver.exe` that is gated behind `required-features =
  ["devserver"]` and therefore never built in the release workflow.
  The fix is the v0.4.62 follow-up commit `89ffe19e`; this release
  carries the rest of the working tree.

## v0.4.62 (2026-09-04)

- **Reasoning-effort table shared between picker and executor** —
  `crates/executor/src/reasoning_effort.rs` is now the single source
  of truth for which reasoning-effort levels each model accepts.
  Every outgoing request is clamped through it, and the desktop
  composer's dropdown builds from it, so the picker can never offer
  a level the model would answer with a 400. Before this table the
  two sides drifted: the picker offered `minimal` (which no current
  GPT-5 model accepts) and hid `none` / `max` (which they do).
- **Text-diff: Git replaces the desktop's Myers implementation** —
  `desktop/src-tauri/src/textdiff.rs` shells out to `git diff
  --no-index` and `git merge-file`. The old Myers implementation was
  correct for small edits and quietly wrong for large ones: past an
  edit distance of ~800 it abandoned the search and reported "every
  old line removed, every new line added" — indistinguishable from
  a real rewrite. The three-way merge built on that collapsed
  every local edit and every incoming edit into one conflict group
  whose only resolutions were "take all of theirs" or "take all of
  mine" — a rewrite of one chapter could silently discard the
  author's unrelated work in another part of the file. Git solves
  this and its two commands need no repository at all, so nothing
  here can disturb the user's staging area, HEAD, or history.
  `.tex` hunk headers come from Git's built-in `tex` userdiff
  driver. New `tests/textdiff.rs` pins the round-trip and the
  asymmetric-fallback behaviour.
- **Research-memory v2 control plane** —
  `crates/runtime/src/research_memory_v2.rs` is the new auditable
  v2. V1 stays intact as a read-only legacy projection; v2 never
  treats that projection as a source — its only authority is a
  span in a durable local Session. The v2 module owns its own
  outbox, screening decisions, provenance, and user confirmation.
  New `crates/executor/src/openai.rs` integration pins the v2
  capture path. New `crates/runtime/src/retrieval_guard.rs` tests
  cover the v2 retrieval path.
- **Optional TencentDB semantic projection for v2** —
  `desktop/src-tauri/src/tencentdb_memory.rs` ships the optional
  PostgreSQL adapter. The local SQLite v2 store remains the
  authority for provenance, screening, and confirmation; the
  adapter only receives already-screened R2 atoms and returns
  their stable ids. It never uploads R0 transcripts or R3 rules.
- **Typeset durable local state** —
  `desktop/src-tauri/src/typeset_state.rs` owns recovery drafts,
  external-change proposals, and source snapshots under
  `.somniq/typeset/` inside the active workspace. State follows
  a moved local project; the workspace watcher treats this
  directory as internal.
- **Move command work off the main thread** —
  `desktop/src-tauri/src/blocking.rs` exposes
  `off_main_thread(work)` so commands that read a whole store
  (literature library, Typeset revision ledger) can run on
  Tauri's blocking pool instead of on the main thread, where the
  OS marks them as not responding rather than merely a slow load.
  `desktop/src-tauri/src/compute.rs` is the first caller; more
  follow.
- **Site: smaller app-logo asset** — `site/src/assets/app-logo.png`
  shrinks from 1.4 MB raster to 86 KB vector. Carries the new
  landing-page assets into the repo.

## v0.4.61 (2026-08-31)

- **SSE parser extracted into `crates/api`** — `crates/api/src/sse.rs`
  owns `SseParser` and `ParsedSseEvent` so every streaming path in the
  kernel uses the same byte-buffer + strict-UTF-8 decoder instead of
  re-implementing it per-executor. Decoding each HTTP chunk independently
  is wrong (reqwest may split a multibyte character at any byte
  boundary, and `from_utf8_lossy` would silently turn both halves into
  U+FFFD inside a tool argument). Every consumer now uses one strict
  per-line buffer.
- **`ApiError` carries the auth-failure shape** —
  `crates/api/src/error.rs` adds typed variants for `MissingApiKey`,
  `ExpiredOAuthToken`, `Auth(String)`, `InvalidApiKeyEnv(VarError)`,
  `Http(reqwest::Error)`, `Io`, `Json`, and the structured `Api {
  status, body }` so executors no longer stringly-typed their failure
  modes.
- **OpenAI transport: strict UTF-8 SSE line buffer** —
  `crates/executor/src/openai.rs` consumes the new `SseParser` and
  refuses to put a half-decoded tool argument into the conversation
  state. The OpenAI tool-call id correction from 0.4.48 stays in
  effect; this release tightens the streaming edge.
- **`web-design` skill: generation contract** —
  `crates/runtime/assets/skills/web-design/references/
  generation-contract.md` lands as a skill reference, so the
  skill text itself stays short while the procedural rules
  ("extract the design logic from each supplied reference;
  hard-code only what the user asked for") live in a readable
  companion. `web-design/SKILL.md` and
  `visual-review-rubric.md` updated to point at it.
- **Typeset: visual decorations + syncTeX mapping** —
  `desktop/src/typeset/visualDecorations.ts` (+101 / −) gains the
  shared decoration logic the visual editor (click-to-edit PDF
  surface) needs. `pdfGeometry.ts` carries the geometry constants.
  `syncTexMapping.test.ts` and `TypesetVisualEditor.test.ts` pin
  the new behavior.

## v0.4.60 (2026-08-31)

- **Tool media channel** — `crates/runtime/src/conversation.rs` adds the
  `ToolOutput` struct: a transport-neutral result of a tool call where
  text remains the canonical diagnostic / context channel and media
  (screenshots, snapshots) is carried as a separate content block so
  a screenshot is not forced through JSON or counted as text. Caps:
  8 MB per media block, 4 media blocks per tool result, 32 MB total per
  tool result. Paired with `crates/runtime/src/json.rs` and the
  conversation plumbing that routes the channel end-to-end.
- **`web-design` skill** — new `crates/runtime/assets/skills/web-design/`
  ships a web-design workflow that uses the Playwright MCP
  (`mcp__playwright__*`) for visual evidence. Registered in
  `crates/runtime/src/skill_registry.rs` with
  `profiles=["default"]` and `lifecycle=Active`. The skill text treats
  the browser as a visual evidence source, not as a text-only test
  runner, and runs on the new tool-media channel.
- **Code page: codebridge, git, files** —
  `desktop/src-tauri/src/codebridge.rs` (+tests) wires the
  `aris-code-bridge` extension that connects the Code page's
  VSCodium workbench back to the desktop runtime (notebook kernel
  control, assistant features). `desktop/src-tauri/src/git.rs`
  gains more git surface for the Code page; `desktop/src-tauri/src/files.rs`
  carries the related file-handle changes. The whole change is
  limited to the desktop crate and its tests.
- **Chat helpers + SideFileViewer follow-up** —
  `desktop/src/chat/chatRunHelpers.ts` consolidates run-state
  helpers shared by `Chat.tsx`, `ChatThread.tsx`, and the side
  file viewer. `desktop/src/chat/SideFileViewer.tsx` and the
  `desktop/src/chat/tests/SideFileViewer.test.tsx` line gain the
  small follow-ups the new helper enables.
- **Literature: PdfReader + i18n** — `desktop/src/literature/PdfReader.tsx`
  (+123 / −69) gains the regression coverage that the new file
  panel surface needs. `desktop/src/literature/i18n.ts` updates
  the reader copy blocks.

## v0.4.59 (2026-09-02)

- **Literature search: shared SomniQ Research Gateway** — a SomniQ user
  can now search Bocha and Zhihu without configuring either one
  individually. `crates/tools/src/web.rs` adds the
  `SOMNIQ_RESEARCH_GATEWAY` enum variants (`SomniqGatewayBocha`,
  `SomniqGatewayZhihu`) that route through a shared proxy at
  `https://1312640372-g6j27ofl05.ap-hongkong.tencentscf.com`. The
  gateway owns the paid upstream credentials, so per-user key
  configuration for those two adapters becomes optional. Direct
  Bocha / Zhihu adapters stay for users who prefer to bring their
  own key. The same module carries the wider literature-search
  kernel rework that closes the 0.4.46 source-quality follow-ups.
- **Embedded VS Code runtime for the Code page** —
  `desktop/src-tauri/src/codeserver.rs` owns the runtime below the
  Code page: resolving, downloading, and verifying VSCodium
  (`reh-web`, MIT), launching the server on loopback, tearing it
  down. Three measured constraints: the iframe must address the
  server as `http://code.tauri.localhost:<port>` (a sibling like
  `aris-code.localhost` is a different site and the redirect-based
  `vscode-tkn` cookie would 403), the sub-domain label must not be
  `tauri` itself (wry routes anything matching `http://tauri.*` into
  Tauri's custom-protocol handler, so `http://code.tauri.localhost`
  is the only name that actually reaches us), and the server stays
  bound to loopback. New `tests/codeserver.rs` pins the constraints.
- **Research memory extractor + replay** —
  `crates/runtime/src/research_memory.rs` continues the schema
  work that the v0.4.46 freeze finally unblocked: typed atoms
  (preferences / decisions / constraints / experiment results /
  negative results / environment facts / methodological lessons /
  artifact pointers), episode cards consolidated from non-conflicting
  atoms, and a bounded project research constitution. The new
  `tests/research_memory.rs` (188 added lines) pins the extractor
  contract.
- **Chat side file viewer** — `desktop/src/chat/SideFileViewer.tsx`
  ships the file-view side panel the chat attachment surface points
  at: PDF / image / Markdown / text previews per attached file,
  project-root label, bilingual copy blocks, and the kind-aware
  renderer dispatch.
- **Auth login refresh** — `desktop/src/auth/login.css` (226
  added lines) and `desktop/src/auth/Login.tsx` ship the new login
  layout: language toggle, gateway-aware account-card, copy
  aligned with the v0.4.49 Account settings + v0.4.52 Language
  Choice surfaces.
- **Release workflow dependency** — `desktop/src-tauri/Cargo.toml`
  pins `rusqlite = { version = "0.32", features = ["bundled"] }`
  and the matching `Cargo.lock` to match the runtime SQLite used
  by the research-memory schema.

## v0.4.56 (2026-08-26)

- **Code workspace: embedded VS Code runtime** — the former Lab surface is
  replaced by an embedded VSCodium-based code workspace. Tauri now owns the
  local code-server lifecycle, browser preview, compute panel, and the
  `aris-code-bridge` extension used to connect notebook and assistant features
  back to the desktop runtime.
- **Runtime cleanup and skill catalog updates** — the legacy Lab/terminal
  surface and bundled TencentDB runtime are removed from the desktop bundle;
  the runtime skill registry and patent workflow assets are reorganized around
  the current local-first research workflow.
- **Desktop and site polish** — chat Markdown/file handling, profile/settings,
  Typeset, Image Assist, remote protocol, and landing-page copy receive the
  corresponding 0.4.56 integration updates with regression coverage.

## v0.4.55 (2026-08-25)

- **`LlmReview` is the default reviewer backend** — the system prompt
  now routes every "independent / external / cross-model review" request
  to SomniQ's `LlmReview` tool by default, which routes to the
  reviewer the user configured in Settings. Legacy skill text that
  names `mcp__codex__codex` or `mcp__codex__codex-reply` is treated as
  referring to the same reviewer backend; a Codex MCP tool is only used
  when it is actually present in the current tool list AND the user
  explicitly asked for that backend in this conversation. Removes the
  chance the model silently routes review work to an MCP backend the
  user did not ask for. `LlmReview` is single-shot: every call is
  self-contained, and multi-round reviews send a fresh prompt that
  restates the context.
- **Skills catalog refresh** — every bundled `SKILL.md` (65 files)
  is updated against the v0.4.55 kernel. Twenty-five skills are
  removed from the catalog: `comm-lit-review`, `exa-search`,
  `experiment-queue`, `feishu-notify`, `idea-discovery-robot`,
  `interview-cheatsheet`, `meta-optimize`, `paper-poster`,
  `pixel-art`, `qzcli`, `scopus-search`, `serverless-modal`,
  `system-profile`, the `openalex-search` family, and the
  `experiment-queue/scripts/` Python tools. Each removal matches the
  skills the project no longer uses in real research workflows; the
  kernel-side `crates/runtime/assets/skills/` registry is the source
  of truth, so removing a directory here is what stops it from
  surfacing in chat completions.
- **Chat retry notice** — new `desktop/src/chat/modelRetryNotice.ts`
  owns the retry state surface: whole-seconds countdown, attempt
  count, settled-or-live flag. `desktop/src/chat/Chat.tsx` and
  `desktop/src/chat/ChatMessage.tsx` route through it.
- **Marketing site: Pricing + Console i18n** — `site/src/components/
  Pricing.tsx` ships the live pricing page with token-quota display
  (DeepSeek / MiniMax / OpenAI logos, Windows badge, token-formatted
  quota). `site/src/consoleI18n.ts` extracts the dashboard's console
  copy into a dedicated i18n module so it can be unit-tested
  (`site/src/consoleI18n.test.ts`). `site/scripts/sync_release.cjs`
  keeps the landing-page release list in sync with the GitHub API.

## v0.4.54 (2026-08-25)

- **Chat: catastrophic-backtracking regex removed** — the previous tool-block
  image-link detector used nested / overlapping quantifiers
  (`[A-Za-z0-9_.-]+(?:[\\/]...)*` inside an alternation) inside a regex
  compiled into the main thread. A single slash / path-heavy tool output
  with no image extension could hang the main thread for minutes, freezing
  the whole conversation on open. A single greedy non-whitespace run with
  the image extension at the end replaces it; the same logic runs in
  microseconds. The interpreter that uses it lives in the new
  `desktop/src/chat/toolSummaries.ts` module, which is pure functions over
  `(ChatBlock, ChatTurn)` so the regex change is now testable in isolation.
- **Typeset: visual text-edit infrastructure** —
  `desktop/src/typeset/visualTextEdits.ts` owns the LaTeX source edits the
  visual (click-to-edit) PDF surface drives: retyping a text object,
  dragging it to a new position, and the TikZ scaffolding a moved object
  needs. `VISUAL_OBJECT_BEGIN` / `VISUAL_OBJECT_END` markers delimit
  the editable region so a drag does not corrupt surrounding source.
- **Typeset: panel layout extracted** —
  `desktop/src/typeset/useTypesetPanels.ts` removes 6 state slots, 4
  refs, and ~190 lines of pointer bookkeeping from `Typeset.tsx`. The
  three resizable regions (project tree, PDF preview, outline) keep their
  min / max widths, default sizes, and pointer / keyboard gestures.
- **Settings polish** — `AboutSettings.tsx` / `EnvironmentSettings.tsx`
  / `GeneralSettings.tsx` get the new copy and icons. The Settings nav
  reflects the new sections without breaking the two-view pattern.
- **Marketing site: Assist section** — `site/src/components/Assist.tsx`
  ships the landing-page copy for the Image Assist network: peer
  topology illustration, hand-shake / network / sparkles icons, peer
  selector, and the bilingual copy blocks. `site/src/i18n.ts` and
  `site/src/styles.css` carry the supporting copy and tokens.

## v0.4.53 (2026-08-24)

- **Three tests that were not earning their place** — the scanned-PDF OCR test
  returned early when poppler or Windows OCR was missing, so it reported green
  on every machine that could not run it; it is `#[ignore]`d with a reason now,
  like every other environment-gated test here, and a missing tool fails it
  instead of passing it. Two stylesheet tests were pinning implementation
  details by exact string — a font stack, `min-width: 96px;`, one keyframe name
  on five panels — where renaming a class broke the suite without any
  regression. Their real invariants are kept: no Workflow text below 11px, and
  `prefers-reduced-motion` still disables every entrance animation.

- **A failed web search no longer looks like a clean call** — `WebSearch`
  returns a well-formed payload when every provider refuses it, and the
  allow-list that decides whether a tool reported failed work never covered it.
  The repeat counter, compaction's dead-end pinning and the desktop's error
  badge all read that one flag, so a dead search was invisible to three
  consumers at once. It is classified now (all source attempts failed; one
  rate-limited provider out of five stays the coverage gap the payload already
  reports), and a new test in `tools` fails whenever a tool joins the inventory
  without a classification decision — that registry is hand-kept, and nothing
  used to force it to keep up. Adding the test immediately turned up eleven
  tools nobody had ruled on.

- **Compaction summaries stop being spent on a model that does not exist** —
  `default_summarizer_model` mapped any `gpt-5*` chat model to `gpt-5-mini`,
  but the managed gateway serves no `-mini` at all: every compaction paid three
  retries (1+2+4s) and then fell back to the deterministic summary, so the LLM
  summary effectively never ran there. The executor config now carries the
  model ids the gateway is known to serve, and a cheap sibling is only used when
  it is actually among them. A directly configured provider, which has no such
  list, keeps the previous optimistic behaviour.

- **Dead entry points removed** — six Tauri commands whose frontend wrappers
  had no caller anywhere (`compute_job_get`, `oracle_web_consult`,
  `oracle_web_generate_image`, `project_permission_get`/`_set`,
  `provider_test`), the eight wrappers themselves, and the private helpers and
  types that existed only for them. `oracle_web.rs` itself stays: the tools path
  uses it through `execute_bound_*`, only the two command entry points were
  dead. Also gone: the Image Assist per-request approval event and prompt struct
  left behind when that prompt was retired. The desktop crate's dead-code
  warnings are down from four to one, and the workspace builds without any.

- **2.3 GB of stale worktrees cleared out of the repo root** — a release
  worktree and two abandoned agent worktrees, none of them gitignored, so they
  showed up in `git status` one `git add -A` away from the history (and slowed
  every recursive search). `git worktree prune` also cleared a fourth entry
  whose directory was already gone. `.tmp-*` is ignored now.

- **Remote: one implementation per contract** — an audit of the remote path
  after the sign-in rework found the website and the PWA had grown separate
  copies of the same rules, and the production edge had grown routes nothing
  calls. The account plane of the gateway (device list, connect requests) is
  now a single `accountGateway.ts` that both surfaces call: it owns the
  credential, its renewal, and what counts as a valid device record — the
  dashboard used to re-implement all three with looser validation and no
  renewal. Pasted connection codes go through the QR module that already knew
  the format, so a link carrying no pairing fragment now says so instead of
  silently opening an empty pairing frame. A finished pairing is announced to
  the embedding dashboard (`somniq_pairing_complete`) rather than inferred by
  polling the device list every two seconds and diffing which computers are
  online, and both ends of that channel now check the message origin. The
  embedded workspace no longer carries the theme in its URL: changing themes
  re-created the iframe, tearing down a live remote session to restyle it.
  Sign-out drops the pre-rc.25 logout call that ran alongside the real
  revocation. On the edge, `/v1/user/token` (an unused reach into new-api's
  API-key management) and `/v1/auth/newapi/login` (a path the gateway has no
  route for) are gone, and the production Nginx server files are finally in the
  repo — they existed only on the host, so a rebuilt machine would have
  silently lost the routes the browser sign-in depends on.

- **Web: the sign-in stops expiring minutes after you make it** — the dashboard
  and the remote PWA kept only the short-lived access token new-api hands the
  browser at login, ignoring both the expiry it reports and the rotating
  HttpOnly refresh cookie that comes with it. Once that token died, every panel
  answered "登录状态已失效" and the only way out was retyping the password —
  while the desktop client, which has spoken the refresh protocol all along,
  stayed signed in for days. The browser now speaks it too: one shared renewal
  manager stores the expiry and session id, renews ~60s ahead (or on the first
  rejection, retrying the call once), collapses concurrent renewals onto a
  single request so two of them cannot invalidate each other's cookie, and
  renews when a backgrounded PWA returns to the foreground. Deployments must
  route `POST /api/user/auth/{refresh,logout}` to the account backend — the
  refresh cookie is scoped to that path, so an alias under `/v1/` would never
  receive it; both shipped Caddyfiles now do, and an edge that does not is
  treated as "cannot renew right now" rather than as a dead session. Along the
  way: the account panel no longer deletes the only credential it has before
  attempting a renewal that needed it, `/v1/user/self` failures no longer leave
  a signed-in-looking shell whose every request fails, signing out revokes the
  refresh session server-side instead of only forgetting it locally, and the
  dead code path that minted `sk-` API keys as "durable" website credentials
  (which `/v1/user/self` never accepted) is gone, along with the `console.debug`
  calls that printed token payloads.

- **Typeset: PDF → source jumps land where you clicked** — three defects, none
  of them geometric (a click's coordinate has been reaching SyncTeX correctly:
  75 of 76 probe markers, sampled at five heights each, resolve to the exact
  source line). First, `synctex` prints the path it recorded in the console code
  page, so a project under `F:\论文\…` came back as CP936 bytes; decoded as
  UTF-8 those became replacement characters, the hit resolved to no file, and
  the pane silently fell back to searching the document for the clicked text.
  It now uses the same `decode_process_text` the LaTeX compile does. Second,
  `synctex view` packs several result blocks into one begin/end pair — 40 of
  them for a line inside a `tabularx` — and the parser kept only the last,
  smallest box while the caller assumed it held the first. Third, that text
  fallback now announces itself instead of passing a guess off as a resolved
  jump, refuses targets too short to identify a place (a CJK build gives pdf.js
  one text item *per glyph*, so the target was a single character), and names
  the real cause when a PDF simply carries no SyncTeX data — usually one built
  outside Typeset.

- **Typeset: the Overleaf gaps that cost the most per day** — measured against
  the Overleaf frontend checkout, not from memory. Ten of them:
  - **Tabs.** Opening a second file no longer asks to discard the first: every
    open file gets a tab, an inactive one keeps its unsaved draft in memory
    (switching back restores it without re-reading the file), the dirty ones
    carry a dot, and only closing a tab can drop work — behind a confirm.
  - **Compile on save.** Ctrl+S writes *and* rebuilds. Overleaf recompiles a few
    seconds after you stop typing, which locally means a PDF reflowing under the
    reader mid-sentence; a save is the explicit "look at this now". The compile
    runs through the save rather than instead of it, so a second Ctrl+S during
    an in-flight write still queues the newer draft. Toggleable per project.
  - **Engine selection.** Detection (`% !TeX program`, then the preamble's
    packages) stays the default and is now overridable per project —
    pdflatex / xelatex / lualatex, still driven through latexmk so bibliography
    passes keep working.
  - **Main document.** Right-click any `.tex` → *Set as main document*, marked in
    the tree; TeX is pointed there no matter which chapter is open.
  - **New file / new folder / import** from the file-tree header or a folder's
    context menu, `typeset_import_file` copying a picked file into the project.
  - **Save the PDF as…**, `typeset_export_file` copying it out to a chosen path.
  - **Presentation mode** — full screen, one page at a time, arrow keys / click /
    wheel to advance, Esc to leave.
  - **Inverted PDF colours** for reading at night: the canvas inverts, the
    selection tint and the SyncTeX highlight do not.
  - **SyncTeX buttons** for both directions, so the jump is discoverable
    without knowing the double-click gesture.

- **Typeset: the PDF pane reads like a PDF again** — inverse search moved to a
  double click, as in Overleaf, SumatraPDF and TeXstudio. A single click now
  belongs to the reader: it keeps the keyboard in the pane, so ArrowLeft /
  ArrowRight turn the page instead of moving a caret in the source editor, and
  it can start a text selection. The per-word layer renders in reading mode as
  plain spans rather than buttons — a button takes focus on every click and its
  text cannot be dragged over, because `user-select: auto` is *used* as `none`
  on a UI element — while colour sampling, one `getImageData` per run, is now
  paid only in slide-edit mode where the text is actually drawn.

  Selecting then had to *look* right, which needed the rest of pdf.js's text
  layer. The layer is written in the UI font over glyphs the canvas painted in
  the document's font, so the same string is a different width: measured in
  Chromium, one line of a thesis was 502px of stand-in text over 416px of
  glyphs, and the highlight drifted further right with every word. Each run is
  now measured and squeezed with `scaleX` until the two widths agree (residual
  drift inside a run: 2px mean, 3px max at 16px type), the selection is tinted
  rather than filled and keeps `color: transparent` so the browser stops
  painting the stand-in text in white over the real glyphs, and items keep the
  space that follows them plus a break at end of line, so a selection spanning
  two runs no longer copies as `developstheliterature`.

- **Literature search: result ordering** — reciprocal-rank fusion combines
  *rankings*, so its only signal is agreement between providers, and Scopus,
  OpenAlex, Crossref and arXiv agree far less than they appear to. With no
  agreement to weigh, fusion was degenerating into round-robin: measured on
  `retrieval augmented generation for large language models`, every source's
  first result scored identically (16,393,442) and the merged list was just the
  three provider lists interleaved — a Wiley volume's front matter in first
  place, the field's most-cited survey (704 citations) in third, and four book
  chapter stubs in the top eleven. Two changes:
  - Crossref is now asked only for real literature (`journal-article`,
    `proceedings-article`, `posted-content`, `book-chapter`); its unfiltered top
    four for that query were all `type: "other"` book front matter. OpenAlex
    excludes only `paratext` — an allow-list there is actively harmful, because
    `type:article|preprint|review` dropped three of the most relevant results:
    OpenAlex files conference papers under `conference-paper`, and computer
    science lives at conferences.
  - Fusion scores are multiplied by a relevance term built from how much of the
    question the title covers and an age-normalised citation impact. A missing
    citation count is treated as *unknown*, never as zero, so preprints are not
    demoted for a number arXiv does not publish; the signals are persisted on
    each ranked record so a surprising order can be explained without re-running
    the search.

  Same query, after: the 704-citation survey first, then the 366-, 193- and
  172-citation papers. Every book-chapter stub is gone from the result set.

- **Literature search: query compilation rebuilt** — the planner used to send
  every source the same three streams and split the result budget evenly
  between them. Measured against OpenAlex for one ordinary question, the
  quoted-sentence stream matched 0 works and the flat `OR` expansion matched
  82,736,946 — so two thirds of every request bought nothing. Phrase streams
  are now emitted only for a quoted phrase or a title-shaped query; the alias
  expansion widens one term (`… AND (retrieval OR search)`) instead of
  disjoining all of them; Crossref and Semantic Scholar, whose query
  parameters match words rather than boolean expressions, get one stream
  instead of three near-copies; and Scopus streams are always conjunctive,
  because adjacent words inside `TITLE-ABS-KEY(...)` are read there as a
  phrase. Budget and reciprocal-rank weight now both follow stream quality.
- **Literature search: non-English questions** — a Chinese question reached
  the providers as one unsegmented token. It is now segmented against a
  research glossary and translated into the index language, with the caller's
  own wording kept as a separate low-weight stream for OpenAlex and Crossref,
  which do carry non-English records. Anything the glossary could not
  translate is named in the variant rationale rather than dropped silently.
  Measured on arXiv, the same question went from 0 matching preprints to
  7,676. The old pre-flight that failed the *whole* call because Scopus
  refuses CJK — while Scopus joins the default source set whether or not its
  key is configured — is gone; a source that cannot express a question now
  records a coverage gap like any other.
- **Literature search: sources run concurrently, under a deadline** — the five
  providers are independent services and were being asked one after another,
  so a pass cost the sum of their latencies (measured: 6.5s sequential vs 3.8s
  for the same three-source search). Each pass also now has a wall-clock
  budget, overridable with `ARIS_LITERATURE_SEARCH_TIMEOUT_SECONDS`; running
  out of time is recorded like a user stop, so the run stays `partial` and
  `continueRunId` resumes it.
- **Literature search: `timeWindow` and `sortOrder`** — every adapter already
  implemented a publication-date filter, but the one-shot `LiteratureSearch`
  tool had no field for it, so "papers since 2023" required the three-step
  protocol workflow. Both are now inputs, validated before any network call,
  and both take part in the duplicate-call fingerprint.
- **Literature search: Semantic Scholar credentials** — its anonymous pool
  answers HTTP 429 rather than results, and the adapter spent three retries
  per query variant proving it on every run. Without `SEMANTIC_SCHOLAR_API_KEY`
  the source is now reported as a missing-credential coverage gap, the way
  Scopus already was. `Retry-After` is also parsed in both of its defined
  forms; only the delay-seconds form was understood before.
- **Literature search: duplicate arXiv records** — identity folded DOI case
  *after* matching the arXiv DOI prefix, so the canonical `10.48550/arXiv.<id>`
  spelling matched neither the lower- nor the upper-case branch and the same
  preprint was filed twice. The store also gained the DOI→arXiv identity
  alias, so a Crossref record and an arXiv record for one preprint no longer
  depend on an exact title match to merge.
- **`LibraryRetrieve`** — full-text search over the PDFs a project already
  holds was reachable only from the desktop Literature view, so an agent asked
  about a paper the user had open still went to the network and answered from
  an abstract. It is now a read-only chat tool returning page-anchored
  passages.
- **Failed searches are visible to the agent** — `tool_output_reports_failure`
  only classified shell, REPL and notebook payloads, so a literature run whose
  every source was refused was recorded as a successful call: the repeat
  counter could not see a model re-running the same dead search, and the
  desktop showed no error.

## v0.4.52 (2026-08-20)

- **Image Assist: tighter transport isolation** — every approved match now
  carries an explicit `session_id`. Reads are answered only on that session,
  so a second brokered channel cannot name someone else's request id and
  pull their images. The desktop-side transport reservation was renamed
  from "approval" to "acceptance" to reflect that the local user accepts
  a *match*, and the consent flag moved from a per-approval dialog state
  to a Settings-level toggle that survives across matches.
- **Image Assist: relay rejection diagnostics** — the gateway now exposes
  the specific reason a relay rejection occurred (timeout, peer-unavailable,
  mismatch, rate-limit) so the desktop can surface an actionable error
  instead of "relay failed". Wired end-to-end through
  `site/server/src/lib.rs` and `desktop/src-tauri/src/remote.rs`.
- **Image Assist: decoupled from new-api** — the 0.4.51 implementation
  relied on the new-api gateway's account-bootstrap path for the helper's
  account availability check. That coupling is removed: the helper's
  image-assist availability now reads from the local desktop's own
  ChatGPT-account state, so the two integrations stay independent and a
  new-api outage cannot disable image-assist matching.
- **Image Assist: revision 6 protocol doc** — `docs/development-logic/
  image-assist-network.md` updated to revision 6, recording the
  reachability-based matching change, the explicit departure path, and
  the end-of-exchange semantics that stopped a successful transfer from
  reporting itself as a failure.
- **Chat session controller** — `desktop/src/chat/useChatSessionController.ts`
  consolidates session-state bookkeeping that was previously scattered
  across `useChatRun` and `useChatStream`. The new tests in
  `tests/Chat.test.tsx` and `tests/ProjectBriefCard.test.tsx` exercise
  the consolidated state machine.

## v0.4.51 (2026-08-17)

- **Image Assist network** — M0 lands. A SomniQ user with no ChatGPT image
  capability can ask the gateway for help; the gateway matches them with a
  different user who has explicitly volunteered and whose own ChatGPT Web
  account is ready. The image is generated on the helper's computer, using
  the helper's account, and only the resulting image files travel back.
  This release adds the closed wire protocol
  (`crates/remote-protocol/src/image_assist.rs`), the brokered peer
  reservation on the desktop (`desktop/src-tauri/src/image_assist.rs`), the
  requester's manifest sanitisation + artifact import + request authorisation +
  daily allowance, the match transcript with domain-separated preview key,
  host/mDNS ICE suppression, the helper policy switch, the approval dialog
  (`desktop/src/remote/ImageAssistApproval.tsx`, `ImageAssistRoster.tsx`,
  `imageAssistLocation.ts`, `imageAssistActivity.ts`), and the
  `site/server/` match state machine with its three
  authorisation gates. Both desktops expose each match as a visible
  process-local temporary session from matching through acceptance,
  connection, generation, transfer, and completion / failure. A failed
  direct WebRTC attempt requests the single gateway-minted encrypted relay
  fallback and repeats transcript exchange under the relay session id.
  End-to-end verification against two live desktops has not been performed.
- **Image-Assist transport isolation** — the brokered peer has no pairing
  edge, no persisted record, and no scope grant beyond `ImageAssist`, so it
  must never reach `compute::handle_peer_message` or
  `remote::execute_control_request`. Image Assist defines a closed
  message set whose serde tags do not overlap any compute or control tag,
  so a payload from one protocol cannot decode as the other even before
  type-level routing is considered.
- **Remote gateway (site/server)** — the single-instance P0/P2
  gateway for SomniQ's remote-control transport gains the Image-Assist
  match state machine, the encrypted relay fallback, and the WebSocket
  surface for brokered peer signalling. New `reqwest` dependency for the
  outbound side of the gateway. The gateway durably retains completed
  device metadata and bearer-token hashes only; presence and signal / relay
  frames are ephemeral, and project content never enters durable state.
- **Bundled Playwright runtime** — the desktop installer now ships the
  Playwright runtime under `desktop/src-tauri/resources/bin/aris-playwright-mcp`
  (Unix + Windows scripts), and a long-lived publisher-PDF browser worker
  `desktop/src-tauri/src/playwright_pdf.rs` uses it. Replaces the earlier
  per-spawn approach so a generation run can amortize browser startup.
- **NewAPI managed login** — `desktop/src-tauri/src/newapi.rs` continues the
  [[project_newapi_managed_login]] work: the desktop moves off user-pasted
  API keys to login via the self-hosted new-api gateway
  (`106.53.28.124:18080`). `newapi_login` / `newapi_models` /
  `newapi_bootstrap` drive new-api's existing API (no shim / fork); Settings
  is now a projection of server state (account / plan / quota / models),
  while theme / cache stays local. PATCH /me/settings remains deferred.
- **Literature library** — `crates/tools/src/literature.rs` and
  `desktop/src-tauri/src/literature.rs` gain the auto-literature mail /
  literature ingestion path (`auto_literature.rs`) and the deeper
  search-architecture layering from
  [[project_literature_skill_orchestration_gap]]: Scopus / OpenAlex as
  the core sources with arXiv-supplement priority ordering, Scopus
  pagination, and the kernel ceiling at 50 / 100 results.

## v0.4.50 (2026-08-16)

- **Settings modularization** — `desktop/src/settings/Settings.tsx` (2,445
  lines) splits into per-section files: `AboutSettings.tsx`,
  `AccountSettings.tsx`, `GeneralSettings.tsx`, `ModelsSettings.tsx`,
  `EnvironmentSettings.tsx`, `KeyInput.tsx`, `PresetTextInput.tsx`,
  `TestDetail.tsx`, and `settingsFormatters.ts` (shared formatters). The
  monolithic `RuntimeAccess.tsx` (311 lines) is gone. The two-view Settings
  pattern from [[project_settings_providers]] is preserved, now with one
  file per side. New unit-test files for each split (`SettingsConnection`,
  `MemorySettingsBackend`, `OracleWebSettings`).
- **Builtin research memory schema v4** — `crates/runtime/src/research_memory.rs`
  bumps `SCHEMA_VERSION` from 2 → 4 (the prior bumps were intentionally
  deferred while the v0.4.46 freeze was being repaired). A new
  `EXTRACTOR_VERSION: "builtin_rules_v3"` is stamped on every R1 atom so a
  change to the extraction rules surfaces as
  `ResearchMemoryStore::stale_extractor_atoms` and prompts the user to
  replay the library. Episode and recall limits gain explicit constants
  (`EPISODE_MAX_ATOMS`, `EPISODE_SUMMARY_CHAR_LIMIT`, `RECALL_TEXT_CHAR_LIMIT`,
  `RESEARCH_RESTATEMENT_MIN_CHARS`, `ACKNOWLEDGEMENT_PREFIX_CHARS`) so the
  capture path and the recall path can no longer drift on size thresholds.
  New 540-line test file in `tests/research_memory.rs` pins the
  extraction-replay contract.
- **MCP server configuration UI** — `desktop/src-tauri/src/mcp.rs` (+868
  lines) exposes the full stdio server input surface: name, command, args,
  env, persistence to `config.toml`, and the desktop-side chrome that lets
  the user add / edit / remove a server without leaving the Settings panel.
  Pair with the `McpServerManager` from the kernel and the new
  `docs/mcp.md` updates.
- **Image workflow panel** — `desktop/src/chat/ImageWorkflowPanel.tsx`
  gains the production surface for the Oracle-Web `chatgpt_image` MCP
  tool: model picker, prompt, iteration history, output preview, retry
  with feedback. The new `imageWorkflowModel.ts` module owns the
  per-attempt state machine. `ChatMessage.tsx` slots it in between the
  user prompt and the assistant reply.
- **Extensions panel modularization** — `desktop/src/extensions/Extensions.tsx`
  (+279 lines) gains the formal MCP-connector surface that mirrors the
  Settings modularization: per-server card, transport (stdio / http), auth,
  capability list. New `Extensions.test.tsx` covers the new rendering.
- **Chat prompt + project intent** — `crates/chat/src/lib.rs` and
  `crates/runtime/src/project_intent.rs` adjust the system prompt to keep
  the new settings modularization transparent: project-intent inference
  no longer relies on the old settings-side-effect flags. New test files
  in `tests/project_intent.rs` (46 lines) and `tests/config.rs` (56 lines)
  pin the new behavior.
- **Oracle account isolation follow-on** — the v0.4.49 isolation rules now
  apply uniformly to all three Oracle MCP tools (`consult`, `reviewer`,
  `image`): every account has its own persistent isolated browser user,
  the Oracle worker runs from the account-local directory, and project
  configuration cannot widen browser access.

## v0.4.49 (2026-08-16)

- **Desktop Git workbench** — `desktop/src-tauri/src/git.rs` adds typed Tauri
  commands for repository detection, current-branch / upstream / ahead-behind
  metadata, porcelain status parsing (staged, unstaged, untracked, renamed,
  conflicted), bounded UI diff payloads (750 kB cap per side), repository
  initialization, staging, unstaging, committing (20 kB message cap), and
  local branch creation / switching. The matching React workbench
  (`desktop/src/git/GitWorkspace.tsx`) shows a reviewable path from a
  working-tree change to a local commit while keeping network and destructive
  actions outside the first delivery. Network operations and force-pushes are
  explicitly out of scope.
- **Oracle Web integration** — `desktop/src-tauri/src/oracle_web.rs` adds three
  narrowly scoped ChatGPT-website capabilities without an OpenAI API key:
  explicit Chat consultation, image generation, and independent review. The
  integration discovers an installed Edge / Chrome / Brave / Chromium /
  Vivaldi executable and never bundles a browser. Oracle + Node.js 24 are
  excluded from the main installer and downloaded on explicit user opt-in
  from Settings, with the Node.js archive SHA-verified against the official
  `nodejs.org` `SHASUMS256.txt` and the `@steipete/oracle@0.18.0` package
  installed with development dependencies and install scripts disabled.
  Every Oracle account owns a persistent isolated browser user, so the user
  chooses a ChatGPT account once and later Chat calls reuse it. SomniQ never
  attaches to a daily Chrome profile, copies cookies, or trusts inherited
  remote/credential inputs, and runs the managed Oracle worker from its
  account-local directory so project configuration cannot widen browser access.
- **Retrieval-guard opt-out for toolless turns** —
  `ConversationRuntime::without_retrieval_guard()` turns off the per-turn
  coverage verdict for toolless utility turns whose prompt merely *quotes* a
  research request — chat-title inference and intent inference both fit, and
  both need the bare model output because they cannot retrieve anything. The
  guard still gates every other turn.
- **Research memory + session index fixes** — `research_memory.rs` gains
  several correctness fixes (see tests). `session_index.rs` schema-version
  handling now respects a per-project migration path so re-indexing never
  silently drops rows from older indexes. The v0.4.46 schema-bump freeze
  fix carries forward.
- **MCP stdio hardening** — `crates/runtime/src/mcp_stdio.rs` tightens
  per-process lifecycle (timeout-bound `wait_timeout`, deterministic
  `drop` cleanup so a child left running by a crash is reaped on the
  next reconnect). See the new tests in
  `crates/runtime/src/tests/mcp_stdio.rs`.
- **Chat UI rewire** — `desktop/src/chat/ChatMessage.tsx` gains an
  `ImageWorkflowPanel` slot for the new image-generation pathway;
  `useChatRun` and `useChatStream` adopt the canonical
  `with_project_execution_context` scope from v0.4.47 so the new
  ChatGPT-image turn stays bound to the active project even when the
  desktop has switched to a different one. `Settings → Oracle Web` and
  `Settings → Memory` get the new surfaces.
- **Styles refresh** — `desktop/src/styles.css` gains the design tokens
  for the Git workbench, the Oracle Web settings panel, the image
  workflow panel, and the new chat attachments panel.

## v0.4.48 (2026-08-13)

- **Typeset visual editor — CodeMirror-6 decoration pass** — the visual editor
  rewrite continues. The hard work moves out of `Typeset.tsx` into four new
  modules that each have one job: `desktop/src/editor/latexComplete.ts` owns
  the autocomplete catalogue and per-document label / citation-key harvest;
  `desktop/src/editor/latexLint.ts` owns the lint-gutter extensions that
  underline undeclared `\ref` labels, double-defined labels, and missing
  `\cite` keys, alongside the compiler errors pushed in after a build;
  `desktop/src/editor/latexBib.ts` reads hand-maintained `.bib` files
  tolerantly (a malformed halfway should still contribute the entries before
  and after the damage); `desktop/src/typeset/outlineModel.ts` derives the
  project outline across `\input` boundaries, applies LaTeX's own numbering
  rules (starred headings and `\paragraph` get no number; `\appendix`
  restarts the top level at A), and exposes a pure-function model the
  outline panel reads. `desktop/src/typeset/ToolIcon.tsx` and
  `TypesetOutlinePanel.tsx` finish the panel + toolbar split. Net effect:
  `Typeset.tsx` shrinks from 7563 → 5997 lines despite the new behaviour.
- **OpenAI tool-call id collision fix** — `crates/executor/src/openai.rs`
  used the provider's opaque tool-call id verbatim in outbound history.
  Compatible providers occasionally reuse an id across turns, and the
  OpenAI Responses API rejects the replayed history with
  `Duplicate 'call_id'` 400. The executor now assigns a deterministic
  per-turn synthetic id (stable for a given history so the prompt-cache
  prefix is preserved) while keeping the local session id for in-process
  bookkeeping. Plus the matching 93-line openai.rs test that pins both the
  deterministic-id property and the local-id preservation.
- **SomniQ identity disclosure** — `crates/chat/src/lib.rs` rewrites the
  system prompt so the assistant always identifies itself as "SomniQ"
  (the product identity) rather than directly leading with the underlying
  model ID. The exact underlying model ID and developer are surfaced
  explicitly so the model can answer specific questions about itself when
  asked, without ever claiming to be Claude merely because SomniQ or a
  tool mentions Claude.
- **LaTeX document context command** — `desktop/src-tauri/src/typeset.rs`
  gains `latex_document_context(source_path)` which returns the source /
  root / output paths the editor needs to resolve `\input` boundaries and
  trigger rebuilds. Runs on a blocking thread (matching the v0.4.46
  memory-command fix).

## v0.4.47 (2026-08-13)

- **Project execution context** — every Chat turn that runs a tool or reads a
  file now carries an immutable `runtime::ProjectExecutionContext` (cwd + env
  vars), so the model sees the right project even when the desktop has since
  switched to a different visible project. `desktop/src-tauri/src/state.rs`
  stops calling `std::env::set_var` / `std::env::set_current_dir` and instead
  hands the context through the tool run path; `engine.rs` drops the old
  `PROJECT_ENV_VARS` static list and the snapshot/restore boilerplate around
  it. `crates/runtime/src/execution_context.rs` owns the new struct, plus a
  thread-safe `with_project_execution_context(&ctx, || { ... })` scope helper
  so the tool runner can run a closure under the right env without leaking
  process-wide state.
- **Prompt-cache prefix cap (git diff section)** — `crates/runtime/src/prompt.rs`
  was rendering an unbounded working-tree diff into the request prefix, so any
  user with uncommitted churn churned the OpenAI prompt-cache key on every
  turn (this is the upstream-replay half of the prompt-cache diagnosis on
  gpt-5.x / kimi / mimo). A new `MAX_GIT_DIFF_CHARS: 8_000` budget cuts the
  diff on a line boundary (so a truncated hunk still reads as a diff, not as a
  severed line); the unstaged half is prioritized over staged, since the
  unstaged is the work actually in progress. The budget buys orientation
  ("what is being worked on"), not a reviewable patch — the model can always
  run `git diff` when it needs the full text.
- **Permissions summary in the prompt** — `prompt.rs::render_config_section`
  now echoes the active `permissions` allow / deny rules, but only by tool
  identifier (`Bash`, `Write`, …) and never by argument. This keeps hooks
  like `Bash(curl -H "Authorization: Bearer xxx" …)` from being smuggled
  through the system-prompt echo, where the bearer token would have been
  visible to every subsequent turn.
- **Auth → LanguageChoice** — pre-login flow now opens a dedicated
  `LanguageChoice.tsx` step that picks `zh` / `en` before `NewAPI` login.
  Pairs with the new `login.css` and the `setLanguage` action on the
  desktop store.

## v0.4.46 (2026-08-12)
- Release: [`v0.4.46`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.46) · [PR #70](https://github.com/zhuyingqin/Aris/pull/70) · published 2026-08-12

- **WebFetch reads PDFs and stops failing on large bodies** — `application/pdf`
  used to be rejected outright ("PDF content requires the literature/PDF
  reader"), and a single 5 MB ceiling rejected any response on `Content-Length`
  before a byte was read, so every paper or supplementary-material URL in a
  crawl failed twice over. PDFs are now read through the kernel's text-layer
  extractor (`runtime::extract_pdf_text_from_bytes`, split out of `read_file`'s
  PDF path), including bodies mislabelled `application/octet-stream`, which the
  magic bytes catch. The download ceiling is now separate from the textual one:
  32 MB by default, overridable through `ARIS_WEB_FETCH_MAX_DOWNLOAD_BYTES`
  (clamped to 5 MB–256 MB), while textual bodies past 5 MB are truncated with
  `extraction.complete=false` and a warning instead of failing. Scanned
  image-only PDFs report `pdf_no_text_layer` rather than an error.
  Known limitation: the text extractor merges every embedded font's ToUnicode
  CMap into one table, so PDFs that subset several fonts (typical LaTeX papers
  with math) come back with scrambled glyphs. This predates the change and
  affects `read_file` on local PDFs identically.
- **Intelligent Memory settings no longer freeze the window** — `memory_status`
  and the other memory commands were synchronous Tauri commands, so they ran on
  the main thread; opening the page could block the whole window for ~42s
  because reading the R0 counts also triggered a full Session projection
  rebuild (v0.4.45 bumped `INDEX_SCHEMA_VERSION`, which flags every older index
  as stale). Every memory command now runs on a blocking thread, and
  `session_index_stats` / `recent_session_messages` are read-only: a stale
  projection is reported through the new `session_index_reindex_state` and
  rebuilt by the existing background repair thread, which the page shows as
  `starting` with live progress.
- **TencentDB Agent Memory integration removed** — the Memory Core sidecar,
  its HTTP adapter, delivery outbox, migration engine, vendored build manifest,
  build/smoke/verify/e2e scripts, release-workflow verification step, and the
  `memory_search` / `memory_read_scenario` tools are gone. Builtin research
  memory (R0–R3) is the only memory backend, so the settings page drops the two
  provider selectors, the extraction-model selector, the hybrid recall
  strategy, and the start/stop/restart/connection-test controls; the layer
  browser, recall preview, and Session backfill remain. The
  `memory_provider_mode`, `memory_project_modes`, `memory_model`, and
  `memory_recall_strategy` config keys are no longer read.
- **Retrieval convergence guard** — `crates/runtime/src/retrieval_guard.rs`
  splits the per-turn retrieval bound into two layers: a deterministic
  *corpus seal* (epistemic; freezes the candidate set during screening so
  discovery cannot reopen mid-screening) and a *total-call budget* (cost; applies
  to every turn). Uses deterministic signals only — blocks exact-duplicate
  WebFetch windows, prevents repeated fresh downloads of a snapshot already
  searchable with the ordinary file tools, and turns a long discovery tail into
  candidate verification before the global turn budget fires.
- **Benchmark harnesses** — `benchmarks/autoresearchbench` and
  `benchmarks/pseudobench-official` provide reproducible eval pipelines for
  retrieval convergence and pseudoscience refusal respectively. `devserver`'s
  `autorun-*.txt` fixtures ship the bounded Deep Research and the safety
  smoke prompt.

## v0.4.45 (2026-08-11)
- Release: [`v0.4.45`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.45) · [PR #69](https://github.com/zhuyingqin/Aris/pull/69) · published 2026-08-11

- **Builtin research memory (R0–R3)** — adds `crates/runtime/src/research_memory.rs`,
  a derived continuity layer over the authoritative Session log. R0 is the
  existing incremental Session SQLite/FTS rows. R1 captures reviewed final
  turns into typed researcher atoms (preferences, decisions, constraints,
  experiment results, negative results, environment facts, methodological
  lessons, artifact pointers) with confidence, validity, status, and an
  optional superseded atom. R2 consolidates active non-conflicting R1 atoms
  from the same Session into one episode card. R3 projects stable R1 atoms
  into a bounded project research constitution. Soft deletion only — the
  authoritative chat is never mutated through the memory surface.
- **TencentDB Agent Memory optional integration** — new
  `desktop/src-tauri/src/memory.rs` owns the optional local Memory Core
  sidecar, strict-isolation HTTP adapter, and the durable delivery/migration
  ledger that feeds filtered Executor turns into that sidecar. SomniQ
  remains the authority for complete Session event logs; this module adds
  a derived offline-aware layer for cross-session recall.
- **Settings → Memory** — new `MemorySettings.tsx`, `MemoryExplorer.tsx`,
  and `MemoryRecallPreview.tsx`. The Settings sidebar gains a `memory` item
  (extension of the 0.4.45 settings layout from
  [[project_settings_sidebar_refactor]]). Profile recall now flows from the
  memory surface rather than re-deriving from the wire log each time.
- **Session index expansion** — `crates/runtime/src/session_index.rs` grows
  per-layer recall paths and bounded cross-session lookup; tests in
  `tests/session_index.rs` reflect the new keys.
- **Workflow driver hardening** — `crates/runtime/src/review_workflow_driver.rs`
  records per-stage memory handoffs and persists a single canonical
  `current_stage` snapshot, removing the ambiguity the driver had when two
  stages both claimed latest-write.
- **Authenticode + live memory verification in the release workflow** —
  the Windows installer is now signed with an Authenticode certificate
  (imported from the `WINDOWS_CERTIFICATE` secret) in addition to the
  existing Tauri updater signature. A live Memory Core smoke test runs
  against `SOMNIQ_MEMORY_LIVE_*` secrets before the release is published.
- **Resource bundle** — desktop installs now ship the TencentDB Memory Core
  sidecar under `desktop/src-tauri/resources/memory/tencentdb/` (build
  artifact, gitignored; the manifest at `desktop/resources/tencentdb-memory/`
  is the working-directory input).

> **Release workflow requires new secrets.** Without `WINDOWS_CERTIFICATE`,
> `WINDOWS_CERTIFICATE_PASSWORD`, `SOMNIQ_MEMORY_LIVE_BASE_URL`,
> `SOMNIQ_MEMORY_LIVE_API_KEY`, and `SOMNIQ_MEMORY_LIVE_MODEL` the
> `Import Windows Authenticode certificate` and live-memory smoke test
> steps will fail.

## v0.4.44 (2026-08-08)
- Release: [`v0.4.44`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.44) · [PR #68](https://github.com/zhuyingqin/Aris/pull/68) · published 2026-08-08

- **Process ownership for shell commands** — every spawned process now joins a
  per-tree `ManagedJob` (Windows Job Object with `KILL_ON_JOB_CLOSE`,
  `setpgid(0)` on Unix), so a `start /b` / `&`-reparented service cannot
  outlive the app. A crash now closes the job handle and the OS kills every
  descendant — no more leaked dev servers after a desktop crash.
- **Background-process capture logs** — `run_in_background` writes its child's
  stdout/stderr to `.somniq/tmp/background/<id>.log` instead of `Stdio::null()`,
  so the start-up banner, the port, and any crash are readable with `read_file`
  while the service runs. The model no longer reaches for `npm run dev &` in
  the foreground just to see why a server failed to bind.
- **System prompt rebuilt from a cache key** — `desktop/src-tauri/src/system_prompt.rs`
  factorizes prompt assembly: model, workspace, memory, project goal, and the
  independent-review toggle all enter the cache key, so OpenAI-compatible
  prompt caching engages on a byte-identical prefix instead of churning it on
  every turn (the upstream replay that was eating cache on gpt-5.x / kimi).
- **Tool-output shaping split out** — `tool_output.rs` owns the three
  transforms every tool result needs (compact for context, compact for the UI,
  spill to disk when too large). Pure functions over `(tool_name, output)` plus
  an optional artifact, no session or app-handle plumbing, so it tests without
  a running app.
- **Workflow + chat wiring** — the workflow lane shares the prompt assembler
  with chat so its scope prefix and the chat prefix stay visibly adjacent.
  ProjectBriefCard rehydrates from the cached value instead of re-fetching on
  every turn.
- **Remote mobile history + reconnect** — `site/remote` grows a
  chat-history cursor, reconnect backoff, and inline question prompts so the
  mobile shell keeps up after a dropped websocket.

> **Note:** `engine.rs` is bigger in line count than 0.4.43 even after the
> system-prompt and tool-output extraction, because the workflow lane and the
> managed-job callers each grew. Net: more code, more boundaries.

## v0.4.43 (2026-08-08)
- Release: [`v0.4.43`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.43) · [PR #67](https://github.com/zhuyingqin/Aris/pull/67) · published 2026-08-08

- **Terminal shell removed** - deletes the `aris-cli` terminal front end along
  with the `commands` and `compat-harness` crates and the desktop CLI-bundling
  script (~11,600 lines). SomniQ Studio now ships two shells: the Tauri desktop
  app and the mobile remote. No kernel crate changed, because no kernel crate
  ever knew a terminal existed.
- **Slash commands become a desktop surface** - command specs, parsing, and help
  rendering move to `desktop/src-tauri/src/slash_commands.rs`. The domain
  behavior behind each command (compaction, session listing, config inspection,
  cost summaries) stays in the kernel and is merely invoked by the command.
- **Tool-failure visibility** - adds `crates/runtime/src/tool_outcome.rs` so an
  execution tool's failure is classified in one shared place instead of a single
  ad-hoc allow list, keeping failed tool calls visible to the turn loop.
- **Architecture guidance** - replaces `cli-desktop-architecture.md` with
  `shell-runtime-architecture.md`, which states the one-kernel/many-shells rule
  that made this removal a deletion rather than a refactor.

> **Note:** removing the terminal shell also removes the headless entry point
> (`-p` / `--print`) and the `meta_opt` hook installer. Automation that shelled
> out to `aris` must move to the desktop app or the remote gateway.

## v0.4.42 (2026-08-07)
- Release: [`v0.4.42`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.42) · [PR #66](https://github.com/zhuyingqin/Aris/pull/66) · published 2026-08-07

- **Durable review workflow** - adds the first end-to-end workflow surface for
  research planning, independent review, evidence screening, and resumable
  stage progress in SomniQ Desktop.
- **Literature workflow continuity** - persists workflow events, transcripts,
  handoffs, and reviewer outputs so interrupted runs can resume from their
  last durable checkpoint.
- **Release baseline alignment** - carries forward the GitHub v0.4.39-v0.4.41
  session, model, and Zhihu search changes before building the 0.4.42 assets.

## v0.4.41 (2026-08-03)
- Release: [`v0.4.41`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.41) · [PR #65](https://github.com/zhuyingqin/Aris/pull/65) · published 2026-08-04

- **Reliable NewAPI session renewal** — modern gateways now persist only their
  documented `new_api_refresh` credential in the operating-system credential
  store and renew short-lived browser access tokens without writing them to
  `config.json`.
- **No logout during concurrent checks** — account, group, and model checks
  share a single refresh operation, preventing a rotated cookie from being
  reused by a sibling request. Legacy gateways continue to use the durable
  management-token flow.
- **Safer session lifecycle** — recognized NewAPI session-expiry responses
  clear local credentials consistently; explicit logout clears the device
  immediately before attempting best-effort server-side revocation.

## v0.4.40 (2026-08-02)
- Release: [`v0.4.40`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.40) · [PR #64](https://github.com/zhuyingqin/Aris/pull/64) · published 2026-08-02

- **Managed login durability** — desktop sign-in now exchanges a short-lived
  dashboard JWT for the NewAPI management token while the fresh login cookie is
  available. Account refreshes and API-key checks therefore persist past the
  dashboard JWT lifetime instead of clearing the local session. Existing users
  need to sign in once after updating so the durable token can be saved.

## v0.4.39 (2026-08-02)
- Release: [`v0.4.39`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.39) · [PR #63](https://github.com/zhuyingqin/Aris/pull/63) · published 2026-08-02

This release improves the desktop research workspace's continuity and remote
execution reliability while adding first-class compatibility for DeepSeek V4's
Responses API.

- **DeepSeek V4 Responses support** — setup now uses the official
  `https://api.deepseek.com/v1` endpoint with an OpenAI-compatible executor.
  Streaming tool calls are recovered safely when compatible gateways omit the
  usual terminal tool-call events.
- **Durable project activity** — project briefs can persist a refreshable,
  reviewer-curated view of the active research focus, related work, session
  cursors, and context checkpoints instead of relying on wall-clock refreshes.
- **Main-line focus tracing** — deterministic session signals now surface
  repeated file operations, recurring failures, and prolonged tool runs, carry
  those facts through compaction, and prompt the agent to check whether work
  remains on the project's main line before it continues.
- **Remote compute hardening** — compute credentials are cached to avoid
  repeated keychain failures, remote capabilities require explicit opt-in, and
  session/engine handling has expanded regression coverage.
- **macOS icon alignment** — the packaged macOS icon now includes a transparent
  safe margin so its Dock size aligns with neighboring applications.

The GitHub **Release** workflow builds signed Windows and universal macOS
artifacts, generates updater manifests, and publishes a GitHub Release whenever
a `v*` tag is pushed after this branch is merged.

## v0.4.15 (2026-05-29)
- Release: [`v0.4.15`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.15) · [PR #42](https://github.com/zhuyingqin/Aris/pull/42) · published 2026-07-11

A focused **OpenAI-compatible streaming robustness** hotfix. Closes
issue [#249](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/249):
MiniMax (and other OpenAI-compatible providers / proxies) were
effectively unusable because aris-code treated the `data: [DONE]` SSE
sentinel as the *only* authoritative stream-completion signal.

Seeded by a read-only streaming-interop audit (5-agent workflow) and
cross-reviewed by Codex MCP (gpt-5.5 xhigh) over 3 rounds
(GO-WITH-NITS → GO-WITH-NITS → GO). All changes live in one file
(`crates/aris-cli/src/openai_executor.rs`); the Anthropic SSE path is
untouched.

### 🔴 #249 — `finish_reason` is a valid completion signal

The OpenAI Chat Completions spec defines a non-empty
`choices[].finish_reason` as the model's terminal chunk; `data: [DONE]`
is an SSE-transport convention that **not every compatible provider
emits**. MiniMax sends `finish_reason: "stop"` then closes the
connection without `[DONE]`, so the clean-EOF branch — which only broke
on `observed_done` — fell through to a hard
`OpenAI stream ended prematurely without [DONE] sentinel` error on
*every* successful completion.

The clean-EOF decision is now a pure, unit-tested function:

```
stream_eof_action(observed_done, observed_finish_reason,
                  nothing_emitted, retries_remaining)
    -> { Complete, Restart, Truncated }
```

A response is **complete** when *either* `[DONE]` OR a non-empty
`finish_reason` arrived. Crucially the read loop is **not** stopped
early at `finish_reason` — a trailing usage-only chunk (emitted under
`stream_options.include_usage` between the finish_reason chunk and
`[DONE]`) is still consumed, so `/cost` accounting is unaffected.
`finish_reason` only re-classifies an *already-reached* clean EOF from
"truncated" to "complete". A genuine mid-response truncation (neither
signal seen + content already emitted) still hard-errors, and a
proxy abort before any output still restarts within the
`ARIS_STREAM_RETRY` budget. This mirrors the lenience the Anthropic
path already had (synthesize-terminal-on-missing-MessageStop).

### Coupled robustness fixes (same SSE path)

- **OE7** — `finish_reason` is now read *before* the `delta` guard. A
  terminal choice carrying only `finish_reason` and no `delta` was
  previously skipped wholesale, which would have defeated the
  completion check above.
- **OE2** — pending tool calls flush on *any* non-empty `finish_reason`,
  not just `stop`/`tool_calls`. Compatible providers send
  `length` / `content_filter` / `max_output` / `sensitive`; flushing
  here preserves in-stream ordering and per-tool terminal rendering
  (`length` / `content_filter` also print a truncated/filtered hint).
- **OE4** — a mid-stream error envelope (top-level non-null `error`,
  no `choices`) now hard-errors instead of being silently dropped by
  the `choices` guard. This closes the regression window where an
  error arriving *after* a `finish_reason` would otherwise be misjudged
  a success. Only `message` + `code`/`type` are surfaced — never the
  whole envelope.
- **OE3** — SSE `data:` parsing tolerates a missing space after the
  colon (`data:{...}`, which W3C EventSource permits and some
  compatible providers emit). The old `strip_prefix("data: ")` silently
  dropped such lines.

### Tests

`cargo test -p aris-cli`: 82 passed (was 77 at v0.4.14; **+5**).
New coverage extracts the previously-untested SSE completion logic into
pure helpers: `stream_eof_action` truth table (11 cases),
`stream_error_detail` (9), `choice_finish_reason` (6),
`accumulate_tool_call`, `sse_data_payload` (12). Mirrors the
`api/src/client.rs` `should_retry_on_premature_eof` truth-table pattern.

### Deferred to v0.4.16

The same audit surfaced lower-priority / larger siblings left for the
next release: **CL2** (Anthropic `MessageDelta.stop_reason` symmetry —
the Anthropic path is already lenient so no user is blocked), **OE6**
(tool-call slot routing by `id` for parallel calls), **OE5** (usage
field-name fallbacks), **OE8** (SSE `event:` field). The
ProviderFamily resolver (P7) and Subagent provider parity (P8) remain
v0.4.16 scope. A separate pre-existing test-isolation issue (the
`api` crate's `read_api_key_*` tests read the user's real
`~/.config/aris/config.json` instead of an isolated temp dir, poisoning
`env_lock` locally — CI is unaffected) is also tracked for v0.4.16.

## v0.4.14 (2026-05-25)
- Release: [`v0.4.14`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.14) · [PR #41](https://github.com/zhuyingqin/Aris/pull/41) · published 2026-07-11

A **security-hygiene** release closing the top items from the v0.4.13
codex audit (gpt-5.5 xhigh, 6/10 NEEDS-REWORK verdict): one P0 (config
secret leak in system prompt), one P1 trivial (DeepSeek help doc), one
P1 documentation (MCP experimental status), one P2 reliability (stream
idle timeout). No headlining new feature.

Codex MCP cross-review: 4 rounds (NO-GO → GO-WITH-NITS → NO-GO →
**GO**). Findings + fixes captured in
`idea-stage/v0.4.14/audit-followup-plan.md`.

### 🔴 S9 (P0 security) — config redaction in system prompt

Before v0.4.14, `render_config_section()` dumped the merged
`settings.json` value verbatim into the system prompt sent to the LLM
provider. Anything you put in `settings.json` — `env` maps,
`mcpServers.<name>.headers.Authorization` Bearer tokens, hook command
env, `apiKey` fields, signed URL parameters — would round-trip through
the model's context window. For users running an OpenAI-compatible
proxy executor with Anthropic-format settings, that is a real
cross-vendor token leak path.

`render_config_section()` now:

- Renders a **whitelist** of top-level fields (`model`,
  `permissionMode`, `theme`, `outputStyle`, `permissions`, `sandbox`)
  with values intact, recursing into sub-trees to redact sensitive keys.
- Recursively replaces values under sensitive keys with `"[REDACTED]"`.
  Sensitive keys are matched case-insensitively on substring (`apikey`,
  `token`, `secret`, `password`, `authorization`, `headers`, `env`) and
  suffix (`_KEY`, `_SECRET`, `_TOKEN`).
- For non-whitelisted top-level fields, prints a type indicator
  (`<object: N keys>`, `<string: N chars>`, `<array: N items>`) so users
  can see the structure without leaking values.
- For `mcpServers`: shows server name + transport + a fixed
  `command=<configured>` / `command=<empty>` / `command=<unrecognized
  shape>` placeholder, plus `origin=<scheme://host[:port]>` only.
  `args`, `env`, `headers`, full URL (path/query/userinfo/fragment) are
  never rendered. URL parsing is hand-rolled with strict scheme +
  host + port validation; anything malformed → `<redacted: ...>`.
- For `hooks`: shows event name + hook count per event. Hook command
  strings are **never rendered** (they routinely embed `curl -H
  'Authorization: Bearer ...'`-style invocations).

Regression test exercises 9 distinct leak surfaces (top-level
`apiKey`/`env`, MCP `headers`/`command`/`url`-userinfo/`url`-query/
`args`, hook `command`/`env`, nested `sandbox.env`/`sandbox.apiKey`),
asserting that none of the 9 mock secrets appear in the rendered
output while whitelist fields remain visible.

URL redaction has its own targeted test covering happy paths (DNS,
IPv4, IPv6, ports) plus 7 smuggling attempts (no scheme, suspect
scheme, backslash/whitespace/control-char host, non-ASCII host,
non-digit port, empty port, IPv6 trailing garbage, IPv6 non-digit
port). MCP `command` summary and hook count both have dedicated
branch-coverage tests too.

### 🟡 P9 (P1 trivial) — DeepSeek help line pointed at the wrong path

`aris --help` printed:

```
DeepSeek:  EXECUTOR_PROVIDER=anthropic-compat EXECUTOR_BASE_URL=... aris --model deepseek-v4-pro
```

but `resolve_openai_executor_config()` only honors
`EXECUTOR_PROVIDER=openai`; the `anthropic-compat` path is configured
through `aris setup` and is **menu option 7** (not the placeholder
"option 6" the round-1 fix briefly used). Help text now points users at
`aris setup → option 7 (DeepSeek) → base URL https://api.deepseek.com/anthropic`,
which actually wires up `executor_provider="anthropic-compat"`,
`ANTHROPIC_AUTH_TOKEN`, and the correct base URL.

### 🟡 M1/M2 (P1 doc) — MCP experimental status surfaced

The v0.4.13 stdio reliability fixes (per-server timeout, JSON-RPC
notifications skip) are real, but `McpServerManager` is **not** wired
into `CliToolExecutor`'s tool dispatch yet — meaning `mcpServers`
configured in `settings.json` will be parsed, validated, and shown in
`aris doctor`, but their tool calls do not reach the LLM context. Codex
audit M1/M2 finding.

v0.4.14 surfaces this honestly:

- `aris doctor`'s MCP section now prints a yellow experimental warning
  whenever `mcpServers.len() > 0` saying full dispatch is planned for
  v0.4.16.
- README + README_CN both gain an `🔌 MCP servers (experimental)` /
  `🔌 MCP servers（实验性）` section with the same callout, plus a note
  that the Codex MCP reviewer is the exception (it goes through the
  dedicated reviewer path, not the generic MCP dispatch).

Full MCP tool dispatch is on the v0.4.16 roadmap.

### 🟢 C11 (P2 reliability) — stream idle timeout

Both streaming pipelines (Anthropic `MessageStream` and OpenAI SSE
loop) now wrap `response.chunk().await` in `tokio::time::timeout`,
configurable via `ARIS_STREAM_IDLE_TIMEOUT_SECS` (default `120`,
clamped to `[10, 1800]`; setting `0` or a negative value disables the
timeout). On idle the stream takes the same path as a mid-body
abort: restart the request if no meaningful content has been emitted
yet (Anthropic gates on `has_emitted_meaningful_content`, OpenAI on
`nothing_emitted_yet()`), otherwise return an idle-timeout error.

Closes the "aris hangs forever with no output" symptom when an upstream
HTTPS proxy holds a connection open without sending keepalives. The
parsed-env helper has 9 unit cases covering default, valid, clamp
bounds, zero/negative, parse failure, and edge boundaries.

### 🟢 H11 (P2 trivial) — sync script hint version bump

`tools/sync_main_skills.sh` final hint and inline NOTE both rolled
from `v0.4.11` (when the sync infrastructure first landed) to
`v0.4.13` (current bundle generation). Cosmetic.

### Late bundle sync (post-release `357a418`)

Tag `v0.4.14` also includes a same-day sync to main HEAD
[`7e3ab67`](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/commit/7e3ab67)
that picks up:

- `tools/meta_opt/check_ready.sh` upstream fix — extracts `"ts"`
  field with `match()` before comparison (closes the same `$0 > ts`
  always-true bug ARIS-Code flagged in v0.4.13 audit followup, plus
  a pre-existing `grep -c X || echo 0` two-line-output crash that
  ARIS-Code's first patch hadn't caught — main's codex-round-1 did).
- New `/wiki-enrich` skill (fills paper TODO sections left by
  `ingest_paper`).
- Two minor SKILL.md / script refreshes (`auto-review-loop-llm`,
  `render-html`).

Bundle inventory: 76 → **77 skills**, 54 helpers unchanged. All 9
cache drift tests pass; `SKILLS_SOURCE_COMMIT` pin updated.

### Test inventory

`cargo test -p runtime --lib`: 117 passed (3 new prompt tests +
existing 9 v0.4.13 regression backfill).
`cargo test -p api --lib`: 19 passed (1 new stream-idle helper test).
`cargo test -p aris-cli`: 77 passed.
`cargo test -p tools --lib`: 35 passed.
`cargo test -p commands --lib`: 5 passed.

### Excluded from v0.4.14

Three items from the audit are deferred to follow-up releases by design
(see `idea-stage/v0.4.14/audit-followup-plan.md`):

- **P7 ProviderFamily resolver** centralization (5+ scattered
  `contains()`/`provider_match()`/`EXECUTOR_PROVIDER==openai` /
  `starts_with()` checks) — v0.4.15, scoped as a real refactor not a
  hotfix.
- **P8 Subagent provider parity** (`build_agent_runtime()` always
  binds `AnthropicRuntimeClient`) — v0.4.15.
- **Hook schema preservation** (matcher/timeout/async fields
  currently dropped) + **MCP manager production wiring** (M1/M2 real
  fix) — v0.4.16.

OpenSSL → rustls switch (L1), full sandbox hardening (S1-S6), JSON
parser standardization (C10), and provider abstraction trait remain
v0.5.0 scope. Per the v0.4.14 audit-followup plan.

## v0.4.13 (2026-05-25)
- Release: [`v0.4.13`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.13) · [PR #40](https://github.com/zhuyingqin/Aris/pull/40) · published 2026-07-10

A residue-cleanup release closing every codex-audit P1 left over from
v0.4.10 through v0.4.12 plus the long-tail regression tests. No
headlining new feature — the goal is to make the existing per-server
MCP / hook / streaming code paths actually behave the way the docs
already say they do.

### 🟡 v0.4.10 audit P1.D — per-server MCP timeout

`McpStdioServerConfig` gains `request_timeout_secs: Option<u64>`,
parsed from `settings.json` as `mcpServers.<name>.requestTimeoutSecs`.
Per-server override > `MCP_REQUEST_TIMEOUT_SECS` env > 300 s default,
clamped 1..=1800 s. Useful when one Codex MCP agent legitimately
needs 5 min while a filesystem MCP must error out in 5 s — the
global env couldn't serve both.

### 🟡 v0.4.10 known limitation — JSON-RPC notifications skip

`McpStdioProcess::request()` now skips frames with absent / null
`id` (JSON-RPC notification semantics, used by `notifications/log` /
`notifications/progress`), prints
`aris mcp: notification skipped: method=…` to stderr, and continues
reading until the correlated response arrives. id-mismatch on a
response frame is still fatal (kills the child).

### 🟢 meta_opt hook deploy via `aris init`

`tools/meta_opt/{log_event,check_ready}.sh` are now bundled. `aris
init` deploys them to `~/.claude/hooks/` as
**`aris-meta-opt-log-event.sh`** and **`aris-meta-opt-check-ready.sh`**
(ARIS-namespaced — codex round-1 #1 caught that plain names would
silently clobber user hooks). Entries are merged into
`~/.claude/settings.json`'s `hooks.PostToolUse` /
`PostToolUseFailure` / `UserPromptSubmit` / `SessionStart` /
`SessionEnd` array (de-duped against existing — idempotent).
Backups go to `settings.json.bak.<unix-millis>` with hard-fail
semantics (codex round-1 #2: never silently destroy state). Final
rewrite is atomic via tempfile + rename.

### 🧪 v0.4.12 targeted regression coverage (9 new tests)

Codex's v0.4.12 round-3 left a debt of "no targeted tests for the new
fixes". Closed here:

- `sandbox::tests`: `strict_mode_overrides_llm_disable`,
  `strict_mode_ignores_all_five_llm_overrides`,
  `default_non_strict_honors_llm_overrides`
- `config::tests`: `parses_sandbox_strict_mode`
- `usage::tests`: `provider_match_distinguishes_real_vs_userdefined`
- `openai_executor::tests`: `word_match_handles_provider_prefixes`,
  `is_stream_options_unknown_field_error_classification`
- `client::tests`: `event_is_meaningful_content_classification` +
  v0.4.13 `should_retry_on_premature_eof_truth_table` (codex round-1
  #3 closed the "end-to-end retry trigger" gap by extracting the
  5-condition retry guard into a pure fn so the truth table is
  directly testable without mocking `reqwest::Response`)
- `tools::tests`: `reviewer_word_match_provider_prefix`

### 📦 Skills source-of-truth Gemini fix (`origin/main`)

The `auto-gemini-3` MCP alias fix v0.4.11 and v0.4.12 had to re-apply
to the bundle after every `sync_main_skills.sh` run is now in
`origin/main` (`fedf361`): `skills/gemini-search/SKILL.md`
DEFAULT_MODEL + literal in the Gemini-search MCP call,
`skills/research-lit/SKILL.md` Gemini source MCP call. Next sync
stays correct. `SKILLS_SOURCE_COMMIT` advanced from `d5f450c` to
`fedf3612b696bd34f21d349d1859668983e6f4aa`.

### 📦 Bundle

`Embedded 76 bundled skills, 54 helper resources` (+2 from
`meta_opt/{log_event,check_ready}.sh`).

### 📐 Cross-model review

Codex MCP (gpt-5.5 xhigh):
- subagent dispatch + parallel implementation → 4 commits (plan +
  3 subagent outputs c7afa95 / ffff3fa / b8cbcbd)
- round-1 final diff: NO-GO + 3 findings (hook clobber, settings.json
  non-atomic + best-effort backup, missing EOF-retry regression test)
- round-2 (after `428b73f`): NO-GO + release-metadata-not-bumped —
  fixed in this commit
- round-3: post-bump confirmation pending

### ⚠️ Known limitations deferred to v0.4.14

- `tools/meta_opt/check_ready.sh` uses `awk '$0 > ts'` to filter
  events since the last optimize, which compares whole JSONL lines
  (start with `{`) against an ISO timestamp string and effectively
  always matches. The bundled file is byte-exact from `origin/main`,
  so the fix needs to go to main first then sync.
- #240 README chapter numbering / further compression.
- v0.5.0+ architectural work (provider abstraction, OpenAI Responses
  API, complete MCP transport stack, sandbox hardening).

## v0.4.12 (2026-05-22)
- Release: [`v0.4.12`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.12) · [PR #39](https://github.com/zhuyingqin/Aris/pull/39) · published 2026-07-09

A bug-fix + small-feature release polishing several rough edges that
surfaced in v0.4.10's Codex audit + community-reported issues since
v0.4.11 shipped. Headlining the sandbox-config priority fix (#238),
plus the four streaming/pricing P1 follow-ups deferred from v0.4.10.

### 🚨 P0 — user-reported bugs

- **#238 `sandbox.strictMode` config option** — `SandboxConfig` gains
  `strict_mode: Option<bool>` (parsed from `settings.json` as
  `sandbox.strictMode`). When `true`, `resolve_request()` ignores **all**
  LLM-supplied overrides — `dangerouslyDisableSandbox`,
  `namespaceRestrictions`, `isolateNetwork`, `filesystemMode`,
  `allowedMounts` — and uses only what the user configured. Closes the
  gap where a LLM could silently bypass the user's strict sandbox by
  passing `dangerouslyDisableSandbox: true`. Default is `false`
  (opt-in) for backward compatibility; explicitly set `strictMode: true`
  to hard-lock. The bash tool schema now documents this on the
  `dangerouslyDisableSandbox` field, and `aris doctor` reports the
  effective sandbox configuration. A one-shot per-process stderr
  warning fires when a strict config silently overrides an LLM request.

- **#232 `auto-review-loop-llm` DeepSeek deprecation** — Provider table
  and config examples updated from `deepseek-chat` / `deepseek-reasoner`
  to `deepseek-v4-flash` / `deepseek-v4-pro`. DeepSeek announced the
  legacy aliases deprecate 2026-07-24, and R1-class reasoner models
  reject `tool_choice` (which the auto-review loop requires). The
  `aris setup` reviewer menu was also updated.

### 🟡 P1 — v0.4.10 audit follow-ups (Codex GPT-5.5 xhigh)

- **P1.A Anthropic stream retry coverage** — `MessageStream` gains
  `has_emitted_meaningful_content: bool` next to the existing
  `events_emitted` counter. The whole-stream retry now triggers when
  no meaningful content has been emitted, not just when *no* event
  has. This means a stream that only sent `MessageStart` before EOF
  is now retry-eligible. Meaningful = non-empty text/thinking, any
  `InputJsonDelta`, any `ContentBlockStop`, or any `ContentBlockStart`
  for `ToolUse`/non-empty Text/non-empty Thinking. `ToolUse` start
  is conservatively counted (per Codex round-3) because the caller
  commits `pending_tool` state on receipt.

- **P1.B o-series reasoning effort detection (provider-prefixed)** —
  Both the executor (`openai_executor.rs::supports_reasoning_effort`)
  and the reviewer mirror (`tools/lib.rs::reviewer_supports_reasoning_effort`)
  now use word-boundary matching (boundary = `-_/:` + start/end).
  `openai/o3-mini`, `proxy:o4` and similar provider-prefixed names
  are now recognised. Previously `starts_with("o3")` missed them and
  the request omitted `reasoning_effort`.

- **P1.C `stream_options.include_usage` proxy fallback** — When the
  OpenAI executor's request returns `400` with an error body that
  fingers `stream_options` as an unknown/extra field (strict
  matcher: JSON `error.param.starts_with("stream_options")` OR body
  containing both `stream_options` and one of
  `unknown`/`unrecognized`/`extra`/`additional`/`unsupported`/
  `not allowed`/`invalid field`), the executor retries once without
  the field. Sacrifices prefix-cache token reporting for
  compatibility with compat-mode proxies. Real OpenAI, vLLM, SGLang,
  OpenRouter all accept `stream_options` so this only fires on
  noncompliant proxies.

- **P2 pricing match precision** — `runtime/usage.rs` switched from
  `contains()` to a new `provider_match()` helper for `kimi`,
  `moonshot`, `mimo`, `qwen`, `glm`, `minimax`, `doubao`. The new
  helper matches at the start of the model name or after a `/`/`:`
  provider separator. This catches `qwen3.6-plus`, `kimi-k2.5`,
  `glm-4-plus` etc. (which the boundary-based `has_word` would have
  missed because digits aren't word boundaries), while rejecting
  mid-word matches like `my-kimi-clone`.

### 🔧 v0.4.11 follow-ups

- **`build.rs` skills-codex glob** — `EXCLUDED_SKILL_PREFIXES` exact
  match list collapsed to a single `EXCLUDED_SKILL_PREFIX = "skills-codex"`
  with `starts_with()` semantics. Future `skills-codex-*` mirror
  variants are now auto-excluded without code change.

- **`build.rs` ALLOWED_EXTS gains `html`** — Required because the
  newly bundled `/render-html` skill ships `.html` template files
  under `skills/render-html/scripts/templates/`. Without this, the
  templates didn't make it into the binary and `/render-html
  --template academic` would fail at runtime.

- **CI `fetch-depth: 0` + origin/main fetch** — Both `ubuntu` and
  `macos` jobs in `.github/workflows/ci.yml` now do a full-depth
  checkout and explicitly fetch `origin/main` so the
  `skills_source_commit_pin_present_and_well_formed` drift test's
  optional ancestor check actually runs in CI (was silently skipping
  before due to shallow checkout).

### 📦 Skills sync追新

`SKILLS_SOURCE_COMMIT` advanced from v0.4.11's `ed638f3` to the
current `main` HEAD. Inventory:

- **Bundle skills**: 74 → 76 (+`/interview-cheatsheet`, +`/render-html`)
- **Helper resources**: 49 → 52 (+`render_html.py`,
  +`academic.html`, +`dashboard.html` under
  `skills/render-html/scripts/`)
- **Gemini MCP alias re-applied** — `gemini-search` and `research-lit`
  v0.4.11's `auto-gemini-3` patch was reverted by sync (rsync
  `--delete` overwriting hand-patched files). Re-applied; main-branch
  PR pending.

### 📐 Cross-model review

Codex MCP (gpt-5.5 xhigh) reviewed four rounds:
- round-1: plan v1 → GO-WITH-CAUTION + 8 findings → plan v2
- round-2: plan v2 → GO-WITH-CAUTION + 3 implementation precision
  findings → plan v3
- round-3: final diff → NO-GO + 5 findings → all addressed
  (`ContentBlockStart::ToolUse` conservative classification,
  Cargo/CHANGELOG/README version bump, untracked new skills tracked,
  doctor multi-field detection, setup UI DeepSeek alias fixed)
- round-4: post-fix confirmation → GO

Plan committed at `idea-stage/v0.4.12/plan.md` (round-1/2/3 review
history recorded inline as `v2 修订` / `v3 修订` sections).

### ⚠️ Known limitations deferred to v0.4.13

- P1.D per-server MCP timeout (per-`ScopedMcpServerConfig` field)
- JSON-RPC server notifications (`id == null` skip) in `mcp_stdio.rs`
- `meta_opt/{log_event,check_ready}.sh` hook deploy via CLI init
- #240 README章节层级 + 进一步精简
- Comprehensive new-fix unit tests (current coverage: cache 9/9 +
  sandbox 5/5 pass, but P1.A/B/C/P2/#238 changes don't yet have
  targeted regression tests)

## v0.4.11 (2026-05-18)
- Release: [`v0.4.11`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.11) · [PR #38](https://github.com/zhuyingqin/Aris/pull/38) · published 2026-07-09

The skills bundle refresh / research workflow sync release. The binary
runtime behaviour is essentially unchanged from v0.4.10 — what shipped
new is the **embedded skills set** catching up to the current state of
the `main` skills branch. Closes the gap that built up during the
v0.4.5 → v0.4.10 maintenance cycle (only ~6 of 56 main commits in
`skills/` had been cherry-picked into the bundle).

### 📦 Bundle inventory

**Embedded skills**: 65 → 74 user-facing skills (+10 new, refreshed
46 existing SKILL.md files). New skills:

- `/citation-audit` — fourth-layer bibliography audit (existence +
  metadata + cited-context coverage)
- `/experiment-queue` — SSH job queue for multi-seed / multi-config
  experiments with OOM-aware retry, stale-screen cleanup, wave
  transitions
- `/gemini-search` — Gemini-backed broad literature discovery
- `/kill-argument` — two-thread adversarial review (reject memo →
  defence → unresolved critical issues)
- `/openalex` — OpenAlex API source for open citation graph + funding
- `/overleaf-sync` — two-way sync between local paper directory and
  an Overleaf project via the Git bridge (token-safe via Keychain)
- `/paper-talk` — end-to-end conference talk pipeline (outline →
  Beamer + PPTX → per-page polish → assurance)
- `/qzcli` — manage Qizhi (启智) platform GPU jobs (kubectl-style)
- `/resubmit-pipeline` — W5 workflow: text-only paper resubmit to a
  different venue under hard constraints + kill-argument gate
- `/slides-polish` — per-page Codex review + targeted python-pptx /
  Beamer fixes for academic talk slides

**Embedded helpers**: 34 → 49 helper resources. tools/ goes 9 → 18:
the 9 baseline helpers are *refreshed* (notably `research_wiki.py`
grew 315 → 767 lines with the canonical `ingest_paper` API) and 9
new helpers ship for the new skills:

- `extract_paper_style.py` — used by 7 paper-series skills when
  `— style-ref: <source>` is passed
- `figure_renderer.py` — used by `/figure-spec`
- `paper_illustration_image2.py` — used by `/paper-illustration-image2`
- `overleaf_setup.sh` + `overleaf_audit.sh` — `/overleaf-sync`
  Premium-feature integration
- `verify_wiki_coverage.sh` — wiki coverage helper
- `watchdog.py` — `/experiment-queue` watchdog
- `experiment_queue/build_manifest.py` +
  `experiment_queue/queue_manager.py` — `/experiment-queue`
  orchestration

`shared-references/` gains `assurance-contract.md` and
`wiki-helper-resolution.md`; the existing 5 shared references all
refreshed.

### 🔧 Sync infrastructure (new)

- `tools/sync_main_skills.sh` — automated rsync from `origin/main`
  with symlink pre-flight, deterministic codex-mirror prune,
  full-helper whitelist, source-commit SHA pinning.
- `crates/runtime/assets/SKILLS_SOURCE_COMMIT` — records the main
  commit that this bundle was rsync'd from, so drift between
  releases can be tracked.
- New CI drift tests in `crates/runtime/src/cache.rs`:
  - `skills_source_commit_pin_present_and_well_formed` — hard-fails
    if the source-commit file is missing or malformed; best-effort
    ancestor check when `origin/main` is resolvable.
  - `skill_md_aris_tools_and_repo_refs_resolve_to_bundled` —
    extends existing inventory test to `.aris/tools/<helper>` and
    `${ARIS_REPO}/tools/<helper>` resolver patterns (codex
    round-3 caught these were uncovered).
  - `skill_md_cross_skill_references_bundled_warn_only` —
    warn-only scan for inter-skill `/<name>` references; run with
    `-- --nocapture` to see the warnings.

### 🔧 Gemini alias correction

`research-lit/SKILL.md` Gemini MCP call now passes
`model: 'auto-gemini-3'` instead of the historical `gemini-2.5-pro`
(silently routed through OAuth-personal capacity exhaustion since
gemini-3 GA). The 5 references in `paper-illustration/SKILL.md`
are direct REST URLs (`generativelanguage.googleapis.com/...`)
where `auto-gemini-3` is not a server-side model ID, so those
stay on the explicit `gemini-3-pro-preview` / `gemini-3-pro-image-preview`.

### ⚠️ What did NOT change in v0.4.11

- **No CLI runtime / API client changes.** v0.4.10 audit's 4 P1
  follow-ups (Anthropic stream retry coverage, o-series reasoning
  effort, OpenAI `stream_options` proxy fallback, per-server MCP
  timeout) are still pending — pushed to v0.4.12.
- **No reviewer default change.** `gpt-5.5` has been the CLI
  default since v0.4.5 (commit `87e1088`); main's `d43d77a`
  brought `skills/` docs in line with that, so the bundle now
  consistently shows `REVIEWER_MODEL = gpt-5.5` in SKILL.md
  examples. Users who pin `ARIS_REVIEWER_MODEL=gpt-5.4` continue
  to override unchanged.
- **No `meta_opt/` hook bundling.** `tools/meta_opt/log_event.sh`
  and `check_ready.sh` are SessionEnd hooks that need a deploy
  mechanism, not on-demand extraction. Deferred to v0.4.12
  alongside a CLI hook-install path.
- **No skills-codex mirror in binary.** The 3 `skills-codex*/`
  directories in main are for the Codex CLI agent install path,
  not user-facing skills. `build.rs` already excludes them and
  `sync_main_skills.sh` prunes them post-rsync.

### 📐 Cross-model review

Codex MCP (gpt-5.5 xhigh) reviewed every step:
- round-1 (plan): REQUEST CHANGES (8 findings)
- round-2 (plan v2): APPROVE WITH NITS (7 nits)
- round-3 (plan + sync_script + drift_tests drafts): NO-GO
  (5 blocking findings — missing baseline helper refresh,
  incomplete drift coverage, fetch race, draft notation,
  stale paths)
- round-3.5 (after fixes): GO with 4 watch-outs (all addressed)

Three drift-test cross-skill warnings remain (informational, warn-only
test). They are not bundle misses:

- `/experiment-bridge -> /codex` — refers to the `mcp__codex__codex`
  MCP tool name, not an ARIS skill (regex false positive).
- `/paper-compile -> /codex` — same.
- `/kill-argument -> /peer-review` — `/peer-review` is a planned
  v0.5.0+ skill, intentionally referenced in the rebuttal pipeline
  before it ships.

## v0.4.10 (2026-05-17)
- Release: [`v0.4.10`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.10) · [PR #37](https://github.com/zhuyingqin/Aris/pull/37) · published 2026-07-08

The stream + MCP reliability release. Closes three classes of stalls
and degraded UX users reported against v0.4.8 and v0.4.9: the
`#228`-style "error decoding response body" mid-stream loop, the
`#151` / `#172` "Calling codex..." MCP hangs, and silently inaccurate
cache / cost reporting after v0.4.5+ when more providers were added.

### 🚨 Fix (streaming reliability — C6)

- **Whole-stream restart on chunk abort / premature EOF** —
  `MessageStream::next_event` (Anthropic) and the OpenAI executor's
  SSE loop now both detect (a) chunk decode failure mid-flight and
  (b) Ok(None) before any terminal sentinel (`MessageStop` /
  `[DONE]`), and restart the *whole request* from scratch. Restart
  budget is `ARIS_STREAM_RETRY` (default 2, clamped 0..=5 via
  `u32.min(5) as u8`), and only fires when `events_emitted == 0` so
  the user never sees torn output. Backoff is 500 ms between
  attempts. `stream_chunk_error_is_retryable()` predicate gates on
  `is_request / is_connect / is_timeout / is_body / is_decode`.

### 🚨 Fix (MCP stdio reliability — M3)

- **Default 300 s read timeout via `tokio::time::timeout`** wrapping
  both `send_request` and `read_response`. Override via
  `MCP_REQUEST_TIMEOUT_SECS` env, clamped to 1..=1800 s. Default
  raised from the codex-audit-suggested 60 s to 300 s because the
  most common MCP servers users wire in are agent-style (codex,
  oracle) and 60-180 s of model think time before the first
  response byte is normal.
- **`response.id ↔ request.id` correlation check**. Mismatch returns
  `InvalidData` and kills the child so the connection respawns
  clean.
- **Dead-process detection in `ensure_server_ready()`** via
  `try_wait()`. Crashed / OOM-killed / timed-out MCP servers are
  transparently respawned on the next call instead of stalling on a
  dead pipe.
- **All failure paths use `kill().await`** (not `start_kill()`) so
  the child is reaped, no zombie window where the manager could see
  `Ok(None)` from `try_wait` and reuse a poisoned pipe.
- 3 new regression tests:
  `rejects_response_with_mismatched_id`,
  `times_out_when_server_does_not_respond`,
  `manager_respawns_dead_server_on_next_discovery`.
- Known limitation deferred to v0.4.11: server-initiated JSON-RPC
  notifications (`notifications/log`, `notifications/progress`)
  are currently treated as invalid responses; a read loop that
  skips frames without an `id` until the correlated response
  arrives is the v0.4.11 follow-up.

### 🚨 Fix (cache token accounting — C8 / P4)

- **OpenAI streaming requests** now include
  `stream_options: { include_usage: true }`. Without this the SSE
  default omits the usage block entirely. The chunk parser now
  reads `prompt_tokens_details.cached_tokens` and routes it to
  `cache_read_input_tokens` so REPL prompt-cache reporting works
  for gpt-5.5 / gpt-5.4 / -mini.
- **Anthropic streaming** stashes `MessageStart.message.usage`
  (carries `input_tokens` + `cache_read_input_tokens` +
  `cache_creation_input_tokens`) and merges it with
  `MessageDelta.usage.output_tokens` at end-of-stream. Previously
  only the delta was read, so the input/cache halves were silently
  dropped.
- `Usage` struct fields are now `#[serde(default)]` so Anthropic's
  partial usage payloads (e.g. delta carrying only output) parse
  cleanly without losing the surrounding event.

### ✨ Feature (multi-provider pricing registry — C9)

`pricing_for_model()` extended from "Sonnet + Opus default" to a
full registry:

- **OpenAI**: gpt-5.5, gpt-5.4, gpt-5.4-mini, gpt-5.4-nano,
  gpt-4o, gpt-4o-mini, o1, o3, o4 — cache_read = input × 0.1
  per the actual OpenAI prefix-cache discount (previously the
  generic fallback used 50%, overstating savings 5×).
- **Gemini**: 2.5-pro, 2.5-flash, 2.0-flash.
- **DeepSeek**: V3 / V4 (cache_read 0.07) and R1 / reasoner
  (cache_read 0.14), with explicit cache-hit vs cache-miss tiers
  per DeepSeek's published rates.
- **OSS / regional**: GLM, MiniMax, Kimi / Moonshot, MiMo, Qwen,
  Doubao.
- `has_word()` boundary matcher treats `-_/:` as word boundaries
  so `openai/o3-mini`, `provider/gpt-5.5-turbo`, and
  `anthropic-compat/claude-sonnet-4.5` route to the right tier.
- Helpers `openai_pricing(input, output)` and `generic_pricing()`
  factor out the common cache-read tier maths.

### 🧹 Cleanup

- **Nine dead-code warnings cleared** across the workspace:
  `aris setup` removed `run_setup()` + `configure_codex_mcp()`
  (these advertised "install skills, configure MCP" but only
  routed to `config::run_interactive_setup`); deleted
  `has_executor_key()`, `buf_display_width()`,
  `chat_completions_url()`; renamed `error` → `_error` in
  `runtime::config` legacy branch.
- **`aris setup` user-facing strings** synced with actual
  behaviour: help text now says "Configure API keys / model /
  language (interactive)" and doctor's MCP-not-configured branch
  points users at `~/.claude.json` direct edit or
  `claude mcp add`.
- `cargo fmt` over the seven v0.4.10-touched files (other
  baseline drift left alone so this release stays scoped).

### 🧪 Tests

- `cargo test -p runtime --lib mcp_stdio --test-threads=1`: 16
  passing (13 pre-existing + 3 M3 regressions).
- Pre-existing macOS-only `api` crate `PoisonError` test residuals
  are unchanged (Linux CI clean).

### 📐 Cross-model review

Codex MCP (gpt-5.5 xhigh) reviewed every step plus a final
`v0.4.9..HEAD` cross-cutting audit. Verdict: READY TO SHIP.
Four P1 follow-ups (Anthropic retry coverage, o-series
reasoning-effort detection, `stream_options` proxy fallback,
per-server MCP timeout) and one P2 (pricing substring matchers)
are captured in `idea-stage/v0.4.10/v0.4.11_followups.md`.

## v0.4.9 (2026-05-17)
- Release: [`v0.4.9`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.9) · published 2026-07-06

The "v0.4.8 second half" release — closes the three Codex v0.4.7
cross-cutting audit residuals (L1 TLS double-stack, L3 reasoning
cache misalignment, L4 reasoning replay unbounded + no provider
gate), syncs two missing main-branch skills with `scripts/`
helpers, promotes `research_wiki.py` to the shared `tools/`
namespace, finishes the SKILL.md fallback-chain migration started
in v0.4.8, and lays down the regression test surface that v0.4.8
had deferred.

### 🚨 Fix (Codex T16 audit residuals)

- **L1: TLS double-stack** — `crates/tools/Cargo.toml` switches reqwest
  features from `rustls-tls` to `native-tls`. Now all three reqwest
  consumers (`api`, `aris-cli`, `tools`) use platform TLS uniformly.
  Previously v0.4.7 #225 only switched `api` + `aris-cli`, leaving
  the `LlmReview` reviewer path on the rustls fingerprint and
  DashScope-class endpoints still 405-able via reviewer. `cargo
  tree -i hyper-rustls` now returns "did not match any packages".
  `.github/workflows/release.yml` gains a Linux-only step that
  installs `libssl-dev` + `pkg-config` for openssl-sys's
  compile-time headers.

- **L3: reasoning_cache compaction misalignment** — `ApiClient` trait
  gains `on_session_compacted(removed_count)` default-no-op.
  `maybe_auto_compact()` in `crates/runtime/src/conversation.rs`
  notifies the client after replacing the session.
  `OpenAIRuntimeClient` clears its message-index-keyed
  `kimi_reasoning_cache` on compaction so re-injected reasoning
  aims at the right turn after the index shift.

- **L4: reasoning replay no cap + no gate** — Two changes:
  (a) split predicate `supports_reasoning_content_replay` as a
  superset of `supports_reasoning_effort` (adds Kimi / Moonshot /
  Xiaomi MiMo / DeepSeek-R1 — providers that emit reasoning_content
  but don't accept reasoning_effort as a request field, which is
  the reason this cache exists). (b) Per-turn cap
  `MAX_REASONING_CHARS_PER_TURN = 32_000` (UTF-8-safe char-boundary
  truncate) + total cap `MAX_REASONING_CACHE_TOTAL_CHARS = 128_000`
  with oldest-eviction. Drops vestigial `supports_reasoning: bool`
  parameter from `convert_messages_openai`.

### 🆕 Skill helper subsystem completion

- **Bundle 2 new skills with `scripts/` subdir**: `/figure-spec`
  (`scripts/figure_renderer.py`, 29.9KB) and `/paper-illustration-image2`
  (`scripts/paper_illustration_image2.py`, 8.7KB). Both follow
  main-branch ARIS's Phase 3 Arch C ("single-owner helpers in
  `skills/<owner>/scripts/`"). Their SKILL.md resolvers gain a new
  **Layer 0b**: `$ARIS_CACHE_DIR/skills/<name>/scripts/<helper>.py`,
  the primary path under the aris-code single-binary distribution.
  Bundle inventory: 64 skills + 36 helpers (was 62 + 34 in v0.4.8).

- **Promote `research_wiki.py` to shared `tools/`** — used by 9+
  skills (idea-creator, research-lit, result-to-claim, future
  `/research-wiki` redesign). Moved from `skills/research-wiki/`
  to `tools/research_wiki.py` so the policy table in
  `shared-references/integration-contract.md` correctly classifies
  it as "shared cross-skill helper" per the Repo A contract.
  14 callsites across 3 SKILL.md updated to
  `python3 "${ARIS_CACHE_DIR:-.}/tools/research_wiki.py"`.

- **5 more SKILL.md migrated to 4-layer fallback chain**:
  `/exa-search` (Policy A — gate), `/semantic-scholar` (Policy D1 —
  primary cascade to inline-urllib fallback), `/arxiv` (Policy D1 —
  expanded inline-Python candidate list with `$ARIS_CACHE_DIR`),
  `/idea-creator` (5 callsites). `/research-lit` + `/deepxiv`
  migrated in v0.4.8.

### 🧪 Tests (closes the v0.4.8 deferred T9-T12 work)

- **`cache::tests::bundle_inventory_skill_md_refs_resolve_to_bundled_resources`**
  (cargo test, every CI invocation). Scans every `BUNDLED_SKILLS`
  prompt for `$ARIS_CACHE_DIR/<key>` and bare `python3
  tools/<helper>.{py,sh}` references; asserts every captured key
  exists in `BUNDLED_RESOURCES`. Closes the H6 regression class.

- **`idea-stage/v0.4.9/skill_helper_smoke.sh`** — release-binary
  smoke test in isolated `$HOME`/`$cwd`: validates cache layout, 9
  shared helpers present, each Python helper passes `python3 -m
  py_compile`, shell helpers pass `sh -n`, and **cwd has zero
  pollution** (H6 regression guard: v0.4.7 wrote helpers to
  `cwd/<skill_name>/`).

### Provenance

- 8 commits, all individually reviewed by Codex 5.5 xhigh. Final
  audit (T30) caught one **Hold** blocker — the new figure-spec /
  image2 skills used Repo A's `$CLAUDE_SKILL_DIR` resolver which
  doesn't exist under the aris-code bundle. Fixed by adding Layer 0b.
  Final ship verdict: **B / ship** (not A because provider routing
  split + Responses API support are v0.5.0 work; not a v0.4.9
  blocker).

## v0.4.8 (2026-05-17)
- Release: [`v0.4.8`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.8) · published 2026-07-02

The skill-helper subsystem rewrite. v0.4.7 was the last release where bundled helper scripts (`tools/*.py`, `templates/*.tex`) extracted into the user's current working directory and where SKILL.md files hardcoded `python3 tools/foo.py` paths that frequently silent-exit-2'd because `tools/` didn't exist there. v0.4.8 materialises the bundle into a versioned global cache (`~/.config/aris/cache/<version>/`), surfaces the materialisation report to the model on every Skill invocation, and ships a four-layer fallback chain documented in a new integration contract. Plus two community-reported bug fixes that landed on the way through.

### 🚨 Fix

- **gpt-5.5 / o3 / o4 + tools 400 on OpenAI** ([executor 400 bug](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues)) — Switching the executor to gpt-5.5 (or o3/o4) on `api.openai.com` caused immediate `OpenAI API error 400: Function tools with reasoning_effort are not supported for gpt-5.5 in /v1/chat/completions. Please use /v1/responses instead`. The intersection of `tools` + `reasoning_effort` + reasoning-model on the chat-completions endpoint is server-rejected. v0.4.5 added `reasoning_effort='xhigh'` for executor without realising the executor always sends `tools` (agent loop), and the bug shipped silent for reviewer because the LlmReview path doesn't send tools. v0.4.8 strips `reasoning_effort` on the gated path (gpt-5.5/5.6/o3*/o4* + tools + api.openai.com), with a one-shot stderr warning explaining the gate. Override via `ARIS_FORCE_REASONING_WITH_TOOLS=1` for compatible third-party proxies. Proper fix (OpenAI Responses API support) tracked for v0.4.9.

- **Custom reviewer reset to gpt-5.5 every restart** (Windows-reported community bug) — `/setup` Custom reviewer (menu option 9) didn't persist `reviewer_model` because the model-selection branch in `config.rs` checked `reviewer_choice == "8"` (which is "Skip"), not `"9"`. Custom fell through to the else branch and set `reviewer_model = Some("")`, which round-tripped through config.json and reset the reviewer on every launch. Three layered fixes: (1) `config.rs:577` corrected to `"9"`, (2) `LlmReview` custom branch refuses to fall back to gpt-5.5 when the user has a Custom provider but model is empty — returns a clear error pointing to `/setup`, (3) `/reviewer` menu now shows "Custom reviewer configured" with current endpoint and model instead of the misleading "No reviewer API key found" error when items list is empty.

### 🆕 New — skill-helper subsystem rewrite

- **Global versioned cache** at `~/.config/aris/cache/<CARGO_PKG_VERSION>/` (Windows: `%USERPROFILE%\.config\aris\cache\<version>\`) — bundled helpers extract here at startup, not into cwd. `runtime::ExtractionReport` captures `extracted` / `failed` / `paths_tried` / `hard_error`; stored once in a `OnceLock` and accessible via `runtime::extraction_report()`. Atomic-replace via tmp-then-rename (Unix atomic, Windows first-writer-wins with content equality check — same bundle bytes = success). Falls back to `std::env::temp_dir()/aris-cache-<version>/` if home cache unavailable. Sets `$ARIS_CACHE_DIR` to the actually-used directory (or unsets it if both home and temp failed), forward-slash normalised for cross-platform shell compatibility.

- **`SkillOutput.helperReport` field** — every Skill tool invocation now returns per-skill scoped extraction report (cache dir, available helpers with absolute paths, failed helpers with error messages, `cacheUsable` flag). Runtime injects a resolver-chain preamble in front of the SKILL.md prompt text so the model sees the four-layer fallback explicitly: active skill dir → `~/.config/aris/<bundle-key>` → `$ARIS_CACHE_DIR/<bundle-key>` → project workspace. Forward-slash normalised paths on Windows for shell compatibility.

- **`/skills export` now copies bundled helpers** along with SKILL.md. Previously only the SKILL.md was exported; the filesystem skill then took precedence over the bundled one but lost its helpers (templates/, scripts/, etc.) — a silent regression. Now iterates `BUNDLED_RESOURCES` filtered by `skills/<canonical_name>/` prefix, preserves subdirectory structure, skips files that already exist (user edits survive re-export). Case-insensitive `find_skill_content` matching is now resolved to the canonical bundled name BEFORE building the export prefix, so `/skills export Research-Wiki` correctly lands at `~/.config/aris/skills/research-wiki/` with all helpers.

- **8 shared cross-skill helpers bundled** into `assets/tools/`: `arxiv_fetch.py`, `deepxiv_fetch.py`, `exa_search.py`, `semantic_scholar_fetch.py`, `openalex_fetch.py`, `save_trace.sh`, `verify_papers.py`, `verify_paper_audits.sh`. Synced from main-branch ARIS. `BUNDLED_RESOURCES` count now 34 (17 shared-references + 9 skill-local + 8 shared tools).

- **`shared-references/integration-contract.md`** — new canonical document for SKILL authors. Defines the 4-layer resolver chain and 6 failure policies (A gate / B side-effect / C forensic / D1 cascade / D2 multi-source / E diagnostic) for binding helper invocations to the cost of their silent failure. Adapted from main-branch ARIS contract but rewritten for aris-code's bundled-binary distribution. Skills authored after v0.4.8 should declare the policy of every helper invocation alongside the resolver block.

- **`/research-lit` and `/deepxiv` migrated** to the canonical fallback chain as proof-of-concept (Policy D2 for /research-lit's three fetchers, D1 primary cascade for /deepxiv). The runtime resolver preamble covers other SKILL.md files in the meantime; full SKILL.md sweep (5+ remaining) tracked for v0.4.9.

### 🛠 Build / internals

- **build.rs recursive walk** — replaces flat `fs::read_dir` with `walkdir` traversal under `assets/tools/` and `assets/skills/<name>/`, preserving subdirectories. Strict namespace migration to three prefixes: `tools/<rel>`, `skills/<name>/<rel>`, `shared-references/<rel>`. Symlinks rejected at every level (top-level `assets/`, SKILL.md, recursive entries). WalkDir errors panic instead of silently filtering. Allow-listed extensions: `md`, `py`, `sh`, `tex`, `cls`, `bst`, `toml`, `yaml`, `yml`, `json`. 512KB per-file cap (allow-listed files exceeding cap panic at build time; never silently skipped). Sanitised OUT_DIR filenames include hash prefix to defeat key collisions.

- **`skills-codex*` review-snapshot mirrors excluded** from BUNDLED_RESOURCES — `skills-codex/`, `skills-codex-claude-review/`, `skills-codex-gemini-review/` were accidentally getting README.md emitted into the bundle. They're review-format mirrors of the same skills, not user-facing — removing the noise saves ~thousands of would-be-entries if recursion were enabled. Users wanting them can clone the repo and copy under `~/.config/aris/skills/`.

- **`paper-write/templates/`** (8 LaTeX files including 275KB IEEEtran.cls) now bundled correctly. The flat scanner in v0.4.7 silently dropped them; v0.4.8's recursive walker picks them up under `skills/paper-write/templates/` key prefix.

### 🧹 Cleanup

- **`bundled_resource()` vestigial getter** in `runtime/lib.rs` deleted. Zero workspace references (consumers iterate `BUNDLED_RESOURCES` directly). 9 lines down.

- **`extract_bundled_helpers()` cwd-based extractor** in `tools/src/lib.rs` deleted. Startup eager extract via `runtime::extract_bundle` replaces it cleanly; cwd pollution gone.

### Credits

- Two community bug reports: gpt-5.5+tools 400 (executor) and Custom-reviewer-resets-to-gpt-5.5 (Windows). Thank you for the reproduction steps.

## v0.4.7 (2026-05-16)
- Release: [`v0.4.7`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.7) · published 2026-07-01

A community-driven release. [@GetIT-Sunday](https://github.com/GetIT-Sunday) followed through on the v0.4.5 commitment to land DashScope Coding Plan support and added a nice reasoning-content generalization on top of v0.4.5's `reasoning_effort='xhigh'` work. Bundled with a sweep of pre-rename dead code and a legacy branding cleanup.

### Fix

- **DashScope Coding Plan returning 405 ([#159](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/159))** — Switched reqwest's TLS backend from `rustls-tls` to `native-tls` for the `api` and `aris-cli` crates, plus added a DashScope Coding Plan endpoint hint in `/setup`. `native-tls` uses platform TLS (SecureTransport on macOS, OpenSSL on Linux, SChannel on Windows), which DashScope's Coding Plan endpoint accepts where rustls did not. Credit [@GetIT-Sunday](https://github.com/GetIT-Sunday) ([#225](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/225)).
- **Hardcoded `user_agent("aris/0.4.5")` follow-up** — Now derived from `CARGO_PKG_VERSION` at build time so it tracks the binary version automatically.

### New

- **`reasoning_content` replay for all reasoning-capable providers**, not just Kimi — Previously the assistant-message replay cache that preserves multi-turn reasoning traces was gated behind an `is_kimi` check. Generalized so OpenAI o1/o3/o4-family, DeepSeek-R1, and any future reasoning model that returns `reasoning_content` keeps its chain-of-thought visible across turns. Pairs with v0.4.5's `reasoning_effort='xhigh'` (request-side) — together they make multi-turn reasoning conversations actually coherent. Credit [@GetIT-Sunday](https://github.com/GetIT-Sunday) ([#226](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/226)).

### Cleanup / removed

- **Dead-code removal**: `crates/runtime/src/sse.rs` (128-line generic SSE parser never wired in — `runtime/lib.rs` had no `mod sse`), `crates/aris-cli/src/app.rs` + `crates/aris-cli/src/args.rs` (398 + 108 lines of `rusty-claude-cli` prototype code with no references). Each verified by Codex audit before deletion (zero workspace references).
- **Dropped unused `rustyline = "15"` dependency** from `aris-cli/Cargo.toml`. The interactive editor in `input.rs` has used `crossterm` for several versions; the rustyline crate was scaffolding never consumed.
- **User-facing "Claw Code" → "ARIS-Code" rebranding** in three strings the user actually sees: the `.gitignore` section title written by `aris init`, the `CLAUDE.md` template body line, and the `Config` tool description (LLM-visible). Deliberately did **not** rename `CLAWD_*` env vars, the `claw-code-guide` subagent type string, or the `compat-harness` upstream vendor paths — those are API surface and need a separate v0.5.0 transition with `ARIS_*` aliases.

### Docs

- `compat-harness` crate header doc clarifying it is a static manifest extractor (driven by `aris dump-manifests`), not a runtime regression harness.

### Credits

- [@GetIT-Sunday](https://github.com/GetIT-Sunday) — native-tls for DashScope Coding Plan ([#225](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/225)) + reasoning_content for all providers ([#226](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/226)) — second contribution after the v0.4.5 Xiaomi/Qwen/Doubao cherry-pick

## v0.4.6 (2026-05-14)
- Release: [`v0.4.6`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.6) · published 2026-07-01

A small but high-impact follow-up to v0.4.5. Two critical fixes that were
shipping silently broken for multiple releases, plus a third community-driven
feature ([@Anduin9527](https://github.com/Anduin9527)'s reworked PR #221/#222
landing as a custom OpenAI-compatible provider).

### Fix

- **🚨 `PermissionMode::Prompt` was silently granting every tool** — The
  `PermissionMode` enum derived `Ord` with `Prompt` placed *above*
  `DangerFullAccess` (positions 4 vs 3), so the short-circuit
  `current_mode >= required_mode` inside `authorize()` was always true when
  the active mode was `Prompt`, and the prompter branch was unreachable.
  Users who explicitly chose "ask me before every tool" were getting silent
  approval for every request — the exact opposite of the intent. Fix splits
  the `Allow` short-circuit from the Ord comparison and excludes `Prompt`
  from the latter, with two new regression tests pinning the corrected
  behavior. ([permissions.rs:97-108](crates/runtime/src/permissions.rs#L97))
- **🚨 System prompt hard-coded `current_date = "2026-03-31"`** — Every
  conversation (main + subagent) injected that frozen date into the
  Anthropic system prompt via `ProjectContext::current_date`, so the model
  literally believed today was 2026-03-31 forever. Real data from later
  dates was rejected as "future / prompt injection" — including a user's own
  arXiv paper submitted after the cutoff, which the model loudly flagged as
  fabricated. Added `runtime::today_iso()` (reusing the existing
  chrono-free `days_to_ymd` algorithm) and threaded it through all 5 prompt
  call-sites (`aris-cli/main.rs:529, 2707, 2856, 3232`,
  `tools/lib.rs` subagent date). The `aris --version` "Build date" still
  uses the old constant — that one is *supposed* to be frozen.

### New

- **Custom OpenAI-compatible provider** (`/setup` option **11**, reviewer
  option **9**) — Plug ARIS into any OpenAI-compatible endpoint that isn't
  in the built-in menu: OpenRouter, self-hosted LLM gateways, internal
  inference servers, small Chinese vendors, etc. Stores `provider="custom"`
  internally but maps to the same OpenAI-compat HTTP path as the built-in
  presets at runtime, so existing routing / `reasoning_effort` allow-list
  still applies. Reviewer "Custom" uses `ARIS_REVIEWER_AUTH_TOKEN` /
  `ARIS_REVIEWER_BASE_URL` so it doesn't collide with the executor's
  `OPENAI_API_KEY`. Banner now reports "Custom" rather than mislabeling it
  as "OpenAI". Credit [@Anduin9527](https://github.com/Anduin9527)
  ([#221](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/221)).
- **Dynamic `/models` discovery for custom providers** — When the user
  selects the Custom provider in `/setup` (or invokes `/model`), ARIS calls
  the provider's `GET /v1/models` endpoint to populate the interactive
  picker with the actual available model list. We added a 10s connect
  timeout + 20s total timeout so a bad URL / TLS stall / half-open
  connection can no longer hang the wizard, and we clear stale
  `executor_model` / `reviewer_model` on menu-switch so the manual-entry
  fallback prompt always fires when the fetch fails. The new
  `crates/aris-cli/src/openai_compat.rs` carries 3 `TcpListener`-based
  offline tests so CI never hits `api.openai.com`. Credit
  [@Anduin9527](https://github.com/Anduin9527)
  ([#222](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/222)).

### Credits

- [@Anduin9527](https://github.com/Anduin9527) — Custom OpenAI-compatible provider + dynamic `/models` discovery (PR [#121](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/121) reworked into [#221](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/221) + [#222](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/222), then cherry-picked with three small follow-up adjustments)

## v0.4.5 (2026-05-13)
- Release: [`v0.4.5`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.5) · [PR #36](https://github.com/zhuyingqin/Aris/pull/36) · published 2026-06-29

A reasoning-model + multi-provider release. The headline is **first-class support for thinking-content models** (DeepSeek V4 Pro, OpenAI o1/o3/o4 family, GPT-5.5 with `reasoning_effort='xhigh'`) — both the wire-format plumbing and the interactive setup were missing pieces. Bundled with that: 3 new Chinese provider presets (Xiaomi MiMo / Qwen 3.6 / Doubao), object-style hooks parser, default model bump to Claude Opus 4.7 + GPT-5.5, and a stack of REPL input fixes (multi-line wrap, bracketed paste, CJK wide-char layout).

### New

- **Thinking content blocks** — Full pipeline now handles models that return reasoning/thinking output. Adds `Thinking` variants to `OutputContentBlock` / `InputContentBlock` / `ContentBlockDelta` / session `ContentBlock` / runtime `AssistantEvent`, threads them through stream decoding, session persistence, and `convert_messages` so they're handed back to the API on follow-up turns. **Fixes [#161](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/161)** (unknown variant `thinking` deserialization) and the consequent 400 Bad Request when reasoning models expect their thinking to be echoed back. Credit [@GO-player-hhy](https://github.com/GO-player-hhy) ([#186](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/186)).
- **`reasoning_effort='xhigh'`** is now actually sent on requests for reasoning-capable models (`gpt-5.5`, `gpt-5.6`, `o1*`, `o3*`, `o4*`, `*-reasoner`, `*-thinking`). Both the executor (`openai_executor.rs`) and the reviewer (`LlmReview` in `tools/lib.rs`) attach the field. Before this, the banner advertised "Claude x GPT-5.5 xhigh" but the field was never on the wire, so OpenAI servers defaulted to `medium` effort. Override the tier with `ARIS_REASONING_EFFORT={none|minimal|low|medium|high|xhigh}`.
- **DeepSeek V4 Pro in `/setup`** — Executor option 7 + reviewer option 7, via `anthropic-compat` provider against `https://api.deepseek.com/anthropic` with default model `deepseek-v4-pro`. The anthropic-compat path is chosen over openai-compat specifically because it preserves DeepSeek's thinking content blocks. Credit [@GO-player-hhy](https://github.com/GO-player-hhy) ([#186](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/186)).
- **Xiaomi MiMo / Qwen 3.6 / Doubao** in `/setup` wizard as options 8/9/10 and in `/model` interactive picker. Endpoints: `xiaomimimo.com/v1`, `dashscope.aliyuncs.com/compatible-mode/v1`, `ark.cn-beijing.volces.com/api/v3`. Default models: `mimo-v2.5-pro`, `qwen3.6-plus` (1M context), `doubao-pro-4k` (Ark API format). Partial cherry-pick of [@GetIT-Sunday](https://github.com/GetIT-Sunday)'s [#216](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/216); the openai-compat DeepSeek alternative and native-tls swap from that PR are deferred to v0.4.6.
- **Claude Code object-style hooks** parser — `settings.json` / `.claude.json` can now use the richer hook syntax `{ "matcher": ".*", "hooks": [ { "type": "command", "command": "..." } ] }` in addition to the legacy string-array form. Object-style hooks are flattened to commands internally so the rest of `HookRunner` is unchanged. Credit [@Jxy-yxJ](https://github.com/Jxy-yxJ) ([#171](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/171)).
- **Default model bump** — `DEFAULT_MODEL`, `/setup` wizard defaults, `/model` and `/reviewer` interactive picker top entries all upgraded to `claude-opus-4-7` (Anthropic) and `gpt-5.5` with the new `xhigh reasoning` label (OpenAI). Previous flagships (`gpt-5.4`, `gpt-5.4-mini`, `-nano`) remain as fallback options in the menu.
- **CI workflow** — `.github/workflows/ci.yml` runs `cargo build --workspace --all-targets` + `cargo test --workspace -- --test-threads=1` on Ubuntu and `cargo build --workspace --all-targets` on macOS for every push/PR to `aris-code` or `main`. Serialized test runner avoids a pre-existing ubuntu cwd race in tools integration tests. clippy/fmt/macos-test will tighten in follow-up PRs.

### Fix

- **Multi-tool result grouping** — When a single assistant turn issued multiple parallel tool calls, each `ToolResult` used to be emitted as its own `ConversationMessage`, which the next API call would then reject with `tool_use_ids_without_tool_result`. All tool results from one turn are now grouped into a single message (role `MessageRole::Tool`, mapped to Anthropic's `user` role at the adapter boundary via `convert_messages`). Credit [@GO-player-hhy](https://github.com/GO-player-hhy) ([#186](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/186)).
- **REPL input duplicated forever when buffer wrapped multiple rows** — Pasting a long API key (e.g. `sk-ant-api03-...` over the terminal width) used to make every subsequent keystroke re-print the entire buffer below the previous render. Root cause: `redraw()` ran `MoveToColumn(0)` + `Clear(FromCursorDown)` from the *last* physical row of the wrapped block, so the prior wrap rows survived and the new block stacked underneath. Now a per-read `RenderState` tracks the previously drawn cursor row and `redraw` jumps back to the top of the input area before clearing.
- **Cmd+V multi-line paste fired one prompt per line** — Without bracketed paste mode, the pasted byte stream was delivered to the raw-mode editor character-by-character, and every `\n` parsed as `KeyCode::Enter` triggered submit. A 5-line paste became 5 separate prompts to Claude. Now `EnableBracketedPaste` is queued after `enable_raw_mode()` (with graceful fallback for terminals that report Unsupported), and `Event::Paste(String)` inserts the whole block at the cursor as a single edit. Newlines / tabs / control chars inside the paste are flattened to spaces (single-line editor; multi-line buffer is a v0.5.x feature).
- **CJK wide chars at the right edge collapsed the cursor** — Typing Chinese at the end of an already-wrapped buffer would make the previously-typed character visually disappear (data was preserved, but redraw clobbered the cell). Root cause: cursor row was derived from `display_width / terminal_width`, which puts the cursor in the middle of a wide-cell at exactly the wrap boundary. `RenderState` now stores `cursor_row` directly and `layout_position()` simulates actual terminal cell layout (pre-wrap before drawing a wide char if it would partially overflow; pending-wrap when a narrow char exactly fills the last column).
- **`settings.json` object-style hooks made the entire feature_config fall back to default** — When the hooks parser saw a non-string-array hook value it returned a load error, and the CLI's load-error path silently swapped in `RuntimeFeatureConfig::default()`, which wiped user-configured MCP servers / OAuth / sandbox / permissionMode too. Object-style hooks are now parsed natively. Credit [@Jxy-yxJ](https://github.com/Jxy-yxJ) ([#171](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/171)).
- **DeepSeek user identifying as "developed by Anthropic"** — The ARIS identity line in the system prompt hard-coded `developed by Anthropic`. `friendly_name` map now covers `deepseek-v4-pro`, `mimo-*`, `qwen3.6-*`, `doubao-*-4k`, and the vendor is derived from a prefix-map (`mimo-→Xiaomi`, `deepseek-→DeepSeek`, `qwen-`/`qwen3.→Alibaba`, `doubao-→ByteDance`, `gpt-`/`o1`/`o3`/`o4→OpenAI`, `gemini-→Google`, `GLM→Zhipu`, `MiniMax→MiniMax`, `kimi-`/`moonshot-→Moonshot`).

### Improved

- **Banner provider label** recognizes Xiaomi / Doubao base URLs and shows the correct family name on startup.
- **Compaction summary** continuation uses `MessageRole::Tool` for tool results (mapped through `convert_messages`), restoring the v0.4.2 fix for OpenAI-compat executors that drop System-role messages.

### Skipped / planned for v0.4.6 (intentional)

- **DeepSeek openai-compat alternative path** (PR [#216](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/216) `a1fbea8`) — conflicts with the anthropic-compat path we landed in v0.4.5; v0.4.6 will decide whether to support both with a sub-option.
- **native-tls swap for DashScope Coding Plan 405** ([#159](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/159), PR [#216](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/216) `033f2cd`) — cross-cutting change (replaces rustls with native-tls for *all* HTTPS, affecting OAuth / MCP / OpenAI / Anthropic / OpenRouter), needs per-platform release-binary validation; will land in its own release.
- **Custom OpenAI-compatible provider rework** ([#121](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/121)) — author rework needed (split into 3 PRs + preserve v0.4.4 routing invariants); tracked.
- **Provider abstraction layer, MCP timeout/restart, bash sandbox hardening, Permission Ord bug, file_ops workspace boundary, dead code cleanup** (`app.rs` / `args.rs` / `run_setup` / `rustyline` dep) — slated for v0.4.6 architectural pass.

### Credits

- [@GO-player-hhy](https://github.com/GO-player-hhy) — Thinking blocks + multi-tool grouping + DeepSeek `/setup` ([#186](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/186))
- [@Jxy-yxJ](https://github.com/Jxy-yxJ) — Claude Code object-style hooks ([#171](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/171))
- [@GetIT-Sunday](https://github.com/GetIT-Sunday) — Xiaomi / Qwen 3.6 / Doubao provider presets (partial cherry-pick of [#216](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/216))

## v0.4.4 (2026-04-20)
- Release: [`v0.4.4`](https://github.com/zhuyingqin/Aris/releases/tag/v0.4.4) · published 2026-06-26

Setup UX + reviewer-routing fixes surfaced by issues [#158](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/158) and [#162](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/162) (Claude / ModelScope third-party proxies returning "暂不支持" / 403).

- **Fix**: **`/setup` no longer forces Anthropic custom-URL users into Bearer mode** — previously, picking "Anthropic" + entering a custom base URL auto-switched the provider to `anthropic-compat` (Bearer token), which made `x-api-key`-only proxies (ModelScope, Claude-Code-compatible proxies like `code.newcli.com/claude`) unreachable. Now those users stay on `provider=anthropic` and ARIS sends `x-api-key` — matching how vanilla Claude Code authenticates against the same proxies. Users who genuinely need Bearer mode and were already on `anthropic-compat` are preserved across re-runs of `/setup` (no silent downgrade).
- **Fix**: **Stale state leaking across provider switches in `/setup`** — switching the executor menu from Kimi → OpenAI (etc.) would keep the old provider's API key under the new env var, and the old base URL ("https://api.moonshot.cn/v1") would be shown as the new provider's "default". Same issue on the reviewer side (Kimi reviewer URL persisted after switching to OpenAI reviewer). Menu-option change now clears `executor_api_key` (and for reviewer also `reviewer_api_key` + `reviewer_base_url`). Detection compares the concrete menu choice, not just `executor_provider`, because OpenAI/Gemini/GLM/MiniMax/Kimi all serialize as `"openai"`.
- **Fix**: **Custom base URL silently wiped on `/setup` re-run** — previously, re-entering setup with the same menu option would overwrite `executor_base_url` with the provider's built-in default, nuking any custom URL the user had saved (e.g. an OpenRouter or newcli.com proxy). Base URL is now only overwritten when the user actually switches menu options.
- **Fix**: **LlmReview silently failed when executor guessed wrong `model`** — the tool's description only listed `OpenAI/Gemini/GLM/MiniMax` (no Kimi, no Anthropic), so a Kimi-executor would call LlmReview with `model="gpt-4o"`, route to the unset `OPENAI_API_KEY`, and fail. `resolve_reviewer_model()` now falls back to the user's configured reviewer model when (a) the requested model's API key is missing, or (b) the requested model routes to a different provider than the configured reviewer. Provider consistency is derived from `configured_model`, not `ARIS_REVIEWER_PROVIDER` — so `/reviewer <model>` works correctly even if it doesn't re-sync the provider env var. Tool description and schema hint updated to list all supported reviewer families and to tell the executor to prefer omitting `model`.
- **New**: **Provider-aware proxy URL hints in `/setup`** — before the "Proxy base URL" prompt, ARIS now prints examples of known-working third-party proxies for the chosen provider. For Anthropic: `https://code.newcli.com/claude`, `https://api-inference.modelscope.cn`. For OpenAI: `https://openrouter.ai/api/v1`, `https://api.deepseek.com/v1`, `https://dashscope.aliyuncs.com/compatible-mode/v1`. Pure UX — input-URL logic unchanged.
- **Improved**: Prompt text now says `"Enter to keep"` (truthful) instead of `"Enter for default"` (misleading — pressing Enter preserves the current value, not the provider's built-in default).
- **Improved**: `aris doctor` reviewer-API check now covers all six supported auth env vars (`OPENAI_API_KEY`, `GEMINI_API_KEY`, `GLM_API_KEY`, `MINIMAX_API_KEY`, `KIMI_API_KEY`, `ARIS_REVIEWER_AUTH_TOKEN`, `ANTHROPIC_AUTH_TOKEN`). `/reviewer` slash-command summary updated similarly.

**Known limitations (planned for v0.4.5 / v0.5.0):**
- Reviewer-side Claude proxy is still Bearer-only (`tools/src/lib.rs` anthropic-compat branch). Fix coming with a provider-aware auth-mode option for the reviewer path.
- DashScope Anthropic-format (Coding Plan) needs a tier-specific request header we don't emit yet — issue [#159](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/issues/159). Intentionally omitted from the Anthropic URL hints until the header is implemented.

## v0.4.3 (2026-04-17)

- **Fix**: **Third-party Anthropic-compatible proxies (Bedrock, etc.) rejected beta headers** — providers that emulate the Anthropic Messages API do not recognize Anthropic-specific beta flags (`oauth-2025-04-20`, `claude-code-20250219`, `interleaved-thinking-2025-05-14`, `context-1m-2025-08-07`), causing `400 Bad Request: invalid beta flag`. Introduced `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS` env var (read via new `api::read_send_betas()`); when set, the Anthropic client omits the `anthropic-beta` header on OAuth requests. The flag is auto-enabled when a custom `executor_base_url` is configured for `anthropic` or `anthropic-compat` providers, and auto-cleared when switching back to the official API.
- **Fix**: **Custom `executor_base_url` ignored for `anthropic` provider** — previously only the `anthropic-compat` path propagated `executor_base_url` to `ANTHROPIC_BASE_URL`. A user who selected `provider=anthropic` with a proxy URL would silently hit `api.anthropic.com` and fail with `401 Unauthorized`. Now both `anthropic` and `anthropic-compat` propagate the URL.

Credit: [@screw-44](https://github.com/screw-44) ([#156](https://github.com/wanshuiyin/Auto-claude-code-research-in-sleep/pull/156)).

## v0.4.2 (2026-04-16)

- **Fix**: **Auto-compaction corrupted session after skill runs** — `assistant stream produced no content` after `[auto-compacted: removed N messages]` when the preservation window started mid-tool-chain or with a non-User message. Compaction now scans forward to the nearest User message as the boundary, avoiding dangling `tool_use`/`tool_result` pairs that caused the API to return an empty stream. Messages skipped during the forward scan are now correctly included in the summary instead of being silently dropped from both summary and tail. Symptom: after skills produced many tool calls, the next user prompt would fail; closing and reopening restored the ability to talk.
- **Fix**: **Compaction summary silently lost on OpenAI-compatible executors** — `openai_executor::convert_messages_openai` explicitly skips `MessageRole::System` messages inside the messages array, so the compaction continuation message (role=System) was erased before hitting the API. Changed continuation role from `System` to `User` so the summary survives for all executors. Added regression tests.
- **Fix**: **Custom executor base URL ignored when setup runs mid-launch** — if the saved `config.json` already had `executor_base_url` set to an old value, the startup `apply_to_env()` populated `EXECUTOR_BASE_URL` first; the post-setup `apply_to_env(force=false)` then skipped overwriting it because the env var was "already set." User would type `https://gmncode.cn` in setup but the CLI kept hitting `api.openai.com/v1`. Fixed by using `force_apply_to_env()` after the mid-launch setup wizard. Reviewer URL was unaffected because the reviewer API key setter always writes unconditionally.
- **Fix**: **Shell-provided `OPENAI_API_KEY` no longer erased on launch** — the mid-launch "no API key found" guard only checked `ANTHROPIC_API_KEY` / `EXECUTOR_API_KEY` / `ANTHROPIC_AUTH_TOKEN`, not `OPENAI_API_KEY`, even though `resolve_openai_executor_config` accepts the latter as a fallback. A user who set `EXECUTOR_PROVIDER=openai` + `OPENAI_API_KEY=...` in their shell would be wrongly routed through setup, and then `force_apply_to_env()` would clear their shell-provided key. Guard now also recognizes `OPENAI_API_KEY` when `EXECUTOR_PROVIDER=openai`, and saved Anthropic OAuth credentials count only when the selected executor is Anthropic (not OpenAI-compat).
- **Fix**: **Mid-launch setup no longer wipes shell reviewer keys** — when startup setup ran to populate an executor key, it previously called `force_apply_to_env()`, which also cleared reviewer env vars (`OPENAI_API_KEY`, `GEMINI_API_KEY`, etc.). Users with a shell-provided reviewer key who pressed Enter to keep the existing value lost reviewer access for the rest of the process. Added `force_apply_executor_env()`, which clears only executor-related env vars; the mid-launch path uses it. REPL `/setup` keeps the full clear since the user explicitly reconfigures everything there.
- **Fix**: Empty or whitespace-only `EXECUTOR_BASE_URL` env var now correctly falls back to the provider default and trims legitimate values to avoid malformed URLs.

## v0.4.1 (2026-04-15)

- **New**: **Robust reviewer/executor retries** — transient network errors, HTTP 429 rate limits, and 5xx server errors now auto-retry (up to 4 attempts, exponential backoff, honors `Retry-After`). Ctrl+C interrupts the backoff instantly.
- **Fix**: **Stale interrupt flag** — after a Ctrl+C mid-tool, subsequent tool calls no longer fail with "interrupted by user" forever. Every interrupt check now consumes the flag.
- **Fix**: **Broken connection pool on reviewer** — LlmReview builds a fresh HTTP client per attempt with `pool_max_idle_per_host=0`, avoiding reuse of dead TCP/TLS connections. Adds 15s connect timeout + 180s total timeout.
- **Improved**: Network error messages now include full `caused by:` chain (DNS / TLS / connection reset) so failures are diagnosable instead of opaque "error sending request".

## v0.4.0 (2026-04-15)

- **New**: **Plan mode** — `/plan <task>` enters read-only execution (Read/Grep/Glob/WebSearch only, no Edit/Write/Bash). `/plan execute` switches back to normal permissions. `/plan exit` cancels. Transactional state transitions: if runtime rebuild fails, previous state is preserved. Inspired by claw-code.
- **New**: **Cooperative Ctrl+C interrupt** — single Ctrl+C aborts the current in-flight operation and returns to REPL instead of killing the process. Works across Anthropic streaming, OpenAI-compatible streaming, conversation loops, and reviewer calls.
- **Fix**: **API errors no longer exit the REPL** — network failures, 4xx/5xx responses, and malformed responses are caught at the REPL boundary; user can retry or `/model` to switch.
- **New**: **Tool output folding** — WebSearch / WebFetch / LlmReview / Skill tool results get dedicated compact formats; default truncation tightened from 200 → 120 chars.
- **Sync**: 62 skills synced from main ARIS branch, plus 16 shared-references bundled as embedded resources. Auto-extracted to cwd on first skill invocation; `../shared-references/` paths rewritten to cwd-relative for bundled skills.
- **Fix**: **Windows `fs::rename`** — credentials save (oauth.rs) and Codex MCP config write now remove target before rename (Windows doesn't overwrite).
- **Fix**: **Stale reviewer env vars** — `force_apply_to_env` now clears `ARIS_REVIEWER_PROVIDER` / `ARIS_REVIEWER_AUTH_TOKEN` when switching reviewer config.

## v0.3.11 (2026-04-13)

- **New**: **Reviewer Anthropic-compatible mode** — LlmReview now supports Anthropic-compatible endpoints as reviewer (e.g., Claude via proxy). Set `ARIS_REVIEWER_PROVIDER=anthropic-compat` or select "Anthropic Proxy" in `/setup`.
- **New**: `/setup` adds option 6 "Anthropic Proxy" for reviewer, enabling Claude-as-reviewer via proxy services.

## v0.3.10 (2026-04-11)

- **Fix**: **Windows compatibility overhaul** — all path resolution now uses `USERPROFILE` fallback (previously only checked `HOME` which doesn't exist on Windows, causing crashes). Bash tool uses `cmd /C` on Windows. `fs::rename` handles existing target files.
- **Fix**: `/setup` "Skip reviewer" now properly clears `reviewer_model`. Force setup clears all reviewer env vars to prevent stale state.

## v0.3.9 (2026-04-11)

- **New**: **Proxy / custom base URL support** — `/setup` now asks for proxy base URL for ALL providers (Executor + Reviewer). Supports API proxy services (CCSwitch, CCVibe, etc.) and local models (LM Studio, Ollama). Leave blank for default — zero behavior change for existing users.
- **New**: Anthropic proxy mode — entering a custom URL for Anthropic automatically switches to Bearer token auth (compatible with Chinese API proxy services).
- **New**: `reviewer_base_url` field — LlmReview tool now respects custom reviewer proxy URL via `ARIS_REVIEWER_BASE_URL`.

## v0.3.8 (2026-04-09)

- **Fix**: `/setup` and `/model` now rebuild system prompt with new model identity. Previously the model would still identify as the old model (e.g., "I am Claude" after switching to GPT).

## v0.3.7 (2026-04-09)

- **Fix**: `/setup` provider switch now clears stale env vars. Switching from OpenAI to Anthropic no longer sends Claude model names to the OpenAI endpoint (404 error).
- **Fix**: OpenAI-compatible streaming tool calls no longer lose their name when a later delta sends an empty string. Fixes "assistant stream produced no content" for some providers.

## v0.3.6 (2026-04-08)

- **Fix**: Tab completion crash when skill descriptions contain CJK characters (Chinese/Japanese/Korean). The `clip()` function was slicing bytes instead of chars, causing a panic on multi-byte UTF-8 boundaries. Fixes #124.

## v0.3.5 (2026-04-08)

- **New**: **Research Wiki** — persistent research knowledge base with papers, ideas, experiments, claims, and typed relationship graph. Python helper with auto-fallback to direct LLM execution.
- **New**: **Bundled helper resources** — `build.rs` now embeds `.py`/`.sh` files alongside SKILL.md, auto-extracted on first invocation.
- **New**: Skills integration — `idea-creator`, `research-lit`, `result-to-claim` now auto-ingest to research-wiki when it exists (skip silently if not).

## v0.3.4 (2026-04-08)

- **New**: **Workflow M: Meta-Optimize** — ARIS can now optimize its own skills based on usage patterns. Passive event logging (`ARIS_META_LOGGING=metadata`), usage analysis, LlmReview-gated patch proposals, and safe `/meta-optimize apply N` with Rust-enforced path validation.
- **New**: **EventSink** — pluggable runtime event logging (tool calls, skill invocations, user prompts). Three levels: `off` (default), `metadata`, `content`.
- **New**: **Session atomic writes** — sessions now saved via temp file + rename to prevent data loss on crash. Files exceeding 256 KB are automatically rotated (3 archives).
- **New**: **Bash command pre-validation** — dangerous patterns (`rm -rf /`, `sudo rm`, `mkfs`, fork bombs) are blocked before execution.
- **New**: **Windows support (experimental)** — CI now builds `aris-code-windows-x64.zip` via GitHub Actions.
- **Fix**: Skill resolution now searches `~/.config/aris/skills/` (highest priority), fixing split-brain between `/skills export` and the Skill tool.
- **Security**: Symlink rejection added to skill loader (same as memories). Path traversal (`..`, `/`) blocked in skill names. Reviewer independence protocol bundled.
- **New**: **Research Wiki** — persistent research knowledge base (papers, ideas, experiments, claims + relationship graph). Python helper auto-extracted with fallback to direct LLM execution if Python unavailable.
- **New**: **Bundled helper resources** — `build.rs` now embeds `.py`/`.sh` files alongside SKILL.md. Skills can ship deterministic helper scripts.

## v0.3.3 (2026-04-04)

- **Fix**: Catch config loading errors in ALL code paths (system prompt + runtime config). Users with incompatible Claude Code hooks settings no longer crash — ARIS shows a warning and continues with defaults.

## v0.3.2 (2026-04-04)

- **Fix**: Gracefully handle incompatible Claude Code hooks configuration (PreToolUse object format). Now falls back to default config instead of crashing.
- **Fix**: Install instructions now include `chmod +x` to fix `permission denied` on first run.

## v0.3.1 (2026-04-04)

- **Fix**: StructuredOutput tool schema now compatible with OpenAI API (added missing `properties` field). Previously caused `400 Bad Request` when using OpenAI/Kimi as executor.

## v0.3.0 (2026-04-03)

- **Multi-file Memory Index**: Memories now stored as individual files in `~/.config/aris/memories/` with YAML frontmatter. System prompt gets a catalog (name + description), model loads specific memories on demand via read_file. Old `memory.md` auto-migrated.
- **Rich Task System (TodoWrite)**: Tasks now use the structured TodoWrite tool with JSON storage (`~/.config/aris/tasks.json`). Supports pending/in_progress/completed status. `/tasks` shows formatted task list.
- **Security hardening**: Symlink rejection in memory directory, prompt injection sanitization for memory fields.

## v0.2.2 (2026-04-03)

- **`/plan` command**: Create step-by-step research plans before executing. Model presents numbered steps and waits for confirmation.
- **`/tasks` command**: Persistent task tracking via `~/.config/aris/tasks.md`. Auto-managed by the model with `- [ ]` / `- [x]` checklist format. Use `/tasks` to view, `/tasks clear` to reset.

## v0.2.1 (2026-04-03)

- **Persistent Memory**: ARIS now remembers context across sessions via `~/.config/aris/memory.md`. Say "remember this" and it persists. No extra setup needed.
- **Kimi K2.5 thinking mode fix**: Multi-turn tool calls now work correctly with Kimi's reasoning mode (reasoning_content preserved and replayed).
- **CJK cursor fix**: Chinese/Japanese/Korean input cursor positioning now correct in the REPL.
- **Banner box frame**: Startup banner wrapped in a clean box frame (like Claude Code).

## v0.2.0 (2026-04-02)

- **Open source release** on `aris-code` branch.
- **CI/CD**: GitHub Actions auto-builds for macOS ARM64, macOS x64, Linux x64.
- **Kimi K2.5 support**: New executor/reviewer provider via Moonshot API.
- **MiniMax M2.7**: OpenAI-compat endpoint (`api.minimax.chat/v1`).
- **GLM-5**: Zhipu AI via OpenAI-compat endpoint.
- **Smart LlmReview routing**: Routes by model name (gemini/glm/minimax/kimi/openai), not by which API key exists.
- **Expanded setup**: 6 executor providers, 6 reviewer providers, auto-set best model per provider.
- **Language setting**: CN/EN preference in setup, injected into system prompt.

## v0.1.0 (2026-04-02)

- **Initial release** (macOS ARM64 only).
- **Multi-executor**: Anthropic Claude / OpenAI / Gemini / GLM / MiniMax.
- **Multi-reviewer**: LlmReview tool for adversarial cross-model review.
- **42 bundled research skills**: paper-write, research-review, auto-review-loop, etc.
- **Interactive setup**: `aris` first-run wizard, persistent config at `~/.config/aris/config.json`.
- **Runtime switching**: `/model`, `/reviewer`, `/permissions` interactive menus.
- **Customizable skills**: `/skills list|show|export`, three-tier priority (ARIS > Claude > bundled).
- **Pixel art banner**: Claude (blue) and GPT (green/sunglasses) characters.
- **Anti-hallucination**: System prompt includes exact model identity.
- **UI improvements**: `●` indicators, `❯` prompt, turn separators, compact tool display.
- Based on [claw-code](https://github.com/ultraworkers/claw-code) Rust version.
