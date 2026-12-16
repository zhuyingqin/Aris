# 死代码 / 待遗弃代码审计（2026-12-05）

只读审计，未删除任何东西。三路并行：Rust 后端、前端、退役功能残留与兼容代码。每条都有跨文件引用证据，关键条目已由主会话再次 grep 复核（标 ✔）。
前情：`docs/development-logic/redundancy-audit-2026-11-14.md`、2026-11-28 冗余审查。

分组含义：
- **A 可直接删**：没有生产路径，删掉不影响用户。
- **B 只被测试养着**：生产走不到，只有单测在引用；删时连测试一起删，或改成 `#[cfg(test)]`。
- **C 需要产品决定**：功能做了一半、入口没了，或者涉及用户数据和外部行为。

---

## A. 可直接删

### Rust

| # | 内容 | 位置 | 证据 | 规模 |
|---|---|---|---|---|
| R1 ✔ | 两个 String 版 `execute_batch` 覆写 | `desktop/src-tauri/src/engine.rs:3004`、`crates/chat/src/lib.rs:1979` | runtime 只调 `execute_output_batch`（`conversation.rs:2032`）；Mcp 版唯一调用方是 Desktop 版。**注意**：`KernelToolExecutor::execute_batch`、`SubagentToolExecutor::execute_batch` 是活的 | ~70 行 |
| R2 ✔ | `crates/runtime/src/remote.rs` 整个文件 + `tests/remote.rs` | `lib.rs:252-256` 重导出 12 个名字 | 模块外引用 0（claw-code 上游代理遗留） | 402 行 |
| R3 | OAuth 登录那一半：`generate_pkce_pair`、`generate_state`、`code_challenge_s256`、`loopback_redirect_uri`、`parse_oauth_callback_*`、`clear_oauth_credentials` 及相关类型；`AnthropicClient::from_env`、`AuthSource::from_env(_or_saved)`；`RuntimeConfig::oauth` | `runtime/src/oauth.rs:233-320`、`api/src/client.rs:184,307,632`、`config.rs:42,373` | 只有 tests 引用；服务的 CLI login 已于 2026-08-08 删除。刷新链路的去留见 C3 | ~300–400 行 |
| R4 | meta 事件日志：写入端 `JsonlEventSink`/`MetaLoggingLevel`、配置 `meta_logging`；个人资料页对 `meta/events.jsonl` 的读取 | `runtime/src/event_sink.rs:182-569`、`config.rs:46-57,316`、`profile.rs:424,520,760-823` | `JsonlEventSink::new` 只在本文件测试；开关 `ARIS_META_LOGGING` 随 CLI 删除；本机 SomniQ 目录下无此文件。⚠ `save_trace.sh` 写的 `.aris/meta/events.jsonl` 是另一个文件，别动 | ~350 行 |
| R5 ✔ | `memory_governance_update/delete`（无条件返回 Err 的桩） | `memory.rs:1814,1825`、`lib.rs:969-970`、`tauri.ts:684-687` | 前端包装只在测试 mock 里 | ~40 行 |
| R6 | `typeset_history_create/list/read` 及 `create_history_at`、`history_entries`、`history_summary`、`TypesetHistoryEntry/Summary`、重命名时迁移 history 目录的代码 | `typeset_state.rs:2792,2838,2847,355,367,2572-2582`、`tauri.ts:1806-1816,1950-1961` | 已被修订账本的恢复功能取代；包装只在 `Typeset.test.tsx` | ~150 行 |
| R7 | `literature_read/write_annotation_export` | `desktop/src-tauri/src/literature.rs:1798,1818` | 前端从无入口；**接受 webview 传入的任意绝对路径做读写**，留着就是攻击面 | ~50 行 |
| R8 | `literature_rag_search` 命令 | `literature.rs:1008` | 页面实际走 `projectRagSearch`；底层 `search_literature_at` 另有调用方，保留 | ~30 行 |
| R9 ✔ | desktop 的 `rusqlite` 依赖 | `desktop/src-tauri/Cargo.toml:53` | desktop 源码里一处 `rusqlite` 都没有（runtime/tools 已带同版本） | 1 行 |
| R10 | 过时的 `#[cfg_attr(not(test), allow(dead_code))]` | `chat_events.rs:65` | `turn_id()` 在 `collaboration.rs:776,782,933` 有生产调用；只删属性 | 1 行 |
| R11 ✔ | 全仓 0 引用（连测试都没有）：`is_answer`、`with_additional_context_overhead_estimated_tokens`、`in_flight_plugin_runs` + `InFlightPluginRun` | `bulk_job.rs:224`、`conversation.rs:1293`、`plugins/lifecycle.rs:405-413` | 11-14 审计已点过 `in_flight_plugin_runs` | ~40 行 |
| R12 | 二进制旁 `share/aris/skills` 技能目录查找 | `crates/tools/src/lib.rs:3855-3864` | CLI 安装布局；Tauri 打包不会生成这个目录 | ~12 行 |

### 前端

| # | 内容 | 证据 | 规模 |
|---|---|---|---|
| F1 | `styles.css` 死类规则：446 个类、约 794 条规则（只算选择器每一项都含死类的规则）。大头：旧设置页 `st-*`（约 2098–4470 行）、`sp-usage-*`（✔ 只有 `sp-usage-hero` 在用）、`sp-bridge`、`sp-remote-capability`、`sp-role`、`sidebar-user-*`、`sched-*`、`mcp-page/list/detail`、`ext-tile/preset/config`、`file-change-*`、`memory-governance-*` | 已排除 129 个动态拼接前缀的类；cascade 段（21273 行起）内的 399 行单独一批删 | ~4565 行 |
| F2 | `literature/Literature.css` 死类：`lit-answer-chain*`（✔ 0 引用）、`lit-evidence-*`、`lit-brief*`、`lit-card*`、`lit-review*`、`brief-col-*` 等 218 个类 | 已删的文献详情页、证据链、结构化简报 UI 的残留 | ~2028 行 |
| F3 | 其他 CSS：`Mail.css`（am-chart 等）、`Typeset.css`、`SettingsLayout.css`、`ModelsSettings.css`、`PaperReadingPanel.css`、`Workflows.css` | 同上 | ~240 行 |
| F4 | i18n 死键：settings 140 个（含 `fieldBochaKey`、`keyPaste*`、`summary*`、`advanced*` 等旧的“各家 provider 填 key”页）、literature 132、typeset 28、extensions 15、scheduled 8、pdf 5、chat 2、tasks 1 | 抽查 12 个键，都只出现在定义处；没有顶层动态取 key | ~1150 行 |
| F5 ✔ | `chat/NewTaskDialog.tsx` + `.css` + 测试 | 只有自己的测试引用；0.4.66 起被待办看板取代 | ~440 行 |
| F6 | `desktop/connectors/`（gmail、outlook-email 6 个文件） | `connectors.rs` 已删；全仓无引用；`desktop-dead-code-cleanup.md` §1.1 本就计划删 | 15 KB |
| F7 ✔ | `src/assets/company-logo.png` | 0 引用 | 780 KB |
| F8 ✔ | `package.json` 的 `@tauri-apps/plugin-updater` | 前端零 import；更新检查走 Rust 命令。Rust 侧 `tauri-plugin-updater` 保留。（早先的 `@xterm/*`、`mathlive` 已不在依赖里；`svgedit` 被 `prepare-figure-editor.cjs` 用，保留） | 1 行 |

### 退役功能残留

| # | 内容 | 位置 |
|---|---|---|
| L1 ✔ | WebSearch 工具描述写着 “Legacy providers remain available for … headless callers”，每轮都进 prompt，但 headless 调用方已不存在 | `crates/tools/src/lib.rs:932` |
| L2 | 过时注释：`model_unavailable` 说是给 CLI 做模型回退用（实际给摘要器判断永久错误）；`INTERRUPTED` 说是 SIGINT（实际是 Stop 按钮）；多处“Desktop and CLI”字样；`tools/sync_main_skills.sh` 提到已不存在的 `meta_opt` | `conversation.rs:646,666`、`runtime/src/lib.rs:434`、`chat/lib.rs:559` 等 |
| L3 | 官网迁出后的残留：根目录 `.dockerignore`、`.gitignore:80` 的 `site/temp_release_*/`、`image-assist-network.md` 里指向 `../../site/server/` 的失效链接。⚠ `crates/remote-protocol` 必须留，Site 仓库通过 git 依赖它 | 根目录、docs |
| L4 | `AGENTS.md` 产品定位仍写 “CLI and shared Rust crates…” | `AGENTS.md` |

---

## B. 只被测试养着

| # | 内容 | 位置 |
|---|---|---|
| B1 | 文献库只被测试用到的方法（对应 tools 层包装早已删）：`library_relation_snapshot`、`update_library_saved_searches`、`full_text_search`、`append_screen_decision`、`append_evidence_card`；`library_full_text_search_at`、`library_storage_status_at`、`library_trash_items_at`；`full_text_search_literature_at`；`knowledge::rebuild_chunks_at` | `runtime/src/literature.rs:1102,1501,1627,2389,2419`、`tools/src/literature.rs:4663,4793,5155`、`pdf_rag.rs:931`、`knowledge.rs:559` |
| B2 | MCP 资源接口 `list_resources`/`read_resource` 及类型，产品从未暴露 | `mcp_stdio.rs:1319,1327` |
| B3 | 只给测试用的便捷外壳：`route_chat_tools`、`execute_bash`、`multi_edit_file`、`run_managed_command`、`discover_tools_resilient`、`resolve_saved_oauth_token`、`resolve_openai_executor_config`、`performs_retrieval`、`compact_session_event_log`（另有 example 用）。建议改为 `#[cfg(test)]` | 各处 |
| B4 | 前端：`literature/MathText.tsx`（✔ 只被两个测试引用，删前先改 `mathClipboard.test.tsx`）；小函数 `rejectedText`、`latestTodosFromTurns`、`shouldPreventDesktopClose`、`ALL_WORK_TASK_STATUSES`、`transportKind`/`devBackendUrl` | `desktop/src/...` |

### 兼容与迁移代码（用户磁盘数据，不能简单当死代码）

| # | 内容 | 建议 |
|---|---|---|
| M1 | 前端 `aris-*` localStorage 键的兼容读取（v0.4.6，2026-07 改名留下） | 现在删最多丢侧栏宽度和最近使用列表；可 0.5 删。`somniq-hide-mail` 仍在用，不是死的 |
| M2 | `~/.config/aris` → `~/.config/SomniQ` 迁移（`state.rs:66-104`） | **先做 C8**（热记忆还写在旧目录），否则不能删 |
| M3 | `migrate_legacy_knowledge_memory`（`knowledge_memory.rs:114-138`），迁移源是 v0.3.0 以前的文件，却**每次构建 system prompt 都调用** | 直接删，或至少改成启动时跑一次 |
| M4 | 项目内 `.claude/{sessions,run-state}`、`.clawd-agents` 迁移（`paths.rs:271-300`） | 7 月以后没打开过的项目会看不到旧 session；0.5 时写进发版说明再删 |
| M5 | `chat-ui-sessions.json` 整文件存储改为每个 session 一个文件 | 成本很低，0.5 删 |
| M6 | 旧 HTTP 托管网关 `106.53.28.124:18080` 的退役改写 | 等该网关下线、多数用户升过 0.4.73 再删 |
| M7 | 旧 `scheduled-tasks.json` 只读列出、从未迁移（`scheduled.rs`） | 一次性迁到 TOML，或者干脆不读 |
| M8 | 旧 session、旧工具输出的识别（`LEGACY_BLANK_RESPONSE_*` 等）、`papers/library.json` 导入 | **保留**：session 和文献库是用户永久数据 |
| M9 | 给模型用的兼容工具别名 `LiteratureSearchProtocolCreate`/`LiteratureSearchExecute`（0.4.75 起） | 内置 skills 已 0 引用；设一个弃用期后删 |
| M10 | `prepare-resources.cjs` 清理 tectonic/typst 残留 | 所有构建机 `resources` 干净后删 |

---

## C. 需要产品决定

| # | 问题 | 现状 | 待定 |
|---|---|---|---|
| C1 ✔ | **TencentDB 删了又加回来了** | 0.4.43 发版说明写整体删除，0.4.62 又加回 PostgreSQL 投影：`tencentdb_memory.rs`（212 行）+ `postgres`、`postgres-native-tls` 两个重依赖；只能用环境变量 `SOMNIQ_TENCENTDB_MEMORY_URL` 开启，没有界面入口 | 删掉，还是明确写成隐藏功能 |
| C2 | research_memory v1（5341 行 + 测试 1929 行，schema v1–v7 迁移） | 生产里唯一的调用是 `memory_governance_read_scenario`，而它的前端包装只在测试里用；`memory.rs` 另有约 300 行只为 v1 测试保留的渲染函数；本机 v1 库最后写入 2026-09-08 | 先把 v2 还在用的 3 个 helper（`canonicalize_research_memory_text` 等）搬走，再删 v1；用户磁盘上的 v1 数据是保留、导出还是不管 |
| C3 ✔ | **程序会读取用户 Claude Code 的凭据和配置**（claw-code 遗留） | (a) 选了 Anthropic 但没填 key 时，回退去读 `~/.claude/credentials.json` 和 macOS 钥匙串里的 `Claude Code-credentials`（`api/src/client.rs:742-750`），桌面端两处可达（`chat/lib.rs:2743`、`engine.rs:11819`）。(b) `ConfigLoader` 读 `~/.claude.json`、`~/.claude/settings.json`、项目里的 `.claude/settings(.local).json`（`config.rs:198-260`），影响权限模式、沙箱、**hooks（用户在 Claude Code 里配的 hooks 会在 SomniQ 里执行）**，以及 system prompt 的 Runtime config 一节。CI 依赖这一点（`ci.yml:77-80`）。(c) MCP 的 `sdk`/`claudeai-proxy` 传输只解析不实现 | 是否改为只读 `~/.config/SomniQ/settings.json`，并停止读取 Claude 的凭据。**有安全和合规风险，建议优先定** |
| C4 | 知识库审阅界面不可达 | `desktop/src/knowledge/` 约 1557 行没有路由（0.4.73 断开）；后端 `knowledge_load/search/upsert/confirm/reject/generate` 及约 200 行 `generate_candidates` 等在生产中不可达；**AI 用 KnowledgeUpsert 写的草稿永远没人能确认** | 接回入口，还是整体移除（连同 KnowledgeUpsert 工具） |
| C5 | Git 暂存入口没了 | `GitWorkspace.tsx:1345` 的“提交暂存更改”要求 `stagedPaths.length > 0`，但应用里已经没有暂存按钮，只能先在外部 `git add`；`git_stage`/`git_unstage` 命令仍在 | 补回暂存按钮，或者移除提交功能 |
| C6 | Typeset PDF 内查找是半成品 | `typeset/pdfSearch.ts`（129 行）只被测试用；`PdfPage.tsx` 的 `searchHighlights` 属性从没有调用方传值 | 接上，或连同 `.typeset-pdf-search-*` 样式一起删 |
| C7 | 记忆 v2 inline 写入从未接线 | `record_inline`、`ResearchMemoryV2InlineWrite`、`validate_inline`、`tool_episodes_for_turn` 只有测试用 | 与记忆系统方案 v3 一起定 |
| C8 | 旧品牌目录 `~/.config/aris` 仍是热记忆的实际存储 | `hot_memory.rs:103-115`；本机今天还在写 | 搬到 SomniQ 目录并写迁移；之后 M2 才能删 |
| C9 | 会话向量召回管线没有生产方 | `pending_session_embedding_inputs`、`upsert_session_message_embeddings`、`search_sessions_hybrid`（缺 embedding 模型） | 留待向量召回方案 |
| C10 | `crates/host`（somni-host，743 行） | 工作区内没有依赖方，只在 Android 计划文档里出现；不在 CI 矩阵（但 CI 注释称覆盖每个 crate） | 移到手机分支，或保留并补进 CI |
| C11 | Claude/Codex 技能目录兼容 | `ARIS_ENABLE_CLAUDE_SKILLS` 默认关且无界面开关，但只要设置了 `CODEX_HOME`，`CODEX_HOME/skills` 就会自动加入，没有开关 | 删掉，或统一成可见开关 |
| C12 | 用户自配 Tectonic（`ARIS_TECTONIC`/`SOMNIQ_TECTONIC`） | 只在 prompt 里提示模型，`LaTeXCompile` 不会调用 | 保留与否 |
| C13 | 网页搜索旧 provider（bocha、brave、exa、zhihu、duckduckgo 等） | 默认已是 DeepSeek，设置页的 key 输入框已删，只能靠环境变量配 key（F4 那批死文案就是它们的）。Semantic Scholar 文献检索仍在用，不是残留 | 是否保留只能靠环境变量启用的 provider |
| C14 | 摘要模型猜测表的最后一处 | `crates/chat/src/lib.rs:2992-2998` 对 Claude 仍按家族猜 `claude-haiku-4-5-20251001`，和同一函数里“从不按家族推断”的注释自相矛盾 | 对齐 11-19 的原则 |
| C15 | MCP 远程传输只解析不执行 | `mcp_client.rs:7-14` 有 Sse/Http/WebSocket/Sdk/ClaudeAiProxy，`mcp_stdio.rs:1382` 只会启动 Stdio | 实现 HTTP MCP，或至少删掉 Sdk、ClaudeAiProxy |

## 11-28 审计条目的现状

| 条目 | 现状 |
|---|---|
| `import_typeset_image_bytes_at` | 已改为 `#[cfg(test)]`，可以关闭 |
| `work_task::create_core` | 已改为 `#[cfg(test)]`，可以关闭 |
| `SCOPE_SCOPUS_PREFLIGHT_SAMPLE_SIZE` | 是活的（`workflow.rs:607` 的 `cfg(not(test))` 分支），原结论是误报 |
| `should_quote_scopus_query`、`figures_export_raster` | 已删除 |
| npm `@xterm/*`、`mathlive` | 已不在依赖里 |

## 确认不是死代码（防止下次误报）

- `KernelToolExecutor::execute_batch`、`SubagentToolExecutor::execute_batch`：经 trait 默认的 `execute_output_batch` 走到。
- `plugins/ui.rs` 的 4 处 `allow(dead_code)`：在 `deny_unknown_fields` 下必须能接受这些字段。小问题：`MetricInput.tone` 接受了但渲染时没用上。
- `devserver`、`memory-eval` 两个 feature 和各 examples：开发与评测工具。
- `crates/computer`、`crates/remote-protocol`、`svgedit`、`somniq-hide-mail`、项目内 `.aris/`、斜杠命令 `slash_commands.rs`、约 70 个 `ARIS_*` 内部环境变量：都在用。
- `aris-cli`、`commands`、`compat-harness` 三个 crate 和内置 Tectonic/typst 代码已删干净；`site/`、`deploy/` 已不在仓库。

## 建议的删除顺序

1. **A 组一次性删**（不改用户可见行为，约 1.1 万行含 CSS）：CSS 按前缀分批删，每批跑一次 `npm run build`，再看一眼设置、文献、定时任务页面；Rust 部分跑 `cargo test --workspace` 和 desktop 测试。
2. **B 组**：测试专用外壳改成 `#[cfg(test)]`；文献库那批连测试一起删。
3. **C 组按优先级定**：C3（读 Claude 凭据/hooks）> C1（TencentDB）> C4（知识库草稿无人确认）> C5（Git 暂存）> 其余。

## 2026-12-06 已删除（A 组，未提交）

- Rust：R1–R12 全部；R3 只删了登录那一半（`api` 的 `from_env*` 与凭据回退留待 C3）；R4 删后个人资料页不再合并 `~/.config/SomniQ/meta/events.jsonl`；R1 删除时把 Mcp 层“同批有 MCP 调用时本地只读工具仍并行”的逻辑移到了实际在用的 `execute_output_batch`。顺带删掉 `RunEntry` 两个不再被读的字段。
- 前端：F1–F8 全部（共约 −10.4k 行）。保留了 `Workflows.css` 的 `.not-started`/`.revision-required`（`statusClass()` 动态拼出）、`evidenceRole.limitation`（动态取键）、被测试读取 styles.css 断言的 4 个类。
- 残留：L1–L3 已改；L4（`AGENTS.md`）按项目规则未动。
- 验证：`cargo test --workspace` 全绿（runtime 1129、tools 369）；desktop 1161 通过；tsc、`npm run build` 通过；vitest 除 `desktop/.audit/literature-20260926.test.tsx`（已忽略目录里复现 9 月旧 bug 的过时测试，3 条）外全部通过。未在应用内实测。
- 2026-12-06 应用内实测：浏览器预览和调试版里逐页（对话、文献、绘图、LaTeX、插件、设置各分页、个人资料、定时任务、待办、研究团队）扫描 DOM，没有元素用到失去全部规则的 701 个类；个人资料页统计正常。实测中途定时任务页出现一次错误边界，原因是同目录另一会话重建了 dist（旧代码块 404），硬刷新后正常，与本次删除无关。
