//! Local-only, line-delimited JSON adapter for the token replay harness.
//! Never run historical model commands. Read/query a temporary JSON array,
//! or run DataScript against fresh, numbered JSON fixtures in a new session.
#[path = "token_replay/script.rs"]
mod script;
use aris_chat::{efficiency, ChatToolSpec, ToolRoutingMode, ToolRoutingPlan};
use runtime::{estimate_text_tokens, PermissionMode, ProjectExecutionContext};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, BufRead},
    time::{SystemTime, UNIX_EPOCH},
};

fn names(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn previous_order(v: &Value) -> Vec<String> {
    v["previous"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn catalog(v: &Value) -> Result<Value, String> {
    let specs = v["tools"]
        .as_array()
        .ok_or("no tools")?
        .iter()
        .map(|s| ChatToolSpec {
            name: s["name"].as_str().unwrap_or_default().to_string(),
            description: s["description"].as_str().unwrap_or_default().to_string(),
            input_schema: s["inputSchema"].clone(),
            required_permission: PermissionMode::ReadOnly,
        })
        .collect::<Vec<_>>();
    let active = names(&v["activeTools"]);
    let all = specs
        .iter()
        .map(|t| t.name.clone())
        .collect::<BTreeSet<_>>();
    let pinned = names(&v["pinnedTools"]);
    if !active.is_subset(&all) || !pinned.is_subset(&active) || !active.contains("ToolSearch") {
        return Err("incomplete catalog".into());
    }
    let prior = names(&v["previous"]);
    let carried = names(&v["carried"]);
    let mut plan = ToolRoutingPlan {
        mode: ToolRoutingMode::Active,
        profile: v["profile"].as_str().unwrap_or("core").to_owned(),
        catalog_names: all.clone(),
        // Legacy traces do not distinguish required names from optional ones.
        intent_names: if v["intentTools"].is_array() {
            names(&v["intentTools"])
        } else if v["profile"].as_str().unwrap_or("core") == "core" {
            pinned.clone()
        } else {
            active.clone()
        },
        active_names: active,
        pinned_names: pinned,
        deferred_names: BTreeSet::new(),
        reasons: vec![],
        packs: vec![],
    };
    let mut policy = efficiency::Policy::for_model(v["model"].as_str().unwrap_or_default());
    if let Some(budget) = v["budget"].as_u64() {
        policy.schemas = Some(budget as usize);
    }
    let measure = |ns: &BTreeSet<String>| {
        let schemas = specs.iter().filter(|s| ns.contains(&s.name)).map(|s|
            json!({"type":"function","function":{"name":s.name,"description":s.description,"parameters":s.input_schema}})
        ).collect::<Vec<_>>();
        estimate_text_tokens(&json!(schemas).to_string())
    };
    let before = measure(&plan.active_names);
    efficiency::apply_with_order(
        &mut plan,
        &specs,
        "",
        (!prior.is_empty()).then_some(&prior),
        &previous_order(v),
        &carried,
        policy,
    );
    Ok(
        json!({"before":before,"after":measure(&plan.active_names),"kept":plan.active_names,"budget":policy.schemas}),
    )
}

struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_workspace(request: &Value) -> Result<Scratch, String> {
    let records = request["data"].as_array().ok_or("need data")?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "clock")?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("somniq-replay-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).map_err(|_| "cannot create temporary workspace")?;
    let scratch = Scratch(root);
    let root = &scratch.0;
    let bytes = if request["compact"] == true {
        serde_json::to_vec(records)
    } else {
        serde_json::to_vec_pretty(records)
    }
    .map_err(|_| "json")?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("source too large".into());
    }
    fs::write(root.join("sample.json"), bytes).map_err(|_| "write")?;
    Ok(scratch)
}

fn query(v: &Value) -> Result<Value, String> {
    let input = &v["input"];
    let tool = v["tool"].as_str().ok_or("need tool")?;
    match tool {
        "read_files" if *input == json!({"requests":[{"path":"sample.json"}]}) => (),
        "DataQuery" if input["source"] == "sample.json" => (),
        _ => return Err("outside replay scope".into()),
    }
    let scratch = sample_workspace(v)?;
    let root = &scratch.0;
    let context = ProjectExecutionContext::new(root)
        .with_env(runtime::ARIS_WORKSPACE_ROOT_ENV, root)
        .with_env(runtime::ARIS_SESSIONS_DIR_ENV, root.join("sessions"))
        .with_env(runtime::ARIS_RUNTIME_ROOT_ENV, root.join("runtime"))
        .with_env("ARIS_DESKTOP_PROJECT_ID", "evaluation");
    let ctx = tools::ToolRunContext {
        session_id: Some("evaluation".into()),
        project_execution_context: Some(context),
        ..Default::default()
    };
    let out =
        tools::execute_tool_with_context(tool, input, ctx).map_err(|_| "tool rejected request")?;
    let mut result: Value = serde_json::from_str(&out).map_err(|_| "output")?;
    if tool == "read_files" {
        let file = &mut result["results"][0]["result"]["file"];
        if file["truncated"] != false || file["numLines"] != file["totalLines"] {
            return Err("partial source".into());
        }
        file["filePath"] = json!("sample.json");
        result["results"][0]["path"] = json!("sample.json");
    }
    Ok(result)
}

/// Route an anonymous benchmark turn through the shared built-in catalog.
/// Never load local MCP servers, plugins, or user-authored prompts here.
fn route(v: &Value) -> Result<Value, String> {
    let text = v["text"].as_str().ok_or("missing task")?;
    let model = v["model"].as_str().ok_or("missing model")?;
    let optimized = v["optimized"].as_bool().ok_or("missing arm")?;
    let mut specs = aris_chat::chat_tool_specs(tools::mvp_tool_specs());
    if !optimized {
        specs.retain(|s| !matches!(s.name.as_str(), "DataQuery" | "DataPublish" | "DataScript"));
    }
    let prior = names(&v["previous"]);
    let mut plan = aris_chat::route_chat_tools_with_carry_forward(
        text,
        &specs,
        ToolRoutingMode::Active,
        &prior,
    );
    let policy = efficiency::Policy::for_model(model);
    let order = previous_order(v);
    let mut direct = false;
    if optimized {
        if !policy.shadow && !v["data"].is_null() {
            let scratch = sample_workspace(v)?;
            direct = plan.adapt_table_route(text, &specs, &scratch.0, Some(&prior), &prior);
        }
        efficiency::apply_with_order(
            &mut plan,
            &specs,
            text,
            (!prior.is_empty()).then_some(&prior),
            &order,
            &prior,
            policy,
        );
    }
    if optimized && policy.stable_routing(&plan) {
        efficiency::order_for_cache(&mut specs, &order, &plan.active_names);
    }
    let guidance = if optimized {
        let allow_system = prior.is_empty() || v["previousSystemHint"] == true;
        policy.table_guidance(&plan, text, allow_system)
    } else {
        efficiency::TableGuidance::default()
    };
    // Use the same registry build for routing and the actual request schemas.
    let tools: Vec<_> = specs
        .iter()
        .filter(|s| plan.active_names.contains(&s.name))
        .map(|s| json!({"name":s.name,"description":s.description,"input_schema":s.input_schema}))
        .collect();
    Ok(
        json!({"active":plan.active_names,"pinned":plan.pinned_names,"hint":guidance.turn,
        "systemHint":guidance.system,"tools":tools,
        "direct":direct,"profile":plan.profile}),
    )
}

fn dispatch(v: &Value) -> Result<Value, String> {
    match v["mode"].as_str() {
        Some("route") => route(v),
        Some("catalog") => catalog(v),
        Some("query") => query(v),
        Some("script") => script::replay(v),
        Some("skills") => {
            let mut sections = vec![v["text"].as_str().ok_or("no text")?.to_owned()];
            let before = estimate_text_tokens(&sections[0]);
            let policy = efficiency::Policy::for_model(v["model"].as_str().unwrap_or_default());
            if let Some(cap) = policy.skills {
                efficiency::budget_skills(&mut sections, cap);
            }
            Ok(
                json!({"before":before,"after":estimate_text_tokens(&sections[0]),"budget":policy.skills}),
            )
        }
        _ => Err("unknown mode".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_measures_the_same_encoding_that_the_tool_reads() {
        let rows = vec![json!({"doi":"10.1000/a","group":1,"score":2}); 22];
        let mut item = json!({"model":"test","text":"按 DOI 去重 sample.json","optimized":true,
            "tool":"read_files","input":{"requests":[{"path":"sample.json"}]},"data":rows});
        for compact in [false, true] {
            item["compact"] = json!(compact);
            assert_eq!(route(&item).unwrap()["direct"], compact);
            let out = query(&item).unwrap();
            let text = out["results"][0]["result"]["file"]["content"]
                .as_str()
                .unwrap();
            assert_eq!(text.contains('\n'), !compact);
            assert_eq!(serde_json::from_str::<Value>(text).unwrap(), item["data"]);
        }
    }

    #[test]
    fn adaptive_routing_uses_shape_complexity_and_cache_state() {
        let task = "按 DOI 去重 sample.json";
        let row = json!({"doi":"10.0000/x0001","group":1,"score":2});
        let mut compact = vec![row.clone(); 14];
        for r in &mut compact[..8] {
            r["doi"] = json!("");
        }
        let mut request = json!({"model":"test", "text":task,"optimized":true, "data":compact});
        let direct = route(&request).unwrap();
        assert_eq!(direct["direct"], true, "{}", direct["profile"]);
        assert!(direct["hint"].is_null());
        assert!(!names(&direct["active"]).contains("DataQuery"));
        assert!(!names(&direct["pinned"]).contains("DataQuery"));
        assert!(names(&direct["active"]).contains("ToolSearch"));
        for name in ["memory", "session_search", "TodoWrite"] {
            assert!(!names(&direct["active"]).contains(name));
        }
        for name in ["edit_file", "multi_edit", "read_files", "Skill"] {
            assert!(names(&direct["pinned"]).contains(name));
        }
        request["previous"] = json!(["memory", "session_search", "TodoWrite"]);
        let continuing = route(&request).unwrap();
        assert_eq!(continuing["direct"], false);
        assert!(names(&request["previous"]).is_subset(&names(&continuing["active"])));
        request["previous"] = json!([]);
        request["text"] = json!("结合上次会话的计划按 DOI 去重 sample.json");
        assert!(names(&route(&request).unwrap()["active"]).contains("session_search"));
        request["text"] = json!(task);
        for data in [
            // Same row count, longer identifiers put this above the token budget.
            json!(vec![
                json!({"doi":format!("10.0000/{}", "x".repeat(50)),"group":1,"score":2});
                14
            ]),
            json!(vec![row.clone(); 64]),
            json!([{"doi":"https://doi.org/10.1111/XYZ"}]),
            json!([{"doi":"10.1000/x","a":1,"b":2,"c":3,"d":4,"e":5,"f":6}]),
            json!([{"doi":"10.1000/x","title":"z".repeat(80)}]),
        ] {
            request["data"] = data;
            assert_eq!(route(&request).unwrap()["direct"], false);
        }
        request["data"] = json!([row]);
        for text in [
            "用 DataQuery 按 DOI 去重 sample.json",
            "按 DOI 去重 sample.json 并导出结果",
            "统计 sample.json 的均值",
            "sample.json 按 group 分组统计",
            "列出 sample.json 的表头",
            "统计 sample.json 和 more.csv 的总行数",
            "仅本地筛选 sample.json",
            "筛选 ../sample.json",
            "对 table:abc 筛选 sample.json",
        ] {
            request["text"] = json!(text);
            let result = route(&request).unwrap();
            assert_eq!(result["direct"], false, "{text}");
            assert!(names(&result["active"]).contains("DataQuery"), "{text}");
        }
        request["text"] = json!(task);
        request["previous"] = json!(["DataQuery"]);
        assert!(route(&request).unwrap()["systemHint"].is_null());
        assert!(route(&request).unwrap()["hint"]
            .as_str()
            .unwrap()
            .contains("missingKey"));
        request["previousSystemHint"] = json!(true);
        assert!(!route(&request).unwrap()["systemHint"].is_null());
    }

    #[test]
    fn routed_replay_offers_both_choices_and_follows_chat_guidance() {
        let mut request = json!({"model":"test","text":"按 DOI 去重 sample.json","optimized":true});
        let plan = route(&request).unwrap();
        let tools = plan["tools"].as_array().unwrap();
        assert!(tools.iter().any(|s| s["name"] == "read_files"));
        assert!(tools.iter().any(|s| s["name"] == "DataQuery"));
        assert!(!tools.iter().any(|s| s["name"] == "DataPublish"));
        assert!(plan["hint"].is_null());
        assert!(plan["systemHint"].as_str().unwrap().contains("deduplicate"));
        request["previous"] = json!(tools.iter().map(|t| &t["name"]).collect::<Vec<_>>());
        request["previousSystemHint"] = json!(true);
        request["text"] = json!("按 group 分组统计 sample.json 中 score 最大值");
        let next = route(&request).unwrap();
        assert_eq!(plan["systemHint"], next["systemHint"]);
        assert!(next["hint"].is_null());
        assert!(next["tools"] == plan["tools"]);
        request["text"] = json!("Compute the average score grouped by group in sample.json");
        let expanded = route(&request).unwrap();
        let more = expanded["tools"].as_array().unwrap();
        assert!(more.len() > tools.len() && more.starts_with(tools));
        request["optimized"] = json!(false);
        request["previous"] = json!([]);
        let baseline = route(&request).unwrap();
        assert!(baseline["hint"].is_null());
        assert!(baseline["systemHint"].is_null());
        assert!(!names(&baseline["active"]).contains("DataQuery"));
    }

    #[test]
    fn count_only_doi_preview_preserves_totals_and_issues() {
        let data = json!([{"doi":"10.1000/a"},{"doi":"10.1000/b"},{"doi":""},
            {"doi":"10.1000/B"},{"doi":"invalid"}]);
        let out = query(&json!({"tool":"DataQuery","data":data,"input":{
            "source":"sample.json","limit":1,"steps":[{"op":"deduplicate","field":"doi","normalize":"doi"}]}})).unwrap();
        assert_eq!(out["items"].as_array().unwrap().len(), 1);
        assert_eq!(out["rowCount"], 2);
        assert_eq!(
            out["issueCounts"],
            json!({"missingKey":1,"duplicate":1,"invalidDoi":1})
        );
    }

    #[test]
    fn replay_confines_reads_and_rejects_write_tools() {
        for (tool, input) in [
            ("DataPublish", json!({"path": "sample.json"})),
            ("DataQuery", json!({"source": "../sample.json"})),
            (
                "read_files",
                json!({"requests":[{"path":"../sample.json"}]}),
            ),
        ] {
            assert!(query(&json!({"tool":tool,"input":input,"data":[]})).is_err());
        }
        let data = json!([{"group":1,"score":3},{"group":1,"score":1}]);
        let out = query(&json!({"tool":"DataQuery","data":data,"input":{
            "source":"sample.json","steps":[{"op":"aggregate","field":"score","group_by":["group"]}]}})).unwrap();
        assert_eq!(out["items"][0]["data"]["mean"], 2.0);
    }
}
fn main() {
    if runtime::data_script::worker_requested() {
        return;
    }
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let result = serde_json::from_str::<Value>(&line)
            .map_err(|_| "bad json".to_owned())
            .and_then(|v| dispatch(&v));
        println!("{}", result.unwrap_or_else(|e| json!({"error":e})));
    }
}
