# P0 / P0+：跨文件小修改的读取与验证

目标：已明确范围和替换值的多文件任务，只让模型定位一次、提交一次。相同版本不重复加载，不用整批重试修复局部冲突。文件权限、独立复核、审计和撤销保持有效。**减少的是模型往返和无效读，不是写前校验和写后验证。**

## 可复现的验收

在仓库根目录运行，使用临时工作区、脱敏占位文本和脚本化模型，不读取用户文件，不发送模型请求：

```powershell
cargo test --offline -p tools --lib workspace::
cargo test --offline -p runtime --lib -- visible_reads visible_search_context repeated_windows partial_patch_preserves
cargo test --offline -p aris-chat --lib -- workspace_ tool_search
cargo test --offline -p runtime --lib -- tool_search dynamic_tool_routing calling_a_deferred_tool
cargo test --offline -p tools --lib tool_search
cargo test --offline --manifest-path desktop/src-tauri/Cargo.toml --lib -- token_window system_prompt workspace_batch_intent tool_routing change_review --test-threads=1
```

| 场景 | 可复核结果 | 证据边界 |
|---|---|---|
| 2026-12-30 UTC 历史任务 | 311 秒，19 次模型请求，19 次工具调用：8 次读、8 次编辑、2 次 Shell、1 次搜索 | 6 份文件；同一文件有 3 个不相交窗口，不是同一段文字读了 3 次。记录未保留的请求正文不能用来推断失败原因。 |
| 已知窗口回放 | `read_files` 的 8 个窗口只加载 6 份快照，另 2 次命中，输出顺序不变 | `workspace_replay_six_files_eight_windows_and_verified_changes` 还检查短版本引用、CRLF、6 条审计记录及单文件撤销。 |
| 无预热的会话回放 | 3 次脚本化模型迭代、2 次顶层工具调用、0 次单独 `read_file`，6 个文件、8 处替换均校验成功 | `aris-chat::workspace_tests::workspace_cold_conversation_replay_search_patch_and_report` 通过完整基础目录、实际路由和预算、双协议共用的原生定义投影、真实 `ConversationRuntime`、权限策略和临时文件。由模拟模型选择动作，不能据此推断真实模型的耗时、选路概率或 Token 降幅。 |
| 强制漏选 | 4 次脚本化模型请求、3 次顶层工具调用，同一用户回合完成 6 文件 8 处 | `workspace_missed_route_recovers_in_the_same_turn` 仅把首发路由输入换成中性提示，初始无两项批量定义；请求 2 已有 `operations` 和 `files` 参数。只多一次精确 `ToolSearch`。 |
| 只读权限 | 同样可发现两项，修改被拒，6 份原文均保留 | `workspace_discovery_does_not_grant_write_permission` 检查错误回执和每个文件。若目录本身移除了写工具，则连检索也不能返回它。 |

已知窗口和冷启动是两项独立测试；冷启动不会先跑 `read_files`。`readMetrics.snapshotLoads/snapshotHits` 统计单次工具调用的快照加载与命中，不统计元数据查询、写锁内的版本比对、流式大文件或外部工具的 I/O。冷启动搜索 6 次加载，批改预检 6 次命中，写后强制验证另有 6 次加载。计数器不会把重复内容算作新证据。

**2026-12-30 回归**：`cargo test --workspace --locked --offline -- --test-threads=1` 共 2,043 项通过、14 项忽略、0 失败。Windows 受限沙箱拒绝 Notebook 子进程启动，获准后在沙箱外全量复测通过。`aris-chat` 的 5 项 `workspace_tests` 另以 5 线程并行通过。Tauri 相关 25 项、桌面 `src/chat/tests/model.test.ts` 32 项通过，前端生产构建通过。未调用线上模型、部署或重启桌面客户端。

## 运行规则

1. **选择工具。** 识别“六份材料”“12 个文件”等数量＋文档量词、不同文本路径及原有复数表达。避免因序号、只读请求或解释性示例误选批量写入，不按具体字段或编号做特判。 桌面普通聊天根据本轮意图、最近实际用过的工具和现有工具目录选择能力。编号等简短补充不是修改授权；范围不清先问。已知多处位置用 `read_files`；未知位置用一次 `WorkspaceBatch` 的 `search_context`。已有最新锚点和版本时可以直接改。依次依赖前一条结果的单文件修改仍用 `multi_edit`；整文件事务仍用 `write_files`。
2. **复用字节。** `runtime::FileContext` 按会话、工作区和真实路径隔离，匿名调用只在本次共享。每次重查权限和打开句柄的版本标识；不支持可靠标识时不复用。小文本快照小于 512 KiB，全进程最多 64 份，最多复用 60 秒；`refresh: true` 强制重载。同路径读取合并，不同路径并行。小范围 `grep` 保留正则、UTF-8 和二进制判定；大目录正则检索不污染快照缓存。
3. **复用上下文。** `search_context` 一次接收 1–16 个字面量，按文件合并相邻窗口并返回行号和版本。`offset` 从 0 开始，输出行号从 1 开始。检查 `skipped`、`truncated` 和失败项，不能把不完整搜索当作完整覆盖。只在当前模型请求里，同路径、同版本、同行号、相同原文且能节省空间的窗口才会变为 `alreadyVisible` 和 `missingWindows`。压缩掉的原文、失败结果、截断预览和强制刷新不作重复引用；会话存档和桌面仍保留原结果。
4. **按文件发布。** `WorkspacePatch` 需要 `WorkspaceWrite`，1–16 个已有 UTF-8 文件，每文件 1–64 个在原文中唯一、互不重叠的锚点；参数上限 8 MiB，修改前后单文件均不得超过可撤销文本上限 2,000,000 字节。要求 `expected_revision`，可用对应路径和会话的 `revisionRef`。拒绝重复目标；在写锁内再次比对真实字节版本。每文件一次原子替换、一条独立审计记录。**不是跨文件全有或全无的事务。**
5. **恢复与复核。** `published` 表示已写入；`verified` 表示写后磁盘 SHA-256 与预期一致。任何失败都会标记整次工具结果为错误，但保留成功文件的 `changeId`、差异和撤销入口。只对 `unpublished` 中仍需修改的文件刷新和修正。部分发布后拦截原样重放；审计异常或写后校验失败不得自动重写。字节一致不证明选对了材料或编号，不替代独立 Reviewer。

## 清理边界

删除按 `offset/limit` 保存完整 JSON 的旧缓存、为命中缓存而提前通读计算哈希的路径、工具层重复的 `write_files` 预读。并行窗口、文本校验、版本检查、审计回执复用共享实现。旧单文件 API、整文件事务、专用文档读取和审查功能仍保留。没有新增任意脚本执行入口。
