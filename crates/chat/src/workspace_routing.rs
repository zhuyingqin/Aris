//! Local intent recognition only. Do not touch paths, read files, or infer permission.
use super::{contains_any, resolve_named, BTreeSet, ToolGroup, ToolRoutingMode, ToolRoutingPlan};

pub(super) fn read_only(text: &str) -> bool {
    contains_any(
        text,
        &[
            "不要修改",
            "只读",
            "不修改",
            "不要改",
            "禁止修改",
            "别改",
            "仅查看",
            "不要写",
            "不要替换",
            "不做修改",
            "仅检查",
            "只检查",
            "不用改",
            "不改动",
            "read only",
            "read-only",
            "do not edit",
            "do not modify",
            "don't edit",
            "don't change",
            "without changing",
        ],
    )
}

fn counted_documents(text: &str, windows: bool) -> bool {
    // Require a document noun. A year, an identifier or a row count is not a file count.
    text.match_indices(['份', '个', '篇']).any(|(at, unit)| {
        let tail = text[at + unit.len()..].trim_start();
        if windows {
            if !tail.starts_with("窗口") && !tail.starts_with("片段") {
                return false;
            }
        } else if ![
            "文件",
            "材料",
            "文档",
            "资料",
            "报名表",
            "申请表",
            "表格",
            "表单",
            "报告",
            "论文",
            "模板",
            "简历",
            "附件",
            "文章",
            "合同",
            "表",
        ]
        .iter()
        .any(|noun| tail.starts_with(noun))
        {
            return false;
        }
        let prefix = text[..at].trim_end();
        let count = prefix
            .rsplit(|c: char| !(c.is_ascii_digit() || "零一二两三四五六七八九十百千万".contains(c)))
            .next()
            .unwrap_or_default();
        if prefix[..prefix.len() - count.len()]
            .trim_end()
            .ends_with('第')
        {
            return false;
        }
        count.parse::<u32>().is_ok_and(|n| n > 1)
            || count.contains([
                '二', '两', '三', '四', '五', '六', '七', '八', '九', '十', '百', '千', '万',
            ])
    })
}

fn distinct_text_paths(text: &str) -> bool {
    let mut first = None;
    for token in text.split(|c: char| {
        c.is_whitespace() || "`'\"“”‘’()（）[]【】,，、;；。和与及的把给将".contains(c)
    }) {
        let token = token.trim_end_matches('.');
        let token = ["修改", "更新", "替换", "检查", "编辑"]
            .iter()
            .find_map(|verb| token.strip_prefix(verb))
            .unwrap_or(token);
        let Some((stem, ext)) = token.rsplit_once('.') else {
            continue;
        };
        if stem.is_empty()
            || token.contains("://")
            || !matches!(
                ext,
                "md" | "markdown"
                    | "txt"
                    | "html"
                    | "htm"
                    | "tex"
                    | "rst"
                    | "typ"
                    | "xml"
                    | "css"
                    | "yaml"
                    | "yml"
                    | "toml"
                    | "rs"
                    | "py"
                    | "js"
                    | "ts"
                    | "tsx"
                    | "jsx"
                    | "java"
                    | "c"
                    | "cpp"
                    | "h"
                    | "m"
            )
        {
            continue;
        }
        let path = token.replace('\\', "/");
        let path = path.trim_start_matches("./");
        match &first {
            Some(seen) if seen != path => return true,
            None => first = Some(path.to_owned()),
            _ => {}
        }
    }
    false
}

// Route capabilities, never authorization. A short value supplied in response
// to a file task may have no edit verb whatsoever. Keep it out of unrelated
// chats, and never route on attachment boilerplate or the value itself.
pub(super) fn workspace_group(
    text: &str,
    catalog: &BTreeSet<String>,
    carried: &BTreeSet<String>,
) -> Option<ToolGroup> {
    let text = text.trim();
    if contains_any(
        text,
        &[
            "如何",
            "怎么用",
            "怎么修改",
            "怎样修改",
            "解释",
            "举例",
            "示例",
            "什么意思",
            "how to",
            "how do i",
            "explain",
            "example of",
        ],
    ) {
        return None;
    }
    let read_only = read_only(text);
    let windows =
        read_only && contains_any(text, &["文件", "源码", "文本"]) && counted_documents(text, true);
    let multiple = windows
        || contains_any(
            text,
            &[
                "batch",
                "across files",
                "across the files",
                "across the project",
                "multiple files",
                "all files",
                "these files",
                "all documents",
                "多个文件",
                "跨文件",
                "批量",
                "所有文件",
                "多份",
                "各个文件",
                "全部文件",
                "同步到",
                "统一替换",
                "相关材料",
                "几份",
                "这些文件",
                "全项目",
            ],
        )
        || counted_documents(text, false)
        || distinct_text_paths(text);
    let edit = contains_any(
        text,
        &[
            "replace",
            "update",
            "edit",
            "patch",
            "change",
            "insert",
            "sync",
            "add ",
            "修改",
            "更新",
            "添加",
            "增加",
            "加上",
            "填入",
            "补充",
            "补上",
            "写入",
            "替换",
            "同步",
            "统一",
            "改成",
            "改为",
            "改一下",
            "补齐",
            "填写",
        ],
    );
    // Office binaries and structured tables have their own tool families.
    if !text.contains("workspacepatch")
        && contains_any(
            text,
            &[
                ".docx",
                ".xlsx",
                ".pptx",
                ".pdf",
                ".csv",
                ".parquet",
                "word 文档",
                "word文档",
                "excel 表格",
                "excel表格",
            ],
        )
    {
        return None;
    }
    let recent_files = [
        "WorkspacePatch",
        "WorkspaceBatch",
        "multi_edit",
        "edit_file",
        "read_files",
    ]
    .iter()
    .any(|name| carried.contains(*name))
        || (carried.contains("read_file")
            && (carried.contains("grep_search") || carried.contains("PowerShell")));
    let continuation = recent_files
        && !contains_any(
            text,
            &["一份", "单个文件", "一个文件", "单份", "single file"],
        )
        && text.chars().count() <= 64
        && {
            // Keep the heuristic independent of field names and document language.
            let value = text
                .rsplit_once([':', '：', '=', '是'])
                .map_or(text, |(_, v)| v.trim());
            edit || (value.chars().any(|c| c.is_ascii_digit())
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        };
    let patch =
        !read_only && (continuation || text.contains("workspacepatch") || (multiple && edit));
    if !multiple && !patch && !text.contains("search_context") {
        return None;
    }
    let script = !patch
        && multiple
        && catalog.contains("DataScript")
        && !contains_any(
            text,
            &[
                "不要用 datascript",
                "不要用datascript",
                "不用脚本",
                "不用 datascript",
                "without datascript",
                "do not use datascript",
            ],
        )
        && contains_any(
            text,
            &[
                "统计",
                "汇总",
                "筛选",
                "核对",
                "对比",
                "比对",
                "计数",
                "count",
                "aggregate",
                "compare",
                "filter",
                "datascript",
            ],
        );
    let required = resolve_named(
        catalog,
        if script {
            &["DataScript", "WorkspaceBatch"]
        } else if patch {
            &["WorkspaceBatch", "WorkspacePatch"]
        } else {
            &["WorkspaceBatch"]
        },
    );
    if required.is_empty() {
        return None;
    }
    Some(ToolGroup {
        profile: if script {
            "workspace-script"
        } else if patch {
            "workspace-patch"
        } else {
            "workspace-batch"
        }
        .into(),
        reason: if continuation {
            "short follow-up after workspace activity"
        } else {
            "batch workspace intent"
        }
        .into(),
        required,
        optional: vec![],
    })
}

impl ToolRoutingPlan {
    #[must_use]
    pub fn workspace_guidance(&self) -> Option<&'static str> {
        if self.mode != ToolRoutingMode::Active || !self.active_names.contains("WorkspaceBatch") {
            return None;
        }
        if self.profile.contains("workspace-script") && self.active_names.contains("DataScript") {
            return Some("Use one read-only DataScript for dependent searches and aggregation. Declare narrow paths. Reuse complete grep matches without rereading lines. For independent missing windows use await Promise.all with tools.async.read. Check errors and coverage; return counts and file/line evidence, not full files.");
        }
        if self.profile.contains("workspace-patch") && self.active_names.contains("WorkspacePatch")
        {
            Some(concat!(
                "A value alone grants no write permission. Use only the established edit scope; ask if unclear. ",
                "For authorized cross-file edits, reuse current anchors or locate them together with WorkspaceBatch search_context (patterns, context_lines). ",
                "Check skipped/truncated. Use its revisions and group independent edits into one WorkspacePatch. ",
                "Check verified results; repair only unpublished targets. Do not re-read successful writes just to confirm them. Semantic review remains separate."
            ))
        } else if self.profile.contains("workspace-batch") {
            Some("Batch known windows with read_files; for unknown locations use WorkspaceBatch search_context with literal patterns and context_lines. Reuse returned windows; check skipped/truncated before claiming coverage.")
        } else {
            None
        }
    }
}
