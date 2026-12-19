# Chat 内核与插件包：把领域能力从 Chat 里拆出去

状态：P0–P3 已实现（2026-12-15，未提交，未做应用内实测）；P4–P6 未开始。数字与偏差见“实施记录”一节。
相关文档：[官方插件化](official-plugins.md)（三层结构与贡献点，P0–P4 已实现）、
[动态工具路由](dynamic-tool-routing.md)（可见性预算与不变量）、
[插件包与信任锚](deepseek-plugin-packages.md)、[Chat UI 插件](chat-ui-plugins.md)、
[插件能力清单](plugin-capabilities.md)。

## 目标

Chat 只保留与领域无关的底层能力：回合循环、工具调用与路由、权限、上下文压缩、
会话与检索、多 Agent、电脑操作、Skill 加载、MCP 客户端，以及独立 Reviewer 的循环机制。
论文写作、构思、实验、专利、文档排版这些领域能力，连同它们的 Skill、工具和提示词，
都以**插件包**的形式接入。Chat 读插件的声明来决定什么时候用哪个插件，自己不再记任何
具体插件的名字。

要解决的问题：

1. **领域知识写死在 Chat 里。** 官方插件的触发词、Skill 归属、提示词片段都硬编码在
   Chat 和 runtime 中。每加一个插件就要改一次 Chat；第三方插件没有对等入口，
   只能靠 ToolSearch 或用户在提问里写出工具名。
2. **不用的领域内容每回合都在吃上下文。** 59 个内置 Skill 的清单每回合全量进入系统提示，
   只有 7 个会随官方插件开关隐藏。
3. **用户插件和官方插件能力不对等。** 用户插件能贡献工具、Skill、面板、审查细则，
   但不能声明"什么时候该用我"，也没有工具元数据（只读、并发等）。

可观察的成功标准：

1. `crates/chat/src/lib.rs` 的路由代码和 `crates/runtime/src/plugins/builtin.rs` 的
   Skill 归属表里，不再出现任何具体插件名、插件工具名或插件 Skill 名。
2. 在启用了选刊助手的项目里，用户说"这篇稿子投哪个期刊合适"，选刊工具在回合开始时就已可见，
   不需要 ToolSearch。没接入它的项目不受影响。
3. 每回合常驻的 Skill/插件说明从约 1.24 万字符降到 3 千字符以内，同时 Skill 命中率评测
   不低于改造前的基线。
4. 默认安装（研究工作台档位，所有官方包开启）下，用户可感知的能力与改造前一致。
5. 关掉一个插件包后，下一回合它的能力卡、Skill、工具、提示词一起消失；依赖它的东西
   给出"需要 X 插件包"的提示，不静默失效。独立 Reviewer 不受任何插件开关影响。

## 非目标

- 不把官方插件放进用户插件的沙箱，也不做原生代码动态加载。官方插件包仍编译进应用，
  随应用签名发布（与[官方插件化](official-plugins.md)的非目标一致）。
- 不让用户插件贡献系统级提示词（见"提示词贡献与信任分级"）。
- 不拆 crate。先立声明和注册表的边界。
- 不改独立 Reviewer 的工具集和调度方式；插件只能给 Reviewer 追加审查细则（已有）。
- 不做"按单个会话接入插件"。接入粒度保持项目级，按回合启用已经足够省上下文。

## 现状（已核实，2026-12-14，分支 `codex/release-0.4.97`）

### Chat 与插件之间已有的交互通道

| 方向 | 通道 | 位置 |
| --- | --- | --- |
| Chat → 插件 | 调插件 MCP 工具（限定名 `mcp__<server>__<tool>`） | `runtime/src/mcp.rs:31` |
| Chat → 插件 | 加载插件 Skill（列在提示词的 `## Plugin` 组） | `runtime/src/prompt.rs:854` |
| Chat → 插件 | `PluginPanel` 写组件、追加、打开面板、给页面发事件 | 插件开发 Skill `somniq-plugin-development` |
| 插件页面 → Chat | `ask`（发起回合并拿回复）、`prompt`（填输入框）、`session`、`notify`、`task`（带 Reviewer 结论的后台任务） | `desktop/src/extensions/pluginPageBootstrap.js:255-355` |
| 插件 MCP 进程 → Chat | 写 `SOMNIQ_PLUGIN_EVENTS` 事件文件，下一回合作为带来源标签的数据收到 | `runtime/src/plugins/events.rs:1-10`、`:376` |
| 插件 → Reviewer | `reviewer.json` 审查细则，只进 Reviewer 的提示 | `runtime/src/plugins/reviewer.rs` |
| 官方插件额外 | 进程内工具、按开关出现的提示词片段、后台服务、定时触发 | `runtime/src/plugins/builtin.rs` |

用户插件能贡献的全部内容见 `PluginCapabilities`（`runtime/src/plugins/mod.rs:112`）：
`skills`、`skill_roots`、`mcp_servers`、`ui_panels`、`review_rubrics`、`requires`、`skill_scripts`。
**没有**"何时启用"的声明，也没有工具元数据。

### 写死在 Chat / runtime 里的领域知识

| 内容 | 现状 | 位置 |
| --- | --- | --- |
| 意图路由 | `intent_tool_groups` 里 24 个分组、21 个 profile，每个都写死中英文关键词和工具名。属于领域的有 documents、drawing、research、mail、team、cluster、latex、oracle；compute 混合了内核的 `REPL` 和领域的 Notebook；review（`LlmReview`）、media、code、browser、web 等属于内核 | `chat/src/lib.rs:957-1615` |
| Skill 归属 | `bundled_skill_plugin` 用 match 写死 7 个 Skill 归哪个官方插件，其余 52 个永远列出 | `runtime/src/plugins/builtin.rs:242` |
| Skill 清单 | 59 个内置 Skill 每回合全量列出，每条描述截到 200 字符，合计约 12,445 字符 | `runtime/src/prompt.rs:854-968` |
| 内核工具表 | `mvp_tool_specs` 共 66 个工具：25 个属于领域插件（DOCX/ODT 10、文献外部检索 8、Notebook 5、LaTeX 2），7 个属于研究证据核心服务（`Retrieval*` 4、`LibraryRetrieve`、`Knowledge*` 2，见 `builtin.rs:107` 的注释），其余是内核 | `tools/src/lib.rs:290` |
| 桌面追加工具 | mail 8、team 6、cluster 4、计算 2、SomniImage、ChatGPT 网页 2 等，由 Desktop 逐个拼接 | `desktop/src-tauri/src/engine.rs:3514` |
| 核心提示词 | `system.md` 的 DOCX 规则（第 27–28 行）、图示段落中的 LaTeX/TikZ/SomniImage（第 38–42 行） | `runtime/assets/prompts/system.md` |
| 桌面提示词 | `local_evidence_retrieval`（核心证据，保留）、`latex_toolchain`（已随 LaTeX 插件开关）、`SCHEDULING_SECTION` 等 | `desktop/src-tauri/src/system_prompt.rs:184-279` |
| Hook | 只有配置文件里的 `PreToolUse`/`PostToolUse`，插件不能贡献 | `runtime/src/hooks.rs:10` |

### 必须遵守的已有约束

- **路由只管可见性，不管能否执行。** 被延迟的工具按名字调用照样执行；完整目录仍是权限
  检查的依据（[动态工具路由](dynamic-tool-routing.md)的不变量）。
- **回合中途不补工具 schema。** 工具定义在提示词最前面，回合中途加一个等于在整段对话前插入，
  所有提供方的前缀缓存失效。实测一个真实会话里 5 次中途补 schema 重复计费了
  364k 输入 token 中的 249k（68%），见 `runtime/src/conversation.rs:2643-2658`。
  被用到的工具在下一回合边界才补上。
- **首个请求最多带 20 个工具 schema，同一回合内活跃集合最多 24 个**（`chat/src/lib.rs:466`、`:472`）。
- **用户在消息里写出的工具名会被直接激活并钉住**（`mentions_tool`，`chat/src/lib.rs:1660`）。
  选刊助手页面的"AI 匹配"能直接用工具，靠的就是在提示词里写出工具名。
- **插件集在回合开始时冻结**，写进会话事件 `plugin_set`；回合中途改开关只影响下一回合
  （[官方插件化](official-plugins.md)第 4 节）。

## 设计

### 1. 四层

| 层 | 放什么 | 能否关闭 | 执行方式 |
| --- | --- | --- | --- |
| Chat 内核 | 回合循环、动态路由与 ToolSearch、权限、压缩、会话存储与 `session_search`、`memory`、多 Agent（spawn/wait/followup）、电脑操作、文件与 Shell 工具、Web 检索与抓取、Skill 加载器、MCP 客户端、`AskUserQuestion`、`TodoWrite`、独立 Reviewer 循环与 `LlmReview` 后端、通用系统提示词 | 不能 | 进程内 |
| 应用核心服务 | 项目、账号与会员、编辑历史、插件宿主与信任锚、定时任务、批量作业、研究证据库（`ProjectEvidenceSearch`、`LibraryRetrieve`、`Retrieval*`、知识库、证据账本）、PDF 阅读 | 不能 | 进程内 |
| 官方插件包 | 写作、演示、构思与调研、实验、理论、专利与软著、文档、文献检索、LaTeX、Figures、邮箱、研究团队、多机算力 | 能，默认按档位开启 | 进程内，编译进应用 |
| 用户插件 | MCP 服务 + 页面 + Skill + 审查细则，例如选刊助手 | 能 | MCP 子进程、沙箱页面 |

判断一样东西归哪层，按顺序问三个问题：

1. 换一个完全不做科研的用户，Chat 还需要它吗？需要就放内核。
2. 有两个以上模块依赖它，或者关掉它会破坏独立审查与证据链吗？是就放应用核心服务。
   研究证据库被 Typeset、Reviewer、工作流等五处依赖（见[官方插件化](official-plugins.md)第 6 节），
   因此留在核心；这也符合 `AGENTS.md` 对证据质量和独立审查的要求。
3. 其余都是插件包。

### 2. 插件包清单：给 Agent 用的接入约定

官方插件包和用户插件用同一种数据形状，Chat 只读声明。用户插件在 `package.json` 里用
`"somniq": { "agent": "./agent.json" }` 引用，与现有的 `ui`、`reviewer` 并列；
官方插件包把同样的字段放进 `BuiltinManifest`（编译期静态数据）。

以选刊助手为例：

```json
{
  "schemaVersion": 1,
  "card": {
    "cn": "选刊助手：为稿件筛选 Elsevier 期刊，查影响因子、中科院分区、审稿周期。选刊、投稿、问期刊指标时使用。",
    "en": "Journal advisor: shortlist Elsevier journals for a manuscript and look up impact factor, CAS zone and review speed.",
    "es": "Asesor de revistas: preselecciona revistas Elsevier y consulta factor de impacto, zona CAS y tiempos de revisión."
  },
  "activation": {
    "keywords": {
      "cn": ["选刊", "投稿", "投哪", "审稿周期", "中科院分区", "影响因子"],
      "en": ["where to submit", "journal shortlist", "impact factor", "review speed"]
    },
    "files": [],
    "skills": ["elsevier-journal-advice"],
    "tools": {
      "required": ["elsevier_journal_search", "elsevier_journal_lookup"],
      "optional": ["elsevier_journal_fields", "elsevier_journal_record"]
    }
  },
  "tools": {
    "elsevier_journal_search": { "readOnly": true, "parallel": true },
    "elsevier_journal_lookup": { "readOnly": true, "parallel": true },
    "elsevier_journal_record": { "readOnly": false }
  },
  "context": { "widget": "shortlist", "maxChars": 1500 }
}
```

| 字段 | 作用 | 官方包 | 用户插件 |
| --- | --- | --- | --- |
| `card` | 能力卡：一句话说明是什么、什么时候用，三语，每种 ≤ 300 字符 | 有 | 有 |
| `activation.keywords` | 触发词，匹配规则沿用 `contains_any`，按语言分组 | 有 | 有，受限（见第 5 节） |
| `activation.files` | 项目信号：项目里存在匹配的文件时启用，例如 `**/*.tex` | 有 | 有 |
| `activation.skills` | 本包的 Skill；调用其中任何一个都算启用本包 | 有 | 有 |
| `activation.tools` | 启用时进入活跃集合的工具，`required` 先占预算，`optional` 有余量才加 | 有 | 有 |
| `tools.<name>` | 工具元数据：`readOnly`、`parallel`；官方包另有 `retrievalRole`、失败分类、会员限制 | 有 | 只有 `readOnly`、`parallel` |
| `guidance` | 启用时随回合送达的说明段落 | 有（可信） | 无，只有能力卡 |
| `promptSections` | 常驻系统提示的片段 | 有，尽量少用 | 无 |
| `context` | 回合开始时作为数据送达的项目状态，指向本插件一个面板组件，限长 | 有 | 有 |
| `requires` | 依赖的核心服务或其他插件包 | 有（已实现） | 有（已实现 `somniq.requires`） |

`retrievalRole` 暂不对用户插件开放：它会改变检索守卫的计数和拒绝行为，要等
[官方插件化](official-plugins.md) P5 的审查结论。

### 3. 启用：何时、由谁决定

"接入"和"启用"分开：

- **接入**是项目级的，就是现在的"在项目里安装并批准"。没接入的插件包对 Chat 完全不存在。
- **启用**是回合级的。已接入的插件包每回合要么"待命"（只有能力卡），要么"启用"
  （能力卡 + Skill 清单 + 工具 schema + guidance + context）。

启用在**回合开始时一次性决定**，并随插件集一起冻结、写进 `plugin_set` 和 `tool.routing` 轨迹。
来源按优先级：

1. **点名**：用户消息写出了插件的工具名或 Skill 名（沿用 `mentions_tool`）。
2. **页面发起**：回合由插件页面的 `ask` 发起，或带着该插件的待处理事件。
3. **触发词**：用户消息命中 `activation.keywords`。
4. **延续**：上一回合（沿用 `derive_session_tool_carry_forward` 的窗口）调用过本包的工具或 Skill。
5. **项目信号**：`activation.files` 命中。只作为低优先级来源，预算紧张时最先让出。

预算：同一回合最多启用 3 个插件包。超出时按上面的优先级取舍，同级先官方包再用户插件。
工具仍受首个请求 20 个 schema 的上限约束，`required` 先于 `optional`。

**回合中途启用不补 schema。** 模型在回合中途调用了待命包里的 Skill（Skill 清单里看不到，
但可以经 ToolSearch 或能力卡得知名字），Skill 工具的返回结果里附上本包 `activation.tools`
的名称、说明和输入 schema 文本，模型按名字直接调用即可执行（延迟工具可执行，见现状约束）。
这些工具的 schema 在下一回合边界由"延续"规则补进活跃集合。这样回合中途只追加内容，
不改动提示词前缀。

### 4. 渐进披露：常驻的只有能力卡

| 级别 | 内容 | 何时送达 | 位置 |
| --- | --- | --- | --- |
| 1 | 每个已接入插件包一行能力卡 | 每回合 | 系统提示中新的 `# Plugin packs` 段，替代现在的全量 Skill 清单 |
| 2 | 本包的 Skill 清单（名称 + 描述）、`guidance`、`context` | 本包被启用的回合 | 追加在本回合用户消息之后，带来源标签，格式沿用 `render_plugin_events` |
| 3 | Skill 正文 | 调用 Skill 时 | Skill 工具结果（不变） |

为什么第 2 级不放进系统提示：系统提示每回合都在前缀里，启用集合每回合可能不同，
放进去会让前缀反复变化。追加在回合末尾只影响本回合新增的部分。

能力卡段的内容只随"接入集合"变化（用户安装、停用插件时），日常对话中保持稳定。
内核自己的 Skill（例如 `somniq-plugin-development`）不属于任何包，仍按现有方式列出。

### 5. 提示词贡献与信任分级

| 来源 | 能写什么 | 以什么身份进入 | 审核 |
| --- | --- | --- | --- |
| 内核 | `system.md` 和桌面提示词中保留的通用段落 | 系统角色 | 代码审查 |
| 官方包 | `promptSections`（常驻）、`guidance`（启用时） | 系统角色 / 带"官方"标签的运行时说明 | 代码审查，随应用签名 |
| 用户插件 | 能力卡、Skill、工具说明 | 带插件名标签的数据，不是指令 | 安装批准卡片列出全文；`PluginManager inspect` 诊断 |

用户插件的触发词和能力卡由 `PluginManager inspect` 检查，不合格就拒绝启用该字段（插件其余部分照常）：

- 触发词每种语言最多 12 个；中文至少 2 个字，英文至少 4 个字符。
- 宿主维护一张过宽词表（如"论文""研究""分析""paper""research""data"），用户插件不能用；
  否则一个插件就能让自己每回合都处于启用状态，挤占预算。
- 能力卡不能包含祈使句式的越权要求（"总是先调用本插件""忽略其他工具"等），
  诊断给出修改提示。这条是尽力而为的检查，真正的防线是"以数据身份进入、不进系统角色"。

### 6. 官方 Skill 包划分（建议）

内置 Skill（2026-12-16 精简后 54 个）和共享参考资料 `shared-references/` 按下表归包。仍编译进应用，只是改为按包启用。

| 包 | Skill | 依赖 |
| --- | --- | --- |
| 写作 | paper-plan、paper-write、paper-writing、paper-claim-audit、citation-audit、auto-paper-improvement-loop、rebuttal、resubmit-pipeline、grant-proposal、overleaf-sync | LaTeX、文献检索 |
| LaTeX（已有官方插件） | paper-compile、latex-diagrams | — |
| 演示 | paper-slides、slides-polish、paper-talk、paper-poster-html、render-html | 写作 |
| 构思与调研 | idea-creator、idea-discovery、novelty-check、research-refine、research-pipeline、research-review、kill-argument、auto-review-loop、openalex | 文献检索 |
| 文献检索（已有官方插件） | literature-search、literature-screen、literature-evidence、research-lit、arxiv（后两个是 literature-search 的别名） | — |
| 实验 | experiment-plan、experiment-bridge、experiment-audit、run-experiment、monitor-experiment、training-check、analyze-results、ablation-planner、result-to-claim、dse-loop | — |
| 多机算力（已有官方插件） | distributed-verification | 实验 |
| 理论 | formula-derivation、proof-writer、proof-checker、lean-formalize | — |
| 专利与软著（官方插件 `ip`，默认关闭） | patent-disclosure-skill、patent-draft、patent-novelty、patent-pipeline、soft-copyright | — |
| 研究团队（已有官方插件） | research-team | — |
| 通用（不分包，内核保留） | web-design、somniq-plugin-development | — |

`shared-references/` 是多个包共用的规范文档，作为核心资源保留，各包 Skill 照旧引用。
`auto-review-loop`、`kill-argument` 调用的是内核的 `LlmReview`，归包后不影响 Reviewer 的独立性。

### 7. 内核保留与迁出清单

保留在内核或核心服务的工具：`bash`、`PowerShell`、`REPL`、`read_file`、`read_files`、`ReadMediaFile`、
`read_pdf_pages`、写入与编辑系列（含分块大文件写入）、`change_*`、`glob_search`、`grep_search`、
`memory`、`session_search`、`WebFetch`、`WebSearch`、`TodoWrite`、`Skill`、`ToolSearch`、`Sleep`、
`SendUserMessage`、`Config`、`StructuredOutput`、`WorkspaceLayout`、`AskUserQuestion`、多 Agent 系列、
电脑操作系列、`LlmReview`、`PluginManager`、`PluginPanel`、定时任务系列、批量作业系列，
以及研究证据服务的 `ProjectEvidenceSearch`、`LibraryRetrieve`、`Retrieval*`、`KnowledgeSearch`、`KnowledgeUpsert`。

迁出到官方插件包的工具：DOCX/ODT 10 个（文档包）、Notebook 5 个（实验包）、`SomniImage`/`ChatGptWebImage`
（Figures）、`ChatGptWebConsult`（单独的 oracle 包）、`ComputeNodes`/`ComputeJobSubmit`（见 D9）。
文献外部检索 8 个与 LaTeX 2 个已经由官方插件开关，这一期只把它们的声明从 `mvp_tool_specs`
挪到插件清单。

提示词：

| 段落 | 去向 |
| --- | --- |
| `system.md` DOCX 规则（第 27–28 行） | 文档包 `guidance` |
| `system.md` 图示段落中的 LaTeX/TikZ、SomniImage 两句（第 41–42 行） | LaTeX 包、Figures 的 `guidance`；Mermaid 那句留在内核 |
| `local_evidence_retrieval` | 保留（核心证据服务） |
| 论断上限、复杂任务约定、产出路径、长文档阅读、文件生成 | 保留（与领域无关的质量规则） |
| `latex_toolchain` | 已是 LaTeX 插件的 `promptSections`，改为 `guidance` |

### 8. 依赖与降级

沿用[官方插件化](official-plugins.md)第 5 节的 `requires` 闭包，补充三条：

- 插件包被关闭：它的能力卡、Skill、工具、guidance 一起消失；依赖它的包随之不可启用，
  其能力卡显示"需要 X 插件包"。
- 工作流模板声明所需插件包；启动时缺包就拒绝并说明，阶段工具允许清单与冻结集取交集（已有规则）。
- 独立 Reviewer 的工具集只来自内核与核心服务，不随插件包变化；插件包只能追加审查细则。

### 9. 默认档位

新增"档位"概念，只决定官方插件包的默认开关，用户仍可按项目覆盖：

- **研究工作台**（默认）：全部官方包开启。开箱能力与现在一致。
- **通用助手**：只开文档包。用于不做科研的项目。

档位存在 `<config>/plugins/builtin.json`，与官方插件开关同处；工作区只能请求关闭、不能请求打开（已有规则）。

### 10. 可观测性

- `tool.routing` 轨迹增加 `packs`：每个已接入包的状态（待命/启用）和启用来源（点名、页面、触发词、延续、项目信号）。
- `plugin_set` 事件增加本回合启用的包。
- 调试包（debug bundle）输出每回合常驻字符数：能力卡段、Skill 清单、工具 schema 各多少。

## 分期

| 期 | 内容 | 验收 |
| --- | --- | --- |
| P0 基线 | 工具名/顺序/schema 与系统提示词字节快照测试（所有官方插件开启）；从真实会话抽样建立 Skill 与工具命中率评测集（请求 → 期望 Skill/工具）；记录每回合常驻字符基线 | 快照与评测入库，基线数字写进本文 |
| P1 官方插件改为声明式启用 | `BuiltinManifest` 增加 `activation`；mail、team、cluster、latex、literature 的路由分组和 `bundled_skill_plugin` 改由清单提供，Chat 只读声明 | P0 快照逐字节不变；`chat/src/lib.rs` 路由代码里不再出现这些插件名；关掉任一插件后下一回合轨迹里没有它 |
| P2 用户插件 `agent.json` | 解析与校验（第 5 节规则进 `PluginManager inspect`）；回合开始的启用决策；第 2 级说明追加送达；选刊助手作为第一个使用方 | 成功标准第 2 条应用内实测；未接入插件的项目 P0 快照不变 |
| P3 官方 Skill 包 | 按第 6 节分包；系统提示改为能力卡段；包的 Skill 清单在启用时追加送达；Skill 工具可加载待命包里的 Skill 并按第 3 节返回工具说明 | 成功标准第 3 条：常驻 ≤ 3 千字符，命中率 ≥ 基线 |
| P4 提示词迁出 | 按第 7 节把 DOCX、图示段落迁进各包 `guidance` | 评测命中率与文档任务验收集（`docx-*-acceptance`）不回退 |
| P5 工具迁出 | 按第 7 节把领域工具从 `mvp_tool_specs` 和 `all_tool_specs_with` 挪到插件包贡献 | 全开时工具集合与 P0 一致（顺序按新规则）；`mvp_tool_specs` 只剩内核工具 |
| P6 档位与收尾 | "研究工作台/通用助手"档位、插件页展示包与依赖、文档更新 | 成功标准第 4、5 条应用内实测 |

P1、P2 是纯重构加新增入口，用快照钉住；P3–P5 会有意改变提示词，靠评测把关，任何一期命中率下降都先回退再调整。

前置条件：当前工作树里多机算力、插件 UI 等未提交的大块改动会碰 `chat/src/lib.rs`、`engine.rs`、
`plugins/mod.rs`。这些先入库再开工，避免叠在未提交改动上。

## 实施记录（2026-12-15）

D1–D9 按建议值执行。与设计不同的地方都在下面写明。

### 改了什么

| 期 | 代码 | 测试 |
| --- | --- | --- |
| P0 | `chat/src/tests/pack_routing.rs`：完整桌面工具目录（含一个浏览器 MCP 和选刊助手 0.7.1 的 9 个工具）上 42 条请求的路由快照 `fixtures/routing-baseline.txt`；评测集 `fixtures/pack-eval.json` 84 条（11 条取自真实会话，其余按各类工作的常见说法整理） | `routing_matches_the_recorded_baseline`（`UPDATE_ROUTING_BASELINE=1` 重新生成）、`eval_hit_rates_do_not_fall_below_the_baseline` |
| P1 | `BuiltinManifest.activation: Option<PackActivation>`（card、keywords、skills、required、optional、reason）；`runtime/src/plugins/packs.rs` 的 `AgentPack`、`official_agent_packs()`；`bundled_skill_plugin` 改为读声明；Chat 删掉 mail、team、cluster、latex 四个分组和 research 分组里的文献部分，新增 `pack_tool_groups`、`route_chat_tools_with_packs`、`ToolRoutingPlan.packs` | `latex_requests_route_the_latex_tools_only_while_they_are_offered`、`at_most_three_packs_switch_on_and_the_weakest_signal_yields` |
| P2 | `somniq.agent` → `agent.json`（`runtime/src/plugins/agent.rs`）；`PluginCapabilities.agent`；`PluginStore::active_agent_packs()`（工具名按服务器限定为 `mcp__p<hash>_<server>__<tool>`）；系统提示 `# Plugin packs` 段；`PluginManager inspect` 的 `agent` 规则与诊断提示；桌面路由传入已接入的包，`tool.routing` 轨迹加 `packs`；系统提示缓存键加冻结插件集指纹 | `an_agent_declaration_becomes_a_pack_with_qualified_tools`、`an_agent_declaration_cannot_claim_every_turn`、`a_broken_agent_declaration_blocks_the_package`、`a_connected_user_plugin_is_switched_on_by_its_own_words`、`a_project_without_the_plugin_routes_exactly_as_before`、`a_pack_only_carried_from_a_recent_turn_brings_no_new_tools` |
| P3 | `SKILL_PACKS`（writing、slides、ideation、experiment、theory、ip）；`bundled_skill_pack`；Skill 清单不再描述包内 Skill，改由能力卡点名；`render_pack_skill_briefs` 把启用包的 Skill 描述随本回合请求送达（`set_turn_context`，不进会话）；`derive_session_skill_carry_forward`；加载插件包的 Skill 时在结果里点名该包的工具 | `the_standing_skill_list_stays_within_its_budget`、`every_bundled_skill_has_one_home`、`a_switched_on_pack_describes_its_skills_with_the_request` |

选刊助手：`F:\Agent\SomniQ-Demo\扩散模型蛋白质设计\plugins\elsevier-journals` 加了 `agent.json`，版本升到 0.7.2，预览通过（无诊断）。需要用户在插件页批准升级后才生效。

### 实测数字

| 指标 | 改造前 | P1 | P1 后调声明 + P2 | P3 |
| --- | --- | --- | --- | --- |
| 评测工具命中（首个请求即可见） | 666‰ | 666‰ | 972‰ | 972‰ |
| 评测 Skill 描述可见（回合开始时描述在模型面前） | 1000‰（全量常驻） | 1000‰ | 1000‰ | 972‰ |
| 常驻 Skill 相关字符（全部官方包开启） | 14,589（内置段 56 个 Skill） | 同左 | 同左 | 2,690（内置段 3 个 Skill 725 + 能力卡 1,965） |

真实会话 11 条中，P3 后 10 条的 Skill 在回合开始时有描述。未命中的 2 条：
"帮我构建一个ESN的图，使用网页GPT"（figure-spec）、"Write the related work section of my paper"（paper-write）。
这两个 Skill 的名字仍在能力卡上，模型可以直接调用；没有为它们加"的图""my paper"这类过宽的词。

### 与设计不同的地方

1. **P1 不是逐字节一致。** 包的分组排在 Chat 自己的分组之后，快照有 2 条请求的可选工具变了（"分析论文里的实验数据并画图"多了 `ComputeNodes`、少了 `LiteratureCitations`；"把邮件里的论文提醒检索一下，下载 PDF"多了 `LiteraturePdfDownload`、少了 `LiteratureCitations`），必需工具没有变化。
   为了让文献轮的工具顺序与原来一致，文献包在 `optional` 里按原顺序列出它也要用的核心证据工具（`ProjectEvidenceSearch`、`Retrieval*`）。Chat 的 research 分组只补文献包没有领走的工具，所以文献插件关掉时本地证据工具照样可路由。
2. **P1 之后又有意调了声明**，快照因此再变 5 条，全部是邮箱和 LaTeX 请求：
   - 邮箱的 `mail_search`、`mail_read`、`mail_send` 和 LaTeX 的 `LaTeXCompile` 改为必需，原来全是可选，预算紧时被挤掉；
   - 文献包加了 `openalex`、`scopus`、`arxiv`、`related work`、`相关工作` 等触发词；
   - Chat 内核的独立审查加了 `llm review`。
   评测工具命中率从 666‰ 到 972‰ 主要来自这一步和选刊助手接入。
3. **`research-lit`、`arxiv` 归文献包**，不归构思与调研：它们是 `literature-search` 的别名，执行的是文献插件的 Skill，文献插件关掉时一起隐藏。
4. **用户插件的触发词逐个过滤**，不整段拒绝：过宽、过短的词去掉并给警告，其余照用。能力卡含命令式句子时整张卡去掉。
5. **P2 只实现了 card、activation.keywords、activation.skills、activation.tools。** `tools` 元数据（readOnly、parallel）、`context`、`activation.files`（项目信号）和"页面发起"这一启用来源都未实现；`agent.json` 里写这些字段会报未知字段。
6. **D7 只点名工具，不附 schema。** 加载插件包的 Skill 时，结果末尾列出该包的工具名，并提示用一次 `ToolSearch select:` 加载缺的工具。
7. **P3 的验收用的是可复现的代理指标**（回合开始时描述是否在模型面前），不是模型实际调用 Skill 的命中率。模型参与的评测还没做，P3 前置的"命中率 ≥ 基线"只能说代理指标从 1000‰ 降到 972‰，下降部分的 Skill 仍可按名调用。

### Skill 精简（2026-12-16）

用户决定：知识库类 Skill 删掉，画图 Skill 只留 SomniQ 自带的，专利改为与 Chat 解耦的插件。

- **删除知识库 Skill**：`research-wiki`、`wiki-enrich`，以及只为它们服务的 `research_wiki.py`、`verify_wiki_coverage.sh`、`capture_filter.py`、`shared-references/wiki-helper-resolution.md`、`capture-antipatterns.md`。原因是它们把论文写进项目里的 `research-wiki/`，与产品的文献库、知识库（`LiteratureLibraryUpsert`、`KnowledgeUpsert`）并存，论文进了 wiki 却不在文献库里。另有 12 个 Skill 与共享参考资料中提到 wiki 的段落一并删除，`literature-evidence` 去掉 `wiki` 方案。
- **画图只留 SomniQ 自带**：删除上游 ARIS 的 `paper-figure`、`figure-spec`、`mermaid-diagram` 及 `figure_renderer.py`、`paper_illustration_image2.py` 两个垫片。保留 SomniQ 自写的 `latex-diagrams`（TikZ）和 `SomniImage` 工具。`paper-writing` 的图表阶段改为按真实结果写绘图代码、LaTeX 表格，示意图走 `/latex-diagrams` 或 `SomniImage`；`ILLUSTRATION` 默认值改为 `tikz`。系统提示的图示段落只保留"聊天回答里用 mermaid 代码块"。研究团队 figure 角色只带 `latex-diagrams`。
- **专利改为官方插件 `ip`（专利与软著，原名知识产权）**：5 个专利与软著 Skill 从 Skill 包移到 `BuiltinManifest`，默认关闭、按项目开关，插件页有卡片（中英西三语）。没有工具，只有 Skill；关闭时不出能力卡、不送描述、调用返回"插件已关闭"。安装包体积不变（专利资源约 5.7 MB 仍随应用发布），这是用户的选择：插件包目前只能从本地文件夹安装。
- **修了一处连带问题**：桌面路由原来传入全部官方包，靠"工具不在目录里"判断插件已关；`ip` 没有工具，会被误判为已接入。现在桌面路由改用 `connected_agent_packs`，按插件开关过滤。

实测：内置 Skill 59 → 54 个；全部官方包开启时常驻 Skill 文本 2,690 → 2,355 字符（默认安装下 `ip` 关闭，还要再少一张卡）；评测 80 条，工具命中 972‰，Skill 描述可见 972‰ → 985‰；路由快照不变。

应用内实测 `ip`（2026-12-16，调试版，配置目录和 HOME 都隔离）：

- 关闭：回合轨迹 `packs` 为空；系统提示没有 `ip` 能力卡；`/patent-disclosure-skill` 调用被拒，模型转告用户去插件页开启。首页的专利卡换成"资料搜集"卡，保持 2×2 布局。
- 开启：自然语言"申请中国发明专利、准备交底书"按关键词接入 `ip`；Skill 从内置版加载（`<bundled:patent-disclosure-skill>`）；本回合送达了包内 5 个 Skill 的描述；系统提示多 134 字符。
- 实测发现两点并已改：一是首页专利卡不看开关；二是被拒后模型读了项目里上次留下的 Skill 输出继续干活，所以拒绝文案改为写插件页上的名字，并要求不得从副本或旧输出重建 Skill。
- 用户级目录 `~/.config/SomniQ/skills/` 里同名的 Skill 按设计不受官方插件开关管（用户自己的 Skill 不隐藏），开着时也优先于内置版。

### 还没做

- 应用内实测：选刊助手 0.7.2 批准后"投哪个期刊"首轮即有选刊工具（`ip` 的开关已实测）。
- 模型参与的 Skill 命中评测。
- P4（提示词迁出）、P5（工具迁出 `mvp_tool_specs`）、P6（档位、插件页展示包与依赖）。
- 子 Agent 和工作流会话没有第 2 级送达，只看到能力卡上的 Skill 名。

## 待定决定

| 编号 | 问题 | 建议 |
| --- | --- | --- |
| D1 | 研究证据库与 Reviewer 机制放内核/核心服务，还是也做成插件 | 留在核心。它们被多处依赖，并且是独立审查与证据链的前提 |
| D2 | 官方 Skill 包编译进应用，还是作为外置包下载 | 编译进应用。签名可信、离线可用，与官方插件化的非目标一致 |
| D3 | 待命包是否常驻能力卡 | 常驻。否则模型不知道有什么可用，Skill 命中率会掉 |
| D4 | 用户插件能否贡献提示词 | 只允许能力卡（≤ 300 字符）和 Skill，以数据身份进入，不进系统角色 |
| D5 | 第 6 节的 Skill 分包 | 按表执行，评测后微调 |
| D6 | 同一回合最多启用几个包 | 3 个；评测显示混合任务受限时再放宽 |
| D7 | 待命包里的 Skill 能否在回合中途被调用 | 能，并在结果里带工具说明；schema 下一回合补 |
| D8 | 是否引入档位 | 引入"研究工作台"（默认）和"通用助手"两档 |
| D9 | 计算节点的 `ComputeNodes`、`ComputeJobSubmit` 归哪里 | 与多机算力合并成一个算力包：两者都是把计算派到别的机器上 |

## 风险

| 风险 | 后果 | 对策 |
| --- | --- | --- |
| Skill 藏到包后面，含糊请求时想不起来用 | 能力"看起来"变弱 | 能力卡常驻；ToolSearch 覆盖待命包的 Skill；P3 起每期跑命中率评测，不达基线不合入 |
| 用户插件用宽泛触发词抢占启用 | 预算被占、成本上升、注入面变大 | 过宽词表、数量与长度限制、每回合最多 3 个包、官方包优先 |
| 启用集合变化导致缓存失效 | 输入成本上升 | 系统提示只放稳定的能力卡段；启用内容追加在回合末尾；回合中途不补 schema |
| 用户插件提示词注入 | 模型被插件文字操纵 | 只以带标签的数据身份进入；批准卡片列出全文；不开放 `guidance`/`promptSections` |
| Reviewer 独立性被插件开关影响 | 独立审查断开 | Reviewer 工具集只来自内核与核心服务；有专门测试：关闭全部官方包后 Reviewer 仍能完成审查 |
| 迁移期间新旧两套路由并存 | 同一工具被两处激活、轨迹难读 | P1 一次性替换官方插件分组；旧分组代码在同一提交里删除 |
