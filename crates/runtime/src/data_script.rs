//! DataScript owns no workspace handles. A fresh worker speaks bounded JSON over
//! two pipes. Only the parent can issue DataQuery, and it owns the audit trail.
use crate::{ToolError, ToolOutput};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

pub const MAX_CALLS: usize = 16;
pub const MAX_CODE: usize = 8192;
const MAX_RESULT: usize = 8192;
const MAX_FRAME: usize = 64 * 1024;
const MAX_TRANSFER: usize = 256 * 1024;
const MAX_TIME: Duration = Duration::from_secs(8);
const WORKER: &str = "--somniq-data-script-worker";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    sources: Vec<String>,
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
    if input.len() > MAX_FRAME {
        return Err(ToolError::new("DataScript request too large"));
    }
    let req: Request = serde_json::from_str(input)
        .map_err(|_| ToolError::new("expected {sources:[...],code:string}"))?;
    if req.code.trim().is_empty()
        || req.code.len() > MAX_CODE
        || req.code.contains('\0')
        || !(1..=MAX_CALLS).contains(&req.sources.len())
        || !req.sources.iter().all(|s| valid_source(s))
    {
        return Err(ToolError::new("declare 1..16 project-relative CSV/JSON files or table IDs and up to 8192 bytes of JavaScript"));
    }
    Ok(req)
}

// No shell, environment, module loader, bytecode input, timers, shared memory
// or asynchronous event loop. Never concatenate a script or data into JS.
const WRAPPER: &str = r#"(function (rpc, body) {
    'use strict';
    const parse = JSON.parse, stringify = JSON.stringify, finite = Number.isFinite;
    function checked(k,v) {
        if (typeof v === 'number' && !finite(v)) throw Error('non-finite number');
        if (typeof v === 'undefined' || typeof v === 'function' || typeof v === 'symbol') throw Error('non-JSON value');
        return v;
    }
    const query = input => {
        const response = parse(rpc(stringify(input,checked)));
        if (response.error) throw Error(response.error);
        return response.value;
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
    const result = Function('query', 'rows', '"use strict";\n' + body)(query, rows);
    if (result && typeof result.then === 'function') throw Error('synchronous code required');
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

fn evaluate(code: &str, rpc: impl Fn(String) -> String + 'static) -> Result<String, String> {
    use rquickjs::{context::intrinsic, CatchResultExt, Context, Function, Runtime};
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(16 * 1024 * 1024);
    runtime.set_max_stack_size(384 * 1024);
    let started = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || started.elapsed() >= MAX_TIME)));
    let context = Context::custom::<(
        intrinsic::Eval,
        intrinsic::Json,
        intrinsic::MapSet,
        intrinsic::RegExpCompiler,
        intrinsic::RegExp,
    )>(&runtime)
    .map_err(|e| e.to_string())?;
    context.with(|ctx| {
        let call = Function::new(ctx.clone(), rpc).map_err(|e| e.to_string())?;
        let run: Function = ctx.eval(WRAPPER).map_err(|e| e.to_string())?;
        run.call::<_, String>((call, code))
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
        if let Ok(code) = serde_json::from_slice::<String>(&bytes) {
            let rpc = |input: String| {
                if input.len() <= MAX_CODE
                    && send(&mut io::stdout().lock(), &Frame::Query(input)).is_ok()
                {
                    if let Ok(buf) = read_frame(&mut io::stdin().lock()) {
                        return String::from_utf8(buf).unwrap_or_default();
                    }
                }
                // A broken channel or invalid request must never look successful.
                std::process::exit(2);
            };
            let frame = match evaluate(&code, rpc) {
                Ok(value) if value.len() <= MAX_RESULT => Frame::Result(value),
                Ok(_) => Frame::Error("result exceeds 8192 bytes".into()),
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

/// Implemented by the conversation, never by the JS worker. The only
/// operation has a fixed tool name. Failed and refused calls are audited too.
pub(crate) trait Host {
    fn cancelled(&self) -> bool;
    fn query(&mut self, index: usize, input: &str, deadline: Instant) -> Result<String, ToolError>;
    fn record(&mut self, index: usize, input: &str, table: Option<&str>);
}

#[derive(Default)]
struct Report {
    tables: Vec<String>,
    calls: Vec<Option<usize>>,
    errors: Vec<Value>,
    revisions: BTreeMap<String, String>,
    bytes: usize,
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
        let source = v["source"].as_str().ok_or("missing table source")?;
        let revision = v["revision"].as_str().ok_or("missing table revision")?;
        if self
            .revisions
            .entry(source.to_owned())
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
        self.calls.push(Some(slot));
        Ok(v)
    }
    fn finish(mut self, result: Result<Value, String>) -> ToolOutput {
        let value = match result {
            Ok(value) if !self.tables.is_empty() => value,
            Ok(_) => {
                self.errors
                    .push(json!({"error":"at least one successful query is required"}));
                Value::Null
            }
            Err(error) => {
                self.errors.push(json!({"error":short(&error)}));
                Value::Null
            }
        };
        let failed = !self.errors.is_empty();
        let mut out = ToolOutput::text(
            json!({"result":value,"tables":self.tables,"calls":self.calls,"errors":self.errors})
                .to_string(),
        );
        out.reported_error = failed;
        out
    }
}
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(128).collect()
}

pub(crate) fn run(input: &str, host: &mut impl Host) -> Result<ToolOutput, ToolError> {
    let req = parse(input)?;
    if host.cancelled() {
        return Err(ToolError::interrupted_by_user());
    }
    let mut report = Report::default();
    let result = drive(req, &mut report, host);
    if report.interrupted || host.cancelled() {
        return Err(ToolError::interrupted_by_user());
    }
    Ok(report.finish(result))
}

fn drive(req: Request, report: &mut Report, host: &mut impl Host) -> Result<Value, String> {
    let deadline = Instant::now() + MAX_TIME;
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
    let (requests, rx) = mpsc::sync_channel(1);
    // Keep both reads and writes off the supervisor so a stuck engine cannot
    // defeat cancellation or the deadline. Closing the pipes releases the pump.
    let _pump = std::thread::Builder::new()
        .name("data-script-ipc".into())
        .spawn(move || {
            while let Ok(value) = rx.recv() {
                if send(&mut writer, &value).is_err() {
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
    requests.send(Value::String(req.code)).map_err(|_| closed)?;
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
            Frame::Result(s) if s.len() <= MAX_RESULT => {
                return serde_json::from_str(&s).map_err(|_| "return a JSON value".into())
            }
            Frame::Result(_) => return Err("result exceeds 8192 bytes".into()),
            Frame::Query(s) => s,
        };
        let index = report.calls.len() + 1;
        if index > MAX_CALLS || input.len() > MAX_CODE {
            return Err("DataScript query limit reached".into());
        }
        let params: Value =
            serde_json::from_str(&input).map_err(|_| "invalid DataQuery arguments")?;
        let declared = params["source"]
            .as_str()
            .is_some_and(|s| allowed.contains(s));
        let outcome = if declared {
            host.query(index, &input, deadline)
                .map_err(|err| {
                    report.interrupted = err.is_interrupted();
                    err.to_string()
                })
                .and_then(|out| report.observe(&out, &mut allowed))
        } else {
            Err("source was not declared".into())
        };
        host.record(
            index,
            &input,
            outcome.as_ref().ok().and_then(|page| page["id"].as_str()),
        );
        if report.interrupted {
            return Err("interrupted".into());
        }
        let reply = match outcome {
            Ok(page) => json!({"value":page}),
            Err(e) => {
                let error = short(&e);
                report.calls.push(None);
                report.errors.push(json!({"call":index,"error":error}));
                // Hook feedback and local diagnostics stay on the host.
                json!({"error":"DataQuery failed"})
            }
        };
        if report.bytes > MAX_TRANSFER {
            return Err("query transfer limit reached".into());
        }
        requests.send(reply).map_err(|_| closed)?;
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
        "#, |s| {assert_eq!(s,r#"{"source":"a.csv"}"#);r#"{"value":{"count":1}}"#.into()}).unwrap();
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
                evaluate(code, |_| r#"{"error":"denied"}"#.into()).is_err(),
                "{code}"
            );
        }
    }
    #[test]
    fn data_script_rows_requests_every_page_by_id() {
        let value = evaluate("return rows('a.csv').map(r=>r.data.x)", |input| {
            let args: Value = serde_json::from_str(&input).unwrap();
            if args["source"] == "a.csv" {
                json!({"value":{"id":"first", "nextOffset":1,"items":[{"data":{"x":3}}]}})
                    .to_string()
            } else {
                assert_eq!(args, json!({"source":"first","limit":100,"offset":1}));
                json!({"value":{"nextOffset":null,"items":[{"data":{"x":9}}]}}).to_string()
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
