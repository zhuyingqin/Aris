# 长任务与批量任务：问题审查与核心方案

状态：P0、P1 已实现，未提交，未应用内实测（2026-11-28）；P2–P3 为提案，待批准
相关：`goal-mode-github-survey.md`、`goal-mode-openhands-build-plan.md`、`work-task-runtime-implementation-plan.md`、`plugin-ui-ai-authoring.md`

## 普通 Chat 执行策略更新（2026-12-26）

下文原始排查中的 40 次迭代、20 分钟是历史默认值。针对调试包 `conversation-debug-323`，当前策略如下：

- 普通 Chat 没有默认的回合请求数或墙钟上限。`ARIS_MAX_TURN_ITERATIONS`、`ARIS_MAX_TURN_SECONDS` 为可选硬预算，未设置或 `0` 表示关闭；显式预算仍保留一次预警和受限交付。后台 Work Task、工作流、独立审查和单工具超时仍走各自策略。
- `turn.progress` 只记录进度：每 40 个成功模型步骤或 20 分钟后，在下一次循环检查，网络失败重试不算成功步骤。它不是 `context.checkpoint`，不会切换到收尾、禁用新工具或关闭未完成计划检查。
- 停滞按连续工具批次判断，不按总调用数判断。没有新成功证据时，第 3 批提醒换策略，第 8 批要求诊断，第 16 批暂停；若连续 6 批都被证据守卫整批拒绝则提前暂停。新证据重置窗口；只改计划、查工具、变换错误文本不算进展。反复轮询仍在运行的后台作业只暂停轮询，不取消作业。
- 移除普通检索总计 32 次和计划续做 8 次上限。保留特定论文识别的候选集冻结、重复来源保护和无新增进展不重复询问的规则。单条回答的截断续写仍有独立保护。裸“继续”从当前历史及压缩归档查找最新计划，清空过的计划不会复活。
- 最终交付只取最后正文和明确的截断续写，不拼接先前草稿。`completed`、`needs_continuation`、`budget_limited`、`blocked` 分开传递；未交付不触发成功通知、自动插件续做或任务提交。修订沿用父任务剩余预算，独立审查不变。
- 用量按供应商实际返回的每次请求记账，不依赖回合成功。工具意图与批次结果分别增量落盘，压缩或所有权变化时重新校验，结束后刷新索引。停止后以最新磁盘会话为准，前端恢复只补缺失回合；调试导出以同一锁下冻结的事件和清单为准。
- 新预算指令和进度提醒只投递给当前请求，不写成用户历史。旧版保存的固定收尾消息和预算提示在请求投影、摘要构建时隔离，实际审计历史与工具调用关系保留。
- 取消、审批、检索保护、压缩与既有 Todo 续做仍独立运行。去掉普通回合默认预算不代表持久化目标会在用户离开或重启后自行恢复。

## 1. 起因与证据（历史排查，旧阈值不代表当前策略）

用户在 Chat 里让 Agent 给 Elsevier 期刊插件补"审稿周期"数据，涉及约 3,500 本期刊。导出的调试包 `conversation-debug-134` 显示：

| 指标 | 数值 |
| --- | --- |
| 模型调用 | 134 次（其中失败 1 次） |
| 输入 token | 419 万，另有 1,242 万缓存读取 |
| 模型实际工作时间 | 约 1.9 小时，会话跨度约 15.7 小时 |
| 自动压缩与检查点 | 9 次：上下文增长 6 次、时长到点 3 次 |
| "继续未完成任务"自动续跑 | 5 次，大多没有新进展，只是复述"被拦、额度已用完" |
| 外部检索 | WebSearch 56 次，WebFetch 17 次 |
| 成果 | 写入 33 本；另有 11 本已核实，但交付检查点恰好落在写入之前，没写进去 |

结果是：约 0.6 本期刊 / 次模型调用，最后一批已核实的数据还丢了。Agent 本身没有拒绝工作：它写了遵守规则的爬虫，也试了真实 Chrome，两者都被站点 403 拒绝；之后它一直被运行时的各种上限切碎。

## 2. 审查：会打断、限制或自动续跑工作的机制

下表由代码审查得出（文件与行号截至 2026-11-28 工作区），只列与长任务、批量任务相关的部分。

| 机制 | 位置 | 默认值 | 计的是 | 触发后 |
| --- | --- | --- | --- | --- |
| 回合迭代上限 | `crates/runtime/src/conversation.rs:39-49` | Chat 40；后台任务/工作流 300（`ARIS_*_MAX_TURN_ITERATIONS`） | 每次模型请求，重试、续跑提示都算 | 进入交付检查点 |
| 回合时长上限 | 同上 `:44`、`:3577` | Chat 20 分钟；后台 2 小时 | 墙钟时间，等用户回答、等权限也算 | 同上 |
| 交付检查点 | `conversation.rs:52-55`、`:1369-1410`、`:1650-1672` | 最多再请求 2 次 | — | **所有工具一律拒绝**，包括写文件、TodoWrite、插件写入；只剩文字交付 |
| 未完成计划自动续跑 | `crates/runtime/src/task_plan.rs:12`、`:62-79`、`:153` | 每回合最多 8 次 | **任何一次成功的工具调用**都会重新武装，重读同一个文件也算 | 插入"继续未完成任务"提示 |
| 输出截断续写 / 空回复提示 | `conversation.rs:87`、`:125` | 8 次 / 2 次 | 次数 | 用完则回合失败或以占位文本结束 |
| 证据新颖度守卫 | `crates/runtime/src/evidence_ledger.rs:18-22`、`:164-217` | 连续 4 次无新证据提醒，6 次拦截 | **进展**：输出指纹是否新 | 提醒或拦截；不会延长任何预算 |
| 工具失败重复 | `crates/runtime/src/tool_recovery.rs:9` | 同一失败请求 2 次 | 次数 | 提示换方法 |
| 主线检查 | `crates/runtime/src/focus_trace.rs:23-32` | 30 次工具调用 | 次数 | 仅提醒 |
| 检索总上限 | `crates/runtime/src/retrieval_guard.rs:45`、`:644-650` | 每回合 32 次，无环境变量覆盖 | **尝试**，失败的也算；含网址的 shell 命令也算 | 此后所有外部检索被拒，并要求"现在就作答" |
| 检索探索上限 | 同上 `:37` | 12 次（仅候选筛选类回合） | 次数 | 封存候选集 |
| 同 URL 重复抓取 | 同上 `:46` | 每回合 2 次 | 次数 | 拒绝 |
| 子 agent | `crates/runtime/src/agent_control.rs:57-63`；`desktop/src-tauri/src/collaboration.rs:243-274` | 同时最多 2 个、深度 1；单个 1–16 次迭代、10–600 秒 | 存活数 | 槽位只在会话结束或删除对话时释放，**一个对话一生只能开 2 个**；到时间是**中断**而不是交付 |
| 委派提示词 | `crates/tools/src/collaboration.rs:42` | "at most two read-only child agents" | — | 与代码上限重复 |
| 独立审查修订 | `desktop/src-tauri/src/engine.rs:7287` | 2 轮 | — | 每轮重新给一份完整的回合预算和检索预算 |
| 后台任务 | `desktop/src-tauri/src/work_task/` | 每项目并发 2；一次运行 = 一个自主回合 | — | 因检查点结束的运行进入 Review，**不能续跑**（`model.rs:133` 只允许 Paused/Interrupted/Failed）；没有条目清单与游标 |
| 综述工作流批次账本 | `crates/runtime/src/review_workflow.rs:460-484` | — | — | 唯一自带"批次 + 断点续跑"的实现，但写死在综述模板里，且只读 |

### 机制之间的冲突

1. **检查点可能落在"核实"与"写入"之间。** 检查点只在循环顶部判断，刚核实完的下一步写入就被拒绝。本次 11 本数据就是这样丢的。
2. **续跑提示与检索封顶互相矛盾。** 第 32 次检索后，模型被告知"现在作答"；而计划检查又说"继续剩下的工作"。本地读文件会重新武装续跑，外部调用却全被拒，于是空转。
3. **续跑提示消耗迭代预算。** 每次续跑、重试都算一次迭代，空转会把回合推向检查点。
4. **审查修订重置预算。** 一条用户消息最多可跑约 3 × 42 次执行请求，中间没有任何进展度量。
5. **只有一个守卫看进展。** 证据新颖度守卫是唯一看"有没有新东西"的；其余都数次数，而且没有任何机制统计"写进去了多少条结果"。

## 3. 根因

审查下来，这类问题有一个共同根源：**SomniQ 只有一种执行形态，就是一次对话回合。** 所有守卫都是为"回答一个问题、做一次综述"设计的，目的是让模型收敛、别打转，这对普通对话是对的。批量任务和长任务被硬塞进同一个形态，于是：

1. **数的是尝试，不是进展。** 3,500 条互不相同的查询被当成"同一件事反复搜"。
2. **到点就禁止所有工具。** 已经核实的成果写不进去。smolagents 和 CrewAI 有同样的问题（到点后只做一次不带工具的最终回答）。
3. **进度只活在对话里。** 没有条目账本，"做到哪了"只能靠模型读聊天记录和 TodoWrite 文本；续跑提示也只能盲目地说"继续"。
4. **多个守卫各自为政。** 检查点、计划续跑、检索封顶、证据守卫分别向模型发出指令，没有统一的仲裁者，指令之间会冲突。
5. **并行上限写死，而且会泄漏。** 2 个子 agent，完成后也不释放槽位。
6. **外部拒绝不是一等状态。** 403 只是一次失败计数，模型自己去找替代路径（本次是搜索引擎摘录、网页存档），这本应由用户的规则决定。

## 4. 开源方案怎么处理同类问题

以下来自对固定提交源码和官方文档的调研（2026-11-28）。其中 Codex 作业常量、SWE-agent 自动提交、OpenHands 卡死检测配置三处已对照源码抽查。

| 问题 | 开源做法 | 来源 |
| --- | --- | --- |
| 批量工作谁来驱动 | Claude Code Workflows：脚本决定下一步跑什么，`pipeline()` 对每个条目起一个 agent；单次调用最多 4,096 条，每次运行最多 1,000 个 agent，默认同时 16 个；重新启动时，已完成的 agent 直接返回保存的结果 | [workflows](https://code.claude.com/docs/en/workflows) |
| | LangGraph `Send` 做 map-reduce，`max_concurrency` 由运行时强制；检查点按 super-step 保存，失败步骤之外的结果保留为 pending writes，恢复时不重跑 | [_config.py](https://github.com/langchain-ai/langgraph/blob/3e3dbd42c5329dd404669ccd923c005c814bee3a/libs/langgraph/langgraph/_internal/_config.py#L210-L221)、[checkpointers](https://docs.langchain.com/oss/python/langgraph/checkpointers) |
| | Codex 曾有 `spawn_agents_on_csv`：每行一个 worker，SQLite 存条目状态，默认并发 16、上限 64，单条 30 分钟超时，没调用结果上报的 worker 记为失败，重启时恢复卡在 running 的条目。2026-07 已移除（PR #34413，未说明原因） | [agent_jobs.rs](https://github.com/openai/codex/blob/rust-v0.120.0/codex-rs/core/src/tools/handlers/agent_jobs.rs#L39-L43)、[PR](https://github.com/openai/codex/pull/34413) |
| | SWE-agent `run-batch`：已有 exit_status 的条目直接跳过，不完整的删掉重做 | [run_batch.py](https://github.com/SWE-agent/SWE-agent/blob/3ea751c087f32b16e039a2233dd6eefecef325d5/sweagent/run/run_batch.py#L376-L404) |
| 预算耗尽时保住成果 | SWE-agent：超预算、超上下文、超时时，由**框架自己**提交补丁，不依赖模型再做一步 | [agents.py](https://github.com/SWE-agent/SWE-agent/blob/3ea751c087f32b16e039a2233dd6eefecef325d5/sweagent/agent/agents.py#L823-L850) |
| | LangChain `ToolCallLimitMiddleware` 默认 `exit_behavior='continue'`：只拦被限的那个工具，其余照常 | [middleware](https://docs.langchain.com/oss/python/langchain/middleware/built-in) |
| | LangGraph `RemainingSteps` / `IsLastStep`：让图在上限前主动转去保存或收尾 | [is_last_step.py](https://github.com/langchain-ai/langgraph/blob/3e3dbd42c5329dd404669ccd923c005c814bee3a/libs/langgraph/langgraph/managed/is_last_step.py) |
| | Codex `rollout_budget`：按剩余额度分档提醒，耗尽后只停止新工作，已在生成的回复保留 | [rollout_budget.rs](https://github.com/openai/codex/blob/065e18b04021008e2e7d504db8dc50275f589f73/codex-rs/core/src/rollout_budget.rs#L155-L163) |
| 判断卡住 | OpenHands `StuckDetector`：**同一动作且同一观察结果**重复 4 次才算卡住；结果变了就不算；先提醒一次，再标记 STUCK；恢复时重开检测窗口 | [stuck_detector.py](https://github.com/OpenHands/software-agent-sdk/blob/9a7967c029ced122953677112815438975011a86/openhands-sdk/openhands/sdk/conversation/stuck_detector.py#L27-L36) |
| | Scrapy `CLOSESPIDER_TIMEOUT_NO_ITEM` / `CLOSESPIDER_PAGECOUNT_NO_ITEM`：一段时间或若干页**没有新条目**才停 | [extensions](https://docs.scrapy.org/en/2.19/topics/extensions.html) |
| 并发上限 | 均在代码里强制，并告诉模型不要重试：Claude Code 子 agent 默认 20 个、深度 3；Codex V2 每会话 4 个（含主线程）、深度 1 | [sub-agents](https://code.claude.com/docs/en/sub-agents)、[codex config](https://github.com/openai/codex/blob/065e18b04021008e2e7d504db8dc50275f589f73/codex-rs/core/src/config/mod.rs#L284-L294) |
| 断点续跑 | Anthropic 长任务指南：首个会话写 `feature_list.json`，每项初始 `passes:false`；后续会话一次做一项，只改该字段。用 JSON 是因为模型较少误改它 | [effective harnesses](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents) |
| | Temporal：外部调用做成幂等的 Activity，重放时不再执行已完成的部分 | [activity-definition](https://docs.temporal.io/activity-definition) |
| 礼貌抓取 | Scrapy 新项目模板：`ROBOTSTXT_OBEY=True`、每域并发 1、间隔 1 秒；403 不重试；AutoThrottle 不因出错而加速 | [settings.py.tmpl](https://github.com/scrapy/scrapy/blob/2.19.0/scrapy/templates/project/module/settings.py.tmpl)、[default_settings.py](https://github.com/scrapy/scrapy/blob/2.19.0/scrapy/settings/default_settings.py#L545-L547) |

可以归纳出三条共识：

1. **批量工作由宿主驱动，而不是由模型一轮轮推进。** 模型负责规划和处理单个条目；"下一个做什么、做到哪了、要不要停"由运行时根据持久状态决定。
2. **成果由框架落盘，不依赖模型还有余力。** 每个条目一完成就保存，预算耗尽只是停止新工作。
3. **停机看进展，而不是看次数。** "一段时间没有新条目""同一动作且同一结果反复出现"才是卡住；不同条目的不同查询不是打转。

另一个教训：Codex 做过 CSV 批量作业，后来移除了。我们应建在已有的后台任务看板和工作流账本上，不要另起一套难维护的子系统。

## 5. 核心方案：作业（Job）＝ 条目账本 ＋ 宿主驱动的逐条循环 ＋ 按进展停机

### 5.1 思路

把"对很多个条目做同一件事"从对话回合里拿出来，变成一个**作业**：

- **模型负责规划**：从对话里明确要处理哪些条目、对每个条目做什么、结果是什么结构、写到哪里。这一步在普通对话回合里完成，并通过确认卡片交给用户审阅。
- **运行时负责执行**：逐条（或小批）调起一个**短小、上下文干净**的模型调用来处理一个条目。结果由运行时校验结构后**立即写入**目标位置，再更新账本。
- **停不停由运行时按进展决定**，不由模型数次数。

这样，每个条目都在一个小回合里完成，不会碰到 40 次迭代、20 分钟、32 次检索这些为对话设计的上限；也不会因为某次检查点而丢失已核实的成果。

### 5.2 数据模型

存放在仓库之外，与后台任务看板的存储方式一致（`<config>/desktop-runtime/jobs/<project-id>/<job-id>.sqlite`）：

```text
JobSpec
  id, title, createdBy(sessionId), revision
  items: 条目来源（插件工具的输出、文件、或模型给出的列表），每条有稳定 key
  instruction: 每个条目的处理说明（模板，含 {{item}}）
  output: JSON Schema（条目结果的结构）
  sink: 写入方式（插件 MCP 工具，如 elsevier_journal_record；或项目内文件）
  tools: 条目工作者可用的工具白名单（默认只读 + 检索）
  limits: 每条目迭代/时长；作业总 token/时长；并发数
  stopPolicy: 见 5.4
  sourcePolicy: 外部来源规则（遵守 robots.txt、被拒即停、每站点最小间隔；是否允许搜索摘录等）
  review: 抽样比例（独立 Reviewer 复核）

JobItem
  key, status: todo | running | done | empty | failed | refused | skipped
  attempts, runSeq（代际，迟到结果丢弃）, leaseUntil
  result（通过 Schema 校验）、sourceKind（official | search_snippet | archive | user）
  evidence（来源 URL、摘录）、error、updatedAt
```

`empty` 表示"查过了，确实没有"。它与 `failed`（出错，可重试）和 `refused`（外部拒绝，不重试）分开，这样"没有的就不管"有明确的落点，也不会被反复重做。

### 5.3 执行循环（运行时，`crates/runtime`）

1. 按并发上限领取 `todo` 条目：写入 `running`、`runSeq`、租约。
2. 为每个条目建一个短回合：系统提示词 + 处理说明 + 条目，没有之前的对话历史。上限默认 8 次迭代、3 分钟，检索守卫按条目计算。
3. 模型只能通过 `StructuredOutput` 交结果（子 agent 已有这个工具），交的是结果本身，不是"写入"动作；它也可以交 `empty` 并说明原因。
4. **运行时**校验 Schema、写入 sink（以条目 key 做幂等写入）、更新账本。写入不依赖模型还有剩余预算：这一点借鉴 SWE-agent 的"由框架提交"。
5. 条目回合撞到上限时，运行时用已有的部分结果（如果通过校验）写入，否则记为 `failed`，不重跑整个作业。
6. 重启时：`running` 且租约过期的条目回到 `todo`；`done`、`empty`、`refused` 永不重做。这与 SWE-agent 跳过已有 exit_status 的做法一致。

### 5.4 按进展停机

作业有四个终止或暂停原因，都可续跑，只有"全部条目到达终态"才算完成：

| 原因 | 判定 | 参考 |
| --- | --- | --- |
| 外部拒绝 | 同一站点连续 K 个条目（默认 3）被 robots.txt 或 401/403/429/451 拒绝 → 暂停涉及该站点的条目，记录原因；其余条目继续 | Scrapy 403 不重试；本仓库 `polite.py` |
| 无进展 | 连续 N 个条目（默认 20）或 T 分钟内没有新的 `done` / `empty` | Scrapy `CLOSESPIDER_*_NO_ITEM` |
| 预算 | 作业总 token / 时长 / 费用用尽 → 停止领取新条目，进行中的条目做完 | Codex rollout_budget 的 stop_new_work |
| 用户 | 暂停、取消 | 后台任务看板现有语义 |

单个条目内部的打转仍由证据新颖度守卫处理（已有，按进展判断）。

### 5.5 并发与外部礼貌

- 作业内并发由代码强制（默认 4，可调到 16），全局另有上限。这参照 Claude Code Workflows 和 LangGraph `max_concurrency`。
- 网络类工具共享一个按站点的节流与拒绝表：如实标明身份、先读 robots.txt、每站点最小间隔、被拒即对该站点熔断。把插件里的 `polite.py` 规则提升为运行时能力，让所有作业和条目工作者共用。
- `sourcePolicy` 由用户在确认卡片上决定，例如是否允许用搜索引擎摘录代替原站点，结果记在 `sourceKind` 上。

### 5.6 界面与入口

- **Chat 工具**：`JobStart`（弹确认卡片，列出条目数、处理说明、写入目标、会访问的站点、预算）、`JobStatus`、`JobControl`（暂停/续跑/取消）。Agent 在对话里规划作业，用户点确认后由后台执行；对话不必等待。
- **任务看板**：作业卡片显示进度条（done / empty / failed / refused / todo）、当前速度、停止原因、续跑按钮，可展开查看每个条目的结果与来源。
- **完成或暂停时**向原对话推送一条摘要，模型据此汇报。
- **插件**（后期）：插件可以声明作业模板。例如期刊插件声明"补全审稿周期"，条目来源是目录，写入目标是 `elsevier_journal_record`，用户一键发起。

### 5.7 独立审查

保持 Executor → 独立 Reviewer 的产品原则：作业完成后，Reviewer 按 `review` 比例抽样复核条目，核对结果与来源摘录是否一致，并把出错的条目退回 `todo`。抽样结果写入作业记录。

## 6. 同时修对话回合里的守卫（与作业无关，也应修）

作业解决"大量条目"，但对话回合本身的问题也会出现在普通长回合里：

1. **收尾可以保存。** 用到预算的 80% 时先发一次提醒（参照 LangGraph `RemainingSteps`）。到点后只拒绝"开新工作"的工具（检索、开子 agent、长时间命令）；保存类工具（`write_file`、`edit_file`、TodoWrite、插件写入）再放行最多 3 次（参照 LangChain 只拦被限工具、browser-use 保留交付步）。
2. **续跑看进展。** 未完成计划的续跑只在证据新颖度守卫记录到新证据后才重新武装；步骤标为"需要用户"或"被阻断"时不续跑；检索已封顶时不再发"继续"提示。
3. **统一仲裁。** 检查点、续跑、检索封顶、证据守卫汇入同一个回合控制决策，按优先级只发一条指令，不再互相矛盾。
4. **检索守卫区分尝试与进展。** 对不同目标的查询按"新目标"计；失败调用单独计数；去掉"命令文本里出现网址就算检索"的字符串匹配（它会误拦只是写网址到本地文件的命令）。
5. **子 agent。** 子 agent 交付结果后释放槽位；默认上限提到 4（参照 Codex V2）；到时间时给交付检查点而不是直接中断；删掉提示词里与代码重复的"最多两个"。
6. **后台任务。** 因检查点结束的运行进入可续跑的"预算受限"状态，而不是 Review；卡片显示 TodoWrite 进度。
7. **外部拒绝一等化。** 网络工具在被拒时返回结构化的 `refused{host, reason}`，会话内记住被拒站点；提示词说明"拒绝就是答案"，是否改用其他来源由用户的 `sourcePolicy` 决定。

## 7. 分期

| 期 | 内容 | 说明 |
| --- | --- | --- |
| P0 | 第 6 节 1、2、5、6 | 改动小，直接消除"已核实却丢失""空转续跑""一生两个子 agent""预算耗尽无法续跑" |
| P1 | 作业核心：账本、运行时逐条循环、结构化交付与由运行时写入、按进展停机、断点续跑；Chat `JobStart/JobStatus/JobControl` 与看板卡片 | 复用后台任务的 `run_seq` 代际与存储方式、综述工作流的批次与租约语义 |
| P2 | 第 6 节 3、4、7；站点节流与拒绝表提升为运行时能力；作业抽样复核 | |
| P3 | 插件声明作业模板；与目标模式 `GoalRun` 合并（一个执行单元可以是一个作业） | 与 `goal-mode-openhands-build-plan.md` 对齐 |

## 8. 验收

用一个本地夹具复现本次场景：本机 HTTP 服务模拟 300 个"期刊页"，其中一部分返回数据、一部分为空、一部分 403、一部分超时。

- **对照基线**：本次调试包中，134 次模型调用得到约 44 条，最后一批丢失。
- **作业要满足**：
  - 每条目平均模型调用不超过 3 次；
  - 已核实的结果零丢失（中途强制杀进程后重启，`done` 条目不重做、不丢）；
  - 同站点连续 3 次 403 后对该站点熔断，不再请求；
  - 连续 20 个条目没有新结果时暂停并说明原因；
  - 并发上限在代码里生效；
  - 抽样复核的结果写入作业记录。
- **对话回合修复后要满足**：
  - 回放本次会话的关键片段，检查点触发后仍能完成写入；
  - 检索封顶后不再出现"继续"提示空转。

## 9. 不变量

- Executor 与独立 Reviewer 的分离不变，作业结果同样接受独立复核。
- 数据默认留在本机；作业的外部访问在确认卡片上逐项列出，由用户批准。
- 不绕过外部拒绝：拒绝规则由运行时执行，模型不能自行改用其他身份或通道；是否接受替代来源由用户事先在 `sourcePolicy` 中决定。
- 作业不是完成判定：只有全部条目到达终态并通过抽样复核，才算完成；预算耗尽、被拒、无进展都只是暂停。

## 10. P0 实现记录（2026-11-28）

- **检查点之后仍可保存**（`crates/runtime/src/conversation.rs`）：
  - 到点后只拒绝"开新工作"的工具（`starts_new_work`）：外部检索、子 agent、shell/REPL/笔记本、浏览器与电脑操作、向用户提问、ToolSearch/Skill。其余工具最多再执行 3 次（`MAX_DELIVERY_SAVE_CALLS`）。
  - 检查点之后的模型请求从 2 次增至 3 次（`MAX_DELIVERY_CHECKPOINT_ATTEMPTS`）。
  - 用到迭代或时间预算的 80%（`DELIVERY_NOTICE_RATIO`）时，在最后一个工具结果上附一次提醒，要求先保存已核实的结果。
  - `TurnSummary` 新增 `delivery_checkpoint`（触发原因）。
- **计划续跑看进展**（`task_plan.rs`）：
  - `observe(block, progress)` 新增参数：非 TodoWrite 的工具结果，只有当证据账本判定为新证据时才重新武装续跑检查。
  - 关闭证据守卫只关闭预检和提示；停滞检测仍独立计算新证据。
  - 新证据由 `evidence_new_tool_uses` 记录。
- **子 agent**（`agent_control.rs`、`desktop/src-tauri/src/collaboration.rs`、`crates/tools/src/collaboration.rs`）：
  - 名额只计算正在工作的 agent（PendingInit/Running/Waiting）；完成、出错、被中断或关闭的不占名额。
  - `DEFAULT_MAX_THREADS` 从 2 提到 4。
  - `followup_task` 唤醒空闲 agent 前先调用 `ensure_can_start` 检查名额。
  - 子 agent 的硬截止时间为预算再加 90 秒（`CHILD_DELIVERY_GRACE_SECS`）：到预算时先进入交付检查点，宽限期过后才中断。
  - 提示词和工具说明与代码上限保持一致。
- **后台任务**（`work_task/engine.rs`、`engine.rs`）：
  - 回合在交付检查点结束时，新的 `RunOutcome::BudgetLimited` 把卡片置为可续跑的 Paused，并保留工作区、会话和结果摘要，不再进入 Review。
  - 判定依据是 `TurnSummary.delivery_checkpoint`：引擎在主回合和每轮修订后，用 `record_delivery_checkpoint` 记录；任务在回合结束后用 `take_delivery_checkpoint` 读取。
- **测试**：
  - 新增"检查点后保存可执行、新工作被拒、提醒只出现一次"。
  - 新增"无新证据不重新武装续跑"。
  - 新增"完成的子 agent 释放名额、followup 需要空闲名额"。
  - 新增"预算耗尽的后台运行可续跑"。
  - 新增"检查点标记只读一次"。
  - 旧的检查点测试改为新约定：会循环调用的工具改成属于"新工作"的 `bash`；通用工具在检查点后允许执行 3 次。

## 11. P1 实现记录（2026-11-28）

与第 5 节的设计相比，实现有几处取舍，下面逐条写明。

- **账本与规则**（`crates/runtime/src/bulk_job.rs`）：
  - 数据模型：`JobSpec`、`JobState`（running / paused{reason} / done / canceled / failed）、`PauseReason`（user / interrupted / refused{host} / noProgress{items} / budget{what}）、`ItemStatus`（todo / running / done / empty / failed / refused / skipped）。
  - `JobStore` 用 SQLite，每个项目一个库：`<config>/desktop-runtime/jobs/<project-id>.sqlite`。不是第 5.2 节写的每个作业一个文件，这样列出作业只需一次查询。
  - 代际：每次暂停或续跑，`run_seq` 加一，并把 running 的条目退回 todo。`settle` 只接受当前代际的结果，迟到的结果被丢弃。
  - 进程启动后，第一次打开某个项目的库时，`recover_interrupted` 把仍在运行的作业改为 `Paused{Interrupted}`。这里没有用租约：作业只在本进程里运行，进程没了就等于租约过期。
  - 纯函数：`stop_reason`（同一站点连续 K 次被拒；连续 N 条没有 done/empty）、`budget_reason`（作业 token / 时长）、`check_against_schema`（type / properties / required / items / enum 子集）、`render_arguments`（`{{item.key}}`、`{{item.data.x}}`、`{{result}}`、`{{result.x}}` 占位符；整串是占位符时保留原类型）、`items_from_text`（jsonl / csv / txt）、`normalize_spec`（限制收进范围；工具只能来自白名单；sink 文件必须是项目内的 `.jsonl`）。
  - 上限：条目最多 2 万；单条 data 最多 16 KB；并发最多 8；每条迭代 2–30 次、时长 30–1200 秒。
- **宿主运行器**（`desktop/src-tauri/src/bulk_jobs.rs`）：
  - `run_job` 按 `limits.concurrency` 领取条目，全局另有 8 个工作者的信号量。每个结果先写入 sink，再 `settle`，然后用 `stop_reason` 和 `budget_reason` 判断是否停机。停机时不再领新条目，进行中的条目做完。
  - 每个条目是一个干净的短回合：`build_conversation_runtime`，没有历史，`ReadOnly` 权限，工具取 `JOB_WORKER_TOOLS` 与作业白名单的交集（读文件、PDF、检索、WebFetch / WebSearch / LiteratureSearch；没有 shell、写入和子 agent）。
  - 条目工作者只能通过 `JobItemResult` 交结果，状态为 done / empty / refused / failed。done 必须符合 Schema；其余状态必须给原因，refused 还必须给站点。不合格的结果原样退回给工作者，在它自己的预算内改正。工作者没交结果就结束，记为 failed。
  - 写入由宿主完成（`deliver`）：`sink.file` 每个终态条目追加一行 JSON；重试会追加新行，读取时同一 key 以最后一行为准。`sink.pluginTool` 只对 done 条目调用，走插件面板同一条执行路径（`run_panel_tools`），只能调用已批准、已启用的包自己的 MCP 服务器。写入失败时条目记为 failed，结果保留。
  - 运行器与条目执行器（`ItemRunner`）分开注入，单测用脚本化的执行器跑完整循环。
- **Chat 工具**：
  - `JobStart` 弹确认卡片，卡片内容的摘要即 digest；`bulk_job_approval_respond` 只接受主窗口发来、且 digest 一致的回答。用户批准后才建账本、启动运行器。非交互回合（后台任务、定时任务）里直接拒绝。
  - 对话处于「自动批准」（`DangerFullAccess`）时不等点击：卡片照样发出，但标了 `autoApproved`，只作记录、没有按钮，作业立即开始，工具结果里写 `approvedBy: "auto-approve"`。没人看着的回合仍然拒绝，不论什么模式。因站点拒绝而暂停的作业，自动批准下也只能由用户续跑：那是“被拒绝就停”的规则，不是一次确认。
  - `JobStatus` 返回作业列表，或单个作业的计数、用量，以及几条失败、被拒和成功的样例。
  - `JobControl` 支持 pause / resume / cancel / retry_failed。因站点拒绝而暂停的作业，模型不能续跑，只有用户能在「待办」页续跑。
  - 条目来源三选一：inline（最多 2000 条）、`itemsFile`、`itemsFromPluginTool`。
- **界面**：
  - `desktop/src/chat/JobApprovalCard.tsx`：列出条目数和来源、样例、每条要做的事、可用工具（标明只读）、来源规则、结果字段、写到哪里、速度与上限、自动暂停条件和模型。
  - `desktop/src/tasks/BulkJobs.tsx`：「待办」页看板上方的作业区。进度条按结果分段；暂停时说明原因；按钮有暂停、继续、重试失败、取消，以及按状态筛选的条目表。续跑被拒作业前会再确认一次。
  - 回合重建时会保留 `jobApproval` 卡片（`chat_events.rs`）。
- **期刊插件**（`examples/plugins/elsevier-journals` 0.4.0）：
  - 新增 `elsevier_catalog_items`：按与检索相同的筛选条件（另加 `speedMissing`）输出紧凑的条目列表，`key` 为第一个 ISSN，最多 5000 条。
  - 技能里写明怎样用 `JobStart` 补全一批期刊：条目来自 `elsevier_catalog_items`，结果经 `elsevier_journal_record` 写回。ScienceDirect 不允许自动访问，这类作业会因站点拒绝而自行暂停，这个暂停就是答案。
- **没做（留给 P2/P3）**：
  - 独立 Reviewer 抽样复核（第 5.7 节）。
  - 运行时级的按站点节流与拒绝表（第 5.5 节）。目前站点拒绝由工作者如实上报，再由账本熔断。
  - 作业完成或暂停时向原对话推送摘要。
  - `sourceKind` 字段（来源种类只记在 sources 的 `kind` 里）。
  - 第 8 节的 300 页本地夹具验收。
- **测试**：
  - runtime `bulk_job` 11 个：领取不重复、暂停退回与迟到丢弃、重启恢复、重试、重复或缺失 key、停机规则、预算、Schema、占位符、文件读取、规格收敛。
  - desktop `bulk_jobs` 4 个：结果校验、工具白名单、提示词，以及脚本化执行器跑完整循环（12 条里 4 条完成、1 条无数据，之后连续 3 次被拒即暂停；剩余条目保持待做；没有条目跑两次；每个终态都写入文件）。
  - `chat_events` 1 个：卡片随回合重建保留。
  - vitest：`JobApprovalCard` 5 个，`BulkJobs` 5 个。
