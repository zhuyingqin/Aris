# Reviewer Routing

## The backend: `LlmReview`

Every review call goes through the built-in **`LlmReview`** tool. It routes to
the reviewer the user configured in SomniQ Settings; skills do not choose a
backend, create an Executor child, or install anything.

```
LlmReview:
  prompt: |
    [role + task + the material to review + output schema]
```

## Calling rules

1. **Omit `model`.** Pass it only when the user named a Reviewer model in this
   conversation, and never your own model. Some providers ignore a wrong
   override; others (including the signed-in account gateway) use it as given,
   so a wrong override silently changes who reviews.
2. **Every call is self-contained.** Desktop Chat normally runs each call as a
   fresh, isolated, read-only Reviewer sub-agent that can read and search the
   bound project over several requests. It shares nothing with the Executor's
   conversation and has no continuation id. A later round is a new call whose
   prompt restates the material (or paths), the reviewer's previous findings
   **quoted verbatim**, the files/diff that changed, and what to judge now.
3. **Pass file paths, not summaries** (`reviewer-independence.md`). Paths must be
   inside the project workspace. The sub-agent cannot run tests, edit files or
   browse. Web reviewers, `review_mode=oneshot` and hosts without a Chat agent
   tree use a single request without project tools: include the material inline.
4. **Long material goes in a file** (e.g. `REVIEW_DOSSIER.md`); send the path plus
   the questions.
5. **Reasoning depth is a Settings concern.** Ask for rigor in the prompt ("check
   each derivation line"); the user picks a stronger reviewer model in Settings.
6. **Record provenance.** Traces and audit artifacts record the reviewer model
   that actually ran (`review-tracing.md`, `assurance-contract.md`).

## Failure handling

| Error | Meaning | Action |
|-------|---------|--------|
| `reviewer is disabled in SomniQ settings` | Reviewer turned off | Stop; tell the user to configure a reviewer. |
| `ARIS_REVIEWER_AUTH_TOKEN not set` / `..._BASE_URL not set` | Reviewer incomplete | Same: surface it. |
| `<KEY>_API_KEY not set (needed for model '<m>')` | A `model` override hit a provider with no key | Retry once without `model`. |
| `LlmReview sub-agent failed: ...` | Isolated review could not finish | Surface it. A reviewer endpoint without tool support can use the `review_mode=oneshot` setting. |

Never substitute a self-review when `LlmReview` fails: report the review as
unavailable (`ERROR`/`BLOCKED` in audit artifacts).

## Legacy call sites

Upstream text naming `mcp__codex__codex`, `codex-reply`, `mcp__oracle__consult`,
Gemini/Copilot/Antigravity reviewers, or a `— reviewer:` directive means "call
`LlmReview`". Cross-model independence comes from the Reviewer model chosen in
Settings, so never install, start or call an external CLI or MCP agent to get a
review. Ignore `model_reasoning_effort` and `threadId`; neither exists here.
