# Wiki helper resolution

The research-wiki instance of `integration-contract.md` §2. Never hard-code
`python3 tools/research_wiki.py`: a paper project almost never has `tools/` on
disk, and the call then fails silently (this once left a user's
`research-wiki/` empty for a week).

```bash
WIKI_SCRIPT=""
for candidate in "$HOME/.config/SomniQ/tools/research_wiki.py" "${ARIS_CACHE_DIR:-.}/tools/research_wiki.py" "tools/research_wiki.py"; do
  [ -f "$candidate" ] && { WIKI_SCRIPT="$candidate"; break; }
done
```

Order: user override, then the bundled copy SomniQ extracts at startup (the layer
that normally fires), then a project-local copy. The block is safe under
`set -e` / `set -u`.

**Variant A, hard-fail** (`/research-wiki` itself, where the helper is the
feature):

```bash
[ -n "$WIKI_SCRIPT" ] || { echo "ERROR: research_wiki.py not found (checked ~/.config/SomniQ/tools/, \$ARIS_CACHE_DIR/tools/, ./tools/). Reinstall SomniQ or drop a copy at ~/.config/SomniQ/tools/." >&2; exit 1; }
```

**Variant B, warn and skip** (caller skills such as `/idea-creator`,
`/result-to-claim`, `/research-lit`, `/arxiv`, `/openalex`, `/literature-search`:
the primary output is still delivered, only the wiki side-effect is skipped):

```bash
[ -n "$WIKI_SCRIPT" ] || echo "WARN: research_wiki.py not found; primary output unaffected, wiki update skipped." >&2
[ -n "$WIKI_SCRIPT" ] && python3 "$WIKI_SCRIPT" ingest_paper research-wiki/ --arxiv-id "$id"
```

Before persisting a captured idea/claim/experiment note, screen it per
`capture-antipatterns.md`; the helper quarantines injection-like edge evidence on
write (`injection-hygiene.md`).
