//! Isolated replay of a single scripted tool call. All sources are generated
//! here. No live session, API key, historical prompt or historical code is used.
use super::{json, sample_workspace, ProjectExecutionContext, Value};
use runtime::{
    ApiClient, ApiRequest, AssistantEvent, ContentBlock, ConversationRuntime, EventSink, EventType,
    PermissionMode, PermissionPolicy, RuntimeError, Session, ToolError, ToolExecutor,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Client(Option<String>);
impl ApiClient for Client {
    fn stream(&mut self, _: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        Ok(vec![
            match self.0.take() {
                Some(input) => AssistantEvent::ToolUse {
                    id: "script".into(),
                    name: "DataScript".into(),
                    input,
                },
                None => AssistantEvent::TextDelta("Done.".into()),
            },
            AssistantEvent::MessageStop,
        ])
    }
}
struct Queries {
    ctx: tools::ToolRunContext,
    cancel: Option<Instant>,
    files: Vec<String>,
}
impl ToolExecutor for Queries {
    fn begin_data_script(&mut self, _: &str) -> Result<(), ToolError> {
        Ok(())
    }
    fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|d| Instant::now() >= d)
    }
    fn execute(&mut self, tool: &str, input: &str) -> Result<String, ToolError> {
        let args: Value =
            serde_json::from_str(input).map_err(|_| ToolError::new("invalid input"))?;
        let source = args["source"].as_str().unwrap_or_default();
        if tool != "DataQuery"
            || (!self.files.iter().any(|s| s == source) && !source.starts_with("table:"))
        {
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
            parent_id,
            child_id,
            input_hash,
            table_id,
            is_error,
        } = &event.event_type
        {
            self.0.lock().unwrap().push(json!({"parent":parent_id,"id":child_id,"hash":input_hash,"table":table_id,"error":is_error}));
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
    let context = ProjectExecutionContext::new(root)
        .with_env(runtime::ARIS_WORKSPACE_ROOT_ENV, root)
        .with_env(runtime::ARIS_SESSIONS_DIR_ENV, root.join("sessions"))
        .with_env(runtime::ARIS_RUNTIME_ROOT_ENV, root.join("runtime"))
        .with_env("ARIS_DESKTOP_PROJECT_ID", "evaluation");
    let executor = Queries {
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
    let audit = Audit::default();
    let mut rt = ConversationRuntime::new(
        Session::new(),
        Client(Some(v["input"].to_string())),
        executor,
        policy,
        vec![],
    )
    .with_event_sink(Box::new(audit.clone()))
    .with_max_iterations(3);
    runtime::with_project_execution_context(&context, || {
        let summary = rt
            .run_turn("Check local tables", None)
            .map_err(|e| e.to_string())?;
        let [message] = summary.tool_results.as_slice() else {
            return Err("unexpected transcript".into());
        };
        let [ContentBlock::ToolResult {
            tool_use_id,
            tool_name,
            output,
            is_error,
        }] = message.blocks.as_slice()
        else {
            return Err("orphaned child".into());
        };
        if tool_use_id != "script" || tool_name != "DataScript" {
            return Err("incorrect parent".into());
        }
        let report =
            serde_json::from_str::<Value>(output).unwrap_or_else(|_| json!({"failure":output}));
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
        Ok(
            json!({"isError":is_error,"output":report,"audit":*audit.0.lock().unwrap(),"proofs":proofs,"tokens":runtime::estimate_text_tokens(output)}),
        )
    })
}
