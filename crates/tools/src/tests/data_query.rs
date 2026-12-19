use super::*;
use crate::execute_tool_with_context;

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("somniq-tables-{:016x}", rand::random::<u64>()));
        fs::create_dir(&path).unwrap();
        Self(runtime::canonicalize(path).unwrap())
    }
    fn context(&self, session: &str) -> ToolRunContext {
        let root = &self.0;
        let ctx = runtime::ProjectExecutionContext::new(root)
            .with_env(runtime::ARIS_WORKSPACE_ROOT_ENV, root)
            .with_env(
                runtime::ARIS_SESSIONS_DIR_ENV,
                root.join(".somniq/sessions"),
            )
            .with_env(runtime::ARIS_RUNTIME_ROOT_ENV, root.join(".somniq/runtime"))
            .with_env("ARIS_DESKTOP_PROJECT_ID", "test");
        ToolRunContext {
            project_execution_context: Some(ctx),
            session_id: Some(session.into()),
            ..ToolRunContext::default()
        }
    }
    fn query(&self, input: Value) -> Value {
        let response = execute_tool_with_context("DataQuery", &input, self.context("s")).unwrap();
        serde_json::from_str(&response).unwrap()
    }
    fn write(&self, name: &str, data: &str) {
        fs::write(self.0.join(name), data).unwrap();
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn data_query_profiles_only_small_flat_workspace_tables() {
    let ws = Workspace::new();
    let probe = |name: &str| crate::small_table_profile(&ws.0, name);
    ws.write("papers.csv", "DOI,title\n10.1000/a,\"a,b\"\n,b");
    let shape = probe("papers.csv").unwrap();
    assert_eq!((shape.rows, shape.columns), (2, 2));
    assert!(shape.plain_dois);
    let escaped = serde_json::to_string("DOI,title\n10.1000/a,\"a,b\"\n,b").unwrap();
    assert_eq!(shape.tokens, runtime::estimate_text_tokens(&escaped));
    ws.write("papers.csv", "doi\nhttps://doi.org/10.1000/A");
    assert!(!probe("papers.csv").unwrap().plain_dois);
    ws.write("records.json", r#"[{"group":1,"score":2}]"#);
    assert_eq!(probe("records.json").unwrap().columns, 2);
    for text in [
        "invalid",
        "[]",
        r#"{"nested":[{"score":2}]}"#,
        r#"[{"x":[2]}]"#,
        r#"[{"x":2},{"y":3}]"#,
        r#"[{"status":"failed"}]"#,
    ] {
        ws.write("records.json", text);
        assert!(probe("records.json").is_none(), "{text}");
    }
    ws.write("big.csv", &format!("x\n{}", "1\n".repeat(1500)));
    ws.write(".hidden.csv", "x\n2\n");
    for name in [
        "missing.csv",
        "big.csv",
        ".hidden.csv",
        "a/../papers.csv",
        "../outside.csv",
        "table:abc",
    ] {
        assert!(probe(name).is_none(), "{name}");
    }
    let outside = Workspace::new();
    outside.write("outside.csv", "x\n2\n");
    assert!(probe(outside.0.join("outside.csv").to_str().unwrap()).is_none());
}

#[test]
fn data_query_csv_doi_replay_and_pages() {
    let ws = Workspace::new();
    ws.write("papers.csv", "\u{feff}doi,title,year\r\n10.1111/A,\"a,b\",2023\r\nhttps://doi.org/10.1111/a,copy,2024\r\n,n/a,2024\r\n,other,2024\r\n10.1111/B,\"line\nbreak\",2025\r\nbad,invalid,2024\r\n10.1111/c,old,2022");
    let q = json!({"source":"papers.csv","steps":[
        {"op":"filter","field":"year","gte":2023},
        {"op":"deduplicate","field":"doi","normalize":"doi"},
        {"op":"select","fields":["title","doi"]}
    ],"limit":1});
    let page = ws.query(q.clone());
    assert_eq!(page, ws.query(q));
    assert_eq!(page["rowCount"], 2);
    assert_eq!(page["filtered"], 1);
    assert_eq!(
        page["issueCounts"],
        json!({"duplicate":1,"missingKey":2,"invalidDoi":1})
    );
    assert_eq!(
        page["items"][0]["data"],
        json!({"title":"a,b","doi":"10.1111/A"})
    );
    let id = &page["id"];
    let next = ws.query(json!({"source":id,"offset":page["nextOffset"]}));
    assert_eq!(next["items"][0]["data"]["title"], "line\nbreak");
    assert_eq!(next["items"][0]["sourceRows"], json!([5]));
    let issues = ws.query(json!({"source":id,"view":"issues"}));
    assert_eq!(issues["items"][0]["keptRow"], 1);
    assert_eq!(issues["items"][0]["sourceRows"], json!([2]));
    let recipe = ws.query(json!({"source":id,"view":"recipe"}));
    assert_eq!(
        recipe["items"][0],
        json!({"op":"filter","field":"year","gte":2023.0})
    );
    let mut other = ws.context("s");
    other.project_execution_context = other
        .project_execution_context
        .take()
        .map(|ctx| ctx.with_env("ARIS_DESKTOP_PROJECT_ID", "other"));
    assert!(execute_tool_with_context("DataQuery", &json!({"source":id}), other).is_err());
    assert!(
        execute_tool_with_context("DataQuery", &json!({"source":id}), ws.context("other")).is_err()
    );
    ws.write("papers.csv", "doi,title,year\nx,y,2024");
    assert!(
        execute_tool_with_context("DataQuery", &json!({"source":id}), ws.context("s"))
            .unwrap_err()
            .contains("source changed")
    );
    assert!(execute_tool_with_context(
        "DataPublish",
        &json!({"source":id,"path":"old.json"}),
        ws.context("s")
    )
    .is_err());
    assert!(!ws.0.join("old.json").exists());
}

#[test]
fn data_query_experiments_exclude_failures_even_after_select() {
    let ws = Workspace::new();
    let data = json!({"runs":[
        {"dataset":"A","rmse":2},{"dataset":"A","rmse":4},{"dataset":"A","rmse":0,"status":"failed"},
        {"dataset":"A","rmse":null},{"dataset":"B","rmse":"NaN"},{"dataset":"B","ok":false,"rmse":1},
        {"rmse":9},{"dataset":"C","rmse":"1.5"}]});
    ws.write("data.json", &data.to_string());
    let raw=ws.query(json!({"source":"data.json","pointer":"/runs","steps":[{"op":"select","fields":["dataset","rmse"]}]}));
    let groups=ws.query(json!({"source":raw["id"],"steps":[{"op":"aggregate","field":"rmse","group_by":["dataset"]}]}));
    assert_eq!(
        groups["issueCounts"],
        json!({"failedRun":2,"invalidMetric":2,"missingGroup":1})
    );
    let a = &groups["items"][0]["data"];
    assert_eq!(a["count"], 2);
    assert_eq!(a["mean"], 3.0);
    assert_eq!(a["excluded"], 2);
    assert!((a["sampleStdDev"].as_f64().unwrap() - 2f64.sqrt()).abs() < 1e-12);
    assert_eq!(groups["items"][1]["data"]["count"], 0);
    assert!(groups["items"][1]["data"]["mean"].is_null());
    assert_eq!(groups["items"][2]["data"]["mean"], 1.5);
    assert!(groups["items"][2]["data"]["sampleStdDev"].is_null());
    let trace = ws.query(json!({"source":groups["id"],"view":"trace","row":0}));
    assert_eq!(trace["items"], json!([1, 2]));
    let first =
        ws.query(json!({"source":raw["id"],"steps":[{"op":"filter","field":"dataset","eq":"C"}]}));
    assert_eq!(first["items"][0]["sourceRows"], json!([8]));
}

#[test]
fn data_query_publishes_a_new_reviewable_file_only() {
    let ws = Workspace::new();
    ws.write("in.json", r#"[{"value":52}]"#);
    let page = ws.query(json!({"source":"in.json"}));
    let input = json!({"source":page["id"],"path":"results/evidence.json"});
    let publish = |q: &Value| execute_tool_with_context("DataPublish", q, ws.context("s"));
    assert!(publish(&json!({"source":page["id"],"path":"../escape.json"})).is_err());
    assert!(publish(&json!({"source":page["id"],"path":".somniq/private.json"})).is_err());
    assert!(publish(&json!({"source":page["id"],"path":"in.json:other.json"})).is_err());
    let result: Value = serde_json::from_str(&publish(&input).unwrap()).unwrap();
    assert!(result["changeId"].is_string());
    assert!(publish(&input).is_err());
    let review: Value =
        serde_json::from_str(&fs::read_to_string(ws.0.join("results/evidence.json")).unwrap())
            .unwrap();
    assert_eq!(review["revision"], page["revision"]);
    assert_eq!(review["rows"][0]["data"]["value"], 52);
    runtime::session_tables::clear_session_tables(&ws.0.join(".somniq/sessions"), "s").unwrap();
    assert!(ws.0.join("results/evidence.json").exists());
}

#[test]
fn data_query_checks_bounds_and_does_not_execute_user_code() {
    let ws = Workspace::new();
    ws.write("raw.csv", "x,x\n1,2");
    ws.write("raw.json", r#"[{"x":1}]"#);
    let bad = |q: &Value| {
        assert!(
            execute_tool_with_context("DataQuery", q, ws.context("s")).is_err(),
            "{q}"
        )
    };
    bad(&json!({"source":"raw.csv"}));
    bad(&json!({"source":"../unsafe.json"}));
    bad(&json!({"source":"table:../../bad"}));
    bad(&json!({"source":"raw.json","steps":[{"op":"eval","code":"1+1"}]}));
    bad(&json!({"source":"raw.json","steps":[{"op":"filter","field":"typo","eq":1}]}));
    bad(&json!({"source":"raw.json","limit":101}));
    bad(&json!({"source":"raw.json","offset":2}));
    bad(&json!({"source":"raw.json","view":"trace","row":7}));
    let mut tiny = ws.context("s");
    tiny.max_output_tokens = Some(10);
    assert!(execute_tool_with_context("DataQuery", &json!({"source":"raw.json"}), tiny).is_err());
    assert!(crate::execute_tool("DataQuery", &json!({"source":"raw.json"})).is_err());
    let cancelled = crate::execute_tool_with_cancel_and_progress_with_context(
        "DataQuery",
        &json!({"source":"raw.json"}),
        &|| true,
        |_| {},
        ws.context("s"),
    );
    assert_eq!(cancelled.unwrap_err(), "interrupted by user");
    let calls = std::sync::atomic::AtomicUsize::new(0);
    ws.write("long.csv", &format!("n\n{}", "42\n".repeat(4096)));
    let cancelled = crate::execute_tool_with_cancel_and_progress_with_context(
        "DataQuery",
        &json!({"source":"long.csv","steps":[{"op":"aggregate","field":"n"}]}),
        &|| calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 8,
        |_| {},
        ws.context("s"),
    );
    assert_eq!(cancelled.unwrap_err(), "interrupted by user");
    assert_eq!(
        fs::read_dir(ws.0.join(".somniq/sessions")).unwrap().count(),
        0
    );
}

#[test]
fn data_query_oversize_rows_can_be_projected_without_reimport() {
    let ws = Workspace::new();
    fs::create_dir_all(ws.0.join(".somniq/uploads")).unwrap();
    let path = ".somniq/uploads/wide.json";
    ws.write(
        path,
        &json!([{"abstract":"研究".repeat(5000),"key":123},{"key":124}]).to_string(),
    );
    let page = ws.query(json!({"source":path}));
    assert!(page["items"][0]["omitted"].is_string());
    assert_eq!(page["nextOffset"], 1);
    assert!(runtime::estimate_text_tokens(&page.to_string()) <= 2000);
    let columns = ws.query(json!({"source":page["id"],"view":"columns"}));
    assert_eq!(columns["items"], json!(["abstract", "key"]));
    let narrow = ws.query(json!({"source":page["id"],"steps":[{"op":"select","fields":["key"]}]}));
    assert_eq!(narrow["items"][0]["data"], json!({"key":123}));
    assert_eq!(narrow["items"][1]["data"], json!({"key":124}));
}

#[test]
fn data_query_checks_json_tool_output_hash_and_location() {
    let ws = Workspace::new();
    let dir = runtime::somniq_project_tmp_dir(&ws.0).join("tool-output");
    fs::create_dir_all(&dir).unwrap();
    let data = r#"{"rows":[{"paper":1}]}"#;
    let name = format!(
        "{}-search-1.txt",
        &runtime::content_revision(data.as_bytes())[7..23]
    );
    let file = dir.join(&name);
    fs::write(&file, data).unwrap();
    let q = json!({"source":file,"pointer":"/rows"});
    assert_eq!(ws.query(q.clone())["items"][0]["data"]["paper"], 1);
    fs::write(&file, r#"{"rows":[]}"#).unwrap();
    assert!(execute_tool_with_context("DataQuery", &q, ws.context("s"))
        .unwrap_err()
        .contains("hash mismatch"));
    ws.write(&name, data);
    assert!(execute_tool_with_context(
        "DataQuery",
        &json!({"source":name,"pointer":"/rows"}),
        ws.context("s")
    )
    .is_err());
}

#[test]
fn data_query_offline_replay_includes_tool_schema_and_trace() {
    let ws = Workspace::new();
    let mut papers = "doi,year,title,abstract\n".to_owned();
    for i in 0..100 {
        let doi = if i < 90 {
            format!("10.1234/{}", i % 80)
        } else {
            String::new()
        };
        papers.push_str(&format!(
            "{doi},2024,Study {i},{}\n",
            "Methods and results for an experiment. ".repeat(4)
        ));
    }
    ws.write("papers.csv", &papers);
    let runs = (0..50)
        .map(|i| json!({"data":i%5,"seed":i,"loss":i,"status":if i>=45 {"failed"} else {"ok"}}))
        .collect::<Vec<_>>();
    ws.write("runs.json", &serde_json::to_string_pretty(&runs).unwrap());
    let schema_cost = |spec: ToolSpec| {
        let schema = json!({
            "name": spec.name, "description": spec.description, "parameters": spec.input_schema
        });
        runtime::estimate_text_tokens(&schema.to_string())
    };
    let baseline_schema = schema_cost(
        crate::mvp_tool_specs()
            .into_iter()
            .find(|s| s.name == "read_files")
            .unwrap(),
    );
    let mut costs = specs().into_iter().map(schema_cost);
    let query = costs.next().unwrap();
    let publish = costs.next().unwrap();
    for (source, steps, expected) in [
        (
            "papers.csv",
            json!([{"op":"deduplicate","field":"doi","normalize":"doi"},{"op":"select","fields":["doi","title"]}]),
            80,
        ),
        (
            "runs.json",
            json!([{"op":"aggregate","field":"loss","group_by":["data"]}]),
            5,
        ),
    ] {
        let read = json!({"requests":[{"path":source}]});
        let baseline = execute_tool_with_context("read_files", &read, ws.context("s")).unwrap();
        let request = json!({"source":source,"steps":steps});
        let out = ws.query(request.clone());
        assert_eq!(out["rowCount"], expected);
        // Check the entire on-disk result independently of the first-page measurement.
        let ctx = ws.context("s").project_execution_context.unwrap();
        let result = runtime::with_project_execution_context(&ctx, || {
            Table::load(
                &SessionTables::open("s").unwrap(),
                out["id"].as_str().unwrap(),
            )
            .unwrap()
        });
        assert_eq!(result.rows.len(), expected);
        if expected == 80 {
            assert_eq!(out["issueCounts"], json!({"duplicate":10,"missingKey":10}));
            for (i, record) in result.rows.iter().enumerate() {
                assert_eq!(record.data["doi"], format!("10.1234/{i}"));
                assert_eq!(record.data["title"], format!("Study {i}"));
                assert_eq!(record.source_rows, [i + 1]);
            }
        } else {
            assert_eq!(out["issueCounts"], json!({"failedRun":5}));
            for (group, row) in result.rows.iter().enumerate() {
                assert_eq!(row.data["data"], group);
                assert_eq!(row.data["mean"], 20.0 + group as f64);
                assert_eq!(row.data["count"], 9);
                assert_eq!(row.data["excluded"], 1);
                assert_eq!(
                    row.source_rows,
                    (group + 1..=45).step_by(5).collect::<Vec<_>>()
                );
            }
            let trace = ws.query(json!({"source":out["id"],"view":"trace","row":0}));
            assert_eq!(trace["nextOffset"], 5);
            let rest = ws.query(
                json!({"source":out["id"],"view":"trace","row":0,"offset":trace["nextOffset"]}),
            );
            assert_eq!(rest["items"], json!([26, 31, 36, 41]));
            assert!(rest["nextOffset"].is_null());
        }
        let before = runtime::estimate_text_tokens(&baseline);
        let page = runtime::estimate_text_tokens(&out.to_string());
        let old = before + baseline_schema + runtime::estimate_text_tokens(&read.to_string());
        let new = page + query + runtime::estimate_text_tokens(&request.to_string());
        println!("Replay {source}: read_files output {before}, page {page}, schema+request+output {old} vs {new}, including optional DataPublish {}", new + publish);
        assert!(new + publish < before);
    }
}
