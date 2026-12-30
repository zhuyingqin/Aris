# 会话内表格处理与证据导出

桌面普通聊天在本地执行一组确定的表格操作。模型收到来源、版本、计数、结果 ID 和一页内容。多表任务还可以使用下文的 `DataScript`，把各次查询的中间页留在本机。请注意，发给模型的预览可以包含真实记录和列名。需要限制可见内容时，在首次请求里就用 `select` 限定字段，或只请求 `view=columns`。

## 普通聊天如何选择工具

桌面端会把有路径的 CSV 和 JSON 附件作为文件引用发送，避免先发送 500 行预览再读取一次。原生桌面拖入的无路径表格会先保存到项目附件目录。只有正文的附件以及用户显式提供的正文仍会保留。模型使用普通读取工具时，表格内容可能进入模型请求和后续聊天历史。

普通聊天首先为本地 CSV、JSON 或已有结果表提供只读的 `DataQuery`。只有明确指向一个本地文件、工具可经 `ToolSearch` 找回、且任务简单时，才考虑延后加载 `DataQuery`。原文件的实际内容、当前任务和历史工具目录共同决定选择。

- 本地预检沿用表格工具的路径范围、UTF-8 和表格解析规则。超过 2 KiB 的文件按大小直接跳过预读。文件不明、空表、列不齐、嵌套值、失败记录、多行或长文本都会保留 `DataQuery`。预检不生成会话表，不把行内容写入路由日志。
- 简单读取的初始上限为 6 列、80 个单元格。筛选、计数及无需规范化的 DOI 去重最多 24 行，其他去重最多 12 行，简单极值最多 8 行。计算时先把文件内容按 `read_files` 的返回格式转义，再估算 Token。上限取当前 `DataQuery` 定义开销减去 96 个元数据预留 Token，最高 450。之前已加载工具时将预算减半。这里的阈值是初始经验值，不代表普适的盈亏平衡点。
- 分组、均值、标准差、DOI 需要规范化、追溯、导出、指定本地处理或显式要求 `DataQuery` 时，保留本地计算。已经加载过 `DataQuery` 时也保留，避免重建缓存前缀。需要列名时可先用 `view=columns`。指明直接读取原文、写脚本或使用不支持的文件格式时，不追加表格计算建议。
- 单文件分析没有涉及回忆或任务规划时，暂缓加载未使用的 `memory`、`session_search` 和 `TodoWrite`。当前指名、已固定或近期调用的工具优先。仅为保持前缀而复用的工具会受预算限制，整段未再需要的工具在下次压缩后退出。

工具选择仍由模型完成。`read_files` 继续可用。普通统计请求不再自动带上 `DataPublish`，明确要求导出时才由表格路由将它一起保留。已加载的工具仍可能因会话缓存或完整小目录而可见。写入仍受工作区权限控制。

如果缓存窗口的第一轮就需要 `DataQuery`，连续的表格计算请求共用同一段系统指引。指引只含通用操作和返回字段，不含文件路径、原始数据或用户文本。`rowCount` 和 `issueCounts` 覆盖整个计算结果，计数不依赖预览行数。切回写作、按用户要求改用其他方法或延后加载 `DataQuery` 时，会撤下表格指引，系统前缀可能随之变化。

如果窗口以直接读取小表或其他任务开始，或者之前已撤下系统指引，后续计算沿用原有的逐题操作提示。提示仅随本轮用户消息发送，下一轮移除时可能打断前缀。这样可以避免中途在整段历史前插入新指引，也保留了从读文件转为本地计算时的针对性提示。手动或自动压缩后继续沿用这一选择。清空、回退或切换配置导致窗口重建时重新判断，详见[长会话压缩后的复用](token-efficiency-plan.md#长会话压缩后的复用)。

设置 `ARIS_STABLE_CATALOG=0` 可恢复当轮用户消息附加提示的做法。两种提示都不会写入历史。关闭动态路由或使用观察模式时不执行上述自适应选择。桌面 `tool.routing` 事件的 `tableQueryPreferred` 和 `smallTableDirectRead` 分别记录本地计算建议、延后加载表格工具的决定。实际采用率需核对模型的工具调用。

## 多步分析与脚本边界

普通聊天遇到跨表合并、关联、对比、排名、提升率或中位数计算时，可同时提供 `DataScript` 和 `DataQuery`。对单表常规汇总仍建议直接调用 `DataQuery`。脚本指引只用于当前任务，曾经展示脚本工具不会使简单任务自动采用脚本。模型可以通过 `ToolSearch` 找回延后加载的表格工具。启动前设置 `ARIS_DATA_SCRIPT=0` 可关闭脚本。独立审查、计算机操作、论文只读任务和自主工作流保持原来的授权范围。

例如，在项目中准备 `baseline.json` 与 `candidate.json`，每个文件是含 `rmse` 数值字段的对象数组。下面的调用在两张表中分别聚合，返回有效数量、排除数、均值和相对降幅。基线为零或有一组没有可用数据时，降幅返回 `null`。

```json
{
  "sources": ["baseline.json", "candidate.json"],
  "code": "const stat = source => rows(source, [{op:'aggregate', field:'rmse'}])[0].data; const a=stat('baseline.json'), b=stat('candidate.json'); return {baseline:a, candidate:b, decrease:a.count && b.count && a.mean !== 0 ? (a.mean-b.mean)/a.mean : null};"
}
```

- `sources` 列出 1 至 16 个项目相对 CSV、JSON 路径或本会话已有的完整 `table:` ID。拒绝隐藏路径、绝对路径和路径上跳。后续调用还可以读取本次查询生成的表 ID。每次重新校验权限、会话绑定和来源版本。同一来源在两次查询间发生变动时报告失败。
- `code` 为支持 `await` 的 JavaScript 函数体，用 `return` 返回 JSON。`rows(source, steps)` 自动读取全部结果页，逐页通过同样的权限检查。每项含 `data` 和 `sourceRows`，后者为从 1 开始的原始记录序号，预览最多 5 条。宽行省略时应先选列。要回查全部贡献行，使用 `query({source:id,view:'trace',row:0})` 并跟随 `nextOffset`。`query` 与 `DataQuery` 共用参数，可获取 `issueCounts`、`view:'issues'` 及操作记录。
- `result` 是脚本返回值。宿主生成 `tables` 和 `calls`，前者保存唯一结果 ID，后者按查询顺序记录从 0 开始的表索引，失败项为 `null`。`errors` 中的 `call` 按第几次调用从 1 开始。捕获异常后仍有失败标记。已生成的表可按 ID 复核，无需重跑成功步骤。脚本自算的数字需要结合脚本与各表独立复算。
- 脚本进程清空继承的环境变量，未注册文件、网络、进程、模块加载和通用工具调度接口。仅声明 `sources` 的表格脚本限 8 秒、16 MiB QuickJS 堆、384 KiB JS 栈、16 次查询和累计 256 KiB 查询页面。Windows 另以 Job Object 约束工作进程内存。运行时轮询取消，宿主查询也在处理检查点检查截止时间。宿主的权限询问、钩子或阻塞 I/O 可能延长墙钟耗时。脚本和自算返回值各限 8 KiB，另附有界证据引用与错误摘要。结果或报错可能发送给模型，请避免返回敏感数据。
- `tool.data_query` 事件包含 `parentId`、子调用 `id`、`inputHash`、`tableId` 和 `isError`。它不包含原始记录或脚本文本。原有聊天记录仍保存工具请求和父级结果。持久化时显式调用 `DataPublish` 导出选定的查询表，脚本本身不会写项目文件。独立 Reviewer 通过授权项目文件核对证据，不直接共享执行者的私有会话。

### PTC-1 P0：只读文件与表格编排

桌面普通聊天复用 `DataScript`，不引入第二个运行时。`paths` 列出 1–32 个项目相对文本文件或目录（使用 `/`）；只有确实要在整个项目检索时才用 `.`。`paths` 是对既有权限的进一步限制，不是授权。表格查询仍需在 `sources` 单独声明，不能因为文件搜索发现 CSV 而直接调用 `DataQuery`。只使用表格时原调用协议不变。

例如在已授权的 `docs` 目录统计“学号”的**出现次数**，不把正文或学号值放进返回结果：

```json
{
  "paths": ["docs"],
  "code": "const r=tools.grep({path:'docs',pattern:'学号',output_mode:'count'}); if(r.status!=='complete')return {status:r.status}; return {files:r.data.counts,total:r.data.numMatches,evidenceId:r.evidenceId};"
}
```

| 同步子调用 | 数据字段与边界 |
| --- | --- |
| `tools.glob({path,pattern})` | `data.filenames` 是项目相对路径，可直接交给下一次调用。 |
| `tools.grep({path,pattern,output_mode,head_limit,offset})` | 正则；默认 `filenames`，`content` 返回 `matches[{path,line,text}]`（命中行，不含展示上下文），`count` 返回 `counts[{path,count}]`（匹配次数）。继续时沿用原参数及 `data.nextOffset`。 |
| `tools.read({path,offset,limit})` | `data.file` 含正文、版本与行号，`offset` 从 0 开始，`startLine` 从 1 开始。按行分页看 `file.nextOffset`；截断但无续读位置时缩小窗口。 |
| `tools.readMany({requests})`、`tools.batch({operations})` | 每批最多 16 项；后者接受 `read/grep/glob/search_context`。检查 `data.results[].ok`。需要可复核上下文时使用 `search_context`，保留版本与行号。 |
| `tools.query(args)` | `data` 为单页 DataQuery 结果；旧 `query(args)` 解包或抛错，`rows()` 自动翻页。 |

- 每个子调用经过只读目录、参数和范围检查，沿用权限、钩子、取消、证据处理。`tools.*` 返回 `status`、`isError`、`truncation`、`evidenceId` 和可用的 `data` 或错误；失败、跳过和截断不得视为零命中。批内部分失败保留成功项，宿主仍在 `errors` 记录。文件调用在父结果 `calls` 中记录工具名和状态，在 `tool.script_child` 事件中关联输入哈希、父子 ID 和错误标志。表格保留原索引协议。程序返回或抛错的内容仍可能发给模型。
- 声明 `paths` 时，限 32 次逻辑调用、30 秒、32 MiB 堆、单帧 1 MiB、累计数据 8 MiB、代码 8 KiB、脚本返回值 16 KiB。小文本读取不沿用模型展示预览；超限、大文件、跳过或无法确认完整性需另行处理。脚本批量窗口在受限线程内执行；普通顶层批量读取仍可并行。没有向 JS 暴露文件系统、Shell、网络、写入、导出、递归脚本或通用工具调度。修改仍须单独授权并保留独立审核。
- 离线复现：`cargo build -p aris-chat --example token_replay`，然后 `python desktop/scripts/test-data-script.py -v`。同一 `CARGO_TARGET_DIR` 适用于两个命令。六文件样例用一次脚本、一次 glob 和一次 grep 定位七个命中行、八处字段（含一行两处），验证的是脚本执行路径，不是在线模型选择率或物理磁盘读取次数。


### PTC-1 P1：有界并发、去重与回合内复用

`tools.*` 保持同步。`tools.async.*` 对同一组参数返回 Promise，适合尚未读取的独立窗口。只需要命中行时先检查 `grep` 的覆盖和 `matches[].text`，不要为了确认同一行再读一遍。需要写前版本和可定位锚点时，不把无版本的搜索结果当成写授权。

```js
// paths: ["docs"]；无需向模型返回原文
const files = ["docs/a.md", "docs/b.md"];
const hits = await Promise.all(files.map(path => tools.async.read({path})));
if (hits.some(r => r.isError || r.status !== "complete")) throw Error("incomplete");
const lines = hits.map(r => r.data.file.totalLines);
store("lines", lines);
return lines.reduce((a, b) => a + b, 0);
// 同一回合下一次 DataScript 仍声明 paths: ["docs"]，可 return load("lines");
```

- 每一批异步请求独立校验声明与目录，宿主依次完成权限和前置钩子，桌面原生执行器最多同时执行 4 项，按输入顺序做后置钩子与审计。线程显式绑定项目、回合、路径范围和截止时间；嵌套批量窗口不再开线程。每个逻辑结果独立分帧，上限和累计预算不因去重而放宽。
- 只合并同一批已准入的相同工具及相同规范化 JSON（对象键顺序无关，数组保序）。不同窗口、`refresh:true`、跨批请求不合并。失败不缓存。`metrics.logical/executed/merged` 分别表示逻辑请求数、交给执行器的独立项数和合并数，`childBytes` 是子结果数据计量，不是磁盘字节。拒绝也保留独立审计，不能靠合并绕开调用预算。
- `store`/`load` 仅在同一用户回合连续脚本之间有效，按项目和相同 `paths/sources` 绑定。只保存有版本依据的读取/表格计算，不能混入没有完整快照的搜索。最多 8 个键、每值 4096 字节 JSON、每程序 16 次存取、每值最多 32 份来源。仅父调用成功后发布；`load` 重新验证原文件版本并记录 `loadedFrom`，不是一次新的独立取证。普通工具介入或回合结束清空，不跨会话、重启或回退；逐次审批和启用钩子的会话不开放存取。无版本或失效时重新获取证据。
- 工具签名由已过滤的只读目录生成，保留 `query/rows` 便捷接口。SDK 只说明参数，不授予工具权限。`ARIS_DATA_SCRIPT=0` 仍能禁用脚本。

#### 2026-12-30 本地请求形状回放

本地只读抽样：按修改时间取 60 个项目会话事件文件，按最后一次重置和消息索引还原，去除重复工具 ID，按 `user` 消息切分。2026-12-26 至 12-30 UTC 的 24 个会话中，53 个片段有可解析 `read_file`，共 414 次，11 次与片段内较早的参数完全相同（约 2.7%）。这不是可消除比例：前后可能隔着写入、错误或复查。样本非随机、非全平台；片段不等于独立真人请求。学号场景另取自[历史定位记录](workspace-edit-efficiency.md)。只保留扩展名、文件对应关系和窗口形状，任务语句、文本、答案均合成。没有复制原始提示、路径、姓名、学号、会话 ID 或后台命令。

复现：构建 `token_replay` 后运行 `python desktop/scripts/ptc-replay.py --repeat 7`。同一调试构建、每次全新临时项目，轮换顺序。对照为**本版同步 API**，不是旧二进制。两边给定脚本，共用真实 QuickJS 子进程、权限、原生工具和会话执行循环。表中为每题原生工具调用数、父工具回包估算 Token 和 `run_turn` 毫秒中位数，含子进程启动，不含项目准备和网络。耗时随主机负载波动，不设速度断言。

| 合成案例 | 原生调用 同步→P1 | 结果估算 Token 同步→P1 | 毫秒 同步→P1 |
| --- | ---: | ---: | ---: |
| 学号：4 MD、2 HTML、8 个锚点，仍逐行复读 | 9→9 | 184→184 | 324.00→311.07 |
| HTML：同文件 5 个窗口，含重叠 | 5→5 | 109→109 | 105.58→92.51 |
| TeX 4 个连续或相交窗口 + MD 说明 | 5→5 | 110→110 | 118.98→113.53 |
| 2 TS + 1 JS 指定窗口 | 3→3 | 78→78 | 105.27→94.02 |
| 2 diff + 3 TS：8 个逻辑请求放在同一批，保序 | 8→5 | 152→152 | 204.17→150.86 |
| MD + 4 Python：在原五文件形状上增设第二次计算，测试复用 | 10→5 | 200→153 | 279.79→206.34 |

六题 × 两组 × 七次均答对；额外七次学号策略对照也通过，共 91 次。六题合计原生调用 40→32；估算回包 833→786。学号题改为直接复用完整 `grep` 命中行，原生调用为 **1**，估算回包 **90**，中位 **291.04 ms**；这是脚本策略收益，不是并发自动消除了八个不同窗口。全部六条合成提示都能在首轮目录找到 `DataScript`（首测单文件多窗口未命中，补充了只读限定）。两组脚本化模型迭代均为 13 次/六题；没有测真实模型选择率、计费 Token、费用或端到端写入耗时。真实模型配对需单独批准。

### 2026 年 12 月 18 日的 3B 验证结果

本地使用预设脚本完成 93 项复算。30 组跨表 DOI 去重、60 组聚合与贡献行回查、3 组实验对照均与 Python 参考计算一致。文献数据来自 8 个会话的 60 张表，共 4,064 行。实验数据来自 `experiments/memory/results`，共 43 个配置、5,172 条观测。共核验 212 次子查询和 126 张结果表。预设脚本用于检查执行与证据，模型自行编写脚本的表现另行测试。

在线使用 `deepseek-v4.1-flash`，在相同匿名数据和相同作答上限下对照 3A 与 3B。3A 只提供 `DataQuery`，3B 另提供 `DataScript` 和多步任务提示。三对任务分别考查跨表 DOI 去重、全局阈值筛选、最高分行号。两组均答对 3 题，3B 三题均实际使用了脚本。独立审查另取匿名快照，正确检出一处错误计数和一处错误行号，两个正确对照均未误报。此次未运行完整的科研审查工作流。

| 指标 | 3A | 3B |
|---|---:|---:|
| 模型请求 / 模型发起的工具调用 | 9 / 14 | 9 / 9 |
| 总 Token / 其中未缓存输入 | 18,547 / 10,215 | 17,247 / 7,647 |
| 缓存读取占输入 | 35.54% | 48.83% |
| 模型响应累计秒数 | 38.514 | 41.181 |
| 每个正确任务估算费用（美元） | 0.00704255 | 0.00566964 |

三项建议目标均未达到。请求次数持平，费用下降 19.49%，模型响应耗时增加 6.92%，目标分别是减少 30%、20%、20%。费用按测试时的用量和价目估算，审查另行计量，未做账单核对。耗时不含等待价目更新和本地工具执行。净节省集中在 DOI 去重，其他两题费用略升。样本量小，维持按任务选择工具。后续检查脚本之后的直接查询是否补充了证据，避免无效重复读取，同时保留来源复核与独立审查。

## 从文件到可复核结果

在含有 `runs.json` 的项目里，假设该文件包含 `{"runs":[{"dataset":"A","rmse":2},{"dataset":"A","rmse":4},{"dataset":"A","rmse":0,"status":"failed"}]}`。调用 `DataQuery` 时传入以下参数。

```json
{
  "source": "runs.json",
  "pointer": "/runs",
  "steps": [
    {"op": "aggregate", "group_by": ["dataset"], "field": "rmse"}
  ]
}
```

A 组有效数为 2，均值为 3，样本标准差为 √2。贡献记录为 1、2。第 3 条计入 `failedRun` 和该组的 `excluded`。取响应中的完整 `id` 替换下表的 `table:…`。除导出以外，下列操作都使用 `DataQuery`。

| 目的 | 参数 |
|---|---|
| 查看结果字段 | `{"source":"table:…","view":"columns"}` |
| 查看被排除的记录 | `{"source":"table:…","view":"issues"}` |
| 追溯第一组贡献记录 | `{"source":"table:…","view":"trace","row":0}` |
| 核对处理步骤 | `{"source":"table:…","view":"recipe"}` |
| 继续筛选并生成新结果 | `{"source":"table:…","steps":[{"op":"filter","field":"count","gte":2}]}` |
| 使用 DataPublish 导出证据 | `{"source":"table:…","path":"results/evidence.json"}` |

默认 `view=rows`。每页默认 5 项，`limit` 可设为 1 到 100。下一页沿用同一 ID、视图和追溯行，将响应的 `nextOffset` 用作 `offset`。其值为 null 时已经读完。预览最多约 2000 个估算 Token，受运行时更小预算约束。单项过大时返回 `omitted` 提示。可查询列名后缩小选择范围。

结果行号 `row` 和分页偏移从 0 开始。来源序号 `sourceRows` 从 1 开始，按 JSON 数组元素或 CSV 数据记录计数，跳过 CSV 表头。带换行的引号字段仍属于同一条记录。每行预览最多显示 5 个来源序号，其余用 `trace` 分页读取。

## 统计口径

- CSV 需带唯一表头，单元格保留文本。JSON 需为对象数组，嵌套数组可用 JSON Pointer 定位。字段名区分大小写。
- `filter` 接受同类型精确匹配 `eq` 或包含边界的数值区间 `gte`、`lte`。正常未命中累计为 `filtered`，缺值或非数值异常进入 `issues`。
- `deduplicate` 按指定字段保留第一条，可用 `lowercase` 或 `doi` 归一化。DOI 仅做大小写、前缀和基本结构处理，不联网核验。空键、异常 DOI、重复记录分别标记 `missingKey`、`invalidDoi`、`duplicate`。重复项附保留记录序号。原值不被改写。示例见[文献去重](token-efficiency-plan.md)。
- `select` 限定输出字段。导入时识别的失败标记会保留，提前移除状态列也不会让失败运行混入统计。
- `aggregate` 对每条有效记录等权统计。可指定 `group_by`，每条操作链允许一次聚合。输出有效数、排除数、均值、极值和样本标准差。无有效值的组保留，均值和极值为空。少于两条有效值时样本标准差为空。分组字段缺失、指标缺失或非有限值记入异常。不会自动合并相同随机种子的记录。
- `ok` 或 `success` 为布尔假或文本 false 时视为失败。状态字段 `status` 支持 failed、failure、error、timeout、timed_out、cancelled、canceled、interrupted、skipped，忽略大小写及首尾空格。其他数据约定应显式预筛选。

## 权限、生命周期与限制

`DataQuery` 使用只读权限，读取当前项目的 UTF-8 CSV、JSON、上传目录内的对应文件，以及 `.somniq/tmp/tool-output` 下文件名摘要与内容一致的 JSON 文本产物。会话表存在项目会话目录，结果 ID 绑定项目、工作区、会话和结果内容。每次复用和导出都会重新检查源文件路径及 SHA-256。源文件有变化时，从文件重新计算。

清空或删除桌面对话会清理临时表。需要交给独立 Reviewer 的结果，用 `DataPublish` 按项目写权限创建新的 JSON 文件。文件包含相对来源路径、源文件哈希、操作、结果、贡献记录序号和异常，保留在项目中并记录文件变更。请保留原始数据供复核。导出不会打包原始文件，也不会自动发给外部服务。

| 范围 | 限制 |
|---|---|
| 单个源文件 | 8 MiB、50,000 条记录、400,000 个顶层单元格、256 列 |
| 操作链 | 累计 16 步，选择或分组最多 64 个字段 |
| 临时表 | 单表 32 MiB，单会话 128 MiB 且最多 256 张 |
| 导出 | 格式化后最多 8 MiB，拒绝覆盖 |

## 离线复现

```powershell
cargo test -p runtime -p tools -p aris-chat --lib data_script
cargo build -p aris-chat --example token_replay
python desktop/scripts/test-data-script.py
cargo test -p runtime --lib session_tables
cargo test -p tools -p aris-chat --lib data_query -- --nocapture
cargo test --manifest-path desktop/src-tauri/Cargo.toml --lib desktop_data_query
```

对照测试使用 100 条合成文献和 50 条合成实验记录。逐项核对去重后的 80 条文献、5 组统计值和来源序号。下表按项目内置文本估算器计算，单位为 Token。

| 合成任务 | read_files | DataQuery | DataQuery 再计入可选的 DataPublish 定义 |
|---|---:|---:|---:|
| 文献去重并选取标题和 DOI | 5,585 | 770 | 899 |
| 按数据集汇总实验指标 | 1,687 | 860 | 989 |

每列只计相应工具定义、一次调用参数与首次返回。基线读取源文件，查询返回计数和最多 5 行预览，完整结果留在本地。最后一列只额外计入导出工具的定义，未执行导出。实际请求还可能同时保留其他工具。复核读取、模型生成、重试、缓存和实际费用需通过真实科研任务另行测量。

## 真实会话评测

在仓库根目录运行。以下离线步骤无需模型调用。日期使用本机时区，结束时间不包含在窗口内。样本与计量日志应放在本地忽略目录，示例文件名需要尚未被使用。

```powershell
cargo build -p aris-chat --example token_replay
cargo test -p aris-chat --example token_replay
python desktop/scripts/test-token-replay.py
python desktop/scripts/token-history.py --start 2026-11-01 --end 2026-12-01 --samples .somniq/tmp/anonymous.json
```

历史评测只统计有科研工具结果、且有带轮次 ID 的执行器计量行的会话。执行器用量按项目及会话取自 usage-log.jsonl。Reviewer 单列，工具结果按会话内调用 ID 去重。长会话定义为至少 30 条执行器计量记录。缓存读取占比用缓存读取 Token 合计除以全部输入 Token 合计，包括写入和读取。零值可能包括未报告的缓存。

回放只对能按轮次对齐、工具定义完整的首次工具快照执行预算计算。对照工具历史使用情况时，只能核验请求日志中保留下来的调用。此步骤不复原之前的动态目录、插件状态或真实缓存。文献样本只保留占位 DOI、来源编号和引用次数的秩，空 DOI 与重复关系保留，其他字段全部丢弃。原始命令不会执行。

### 显式在线对照

下面的在线命令会通过当前登录的 SomniQ 网关产生费用。每次运行独立核算上限，多次运行前需扣除此前已用金额。运行期间保持程序文件不变。先编译桌面评测程序，再选用指定工具对照或加 `--routed` 的共享路由对照。路由实验固定基础系统提示与用户原文，使用 `token_replay` 返回的工具定义、系统指引和当轮提示。`--routed --guided` 只重跑优化组。比较稳定策略时，在两个独立进程中分别设置 `ARIS_STABLE_CATALOG=0` 和 `1`，其余参数保持一致，每次指定新日志。

`appendOnly` 表示本地构造的请求与上一次相比，工具和系统提示相同，消息仅在末尾追加。`commonTools` 表示从头连续相同的工具定义数量，`priorTools` 是上次工具数。日志只记录这些数值及标志。按服务商返回的 `cached` 合计除以 `prompt` 合计计算缓存读取占比。分开看首题和后续题，避免把已有缓存或生成长度波动归因于策略。

账户登录与刷新由运行中的桌面端管理。独立评测进程只读取本地价格和账单文件，不调用账户管理接口。下列 `prices.json` 是桌面端 ModelPricingCatalog 格式的有效价格快照，须含 fetchedAt、validUntil、peakBaseline 和 models。`billing.json` 使用 NewApiUsageLogPage 格式，items 内只需 model、createdAt、promptTokens、completionTokens 和 quota。请勿将登录凭据写入这些文件。对账使用模型、时间窗口和输入输出量，未匹配或匹配不唯一的请求不计为已核实。

常规在线对照需要有效价格。仅对已完成的三题路由对照，允许在 24 小时内显式指定 `--routed --guided --recheck-from <原路由日志>` 代替 `--prices`。复测校验原模型、峰值费率和三题行数，最多六次请求，每次按 64000 输入与 2048 输出、无缓存、峰值的八倍预留预算，合计约 6.93 美元。该预留属于客户端估算，无法约束服务商调价。复测费用标为历史价格估算，需与实际账单分列。

```powershell
cargo build --manifest-path desktop/src-tauri/Cargo.toml --features memory-eval --example memory_eval_bridge
python desktop/scripts/token-paired.py .somniq/tmp/paired.jsonl --samples .somniq/tmp/anonymous.json --prices .somniq/tmp/prices.json --paid-budget-usd 7
python desktop/scripts/token-paired.py .somniq/tmp/paired.jsonl --charges .somniq/tmp/billing.json
```

两组都保留各自的会话历史。每题允许一次工具调用和一次作答，输出上限为每次请求 2048 Token。只执行隔离目录中 `sample.json` 的 `read_files` 或 `DataQuery`。独立的本地程序逐题验证 JSON 数值。路由对照只使用共享内置工具目录和固定的简短系统提示，不加载用户插件、记忆或项目指令。指定工具的对照衡量处理方式差异，路由对照额外观察工具选择。两类样本应分开报告。

回放会把同一份脱敏记录交给路由和实际工具。默认生成带缩进的 JSON。加 `--compact-json` 时两处都改用紧凑格式，以检查相同行数下的文本开销。此选项仅作用于评测临时文件。不同排版的结果应分别报告。评分日志中 `direct` 表示路由建议直接读取，`tool` 是实际调用，`correct` 是答案是否通过校验。
