//! Plugin packs as the Chat sees them: what each connected pack is for, when
//! a turn needs it and which tools and skills it brings
//! (`docs/development-logic/chat-kernel-plugin-packs.md`).
//!
//! The Chat reads only this shape. Official plugins declare it in their
//! [`super::BuiltinManifest`]; nothing in the Chat names a pack.

use serde::Serialize;

use super::{AgentDeclaration, PackActivation, BUILTIN_PLUGINS};

/// Where a pack comes from. Official packs are compiled into the app and
/// signed with it; their text may instruct. A user plugin's text is data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PackOrigin {
    Official,
    User,
}

/// One pack's declaration, owned so official and user packs share a type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPack {
    /// An official plugin id, or a user package name.
    pub id: String,
    pub origin: PackOrigin,
    /// One line on what the pack is for.
    pub card: String,
    /// Request words that switch it on.
    pub keywords: Vec<String>,
    /// Its skills; naming one switches it on.
    pub skills: Vec<String>,
    /// Tool names as the catalog spells them, or a bare MCP tool name the
    /// catalog qualifies as `mcp__<server>__<name>`.
    pub required: Vec<String>,
    pub optional: Vec<String>,
    /// The routing trace's reason when a request switches it on.
    pub reason: String,
}

impl AgentPack {
    fn official(id: &str, activation: &PackActivation) -> Self {
        let owned = |items: &[&str]| items.iter().map(|item| (*item).to_string()).collect();
        Self {
            id: id.to_string(),
            origin: PackOrigin::Official,
            card: activation.card.to_string(),
            keywords: owned(activation.keywords),
            skills: owned(activation.skills),
            required: owned(activation.required),
            optional: owned(activation.optional),
            reason: activation.reason.to_string(),
        }
    }

    /// A user plugin's pack. `required` and `optional` are its tools as the
    /// catalog spells them (`mcp__<server>__<tool>`).
    #[must_use]
    pub fn user(
        name: &str,
        declaration: &AgentDeclaration,
        required: Vec<String>,
        optional: Vec<String>,
    ) -> Self {
        Self {
            id: name.to_string(),
            origin: PackOrigin::User,
            card: declaration.model_card().unwrap_or_default().to_string(),
            keywords: declaration.keywords.clone(),
            skills: declaration.skills.clone(),
            required,
            optional,
            reason: format!("{name} plugin intent"),
        }
    }

    /// Every tool the pack declares, required first.
    pub fn tools(&self) -> impl Iterator<Item = &String> {
        self.required.iter().chain(&self.optional)
    }
}

/// Official skill packs: bundled skills grouped by the work they serve, with
/// no tools and no switch of their own yet. A turn that needs one gets its
/// skills described in full; every other turn sees one line and the names
/// (`docs/development-logic/chat-kernel-plugin-packs.md`, section 6). A
/// bundled skill in no pack is the Chat's own and is always described.
pub const SKILL_PACKS: &[(&str, PackActivation)] = &[
    (
        "writing",
        PackActivation {
            card: "papers: outline, draft, citation and claim audits, polishing, rebuttal, resubmission, grants.",
            keywords: &[
                "写论文", "论文写", "整篇论文", "初稿", "写作", "引言", "摘要", "大纲", "润色",
                "审稿意见", "返修",
                "rebuttal", "改投", "被拒", "基金", "申请书", "国自然", "参考文献", "引用核对",
                "核对", "overleaf", "manuscript",
                "write the paper", "write paper", "paper writing", "introduction", "abstract",
                "outline", "polish", "grant", "proposal", "bibliography", "draft", "rewrite",
                "revise",
            ],
            skills: &[
                "paper-plan",
                "paper-write",
                "paper-writing",
                "paper-claim-audit",
                "citation-audit",
                "auto-paper-improvement-loop",
                "rebuttal",
                "resubmit-pipeline",
                "grant-proposal",
                "overleaf-sync",
            ],
            required: &[],
            optional: &[],
            reason: "paper writing intent",
        },
    ),
    (
        "slides",
        PackActivation {
            card: "slides (Beamer, PPTX), talks, posters.",
            keywords: &[
                "ppt", "pptx", "幻灯片", "演示文稿", "汇报", "组会", "海报", "讲稿", "演讲", "答辩",
                "slides", "slide deck", "poster", "talk", "beamer", "presentation",
            ],
            skills: &["paper-slides", "slides-polish", "paper-talk", "paper-poster-html", "render-html"],
            required: &[],
            optional: &[],
            reason: "presentation intent",
        },
    ),
    (
        "ideation",
        PackActivation {
            card: "research ideas, novelty checks, proposal refinement, critical review.",
            keywords: &[
                "idea", "选题", "找方向", "方向探索", "查新", "有没有人做过", "研究方案", "研究计划",
                "审稿人", "拒稿", "审查这篇", "审一下", "审查论文", "论文审查", "多轮审查",
                "头脑风暴", "可行性", "novelty", "brainstorm", "refine", "review my research",
                "research review", "review the paper", "review the current paper", "review loop",
                "kill argument", "openalex", "open alex",
            ],
            skills: &[
                "idea-creator",
                "idea-discovery",
                "novelty-check",
                "research-refine",
                "research-pipeline",
                "research-review",
                "kill-argument",
                "auto-review-loop",
                "openalex",
            ],
            required: &[],
            optional: &[],
            reason: "research ideation or review intent",
        },
    ),
    (
        "experiment",
        PackActivation {
            card: "plan, run, monitor and audit experiments; ablations, sweeps, results to claims.",
            keywords: &[
                "实验", "消融", "训练", "跑实验", "监控", "参数扫描", "显著性", "统计检验", "结果分析",
                "基线", "超参", "支撑", "experiment", "ablation", "training", "gpu", "monitor",
                "sweep", "baseline", "hyperparameter", "analyze results", "claim",
            ],
            skills: &[
                "experiment-plan",
                "experiment-bridge",
                "experiment-audit",
                "run-experiment",
                "monitor-experiment",
                "training-check",
                "analyze-results",
                "ablation-planner",
                "result-to-claim",
                "dse-loop",
            ],
            required: &[],
            optional: &[],
            reason: "experiment intent",
        },
    ),
    (
        "theory",
        PackActivation {
            card: "derivations, proofs, Lean.",
            keywords: &[
                "推导", "公式", "证明", "定理", "引理", "收敛性", "形式化", "lean", "proof",
                "theorem", "lemma", "derivation", "derive",
            ],
            skills: &["formula-derivation", "proof-writer", "proof-checker", "lean-formalize"],
            required: &[],
            optional: &[],
            reason: "theory intent",
        },
    ),
];

/// The official packs: plugins in registry order, then skill packs. A plugin
/// pack whose plugin is off for the turn has no tools in the catalog; the
/// Chat treats it as not connected.
#[must_use]
pub fn official_agent_packs() -> Vec<AgentPack> {
    BUILTIN_PLUGINS
        .iter()
        .filter_map(|manifest| {
            manifest
                .activation
                .as_ref()
                .map(|activation| AgentPack::official(manifest.id, activation))
        })
        .chain(
            SKILL_PACKS
                .iter()
                .map(|(id, activation)| AgentPack::official(id, activation)),
        )
        .collect()
}

/// The official pack a bundled skill belongs to, if any: an official plugin
/// or a skill pack. A skill in none is the Chat's own.
#[must_use]
pub fn bundled_skill_pack(name: &str) -> Option<&'static str> {
    let owns = |activation: &PackActivation| {
        activation
            .skills
            .iter()
            .any(|skill| skill.eq_ignore_ascii_case(name))
    };
    BUILTIN_PLUGINS
        .iter()
        .find_map(|manifest| manifest.activation.as_ref().filter(|a| owns(a)).map(|_| manifest.id))
        .or_else(|| {
            SKILL_PACKS
                .iter()
                .find_map(|(id, activation)| owns(activation).then_some(*id))
        })
}

/// The official packs connected for a run starting here: every skill pack,
/// and each plugin pack whose plugin is on.
#[must_use]
pub fn connected_official_packs(disabled: &[String]) -> Vec<AgentPack> {
    official_agent_packs()
        .into_iter()
        .filter(|pack| !disabled.contains(&pack.id))
        .collect()
}
