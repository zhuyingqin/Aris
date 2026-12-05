"""SuperARIS team ledger for SomniQ, standard library only.

A native take on SuperARIS (https://github.com/wanshuiyin/SuperARIS): one
main agent (the conversation) keeps a persistent team of roles, registers
each piece of delegated work before dispatching it, receives reports and
result-file changes, checks the evidence itself, and only then closes the
wait. The ledger lives in the project under `.aris/team/`, so it survives
restarts and can be read and edited by hand.

What it is NOT: a scientific state machine. A report or a changed file is a
signal to inspect; acceptance stays with the original skill's gate and the
independent reviewer.

SomniQ starts this file as a stdio MCP server (see cordis.patch.yml). Every
line on stdin is one JSON-RPC message, every reply one line on stdout.
Updates for the conversation are appended to the outbox SomniQ names in
SOMNIQ_PLUGIN_EVENTS (the package's panel declares chat.events).

Tools:
  team_status       roles, waits, new evidence, recent reports and memory
  team_set_role     record who holds a role (this chat, a sub-agent, a work task, a person)
  team_watch        register a wait before dispatching work
  team_report       a worker (or main, for it) reports completed/failed/blocked/reply
  team_check        reconcile: what changed since main last looked, then mark it seen
  team_acknowledge  close a wait once the evidence was checked
  team_remember     append a correction/decision/delivery/failure/handoff to existing notes
"""

from contextlib import contextmanager
from datetime import datetime
import json
import os
import re
import sys
import time
import uuid

SERVER_NAME = "superaris-team"
SERVER_VERSION = "0.1.0"

ROOT = os.path.realpath(os.environ.get("SOMNIQ_WORKSPACE_ROOT") or os.getcwd())
LEDGER = os.path.join(ROOT, ".aris", "team")
OUTBOX = os.environ.get("SOMNIQ_PLUGIN_EVENTS")

ROLES = ("main", "engineer", "writer")
OWNERS = ("main-conversation", "sub-agent", "work-task", "human", "external")
OUTCOMES = ("completed", "failed", "blocked", "reply")
MEMORY_KINDS = ("correction", "decision", "delivery", "failure", "handoff")
ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$")
ROLE = re.compile(r"^[a-z][a-z0-9_-]{0,31}$")
MAX_TEXT = 2000
MAX_OUTBOX_DATA_BYTES = 14 * 1024
RECENT = 20
PROTECTED_TOP_DIRS = frozenset({".git", ".somniq", ".aris"})
LOCK_STALE_SECONDS = 30.0
LOCK_TIMEOUT_SECONDS = 5.0


# ---------------------------------------------------------------- files

def now():
    return datetime.now().astimezone().isoformat(timespec="milliseconds")


@contextmanager
def ledger_lock():
    """Cross-process advisory lock around read-modify-write ledger operations."""
    os.makedirs(LEDGER, exist_ok=True)
    lock_path = os.path.join(LEDGER, ".lock")
    deadline = time.monotonic() + LOCK_TIMEOUT_SECONDS
    fd = None
    while True:
        try:
            fd = os.open(lock_path, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            os.write(fd, f"{os.getpid()}\n".encode("ascii"))
            os.close(fd)
            fd = None
            break
        except FileExistsError:
            try:
                if time.time() - os.path.getmtime(lock_path) > LOCK_STALE_SECONDS:
                    os.unlink(lock_path)
                    continue
            except OSError:
                pass
            if time.monotonic() >= deadline:
                raise TimeoutError("timed out waiting for .aris/team/.lock")
            time.sleep(0.02)
        finally:
            if fd is not None:
                try:
                    os.close(fd)
                except OSError:
                    pass
    try:
        yield
    finally:
        try:
            os.unlink(lock_path)
        except OSError:
            pass


def inside(path, must_exist=False, allow_dir=False, allow_internal=True):
    if not isinstance(path, str) or not path.strip():
        raise ValueError("a project-relative path is required")
    raw = path.strip()
    if os.path.isabs(raw) or os.path.splitdrive(raw)[0]:
        raise ValueError(f"{path} must be a project-relative path, not an absolute path")
    candidate = os.path.realpath(os.path.join(ROOT, raw))
    try:
        common = os.path.commonpath([ROOT, candidate])
    except ValueError:
        raise ValueError(f"{path} is outside the project") from None
    if common != ROOT:
        raise ValueError(f"{path} is outside the project")
    relative = os.path.relpath(candidate, ROOT).replace(os.sep, "/")
    if not allow_dir and (relative in (".", "") or os.path.isdir(candidate)):
        raise ValueError(f"{path} must be a file path, not a directory")
    if not allow_internal:
        parts = relative.split("/")
        first = parts[0].lower() if parts else ""
        base = parts[-1].lower() if parts else ""
        if first in PROTECTED_TOP_DIRS or base == ".env" or base.startswith(".env."):
            raise ValueError(f"refusing to write notes into protected path {relative}")
    if must_exist and not os.path.isfile(candidate):
        raise ValueError(f"{path} does not exist; create it first")
    return candidate


def rel(path):
    return os.path.relpath(path, ROOT).replace(os.sep, "/")


def fingerprint(path):
    try:
        stat = os.stat(path)
        return [stat.st_mtime_ns, stat.st_size]
    except OSError:
        return None


def read_json(path, default):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            return json.load(handle)
    except (OSError, ValueError):
        return default


def write_json(path, value):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    temporary = f"{path}.{os.getpid()}.{uuid.uuid4().hex[:8]}.tmp"
    try:
        with open(temporary, "w", encoding="utf-8") as handle:
            json.dump(value, handle, ensure_ascii=False, indent=1)
        for attempt in range(5):
            try:
                os.replace(temporary, path)
                return
            except PermissionError:
                if attempt == 4:
                    raise
                time.sleep(0.02 * (attempt + 1))
    finally:
        if os.path.exists(temporary):
            try:
                os.unlink(temporary)
            except OSError:
                pass


def text(value, name, limit=MAX_TEXT, required=True):
    if value is None and not required:
        return None
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{name} is required")
    value = value.strip()
    if len(value) > limit:
        raise ValueError(f"{name} takes at most {limit} characters")
    return value


def single_line(value):
    return re.sub(r"[\r\n]+", " ", value).strip()


def team_path():
    return os.path.join(LEDGER, "team.json")


def handle_path(identifier):
    if not isinstance(identifier, str) or not ID.match(identifier):
        raise ValueError("id must be a simple name: letters, digits, _ and -, up to 64")
    return os.path.join(LEDGER, "handles", identifier + ".json")


def report_dir(identifier):
    if not isinstance(identifier, str) or not ID.match(identifier):
        raise ValueError("id must be a simple name: letters, digits, _ and -, up to 64")
    return os.path.join(LEDGER, "reports", identifier)


def reports_of(identifier):
    try:
        folder = report_dir(identifier)
        names = sorted(name for name in os.listdir(folder) if name.endswith(".json"))
    except (OSError, ValueError):
        return []
    return [os.path.join(folder, name) for name in names]


def next_report_number(identifier):
    highest = 0
    for path in reports_of(identifier):
        stem = os.path.splitext(os.path.basename(path))[0]
        if stem.isdigit():
            highest = max(highest, int(stem))
    return highest + 1


def handles():
    folder = os.path.join(LEDGER, "handles")
    try:
        names = sorted(name for name in os.listdir(folder) if name.endswith(".json"))
    except OSError:
        return []
    result_handles = []
    for name in names:
        value = read_json(os.path.join(folder, name), None)
        if not isinstance(value, dict):
            continue
        identifier = value.get("id")
        if not isinstance(identifier, str) or not ID.match(identifier):
            continue
        result_handles.append(value)
    return result_handles


def safe_tracked_path(name):
    try:
        return inside(name, must_exist=False, allow_dir=False, allow_internal=True)
    except ValueError:
        return None


def post(title, message, data=None):
    """An update for the conversation; best effort, never fails a tool."""
    if not OUTBOX:
        return False
    line = {"title": single_line(title)[:120], "text": message[:MAX_TEXT]}
    if data is not None:
        encoded = json.dumps(data, ensure_ascii=False).encode("utf-8")
        if len(encoded) <= MAX_OUTBOX_DATA_BYTES:
            line["data"] = data
    try:
        parent = os.path.dirname(OUTBOX)
        if parent:
            os.makedirs(parent, exist_ok=True)
        with open(OUTBOX, "a", encoding="utf-8") as handle:
            handle.write(json.dumps(line, ensure_ascii=False) + "\n")
        return True
    except OSError:
        return False


def signal(handle, report_files=None):
    """What is new for a wait since main last looked."""
    files = report_files if report_files is not None else reports_of(handle["id"])
    seen = set(handle.get("reports_seen") or [])
    new_reports = [rel(path) for path in files if rel(path) not in seen]
    changed = []
    raw_paths = handle.get("paths")
    if isinstance(raw_paths, dict):
        for name, mark in raw_paths.items():
            resolved = safe_tracked_path(name)
            if resolved is not None and fingerprint(resolved) != mark:
                changed.append(name)
    return new_reports, changed


# ---------------------------------------------------------------- tools

def team_status(arguments):
    team = read_json(team_path(), {"roles": {}})
    if not isinstance(team, dict):
        team = {"roles": {}}
    waits, notices, reports = [], [], []
    all_handles = handles()
    for handle in all_handles:
        active = bool(handle.get("active", True))
        files = reports_of(handle["id"])
        last = None
        for path in files:
            value = read_json(path, None)
            if isinstance(value, dict):
                reports.append({**value, "file": rel(path)})
                last = value
        new_reports, changed = signal(handle, files) if active else ([], [])
        if not active:
            state = "closed"
        elif last and last.get("outcome") in ("blocked", "failed"):
            state = "blocked"
        elif new_reports or changed:
            state = "new-evidence"
        else:
            state = "waiting"
        entry = {
            "id": handle["id"], "active": active,
            "owner_role": handle.get("owner_role"), "worker_role": handle.get("worker_role"),
            "wait_for": handle.get("wait_for"), "next": handle.get("next"),
            "record": handle.get("record"), "deliverables": handle.get("deliverables", []),
            "created": handle.get("created"), "closed": handle.get("closed"),
            "evidence": handle.get("evidence"),
            "new_reports": new_reports, "changed_files": changed, "last_report": last,
            "state": state,
        }
        waits.append(entry)
        # A result file changed while nobody reported it: tell the conversation once per change.
        if active and changed:
            mark = {}
            for name in changed:
                resolved = safe_tracked_path(name)
                if resolved is not None:
                    mark[name] = fingerprint(resolved)
            if handle.get("notified_paths") != mark:
                if post(f"{handle['id']}: result files changed",
                        f"Registered files changed: {', '.join(changed)}. Inspect them against the original check before acknowledging.",
                        {"handle": handle["id"], "changed": changed[:20]}):
                    notices.append(handle["id"])
                    try:
                        with ledger_lock():
                            latest = read_json(handle_path(handle["id"]), None)
                            if isinstance(latest, dict) and latest.get("active", True):
                                latest["notified_paths"] = mark
                                write_json(handle_path(handle["id"]), latest)
                    except (OSError, TimeoutError, ValueError):
                        pass
    reports.sort(key=lambda item: (str(item.get("time", "")), str(item.get("file", ""))))
    memory = []
    try:
        with open(os.path.join(LEDGER, "memory.jsonl"), "r", encoding="utf-8") as handle:
            for line in handle:
                if not line.strip():
                    continue
                try:
                    item = json.loads(line)
                    if isinstance(item, dict):
                        memory.append(item)
                except ValueError:
                    continue
        memory = memory[-RECENT:]
    except OSError:
        memory = []
    return {
        "project": ROOT, "ledger": rel(LEDGER),
        "roles": team.get("roles", {}),
        "waits": waits,
        "reports": reports[-RECENT:],
        "memory": memory,
        "posted_notices": notices,
        "counts": {
            "waiting": sum(1 for w in waits if w["state"] == "waiting"),
            "new_evidence": sum(1 for w in waits if w["state"] == "new-evidence"),
            "blocked": sum(1 for w in waits if w["state"] == "blocked"),
            "closed": sum(1 for w in waits if w["state"] == "closed"),
        },
    }


def team_set_role(arguments):
    role = arguments.get("role")
    if not isinstance(role, str) or not ROLE.match(role):
        raise ValueError("role is a short lowercase name such as main, engineer or writer")
    owner = arguments.get("owner")
    if owner not in OWNERS:
        raise ValueError(f"owner is one of {', '.join(OWNERS)}")
    entry = {
        "owner": owner,
        "model": text(arguments.get("model"), "model", 120, required=False),
        "scope": text(arguments.get("scope"), "scope", 500, required=False),
        "session": text(arguments.get("session"), "session", 200, required=False),
        "notes": text(arguments.get("notes"), "notes", MAX_TEXT, required=False),
        "updated": now(),
    }
    clean = {key: value for key, value in entry.items() if value is not None}
    with ledger_lock():
        team = read_json(team_path(), {"roles": {}})
        if not isinstance(team, dict):
            team = {"roles": {}}
        team.setdefault("roles", {})[role] = clean
        write_json(team_path(), team)
    return {"role": role, **clean}


def team_watch(arguments):
    identifier = arguments.get("id")
    path = handle_path(identifier)
    owner_role = arguments.get("owner_role") or "main"
    worker_role = arguments.get("worker_role")
    for value in (owner_role, worker_role):
        if value is not None and (not isinstance(value, str) or not ROLE.match(value)):
            raise ValueError("roles are short lowercase names such as main, engineer or writer")
    record = arguments.get("record")
    record_path = inside(record, must_exist=True, allow_dir=False) if record else None
    deliverables = arguments.get("deliverables") or []
    if not isinstance(deliverables, list) or not deliverables or len(deliverables) > 20:
        raise ValueError("deliverables lists 1..20 project-relative result files")
    paths = {}
    for item in deliverables:
        resolved = inside(item, must_exist=False, allow_dir=False)
        paths[rel(resolved)] = fingerprint(resolved)
    value = {
        "id": identifier, "owner_role": owner_role, "worker_role": worker_role,
        "record": rel(record_path) if record_path else None,
        "deliverables": list(paths), "wait_for": text(arguments.get("wait_for"), "wait_for", 500),
        "next": text(arguments.get("next"), "next", 500, required=False),
        "paths": paths, "reports_seen": [], "active": True, "created": now(),
    }
    with ledger_lock():
        if os.path.exists(path):
            raise ValueError("this id is already registered; keep its reports and use a new id for new work")
        write_json(path, value)
    return value


def team_report(arguments):
    identifier = arguments.get("id")
    outcome = arguments.get("outcome")
    if outcome not in OUTCOMES:
        raise ValueError(f"outcome is one of {', '.join(OUTCOMES)}")
    message = text(arguments.get("message"), "message")
    by_arg = text(arguments.get("by"), "by", 64, required=False)
    with ledger_lock():
        handle = read_json(handle_path(identifier), None)
        if not isinstance(handle, dict) or not handle.get("active", True):
            raise ValueError("no active registered wait with this id")
        folder = report_dir(identifier)
        os.makedirs(folder, exist_ok=True)
        number = next_report_number(identifier)
        value = {"id": identifier, "outcome": outcome, "message": message,
                 "by": by_arg or handle.get("worker_role"),
                 "time": now(), "acceptance": "not_evaluated"}
        destination = os.path.join(folder, f"{number:04d}.json")
        write_json(destination, value)
    posted = post(f"{identifier}: {outcome}", message, {"handle": identifier, "report": rel(destination)})
    return {**value, "report": rel(destination), "posted_to_conversation": posted}


def team_check(arguments):
    only = arguments.get("id")
    if only is not None:
        handle_path(only)
    found = []
    with ledger_lock():
        for handle in handles():
            if not handle.get("active", True) or (only and handle["id"] != only):
                continue
            new_reports, changed = signal(handle)
            if not new_reports and not changed:
                continue
            found.append({
                "id": handle["id"],
                "new_reports": [dict(read_json(os.path.join(ROOT, path), {}), file=path) for path in new_reports],
                "changed_files": changed,
                "wait_for": handle.get("wait_for"),
                "record": handle.get("record"),
                "next_authorized": handle.get("next"),
                "check": ("Read the actual files and replies, apply the original task's acceptance gate, "
                          "and continue only the next already authorized step. A report or changed file is not acceptance. "
                          "Acknowledge only when no longer waiting."),
            })
            handle["reports_seen"] = sorted(set(handle.get("reports_seen") or []) | set(new_reports))
            refreshed = {}
            for name in (handle.get("paths") or {}):
                resolved = safe_tracked_path(name)
                if resolved is not None:
                    refreshed[name] = fingerprint(resolved)
            handle["paths"] = refreshed
            handle["notified_paths"] = None
            handle["checked"] = now()
            write_json(handle_path(handle["id"]), handle)
    return {"new_evidence": found, "nothing_new": not found}


def team_acknowledge(arguments):
    identifier = arguments.get("id")
    path = handle_path(identifier)
    evidence = rel(inside(arguments.get("evidence"), must_exist=True, allow_dir=False))
    note = text(arguments.get("note"), "note", 500, required=False)
    with ledger_lock():
        handle = read_json(path, None)
        if not isinstance(handle, dict) or not handle.get("active", True):
            raise ValueError("no active registered wait with this id")
        handle.update({"active": False, "closed": now(), "evidence": evidence, "note": note})
        write_json(path, handle)
    return {"id": identifier, "closed": handle["closed"], "evidence": evidence,
            "reminder": "Closing the wait records that main checked the evidence; it is not a scientific PASS."}


def team_remember(arguments):
    destination = inside(arguments.get("file"), must_exist=True, allow_dir=False, allow_internal=False)
    kind = arguments.get("kind")
    if kind not in MEMORY_KINDS:
        raise ValueError(f"kind is one of {', '.join(MEMORY_KINDS)}")
    scope = single_line(text(arguments.get("scope"), "scope", 200))
    body = single_line(text(arguments.get("text"), "text"))
    source = arguments.get("source")
    source = rel(inside(source, must_exist=False, allow_dir=False)) if source else None
    expected = arguments.get("expected_mtime_ns")
    with ledger_lock():
        current_fp = fingerprint(destination)
        if expected is not None and current_fp and current_fp[0] != expected:
            raise ValueError("the file changed since you read it; read it again before appending")
        needs_leading_newline = False
        size = os.path.getsize(destination)
        if size > 0:
            with open(destination, "rb") as probe:
                probe.seek(-1, os.SEEK_END)
                needs_leading_newline = probe.read(1) != b"\n"
        timestamp = now()
        line = f"- [{timestamp}] {kind} ({scope}): {body}" + (f" (source: {source})" if source else "")
        with open(destination, "a", encoding="utf-8") as handle:
            handle.write(("\n" if needs_leading_newline else "") + line + "\n")
        event = {"time": timestamp, "kind": kind, "scope": scope, "text": body, "file": rel(destination), "source": source}
        os.makedirs(LEDGER, exist_ok=True)
        with open(os.path.join(LEDGER, "memory.jsonl"), "a", encoding="utf-8") as handle:
            handle.write(json.dumps(event, ensure_ascii=False) + "\n")
    return event


STRING = {"type": "string"}
TOOLS = {
    "team_status": {
        "description": "The team ledger: roles, every registered wait with its state (waiting, new-evidence, blocked, closed), recent reports and memory events. Read-only apart from posting one notice per unreported result-file change.",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
        "handler": team_status,
    },
    "team_set_role": {
        "description": "Record who holds a team role: main (this conversation), engineer, writer, or a custom role. owner says how it runs: main-conversation, sub-agent (spawn_agent), work-task (a background task), human or external.",
        "inputSchema": {"type": "object", "properties": {
            "role": STRING, "owner": {"type": "string", "enum": list(OWNERS)},
            "model": STRING, "scope": {"type": "string", "description": "Its exclusive writing area and responsibilities."},
            "session": {"type": "string", "description": "A sub-agent id, task id or person, when known."},
            "notes": STRING,
        }, "required": ["role", "owner"], "additionalProperties": False},
        "handler": team_set_role,
    },
    "team_watch": {
        "description": "Register a wait BEFORE dispatching delegated work: its id, the result files it should produce, what main waits for and the next already-authorized step. The worker later calls team_report with the same id.",
        "inputSchema": {"type": "object", "properties": {
            "id": STRING, "owner_role": STRING, "worker_role": STRING,
            "record": {"type": "string", "description": "An existing task record file, e.g. notes/WORK.md."},
            "deliverables": {"type": "array", "items": STRING, "description": "Project-relative result files."},
            "wait_for": STRING, "next": STRING,
        }, "required": ["id", "deliverables", "wait_for"], "additionalProperties": False},
        "handler": team_watch,
    },
    "team_report": {
        "description": "Report on a registered wait: completed, failed, blocked or reply, with a short message naming the actual output. The conversation receives it as a plugin update. A report is a signal, not acceptance.",
        "inputSchema": {"type": "object", "properties": {
            "id": STRING, "outcome": {"type": "string", "enum": list(OUTCOMES)}, "message": STRING, "by": STRING,
        }, "required": ["id", "outcome", "message"], "additionalProperties": False},
        "handler": team_report,
    },
    "team_check": {
        "description": "Reconcile: for active waits (or one id), list new reports and changed result files since main last looked, then mark them seen. Use it before repeating any write or paid call after a disconnect.",
        "inputSchema": {"type": "object", "properties": {"id": STRING}, "additionalProperties": False},
        "handler": team_check,
    },
    "team_acknowledge": {
        "description": "Close a wait once main checked its evidence: evidence names an existing project file (e.g. the updated task record). Not a scientific PASS.",
        "inputSchema": {"type": "object", "properties": {"id": STRING, "evidence": STRING, "note": STRING},
                        "required": ["id", "evidence"], "additionalProperties": False},
        "handler": team_acknowledge,
    },
    "team_remember": {
        "description": "Append one project-memory event (correction, decision, delivery, failure, handoff) to an EXISTING notes file, e.g. notes/PROGRESS.md, and to the team ledger. It records what you supply; it does not verify it.",
        "inputSchema": {"type": "object", "properties": {
            "file": STRING, "kind": {"type": "string", "enum": list(MEMORY_KINDS)}, "scope": STRING, "text": STRING,
            "source": STRING, "expected_mtime_ns": {"type": "integer"},
        }, "required": ["file", "kind", "scope", "text"], "additionalProperties": False},
        "handler": team_remember,
    },
}


# ---------------------------------------------------------------- protocol

def result(request_id, value):
    return {"jsonrpc": "2.0", "id": request_id, "result": value}


def error(request_id, code, message):
    return {"jsonrpc": "2.0", "id": request_id, "error": {"code": code, "message": message}}


def handle(message):
    if not isinstance(message, dict):
        return error(None, -32600, "Invalid Request: expected JSON object")
    request_id = message.get("id")
    if request_id is None:
        return None
    method = message.get("method")
    params = message.get("params")
    if params is None:
        params = {}
    elif not isinstance(params, dict):
        return error(request_id, -32602, "Invalid params: expected JSON object")
    if method == "initialize":
        return result(request_id, {
            "protocolVersion": params.get("protocolVersion", "2025-03-26"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION},
        })
    if method == "ping":
        return result(request_id, {})
    if method == "tools/list":
        return result(request_id, {"tools": [
            {"name": name, "description": tool["description"], "inputSchema": tool["inputSchema"]}
            for name, tool in TOOLS.items()
        ]})
    if method == "tools/call":
        name = params.get("name")
        tool = TOOLS.get(name)
        if tool is None:
            return error(request_id, -32602, f"Unknown tool: {name}")
        arguments = params.get("arguments")
        if arguments is None:
            arguments = {}
        elif not isinstance(arguments, dict):
            return result(request_id, {"content": [{"type": "text", "text": "ValueError: arguments must be a JSON object"}], "isError": True})
        try:
            value = tool["handler"](arguments)
        except Exception as exc:  # A tool's failure is its answer, not the server's.
            return result(request_id, {"content": [{"type": "text", "text": f"{type(exc).__name__}: {exc}"}], "isError": True})
        body = json.dumps(value, ensure_ascii=False, indent=1)
        return result(request_id, {"content": [{"type": "text", "text": body}], "structuredContent": value, "isError": False})
    return error(request_id, -32601, f"Method not found: {method}")


def main():
    for raw in iter(sys.stdin.buffer.readline, b""):
        line = raw.decode("utf-8", "replace").strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except json.JSONDecodeError as exc:
            print(f"invalid JSON-RPC line: {exc}", file=sys.stderr, flush=True)
            continue
        reply = handle(message)
        if reply is not None:
            sys.stdout.buffer.write((json.dumps(reply, ensure_ascii=False) + "\n").encode("utf-8"))
            sys.stdout.buffer.flush()


if __name__ == "__main__":
    main()
