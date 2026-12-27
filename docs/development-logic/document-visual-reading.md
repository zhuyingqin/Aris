# 轻量文档视觉读取

桌面与 CLI 使用共享 runtime。只读操作复用 `read_file` / `read_pdf_pages`，不添加常驻系统提示词。没有后台下载、在线 OCR 或 Office 自动安装。OCR 在本机执行；作为聊天工具结果返回的文字和图片仍按当前会话的模型配置处理，不等于整条聊天都在本机运行。

## 使用路径

- 正文优先：`read_file` 支持 DOCX 段落、PDF 文本层和 PPTX 幻灯片。PPTX 使用演示顺序，含备注；`offset` 从 0 开始，默认取 12 张，`nextOffset` 可续读。文字提取不能验证版式。
- 文档视觉：`read_pdf_pages` 读取 PDF，或将 DOCX / PPTX 的副本转换为临时 PDF。每次最多 4 页，`pages` 从 1 开始，按转换后的 PDF 编号；隐藏幻灯片、替代字体等可能影响页码。预览不代表 Word、PowerPoint 或 WPS 的最终打印效果。
- 免转换读取：`embedded:true` 返回 Word 正文或幻灯片引用的 PNG / JPEG 原图。`pages` 此时是从 1 开始的图片索引，按首次引用顺序去重，不是页码。不跟随外链，不提取未引用媒体。原图可能包含在 Office 中已裁掉或被覆盖的内容，不能将它当作页面截图。
- 局部识别：`region:[左,上,右,下]`，坐标相对左上角，范围 0–1000。只把裁剪后的图交给 OCR 和聊天结果。`ocr:true` 才请求机器识别，失败时保留可用的图；图片 OCR 的进程内缓存最多 32 条，每条至多 32 KiB，不保存图片。Windows 原生整页批量识别和外部 OAR-OCR 不经过此缓存。切换内置模型不会复用其他模型的结果。

```json
{"path":"report.pdf","pages":"3","region":[500,0,1000,500],"ocr":true}
```
```json
{"path":"slides.pptx","embedded":true,"pages":"1-2","ocr":true}
```

## Office 表格读取

- `read_xlsx` 提供只读、分窗口的 XLSX 读取：先返回工作表目录，再按 `sheet`、`range`、`offset`、`limit` 读取单元格；保留原始值、公式、合并区域、类型和文件 revision。
- 不计算公式、不跟随外部链接、不修改文件。公式缓存可能为空或过期，日期暂不转换为显示格式；需要精确重算时仍应让 Excel/LibreOffice 验证。单次返回限制约 100 行、32 列和 64 KiB，使用 `nextOffset` / `nextColumn` 继续读取。

## 桌面离线 OCR

- 桌面发行包内置 RapidOCRLite CPU 辅助进程和 PP-OCRv6 Tiny 检测、识别模型及字典。首次识别不需要网络、Python 或用户安装模型。CLI 不自动搜索工作区中的可执行文件。
- 「设置 → 通用 → 文档文字识别（OCR）」提供两个独立选项：Small（约 31.24 MB，替代 Tiny）和文字方向校正（约 1.02 MB，识别 0°/180° 文字行，并非整页旋转）。仅明确点击下载按钮才从 ModelScope 获取权重，不发送文档。停用保留文件，再次启用时离线校验；文件损坏时需另行确认重新下载。
- 可选权重保存在应用配置目录下的 `desktop-runtime/ocr-models/v3.10.0`，不写入项目或安装目录。校验每个文件的长度和 SHA-256 后才发布，最后写入启用标记。识别失败或无文字时，先尝试无可选组件的 Tiny，再尝试系统 OCR 和 Tesseract。用户显式配置的 OAR-OCR 优先，取消操作不触发回退。
- PDF 文字层为空或不可信且内置引擎可用时，`read_file` 会自动对前 4 个无文本/可疑页面尝试 Tiny OCR；普通可读 PDF 不会盲目 OCR。OCR 结果附带引擎、行坐标和置信度提示，但数字、公式和表格仍需对照页面图片。
- 开发构建：在 `desktop/` 运行 `npm run build:ocr`，再启动 Tauri。正式构建的 `build:resources` 自动执行该步骤。仅构建机需要 Python 3、Windows x64 MSVC 或 macOS/Linux 的 CMake 和 C/C++ 编译器。脚本校验指定版本的 SDK 和模型，准备 `src-tauri/resources/ocr`，执行本机引擎加载测试；macOS Universal 合并两种架构，共用一份权重。构建缓存位于 `src-tauri/target/ocr-cache`，不进安装包。
- 离线端到端测试：在仓库根目录运行 `cargo test -p runtime --lib pdf_render::tests::offline_reader -- --ignored`，需要本机能渲染 PDF。可选模型联网测试：`cargo test --manifest-path desktop/src-tauri/Cargo.toml --lib ocr_models::tests::download_and_load_optional_models -- --ignored`，仅在临时目录下载，不修改用户偏好。

## 其他本地组件（可选）

- Windows：系统 PDF / OCR，识别语言取决于系统语言包。macOS：通过 `/usr/bin/osascript` 调用 PDFKit 和 Vision。其他路径可使用已安装的 `pdftoppm` / `mutool` 和 `tesseract`（先 `chi_sim+eng`，再 `eng`）。
- 整页 Office 预览：可把 `SOMNIQ_OFFICE2PDF` 指向已安装的 `office2pdf` 可执行文件绝对路径。未配置时使用本地 LibreOffice，可用 `SOMNIQ_LIBREOFFICE` 指定程序。两者皆无时，仍可读取正文和内嵌图。此预览不替代带版本校验的 `render_docx` / `export_docx_pdf`。
- 可选 OCR：`SOMNIQ_OAR_OCR` 指向 `oar` 可执行文件，`SOMNIQ_OAR_MODELS` 指向已备齐 `det.onnx`、`rec.onnx` 和 `dict.txt` 的本地目录，两者均为绝对路径。使用 `oar ocr --det ... --rec ... --dict ... --format text`，不启用自动下载预设。请核对模型与字典的兼容性和授权；未配置或不可用时走上述本地识别链。
- 发布时不打包 Small、方向模型、Indra 权重或上述外部工具。`image` 复用桌面应用和工作区已锁定的版本。安装包大小应以相同构建配置的发布产物对比为准。
