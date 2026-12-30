//! Local, content-free diagnostics. Estimates describe input, never billing.
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Clone, Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub tools: usize,
    pub skills: usize,
    pub instructions: usize,
    pub system: usize,
    pub messages: usize,
    pub calls: usize,
    pub results: usize,
    pub images: usize,
    pub common_prefix: usize,
    pub change: &'static str,
}

#[derive(Default)]
pub struct Prefix {
    protocol: String,
    blocks: Vec<(&'static str, [u8; 32], usize)>,
}

impl Prefix {
    pub fn observe(&mut self, protocol: &str, body: &Value) -> Estimate {
        let mut next = Self {
            protocol: protocol.into(),
            blocks: Vec::new(),
        };
        let mut counts = Estimate::default();
        let mut add = |kind, value: &Value| {
            if value.is_null() {
                return;
            }
            let raw = serde_json::to_string(value).unwrap_or_default();
            let mut tag = kind;
            let size = if kind == "images" {
                0
            } else {
                crate::estimate_text_tokens(&raw)
            };
            if kind == "system" {
                let text = value
                    .as_str()
                    .or_else(|| value["text"].as_str())
                    .unwrap_or_default();
                let mut skills = 0;
                let mut instructions = 0;
                let mut section = "";
                for line in text.lines() {
                    if line.starts_with("# ") {
                        section = line;
                    }
                    match section {
                        "# Available skills" => skills += crate::estimate_text_tokens(line),
                        "# Project instructions" => {
                            instructions += crate::estimate_text_tokens(line)
                        }
                        _ => {}
                    }
                }
                skills = skills.min(size);
                instructions = instructions.min(size - skills);
                counts.skills += skills;
                counts.instructions += instructions;
                counts.system += size - skills - instructions;
                if text.starts_with("# Available skills") {
                    tag = "skills";
                }
                if text.starts_with("# Project instructions") {
                    tag = "instructions";
                }
            } else {
                match kind {
                    "tools" => counts.tools += size,
                    "calls" => counts.calls += size,
                    "results" => counts.results += size,
                    "images" => {
                        counts.images += 1;
                    }
                    _ => counts.messages += size,
                }
            }
            next.blocks
                .push((tag, Sha256::digest(raw.as_bytes()).into(), size));
        };
        // An appended schema preserves the earlier tool definitions, but
        // moves the system and history. A boundary distinguishes this from
        // an ordinary message append, even on a tools-only request.
        if let Some(tools) = body["tools"].as_array() {
            for tool in tools {
                add("tools", tool);
            }
            add("tools", &Value::Array(Vec::new()));
        } else {
            add("tools", &body["tools"]);
        }
        for field in ["system", "instructions", "messages", "input"] {
            let value = &body[field];
            let items = value
                .as_array()
                .map_or(std::slice::from_ref(value), Vec::as_slice);
            for item in items {
                if item.is_null() {
                    continue;
                }
                let role = item["role"].as_str().unwrap_or_default();
                let kind = match (role, item["type"].as_str()) {
                    ("system" | "developer", _) => "system",
                    ("tool", _) | (_, Some("function_call_output")) => "results",
                    (_, Some("function_call")) => "calls",
                    _ if matches!(field, "system" | "instructions") => "system",
                    _ => "messages",
                };
                if item.get("content").is_none() {
                    add(kind, item);
                    continue;
                }
                // Keep role and tool IDs in the fingerprint even when content is identical.
                let envelope = item
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(key, _)| !matches!(key.as_str(), "content" | "tool_calls"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let calls = item.get("tool_calls");
                add(kind, &Value::Object(envelope));
                let content = &item["content"];
                for block in content
                    .as_array()
                    .map_or(std::slice::from_ref(content), Vec::as_slice)
                {
                    match block["type"].as_str() {
                        Some("image" | "image_url" | "input_image") => add("images", block),
                        Some("tool_use") => add("calls", block),
                        Some("tool_result") if block["content"].is_array() => {
                            add("results", &block["tool_use_id"]);
                            for part in block["content"].as_array().into_iter().flatten() {
                                add(
                                    if part["type"] == "image" {
                                        "images"
                                    } else {
                                        "results"
                                    },
                                    part,
                                );
                            }
                        }
                        Some("tool_result") => add("results", block),
                        _ => add(kind, block),
                    }
                }
                if let Some(calls) = calls {
                    add("calls", calls);
                }
            }
        }
        counts.change = if self.blocks.is_empty() {
            "initial"
        } else if self.protocol != protocol {
            "protocol"
        } else {
            let common = self
                .blocks
                .iter()
                .zip(&next.blocks)
                .take_while(|(a, b)| a == b)
                .count();
            counts.common_prefix = self.blocks[..common].iter().map(|b| b.2).sum();
            if common == self.blocks.len() {
                if common == next.blocks.len() {
                    "identical"
                } else {
                    "append"
                }
            } else {
                next.blocks.get(common).map_or("shortened", |block| block.0)
            }
        };
        *self = next;
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn token_diagnostics_counts_only_unchanged_leading_schemas() {
        let mut prefix = Prefix::default();
        let mut body = json!({"tools":[{"name":"first"},{"name":"second"}],"system":"long preamble"});
        let original = prefix.observe("chat", &body);
        body["tools"].as_array_mut().unwrap().push(json!({"name":"third"}));
        let expanded = prefix.observe("chat", &body);
        assert_eq!(expanded.change, "tools");
        assert!(expanded.common_prefix > 0 && expanded.common_prefix <= original.tools);
        body["tools"][1]["description"] = json!("updated");
        let changed = prefix.observe("chat", &body);
        assert_eq!(changed.change, "tools");
        assert!(changed.common_prefix > 0 && changed.common_prefix < expanded.common_prefix);
        body["tools"].as_array_mut().unwrap().truncate(1);
        let shortened = prefix.observe("chat", &body);
        assert_eq!(shortened.change, "tools");
        assert_eq!(shortened.common_prefix, changed.common_prefix);
    }

    #[test]
    fn token_diagnostics_replay() {
        let mut prefix = Prefix::default();
        let mut body = json!({"tools":[{"name":"x"}],"messages":[
            {"role":"system","content":"# Available skills\n- private-skill"},
            {"role":"assistant","tool_calls":[{"id":"call"}],"content":null},
            {"role":"tool","content":"private-output"}]});
        let first = prefix.observe("chat", &body);
        assert!(first.tools > 0 && first.skills > 0 && first.calls > 0 && first.results > 0);
        assert!(!serde_json::to_string(&first).unwrap().contains("private"));
        assert_eq!(prefix.observe("chat", &body).change, "identical");
        body["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"user","content":"next"}));
        let appended = prefix.observe("chat", &body);
        assert_eq!(appended.change, "append");
        assert!(appended.common_prefix > 0);
        body["messages"][2]["content"] = json!("folded");
        assert_eq!(prefix.observe("chat", &body).change, "results");
        body["tools"][0]["parameters"] = json!({});
        assert_eq!(prefix.observe("chat", &body).change, "tools");
        assert_eq!(prefix.observe("responses", &body).change, "protocol");
    }

    #[test]
    fn token_diagnostics_multimodal() {
        let data = "x".repeat(100000);
        let report = Prefix::default().observe(
            "messages",
            &json!({
            "system":[{"text":"# Project instructions\nabc"}],
            "messages":[{"role":"user","content":[{"type":"tool_result","content":[
                {"type":"image","source":{"data":data}},{"type":"text","text":"done"}]}]}]}),
        );
        assert_eq!(report.images, 1);
        assert!(report.instructions > 0 && report.results < 100);
    }
}
