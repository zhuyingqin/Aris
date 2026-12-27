"""Offline SomniQ historical cohort and budget replay. Never execute archived tool calls."""
import argparse
import collections
import datetime
import hashlib
import json
import os
from pathlib import Path
import random
import re
import subprocess

BASE = Path(__file__).resolve().parents[2]
ADAPTER = BASE / "target/debug/examples/token_replay"
CONFIG = Path(os.getenv("ARIS_CONFIG_ROOT", Path.home() / ".config/SomniQ"))
ROOT = CONFIG / "desktop-runtime"
TOOLS = {"LaTeXCompile", "LibraryRetrieve", "read_pdf_pages", "NotebookSweep", "NotebookRun", "RetrievalEvidence"}
Counter = collections.Counter


def lines(path, window, wanted=None):
    if not path.is_file():
        return
    with path.open("rb") as stream:
        for line in stream:
            if wanted and not any(k in line[:512] for k in wanted):
                continue
            try:
                row = json.loads(line)
            except (ValueError, UnicodeError):
                continue
            when = row["ts"] / 1000 if "ts" in row else row.get("createdAt", 0)
            if window[0] <= when < window[1]:
                yield row


def parse(value):
    try:
        return json.loads(value)
    except (ValueError, TypeError):
        return None


def papers(project, block):
    obj = parse(block["output"]) or {}
    if not isinstance(obj, dict):
        return []
    if obj.get("persistedOutputPath"):
        if not project:
            return []
        path = project / obj["persistedOutputPath"]
        if (not path.is_file() or path.stat().st_size > 8388608 or
                path.resolve().parent != (project / ".somniq/tmp/tool-output").resolve()):
            return []
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != obj.get("sha256"):
            return []
        obj = parse(data)
    rows = obj.get("papers") if isinstance(obj, dict) else None
    if not isinstance(rows, list) or not all(isinstance(r, dict) for r in rows):
        return []
    return rows


def project_rows(papers, seed):
    # Keep equality, missingness, and numeric ordering. No original string,
    # citation count, paper identifier or file name survives this projection.
    rng = random.Random(seed)
    sources, ids = {}, {}
    values = sorted(set(p["citedBy"] for p in papers if isinstance(p.get("citedBy"), int)))
    ranks = {x: i + 1 for i, x in enumerate(values)}
    out = []
    for p in papers:
        doi = re.sub(r"^(?:https?://(?:dx\.)?doi\.org/|doi:)\s*", "", str(p.get("doi") or "").strip().lower())
        if not re.fullmatch(r"10\.[0-9]+/\S+", doi):
            doi = ""
        key = ids.setdefault(doi, len(ids) + 1) if doi else None
        group = sources.setdefault(str(p.get("source")), len(sources) + 1)
        out.append({"doi": f"10.0000/x{key:04}" if key else "", "group": group,
                    "score": ranks.get(p.get("citedBy"), 0)})
    rng.shuffle(out)
    return out


def adapter(proc, **item):
    proc.stdin.write(json.dumps(item, ensure_ascii=False) + "\n")
    proc.stdin.flush()
    return json.loads(proc.stdout.readline())


def usage(rows, counts):
    for row in rows:
        counts["requests"] += 1
        for col in ["inputTokens", "cacheReadInputTokens", "cacheCreationInputTokens", "outputTokens"]:
            counts[col] += row[col]
        counts["cachePositive"] += int(row["cacheReadInputTokens"] > 0)


def replay(file, window, turns, proc, summary):
    plans = {}
    first = {}
    called = collections.defaultdict(set)
    skills = {}
    kinds = (b'"tool.routing"', b'"llm.tools_snapshot"', b'"llm.response"', b'"llm.request"')
    wire = file.name.removesuffix(".events.jsonl") + ".wire.jsonl"
    for suffix in (".3", ".2", ".1", ""):
        for ev in lines(file.with_name(wire + suffix), window, kinds):
            a = ev["payload"]
            turn = a.get("turnId")
            if not turn or turn not in turns:
                continue
            kind = ev["kind"]
            if kind == "tool.routing" and a.get("mode") == "active":
                plans.setdefault(turn, a)
            if kind == "llm.tools_snapshot" and turn not in first:
                first[turn] = a
            if kind == "llm.response":
                for tool in a.get("events", []):
                    if isinstance(tool, dict) and tool.get("type") == "tool_use":
                        called[turn].add(tool.get("name"))
            if kind == "llm.request" and turn not in skills:
                r = a.get("request", {})
                if not isinstance(r, dict):
                    continue
                system = [r.get("instructions"), r.get("system")]
                for m in r.get("messages", []) or []:
                    if m.get("role") in ("developer", "system"):
                        system.append(m.get("content"))
                for text in system:
                    if not isinstance(text, str) or "# Available skills\n" not in text:
                        continue
                    block = "# Available skills\n" + text.split("# Available skills\n", 1)[1].split("\n# ", 1)[0]
                    if "- " in block:
                        skills[turn] = (block, a.get("model", ""))
    for block, model in skills.values():
        metrics = adapter(proc, mode="skills", text=block, model=model)
        summary["skills"].update(turns=1, before=metrics["before"], after=metrics["after"])
    for turn, plan in plans.items():
        if turn not in first or not plan.get("pinnedTools"):
            continue
        snapshot = first[turn]
        specs = snapshot.get("tools", [])
        if set(plan["activeTools"]) != {s.get("name") for s in specs}:
            continue
        if any(not isinstance(s.get("description"), str) or not isinstance(s.get("inputSchema"), dict)
               or "<redacted>" in str(s) or "'truncated': True" in str(s) for s in specs):
            continue
        # Only the initial visible catalog is recoverable. No guesses about
        # carry-forward, previous LRU state or hidden plugin availability.
        for cap in (None, 8192, 6144, 4096):
            out = adapter(proc, mode="catalog", tools=specs, model=snapshot["model"],
                          pinnedTools=plan["pinnedTools"], profile=plan["profile"],
                          activeTools=plan["activeTools"], budget=cap)
            if "error" in out:
                continue
            removed = set(plan["activeTools"]) - set(out["kept"])
            summary[str(cap or "default")].update(
                turns=1, before=out["before"], after=out["after"],
                changed=int(bool(removed)), missingUsed=int(bool(removed & called[turn])),
                matchedCalls=int(bool(called[turn])), pinnedMiss=len(set(plan["pinnedTools"]) & removed))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--start", required=True)
    parser.add_argument("--end", required=True, help="Exclusive local ISO date/time")
    parser.add_argument("--samples", type=Path, help="Write anonymous, numeric-only benchmark inputs")
    args = parser.parse_args()
    window = tuple(datetime.datetime.fromisoformat(x).timestamp() for x in (args.start, args.end))
    projects = {v["id"]: Path(v["path"]) for v in json.loads((ROOT / "projects.json").read_text(encoding="utf-8-sig"))["projects"]}
    summary = collections.defaultdict(Counter)
    stats = summary["cohort"]
    selected = []
    with subprocess.Popen([str(ADAPTER)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          encoding="utf-8") as proc:
        for directory in [ROOT / "sessions", *sorted((ROOT / "projects").glob("*/sessions"))]:
            metered = collections.defaultdict(list)
            for row in lines(directory.parent / "run-state/usage-log.jsonl", window):
                if row.get("turnId"):
                    metered[row["sessionId"]].append(row)
            for file in sorted(directory.glob("*.events.jsonl")):
                if file.stat().st_mtime < window[0]:
                    continue
                sid = file.name.removesuffix(".events.jsonl")
                matches, calls, diagnostics = {}, set(), 0
                for ev in lines(file, window):
                    item = ev["payload"]
                    if ev["kind"] == "usage" and item.get("tokenReport"):
                        diagnostics += 1
                    if ev["kind"] != "session_message":
                        continue
                    for b in item["message"].get("blocks", []):
                        if b["type"] == "tool_use":
                            calls.add(b["id"])
                        if b["type"] == "tool_result":
                            matches[b["tool_use_id"]] = b
                if not any(b["tool_name"] in TOOLS or b["tool_name"].startswith("Literature") for b in matches.values()):
                    continue
                stats["researchSessions"] += 1
                rows = [r for r in metered[sid] if r.get("role") == "executor"]
                if not rows:
                    continue
                stats["sessions"] += 1
                stats["reports"] += diagnostics
                turns = {x["turnId"] for x in rows}
                stats["turns"] += len(turns)
                stats["toolResults"] += len(matches)
                stats["toolErrors"] += sum(bool(b["is_error"]) for b in matches.values())
                stats["unmatchedCalls"] += len(calls - matches.keys())
                stats["unmatchedResults"] += len(matches.keys() - calls)
                usage(rows, stats)
                usage([r for r in metered[sid] if r.get("role") == "reviewer"], summary["reviewer"])
                if len(rows) >= 30:
                    summary["long"]["sessions"] += 1
                    usage(rows, summary["long"])
                for b in matches.values():
                    name = b["tool_name"]
                    if name in ("bash", "PowerShell", "REPL", "read_file", "read_files", "LiteratureSearch", "DataQuery"):
                        summary["toolCounts"][name] += 1
                        summary["toolErrors"][name] += int(b["is_error"])
                replay(file, window, turns, proc, summary)
                project = projects.get(directory.parent.name)
                choices = []
                for b in matches.values():
                    if b["tool_name"] != "LiteratureSearch" or b["is_error"]:
                        continue
                    raw = papers(project, b)
                    if not raw:
                        continue
                    data = project_rows(raw, len(raw) * 37)
                    summary["artifacts"].update(tables=1, rows=len(data))
                    # Independent reference check over all recovered tables.
                    gold = {r["doi"] for r in data if r["doi"]}
                    response = adapter(proc, mode="query", tool="DataQuery", data=data, input={
                        "source":"sample.json","steps":[{"op":"deduplicate","field":"doi","normalize":"doi"}]})
                    missing = sum(not r["doi"] for r in data)
                    errors = response.get("issueCounts", {})
                    ok = (response.get("rowCount") == len(gold) and errors.get("missingKey", 0) == missing
                          and errors.get("duplicate", 0) == len(data) - len(gold) - missing)
                    summary["artifacts"]["correct"] += int(ok)
                    if 15 <= len(data) <= 180 and len(gold) < len(data):
                        choices.append(data)
                if choices:
                    selected.append(max(choices, key=len))
        proc.stdin.close()
    if args.samples:
        with args.samples.open("x", encoding="utf-8") as f:
            json.dump(sorted(selected, key=len), f, separators=(",", ":"))
    print(json.dumps(dict(summary), indent=2))
    print("Sample sizes:", [len(x) for x in sorted(selected, key=len)])


if __name__ == "__main__":
    main()
