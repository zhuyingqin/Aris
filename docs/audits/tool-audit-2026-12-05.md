# 工具全量审计（2026-12-05）

起因：Chat 里 `grep_search` 跑了 8 分多钟，界面上四张工具卡都显示"运行中"，按 Stop 也停不下来。
审计按四路并行：文件/搜索、进程执行、网络/检索、执行管线+界面。每路排在前面的结论都对照代码抽查过。
行号以当时的工作树为准（`file_ops.rs` 含未提交的 grep 修复）。

**同日第二批已修（未提交，单测通过，未在应用内实测）**：P1 第 5、6、7、8、9、10、11、12 条，以及 P2 第 21 条。
- 并行批次恢复：`DesktopToolExecutor::execute_output_batch` 改为把只读批次交给线程化的 `execute_batch`。
- 每批跑完立即发出结果：`announce_tool_results`。
- 新增 `chat-tool-start` 事件。界面显示"等待执行"；Stop 或失败后，没拿到结果的卡片标为"已中断"。
- 工具事件按 id 找它所属的那一轮。
- glob/grep 共用一套预算：可被 Stop 中断，45 秒上限把收集文件列表也算在内。glob 只遍历模式里写死的那段目录，不越出可读根目录；在 Windows 上不区分大小写，不再反复读取文件时间。
- git 返回空列表时改为逐个遍历，嵌套仓库和子模块会展开查找。
- Notebook 三个工具接上 Stop；单元格超时后中断 kernel；`RunOptions.cancel` 会阻止后续单元格启动，计算任务的 notebook 也接上了。

第一批已修（未提交）：`grep_search` 加了单文件 16 MiB 上限、二进制嗅探、跳过 node_modules 等目录、45 秒预算、按 head_limit 提前停止，并在结果里用 `note` 说明为什么不完整。测试在 `crates/runtime/src/tests/file_ops.rs`。

## 一、今天这次卡住的完整原因

1. 本机没装 `rg`，项目也不是 git 仓库，于是 grep 逐个遍历全部约 15.8 万个文件（其中 4 个 node_modules），还把 2 个 3 GB 的文件整个读进内存。已修。
2. **桌面执行器把并行批次改成了逐个执行**：`desktop/src-tauri/src/engine.rs:2862-2876` 重写了 `execute_output_batch`，变成顺序循环。从 3867fe21（0.4.60）起，`KernelToolExecutor::execute_batch` 里写好的并行实现再也没被调用过。所以一个慢工具会堵住同一条消息里的所有工具。
3. **工具结果要等整条消息里所有工具都跑完才统一发出**（`crates/runtime/src/conversation.rs:2140-2146`）。
4. **没有"已开始"事件**。前端用 `output === undefined` 判断运行中（`desktop/src/chat/ChatMessage.tsx:212`、`:762`），所以排队的工具也显示成"运行中"。只有真正在跑的工具才有心跳。
5. **Stop 只能在两次工具之间生效**。`grep_search`、`glob_search`、`read_file`、`ToolSearch`、Notebook 系列都拿不到 `should_cancel`（`crates/tools/src/lib.rs:1763`、`1873-1874`、`1930-1938`、`1946`）。
6. **内置工具没有统一的超时**。心跳里的 `timeoutMs` 只对 `mcp__*__browser_*` 有值（`crates/chat/src/lib.rs:68-82`）。

折叠（ActivityFold）不是原因：正在运行的工具本来就不会被折叠。

## 二、问题清单（按建议修复顺序）

### P0 安全 / 数据完整性
| # | 工具 | 位置 | 问题 |
|---|---|---|---|
| 1 | WebFetch | `crates/tools/src/lib.rs:879`、`:894`；`web.rs:667,691` | `allowPrivateNetwork` 由模型自己填写，工具权限只是只读，也不弹确认卡。网页里的提示注入就能让它访问 127.0.0.1 上的 Jupyter、VS Code 服务器、路由器管理页。 |
| 2 | LiteraturePdfDownload | `literature.rs:12409-12428`、`:13408` | 只检查链接以 http(s) 开头，没有内网地址校验；用默认重定向，最多跟 10 跳到内网；内容以 `%PDF` 开头就会存盘。没有复用 WebFetch 的地址校验。 |
| 3 | change_revert | `crates/runtime/src/change_ledger.rs:532→570` | 直接写入或删除账本里记录的路径，不做工作区/插件仓边界检查。账本就在工作区里，模型能用 write_file 伪造一条记录。 |
| 4 | KnowledgeUpsert | `knowledge.rs:254-258`、`:312-316`、`:401-402` | 只要 question/answer/statement 不变，"已确认"状态就保留，但 evidence/relations/source 会被整表替换（传空数组等于清空证据）。这违反"AI 只写草稿"。 |

### P1 卡死 / Stop 无效（和今天同一类）
| # | 工具 | 位置 | 问题 |
|---|---|---|---|
| 5 | 全部工具 | `engine.rs:2862-2876` | 并行批次失效（见第一节第 2 条）。 |
| 6 | 前端 | `ChatMessage.tsx:212/762`，`useChatRun.ts:428-441` | 排队的工具显示成"运行中"；Stop 之后卡片也不会结束，要等后端迟到的结果。 |
| 7 | glob_search | `file_ops.rs:4669-4676` | 允许用工作区的**上级目录**当搜索根（`root.starts_with(base)`），`path:".."` 或 `C:/` 会把整个盘遍历一遍。 |
| 8 | glob_search | `file_ops.rs:2829-2849`、`3084-3183` | 没有任何上限：不跳过依赖目录，没有时间预算；每个文件都要 canonicalize；排序用 `sort_by_key` 反复 stat，全部排完才截取前 100 条。 |
| 9 | glob/grep | `file_ops.rs:3121-3156` | `git ls-files` 对被 .gitignore 忽略的目录、嵌套仓库、子模块返回空且退出码 0，结果被当成"一个都没有"，不会改用其他方式重新找。模型看到的是 0 条结果，没有任何提示。 |
| 10 | grep_search | `file_ops.rs` | 45 秒预算从文件列表收集完之后才开始计时，收集文件列表这一步仍然没有上限；也没接 Stop。 |
| 11 | NotebookExecute/Run/Sweep | `lib.rs:1930-1938`；`notebook.rs:70-148`；`sweep.rs:93-145` | 拿不到 should_cancel；`timeout_secs` 没有上限；Run 的超时按单元格计算，Sweep 的网格大小也没有上限。`KernelManager::interrupt` 已经有了，只是没接上。 |
| 12 | Notebook | `crates/notebook/src/kernel.rs:1050-1074` | 超时后不中断 kernel，代码继续在 kernel 里跑，之后每次调用都要排队再超时一次。 |
| 13 | Notebook | `kernel.rs:570-603`、`947-1048`、`1053-1060` | kernel 死掉检测不到，要等满超时；shell 回包不核对 msg_id，一次超时之后回包永久错一位，导致假失败。 |
| 14 | ComputeJobSubmit（本地） | `crates/compute/src/runner.rs:108-114,210-211` | 没挂 Job Object，读管道的线程无条件 join。如果命令拉起了常驻后台的子进程，job 会永远停在 running。 |
| 15 | ComputeJobSubmit（远程） | `compute.rs:4211-4253`、`2249-2265` | 等待没有截止时间；远端节点掉线也不把 job 判为失败。 |
| 16 | bash/PowerShell/REPL | `process_registry.rs:528-530`；`lib.rs:4862`、`305`、`1617` | 子进程继承了标准输入，没设 `GIT_TERMINAL_PROMPT=0`、`PIP_NO_INPUT` 等环境变量；REPL 不传超时就永远不超时；bash/PowerShell 的超时没有上限。 |
| 17 | bash/REPL | `crates/runtime/src/bash.rs:610-689`；`lib.rs:4937` | Windows 上 `Command::new("bash")` 实际会解析到 System32 里 WSL 的 bash.exe（本机实测），REPL 的 sh/bash 在本机会失败；探测步骤也没有超时。 |
| 18 | LiteratureSearch | `literature.rs:719-757`、`:971`、`:2334` | saturate 模式的预算不含第一遍；snowball 又另起一个 300 秒预算，一次调用可以跑 15 分钟以上。 |
| 19 | 文献检索链 | `literature.rs:9063-9115`、`:11362` | 重试循环和 Retry-After 的等待都不检查取消，Stop 要约 105 秒才生效，Scopus 约 210 秒；`scopus_probe` 完全不可取消。 |
| 20 | WebFetch | `web.rs:3420-3423`、`3602-3626`、`:3740` | 读响应体只有每次读的超时，没有总时限；DNS 解析没有超时；经重定向到 arXiv 时可能卡在不可取消的等待上（`literature.rs:8994`）。 |

### P2 状态错乱 / 失败被当成成功
| # | 位置 | 问题 |
|---|---|---|
| 21 | `desktop/src/chat/useChatStream.ts:254-282`、`551-589` | 工具事件完全不看 `turnId`。Stop 后马上发新消息，旧一轮迟到的结果会写到新一轮的同名卡片上，而新卡片的真实结果被当成重复丢弃。 |
| 22 | `engine.rs:2505`、`:2425` | Stop 时把已经成功完成的结果丢掉，换成"未执行"。bash 已经改了文件，模型却以为没改。 |
| 23 | `conversation.rs:1818-1819` | 检查点失败直接 `?` 返回，留下没有配对结果的 tool_use，下一轮发给 Anthropic 会报 400。 |
| 24 | `engine.rs:2439-2442`；`tool_output.rs:243-256,799-814` | 判断是否出错用的是截断后的文本（已经不是合法 JSON），Notebook/REPL/docx 的大输出报错会显示成功。 |
| 25 | `engine.rs:2616-2860`、`10814-10819` | 串行工具 panic 没被捕获，整轮的工具结果全部丢失。 |
| 26 | `tool_outcome.rs:56-70`；`engine.rs:2742-2751` | ComputeJobSubmit 的 Failed/TimedOut/非零退出码都返回 Ok。 |
| 27 | `file_ops.rs:1207,1601,1726,2375` | 文件已经写进去了，但账本写失败时返回 Err；模型用旧 revision 重试会撞 revision_conflict。 |
| 28 | `literature.rs:12601-12613` | OpenAlex 出故障（TLS、429、5xx）时，提示变成"没有开放 PDF"。 |
| 29 | `session_index.rs:1062-1068` | 不存在的 session_id 返回空数组；存在的则整段会话一次全部返回，不受数量限制。 |

### P3 其他
- read_file 读 PDF 没有大小上限，每次分页都重新抽全文（`file_ops.rs:529-546`、`pdf_render.rs:242-251`）；大文件读取前先算一遍完整的 SHA；GBK 大文件会整个读进内存（`lib.rs:2965-2981`、`file_ops.rs:753-764`）。
- 前台命令的输出全部缓存在内存，没有上限（`process_registry.rs:637-657,792-797`）。
- memory 工具执行 replace/remove 时如果不给 old_text，空串会匹配全部条目（`lib.rs:2486,2494` → `hot_memory.rs:290,334`）。
- write_file 会强制改回原文件的换行符；GBK 文件能读不能写（`file_ops.rs:2687-2696`、`1101-1121`）。
- glob 在 Windows 上区分大小写，语义还取决于本机有没有 git/rg；目录名里的 `[ ]` 没有转义。
- PowerShell 输出解码没有 GBK 兜底（`lib.rs:7864`）。
- 文献检索的 http_client 跨主机重定向时会带上 `x-api-key`/`X-ELS-APIKey`（推测，前提是服务商真的发跨域 3xx）。
- WebFetch 在进程内抽取不可信 PDF 的文本，没有时间上限。
- 旧项仍在：`knowledge.rs:1005` 的 `stable_hash` 用 DefaultHasher；`runs.rs:86`、`sweep.rs:99` 的 id 精度只到毫秒；notebook/sweep 的 `resolve_path` 接受绝对路径；bash 前后各做一次工作区快照，且这一步不可取消。
- 协作 Host 表只在删除会话时清理（`collaboration.rs:68-87`）。
- 审批/提问卡片没有超时（按设计如此），交互回合会一直占着运行位。

## 三、旧审计（2026-08-19）项的现状
- web.rs 重定向转发认证头：**已修**（`strip_credential_headers`）。
- runs.rs 非原子写：**已修**。
- 检索工具不在 is_error 判断清单里：**基本已修**，但 ComputeJobSubmit 仍不在清单里。
- DefaultHasher、毫秒 id、notebook 接受绝对路径、bash 快照：**仍在**。

## 四、审查后排除的猜测
- 长路径（`\\?\`）导致误判越界：实测正常。
- docx/LibreOffice/PDF 渲染子进程：都有 120 秒超时、Job Object 和取消。
- bash/PowerShell/LaTeXCompile/Sleep：取消和杀进程树的链路是通的。
- Schedule*、Job*：去重、原子写、卡片取消都正常。
- WebSearch、SomniImage、ChatGptWebConsult：失败会报错，也能取消。
