# 多机算力（官方插件 `cluster`）：把一项验证工作分到多台配对电脑上跑

状态：设计稿，待批准（2026-12-07）。未实现。
相关：[配对电脑与计算节点](compute-nodes.md)、[官方插件化](official-plugins.md)、
[研究团队](research-team.md)（官方插件的参照实现）、[长任务/批量作业](long-running-bulk-work.md)、
[工具审计 2026-12-05](../audits/tool-audit-2026-12-05.md) #14 #15 #26。

## 背景：已经有什么、缺什么

Remote Control 的"电脑配对"已经提供了：

- 配对身份 `DeviceKind::ComputeNode` + `ComputeJobs` 授权；接收方需本地打开"接受远程代码任务"。
- 端到端加密通道（WebRTC DataChannel，失败回落 WSS 中继，网关只见密文）。
- 单个 Compute Job：源码 ZIP（≤256 MiB，排除 `.git/.venv/.env*/密钥` 等）→ 远端解压执行 →
  日志/事件按序号流回 → 结束后按 SHA-256 拉回产物；账本在 `.somniq/compute/jobs/<id>/`。
- 能力握手：远端平台、架构、逻辑 CPU 数、`max_parallel_jobs`。
- Chat 工具 `ComputeNodes` / `ComputeJobSubmit`，Lab 的 `ComputePanel` 可选本机或某台配对电脑。

缺的正是"多机"那一层（`compute.rs` 现状）：

| 缺口 | 现状 |
| --- | --- |
| 一件事发给多台机器 | 一次调用 = 一个 job = 一台机器；`"remote"`/`"auto"` 只取**第一台**在线节点 |
| 排队 | 本机和远端到达 `max_parallel_jobs` 都是**直接拒绝**，没有队列 |
| 掉线处理 | `peer_disconnected` 不判失败、不重派；工具等待无截止（审计 #15） |
| 结果判定 | Failed/TimedOut/非零退出都回 Ok（审计 #26） |
| 本地进程树 | 没挂 Job Object，常驻孙进程让 job 永远 running（审计 #14） |
| 环境一致性 | 解释器取 PATH 上的 `python`；`environment_fingerprint` 只有 `OS-ARCH-版本`，看不出 Python 环境 |
| 指标 | `metrics` 恒为空 |
| 能力信息 | 只在内存里，从不参与派发 |
| 清理 | `coordinator_jobs` 不清理；远端工作区和 outgoing ZIP 不回收 |
| 插件入口 | 用户插件和插件页面都够不到 compute / 配对电脑（只有 App 窗口能调 Tauri 命令） |

## 目标

让一次**验证工作**（复跑实验、多种子、参数扫描、测试分片、跨机复现）被切成若干**分片**，
由协调机按各节点空闲槽位分发到"本机 + 在线的配对电脑"，掉线自动改派，最后汇总成
一份可审计的批次清单，供主 Agent 与独立 Reviewer 读证据。

可观察的成功标准（P0）：

1. 插件页"官方插件"区出现"多机算力"，默认关闭、按项目开关；关闭时工具列表与系统提示词
   与改造前逐字节一致。
2. 打开后，Chat 里一次 `cluster_run` 可以把"同一入口 × 一组参数/种子"的 N 个分片分到
   ≥2 台电脑并行跑；"多机算力"页实时显示每个分片在哪台机器、状态、耗时。
3. 跑到一半拔掉一台电脑的网络：宽限期过后它的分片被判 `Lost` 并改派到其他节点；
   旧节点迟到的结果被丢弃，不会覆盖新结果。
4. 跨机复现模式：同一个 job 在 K 台不同机器上跑，批次清单给出"产物摘要/指标是否一致"
   的逐项对比，以及各节点的环境指纹。
5. 协调机重启后，批次从账本恢复：排队的继续派、远端仍在跑的重新订阅。

## 非目标

- 不做通用集群调度器（不碰 Slurm/K8s/Ray）；节点只有"用户自己配对的电脑"。
- 不接云 GPU（已有 `vast-gpu` / `serverless-modal` 技能，另一条路）。
- P0 不在远端自动建 Python 环境（只记录、比对、告警，见 P1）。
- 不把 Reviewer 变成节点上的执行者：分布式只改变"代码在哪里跑"，验收仍归独立 Reviewer。
- 不给用户插件开放 compute（见"为什么做成官方插件"）。

## 为什么做成官方插件（而不是用户插件包）

用户插件今天只有自己的 MCP 进程、沙箱页面和宿主保存的组件状态，**没有任何通道**能到
`compute.rs` / `remote.rs`；`tests/remote.rs` 还专门钉住"配对设备不能批准插件"。
要做成用户插件，得新增桥接方法、Tauri 命令、一个 `compute` 能力声明和配套审批——等于把
"在别人电脑上执行任意代码"开放给第三方包，风险面大、收益小。

照 `team` 的模式做成编译进应用的官方插件：注册表一项 + Desktop 执行的工具 + 宿主侧调度器
+ 一个页面 + 一个 Skill。默认关闭，开关随回合冻结。

## 设计

### 1. 概念

```
Batch（批次）──1:N── Shard（分片）──1:M── Attempt（尝试 = 一个现有 ComputeJob）
```

- **Batch**：一次 `cluster_run`。固定的源码快照（一个 ZIP、一个摘要）、模式、分片定义、汇总规则。
- **Shard**：确定性定义的一份工作（如 `seed=3, lr=1e-3`、`tests 第 2/8 片`、`复现副本 #2`）。
  分片定义在提交时就写死，重派只换机器不换内容。
- **Attempt**：分片的一次执行，复用现有 `ComputeJobRequest`，**不改线协议**。
  每个分片带 `run_seq` 代际，迟到的旧尝试结果按代际丢弃（沿用 work_task / bulk_job 的做法）。

### 2. 模式

| 模式 | 分片怎么来 | 汇总 | 期 |
| --- | --- | --- | --- |
| `sweep` | `matrix`（如 `{seed:[0..4], lr:[1e-3,3e-4]}`）笛卡尔积，展开进 args 模板或环境变量 `SOMNIQ_SHARD_*` | 每个分片的退出码、耗时、指标 → 一张表 | P0 |
| `replicate` | 同一个 job × K，**强制落在 K 台不同机器** | 逐项比对产物 SHA-256 与指标（可设容差）、列环境指纹 → `consistent / diverged` | P0 |
| `shard` | 测试/评测列表切 N 份：`SOMNIQ_SHARD_INDEX/COUNT` 交给框架（`pytest --splits`、`cargo nextest --partition`）或宿主按文件列表切 | 合并通过/失败清单 | P1 |
| `map` | 输入条目列表（文件、样本 ID）按块切分 | 拼接各块输出 | P1 |

`replicate` 是这个插件和"多开几个终端"的本质区别：**跨机器复现一致**本身就是证据，
可以直接进 Reviewer 的证据账本。

### 3. 调度器（协调机，Desktop 进程内）

- **节点视图**：本机 + 在线且授权 `ComputeJobs` 的配对电脑。槽位 = 能力握手里的
  `max_parallel_jobs`（本机用本地设置），减去本协调机在该节点上的在途尝试。
  能力信息落盘到 `compute-peers.json`，不再只在内存里。
- **派发**：协调机自己维护队列；空槽时按"空闲槽位最多 → 逻辑 CPU 多 → 上次耗时短"选节点。
  远端若因满载拒绝（新错误码 `capacity`），分片回队列，不算失败。
- **租约与掉线**：节点断开启动宽限计时（默认 120 s，可配）；超时未重连 → 该节点在途尝试判
  `Lost`、分片回队列、`run_seq+1`。重连后若旧尝试仍在跑，发 `Cancel`。
- **重试预算**：每分片最多 2 次改派（`Lost`/`capacity` 才改派）；程序自身失败（非零退出）
  **不**自动重试，原样记录——验证工作需要看到真实失败。
- **源码只打一次包**：批次级 ZIP，各尝试共享 `source_digest`；P1 让远端按摘要缓存，
  同一批次不重复传。
- **本机也是节点**：用户可在页面里把本机排除出池（"只用其他电脑"）。

### 4. 账本（项目内，`.somniq/compute/batches/<batch-id>/`）

- `batch.json`：模式、分片定义、源码摘要、状态、创建者（会话 id），以及每个分片的
  `run_seq`、改派次数和全部尝试（job id、节点、开始/结束时间、结果摘录）。整份原子重写，
  不另设 `shards.jsonl`（P0 分片上限 256，整写成本可忽略，且恢复时只读一个文件）。
- `summary.json`：批次不再活跃时写入的汇总清单（逐分片结果 + 环境指纹 + 比对结论）。
- `source.zip`：批次级源码快照；本机分片解压到 `runs/<job-id>/`。批次结束后两者都删除。
- 每个尝试仍是 `.somniq/compute/jobs/<job-id>/`，批次只引用 job id，不复制日志。
- 启动恢复：`queued` 继续派；远端 `running` 重新订阅（复用 `peer_connected` 的重订阅）；
  本机 `running` 按现有逻辑判 `Lost` 后回队列。

### 5. 指标与环境指纹（P0 只做记录）

- **指标约定**：分片在工作目录写 `somniq-metrics.json`（扁平 `{name: number|string}`），
  或 stdout 打印 `SOMNIQ_METRIC name=value`。runner 解析后填进现有 `metrics` 字段。
- **环境指纹**：worker 在执行前跑一次轻量探针（解释器路径与版本、`pip freeze` 摘要、
  CPU 型号、GPU 有无），写进 `environment_fingerprint`。`replicate` 结论里环境不同会标出来，
  但不阻止执行。
- P1：分片可带 `environment.lock`（`requirements.txt` / `uv.lock`），远端按锁文件摘要建并缓存 venv。

### 6. 工具（Desktop 执行，仅插件开启时出现）

| 工具 | 权限 | 作用 |
| --- | --- | --- |
| `cluster_status` | 只读 | 节点池：在线、槽位、CPU、冷却中；进行中的批次 |
| `cluster_run` | DangerFullAccess + 批准卡片 | 提交批次（`mode`、命令/参数、`matrix`/`replicas`、`artifactGlobs`、`timeoutSecs`、`nodes` 可选白名单）；**立即返回** batch id |
| `cluster_wait` | 只读 | 等批次结束或到截止时间（默认 600 s，上限 1800 s），返回汇总清单与失败分片的 stderr 尾部 |
| `cluster_cancel` | 写 | 取消整个批次或指定分片 |

（实现时改为与 `team_*` 一致的 snake_case 官方插件工具名。）

- 批准卡片列出：分片数、要用的机器、命令、超时、会上传的源码大小。照 `JobStart` 的做法，
  卡片绑定请求摘要；非交互回合拒绝；"自动批准"模式只记录不弹。
- 不阻塞回合：`cluster_run` 立即返回，批次结束时宿主发一条官方插件更新进 Chat
  （复用 `post_official_event`），主 Agent 再 `cluster_wait` 读结果。
- 已有的 `ComputeNodes` / `ComputeJobSubmit` 保留为核心工具不动（`run-experiment` 技能在用）。
- Skill `distributed-verification`：何时用 `replicate` 而不是 `sweep`、怎么写指标、
  怎样把 `summary.json` 交给 Reviewer；插件关闭时隐藏。

### 7. 与 Remote Control 的结合

- **配对复用**：不新增设备类型或授权；节点就是已配对、授权了 `ComputeJobs` 的电脑。
  老的"仅计算"配对同样可用（批次只需要 `ComputeJobs`）。
- **工作者设置**沿用"接受远程代码任务"和"并行数"，新增一项"加入多机算力池"
  （默认跟随"接受远程代码任务"），让用户能接受单个任务但不进批次池。
- **"多机算力"页**：节点卡片（在线/槽位/CPU/环境指纹/当前分片）、"连接全部"按钮
  （逐个 `compute_peer_connect`，不做后台轮询，和现有管理页一致）、批次列表、分片网格。
- **手机端**（P2）：在手机 Remote Control 里只读查看批次进度并可取消；需把批次状态
  加进 `REMOTE_WORKSPACE_CAPABILITIES` 的只读投影，不开放提交。

### 8. 信任与边界

- 远端执行的是协调机发来的任意代码——这和现有 Compute Job 相同，前提仍是**用户自己配对、
  对方本地开启**。批次不放宽任何一端的授权。
- 源码排除规则沿用 `create_compute_bundle`；批准卡片显示上传大小，避免把大数据集意外推出去。
- 产物逐个校验 SHA-256；`replicate` 的比对只基于校验后的摘要。
- 汇总清单是**证据**不是**验收**：`summary.json` 标 `acceptance: not_evaluated`，
  由主 Agent 和独立 Reviewer 读日志与产物后判断。

## 先修的计算栈缺陷（P0 前置）

批次调度依赖这些行为正确，必须先修：

1. 审计 #15：节点掉线 → 宽限期后在途尝试判 `Lost`；`wait_for_tool_result` 加截止时间。
2. 审计 #26：Failed/TimedOut/非零退出码在 `ComputeJobSubmit` 结果里标 `is_error`
   （并补进 `tool_output_indicates_error` 允许清单）。
3. 审计 #14：本机 runner 挂 Windows Job Object，取消/超时连同进程树一起结束。
4. 远端满载拒绝改为可识别的错误码 `capacity`；`coordinator_jobs` 终态后移除；
   outgoing ZIP 与远端工作区在批次结束后按保留期回收。

## 分期

| 期 | 内容 |
| --- | --- |
| P0 | 上述前置修复；`cluster` 官方插件注册与开关；批次账本 + 调度器（队列、选节点、租约、改派、代际）；`sweep` + `replicate`；四个工具 + 批准卡片 + 完成通知；指标约定与环境指纹探针；"多机算力"页（节点卡片、批次、分片网格）；工作者"加入算力池"开关 |
| P1 | `shard` / `map` 模式；远端按摘要缓存源码包；按锁文件建并缓存 venv；按历史耗时的工作窃取；GPU 能力上报与 `requires: gpu` 约束 |
| P2 | 手机端只读进度 + 取消；Reviewer 可要求"跨机复现"作为验收前置；`run-experiment` / `experiment-queue` / `ablation-planner` 技能在插件开启时改用批次 |
| P3 | 视需要再评估是否给用户插件开放受限的 `compute` 能力 |

## P0 实现记录（2026-12-07，已随 0.4.97 发布）

与上文设计的差异与落点：

- **前置修复**：#14 runner 经 `runtime::configure_owned_command` / `register_owned_process`
  挂 Job Object；进程退出后最多再读 3 s 输出，仍有子孙进程占着管道就结束整棵树（备注写进
  stderr，不写 `events.jsonl`）。#15 `peer_disconnected` 后 120 s 宽限，同一次断线且仍未重连
  才判 `Lost`（`peer_link_generation` 区分断线次数）；`wait_for_tool_result` 截止时间 =
  任务超时 + 10 min。#26 `tool_outcome` 把 `ComputeJobSubmit` 的非 `succeeded` 判为失败。
  容量拒绝用 `compute_job_capacity`，带 job id 的错误判 `Lost`，不带 job id 的只记日志
  （修掉了互相回 Error 的乒乓）；终态任务的迟到事件忽略，并对未完成的发 `Cancel`。
- **选节点**：空闲槽位最多 → 逻辑 CPU 多（"上次耗时短"未做）。容量拒绝不扣改派次数，
  该节点冷却 20 s。只有 `Lost` 才改派，最多 2 次，之后该分片排除此节点。
- **"只用其他电脑"**：P0 通过 `cluster_run.nodes` 白名单实现（不写 `local` 即可），页面上没有开关。
- **工作者开关**：`ComputeNodeConfig.accept_batch_jobs`（默认开）；worker 看到
  `SOMNIQ_BATCH_ID` 环境变量且开关关闭时拒绝。设置页在"接受远程代码任务"关闭时置灰。
- **环境指纹**：用 `importlib.metadata` 列包算摘要（`pip freeze` 要 16 s，改后约 2.8 s），
  缓存 10 分钟，在 `spawn_blocking` 里跑。未做 CPU 型号/GPU。
- **"多机算力"页（UI）**：
  - 顶部：算力池汇总（在线台数、空闲/总槽位）、"连接全部"、跳到"设置 → 远程控制"。
  - 电脑卡片：在线/满载/离线状态点、平台·线程·直连/中继、逐格槽位条（满载冷却为琥珀色）、
    正在跑的分片名；离线卡片有单独"连接"；配对电脑少于两台时多一张"加入更多电脑"引导卡。
  - 批次区为左列表、右详情（页面宽度 ≤ 820 px 时上下堆叠，用容器查询而非窗口宽度）。
    列表项带分段进度条；跨机复现批次显示一致/不一致结论而非"全部成功"。
  - 详情：命令、快照/超时/带回文件、分段进度与各状态计数、改派次数、已运行时长；
    复现结论横幅（含"这是证据，不是验收"）；分片网格（可点）→ 分片详情：每次尝试的机器
    与退出码、指标、stdout/stderr 最后 60 行（运行中每 3 s 刷新）；结束后结果表可按耗时与
    指标列排序；"打开对话"回到发起批次的会话，运行中可"取消批次"。
  - 插件对本项目关闭时提示并给"去插件页开启"。旧版用的 `--bg-secondary` 只在记忆设置页
    定义，卡片其实没有底色；改用 `--bg-1/2/3`。
- **延后**：`coordinator_jobs` 终态后裁剪、远端工作区按保留期回收、远端按摘要缓存源码包。
- **验证**：`cargo test -p compute`（24）、runtime `tool_outcome` / `plugins::builtin`、
  `aris-chat`（80）、desktop `cluster`/`compute` 单测（31）；`tsc`、`vite build`、设置/侧栏/扩展
  相关 Vitest（183）与批准卡片 `ClusterApprovalCard.test.tsx`（7）通过。**未做**两台真机应用内实测。

## 远程负载显示（2026-12-08，未提交）

电脑卡片上显示每台电脑的 CPU、内存、GPU 与磁盘，便于挑机器和看分片是否把对方跑满。

- **协议**：`ComputeWireMessage::ResourceStatus { request_id }` /
  `ResourceStatusResult { request_id, status: ComputeResourceStatus }`，走现有加密信封。
  `ComputeResourceStatus`（CPU 型号、物理核/逻辑线程、CPU 占用、内存、磁盘、`gpus[]`）**不加**
  `deny_unknown_fields`，以后加字段老版本也能读。
- **版本门**：旧 worker 解不出新帧会直接断开会话，所以只向握手里
  `worker_version >= 0.4.98`（`RESOURCE_STATUS_MIN_WORKER_VERSION`）的电脑发请求；更老的卡片
  显示"对方版本较旧"。本次运行还没握手的电脑不判为旧。
- **采集**（`crates/compute/src/resources.rs`）：sysinfo 0.40（`system`/`disk`/`gpu`），
  在一个常驻采样线程里保留 `System`/`Gpus`（Windows 上 `Gpus` 不是 Send），CPU 占用等满
  `MINIMUM_CPU_UPDATE_INTERVAL`。有 NVIDIA 卡时调 `nvidia-smi`（3 s 超时，失败后 10 分钟内不再试），
  其占用/显存/温度逐项优先于 sysinfo（sysinfo 在本机把显存已用读成 0）。过滤基本显示/远程/
  间接显示等虚拟适配器。
- **磁盘取哪块**：本机取当前项目所在盘；worker 取它给这台协调机的工作目录
  `remote_worker_root(peer_id)` 所在盘（分片真正写的地方），剩余 < 10% 标琥珀色。
- **拉取**：命令 `compute_resources` 本机采样 + 向已连接且够新的电脑发请求，最多等 2.5 s，
  超过 20 s 的旧样本不显示。页面仅在打开且窗口可见时每 5 s 拉一次，后台不轮询；worker 侧在
  `spawn_blocking` 里采样，不阻塞传输。
- **验证**：`cargo test -p compute`（29）/`-p remote-protocol`（69）、desktop `compute`/`cluster`
  单测、`ClusterPage.test.tsx`（8）、`vite build`；本机真实读数（5800H、RTX 3060 Laptop 占用/
  显存/温度）对得上任务管理器量级。**未做**两机实测：两边都要 ≥ 0.4.98 才会互相请求。

## 与主流分布式框架对照的缺口（2026-12-08 核对）

对照对象：Ray（任务/资源声明/runtime_env）、Dask（任务窃取）、Slurm（资源请求/cgroup/重排队/记账）、
HTCondor（桌面闲时算力、属主优先、文件传输）、BOINC（志愿计算、冗余校验）、Kubernetes Job
（backoffLimit、activeDeadline、TTL 回收）、Spark（推测执行）。我们最像 HTCondor + BOINC：
算力是别人正在用的桌面电脑，不是专用集群。

### P0 正确性 / 不伤人

| # | 缺口 | 现状（代码核对） | 参照 | 补法 |
|---|---|---|---|---|
| G1 | 失联判定只靠断线事件 | `peer_disconnected` 才起 120 s 宽限计时；协调机重启后不自动连对方，断线事件永不发生，远端分片永远停在"运行中"；`cluster::reconcile` 只对本机任务做孤儿判定 | K8s activeDeadline、Celery visibility timeout、Slurm 节点 down | 每次尝试带租约截止（超时 + 宽限）；启动时对所有未终结远端任务起计时；启动后对已配对电脑自动重连 |
| G2 | 失败不重试 | 只有 `Lost` 改派；`failed`/`timed_out` 直接终结 | Slurm `--requeue`、K8s backoffLimit、Ray max_retries | `retries`（默认 0）；按退出码/OOM 区分可重试；重试换节点并记入 attempts |
| G3 | 调度不看资源 | 槽位 = 任务个数（`max_parallel_jobs`）；不知道每个分片要几核、多少内存、要不要 GPU | Ray num_cpus/num_gpus/memory、Slurm --cpus-per-task/--mem/--gres、HTCondor request_* | 分片声明 `resources {cpus, memoryGb, gpus}`；放置时扣减（用新加的负载采样做上限）；注入 `OMP/MKL/OPENBLAS_NUM_THREADS=cpus`、`CUDA_VISIBLE_DEVICES`，防超订 |
| G4 | worker 端无隔离与限额 | Job Object 只设 KILL_ON_JOB_CLOSE；无内存上限、无优先级、按用户全部权限运行 | Slurm cgroup、HTCondor slot 用户 | Job Object 加 JOB_MEMORY 上限与 CPU rate；进程设 BELOW_NORMAL；越限判 failed(oom) |
| G5 | 不顾电脑主人 | 只有"接受/不接受"开关 | HTCondor 属主策略、BOINC"使用中暂停" | 属主优先策略：键鼠活跃/电池供电/本机 CPU 高时暂停或不接新分片；被抢占的分片回队列且不计改派 |

#### G1–G5 实现记录（2026-12-08，未提交）

- **G1 租约**（`cluster.rs`）：泵每拍记录有分片在跑的远端电脑何时开始掉线（`unreachable_since`，
  不在列表里也算掉线）；`reconcile` 对远端尝试判两种丢失：掉线超过 `PEER_LOSS_GRACE`（120 s），
  或开跑后超过"超时 + 10 分钟"仍无结果。判丢走 `host::end_job_in`（按项目路径写账本，
  不依赖本次运行的 `coordinator_jobs`，对方在线则顺手发 `Cancel`），随后按原规则改派。
  启动 20 s 后，对有分片在等的、由本机拨号的电脑每分钟最多自动重连一次
  （`reconnect_claimed_peer`，不清除钥匙串失败记录，不会反复弹授权）。
- **G2 重试**：`cluster_run.retries`（0–3，默认 0）。`failed`/`timed_out` 在额度内回队列，
  `avoid_node` 软性避开上次的机器（别处没空时仍可回去）；重试不占改派次数。
- **G3 资源**：`cluster_run.resources {cpus, memoryGb, gpus}`。`NodeAvailability` 带逻辑 CPU、
  公平份额（逻辑 CPU / 并行槽位）、内存总量、CUDA 设备数和各自剩余；放置时同时扣槽位、CPU、
  内存、GPU 下标。未声明的分片占公平份额，所以槽位与 CPU 一致。容量来自负载采样：
  本机 5 分钟缓存（后台线程刷新），对方取最新样本（总量不过期），调度器每 2 分钟最多问一次。
  GPU 只认 NVIDIA（CUDA），未知 GPU 的在线机不接 GPU 分片；离线机按"可能放得下"等待，
  在线机全都放不下才判丢并注明"CPU/内存/GPU 不够"。派发时导出 `SOMNIQ_CPUS`、
  `OMP/MKL/OPENBLAS/NUMEXPR/VECLIB` 线程数（批次自设的优先）、`CUDA_VISIBLE_DEVICES` +
  `CUDA_DEVICE_ORDER=PCI_BUS_ID`。批准卡片多一行"每个分片需要"（未声明时卡片不变）。
- **G4 限额**（`runtime::limit_owned_process`、`ComputeRunner::with_policy`）：Windows 在 Job Object
  上设 JOB_MEMORY 硬上限 + BELOW_NORMAL；macOS/Linux 用 `renice -n 10 -g` 降优先级、
  sysinfo 每秒量进程树内存，超限结束。被拒的分配不进峰值，所以判"内存超限"看两条证据之一：
  峰值 ≥ 上限 97%，或 stderr 末尾出现 MemoryError/OutOfMemory/bad_alloc 等字样
  （PowerShell 分配失败仍退出 0，也按失败处理）。worker 上别人的任务一律低优先级、
  最多用本机 80% 内存；本机自己的批次分片也低优先级。内存上限字段
  `ComputeResourceLimits.max_memory_bytes` 空时不序列化，且只发给 ≥0.4.98 的 worker
  （旧版 `deny_unknown_fields` 会断会话）。
- **G5 属主优先**（`owner_presence.rs`）：设置"什么时候借出这台电脑"=随时（低优先级，默认）/
  仅空闲时；"用电池时暂停"默认开。仅空闲时：5 分钟无键鼠才接新分片，运行中 60 s 内有输入即交还
  （迟滞）。信号：Windows `GetLastInputInfo`/`GetSystemPowerStatus`；macOS `ioreg` HIDIdleTime /
  `pmset -g batt`；Linux 只有电池（`/sys/class/power_supply`），空闲未知按"随时"。
  拒单与交还的错误文本都以 0.4.97 的"满载"原文开头，所以新旧协调机都会不扣次数地改派；
  新协调机看到 `OWNER_BUSY` 时冷却 3 分钟（满载仍 20 s）。worker 侧只在有批次分片时
  每 10 s 检查一次。
- **未覆盖**：notebook 工作负载不走 `ComputeRunner`，没有内存上限/低优先级/交还；Linux 内存按
  父子链统计，被 shell 脱离并重挂到 init 的进程不计；macOS/Linux 路径只在本机 Windows 编译，
  未在对应系统上编译或运行。
- **验证**：compute 37、remote-protocol 69、runtime managed_job/process_registry 10、desktop
  cluster/compute/owner_presence 38、Vitest（cluster/批准卡片/设置）198；`npm run build`；
  改动文件 clippy 无新告警。真实内存上限在 Windows 实测（200 MB 上限下申请 400 MB 被拒并判超限）。
  **未做**两机实测（掉线判丢、自动重连、交还改派、GPU 放置）。

### P1 效率与可复现

| # | 缺口 | 现状 | 参照 | 补法 |
|---|---|---|---|---|
| G6 | 源码包每次尝试重传 | 已列延后项；走 128 KB 块、可能经中继 | Ray working_dir 按哈希缓存 | worker 按 sha256 缓存，`Submit` 先问"有没有" |
| G7 | 环境只记录不保证 | worker 用自己的 `python`；指纹事后比对 | Ray runtime_env、Slurm 容器 | 派发前预检指纹，不符时在批准卡片标出；P1 按锁文件建并缓存 venv |
| G8 | 无数据面 | 大输入只能塞进源码快照；产物逐块回传 | Ray 对象存储、HTCondor 文件传输 | 输入数据按摘要缓存；传输体积上限与进度；优先局域网直连 |
| G9 | 长尾分片 | 无窃取/推测执行 | Spark speculation、Dask stealing | 队列空且某分片超过同批 p90×k 时在空闲机起备份，先完成者胜（attempt 产物已隔离） |

### P2 运维与证据

| # | 缺口 | 现状 | 参照 | 补法 |
|---|---|---|---|---|
| G10 | 记账粗 | 只有耗时 | Slurm sacct | 每次尝试记 CPU 时间、峰值内存（worker 采样），进 summary 作证据 |
| G11 | 回收 | `coordinator_jobs` 不裁剪、远端工作区不回收（本机磁盘只剩 12 GB） | K8s TTL | 终态后裁剪；远端按保留期 + 磁盘水位回收 |
| G12 | 长任务无检查点 | 重跑从头开始 | HTCondor checkpoint | `SOMNIQ_CHECKPOINT_DIR` 周期回传，重试从中断处续 |
| G13 | 只恢复当前项目的批次 | `cluster::resume` 在启动与切项目时调用 | — | 启动时扫已注册项目的活跃批次 |
| G14 | worker 侧可审计性 | 有 `remote-compute/<peer>/store`，未在 UI 呈现 | HTCondor 历史 | worker 设置页列出"别人在我这跑过什么" |

已知独立 bug：页面"连接"按钮对邀请方向的电脑调 `compute_peer_connect` 报 not paired。

不补的：任务 DAG / 对象引用（Ray、Dask 的核心）——编排由智能体做，批次保持"同构分片"；多协调机/调度高可用——单用户桌面场景无必要。

## 测试计划

- 调度器用注入的假节点（`NodeLink` trait：submit / cancel / 事件流）做单测：满载回队列、
  掉线改派、代际丢迟到结果、`replicate` 强制不同节点、重启恢复。
- 两台真机应用内实测：主目录 debug 版 + 另一台已配对电脑；8 分片多种子扫描、
  中途断网改派、`replicate` 两机一致/故意不一致各一次。
- 插件关闭时工具列表/系统提示词逐字节不变的测试（与 `team` 同款）。
