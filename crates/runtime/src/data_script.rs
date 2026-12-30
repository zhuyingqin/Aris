//! DataScript owns no workspace handles. A fresh worker speaks bounded JSON over
//! two pipes. Only the parent can issue read-only calls and owns the audit trail.
mod bridge;
mod scratch;
mod wave;
use crate::{ToolError, ToolOutput};
pub(crate) use bridge::check_path;
use bridge::Scope;
pub use bridge::{workspace_active, Child as ScriptTool};
pub(crate) use scratch::Scratch;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
pub(crate) use wave::Outcome;
pub use wave::{parallel_reads, ScriptCall};

pub const MAX_CALLS: usize = 16;
pub const MAX_CODE: usize = 8192;
const MAX_RESULT: usize = 16 * 1024;
const MAX_WORKSPACE_CALLS: usize = 32;
const MAX_FRAME: usize = 1024 * 1024;
const MAX_TRANSFER: usize = 8 * 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(30);
const WORKER: &str = "--somniq-data-script-worker";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    paths: Vec<String>,
    code: String,
}

fn valid_source(name: &str) -> bool {
    if name.trim() != name {
        return false;
    }
    if let Some(id) = name.strip_prefix("table:") {
        return id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    name.len() <= 512
        && matches!(ext.as_deref(), Some("csv" | "json"))
        && !name.contains(':')
        && !name.chars().any(char::is_control)
        && name
            .split(['/', '\\'])
            .all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with([' ', '.']))
}

fn parse(input: &str) -> Result<Request, ToolError> {
    if input.len() > 64 * 1024 {
        return Err(ToolError::new("DataScript request too large"));
    }
    let req: Request = serde_json::from_str(input)
        .map_err(|_| ToolError::new("expected {sources?:[...],paths?:[...],code:string}"))?;
    if req.code.trim().is_empty()
        || req.code.len() > MAX_CODE
        || req.code.contains('\0')
        || (req.sources.is_empty() && req.paths.is_empty())
        || req.sources.len() > MAX_CALLS
        || req.paths.len() > MAX_WORKSPACE_CALLS
        || !req.paths.iter().all(|p| bridge::valid_path(p))
        || !req.sources.iter().all(|s| valid_source(s))
    {
        return Err(ToolError::new("declare project paths (up to 32) or CSV/JSON/table sources (up to 16), and up to 8192 bytes of JS"));
    }
    Ok(req)
}

// No shell, environment, module loader, bytecode input, timers, shared memory
// or external event loop. Only QuickJS microtasks run. Never concatenate a script or data into JS.
const WRAPPER: &str = r#"(async function (rpc, body) {
    'use strict';
    const parse = JSON.parse, stringify = JSON.stringify, finite = Number.isFinite;
    function checked(k,v) {
        if (typeof v === 'number' && !finite(v)) throw Error('non-finite number');
        if (typeof v === 'undefined' || typeof v === 'function' || typeof v === 'symbol') throw Error('non-JSON value');
        return v;
    }
    const call = name => input => parse(rpc(stringify([name,input],checked)));
    const tools = {}, asyncTools = {};
    let queue = [];
    function flush() {
        const batch = queue;
        queue = [];
        try {
            const replies = parse(rpc('[' + batch.map(x=>x.input).join(',') + ']'));
            batch.forEach((x,i)=>x.resolve(replies[i]));
        } catch (e) { batch.forEach(x=>x.reject(e)); }
    }
    for (const name of ['read','readMany','grep','glob','batch','query']) {
        tools[name] = call(name);
        asyncTools[name] = args => new Promise((resolve,reject)=>{
            const input = stringify([name,args],checked);
            if (!queue.length) Promise.resolve().then(flush);
            queue.push({input,resolve,reject});
        });
    }
    Object.defineProperty(tools,'async',{value:Object.freeze(asyncTools)});
    Object.freeze(tools);
    const store = (key,value) => call('store')({key,value});
    const load = key => call('load')({key});
    const query = input => {
        const response = tools.query(input);
        if (response.isError) throw Error('DataQuery failed');
        return response.data;
    };
    // request every page by immutable ID so a changed source cannot be
    // silently joined to an earlier revision. Keep provenance on each row.
    const rows = (source, steps = []) => {
        const all = [];
        let page = query({source, steps, limit:100});
        while (true) {
            for (const item of page.items) {
                if (item.omitted) throw Error('wide row: select fewer columns');
                all.push(item);
            }
            if (page.nextOffset == null) return all;
            page = query({source:page.id, offset:page.nextOffset, limit:100});
        }
    };
    const AsyncFunction = (async function(){}).constructor;
    const result = await AsyncFunction('query','rows','tools','store','load','"use strict";\n{\n'+body+'\n}')(query,rows,tools,store,load);
    return stringify(result, checked);
})"#;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Frame {
    Query(String),
    Result(String),
    Error(String),
}

fn read_frame(input: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    input
        .take(MAX_FRAME as u64 + 1)
        .read_until(b'\n', &mut buf)?;
    if buf.len() > MAX_FRAME || buf.pop() != Some(b'\n') {
        return Err(io::Error::other("invalid or incomplete sandbox frame"));
    }
    Ok(buf)
}
fn send(output: &mut impl Write, frame: &impl Serialize) -> io::Result<()> {
    let mut buf = serde_json::to_vec(frame)?;
    if buf.len() >= MAX_FRAME {
        return Err(io::Error::other("sandbox frame too large"));
    }
    buf.push(b'\n');
    output.write_all(&buf)?;
    output.flush()
}

fn evaluate(
    code: &str,
    workspace: bool,
    rpc: impl Fn(String) -> String + 'static,
) -> Result<String, String> {
    use rquickjs::{context::intrinsic, CatchResultExt, Context, Function, Runtime};
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(if workspace {
        32 * 1024 * 1024
    } else {
        16 * 1024 * 1024
    });
    runtime.set_max_stack_size(384 * 1024);
    let started = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || started.elapsed() >= MAX_TIME)));
    let context = Context::custom::<(
        intrinsic::Eval,
        intrinsic::Json,
        intrinsic::Promise,
        intrinsic::MapSet,
        intrinsic::RegExpCompiler,
        intrinsic::RegExp,
    )>(&runtime)
    .map_err(|e| e.to_string())?;
    context.with(|ctx| {
        let call = Function::new(ctx.clone(), rpc).map_err(|e| e.to_string())?;
        let run: Function = ctx.eval(WRAPPER).map_err(|e| e.to_string())?;
        run.call::<_, rquickjs::Promise>((call, code))
            .and_then(|promise| promise.finish::<String>())
            .catch(&ctx)
            .map_err(|e| e.to_string().chars().take(180).collect())
    })
}

/// Call at the very start of an opted-in binary, before application setup.
/// No tool implementation or project configuration runs inside this mode.
#[must_use]
pub fn worker_requested() -> bool {
    if std::env::args_os()
        .skip(1)
        .ne([std::ffi::OsString::from(WORKER)])
    {
        return false;
    }
    // Release the stdin guard before JS calls back to read a query reply.
    let initial = read_frame(&mut io::stdin().lock());
    if let Ok(bytes) = initial {
        if let Ok((code, workspace)) = serde_json::from_slice::<(String, bool)>(&bytes) {
            let rpc = |input: String| {
                // A wave has one bounded reply frame per logical request.
                let batch = input.starts_with("[[");
                let count = if batch {
                    serde_json::from_str::<Vec<Value>>(&input).map_or(0, |a| a.len())
                } else {
                    1
                };
                if count > 0
                    && input.len() <= MAX_CODE * MAX_WORKSPACE_CALLS
                    && send(&mut io::stdout().lock(), &Frame::Query(input)).is_ok()
                {
                    let mut replies = Vec::new();
                    let mut reader = io::stdin().lock();
                    for _ in 0..count {
                        let Ok(buf) = read_frame(&mut reader) else {
                            std::process::exit(2)
                        };
                        replies.push(String::from_utf8(buf).unwrap_or_default());
                    }
                    return if batch {
                        format!("[{}]", replies.join(","))
                    } else {
                        replies.pop().unwrap_or_default()
                    };
                }
                // A broken channel or invalid request must never look successful.
                std::process::exit(2);
            };
            let frame = match evaluate(&code, workspace, rpc) {
                Ok(value) if value.len() <= MAX_RESULT => Frame::Result(value),
                Ok(_) => Frame::Error("result exceeds 16384 bytes".into()),
                Err(e) => Frame::Error(e),
            };
            let _ = send(&mut io::stdout().lock(), &frame);
        }
    }
    true
}

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

thread_local! { static DEADLINE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) }; }

pub(crate) fn with_deadline<T>(deadline: Instant, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Instant>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DEADLINE.set(self.0);
        }
    }
    let _restore = Restore(DEADLINE.replace(Some(deadline)));
    f()
}

#[must_use]
pub fn deadline_reached() -> bool {
    DEADLINE.get().is_some_and(|d| Instant::now() >= d)
}

/// Implemented by the host, never by the worker. Audit refusals too.
pub(crate) trait Host {
    fn cancelled(&self) -> bool;
    fn workspace(&self) -> Option<&std::path::Path>;
    fn parent_id(&self) -> &str;
    fn session(&self) -> &str;
    fn allow_scratch(&self) -> bool;
    fn invoke(&mut self, calls: &[ScriptCall]) -> Vec<Outcome>;
    fn record(
        &mut self,
        tool: ScriptTool,
        index: usize,
        input: &str,
        table: Option<&str>,
        failed: bool,
    );
}

#[derive(Default)]
struct Report {
    tables: Vec<String>,
    calls: Vec<Value>,
    errors: Vec<Value>,
    revisions: BTreeMap<String, String>,
    bytes: usize,
    executions: usize,
    merged: usize,
    staged: BTreeMap<String, Value>,
    loaded: BTreeSet<String>,
    accesses: usize,
    unversioned: bool,
    interrupted: bool,
}
impl Report {
    fn observe(&mut self, output: &str, allowed: &mut BTreeSet<String>) -> Result<Value, String> {
        self.bytes += output.len();
        if self.bytes > MAX_TRANSFER || output.len() > MAX_FRAME - 256 {
            return Err("query transfer limit reached".into());
        }
        let v: Value =
            serde_json::from_str(output).map_err(|_| "expected an intact DataQuery page")?;
        let id = v["id"]
            .as_str()
            .filter(|id| id.starts_with("table:") && valid_source(id))
            .ok_or("missing table ID")?;
        let source = v["source"]
            .as_str()
            .ok_or("missing table source")?
            .replace('\\', "/");
        let revision = v["revision"].as_str().ok_or("missing table revision")?;
        if self
            .revisions
            .entry(source)
            .or_insert_with(|| revision.to_owned())
            != revision
        {
            return Err("source changed during script".into());
        }
        allowed.insert(id.to_string());
        let slot = self.tables.iter().position(|s| s == id).unwrap_or_else(|| {
            self.tables.push(id.to_string());
            self.tables.len() - 1
        });
        self.calls.push(json!(slot));
        Ok(v)
    }
    fn finish(mut self, result: Result<Value, String>) -> ToolOutput {
        let value = match result {
            Ok(value) if !self.loaded.is_empty() || self.calls.iter().any(|v| !v.is_null()) => {
                value
            }
            Ok(_) => {
                self.errors
                    .push(json!({"error":"at least one successful read or query is required"}));
                Value::Null
            }
            Err(error) => {
                self.errors.push(json!({"error":short(&error)}));
                Value::Null
            }
        };
        let failed = !self.errors.is_empty();
        let mut report = json!({
            "result":value,"tables":self.tables,"calls":self.calls,"errors":self.errors,
            "metrics":{"logical":self.calls.len(),"executed":self.executions,"merged":self.merged,"childBytes":self.bytes}
        });
        if !self.loaded.is_empty() {
            report["loadedFrom"] = json!(self.loaded);
        }
        if !failed && !self.staged.is_empty() {
            report["stored"] = json!(self.staged.keys().collect::<Vec<_>>());
        }
        let mut out = ToolOutput::text(report.to_string());
        out.reported_error = failed;
        out
    }
}
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(128).collect()
}

pub(crate) fn run(
    input: &str,
    host: &mut impl Host,
    scratch: &mut Scratch,
) -> Result<ToolOutput, ToolError> {
    let req = parse(input)?;
    if host.cancelled() {
        return Err(ToolError::interrupted_by_user());
    }
    let mut report = Report::default();
    let binding = if host.allow_scratch() {
        Scratch::binding(&req, host.workspace())
    } else {
        None
    };
    let mut result = drive(req, &mut report, host, scratch, binding.as_deref());
    if report.interrupted || host.cancelled() {
        return Err(ToolError::interrupted_by_user());
    }
    if result.is_ok() && report.errors.is_empty() {
        if let Err(error) = scratch.commit(&report, binding, host.parent_id()) {
            result = Err(error);
        }
    }
    Ok(report.finish(result))
}

fn drive(
    req: Request,
    report: &mut Report,
    host: &mut impl Host,
    scratch: &Scratch,
    binding: Option<&str>,
) -> Result<Value, String> {
    let workspace = !req.paths.is_empty();
    let scope = if workspace {
        Some(std::sync::Arc::new(Scope::new(
            host.workspace().ok_or("workspace script unavailable")?,
            req.paths,
        )?))
    } else {
        None
    };
    let deadline = Instant::now()
        + if workspace {
            MAX_TIME
        } else {
            Duration::from_secs(8)
        };
    let max_result = if workspace { MAX_RESULT } else { 8192 };
    let max_calls = if workspace {
        MAX_WORKSPACE_CALLS
    } else {
        MAX_CALLS
    };
    let mut allowed: BTreeSet<_> = req.sources.into_iter().collect();
    let mut command = Command::new(std::env::current_exe().map_err(|_| "missing executable")?);
    crate::process::hide_window(&mut command);
    command
        .arg(WORKER)
        .env_clear()
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut worker = Worker(
        command
            .spawn()
            .map_err(|_| "cannot start DataScript worker")?,
    );
    #[cfg(windows)]
    let _job = crate::managed_job::ManagedJob::adopt(&worker.0)
        .filter(|job| job.set_limits(Some(192 * 1024 * 1024), false))
        .ok_or("cannot limit DataScript worker")?;
    let mut writer = worker.0.stdin.take().ok_or("missing worker input")?;
    let mut reader = BufReader::new(worker.0.stdout.take().ok_or("missing worker output")?);
    let (tx, responses) = mpsc::sync_channel(1);
    let (requests, rx) = mpsc::sync_channel::<Vec<Value>>(1);
    // Keep both reads and writes off the supervisor so a stuck engine cannot
    // defeat cancellation or the deadline. Closing the pipes releases the pump.
    let _pump = std::thread::Builder::new()
        .name("data-script-ipc".into())
        .spawn(move || {
            while let Ok(value) = rx.recv() {
                if value.iter().any(|frame| send(&mut writer, frame).is_err()) {
                    break;
                }
                let Ok(frame) = read_frame(&mut reader) else {
                    break;
                };
                let Ok(frame) = serde_json::from_slice::<Frame>(&frame) else {
                    break;
                };
                if tx.send(frame).is_err() {
                    break;
                }
            }
        })
        .map_err(|_| "cannot start DataScript pipe")?;
    let closed = "DataScript worker stopped or exceeded resource limits";
    requests
        .send(vec![json!([req.code, workspace])])
        .map_err(|_| closed)?;
    loop {
        if host.cancelled() {
            report.interrupted = true;
            return Err("interrupted".into());
        }
        if Instant::now() >= deadline {
            return Err("DataScript time limit reached".into());
        }
        let frame = match responses.recv_timeout(Duration::from_millis(25)) {
            Ok(frame) => frame,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return Err(closed.into()),
        };
        if Instant::now() >= deadline {
            return Err("DataScript time limit reached".into());
        }
        let input = match frame {
            Frame::Error(e) => return Err(e),
            Frame::Result(s) if s.len() <= max_result => {
                return serde_json::from_str(&s).map_err(|_| "return a JSON value".into())
            }
            Frame::Result(_) => return Err(format!("result exceeds {max_result} bytes")),
            Frame::Query(s) => s,
        };
        let calls = if input.starts_with("[[") {
            serde_json::from_str::<Vec<(ScriptTool, Value)>>(&input)
                .map_err(|_| "invalid async request")?
        } else {
            if input.len() > MAX_CODE {
                return Err("child request too large".into());
            }
            let (name, args): (String, Value) =
                serde_json::from_str(&input).map_err(|_| "invalid child request")?;
            if matches!(name.as_str(), "store" | "load") {
                let value = scratch.access(&name, &args, binding, host, report, deadline)?;
                requests.send(vec![value]).map_err(|_| closed)?;
                continue;
            }
            vec![(
                serde_json::from_value(Value::String(name)).map_err(|_| "unknown child")?,
                args,
            )]
        };
        if calls.is_empty() || report.calls.len() + calls.len() > max_calls {
            return Err("DataScript call limit reached".into());
        }
        let replies = report.wave(calls, &scope, &mut allowed, host, deadline)?;
        requests.send(replies).map_err(|_| closed)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn data_script_declares_only_local_tables() {
        for source in [
            ".env",
            ".env.json",
            "../a.json",
            "papers/../credentials.csv",
            "http://a.csv",
            "C:\\a.csv",
            "\\\\host\\a.csv",
            "a.csv:x.csv",
            "a/./b.csv",
            ".somniq/a.json",
            "table:123",
            "a.txt",
        ] {
            assert!(!valid_source(source), "{source}");
        }
        assert!(valid_source("results/set 1.CSV"));
        for input in [
            json!({"sources":[],"code":"return 1"}),
            json!({"sources":["a.csv"],"code":" ".repeat(9000)}),
            json!({"sources":["x.json"],"code":"return 1", "tool":"DataPublish"}),
        ] {
            assert!(parse(&input.to_string()).is_err());
        }
    }
    #[test]
    fn data_script_js_is_isolated_and_checks_results() {
        let result = evaluate(r#"
            const p=query({source:'a.csv'});
            const absent=[typeof process,typeof require,typeof fetch,typeof readFile,typeof DataPublish,typeof DataScript,typeof std,typeof os,typeof WebSocket,typeof rpc,typeof console];
            const s = new Set([p.count,2,2]);
            return {safe:absent.every(x=>x==='undefined'),n:s.size};
        "#, false, |s| {assert_eq!(s,r#"["query",{"source":"a.csv"}]"#);r#"{"data":{"count":1}}"#.into()}).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"safe":true,"n":2})
        );
        for code in [
            "return 1/0",
            "return NaN",
            "return undefined",
            "return process.env",
            "throw Error('x')",
            "return query({})",
            "return ; (",
            "return [()=>1]",
        ] {
            assert!(
                evaluate(code, false, |_| r#"{"isError":true}"#.into()).is_err(),
                "{code}"
            );
        }
    }
    #[test]
    fn data_script_rows_requests_every_page_by_id() {
        let value = evaluate("return rows('a.csv').map(r=>r.data.x)", false, |input| {
            let args: Value = serde_json::from_str(&input).unwrap();
            if args[1]["source"] == "a.csv" {
                json!({"data":{"id":"first", "nextOffset":1,"items":[{"data":{"x":3}}]}})
                    .to_string()
            } else {
                assert_eq!(args[1], json!({"source":"first","limit":100,"offset":1}));
                json!({"data":{"nextOffset":null,"items":[{"data":{"x":9}}]}}).to_string()
            }
        })
        .unwrap();
        assert_eq!(value, "[3,9]");
    }

    #[test]
    fn data_script_limits_frames_and_aggregates_verified_references() {
        let mut frame = vec![];
        assert!(send(&mut frame, &"a".repeat(MAX_FRAME)).is_err());
        assert!(read_frame(&mut &b"not terminated"[..]).is_err());
        let mut report = Report::default();
        let mut allowed = BTreeSet::new();
        let id = format!("table:{}", "b".repeat(64));
        let mut page = json!({"id":id,"source":"a.csv","revision":"rev1"});
        for _ in 0..2 {
            report.observe(&page.to_string(), &mut allowed).unwrap();
        }
        page["revision"] = json!("rev2");
        assert!(report.observe(&page.to_string(), &mut allowed).is_err());
        report.bytes = MAX_TRANSFER;
        assert!(report.observe(&page.to_string(), &mut allowed).is_err());
        assert!(allowed.contains(&id));
        let output = report.finish(Err("time limit".into()));
        assert!(
            output.reported_error && crate::tool_output_reports_failure("DataScript", &output.text)
        );
        let v: Value = serde_json::from_str(&output.text).unwrap();
        assert_eq!(v["tables"], json!([id]));
        assert_eq!(v["calls"], json!([0, 0]));
        assert!(!deadline_reached());
        with_deadline(Instant::now(), || assert!(deadline_reached()));
        assert!(!deadline_reached());
    }
}
