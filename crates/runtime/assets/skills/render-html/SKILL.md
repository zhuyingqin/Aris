---
name: render-html
description: "Render a Markdown/JSON research artifact (IDEA_REPORT, AUTO_REVIEW, KILL_ARGUMENT, audits) as a reviewed single-file HTML view. Use for \"渲染 HTML\", \"出一份 HTML 报告\", \"render html\", \"export to html\"."
argument-hint: "<input.md> [--template academic|dashboard] [--out <path>] [--title ...] [--state <state.json>] [--json <sidecar.json>] [--papers <registry.json>] [--offline] [--review|--no-review]"
allowed-tools: read_file, write_file, bash, LlmReview
---

# /render-html: Markdown → single-file HTML for human reading

Markdown/JSON is the canonical, auditable source; the HTML is a generated view for the person who has to read it. Edit the source and re-render — never hand-edit the HTML.

## When to use

| Artifact | Template | Review tier |
|----------|----------|-------------|
| `idea-stage/IDEA_REPORT.md` | `academic` | `--no-review` when emitted by `/idea-discovery` (source already reviewed) |
| `review-stage/AUTO_REVIEW.md` (+ `--state REVIEW_STATE.json`) | `academic` | `--no-review` per round (the loop is the review) |
| `paper/KILL_ARGUMENT.md`, `PAPER_CLAIM_AUDIT.md`, `CITATION_AUDIT.md`, `PROOF_AUDIT.md` (+ `--json` sidecar) | `academic` | full gate (audit-class) |
| `PAPER_PLAN.md`, rebuttal drafts | `academic` | full gate (reader-facing deliverable) |
| `research-wiki/SUMMARY.md`, `RESUBMIT_REPORT`, multi-project overviews | `dashboard` | none unless `--review` |

Not for: LaTeX papers (the reader artifact is the PDF), `SKILL.md` files, `.aris/traces/*`, or every Markdown file in a project. For figures and diagrams use the figure skills (routing table in `/paper-figure`).

## Helper

`scripts/render_html.py` (templates in `scripts/templates/{academic,dashboard}.html`) is pure stdlib — no pip install, no network, never calls a reviewer. Resolve it:

```bash
RENDER_HTML=""
for candidate in \
  "$HOME/.config/SomniQ/skills/render-html/scripts/render_html.py" \
  "${ARIS_CACHE_DIR:-.}/skills/render-html/scripts/render_html.py" \
  "skills/render-html/scripts/render_html.py"; do
  [ -f "$candidate" ] && { RENDER_HTML="$candidate"; break; }
done
[ -n "$RENDER_HTML" ] || { echo "ERROR: render_html.py not found (~/.config/SomniQ/, \$ARIS_CACHE_DIR/, ./skills/). Reinstall SomniQ so bundled assets extract." >&2; exit 1; }
```

```bash
python3 "$RENDER_HTML" idea-stage/IDEA_REPORT.md                       # academic → <input>.html
python3 "$RENDER_HTML" research-wiki/SUMMARY.md --template dashboard
python3 "$RENDER_HTML" review-stage/AUTO_REVIEW.md --state review-stage/REVIEW_STATE.json \
  --title "Auto Review — overnight run" --eyebrow "Workflow 2"
python3 "$RENDER_HTML" paper/KILL_ARGUMENT.md --json paper/KILL_ARGUMENT.json
python3 "$RENDER_HTML" notes/related.md --papers papers.json            # [[key]] popovers
python3 "$RENDER_HTML" review-stage/REVIEW_STATE.json --template dashboard  # JSON → <pre> block
```

Other flags: `--out <file.html>`, `--subtitle`, `--author`, `--lang` (default `zh-CN`; use `en` for English artifacts), `--no-toc`, `--offline` (skip the MathJax/highlight.js CDN; math stays as raw `$x$`), `--blog-mode` (talk-style page, highlights the active H2), `--collapse-code-min N` (fold code blocks with ≥ N lines; default 30). `--review` / `--no-review` are read by this skill, not the helper.

What the output guarantees:

- **Drift detection** — source path, SHA256 and timestamp in `<meta>` tags and the visible header.
- **Single file** — inline CSS/JS; only MathJax and highlight.js come from `cdn.jsdelivr.net` unless `--offline`.
- **Sanitized** — strips `<script>`/`<style>`/`<iframe>`/`<object>`/`<embed>`/`<form>`/`<input>`/`<button>`/`<link>`/`<meta>`/`<base>`, all `on*` attributes, and rewrites `javascript:`/`vbscript:`/`data:` URLs. Sidecar JSON embedded in `<script>` is escaped so a `</script>` inside a value cannot break out.
- **Reader features (academic)** — sticky TOC with scrollspy, long code blocks folded into expandable cards (all `<details>` open when printing), click-to-zoom figures, `[[key]]` paper popovers.

## Supported Markdown

Headings `#`–`####` (auto IDs for the TOC); paragraphs, `**bold**`, `*italic*`/`_italic_`, `` `code` ``, `~~strike~~`, links, images; nested lists (2-space indent); tables with `:---`/`:---:`/`---:` alignment; fenced code with a language, plus per-block `{collapsed}` / `{open}` flags (` ```python {collapsed} `); box-drawing ASCII art → `<pre class="diagram">`; inline `$x$` and display `$$x$$` math (`<`, `>`, `&` inside math are escaped, so `y_{<t}` and `cases`/`align` survive); block HTML passthrough for `<details>`, `<summary>`, `<div>`, `<figure>`, `<table>`, `<section>`; leading YAML frontmatter (and a UTF-8 BOM) is stripped.

Blockquote callouts by leading emoji: `⚠️` → warn; `💡`/`📝` → info; `✅`/`🔒` → good; `❌`/`🚨` → bad.

Paper references: `[[key]]` or `[[key|label]]` becomes a clickable span; with `--papers registry.json` (`{key: {title, authors, date, inst, key, arxiv}}`) it opens a popover with an arXiv link. Write `\[[...]]` to keep literal brackets.

Not supported: footnotes, definition lists, reference-style links, setext headings.

## Workflow

1. **Identify the artifact and template** from `$ARGUMENTS` (table above). `academic` = long-form with TOC, serif body, callouts, math; `dashboard` = dense grid, no TOC.
2. **Run the helper.** It prints the output path and source SHA256 prefix.
3. **Review gate.** `should_review = --review given, or (template == academic and --no-review not given)`. Interim auto-emits from a producing skill whose source already passed its own cross-model gate use `--no-review`; shipped, reader-facing and audit-class views keep the gate.
4. **Optional:** open the file (`start` / `open` / `xdg-open`) to check it in a browser.

### HTML review gate

One `LlmReview` call (each call is fresh and independent; do not include this skill's intermediate notes). It audits **render fidelity and safety only** — claim truthfulness belongs to `/paper-claim-audit`, `/result-to-claim`, `/research-review`.

```
LlmReview:
  prompt: |
    You are an independent HTML render auditor. Read these files directly:
    - Source artifact: <path to source.md or .json>
    - Generated HTML:  <path to out.html>
    - Sidecars (if any): <state.json / *.json / papers.json>

    Judge only whether the HTML is a faithful, safe, structurally usable view of
    the source — not whether its research claims are true.
    1. Information fidelity: no section, claim, table, code block, list, math
       snippet or sidecar payload silently dropped or altered.
    2. Structure: heading hierarchy, tables, nested lists, code fences,
       details/summary, math delimiters preserved.
    3. Callouts: warning/critical/good/info blockquotes get matching classes.
    4. Safety: no raw script/style/iframe/form/event handler/javascript: or
       data: URL from the source survives.
    5. Leakage: no unreplaced {{PLACEHOLDER}} or parser placeholder character.
    Expected and not defects: stripped frontmatter, generated header/footer/meta,
    TOC, sanitized unsafe HTML, folded code cards, popover/lightbox markup.

    Return STRICT JSON, then a short note:
    {"verdict": "PASS|WARN|FAIL|ERROR",
     "checks": {"source_hash_match": "pass|warn|fail|unknown",
                "information_fidelity": "pass|warn|fail",
                "structure": "pass|warn|fail",
                "math_code_tables": "pass|warn|fail",
                "callouts": "pass|warn|fail|not_applicable",
                "safety_escaping": "pass|warn|fail",
                "placeholder_leak": "pass|warn|fail"},
     "blocking_issues": [{"severity": "fail", "source_location": "L<n>",
                          "html_location": "<selector or nearby text>",
                          "issue": "...", "suggested_fix": "..."}],
     "warnings": [{"severity": "warn", "issue": "...", "suggested_fix": "..."}],
     "summary": "one paragraph"}
    PASS = no material issue. WARN = readable, minor degradation only.
    FAIL = missing/altered meaningful content, broken tables/math/code/callouts
    that change interpretation, unsafe executable HTML, hash mismatch, or
    placeholder leakage. ERROR = files unreadable or audit incomplete.
```

Then:

1. Write the JSON verdict to `<out_path>.review.json`; save the raw reviewer exchange per `../shared-references/review-tracing.md` under `.aris/traces/render-html/<YYYY-MM-DD>_run<NN>/`.
2. Tell the user: `verdict, N blocking, N warnings, trace: <path>`.
3. `FAIL` → the HTML is not a delivered view; report the blocking issues and fix the source (or template), then re-render. `WARN` → deliver with the warning list.
4. If `LlmReview` is unavailable, write `verdict: REVIEW_UNAVAILABLE` to the sidecar and say the HTML was generated but not independently reviewed. Never record `PASS` without a review.

## Customizing templates

Copy a template under `scripts/templates/`, edit the `:root { ... }` CSS variables, and add its name to the `--template` choices in `render_html.py`. Keep the default academic-newspaper style (serif body, three-colour palette, low-flash) for research artifacts. For decks, posters or social cards, use a dedicated tool such as [html-anything](https://github.com/nexu-io/html-anything); this skill covers research artifacts only.
