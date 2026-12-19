#!/usr/bin/env python3
"""check_bib.py - bibliography hygiene for a LaTeX paper directory.

Usage:
    python3 check_bib.py [paper_dir] [--bib FILE] [--offline] [--timeout SEC]

Reports, one finding per line:
    MISSING   <key>            cited in .tex but absent from the .bib
    DEAD      <key>            in the .bib but never cited (delete it)
    DUPLICATE <key> <key2>     same normalized title under two keys
    INCOMPLETE <key>: ...      lacks author/title/year/venue
    VERIFY    <key>: ...       no confident DBLP/DOI match (keep only with % [VERIFY])
    MISMATCH  <key> (src): ... year or first author differs from the matched record

Lookups use DBLP (title search; a hit counts only when its title matches) and
DOI content negotiation at doi.org (CrossRef and DataCite, so arXiv DOIs
10.48550/arXiv.<id> work too). If DBLP answers with a non-JSON page (bot check,
proxy), it is skipped for the rest of the run. --offline skips all lookups. Pure standard library. Exit 0 when nothing but VERIFY was found, 1 otherwise.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

USER_AGENT = "paper-write-check-bib/1.0 (bibliography hygiene)"
CITE_RE = re.compile(r"\\[A-Za-z]*cite[A-Za-z]*\*?(?:\s*\[[^\]]*\]){0,2}\s*\{([^}]*)\}")


def strip_comments(tex: str) -> str:
    return re.sub(r"(?<!\\)%.*", "", tex)


def cited_keys(paper_dir: Path) -> tuple[set[str], bool]:
    keys: set[str] = set()
    cite_all = False
    for path in sorted(paper_dir.rglob("*.tex")):
        text = strip_comments(path.read_text(encoding="utf-8", errors="ignore"))
        for match in CITE_RE.finditer(text):
            for key in match.group(1).split(","):
                key = key.strip()
                if key == "*":
                    cite_all = True
                elif key:
                    keys.add(key)
    return keys, cite_all


def _read_braced(text: str, i: int, close: str) -> tuple[str, int]:
    """Read from text[i] (just after the opening delimiter) to the matching close."""
    depth, start = 0, i
    while i < len(text):
        ch = text[i]
        if ch == "\\":
            i += 2
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            if depth == 0 and close == "}":
                return text[start:i], i + 1
            depth -= 1
        elif ch == close and depth == 0:
            return text[start:i], i + 1
        i += 1
    return text[start:], len(text)


def parse_bib(text: str) -> list[dict]:
    entries = []
    for m in re.finditer(r"@\s*([A-Za-z]+)\s*([{(])", text):
        etype = m.group(1).lower()
        if etype in ("comment", "preamble", "string"):
            continue
        close = "}" if m.group(2) == "{" else ")"
        body, _ = _read_braced(text, m.end(), close)
        key, _, rest = body.partition(",")
        entry = {"ID": key.strip(), "ENTRYTYPE": etype}
        i = 0
        while i < len(rest):
            fm = re.compile(r"\s*([A-Za-z][A-Za-z0-9_:-]*)\s*=\s*").match(rest, i)
            if not fm:
                i += 1
                continue
            name, i = fm.group(1).lower(), fm.end()
            if i < len(rest) and rest[i] == "{":
                value, i = _read_braced(rest, i + 1, "}")
            elif i < len(rest) and rest[i] == '"':
                value, i = _read_braced(rest, i + 1, '"')
            else:
                vm = re.compile(r"[^,]*").match(rest, i)
                value, i = vm.group(0).strip(), vm.end()
            entry[name] = re.sub(r"\s+", " ", value).strip()
        if entry["ID"]:
            entries.append(entry)
    return entries


def norm(s: str) -> str:
    s = re.sub(r"\\[A-Za-z]+\s*", "", s or "")
    return re.sub(r"[^a-z0-9]+", " ", s.lower()).strip()


def last_name(author: str) -> str:
    author = author.strip()
    if "," in author:
        return norm(author.split(",")[0])
    parts = norm(author).split()
    parts = [p for p in parts if not p.isdigit()]  # DBLP disambiguators like "0001"
    return parts[-1] if parts else ""


def first_author(field: str) -> str:
    authors = re.split(r"\s+and\s+", field or "")
    return last_name(authors[0]) if authors and authors[0].strip() else ""


class LookupUnavailable(Exception):
    """The service answered with something other than JSON (bot check, proxy page)."""


def fetch_json(url: str, timeout: float, accept: str = "application/json") -> dict:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": accept})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        body = resp.read()
    try:
        return json.loads(body)
    except ValueError as exc:
        raise LookupUnavailable(url.split("/")[2]) from exc


def dblp_match(title: str, timeout: float) -> dict | None:
    """All DBLP records whose title matches (a paper often has CoRR + venue versions)."""
    q = urllib.parse.quote(title)
    data = fetch_json(f"https://dblp.org/search/publ/api?q={q}&format=json&h=10", timeout)
    hits = data.get("result", {}).get("hits", {}).get("hit", []) or []
    years, firsts = set(), set()
    for hit in hits:
        info = hit.get("info", {})
        if norm(info.get("title", "")) != norm(title):
            continue
        authors = info.get("authors", {}).get("author", [])
        if isinstance(authors, dict):
            authors = [authors]
        names = [a.get("text", "") if isinstance(a, dict) else str(a) for a in authors]
        if info.get("year"):
            years.add(str(info["year"]))
        if names:
            firsts.add(last_name(names[0]))
    if not years and not firsts:
        return None
    return {"years": years, "firsts": firsts}


def doi_match(doi: str, timeout: float) -> dict | None:
    """Resolve a DOI (CrossRef or DataCite, incl. arXiv 10.48550) as CSL-JSON via doi.org."""
    msg = fetch_json(f"https://doi.org/{urllib.parse.quote(doi)}", timeout,
                     accept="application/vnd.citationstyles.csl+json")
    year = ""
    for field in ("issued", "published-print", "published-online", "created"):
        parts = (msg.get(field) or {}).get("date-parts", [[None]])
        if parts and parts[0] and parts[0][0]:
            year = str(parts[0][0])
            break
    authors = msg.get("author") or []
    first = norm(authors[0].get("family", "")) if authors else ""
    title = msg.get("title", "")
    if isinstance(title, list):
        title = title[0] if title else ""
    return {"years": {year} if year else set(), "firsts": {first} if first else set(), "title": title}


def entry_doi(e: dict) -> str:
    if e.get("doi"):
        return re.sub(r"^https?://(dx\.)?doi\.org/", "", e["doi"])
    arxiv = e.get("eprint") or ""
    if not arxiv:
        m = re.search(r"arxiv\.org/abs/([0-9]{4}\.[0-9]{4,5})", e.get("url", "") + " " + e.get("journal", ""))
        arxiv = m.group(1) if m else ""
    if not arxiv:
        m = re.search(r"arXiv[: ]+([0-9]{4}\.[0-9]{4,5})", e.get("journal", "") + " " + e.get("note", ""), re.I)
        arxiv = m.group(1) if m else ""
    arxiv = re.sub(r"v\d+$", "", arxiv)
    return f"10.48550/arXiv.{arxiv}" if re.fullmatch(r"[0-9]{4}\.[0-9]{4,5}", arxiv) else ""


def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(errors="replace")
        except (AttributeError, ValueError):
            pass
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("paper_dir", nargs="?", default="paper")
    ap.add_argument("--bib", action="append", help="bib file(s); default: every .bib under paper_dir")
    ap.add_argument("--offline", action="store_true", help="skip DBLP/DOI lookups")
    ap.add_argument("--timeout", type=float, default=20.0)
    args = ap.parse_args()

    paper = Path(args.paper_dir)
    bibs = [Path(b) for b in args.bib] if args.bib else sorted(paper.rglob("*.bib"))
    if not bibs:
        print(f"no .bib file under {paper}", file=sys.stderr)
        return 1
    entries: dict[str, dict] = {}
    for bib in bibs:
        for e in parse_bib(bib.read_text(encoding="utf-8", errors="ignore")):
            entries.setdefault(e["ID"], e)
    cited, cite_all = cited_keys(paper)

    problems = 0
    for key in sorted(cited - set(entries)):
        print(f"MISSING   {key}")
        problems += 1
    if not cite_all:
        for key in sorted(set(entries) - cited):
            print(f"DEAD      {key}")
            problems += 1
    by_title: dict[str, str] = {}
    for key, e in sorted(entries.items()):
        t = norm(e.get("title", ""))
        if t and t in by_title:
            print(f"DUPLICATE {by_title[t]} {key}")
            problems += 1
        elif t:
            by_title[t] = key

    live = sorted(set(entries) if cite_all else cited & set(entries))
    ok, dblp_ok = 0, True
    for key in live:
        e = entries[key]
        venue = e.get("journal") or e.get("booktitle") or e.get("publisher") or e.get("eprint") or e.get("howpublished")
        lacking = [f for f, v in (("author", e.get("author")), ("title", e.get("title")),
                                  ("year", e.get("year")), ("venue", venue)) if not v]
        if lacking:
            print(f"INCOMPLETE {key}: missing {', '.join(lacking)}")
            problems += 1
        if args.offline or not e.get("title"):
            continue
        record, source, notes = None, "", []
        if dblp_ok:
            try:
                record, source = dblp_match(e["title"], args.timeout), "DBLP"
                time.sleep(1.0)  # DBLP asks clients to pace requests
            except LookupUnavailable:
                dblp_ok = False
                print("NOTE      DBLP returned a non-JSON page (bot check or proxy); using DOI lookups only")
            except Exception as exc:  # network errors become VERIFY, never a crash
                notes.append(f"DBLP {exc.__class__.__name__}")
        doi = entry_doi(e)
        if record is None and doi:
            try:
                record, source = doi_match(doi, args.timeout), "DOI"
            except Exception as exc:
                notes.append(f"DOI {exc.__class__.__name__}")
                record = None
            if record and record.get("title") and norm(record["title"]) != norm(e["title"]):
                print(f"MISMATCH  {key} (DOI {doi}): title differs: {record['title']!r}")
                problems += 1
                continue
        if record is None:
            why = "; ".join(notes) or ("no title-matching DBLP record" if dblp_ok else "DBLP unavailable")
            print(f"VERIFY    {key}: {why}" + ("" if doi else "; no DOI/arXiv id to check"))
            continue
        issues = []
        year = str(e.get("year", "")).strip()
        if year and record["years"] and year not in record["years"]:
            issues.append(f"year {year} not in {sorted(record['years'])}")
        mine = first_author(e.get("author", ""))
        if mine and record["firsts"] and mine not in record["firsts"]:
            issues.append(f"first author {mine} not in {sorted(record['firsts'])}")
        if issues:
            print(f"MISMATCH  {key} ({source}): " + "; ".join(issues))
            problems += 1
        else:
            ok += 1
    print(f"checked {len(live)} cited entries: {ok} matched, {problems} problem(s)"
          + (" [offline: no lookups]" if args.offline else ""))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
