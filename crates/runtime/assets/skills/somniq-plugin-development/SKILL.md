---
name: somniq-plugin-development
description: Use when the user asks to create, change, fix, review or explain a SomniQ plugin or plugin package, including a Chat sidebar panel or dashboard (tables, metrics, charts, forms and buttons the agent fills), a page with its own custom design or interaction (kanban, timeline, canvas, drag and drop), a reusable project skill shipped as a plugin, or wrapping a script or local service as an MCP tool the agent can call (做插件, 插件包, 侧栏面板, 把脚本包成工具, MCP 工具).
argument-hint: [what the plugin should do]
allowed-tools: PluginManager, PluginPanel, read_file, write_file, edit_file, glob_search, bash
---

# SomniQ plugins

A SomniQ plugin is a local package directory: `package.json` plus the files it
declares. It can contribute three things, alone or together:

| The user wants | Contribution | Template |
| --- | --- | --- |
| Something visible beside the chat: a checklist, notes, the agent's plan | `somniq.ui` panel in the Chat sidebar | `chat-panel` |
| A board of results the agent keeps current: tables, metrics, charts, lists, Markdown, progress, with buttons and forms that start work | `somniq.ui` panel, `schemaVersion` 2 | `data-panel` |
| Anything with its own look or interaction: a custom layout or visual style, a timeline, a canvas, a dashboard with charts, drag and drop, filtering, animation, as a page or a sidebar tab | `somniq.ui` panel with a `page`, `schemaVersion` 3 | `page-panel` |
| Tasks, a to-do list or a planner with real views (list, board, calendar, timeline) and a glance in the Chat's project summary | `somniq.ui` page + `chat.brief` glance sharing one store, `schemaVersion` 3 | `todo-workspace` |
| A small always-visible summary (progress, counts, the next few items) at the top of the Chat's project summary | `somniq.ui` panel in `chat.brief`, `schemaVersion` 3 | `todo-workspace` (its glance) |
| Instructions the agent should follow for a recurring task | Skills from a `dsh-skill-filesystem` row | `skill-pack` |
| A new action the agent can run: a script, a local service, a calculation | stdio MCP server from a `dsh-mcp-client` row | `mcp-stdio-python` |
| A local tool's own web UI (a dashboard on `localhost`), with the service started and stopped from SomniQ | `somniq.ui` panel with `web` and `service` (its start / stop tools from the package's MCP server), `schemaVersion` 3; no page | `mcp-stdio-python` for the tools |

What a package cannot do: run its own HTML, CSS or JavaScript anywhere except
a panel's `page` (below), add UI anywhere except the Chat sidebar, the Chat's
project summary and a page in the navigation rail, bring its own icon image
file (an `iconPath` outline is the exception, below), or connect to an HTTP
MCP server. If the request needs one of these, say so and offer the closest
supported version.

## Panels: the package draws, you fill

A panel is declared, never programmed. `ui.json` names the widgets; SomniQ
draws them; the content of the data widgets comes from you, through the
`PluginPanel` tool, as ordinary data.

- **Where it appears.** `"slot": "chat.sidebar"` is a tab beside the
  conversation. `"slot": "nav.page"` gives the panel an icon in the app's
  navigation rail and a full page laid out in columns, the right choice when
  the user asks for "an app", "a page" or "a dashboard" of its own. A page
  must set `"scope": "project"`, may set `"icon"` to one of the names
  `inspect` lists (the package cannot ship an image), and cannot hold an
  `agent-plan` widget. Its buttons and forms take the user back to Chat with
  the prompt in the composer. The rail shows a project's first three pages
  and lists the rest under More, so prefer one page with several widgets to
  several pages. To turn the `data-panel` template into a page, change its
  `slot` and add an `icon`. Any panel may name an `icon`; when none of the
  listed names fits, set `"iconPath"` instead (never both): one SVG path's
  data on a 16 x 16 grid, which the host strokes in the theme colour. Only
  path commands and numbers are accepted; draw an outline, not a filled shape.
- **A glance in the project summary.** `"slot": "chat.brief"`
  (`schemaVersion` 3) puts a small card at the top of the project summary
  beside the chat, about 280-340 px wide, for what the user wants to see at
  all times: progress, counts, the next two to four items, a quick-add field.
  It must set `"scope": "project"` and takes only small widgets (`text`,
  `metrics`, `progress`, `list`, `markdown`, `button`, `todo-list`, `json`),
  or a `page`. The user can fold it. Keep it short: it shares the summary with
  the project's goal and status.
- **Scope.** `"scope": "session"` (default) keeps one copy per conversation;
  `"scope": "project"` keeps one board every conversation of the project
  shares, which is what a results board or experiment tracker wants.
- **Widgets you fill** (`table`, `metrics`, `list`, `markdown`, `progress`,
  `chart`; also `todo-list` and `notes`, which the user edits too): call
  `PluginPanel` `{"action": "list"}` for each widget's exact `value` shape,
  then `{"action": "write", "plugin", "panel", "widget", "value"}`. A write
  replaces that widget's whole value; `read` first to change part of it. Values
  outside the shape are refused, and nothing in them is executed: Markdown is
  rendered as Markdown, list entries open a project file (`path`) or an http(s)
  link (`url`).
- **Widgets that act** (`button`, `form`): each has one action. `prompt` puts
  its `text` in the user's composer, with a form's `{{field-key}}` values
  filled in (a checkbox becomes yes/no); `"send": true` also sends it when the
  composer was empty. Like titles, `text` may be one string or
  `{ "en", "cn", "es" }`; write it per language so the message the user sends
  is in their language. `open-file` opens a project-relative file beside the
  chat. `tool` runs MCP tools of the package that the panel lists in `tools`,
  directly (see `inspect`). For work that needs judgment, write the prompt
  that asks you to do it, e.g. "Re-read results/ and update the Experiment
  board panel".
- A panel is empty until someone fills it. After the user enables a new data
  panel, fill it in the verification turn with real content from the project,
  or tell the user it will fill when they press its button. Never invent
  numbers to make a board look complete.
- Writing panel data needs no approval card and works in unattended runs, so
  a scheduled task can keep a project board current. Declaring or changing
  the panel itself is a package change and follows the workflow below.

## Pages that draw themselves

A panel may have a `page`: an `.html` file of the package that draws the
whole panel. What it looks like and how it works is yours to decide: layout,
style, libraries, interaction. Start from the `page-panel` template for the
wiring; it is not a design to copy.

A page is a screen the user works with, not a console for you. Design it as
a whole for what they do there, with the data it will really hold: tool
output and logs are long and unformatted, so show what matters and keep the
rest a click away instead of dumping it into a small scrolling box. Leave out
what the host already draws (`hostDraws`) and anything that only explains
the host. A page beside a `web` site is for what the site lacks; starting,
stopping and reporting on the site's service is the host's job (`service`).

- **Where it is.** The page runs in a frame inside SomniQ. `await
  somniq.ready()` includes `context`: `panel` (its declaration), `region`
  (`kind`: `page` for a full page, `split` beside the site of a panel with
  `web`, `sidebar` or `brief`; `width` and `height` in CSS pixels;
  `resizable`) and `hostDraws` (what the host already shows around the page,
  such as its title, icon, plugin name and, beside a site, the site's address
  and buttons). `somniq.onContext(fn)` follows size changes. A `split` or
  `brief` region is as tall as the page asks with `somniq.resize(px)`; the
  others fill the space they have.
- **The network and files.** The page can use the network like any web
  page: scripts, styles and fonts from a CDN, `fetch`, WebSocket, embedded
  frames, links. Plain `http`/`ws` reach only localhost and 127.0.0.1.
  `localStorage` (kept for this panel, up to 1 MiB) and `sessionStorage`
  work. It may also link other files of the package by relative path; they
  are inlined before it loads (`.mjs` modules import each other as
  `pkg:<package-relative path>`; script reads files with `somniq.asset(path)`
  and `somniq.text(path)`; all files together up to 12 MiB). A page that loads
  from a CDN needs the network to draw; put the library in the package when
  it must work offline.
- **`window.somniq`.** Every call returns a Promise; a refused call rejects
  with the reason.
  - `ready()`, `context()`, `onContext(fn)`, `onTheme(fn)`: language
    (`locale` is `en`, `cn` or `es`), theme and place. The app's colors are
    on `<html>` as `--somniq-bg`, `--somniq-surface`, `--somniq-raised`,
    `--somniq-border`, `--somniq-text`, `--somniq-muted`, `--somniq-accent`,
    `--somniq-font`, with `data-theme="light"` or `"dark"`, if you want them.
  - `data()`, `set(widgetId, value)`, `onData(fn)`: the panel's widgets are
    the page's stored data, and you fill the same widgets with `PluginPanel`.
    Declare `json` widgets (any JSON, up to 256 KB each) and note their shape
    at the top of the page. A page panel may set `"dataPanel": "<panel id>"`
    to share another panel's widgets (a full page and its glance).
  - `prompt(text)` puts text in the Chat composer for the user to send;
    `openFile(path)` opens a project file; `openPanel(id)` opens a `nav.page`
    panel of the package.
  - `tool(name, args?)` or `tool([{ tool, arguments }])` runs the package's
    MCP tools the panel lists in `tools`, resolving to `{ text, structured }`
    (a list for several); `stopTools()` stops them.
  - `task({ title, prompt, reportTo? })` proposes a background task on a panel
    with `"proposeTasks": true`; the user starts, creates or declines it.
    `tasks()` and `onTasks(fn)` follow the tasks the page proposed (`state`,
    `review`, `result`). Write the prompt so an agent with no chat history can
    do it.
  - `resize(px)`.
  - **The conversation.** A panel declares what its page may do with it in
    `"chat": { "ask": true, "session": true, "events": true }` (any subset;
    the approval card lists each):
    - `ask(text)`: after the user's click, sends the text into the
      conversation the user is in, as a turn marked with the plugin, and
      resolves when it ends to `{ sessionId, status, reply }`. It rejects
      while a turn is running.
    - `session()` and `onSession(fn)`: the current conversation's `id`,
      `title`, `running`, `plan` (the TodoWrite steps) and `lastReply`.
    - `notify({ text, title?, data? })`: posts an update the user sees above
      the composer; the next turn receives it as data. The package's MCP
      servers post the same way by appending JSON lines
      `{"text": ..., "title": ..., "data": ...}` to the file in
      `SOMNIQ_PLUGIN_EVENTS`.
    - `onEvent(fn)` (no declaration needed): events you send it with
      `PluginPanel` `send`, as `{ name, data }`.
  Calls that act (`prompt`, `openFile`, `openPanel`, `task`, `ask`, and
  `tool` unless declared `auto`) follow the user's click or key press in the
  page.
- **From the conversation to a panel.** `PluginPanel` `write` replaces one
  widget's value; `patch` appends list items or text, or merges object keys
  (`"mode": "append"` also appends to an object's list keys, such as a
  table's `rows`); `open` shows the panel to the user; `send` delivers
  `{ event, data }` to the panel's open page (not stored: keep what the page
  must show later in a widget).
- **See it.** Call `PluginManager` `{"action": "preview", "source": "<draft>",
  "render": true}`: SomniQ draws each page of the draft as the user will see
  it, at the widths of its place, with the project's stored data, and returns
  a screenshot with the page's console errors and refused calls. A tool the
  page runs by itself on load (`auto`) runs from the installed version when it
  declares the same tool there; a click's tools never run. Look at the whole
  picture as the user would, decide whether it is what they asked for and
  whether you would be happy to show it, change it and render again until you
  are, then install.
- Changing the page is a package change: raise the version and upgrade.

## Review criteria for the independent Reviewer

A package can also add **review rubrics**: `"somniq": { "manifestVersion": 1,
"reviewer": "./reviewer.json" }`, next to `"ui"` or alone. Each rubric is a
list of criteria (`id`, `check`, `severity`: critical, high, medium or low)
that the independent Reviewer checks whenever it reviews an answer in this
project, optionally only when the request or answer contains one of its
`appliesWhen` keywords. Use this for the standards a user or lab wants every
answer held to (a venue's checklist, a field's statistical rules, "every
number must come from a result file"). Write each check as one verifiable
statement about the answer and its evidence. The criteria go only to the
Reviewer, never into your own prompt, so do not try to read them back to
pass review: do the work they describe. Start from the `reviewer-pack`
template; `PluginManager inspect` lists the limits under `reviewer`.

## Who does what

You write, check and install the package. **Only the user approves it**: a
package runs only after they click approve on the card `request_enable`
shows. Nothing you write in the workspace makes a package run, and you cannot
approve one. Never write into `.somniq/plugins/` or the SomniQ config
directory (the file tools and shell commands refuse that path), never try to
install by other means than `PluginManager`, and never tell the user a plugin is
enabled until a tool result says so. Official plugins (literature, latex,
figures, mail) are the user's to switch in the Plugins page; do not try to turn
them on or off.

If the package relies on an official plugin's tools (LiteratureSearch,
LaTeXCompile, the mail tools, ...), declare it in `package.json`:
`"somniq": { "manifestVersion": 1, "requires": ["literature"] }` (keep `"ui"`
there when the package has panels). The package then does not run while that
official plugin is off for the project, and the Plugins page tells the user
why. `PluginManager inspect` lists the accepted ids.

Every change-making result has an `application` field. Act on it, not on
guesses: `none` changed nothing that runs; `next-turn` means approved (or
disabled, removed) and it applies from the next turn; `rejected` means the user
declined; `blocked` means diagnostics stop it from being enabled.

## Workflow

Deliver one small working version first; refine after the user has it.

1. **Decide the result.** Pick the contribution(s) from the table, and the
   form yourself: declared widgets for a board you keep filled, a page for
   anything the user wants to look or work a particular way. Choose names,
   titles and widgets yourself instead of asking.
2. **Read the rules once.** Call `PluginManager` with `{"action": "inspect"}`.
   It returns the exact limits, accepted fields, slots, widget types and the
   built-in skill names you must not reuse. Do not guess them.
3. **Start from a template.** Call `{"action": "template", "template": "<id>"}`
   and write every returned file with `write_file` under
   `.somniq/plugin-drafts/<short-name>/` (or the directory the user names).
   Then make it the user's plugin: a package name like `@local/<short-name>`,
   a real description, ids, and titles and text in both `en` and `cn` (add
   an optional `es` for Spanish readers; without it they see `en`). Never
   leave template wording in a delivered package. To combine contributions,
   merge the templates' `package.json` fields and patch rows into one package.
4. **For an MCP server**, write the tools in `server.py` with the standard
   library unless the user agrees to install packages. Never print to stdout
   except protocol replies; put no secrets in the package (env values are
   stored as plain text). Check the server before previewing:
   `printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | python server.py`
   (`python3` on macOS/Linux) must print one JSON line listing your tools.
   **Declare what each server needs** in `package.json` under
   `somniq.capabilities` (one entry per `serverName`; without it the package
   cannot be enabled): `network` (`none`, or `required` with optional
   `hosts`), `workspace` (`none`, `read` or `write`), `env` (variable names to
   pass from the user's computer) and `workspaceFiles` (project files it
   needs). Declare the least that works. The server starts in its own data
   directory with a cleared environment: find package files with
   `SOMNIQ_PLUGIN_ROOT` or `./` paths, keep state in `SOMNIQ_PLUGIN_DATA`, read
   the project through `SOMNIQ_WORKSPACE_ROOT` (only with `workspace` read or
   write) and declared project files from `SOMNIQ_PLUGIN_FILES` (the copies the
   user approved; editing the original takes a new approval to reach the
   plugin, so tell them). Prefer putting code in the package over
   `workspaceFiles`. Avoid launchers that download code at start (`npx`,
   `uvx`); when the user wants an existing MCP server that needs one, pin an
   exact version. `inspect` lists the rules and how far this computer
   enforces each limit: tell the user honestly which ones only rest on the
   plugin ("declared").
5. **Preview until clean.** Call
   `{"action": "preview", "source": ".somniq/plugin-drafts/<short-name>"}`.
   Fix every diagnostic: each has `file`, `path` and a `hint`. Repeat until
   `canEnable` is true and `diagnostics` is empty. If the result has an
   `upgrade` field, a package with this name is already installed: raise
   `version`, read the capability diff, and use step 8 instead of installing.
   For a draft with a page, add `"render": true` and look at the screenshot.
6. **Install and ask.** Call `{"action": "install", "source": "<draft>",
   "digest": "<digest from that preview>"}`; it installs disabled. Then call
   `{"action": "request_enable", "name": "<package name>"}`. Before that call,
   tell the user in one or two sentences what the plugin adds and, for MCP,
   the command it will run and what it declared (network, project access,
   variables, project files): the card shows the same facts with how far each
   is enforced, and they decide on it. The call waits for their click.
7. **After the decision.** On `next-turn`, end this turn: tell the user it is
   approved and what to check (new tools and skills are attached when a turn
   starts, so they are not callable yet). SomniQ then starts one verification
   turn by itself, shown as "插件已启用，继续验证"; do not ask the user to say
   "continue". In that turn, call `{"action": "list"}` and confirm the
   package's `lifecycle.state` is `enabled` or `running`, then use it the way
   the user will: call the new `mcp__…` tool; load the skill with the Skill
   tool; for a panel, fill its data widgets with `PluginPanel` (a successful
   `write` is the proof the panel accepts them) and tell them where it is: under the
   Chat sidebar's plugin button, or for a `nav.page` panel its icon in the
   left navigation rail.
   `check_mcp` reports MCP health without a turn boundary when the session has
   full access. `PluginManager` results are the authority on plugin state:
   never read SomniQ's configuration, plugin store or session files (such as
   `~/.config/SomniQ`) to verify a plugin, and never open other conversations. On `rejected`, do not ask again in the same turn; ask what to
   change. Report what worked, what you could not verify, and where the draft is.
8. **Fix in place.** Repair problems in the same draft directory, raise the
   version, preview again and call `{"action": "upgrade", "source": "<draft>",
   "digest": "<new digest>"}`. If the installed version is running, the user
   approves the upgrade on a card and the new version replaces it from the
   next turn; if it is stopped, the upgrade installs disabled and you call
   `request_enable`. Do not create a second package under a new name, and do
   not build HTML previews, mock-ups or variants instead of the package itself.

`disable` turns a package off without a card; `remove` asks the user to
confirm. In a work task, scheduled run or review workflow, and in Plan mode,
only `inspect`, `template`, `preview`, `list` and `check_mcp` work: describe
the change and leave it for an interactive chat.

## Changing a plugin the user already has

Users redesign their plugins by asking, often from the "改这个界面 / Change
this view" button, which drafts a message naming the plugin, the panel and
where it is. Treat it as a change to that installed package, never as a new
plugin:

1. **Start from what runs.** Call `{"action": "checkout", "name": "<package>"}`.
   It writes the installed files into `.somniq/plugin-drafts/<short-name>/`
   and lists them. `unchanged` means the draft already is the installed
   version; `exists` means the draft holds other edits: if they are yours
   from this conversation keep going, otherwise call checkout again with
   `"replace": true` (the old draft is moved aside, not deleted). Never
   rebuild the plugin from a template to change it.
2. **Change what was asked, keep the rest.** Read the files you will change
   before editing them. Keep the panel ids, the widget ids and the shape of
   the data the user already has, so their tasks, notes and boards survive.
   If a new design needs another shape, read the data from the old shape in
   the page (tolerate both) rather than dropping it. Render the new version
   and look at it before you upgrade.
3. **Raise the version, preview until clean, then `upgrade`.** On the card
   the user can try every new page with their real data (nothing they do
   there is saved) and read each changed file line by line before they
   approve. Tell them in one sentence what you changed and that they can try
   it on the card.
4. **Going back is theirs.** Every upgrade keeps the version it replaced.
   The Plugins page lists earlier versions with the original marked, and the
   user can return to any of them. If they say the old one was better, point
   them there, or check out again and change it the way they want.

## Reviewing a plugin

When the user asks to review or explain a package rather than build one,
preview it and report the diagnostics and what it would run (skills, panels,
MCP command lines and environment variable names). Do not edit files unless
asked.
