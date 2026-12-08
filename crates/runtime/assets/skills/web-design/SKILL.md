---
name: web-design
description: "Create, redesign, polish or visually validate a web page, web UI, dashboard or frontend interaction, checked with real browser screenshots. Use for 网页设计, 前端界面, 页面美化, \"web design\"."
allowed-tools: read_file, write_file, edit_file, bash, ToolSearch, mcp__playwright__*
---

# Web Design

Use this workflow for **$ARGUMENTS**. The browser is a visual evidence source,
not a text-only test runner: screenshots returned by a browser tool must be
inspected as images.

## Choose the mode

- **Generate or redesign:** first read
  [generation-contract.md](references/generation-contract.md) and turn the
  request and any visual references into an explicit render contract. Keep an
  existing product's visual language unless the user asked for a new one.
- **Polish or validate:** inspect the current implementation first, keep its
  sound decisions, and make the smallest corrections the visual evidence
  supports. A new aesthetic direction is out of scope unless requested.

Inspect any supplied reference page, image or video directly and split what you
see into composition, visual primitives, behavior, content and assets.
Reproduce the requested experience and its transferable design logic, not
incidental implementation details or unrequested branding.

## Workflow

1. **Design brief** before changing code: page goal, primary user and task,
   content hierarchy, one-sentence visual thesis, interaction states,
   responsive invariants, asset plan, acceptance criteria. Prefer existing
   product patterns unless the brief calls for a new direction.
2. **Render contract** (generate/redesign): structure, first-viewport
   composition, layout anchors, type hierarchy, responsive transformations,
   motion sequence, loading/error/fallback behavior. Be exact where fidelity
   depends on it; prefer semantic rules over dumps of framework classes.
3. **Tokens** in the project's existing styling system: type scale and weights,
   spacing rhythm, colours and contrast targets, radii, elevation, container
   widths, motion rules. The result needs a deliberate visual signature, not a
   generic hero-plus-cards page.
4. **Implement** the page and its states: semantic HTML, keyboard access,
   visible focus, loading/empty/error states, responsive behavior,
   `prefers-reduced-motion`, asset-failure fallbacks. For media-heavy or
   scroll-linked effects, bound memory and device-pixel-ratio work and clean up
   observers, animation frames, object URLs and decoded media.
5. **Capture**: find the available browser tools with `ToolSearch` (do not
   assume a tool name), open the page, and capture at least desktop 1440×900
   and mobile 390×844, plus the relevant interaction state.
6. **Review** the screenshots as images using
   [visual-review-rubric.md](references/visual-review-rubric.md): hierarchy,
   alignment, spacing, typography, contrast, clipping/overflow, responsive
   composition.
7. **Fix and recapture** the affected viewports — at most three
   implement → screenshot → review cycles per turn. A cycle counts only when
   the latest screenshots reflect the latest code.
8. **Verify and record**: run the project's focused checks and build. Save the
   brief, contract (if any), screenshot paths, findings and command results
   under `.somniq/reviews/web/<target>/<run-id>/`. Keep base64 image data out of
   text reports and event logs.

## Evidence and failure handling

- Use the tool's inline image content or image resource; never infer a
  screenshot from a JSON dump of image bytes.
- Keep text diagnostics and images as separate channels. A failed assertion can
  still come with a useful screenshot — keep and review it.
- If navigation or capture is unavailable, report the exact limitation and emit
  `VISUAL_VERIFICATION_UNAVAILABLE`; do not claim visual verification or
  substitute a text-only description.
- The independent Reviewer is a separate role. Do not claim `LlmReview`
  inspected visuals unless it actually received the screenshots.
