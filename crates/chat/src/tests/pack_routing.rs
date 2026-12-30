//! Baselines for moving domain routing out of Chat
//! (`docs/development-logic/chat-kernel-plugin-packs.md`).
//!
//! Two fixtures pin what a turn sees from its first request:
//!
//! - `fixtures/routing-baseline*.txt`: the active and pinned tool sets for a
//!   fixed set of prompts against the full desktop catalog. Moving a domain's
//!   routing from Chat into a plugin declaration must not change it unless the
//!   change is deliberate; regenerate with `UPDATE_ROUTING_BASELINE=1` and
//!   review the diff.
//! - `fixtures/pack-eval.json`: requests with the tools and skills a good turn
//!   reaches for (taken from real sessions where marked, otherwise written from
//!   how users phrase each kind of work). A tool hits when it is active from the
//!   first request. A skill hits when its description is in front of the model
//!   at turn start.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::{
    route_chat_tools, route_chat_tools_with_packs, ChatToolSpec, PackSource, ToolRoutingMode,
    ToolRoutingPlan,
};
use runtime::PermissionMode;

/// The desktop's full registry with every official plugin on, one browser MCP
/// server and one approved user plugin (the journal advisor). Only the names
/// matter to routing.
pub(super) const FULL_DESKTOP_CATALOG: &[&str] = &[
    // tools::mvp_tool_specs
    "bash",
    "read_file",
    "read_docx",
    "edit_docx",
    "export_docx",
    "format_docx",
    "edit_docx_structure",
    "remove_odt_highlight",
    "read_odt",
    "delete_docx_paragraphs",
    "export_docx_pdf",
    "render_docx",
    "read_files",
    "ReadMediaFile",
    "read_pdf_pages",
    "WorkspaceLayout",
    "write_file",
    "write_files",
    "append_file",
    "begin_large_write",
    "append_write_chunk",
    "commit_large_write",
    "abort_large_write",
    "edit_file",
    "multi_edit",
    "change_list",
    "change_get",
    "change_revert",
    "glob_search",
    "grep_search",
    "memory",
    "session_search",
    "WebFetch",
    "WebSearch",
    "LiteratureSearch",
    "RetrievalPlan",
    "RetrievalCorpusSeal",
    "RetrievalEvidence",
    "RetrievalLedger",
    "LiteratureCitations",
    "LiteratureSearchProtocolCreate",
    "LiteratureSearchPreview",
    "LiteratureSearchExecute",
    "LiteratureLibraryQuery",
    "LiteratureLibraryManage",
    "LiteratureLibraryUpsert",
    "LiteraturePdfDownload",
    "LiteratureBrowserDownloadTask",
    "LibraryRetrieve",
    "KnowledgeSearch",
    "KnowledgeUpsert",
    "LaTeXCompile",
    "LaTeXRender",
    "NotebookExecute",
    "NotebookKernel",
    "NotebookRun",
    "NotebookSweep",
    "TodoWrite",
    "LlmReview",
    "Skill",
    "ToolSearch",
    "NotebookEdit",
    "Sleep",
    "SendUserMessage",
    "Config",
    "StructuredOutput",
    "REPL",
    "PowerShell",
    // collaboration
    "spawn_agent",
    "send_message",
    "followup_task",
    "wait_agent",
    "list_agents",
    "interrupt_agent",
    // desktop: official plugins
    "mail_accounts",
    "mail_folders",
    "mail_search",
    "mail_read",
    "mail_send",
    "mail_mark",
    "mail_move",
    "mail_literature_catch_up",
    "team_status",
    "team_assign",
    "team_report",
    "team_check",
    "team_acknowledge",
    "team_remember",
    "cluster_status",
    "cluster_run",
    "cluster_wait",
    "cluster_cancel",
    // desktop: core and integrations
    "AskUserQuestion",
    "ProjectEvidenceSearch",
    "PluginManager",
    "PluginPanel",
    "ScheduleCreate",
    "ScheduleList",
    "ScheduleView",
    "ScheduleEdit",
    "JobStart",
    "JobStatus",
    "JobControl",
    "JobItemResult",
    "ComputeNodes",
    "ComputeJobSubmit",
    "SomniImage",
    "ChatGptWebImage",
    "ChatGptWebConsult",
    // MCP: a browser server
    "mcp__playwright__browser_navigate",
    "mcp__playwright__browser_snapshot",
    "mcp__playwright__browser_click",
    "mcp__playwright__browser_evaluate",
    "mcp__playwright__browser_type",
    "mcp__playwright__browser_fill_form",
    "mcp__playwright__browser_take_screenshot",
    "mcp__playwright__browser_wait_for",
    "mcp__playwright__browser_press_key",
    "mcp__playwright__browser_resize",
    // MCP: an approved user plugin (journal advisor 0.7.1)
    "mcp__p5b38a2e3_elsevier__elsevier_journal_search",
    "mcp__p5b38a2e3_elsevier__elsevier_journal_lookup",
    "mcp__p5b38a2e3_elsevier__elsevier_journal_fields",
    "mcp__p5b38a2e3_elsevier__elsevier_catalog_sync",
    "mcp__p5b38a2e3_elsevier__elsevier_showjcr_sync",
    "mcp__p5b38a2e3_elsevier__elsevier_journal_record",
    "mcp__p5b38a2e3_elsevier__elsevier_journal_import_csv",
    "mcp__p5b38a2e3_elsevier__elsevier_journal_list",
    "mcp__p5b38a2e3_elsevier__elsevier_journal_remove",
];

pub(super) fn full_desktop_catalog() -> Vec<ChatToolSpec> {
    FULL_DESKTOP_CATALOG
        .iter()
        .map(|name| ChatToolSpec {
            name: (*name).to_string(),
            description: format!("{name} test tool"),
            input_schema: json!({"type": "object"}),
            required_permission: PermissionMode::ReadOnly,
        })
        .collect()
}

/// One line per intent the router knows, plus mixed requests that make
/// intents compete for the 20 first-request slots.
const BASELINE_PROMPTS: &[&str] = &[
    "你好",
    "修改论文.docx 中这段正文",
    "把这个 odt 文件的高亮去掉",
    "这份扫描件 pdf 读不出来",
    "帮我画一张实验装置的示意图",
    "用网页 GPT 画一张图",
    "每天早上帮我汇总一下新邮件",
    "帮我写一个插件，把这个脚本包成工具",
    "把结果更新到侧栏面板里",
    "新建一个 python 脚本读取 csv",
    "修复登录页的样式问题",
    "为什么这个函数会返回空，帮我排查",
    "部署到服务器上",
    "修复 React UI，并在浏览器验收",
    "检索近五年扩散模型做蛋白质设计的文献",
    "find papers on retrieval augmented generation",
    "请独立审查这份报告",
    "搜索一下最新的新闻",
    "用 python 分析这份实验数据",
    "读一下这个视频的音频",
    "把这个任务并行派给子智能体",
    "用 skill 帮我写",
    "看看我的收件箱有什么新邮件",
    "把基线复现派给工程师",
    "把这个实验分布式跑在多台电脑上",
    "把 main.tex 用 xelatex 编译一下",
    "通过 oracle 咨询一下 ChatGPT",
    "这篇稿子投哪个期刊合适",
    "Applied Energy 的审稿周期多长",
    "用 elsevier_journal_search 找能源方向的期刊",
    "检索文献并修改论文第二段",
    "分析论文里的实验数据并画图",
    "检索相关文献，写进 LaTeX 并编译",
    "把邮件里的论文提醒检索一下，下载 PDF",
    "研究团队帮我检索文献，然后在多台电脑上复现实验",
    "修改 Word 文档格式，然后部署到网站",
    "帮我写论文的引言部分",
    "做一个组会汇报的 PPT",
    "帮我找一个可以发表的研究 idea",
    "推导一下这个公式并证明收敛性",
    "帮我写一份专利申请",
    "跑一下消融实验并监控训练",
];

fn render_plan(prompt: &str, plan: &ToolRoutingPlan) -> String {
    let mut block = String::new();
    let _ = writeln!(block, "## {prompt}");
    let _ = writeln!(
        block,
        "active: {}",
        plan.active_names
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        block,
        "pinned: {}",
        plan.pinned_names
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    );
    block
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("tests")
        .join("fixtures")
        .join(name)
}

pub(super) fn render_baseline() -> String {
    let catalog = full_desktop_catalog();
    let mut rendered = String::from(
        "# Routing baseline: active and pinned tools of the first request.\n\
         # Regenerate with UPDATE_ROUTING_BASELINE=1 and review the diff.\n",
    );
    for prompt in BASELINE_PROMPTS {
        let plan = route_chat_tools(prompt, &catalog, ToolRoutingMode::Active);
        rendered.push('\n');
        rendered.push_str(&render_plan(prompt, &plan));
    }
    rendered
}

#[test]
fn routing_matches_the_recorded_baseline() {
    // Only Windows pins PowerShell. On other targets the freed slot can
    // admit another tool, so compare the full sets on each platform.
    let path = fixture(if cfg!(windows) {
        "routing-baseline.txt"
    } else {
        "routing-baseline-unix.txt"
    });
    let rendered = render_baseline();
    if std::env::var_os("UPDATE_ROUTING_BASELINE").is_some() {
        std::fs::create_dir_all(path.parent().expect("fixture dir")).expect("fixture dir");
        std::fs::write(&path, &rendered).expect("write baseline");
        return;
    }
    let recorded = std::fs::read_to_string(&path)
        .expect("routing baseline; generate it with UPDATE_ROUTING_BASELINE=1")
        .replace("\r\n", "\n");
    if recorded != rendered {
        let recorded_blocks = recorded.split("\n## ").collect::<Vec<_>>();
        let rendered_blocks = rendered.split("\n## ").collect::<Vec<_>>();
        let changed = rendered_blocks
            .iter()
            .filter(|block| !recorded_blocks.contains(block))
            .map(|block| format!("## {block}"))
            .collect::<Vec<_>>();
        panic!(
            "routing changed for {} prompt(s); review and regenerate with UPDATE_ROUTING_BASELINE=1:\n{}",
            changed.len(),
            changed.join("\n")
        );
    }
}

#[derive(Debug)]
pub(super) struct EvalCase {
    pub request: String,
    pub tools: Vec<String>,
    pub skills: Vec<String>,
    pub source: String,
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The cases and the recorded per-mille hit rates (tools, skills).
pub(super) fn load_eval() -> (Vec<EvalCase>, u32, u32) {
    let text = std::fs::read_to_string(fixture("pack-eval.json")).expect("pack eval fixture");
    let file: Value = serde_json::from_str(&text).expect("pack eval json");
    let permille = |key: &str| {
        u32::try_from(file["baseline"][key].as_u64().expect("baseline rate")).expect("per mille")
    };
    let cases = file["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|case| EvalCase {
            request: case["request"].as_str().expect("request").to_string(),
            tools: strings(&case["tools"]),
            skills: strings(&case["skills"]),
            source: case["source"].as_str().expect("source").to_string(),
        })
        .collect();
    (
        cases,
        permille("tool_hits_permille"),
        permille("skill_hits_permille"),
    )
}

/// The journal advisor's `agent.json` as the plugin store turns it into a
/// pack: the same declaration it ships, its tools qualified by its server.
pub(super) fn journal_advisor_pack() -> runtime::plugins::AgentPack {
    let declaration = runtime::plugins::AgentDeclaration {
        card: [(
            "en".to_string(),
            "Journal advisor: shortlist Elsevier journals for a manuscript and look up impact factor, CAS zone and review speed.".to_string(),
        )]
        .into_iter()
        .collect(),
        keywords: [
            "选刊", "投哪", "投稿", "审稿周期", "审稿速度", "中科院分区", "影响因子",
            "where to submit", "which journal", "journal shortlist", "impact factor", "review speed",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        skills: vec!["elsevier-journal-advice".to_string()],
        required_tools: vec![
            "elsevier_journal_search".to_string(),
            "elsevier_journal_lookup".to_string(),
        ],
        optional_tools: vec!["elsevier_journal_fields".to_string()],
    };
    let qualify = |names: &[String]| {
        names
            .iter()
            .map(|name| format!("mcp__p5b38a2e3_elsevier__{name}"))
            .collect::<Vec<_>>()
    };
    runtime::plugins::AgentPack::user(
        "@local/journal-advisor",
        &declaration,
        qualify(&declaration.required_tools),
        qualify(&declaration.optional_tools),
    )
}

/// What the desktop connects in the eval's project: every official pack and
/// the journal advisor.
pub(super) fn connected_packs() -> Vec<runtime::plugins::AgentPack> {
    let mut packs = runtime::plugins::official_agent_packs();
    packs.push(journal_advisor_pack());
    packs
}

pub(super) fn route_with_packs(request: &str) -> ToolRoutingPlan {
    route_chat_tools_with_packs(
        request,
        &full_desktop_catalog(),
        ToolRoutingMode::Active,
        &BTreeSet::new(),
        &connected_packs(),
        &BTreeSet::new(),
    )
}

/// Whether a tool the case expects is active from the first request. A bare
/// name matches an MCP tool by its suffix.
fn tool_hit(plan: &ToolRoutingPlan, wanted: &str) -> bool {
    plan.active_names
        .iter()
        .any(|name| name == wanted || name.ends_with(&format!("__{wanted}")))
}

/// Per-mille hit rates of the eval set: (tools, skills, misses).
pub(super) fn eval_rates(
    skill_described: impl Fn(&ToolRoutingPlan, &str) -> bool,
) -> (u32, u32, Vec<String>) {
    let (cases, _, _) = load_eval();
    let (mut tool_total, mut tool_hits, mut skill_total, mut skill_hits) = (0u32, 0u32, 0u32, 0u32);
    let mut misses = Vec::new();
    for case in &cases {
        let plan = route_with_packs(&case.request);
        for tool in &case.tools {
            tool_total += 1;
            if tool_hit(&plan, tool) {
                tool_hits += 1;
            } else {
                misses.push(format!("tool {tool} <- {}", case.request));
            }
        }
        for skill in &case.skills {
            skill_total += 1;
            if skill_described(&plan, skill) {
                skill_hits += 1;
            } else {
                misses.push(format!("skill {skill} <- {}", case.request));
            }
        }
    }
    (
        tool_hits * 1000 / tool_total.max(1),
        skill_hits * 1000 / skill_total.max(1),
        misses,
    )
}

#[test]
fn eval_cases_name_only_known_tools_and_skills() {
    let (cases, _, _) = load_eval();
    assert!(cases.len() >= 60, "eval set has {} cases", cases.len());
    let known_tools = FULL_DESKTOP_CATALOG
        .iter()
        .map(|name| name.rsplit("__").next().unwrap_or(name).to_string())
        .collect::<BTreeSet<_>>();
    let bundled = runtime::BUNDLED_SKILLS
        .iter()
        .map(|(name, _)| (*name).to_string())
        .collect::<BTreeSet<_>>();
    for case in &cases {
        assert!(
            matches!(case.source.as_str(), "session" | "curated"),
            "{}: source {}",
            case.request,
            case.source
        );
        assert!(
            !case.tools.is_empty() || !case.skills.is_empty(),
            "{}",
            case.request
        );
        for tool in &case.tools {
            assert!(
                known_tools.contains(tool),
                "unknown tool {tool} in {}",
                case.request
            );
        }
        for skill in &case.skills {
            assert!(
                bundled.contains(skill) || skill == "elsevier-journal-advice",
                "unknown skill {skill} in {}",
                case.request
            );
        }
    }
}

/// Whether a skill's description is in front of the model at turn start. The
/// Chat's own skills and user plugins' skills are always in the skill list;
/// an official pack's skills are described when the turn switched the pack
/// on, and only named on its card otherwise.
fn skill_described(plan: &ToolRoutingPlan, skill: &str) -> bool {
    match runtime::plugins::bundled_skill_pack(skill) {
        None => true,
        Some(pack) => plan.packs.iter().any(|active| active.id == pack),
    }
}

#[test]
fn eval_hit_rates_do_not_fall_below_the_baseline() {
    let (_, tool_baseline, skill_baseline) = load_eval();
    let (tools, skills, misses) = eval_rates(skill_described);
    println!("tool hits {tools}‰, skill hits {skills}‰");
    let (cases, _, _) = load_eval();
    let session_skills = cases
        .iter()
        .filter(|case| case.source == "session")
        .flat_map(|case| case.skills.iter().map(move |skill| (case, skill)))
        .collect::<Vec<_>>();
    let described = session_skills
        .iter()
        .filter(|(case, skill)| skill_described(&route_with_packs(&case.request), skill))
        .count();
    println!(
        "session cases: {described}/{} skills described",
        session_skills.len()
    );
    for miss in &misses {
        println!("  miss: {miss}");
    }
    assert!(
        tools >= tool_baseline,
        "tool hits {tools}‰ < baseline {tool_baseline}‰\n{}",
        misses.join("\n")
    );
    assert!(
        skills >= skill_baseline,
        "skill hits {skills}‰ < baseline {skill_baseline}‰\n{}",
        misses.join("\n")
    );
}

#[test]
fn library_cleanup_exposes_reversible_management_on_the_first_turn() {
    let plan = route_with_packs("把选中的文献批量移到回收站");
    assert!(
        plan.active_names.contains("LiteratureLibraryQuery"),
        "{plan:?}"
    );
    assert!(
        plan.active_names.contains("LiteratureLibraryManage"),
        "{plan:?}"
    );
}

#[test]
fn a_connected_user_plugin_is_switched_on_by_its_own_words() {
    let plan = route_with_packs("这篇稿子投哪个期刊合适");
    for tool in ["elsevier_journal_search", "elsevier_journal_lookup"] {
        let name = format!("mcp__p5b38a2e3_elsevier__{tool}");
        assert!(plan.active_names.contains(&name), "{name}: {plan:?}");
        assert!(plan.pinned_names.contains(&name), "{name}: {plan:?}");
    }
    let pack = plan
        .packs
        .iter()
        .find(|pack| pack.id == "@local/journal-advisor")
        .expect("journal pack on");
    assert_eq!(pack.source, PackSource::Keyword);
    assert_eq!(pack.origin, runtime::plugins::PackOrigin::User);

    // Naming one of its tools is the strongest signal.
    let named = route_with_packs("用 elsevier_journal_lookup 查 Applied Energy");
    assert!(named
        .packs
        .iter()
        .any(|pack| pack.id == "@local/journal-advisor" && pack.source == PackSource::Named));

    // A request that is not about journals leaves it on standby.
    let other = route_with_packs("修复登录页的样式问题");
    assert!(other
        .packs
        .iter()
        .all(|pack| pack.id != "@local/journal-advisor"));
    assert!(other
        .active_names
        .iter()
        .all(|name| !name.contains("elsevier")));
}

#[test]
fn a_project_without_the_plugin_routes_exactly_as_before() {
    // No user pack connected: the same plan as the official packs alone,
    // which is what the recorded baseline pins.
    let catalog = full_desktop_catalog();
    for prompt in BASELINE_PROMPTS {
        let official = route_chat_tools(prompt, &catalog, ToolRoutingMode::Active);
        let packs = route_chat_tools_with_packs(
            prompt,
            &catalog,
            ToolRoutingMode::Active,
            &BTreeSet::new(),
            &runtime::plugins::official_agent_packs(),
            &BTreeSet::new(),
        );
        assert_eq!(official, packs, "{prompt}");
    }
}

#[test]
fn a_pack_only_carried_from_a_recent_turn_brings_no_new_tools() {
    let catalog = full_desktop_catalog();
    let carried = ["mcp__p5b38a2e3_elsevier__elsevier_journal_search".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let plan = route_chat_tools_with_packs(
        "再看看第二个",
        &catalog,
        ToolRoutingMode::Active,
        &carried,
        &connected_packs(),
        &BTreeSet::new(),
    );
    let pack = plan
        .packs
        .iter()
        .find(|pack| pack.id == "@local/journal-advisor")
        .expect("carried pack");
    assert_eq!(pack.source, PackSource::Carried);
    // The tool it used stays; its other tools do not join and re-cut the array.
    assert!(plan
        .active_names
        .contains("mcp__p5b38a2e3_elsevier__elsevier_journal_search"));
    assert!(!plan
        .active_names
        .contains("mcp__p5b38a2e3_elsevier__elsevier_journal_lookup"));

    // A skill used recently keeps its pack on as well.
    let skills = ["elsevier-journal-advice".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let plan = route_chat_tools_with_packs(
        "再看看第二个",
        &catalog,
        ToolRoutingMode::Active,
        &BTreeSet::new(),
        &connected_packs(),
        &skills,
    );
    assert!(plan
        .packs
        .iter()
        .any(|pack| pack.id == "@local/journal-advisor" && pack.source == PackSource::Carried));
}

#[test]
fn at_most_three_packs_switch_on_and_the_weakest_signal_yields() {
    // Literature, LaTeX, mail, team and cluster words all at once, plus a
    // carried journal tool: three packs, keyword matches before carried.
    let carried = ["mcp__p5b38a2e3_elsevier__elsevier_journal_search".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    let plan = route_chat_tools_with_packs(
        "研究团队检索文献，用 xelatex 编译，再发邮件，最后多台电脑复现验证",
        &full_desktop_catalog(),
        ToolRoutingMode::Active,
        &carried,
        &connected_packs(),
        &BTreeSet::new(),
    );
    assert_eq!(
        plan.packs.len(),
        super::MAX_ACTIVE_PACKS,
        "{:?}",
        plan.packs
    );
    assert!(
        plan.packs
            .iter()
            .all(|pack| pack.source == PackSource::Keyword),
        "{:?}",
        plan.packs
    );
    assert!(plan.active_names.len() <= super::MAX_ACTIVE_TOOLS);
}

#[test]
fn office_visual_views_are_routed_without_a_new_global_tool() {
    for prompt in [
        "看图 [Attached file: .somniq/uploads/答辩.pptx]",
        "检查报告.docx的排版",
    ] {
        assert!(
            tool_hit(&route_with_packs(prompt), "read_pdf_pages"),
            "{prompt}"
        );
    }
    assert!(!tool_hit(&route_with_packs("你好"), "read_pdf_pages"));
}
