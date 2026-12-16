---
name: paper-compile
description: "Compile a LaTeX paper to PDF with LaTeXCompile (system TeX Live), fix errors, and check pages, references and fonts. Use for \"编译论文\", \"compile paper\", \"build PDF\", \"生成PDF\"."
argument-hint: "[paper-directory]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash, LaTeXCompile, ReadMediaFile, LlmReview
---

# Paper Compile: LaTeX to Submission-Ready PDF

Compile the LaTeX paper and fix any issues: **$ARGUMENTS**

## Constants

- **PAPER_DIR = `paper/`**, root file `main.tex`.
- **COMPILER** — `LaTeXCompile` default (`latexmk`, falling back to xelatex → pdflatex → lualatex). Pass `compiler: "xelatex"` for CJK/`fontspec` sources; keep a project's existing compiler preference.
- **MAX_COMPILE_ATTEMPTS = 3** — repair rounds after the initial build; by effort (`../shared-references/effort-contract.md`): lite=2, balanced=3, max=4, beast=5. A finite explicit override wins.
- **MAX_PAGES** — from the plan or venue table in `/paper-write`; counting rules in Step 5.

## Workflow

### Step 1: Prerequisites

Check that `$PAPER_DIR/main.tex` exists, and usually `references.bib`, `sections/*.tex` (or `sec/*.tex`) and the figures it includes.

SomniQ compiles with the **system TeX Live** through `LaTeXCompile`. If the tool reports that no TeX installation was found, stop and tell the user that compiling needs TeX Live (Windows/Linux) or MacTeX, and offer to help install it in this chat. Do not substitute another engine or shell out to pdflatex/latexmk yourself.

### Step 2: Build

```
LaTeXCompile:
  inputPath: paper/main.tex
```

It resolves the root, picks a Unicode engine for CJK sources, handles Windows TeX paths, clears stale latexmk caches and retries, runs the BibTeX passes, and returns structured diagnostics plus the PDF path. Internal latexmk passes count as one build.

### Step 3: Diagnose and repair

For each reported error, locate the source file and line and make one minimal fix, then rebuild:

| Symptom | Fix |
|---------|-----|
| ``File `x.sty' not found`` | `tlmgr install x` (ask the user if TeX Live needs admin rights), or drop an unused `\usepackage` |
| ``File `figures/fig1.pdf' not found`` | Check the actual file/extension and fix the `\includegraphics` path |
| `Reference ... undefined` | Add/fix the matching `\label{}` |
| `Citation ... undefined` | Add the entry to `references.bib` (verified per `/paper-write` Step 4) or fix the key |
| BibTeX ``I was expecting a `,' or a `}'`` | Fix the entry syntax (comma, braces, special characters in title) |
| `\crefname` undefined for a custom theorem | Add `\crefname{assumption}{Assumption}{Assumptions}` after its `\newtheorem` |
| Overfull `\hbox` | Ignorable when small; > 20 pt (or any visible clipping) → rephrase or resize |
| `[VERIFY]` markers left by `/paper-write` | Resolve the citation/fact or flag it to the user |

Repair loop:

```
result = initial_build()                      # Step 2
for round in 1..=MAX_COMPILE_ATTEMPTS:
    if result.success: break
    if two rounds made no progress: reassess; one LlmReview diagnosis may add evidence
        (it does not reset the budget); stop unless a materially different,
        evidence-backed fix remains
    apply the minimal fix; result = LaTeXCompile(...)
report the actual build status
```

After success, fix unresolved references, missing content or visible clipping found in Step 4 from the same remaining budget. Report harmless warnings instead of rebuilding just to silence them, unless zero warnings was requested. On a timeout or an unlocated failure, read the compiler log before editing source.

### Step 4: Check the output

```bash
cd paper
pdfinfo main.pdf | grep Pages            # Poppler; else python -c "import fitz,sys;print(fitz.open(sys.argv[1]).page_count)" main.pdf
grep -c "LaTeX Warning.*undefined" main.log
grep -c "Citation.*undefined" main.log
```

- PDF exists and is non-trivial in size; no `??` (undefined references) or `[?]` (undefined citations); figures actually rendered.
- **Visual scan:** rasterize a few pages (`pdftoppm -r 80 -png main.pdf page` or PyMuPDF) and read them with `ReadMediaFile`: readable figure labels and distinguishable colours, no orphaned headers or awkward breaks, figures near their first reference, aligned tables with consistent precision, nothing past the margins. The improvement loop does the deeper visual review.

### Step 5: Page count

- **ML venues (ICLR/NeurIPS/ICML/CVPR/ACL/AAAI):** the main body runs from page 1 to the end of the Conclusion (which may be §5–§8); references and appendix do not count.
- **IEEE venues:** the total page count, references included, must fit.

```bash
pdftotext main.pdf - | python3 -c "
import sys
for i, page in enumerate(sys.stdin.read().split('\f'), 1):
    if 'Ethics Statement' in page or 'Reproducibility' in page:
        print(f'Conclusion-area statements on page {i}')
    head = [l for l in page.split('\n') if l.strip()][:3]
    if any(('References' in l or 'Bibliography' in l) for l in head):
        print(f'References start on page {i}')
"
```

If the Conclusion and References share a page, the main body ends mid-page (e.g. ~8.5 pages for a 9-page limit is fine). Over the limit: name the longest sections and propose specific cuts (proofs or extra tables to the appendix, tighter prose) — "Main body is X pages (limit N); move <content> to the appendix."

### Step 6: Stale section files

```bash
for f in paper/sections/*.tex; do
  grep -q "$(basename "$f" .tex)" paper/main.tex || echo "WARNING: $f is not \\input by main.tex"
done
```

### Step 7: Submission readiness

- [ ] Anonymous when required: no author names, affiliations or identifying self-citations
- [ ] Page limit met (Step 5)
- [ ] All fonts embedded: `pdffonts main.pdf` shows `yes` in the `emb` column for every font (some venues reject otherwise)
- [ ] Appendix after `\appendix`, supplementary not mixed into the main body
- [ ] File size reasonable (< 50 MB; < 10 MB preferred)
- [ ] No `[VERIFY]`, `TODO` or `DATA_NEEDED` markers in the PDF text

### Step 8: Report

```markdown
## Compilation Report
- **Status**: SUCCESS / FAILED
- **PDF**: paper/main.pdf
- **Pages**: X (main body to Conclusion) + Y (references) + Z (appendix)
- **Within page limit**: YES/NO (MAX_PAGES = N)
- **Errors fixed**: [...]
- **Warnings remaining**: [...]
- **Undefined references / citations**: 0 / 0
```

## Rules

- Only modify source to fix errors; never delete the user's source files.
- Keep the compiler log; report warnings rather than suppressing them.
- If Poppler tools (`pdfinfo`, `pdftotext`, `pdffonts`, `pdftoppm`) are missing, use PyMuPDF; if neither is available, say which check could not run.
