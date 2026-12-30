//! One redacted incident shape for the tool and routed conversation tests.
use serde_json::{json, Value};

pub(super) const WINDOWS: [(usize, usize, usize); 8] = [
    (0, 89, 2),
    (0, 21, 4),
    (1, 48, 16),
    (2, 1, 8),
    (3, 128, 14),
    (4, 99, 6),
    (0, 10, 6),
    (5, 98, 4),
];

pub(super) fn seed_documents(root: &std::path::Path) -> [&'static str; 6] {
    let names = ["a.md", "b.md", "c.md", "d.html", "e.html", "f.md"];
    for (i, name) in names.iter().enumerate() {
        let mut lines = (1..=160)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>();
        for (_, offset, _) in WINDOWS.iter().filter(|(index, _, _)| *index == i) {
            lines[*offset] = format!("编号待填-{offset}");
        }
        std::fs::write(root.join(name), lines.join("\r\n")).unwrap();
    }
    names
}

pub(super) fn find_sites() -> Value {
    json!({"operations":[{"kind":"search_context","patterns":["编号待填","待填-"],"context_lines":1}]})
}

pub(super) fn targets_from_search(result: &Value) -> Vec<Value> {
    result["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            let edits = file["windows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| {
                    let old = w["content"]
                        .as_str()
                        .unwrap()
                        .lines()
                        .find(|l| l.contains("编号待填"))
                        .unwrap();
                    json!({"old_string":old,"new_string":"编号：TEST-42"})
                })
                .collect::<Vec<_>>();
            json!({"path":file["filePath"],"expected_revision":file["revisionRef"],"edits":edits})
        })
        .collect::<Vec<_>>()
}
