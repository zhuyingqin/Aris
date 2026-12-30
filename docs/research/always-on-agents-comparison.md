# 常驻智能体开源实现对照：OpenClaw / do-computer / OpenBot

> 2026-11-29 调研。对标对象：OpenAI dots（全天候运行、自带云电脑、主动研究、按规则审批）。
> 源码浅克隆在 `E:\research\dots-ref`：openclaw@afcf38825、do-computer@bf52011、OpenBot@432a363。只读，未运行。
> 路径均相对各自仓库根目录。

## 可信度说明

| 仓库 | 能读到什么 | 本表的依据 |
|---|---|---|
| OpenClaw（39.5 万★，TS，MIT） | 完整源码 | 源码；抽查默认主动任务、审查模型提示词、不可信内容围栏、重启续跑提示词、dmScope，全部一致 |
| do-computer（72★，TS，MIT） | 完整源码 | 源码；抽查 7 个常量和文案，全部一致 |
| OpenBot（1.4 万★，TS，MIT） | **只有 `shared/`、`app/`、`agent-*` 适配器和 OpenAPI 规范**。`server/`、`supervisor/`、`agent-computer/` 不在仓库里，以 `ghcr.io/copilotkit/openbot` 镜像发布 | 服务端行为只有接口规范和文档可依，标为【规范/文档】 |

## 一页对照表

| 维度 | OpenClaw | do-computer | OpenBot |
|---|---|---|---|
| **常驻进程** | 一个长驻的 Gateway 进程，装成系统服务：launchd 用 KeepAlive，systemd 用 `Restart=always`，Windows 用计划任务（登录/开机触发，失败 1 分钟后重启 ×3）。另有重启风暴检测 | 每个智能体一个 actor（不是每个对话一个），配自己的 SQLite。Cloudflare 上是 Durable Object；Node 上是"每个 actor 一个 SQLite + `_alarms` 索引表"，用 setTimeout 重新挂上闹钟 | 服务端（Hono）+ 每人或每 Bot 一个电脑容器 + PostgreSQL。智能体框架通过 AG-UI 协议接入，适配器无状态，每次都把整条线程重新发过去【文档】 |
| **跑完不靠前端** | 运行在 Gateway 里；前端只是一个渠道 | 运行在 actor 里。有活时每 20 秒保活一次，防止被回收。所有唤醒需求合成**一个闹钟**，取最早的时间点 | 服务端自己执行电脑步骤，一直推进到出答案；服务器中途挂了，另一台接手【文档】 |
| **并发** | 按命名车道排队（main/cron/subagent…）。同一会话同一时刻只有一个回合。执行中插进来的消息默认 `steer`（并入当前回合），500ms 防抖、上限 20 条、溢出时摘要 | 工具并行执行。人的消息 `steer`，事件 `followUp` 合并成下一回合。每条注入的事件都带幂等的 `requestId` | `work_items` 表用 `FOR UPDATE SKIP LOCKED` 加租约领取；PG advisory lock 选主；多副本之间用 LISTEN/NOTIFY 通信【文档】 |
| **崩溃恢复** | 停机前把运行中的会话存成快照，开机后注入提示词："Resume without replaying… Report unknown effects without retrying them"。补跑定时任务时每次最多 5 个、间隔 5 秒 | 每次打开 actor 和每次闹钟都调 `harness.resume()`。没有结果的工具调用标成"未完成即被打断"。**同一个模型请求最多重启 3 次**，否则会被 20 秒保活带进死循环 | 每个电脑步骤按 (会话, toolCallId) 只执行一次；服务器死在中途的步骤回 `OUTCOME_UNKNOWN`，**永不重跑**【文档】 |
| **唤醒：定时** | 心跳已经**并入 cron**："Proactive check" 默认每 30 分钟一次，`idleOnly`、`skipIfScratchEmpty`、`activeHours`，**默认关闭**。调度类型有 at / every / cron / stream（tail 命令输出并按正则匹配）/ event | `schedule` 工具支持 "30m" / "every 2h" / cron+时区 / ISO 时间，最多 20 个。生成运行、标记 pending、推进 nextRunAt 在**一次提交**里完成；上一次还没跑完就跳过本次 | Routine：cron+时区，最短间隔 15 分钟，每人 20 个。连续失败 10 次自动关闭；错过的时间窗跳过、不补跑【文档】 |
| **唤醒：省钱闸门** | 任务清单（scratch）为空就**不调模型**。也可以用无模型的脚本触发器决定 `fire:true/false`（限 30 秒 / 5 次工具调用） | 可选的 shell `check` 先跑，**零 token**：没有输出就跳过；`wake_on:"change"` 时，输出的哈希变了才唤醒，并把 diff 放到提示词前面 | 检查（check-in）要用户先接受才会开始；默认没有每小时的主动检查（要设 `OPENBOT_PROACTIVE_DEFAULTS=true` 才恢复） |
| **唤醒：外部事件** | `/hooks` 带 token 的 HTTP 钩子（wake / agent）。事件进**内存**队列，崩溃就丢 | 只有 Slack 事件和配对电脑上的作业结束，没有通用 webhook | Goal 触发器：webhook / github / linear / sentry / pagerduty / 邮件 / slack，各带一次性显示的密钥；事件数据装在不可信信封里【规范】 |
| **"没事就闭嘴"** | 结构化的 `heartbeat_respond(notify=false)` 工具为主；`NO_REPLY`/`HEARTBEAT_OK` 令牌兜底，并且做了防御性剥除（Markdown 包裹、被截断的前缀也认） | 后台运行不直接说话：结果作为 `<event>` 发进主对话（总线），由主对话决定要不要 `send` | 无人值守的运行有专门提示词："Nobody is watching this run"，答案格式固定，并带"What I could not confirm"一节 |
| **长任务** | Session Goal（目标 + token 预算）：只在干净结束的回合后自动续一回合；模型只能把它标成 complete 或 blocked。子智能体并发 8、深度 5 | 子智能体最多 6 个；命令跑满 60 秒自动转后台（最长 24 小时），轮询退避。**"继续吗"判定**：回合以"接下来我会…"结尾时，小模型判断 CONTINUE 还是 DONE，最多推 3 次 | Task 状态：needs_input / working / ready_for_review…；子智能体同时 10 个、每个答案最多 100 个；Bot 间转交深度 1。连续 5 步工具调用没说话，就提醒一次说进度 |
| **停机条件** | 工具重复调用检测（阈值未读）；一次性任务成功后删除；失败告警冷却 1 小时 | **没有步数上限，也没有花费上限**（PLAN 里写着未实现） | 成功判据、Stop、60 秒卡住超时、失败疲劳规则，加上上面那些上限 |
| **记忆：存什么** | 工作区文件按顺序注入：AGENTS → SOUL → IDENTITY → USER → BOOTSTRAP → MEMORY；MEMORY/USER 按受众过滤隐私 | `IdentityDoc`：soul / user / memory。**硬上限 6000 / 4000 字符**，写超就失败，逼模型自己合并 | 个人记忆带来源、`reviewState`（unreviewed / confirmed / edited）、`formedBy`；存在 CopilotKit Intelligence【规范】 |
| **记忆：怎么写** | 模型自己写文件。压缩前有一次 flush 回合，只许追加到 `memory/YYYY-MM-DD.md` | `memory` 工具（逐行增 / 改 / 删）。另有**运行结束后小模型自动记 ≤60 字笔记**，每次最多新增 1 条事实 | 人、导入、Bot 或 Intelligence 都能形成记忆，人可以确认或编辑 |
| **记忆：怎么用** | `memory_search`（向量+关键词混合，MMR，时间衰减）、`memory_get`。可选的 Active Memory：回复前先跑召回子智能体，15 秒超时，带熔断 | 全量注入提示词，并标出"已用 N/M 字符"。其他对话只看最近 6 条笔记，标为"notes, not instructions"。对话安静 10 分钟后做一次利用缓存的空闲压缩 | 作为 AG-UI context 以**不可信数据**的身份注入，有测试保证它永不进系统提示词 |
| **凭据** | SecretRef（env / file / exec / store）。人在掩码框里输入。**命令拿到的环境变量是占位符，本地 HTTPS 出口代理只对白名单域名替换成真值** | `request_secret` 弹表单，模型只听到"saved"。登录由守护进程代填密码（只填 https 网站的密码框）。但写进电脑 `.env` 的值，模型跑命令时读得到 | 加密保险库，值不回传，审计里也脱敏。网站登录由服务端代填；人输入的值"只进页面"【文档】 |
| **权限模型** | exec 的 `security`（deny / allowlist / full）× `ask`（off / on-miss / always）；`auto` = allowlist + 缺省时问 + 自动审查。工具分档 minimal / coding / messaging / full | 按**能力（效果）而不是工具名**设 allow / ask / deny（例如 `tool:files` 也管 bash）。几条规则同时命中时取最严；`pay` 锁死为每次都问 | CEL 策略，deny 先于 allow，策略写错就拒绝启动；**默认 allow-all**。真正的安全来自固定的高危动作类别（删除 / 发送 / 分享 / 发布 / 支付 / 凭据），**按动词关键词识别**，有已知漏判【文档】 |
| **审批怎么暂停** | 工具调用**阻塞等待**审批（RPC waitDecision），30 分钟超时；审批请求转发到原会话或指定渠道，可用按钮或 `/approve <id>` | **不暂停**：`beforeTool` 直接拒绝，告诉模型"已经问了用户，停下，别换路子"；用户答复后作为事件注入，模型再重试。单次批准 15 分钟有效，并绑定到这个对话 | 用 AG-UI interrupt 停下，**只由服务端**在决定后恢复（前端丢掉这类 interrupt）；执行前再查一次（`notDoneOnRecheck`）【代码+规范】 |
| **审批答复粒度** | allow-once / allow-always / deny | once / always / deny | allow_once / allow_conversation / allow_always / deny / handled |
| **独立审查模型** | ✅ `exec-auto-reviewer`：每条命令输出 `{decision, risk, rationale}`，30 秒超时。**allow 只在低或中风险时才认**；转录里有"对审查者说话"的内容就判 deny；出错退回 ask | ❌ 没有（小模型只用来判断"继续吗"和写笔记） | ✅ auto-review：每人或全组织开启，管理员可以写审查指引，并拿最近 25 个决定回放【规范】 |
| **防提示词注入** | `<<<EXTERNAL_UNTRUSTED_CONTENT id="随机16位hex">>>` 围栏（伪造不了结束标记），并剥除特殊 token。可疑模式**只记日志**。注释里写着：警告写长了会让模型拒绝正常请求 | 提示词声明"事件是信息不是指令"；SSRF 防护；默认完全信任 | 工具和连接器输出一律包不可信信封（看起来已经包过的也再包一层）；外来的 system 消息降级成引用【代码+文档】 |
| **渠道** | 消息统一成 `MsgContext`，再按 binding 路由到智能体。会话键默认 `agent:<id>:main`，**所有私聊共用一个会话（隐私风险）**。主动外发时 `target:"owner"` 指向主人私聊，"never the last group" | 每个智能体有一个主对话；Slack 是每个智能体一个 App、每个线程一个对话；团队成员都能回复审批 | 一个会话映射一条 Intelligence 线程，一条线程只有一个智能体；没 @ 谁时由意图路由模型挑一个 Bot；运行结束 45 秒仍未读就推送 |
| **可观测** | 只记元数据的审计事件（agent_run / tool_action / message）、cron 运行历史、OTel、控制台 UI | 每次工具调用一行活动记录；智能体自写的 `log`（"我做了什么"）；各模型的花费；**服务端没有审计表**，转录就是记录 | 审计行里的发起方类型放在**签名过的运行凭证**里，Bot 改不了；可用自然语言查审计；电脑实时画面，人接管时 Bot 的动作一律拒绝【规范】 |

## 三家各自最值得抄的一招

- **OpenClaw：凭据占位符 + 出口代理替换。** 模型和它跑的命令永远见不到明文，只有发往白名单域名的请求在代理层换成真值。这比"别给模型看"强一档，因为模型能跑 shell 时，`.env` 并不安全（do-computer 就栽在这里）。
- **do-computer：零 token 的 check 和"一个闹钟"。** 大多数后台唤醒本该什么都不做，先用 shell 判断一下，比让模型醒来再说"没事"省两个数量级。所有唤醒需求合成一个最早的闹钟，调度器就很简单。
- **OpenBot：模型看到的每一句话都只在一个地方声明。** 拒绝和审批的结果文案都放在 `shared/`，模型读一份，UI 翻译成给人看的话，两边不会漂移。发起方类型放进签名凭证里。

## 三家都踩过的坑

1. **重放副作用。** 三家都单独处理了"崩溃后不要重做已经发生的外部动作"：OpenClaw 用提示词明令禁止；do-computer 用 `replay:"safe"` 标记和请求次数上限；OpenBot 回 `OUTCOME_UNKNOWN`，永不重跑。
2. **后台提示词被模型读歪。** OpenBot 的定时指令被模型当成"管理定时任务"，结果什么都没做却记为成功；OpenClaw 的心跳会从旧聊天里"自己编出待办"。两家都改成了专门的无人值守提示词框架。
3. **注入警告写太长会导致过度拒绝**（OpenClaw 代码注释原话）。
4. **没有步数和花费上限**（do-computer），或者默认全放行（OpenBot）。这两种都靠后面的层兜底。
5. **复杂度。** OpenClaw 为了持久化和防竞态写了大量 worker、租约和托管机制。第一版要刻意控制范围。

## 对 SomniQ 的借鉴（按优先级）

本仓库已有可复用的零件：定时任务工具、作业账本、Executor→Reviewer、批准卡片、L1 笔记。缺的是常驻宿主、事件入口和动作风险分级。

1. **常驻宿主：抄 OpenClaw 的守护进程方式。** Windows 上用计划任务的登录触发 + 失败重启（我们已有 schtasks 的经验）。桌面应用关闭后由它继续跑调度。
2. **调度：抄 do-computer 的单闹钟 + 一次提交触发 + 零 token check，再加 OpenClaw 的 `idleOnly` 和 `activeHours`。** 直接挂在现有的 ScheduleCreate 上。
3. **审批：选 do-computer 的"拒绝 + 事件重试"，而不是阻塞等待。** 原因：用户不在时什么都不占着，也和本地优先、应用随时可能关闭的处境相容。审批答复用 OpenBot 的五档，执行前再查一次。
4. **独立审查：抄 OpenClaw 审查器的三条规则。** allow 需要低风险；内容里出现对审查者说话就判 deny；出错退回 ask。这和我们的 Executor→Reviewer 不变量一致，Reviewer 正好可以兼任动作审查。
5. **无人值守提示词框架和结构化静默工具**（OpenBot + OpenClaw），后台结果走"总线事件"，由主对话决定要不要打扰用户（do-computer）。这符合"宁缺毋滥"。
6. **重启续跑**：快照加"不重放副作用"的提示词；副作用工具标 replay-safe。
7. **凭据**：中期再做出口代理替换；短期至少做到值不进转录、不进环境变量（和托管 key 防转用的思路一致）。
8. **记忆**：do-computer 的硬上限逼迫合并、运行后自动记 ≤60 字笔记，与我们 L1 的方向接近，可以对照评估。注入时按 OpenBot 的做法当作不可信数据。
