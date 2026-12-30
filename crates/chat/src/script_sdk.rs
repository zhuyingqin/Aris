//! Derive JS signatures from the filtered native catalog, before routing.
use super::{ChatToolSpec, PermissionMode};
use runtime::data_script::ScriptTool;
use std::fmt::Write;

pub(super) fn describe(specs: &mut [ChatToolSpec]) {
    let Some(index) = specs.iter().position(|s| s.name == "DataScript") else {
        return;
    };
    let find = |name: &str| {
        specs
            .iter()
            .find(|s| s.name == name && s.required_permission == PermissionMode::ReadOnly)
    };
    let mut sdk = String::new();
    for tool in ScriptTool::ALL {
        let Some(spec) = find(tool.name()) else {
            continue;
        };
        if tool == ScriptTool::ReadMany && find("read_file").is_none() {
            continue;
        }
        let schema = &spec.input_schema;
        let Some(props) = schema["properties"].as_object() else {
            continue;
        };
        let required = schema["required"].as_array();
        let mut fields = Vec::new();
        for (key, field) in props {
            if key.starts_with('-') {
                continue;
            }
            let needed = required.is_some_and(|a| a.iter().any(|v| v == key));
            let suffix = if field["type"] == "array" { "[]" } else { "" };
            fields.push((
                !needed,
                format!("{key}{}{suffix}", if needed { "" } else { "?" }),
            ));
        }
        fields.sort();
        let fields = fields
            .into_iter()
            .map(|(_, f)| f)
            .collect::<Vec<_>>()
            .join(",");
        let method = serde_json::to_value(tool).expect("script tool name");
        let result = match tool {
            ScriptTool::Read => {
                "file{content,revision,startLine,totalLines,nextOffset?}; offset from 0".into()
            }
            ScriptTool::ReadMany => {
                "results[].result; requests contain {path,offset?,limit?}".into()
            }
            ScriptTool::Batch => {
                let mut kinds = vec![];
                for (name, kind) in [
                    ("read_file", "read"),
                    ("grep_search", "grep"),
                    ("glob_search", "glob"),
                ] {
                    if find(name).is_some() {
                        kinds.push(kind);
                    }
                }
                if kinds.is_empty() {
                    continue;
                }
                if kinds.contains(&"read") && kinds.contains(&"grep") {
                    kinds.push("search_context (patterns[])");
                }
                format!("results[].result; operations use kind={}", kinds.join("|"))
            }
            ScriptTool::Grep => concat!(
                "matches[{path,line,text}]|counts[{path,count}]|filenames ",
                "(output_mode: content|count|files_with_matches)"
            )
            .into(),
            ScriptTool::Glob => "filenames".into(),
            ScriptTool::Query => concat!(
                "items; query(args) unwraps data, rows(source,steps=[]) ",
                "auto-pages [{data,sourceRows}] (one-based)"
            )
            .into(),
        };
        let _ = write!(
            sdk,
            "tools.{}({{{fields}}}) -> data.{result}. ",
            method.as_str().unwrap()
        );
    }
    specs[index].description.push_str(sdk.trim_end());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_sdk_follows_the_read_only_catalog() {
        let mut specs = tools::mvp_tool_specs()
            .into_iter()
            .map(ChatToolSpec::from)
            .collect::<Vec<_>>();
        if !specs.iter().any(|s| s.name == "DataScript") {
            return;
        }
        specs.retain(|s| s.name != "read_file");
        specs
            .iter_mut()
            .find(|s| s.name == "DataQuery")
            .unwrap()
            .required_permission = PermissionMode::WorkspaceWrite;
        let glob = specs.iter_mut().find(|s| s.name == "glob_search").unwrap();
        glob.input_schema["properties"]["added"] = serde_json::json!({"type":"string"});
        describe(&mut specs);
        let desc = &specs
            .iter()
            .find(|s| s.name == "DataScript")
            .unwrap()
            .description;
        assert!(
            desc.contains("tools.glob({pattern,added?,path?})"),
            "{desc}"
        );
        for missing in [
            "tools.read(",
            "tools.readMany(",
            "tools.query(",
            "search_context",
        ] {
            assert!(!desc.contains(missing));
        }
    }
}
