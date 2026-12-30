//! Full, offline routing and native-schema replay; no provider or user data.
use super::*;
use aris_executor::{projected_tool_specs, ExecutorToolSpec};
use runtime::{
    ApiClient, ApiRequest, AssistantEvent, ContentBlock, ConversationRuntime, RuntimeError,
};
use serde_json::{json, Value};
use std::fs;

#[path = "../../../tools/src/tests/fixtures/workspace_edit.rs"]
mod fixture;
use fixture::{find_sites, seed_documents, targets_from_search};

const REQUEST: &str = "把六份材料中所有编号待填位置改为编号：TEST-42";
const POLICY: efficiency::Policy = efficiency::Policy {
    schemas: Some(12_288),
    skills: Some(5_000),
    stabilize: true,
    shadow: false,
};

fn route(
    text: &str,
    specs: &[ChatToolSpec],
    recent: &BTreeSet<String>,
    previous: Option<&BTreeSet<String>>,
) -> ToolRoutingPlan {
    let mut plan =
        route_chat_tools_with_carry_forward(text, specs, ToolRoutingMode::Active, recent);
    efficiency::apply(&mut plan, specs, text, previous, recent, POLICY);
    plan
}

#[test]
fn workspace_routing_uses_document_counts_or_distinct_paths_after_budgeting() {
    let mut specs = chat_tool_specs(tools::mvp_tool_specs());
    let cold = BTreeSet::new();
    let old = route("hello", &specs, &cold, None).active_names;
    for request in [
        REQUEST,
        "把6份材料中所有编号待填位置改为编号：TEST-42",
        "给这三份报名表都加上学号",
        "修改 12 个文件的作者",
        "在两篇论文里补充日期",
        "把 a.md 和 b.html 的编号改成 TEST-42",
        "将`甲.md`、`乙.txt`中的日期改为今天",
        r"update C:\docs\a.md, C:\docs\b.html",
        "把a.md和b.html的作者改成A",
    ] {
        for previous in [None, Some(&old)] {
            let plan = route(request, &specs, &cold, previous);
            assert!(
                plan.workspace_guidance()
                    .is_some_and(|s| s.contains("WorkspacePatch")),
                "{request}: {plan:?}"
            );
            assert!(
                plan.pinned_names.contains("WorkspaceBatch")
                    && plan.pinned_names.contains("WorkspacePatch")
            );
        }
    }
    for request in [
        "更新一份材料",
        "修改第 12 份材料",
        "修改a.md和a.md的日期",
        "更新 1 个文件的编号",
        "把第 12 行改成 3",
        "更改三条数据",
        "给 a.md 和 ./a.md 加上编号",
        "学号是TEST-42",
        "解释如何修改三份文档",
        "举例说明批量修改文件",
        "给三份 .docx 文档添加标题",
        "修改 a.csv 和 b.csv",
        "把三份材料导出为 .xlsx",
    ] {
        let plan = route(request, &specs, &cold, None);
        assert!(
            !plan.active_names.contains("WorkspacePatch"),
            "{request}: {plan:?}"
        );
    }
    let old = route(REQUEST, &specs, &cold, None).active_names;
    let recent = BTreeSet::from(["WorkspacePatch".into()]);
    let read_only = route("只读检查三份材料，不要修改", &specs, &recent, Some(&old));
    assert!(read_only.active_names.contains("WorkspaceBatch"));
    assert!(!read_only.active_names.contains("WorkspacePatch"));
    assert!(route("编号是TEST-42", &specs, &recent, None)
        .workspace_guidance()
        .is_some());
    specs.retain(|spec| spec.name != "WorkspacePatch");
    assert!(!route(REQUEST, &specs, &recent, Some(&old))
        .active_names
        .contains("WorkspacePatch"));
}

#[test]
fn workspace_search_cannot_restore_a_removed_tool_even_on_an_empty_rerank() {
    let catalog = BTreeMap::from([("WorkspaceBatch".into(), "read-only".into())]);
    for query in ["批量修改文件", "select:WorkspacePatch"] {
        let merged = merge_mcp_tool_search_results(
            json!({"matches":["WorkspacePatch"]}).to_string(),
            &json!({"query":query}).to_string(),
            &catalog,
            &[],
        );
        assert_eq!(
            serde_json::from_str::<Value>(&merged).unwrap()["matches"],
            json!([])
        );
    }
}

struct ReplayModel {
    catalog: Vec<ExecutorToolSpec>,
    visible: Vec<ExecutorToolSpec>,
    missed: bool,
    read_only: bool,
    requests: usize,
    projections: usize,
}

impl ApiClient for ReplayModel {
    fn set_active_tools(&mut self, names: Option<&BTreeSet<String>>) {
        self.visible = projected_tool_specs(&self.catalog, names);
        self.projections += 1;
    }
    fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
        self.requests += 1;
        let required = |tool: &str, arg: &str| {
            let spec = self
                .visible
                .iter()
                .find(|s| s.name == tool)
                .expect("missing native definition");
            assert!(
                spec.input_schema["properties"][arg].is_object(),
                "{tool} {arg}"
            );
        };
        if self.missed && self.requests == 1 {
            assert!(!self
                .visible
                .iter()
                .any(|s| matches!(s.name.as_str(), "WorkspaceBatch" | "WorkspacePatch")));
            required("ToolSearch", "query");
            return Ok(vec![
                AssistantEvent::ToolUse {
                    id: "discover".into(),
                    name: "ToolSearch".into(),
                    input: json!({"query":"select:WorkspaceBatch,WorkspacePatch"}).to_string(),
                },
                AssistantEvent::MessageStop,
            ]);
        }
        assert_eq!(self.projections, 1 + usize::from(self.missed));
        required("WorkspaceBatch", "operations");
        required("WorkspacePatch", "files");
        let last_result = |name: &str| -> Value {
            request
                .messages
                .iter()
                .rev()
                .flat_map(|m| &m.blocks)
                .find_map(|b| match b {
                    ContentBlock::ToolResult {
                        tool_name,
                        output,
                        is_error,
                        ..
                    } if tool_name == name => {
                        assert!(!is_error, "{output}");
                        Some(serde_json::from_str(output).unwrap())
                    }
                    _ => None,
                })
                .expect("model must see the actual tool receipt")
        };
        if self.missed && self.requests == 2 {
            let receipt = last_result("ToolSearch");
            assert_eq!(
                receipt["activated"],
                json!(["WorkspaceBatch", "WorkspacePatch"])
            );
            assert_eq!(receipt["deferred_until_next_turn"], json!([]));
        }
        let action = match self.requests - usize::from(self.missed) {
            1 => AssistantEvent::ToolUse {
                id: "find-1".into(),
                name: "WorkspaceBatch".into(),
                input: find_sites().to_string(),
            },
            2 => {
                let search = last_result("WorkspaceBatch");
                assert_eq!(search["readMetrics"]["snapshotLoads"], 6);
                let result = &search["results"][0]["result"];
                assert_eq!(result["matchedLines"], 8);
                assert_eq!(result["truncated"], false);
                let files = targets_from_search(result);
                AssistantEvent::ToolUse {
                    id: "patch-1".into(),
                    name: "WorkspacePatch".into(),
                    input: json!({"files":files}).to_string(),
                }
            }
            3 if self.read_only => {
                assert!(request.messages.iter().flat_map(|m| &m.blocks).any(|b| matches!(b,
                    ContentBlock::ToolResult {tool_name, is_error: true, ..} if tool_name == "WorkspacePatch")));
                AssistantEvent::TextDelta("permission denied".into())
            }
            3 => {
                let patch = last_result("WorkspacePatch");
                assert_eq!(
                    patch["readMetrics"]["snapshotHits"], 6,
                    "preflight must reuse search"
                );
                assert_eq!(
                    patch["readMetrics"]["snapshotLoads"], 6,
                    "one verification per changed file"
                );
                assert_eq!(patch["succeeded"], 6);
                assert_eq!(patch["verifiedReplacements"], 8);
                assert_eq!(patch["unpublished"], json!([]));
                AssistantEvent::TextDelta("6 files, 8 verified replacements".into())
            }
            _ => panic!("unnecessary provider iteration"),
        };
        Ok(vec![action, AssistantEvent::MessageStop])
    }
}

struct LocalTools(tools::ToolRunContext);
impl ToolExecutor for LocalTools {
    fn execute(&mut self, name: &str, input: &str) -> Result<String, ToolError> {
        tools::execute_tool_with_context(
            name,
            &serde_json::from_str(input).unwrap(),
            self.0.clone(),
        )
        .map_err(ToolError::new)
    }
    fn execute_with_id(&mut self, id: &str, name: &str, input: &str) -> Result<String, ToolError> {
        self.0.tool_use_id = Some(id.into());
        self.execute(name, input)
    }
    fn execution(&self, name: &str) -> ToolExecution {
        tools::tool_execution(name)
    }
}

fn replay(missed: bool, read_only: bool) {
    let root = std::env::temp_dir().join(format!(
        "somniq-routed-{}-{missed}-{read_only}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let names = seed_documents(&root);
    let context = tools::ToolRunContext {
        session_id: Some("author".into()),
        turn_id: Some("test-turn".into()),
        project_execution_context: Some(
            runtime::ProjectExecutionContext::new(&root)
                .with_env(runtime::ARIS_WORKSPACE_ROOT_ENV, &root)
                .with_env("ARIS_SESSION_ID", "author"),
        ),
        ..Default::default()
    };
    let bundle = attach_mcp_tools_with_cancel(
        LocalTools(context),
        chat_tool_specs(tools::mvp_tool_specs()),
        &runtime::RuntimeFeatureConfig::default(),
        None,
        None,
    );
    let mut specs = bundle.tool_specs;
    assert!(specs.len() > MAX_ACTIVE_TOOLS);
    // A neutral plan deliberately misses both tools without removing them from
    // the executor, the search catalog or the permission policy.
    let plan = route(
        if missed { "hello" } else { REQUEST },
        &specs,
        &BTreeSet::new(),
        None,
    );
    efficiency::order_for_cache(&mut specs, &[], &plan.active_names);
    let mode = if read_only {
        PermissionMode::ReadOnly
    } else {
        PermissionMode::WorkspaceWrite
    };
    let policy = permission_policy_for_tools(specs.clone(), mode);
    let client = ReplayModel {
        catalog: executor_tool_specs_for_tools(specs.clone()),
        visible: vec![],
        missed,
        read_only,
        requests: 0,
        projections: 0,
    };
    let mut runtime =
        ConversationRuntime::new(Session::new(), client, bundle.executor, policy, vec![])
            .with_tool_schema_overhead_tokens(
                per_tool_schema_overhead_tokens(&specs, true),
                TOOL_SCHEMA_WRAPPER_OVERHEAD_TOKENS,
            )
            .with_dynamic_tool_routing(plan.runtime_routing())
            .with_initial_schema_order(specs.into_iter().map(|s| s.name).collect())
            .with_schema_budget(POLICY.schemas);
    let summary = runtime.run_turn(REQUEST, None).unwrap();
    assert_eq!(summary.iterations, 3 + usize::from(missed));
    assert_eq!(summary.tool_results.len(), 2 + usize::from(missed));
    assert_eq!(
        final_assistant_text(&summary),
        if read_only {
            "permission denied"
        } else {
            "6 files, 8 verified replacements"
        }
    );
    for (i, name) in names.iter().enumerate() {
        let text = fs::read_to_string(root.join(name)).unwrap();
        let expected = if i == 0 { 3 } else { 1 };
        assert_eq!(
            text.matches("编号待填").count(),
            if read_only { expected } else { 0 }
        );
        assert_eq!(
            text.matches("编号：TEST-42").count(),
            if read_only { 0 } else { expected }
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_cold_conversation_replay_search_patch_and_report() {
    replay(false, false);
}
#[test]
fn workspace_missed_route_recovers_in_the_same_turn() {
    replay(true, false);
}
#[test]
fn workspace_discovery_does_not_grant_write_permission() {
    replay(true, true);
}

#[test]
fn workspace_script_is_pinned_for_aggregation_not_simple_edits() {
    let specs = chat_tool_specs(tools::mvp_tool_specs());
    let cold = BTreeSet::new();
    let old = route("hello", &specs, &cold, None).active_names;
    for task in [
        "只读统计六份材料里学号出现次数",
        "compare across files and count matches",
        "只读统计一个 HTML 文件的五个窗口中每段通过的条数",
    ] {
        let plan = route(task, &specs, &cold, Some(&old));
        assert!(plan.pinned_names.contains("DataScript"), "{plan:?}");
        assert!(plan
            .workspace_guidance()
            .is_some_and(|s| s.contains("DataScript")));
        assert!(!plan.pinned_names.contains("WorkspacePatch"));
    }
    for task in [
        REQUEST,
        "只读检查三份材料",
        "不要用 DataScript 统计多份文件",
        "只读统计一个文件的第六个窗口",
        "只读统计五个窗口的标题",
        "修改一个文件的三个片段",
    ] {
        assert!(
            !route(task, &specs, &cold, None)
                .pinned_names
                .contains("DataScript"),
            "{task}"
        );
    }
}
