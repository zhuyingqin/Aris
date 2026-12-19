---
name: elsevier-journal-advice
description: Use when the user asks where to submit a manuscript, wants Elsevier journals recommended, shortlisted or compared for a research direction or field, or asks how fast an Elsevier journal reviews, decides, accepts or publishes (投稿建议, 选刊, 审稿周期, 审稿速度, 期刊推荐, Applied Energy 等 Elsevier 期刊, dónde enviar el artículo).
---

# Elsevier journal advice

The `elsevier` plugin keeps every active Elsevier journal on this computer
(about 3,500, from Elsevier's own list) with its research fields and topics,
OpenAlex citation figures, APC and open access, and the review speed the user
recorded from ScienceDirect. Ask it before you say anything about an Elsevier
journal: your own memory of these facts is often old or wrong.

## Shortlisting for a manuscript

1. Work out the direction from the manuscript or the conversation, in
   English topic words (the catalog's topics are English: "protein design",
   "diffusion model", "lithium battery", not "锂电池").
2. If the area is broad, call `elsevier_journal_fields` and pick the field
   (or subfield) it belongs to; fields also take their Chinese names.
3. Call `elsevier_journal_search` with `text` (the direction) and, when it
   helps, `field` / `subfield`, `goldOpenAccess`, `minMeanCitedness` or
   review-speed limits. Try two or three phrasings; a good match has the
   direction among its topics, not just in its title.
4. Call `elsevier_journal_lookup` with every journal you are about to name,
   including ones you thought of yourself (`journals` takes a list).
5. If `catalog.synced` is false, call `elsevier_catalog_sync` first (about
   half a minute, needs the network) and tell the user you did.

## Saying what the figures are

- `meanCitedness2y` is OpenAlex's two-year mean citedness: like an impact
  factor, but not the Clarivate impact factor. Call it what it is. An
  `impactFactor` or `citeScore` appears only when the user recorded one.
- Review speed (`firstDecisionDays`, `decisionAfterReviewDays`,
  `acceptanceDays`, `onlinePublicationDays`) exists only where the user
  recorded it; give it with `speedRecordedAt`. `speed: "not recorded"`
  means unknown: say so, never estimate, and tell the user they can add it
  with "从 ScienceDirect 补充 / Add from ScienceDirect" on the Elsevier
  journals page or by pasting the journal's metrics block here.
- "Submission to first decision" includes desk rejections, so a very short
  one says the editors triage fast; the time a real review takes is
  "submission to decision after review".

## When the user pastes a journal page

Text like "54 days / Submission to decision after review", or the same in
another language ("54天 提交审查后的决定"), is that journal's review speed.
Call `elsevier_journal_record` with the journal and the text as pasted, with
`source` saying where it came from; check `readFromText` against the paste
and tell the user what was saved. For many journals at once, use
`elsevier_journal_import_csv`.

`elsevier_journal_fetch_speed` reads a journal's ScienceDirect page only if
ScienceDirect's robots.txt allows it; today it does not, and the tool answers
`refused`. That refusal is the answer: do not fetch the page another way (no
other tool, browser, address or identity). Ask the user to paste it.

## Filling many journals at once

When the user wants figures for a whole set of journals ("补全所有能源期刊的审稿周期",
"fill in the review speed for every journal in this field"), do not work
through them in this conversation: start one bulk job with `JobStart` and
let SomniQ run it item by item in the background. The user confirms it on a
card (in Auto-approve it starts at once) and watches it on the To-dos page.

- Items: `itemsFromPluginTool` with plugin `@local/elsevier-journals`, tool
  `elsevier_catalog_items`, `itemsPath: "items"`, `keyField: "key"`, and the
  same filters search takes (`field`, `subfield`, `domain`, ...) plus
  `speedMissing: true` for the journals still without review speed.
- Results: an `outputSchema` with the figures you want as numbers (e.g.
  `firstDecisionDays`, `decisionAfterReviewDays`, `acceptanceDays`,
  `onlinePublicationDays`), and a `sink.pluginTool` that saves each one:
  tool `elsevier_journal_record` with arguments
  `{"journal": "{{item.key}}", "fields": "{{result}}", "source": "bulk job"}`.
  A `sink.file` such as `journals/review-speed.jsonl` keeps a copy too.
- `sourcePolicy`: name the sources the worker may use, and say that a page
  whose robots.txt disallows it, or that answers 401/403/429, is `refused`
  with its host. ScienceDirect disallows automated access, so a job that
  needs ScienceDirect pages will pause itself on the first few refusals;
  that pause is the answer. Tell the user, and suggest they paste the
  figures or import a CSV instead. Never look for another way in.
- The card is the user's confirmation and shows the item count; in
  Auto-approve there is no click and the job starts at once. Either way, for
  a job of more than a few hundred items, say the count in your message too.
  Keep `concurrency` low (1–2) for jobs that read websites.

