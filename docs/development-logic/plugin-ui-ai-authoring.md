# 让 AI 自主设计插件界面：插件 UI 架构改造设计稿

状态：P1–P3 已实现，未提交（2026-11-27；同日第三次修订后定稿：放开全部设计约束，页面可以联网）
相关：`chat-ui-plugins.md`（现有三层：声明式组件 / 自绘页面 / 网页面板）；`plugin-local-services.md`（已搁置）

## 1. 判断与方向

AI 本身就能设计出好界面。我们的插件界面之所以做不好，是因为我们替它做了太多决定：

- 用七百多词的规则和设计建议告诉它该怎么做（`authoring.rs:406`）；
- 断网，它熟悉的库和资源用不了；
- 把它放进一块看不见、也没协调好的区域；
- 让它闭着眼交付（`SKILL.md:179`）。

**方向：凡是影响设计的约束，全部放开。** 设计、写法、用什么库、从哪里加载资源、页面占多大、什么时候算做完，都由 AI 决定。页面可以联网。

宿主只做三件事：

1. 把环境如实告诉 AI；
2. 让 AI 能看到自己的作品；
3. 保护**应用本身**。这一条和设计无关，见第 2 节最后一张表。

## 2. 放开什么，留下什么

| 放开 | 现在的做法 → 改成 |
|---|---|
| 设计本身 | 提示词里有七百多词的规则和设计建议 → 全部删掉，只写用户要什么 |
| 写法选择 | "界面要求不明确就做侧栏卡片" → 删掉；用声明式组件还是自绘页面，由 AI 判断 |
| **联网** | CSP 为 `default-src 'none'`、`connect-src 'none'`，另外还剥掉了 WebRTC（`pluginPageDocument.ts:41`、`pluginPageBootstrap.js:43`）→ 放开。页面可以从 CDN 加载脚本、样式、字体、图片，可以 `fetch` 和使用 WebSocket，也可以嵌入外部 iframe |
| 用什么库 | 只能手写，或者把库放进包里 → 想用什么用什么，可以走 CDN，也可以放进包里，由 AI 选 |
| 本地存储 | 沙箱里没有 `localStorage`，只能通过 `somniq.set` 写组件 → 宿主提供一个 `localStorage` 替身，背后存到本插件的数据区。页面照常调用 `localStorage`，不需要了解我们的存储接口 |
| 页面尺寸 | 分屏固定 40%，`resize` 只在项目摘要里生效 → 所有区域都能 resize，并告诉页面它所在区域的尺寸（第 3.3 节） |
| 什么时候算做完 | 交付前没有任何反馈 → AI 看渲染截图后自己判断，不附检查清单，不加评审（第 3.4 节） |
| 页面跳转和表单 | `form-action 'none'`，外壳上有 `frame-src 'none'`，禁止页面自己跳转 → 放开 |

| 留下（都不影响设计） | 原因 |
|---|---|
| 页面不带 `allow-same-origin`；各层框架里剥掉 `chrome.webview` | 这道隔离防的不是联网，而是页面直接调用应用命令：读写本机任意文件、执行 Shell、改设置。插件代码，以及它从网上加载的代码，都不应该拿到应用的全部权限。页面需要的能力已经由 `somniq.*` 提供 |
| 运行工具、往 Chat 输入框放文字、提议任务，都要先有用户的点击 | 这些会改动真实的东西，例如启停进程、修改系统代理、启动后台任务。这一条只决定"能不能不经用户就自己执行"，不限制界面怎么画 |
| 安装和升级要过批准卡片；宿主头部显示插件名 | 用户要知道装的是什么、屏幕上是谁在画 |

以上几条都只在运行时执行，不写进提示词。违反时，调用会被拒绝并给出原因（第 3.2 节）。

### 放开联网的代价（如实写在批准卡片上，不另设限制）

- **数据范围：** 页面能把它看得到的数据发到外部，也就是本面板的组件数据、本插件工具的输出，以及它提议的任务状态。页面看不到项目里的其他文件。
- **审阅范围：** 从网上加载的代码不在审阅范围内。批准的是包里的文件，运行时实际执行的代码可能来自 CDN，而且随时可能变化。
- **离线：** 依赖 CDN 的页面，离线时会显示不全。要不要把库放进包里，由 AI 和用户决定。

批准卡片上的"在沙箱内，不能直接联网"（`pluginPanelNotes.ts:28`、`:32`）改为：

> 自绘页面：运行插件自带的页面代码，可以联网，能把本面板的数据和本插件工具的输出发到外部；它从网上加载的代码不在本次审阅范围内。

## 3. 改动

### 3.1 提示词：只讲能力和环境

`SKILL.md` 和 `authoring.rs` 里 `page` 的说明，改写成三部分：

1. **能力清单**：每个 `somniq.*` 一行签名加一句用途。
2. **环境**：宿主已经画了哪些东西、页面所在区域的尺寸，都以 `ready().context` 为准。页面可以联网，`localStorage` 可以用。
3. **工作方式**：做完后渲染看截图，自己判断，改到满意再安装。

不写任何设计建议，不写规则说明。只留一句话："改动真实东西的调用需要用户点击；违反时会被拒绝并说明原因。"

样板只作为 API 用法参考，不作为设计范本。

### 3.2 违规时给出原因，不再静默忽略

- `somniq.prompt`、`openFile`、`openPanel`、`resize` 现在只发不收，违规时被静默忽略（`PluginPageFrame.tsx:281`）。改为返回 Promise，违规时 reject，并给出能照着改的原因。
- `somniq.tool` 和 `somniq.task` 已经会带原因拒绝，保持不变。
- 所有拒绝都写进页面控制台，随渲染结果一起带给 AI。

### 3.3 宿主协调

- `ready()` 增加 `context`：
  - `panel`：`{ id, slot, web, webLayout, tools }`；
  - `region`：`{ kind, width, height }`；
  - `hostDraws`：宿主已经画了哪些东西。
  
  尺寸变化时通过 `onContext` 推送。
- 所有区域都支持 `somniq.resize(px)`。上下分屏时，上区默认按内容高度；用户拖过分隔条后，以用户的设置为准；宿主提供一个折叠按钮。
- 本机地址的网页框先探测是否可达。不可达时显示宿主的空状态和"重试"，可见期间自动重试，可达后自动加载。

### 3.4 让 AI 看到自己的作品

- `PluginManager preview` 增加 `"render": true`。宿主在隐藏窗口里，按真实外壳渲染内存中的草稿面板：
  - 尺寸：导航页渲染 1280 和 720 两种宽度，侧栏渲染 360 宽度；
  - 数据：用组件的当前值；
  - 网络：渲染时页面照常联网，所以 CDN 资源会如实加载。
- 返回给 AI 的内容：
  - 一张拼合的截图，大约在 1600×1200 以内；
  - 控制台报错；
  - 被拒绝的调用及原因。
- 不附检查清单。渲染几轮、什么时候结束，都由 AI 决定。
- 渲染时不运行真实工具：`somniq.tool` 一律返回"预览中不运行工具"。
- 隐藏窗口能否截图，需要先用 1–2 天验证：Windows 用 WebView2 `CapturePreview`，macOS 用 `WKWebView.takeSnapshot`。如果隐藏窗口截出来是白的，改用屏幕外的小窗口。

## 4. 不做

- 不预装前端库。页面能联网以后，AI 照常用 CDN 即可，不必我们另外打包。
- 不做自建组件库、独立视觉评审、样式诊断、服务模式 `services`、声明式组件增强，也不做对照实验。

## 5. 分期

| 期 | 内容 |
|---|---|
| P1 | 3.1 改写提示词；3.2 违规时给出原因；**页面放开联网**：改 CSP，去掉 WebRTC 剥除、`form-action` 和外壳上的 `frame-src`；改批准卡片文案；加 `localStorage` 替身 |
| P2 | 3.3 宿主协调 |
| P3 | 3.4 渲染截图回给 AI（先做截图技术验证） |

## 6. 不变量

- 页面框架不带 `allow-same-origin`，各层框架里的 `chrome.webview` 照旧剥掉。这条注释要从 `pluginPageBootstrap.js` 顶部的 WebRTC 说明里拆出来，单独写清楚。Tauri 不得配置任何 remote capability：测试 `no_capability_opens_commands_to_remote_origins` 保留，它现在还额外承担一件事，挡住从网上加载的代码调用应用命令。
- 改动真实东西的调用需要用户点击并限频；批准只来自本机主窗口的点击。
- 渲染预览不运行真实工具；截图只用于当前回合，不写入会话存储。
- 修改时同步更新：`pluginPanelNotes.ts` 的卡片文案、`chat-ui-plugins.md` 里"页面出口加固"一节（标注该节已被本稿取代）、`authoring.rs` 的能力清单和相关测试。

## 7. 实现记录（2026-11-27）

- **联网**：`pluginPageDocument.ts` 的 `PAGE_NETWORK` = `https: wss: http://localhost:* http://127.0.0.1:* ws://localhost:* ws://127.0.0.1:*`，用于页面 CSP 各指令和外壳 `frame-src`。不放行裸 `http:`，因为它会包含应用自己（`http://tauri.localhost`）和 Windows 上的 Tauri IPC（`http://ipc.localhost`）。沙箱加了 `allow-popups`、`allow-modals`、`allow-downloads`，仍然没有 `allow-same-origin`。删除了 `opaque_frame_guard.js` 和引导脚本里的 WebRTC 剥除；`chrome.webview` 和 Tauri 全局照旧剥除。
- **桥接**：`prompt`、`openFile`、`openPanel`、`resize` 改走 `call`，返回 Promise，违规时带原因 reject（`PluginPageFrame.tsx` 里的 `switchView`、`sizeTo`）。所有拒绝和页面的 `console.error`、未捕获错误、资源加载失败都经 `onReport` 上报（引导脚本发 `console` 消息）。
- **localStorage**：引导脚本定义了同步的 `localStorage`、`sessionStorage` 替身。`localStorage` 每次写入都整份发给宿主，宿主存在应用 localStorage 的 `somniq-plugin-page-storage:<plugin>:<panel>:<project>:<session>` 下，上限 1 MiB；试用草稿时只存在内存里。
- **context**：`ready().context` 和 `somniq.context()`/`onContext()` 提供 `panel`、`region`（`kind`、`width`、`height`、`resizable`）和 `hostDraws`。尺寸由宿主的 `ResizeObserver` 推送。
- **分屏**：`below` 布局下，用户没拖过分隔条时，上区取 `clamp(48px, 页面要的高度, 60%)`；声明式组件按内容高度。双击分隔条回到按内容定高。头部新增"收起面板/显示面板"按钮，状态存在 `somniq-plugin-split-collapsed:*`。
- **网页框探测**：新命令 `plugins_web_probe` 只接受 localhost、127.0.0.1、[::1]，不走代理，接受自签证书，任何 HTTP 响应都算可达。`PluginWebFrame` 不可达时每 3 秒重试、可达时每 15 秒重试，页面隐藏时停止；从不可达变为可达时重新加载 iframe。
- **渲染预览**：`PluginManager preview` 加 `render: true`。实现分三部分：
  - `plugin_render.rs`：每个带页面的面板按位置取尺寸（导航页 1280×820 和 720×820，侧栏 380×820，摘要 340×400），开一个隐藏、不取焦点的窗口，标签为 `plugin-render-N`。
  - 窗口加载 `index.html`，参数经初始化脚本 `__SOMNIQ_PLUGIN_RENDER_PARAMS__` 传入，前端由 `PluginRender.tsx` 用草稿和项目真实数据画出真实外壳，相当于试用模式，不保存、不运行工具。
  - 后端用 WebView2 的 DevTools 协议（`plugin_render_capture.rs`）完成三件事：`Emulation.setDeviceMetricsOverride` 固定尺寸；轮询 `Runtime.evaluate` 读取 `__SOMNIQ_PLUGIN_RENDER__`，页面加载后再静置 1.5 秒，最长等 20 秒；`Page.captureScreenshot` 截图。截不到时 0.8 秒后重试一次。隐藏窗口的截图在 2026-11-27 实测可用（测试程序加载真实页面，6/6 成功，含嵌套沙箱框架）。把窗口显示为透明、点击穿透后，截图反而超时，所以不显示窗口。
  - 图片作为 `ToolMedia` 随 `PluginManager` 的结果交给模型（`engine.rs` 的 `plugin_media`）。窗口能力在 `capabilities/plugin-render.json`。截图目前只支持 Windows，其他系统返回说明。
