# 插件分发：按地址/包名安装、索引与更新检查（设计稿）

日期：2026-11-25。状态：**设计稿，待批准，未实现。**

相关：[plugin-capabilities.md](plugin-capabilities.md)（能力清单与批准）、
[deepseek-plugin-packages.md](deepseek-plugin-packages.md)（生命周期、升级事务、运行冻结）、
[agent-authored-plugins.md](agent-authored-plugins.md)（创造模式）、
[deepseek-harness-integration-2026-11-04.md](deepseek-harness-integration-2026-11-04.md)。

## 目标

让一个插件作者写好的包，别人不用拷文件夹也能装上、收到更新，同时**不放松现有的任何一条信任规则**。

做完后用户能：

1. 在插件页"发现"里浏览官方和自己添加的索引，搜索、看详情，点"预览安装"。
2. 粘贴一个地址（https 压缩包、npm 包名@版本）直接预览安装。
3. 看到已装插件有新版本，点开走现有的升级差异卡片。
4. 让 Agent 帮忙找插件：Agent 能搜索索引，安装仍然出批准卡片。

作者能：

1. 在插件页把一个包导出成发布用的压缩包，同时拿到它的分发摘要和一段索引条目。
2. 用仓库里的生成脚本，从一份来源列表生成静态 `index.json`，放到任意 https 静态托管上。

## 现状（已核实）

- 安装只接受本地目录：`PluginStore::preview(source)` → `inspect` → 用户看卡片 →
  `install(source, expected_digest)`，摘要不符就拒绝（`crates/runtime/src/plugins/mod.rs`）。
  桌面入口是插件页的文件夹选择框（`desktop/src/extensions/PluginPackages.tsx`）和
  `PluginManager` 工具的 `install` 动作；后者只接受工作区内的草稿目录（`draft_source`，
  `desktop/src-tauri/src/plugins.rs`）。
- 收包规则（`collect_files`）：不跟随符号链接，最多 2048 个文件、32 MiB、32 层；只收普通文件；
  路径须为 UTF-8；读草稿时跳过 Python 字节码，读快照时不跳过。
- **包摘要把可执行位算进去了**（`digest_files` 末尾 `hash.update([u8::from(file.executable)])`）。
  Windows 上可执行位恒为 false，Unix 上取文件权限。同一份字节在 macOS 文件夹里和在 Windows
  上会算出不同摘要。这对本地安装无害，但发布方给出的摘要因此不能跨平台核对，分发前必须先定规则。
- `Record.source` 只是一个字符串，记的是安装时的本地路径；没有"从哪个索引来、该去哪里查更新"。
- 升级事务、历史版本、回退、能力差异、按摘要批准、全局包、快照回收都已具备
  （`upgrade.rs`、`versions.rs`、`global.rs`、`collect.rs`）。分发只需要把"字节从哪来"接到这条链路前面。
- 包清单是 `package.json`：`name`、`version`、`description`，加 `somniq` 段
  （`manifestVersion`、`minAppVersion`、`requires`、`capabilities`、`ui`）。安装不运行任何脚本，
  没有 npm install 或构建步骤。
- `examples/plugins/` 下的 research-suite 等示例包目前只在仓库里，用户拿不到。

### DSH 的做法（参考，不照搬）

DeepSeek Harness（`fcc0ad46`）的插件按 npm 包名、Git URL、tarball 或本地路径安装，依赖走
npm 解析，构建脚本要单独批准。市场是静态 JSON 索引（`format: 1`），由独立生成器从
"npm 包名 / Git 仓库"列表生成；发现页作为实验性组合包默认关闭；Host 拉索引并在 Host 侧搜索、
分页；只读的 `plugin_market` 工具给模型搜索用，安装仍走 `plugin_manager` 的批准；
升级没做，只标出 `update-available`。

可以借的：索引与生成器分离、静态文件即可托管、按索引分别浏览不合并、Host 拉取与过滤、
模型只读搜索。不借的：npm 依赖解析和安装脚本（我们的包必须自包含、不运行脚本），
以及"索引里的包名就是身份"（见威胁模型）。

## 威胁模型

防什么：

- **传输中被换包。** 公共网络、代理、劫持 TLS 的校园网。
- **托管方或镜像换包。** 索引说的是 A，压缩包给的是 B。
- **冒名。** 任何人都能在自己的索引里写 `"name": "@somniq/literature"`。
- **升级劫持。** 一个装自官方索引的包，被另一个索引里的同名高版本"升级"掉。
- **压缩包本身作恶。** 路径穿越（`../`、绝对路径、盘符）、符号链接、设备文件、解压炸弹、
  同名大小写冲突。
- **索引文字进入模型。** 标题和描述里的提示词注入。
- **隐私。** 拉图标暴露 IP；拉索引暴露"装了什么"。
- **作恶版本已经装上。** 发布方发现后要能让用户知道，必要时让它停下。

不防什么（与能力清单一致）：

- 包的代码本身作恶。分发只保证"你装的就是你审过的那份字节，它来自你选的来源"；
  代码做什么由能力清单、批准和（以后的）Reviewer 审包负责。
- 用户主动添加了一个恶意索引并照着它装包。

## 不变量

1. **网络只决定"字节从哪来"，不决定"能不能运行"。** 下载来的包进入和本地目录完全相同的
   `inspect` → 卡片 → `install(staging, digest)` → 默认停用 → 主窗口点击批准。
   没有任何一条路径能跳过预览卡片或批准。
2. **摘要是唯一身份。** 运行、批准、升级、回退都只认包摘要；索引给出的摘要和下载后算出的
   摘要不一致就拒绝，不降级、不提示"仍要安装"。
3. **来源固定在安装记录里，更新只从同一来源找。** 换来源必须是一次用户看得见的"更换来源"，
   卡片上写明新旧来源。
4. **宿主拉取，页面不拉取。** 索引、压缩包、图标都由 Rust 侧拉取并校验；
   网页和插件页面拿到的只是校验过的数据。只拉用户配置过的地址；模型和页面不能让宿主去拉任意 URL。
5. **不运行任何东西就能完成下载和预览。** 解包在内存或 staging 目录里完成，不调用 `tar`、
   `unzip`、`npm`、`git` 等外部程序。
6. **本地优先。** 没配置索引、断网时一切照旧；不上报安装、不统计下载量。
7. 沿用现有不变量：工作区内容不足以运行任何东西；一个运行冻结一个插件集；插件不能遮盖内置 Skill。

## 分发摘要（先决条件）

问题见"现状"：包摘要含可执行位，跨平台不一致。

**决定（建议）：分发出来的包一律按"无可执行位"处理。**

- 从压缩包或 npm 解出的文件，`executable` 一律为 false。索引里的摘要也按这个规则算，
  即 `digest_files`（所有 `executable = false`）。Windows 上的本地安装与此完全一致，
  老的快照、批准都不受影响，因为 `digest_files` 本身不改。
- 新增 `portable_digest(files)`：同一套算法，强制 `executable = false`。导出发布包、
  生成索引时用它；下载安装时算出的就是它。
- 分发的包不能依赖可执行位。MCP 的 `command` 要写解释器（`node`、`python`、`uv` 等，
  宿主已有内置 node），不能写 `./bin/tool`。`inspect` 对"命令指向包内文件"给出诊断：
  本地安装是警告，带来源的安装是错误。
- 换行符不做规范化：摘要按字节算，作者在 Git 里存什么就是什么。生成脚本与导出功能
  直接读文件字节，不经 Git 的 autocrlf。

不选"把可执行位移出摘要"的方案：那会改变所有 macOS/Linux 上已有快照的摘要，等于一次性
撤销这些机器上的全部批准。

## 来源

安装记录新增类型化的 `origin`，替代现在只记路径的 `source` 字符串（`source` 保留作显示）：

```json
{
  "origin": {
    "kind": "index",
    "index": "https://somni.ensuanx.com/plugins/index.json",
    "name": "@somniq/claim-checker",
    "version": "1.2.0",
    "artifact": { "type": "archive", "url": "https://…/claim-checker-1.2.0.tgz", "sha256": "…" }
  }
}
```

`kind` 有四种：

| kind | 输入 | 取字节 | 完整性 |
| --- | --- | --- | --- |
| `local` | 本地目录（现状） | `source_files` | 用户审的就是这份 |
| `archive` | `https://…/x.tgz`、`.tar.gz`、`.zip` | 宿主下载，内存解包 | 必须有 `sha256`（来自索引或用户粘贴的 `#sha256=` 片段）；没有就只能预览，卡片要求用户确认摘要后才可安装 |
| `npm` | `@scope/name@1.2.3`（必须精确版本） | 从配置的 npm 源取 tarball（默认 registry.npmjs.org，可选 npmmirror） | 源文档里的 `dist.integrity`（sha512）+ 索引里的分发摘要（有的话） |
| `index` | 索引条目 | 按条目里的 `artifact` 走 `archive` 或 `npm` | 条目的 `digest` 必须等于下载后的分发摘要 |

Git 仓库不单独作为来源：GitHub、GitLab、Gitea 都提供按提交下载 tarball 的地址，生成脚本把
"仓库 + 提交 + 子目录"翻译成 `archive` 加 `path`（只取子目录）。这样宿主不需要 git。

npm 包只取 tarball 里的 `package/` 目录，**不解析依赖、不运行任何 scripts**；
`dependencies` 非空时给出诊断："依赖不会安装，包必须自包含"。

### 解包规则（`archive` 与 `npm` 共用）

在现有 `collect_files` 规则之上再加：

- 只接受普通文件和目录条目。符号链接、硬链接、设备文件、FIFO 一律让整包失败，不是跳过。
- 条目路径按 `workspace_file_path` 的同类规则校验：不能是绝对路径，不能含 `..`、
  盘符或冒号，不能以 `/` 开头。Windows 与 Linux 结果相同（11-25 修过的同类问题）。
- 大小写折叠后重名（`A.txt` 与 `a.txt`）让整包失败：在 Windows/macOS 上它们是同一个文件。
- 压缩包本身最多 32 MiB；解出总量仍受 32 MiB、2048 个文件的上限；按条目流式累加，
  超了立刻停，防解压炸弹。
- 压缩包里的 Python 字节码丢弃，和读草稿一致。
- `path`（子目录）存在时只取该子目录，并把它当作包根。

### 拉取规则

- 只用 https。为了测试，本机回环地址可以用 http。URL 不能带凭据、查询串和片段；
  `#sha256=` 只在用户粘贴的地址里解析，解析后去掉。
- 重定向最多 5 次，且只能跳到 https。
- 走 SomniQ 自己的代理设置（`ARIS_WEB_PROXY_URL`），不继承 shell 的 `HTTP_PROXY`，
  这一点与插件进程一致。
- 索引单个最多 8 MiB，用 ETag/Last-Modified 做条件请求。缓存在 `<SomniQ config>/plugins/indexes/`。
- 超时：连接 15 秒，整体 120 秒；用户可以取消。

## 索引格式

借 DSH `format: 1` 的形状，字段按我们的需要改。一个索引就是一个静态 JSON 文件：

```json
{
  "format": "somniq-plugin-index/1",
  "title": { "zh": "SomniQ 官方插件", "en": "SomniQ official plugins", "es": "…" },
  "publisher": "SomniQ",
  "generatedAt": 1795000000,
  "plugins": [
    {
      "name": "@somniq/claim-checker",
      "title": { "zh": "论断核对", "en": "Claim checker" },
      "description": { "zh": "…", "en": "…" },
      "icon": "data:image/svg+xml;base64,…",
      "author": "SomniQ",
      "homepage": "https://…",
      "keywords": ["review", "evidence"],
      "latest": "1.2.0",
      "versions": [
        {
          "version": "1.2.0",
          "publishedAt": 1795000000,
          "minAppVersion": "0.4.93",
          "digest": "…分发摘要…",
          "artifact": { "type": "archive", "url": "https://…/claim-checker-1.2.0.tgz", "sha256": "…" },
          "declares": { "mcp": 1, "skills": 2, "network": "required", "env": ["CROSSREF_MAILTO"] }
        },
        {
          "version": "1.1.0",
          "revoked": { "reason": "zh/en 文本", "severity": "warn" }
        }
      ]
    }
  ]
}
```

- `digest` 必填。没有分发摘要的条目不显示"安装"，只显示"预览"。
- `declares` 只是**索引的自述**，用于浏览时的提示，卡片上标"索引声明"。真正的能力以下载后
  `inspect` 的结果为准；两者不一致时卡片标出差异。
- `revoked` 见"撤回"。
- 索引文字（标题、描述、关键词）是第三方数据：界面按纯文本显示，不渲染 Markdown 和链接，
  只显示 `homepage` 的主机名，点击交给系统浏览器。
- 图标只收 `data:` 内联（≤ 32 KiB，仅 png/svg/webp；svg 由宿主清洗后再给页面），
  不收远程图标，所以浏览时不会向第三方暴露 IP。

## 信任：索引来源与签名

- **官方索引**：地址和公钥编译进应用，默认开启，可以关掉。索引文件旁边放
  `index.json.minisig`，用 minisign（ed25519）签名，复用 Tauri 更新器那套签名基础设施，
  但用**单独的一把钥匙**。签名不过就当作拉取失败，继续用上一次校验通过的缓存。
- **用户添加的索引**：只能在插件页手动添加，模型和插件页面都不能添加。卡片上每个条目都标出
  来自哪个索引；第一次添加时提示"这个索引里的内容由它的发布者负责"。
- **名字不是身份。** 两个索引里可以有同名包；浏览按索引分开，不合并。安装记录的
  `origin.index` 决定以后去哪查更新。
- `@somniq/` 作用域只在官方索引里显示"官方"标记；其他索引里出现这个作用域的包，
  名字旁标"非官方来源"。

## 更新检查

- 启动后一分钟查一次，之后每 24 小时查一次；用户也可以在插件页手动刷新。只请求已配置的
  索引（条件请求），不发送已安装列表。
- 只对 `origin.kind` 为 `index` 或 `npm` 的包查。前者在同一索引里找同名包的更高版本，
  且 `minAppVersion` 不能高于当前应用版本；后者用同一 npm 源的 `latest`。
- 有更新时插件页显示"有新版本 x.y.z"。**不自动下载、不自动升级。** 点开才下载，然后走现有的
  升级卡片：能力差异、逐文件差异，批准后才切换。升级事务和回退完全复用 `upgrade.rs`、`versions.rs`。
- 全局包的更新只在当初开启"所有项目"的那个项目里操作，这与现有规则一致。

## 撤回

发布方发现某个版本有问题时，在索引里给它加 `revoked`：

- `severity: "warn"`：插件页和启用卡片显示原因，照常运行。
- `severity: "block"`：**只对官方签名索引生效。** 该版本在本机变为 `blocked`，与"快照损坏"
  同一个状态，不再进入新的运行；正在跑的运行照常结束。用户可以回退到历史版本，或升级。
  用户添加的索引里的 `block` 一律按 `warn` 处理，防止别人借索引远程停掉你的插件。
- 撤回只看安装记录里的来源索引。

## 界面

插件页现有的"已安装"旁边加一个"发现"标签：

- 顶部选择索引（官方 / 用户添加的 / 管理索引）和搜索框。搜索、排序、分页在宿主侧完成，
  每页最多 50 条。
- 条目详情：标题、作者、来源索引、版本列表（标出撤回）、索引声明的能力、`minAppVersion` 是否满足。
- "预览安装" → 宿主下载并校验 → 弹出**与本地安装完全相同的预览卡片**，多显示一行来源和
  "摘要与索引一致"。之后的安装、启用批准不变。
- "从地址安装"：输入框接受 https 压缩包地址（可带 `#sha256=`）或 `npm:@scope/name@1.2.3`。
- 已装插件的详情里显示来源，并提供"检查更新"。来源是本地目录的显示"本地安装，不检查更新"。

## Agent 能做什么

- 新增只读工具 `PluginMarket`（或者给 `PluginManager` 加 `search` 动作，二选一，见待定决策 D-D4）：
  只能搜索已配置的索引、读取某个条目。结果标注"第三方内容"。不需要批准。
- `PluginManager.install` 的 `source` 新增一种取值：`{ "index": "<已配置的索引>", "name": "…", "version": "…" }`。
  宿主下载、校验后出现与插件页相同的预览卡片，用户在主窗口点击才会安装。
  **Agent 不能传任意 URL**，这样模型或提示词注入就不能让宿主去拉陌生地址。
- 远程配对设备继续的回合不能发起安装，与电脑操作的授权卡片规则一致。

## 作者侧

- **导出发布包**：插件页"已安装"或草稿上的"导出"，生成 `name-version.tgz`，同时显示分发摘要、
  `sha256`，以及一段可以直接贴进索引的 `versions[]` 条目。导出时不带字节码；
  文件里有可执行位的，导出时给出警告。
- **生成索引**：仓库里放 `scripts/plugin-index/generate.cjs`。它读取一份来源列表
  （压缩包地址或"仓库 + 提交 + 子目录"），下载、按同一套规则解包、算分发摘要，
  写出 `index.json`，可选用私钥签名。CI 可以直接跑。
- **内置插件开发 Skill** 补一节"发布"：自包含、不依赖可执行位、固定版本、写 `minAppVersion`。
- **官方索引首批内容**：`examples/plugins/research-suite` 的 9 个包（含审稿用的
  `review-rubric`、`reviewer-response`）。它们现在叫 `@local/*`，上架前改名为 `@somniq/*`。
  改名就是换了身份：已经从本地目录装过 `@local/*` 的用户不会收到"有更新"，要自己换装，
  上架说明里写明这一点。托管在 somni.ensuanx.com（国内），GitHub Pages 作镜像；两处的内容和签名完全相同。

## 实现要点

- 拉取、解包、索引解析、签名校验放进 `crates/runtime/src/plugins/distribution/`，
  与 `PluginStore` 同处一层，Desktop 只做命令和界面。`runtime` 已有 `flate2`、`zip`、`sha2`、`semver`；
  需要新增 `tar` 和一个 minisign 校验库。HTTP 用 `reqwest`，或者由 Desktop 注入取数函数，
  避免 runtime 直接依赖网络栈（见 D-D5）。
- staging 目录放在 `<SomniQ config>/plugins/staging/<随机>`，预览卡片关闭或安装完成后删除；
  启动时清理超过一天的残留。staging 在工作区之外。
- `Record` 新增 `origin`，`schema` 不变：用 `#[serde(default)]`，老记录视为 `local`。
- 更新检查结果只放内存和缓存目录，不写进工作区的 `registry.json`。

## 分期

| 期 | 内容 | 依赖网络 |
| --- | --- | --- |
| D0 | `portable_digest`；从本地 `.tgz/.zip` 安装（同一套解包规则）；导出发布包；命令指向包内文件的诊断 | 否 |
| D1 | `archive` 与 `npm` 来源，拉取规则，`origin` 写入记录，"从地址安装" | 是 |
| D2 | 索引格式与解析、"发现"标签、更新检查、`PluginMarket` 只读搜索、Agent 按索引安装 | 是 |
| D3 | 官方签名索引、生成脚本、撤回、首批官方包上架 | 是 |
| D4（可选） | 读取 DSH 索引：只列出有 `cordis.patch.yml`、且全部为 Skill/MCP 行的包，标"兼容 DSH 包"；顺带统计热门 DSH 包里可移植的比例 | 是 |

D0 不碰网络，可以先做，并且能把"跨平台摘要一致"这件事先用测试钉住。

## 待定决策

- **D-D1 可执行位**：分发的包一律按无可执行位处理（建议），还是改摘要算法？建议前者，理由见"分发摘要"。
- **D-D2 npm 来源是否进 D1**：npm 能白用公共托管和国内镜像，但要多处理一种元数据格式。
  建议进，但只支持精确版本、只取 tarball。
- **D-D3 撤回的 `block`**：是否允许官方签名索引远程把某个版本设为 `blocked`？建议允许，
  只限官方索引；其他索引的 `block` 按 `warn` 处理。
- **D-D4 Agent 入口**：新增 `PluginMarket` 工具，还是给 `PluginManager` 加 `search` 动作？
  建议后者，少一个工具，和"一个插件生命周期"的原则一致。
- **D-D5 网络放在哪层**：runtime 直接用 `reqwest`，还是由 Desktop 注入取数函数？建议注入，
  runtime 保持没有网络依赖，测试也更好做。
- **D-D6 官方索引的托管**：somni.ensuanx.com 为主、GitHub Pages 为镜像（建议）；签名私钥放哪、谁能发布。
- **D-D7 用户索引的默认状态**：默认只有官方索引（建议）。是否预置"社区索引"由你决定。

## 验收测试

- 同一份包在 Windows、macOS、Linux 上从压缩包安装，算出的分发摘要完全相同（CI 三平台）。
- 恶意压缩包逐项失败：`../x`、`/etc/x`、`C:/x`、`a:b`、符号链接、硬链接、设备文件、
  大小写重名、解压超过 32 MiB、超过 2048 个文件。
- 索引摘要与下载结果不一致：拒绝，且 staging 被清理。
- 压缩包 `sha256` 不一致：拒绝。npm `integrity` 不一致：拒绝。
- 官方索引签名错误：使用上次缓存，界面提示"索引签名无效"；没有缓存时"发现"为空。
- 另一个索引里同名高版本：不出现在"有更新"里。
- 官方索引 `block`：该版本变为 `blocked`，新运行拿不到，正在跑的运行不受影响；用户索引的 `block` 只提示。
- Agent 传任意 URL 给 `install`：被拒绝。Agent 按索引安装：出现预览卡片，不点击就不会安装。
- 断网：已装插件照常运行；"发现"显示上次缓存并标注时间。
- 现有本地目录安装、升级、回退、全局包的全部测试不变。

## 不做

- npm 依赖解析、`npm install`、任何包内脚本（安装前后都不运行）。
- 自动升级。
- 下载量、评分、安装上报。
- 付费插件、作者收款。
- 远程图标。
- 在应用里发布到索引（发布由作者用导出功能和生成脚本完成）。
