//! A visible schema alone does not tell the model when to choose a local
//! computation over reading the entire input. Route and advise on the same
//! current-turn intent, independent of any schemas retained for cache reuse.
use super::{
    contains_any, routing_text, ChatToolSpec, ToolGroup, ToolRoutingMode, ToolRoutingPlan,
};
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Copy)]
enum Operation {
    Doi,
    Deduplicate,
    Aggregate,
    Select,
    Columns,
    Reuse,
    Script,
}

pub(super) fn declined(text: &str, tool: &str) -> bool {
    let name = match tool {
        "DataQuery" => "dataquery",
        "DataPublish" => "datapublish",
        "DataScript" => "datascript",
        _ => return false,
    };
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].trim_end();
        [
            "不要用",
            "不要使用",
            "不用",
            "禁止使用",
            "避免使用",
            "without",
            "do not use",
            "don't use",
            "avoid",
        ]
        .iter()
        .any(|prefix| before.ends_with(prefix))
    })
}

fn operation(text: &str) -> Option<Operation> {
    let has = |terms: &[&str]| contains_any(text, terms);
    // Respect an explicit workflow. A filename, old schema or code example
    // alone is not an instruction to process data.
    if declined(text, "DataQuery")
        || has(&[
            "read_file",
            "read file tool",
            "read-files",
            "写脚本",
            "写一个脚本",
            "写代码",
            "生成代码",
            "python 脚本",
            "python脚本",
            "用 python",
            "用python",
            "write a script",
            "write code",
            "using pandas",
            "如何使用",
            "怎么用",
            "解释一下",
            "how to",
            "how do i",
            "write a python",
            "pandas.",
            "原样",
            "原文",
            "逐行显示",
            "raw text",
            "verbatim",
            "http://",
            "https://",
            ".xlsx",
            ".xls",
            ".pdf",
            ".docx",
            ".jsonl",
            ".tsv",
            ".parquet",
        ])
    {
        return None;
    }
    let words = text
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .collect::<Vec<_>>();
    let token = |name| words.contains(&name);
    let table_id = text.match_indices("table:").any(|(i, _)| {
        text[i + "table:".len()..]
            .bytes()
            .take_while(u8::is_ascii_hexdigit)
            .count()
            >= 3
    });
    let previous = table_id || has(&["上张结果表", "刚才的结果表", "上次的结果表"]);
    let local = token("csv")
        || token("json")
        || previous
        || token("dataquery")
        || has(&["工具产物", "tool-output/", "tool-output\\"]);
    let tabular = local
        || has(&[
            "文献表",
            "论文表",
            "表格",
            "数据集",
            "实验记录",
            "实验结果",
            "dataset",
        ]);
    let multi = text.matches(".csv").count()
        + text.matches(".json").count()
        + text.matches("table:").count()
        >= 2
        || has(&[
            "多个文件",
            "多文件",
            "多张表",
            "多份",
            "跨表",
            "多表",
            "multiple files",
            "multiple tables",
        ]);
    let custom = has(&[
        "提升率",
        "改进率",
        "加权平均",
        "交叉统计",
        "中位数",
        "median",
        "weighted mean",
        "relative improvement",
    ]);
    let combine = multi
        && has(&[
            "合并",
            "对比",
            "关联",
            "去重",
            "排名",
            "汇总",
            "比对",
            "原始行号",
            "join",
            "merge",
            "compare",
            "dedup",
            "rank",
            "source row",
            "global maximum",
            "across both",
        ]);
    if !declined(text, "DataScript")
        && !has(&[
            "不用脚本",
            "不要脚本",
            "不要用脚本",
            "不要使用脚本",
            "without scripts",
            "no scripts",
        ])
        && (token("datascript") || (tabular && (custom || combine)))
    {
        return Some(Operation::Script);
    }
    let doi = (token("doi") || token("dois"))
        && !has(&["按标题", "按题名", "按作者", "by title", "by author"]);
    if has(&[
        "去重",
        "合并重复",
        "dedup",
        "de-duplicate",
        "remove duplicates",
        "distinct doi",
        "unique doi",
    ]) {
        if doi {
            return Some(Operation::Doi);
        }
        if tabular || has(&["文献", "论文", "记录", "papers", "records"]) {
            return Some(Operation::Deduplicate);
        }
    }
    if has(&["分组统计", "汇总实验", "实验结果汇总", "aggregate results"])
        || (tabular
            && (token("mean")
                || token("min")
                || token("max")
                || has(&[
                    "均值",
                    "平均值",
                    "标准差",
                    "最大值",
                    "最小值",
                    "分组",
                    "聚合",
                    "aggregate",
                    "group by",
                    "grouped by",
                    "average",
                    "stddev",
                    "standard deviation",
                    "maximum",
                    "minimum",
                ])))
    {
        return Some(Operation::Aggregate);
    }
    if tabular
        && has(&[
            "表头",
            "列名",
            "哪些列",
            "哪些字段",
            "column names",
            "list columns",
            "headers",
        ])
    {
        return Some(Operation::Columns);
    }
    if tabular
        && has(&[
            "筛选",
            "过滤",
            "选取",
            "保留",
            "提取列",
            "统计",
            "汇总",
            "总行数",
            "filter",
            "select fields",
            "select columns",
            "row count",
            "count rows",
        ])
    {
        return Some(Operation::Select);
    }
    if previous {
        return Some(Operation::Reuse);
    }
    None
}

pub(super) fn group(text: &str, catalog: &BTreeSet<String>) -> Option<ToolGroup> {
    if !catalog.contains("DataQuery") {
        return None;
    }
    let op = operation(text)?;
    let export = catalog.contains("DataPublish")
        && !declined(text, "DataPublish")
        && contains_any(
            text,
            &[
                "导出",
                "另存",
                "保存结果",
                "保存为",
                "写入",
                "export",
                "save as",
                "save the result",
            ],
        )
        && !contains_any(
            text,
            &[
                "不要导出",
                "不导出",
                "不用导出",
                "无需导出",
                "不要保存",
                "无需保存",
                "不写入",
                "不要写入",
                "do not export",
                "without exporting",
                "do not save",
            ],
        );
    let mut required = vec!["DataQuery".to_string()];
    if matches!(op, Operation::Script) && catalog.contains("DataScript") {
        required.push("DataScript".into());
    }
    if export {
        required.push("DataPublish".to_string());
    }
    Some(ToolGroup {
        profile: "tables".into(),
        reason: "local table processing".into(),
        required,
        optional: Vec::new(),
    })
}

// Only an unambiguous current-turn path is eligible for a bounded probe.
// Never search the workspace or infer a file from past tool results.
fn single_source(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    if lower.contains(super::RESUME_PREAMBLE) || lower.contains("```") || lower.contains("~~~") {
        return None;
    }
    let mut matches = lower
        .match_indices(".csv")
        .chain(lower.match_indices(".json"));
    let (at, ext) = matches.next()?;
    let end = at + ext.len();
    if matches.next().is_some()
        || lower[end..].starts_with(|ch: char| ch.is_ascii_alphanumeric() || "_-/\\".contains(ch))
    {
        return None;
    }
    if let Some((_, tail)) = text[..end].rsplit_once("[Attached file: ") {
        return text[end..].starts_with(']').then_some(tail);
    }
    if let Some(quote) = text[end..].chars().next().filter(|ch| "'\"`".contains(*ch)) {
        return text[..at].rfind(quote).map(|start| &text[start + 1..end]);
    }
    text[..end]
        .rsplit(|ch: char| ch.is_whitespace() || "，。；：（(,;=".contains(ch))
        .next()
}

impl ToolRoutingPlan {
    /// Return true when this turn can start with direct reading. The budget
    /// pass restores prior schemas separately from the current task's needs.
    pub fn adapt_table_route(
        &mut self,
        text: &str,
        specs: &[ChatToolSpec],
        workspace: &Path,
        previous: Option<&BTreeSet<String>>,
        carried: &BTreeSet<String>,
    ) -> bool {
        if self.mode != ToolRoutingMode::Active
            || self.profile != "core+tables"
            || !self.active_names.contains("DataQuery")
            || !self.active_names.contains("read_files")
            || !self.active_names.contains("ToolSearch")
            || self.active_names.contains("DataPublish")
            || self.pinned_names.contains("DataScript")
        {
            return false;
        }
        let lower = text.to_lowercase();
        let Some(source) = single_source(text) else {
            return false;
        };
        let Some(op) = operation(&lower) else {
            return false;
        };
        let cached = |name: &str| {
            carried.contains(name) || previous.is_some_and(|names| names.contains(name))
        };
        if lower.contains("table:")
            || contains_any(
                &lower,
                &[
                    "上次", "之前", "上轮", "记忆", "历史", "计划", "待办", "回忆", "会话", "上文",
                    "previous", "earlier", "memory", "history", "plan", "todo", "recall",
                    "session",
                ],
            )
        {
            return false;
        }
        // Retain actual use and pins. The subsequent efficiency pass can
        // restore a cached name without counting it as fresh demand forever.
        let mut deferred = false;
        for name in ["memory", "session_search", "TodoWrite"] {
            if !carried.contains(name)
                && !self.pinned_names.contains(name)
                && self.active_names.remove(name)
            {
                self.deferred_names.insert(name.to_string());
                deferred = true;
            }
        }
        if deferred {
            self.reasons
                .push("single table: defer unused planning and recall tools".into());
        }
        if cached("DataQuery")
            || lower.contains("dataquery")
            || contains_any(
                &lower,
                &[
                    "导出",
                    "另存",
                    "保存",
                    "发布",
                    "写入",
                    "export",
                    "save",
                    "publish",
                    "仅本地",
                    "本地处理",
                    "不要读取",
                    "不读取",
                    "不要上传",
                    "隐私",
                    "敏感",
                    "不展示",
                    "脱敏",
                    "不上传",
                    "不外传",
                    "不返回原始",
                    "local only",
                    "without reading",
                    "do not read",
                    "private",
                    "sensitive",
                    "标准差",
                    "均值",
                    "平均",
                    "分组",
                    "精确",
                    "追溯",
                    "归一",
                    "规范化",
                    "先筛选",
                    "聚合",
                    "group by",
                    "grouped",
                    "aggregate",
                    "mean",
                    "average",
                    "stddev",
                    "standard deviation",
                    "trace",
                    "normalize",
                    "exact",
                    "只保留",
                    "仅保留",
                    "select fields",
                    "select columns",
                ],
            )
        {
            return false;
        }
        if matches!(op, Operation::Columns | Operation::Reuse) {
            return false;
        }
        let Some(shape) = tools::small_table_profile(workspace, source) else {
            return false;
        };
        let Some(query) = specs.iter().find(|s| s.name == "DataQuery") else {
            return false;
        };
        // The first-turn gain disappears when the raw table approaches
        // the schema cost. The probe includes escaping. Reserve the envelope
        // (about 320 characters for read_files on a single short path).
        let mut budget = super::single_tool_schema_tokens(query)
            .saturating_sub(96)
            .min(450);
        // A raw read remains in the transcript. Be more conservative when
        // continuing a session, even when DataQuery has not yet been loaded.
        if previous.is_some_and(|names| !names.is_empty()) || !carried.is_empty() {
            budget /= 2;
        }
        let max_rows = match op {
            Operation::Doi if shape.plain_dois => 24,
            Operation::Select => 24,
            Operation::Deduplicate => 12,
            Operation::Aggregate => 8,
            _ => return false,
        };
        if shape.rows > max_rows
            || shape.columns > 6
            || shape.rows * shape.columns > 80
            || shape.tokens > budget
        {
            return false;
        }
        self.active_names.remove("DataQuery");
        self.pinned_names.remove("DataQuery");
        self.deferred_names.insert("DataQuery".into());
        self.reasons
            .push("small local table: defer DataQuery for direct reading".into());
        true
    }

    /// Static, request-only guidance. Never interpolate file paths, inferred
    /// column names or text from a tool result into instructions.
    #[must_use]
    pub fn table_query_hint(&self, user_text: &str) -> Option<&'static str> {
        if self.mode != ToolRoutingMode::Active || !self.active_names.contains("DataQuery") {
            return None;
        }
        let text = routing_text(&user_text.to_lowercase());
        Some(match operation(&text)? {
            Operation::Script if self.active_names.contains("DataScript") => "Start this multi-step task with a single DataScript call. Declare all sources. Use rows(filename) for all rows, with automatic pagination. Access r.data and r.sourceRows[0]. Write short JS and return the answer. Check exclusions and report any partial failure.",
            Operation::Script => "Use DataQuery for local table computations. Verify each source and all pages before combining results.",
            Operation::Doi => r#"For local tables use DataQuery first, without reading the file into chat. Use {"op":"deduplicate","field":"doi","normalize":"doi"} with the actual DOI column. Derive counts from rowCount and issueCounts (missingKey, invalidDoi, duplicate)."#,
            Operation::Deduplicate => "For local CSV/JSON use DataQuery first with a deduplicate step on the requested key. Check rowCount and issueCounts. Use view=columns if the key is unclear.",
            Operation::Aggregate => "For local tables use DataQuery first, without reading the file into chat. Use op=aggregate with field set to the numeric column and group_by set to the grouping columns if requested. Check count and excluded. Use view=columns for unknown fields.",
            Operation::Select => "Use DataQuery first for local CSV/JSON. Combine filter and select steps as needed. Use rowCount for the total and view=columns for unknown fields.",
            Operation::Columns => "Inspect the local table with DataQuery view=columns. Follow nextOffset for more fields.",
            Operation::Reuse => "Use DataQuery with the existing table: ID as source. Reuse the stored result for paging, issues or trace.",
        })
    }
}
