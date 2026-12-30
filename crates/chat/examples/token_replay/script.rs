//! Isolated replay of scripted tool calls. All sources are generated
//! here. No live session, API key, historical prompt or historical code is used.
use super::{json, sample_workspace, ProjectExecutionContext, Value};
use runtime::{
    ApiClient, ApiRequest, AssistantEvent, ContentBlock, ConversationRuntime, EventSink, EventType,
    PermissionMode, PermissionPolicy, RuntimeError, Session, ToolError, ToolExecutor,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Client {
    scripts: std::vec::IntoIter<(String, String)>,
    change: Option<std::path::PathBuf>,
}
impl ApiClient for Client {
    fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        Ok(vec![
            match self.scripts.next() {
                Some((id, input)) => {
                    if id == "script-2" {
                        if let Some(path) = self.change.take() {
                            std::fs::write(path, "changed").expect("staged document");
                        }
                    }
                    AssistantEvent::ToolUse {
                        id,
                        name: "DataScript".into(),
                        input,
                    }
                }
                None => AssistantEvent::TextDelta("Done.".into()),
            },
            AssistantEvent::MessageStop,
        ])
    }
}
#[derive(Clone)]
struct Queries {
    ctx: tools::ToolRunContext,
    cancel: Option<Instant>,
    files: Vec<String>,
    executed: Arc<std::sync::atomic::AtomicUsize>,
}
impl ToolExecutor for Queries {
    fn execute_script_batch(
        &mut self,
        calls: &[runtime::data_script::ScriptCall],
    ) -> Vec<Result<runtime::ToolOutput, ToolError>> {
        runtime::data_script::parallel_reads(self, calls, || ())
    }

    fn begin_data_script(&mut self, _: &str) -> Result<(), ToolError> {
        Ok(())
    }
    fn script_workspace(&self) -> Option<&std::path::Path> {
        self.ctx
            .project_execution_context
            .as_ref()
            .map(|ctx| ctx.current_dir())
    }
    fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|d| Instant::now() >= d)
    }
    fn execute(&mut self, tool: &str, input: &str) -> Result<String, ToolError> {
        self.executed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let args: Value =
            serde_json::from_str(input).map_err(|_| ToolError::new("invalid input"))?;
        let source = args["source"].as_str().unwrap_or_default();
        if tool == "DataQuery"
            && (!self.files.iter().any(|s| s == source) && !source.starts_with("table:"))
        {
            return Err(ToolError::new("outside replay scope"));
        }
        if !matches!(
            tool,
            "DataQuery"
                | "read_file"
                | "read_files"
                | "grep_search"
                | "glob_search"
                | "WorkspaceBatch"
        ) {
            return Err(ToolError::new("outside replay scope"));
        }
        tools::execute_tool_with_context(tool, &args, self.ctx.clone()).map_err(ToolError::new)
    }
}
#[derive(Clone, Default)]
struct Audit(Arc<Mutex<Vec<Value>>>);
impl EventSink for Audit {
    fn emit(&mut self, event: &runtime::RuntimeEvent) {
        if let EventType::DataScriptQuery {
            tool_name,
            parent_id,
            child_id,
            input_hash,
            table_id,
            is_error,
        } = &event.event_type
        {
            self.0.lock().unwrap().push(json!({"tool":tool_name,"parent":parent_id,"id":child_id,"hash":input_hash,"table":table_id,"error":is_error}));
        }
    }
}

pub(super) fn replay(v: &Value) -> Result<Value, String> {
    let inputs = v["files"].as_array().ok_or("expected files")?;
    if !(1..=16).contains(&inputs.len()) {
        return Err("expected 1..16 tables".into());
    }
    let scratch = sample_workspace(&json!({"data":[]}))?;
    let root = &scratch.0;
    let mut files = vec![];
    for (i, rows) in inputs.iter().enumerate() {
        let data = serde_json::to_vec(rows).map_err(|_| "bad input")?;
        if !rows.is_array() || data.len() > 8 * 1024 * 1024 {
            return Err("expected small arrays".into());
        }
        let name = format!("f{i}.json");
        std::fs::write(root.join(&name), data).map_err(|_| "cannot stage sample")?;
        files.push(name);
    }
    if let Some(docs) = v["documents"].as_array() {
        std::fs::create_dir(root.join("docs")).map_err(|_| "cannot stage documents")?;
        for (index, text) in docs.iter().enumerate().take(32) {
            let text = text
                .as_str()
                .filter(|s| s.len() <= 1024 * 1024)
                .ok_or("expected small text")?;
            let ext = match v["extensions"][index].as_str() {
                Some(
                    ext @ ("js" | "ts" | "tex" | "md" | "html" | "diff" | "py" | "vue" | "txt"),
                ) => ext,
                _ if index < 4 => "md",
                _ => "html",
            };
            std::fs::write(root.join(format!("docs/doc{index}.{ext}")), text)
                .map_err(|_| "cannot stage document")?;
        }
    }
    let context = ProjectExecutionContext::new(root)
        .with_env(runtime::ARIS_WORKSPACE_ROOT_ENV, root)
        .with_env(runtime::ARIS_SESSIONS_DIR_ENV, root.join("sessions"))
        .with_env(runtime::ARIS_RUNTIME_ROOT_ENV, root.join("runtime"))
        .with_env("ARIS_DESKTOP_PROJECT_ID", "evaluation");
    let executed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let executor = Queries {
        executed: executed.clone(),
        ctx: tools::ToolRunContext {
            session_id: Some("evaluation".into()),
            project_execution_context: Some(context.clone()),
            ..Default::default()
        },
        files,
        cancel: v["cancelMs"]
            .as_u64()
            .map(|ms| Instant::now() + Duration::from_millis(ms.min(10000))),
    };
    let policy = PermissionPolicy::new(PermissionMode::ReadOnly)
        .with_catalog_only()
        .with_tool_requirement("DataScript", PermissionMode::ReadOnly)
        .with_tool_requirement(
            "DataQuery",
            if v["denyQuery"] == true {
                PermissionMode::WorkspaceWrite
            } else {
                PermissionMode::ReadOnly
            },
        );
    let policy = [
        "read_file",
        "read_files",
        "glob_search",
        "grep_search",
        "WorkspaceBatch",
    ]
    .into_iter()
    .filter(|name| v["omitTool"] != *name)
    .fold(policy, |p, name| {
        p.with_tool_requirement(name, PermissionMode::ReadOnly)
    });
    let audit = Audit::default();
    let mut scripts = vec![("script".to_owned(), v["input"].to_string())];
    if let Some(next) = v["next"].as_array() {
        for (i, request) in next.iter().take(3).enumerate() {
            scripts.push((format!("script-{}", i + 2), request.to_string()));
        }
    }
    let count = scripts.len();
    let mut rt = ConversationRuntime::new(
        Session::new(),
        Client {
            scripts: scripts.into_iter(),
            change: (v["changeDocument"] == true).then(|| root.join("docs/doc0.md")),
        },
        executor,
        policy,
        vec![],
    )
    .with_event_sink(Box::new(audit.clone()))
    .with_compaction_session_id("evaluation")
    .with_max_iterations(6);
    runtime::with_project_execution_context(&context, || {
        let start = Instant::now();
        let summary = rt
            .run_turn("Check local tables", None)
            .map_err(|e| e.to_string())?;
        let elapsed = start.elapsed().as_micros();
        if count != summary.tool_results.len() {
            return Err("unexpected transcript".into());
        }
        let mut earlier = vec![];
        let mut total_tokens = 0;
        for (index, message) in summary.tool_results.iter().enumerate() {
            let [ContentBlock::ToolResult {
                tool_use_id,
                tool_name,
                output,
                is_error,
            }] = message.blocks.as_slice()
            else {
                return Err("orphaned child".into());
            };
            let expected = if index == 0 {
                "script".to_owned()
            } else {
                format!("script-{}", index + 1)
            };
            if tool_use_id != &expected || tool_name != "DataScript" {
                return Err("incorrect parent".into());
            }
            let report =
                serde_json::from_str::<Value>(output).unwrap_or_else(|_| json!({"failure":output}));
            total_tokens += runtime::estimate_text_tokens(output);
            if index + 1 < count {
                earlier.push(report);
                continue;
            }
            let mut proofs = vec![];
            if v["verify"] == true {
                let store = runtime::session_tables::SessionTables::open("evaluation")
                    .map_err(|_| "no session")?;
                for id in report["tables"].as_array().into_iter().flatten() {
                    let data = store
                        .load(id.as_str().ok_or("bad id")?)
                        .map_err(|_| "bad table")?;
                    proofs.push(serde_json::from_slice::<Value>(&data).map_err(|_| "bad proof")?);
                }
            }
            return Ok(
                json!({"earlier":earlier,"iterations":summary.iterations,"elapsedUs":elapsed,"totalTokens":total_tokens,"nativeCalls":executed.load(std::sync::atomic::Ordering::Relaxed),"isError":is_error,"output":report,"audit":*audit.0.lock().unwrap(),"proofs":proofs,"tokens":runtime::estimate_text_tokens(output)}),
            );
        }
        Err("no tool result".into())
    })
}
