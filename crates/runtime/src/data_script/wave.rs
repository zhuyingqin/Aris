//! Only admitted local reads can enter this queue. Neither the prompt nor the
//! mutable runtime crosses the thread boundary.
use super::*;
use crate::{ToolExecutor, ToolInvocation};
use std::sync::Arc;

const WIDTH: usize = 4;

#[derive(Clone)]
pub struct ScriptCall {
    pub(crate) tool: ScriptTool,
    pub(crate) invocation: ToolInvocation,
    scope: Option<Arc<Scope>>,
    deadline: Instant,
}

impl ScriptCall {
    pub fn tool(&self) -> ScriptTool {
        self.tool
    }

    pub(crate) fn scoped<R>(&self, f: impl FnOnce() -> R) -> R {
        bridge::scoped(self.scope.clone(), || with_deadline(self.deadline, f))
    }

    pub fn execute(
        &self,
        executor: &mut (impl ToolExecutor + ?Sized),
    ) -> Result<ToolOutput, ToolError> {
        if executor.is_cancelled() {
            return Err(ToolError::interrupted_by_user());
        }
        if Instant::now() >= self.deadline {
            return Err(ToolError::timed_out("DataScript deadline"));
        }
        let output = self.scoped(|| {
            executor.execute_script_child(
                &self.invocation.tool_use_id,
                self.tool,
                &self.invocation.input,
            )
        })?;
        // Never accumulate an oversized batch of native payloads while waiting
        // for other workers. The bridge applies its tighter JSON limits later.
        if output.text.len() >= MAX_FRAME || !output.media.is_empty() {
            return Err(ToolError::new("script child exceeded frame limit"));
        }
        Ok(output)
    }

    pub(crate) fn new(
        tool: ScriptTool,
        id: String,
        input: String,
        scope: Option<Arc<Scope>>,
        deadline: Instant,
    ) -> Self {
        Self {
            tool,
            invocation: ToolInvocation {
                tool_name: tool.name().into(),
                tool_use_id: id,
                input,
            },
            scope,
            deadline,
        }
    }
}

/// Opt-in only for cloneable native kernels. Preserve project TLS, per-call
/// scope and deadline. Nested batch tools stay serial inside each worker.
pub fn parallel_reads<T: ToolExecutor + Clone + Send, G>(
    executor: &mut T,
    calls: &[ScriptCall],
    enter: impl Fn() -> G + Sync,
) -> Vec<Result<ToolOutput, ToolError>> {
    let context = crate::active_project_execution_context();
    let mut outputs = Vec::with_capacity(calls.len());
    for chunk in calls.chunks(WIDTH) {
        if let [call] = chunk {
            outputs.push(call.execute(executor));
            continue;
        }
        std::thread::scope(|pool| {
            let workers = chunk
                .iter()
                .map(|call| {
                    let mut kernel = executor.clone();
                    let context = context.as_ref();
                    let enter = &enter;
                    std::thread::Builder::new().spawn_scoped(pool, move || {
                        let _guard = enter();
                        let mut run = || call.execute(&mut kernel);
                        match context {
                            Some(ctx) => crate::with_project_execution_context(ctx, run),
                            None => run(),
                        }
                    })
                })
                .collect::<Vec<_>>();
            outputs.extend(workers.into_iter().map(|worker| {
                worker
                    .ok()
                    .and_then(|w| w.join().ok())
                    .unwrap_or_else(|| Err(ToolError::new("script worker unavailable")))
            }));
        });
    }
    outputs
}

pub(crate) struct Outcome {
    pub result: Result<String, ToolError>,
    pub executed: bool,
    pub shared: bool,
}

fn refresh(v: &Value) -> bool {
    match v {
        Value::Object(map) => v["refresh"] == true || map.values().any(refresh),
        Value::Array(items) => items.iter().any(refresh),
        _ => false,
    }
}

impl ScriptCall {
    pub(crate) fn mergeable(&self) -> bool {
        serde_json::from_str(&self.invocation.input).is_ok_and(|v| !refresh(&v))
    }
}

impl Report {
    pub(super) fn wave(
        &mut self,
        requests: Vec<(ScriptTool, Value)>,
        scope: &Option<Arc<Scope>>,
        allowed: &mut BTreeSet<String>,
        host: &mut impl Host,
        deadline: Instant,
    ) -> Result<Vec<Value>, String> {
        let start = self.calls.len() + 1;
        let mut inputs = Vec::new();
        let mut admitted = Vec::new();
        for (offset, (tool, mut args)) in requests.into_iter().enumerate() {
            args.sort_all_objects();
            let input = args.to_string();
            if input.len() > MAX_CODE {
                return Err("child input too large".into());
            }
            let valid = if !args.is_object() {
                Err("expected argument object".into())
            } else if tool == ScriptTool::Query {
                if args["source"].as_str().is_some_and(|s| allowed.contains(s)) {
                    Ok(())
                } else {
                    Err("source was not declared".into())
                }
            } else {
                scope
                    .as_ref()
                    .ok_or_else(|| "no paths declared".to_string())
                    .and_then(|s| s.validate(tool, &args))
            };
            let index = start + offset;
            if valid.is_ok() {
                let access = if tool == ScriptTool::Query {
                    None
                } else {
                    scope.clone()
                };
                admitted.push(ScriptCall::new(
                    tool,
                    tool.id(host.parent_id(), index),
                    input.clone(),
                    access,
                    deadline,
                ));
            }
            if matches!(tool, ScriptTool::Grep | ScriptTool::Glob)
                || (tool == ScriptTool::Batch
                    && args["operations"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op["kind"] != "read")))
            {
                self.unversioned = true;
            }
            inputs.push((index, tool, input, valid));
        }
        let mut outputs = host.invoke(&admitted).into_iter();
        let mut replies = Vec::new();
        for (index, tool, input, valid) in inputs {
            let outcome = valid.and_then(|()| {
                let output = outputs.next().ok_or("missing script result")?;
                self.executions += usize::from(output.executed);
                self.merged += usize::from(output.shared);
                let raw = output.result.map_err(|err| {
                    self.interrupted |= err.is_interrupted();
                    format!("{} failed or was denied", tool.name())
                })?;
                if tool == ScriptTool::Query {
                    let page = self.observe(&raw, allowed)?;
                    let more = !page["nextOffset"].is_null();
                    Ok(json!({
                        "status": if more {"truncated"} else {"complete"}, "isError":false,
                        "truncation":{"truncated":more,"nextOffset":page["nextOffset"]}, "data":page
                    }))
                } else {
                    self.workspace_result(tool, &raw, scope.as_ref().ok_or("no workspace")?)
                }
            });
            host.record(
                tool,
                index,
                &input,
                outcome.as_ref().ok().and_then(|v| v["data"]["id"].as_str()),
                !outcome.as_ref().is_ok_and(|v| v["isError"] == false),
            );
            let mut reply = match outcome {
                Ok(value) => value,
                Err(e) => {
                    let error = short(&e);
                    self.calls.push(Value::Null);
                    self.errors
                        .push(json!({"call":index,"tool":tool.name(),"error":error}));
                    json!({"status":"failed","isError":true,"error":{"message":error},"truncation":{"truncated":false}})
                }
            };
            reply["evidenceId"] = json!(tool.id(host.parent_id(), index));
            replies.push(reply);
        }
        if self.interrupted {
            return Err("interrupted".into());
        }
        if self.bytes
            > if scope.is_some() {
                MAX_TRANSFER
            } else {
                256 * 1024
            }
        {
            return Err("script transfer limit reached".into());
        }
        Ok(replies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone, Default)]
    struct Probe {
        active: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
    }
    impl ToolExecutor for Probe {
        fn execute(&mut self, _: &str, input: &str) -> Result<String, ToolError> {
            assert!(workspace_active());
            assert!(DEADLINE.get().is_some());
            let n = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(n, Ordering::SeqCst);
            // Rendezvous with a timeout: a serial regression fails rather than hanging CI.
            let start = Instant::now();
            while self.peak.load(Ordering::SeqCst) < WIDTH
                && start.elapsed() < Duration::from_secs(2)
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.active.fetch_sub(1, Ordering::SeqCst);
            Ok(input.to_owned())
        }
    }

    #[test]
    fn script_workers_overlap_and_preserve_order_scope_and_deadline() {
        let mut probe = Probe::default();
        let scope = Arc::new(Scope::new(&std::env::temp_dir(), vec!["docs".into()]).unwrap());
        let calls = (0..9)
            .map(|i| {
                ScriptCall::new(
                    ScriptTool::Read,
                    i.to_string(),
                    i.to_string(),
                    Some(scope.clone()),
                    Instant::now() + MAX_TIME,
                )
            })
            .collect::<Vec<_>>();
        for (i, result) in parallel_reads(&mut probe, &calls, || ())
            .into_iter()
            .enumerate()
        {
            assert_eq!(result.unwrap().text, i.to_string());
        }
        assert_eq!(probe.peak.load(Ordering::SeqCst), WIDTH);
        assert!(!workspace_active() && DEADLINE.get().is_none());
    }
}
