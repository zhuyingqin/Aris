# 文献库：Zotero 互通、特性补齐与界面优化（设计稿）

状态：**待批准**（2026-12-06）。本稿只做设计，不含代码改动。

## 0. 结论

1. **不嵌入、不改写 Zotero 源码。** Zotero 全家是 AGPLv3，本仓库是 MIT（见 §1）。文献库继续用我们自己的 Rust 内核 + React 界面，但把 Zotero 当成三样东西来用：**数据来源/去向**（本地 API、Web API）、**交互参照**（Zotero 7–10 的条目面板、阅读器、搜索），以及**许可兼容的周边资产**（CSL 样式与 locale、MIT/Apache 的引文引擎）。
2. 交付拆成四条线，可并行：
   - **Z — Zotero 互通**：导入 → 增量同步 → 授权写回。
   - **C — 引文引擎**：用 Rust 的 hayagriva 替换手写的 CSL 渲染器，CSL 样式按需下载。
   - **F — Zotero 特性补齐**：笔记、全文获取、标识符、导出、列、标签、合并、批量编辑等。
   - **U — 界面优化**：列表优先的宽度分配、去掉重复入口、条目面板分区化、组件拆分。
3. 我们独有的研究能力（筛选、简报、证据、项目焦点）不会因此被稀释。**U 线给它们留一个“研究”分区**，是否重新开放入口作为待决问题（§8-1）。

## 1. 许可边界（2026-12-06 核实）

| 对象 | 许可 | 能怎么用 |
|---|---|---|
| zotero/zotero、reader、document-worker（原 pdf-worker）、translation-server | AGPLv3 | **不能**并入桌面端；只能通过 HTTP 和用户自己安装的 Zotero 交互 |
| zotero/translators | 每个文件头都写 AGPLv3+ | 不分发、不执行；从 URL 抓元数据另走自有路线（§4.3 F3） |
| zotero/zotero-schema | **仓库未声明许可** | 不随应用分发。需要字段/类型表时用我们自己维护的映射，或运行时从 `api.zotero.org/schema` 读取并缓存 |
| citeproc-js（已迁到 zotero/citeproc-js） | CPAL 1.0 或 AGPLv3 二选一 | 能用，但不是首选（§4.2） |
| citeproc-rs | MPL-2.0，**已归档** | 不用 |
| typst/hayagriva | MIT / Apache-2.0 | **首选**，Rust，可直接进 `crates/tools` |
| citation-js | MIT，仍活跃 | 前端兜底选项 |
| CSL styles / locales | CC BY-SA 3.0 | 可以分发或运行时下载；必须保留样式作者元数据，注明 CSL 项目并链接 citationstyles.org |
| Better BibTeX | MIT | 不依赖；Zotero 8 起已有原生 `citationKey` 字段 |

来源见 §9。

## 2. 现状（以代码为准）

### 2.1 已经“按 Zotero 形状”做好的部分

- **数据层是 Zotero 形状的**（schema v8，`crates/runtime/src/literature.rs:19`）：
  - 条目：`library_items`，带 `library_id`、`version`、`parent_item_id`、`trashed`；字段是 EAV 表 `library_item_data`。
  - 作者与角色：`library_creators`、`library_item_creators`。
  - 分类与标签：`library_collections`、`library_tags`（type 0/1）。
  - 附件：`library_attachments`，有 `link_mode`，区分存储文件与链接文件。
  - 标注：`library_annotations`，有 `position`、`sort_index`、`author`、`is_external`。
  - 笔记、关系、保存搜索也都已建表。
- **界面是三栏**：导航、列表、详情（`desktop/src/literature/Literature.tsx:4858`）。已有：
  - 高级搜索：19 个字段 × 9 种运算符，可保存为动态搜索（`advancedSearch.ts`）；
  - 重复条目视图、回收站（可撤销）、最近添加和最近阅读；
  - Quick Copy（`Ctrl+Shift+C` 复制参考文献、`Ctrl+Shift+A` 复制文内引用）、HTML 报告；
  - 附件按模板重命名、链接文件、彩色标签（5 色）；
  - 较完整的键盘操作。
- **导入导出**：BibTeX / BibLaTeX / RIS / CSL-JSON / Zotero JSON（`crates/tools/src/literature.rs:7399`）。

### 2.2 缺口（相对 Zotero 10）

| 能力 | 现状 | 证据 |
|---|---|---|
| 笔记 | 数据表和 store 都有，**界面几乎没有**：列表过滤掉了笔记子项，没有编辑器，“从标注生成笔记”无调用 | `Literature.tsx:5182`；`createNoteFromAnnotation` 在界面中无调用 |
| 引文引擎 | 自写的轻量 CSL 解析器，只内置 4 种样式；样式存在 localStorage，换机器或换项目就丢 | `citationEngine.ts:16-24` |
| 导出 | 只能在“文件”页签里**导出单条** | `Literature.tsx:4452`、`5940` |
| 按标识符添加 | 只认 DOI 和 10/13 位 ISBN，实际是当成检索串去查；不支持 arXiv ID / PMID；导入 PDF 时推断出的 DOI 不回查元数据 | `desktop/src-tauri/src/literature.rs:1336` |
| 查找全文 | 只按已知的 `pdf.url` 直接下载，没有开放获取（OA）解析 | 盘点报告 §2 |
| 合并重复 | 按勾选顺序定主条目，只弹一个确认框，**没有字段对比** | `Literature.tsx:3642` |
| 列表列 | 列固定，没有列选择器；`fit`、`citations` 排序键没有界面入口 | `Literature.tsx:5222`、`:102` |
| 快速搜索 | 只有一个模式；全文检索命中后又被前端 `matchesQuery` 二次过滤，只在正文命中的结果会被丢掉 | `Literature.tsx:2647`、`:2658` |
| 标签 | 没有标签重命名、删除、合并界面；没有数字键快速打彩色标签 | — |
| 字段编辑 | 编辑表单是固定一套字段，不随条目类型变化 | `InfoTab` |
| 批量编辑 | 不能批量改字段；加标签只作用于当前一篇 | `addTagToSelected` |
| 阅读器 | 只有高亮、下划线、删除线；没有图像/区域标注、墨迹，没有 PDF 内文本搜索 | `desktop/src/pdf/PdfReader.tsx` |
| 其他 | 撤稿提醒、从网页保存、同步、群组库、订阅源均无 | — |

### 2.3 界面问题（2026-12-06 在浏览器预览中实测 + 代码）

1. **列表拿到的宽度最少。** 1280×760 下，详情栏默认宽 448px（`PANEL_LIMITS`，`Literature.tsx:110`），中间列表只剩约 320px：标题十几个字就截断，出版物显示成“CHI Late Breaki”。文献库的主要操作对象是列表，宽度分配反了。
2. **同一个意思出现两三次。**
   - 列表上方的“全部 / 已收藏 / 未读”筛选条，和左侧导航的视图重复。
   - 视图页签在 App 顶栏和页面内各渲染一次（`App.tsx:1200`、`Literature.tsx:4648`）。
   - 分类操作有行内“⋯”菜单和右键弹层两套代码（`Literature.tsx:3841`、`:4593`）。
   - 标签输入和分类勾选在 InfoTab 和 WorkspaceFiles 里各有一份。
3. **右键菜单缺常用项。** 现在是：打开 PDF、显示详情、问 Agent、复制引文、标记已读/未读、收藏、加入候选、排除、移入回收站。缺少：加入分类、查找全文、新建子笔记、导出所选、从 PDF 重新获取元数据、合并。
4. ~~图标按钮没有无障碍名称。~~ **U0 复核为误报**：预览中 read_page 显示的“无名按钮”，其实都带有可见文字（导航项、筛选条、分区标题），只是那个工具没有算出名称。在 DOM 里逐个检查后，文献页里既没有可见文字、又没有 `aria-label` 的按钮只有窄宽度下隐藏的“添加日期”列头，而它带有 `title`。
5. **代码体量。**
   - `Literature.tsx` 有 6984 行，主组件约 3080 行，含 53 个 useState、21 个 useEffect。
   - `PaperTable`、`InfoTab`、`LiteratureRagPanel` 也内联在同一文件里。
   - `Literature.css` 5440 行，其中约 8 个类已无引用。
   - 页面里大量内联 `tr(language, …)`，没有走 `i18n.ts`。
6. **历史遗留未修**（`literature-library-review-2026-09-26.md`）：
   - 异步下载没有绑定 projectId；
   - 切换项目时会丢弃待保存的修改；
   - 元数据先写旧快照再更新（双写）；
   - 下载完成后会把 shortlist 阶段改成 downloaded。

   这些应随 U 线一起处理，否则新功能会叠在不稳的地基上。

## 3. 目标、非目标、成功标准

**目标**
- Zotero 用户可以零成本迁移过来，之后两边能持续同步。
- 引文格式的正确性和样式覆盖面达到 Zotero 水平，同一套引擎服务文献库、Quick Copy 和 Typeset。
- 补齐 Zotero 用户最常用、而我们缺的功能（§4.3 的 P0/P1）。
- 1280 宽的屏幕上列表可用；去掉重复入口；`Literature.tsx` 拆到单文件 < 1500 行。

**非目标**
- 不做 Word / LibreOffice 插件；写作侧由 Typeset 负责。
- 不做 Zotero 群组库的**写入**；不自建同步服务器。
- 不做浏览器扩展（P2 再评估）；不执行 Zotero translators。

**可观测的成功标准**
1. 一个约 2000 条、带 PDF 和标注的 Zotero 10 库，经本地 API 导入后满足：
   - 条目数、分类树、标签、子笔记、标注数量与 Zotero 一致；
   - `citationKey` 原样保留；
   - 链接文件指向原路径，不复制。
2. 在 Zotero 中修改一条后，“同步”只拉取增量，并能正确合并；两边改了同一字段时弹出对比，不静默覆盖。
3. 用 APA 7、IEEE、GB/T 7714-2015 顺序编码制、Nature 四种 CSL 样式，对 50 条样本生成参考文献，与 Zotero 输出逐条比较：差异 ≤ 2 条，且每条差异有记录的原因。
4. 1280×760 下标题列 ≥ 480px，详情默认收起或 ≤ 360px。在 1440、1280、1100、860 四档宽度下页面都不溢出（沿用 `literature-ui-2026-09-27/layout-check.json` 的检查方法）。
5. 所有图标按钮都有无障碍名称；文献页的新增字符串全部走 `i18n.ts`（中、英、西三语）。

## 4. 方案

### 4.1 Z 线：Zotero 互通

**连接方式（按优先级自动选择，设置页可见当前使用哪一种）**

| 方式 | 适用 | 读 | 写 | 说明 |
|---|---|---|---|---|
| 本地 API `http://127.0.0.1:23119/api/users/0/…` | Zotero 7+ 正在运行，且用户勾选了“允许本机其他应用与 Zotero 通信” | ✓ | Zotero 10+ ✓ | 没开启时返回 403，界面提示开启路径。8.0 起包含全文和标注 |
| 只读复制 `zotero.sqlite` | Zotero 未运行，或版本低于 7 | ✓ | ✗ | Zotero 运行时库是独占锁。连同 `-wal` / `-journal` 一起复制到临时目录后只读打开，**永不写原库**（官方明确警告）。表结构随版本变化，仅作兜底 |
| Web API v3 `api.zotero.org` | 用户提供 API key，且库已同步到 zotero.org | ✓ | ✓ | key 存系统钥匙串；遵守 `Backoff` / `Retry-After`，并发 ≤ 4，每次写 ≤ 50 个对象 |

**ID 映射（schema v9 新增表）**

```sql
CREATE TABLE library_external_links(
  item_id TEXT NOT NULL,           -- library_items.id / collections / notes / annotations
  object_kind TEXT NOT NULL,       -- item | collection | note | annotation | attachment | search
  provider TEXT NOT NULL,          -- 'zotero-local' | 'zotero-web'
  library_ref TEXT NOT NULL,       -- 'users/0' 或 'users/<id>' / 'groups/<id>'
  remote_key TEXT NOT NULL,        -- Zotero 8 位 key
  remote_version INTEGER NOT NULL,
  pristine_json TEXT NOT NULL,     -- 上次同步时远端对象原样，用于三方合并
  synced_at TEXT NOT NULL,
  PRIMARY KEY(provider, library_ref, remote_key)
);
```

- 本地 `item_key`（SHA-256 前 8 位）不改，Zotero 的 key 只存在映射表里，避免两套 key 互相污染。
- 本地 API 的版本号只在本机有效，和 Web API 的版本号**不通用**。所以 `provider` 分开记录，不能混用。

**导入（Z1）**
- 条目字段走 Zotero JSON 到我们 EAV 的已有转换（`crates/runtime/src/literature.rs:3784` 一带），只补上缺的字段。
- 附件：存储文件默认复制进 `papers/`，可选“保持链接”；链接文件保持链接。
- 标注写入 `library_annotations` 并标记 `is_external=1`。导入的标注只读，编辑时另存为我们的标注，不回写。
- 笔记是 Zotero 的 HTML，入库前做白名单清洗（§6），原样存进 `content`，加 `format='html'` 列。
- 去重：先查 DOI / arXiv 别名（`canonical_record_aliases`）。已有条目时合并到同一个 canonical 记录并写映射，不新建重复条目。
- 进度、取消、失败清单走 JobStart 作业账本（见记忆“批量/长任务”方案），避免被回合守卫切碎。

**增量同步（Z2）**
- 按 Zotero 官方建议的协议：
  1. 先用 `?since=<库版本>&format=versions` 拉取变化的 key；
  2. 用 `/deleted?since=` 拉取删除记录；
  3. 再批量取对象。
- 合并用 `pristine_json`（上次同步时的远端原样）、本地当前值、远端新值做三方合并：只有一边改的字段自动采纳；**同一字段两边都改**时进入冲突列表，由用户逐字段选择。复用 Typeset 外部变更审核的三方合并经验（记忆“Typeset 外部变更审核十二契约”）。
- 远端删除的条目在本地移入回收站，不硬删。

**写回（Z3，需用户逐次可见）**
- **Zotero 10+ 本地 API**：先 `POST /api/local/authorize` 发起授权，由 Zotero 自己弹窗让用户确认；拿到的密钥存钥匙串。
  - 写请求带 `Zotero-Server-ID`；
  - 乐观并发用 `If-Unmodified-Since-Version`，遇到 412 就重新拉取再合并。
- **Web API**：写法同上，另外用 `Zotero-Write-Token` 防止重复提交。
- **写回范围**：只写用户在 SomniQ 里明确标记为“同步到 Zotero”的分类，或单条“推送到 Zotero”。**Agent 工具不能直接写 Zotero**：`LiteratureLibraryUpsert` 只写本地；推送必须经过审核卡片，卡片上列出将新建、修改、删除的对象和字段差异。这是“外部动作明确、可审阅”原则的直接要求。
- **低于 10 的 Zotero 没有官方写入途径。** connector 端点（`/connector/saveItems`）没有对第三方的稳定性承诺，**不使用**。

**引用键**：直接使用 Zotero 8+ 原生的 `citationKey` 字段。本地生成键沿用 `ensureCitationKeys`，默认公式与 Better BibTeX 默认一致（作者小写 + 短标题 + 年份，冲突时加 a/b/c），这样用户在 LaTeX 里的引用键迁移后不变。

### 4.2 C 线：引文引擎换成 hayagriva

- 在 `crates/tools`（或新拆一个 `crates/citation`）里接 hayagriva，暴露三个 Tauri 命令：`citation_render_bibliography`、`citation_render_inline`、`citation_style_install`。
  - 输入是 CSL-JSON（我们已有导出）加样式 XML 加 locale。
  - 输出 HTML 和纯文本两种，Quick Copy 两种都要。
- `citationEngine.ts` 退化成薄壳：样式列表、当前选择、调用命令。`quickCopy.ts` 和 `report.ts` 的调用面不变。
- **样式存储从 localStorage 移到项目外的用户目录**（`~/.config/SomniQ/csl/styles/*.csl`），跨项目共享，不随浏览器存储丢失。
- 内置少量样式，并在 `THIRD_PARTY_NOTICES.md` 写明 CC BY-SA 归属：APA 7、IEEE、Chicago、Vancouver、**GB/T 7714-2015（顺序编码、著者-出版年）**、Nature。其余样式通过“样式库”搜索下载：数据源是 CSL styles 仓库的发布包，**只读、无账户**。
- **中文样式是重点风险**：hayagriva 对 CSL-M 扩展和部分 GB/T 写法的覆盖未经核实。M-C 的第一项就是用 50 条样本（中英混排）比对 Zotero 输出，比不过就退回方案 B：citation-js（MIT，包着 citeproc-js 的 CPAL 版本），在前端运行。两种方案共用同一套命令接口，切换不影响调用方。
- Typeset 的参考文献预览、Chat 里“插入引用”都改用这同一个引擎，消除两套格式化结果不一致的问题。

### 4.3 F 线：Zotero 特性补齐（按优先级）

| 级别 | 特性 | 做法要点 |
|---|---|---|
| **P0** | 笔记（子笔记 + 独立笔记） | 列表显示笔记子项（去掉 `Literature.tsx:5182` 的过滤），详情加“笔记”分区；存 HTML（白名单清洗）以便与 Zotero 往返。项目目前只有 CodeMirror，没有富文本编辑器，编辑器选型见 §8-6 |
| **P0** | 从标注生成笔记 | 阅读器标注侧栏多选 → “生成笔记”，调用已有 `createNoteFromAnnotation`；每条引文带页码链接，点击回到 PDF 对应位置（符合“无锚点不下结论”） |
| **P0** | 批量导出 | 右键菜单 / 批量栏 / 分类右键 / 全库：BibTeX、BibLaTeX、RIS、CSL-JSON、Zotero JSON；导出走后端，大库不卡界面 |
| **P0** | 按标识符添加 | 输入框接受多行混合：DOI、ISBN、arXiv ID（含旧格式）、PMID / PMCID；逐条直连权威源（Crossref / arXiv API / PubMed E-utilities / OpenLibrary）取完整元数据，而不是当检索串 |
| **P0** | 从 PDF 获取元数据 | 导入 PDF 时推断出 DOI 或 arXiv 号后**回查完整元数据**；回查不到的标成“待补元数据”，显示在侧栏“需要处理”里 |
| **P1** | 查找全文（Find Full Text） | 顺序：已知 PDF 链接 → OpenAlex 的开放获取位置 → arXiv / PMC → 出版商落地页。Unpaywall 要求每次请求带邮箱参数，**默认不接**，见 §8-3 |
| **P1** | 合并重复：字段对比 | 两列或多列对比，逐字段选取值；附件、笔记、标注、标签、分类全部合并到主条目；被合并的条目进回收站；可撤销 |
| **P1** | 列选择器 + 更多列 | 列头右键勾选列：条目类型、日期、修改时间、出版物、DOI、引用键、附件数、笔记数、评分、被引次数、研究阶段；列顺序和宽度按项目保存 |
| **P1** | 快速搜索三模式 | “标题·作者·年份 / 所有字段与标签 / 全部（含全文）”，与 Zotero 一致；全文模式不再被前端二次过滤，命中处显示片段 |
| **P1** | 标签管理 | 标签区右键：重命名、合并、删除、设颜色；彩色标签按位置分配 1–9，**选中条目后按数字键切换** |
| **P1** | 按类型的字段表单 | 字段表来自我们维护的类型到字段映射（不分发 zotero-schema，§1）；没有值的字段折叠在“更多字段”里 |
| **P1** | 批量编辑 | 多选后：加/删标签、加入/移出分类、设置字段（如出版物、年份、语言）、改条目类型；一次操作就是一个撤销单元 |
| **P1** | 撤销/重做 | 把现有“回收站撤销”扩成统一的操作栈：字段编辑、批量编辑、合并、移动分类都可撤销；`Ctrl+Z` / `Ctrl+Shift+Z` |
| **P1** | 保存搜索可编辑 | 侧栏右键：编辑条件、重命名、复制；编辑时复用 `AdvancedSearchBuilder` |
| **P1** | 分类拖拽调整层级 + “显示子分类条目” | 拖动分类改父级；设置项“在分类中显示子分类的条目”（Zotero 有同名选项，现在固定只显示直接成员，`Literature.tsx:2614`） |
| **P2** | 阅读器：PDF 内搜索、图像/区域标注、墨迹 | 基于现有 `PdfReader.tsx` 与 pdf.js（Apache-2.0）；区域标注截图存为附件，可直接拖进笔记 |
| **P2** | 撤稿提醒 | 数据源待核实（§8-4）；命中时列表行显示红色标记，详情顶部显示横幅，Typeset 引用了该条目时给出警告 |
| **P2** | 从网页保存 | 不做浏览器扩展：在 Chat 的应用内浏览器或 URL 输入框里，用页面的 citation_* meta、DOI 和 JSON-LD 提取元数据，再走 P0 的标识符回查 |
| **P2** | 订阅源（RSS/Atom，期刊目录、arXiv 分类） | 归入 Discover，不进文献库主树；新条目先进“收件箱”，接受后才入库 |
| 不做 | Word 插件、群组库写入、自建同步服务器 | 见 §3 非目标 |

### 4.4 U 线：界面优化

**1. 列表优先的宽度分配**
- 详情栏默认 360px（现在 448），容器宽度 < 1366 时**默认收起**，选中条目时以覆盖式抽屉出现；大于 1366 时并排显示。用户拖动后记住宽度，这一点不变。
- 标题列 `minmax(320px, 1fr)`，其余列定宽，按优先级在窄宽度下依次隐藏：标签 → 出版物 → 添加日期 → 作者。被隐藏的列在行悬停卡片里出现。
- 作者列显示“第一作者 等”，不再逐个截断。

**2. 去重复**
- 删掉列表上方的“全部 / 已收藏 / 未读”筛选条：已收藏、未读并入左侧导航的视图区，列表上方只保留“当前范围 + 计数 + 当前生效的筛选条件（可清除）”。
- 视图页签只在 App 顶栏渲染一处。
- 分类菜单合成一个 `CollectionMenu` 组件，行内“⋯”和右键都用它。
- 标签、分类的编辑只放在“信息”分区，“文件”页签只管文件。

**3. 条目面板分区化**（对齐 Zotero 7+ 的做法）
- 详情栏从“页签”改成**一条可滚动的分区流 + 左侧分区导航**：
  - 信息
  - 摘要
  - 附件
  - 笔记
  - 标签
  - 相关
  - 研究（筛选结论、证据、简报，见 §8-1）
  - 同步（Zotero 映射状态，§4.1）
- 每个分区可折叠，可拖动排序；状态按用户保存。
- “论文讲解”仍从阅读器进入，不放在详情里。

**4. 右键菜单补齐**，按分组：
- 打开：PDF、详情、在 Chat 中提问
- 添加：子笔记、附件、加入分类 ▸
- 获取：查找全文、重新获取元数据
- 引用：复制参考文献、复制文内引用、导出所选 ▸
- 状态：已读/未读、收藏、研究阶段 ▸
- 整理：合并（选中 2 条以上时）、移入回收站

**5. 可访问性和多语言**
- 所有只有图标的按钮都补 `aria-label` 和 `title`。
- 页面内的内联 `tr(language, …)` 全部迁到 `i18n.ts`。
- 删掉 `<span hidden>` 里的英文重复文本（`Literature.tsx:4542`、`:4880`）。

**6. 组件拆分**（接续“UI 大文件拆分三档计划”的第 2、3 档），目标结构：

```
literature/
  LibraryPage.tsx          // 只组装布局和路由 library / discover / reader
  navigation/              // CollectionTree, TagSelector, SavedSearchList, CollectionMenu
  table/                   // PaperTable, PaperRow, ColumnPicker, QuickSearch
  inspector/               // InspectorSections, InfoSection, NotesSection, AttachmentsSection, ...
  reader/                  // ReaderWorkspace（包 PdfReader）、AnnotationSidebar
  discovery/               // ReproducibleSearchPanel, LiteratureRagPanel, RetrievalCardBrowser
  zotero/                  // ZoteroConnectPanel, SyncConflictDialog, PushReviewCard
  hooks/                   // useLibrarySelection, usePanelLayout, useLibraryShortcuts
```

状态从主组件的 53 个 useState 收到三处：
- 选择与焦点：`useLibrarySelection`
- 布局：`usePanelLayout`
- 数据：继续用 `literatureStore`

`Literature.css` 跟着组件拆分，迁移时顺手删掉无引用的类。注意保持 `styles.css` 末尾那段级联（见记忆“styles.css 级联陷阱”）。

**7. 地基先修**：§2.3 第 6 条的四个遗留问题放在 U 线的第一步。

## 5. 数据模型变更（schema 版本号不动，仍为 8）

- 新增 `library_external_links`（§4.1）。**Z1 已落地**：主键 `(provider, library_ref, remote_key)`，`local_id` 另建索引；条目、附件、笔记、批注、分类各占一行；重复导入时更新同一行。
- `library_notes` 增加 `format TEXT NOT NULL DEFAULT 'text'`（取值 `text` 或 `html`）。**Z1 已落地**。`parent_note_id` 推迟到需要时再加。
- 这两项都只做加法，所以**没有升 schema 版本号**：旧版客户端照常打开新库，只是看不到新列和新表。
- 新增 `library_undo_log(id, batch_id, op, payload, created_at)`，用于统一撤销栈，保留最近 200 个批次。
- CSL 样式不进项目库，放在用户目录（§4.2）。
- 迁移继续用 `ensure_column` 和新建表的写法，**只加不删**，旧客户端打开新库不会崩。`papers/library.json` 投影仍然保留（kernel-migration M7 未完成前不动）。

## 6. 安全、隐私与权限

- 本地 API 只连 `127.0.0.1:23119`，不探测、不扫描其他端口，绕过系统代理（`no_proxy`）。Zotero 会拒绝以 `Mozilla/` 开头的 User-Agent，所以我们用自己的 UA。
- sqlite 兜底只读**副本**：连同 `-wal`/`-journal` 一起复制到临时目录，用完即删。Zotero 的原文件只读不写；单测断言了导入前后原文件字节不变。
- 写入密钥和 Web API key 只存系统钥匙串：不进环境变量，不进 `config.json`，不进日志，与“托管 key 防转用”的做法一致。
- 导入的 Zotero 笔记 HTML **原样存储**（为了日后原样写回 Zotero），**显示时才处理**。Z1 阶段一律按纯文本显示：`noteText` 用 DOMParser 建一个惰性文档取文字，先删 script/style/template，从不当作标记渲染。等 F-P0 做富文本笔记编辑器时，再加白名单清洗：去掉 script、事件属性、外链 iframe，图片只保留 `data:` 和本地附件引用。
- 导入的 Zotero 内容视为**不可信数据**：注入给模型时和网页内容同级，不能作为指令。
- **外部元数据查询仍受会员门禁** `external_literature_denial`（`desktop/src-tauri/src/membership.rs:103`）。从本机 Zotero 读写**不算外部检索，不受门禁限制**。
- Agent 侧：新增只读工具 `ZoteroLibraryRead`（可选，可在官方插件里开关），**没有写 Zotero 的工具**；推送只能由用户在审核卡片上确认。

## 7. 里程碑与验收

| 里程碑 | 内容 | 验收 |
|---|---|---|
| **U0** | 地基：四个遗留问题；`aria-label`；i18n 收口 | 单测覆盖项目切换和下载归属；无名按钮数为 0 |
| **Z1** | 本地 API 导入 + sqlite 副本兜底 + 映射表 | §3 标准 1；导入 2000 条库耗时与失败清单写入作业账本 |
| **C1** | hayagriva 接入 + 样式管理 + 四种样式比对 | §3 标准 3；Quick Copy 和 Typeset 改用新引擎 |
| **F-P0** | 笔记、从标注生成笔记、批量导出、标识符、PDF 元数据回查 | 每项有 Vitest + Rust 单测；应用内实测一次 |
| **U1** | 宽度策略、去重复、右键菜单、条目面板分区化 | §3 标准 4；截图存档到 `literature-zotero-2026-12/` |
| **U2** | 组件拆分 | 单文件 < 1500 行；全套前端测试通过（`--maxWorkers=4 --minWorkers=1`） |
| **Z2** | 增量同步 + 三方合并 + 冲突界面 | §3 标准 2；断网、412、429/Backoff 均有测试 |
| **F-P1** | §4.3 的 P1 全部 | 逐项验收 |
| **Z3** | Zotero 10 授权写回 + Web API 写回 + 推送审核卡片 | 写回前后用 Zotero 本地 API 读回比对；Agent 无写入路径（有测试断言） |
| **F-P2** | 阅读器增强、撤稿提醒、网页保存、订阅源 | 逐项另立设计 |

建议顺序：U0 → (Z1 ∥ C1) → F-P0 → U1 → U2 → Z2 → F-P1 → Z3 → F-P2。U0 放最前，因为后续每条线都依赖项目绑定和保存逻辑的正确性。Z1 与 C1 互不相关，可以并行。

验证按 AGENTS.md：Rust 跑改动 crate 的定向测试，跨 crate 时跑 `cargo test --workspace`；前端跑定向 Vitest，并在 `desktop/` 执行 `npm run build`。

## 8. 待决问题（需要你定）

1. **研究层入口是否回归？** 简报、按任务筛选、证据卡在 9-27 那轮被移出界面，数据还在（`screen_decisions`、`evidence_cards`）。本稿给它留了“研究”分区。是重新开放，还是继续隐藏？
2. **导入时 PDF 是复制还是链接？** 默认复制更稳，项目可以自包含；但大库会占用两倍磁盘。建议默认复制，大于 5 GB 时提示改为链接。
3. **Unpaywall 要不要接？** 它要求每次请求带邮箱参数。可选做法：让用户自己填（默认关闭），或者只用 OpenAlex 的开放获取字段。建议先只用 OpenAlex。
4. **撤稿数据源**：Retraction Watch 数据现在由 Crossref 开放提供，但具体接口和许可**尚未核实**。P2 开工前单独调研。
5. **写回范围**：只允许“按分类同步”，还是也允许全库双向同步？建议首版只做按分类同步。
6. **笔记编辑器**：Zotero 笔记是 HTML。可选两种：
   - 新增一个 MIT 许可的富文本编辑器（如 Tiptap / ProseMirror），能与 Zotero 无损往返；
   - 用现有 CodeMirror 写 Markdown，存储时转成 HTML。这条路有损：表格、颜色、嵌入的标注引用会丢失。

   建议选前者，但会增加前端体积。

## 9. 来源

- 许可证：
  - github.com/zotero/zotero/blob/main/COPYING
  - github.com/zotero/reader/blob/master/COPYING
  - github.com/zotero/document-worker/blob/master/COPYING
  - github.com/zotero/translation-server
  - github.com/zotero/translators（文件头）
  - github.com/zotero/zotero-schema（无 LICENSE）
  - github.com/zotero/citeproc-js/blob/master/LICENSE
  - github.com/zotero/citeproc-rs（已归档）
  - github.com/typst/hayagriva
  - github.com/citation-js/citation-js
  - github.com/citation-style-language/styles#licensing
  - github.com/retorquere/zotero-better-bibtex
- 本地 API（含 Zotero 10 写入与授权流程）：zotero.org/support/dev/web_api/v3/local_api
- Web API v3：zotero.org/support/dev/web_api/v3/basics、/write_requests、/file_upload、/syncing
- 直接读 sqlite 的官方立场：zotero.org/support/dev/client_coding/direct_sqlite_database_access；独占锁见 zotero/zotero 仓库 `chrome/content/zotero/xpcom/db.js`
- 版本特性：zotero.org/support/{7.0,8.0,9.0}_changelog、zotero.org/support/changelog（10.0）
- Better BibTeX 引用键与接口：retorque.re/zotero-better-bibtex/citing/、/exporting/json-rpc/
- 现状盘点与界面实测：本仓库代码（行号见正文）；浏览器预览 1440×900、1280×760（2026-12-06）
