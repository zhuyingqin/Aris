# MiniMax Code 对照：先让批量工具可用，再验证交付

2026-12-30 · [P0+ 已在工作树实现并完成离线回放](workspace-edit-efficiency.md)，[只读 PTC-1 P0/P1](session-tables.md) 已在工作树实现，复核证据改造及通用 PTC 尚非实装功能。最初调研基于 MiniMax Code `83d6ef82`，文末的 PTC 对照已按 0.9.4 公开源码重新核验。未假定其未公开客户端与该仓库完全一致。

## 1. P0+ 修复前：工具能完成任务，不代表模型能发现它

原回放（当时在 `crates/tools/src/tests/lib/workspace.rs`，已移至 `crates/chat/src/tests/workspace.rs`） 注册了两个工具，模型按脚本选择它们。三次模型迭代、两次工具调用证明这条执行路径成立，**没有测试真实路由或模型选择**。

以下为改动前的基线，用当时工作树离线编译的 `aris-chat`、`tools`、`runtime` 做隔离探测。`chat_tool_specs(mvp_tool_specs())` 共 81 项；`ToolRoutingMode::Active`，工具预算 12,288，稳定目录开启，无插件、无旧目录。先跑 `route_chat_tools_with_carry_forward`，再跑 `efficiency::apply`。下表只看首个请求的工具定义，不是写入授权。

| 脱敏输入 | 近期实际工具 | WorkspaceBatch | WorkspacePatch |
| --- | --- | --- | --- |
| 把六份材料中所有编号待填位置改为编号：TEST-42 | 无 | 否 | 否 |
| 把6份材料中所有编号待填位置改为编号：TEST-42 | 无 | 否 | 否 |
| 把多份材料中所有编号待填位置改为编号：TEST-42 | 无 | 是 | 是 |
| 给这三份报名表都加上学号 | 无 | 否 | 否 |
| 把 a.md 和 b.html 的编号改成 TEST-42 | 无 | 否 | 否 |
| 同第一行 | edit_file | 是 | 是 |
| 学号是TEST-42 | 无 / edit_file | 否 / 是 | 否 / 是 |
| 只读检查多份材料，不要修改 | edit_file | 是 | 否 |

`crates/chat/src/lib.rs::workspace_group` 用固定短语识别多目标；能识别“多份”，不一定识别具体数量或列举。另在不含 ToolSearch 本身的 80 个候选上，`rank_tool_search_candidates` 对“批量修改文件”“跨文件替换”均返回空列表，精确 `select:WorkspaceBatch,WorkspacePatch` 能命中。这不说明真实模型一定会用中文检索。

**第二道缺口**：把第一行的路由交给真实 `ConversationRuntime`，用脚本客户端发起一次上述精确 `ToolSearch`，按工具本身的只读权限执行。请求 1、2 里两个批量工具均不在活动列表；回执包含两个 `matches`，`activated=[]`，两个名称在 `deferred_until_next_turn`，没有参数定义。下一用户回合的携带名单含两者。这里冻结的是本回合的供应商工具数组，并非执行层禁止按名称调用。不同供应商是否接受未声明名称要分别验证。桌面提示仍要求通过搜索立即激活，与回执不一致。不能据此反推某次历史模型请求的原因。

### P0+ 修复后

- 首发：上述原来漏选的四种表述在完整基础目录、12,288 工具预算、冷启动及已有中性目录下都能拿到两个原生定义。单份、序号、同一路径、只读、解释性请求和受限目录另测。短追问保留原有上下文条件；看到定义不获得写权限。
- 检索：“批量修改文件”“跨文件替换”和 `batch edit` 均将 `WorkspacePatch` 排首位。别名仅在检索时参与匹配，目录重排为空也不再返回被过滤的内核结果。
- 发现：采用[一次受控原生扩充](dynamic-tool-routing.md)，而非向搜索结果重复塞入 schema 或让模型猜参。关键词多候选不自动全载；选择、字面精确名称或唯一候选才申请。当轮后续需要第二次扩充或数量不足，回执明示延后。两种适配器共用同一份原生投影。一次扩充可能使供应商前缀缓存失效；未实测线上代价。
- 清理：删去桌面重复激活承诺、无条件延后和测试专用激活分叉。替换只注册两个工具的旧会话回放，工具层与对话层共用脱敏夹具。
- [回放与验收命令](workspace-edit-efficiency.md)：首发命中 3 请求 / 2 调用；强制漏选 4 / 3，同一用户回合均完成 6 个文件 8 处替换，未单独调用 `read_file`。只读模式 0 文件修改。覆盖的是可见性和真实执行，不是在线模型自主选用率。

## 2. 复核遗漏：从真实交付清单选证据

MiniMax 把任务目标、验收项和已交付文件直接交给复核环节；`packages/local-runtime-v2/src/service/assignment/review-checks/{done-checks,review-plan,review-block}.ts` 将可机器检查的条件与仍待判断的条件分开。自动检查只是辅助，不等于独立审查通过。

本地探测单独编译了 `engine.rs::review_materialized_evidence` 及其辅助函数，使用合成工具输入、最小消息结构和临时文件。只统计自动附带的 **FILE 正文块**，不统计工具轨迹、变更回执、Git 摘要或 Reviewer 主动取证；没有跑桌面端或请求真实模型。

| 输入 | 自动正文结果 |
| --- | --- |
| 与 P0 相同的 4 个 Markdown、2 个 HTML 文件名，小文件 | 4/6；HTML 不在正文白名单内，独立读取和 grep 也受该限制 |
| 一批 16 个短 Markdown 文件 | 10/16 |
| 先读 10 个无关 Markdown，再交付上述混合 6 个文件 | 无关正文 10 个，目标正文 0/6 |
| 16 个 Markdown，每份 12,500 个字符 | 48,000 字符总预算内只见前 4 个文件标题，不代表第 4 个完整 |

原因：普通聊天按工具**输入路径**依次收集并去重，前 10 个符合条件的文件先占用名额，单文件取前 12,000 字符，汇总及增量包再截断。修改在末尾时，整份开头也未必有用。此问题只影响走该审查路径的请求，不是普通执行阶段重复读取的证明。

**建议**：复用 `crates/runtime/src/change_ledger.rs::FileChangeRecord`、`WorkspacePatch.results` 和 `desktop/src-tauri/src/change_review.rs`。按工作区、会话、回合、工具调用和 `changeId` 对账。先列出全部目标的状态与版本，后按预算分配脱敏差异和行号；失败、未发布、审计缺失、受限、已被外部修改分别标明。没有审计回执的工具保留现有兜底，不再让旁观文件挤占已确认的交付。差异也必须遵守 Reviewer 的可读范围和脱敏规则，不直接透传审计原文。

对范围明确的脱敏用例，程序检查目标集合、每文件预期替换数、旧占位符残留及范围外改动；不可检查标记 `unchecked`。独立 Reviewer 核对字段归属和遗漏，保留只读取证权。若版本改变，旧检查不得为新版背书。不通过扩大正文预算、隐式开放 HTML 或省掉 Reviewer 来换取覆盖率。

## 3. 后续借鉴，不再造一套工具系统

| 优先级 | MiniMax 依据 | SomniQ 最小落点与验收 |
| --- | --- | --- |
| P1 | §6.1、§6.3：小切片诊断、留出集验证、截断后恢复 | `file_ops/file_context.rs::search` 已有 `truncated/skipped`，但无续查位置。增加截断原因及绑定查询、权限、版本的续查标记。用超过 16 个文件、单行多命中、超长行和中途变更验证：不从头重扫、不漏算、不把跳过当零命中。 |
| P1 | §3.5、§4.1：用户纠偏和约束独立于摘要，旧事实按需找回 | 复用现有压缩固定区、项目目标和 `session_search`。短期约束带来源、作用域、替代与失效关系；“只改附录，正文不动”在两次压缩后仍生效，被用户替换后旧约束不复活。先测召回，再试后台压缩，不照搬固定阈值。 |
| P2 | §3.3：程序内传递中间结果 | 先用 [DataQuery / DataScript](session-tables.md) 的会话结果引用串起文献去重、实验统计和异常行定位。只回传摘要、异常、可追溯 ID。另行授权导出，不开放任意 Shell 或写入。原报告在 GDPval 上未证实质量非劣，不默认启用通用脚本。 |
| P2 | §4.1：多任务按轮合并汇报 | 复用现有子会话及 mailbox，在长实验结束时合并同批结果，保留阻塞项和待审批项；重启不重复投递、不默默重跑。单次补字段不增设协调器。 |

## 4. 上线前需要的证据

复用 [Token 评测口径](token-efficiency-plan.md) 和 `desktop/scripts/token-paired.py` 的配对思路，新增文件任务样本，不将表格回放当作文件任务实测。比较当前基线、仅改首发路由、再补当轮发现、再变更审查包。先跑离线，再经授权用脱敏项目、固定真实模型与预算做冷/热配对。区分**定义可见、实际选用、正确完成、独立复核**，记录模型请求、内部子调用、无效重复窗口、未缓存输入、延迟及每个验收通过任务的总成本（含失败、重试和审查）。保留必要的写前版本检查和写后验证。预埋漏一处、改错字段、范围外修改、部分成功和版本冲突，不能以少调工具掩盖漏检。

## 5. MiniMax PTC 对照（2026-12-30）

本次通过 Git 核对 [MiniMax-AI/minimax-code 0.9.4，主分支快照 209a50bf](https://github.com/MiniMax-AI/minimax-code/tree/209a50bf5546ee2afa9bf7041a9bf1f324451438)。静态检查公开源码和同版本[技术报告 §3.3、表 4](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/docs/MiniMax_Code_Technical_Report_ZH.pdf)，未运行第三方程序。PTC 指程序化工具调用：模型生成一个程序，程序接收工具结果、决定下一步、筛选后再向模型返回。工具可见或单次批量执行都不等于跨工具 PTC。

| 检查项 | MiniMax 公开实现 | SomniQ 当前边界 |
| --- | --- | --- |
| 隔离计算 | QuickJS WASM worker，`run_code` | 已有。`crates/runtime/src/data_script.rs` 使用独立子进程与 QuickJS，同步 JS 与 Promise 微任务、限时限量、无通用系统接口。 |
| 子调用与证据 | 宿主按本轮工具目录、参数、权限、钩子处理，单独记录失败 | `ScriptHost` 复用六种只读工具，逐子调用检查目录、权限和钩子，并记录父子 ID 和错误。 |
| 跨域编排 | 根据上一步结果用 `await tools.<name>` 选择后续操作，交互及控制类留在顶层 | 只读桥 `tools.read/readMany/grep/glob/batch/query` 同时提供 `tools.async.*`。写入和独立审查保留在脚本之外。 |
| 并行与屏障 | `run_code` 实际传入并发上限 16（调度器构造器的备用默认值为 4）；排队的串行调用阻止后续读插队 | 桌面只读脚本每批最多 4 项并行；同批完全相同的请求经逐项准入后合并。没有脚本内写入。 |
| 参数说明 | 从原 schema 生成紧凑的 TypeScript 签名，实际准入仍用原定义 | 从过滤后的原生 schema 生成紧凑 JS 参数说明，非完整 TypeScript 类型。 |
| 中间结果 | 可选 `store/load` 保存会话 JSON，支持分叉、回退；重启失效 | `store/load` 仅限同一回合内连续程序，版本变更后拒绝；不做跨回合存储和分叉恢复。 |
| 可复用程序 | 可选脚本保存与加载 | 缺 PTC 专用脚本目录和重新准入机制。普通技能、Notebook 与任意 Shell 并不等价。 |

对应源码（均为上述快照）：[工具目录](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/assembly/local-turn-tool-ptc/ptc-turn-catalog.ts)、[子调用执行](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-core/src/pi-turn-runner/ptc-tool-executor.ts)、[原生签名](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/runner/ptc/tool-sdk.ts)、[调度](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/execution/ptc/child/subcall-scheduler.ts)、[会话存储](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/execution/ptc/session-store/store.ts)、[脚本保存](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-tools/src/desktop/ptc-script-save.ts)。

**指标不能直接相减。** MiniMax 的 M4 检查点上，150 个内部编码任务的请求数/Token 分别下降 28%/23%；63 个 GDPval 任务下降 36%/44%，但均分 81.9→80.2，未证明质量非劣。SomniQ 在[12 月 18 日三题表格配对](session-tables.md)中，模型工具调用 14→9，模型请求仍是 9→9。这个小样本和本次文件回放都不是通用 PTC 基准。

[P1 离线回放](session-tables.md)已验证有界并发、去重与版本失效。下一步用已授权的模型检查自主选用率、准确率、请求数和总成本。以生成带路径、唯一锚点和版本的候选补丁为文件任务终点；真正写入、导出、联网和独立复核继续单独授权，不做无边界的脚本执行器。

### 5.1 桌面端只读编排：哪些是内建工具

在上述版本的内建目录与 PTC 相关源码中，六项能力里能直接对应的是 `read`、`grep`、`glob`。未找到与 SomniQ `read_files`、`WorkspaceBatch`、`DataQuery` 一一对应的内建工具；不含额外安装的 MCP、技能或插件。

- [脚本签名](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/runner/ptc/tool-sdk.ts#L165-L185)与[批处理示例](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/runner/ptc/tool-sdk.ts#L686-L694)：独立读可用 `Promise.all`，有依赖的步骤用 `await`，每条结果检查 `isError`、`status` 和 `truncation`。多文件并发不是相同路径自动合并。程序可自行聚合 JSON，不等于有版本化数据表查询。
- [文本读取](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-tools/src/core-tools/read-tool.ts#L214-L258)返回的 `data.content` 不含展示行号。[底层文本路径](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/third_party/pi-mono/packages/coding-agent/src/core/tools/read.ts#L329-L349)先读取再切行，窗口小不代表磁盘只读该窗口。[会话版本记录](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-tools/src/shared/file-read-ledger.ts#L1-L34)用于覆盖保护，不是正文缓存。
- [grep 参数](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-tools/src/core-tools/grep-tool.ts#L62-L115)和[计数方式](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-tools/src/shared/grep-parse.ts#L14-L29)：默认列命中文件，`content` 提供命中行，`count` 按出现次数而非命中行计数。扫描有忽略规则和文件大小限制，不能把未命中当作所有目标都已核验。[glob](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-tools/src/core-tools/glob-tool.ts#L224-L250)通过 `rg --files` 枚举，在输出流中匹配路径。
- [调用方](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/runner/ptc/run-code-tool.ts#L335-L343)将[运行限制](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/execution/ptc/contracts.ts#L79-L113)传给[工具桥](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/harness/src/agent-host/execution/ptc/child/tool-bridge.ts#L20-L40)。[桌面文本限制](https://github.com/MiniMax-AI/minimax-code/blob/209a50bf5546ee2afa9bf7041a9bf1f324451438/packages/agent-tools/src/desktop/output-limit.ts#L7-L31)区分直接展示的 24 KiB 与脚本内文本完整读取的 8 MiB 门槛；单条序列化桥消息 16 MiB，程序最终返回 64 KiB。不要将这些值直接当作 SomniQ 的推荐配置。
