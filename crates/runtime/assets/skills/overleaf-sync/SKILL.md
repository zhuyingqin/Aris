---
name: overleaf-sync
description: "Two-way sync between a local paper directory and an Overleaf project (Git bridge); the token stays in the OS keychain. Use for \"同步 overleaf\", \"overleaf sync\", \"推送到 overleaf\", \"pull/push overleaf\"."
argument-hint: "[setup <project-id> | pull | push | status]"
allowed-tools: read_file, write_file, edit_file, glob_search, grep_search, bash
---

# Overleaf Sync

Bridge a local paper directory with an Overleaf project so collaborators keep editing in the Overleaf web UI while SomniQ reads their changes, runs audits (`/paper-claim-audit`, `/citation-audit`, `/auto-paper-improvement-loop`) and pushes fixes back.

It uses the official **Overleaf Git bridge** (an Overleaf Premium feature). The agent never sees the authentication token: the user authenticates once in their own terminal and the token lives in the OS credential store, not in chat, files or `.git/config`.

## Layout

```
paper/  ◄── copy ──►  paper-overleaf/  ◄── git pull/push ──►  Overleaf web
(SomniQ working copy)  (git clone of the project)              (collaborators)
```

- **CLONE_DIR** = `paper-overleaf/`, a sibling of `paper/` (never inside it).
- Treat exactly one side as authoritative for active editing; switch direction explicitly with `pull` or `push`, and run `status` first when unsure.
- While the user is editing in Overleaf, other skills only read `paper/` until `pull`. While `/paper-write` or `/auto-paper-improvement-loop` is running, the user pauses Overleaf editing until `push`.

Copy commands below use `rsync`. Git Bash on Windows usually lacks it: copy the changed files individually, or use `robocopy paper paper-overleaf /E /XD .git /XF *.aux *.log *.bbl *.blg *.fls *.fdb_latexmk *.out *.synctex.gz *.toc` (add `/PURGE` only where the `push` step uses `--delete`).

## `setup <project-id>` — one-time, run by the user

The bundled `overleaf_setup.sh` refuses to run without an interactive terminal (so it cannot run through the agent), reads the token with a hidden prompt, stores it via `git credential approve`, strips it from the remote URL, and installs a `pre-commit` hook that rejects any blob matching `olp_[A-Za-z0-9]{20,}`.

Resolve the script's absolute path first — the user's terminal does not have `ARIS_CACHE_DIR`:

```bash
echo "${ARIS_CACHE_DIR:-.}/tools/overleaf_setup.sh"
```

Then tell the user:

```
Run this in your own terminal (not through me):

    bash "<absolute path printed above>" <project-id-or-url>

Tell me "setup done" when it finishes and I'll verify.
```

After "setup done", verify without touching the token:

```bash
cd paper-overleaf
git remote -v                       # URL must contain no token
git config --get credential.helper
git fetch && git log --oneline -3   # must succeed without prompting
ls .git/hooks/pre-commit            # must exist
bash "${ARIS_CACHE_DIR:-.}/tools/overleaf_audit.sh" .   # must report "Audit clean"
```

If the Overleaf project is empty, mirror `paper/` into it with the `push` flow.

## `pull` — before an editing session

```bash
cd paper-overleaf && git pull --ff-only
LAST=$(git rev-parse HEAD@{1})
git diff --stat $LAST..HEAD
git diff $LAST..HEAD -- 'sec/*.tex' 'sections/*.tex'
```

Do not merge Overleaf edits into `paper/` wholesale — they often contain half-finished sentences, typos, commented-out blocks, changed numbers or new citations. Decide per hunk:

| Hunk | Action |
|------|--------|
| Clean editorial improvement | Sync into `paper/` |
| Numerical or claim change | Sync, then re-run `/paper-claim-audit` |
| New or changed `\cite{...}` | Sync, then re-run `/citation-audit` |
| Half sentence / obvious typo | Flag to the user; do not sync |
| New section / restructure | Ask the user before syncing |

Copy only approved files (`rsync -av paper-overleaf/sec/0.abstract.tex paper/sec/0.abstract.tex`), or apply surgical edits with `edit_file`.

## `push` — after local edits

```bash
cd paper-overleaf && git pull --ff-only        # surface remote drift first
cd .. && rsync -av --delete \
  --exclude='.git' --exclude='.DS_Store' \
  --exclude='*.aux' --exclude='*.log' --exclude='*.bbl' --exclude='*.blg' \
  --exclude='*.fls' --exclude='*.fdb_latexmk' --exclude='*.out' \
  --exclude='*.synctex.gz' --exclude='*.toc' \
  paper/ paper-overleaf/
cd paper-overleaf && git status --short && git diff --stat
```

Pushing writes to a shared project: show the user `git diff --stat` (and a representative hunk for prose changes) and wait for confirmation, unless they said `auto: true` upfront. Then:

```bash
git add -A
git commit -m "<skill>: <what changed and why>"   # e.g. "citation-audit: fix 14 metadata entries"
git push
```

Name the producing skill in the commit message so collaborators see provenance.

## `status` — diagnostic

```bash
cd paper-overleaf && git fetch
BR=$(git rev-parse --abbrev-ref origin/HEAD 2>/dev/null || echo origin/master)
git log --oneline HEAD..$BR      # remote ahead
git log --oneline $BR..HEAD      # local ahead
cd .. && diff -rq paper/ paper-overleaf/ 2>/dev/null \
  | grep -v "\.\(aux\|log\|out\|fls\|fdb_latexmk\|bbl\|blg\|synctex\.gz\|toc\)$" \
  | grep -v "paper-overleaf/.git" | grep -v "DS_Store"
```

| Remote ahead? | `paper/` ≠ `paper-overleaf/`? | Meaning | Action |
|:---:|:---:|---|---|
| No | No | Clean | Nothing |
| Yes | No | New Overleaf edits | `pull`, then `status` |
| No | Yes | Unsynced local edits | `push` |
| Yes | Yes | Diverged | Stop and show the user; do not auto-resolve |

## Conflicts

If `git pull --ff-only` fails on real divergence, do not run a merging `git pull`, `git reset --hard` or `git push --force`. Show the user both sides (`git log $BR ^HEAD` and `git log HEAD ^$BR`) and ask which side to take per file, or have them merge in Overleaf and re-pull.

## Token rules

- Never ask for the token in chat or write it to any file (`.env`, `.netrc`, scripts) or remote URL. If the user pastes one anyway, tell them to revoke it at https://www.overleaf.com/user/settings and re-run setup.
- On `401 Unauthorized`, the stored credential expired: ask the user to re-run `overleaf_setup.sh` in their terminal — never request a fresh token.

## Output

- `paper-overleaf/`: git clone of the Overleaf project, origin URL without a token; `paper/` stays the working copy.
- Each `pull`/`push`: one-line summary (commits pulled/pushed, files changed, Overleaf project URL).
- Related: `/paper-compile` builds locally; Overleaf compiles independently. Bridge docs: https://www.overleaf.com/learn/how-to/Using_Git_and_GitHub
