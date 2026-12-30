# Journal Advisor • 2026-12 本地目录

**目标**：扩展期刊范围、收录有出处的审稿周期，同时保持离线查询和用户已有记录。验收包括：IEEE / Elsevier 官表逐号核对、ISSN 无跨条目冲突、缺值不能通过时长上限、原有记录优先、同步 Elsevier 后保留其他出版方。

## 如何使用

1. 可直接打开导出的 `journals.csv`、`ieee.csv`、`elsevier.csv`，按“出版方分组”筛选。`publishers.csv` 是各字段非空数，不能把不同阶段相加。`coverage.json` 包含来源、未自动合并的行与 IEEE 预告刊名。
2. 在 SomniQ 的插件管理中，从本地目录预览并确认更新 **@local/journal-advisor 0.8.9**。检查名称和版本后再启用。它保留旧的 `elsevier_` 工具名，支持新参数 `publisher`。例如按 `IEEE` 筛选，并用 `TNNLS`、`T-FUZZ`、`TPAMI` 或印刷/电子 ISSN 查找。可在“数据覆盖”中查看缺口。旧版页面固定标注 Elsevier，因此 0.7.x 的兼容缓存仅更新 Elsevier 数据，其他出版方由 0.8.9 加载。
3. 常用出版集团在下拉列表中，完整分组见 CSV。`elsevier_catalog_sync` 只更新 Elsevier，不会实时更新 IEEE、其他出版社或补采审稿时间。旧版同步会重建 Elsevier 缓存，更新插件前请勿运行。内置快照可离线使用，不包含本地个人记录和 ShowJCR 表。

## IEEE 审稿时间 · 0.8.6

选择 IEEE → 有审稿参考（含经验），或在工具中设置 `publisher: "IEEE", reviewReferenceOnly: true`。`ieee-review.csv` 是精简对照表；`ieee-gaps.csv` 标出没有可用参考的刊物。打开期刊详情可查看原文链接。各类证据有交集，不能相加。

- 可按首次决定上限筛选：TIM、OJIM（见下文），[TMI](https://ieeetmi.org/journal-stats/)（2026-06-17 更新，前 12 个月平均 35 天）、[IoT-J](https://ieee-iotj.org/)（官网平均 6.9 周 × 7 = 48.3 天，网页未注明统计期）。首次决定可能包含编辑直接退稿。IEEE 尚无与 ScienceDirect 外审后决定同口径的数值。
- `publisherGuidance` 保留学会、编辑部、作者指南中的目标、约数、历史数据和不同起算点。日期是核查日，原统计年份如已知则写在说明中。以 [IEEE Access](https://ieeeaccess.ieee.org/about/rapid-peer-review/) 为例，接受或拒绝通知平均 4 周，不能用 4–6 周的出版周期替代。说明不参与天数筛选。
- `letpubAudit`：目录内 248 本 IEEE 刊物均按 ISSN 核对。177 本抽查公开主帖、31 本有条目但未返回公开主帖、40 本未匹配。逐刊状态、来源、各阶段样本数和中位数见 `ieee-letpub-audit.csv`。未匹配不代表没有评论。
- `communityTimeline`：抽查 1,529 条公开主帖，516 帖提供 519 个案例。先前 7 刊每刊 30 或 60 帖，其余按每个条目默认首页至多 10 帖；未穷尽全部评论。127 刊可计算至少一种时长，其中 115 刊可算首轮。用“有 LetPub 首轮案例”或 `letpubFirstOnly: true` 筛选。查看详情时注意发帖年份和样本数，单例不代表常态。仅统计修改、拒稿重投或有评审意见的拒稿为首轮；系统显示 UR 不证明送外审，等待时长不计入已完成的决定。评论首轮中位数单独按 `letpubFirstDays` 排序，按 `maxLetpubFirstDays` 限制天数；不并入官方筛选，不推算录用率。详见 `letpub-analysis.md`、`letpub-cases.csv`、`letpub-summary.csv`。构建时将 `letpub.py`、`letpub-cases.json`、`letpub-audit.json` 放在 `build.py` 同目录。
- `communityReview`：97 本以 ISSN 和刊名核对 LetPub 中文概览，保留原单位。2026-12-28 为本批核查快照，不是投稿或统计日期。阶段、样本量不明，不能当作首轮或官方均值；排除“或约稿”、空值和可能为出版周数的值。未收录 SciRev 批量统计。
- `acceptedExamples`：CrushSCI，[SCI/SSCI Journal Review Time and Quartile Dataset](https://github.com/wangshunqi2020-commits/CrushSCI-Journal-Review-Time)，2026-09-24 快照，[CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/)，仅供非商业使用。按 ISSN 匹配公开 `review_examples.csv`，按 DOI 去重，逐篇复算录用日减收稿日，仅用每刊公开的 3 篇计算中位数。共 43 刊、129 篇，见 `ieee-examples.csv`。这不是全刊统计，未逐篇核验付费全文，不纳入审稿参考或天数筛选。本地研究包包含第三方数据，不作商业分发。
- 复核快照时，`ieee-guidance.json`、`ieee-reviews.json` 与 `build.py` 放在同一目录。只更新本地插件源，需由用户在 SomniQ 确认版本；插件启动不会访问第三方页面。

## 数据边界

- [IEEE 官方 2026 年 12 月刊表](https://open.ieee.org/wp-content/uploads/IEEE-Title-List-December-2026.xlsx)：列出 249 项。248 项已分配 ISSN，包括 3 项带 2026/2027 新刊预告的条目；第 249 项 IEEE Journal on Digital Reality 的刊号待公布，保留在 `announced`，未当成在投刊。表内的杂志、Letters 和 Transactions 均保留。
- [Elsevier 在刊表](https://www.elsevier.com/__data/promis_misc/sd-content/journals/jnlactive.xlsx)：3,480 行，3,477 个不同主刊号。DOAJ 将 Clinical Traditional Medicine and Pharmacology 的 2097-3829 与 2950-5771 列为同刊，故合为 3,476 个条目。四个涉及更名或分刊的历史 ISSN 别名，以单列主刊号优先。ScienceDirect 的周期来自已保存的本地记录与 2026-12-14 检查点，不是本次重新抓取的官网数值；检查点日期不等于每本期刊的测量日期。
- [OpenAlex Sources](https://api.openalex.org/sources)：主要出版集团的 journal 来源，除 IEEE 官表匹配外要求 2025–26 合计至少 5 篇作品。其他来源还包括 [DOAJ 公共目录](https://doaj.org/csv)、Crossref 及下列两份开放数据。出版方、期刊所属集团、托管方可能不同；非官表记录不代表本期一定开放投稿。ShowJCR 分区和 IF 只在本机按原数据匹配，不能将两年篇均被引替代 JIF。
- 首次决定可包括编辑拒稿；**只有“外审后决定”列可用于外审时长筛选**，口径为投稿起算，并非审稿人用时。4 条原值为 0 天的外审数据保留在输入记录，但新版不显示为有效用时。不同稿件群体的统计量不能相减。空白不是零天。
- [IEEE TIM](https://ieee-ims.org/files/ieeeims/2026-12/metrics-2026-11.pdf) 和 [IEEE OJIM](https://ieee-ims.org/files/ieeeims/2026-12/11-2026-ojim-metrics.pdf) 为 2025-12-01 至 2026-11-30 常规稿件首次决定均值。官方指南中的目标、约数、旧社论数据仅作说明，不转成硬筛选数值。DOAJ 为投稿到出版**平均周数**，不是审稿；[MDPI](https://www.mdpi.com/about/journals) 为投稿至首次决定、录用至出版的中位天数，排除会议系列及无数据的零值。录用至出版未假定为在线发表。
- **Manusights (2026.11)**, [Journal AI rules and review times](https://doi.org/10.5281/zenodo.23966001), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。按 ISSN 提取、合并 6,684 个录用时间样本；来源为 PubMed/Crossref，2024–2025 年发表的研究论文，每刊至少 30 篇。中位数包含返修，只针对已录用论文。保留 P25、P75、样本量和出处；不用于推算拒稿或首轮外审周期。
- **Frontier (2026)**, [Open journal metrics](https://doi.org/10.5281/zenodo.25667970), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。按 ISSN 交叉筛选、合并刊名、出版方、领域与开放状态，未将其自有分位当作 JCR 分区。

## 维护与复核

这些脚本是面向本期快照的离线构建工具，不在启动时联网。请在空的**暂存目录**运行，不要在真实插件数据目录运行。构建需要 Python 3.12、openpyxl；插件查询只需标准库。

- `draft/` 是 Journal Advisor 插件源目录；`original/` 是更新前的 Elsevier `elsevier-catalog.json` 及本机 `showjcr-2025.json`、`elsevier-journals.json` 的副本。将后两份也复制到 `stage/`。放入本地 `catalog-speed-checkpoint.json`。避免将私有输入和聚合导出提交到 Git。
- `fetch.py --download` 可显式下载官方表、公开的 OpenAlex 分页和两份 Zenodo 数据；逐文件缓存，不重试拒绝访问的来源。`fill-???.json`（OpenAlex 按 ISSN 补缺）与 `crossref/<ISSN>.json`（仅保留 title/ISSN/publisher）为可选输入。在线来源会变化，复核既有结果请保留原始输入。
- 依次运行 `python -B build.py`、`python -B verify.py -v`、`python -B export.py <输出目录>`（脚本路径按实际填写）。本次的暂存目录为仓库内 `.somniq/tmp/journal-advisor/`。构建输出 `draft/data/catalog.json.gz` 和 `stage/elsevier-catalog.json`；冲突写入 `conflicts.json`，不猜测合并。遇到新版本官表、时间窗口或期刊更名，应先复查来源和测试基线。不会自动安装或批准插件。

## 0.8.6 · 审稿时间视图
两侧分隔条可拖动，箭头折叠或恢复，双击分隔条恢复默认宽度；聚焦分隔条后可用左右键调整。审稿图优先展示，表格和卡片共用阶段和天数。LetPub 评论各阶段以天为单位，显示样本量；概览经验另列，1 周按 7 天、约 1 个月按 30 天换算，不取区间中点，不并入官方时长筛选。原始单位保留在来源记录中。

## 0.8.9 · 离线期刊封面

插件只消费本地封面图集，运行时不抓取期刊页。`data/cover-index.json.gz` 用标准化大写 ISSN 作键，记录 `slot / source / url / checked`。每个 WebP 有 20 × 20 格，单页查询只传槽位；详情返回来源和采集日。`coverSlot=0` 有效。使用 `somniq.asset` 读取资源，不能在运行时拼接宿主 HTTP 地址。数据覆盖 → 期刊封面可筛选缺图；缩写色块不计入覆盖。图片可能属于历史卷期，自动匹配加抽检不能排除误配，限本地研究使用。

工作目录为已准备好的 `.somniq/tmp/journal-advisor/`，依赖 Pillow、requests，界面测试另需 Playwright + Edge。`draft/` 存放插件模板（含旧 LetPub 映射与图片），`raw89.zip` 是首轮候选快照，`soc-urls.json` 与 `soc-<ISSN>.webp` 为已抽检的学会图。缺少这些输入时只从可用缓存构建。各轮在单独 SQLite 文件中断点保存，没有确认的图片不写入插件。步骤如下：

1. 需要联网时，显式运行 `fetch_covers.py --download --primary`（主刊号）、`fetch_covers.py --download`（备用刊号和 Elsevier）、`fetch_covers_mdpi.py --download`（MDPI 当期及相邻期）、`fetch_covers_homepage.py --download`（本地 DOAJ 表与期刊目录内的公开卷期页面）；均支持 `--limit N`。旧快照遇到站内跳转可用 `fetch_covers_homepage.py --download --redirects` 补查。仅使用公开目录的标识和地址，不发送本地收藏、检索词或论文。不会绕过访问限制。单轮跳过已经落库的刊号；重新采集请另建暂存目录。
2. 离线执行 `pack_covers.py <新输出目录>`，生成可安装的 `journal-advisor/` 和 ZIP、逐刊来源 `covers.csv`、缺图列表、出版社分组统计与按 ISSN 命名的独立 WebP 压缩包。源文件和插件图集分离，以免超过 2,048 文件、32 MiB 包或 12 MiB 页面资源限制。不要直接把散图解压到插件目录。
3. 设置 `JOURNAL_TEST_PACKAGE` 指向新输出的 `journal-advisor/`，运行 `python -B` 加 `verify.py`、`verify_ui.py` 和 `verify_covers.py` 的路径。覆盖检查逐格比对独立图，并验证查询、缺图筛选、宿主数据 URL、错误回退。输出的 `cover-coverage.json` 为该次结果，非各渠道返回数之和。
