//! Closed, bounded read-only child protocol. The worker never supplies a
//! native tool name, a project binding or an authorization decision.
use super::*;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Child {
    Read,
    ReadMany,
    Grep,
    Glob,
    Batch,
    Query,
}

impl Child {
    pub const ALL: [Self; 6] = [
        Self::Read,
        Self::ReadMany,
        Self::Grep,
        Self::Glob,
        Self::Batch,
        Self::Query,
    ];
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read_file",
            Self::ReadMany => "read_files",
            Self::Grep => "grep_search",
            Self::Glob => "glob_search",
            Self::Batch => "WorkspaceBatch",
            Self::Query => "DataQuery",
        }
    }
    // A disabled file capability cannot be recovered by nesting it in a batch.
    pub(crate) fn permitted_children(self, input: &str, allowed: impl Fn(&str) -> bool) -> bool {
        match self {
            Self::ReadMany => allowed("read_file"),
            Self::Batch => serde_json::from_str::<Value>(input).is_ok_and(|v| {
                v["operations"].as_array().is_some_and(|ops| {
                    ops.iter().all(|op| match op["kind"].as_str() {
                        Some("read") => allowed("read_file"),
                        Some("grep") => allowed("grep_search"),
                        Some("glob") => allowed("glob_search"),
                        Some("search_context") => allowed("grep_search") && allowed("read_file"),
                        _ => false,
                    })
                })
            }),
            _ => true,
        }
    }
    pub(crate) fn id(self, parent: &str, index: usize) -> String {
        let name = if self == Self::Query {
            "query"
        } else {
            self.name()
        };
        format!("{parent}:{name}:{index}")
    }
}

fn relative(s: &str) -> bool {
    s == "."
        || (s.len() <= 512
            && !s.contains([':', '\\'])
            && !s.chars().any(char::is_control)
            && s.split('/').all(|p| {
                !p.is_empty() && !p.starts_with('.') && !p.ends_with([' ', '.']) && p.trim() == p
            }))
}
pub(super) fn valid_path(s: &str) -> bool {
    relative(s) && !s.contains(['*', '?', '[', ']'])
}

pub(crate) struct Scope {
    root: PathBuf,
    paths: Vec<String>,
}
impl Scope {
    pub(super) fn new(root: &Path, paths: Vec<String>) -> Result<Self, String> {
        let root = crate::canonicalize(root).map_err(|_| "missing project root")?;
        Ok(Self { root, paths })
    }
    fn covers(&self, path: &str) -> bool {
        valid_path(path)
            && self
                .paths
                .iter()
                .any(|s| s == "." || Path::new(path).starts_with(s))
    }
    fn path(&self, file: &Path) -> Result<String, String> {
        let path = file
            .strip_prefix(&self.root)
            .map_err(|_| "outside project")?;
        let path = if path.as_os_str().is_empty() {
            ".".into()
        } else {
            path.to_str().ok_or("non-UTF8 path")?.replace('\\', "/")
        };
        if !self.covers(&path) {
            return Err("outside declared paths".into());
        }
        Ok(path)
    }
    pub(crate) fn permits(&self, file: &Path) -> bool {
        self.path(file).is_ok_and(|path| text_path(&path))
            && !file.starts_with(crate::project_sessions_dir_from_env())
    }
    pub(super) fn validate(&self, tool: Child, args: &Value) -> Result<(), String> {
        let check = |op: &Value, kind: &str| -> Result<(), String> {
            let path = match op.get("path") {
                Some(Value::String(p)) => p.as_str(),
                None if kind != "read" => ".",
                _ => return Err("invalid path".into()),
            };
            if !self.covers(path) {
                return Err("outside declared paths".into());
            }
            if kind == "glob" && !op["pattern"].as_str().is_some_and(relative) {
                return Err("invalid relative glob".into());
            }
            if kind == "read" && !text_path(path) {
                return Err("only project text files are supported".into());
            }
            if kind == "grep"
                && op.get("output_mode").is_some_and(|v| {
                    !matches!(v.as_str(), Some("content" | "count" | "files_with_matches"))
                })
            {
                return Err("invalid grep mode".into());
            }
            for (name, max) in [
                ("offset", 10_000_000),
                ("limit", 100_000),
                ("head_limit", 1000),
                ("context", 8),
                ("-A", 8),
                ("-B", 8),
                ("-C", 8),
            ] {
                if let Some(value) = op.get(name) {
                    if !value.as_u64().is_some_and(|v| {
                        v <= max && (v > 0 || !matches!(name, "limit" | "head_limit"))
                    }) {
                        return Err(format!("invalid {name}"));
                    }
                }
            }
            Ok(())
        };
        match tool {
            Child::Read => check(args, "read"),
            Child::Grep => check(args, "grep"),
            Child::Glob => check(args, "glob"),
            Child::ReadMany | Child::Batch => {
                let many = tool == Child::ReadMany;
                let items = args[if many { "requests" } else { "operations" }]
                    .as_array()
                    .filter(|a| (1..=16).contains(&a.len()))
                    .ok_or("expected 1..16 items")?;
                for op in items {
                    let kind = if many {
                        "read"
                    } else {
                        op["kind"].as_str().ok_or("missing operation")?
                    };
                    if !matches!(kind, "read" | "grep" | "glob" | "search_context") {
                        return Err("unsupported batch operation".into());
                    }
                    check(op, kind)?;
                }
                Ok(())
            }
            Child::Query => unreachable!(),
        }
    }
}

fn text_path(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    !matches!(
        ext.as_str(),
        "pdf" | "pptx" | "docx" | "xlsx" | "pem" | "key" | "p12" | "pfx"
    ) && crate::file_ops::image_media_type(path).is_none()
}

// Keep the restriction at the native path boundary too: a search can discover
// symlinks and candidates not present in the original argument list.
thread_local! { static ACTIVE: std::cell::RefCell<Option<std::sync::Arc<Scope>>> = const {std::cell::RefCell::new(None)}; }
pub(super) fn scoped<T>(scope: Option<std::sync::Arc<Scope>>, run: impl FnOnce() -> T) -> T {
    struct Reset(Option<std::sync::Arc<Scope>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE.set(self.0.take());
        }
    }
    let _guard = Reset(ACTIVE.replace(scope));
    run()
}
#[must_use]
pub fn workspace_active() -> bool {
    ACTIVE.with_borrow(Option::is_some)
}
pub(crate) fn check_path(path: &Path) -> io::Result<()> {
    if ACTIVE.with_borrow(|scope| scope.as_ref().is_none_or(|s| s.permits(path))) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "outside script scope",
        ))
    }
}

impl Report {
    pub(super) fn workspace_result(
        &mut self,
        tool: Child,
        raw: &str,
        scope: &Scope,
    ) -> Result<Value, String> {
        if raw.len() > MAX_FRAME - 1024 {
            return Err("child result too large; narrow the window".into());
        }
        let mut data: Value = serde_json::from_str(raw).map_err(|_| "expected intact tool JSON")?;
        let mut cut = false;
        let mut partial = false;
        let mut failed = false;
        let mut read = |file: &mut Value| -> Result<(), String> {
            let path = scope.path(Path::new(
                file["filePath"].as_str().ok_or("missing file path")?,
            ))?;
            let revision = file["revision"].as_str().ok_or("missing revision")?;
            if self
                .revisions
                .entry(path.clone())
                .or_insert_with(|| revision.into())
                != revision
            {
                return Err("source changed during script".into());
            }
            file["filePath"] = json!(path);
            Ok(())
        };
        let mut project = |kind: &str, v: &mut Value| -> Result<(), String> {
            cut |= v["truncated"] == true || !v["appliedLimit"].is_null();
            partial |= v["note"].is_string() || v["skipped"].as_u64().unwrap_or(0) > 0;
            match kind {
                "read" => {
                    if v["type"] != "text" {
                        return Err("expected text".into());
                    }
                    let f = &mut v["file"];
                    read(f)?;
                    cut |= f["truncated"] != false;
                    let end = f["startLine"].as_u64().unwrap_or(1).saturating_sub(1)
                        + f["numLines"].as_u64().unwrap_or(0);
                    if f["truncated"] == false && Some(end) < f["totalLines"].as_u64() {
                        cut = true;
                        f["nextOffset"] = json!(end);
                    }
                }
                "search_context" => {
                    for file in v["files"].as_array_mut().ok_or("invalid search")? {
                        read(file)?;
                    }
                }
                "grep" | "glob" => {
                    for path in v["filenames"].as_array_mut().ok_or("invalid paths")? {
                        *path = json!(scope.path(Path::new(path.as_str().ok_or("invalid path")?))?);
                    }
                    for field in ["matches", "counts"] {
                        if let Some(entries) = v.get_mut(field).and_then(Value::as_array_mut) {
                            for entry in entries {
                                entry["path"] = json!(scope.path(Path::new(
                                    entry["path"].as_str().ok_or("invalid path")?
                                ))?);
                            }
                        }
                    }
                    if let Some(limit) = v["appliedLimit"].as_u64() {
                        v["nextOffset"] = json!(v["appliedOffset"].as_u64().unwrap_or(0) + limit);
                    }
                }
                _ => return Err("unexpected child result".into()),
            }
            Ok(())
        };
        match tool {
            Child::Read => project("read", &mut data)?,
            Child::Glob => project("glob", &mut data)?,
            Child::Grep => project("grep", &mut data)?,
            Child::Batch | Child::ReadMany => {
                for item in data["results"].as_array_mut().ok_or("invalid batch")? {
                    if item["ok"] != true {
                        failed = true;
                        item["error"] = json!("item failed");
                        continue;
                    }
                    let kind = item["kind"].as_str().unwrap_or("read").to_owned();
                    project(&kind, &mut item["result"])?;
                }
            }
            Child::Query => unreachable!(),
        }
        let status = if partial || failed {
            "unverified"
        } else if cut {
            "truncated"
        } else {
            "complete"
        };
        let size = data.to_string().len();
        self.bytes += size;
        if size > MAX_FRAME - 512 || self.bytes > MAX_TRANSFER {
            return Err("script transfer limit reached".into());
        }
        if failed {
            self.errors.push(
                json!({"call":self.calls.len()+1,"tool":tool.name(),"error":"batch item failed"}),
            );
        }
        self.calls.push(json!({"tool":tool.name(),"status":status}));
        Ok(json!({"status":status,"isError":failed,"data":data,"truncation":{"truncated":cut}}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_script_scope_is_checked_at_the_native_boundary_and_restored() {
        let root = crate::canonicalize(std::env::temp_dir()).unwrap();
        let scope = std::sync::Arc::new(Scope::new(&root, vec!["docs".into()]).unwrap());
        assert!(!workspace_active());
        scoped(Some(scope), || {
            assert!(check_path(&root.join("docs/chapter.md")).is_ok());
            for p in [
                "docs-other/a.md",
                "private.txt",
                "docs/.env",
                "docs/private.key",
            ] {
                assert!(check_path(&root.join(p)).is_err(), "{p}");
            }
            assert!(check_path(root.parent().unwrap()).is_err());
        });
        assert!(!workspace_active());
        assert!(check_path(&root.join("private.txt")).is_ok());
    }

    #[test]
    fn data_script_cannot_combine_stale_text_and_search_results() {
        let root = crate::canonicalize(std::env::temp_dir()).unwrap();
        let scope = Scope::new(&root, vec!["docs".into()]).unwrap();
        let path = root.join("docs/file.md");
        let mut report = Report::default();
        let text = json!({"type":"text","file":{"filePath":path,"content":"one","revision":"first","truncated":false,"numLines":1,"startLine":1,"totalLines":1}});
        let batch = json!({"results":[{"kind":"search_context","ok":true,"result":{"files":[{"filePath":path,"revision":"other"}]}}]});
        let r = report
            .workspace_result(Child::Read, &text.to_string(), &scope)
            .unwrap();
        assert_eq!(r["data"]["file"]["filePath"], "docs/file.md");
        assert!(report
            .workspace_result(Child::Batch, &batch.to_string(), &scope)
            .unwrap_err()
            .contains("changed"));
    }
}
