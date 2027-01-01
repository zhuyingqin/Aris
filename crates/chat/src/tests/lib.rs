use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    attach_mcp_tools_with_cancel, browser_acceptance_snapshot_name,
    browser_output_has_state_evidence, chat_tool_specs, clear_mcp_discovery_cache,
    context_compaction_threshold_for_model, context_window_for_model, final_assistant_text,
    llm_review_override_section, mcp_result_to_tool_output, mcp_tool_timeout_policy_with_defaults,
    mcp_tool_timeout_with_default, merge_mcp_tool_search_results, model_developer,
    model_identity_section, permission_policy_for_tools, resolve_settings_executor_config,
    resolve_summarizer_model, route_chat_tools, summarizer_observer, tool_schema_context_overhead_tokens,
    ChatExecutorConfig, ChatToolSpec, McpToolTimeoutPolicy, ToolRoutingMode, MAX_ACTIVE_TOOLS,
    MAX_ROUTED_TOOLS,
};
use api::AuthSource;
use runtime::{
    ConfigSource, ContentBlock, ConversationMessage, McpServerConfig, McpStdioServerConfig,
    McpToolCallContent, McpToolCallResult, PermissionMode, RuntimeFeatureConfig,
    ScopedMcpServerConfig, StaticToolExecutor, TokenUsage, ToolExecutor, ToolMedia, ToolOutput,
    TurnSummary,
};
use serde_json::{json, Value};

fn routing_spec(name: &str) -> ChatToolSpec {
    ChatToolSpec {
        name: name.to_string(),
        description: format!("{name} test tool"),
        input_schema: json!({"type": "object"}),
        required_permission: PermissionMode::ReadOnly,
    }
}

#[test]
fn data_query_is_discoverable_and_survives_a_tight_schema_budget() {
    let mut specs = desktop_like_catalog();
    specs.extend([routing_spec("DataQuery"),routing_spec("DataPublish")]);
    for text in ["把论文按 DOI 去重", "aggregate results.csv by dataset", "trace table:abc"] {
        let mut plan = route_chat_tools(text, &specs, ToolRoutingMode::Active);
        let policy = super::efficiency::Policy {
            schemas: Some(1), skills: None, stabilize: true, shadow: false,
        };
        super::efficiency::apply(&mut plan,&specs,text,None,&BTreeSet::new(),policy);
        assert!(plan.active_names.contains("DataQuery"), "{plan:?}");
        assert!(plan.active_names.contains("ToolSearch"));
    }
    let neutral = route_chat_tools("hello", &specs, ToolRoutingMode::Active);
    assert!(neutral.deferred_names.contains("DataQuery"));
}

#[test]
fn workspace_batch_intent_routes_the_batch_tool_without_pinning_it_for_neutral_turns() {
    let mut specs = desktop_like_catalog();
    specs.push(routing_spec("WorkspaceBatch"));

    let batch = route_chat_tools(
        "batch search these files and read the matching windows",
        &specs,
        ToolRoutingMode::Active,
    );
    assert!(batch.active_names.contains("WorkspaceBatch"), "{batch:?}");
    assert!(batch.pinned_names.contains("WorkspaceBatch"), "{batch:?}");

    let neutral = route_chat_tools("continue the current answer", &specs, ToolRoutingMode::Active);
    assert!(neutral.deferred_names.contains("WorkspaceBatch"), "{neutral:?}");
}
#[test]
fn data_query_guidance_tracks_the_task_even_when_schemas_carry_over() {
    let mut specs = desktop_like_catalog();
    specs.extend([routing_spec("DataQuery"), routing_spec("DataPublish")]);
    let mut previous = BTreeSet::new();
    for (task, expected) in [
        ("Revision 1 of sample.json. 按 DOI 去重，统计非空 DOI 的唯一数、缺失数、丢弃的重复数。", "normalize"),
        ("Revision 2 of sample.json. 按 group 分组统计，每组给出记录数和 score 最大值。", "group_by"),
        ("Count unique DOIs in papers.CSV", "missingKey"),
        ("Compute mean and standard deviation for runs.csv grouped by dataset", "aggregate"),
        ("筛选 metrics.json 中成功的记录", "filter"),
        ("列出 results.csv 的列名", "view=columns"),
        ("检查 table:abc 的来源", "trace"),
        ("在刚才的结果表中按标题去重", "deduplicate"),
    ] {
        let plan = super::route_chat_tools_with_carry_forward(task, &specs, ToolRoutingMode::Active, &previous);
        assert!(plan.pinned_names.contains("DataQuery"), "{task}");
        assert!(plan.active_names.contains("read_files"));
        assert!(!plan.active_names.contains("DataPublish"));
        let hint = plan.table_query_hint(task).unwrap();
        assert!(hint.contains("DataQuery") && hint.contains(expected), "{task}: {hint}");
        assert!(!hint.contains(".json"));
        previous = plan.active_names;
    }
    for text in [
        "帮我润色摘要", "讨论 CSV 格式", "原样显示 results.csv 的表头", "用 Python 给 runs.csv 分组统计",
        "用 read_files 读取并汇总 runs.csv", "不要用 DataQuery 对 CSV 去重",
        "How to deduplicate a CSV using pandas?", "解释 SQL GROUP BY 子句",
        "对 results.xlsx 分组统计并导出 JSON", "从 https://example.org/a.csv 筛选记录",
    ] {
        let plan = super::route_chat_tools_with_carry_forward(text, &specs, ToolRoutingMode::Active, &previous);
        assert!(plan.active_names.contains("DataQuery"));
        assert!(!plan.pinned_names.contains("DataQuery"), "{text}");
        assert_eq!(plan.table_query_hint(text), None, "{text}");
    }
}

#[test]
fn data_query_hint_needs_an_active_and_visible_tool() {
    let task = "对 results.csv 分组统计";
    let mut specs = desktop_like_catalog();
    let missing = route_chat_tools(task, &specs, ToolRoutingMode::Active);
    assert!(missing.table_query_hint(task).is_none());
    specs.push(routing_spec("DataQuery"));
    for mode in [ToolRoutingMode::Off, ToolRoutingMode::Shadow] {
        let plan = route_chat_tools(task, &specs, mode);
        assert!(plan.table_query_hint(task).is_none());
    }
    let deferred = route_chat_tools("hello", &specs, ToolRoutingMode::Active);
    assert!(deferred.table_query_hint(task).is_none());
}

#[test]
fn data_query_pins_publication_only_on_export_even_with_a_small_budget() {
    let pair = [routing_spec("DataQuery"), routing_spec("DataPublish")];
    let mut small = vec![routing_spec("ToolSearch"), routing_spec("read_files")];
    let mut full = desktop_like_catalog();
    small.extend(pair.clone());
    full.extend(pair);
    for specs in [&small, &full] {
        for (task, export) in [
            ("统计 runs.csv 的均值，不要导出", false),
            ("按 DOI 去重 papers.json 并导出结果", true),
            ("export table:abc to evidence.json", true),
        ] {
            let mut plan = route_chat_tools(task, specs, ToolRoutingMode::Active);
            let policy = super::efficiency::Policy {
                schemas: Some(1), skills: None, stabilize: true, shadow: false,
            };
            super::efficiency::apply(&mut plan, specs, task, None, &BTreeSet::new(), policy);
            assert!(plan.table_query_hint(task).is_some());
            assert_eq!(plan.active_names.contains("DataPublish"), export, "{task}");
            assert_eq!(plan.pinned_names.contains("DataPublish"), export, "{task}");
        }
    }
}

#[test]
fn dynamic_tool_router_keeps_a_bounded_relevant_subset() {
    let names = [
        "ToolSearch",
        "AskUserQuestion",
        "bash",
        "read_file",
        "read_files",
        "glob_search",
        "grep_search",
        "session_search",
        "memory",
        "write_file",
        "append_file",
        "edit_file",
        "multi_edit",
        "change_list",
        "change_get",
        "change_revert",
        "mcp__pw__browser_navigate",
        "mcp__pw__browser_snapshot",
        "mcp__pw__browser_click",
        "mcp__pw__browser_fill_form",
        "mcp__pw__browser_evaluate",
        "mcp__pw__browser_take_screenshot",
        "mcp__pw__browser_wait_for",
        "mcp__pw__browser_resize",
        "LiteratureSearch",
        "ArxivSearch",
        "EvidenceGet",
        "NotebookEdit",
        "ComputeRun",
        "ReadMediaFile",
        "Agent",
    ];
    let specs = names.into_iter().map(routing_spec).collect::<Vec<_>>();
    let plan = route_chat_tools(
        "修复 React UI，并在浏览器验收",
        &specs,
        ToolRoutingMode::Active,
    );

    assert!(plan.active_names.len() <= 20);
    assert!(plan.active_names.contains("ToolSearch"));
    assert!(plan.active_names.contains("read_file"));
    assert!(plan.active_names.contains("read_files"));
    assert!(plan.active_names.contains("edit_file"));
    assert!(plan.active_names.contains("mcp__pw__browser_navigate"));
    assert!(!plan.deferred_names.is_empty());
    assert!(plan.profile.contains("code"));
    assert!(plan.profile.contains("browser"));
}

fn desktop_like_catalog() -> Vec<ChatToolSpec> {
    [
        "ToolSearch",
        "AskUserQuestion",
        "bash",
        "read_file",
        "read_docx",
        "edit_docx",
        "export_docx",
        "format_docx",
        "render_docx",
        "delete_docx_paragraphs",
        "export_docx_pdf",
        "edit_docx_structure",
        "read_odt",
        "remove_odt_highlight",
        "read_files",
        "glob_search",
        "grep_search",
        "session_search",
        "memory",
        "TodoWrite",
        "WorkspaceLayout",
        "write_file",
        "append_file",
        "begin_large_write",
        "append_write_chunk",
        "commit_large_write",
        "edit_file",
        "multi_edit",
        "change_list",
        "change_get",
        "change_revert",
        "mcp__pw__browser_navigate",
        "mcp__pw__browser_snapshot",
        "mcp__pw__browser_click",
        "mcp__pw__browser_evaluate",
        "mcp__pw__browser_type",
        "mcp__pw__browser_fill_form",
        "mcp__pw__browser_take_screenshot",
        "mcp__pw__browser_wait_for",
        "mcp__pw__browser_resize",
        "LiteratureSearch",
        "ArxivSearch",
        "EvidenceGet",
        "NotebookEdit",
        "ComputeRun",
        "ReadMediaFile",
        "WebSearch",
        "WebFetch",
        "Agent",
        "Skill",
    ]
    .into_iter()
    .map(routing_spec)
    .collect()
}

#[test]
fn word_requests_route_native_docx_tools_without_using_partial_keywords() {
    let specs = desktop_like_catalog();
    for request in [
        "修改论文.docx 中这段正文",
        "编辑 Word 文档并保留公式",
        "开始修改doc准确的问题",
        "Review a WORD file",
        "把文件夹中的文件按照公文格式全部重新整理",
        "文档最终调整改为2页，文字内容不变",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        for name in [
            "read_docx",
            "edit_docx",
            "export_docx",
            "format_docx",
            "render_docx",
            "delete_docx_paragraphs",
            "export_docx_pdf",
            "edit_docx_structure",
        ] {
            assert!(plan.active_names.contains(name), "{request}: {plan:?}");
            if name != "edit_docx_structure" {
                assert!(plan.pinned_names.contains(name), "{request}: {plan:?}");
            }
        }
        assert!(plan.active_names.len() <= MAX_ROUTED_TOOLS);
    }
    for request in [
        "删除材料.odt 中的所有高亮并保留格式",
        "Remove highlighting from my ODT file",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        for name in ["read_odt", "remove_odt_highlight"] {
            assert!(plan.active_names.contains(name), "{request}: {plan:?}");
            assert!(plan.pinned_names.contains(name), "{request}: {plan:?}");
        }
    }
    for request in [
        "Explain word embeddings",
        "Review the document routing code",
        "Check keyword matching",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        assert!(
            !plan.active_names.contains("edit_docx"),
            "{request}: {plan:?}"
        );
    }
}

/// The regression: asked to do something every morning, a model saw only the
/// shell and built a Windows Task Scheduler job. The schedule tools must be in
/// view for such requests and stay out for data that merely recurs.
#[test]
fn scheduling_requests_route_the_schedule_tools() {
    let mut specs = desktop_like_catalog();
    specs.extend(
        ["ScheduleCreate", "ScheduleList", "ScheduleView", "ScheduleEdit"]
            .into_iter()
            .map(routing_spec),
    );
    for request in [
        "帮我建一个定时任务，每天早上9点总结邮件",
        "每周一自动检查一下新论文",
        "提醒我明天下午三点交报告",
        "把那个定时任务暂停",
        "Every morning, summarise the new arXiv papers for me",
        "remind me tomorrow at 9 to submit the review",
        "schedule a weekly check of the citation counts",
        "Recuérdame revisar los resultados mañana",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        for name in ["ScheduleCreate", "ScheduleList", "ScheduleEdit"] {
            assert!(plan.active_names.contains(name), "{request}: {plan:?}");
        }
        assert!(plan.active_names.len() <= MAX_ROUTED_TOOLS);
    }
    for request in [
        "画出每天的数据分布",
        "compute the daily returns from prices.csv",
        "tune the learning rate schedule",
        "plot weekly sales",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        assert!(
            !plan.active_names.contains("ScheduleCreate"),
            "{request}: {plan:?}"
        );
    }
}

/// The research team's tools come as one block when the user talks about the
/// team, and never form a group while the official plugin is off.
#[test]
fn team_requests_route_the_team_tools_only_when_the_plugin_is_on() {
    const TEAM: [&str; 6] = [
        "team_status",
        "team_assign",
        "team_report",
        "team_check",
        "team_acknowledge",
        "team_remember",
    ];
    let mut specs = desktop_like_catalog();
    specs.extend(TEAM.into_iter().map(routing_spec));
    for request in [
        "把基线复现派给工程师",
        "看看研究团队现在的进度",
        "assign the ablation to the engineer role",
        "check what the research team reported",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        for name in TEAM {
            assert!(plan.active_names.contains(name), "{request}: {plan:?}");
        }
        assert!(plan.active_names.len() <= MAX_ROUTED_TOOLS);
    }
    let off = route_chat_tools("把基线复现派给工程师", &desktop_like_catalog(), ToolRoutingMode::Active);
    assert!(!off.active_names.iter().any(|name| name.starts_with("team_")));
}

#[test]
fn plugin_panel_requests_pin_the_panel_tool_but_panel_data_does_not() {
    let mut specs = desktop_like_catalog();
    specs.extend([routing_spec("PluginManager"), routing_spec("PluginPanel")]);
    for request in [
        "把最新的实验结果更新到实验看板",
        "Refresh the dashboard from results/",
        "update every widget of the Experiment board panel with PluginPanel",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        assert!(
            plan.pinned_names.contains("PluginPanel"),
            "{request}: {plan:?}"
        );
    }
    let plan = route_chat_tools("用面板数据做固定效应回归", &specs, ToolRoutingMode::Active);
    assert!(!plan.active_names.contains("PluginPanel"), "{plan:?}");
}

#[test]
fn plugin_requests_pin_the_plugin_manager_with_a_file_writer() {
    let mut specs = desktop_like_catalog();
    specs.push(routing_spec("PluginManager"));
    for request in [
        "做一个记录实验假设的侧栏面板插件",
        "把 scripts/fetch_doi.py 包成工具",
        "Build a SomniQ plugin with a sidebar panel",
        "wrap this script as an MCP server",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        for name in ["PluginManager", "write_file"] {
            assert!(plan.pinned_names.contains(name), "{request}: {plan:?}");
        }
        assert!(plan.profile.contains("plugins"), "{request}: {plan:?}");
        assert!(plan.active_names.len() <= MAX_ROUTED_TOOLS);
    }
    for request in [
        "修复论文第三节的公式",
        "Summarize this paper's related work",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        assert!(
            !plan.active_names.contains("PluginManager"),
            "{request}: {plan:?}"
        );
    }
}

#[test]
fn drawing_router_pins_api_for_gpt_requests_and_honors_explicit_webpage_requests() {
    let mut specs = desktop_like_catalog();
    specs.extend([routing_spec("SomniImage"), routing_spec("ChatGptWebImage")]);
    for prompt in [
        "生成一个小猪佩奇的图，使用GPT",
        "使用API生成图",
        "用 GPT Image 2 画一张图",
        "Create an illustration using GPT",
    ] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        assert!(
            plan.pinned_names.contains("SomniImage"),
            "{prompt}: {plan:?}"
        );
        assert!(!plan.pinned_names.contains("ChatGptWebImage"), "{prompt}");
    }
    for prompt in [
        "用 Oracle 网页生成图片",
        "Create an image with Image Assist",
    ] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        assert!(plan.pinned_names.contains("ChatGptWebImage"), "{prompt}");
        assert!(!plan.pinned_names.contains("SomniImage"), "{prompt}");
    }
    let read = route_chat_tools(
        "Analyze this attached image",
        &specs,
        ToolRoutingMode::Active,
    );
    assert!(!read.pinned_names.contains("SomniImage"));
    specs.retain(|spec| spec.name != "SomniImage");
    let unavailable = route_chat_tools("使用API生成图", &specs, ToolRoutingMode::Active);
    assert!(!unavailable.active_names.contains("SomniImage"));
}

#[test]
fn dynamic_tool_router_gives_every_matched_intent_its_required_tools() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools(
        "创建一个新的配置文件，再修改 lib.rs，最后在浏览器里验收页面",
        &specs,
        ToolRoutingMode::Active,
    );

    // Create.
    assert!(plan.active_names.contains("write_file"), "{plan:?}");
    // Modify.
    for name in ["read_file", "edit_file", "multi_edit"] {
        assert!(plan.active_names.contains(name), "{name} missing: {plan:?}");
    }
    // Browser acceptance: observe, act, and read state back.
    for name in [
        "mcp__pw__browser_navigate",
        "mcp__pw__browser_snapshot",
        "mcp__pw__browser_click",
        "mcp__pw__browser_evaluate",
    ] {
        assert!(plan.active_names.contains(name), "{name} missing: {plan:?}");
    }
    // The first intent must not drain the budget before the later ones are served.
    assert!(plan.active_names.len() <= MAX_ACTIVE_TOOLS);
}

#[test]
fn dynamic_tool_router_serves_a_multi_file_investigation() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools(
        "调查一下这个 bug 在哪些文件里被触发",
        &specs,
        ToolRoutingMode::Active,
    );

    for name in ["read_files", "glob_search", "grep_search"] {
        assert!(plan.active_names.contains(name), "{name} missing: {plan:?}");
    }
    assert!(plan.profile.contains("investigate"), "{plan:?}");
}

#[test]
fn collaboration_and_recovered_child_continuation_keep_all_six_actions_visible() {
    let mut catalog = desktop_like_catalog();
    catalog.extend(crate::chat_tool_specs(tools::collaboration::tool_specs()));
    for prompt in [
        "检查后端恢复与前端状态同步",
        "继续子任务 /root/backend，在原有子会话中续派",
        "Investigate two independent modules in parallel",
    ] {
        let plan = route_chat_tools(prompt, &catalog, ToolRoutingMode::Active);
        for name in tools::collaboration::ACTIONS {
            assert!(
                plan.active_names.contains(name),
                "{prompt}: missing {name}: {plan:?}"
            );
        }
        assert!(plan.active_names.len() <= MAX_ROUTED_TOOLS);
    }
    let simple = route_chat_tools("解释这个函数", &catalog, ToolRoutingMode::Active);
    assert!(!simple.active_names.contains("spawn_agent"));
}

#[test]
fn dynamic_tool_router_pins_core_tools_within_the_hard_cap() {
    let specs = desktop_like_catalog();
    let every_name = specs
        .iter()
        .map(|spec| spec.name.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    for prompt in [
        "修复 React UI，并在浏览器验收",
        "查一下最新文献并整理引用",
        "跑一下这个 notebook 的数据分析",
        "随便聊聊",
        // A prompt that names more tools than the entire budget.
        &format!("用这些工具做点什么：{every_name}"),
    ] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        assert!(plan.active_names.len() <= MAX_ROUTED_TOOLS, "{plan:?}");
        assert!(MAX_ROUTED_TOOLS <= MAX_ACTIVE_TOOLS);
        assert!(plan.pinned_names.is_subset(&plan.active_names), "{plan:?}");
        assert!(
            plan.pinned_names.len() < plan.active_names.len(),
            "{plan:?}"
        );
        // Without ToolSearch the model cannot recover anything that was routed
        // away, so it is never evictable.
        assert!(plan.pinned_names.contains("ToolSearch"), "{plan:?}");
        assert_eq!(
            plan.active_names.len() + plan.deferred_names.len(),
            plan.catalog_names.len(),
            "{plan:?}"
        );
    }
}

/// A website task used to cost one `ToolSearch` call per browser tool, because
/// the router activated two of them and the search required every query term to
/// be a substring of one name. Routing now lands the acceptance bundle up front
/// and one keyword search covers the rest.
#[test]
fn a_browser_task_needs_at_most_one_tool_search_for_the_whole_family() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools("在浏览器里验收这个页面", &specs, ToolRoutingMode::Active);

    let catalog = specs
        .iter()
        .map(|spec| (spec.name.clone(), spec.description.clone()))
        .collect::<BTreeMap<_, _>>();
    let merged = merge_mcp_tool_search_results(
        json!({"matches": [], "query": "browser", "total_deferred_tools": 0}).to_string(),
        r#"{"query":"browser"}"#,
        &catalog,
        &[],
    );
    let merged: Value = serde_json::from_str(&merged).expect("merged search output");

    let mut reachable = plan.active_names.clone();
    reachable.extend(
        merged["matches"]
            .as_array()
            .expect("matches")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string),
    );
    for name in [
        "mcp__pw__browser_navigate",
        "mcp__pw__browser_snapshot",
        "mcp__pw__browser_click",
        "mcp__pw__browser_evaluate",
        "mcp__pw__browser_type",
        "mcp__pw__browser_take_screenshot",
    ] {
        assert!(
            reachable.contains(name),
            "{name} unreachable: {reachable:?}"
        );
    }
}

/// Every one of these is a real message from a session that spent 148 tool
/// calls editing a website. None matched an intent, so the router served the
/// read-only core for the whole session: `edit_file` reached the model in 1 of
/// 128 requests, and that request made no tool calls at all. Every edit went
/// through a `bash` heredoc instead, which cost two failed here-documents, two
/// GBK encoding crashes, and one corrupted JavaScript file.
#[test]
fn dynamic_tool_router_serves_plainly_worded_edit_requests() {
    let specs = desktop_like_catalog();
    for prompt in [
        "到2026就停，不要循环跳",
        "刷新还有，你删一下",
        "2026部分，你弄一个20周年",
        "这个Logo背景色弄成透明，所有的颜色弄为白色",
        "Posters Xiaoou 的文件夹，你将这个里面的海报，全部按照Posters的命名方式重命名后放到文件夹，并且显示到网页上",
    ] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        for name in ["edit_file", "multi_edit"] {
            assert!(
                plan.active_names.contains(name),
                "{name} missing for {prompt:?}: {plan:?}"
            );
        }
        assert!(plan.profile.contains("code"), "{prompt:?}: {plan:?}");
    }
}

/// The editors are core, not a reward for phrasing the request in a way the
/// keyword table recognizes. A prompt that matches no intent at all still has
/// to be able to change a file.
#[test]
fn dynamic_tool_router_always_pins_the_file_editors() {
    let specs = desktop_like_catalog();
    for prompt in ["随便聊聊", "部署到服务器上", ""] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        for name in ["edit_file", "multi_edit", "bash"] {
            assert!(
                plan.pinned_names.contains(name),
                "{name} not pinned for {prompt:?}: {plan:?}"
            );
        }
    }
}

#[test]
fn dynamic_tool_router_pins_the_confirmation_path_before_deploying() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools("部署到服务器上", &specs, ToolRoutingMode::Active);

    assert!(plan.profile.contains("deploy"), "{plan:?}");
    assert!(plan.pinned_names.contains("AskUserQuestion"), "{plan:?}");
}

/// A keyword buried inside a longer word is not an intent. The desktop's own
/// attachment boilerplate supplied `ui` (from "requires") and `search` (from
/// "searching"), which loaded the browser and literature bundles onto a turn
/// that only asked for a logo to be recolored.
#[test]
fn dynamic_tool_router_ignores_attachment_boilerplate() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools(
        "这个Logo背景色弄成透明，所有的颜色弄为白色\n\n\
         [Attached image: image.png; local path: .somniq/uploads/1789526116789808800-0-image.png]\n\
         The image is included directly in this message. Inspect it directly instead of searching \
         the workspace for it. Use the local path only when a tool requires a file path.",
        &specs,
        ToolRoutingMode::Active,
    );

    assert!(plan.profile.contains("code"), "{plan:?}");
    assert!(!plan.profile.contains("research"), "{plan:?}");
    assert!(!plan.active_names.contains("LiteratureSearch"), "{plan:?}");
    assert!(
        !plan.active_names.contains("mcp__pw__browser_navigate"),
        "{plan:?}"
    );
}

/// `LiteratureSearch` runs a full protocol in one call and
/// `LiteratureSearchPreview` plans it, so a literature turn is offered those
/// two. The create/execute aliases stay deferred — reachable through ToolSearch
/// or by naming them — instead of competing for the turn's tool slots.
#[test]
fn dynamic_tool_router_keeps_protocol_aliases_deferred() {
    let mut specs = desktop_like_catalog();
    for name in [
        "LiteratureSearchPreview",
        "LiteratureSearchProtocolCreate",
        "LiteratureSearchExecute",
    ] {
        specs.push(routing_spec(name));
    }
    let plan = route_chat_tools("帮我系统检索相关文献", &specs, ToolRoutingMode::Active);

    assert!(plan.profile.contains("research"), "{plan:?}");
    assert!(plan.active_names.contains("LiteratureSearch"), "{plan:?}");
    assert!(
        plan.active_names.contains("LiteratureSearchPreview"),
        "{plan:?}"
    );
    for alias in ["LiteratureSearchProtocolCreate", "LiteratureSearchExecute"] {
        assert!(!plan.active_names.contains(alias), "{alias}: {plan:?}");
        assert!(plan.deferred_names.contains(alias), "{alias}: {plan:?}");
    }

    let named = route_chat_tools(
        "用 LiteratureSearchExecute 继续执行那个检索方案",
        &specs,
        ToolRoutingMode::Active,
    );
    assert!(
        named.active_names.contains("LiteratureSearchExecute"),
        "{named:?}"
    );
}

#[test]
fn keyword_matching_anchors_at_a_word_start() {
    // Infix hits are never an intent.
    assert!(!super::contains_term("when a tool requires a path", "ui"));
    assert!(!super::contains_term("open the homepage", "page"));
    assert!(!super::contains_term("an exchange rate", "change"));
    assert!(!super::contains_term("the suffix table", "fix"));
    // A word start is, and English inflection still counts.
    assert!(super::contains_term("tweak the ui a bit", "ui"));
    assert!(super::contains_term("i updated the config", "update"));
    assert!(super::contains_term("fixes for the parser", "fix"));
    // Two-letter stems are the exception: they must also end at a boundary,
    // because a word start alone still lets `uid` through.
    assert!(!super::contains_term("the user uid column", "ui"));
    // CJK has no word separators, so substring semantics are kept.
    assert!(super::contains_term("你删一下这段", "删"));
    // A term whose own edge is not a word character needs no boundary there.
    assert!(super::contains_term("see https://example.com", "https://"));
}

/// A resumed turn arrives as a whole summary document. Routing on all of it
/// takes its signal from preserved tool traces and section headers instead of
/// from the request the summary itself marks as authoritative.
#[test]
fn dynamic_tool_router_resumes_on_the_stated_goal() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools(
        "This session is being continued from a previous conversation that ran out of context.\n\n\
         ## Current Focus\n\
         - Active user goal: 把首页的年份改成 2026\n\
         - Aris internal continuation/compaction prompts are resume metadata, not user tasks.\n\n\
         ## Main-line Check\n\
         - failure repeated 2 times: mcp__playwright__browser_navigate: ### error\n\
         - 36 tool calls have run since the user's last message.\n",
        &specs,
        ToolRoutingMode::Active,
    );

    assert!(plan.profile.contains("code"), "{plan:?}");
    // The preserved failure trace names a browser tool; it is a record of what
    // went wrong, not a request to do it again.
    assert!(
        !plan.active_names.contains("mcp__pw__browser_navigate"),
        "{plan:?}"
    );
}

/// The compactor writes the same goal field three ways. Only the first was
/// recognized, so a session compacted more than once — the case this is for —
/// went back to routing on the whole document, where the literal section header
/// `## Current Focus` supplies the web intent's `current` keyword.
#[test]
fn dynamic_tool_router_resumes_on_every_spelling_of_the_goal() {
    let specs = desktop_like_catalog();
    for goal_line in [
        "- Active user goal: 把首页的年份改成 2026",
        "- Active user goal from prior compacted state: 把首页的年份改成 2026",
    ] {
        let plan = route_chat_tools(
            &format!(
                "This session is being continued from a previous conversation that ran out of \
                 context.\n\n## Current Focus\n{goal_line}\n- Aris internal \
                 continuation/compaction prompts are resume metadata, not user tasks.\n"
            ),
            &specs,
            ToolRoutingMode::Active,
        );

        assert_eq!(plan.profile, "core+code", "{goal_line:?}: {plan:?}");
        for name in ["WebSearch", "WebFetch"] {
            assert!(
                !plan.pinned_names.contains(name),
                "{goal_line:?} pinned {name}: {plan:?}"
            );
        }
    }
}

/// "No request in this range" is an empty goal, not a missing one. Falling
/// through to the full document here routed on the headers again.
#[test]
fn dynamic_tool_router_does_not_invent_an_intent_for_a_goalless_resume() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools(
        "This session is being continued from a previous conversation that ran out of context.\n\n\
         ## Current Focus\n\
         - No explicit user request found in compacted range.\n\
         - Recent preserved messages, if any, supersede this summary.\n\n\
         ## Main-line Check\n\
         - failure repeated 2 times: mcp__playwright__browser_navigate: ### error\n",
        &specs,
        ToolRoutingMode::Active,
    );

    assert_eq!(plan.profile, "core", "{plan:?}");
}

/// The pinned block keeps the session's *first* request forever by design, so
/// it cannot be read as a list of current intents. A session that opened with a
/// literature ask and is now editing CSS was still pinning `LiteratureSearch`.
#[test]
fn dynamic_tool_router_resumes_on_the_latest_pinned_request_only() {
    let specs = desktop_like_catalog();
    let resume = |focus: &str| {
        route_chat_tools(
            &format!(
                "This session is being continued from a previous conversation that ran out of \
                 context.\n\n## Current Focus\n{focus}\n\n## Pinned Context (verbatim — \
                 authoritative, do not drop)\n- User request: 帮我检索一下联邦学习的最新论文，做个文献综述\n\
                 - User request: 把 logo 的背景改成白色\n",
            ),
            &specs,
            ToolRoutingMode::Active,
        )
    };

    // A stated goal wins outright; the pinned block is not consulted at all.
    let stated = resume("- Active user goal: 把 logo 的背景改成白色");
    assert_eq!(stated.profile, "core+code", "{stated:?}");
    assert!(
        !stated.pinned_names.contains("LiteratureSearch"),
        "{stated:?}"
    );

    // With no stated goal, the newest pinned request stands in for it — not the
    // whole list, whose oldest entry outlives the intent it came from.
    let fallback = resume("- No explicit user request found in compacted range.");
    assert_eq!(fallback.profile, "core+code", "{fallback:?}");
    assert!(
        !fallback.pinned_names.contains("LiteratureSearch"),
        "{fallback:?}"
    );
}

/// A group's `required` is allocated before any group's `optional`, so a stray
/// intent match does not just add tools — it evicts them. These are the bare
/// CJK verbs that used to match ordinary prose.
#[test]
fn dynamic_tool_router_does_not_read_an_edit_intent_into_ordinary_prose() {
    let specs = desktop_like_catalog();
    for prompt in [
        "这个算法的复杂度是多少？顺便说说加州理工那篇",
        "帮我检索联邦学习的论文，再加一篇综述",
        "启动开发服务器看一下",
    ] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        assert!(!plan.profile.contains("code"), "{prompt:?}: {plan:?}");
        assert!(!plan.profile.contains("deploy"), "{prompt:?}: {plan:?}");
        // Still able to edit, because the editors are pinned rather than earned.
        assert!(
            plan.pinned_names.contains("edit_file"),
            "{prompt:?}: {plan:?}"
        );
    }
}

#[test]
fn dynamic_tool_router_pins_a_tool_the_user_named() {
    let specs = desktop_like_catalog();
    let plan = route_chat_tools(
        "用 multi_edit 把这三处一起改了",
        &specs,
        ToolRoutingMode::Active,
    );

    assert!(plan.pinned_names.contains("multi_edit"), "{plan:?}");
}

/// The system prompt says a matching skill MUST be invoked and, on Windows, that
/// PowerShell is the shell to prefer. Both rules need their tool visible from the
/// first request, whatever the prompt's wording.
#[test]
fn dynamic_tool_router_pins_the_tools_the_system_prompt_requires() {
    let mut specs = desktop_like_catalog();
    specs.extend([routing_spec("PowerShell"), routing_spec("LlmReview")]);
    for prompt in ["随便聊聊", "帮我写论文的引言", ""] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        assert!(plan.pinned_names.contains("Skill"), "{prompt:?}: {plan:?}");
        assert_eq!(
            plan.pinned_names.contains("PowerShell"),
            cfg!(windows),
            "{prompt:?}: {plan:?}"
        );
        assert!(plan.active_names.len() <= MAX_ROUTED_TOOLS, "{plan:?}");
    }
}

/// `LlmReview` is the only route to an independent review, so asking for one
/// routes it; ordinary "review this code" reading work does not.
#[test]
fn dynamic_tool_router_routes_llm_review_only_for_an_independent_review() {
    let mut specs = desktop_like_catalog();
    specs.push(routing_spec("LlmReview"));
    for prompt in [
        "请做一次独立审查",
        "让审稿人评审这篇论文",
        "Get a second opinion from an external reviewer",
        "run a cross-model review of the proof",
    ] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        assert!(
            plan.pinned_names.contains("LlmReview"),
            "{prompt}: {plan:?}"
        );
        assert!(plan.profile.contains("review"), "{prompt}: {plan:?}");
    }
    for prompt in [
        "Review the document routing code",
        "审查一下这个函数",
        "preview the page",
    ] {
        let plan = route_chat_tools(prompt, &specs, ToolRoutingMode::Active);
        assert!(
            !plan.active_names.contains("LlmReview"),
            "{prompt}: {plan:?}"
        );
    }
}

#[test]
fn browser_mutations_resolve_their_matching_snapshot_tool() {
    let tools = BTreeSet::from([
        "mcp__playwright__browser_click".to_string(),
        "mcp__playwright__browser_snapshot".to_string(),
        "mcp__other__browser_snapshot".to_string(),
    ]);
    assert_eq!(
        browser_acceptance_snapshot_name("mcp__playwright__browser_click", &tools).as_deref(),
        Some("mcp__playwright__browser_snapshot")
    );
    assert_eq!(
        browser_acceptance_snapshot_name("mcp__playwright__browser_snapshot", &tools),
        None
    );

    let output = ToolOutput::text("### Page state\n- Page URL: http://localhost:3000");
    assert!(browser_output_has_state_evidence(&output));
}

#[test]
fn dynamic_tool_router_falls_back_to_full_catalog_without_tool_search() {
    let specs = (0..25)
        .map(|index| routing_spec(&format!("custom_{index}")))
        .collect::<Vec<_>>();
    let plan = route_chat_tools("do the custom task", &specs, ToolRoutingMode::Active);

    assert_eq!(plan.active_names.len(), specs.len());
    assert!(plan.deferred_names.is_empty());
    assert_eq!(plan.profile, "fallback-no-tool-search");
}

#[test]
fn tool_search_can_find_non_mcp_tools_from_the_full_chat_catalog() {
    let inner = StaticToolExecutor::new().register("ToolSearch", |_| {
        Ok(json!({
            "matches": [],
            "query": "mail draft",
            "total_deferred_tools": 0
        })
        .to_string())
    });
    let mut bundle = attach_mcp_tools_with_cancel(
        inner,
        vec![routing_spec("MailDraft")],
        &RuntimeFeatureConfig::default(),
        None,
        None,
    );
    let output = bundle
        .executor
        .execute("ToolSearch", r#"{"query":"mail draft","max_results":5}"#)
        .expect("search catalog");
    assert!(output.contains("MailDraft"), "{output}");
}

#[test]
fn browser_tool_timeout_is_class_aware() {
    assert_eq!(
        mcp_tool_timeout_with_default(
            "mcp__playwright__browser_evaluate",
            r#"{"function":"() => 1"}"#,
            120,
        ),
        Some(std::time::Duration::from_secs(120))
    );
    assert_eq!(
        mcp_tool_timeout_with_default("mcp__codex__run", r#"{"prompt":"work"}"#, 120),
        None
    );
    assert_eq!(
        mcp_tool_timeout_with_default("bash", r#"{"command":"train"}"#, 120),
        None
    );
}

#[test]
fn explicit_browser_wait_extends_safety_deadline() {
    let extended = mcp_tool_timeout_policy_with_defaults(
        "mcp__playwright__browser_wait_for",
        r#"{"time":600}"#,
        120,
        600,
    )
    .expect("browser wait policy");
    assert_eq!(extended.idle_timeout, std::time::Duration::from_secs(630));
    assert_eq!(extended.hard_timeout, std::time::Duration::from_secs(630));

    let capped = mcp_tool_timeout_policy_with_defaults(
        "mcp__playwright__browser_wait_for",
        r#"{"time":99999}"#,
        120,
        600,
    )
    .expect("capped browser wait policy");
    assert_eq!(capped.idle_timeout, std::time::Duration::from_secs(1_800));
    assert_eq!(capped.hard_timeout, std::time::Duration::from_secs(1_800));
}

#[test]
fn summarizer_model_honors_explicit_setting_over_defaults() {
    let anthropic = ChatExecutorConfig::Anthropic {
        auth: AuthSource::ApiKey("k".into()),
        base_url: "https://api.anthropic.com".into(),
        send_betas: false,
    };
    let openai = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://example.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        // Unknown catalogue: only the executor's own model is known to exist.
        known_models: Vec::new(),
    };

    // Explicit setting wins regardless of provider/model. (These paths
    // short-circuit before the env var, so they are deterministic.)
    assert_eq!(
        resolve_summarizer_model(&anthropic, "claude-opus-4-8", Some("off")),
        None
    );
    assert_eq!(
        resolve_summarizer_model(&openai, "MiniMax-M3", Some("MiniMax-Cheap")),
        Some("MiniMax-Cheap".to_string())
    );
    // "auto" forces the per-provider default.
    assert_eq!(
        resolve_summarizer_model(&anthropic, "claude-opus-4-8", Some("auto")),
        Some("claude-haiku-4-5-20251001".to_string())
    );
    // Haiku still uses an LLM summary; it just reuses the active model.
    assert_eq!(
        resolve_summarizer_model(&anthropic, "claude-haiku-4-5-20251001", Some("auto")),
        Some("claude-haiku-4-5-20251001".to_string())
    );
    // OpenAI-compatible "auto" never infers a sibling from the family name.
    // With no catalogue a flagship uses the deterministic fallback rather than
    // a guessed model or a second large request to the main one.
    assert_eq!(
        resolve_summarizer_model(&openai, "MiniMax-M3", Some("default")),
        None
    );
    for flagship in ["gpt-5", "gpt-5.5", "gpt-4o", "gpt-4.1", "gpt-6.1-sol"] {
        assert_eq!(
            resolve_summarizer_model(&openai, flagship, Some("default")),
            None,
            "{flagship}: no model name may be guessed"
        );
    }
    // The executor's own model is known to exist, so a cheap one summarizes.
    for cheap in ["gpt-6-luna", "gpt-5.4-mini", "MiniMax-M3.1-Flash"] {
        assert_eq!(
            resolve_summarizer_model(&openai, cheap, Some("default")),
            Some(cheap.to_string())
        );
    }
}

/// A model family name is not a promise that the gateway carries the family.
///
/// The managed gateway serves `gpt-5.x` and no `-mini` at all, so guessing one
/// spent three retries (1+2+4s) and then fell back to the deterministic summary
/// on *every* compaction — the LLM summary never ran there at all.
#[test]
fn a_cheap_sibling_is_only_used_when_the_gateway_actually_serves_it() {
    let gateway_without_cheap_gpt = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://gateway.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec!["gpt-5.6-sol".into(), "MiniMax-M3".into()],
    };
    assert_eq!(
        resolve_summarizer_model(&gateway_without_cheap_gpt, "gpt-5.6-sol", Some("auto")),
        None,
        "a sibling the gateway does not serve must not be attempted"
    );

    let gateway_with_mini = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://gateway.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec!["gpt-5".into(), "GPT-5-Mini".into()],
    };
    assert_eq!(
        resolve_summarizer_model(&gateway_with_mini, "gpt-5", Some("auto")),
        Some("GPT-5-Mini".to_string()),
        "a served sibling is used, spelled the way the gateway lists it"
    );

    // An explicit choice still overrides the catalogue check: the operator may
    // know something the persisted list does not.
    assert_eq!(
        resolve_summarizer_model(
            &gateway_without_cheap_gpt,
            "gpt-5.6-sol",
            Some("some-small-model")
        ),
        Some("some-small-model".to_string())
    );
}

/// The managed gateway's GPT tiers are named Sol and Luna, with no `-mini`.
/// Luna is the cheap one, so it summarizes for itself and for Sol.
#[test]
fn the_managed_gateway_summarizes_gpt_sessions_with_its_luna_tier() {
    let managed = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://gateway.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec![
            "MiniMax-M3".into(),
            "deepseek-v4.1-flash".into(),
            "gpt-5.6-luna".into(),
            "gpt-6-sol".into(),
            "kimi-k3".into(),
            "qwen3.8-flash".into(),
        ],
    };
    assert_eq!(
        resolve_summarizer_model(&managed, "gpt-5.6-luna", Some("auto")),
        Some("gpt-5.6-luna".to_string())
    );
    assert_eq!(
        resolve_summarizer_model(&managed, "gpt-6-sol", Some("auto")),
        Some("gpt-5.6-luna".to_string())
    );
    // Flagships with no cheap relative on the gateway stay on the fallback.
    for flagship in ["MiniMax-M3", "kimi-k3"] {
        assert_eq!(
            resolve_summarizer_model(&managed, flagship, Some("auto")),
            None,
            "{flagship}"
        );
    }
}

/// With several same-vendor cheap models on offer, the closest relative of the
/// executor wins instead of whichever name sorts first.
#[test]
fn the_closest_cheap_relative_in_the_catalogue_is_preferred() {
    let catalogue = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://gateway.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec![
            "gpt-4.1-mini".into(),
            "gpt-4o-mini".into(),
            "gpt-5.4-mini".into(),
            "gpt-5.4-nano".into(),
            "gpt-5.5".into(),
            "gpt-6-luna".into(),
            "gpt-6.1-sol".into(),
        ],
    };
    assert_eq!(
        resolve_summarizer_model(&catalogue, "gpt-5.5", Some("auto")),
        Some("gpt-5.4-mini".to_string())
    );
    assert_eq!(
        resolve_summarizer_model(&catalogue, "gpt-6.1-sol", Some("auto")),
        Some("gpt-6-luna".to_string())
    );
}

/// An Anthropic-compatible endpoint can front another vendor entirely. Haiku
/// exists only where the executor is itself a Claude model.
#[test]
fn an_anthropic_compatible_endpoint_does_not_get_a_haiku_it_cannot_serve() {
    let compat = ChatExecutorConfig::Anthropic {
        auth: AuthSource::BearerToken("k".into()),
        base_url: "https://api.minimaxi.com/anthropic".into(),
        send_betas: false,
    };
    for flagship in ["MiniMax-M3", "deepseek-v4-pro"] {
        assert_eq!(
            resolve_summarizer_model(&compat, flagship, Some("auto")),
            None,
            "{flagship}"
        );
    }
    assert_eq!(
        resolve_summarizer_model(&compat, "MiniMax-M3.1-Flash", Some("auto")),
        Some("MiniMax-M3.1-Flash".to_string())
    );
    // Claude models keep Haiku, on the official endpoint or a proxy.
    assert_eq!(
        resolve_summarizer_model(&compat, "claude-fable-5.1", Some("auto")),
        Some("claude-haiku-4-5-20251001".to_string())
    );
}

/// An OpenAI-compatible catalog can list models routed through different
/// vendors. That does not mean credentials/endpoints are interchangeable.
#[test]
fn an_unfamiliar_model_only_takes_a_same_vendor_summarizer() {
    let managed = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://gateway.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec![
            "MiniMax-M3".into(),
            "Qwen3.8-Flash-Next".into(),
            "claude-opus-5".into(),
            "deepseek-v4.1-flash".into(),
            "gpt-5.6-sol".into(),
        ],
    };

    // The executor is itself a cheap tier: summarizing with it costs no more
    // than the turn that triggered the compaction.
    assert_eq!(
        resolve_summarizer_model(&managed, "deepseek-v4.1-flash", Some("auto")),
        Some("deepseek-v4.1-flash".to_string()),
    );

    // A cross-vendor cheap model is not attempted with the executor's route.
    assert_eq!(
        resolve_summarizer_model(&managed, "claude-opus-5", Some("auto")),
        None,
    );

    // Same vendor wins when the catalogue offers a choice.
    let two_vendors = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://gateway.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec![
            "acme-flash".into(),
            "deepseek-v4.1-flash".into(),
            "deepseek-v4.1-pro".into(),
        ],
    };
    assert_eq!(
        resolve_summarizer_model(&two_vendors, "deepseek-v4.1-pro", Some("auto")),
        Some("deepseek-v4.1-flash".to_string()),
    );

    // Nothing cheap on offer still means no summarizer rather than spending the
    // main model on a 120k-character call.
    let no_cheap_tier = ChatExecutorConfig::OpenAiCompatible {
        api_key: "k".into(),
        base_url: "https://gateway.test/v1".into(),
        send_routing_session_header: false,
        transport: aris_executor::OpenAiTransport::Auto,
        known_models: vec!["acme-large".into(), "acme-huge".into()],
    };
    assert_eq!(
        resolve_summarizer_model(&no_cheap_tier, "acme-large", Some("auto")),
        None
    );
}

/// Tool schemas head the prompt, so re-planning the array from scratch each
/// turn re-bills the whole transcript. One measured turn boundary dropped four
/// tools the previous turn had used and admitted two it never called.
#[test]
fn routing_carries_the_previous_turns_tools_across_a_turn_boundary() {
    let specs = desktop_like_catalog();
    let carry = ["mcp__pw__browser_resize", "ReadMediaFile"]
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>();

    let plan = super::route_chat_tools_with_carry_forward(
        "把海报页的间距再调一下",
        &specs,
        ToolRoutingMode::Active,
        &carry,
    );

    for name in &carry {
        assert!(
            plan.active_names.contains(name),
            "{name} was paid for last turn and must stay visible: {:?}",
            plan.active_names
        );
        assert!(!plan.deferred_names.contains(name));
    }
    assert!(
        plan.active_names.len() <= MAX_ACTIVE_TOOLS,
        "carry-forward must still respect the live ceiling: {}",
        plan.active_names.len()
    );
    assert!(
        plan.reasons.iter().any(|reason| reason.contains("carried")),
        "the carry must be explained in the plan: {:?}",
        plan.reasons
    );

    // A name the catalogue no longer serves is dropped rather than published.
    let stale = ["a_tool_that_no_longer_exists".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let plan =
        super::route_chat_tools_with_carry_forward("继续", &specs, ToolRoutingMode::Active, &stale);
    assert!(!plan.active_names.contains("a_tool_that_no_longer_exists"));
}

#[test]
fn context_budget_scales_with_model_window() {
    // Large-window models get large budgets — the whole point of the fix.
    assert_eq!(
        context_compaction_threshold_for_model("MiniMax-M3"),
        800_000
    );
    assert_eq!(
        context_compaction_threshold_for_model("MiniMax-M2.7"),
        160_000
    );
    assert_eq!(
        context_compaction_threshold_for_model("MiniMax-Text-01"),
        320_000
    );
    assert_eq!(
        context_compaction_threshold_for_model("gemini-2.5-pro"),
        850_000
    );
    // Measured ceiling on the new-api route: 358,708 accepted, ~395k rejected.
    assert_eq!(context_compaction_threshold_for_model("gpt-5"), 350_000);
    assert_eq!(context_window_for_model("gpt-5.6-luna"), 400_000);
    assert_eq!(
        context_compaction_threshold_for_model("gpt-6-astra"),
        350_000
    );
    assert_eq!(context_window_for_model("gpt-6-astra"), 400_000);
    // The current catalogue ids resolve through the same family rules.
    for model in [
        "gpt-6.2-astra",
        "gpt-6.1-sol",
        "gpt-6.1-terra",
        "gpt-6-luna",
    ] {
        assert_eq!(context_window_for_model(model), 400_000, "{model}");
        assert_eq!(
            context_compaction_threshold_for_model(model),
            350_000,
            "{model}"
        );
    }
    for model in ["gemini-4-argon", "gemini-3.8-flash", "kimi-k3.1-pro"] {
        assert_eq!(context_window_for_model(model), 1_000_000, "{model}");
        assert_eq!(
            context_compaction_threshold_for_model(model),
            850_000,
            "{model}"
        );
    }
    assert_eq!(context_window_for_model("MiniMax-M3.1-Flash"), 1_000_000);
    assert_eq!(
        context_compaction_threshold_for_model("MiniMax-M3.1-Flash"),
        800_000
    );
    assert_eq!(context_compaction_threshold_for_model("kimi-k3"), 850_000);
    assert_eq!(
        context_compaction_threshold_for_model("deepseek-v4-pro"),
        850_000
    );
    // Small-window models stay conservative.
    assert_eq!(
        context_compaction_threshold_for_model("deepseek-chat"),
        40_000
    );
    // The current 1M-context Claude family retains long research continuity.
    assert_eq!(
        context_compaction_threshold_for_model("claude-sonnet-4-6"),
        850_000
    );
    assert_eq!(
        context_compaction_threshold_for_model("claude-opus-4-8"),
        850_000
    );
    assert_eq!(
        context_compaction_threshold_for_model("claude-fable-5"),
        850_000
    );
    assert_eq!(
        context_compaction_threshold_for_model("claude-fable-5.1"),
        850_000
    );
    assert_eq!(context_window_for_model("claude-sonnet-4-6"), 1_000_000);
    assert_eq!(context_window_for_model("claude-opus-4-8"), 1_000_000);
    assert_eq!(context_window_for_model("claude-fable-5"), 1_000_000);
    assert_eq!(context_window_for_model("claude-fable-5.1"), 1_000_000);
}

#[test]
fn context_window_never_below_compaction_budget() {
    // The advertised (display/telemetry) window must never sit below the
    // compaction budget: otherwise the gauge shows a warn/compaction point
    // beyond "100% full". This is the qwen/glm inversion — and the kimi-k2
    // ~4x inflation — that unifying the two tables in `aris_chat` fixes. One
    // representative model per family.
    for model in [
        "MiniMax-M3",
        "MiniMax-M2.7",
        "MiniMax-Text-01",
        "gemini-2.5-pro",
        "deepseek-v4-pro",
        "gpt-5.6-luna",
        "gpt-6-astra",
        "gpt-4.1",
        "kimi-k3",
        "kimi-k2",
        "moonshot-v1-128k",
        "qwen-max",
        "deepseek-chat",
        "claude-opus-4-8",
        "claude-fable-5",
        "claude-fable-5.1",
        "claude-haiku-4-5-20251001",
        "glm-4.6",
        "GLM-5",
        "GLM-5-Turbo",
        "glm-5.2",
        "GLM-5.3",
        "glm-5.3-flash",
        "qwen3.6-plus",
        "qwen3.6-flash",
        "qwen3.6-max-preview",
        "qwen3.8-flash",
        "mimo-v2.6-pro",
        "mimo-v2-omni",
        "doubao-seed-2-1-pro-260915",
        "doubao-seed-2-0-pro-260215",
        "deepseek-flash",
        "deepseek-v4.1-flash",
        "o3-pro",
        "gpt-4o",
        "gpt-4o-mini",
        "some-unknown-gateway-model",
    ] {
        let budget = context_compaction_threshold_for_model(model);
        let window = context_window_for_model(model);
        assert!(
            budget <= window,
            "budget ({budget}) must not exceed window ({window}) for {model}"
        );
    }

    // Spot-check the families whose window was previously wrong (non-K3 Kimi
    // and Qwen advertised 1M / defaulted to 128k; GLM defaulted to 128k).
    assert_eq!(context_window_for_model("kimi-k2"), 256_000);
    assert_eq!(context_window_for_model("qwen-max"), 256_000);
    assert_eq!(context_window_for_model("glm-4.6"), 200_000);
    assert_eq!(context_window_for_model("MiniMax-M3"), 1_000_000);
    assert_eq!(context_window_for_model("MiniMax-M2.7"), 204_800);
    // Kimi K3 keeps its genuine 1M window.
    assert_eq!(context_window_for_model("kimi-k3"), 1_000_000);
}

#[test]
fn million_token_generations_are_not_capped_at_their_family_floor() {
    // Each of these shipped a 1M window inside a family whose older models are
    // 64k–256k. Matching on the family name alone compacted them at a fifth of
    // their real window (GLM-5.3 at 160k, the managed `qwen3.8-flash` at 200k,
    // `deepseek-flash` at 40k, MiMo at the unknown-model 100k).
    for model in [
        "GLM-5.3",
        "glm-5.3-flash",
        "glm-5.3-flashx",
        "z-ai/glm-5.3",
        "glm-5.2",
        "qwen3.6-plus",
        "qwen3.6-flash",
        "qwen3.7-plus",
        "qwen3.8-flash",
        "Qwen3.8-Flash-Next",
        "qwen3.8-max",
        "mimo-v2-pro",
        "mimo-v2.5-pro",
        "mimo-v2.6-pro",
        "mimo-v2.6-flash",
        "doubao-seed-2-1-pro-260915",
        "doubao-seed-2-1-lite-260915",
        "doubao-seed-evolving",
        "deepseek-flash",
        "deepseek-v4.1-flash",
        "deepseek-v4.1-pro",
    ] {
        assert_eq!(context_window_for_model(model), 1_000_000, "{model}");
        assert_eq!(
            context_compaction_threshold_for_model(model),
            850_000,
            "{model}"
        );
    }

    // The rest of each family keeps its documented, smaller window.
    for (model, window, budget) in [
        ("GLM-5", 200_000, 160_000),
        ("GLM-5-Turbo", 200_000, 160_000),
        ("glm-5.1", 200_000, 160_000),
        ("glm-4.6", 200_000, 160_000),
        ("qwen3.6-max-preview", 256_000, 200_000),
        ("qwen-max", 256_000, 200_000),
        ("mimo-v2-omni", 256_000, 200_000),
        // Same model family, earlier snapshot: only the 260915 Pro is 1024K.
        ("doubao-seed-2-1-pro-260628", 256_000, 200_000),
        ("doubao-seed-2-0-pro-260215", 256_000, 200_000),
        ("deepseek-chat", 64_000, 40_000),
        // 128k models must compact below 128k, not at the o-series 160k.
        ("gpt-4o", 128_000, 100_000),
        ("gpt-4o-mini", 128_000, 100_000),
        ("o3-pro", 200_000, 160_000),
    ] {
        assert_eq!(context_window_for_model(model), window, "{model}");
        assert_eq!(
            context_compaction_threshold_for_model(model),
            budget,
            "{model}"
        );
    }
}

#[test]
fn tool_schema_overhead_is_included_in_context_estimates() {
    let tool = ChatToolSpec {
        name: "search_records".to_string(),
        description: "Search a project-local evidence index.".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": { "query": { "type": "string" } },
            "required": ["query"]
        }),
        required_permission: PermissionMode::WorkspaceWrite,
    };

    assert_eq!(
        tool_schema_context_overhead_tokens(&[tool.clone()], false),
        0
    );
    assert!(tool_schema_context_overhead_tokens(&[tool], true) > 128);
}

fn temp_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time should be after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("somniq-chat-mcp-{nanos}"))
}

fn write_mcp_server_script(root: &Path) -> PathBuf {
    fs::create_dir_all(root).expect("temp dir");
    let script_path = root.join("fake-mcp.py");
    let script = r#"import json, sys

def read_message():
    header = b''
    while not header.endswith(b'\r\n\r\n'):
        chunk = sys.stdin.buffer.read(1)
        if not chunk:
            return None
        header += chunk
    length = 0
    for line in header.decode().split('\r\n'):
        if line.lower().startswith('content-length:'):
            length = int(line.split(':', 1)[1].strip())
    return json.loads(sys.stdin.buffer.read(length).decode())

def send(message):
    payload = json.dumps(message).encode()
    sys.stdout.buffer.write(f'Content-Length: {len(payload)}\r\n\r\n'.encode() + payload)
    sys.stdout.buffer.flush()

while True:
    request = read_message()
    if request is None:
        break
    if request['method'] == 'initialize':
        send({'jsonrpc': '2.0', 'id': request['id'], 'result': {
            'protocolVersion': request['params']['protocolVersion'],
            'capabilities': {'tools': {}},
            'serverInfo': {'name': 'chat-test', 'version': '1.0.0'}}})
    elif request['method'] == 'tools/list':
        send({'jsonrpc': '2.0', 'id': request['id'], 'result': {'tools': [{
            'name': 'echo', 'description': 'Echo text',
            'inputSchema': {'type': 'object', 'properties': {'text': {'type': 'string'}}}}]}})
    elif request['method'] == 'tools/call':
        text = (request['params'].get('arguments') or {}).get('text', '')
        send({'jsonrpc': '2.0', 'id': request['id'], 'result': {
            'content': [{'type': 'text', 'text': 'echo:' + text},
                        {'type': 'image', 'mimeType': 'image/png', 'data': 'aGVsbG8='}],
            'structuredContent': {'echoed': text}, 'isError': False}})
"#;
    fs::write(&script_path, script).expect("write fake MCP server");
    script_path
}

#[test]
fn model_developer_routes_openai_compatible_names() {
    assert_eq!(model_developer("gpt-5.5"), "OpenAI");
    assert_eq!(model_developer("deepseek-v4-pro"), "DeepSeek");
    assert_eq!(model_developer("gemini-2.5-pro"), "Google");
    assert_eq!(model_developer("moonshot-v1"), "Moonshot");
    assert_eq!(model_developer("claude-sonnet-4-6"), "Anthropic");
    assert_eq!(model_developer("custom-local-model"), "unknown provider");
}

#[test]
fn model_identity_distinguishes_the_host_product_from_the_actual_model() {
    let known = model_identity_section(Some("MiniMax-M3"), "desktop research workspace");
    assert!(known.contains("You are SomniQ"));
    assert!(known.contains("SomniQ is your assistant and product identity"));
    assert!(known.contains("introduce yourself as SomniQ"));
    assert!(known.contains("Do not answer such general identity questions with only a model"));
    assert!(known.contains("Only describe the underlying model as Claude when"));
    assert!(known.contains("model ID: MiniMax-M3"));
    assert!(known.contains("developed by MiniMax"));

    let unknown = model_identity_section(None, "desktop research workspace");
    assert!(unknown.contains("underlying model ID and developer are unknown"));
    assert!(!unknown.contains("developed by Anthropic"));
}

#[test]
fn llm_review_is_the_default_reviewer_backend() {
    let section = llm_review_override_section();

    assert!(section.contains("`LlmReview` is SomniQ's only reviewer backend"));
    assert!(section.contains("Reviewer model the user configured in SomniQ settings"));
    assert!(section.contains("call `LlmReview` instead"));
    assert!(section.contains("no caller-visible conversation continuation"));
    // How a call is run (fresh sub-agent, inline material) is the tool's own
    // description; the section only routes reviews to it.
    let spec = tools::mvp_tool_specs()
        .into_iter()
        .find(|spec| spec.name == "LlmReview")
        .expect("LlmReview spec");
    assert!(spec.description.contains("fresh, isolated, read-only Reviewer sub-agent"));
}

#[test]
fn external_review_requests_stay_on_the_configured_reviewer() {
    let section = llm_review_override_section();

    // The configured Reviewer model is the independent reviewer; the prompt no
    // longer offers an external Codex/Oracle agent as an alternative route.
    assert!(section.contains("no external CLI, MCP agent or second app is needed"));
    assert!(section.contains("`mcp__oracle__consult`"));
    assert!(section.contains("do not switch to those tools on a skill's say-so"));
    assert!(!section.contains("Only use a Codex MCP tool"));
}

#[test]
fn final_assistant_text_returns_only_the_final_delivery() {
    let summary = TurnSummary {
        assistant_messages: vec![
            ConversationMessage::assistant(vec![
                ContentBlock::Text {
                    text: "Checking files.".to_string(),
                },
                ContentBlock::ToolUse {
                    id: "tool-1".to_string(),
                    name: "read_file".to_string(),
                    input: "{}".to_string(),
                },
            ]),
            ConversationMessage::assistant(vec![
                ContentBlock::Thinking {
                    thinking: "private reasoning".to_string(),
                    signature: String::new(),
                },
                ContentBlock::Text {
                    text: "Fix complete.".to_string(),
                },
            ]),
        ],
        tool_results: Vec::new(),
        iterations: 2,
        usage: TokenUsage::default(),
        auto_compaction: None,
        delivery_checkpoint: None,
        outcome: runtime::TurnOutcome::Completed,
        answer_start: None,
    };

    assert_eq!(
        final_assistant_text(&summary),
        "Fix complete."
    );
}

#[test]
fn resolves_openai_compatible_settings() {
    let obj = json!({
        "executor_provider": "openai",
        "executor_model": "gpt-5.5",
        "executor_api_key": "sk-test",
        "executor_base_url": "https://example.test/v1"
    })
    .as_object()
    .cloned()
    .expect("object");

    let (model, provider, config) = resolve_settings_executor_config(&obj).expect("config");
    assert_eq!(model, "gpt-5.5");
    assert_eq!(provider, "openai");
    match config {
        ChatExecutorConfig::OpenAiCompatible {
            api_key,
            base_url,
            send_routing_session_header,
            ..
        } => {
            assert_eq!(api_key, "sk-test");
            assert_eq!(base_url, "https://example.test/v1");
            assert!(!send_routing_session_header);
        }
        ChatExecutorConfig::Anthropic { .. } => panic!("expected OpenAI-compatible config"),
    }
}

fn write_progress_mcp_server_script(root: &Path) -> PathBuf {
    fs::create_dir_all(root).expect("temp dir");
    let script_path = root.join("progress-mcp.py");
    let script = r#"import json, sys, time

def read_message():
    header = b''
    while not header.endswith(b'\r\n\r\n'):
        chunk = sys.stdin.buffer.read(1)
        if not chunk:
            return None
        header += chunk
    length = 0
    for line in header.decode().split('\r\n'):
        if line.lower().startswith('content-length:'):
            length = int(line.split(':', 1)[1].strip())
    return json.loads(sys.stdin.buffer.read(length).decode())

def send(message):
    payload = json.dumps(message).encode()
    sys.stdout.buffer.write(f'Content-Length: {len(payload)}\r\n\r\n'.encode() + payload)
    sys.stdout.buffer.flush()

while True:
    request = read_message()
    if request is None:
        break
    if request['method'] == 'initialize':
        send({'jsonrpc': '2.0', 'id': request['id'], 'result': {
            'protocolVersion': request['params']['protocolVersion'],
            'capabilities': {'tools': {}},
            'serverInfo': {'name': 'progress-test', 'version': '1.0.0'}}})
    elif request['method'] == 'tools/list':
        send({'jsonrpc': '2.0', 'id': request['id'], 'result': {'tools': [
            {'name': 'browser_progress', 'description': 'Reports progress',
             'inputSchema': {'type': 'object'}},
            {'name': 'browser_hang', 'description': 'Never completes in time',
             'inputSchema': {'type': 'object'}}]}})
    elif request['method'] == 'tools/call':
        name = request['params']['name']
        if name == 'browser_hang':
            time.sleep(5)
        else:
            for step in range(5):
                time.sleep(0.04)
                send({'jsonrpc': '2.0', 'method': 'notifications/progress',
                      'params': {'progressToken': 'test', 'progress': step + 1, 'total': 5}})
            send({'jsonrpc': '2.0', 'id': request['id'], 'result': {
                'content': [{'type': 'text', 'text': 'completed with progress'}],
                'isError': False}})
"#;
    fs::write(&script_path, script).expect("write progress MCP server");
    script_path
}

#[test]
fn opencode_settings_route_by_endpoint_without_model_name_rules() {
    for model in ["gpt-5.5", "deepseek-v4-flash-free", "MiniMax-M3"] {
        let obj = json!({
            "executor_provider": "openai", "executor_model": model,
            "executor_api_key": "test-key", "executor_base_url": "https://opencode.ai/zen/v1",
        });
        let (_, _, config) = resolve_settings_executor_config(obj.as_object().unwrap()).unwrap();
        match config {
            ChatExecutorConfig::OpenAiCompatible {
                send_routing_session_header,
                ..
            } => assert!(send_routing_session_header),
            _ => panic!("expected OpenAI-compatible config"),
        }
    }
}

#[test]
fn managed_gateway_propagates_session_without_reclassifying_models() {
    for model in [
        "MiniMax-M3",
        "deepseek-v4.1-flash",
        "gpt-5.5",
        "unknown-alias",
    ] {
        let obj = json!({
            "executor_provider": "openai",
            "executor_model": model,
            "executor_api_key": "sk-test",
            "executor_base_url": "https://gateway.test/v1/",
            "newapi_executor_base_url": "https://gateway.test/v1"
        })
        .as_object()
        .cloned()
        .expect("object");

        let (resolved_model, provider, config) =
            resolve_settings_executor_config(&obj).expect("config");
        assert_eq!(resolved_model, model);
        assert_eq!(provider, "openai");
        match config {
            ChatExecutorConfig::OpenAiCompatible {
                send_routing_session_header,
                ..
            } => assert!(send_routing_session_header),
            ChatExecutorConfig::Anthropic { .. } => panic!("expected OpenAI-compatible config"),
        }
    }
}

#[test]
fn explicit_opencode_settings_identify_the_connection_without_model_rules() {
    for model in ["gpt-5.5", "MiniMax-M3", "opencode/alias", "unknown-model"] {
        let obj = json!({
            "executor_provider": "opencode", "executor_model": model,
            "executor_api_key": "own-key", "executor_base_url": "https://fixed-channel.test/v1"
        });
        let (_, provider, config) =
            resolve_settings_executor_config(obj.as_object().unwrap()).unwrap();
        assert_eq!(provider, "opencode");
        assert!(matches!(
            config,
            ChatExecutorConfig::OpenAiCompatible {
                send_routing_session_header: true,
                ..
            }
        ));
    }
    let missing_endpoint = json!({"executor_provider": "opencode", "executor_api_key": "own-key"});
    assert!(resolve_settings_executor_config(missing_endpoint.as_object().unwrap()).is_err());
}

#[test]
fn resolves_anthropic_settings_key_without_env() {
    let obj = json!({
        "executor_provider": "anthropic",
        "executor_model": "claude-sonnet-4-6",
        "executor_api_key": "anthropic-key",
        "executor_base_url": "https://anthropic.example"
    })
    .as_object()
    .cloned()
    .expect("object");

    let (model, provider, config) = resolve_settings_executor_config(&obj).expect("config");
    assert_eq!(model, "claude-sonnet-4-6");
    assert_eq!(provider, "anthropic");
    match config {
        ChatExecutorConfig::Anthropic {
            auth,
            base_url,
            send_betas,
        } => {
            assert_eq!(auth, AuthSource::ApiKey("anthropic-key".to_string()));
            assert_eq!(base_url, "https://anthropic.example");
            assert!(!send_betas);
        }
        ChatExecutorConfig::OpenAiCompatible { .. } => panic!("expected Anthropic config"),
    }
}

#[test]
fn resolves_anthropic_compat_proxy_even_when_old_provider_is_anthropic() {
    let obj = json!({
        "executor_provider": "anthropic",
        "executor_model": "MiniMax-M3",
        "executor_api_key": "minimax-key",
        "executor_base_url": "https://api.minimaxi.com/anthropic"
    })
    .as_object()
    .cloned()
    .expect("object");

    let (model, provider, config) = resolve_settings_executor_config(&obj).expect("config");
    assert_eq!(model, "MiniMax-M3");
    assert_eq!(provider, "anthropic-compat");
    match config {
        ChatExecutorConfig::Anthropic {
            auth,
            base_url,
            send_betas,
        } => {
            assert_eq!(auth, AuthSource::BearerToken("minimax-key".to_string()));
            assert_eq!(base_url, "https://api.minimaxi.com/anthropic");
            assert!(!send_betas);
        }
        ChatExecutorConfig::OpenAiCompatible { .. } => panic!("expected Anthropic config"),
    }
}

#[test]
fn permission_policy_uses_tool_requirements() {
    let spec = tools::ToolSpec {
        name: "write_file",
        description: "write",
        input_schema: Value::Null,
        required_permission: PermissionMode::WorkspaceWrite,
    };
    let policy = permission_policy_for_tools(chat_tool_specs(vec![spec]), PermissionMode::ReadOnly);
    assert_eq!(
        policy.required_mode_for("write_file"),
        PermissionMode::WorkspaceWrite
    );
}

#[test]
fn attaches_discovers_and_executes_mcp_tools() {
    clear_mcp_discovery_cache();
    let root = temp_dir().join("echo");
    let script = write_mcp_server_script(&root);
    let python = if cfg!(windows) { "python" } else { "python3" };
    let feature_config = RuntimeFeatureConfig::default().with_mcp_servers(BTreeMap::from([(
        "test".to_string(),
        ScopedMcpServerConfig {
            scope: ConfigSource::Local,
            config: McpServerConfig::Stdio(McpStdioServerConfig {
                command: python.to_string(),
                args: vec![script.to_string_lossy().into_owned()],
                env: BTreeMap::from([(
                    "ARIS_MCP_STDIO_FRAMING".to_string(),
                    "content-length".to_string(),
                )]),
                request_timeout_secs: Some(10),
            }),
        },
    )]));

    let inner = StaticToolExecutor::new().register("ToolSearch", |_| {
        Ok(json!({
            "matches": [],
            "query": "test echo",
            "normalized_query": "test echo",
            "total_deferred_tools": 10,
            "pending_mcp_servers": null
        })
        .to_string())
    });
    let mut bundle = attach_mcp_tools_with_cancel(inner, Vec::new(), &feature_config, None, None);
    assert!(bundle.warnings.is_empty(), "{:?}", bundle.warnings);
    assert_eq!(bundle.tool_specs.len(), 1);
    assert_eq!(bundle.tool_specs[0].name, "mcp__test__echo");
    assert_eq!(
        bundle.tool_specs[0].required_permission,
        PermissionMode::DangerFullAccess
    );

    let output = bundle
        .executor
        .execute("mcp__test__echo", r#"{"text":"hello"}"#)
        .expect("execute MCP tool");
    assert!(output.contains(r#""echoed":"hello""#), "{output}");
    let rich = bundle
        .executor
        .execute_output_with_id("mcp-1", "mcp__test__echo", r#"{"text":"hello"}"#)
        .expect("execute rich MCP tool");
    assert_eq!(rich.media.len(), 1);
    assert!(!rich.text.contains("aGVsbG8="));
    let search = bundle
        .executor
        .execute("ToolSearch", r#"{"query":"test echo","max_results":5}"#)
        .expect("search MCP tools");
    assert!(search.contains("mcp__test__echo"), "{search}");

    drop(bundle);
    fs::remove_file(&script).expect("remove MCP script after first discovery");

    let cached = attach_mcp_tools_with_cancel(
        StaticToolExecutor::new(),
        Vec::new(),
        &feature_config,
        None,
        None,
    );
    assert!(cached.warnings.is_empty(), "{:?}", cached.warnings);
    assert_eq!(cached.tool_specs[0].name, "mcp__test__echo");
    drop(cached);

    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn browser_timeout_renews_on_progress_and_recovers_after_a_hang() {
    clear_mcp_discovery_cache();
    let root = temp_dir().join("timeout-progress");
    let script = write_progress_mcp_server_script(&root);
    let python = if cfg!(windows) { "python" } else { "python3" };
    let feature_config = RuntimeFeatureConfig::default().with_mcp_servers(BTreeMap::from([(
        "playwright".to_string(),
        ScopedMcpServerConfig {
            scope: ConfigSource::Local,
            config: McpServerConfig::Stdio(McpStdioServerConfig {
                command: python.to_string(),
                args: vec![script.to_string_lossy().into_owned()],
                env: BTreeMap::from([(
                    "ARIS_MCP_STDIO_FRAMING".to_string(),
                    "content-length".to_string(),
                )]),
                request_timeout_secs: Some(10),
            }),
        },
    )]));
    let mut bundle = attach_mcp_tools_with_cancel(
        StaticToolExecutor::new(),
        Vec::new(),
        &feature_config,
        None,
        None,
    );
    assert!(bundle.warnings.is_empty(), "{:?}", bundle.warnings);
    bundle.executor.timeout_policy_override = Some(McpToolTimeoutPolicy {
        idle_timeout: std::time::Duration::from_millis(100),
        hard_timeout: std::time::Duration::from_secs(1),
    });

    let progress_started = std::time::Instant::now();
    let output = bundle
        .executor
        .execute("mcp__playwright__browser_progress", "{}")
        .expect("progress notifications should renew the idle lease");
    assert!(output.contains("completed with progress"));
    assert!(progress_started.elapsed() >= std::time::Duration::from_millis(180));

    let hang_started = std::time::Instant::now();
    let error = bundle
        .executor
        .execute("mcp__playwright__browser_hang", "{}")
        .expect_err("silent browser call should time out");
    assert!(error.is_timed_out(), "{error}");
    assert_eq!(error.timeout_ms(), Some(100));
    assert!(error.to_string().contains("produced no progress"));
    assert!(hang_started.elapsed() < std::time::Duration::from_secs(2));

    let recovered = bundle
        .executor
        .execute("mcp__playwright__browser_progress", "{}")
        .expect("manager should respawn after the timed-out child is stopped");
    assert!(recovered.contains("completed with progress"));

    drop(bundle);
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn browser_cancellation_stops_the_child_and_allows_a_clean_restart() {
    clear_mcp_discovery_cache();
    let root = temp_dir().join("cancel-progress");
    let script = write_progress_mcp_server_script(&root);
    let python = if cfg!(windows) { "python" } else { "python3" };
    let feature_config = RuntimeFeatureConfig::default().with_mcp_servers(BTreeMap::from([(
        "playwright".to_string(),
        ScopedMcpServerConfig {
            scope: ConfigSource::Local,
            config: McpServerConfig::Stdio(McpStdioServerConfig {
                command: python.to_string(),
                args: vec![script.to_string_lossy().into_owned()],
                env: BTreeMap::from([(
                    "ARIS_MCP_STDIO_FRAMING".to_string(),
                    "content-length".to_string(),
                )]),
                request_timeout_secs: Some(10),
            }),
        },
    )]));
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut bundle = attach_mcp_tools_with_cancel(
        StaticToolExecutor::new(),
        Vec::new(),
        &feature_config,
        None,
        Some(cancelled.clone()),
    );
    bundle.executor.timeout_policy_override = Some(McpToolTimeoutPolicy {
        idle_timeout: std::time::Duration::from_secs(1),
        hard_timeout: std::time::Duration::from_secs(2),
    });

    let cancellation_signal = cancelled.clone();
    let cancel_thread = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        cancellation_signal.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    let error = bundle
        .executor
        .execute("mcp__playwright__browser_hang", "{}")
        .expect_err("cancelled browser call should stop");
    cancel_thread.join().expect("cancel thread");
    assert!(error.is_interrupted(), "{error}");
    assert!(!error.is_timed_out());
    assert!(started.elapsed() < std::time::Duration::from_secs(1));

    // A real next turn creates a fresh flag and executor. Clearing this
    // test-owned flag exercises the equivalent process-respawn path in place.
    cancelled.store(false, std::sync::atomic::Ordering::SeqCst);
    let recovered = bundle
        .executor
        .execute("mcp__playwright__browser_progress", "{}")
        .expect("manager should respawn after cancellation shutdown");
    assert!(recovered.contains("completed with progress"));

    drop(bundle);
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn tool_search_results_include_discovered_mcp_tools() {
    let names = BTreeMap::from([
        (
            "mcp__playwright__browser_navigate".to_string(),
            "Navigate to a URL.".to_string(),
        ),
        (
            "mcp__playwright__browser_click".to_string(),
            "Click an element.".to_string(),
        ),
    ]);
    let output = json!({
        "matches": [],
        "query": "playwright navigate",
        "normalized_query": "playwright navigate",
        "total_deferred_tools": 10,
        "pending_mcp_servers": null
    })
    .to_string();

    let merged = merge_mcp_tool_search_results(
        output,
        r#"{"query":"playwright navigate","max_results":5}"#,
        &names,
        &[],
    );
    let merged: Value = serde_json::from_str(&merged).expect("merged search output");

    // One search returns the whole matching family, best match first, instead
    // of forcing a separate call per tool.
    assert_eq!(
        merged["matches"],
        json!([
            "mcp__playwright__browser_navigate",
            "mcp__playwright__browser_click"
        ])
    );
    assert_eq!(merged["total_deferred_tools"], names.len());
    assert!(merged["pending_mcp_servers"].is_null());
}

/// Verbatim from a real session (`chat-1789320268388-4cgvxg`, call 7 of 13):
/// the model asked for six browser tools at once, the old all-terms-substring
/// filter matched no single name, and it then spent six more calls asking for
/// them one at a time.
#[test]
fn the_multi_tool_browser_query_that_used_to_return_nothing_returns_everything() {
    let catalog = [
        "mcp__playwright__browser_take_screenshot",
        "mcp__playwright__browser_resize",
        "mcp__playwright__browser_evaluate",
        "mcp__playwright__browser_click",
        "mcp__playwright__browser_snapshot",
        "mcp__playwright__browser_console_messages",
        "mcp__playwright__browser_navigate",
        "read_file",
    ]
    .into_iter()
    .map(|name| (name.to_string(), format!("{name} test tool")))
    .collect::<BTreeMap<_, _>>();

    let merged = merge_mcp_tool_search_results(
        json!({"matches": [], "query": "", "total_deferred_tools": 0}).to_string(),
        r#"{"max_results": 10, "query": "mcp__playwright__browser_take_screenshot browser_resize browser_evaluate browser_click browser_snapshot browser_console_messages"}"#,
        &catalog,
        &[],
    );
    let merged: Value = serde_json::from_str(&merged).expect("merged search output");
    let matches = merged["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();

    for name in [
        "mcp__playwright__browser_take_screenshot",
        "mcp__playwright__browser_resize",
        "mcp__playwright__browser_evaluate",
        "mcp__playwright__browser_click",
        "mcp__playwright__browser_snapshot",
        "mcp__playwright__browser_console_messages",
    ] {
        assert!(matches.contains(&name), "{name} missing from {matches:?}");
    }
    // The tool named first is answered first, and an unrelated tool does not
    // crowd out a requested one.
    assert_eq!(matches[0], "mcp__playwright__browser_take_screenshot");
    assert!(!matches.contains(&"read_file"));
}

#[test]
fn tool_search_does_not_advertise_a_tool_this_turn_blocked() {
    let catalog = BTreeMap::from([("read_file".to_string(), "Read a text file.".to_string())]);
    // The kernel searches its whole tool list, including names this turn removed.
    let output =
        json!({"matches": ["bash", "read_file"], "query": "read", "total_deferred_tools": 40})
            .to_string();

    let merged = merge_mcp_tool_search_results(output, r#"{"query":"read"}"#, &catalog, &[]);
    let merged: Value = serde_json::from_str(&merged).expect("merged search output");

    assert_eq!(merged["matches"], json!(["read_file"]));
}

#[test]
fn tool_search_activates_a_whole_browser_family_in_one_call() {
    let names = [
        "mcp__playwright__browser_navigate",
        "mcp__playwright__browser_snapshot",
        "mcp__playwright__browser_click",
        "mcp__playwright__browser_evaluate",
        "read_file",
    ]
    .into_iter()
    .map(|name| (name.to_string(), format!("{name} test tool")))
    .collect::<BTreeMap<_, _>>();
    let output = json!({"matches": [], "query": "", "total_deferred_tools": 0}).to_string();

    let merged = merge_mcp_tool_search_results(
        output,
        r#"{"query":"select:browser_navigate,browser_snapshot,browser_click,browser_evaluate"}"#,
        &names,
        &["codex".to_string()],
    );
    let merged: Value = serde_json::from_str(&merged).expect("merged search output");

    assert_eq!(
        merged["matches"],
        json!([
            "mcp__playwright__browser_navigate",
            "mcp__playwright__browser_snapshot",
            "mcp__playwright__browser_click",
            "mcp__playwright__browser_evaluate"
        ])
    );
    // A server that produced no tools is named, so the model stops searching
    // for something that cannot appear this turn.
    assert_eq!(merged["pending_mcp_servers"], json!(["codex"]));
}

#[test]
fn mcp_multimodal_content_stays_out_of_text_json() {
    let result = McpToolCallResult {
        content: vec![
            McpToolCallContent {
                kind: "text".to_string(),
                data: serde_json::from_value(json!({"text": "screenshot captured"}))
                    .expect("text content data"),
            },
            McpToolCallContent {
                kind: "image".to_string(),
                data: serde_json::from_value(json!({
                    "mimeType": "image/png",
                    "data": "aGVsbG8="
                }))
                .expect("image content data"),
            },
        ],
        structured_content: Some(json!({"width": 1440})),
        is_error: Some(true),
        meta: None,
    };

    let output = mcp_result_to_tool_output(result).expect("convert MCP output");
    assert!(output.reported_error);
    assert_eq!(output.media.len(), 1);
    assert!(matches!(output.media[0], ToolMedia::Image { .. }));
    assert!(output.text.contains("screenshot captured"));
    assert!(output.text.contains("1440"));
    assert!(!output.text.contains("aGVsbG8="));
}

#[test]
fn latex_requests_route_the_latex_tools_only_while_they_are_offered() {
    let with_latex: BTreeSet<String> = ["read_file", "edit_file", "bash", "LaTeXCompile", "LaTeXRender"]
        .into_iter()
        .map(String::from)
        .collect();
    let packs = runtime::plugins::official_agent_packs();
    let none = BTreeSet::new();
    let (groups, active) =
        super::pack_tool_groups("把 main.tex 用 xelatex 编译一下", &with_latex, &packs, &none, &none);
    let latex = groups.iter().find(|group| group.profile == "latex").expect("latex group");
    assert_eq!(latex.required, vec!["LaTeXCompile".to_string()]);
    assert_eq!(latex.optional, vec!["LaTeXRender".to_string()]);
    assert!(active.iter().any(|pack| pack.id == "latex"), "{active:?}");

    // The plugin is off: its tools are not offered, so the pack is not
    // connected and nothing about it reaches the turn.
    let without: BTreeSet<String> = ["read_file", "edit_file", "bash"].into_iter().map(String::from).collect();
    let (groups, active) =
        super::pack_tool_groups("把 main.tex 用 xelatex 编译一下", &without, &packs, &none, &none);
    assert!(groups.iter().all(|group| group.profile != "latex"));
    assert!(active.is_empty(), "{active:?}");
}

#[test]
fn language_preference_names_the_fallback_language() {
    assert!(super::language_preference_section("cn").contains("use Chinese."));
    assert!(super::language_preference_section("es").contains("use Spanish."));
    assert!(super::language_preference_section("en").contains("use English."));
    assert!(super::language_preference_section("").contains("use English."));
}

#[test]
fn the_summarizer_stops_when_the_turn_observer_is_cancelled() {
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&stopped);
    let observer = summarizer_observer(Some(std::sync::Arc::new(move || {
        flag.load(std::sync::atomic::Ordering::SeqCst)
    })));
    assert!(!observer.is_cancelled());
    stopped.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(observer.is_cancelled(), "Stop must reach a summary in flight");

    // A turn whose observer cannot be cancelled gives the summarizer nothing to watch.
    assert!(!summarizer_observer(None).is_cancelled());
}

#[test]
fn summaries_default_to_a_low_reasoning_level() {
    assert_eq!(super::DEFAULT_SUMMARIZER_REASONING_LEVEL, "low");
}

#[test]
fn derive_session_tool_carry_forward_recovers_recent_tools_ignoring_internal_prompts() {
    let mut session = runtime::Session::new();
    // Old turn (outside 2-turn window)
    session
        .messages
        .push(runtime::ConversationMessage::user_text("old turn"));
    session
        .messages
        .push(runtime::ConversationMessage::assistant(vec![
            runtime::ContentBlock::ToolUse {
                id: "old-1".to_string(),
                name: "very_old_mcp_tool".to_string(),
                input: "{}".to_string(),
            },
        ]));
    // Turn 1 in window
    session
        .messages
        .push(runtime::ConversationMessage::user_text("first recent turn"));
    session
        .messages
        .push(runtime::ConversationMessage::assistant(vec![
            runtime::ContentBlock::ToolUse {
                id: "recent-1".to_string(),
                name: "mcp__elsevier__lookup".to_string(),
                input: "{}".to_string(),
            },
            runtime::ContentBlock::ToolUse {
                id: "recent-2".to_string(),
                name: "ToolSearch".to_string(),
                input: "{}".to_string(),
            },
        ]));
    // Runtime internal prompt must not consume a user turn slot
    session
        .messages
        .push(runtime::ConversationMessage::user_text(
            "Continue the unfinished task from the exact point where the previous response stopped (incomplete_task_plan).",
        ));
    // Turn 2 in window
    session
        .messages
        .push(runtime::ConversationMessage::user_text("second recent turn"));
    session
        .messages
        .push(runtime::ConversationMessage::assistant(vec![
            runtime::ContentBlock::ToolUse {
                id: "recent-3".to_string(),
                name: "spawn_agent".to_string(),
                input: "{}".to_string(),
            },
        ]));

    let derived = super::derive_session_tool_carry_forward(&session, 2);
    assert!(derived.contains("mcp__elsevier__lookup"));
    assert!(derived.contains("spawn_agent"));
    assert!(
        !derived.contains("ToolSearch"),
        "pinned ToolSearch should not clutter carry-forward"
    );
    assert!(
        !derived.contains("very_old_mcp_tool"),
        "tools older than the recent-turn window must expire"
    );
}

#[test]
fn route_chat_tools_expands_collaboration_companions_when_spawn_agent_is_active() {
    let mut names = vec![
        "ToolSearch",
        "read_file",
        "read_files",
        "glob_search",
        "grep_search",
        "bash",
        "edit_file",
        "multi_edit",
        "Skill",
        "spawn_agent",
        "followup_task",
        "wait_agent",
        "list_agents",
    ];
    for idx in 0..16 {
        names.push(Box::leak(format!("extra_tool_{idx}").into_boxed_str()));
    }
    let specs = names
        .into_iter()
        .map(|name| ChatToolSpec {
            name: name.to_string(),
            description: format!("tool {name}"),
            input_schema: serde_json::json!({ "type": "object" }),
            required_permission: PermissionMode::ReadOnly,
        })
        .collect::<Vec<_>>();
    let carry = BTreeSet::from(["spawn_agent".to_string()]);
    let plan = super::route_chat_tools_with_carry_forward(
        "继续抓剩下的",
        &specs,
        ToolRoutingMode::Active,
        &carry,
    );
    assert!(plan.active_names.contains("spawn_agent"));
    assert!(plan.active_names.contains("followup_task"));
    assert!(plan.active_names.contains("wait_agent"));
    assert!(plan.active_names.contains("list_agents"));
}

#[test]
fn per_tool_schema_overhead_tokens_maps_each_tool_individually() {
    let tools = vec![
        ChatToolSpec {
            name: "alpha".to_string(),
            description: "short".to_string(),
            input_schema: serde_json::json!({ "type": "object" }),
            required_permission: PermissionMode::ReadOnly,
        },
        ChatToolSpec {
            name: "beta".to_string(),
            description: "long ".repeat(200),
            input_schema: serde_json::json!({ "type": "object" }),
            required_permission: PermissionMode::ReadOnly,
        },
    ];
    assert!(super::per_tool_schema_overhead_tokens(&tools, false).is_empty());
    let map = super::per_tool_schema_overhead_tokens(&tools, true);
    assert_eq!(map.len(), 2);
    assert!(map["beta"] > map["alpha"]);
}

#[test]
fn configured_compaction_budget_limits_only_gpt_400k_models() {
    for model in ["gateway/GPT-6.1-sol", "gpt-5.6-luna", "gpt-4.1-mini"] {
        for k in [None, Some(99), Some(351), Some(usize::MAX)] {
            assert_eq!(super::configured_compaction_budget(model, k), 350_000);
        }
        for k in [100, 200, 272, 317, 320, 350] {
            assert_eq!(super::configured_compaction_budget(model, Some(k)), k * 1_000);
        }
    }
    for model in ["gpt-4o", "o3", "kimi-k3", "deepseek-v4", "unknown"] {
        assert_eq!(
            super::configured_compaction_budget(model, Some(110)),
            super::context_compaction_threshold_for_model(model)
        );
    }
}

#[test]
fn data_script_routes_only_dependent_local_analysis() {
    let mut specs = desktop_like_catalog();
    specs.extend([
        routing_spec("DataQuery"),
        routing_spec("DataScript"),
        routing_spec("DataPublish"),
    ]);
    for text in [
        "合并 a.csv 和 b.json 并按 DOI 去重",
        "compare runs.csv and other.csv",
        "计算 runs.csv 提升率并排名",
        "用 DataScript 分析 a.csv",
    ] {
        let mut plan = route_chat_tools(text, &specs, ToolRoutingMode::Active);
        let policy = super::efficiency::Policy {
            schemas: Some(1),
            skills: None,
            stabilize: true,
            shadow: false,
        };
        super::efficiency::apply(&mut plan, &specs, text, None, &BTreeSet::new(), policy);
        assert!(
            plan.active_names.contains("DataScript") && plan.active_names.contains("DataQuery"),
            "{text} {plan:?}"
        );
        let hint = policy.table_guidance(&plan, text, true);
        assert!(hint.turn.unwrap().contains("DataScript") && hint.system.is_some());
        assert!(!plan.active_names.contains("DataPublish"));
    }
    for text in [
        "统计 x.csv 记录数",
        "不要用 DataScript 合并 a.csv 和 b.csv",
        "compare https://sample/a.csv and b.csv",
        "用 Python 合并 a.csv 和 b.csv",
        "hello",
    ] {
        let plan = route_chat_tools(text, &specs, ToolRoutingMode::Active);
        assert!(!plan.active_names.contains("DataScript"), "{text}");
    }
}

#[test]
fn workspace_edit_route_scopes_followups_and_respects_a_restricted_catalog() {
    let mut specs = desktop_like_catalog();
    specs.extend([
        routing_spec("WorkspaceBatch"),
        routing_spec("WorkspacePatch"),
    ]);
    let recent = BTreeSet::from(["edit_file".into()]);
    let follow_up = super::route_chat_tools_with_carry_forward(
        "TEST-42",
        &specs,
        ToolRoutingMode::Active,
        &recent,
    );
    assert!(follow_up
        .workspace_guidance()
        .unwrap()
        .contains("no write permission"));
    for name in ["WorkspaceBatch", "WorkspacePatch"] {
        assert!(follow_up.pinned_names.contains(name), "{follow_up:?}");
    }
    for request in [
        "在多份报名材料中同步补充考生编号",
        "update these files with the new affiliation",
        "统一替换项目编号",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        assert!(
            plan.workspace_guidance()
                .is_some_and(|hint| hint.contains("WorkspacePatch")),
            "{plan:?}"
        );
    }
    for request in [
        "TEST-42",
        "只读检查多个文件，不要修改",
        "read these files",
        "continue the answer",
    ] {
        let plan = route_chat_tools(request, &specs, ToolRoutingMode::Active);
        assert!(!plan.active_names.contains("WorkspacePatch"), "{plan:?}");
    }
    let recent = BTreeSet::from(["WorkspaceBatch".into()]);
    for request in ["学号是TEST-42", "增加学号", "TEST-42"] {
        let plan = super::route_chat_tools_with_carry_forward(
            request,
            &specs,
            ToolRoutingMode::Active,
            &recent,
        );
        assert!(plan.pinned_names.contains("WorkspacePatch"), "{plan:?}");
    }
    let plan = super::route_chat_tools_with_carry_forward(
        "只读检查多份材料，不要修改",
        &specs,
        ToolRoutingMode::Active,
        &recent,
    );
    assert!(!plan.active_names.contains("WorkspacePatch"));
    let plan = route_chat_tools("批量修改多个文件", &specs, ToolRoutingMode::Shadow);
    assert!(plan.workspace_guidance().is_none());
    specs.retain(|spec| spec.name != "WorkspacePatch");
    let plan = route_chat_tools("批量修改多个文件", &specs, ToolRoutingMode::Active);
    assert!(!plan.active_names.contains("WorkspacePatch"));
    assert!(plan.workspace_guidance().is_none());
}
