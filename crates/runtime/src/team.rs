//! The research team's ledger: `.aris/team/` in the project.
//!
//! A native port of the SuperARIS ledger the `superaris-team` example package
//! kept in Python (`examples/plugins/research-suite/superaris-team/server.py`),
//! with the same files, so a ledger that package wrote stays readable:
//!
//! - `handles/<id>.json`: one registered wait. Main registers it before work is
//!   dispatched, names the result files it expects and the next step it is
//!   already authorized to take.
//! - `reports/<id>/NNNN.json`: what a worker (or the host, for a background
//!   task) reported on it: `completed`, `failed`, `blocked` or `reply`.
//! - `memory.jsonl`: memory events `team_remember` also appended to a notes file.
//! - `.lock`: the cross-process lock both implementations take.
//!
//! The ledger is transport, not judgement. A report or a changed result file
//! is a signal to inspect; acceptance stays with the original skill's gate and
//! the independent Reviewer, and closing a wait only records that main looked.
//! See `docs/development-logic/research-team.md`.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

/// Where the ledger lives inside the project.
pub const TEAM_LEDGER_DIR: &str = ".aris/team";
pub const TEAM_OUTCOMES: [&str; 4] = ["completed", "failed", "blocked", "reply"];
pub const TEAM_MEMORY_KINDS: [&str; 5] = ["correction", "decision", "delivery", "failure", "handoff"];
/// The role name the conversation that leads the team holds.
pub const TEAM_MAIN_ROLE: &str = "main";

const MAX_TEXT: usize = 2000;
const MAX_DELIVERABLES: usize = 20;
const RECENT: usize = 20;
const PROTECTED_TOP_DIRS: [&str; 3] = [".git", ".somniq", ".aris"];
const LOCK_STALE: Duration = Duration::from_secs(30);
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// A wait id: letters, digits, `_` and `-`, starting with a letter or digit.
#[must_use]
pub fn valid_wait_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
}

/// A role name: a short lowercase name such as `engineer` or `writer`.
#[must_use]
pub fn valid_role(role: &str) -> bool {
    let bytes = role.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_' || *byte == b'-')
}

/// A preset research role: which stage of the research lifecycle it owns,
/// what it is responsible for, and the bundled skills it works through.
///
/// Follows SuperARIS: a team starts as two core members, `engineer` and
/// `writer` (Research & Writing — problem framing, methods, derivations,
/// proposed experiments, then the paper, so one resident conversation keeps the
/// argument's context from method to draft). The rest are specialists the user
/// adds only when the work needs one; no role exists per skill.
///
/// The independent Reviewer is deliberately not a role, and no member holds an
/// acceptance gate: `result-to-claim`, `experiment-audit` and fresh review stay
/// with main and the controller-owned review (`LlmReview`, the task's review).
///
/// The desktop's team page (`desktop/src/team/roleLabel.ts`) lists the same
/// ids in the same order with translated names, writing areas and model hints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamRoleProfile {
    pub role: &'static str,
    /// Part of the recommended starting team.
    pub core: bool,
    pub stage: &'static str,
    pub duty: &'static str,
    pub skills: &'static [&'static str],
}

pub const TEAM_ROLE_PROFILES: [TeamRoleProfile; 8] = [
    TeamRoleProfile {
        role: "engineer",
        core: true,
        stage: "experiments",
        duty: "Implement the experiment plan, run and monitor it, and return a compact evidence package: changed artifacts, the exact commands and exit status, a result summary with statistics and pointers to the raw logs. Main decides which claims the evidence supports.",
        skills: &["experiment-bridge", "run-experiment", "monitor-experiment", "training-check", "analyze-results"],
    },
    TeamRoleProfile {
        role: "writer",
        core: true,
        stage: "research-writing",
        duty: "Research & Writing: frame the problem, develop candidate methods and derivations, and propose experiments that tell the hypotheses apart (untested assumptions stay hypotheses). Once main has accepted the evidence, structure the argument and draft the paper from the results, formulas and verified citations.",
        skills: &["research-refine", "formula-derivation", "experiment-plan", "paper-plan", "paper-write", "citation-audit", "paper-compile"],
    },
    TeamRoleProfile {
        role: "literature",
        core: false,
        stage: "literature",
        duty: "Run traceable searches, screen the results with explicit criteria and turn confirmed papers into page-grounded evidence notes and related-work summaries.",
        skills: &["literature-search", "literature-screen", "literature-evidence", "research-lit"],
    },
    TeamRoleProfile {
        role: "ideation",
        core: false,
        stage: "idea",
        duty: "Turn a broad direction into candidate ideas, check their novelty against recent work and pilot the most promising ones.",
        skills: &["idea-discovery", "idea-creator", "novelty-check"],
    },
    TeamRoleProfile {
        role: "theorist",
        core: false,
        stage: "theory",
        duty: "Take on proof-heavy work: write the proofs the method needs, check them and state exactly what is proved and under which conditions.",
        skills: &["formula-derivation", "proof-writer", "proof-checker"],
    },
    TeamRoleProfile {
        role: "analyst",
        core: false,
        stage: "evidence",
        duty: "Analyse finished runs with statistics and comparison tables and plan the ablations still missing. Report what the numbers show; main decides which claims they support.",
        skills: &["analyze-results", "ablation-planner"],
    },
    TeamRoleProfile {
        role: "figure",
        core: false,
        stage: "writing",
        duty: "Produce data plots and comparison tables from the real results and editable architecture or workflow diagrams, in your own artifact directory.",
        skills: &["paper-figure", "figure-spec", "latex-diagrams"],
    },
    TeamRoleProfile {
        role: "presenter",
        core: false,
        stage: "submission",
        duty: "Prepare what the paper needs after drafting: rebuttals, talk slides, posters and resubmissions to a new venue.",
        skills: &["rebuttal", "paper-slides", "paper-poster-html", "resubmit-pipeline"],
    },
];

/// The preset profile for a role id, if it is one of the roster.
#[must_use]
pub fn team_role_profile(role: &str) -> Option<&'static TeamRoleProfile> {
    TEAM_ROLE_PROFILES.iter().find(|profile| profile.role == role)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
}

/// UTC, millisecond precision, fixed width: sorts as text like the Python
/// ledger's local-time stamps sort within one machine.
fn now() -> String {
    let ms = now_ms();
    let base = crate::event_sink::iso8601_from_epoch_secs(ms / 1000);
    format!("{}.{:03}Z", base.trim_end_matches('Z'), ms % 1000)
}

fn text(value: Option<&Value>, name: &str, limit: usize, required: bool) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) if !required => Ok(None),
        Some(Value::String(raw)) if !raw.trim().is_empty() => {
            let value = raw.trim();
            if value.chars().count() > limit {
                return Err(format!("{name} takes at most {limit} characters"));
            }
            Ok(Some(value.to_string()))
        }
        _ => Err(format!("{name} is required")),
    }
}

fn required_text(value: Option<&Value>, name: &str, limit: usize) -> Result<String, String> {
    text(value, name, limit, true).map(Option::unwrap_or_default)
}

fn single_line(value: &str) -> String {
    value
        .split(['\r', '\n'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

fn fingerprint(path: &Path) -> Value {
    let Ok(meta) = fs::metadata(path) else {
        return Value::Null;
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX));
    json!([modified, meta.len()])
}

fn read_json(path: &Path) -> Option<Value> {
    fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    crate::write_file_atomically_while_locked(path, &bytes).map_err(|error| error.to_string())
}

/// `\\?\C:\x` → `C:\x` for display; the canonical form stays for comparisons.
fn display_path(path: &Path) -> String {
    let shown = path.display().to_string();
    match shown.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => rest.to_string(),
        _ => shown,
    }
}

/// The ledger of one project.
#[derive(Debug, Clone)]
pub struct TeamLedger {
    root: PathBuf,
    dir: PathBuf,
}

/// What main registers before dispatching work.
#[derive(Debug, Clone, Default)]
pub struct WaitRegistration {
    pub id: String,
    pub owner_role: String,
    pub worker_role: Option<String>,
    pub record: Option<String>,
    pub deliverables: Vec<String>,
    pub wait_for: String,
    pub next: Option<String>,
    /// Extra fields recorded with the wait (task id, sessions, title).
    pub extra: Map<String, Value>,
}

impl TeamLedger {
    /// The ledger of the project at `project`, which must exist.
    pub fn open(project: impl AsRef<Path>) -> Result<Self, String> {
        let root = fs::canonicalize(project.as_ref())
            .map_err(|error| format!("project {} is not readable: {error}", project.as_ref().display()))?;
        let dir = root.join(".aris").join("team");
        Ok(Self { root, dir })
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn lock_path(&self) -> PathBuf {
        self.dir.join(".lock")
    }

    fn handle_path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_wait_id(id) {
            return Err("id must be a simple name: letters, digits, _ and -, up to 64".into());
        }
        Ok(self.dir.join("handles").join(format!("{id}.json")))
    }

    fn report_dir(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_wait_id(id) {
            return Err("id must be a simple name: letters, digits, _ and -, up to 64".into());
        }
        Ok(self.dir.join("reports").join(id))
    }

    /// Run `operation` holding the process-local stripe and the cross-process
    /// `.lock` file the Python ledger also takes (create-exclusive, stale
    /// after 30 seconds).
    fn locked<T>(&self, operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let lock = self.lock_path();
        crate::with_path_lock(&lock, || {
            fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
            let deadline = Instant::now() + LOCK_TIMEOUT;
            loop {
                match fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
                    Ok(mut file) => {
                        let _ = writeln!(file, "{}", std::process::id());
                        break;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        let stale = fs::metadata(&lock)
                            .and_then(|meta| meta.modified())
                            .ok()
                            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                            .is_some_and(|age| age > LOCK_STALE);
                        if stale {
                            let _ = fs::remove_file(&lock);
                            continue;
                        }
                        if Instant::now() >= deadline {
                            return Err("timed out waiting for .aris/team/.lock".into());
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(error) => return Err(error.to_string()),
                }
            }
            let result = operation();
            let _ = fs::remove_file(&lock);
            result
        })
    }

    /// Resolve a project-relative path. Absolute paths, `..` and anything a
    /// link takes outside the project are refused. Returns the path and its
    /// `/`-separated relative form.
    fn inside(
        &self,
        raw: &str,
        must_exist: bool,
        allow_internal: bool,
    ) -> Result<(PathBuf, String), String> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err("a project-relative path is required".into());
        }
        let candidate = Path::new(raw);
        let mut parts = Vec::new();
        for component in candidate.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_string_lossy().to_string()),
                Component::CurDir => {}
                Component::ParentDir => return Err(format!("{raw} is outside the project")),
                Component::Prefix(_) | Component::RootDir => {
                    return Err(format!("{raw} must be a project-relative path, not an absolute path"))
                }
            }
        }
        if parts.is_empty() {
            return Err(format!("{raw} must be a file path, not a directory"));
        }
        let path = parts.iter().fold(self.root.clone(), |path, part| path.join(part));
        // A link anywhere on the way must not lead out of the project.
        let mut existing = path.as_path();
        while !existing.exists() {
            existing = existing.parent().unwrap_or(&self.root);
        }
        let real = fs::canonicalize(existing).map_err(|error| error.to_string())?;
        if !real.starts_with(&self.root) {
            return Err(format!("{raw} is outside the project"));
        }
        if path.is_dir() {
            return Err(format!("{raw} must be a file path, not a directory"));
        }
        let relative = parts.join("/");
        if !allow_internal {
            let first = parts[0].to_ascii_lowercase();
            let base = parts[parts.len() - 1].to_ascii_lowercase();
            if PROTECTED_TOP_DIRS.contains(&first.as_str()) || base == ".env" || base.starts_with(".env.") {
                return Err(format!("refusing to write notes into protected path {relative}"));
            }
        }
        if must_exist && !path.is_file() {
            return Err(format!("{raw} does not exist; create it first"));
        }
        Ok((path, relative))
    }

    fn rel(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .map(|relative| {
                relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_else(|_| path.display().to_string())
    }

    fn tracked(&self, name: &str) -> Option<PathBuf> {
        self.inside(name, false, true).ok().map(|(path, _)| path)
    }

    fn reports_of(&self, id: &str) -> Vec<PathBuf> {
        let Ok(folder) = self.report_dir(id) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(&folder) else {
            return Vec::new();
        };
        let mut files = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect::<Vec<_>>();
        files.sort();
        files
    }

    fn next_report_number(&self, id: &str) -> u32 {
        self.reports_of(id)
            .iter()
            .filter_map(|path| path.file_stem()?.to_str()?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Every registered wait, by id.
    fn handles(&self) -> Vec<Map<String, Value>> {
        let Ok(entries) = fs::read_dir(self.dir.join("handles")) else {
            return Vec::new();
        };
        let mut paths = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect::<Vec<_>>();
        paths.sort();
        paths
            .iter()
            .filter_map(|path| match read_json(path) {
                Some(Value::Object(handle))
                    if handle.get("id").and_then(Value::as_str).is_some_and(valid_wait_id) =>
                {
                    Some(handle)
                }
                _ => None,
            })
            .collect()
    }

    /// One wait as stored, if it exists.
    #[must_use]
    pub fn wait(&self, id: &str) -> Option<Map<String, Value>> {
        match read_json(&self.handle_path(id).ok()?) {
            Some(Value::Object(handle)) => Some(handle),
            _ => None,
        }
    }

    fn active(handle: &Map<String, Value>) -> bool {
        handle.get("active").and_then(Value::as_bool).unwrap_or(true)
    }

    fn id_of(handle: &Map<String, Value>) -> String {
        handle.get("id").and_then(Value::as_str).unwrap_or_default().to_string()
    }

    /// New reports and changed result files since main last looked.
    fn signal(&self, handle: &Map<String, Value>, files: &[PathBuf]) -> (Vec<String>, Vec<String>) {
        let seen = handle
            .get("reports_seen")
            .and_then(Value::as_array)
            .map(|seen| seen.iter().filter_map(Value::as_str).map(str::to_string).collect::<BTreeSet<_>>())
            .unwrap_or_default();
        let new_reports = files
            .iter()
            .map(|path| self.rel(path))
            .filter(|path| !seen.contains(path))
            .collect();
        let mut changed = Vec::new();
        if let Some(Value::Object(paths)) = handle.get("paths") {
            for (name, mark) in paths {
                if let Some(resolved) = self.tracked(name) {
                    if &fingerprint(&resolved) != mark {
                        changed.push(name.clone());
                    }
                }
            }
        }
        (new_reports, changed)
    }

    fn fingerprints(&self, names: impl IntoIterator<Item = String>) -> Map<String, Value> {
        names
            .into_iter()
            .filter_map(|name| {
                let resolved = self.tracked(&name)?;
                Some((name, fingerprint(&resolved)))
            })
            .collect()
    }

    /// Roles, waits with their state, recent reports and memory events.
    /// `roles` is what the ledger itself recorded (the example package's
    /// `team_set_role`); the bindings in force come from the user's settings.
    pub fn status(&self) -> Result<Value, String> {
        let recorded_roles = match read_json(&self.dir.join("team.json")) {
            Some(Value::Object(team)) => team.get("roles").cloned().unwrap_or_else(|| json!({})),
            _ => json!({}),
        };
        let mut waits = Vec::new();
        let mut reports = Vec::new();
        let mut counts = [0usize; 4];
        for handle in self.handles() {
            let id = Self::id_of(&handle);
            let active = Self::active(&handle);
            let files = self.reports_of(&id);
            let mut last = Value::Null;
            for path in &files {
                if let Some(Value::Object(mut report)) = read_json(path) {
                    report.insert("file".into(), Value::String(self.rel(path)));
                    last = Value::Object(report.clone());
                    reports.push(Value::Object(report));
                }
            }
            let (new_reports, changed) = if active { self.signal(&handle, &files) } else { (Vec::new(), Vec::new()) };
            let last_outcome = last.get("outcome").and_then(Value::as_str);
            let state = if !active {
                counts[3] += 1;
                "closed"
            } else if matches!(last_outcome, Some("blocked" | "failed")) {
                counts[2] += 1;
                "blocked"
            } else if !new_reports.is_empty() || !changed.is_empty() {
                counts[1] += 1;
                "new-evidence"
            } else {
                counts[0] += 1;
                "waiting"
            };
            let pick = |key: &str| handle.get(key).cloned().unwrap_or(Value::Null);
            waits.push(json!({
                "id": id,
                "active": active,
                "title": pick("title"),
                "owner_role": pick("owner_role"),
                "worker_role": pick("worker_role"),
                "wait_for": pick("wait_for"),
                "next": pick("next"),
                "record": pick("record"),
                "deliverables": handle.get("deliverables").cloned().unwrap_or_else(|| json!([])),
                "task_id": pick("task_id"),
                "role_session": pick("role_session"),
                "created": pick("created"),
                "closed": pick("closed"),
                "evidence": pick("evidence"),
                "new_reports": new_reports,
                "changed_files": changed,
                "last_report": last,
                "state": state,
            }));
        }
        reports.sort_by(|a, b| {
            let key = |value: &Value| {
                (
                    value.get("time").and_then(Value::as_str).unwrap_or_default().to_string(),
                    value.get("file").and_then(Value::as_str).unwrap_or_default().to_string(),
                )
            };
            key(a).cmp(&key(b))
        });
        let recent_reports = reports.split_off(reports.len().saturating_sub(RECENT));
        Ok(json!({
            "project": display_path(&self.root),
            "ledger": TEAM_LEDGER_DIR,
            "recorded_roles": recorded_roles,
            "waits": waits,
            "reports": recent_reports,
            "memory": self.recent_memory(),
            "counts": {
                "waiting": counts[0],
                "new_evidence": counts[1],
                "blocked": counts[2],
                "closed": counts[3],
            },
        }))
    }

    fn recent_memory(&self) -> Vec<Value> {
        let Ok(body) = fs::read_to_string(self.dir.join("memory.jsonl")) else {
            return Vec::new();
        };
        let mut items = body
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(Value::is_object)
            .collect::<Vec<_>>();
        items.split_off(items.len().saturating_sub(RECENT))
    }

    /// Result files of active waits that changed while nobody reported them,
    /// once per change: the caller tells the conversation about each.
    pub fn take_file_change_notices(&self) -> Result<Vec<(String, Vec<String>)>, String> {
        self.locked(|| {
            let mut notices = Vec::new();
            for mut handle in self.handles() {
                if !Self::active(&handle) {
                    continue;
                }
                let id = Self::id_of(&handle);
                let (_, changed) = self.signal(&handle, &[]);
                if changed.is_empty() {
                    continue;
                }
                let mark = Value::Object(self.fingerprints(changed.clone()));
                if handle.get("notified_paths") == Some(&mark) {
                    continue;
                }
                handle.insert("notified_paths".into(), mark);
                write_json(&self.handle_path(&id)?, &Value::Object(handle))?;
                notices.push((id, changed));
            }
            Ok(notices)
        })
    }

    /// Register a wait before work is dispatched.
    pub fn watch(&self, registration: &WaitRegistration) -> Result<Value, String> {
        let path = self.handle_path(&registration.id)?;
        for role in std::iter::once(&registration.owner_role).chain(registration.worker_role.iter()) {
            if !valid_role(role) {
                return Err("roles are short lowercase names such as main, engineer or writer".into());
            }
        }
        let record = match registration.record.as_deref().filter(|value| !value.trim().is_empty()) {
            Some(record) => Some(self.inside(record, true, true)?.1),
            None => None,
        };
        if registration.deliverables.is_empty() || registration.deliverables.len() > MAX_DELIVERABLES {
            return Err(format!("deliverables lists 1..{MAX_DELIVERABLES} project-relative result files"));
        }
        let mut paths = Map::new();
        for item in &registration.deliverables {
            let (resolved, relative) = self.inside(item, false, true)?;
            paths.insert(relative, fingerprint(&resolved));
        }
        let wait_for = required_text(Some(&Value::String(registration.wait_for.clone())), "wait_for", 500)?;
        let next = text(
            registration.next.as_ref().map(|next| Value::String(next.clone())).as_ref(),
            "next",
            500,
            false,
        )?;
        let mut value = Map::new();
        value.insert("id".into(), json!(registration.id));
        value.insert("owner_role".into(), json!(registration.owner_role));
        value.insert("worker_role".into(), json!(registration.worker_role));
        value.insert("record".into(), json!(record));
        value.insert("deliverables".into(), json!(paths.keys().collect::<Vec<_>>()));
        value.insert("wait_for".into(), json!(wait_for));
        value.insert("next".into(), json!(next));
        value.insert("paths".into(), Value::Object(paths));
        value.insert("reports_seen".into(), json!([]));
        value.insert("active".into(), json!(true));
        value.insert("created".into(), json!(now()));
        for (key, extra) in &registration.extra {
            value.entry(key.clone()).or_insert_with(|| extra.clone());
        }
        let value = Value::Object(value);
        self.locked(|| {
            if path.exists() {
                return Err("this id is already registered; keep its reports and use a new id for new work".into());
            }
            write_json(&path, &value)
        })?;
        Ok(value)
    }

    /// Undo a registration whose dispatch failed: only a wait nothing has
    /// reported on yet is removed.
    pub fn withdraw(&self, id: &str) -> Result<(), String> {
        let path = self.handle_path(id)?;
        self.locked(|| {
            if !self.reports_of(id).is_empty() {
                return Err("this wait already has reports; acknowledge it instead".into());
            }
            match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.to_string()),
            }
        })
    }

    /// Set fields on an existing wait (the dispatched task, its session).
    pub fn annotate(&self, id: &str, fields: Map<String, Value>) -> Result<(), String> {
        let path = self.handle_path(id)?;
        self.locked(|| {
            let Some(Value::Object(mut handle)) = read_json(&path) else {
                return Err("no registered wait with this id".into());
            };
            handle.extend(fields);
            write_json(&path, &Value::Object(handle))
        })
    }

    /// Report on an active wait. The result says where the report was
    /// written; telling the conversation is the caller's part.
    pub fn report(&self, id: &str, outcome: &str, message: &str, by: Option<&str>) -> Result<Value, String> {
        if !TEAM_OUTCOMES.contains(&outcome) {
            return Err(format!("outcome is one of {}", TEAM_OUTCOMES.join(", ")));
        }
        let message = required_text(Some(&Value::String(message.to_string())), "message", MAX_TEXT)?;
        let by = text(by.map(|by| Value::String(by.to_string())).as_ref(), "by", 64, false)?;
        let path = self.handle_path(id)?;
        self.locked(|| {
            let handle = match read_json(&path) {
                Some(Value::Object(handle)) if Self::active(&handle) => handle,
                _ => return Err("no active registered wait with this id".into()),
            };
            let folder = self.report_dir(id)?;
            fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
            let destination = folder.join(format!("{:04}.json", self.next_report_number(id)));
            let mut value = json!({
                "id": id,
                "outcome": outcome,
                "message": message,
                "by": by.clone().map_or_else(|| handle.get("worker_role").cloned().unwrap_or(Value::Null), Value::String),
                "time": now(),
                "acceptance": "not_evaluated",
            });
            write_json(&destination, &value)?;
            value["report"] = Value::String(self.rel(&destination));
            Ok(value)
        })
    }

    /// Record that the host reported a background task's `status` on this
    /// wait. False when it already did, or the wait is closed or gone.
    pub fn claim_task_status(&self, id: &str, status: &str) -> Result<bool, String> {
        let path = self.handle_path(id)?;
        self.locked(|| {
            let mut handle = match read_json(&path) {
                Some(Value::Object(handle)) if Self::active(&handle) => handle,
                _ => return Ok(false),
            };
            let reported = handle
                .get("task_reported")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_str).any(|item| item == status))
                .unwrap_or(false);
            if reported {
                return Ok(false);
            }
            let mut list = handle
                .get("task_reported")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            list.push(Value::String(status.to_string()));
            handle.insert("task_reported".into(), Value::Array(list));
            write_json(&path, &Value::Object(handle))?;
            Ok(true)
        })
    }

    /// What is new on active waits (or one), then mark it seen.
    pub fn check(&self, only: Option<&str>) -> Result<Value, String> {
        if let Some(id) = only {
            self.handle_path(id)?;
        }
        self.locked(|| {
            let mut found = Vec::new();
            for mut handle in self.handles() {
                let id = Self::id_of(&handle);
                if !Self::active(&handle) || only.is_some_and(|only| only != id) {
                    continue;
                }
                let files = self.reports_of(&id);
                let (new_reports, changed) = self.signal(&handle, &files);
                if new_reports.is_empty() && changed.is_empty() {
                    continue;
                }
                let reports = new_reports
                    .iter()
                    .map(|file| {
                        let mut report = read_json(&self.root.join(file)).unwrap_or_else(|| json!({}));
                        if let Value::Object(map) = &mut report {
                            map.insert("file".into(), Value::String(file.clone()));
                        }
                        report
                    })
                    .collect::<Vec<_>>();
                found.push(json!({
                    "id": id,
                    "new_reports": reports,
                    "changed_files": changed,
                    "wait_for": handle.get("wait_for").cloned().unwrap_or(Value::Null),
                    "record": handle.get("record").cloned().unwrap_or(Value::Null),
                    "task_id": handle.get("task_id").cloned().unwrap_or(Value::Null),
                    "next_authorized": handle.get("next").cloned().unwrap_or(Value::Null),
                    "check": "Read the actual files and replies, apply the original task's acceptance gate, and continue only the next already authorized step. A report or changed file is not acceptance. Acknowledge only when no longer waiting.",
                }));
                let mut seen = handle
                    .get("reports_seen")
                    .and_then(Value::as_array)
                    .map(|seen| seen.iter().filter_map(Value::as_str).map(str::to_string).collect::<BTreeSet<_>>())
                    .unwrap_or_default();
                seen.extend(new_reports);
                handle.insert("reports_seen".into(), json!(seen));
                let names = handle
                    .get("paths")
                    .and_then(Value::as_object)
                    .map(|paths| paths.keys().cloned().collect::<Vec<_>>())
                    .unwrap_or_default();
                handle.insert("paths".into(), Value::Object(self.fingerprints(names)));
                handle.insert("notified_paths".into(), Value::Null);
                handle.insert("checked".into(), json!(now()));
                write_json(&self.handle_path(&id)?, &Value::Object(handle))?;
            }
            let nothing_new = found.is_empty();
            Ok(json!({ "new_evidence": found, "nothing_new": nothing_new }))
        })
    }

    /// Close a wait once main checked its evidence (an existing project file).
    pub fn acknowledge(&self, id: &str, evidence: &str, note: Option<&str>) -> Result<Value, String> {
        let path = self.handle_path(id)?;
        let (_, evidence) = self.inside(evidence, true, true)?;
        let note = text(note.map(|note| Value::String(note.to_string())).as_ref(), "note", 500, false)?;
        self.locked(|| {
            let mut handle = match read_json(&path) {
                Some(Value::Object(handle)) if Self::active(&handle) => handle,
                _ => return Err("no active registered wait with this id".into()),
            };
            let closed = now();
            handle.insert("active".into(), json!(false));
            handle.insert("closed".into(), json!(closed));
            handle.insert("evidence".into(), json!(evidence));
            handle.insert("note".into(), json!(note));
            write_json(&path, &Value::Object(handle))?;
            Ok(json!({
                "id": id,
                "closed": closed,
                "evidence": evidence,
                "reminder": "Closing the wait records that main checked the evidence; it is not a scientific PASS.",
            }))
        })
    }

    /// Append one memory event to an existing notes file and to the ledger.
    pub fn remember(&self, input: &Value) -> Result<Value, String> {
        let file = input.get("file").and_then(Value::as_str).unwrap_or_default();
        let (destination, relative) = self.inside(file, true, false)?;
        let kind = input.get("kind").and_then(Value::as_str).unwrap_or_default();
        if !TEAM_MEMORY_KINDS.contains(&kind) {
            return Err(format!("kind is one of {}", TEAM_MEMORY_KINDS.join(", ")));
        }
        let scope = single_line(&required_text(input.get("scope"), "scope", 200)?);
        let body = single_line(&required_text(input.get("text"), "text", MAX_TEXT)?);
        let source = match input.get("source").and_then(Value::as_str).filter(|value| !value.trim().is_empty()) {
            Some(source) => Some(self.inside(source, false, true)?.1),
            None => None,
        };
        let expected = input.get("expected_mtime_ns").and_then(Value::as_u64);
        self.locked(|| {
            if let (Some(expected), Some(current)) = (expected, fingerprint(&destination).get(0).and_then(Value::as_u64)) {
                if current != expected {
                    return Err("the file changed since you read it; read it again before appending".into());
                }
            }
            let existing = fs::read(&destination).map_err(|error| error.to_string())?;
            let leading = if existing.last().is_some_and(|byte| *byte != b'\n') { "\n" } else { "" };
            let timestamp = now();
            let source_note = source.as_deref().map(|source| format!(" (source: {source})")).unwrap_or_default();
            let line = format!("{leading}- [{timestamp}] {kind} ({scope}): {body}{source_note}\n");
            fs::OpenOptions::new()
                .append(true)
                .open(&destination)
                .and_then(|mut handle| handle.write_all(line.as_bytes()))
                .map_err(|error| error.to_string())?;
            let event = json!({
                "time": timestamp,
                "kind": kind,
                "scope": scope,
                "text": body,
                "file": relative,
                "source": source,
            });
            fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join("memory.jsonl"))
                .and_then(|mut handle| writeln!(handle, "{event}"))
                .map_err(|error| error.to_string())?;
            Ok(event)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_role_is_valid_and_its_skills_ship_with_the_app() {
        let skills_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("skills");
        let mut seen = BTreeSet::new();
        for profile in TEAM_ROLE_PROFILES {
            assert!(valid_role(profile.role) && profile.role != TEAM_MAIN_ROLE, "{}", profile.role);
            assert!(seen.insert(profile.role), "duplicate role {}", profile.role);
            assert!(!profile.skills.is_empty(), "{}", profile.role);
            for skill in profile.skills {
                assert!(skills_dir.join(skill).join("SKILL.md").is_file(), "{} lists missing skill {skill}", profile.role);
            }
        }
        let core: Vec<_> = TEAM_ROLE_PROFILES.iter().filter(|profile| profile.core).map(|profile| profile.role).collect();
        assert_eq!(core, ["engineer", "writer"], "the SuperARIS starting team");
        assert!(team_role_profile("reviewer").is_none(), "review stays outside the team");
        // Acceptance gates stay with main and the independent review.
        for gate in ["result-to-claim", "experiment-audit", "auto-review-loop", "research-review", "paper-writing"] {
            assert!(TEAM_ROLE_PROFILES.iter().all(|profile| !profile.skills.contains(&gate)), "{gate} is not a member's skill");
        }
    }

    fn ledger() -> (tempfile::TempDir, TeamLedger) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("notes")).unwrap();
        fs::write(dir.path().join("notes").join("WORK.md"), "# Work\n").unwrap();
        let ledger = TeamLedger::open(dir.path()).unwrap();
        (dir, ledger)
    }

    fn registration(id: &str) -> WaitRegistration {
        WaitRegistration {
            id: id.into(),
            owner_role: TEAM_MAIN_ROLE.into(),
            worker_role: Some("engineer".into()),
            record: Some("notes/WORK.md".into()),
            deliverables: vec!["outputs/engineer/RESULT.md".into()],
            wait_for: "Result file and worker report".into(),
            next: Some("Run the acceptance check".into()),
            extra: Map::new(),
        }
    }

    #[test]
    fn a_wait_moves_from_waiting_to_new_evidence_to_closed() {
        let (dir, ledger) = ledger();
        ledger.watch(&registration("baseline-1")).unwrap();
        let status = ledger.status().unwrap();
        assert_eq!(status["waits"][0]["state"], "waiting");
        assert!(ledger.watch(&registration("baseline-1")).is_err(), "ids are not reused");

        let report = ledger.report("baseline-1", "completed", "RESULT.md written", None).unwrap();
        assert_eq!(report["by"], "engineer");
        assert_eq!(report["acceptance"], "not_evaluated");
        assert_eq!(report["report"], ".aris/team/reports/baseline-1/0001.json");
        assert_eq!(ledger.status().unwrap()["waits"][0]["state"], "new-evidence");

        let checked = ledger.check(None).unwrap();
        assert_eq!(checked["new_evidence"][0]["new_reports"][0]["message"], "RESULT.md written");
        assert_eq!(ledger.check(None).unwrap()["nothing_new"], true, "check marks evidence seen");
        assert_eq!(ledger.status().unwrap()["waits"][0]["state"], "waiting");

        assert!(ledger.acknowledge("baseline-1", "notes/missing.md", None).is_err());
        ledger.acknowledge("baseline-1", "notes/WORK.md", Some("checked")).unwrap();
        let status = ledger.status().unwrap();
        assert_eq!(status["waits"][0]["state"], "closed");
        assert_eq!(status["counts"]["closed"], 1);
        assert!(ledger.report("baseline-1", "reply", "late", None).is_err(), "a closed wait takes no reports");
        assert!(dir.path().join(".aris/team/handles/baseline-1.json").is_file());
    }

    #[test]
    fn a_changed_deliverable_is_evidence_and_is_announced_once() {
        let (dir, ledger) = ledger();
        ledger.watch(&registration("pilot")).unwrap();
        assert!(ledger.take_file_change_notices().unwrap().is_empty());
        let out = dir.path().join("outputs").join("engineer");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("RESULT.md"), "acc 0.91").unwrap();
        assert_eq!(ledger.status().unwrap()["waits"][0]["state"], "new-evidence");
        let notices = ledger.take_file_change_notices().unwrap();
        assert_eq!(notices, vec![("pilot".to_string(), vec!["outputs/engineer/RESULT.md".to_string()])]);
        assert!(ledger.take_file_change_notices().unwrap().is_empty(), "once per change");
        let checked = ledger.check(Some("pilot")).unwrap();
        assert_eq!(checked["new_evidence"][0]["changed_files"][0], "outputs/engineer/RESULT.md");
        assert_eq!(ledger.status().unwrap()["waits"][0]["state"], "waiting");
    }

    #[test]
    fn a_blocked_report_marks_the_wait_blocked() {
        let (_dir, ledger) = ledger();
        ledger.watch(&registration("ssh-run")).unwrap();
        ledger.report("ssh-run", "blocked", "ssh: permission denied (publickey)", Some("engineer")).unwrap();
        let status = ledger.status().unwrap();
        assert_eq!(status["waits"][0]["state"], "blocked");
        assert_eq!(status["counts"]["blocked"], 1);
        assert!(ledger.report("ssh-run", "maybe", "x", None).is_err());
    }

    #[test]
    fn paths_stay_inside_the_project() {
        let (_dir, ledger) = ledger();
        let mut bad_paths = vec!["../outside.md", "/etc/passwd", "", "notes"];
        if cfg!(windows) {
            bad_paths.push(r"C:\x.md");
        }
        for bad in bad_paths {
            let mut wait = registration("bad");
            wait.deliverables = vec![bad.into()];
            assert!(ledger.watch(&wait).is_err(), "{bad:?}");
        }
        let mut wait = registration("too-many");
        wait.deliverables = (0..21).map(|n| format!("out/{n}.md")).collect();
        assert!(ledger.watch(&wait).is_err());
        let mut wait = registration("no-record");
        wait.record = Some("notes/none.md".into());
        assert!(ledger.watch(&wait).is_err(), "a record must exist");
        assert!(ledger.watch(&WaitRegistration { id: "bad id".into(), ..registration("x") }).is_err());
    }

    #[test]
    fn memory_goes_to_an_existing_notes_file_never_into_protected_places() {
        let (dir, ledger) = ledger();
        let event = ledger
            .remember(&json!({"file": "notes/WORK.md", "kind": "decision", "scope": "baseline", "text": "use seed 3\nfor all runs"}))
            .unwrap();
        assert_eq!(event["text"], "use seed 3 for all runs");
        let notes = fs::read_to_string(dir.path().join("notes/WORK.md")).unwrap();
        assert!(notes.starts_with("# Work\n- ["), "{notes}");
        assert!(notes.trim_end().ends_with("decision (baseline): use seed 3 for all runs"));
        assert_eq!(ledger.status().unwrap()["memory"][0]["kind"], "decision");
        fs::create_dir_all(dir.path().join(".somniq")).unwrap();
        fs::write(dir.path().join(".somniq/x.md"), "").unwrap();
        fs::write(dir.path().join(".env"), "").unwrap();
        for file in [".somniq/x.md", ".env", "notes/none.md"] {
            assert!(
                ledger.remember(&json!({"file": file, "kind": "decision", "scope": "s", "text": "t"})).is_err(),
                "{file}"
            );
        }
        assert!(ledger
            .remember(&json!({"file": "notes/WORK.md", "kind": "gossip", "scope": "s", "text": "t"}))
            .is_err());
        assert!(ledger
            .remember(&json!({"file": "notes/WORK.md", "kind": "decision", "scope": "s", "text": "t", "expected_mtime_ns": 1}))
            .is_err(), "a stale read is refused");
    }

    #[test]
    fn the_host_reports_each_task_status_once_and_a_failed_dispatch_is_withdrawn() {
        let (_dir, ledger) = ledger();
        let mut wait = registration("draft-2");
        wait.extra.insert("task_id".into(), json!("t-1"));
        ledger.watch(&wait).unwrap();
        assert_eq!(ledger.wait("draft-2").unwrap()["task_id"], "t-1");
        assert!(ledger.claim_task_status("draft-2", "review").unwrap());
        assert!(!ledger.claim_task_status("draft-2", "review").unwrap());
        assert!(ledger.claim_task_status("draft-2", "done").unwrap());
        ledger.watch(&registration("never-sent")).unwrap();
        ledger.withdraw("never-sent").unwrap();
        assert!(ledger.wait("never-sent").is_none());
        ledger.report("draft-2", "reply", "in worktree", None).unwrap();
        assert!(ledger.withdraw("draft-2").is_err(), "a wait with reports stays");
        let mut fields = Map::new();
        fields.insert("role_session".into(), json!("team-engineer-1"));
        ledger.annotate("draft-2", fields).unwrap();
        assert_eq!(ledger.status().unwrap()["waits"][0]["role_session"], "team-engineer-1");
    }

    #[test]
    fn a_ledger_the_python_package_wrote_is_read_as_is() {
        let (dir, ledger) = ledger();
        let handles = dir.path().join(".aris/team/handles");
        fs::create_dir_all(&handles).unwrap();
        fs::write(
            handles.join("old.json"),
            r#"{"id":"old","owner_role":"main","worker_role":"writer","record":null,"deliverables":["paper/intro.tex"],"wait_for":"draft","next":null,"paths":{"paper/intro.tex":null},"reports_seen":[],"active":true,"created":"2026-11-28T10:00:00.000+08:00"}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join(".aris/team/team.json"),
            r#"{"roles":{"writer":{"owner":"work-task","model":"gemini"}}}"#,
        )
        .unwrap();
        let status = ledger.status().unwrap();
        assert_eq!(status["waits"][0]["state"], "waiting");
        assert_eq!(status["recorded_roles"]["writer"]["owner"], "work-task");
        ledger.report("old", "completed", "intro drafted", None).unwrap();
        assert_eq!(ledger.status().unwrap()["waits"][0]["last_report"]["by"], "writer");
    }

    #[test]
    fn role_and_id_names_are_simple() {
        assert!(valid_role("engineer") && valid_role("figure-2") && valid_role("main"));
        assert!(!valid_role("Engineer") && !valid_role("") && !valid_role("2nd") && !valid_role(&"a".repeat(33)));
        assert!(valid_wait_id("baseline-1") && valid_wait_id("A_1"));
        assert!(!valid_wait_id("-x") && !valid_wait_id("a b") && !valid_wait_id(&"a".repeat(65)));
    }
}
