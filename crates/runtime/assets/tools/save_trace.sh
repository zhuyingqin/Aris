#!/usr/bin/env bash
# save_trace.sh — Save a reviewer call trace to .aris/traces/
# Part of the ARIS Review Tracing Protocol (shared-references/review-tracing.md).
#
# Policy C (forensic helper). SKILL callers resolve this script through the
# chain in `shared-references/integration-contract.md` §2 and run
# `bash "$TRACE_HELPER" --skill ... --purpose ... --model ...`. Do not hard-code
# `bash tools/save_trace.sh` from a SKILL.
#
# Usage:
#   bash save_trace.sh \
#     --skill "auto-review-loop" \
#     --purpose "round-1-review" \
#     --model "<reviewer model actually used>" \
#     --prompt-file /tmp/prompt.txt \
#     --response-file /tmp/response.txt
#
# Inline content works too: --prompt "..." --response "...".
# Optional: --tool (default LlmReview), --status ok|error (default ok),
# --thread-id <id> (legacy backends only), --trace-mode full|meta|off
# (default $ARIS_TRACE_MODE or full).
#
# All values reach Python through the environment, never through source text,
# and every file is written as UTF-8.

set -euo pipefail

# --- Parse arguments ---
SKILL="" PURPOSE="" MODEL="" THREAD_ID="" PROMPT="" RESPONSE=""
PROMPT_FILE="" RESPONSE_FILE="" TRACE_MODE="${ARIS_TRACE_MODE:-full}"
TOOL="LlmReview" STATUS="ok"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skill)       SKILL="$2";         shift 2 ;;
    --purpose)     PURPOSE="$2";       shift 2 ;;
    --model)       MODEL="$2";         shift 2 ;;
    --thread-id)   THREAD_ID="$2";     shift 2 ;;
    --tool)        TOOL="$2";          shift 2 ;;
    --status)      STATUS="$2";        shift 2 ;;
    --prompt)      PROMPT="$2";        shift 2 ;;
    --response)    RESPONSE="$2";      shift 2 ;;
    --prompt-file) PROMPT_FILE="$2";   shift 2 ;;
    --response-file) RESPONSE_FILE="$2"; shift 2 ;;
    --trace-mode)  TRACE_MODE="$2";    shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

# --- Validate ---
if [[ -z "$SKILL" || -z "$PURPOSE" ]]; then
  echo "Error: --skill and --purpose are required" >&2
  exit 1
fi
case "$SKILL$PURPOSE" in
  */*|*..*) echo "Error: --skill and --purpose must not contain '/' or '..'" >&2; exit 1 ;;
esac

if [[ "$TRACE_MODE" == "off" ]]; then
  exit 0
fi

# --- Prompt/response travel as files (env vars are too small for long texts) ---
TMP_FILES=()
trap 'rm -f "${TMP_FILES[@]:-}"' EXIT
if [[ -z "$PROMPT_FILE" || ! -f "$PROMPT_FILE" ]]; then
  PROMPT_FILE=$(mktemp); TMP_FILES+=("$PROMPT_FILE")
  printf '%s' "$PROMPT" > "$PROMPT_FILE"
fi
if [[ -z "$RESPONSE_FILE" || ! -f "$RESPONSE_FILE" ]]; then
  RESPONSE_FILE=$(mktemp); TMP_FILES+=("$RESPONSE_FILE")
  printf '%s' "$RESPONSE" > "$RESPONSE_FILE"
fi

# --- Determine run directory (reuse today's latest run of this skill) ---
TODAY=$(date +%Y-%m-%d)
TRACES_DIR=".aris/traces/${SKILL}"
mkdir -p "$TRACES_DIR"

RUN_NUM=1
while [[ -d "${TRACES_DIR}/${TODAY}_run$(printf '%02d' $RUN_NUM)" ]]; do
  RUN_DIR="${TRACES_DIR}/${TODAY}_run$(printf '%02d' $RUN_NUM)"
  if [[ -f "${RUN_DIR}/run.meta.json" ]]; then
    break
  fi
  RUN_NUM=$((RUN_NUM + 1))
done

RUN_ID="${TODAY}_run$(printf '%02d' $RUN_NUM)"
RUN_DIR="${TRACES_DIR}/${RUN_ID}"
mkdir -p "$RUN_DIR"

CALL_NUM=$(ls "${RUN_DIR}/"*.request.json 2>/dev/null | wc -l | tr -d ' ')
CALL_NUM=$((CALL_NUM + 1))
CALL_PREFIX=$(printf '%03d' $CALL_NUM)

export ST_SKILL="$SKILL" ST_PURPOSE="$PURPOSE" ST_MODEL="$MODEL" ST_THREAD_ID="$THREAD_ID"
export ST_TOOL="$TOOL" ST_STATUS="$STATUS" ST_TRACE_MODE="$TRACE_MODE"
export ST_RUN_ID="$RUN_ID" ST_RUN_DIR="$RUN_DIR" ST_CALL_NUM="$CALL_NUM" ST_CALL_PREFIX="$CALL_PREFIX"
export ST_TIMESTAMP="$(date -u +%Y-%m-%dT%H:%M:%SZ)" ST_PROJ="$(pwd)"
export ST_PROMPT_FILE="$PROMPT_FILE" ST_RESPONSE_FILE="$RESPONSE_FILE"

python3 - <<'PYEOF'
import json, os

e = os.environ
run_dir = e["ST_RUN_DIR"]
prefix = f'{e["ST_CALL_PREFIX"]}-{e["ST_PURPOSE"]}'
call = int(e["ST_CALL_NUM"])
full = e["ST_TRACE_MODE"] == "full"


def read_text(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


prompt, response = read_text(e["ST_PROMPT_FILE"]), read_text(e["ST_RESPONSE_FILE"])


def write_json(name, data):
    with open(os.path.join(run_dir, name), "w", encoding="utf-8") as f:
        json.dump(data, f, indent=2, ensure_ascii=False)
        f.write("\n")


meta_path = os.path.join(run_dir, "run.meta.json")
if not os.path.isfile(meta_path):
    write_json("run.meta.json", {
        "skill": e["ST_SKILL"], "run_id": e["ST_RUN_ID"],
        "started_at": e["ST_TIMESTAMP"], "executor": "somniq",
        "project_dir": e["ST_PROJ"],
    })

request = {
    "call_number": call, "purpose": e["ST_PURPOSE"], "timestamp": e["ST_TIMESTAMP"],
    "tool": e["ST_TOOL"], "model": e["ST_MODEL"],
}
if full:
    request["prompt"] = prompt
    with open(os.path.join(run_dir, f"{prefix}.response.md"), "w", encoding="utf-8") as f:
        f.write(response)
else:
    request["prompt_length"] = len(prompt)
    request["response_length"] = len(response)
write_json(f"{prefix}.request.json", request)

meta = {
    "call_number": call, "purpose": e["ST_PURPOSE"], "timestamp": e["ST_TIMESTAMP"],
    "model": e["ST_MODEL"], "status": e["ST_STATUS"],
}
if e.get("ST_THREAD_ID"):
    meta["thread_id"] = e["ST_THREAD_ID"]
write_json(f"{prefix}.meta.json", meta)

if os.path.isdir(os.path.join(".aris", "meta")):
    event = {
        "event": "review_trace", "skill": e["ST_SKILL"], "purpose": e["ST_PURPOSE"],
        "trace_path": run_dir + "/", "status": e["ST_STATUS"],
    }
    try:
        with open(os.path.join(".aris", "meta", "events.jsonl"), "a", encoding="utf-8") as f:
            f.write(json.dumps(event, ensure_ascii=False) + "\n")
    except OSError:
        pass
PYEOF

echo "Trace saved: ${RUN_DIR}/${CALL_PREFIX}-${PURPOSE}" >&2
