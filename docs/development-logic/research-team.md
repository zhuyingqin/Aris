# 研究团队（官方插件 `team`）：把 SuperARIS 的多模型常驻团队做成原生能力

状态：P0 实现中（2026-12-03，分支 `codex/release-0.4.94` 工作区）。P1–P3 待做。
上游参考：[SuperARIS](https://github.com/wanshuiyin/SuperARIS) bbfecd3（只读副本
`F:\tmp\superaris-20261203\repo`），尤其是 `resources/*/project-agent/references/coordination.md`
与 `receipts.md`。前身：示例包 `examples/plugins/research-suite/superaris-team`。
相关：[官方插件化](official-plugins.md)、[多智能体线程](multi-agent-threads.md)。

## 目标

让一个对话（主 Agent）带一支**用不同模型的常驻团队**做研究：主 Agent 握方向、派工、
验收；工程、研究与写作等角色各绑定自己的模型和常驻会话；派出去的工作完成后由宿主
回报给主 Agent，主 Agent 读真实证据再推进下一步；独立 Reviewer 仍是新上下文、不入队。

可观察的成功标准（P0）：

1. 插件页"官方插件"区有"研究团队"，默认关闭；关闭时模型看到的工具列表、系统提示词
   与改造前逐字节一致（team 工具与 `research-team` Skill 都不出现）。
2. 打开后，用户在"研究团队"页给 `engineer`、`writer` 等角色各选一个模型（来自网关
   模型清单，可跨厂商），也可一键套用预设。模型选择只能由用户在界面里改，模型工具改不了。
3. 主对话调用 `team_assign` 派工：账本登记等待项 → 在该角色的常驻会话里开一个后台任务
   （角色模型、worktree 隔离）。同一角色同一时间只有一个进行中的派工。
4. 任务进入待验收 / 完成 / 失败 / 取消时，宿主写报告进账本、在 Chat 的插件更新栏发一条
   "研究团队"更新，**无论团队页是否打开**。
5. 用户能从团队页打开任一角色的常驻会话直接和它对话，用的是该角色的模型。
6. 账本格式沿用 `.aris/team/`，示例包留下的数据可直接读。

## 非目标

- 不搬 Herdr / Orca / Rex 终端工作台、窗格输入保护、pipx 安装与自更新。SomniQ 的"换客户端"
  就是"换模型/厂商"，执行统一走自己的运行时与网关。
- P0 不接外部 CLI 成员（Codex / Claude Code 进程），见 P3。
- 不把 Reviewer 变成团队成员，也不让模型工具寻址 Reviewer（沿用多智能体线程的约束）。
- 不新增系统提示词片段：团队工作方式写在 `research-team` Skill 里，只在插件开启时可见。

## SuperARIS 特性 → SomniQ 映射

| SuperARIS | SomniQ 落点 | 期 |
| --- | --- | --- |
| main / engineer / writer 三角色，每角色独立客户端+模型 | 角色绑定：模型 + 常驻会话 + 写入范围；main = 当前对话 | P0 |
| 每个成员常驻会话，用户可直接进入共创 | 角色会话是普通 Chat 会话（带 `model`），后台任务以 `target_session_id` 落在其中 | P0 |
| `watch` → 派工 → `report` → receiver → `acknowledge` | `team_assign`（登记+派工一步）、宿主收件器、`team_check` / `team_acknowledge` | P0 |
| 报告只是"去检查"的信号，验收归原技能门 | 报告 `acceptance: not_evaluated`；Skill 要求读真实文件、跑原验收门 | P0 |
| 写入范围互斥 / worktree | 后台任务自带 worktree；`write_scope` 进派工包 | P0 |
| 修正派回原成员 | 同一角色复用同一会话，上下文延续 | P0 |
| 失败预算跨交接 | 派工包带 `budget`；Skill 规定同一障碍重复即上报 | P0 |
| 项目记忆写入原有笔记 | `team_remember` 追加到已存在的笔记文件 + `memory.jsonl` | P0 |
| 自动化会话空闲时自动接续 | 主对话空闲且无草稿时以 `team-receipt` 来源开回合，需用户开启 | P1 |
| fresh reviewer；同家族审阅标 provisional | 独立审阅照旧；作者与 Reviewer 同家族时记 `same-family` / `provisional` | P1 |
| 看板：谁在等谁、最近交付、下一步 | 团队页 P0 只列等待项；完整看板 P1 | P0/P1 |
| 临时 MCP worker | `spawn_agent` 子代理（只读、同模型）；P2 允许按角色选模型 | P2 |
| 成员间有界澄清（`reply`） | 等待项 owner 可为非 main 角色，`reply` 回原等待项 | P2 |
| 按角色统计用量 | usage-log 记录带角色 | P2 |
| 多客户端（codex / claude / agy CLI） | 外部 CLI 成员 | P3 |

## 设计

### 1. 官方插件清单

`runtime::plugins::builtin` 增加 `team`：范围 `Project`，可关，**默认关闭**，排在 mail 之后。
工具（全部由 Desktop 执行）：

| 工具 | 权限 | 作用 |
| --- | --- | --- |
| `team_status` | 只读 | 角色（模型、会话、是否在忙）、等待项及状态、最近报告与记忆 |
| `team_assign` | 写工作区 | 登记等待项并在角色会话里开后台任务 |
| `team_report` | 写工作区 | 主 Agent 替子代理或自己记录报告（后台任务由宿主自动报） |
| `team_check` | 写工作区 | 列出上次查看后的新报告和变化的交付文件，并标记已看 |
| `team_acknowledge` | 写工作区 | 主 Agent 看完证据后关闭等待项，指向一个证据文件 |
| `team_remember` | 写工作区 | 往已存在的笔记文件追加一条记忆事件 |

示例包的 `team_set_role` / `team_watch` 不再给模型：角色绑定决定花费，只能用户在界面改；
`team_watch` 并入 `team_assign`，避免"登记了却没派"或"派了没登记"。

工具顺序：内核 → 官方插件（literature、latex、mail、**team**）→ Desktop 交互工具 → 用户插件。
关掉 team 只删末尾一段。chat 路由新增 `team` 分组（"团队""派给""工程""写作""team_"等关键词）。

`research-team` Skill 打包进应用，经 `bundled_skill_plugin` 绑定到 `team`：插件关闭时从
Skill 列表隐藏、`Skill` 工具拒绝加载。

### 2. 角色绑定（用户配置，不在工作区）

存 `<config>/plugins/team.json`，键为项目规范路径，和 `builtin.json`、`approvals.json` 同理：
角色模型决定花多少钱、发给哪家厂商，不能让仓库内容替用户选。

```json
{ "schema": 1,
  "projects": { "<project key>": { "roles": {
    "engineer": { "model": "gpt-5.5", "scope": "code/, experiments/", "session": "team-engineer-1a2b3c4d" },
    "writer":   { "model": "gemini-3-pro", "scope": "paper/" } } } } }
```

- 角色名：小写短名（`^[a-z][a-z0-9_-]{0,31}$`），`main` 保留给主对话。
- `session` 在第一次派工时生成（`team-<role>-<8 位随机>`）并写回；用户重新选模型不换会话，
  会话的 `model` 字段同步更新。
- 预设只是一次性填表（例如"主控当前模型 + 工程选代码强的模型 + 写作选长文强的模型"），
  按网关实际返回的模型清单生成，清单里没有的不出现。

### 3. 账本（工作区 `.aris/team/`，与示例包兼容）

`runtime::team` 移植 `server.py`：`handles/<id>.json`、`reports/<id>/NNNN.json`、`memory.jsonl`、
`.lock`（跨进程锁，30 秒过期）。路径规则不变：项目相对路径、拒绝越界与绝对路径，
`team_remember` 不写 `.git` / `.somniq` / `.aris` / `.env*`。

等待项新增字段（旧文件缺省即可读）：`task_id`、`role_session`、`owner_session`、`task_reported`。
`team.json`（示例包的角色表）P0 只读：`team_status` 会把它作为"账本里记录的角色说明"带出，
但真正生效的绑定只来自用户配置。

### 4. 派工：`team_assign`

输入：`role`、`id`、`title`、`task`（目标与必要事实）、`deliverables`（1–20 个项目相对路径）、
`wait_for`，可选 `next`、`record`、`write_scope`、`acceptance`、`skills`、`budget`。

步骤（全部在一次调用里，失败不留半截）：

1. team 插件在冻结集中开启；当前回合不是后台任务回合（成员不能再派工，深度 1）。
2. 角色已绑定模型；该角色没有进行中的派工（看工作任务表里 `team.role` 相同且非终态的卡片）。
3. 项目能承载后台任务（`ensure_can_host_tasks`：git 检出走 worktree，普通文件夹走影子仓库）。
4. 账本登记等待项（id 冲突即拒绝）。
5. 确保角色会话存在：Chat UI 会话文件（`projectId`、标题"团队 · <角色>"、`model`）。
6. 创建并启动后台任务：`model` = 角色模型，`target_session_id` = 角色会话，
   `team = { waitId, role }`，提示词 = 派工包（见下）。
7. 回填等待项的 `task_id`、`role_session`，返回等待项、任务 id、角色会话。

若第 5/6 步失败，删除第 4 步登记的等待项。

派工包是给成员的说明：你是本项目研究团队的 <角色>；目标；交付物路径；写入范围；验收方式；
预算；所需 Skill；"结束时用一段话列出实际产出的文件、命令与退出码、未解决的问题；
遇到权限/网络/认证/驱动问题直接报告实际错误，不要改写能工作的代码"。

### 5. 收件器（宿主侧）

挂在 `work_task::engine::notify_plugin_task_event`（取消、验收、结算三处都调它）：
任务带 `team` 链接时，

| 任务状态 | 报告 outcome | 说明 |
| --- | --- | --- |
| `review` | `reply` | 在 worktree 里完成，待用户在待办任务里验收合并 |
| `done` | `completed` | 已合并进工作区 |
| `failed` | `failed` | 附 `last_error` |
| `canceled` | `blocked` | 用户取消 |

同一状态只报一次（等待项 `task_reported`）。等待项已关闭则跳过。随后发一条官方插件更新：
`PluginEventSource::Official`、`plugin = "team"`。更新是项目级的，只要 team 在该项目开启就保留，
用户在插件更新栏交给下一回合；P0 不自动开回合。

### 6. 前端

- "研究团队"是 Chat 内的目的地（与"定时任务""待办任务"并列），只在 team 开启时出现。
- 页面：角色表（角色名、模型下拉、写入范围、打开会话、是否在忙）、预设、新增/删除角色；
  等待项列表（状态 waiting / new-evidence / blocked / closed、交付物、最近报告）。
- 打开会话：以普通 Chat 会话打开（可输入），标题"团队 · <角色>"，模型为角色模型。
  有进行中的派工时页面提示"正在执行任务，结束前不要在该会话发消息"。

### 7. 信任与边界

- 工作区内容不能开启 team，也不能改角色模型（同官方插件开关规则）。
- 后台任务的 worktree、独立审阅、验收合并流程不变：成员的产出要用户验收后才进工作区。
- 报告文本来自模型，进入主对话时按插件更新渲染（标注为数据，不是用户指令）。
- 主 Agent 可以无确认派工（与 `spawn_agent` 一致），但派工的花费上限由用户选的角色模型决定；
  `team_assign` 需要写工作区权限，"询问"模式下照常弹权限确认。

## 分期

- **P0（本期）**：§1–§6。
- **P1**：主对话自动接续（用户开启；空闲且无草稿；来源 `team-receipt`；人工会话只通知）；
  Reviewer 家族独立性标注；团队页升级为完整看板（谁等谁、最近交付、下一步、阶段计划）。
- **P2**：`spawn_agent` 按角色选模型（只读并行）；成员间有界澄清；按角色统计用量。
- **P3**：外部 CLI 成员（Codex / Claude Code），需要单独设计权限与凭据。

## 迁移

示例包 `superaris-team` 保留作对照，描述改为"已由官方插件研究团队取代"。两者同时开启时
工具名不冲突（MCP 工具带 `mcp__superaris-team__` 前缀），Skill 名不同（`superaris-team` /
`research-team`）。
