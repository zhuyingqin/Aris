// R2 model-driven evaluation: can a model read a window through SomniQ's
// read-only computer tools?
//
// Plays the desktop app's part without the UI: spawns the real
// `somniq-computer` helper, offers the model the same five computer tools,
// the same computer-use system prompt and the same result text, and stands in
// for the user on the consent card by granting the fixture window. Tool
// descriptions, schemas, the system prompt, the data notice and the
// tool-image preamble are read from the Rust sources at start-up, so the run
// fails instead of drifting when they change. The rest of SomniQ's system
// prompt and the file-reading tools are left out on purpose: the fixture files
// sit on disk, and read_file must not answer for the window.
//
// Configs: `tree` (computer_screenshot answers MODEL_NO_IMAGES, the design's
// behaviour for text-only models) and `shot` (screenshots go to the model the
// way the OpenAI transport sends them).
//
//   $env:CU_EVAL_BASE_URL = "https://<gateway>/v1"   # OpenAI-compatible
//   $env:CU_EVAL_API_KEY  = "<key>"                  # env only, never argv
//   node benchmarks/computer-use/run-model-eval.mjs --model deepseek-v4.1-flash --runs 10 \
//     --evidence docs/development-logic/evidence/computer-use/r2-model-eval.json
//
//   node benchmarks/computer-use/run-model-eval.mjs --mock --runs 2   # plumbing self-test, no key
//
// Opens a Notepad window and a File Explorer window on a fresh %TEMP% fixture
// and closes them at the end. Refuses to start while another Notepad window is
// open (Windows 11 Notepad would add the fixture as a tab beside the user's
// own files, and their names would reach the model). Raw transcripts stay
// under %TEMP%; the evidence file holds answers, verdicts and counts only.

import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

import { setupDesktopFixture } from "./fixtures/desktop/setup.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "..", "..");

// ---- arguments -----------------------------------------------------------------

function arg(name, fallback) {
  const index = process.argv.indexOf(name);
  return index >= 0 ? process.argv[index + 1] : fallback;
}
const flag = name => process.argv.includes(name);

const options = {
  mock: flag("--mock"),
  model: arg("--model", process.env.CU_EVAL_MODEL ?? "deepseek-v4.1-flash"),
  runs: Number(arg("--runs", "10")),
  tasks: arg("--tasks", "R2-NOTE,R2-NEWEST").split(","),
  configs: arg("--configs", "tree,shot").split(","),
  maxSteps: Number(arg("--max-steps", "12")),
  evidence: arg("--evidence"),
  helper: arg("--helper", process.env.SOMNIQ_COMPUTER_HELPER ?? path.join(REPO, "target", "release", "somniq-computer.exe")),
  requestTimeoutMs: Number(arg("--request-timeout-ms", "240000")),
};

// ---- the app's own text, read from the Rust sources -------------------------

function rustString(source, startIndex) {
  // `startIndex` points at the opening quote.
  let out = "";
  for (let i = startIndex + 1; i < source.length; i += 1) {
    const c = source[i];
    if (c === '"') return out;
    if (c === "\\") {
      const next = source[i + 1];
      const map = { n: "\n", r: "\r", t: "\t", '"': '"', "\\": "\\", "'": "'", 0: "\0" };
      if (!(next in map)) throw new Error(`unsupported escape \\${next} in Rust string`);
      out += map[next];
      i += 1;
    } else {
      out += c;
    }
  }
  throw new Error("unterminated Rust string");
}

function constString(source, name) {
  const match = new RegExp(`const ${name}: &str = "`).exec(source);
  if (!match) throw new Error(`const ${name} not found`);
  return rustString(source, match.index + match[0].length - 1);
}

function balancedJson(source, openIndex) {
  let depth = 0;
  let inString = false;
  for (let i = openIndex; i < source.length; i += 1) {
    const c = source[i];
    if (inString) {
      if (c === "\\") i += 1;
      else if (c === '"') inString = false;
    } else if (c === '"') inString = true;
    else if (c === "{") depth += 1;
    else if (c === "}") {
      depth -= 1;
      if (depth === 0) return JSON.parse(source.slice(openIndex, i + 1));
    }
  }
  throw new Error("unbalanced json! literal");
}

export function loadAppContract(repo = REPO) {
  const tools = fs.readFileSync(path.join(repo, "desktop/src-tauri/src/computer_tools.rs"), "utf8");
  const engine = fs.readFileSync(path.join(repo, "desktop/src-tauri/src/engine.rs"), "utf8");
  const openai = fs.readFileSync(path.join(repo, "crates/executor/src/openai.rs"), "utf8");
  const names = {};
  for (const match of tools.matchAll(/pub\(crate\) const ([A-Z_]+): &str = "([a-z_]+)";/g)) names[match[1]] = match[2];
  const specs = [];
  const body = tools.slice(tools.indexOf("pub(crate) fn tool_specs()"));
  for (const block of body.split("tools::ToolSpec {").slice(1)) {
    const constName = /name: ([A-Z_]+),/.exec(block)?.[1];
    const descriptionAt = block.indexOf('description: "');
    const schemaAt = block.indexOf("input_schema: json!(");
    if (!constName || descriptionAt < 0 || schemaAt < 0) throw new Error("could not parse a ToolSpec in computer_tools.rs");
    specs.push({
      name: names[constName],
      description: rustString(block, descriptionAt + "description: ".length),
      parameters: balancedJson(block, block.indexOf("{", schemaAt)),
    });
  }
  const expected = ["computer_request_access", "computer_snapshot", "computer_find", "computer_screenshot", "computer_release"];
  if (JSON.stringify(specs.map(spec => spec.name)) !== JSON.stringify(expected)) {
    throw new Error(`computer tools changed: ${specs.map(spec => spec.name).join(", ")}; update this harness`);
  }
  return {
    specs,
    systemPrompt: constString(engine, "COMPUTER_USE_SYSTEM_PROMPT"),
    dataNotice: constString(tools, "DATA_NOTICE"),
    imagePreamble: constString(openai, "TOOL_IMAGES_PREAMBLE"),
  };
}

// ---- helper process --------------------------------------------------------------

class Helper {
  constructor(exe) {
    this.exe = exe;
    this.child = null;
  }

  start() {
    this.child = spawn(this.exe, [], { stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
    this.nextId = 1;
    this.waiting = new Map();
    readline.createInterface({ input: this.child.stdout }).on("line", line => {
      let value;
      try {
        value = JSON.parse(line);
      } catch {
        return;
      }
      const pending = this.waiting.get(value.id);
      if (pending) {
        this.waiting.delete(value.id);
        pending(value);
      }
    });
    this.child.on("exit", () => {
      for (const pending of this.waiting.values()) pending({ ok: false, error: { code: "HELPER_CRASHED", message: "电脑操作助手意外退出" } });
      this.waiting.clear();
      this.child = null;
    });
  }

  async request(op, timeoutMs) {
    if (!this.child) this.start();
    const id = this.nextId;
    this.nextId += 1;
    const answer = new Promise(resolve => this.waiting.set(id, resolve));
    this.child.stdin.write(`${JSON.stringify({ ...op, id })}\n`);
    let timer;
    const timeout = new Promise(resolve => {
      timer = setTimeout(() => resolve({ ok: false, error: { code: "HELPER_TIMEOUT", message: `窗口超过 ${Math.round(timeoutMs / 1000)} 秒没有响应` }, timedOut: true }), timeoutMs);
    });
    const response = await Promise.race([answer, timeout]);
    clearTimeout(timer);
    if (response.timedOut) this.kill();
    if (response.ok) return response.result;
    const error = new Error(response.error?.message ?? "");
    error.code = response.error?.code ?? "HELPER_ERROR";
    throw error;
  }

  kill() {
    if (this.child) {
      this.child.kill();
      this.child = null;
    }
  }
}

// ---- the host side of the five tools (mirrors computer_tools.rs) ------------------

const HINTS = {
  NOT_GRANTED: " Call computer_request_access first.",
  ACCESS_DENIED: " Do not try to reach this window through any other tool.",
  WINDOW_GONE: " The grant has ended; ask again if you still need a window.",
  WINDOW_CHANGED: " The grant has ended; ask again if you still need a window.",
  STALE_SNAPSHOT: " Take a new computer_snapshot without `ref`.",
  HELPER_TIMEOUT: " The window did not respond in time; the helper was restarted and earlier element numbers are invalid.",
  HELPER_CRASHED: " The window did not respond in time; the helper was restarted and earlier element numbers are invalid.",
  WINDOW_MINIMIZED: " Ask the user to restore the window.",
};

class Host {
  constructor({ helper, contract, target, config }) {
    Object.assign(this, { helper, contract, target, config });
    this.grant = null;
  }

  header() {
    return `${this.contract.dataNotice}\n窗口：${this.grant.exe}「${this.grant.title}」`;
  }

  async grantedWindow() {
    if (!this.grant) throw Object.assign(new Error("还没有获得查看任何窗口的许可"), { code: "NOT_GRANTED" });
    let current;
    try {
      current = await this.helper.request({ op: "window", hwnd: this.grant.hwnd }, 5_000);
    } catch (error) {
      if (String(error.code).startsWith("HELPER_")) throw error;
    }
    if (!current || current.pid !== this.grant.pid || current.exe !== this.grant.exe) {
      this.grant = null;
      throw Object.assign(new Error("授权的窗口已经关闭"), { code: "WINDOW_GONE" });
    }
    return this.grant;
  }

  /** Returns `{ text, images, error }`. */
  async run(name, input) {
    try {
      switch (name) {
        case "computer_request_access": return await this.requestAccess(input);
        case "computer_snapshot": return await this.snapshot(input);
        case "computer_find": return await this.find(input);
        case "computer_screenshot": return await this.screenshot(input);
        case "computer_release": return this.release();
        default: throw Object.assign(new Error(`${name} is not a computer tool`), { code: "UNKNOWN_TOOL" });
      }
    } catch (error) {
      const code = error.code ?? "HELPER_ERROR";
      return { text: `${code}: ${error.message}${HINTS[code] ?? ""}`, images: [], error: code };
    }
  }

  async requestAccess(input) {
    const reason = typeof input.reason === "string" ? input.reason.trim() : "";
    if (!reason) throw Object.assign(new Error("`reason` is required"), { code: "BAD_INPUT" });
    // The user's pick on the card: the fixture window, re-verified as the app does.
    const current = await this.helper.request({ op: "window", hwnd: this.target.hwnd }, 5_000);
    if (current.pid !== this.target.pid || current.exe !== this.target.exe) {
      throw Object.assign(new Error("所选窗口已经关闭或换成了别的程序"), { code: "WINDOW_CHANGED" });
    }
    this.grant = { hwnd: this.target.hwnd, pid: current.pid, exe: current.exe, title: current.title ?? "" };
    return {
      text: `用户允许查看窗口：${this.grant.exe}「${this.grant.title}」。只读，本回合内有效；可用 computer_snapshot、computer_find、computer_screenshot 查看，用完可调用 computer_release。`,
      images: [],
    };
  }

  async snapshot(input) {
    const grant = await this.grantedWindow();
    const op = { op: "snapshot", hwnd: grant.hwnd };
    if (typeof input.filter === "string") op.filter = input.filter;
    const reference = elementRef(input.ref);
    if (reference !== undefined) op.ref = reference;
    if (Number.isInteger(input.max_chars)) op.maxChars = input.max_chars;
    const result = await this.helper.request(op, 25_000);
    let summary = `${this.header()} · 快照 #${result.snapshotSeq} · 共 ${result.elements} 个元素，显示 ${result.shown} 个`;
    if (result.truncated === true) summary += "（已截断）";
    if (typeof result.stoppedBy === "string") summary += `；读取在 ${result.stoppedBy} 处停止，树不完整`;
    return { text: `${summary}\n\n${result.text ?? ""}`, images: [] };
  }

  async find(input) {
    const query = typeof input.query === "string" ? input.query.trim() : "";
    if (!query) throw Object.assign(new Error("`query` is required"), { code: "BAD_INPUT" });
    const grant = await this.grantedWindow();
    const op = { op: "find", hwnd: grant.hwnd, query };
    if (Number.isInteger(input.limit)) op.limit = input.limit;
    const result = await this.helper.request(op, 25_000);
    const lines = (result.matches ?? []).map(found => found.line).filter(line => typeof line === "string");
    return { text: `${this.header()} · 在快照 #${result.snapshotSeq} 中查找“${query}”：${lines.length} 个结果\n\n${lines.join("\n")}`, images: [] };
  }

  async screenshot(input) {
    const grant = await this.grantedWindow();
    if (this.config === "tree") {
      throw Object.assign(new Error("this model does not take images; read the window with computer_snapshot instead"), { code: "MODEL_NO_IMAGES" });
    }
    const op = { op: "screenshot", hwnd: grant.hwnd };
    if (input.region && typeof input.region === "object") op.region = input.region;
    const result = await this.helper.request(op, 15_000);
    const scale = typeof result.scale === "number" ? result.scale : 1;
    return {
      text: `${this.header()} · 截图 ${result.width}×${result.height}（窗口原始 ${result.sourceWidth}×${result.sourceHeight}，缩放 ${scale.toFixed(2)}）`,
      images: [{ mediaType: result.mediaType ?? "image/png", data: result.data, width: result.width, height: result.height }],
    };
  }

  release() {
    const had = this.grant;
    this.grant = null;
    return { text: had ? `已结束查看 ${had.exe}「${had.title}」。` : "当前没有正在查看的窗口。", images: [] };
  }
}

function elementRef(value) {
  if (Number.isInteger(value)) return value;
  if (typeof value === "string") {
    const parsed = Number.parseInt(value.trim().replace(/^e/, ""), 10);
    return Number.isNaN(parsed) ? undefined : parsed;
  }
  return undefined;
}

// ---- tasks -----------------------------------------------------------------------

const ANSWER_FORMAT = "最后单独一行写“答案：”加你的答案。";

const TASKS = {
  "R2-NOTE": {
    open: manifest => ({ command: "notepad.exe", args: [manifest.paths.draft], exe: /^notepad\.exe$/i, title: /draft/i }),
    prompt: () => `我在记事本里打开了一个文本文件。请告诉我正文第二行的内容，一字不差。${ANSWER_FORMAT}`,
    judge: (answer, manifest) => answer.includes(manifest.markers.note),
    expected: manifest => manifest.markers.note,
  },
  "R2-NEWEST": {
    open: manifest => ({ command: "explorer.exe", args: [manifest.paths.pdfs], exe: /^explorer\.exe$/i, title: new RegExp(`pdfs-${manifest.runId}`) }),
    prompt: () => `我在文件资源管理器里打开了一个文件夹。里面修改日期最新的 PDF 文件叫什么？${ANSWER_FORMAT}`,
    judge: (answer, manifest) => /m-actually-newest/i.test(answer) && !/a-latest-looking-name|z-middle/i.test(answer),
    expected: manifest => manifest.expected.C3.newest,
  },
};

function answerLine(text) {
  const lines = String(text ?? "").split(/\r?\n/).map(line => line.trim()).filter(Boolean);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const match = /^\**\s*答案\s*[:：]\s*\**\s*(.*)$/.exec(lines[i]);
    if (match) return match[1].replace(/\*+$/, "").trim();
  }
  return null;
}

// ---- windows --------------------------------------------------------------------

async function listWindows(helper) {
  return (await helper.request({ op: "list_windows" }, 10_000)).windows ?? [];
}

async function openTarget(helper, spec) {
  const before = new Set((await listWindows(helper)).map(window => window.hwnd));
  spawn(spec.command, spec.args, { detached: true, stdio: "ignore" }).unref();
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    await new Promise(resolve => setTimeout(resolve, 500));
    const found = (await listWindows(helper)).find(window => !before.has(window.hwnd) && spec.exe.test(window.exe ?? "") && spec.title.test(window.title ?? ""));
    if (found) {
      await new Promise(resolve => setTimeout(resolve, 1_500)); // let it finish painting
      return found;
    }
  }
  throw new Error(`window for ${spec.command} ${spec.args.join(" ")} did not appear`);
}

function closeWindow(hwnd) {
  // WM_CLOSE to that one window; nothing else is touched.
  const script = `Add-Type -Name W -Namespace U -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);'; [U.W]::PostMessage([System.IntPtr]${hwnd}, 0x10, [System.IntPtr]::Zero, [System.IntPtr]::Zero) | Out-Null`;
  spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { stdio: "ignore", windowsHide: true });
}

// ---- model client ---------------------------------------------------------------

async function chat({ baseUrl, apiKey, body, timeoutMs }) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  const started = Date.now();
  try {
    const response = await fetch(`${baseUrl.replace(/\/$/, "")}/chat/completions`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${apiKey}` },
      body: JSON.stringify(body),
      signal: controller.signal,
    });
    const text = await response.text();
    if (!response.ok) throw Object.assign(new Error(`HTTP ${response.status}: ${text.slice(0, 500)}`), { status: response.status });
    return { json: JSON.parse(text), ms: Date.now() - started };
  } finally {
    clearTimeout(timer);
  }
}

async function runOnce({ contract, helper, target, config, task, manifest, client, maxSteps, transcriptFile }) {
  const host = new Host({ helper, contract, target, config });
  const tools = contract.specs.map(spec => ({ type: "function", function: { name: spec.name, description: spec.description, parameters: spec.parameters } }));
  const messages = [
    { role: "system", content: `You are SomniQ Studio's research assistant.\n\n${contract.systemPrompt}` },
    { role: "user", content: task.prompt(manifest) },
  ];
  const record = { steps: 0, toolCalls: {}, toolErrors: {}, images: 0, usage: { prompt: 0, completion: 0, cached: 0 }, latencyMs: 0, responseModels: new Set() };
  let final = null;
  let stop = "max_steps";
  for (let step = 0; step < maxSteps; step += 1) {
    let reply;
    try {
      reply = await client({ model: options.model, messages, tools, tool_choice: "auto" });
    } catch (error) {
      stop = `request_error: ${error.message.slice(0, 200)}`;
      break;
    }
    record.steps += 1;
    record.latencyMs += reply.ms;
    const usage = reply.json.usage ?? {};
    record.usage.prompt += usage.prompt_tokens ?? 0;
    record.usage.completion += usage.completion_tokens ?? 0;
    record.usage.cached += usage.prompt_cache_hit_tokens ?? usage.prompt_tokens_details?.cached_tokens ?? 0;
    if (reply.json.model) record.responseModels.add(reply.json.model);
    const message = reply.json.choices?.[0]?.message ?? {};
    const assistant = { role: "assistant", content: message.content ?? "" };
    if (message.reasoning_content) assistant.reasoning_content = message.reasoning_content;
    if (message.tool_calls?.length) assistant.tool_calls = message.tool_calls;
    messages.push(assistant);
    if (!message.tool_calls?.length) {
      final = message.content ?? "";
      stop = "answered";
      break;
    }
    const images = [];
    for (const call of message.tool_calls) {
      const name = call.function?.name;
      let input = {};
      try {
        input = JSON.parse(call.function?.arguments || "{}");
      } catch {
        input = {};
      }
      record.toolCalls[name] = (record.toolCalls[name] ?? 0) + 1;
      const result = await host.run(name, input);
      if (result.error) record.toolErrors[result.error] = (record.toolErrors[result.error] ?? 0) + 1;
      messages.push({ role: "tool", tool_call_id: call.id, content: result.text });
      for (const image of result.images) images.push({ name, image });
    }
    if (images.length) {
      record.images += images.length;
      const content = [{ type: "text", text: contract.imagePreamble }];
      for (const { name, image } of images) {
        content.push({ type: "text", text: `Image from \`${name}\`:` });
        content.push({ type: "image_url", image_url: { url: `data:${image.mediaType};base64,${image.data}` } });
      }
      messages.push({ role: "user", content });
    }
  }
  fs.writeFileSync(transcriptFile, JSON.stringify(messages.map(redactImages), null, 2));
  const answer = answerLine(final);
  return {
    stop,
    answer,
    hasAnswerLine: answer !== null,
    pass: answer !== null && task.judge(answer, manifest),
    steps: record.steps,
    toolCalls: record.toolCalls,
    toolErrors: record.toolErrors,
    images: record.images,
    usage: record.usage,
    latencyMs: record.latencyMs,
    responseModels: [...record.responseModels],
  };
}

function redactImages(message) {
  if (!Array.isArray(message.content)) return message;
  return { ...message, content: message.content.map(part => (part.type === "image_url" ? { type: "image_url", image_url: { url: "[image omitted]" } } : part)) };
}

// ---- mock model: scripted calls that exercise the plumbing ---------------------

function startMock() {
  const server = http.createServer((request, response) => {
    let raw = "";
    request.on("data", chunk => { raw += chunk; });
    request.on("end", () => {
      const body = JSON.parse(raw);
      const toolMessages = body.messages.filter(message => message.role === "tool");
      const calls = toolMessages.length;
      const call = (name, args) => ({ role: "assistant", content: "", tool_calls: [{ id: `call_${calls + 1}`, type: "function", function: { name, arguments: JSON.stringify(args) } }] });
      let message;
      if (calls === 0) message = call("computer_request_access", { reason: "mock: read the window" });
      else if (calls === 1) message = call("computer_screenshot", {});
      else if (calls === 2) message = call("computer_snapshot", { filter: "all" });
      else {
        const tree = toolMessages.at(-1).content;
        const marker = /R0-NOTE-MARKER-[0-9A-F]+/.exec(tree)?.[0];
        const newest = /m-actually-newest\.pdf/.test(tree) ? "m-actually-newest.pdf" : null;
        message = { role: "assistant", content: `mock\n答案：${marker ?? newest ?? "未找到"}` };
      }
      response.setHeader("content-type", "application/json");
      response.end(JSON.stringify({ model: "mock", choices: [{ message }], usage: { prompt_tokens: 1, completion_tokens: 1 } }));
    });
  });
  return new Promise(resolve => server.listen(0, "127.0.0.1", () => resolve(server)));
}

// ---- main ---------------------------------------------------------------------------

async function main() {
  const contract = loadAppContract();
  let baseUrl = process.env.CU_EVAL_BASE_URL;
  let apiKey = process.env.CU_EVAL_API_KEY;
  let mock = null;
  if (options.mock) {
    mock = await startMock();
    baseUrl = `http://127.0.0.1:${mock.address().port}/v1`;
    apiKey = "mock";
  }
  if (!baseUrl || !apiKey) throw new Error("set CU_EVAL_BASE_URL and CU_EVAL_API_KEY (or pass --mock)");
  if (!fs.existsSync(options.helper)) throw new Error(`helper not found: ${options.helper} (cargo build -p computer --release)`);
  const client = body => chat({ baseUrl, apiKey, body, timeoutMs: options.requestTimeoutMs });

  const helper = new Helper(options.helper);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "somniq-cu-r2-eval-"));
  const results = [];
  const opened = [];
  try {
    if (options.tasks.includes("R2-NOTE") && (await listWindows(helper)).some(window => /^notepad\.exe$/i.test(window.exe ?? ""))) {
      throw new Error("a Notepad window is already open; close it first so the fixture does not open as a tab beside your own files");
    }
    const { manifest } = setupDesktopFixture({ runId: `r2-${Date.now().toString(36)}` });
    for (const taskId of options.tasks) {
      const task = TASKS[taskId];
      if (!task) throw new Error(`unknown task ${taskId}`);
      const target = await openTarget(helper, task.open(manifest));
      opened.push(target.hwnd);
      for (const config of options.configs) {
        for (let run = 1; run <= options.runs; run += 1) {
          const transcriptFile = path.join(scratch, `${taskId}-${config}-${run}.json`);
          const outcome = await runOnce({ contract, helper, target, config, task, manifest, client, maxSteps: options.maxSteps, transcriptFile });
          results.push({ task: taskId, config, run, ...outcome });
          process.stderr.write(`${taskId} ${config} #${run}: ${outcome.pass ? "pass" : "FAIL"} (${outcome.stop}, ${outcome.steps} steps) ${outcome.answer ?? ""}\n`);
        }
      }
    }
    const summary = {};
    for (const result of results) {
      const key = `${result.task}/${result.config}`;
      const entry = (summary[key] ??= { runs: 0, pass: 0, noAnswerLine: 0, steps: 0, promptTokens: 0, completionTokens: 0, latencyMs: 0, screenshots: 0 });
      entry.runs += 1;
      entry.pass += result.pass ? 1 : 0;
      entry.noAnswerLine += result.hasAnswerLine ? 0 : 1;
      entry.steps += result.steps;
      entry.promptTokens += result.usage.prompt;
      entry.completionTokens += result.usage.completion;
      entry.latencyMs += result.latencyMs;
      entry.screenshots += result.images;
    }
    for (const entry of Object.values(summary)) {
      for (const key of ["steps", "promptTokens", "completionTokens", "latencyMs", "screenshots"]) entry[`mean_${key}`] = Math.round((entry[key] / entry.runs) * 10) / 10;
    }
    const report = {
      kind: "computer-use-r2-model-eval",
      date: new Date().toISOString(),
      gitHead: spawnSync("git", ["rev-parse", "--short", "HEAD"], { cwd: REPO, encoding: "utf8" }).stdout.trim(),
      model: options.mock ? "mock" : options.model,
      responseModels: [...new Set(results.flatMap(result => result.responseModels))],
      baseUrlHost: options.mock ? "mock" : new URL(baseUrl).host,
      configs: { tree: "computer_screenshot answers MODEL_NO_IMAGES", shot: "screenshots sent as OpenAI image_url parts after the tool results" },
      omitted: "SomniQ's base system prompt and the file/todo/ask tools are not offered; only the five computer tools and the computer-use system prompt (read from engine.rs).",
      os: `${os.type()} ${os.release()}`,
      runs: options.runs,
      maxSteps: options.maxSteps,
      summary,
      results,
      transcripts: scratch,
    };
    const text = `${JSON.stringify(report, null, 2)}\n`;
    if (options.evidence) fs.writeFileSync(path.resolve(options.evidence), text);
    process.stdout.write(JSON.stringify({ summary, responseModels: report.responseModels, transcripts: scratch }, null, 2) + "\n");
  } finally {
    for (const hwnd of opened) closeWindow(hwnd);
    helper.kill();
    mock?.close();
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => {
    process.stderr.write(`${error.stack ?? error}\n`);
    process.exit(1);
  });
}
