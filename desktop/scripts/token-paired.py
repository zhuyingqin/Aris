"""Explicit paid A/B run on anonymous projections only. No saved conversation text is read."""
import argparse
import collections
import json
import math
import re
import subprocess
import time
from pathlib import Path

BASE = Path(__file__).resolve().parents[2]
BRIDGE = BASE / "desktop/src-tauri/target/debug/examples/memory_eval_bridge"
LOCAL = BASE / "target/debug/examples/token_replay"
MODEL = "deepseek-v4.1-flash"
SYSTEM = """Check independent revisions of a local research table. Only the current revision counts.
Each task requires exactly one tool call, then one concise JSON answer. No prose or Markdown.
Use DataQuery if available, otherwise read_files. Only open sample.json, with no offset or limit.
For read_files pass {"requests":[{"path":"sample.json"}]}. For DataQuery call the indicated step once with source sample.json.
The table is replaced for each new task. Never use earlier numbers or inspect other files."""
DOI = """Count distinct nonempty DOIs, missing DOIs and discarded duplicates. All nonempty DOIs are valid.
If available use one deduplicate step on field doi with normalize doi. Missing and duplicate counts default to zero.
Return {"unique":integer,"missing":integer,"duplicates":integer}."""
GROUP = """For each group, count every row and find the maximum score. Include rows without DOIs.
If available use one aggregate step on field score with group_by ["group"].
Return {"groups":[[group,count,max],...]} sorted by numeric group."""
OUTPUT_LIMIT = 2048
MAX_INPUT = 100000
MAX_REQUESTS = 32
# Peak rates including the managed group. Cap reserves even for failures.
RESERVE = (MAX_INPUT * 2 + OUTPUT_LIMIT * 8) / 1_000_000
RECHECK_INPUT = 64_000
RECHECK_RESERVE = 8 * (RECHECK_INPUT * 2 + OUTPUT_LIMIT * 8) / 1_000_000


def validate(samples):
    if type(samples) is not list or not 1 <= len(samples) <= 8:
        raise ValueError("need 1..8 samples")
    for rows in samples:
        if type(rows) is not list or not 1 <= len(rows) <= 180:
            raise ValueError("unsupported sample size")
        for row in rows:
            if (type(row) is not dict or set(row) != {"doi", "group", "score"}
                    or type(row["doi"]) is not str or not re.fullmatch(r"(?:10\.0000/x[0-9]{4})?", row["doi"])
                    or any(type(row[k]) is not int or not 0 <= row[k] <= 180 for k in ["group", "score"])):
                raise ValueError("not an anonymous projection")


def run_json(binary, *args, item=None):
    result = subprocess.run([str(binary), *map(str, args)], text=True, encoding="utf-8",
                            input=json.dumps(item) + "\n" if item else None,
                            capture_output=True, check=True, timeout=150)
    return json.loads(result.stdout)


def price(path):
    # The desktop owns refresh-session rotation. A separate evaluation
    # process must never bootstrap, refresh or clear a managed login.
    rates = json.loads(path.read_text(encoding="utf-8-sig"))
    now = time.time() * 1000
    if not (rates.get("fetchedAt", 0) <= now < rates.get("validUntil", 0)):
        raise RuntimeError("fresh price unavailable")
    live = next(p for p in rates["models"] if p["model"] == MODEL)
    for p in [rates["peakBaseline"], live]:
        if (p["billing"] != "tokens" or p["model"] != MODEL or
                not all(isinstance(p.get(k), (float, int)) and 0 <= p[k] <= cap for k, cap in
                        [("inputRate", 2), ("cacheReadRate", 2), ("cacheCreationRate", 2), ("outputRate", 8)])):
            raise RuntimeError("outside price bounds")
    return {key: live.get(key) for key in ("model", "billing", "tier", "inputRate", "outputRate",
                                           "cacheReadRate", "cacheCreationRate")}


def recheck_peak(path, samples):
    """Narrow repeat of a completed three-case routing run. Historical estimate only."""
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8-sig").splitlines()]
    header = rows[0]
    expected = {"model":MODEL, "tier":"peak", "billing":"tokens", "inputRate":2,
                "cacheCreationRate":2, "cacheReadRate":0.04, "outputRate":8}
    scores = {(r["case"], r["arm"]) for r in rows if r["kind"] == "score" and r["used"] and r["correct"]}
    if (header.get("kind") != "start" or not header.get("routed") or header.get("guided")
            or header.get("model") != MODEL or header.get("rates") != expected
            or not 0 <= time.time() - header["start"] < 86400
            or header["sizes"] != list(map(len, samples)) or len(samples) != 3
            or scores != {(i, a) for i in (1, 2, 3) for a in ("baseline", "optimized")}):
        raise ValueError("need a matching completed routing run at the known peak within 24h")
    return {**expected, "source":"historical-estimate", "observedAt":header["start"]}


def answer(rows, task):
    if task == "doi":
        ids = [x["doi"] for x in rows if x["doi"]]
        return dict(unique=len(set(ids)), missing=len(rows)-len(ids), duplicates=len(ids)-len(set(ids)))
    groups = collections.defaultdict(list)
    for row in rows:
        groups[row["group"]].append(row["score"])
    return {"groups": [[k, len(v), max(v)] for k, v in sorted(groups.items())]}


def message(role, text):
    return {"role": role, "blocks": [{"type": "text", "text": text}]}


def check(text, gold):
    try:
        result = json.loads(re.sub(r"^```(?:json)?\s*|\s*```$", "", text.strip()))
        return result == gold and "true" not in json.dumps(result) and "false" not in json.dumps(result)
    except ValueError:
        return False


def match_charges(path, billing_file):
    events = [json.loads(s) for s in path.read_text(encoding="utf-8").splitlines()]
    table = json.loads(billing_file.read_text(encoding="utf-8-sig"))
    bills = [{"at":r["createdAt"],"prompt":r["promptTokens"],"output":r["completionTokens"],
              "quota":r["quota"]} for r in table["items"] if r["model"] == events[0]["model"]]
    hits = 0
    totals = collections.Counter()
    for item in events:
        if item.get("kind") != "response":
            continue
        candidates = [r for r in bills if item["sent"]-2 <= r["at"] <= item["received"]+2
                      and r["prompt"] == item["prompt"] and r["output"] == item["output"]]
        if len(candidates) != 1:
            continue
        row = candidates[0]
        bills.remove(row)
        hits += 1
        totals[item["arm"]] += row["quota"]
        print(json.dumps({"kind":"charge","request":item["request"],"quota":row["quota"]}))
    print(json.dumps({"matched": hits, "quota": totals, "otherRows":len(bills)}))


def task_spec(i, routed):
    task = "doi" if i % 2 == 0 else "group"
    prompt = DOI if task == "doi" else GROUP
    system = SYSTEM
    if routed:
        # Same prompt for both arms. Allow the model to select either
        # read-only method if the shared chat router makes it visible.
        system = """Work on successive independent revisions of a research table.
Use exactly one read-only tool call per task, followed by one JSON answer without prose.
Only read_files and DataQuery may be executed. Choose among those available to you.
For read_files request only sample.json with no offset or limit. Source fields are doi, group, score.
Every task has a fresh sample.json. Do not reuse earlier values."""
        description = ("按 DOI 去重，统计非空 DOI 的唯一数、缺失数、丢弃的重复数。所有非空 DOI 均有效。"
                       if task == "doi" else
                       "按 group 分组统计，每组给出记录数和 score 最大值。包含缺失 DOI 的记录，按组编号升序。")
        prompt = description + "\n" + prompt.splitlines()[-1]
    return task, system, f"Revision {i+1} of sample.json. " + prompt


def visible(text, previous, optimized, rows=None, compact=False, previous_system_hint=False):
    plan = run_json(LOCAL, item=dict(mode="route", text=text, previous=previous,
                                     previousSystemHint=previous_system_hint,
                                     optimized=optimized, model=MODEL, data=rows, compact=compact))
    offered = plan["tools"]
    if not any(t["name"] in ("read_files", "DataQuery") for t in offered):
        raise ValueError("no authorized tool available")
    return offered, plan["hint"], plan.get("systemHint"), plan["direct"]


def continuity(previous, request):
    """Compare logical requests locally. Never log the schemas or messages."""
    if previous is None:
        return {}
    tools = previous["tools"]
    common = 0
    for old, new in zip(tools, request["tools"]):
        if old != new:
            break
        common += 1
    messages = previous["messages"]
    return dict(commonTools=common, priorTools=len(tools),
                appendOnly=(tools == request["tools"] and previous["system"] == request["system"]
                            and messages == request["messages"][:len(messages)]
                            and len(messages) < len(request["messages"])))


def trial(samples, path, budget, routed=False, guided=False, prices=None, recheck_from=None, compact=False):
    validate(samples)
    if guided and not routed:
        raise ValueError("guidance requires chat routing")
    if recheck_from and (prices or not guided or len(samples) != 3):
        raise ValueError("a peak recheck is limited to three guided tasks")
    max_input = RECHECK_INPUT if recheck_from else MAX_INPUT
    max_requests = (2 if guided else 4) * len(samples)
    reserved = max_requests * (RECHECK_RESERVE if recheck_from else RESERVE)
    if not (0 < budget <= 10) or reserved > budget:
        raise RuntimeError("reserved charges exceed budget")
    if path.exists():
        raise FileExistsError("choose a new log for each run")
    rates = recheck_peak(recheck_from, samples) if recheck_from else price(prices)
    if not run_json(BRIDGE, "--describe").get("model"):
        raise RuntimeError("desktop model unavailable")
    if not routed:
        specs = {t["name"]: t for t in run_json(BRIDGE, "--tool-specs")}
    start = int(time.time())
    count = 0
    chats = {"baseline": [], "optimized": []} if routed else {"read_files": [], "DataQuery": []}
    if guided:
        chats = {"optimized": []}
    previous = {arm: [] for arm in chats}
    previous_system_hint = {arm: False for arm in chats}
    last_request = {}
    with path.open("x", encoding="utf-8") as log:
        def write(**entry):
            line = json.dumps(entry)
            print(line, flush=True)
            print(line, file=log, flush=True)

        write(kind="start", start=start, model=MODEL, budget=budget, routed=routed, guided=guided, reserved=reserved,
              rates=rates, sizes=[len(r) for r in samples], compact=compact)
        for i, rows in enumerate(samples):
            task, system, prompt = task_spec(i, routed)
            gold = answer(rows, task)
            order = list(chats)
            if i % 4 in (1, 2):
                order.reverse()
            for arm in order:
                history = chats[arm]
                anchor = len(history)
                history.append(message("user", prompt))
                offered, hint, system_hint, direct = (
                    visible(prompt, previous[arm], arm == "optimized", rows, compact, previous_system_hint[arm])
                    if routed else ([specs[arm]], None, None, False))
                previous[arm] = [t["name"] for t in offered]
                previous_system_hint[arm] = bool(system_hint)
                tool = None
                used = False
                correct = False
                for step in range(2):
                    # Mirror runtime.attach_turn_context, leaving stored history unchanged.
                    messages = history.copy()
                    if hint:
                        messages[anchor] = {"role":"user", "blocks":[
                            *history[anchor]["blocks"], {"type":"text","text":hint}]}
                    request = {"id":f"paired-{start}-{arm}", "system":[system, system_hint] if system_hint else [system],
                               "messages":messages, "tools":offered,
                               "max_tokens":OUTPUT_LIMIT, "model":MODEL}
                    # ASCII JSON bytes plus a generous envelope/format reserve.
                    if len(json.dumps(request).encode())+8192 > max_input or count >= min(max_requests, MAX_REQUESTS):
                        raise RuntimeError("per-request limit reached")
                    sent = int(time.time())
                    count += 1
                    write(kind="reserved", request=count, case=i+1, arm=arm, sent=sent)
                    result = run_json(BRIDGE, item=request)
                    if not result.get("usage"):
                        reason = re.findall(r"\b[45][0-9]{2}\b",str(result.get("error","")))
                        write(kind="unmetered", request=count, status=reason[:1])
                        raise RuntimeError("unmetered call, stopped without retries")
                    u = result["usage"]
                    prompt_tokens = sum(u[k] for k in ["input_tokens","cache_read_input_tokens","cache_creation_input_tokens"])
                    write(kind="response", case=i+1, request=count, task=task, arm=arm, step=step, sent=sent,
                          received=int(time.time()), prompt=prompt_tokens, output=u["output_tokens"],
                          cached=u["cache_read_input_tokens"], cacheWrite=u["cache_creation_input_tokens"],
                          ms=result["elapsed_ms"], toolCalls=len(result["tool_uses"]),
                          **continuity(last_request.get(arm), request))
                    last_request[arm] = request
                    if prompt_tokens > max_input or u["output_tokens"] > OUTPUT_LIMIT:
                        raise RuntimeError("observed token count exceeds reserve")
                    calls = result["tool_uses"]
                    if step == 0 and len(calls)==1 and calls[0]["name"] in previous[arm] and calls[0]["name"] in ("read_files","DataQuery"):
                        call = calls[0]
                        tool = call["name"]
                        try:
                            params = json.loads(call["input"])
                        except ValueError:
                            break
                        data = run_json(LOCAL, item={"mode":"query","tool":tool,"data":rows,"input":params,
                                                     "compact":compact})
                        if "error" in data or (tool == "read_files" and data.get("succeeded") != 1):
                            break
                        used = True
                        history.extend([{"role":"assistant","blocks":[dict(type="tool_use", **call)]},
                                        {"role":"tool","blocks":[{"type":"tool_result","tool_name":tool,
                                         "tool_use_id":call["id"],"is_error":False,"output":json.dumps(data, separators=(",", ":"))}]}])
                    else:
                        correct = used and not calls and check(result["text"], gold)
                        history.append(message("assistant", result["text"] or "invalid answer"))
                        break
                write(kind="score", case=i+1, task=task, arm=arm, used=used, correct=correct,
                      tool=tool, catalog=len(offered), queryVisible="DataQuery" in previous[arm],
                      hinted=bool(hint or system_hint), systemHint=bool(system_hint), direct=direct)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("log", type=Path)
    parser.add_argument("--samples", type=Path)
    parser.add_argument("--paid-budget-usd", type=float)
    parser.add_argument("--charges", type=Path, help="Local NewApiUsageLogPage JSON for offline reconciliation")
    pricing = parser.add_mutually_exclusive_group()
    pricing.add_argument("--prices", type=Path, help="Fresh local ModelPricingCatalog JSON with a peak baseline")
    pricing.add_argument("--recheck-from", type=Path, help="Repeat 3 guided cases using a recent peak routing log and 8x reserve")
    parser.add_argument("--routed", action="store_true", help="Repeat on small, median and largest samples using chat routing")
    parser.add_argument("--compact-json", action="store_true", help="Use identical records without indentation in both routing and tool execution")
    parser.add_argument("--guided", action="store_true", help="Only the optimized arm with the actual chat routing hint")
    args = parser.parse_args()
    if args.charges:
        match_charges(args.log, args.charges)
    elif args.samples and (args.prices or args.recheck_from) and args.paid_budget_usd and math.isfinite(args.paid_budget_usd):
        samples = json.loads(args.samples.read_text(encoding="utf-8"))
        validate(samples)
        if args.routed:
            if len(samples) < 3:
                parser.error("need three samples for the routing check")
            samples = [samples[0], samples[(len(samples)-1)//2], samples[-1]]
        trial(samples, args.log, args.paid_budget_usd, args.routed, args.guided, args.prices,
              args.recheck_from, args.compact_json)
    else:
        parser.error("provide --charges, or --samples, --prices/--recheck-from and an explicit --paid-budget-usd")
