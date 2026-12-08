# Output Language Protocol

## Detection (first match wins)

1. `CLAUDE.md` has `language: zh` or `language: cn` under `## Pipeline Status` → Chinese
2. The user's most recent message is in Chinese → Chinese
3. Otherwise English

## Localize

Headings, labels, descriptions, analysis, recommendations, template boilerplate,
status messages and warnings.

## Never localize

- Code, commands, file paths, directory names
- Paper titles, author names, venues, BibTeX
- Technical terms without a standard translation (keep English, optionally
  annotate: "attention mechanism (注意力机制)")
- LaTeX for submission: `/paper-writing` and `/paper-write` always write English
- Reviewer prompts (`/auto-review-loop` reviewer calls stay English; its
  `AUTO_REVIEW.md` follows the setting)
- Anything parsed by a tool: JSON keys, frontmatter keys (`outcome:`, `node_id:`,
  `title:`, `type:`), research-wiki schema values (`outcome: negative`),
  `MANIFEST.md` columns
