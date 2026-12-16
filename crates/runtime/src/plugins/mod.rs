//! Project-scoped, opt-in capability packages for Desktop.
//!
//! Installation snapshots bytes before activation. Neither installation nor
//! enablement executes package scripts, loads JavaScript, or connects to MCP.
//! MCP execution still goes through the normal runtime permission checks.
//!
//! Trust lives outside the project. The workspace's `.somniq/plugins` only
//! lists packages and asks for them; anything in a workspace can be written by
//! the model's file tools or arrive with a cloned repository. The reviewed
//! snapshots and this computer's approvals live under the SomniQ config
//! directory, and a package runs only when the project asks for it AND the
//! approval recorded here names the digest of the snapshot that would run.
//!
//! Lifecycle ([`lifecycle`]) keeps "installed", "approved and enabled",
//! "running", "failed" and "needs restart" apart: a run freezes the set it
//! starts with, so the page can say which runs still use what. Upgrades
//! ([`upgrade`]) replace an installed version as one transaction.

mod agent;
mod authoring;
mod builtin;
mod capabilities;
mod collect;
mod dsh;
mod events;
mod global;
mod lifecycle;
mod packs;
mod reviewer;
mod store_guard;
mod team_roles;
mod ui;
mod upgrade;
mod versions;
mod workspace_files;

pub use agent::*;
pub use authoring::*;
pub use builtin::*;
pub use capabilities::*;
pub use collect::*;
pub use events::*;
pub use global::*;
pub use lifecycle::*;
pub use packs::*;
pub use reviewer::*;
pub use store_guard::*;
pub use team_roles::*;
pub use ui::*;
pub use upgrade::*;
pub use versions::*;
pub use workspace_files::*;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{ConfigSource, McpServerConfig, McpStdioServerConfig, ScopedMcpServerConfig};

pub(super) const MAX_FILES: usize = 2048;
pub(super) const MAX_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MAX_DEPTH: usize = 32;
struct PackageFile {
    bytes: Vec<u8>,
    executable: bool,
}
type PackageFiles = BTreeMap<PathBuf, PackageFile>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
    pub severity: String,
    /// Package-relative file the problem is in, when one file is to blame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Where in that file: a JSON pointer, or a patch row id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// One sentence on how to fix it, so an agent can repair its own package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl Diagnostic {
    fn error(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            severity: "error".into(),
            file: None,
            path: None,
            hint: authoring::hint_for(code).map(str::to_string),
        }
    }

    fn in_file(mut self, file: impl Into<String>) -> Self {
        self.file = Some(file.into());
        self
    }

    fn at(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCapabilities {
    pub skills: Vec<String>,
    pub skill_roots: Vec<PathBuf>,
    pub mcp_servers: Vec<PluginMcp>,
    #[serde(default)]
    pub ui_panels: Vec<UiPanel>,
    /// Review criteria for the independent Reviewer (`somniq.reviewer`).
    #[serde(default)]
    pub review_rubrics: Vec<ReviewRubric>,
    /// Official plugins the package needs (`somniq.requires`), known ids only.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Scripts inside its Skill directories. The Agent may run them with
    /// Bash, where no capability declaration applies: the card lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_scripts: Vec<String>,
    /// How far this computer enforces each limit, for a package with MCP
    /// servers: the card and the Plugins page label every line with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforcement: Option<CapabilityEnforcement>,
    /// What it tells the Chat about when a turn needs it (`somniq.agent`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentDeclaration>,
}

/// The official plugins `capabilities` needs that `disabled` switches off.
#[must_use]
pub fn missing_official(capabilities: &PluginCapabilities, disabled: &[String]) -> Vec<String> {
    capabilities
        .requires
        .iter()
        .filter(|id| disabled.contains(id))
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginMcp {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub request_timeout_secs: Option<u64>,
    /// What it declared it needs (`somniq.capabilities.mcp.<name>`). A server
    /// without one does not pass preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<McpCapability>,
    /// Code its command line runs from outside the snapshot: a download at
    /// start, or a program elsewhere on this computer. The approval does not
    /// cover it, and the card says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch: Vec<LaunchNote>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPreview {
    pub name: String,
    pub version: String,
    pub description: String,
    pub source: String,
    pub digest: String,
    pub capabilities: PluginCapabilities,
    pub diagnostics: Vec<Diagnostic>,
    pub can_enable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPlugin {
    #[serde(flatten)]
    pub package: PluginPreview,
    /// The project asks for it AND this computer approved this digest, so the
    /// next run gets it. Configuration only; `lifecycle` says what runs.
    pub enabled: bool,
    /// `enabled`, `disabled` or `blocked`: configuration and integrity only.
    pub status: String,
    /// What is actually happening: in-flight runs, MCP health, restarts.
    pub lifecycle: PluginLifecycle,
    /// Versions this one replaced, newest first; each can be restored.
    pub history: Vec<PluginVersion>,
    /// The digest the package was first installed with, when known.
    pub original_digest: Option<String>,
    /// On for every project of this computer ([`global`]), not just this one.
    pub global: bool,
    /// The project files its servers declared, each with the approved copy
    /// and the original now. A changed original waits for a new approval.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspace_files: Vec<WorkspaceFileState>,
    /// The originals' digest now: what a click on this view approves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_files_digest: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    name: String,
    version: String,
    description: String,
    source: String,
    digest: String,
    enabled: bool,
    /// The versions this record replaced, newest first ([`MAX_PLUGIN_HISTORY`]).
    /// Their snapshots stay on this computer, so any of them can come back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    history: Vec<PluginVersion>,
    /// The digest this package was first installed with: "the original",
    /// whether it is running now or in the history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original: Option<String>,
    /// Came from the global list rather than this project's registry. Never
    /// stored: which file a record is read from is what makes it global.
    #[serde(skip)]
    global: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    schema: u32,
    packages: BTreeMap<String, Record>,
}

/// This computer's approvals: project key -> package name -> approved digest.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approvals {
    schema: u32,
    projects: BTreeMap<String, BTreeMap<String, String>>,
}

/// Execution-scoped project whose plugins apply to a run.
///
/// A work task runs in its own worktree, which has no `.somniq/plugins` of its
/// own (or a copy the task itself may have edited). The task still belongs to
/// its registered project, so Desktop names that project here and every
/// consumer resolves plugins through [`PluginStore::for_execution`].
pub const ARIS_PLUGIN_PROJECT_ROOT_ENV: &str = "ARIS_PLUGIN_PROJECT_ROOT";

/// The installed package is no longer the one a user approved or confirmed.
pub const PACKAGE_CHANGED_SINCE_SHOWN: &str =
    "The installed package changed after it was shown to you; review it again";

pub struct PluginStore {
    /// `<project>/.somniq/plugins`: the install list and requested state.
    root: PathBuf,
    /// The project directory; approvals are keyed by its canonical path.
    workspace: PathBuf,
    /// `<SomniQ config>/plugins`: reviewed snapshots and approvals.
    user_root: PathBuf,
    /// The set the current run froze when it started ([`PluginRun`]). When
    /// present, what runs comes from here, not from the live registry, so
    /// enabling or disabling a package mid-run cannot change an in-flight run.
    frozen: Option<Arc<PluginSet>>,
}

pub(super) fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("..")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn valid_package_name(name: &str) -> bool {
    let segment = |s: &str| {
        !s.is_empty()
            && !matches!(s, "." | "..")
            && s.bytes().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_' | b'.')
            })
    };
    if let Some(scoped) = name.strip_prefix('@') {
        scoped
            .split_once('/')
            .is_some_and(|(scope, package)| segment(scope) && segment(package))
    } else {
        segment(name)
    }
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Python bytecode: `__pycache__` directories and `.pyc` / `.pyo` files.
fn python_bytecode(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    if entry.file_type().is_dir() {
        return name == "__pycache__";
    }
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".pyc") || lower.ends_with(".pyo")
}

/// A draft's files as a package: everything but Python bytecode. Running a
/// draft's scripts leaves `__pycache__` behind, and bytecode is not what the
/// user reviews: a shipped `.pyc` can hold other code than the `.py` beside
/// it and still be what Python runs. A package never carries any.
fn source_files(source: &Path) -> Result<PackageFiles, String> {
    collect_files(source, true)
}

/// An installed snapshot's files, exactly as they are: anything added since
/// the review, bytecode included, changes the digest.
fn package_files(source: &Path) -> Result<PackageFiles, String> {
    collect_files(source, false)
}

fn collect_files(source: &Path, skip_bytecode: bool) -> Result<PackageFiles, String> {
    let metadata = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("Select a regular local package directory".into());
    }
    let mut files = BTreeMap::new();
    let mut total = 0;
    for entry in walkdir::WalkDir::new(source)
        .follow_links(false)
        .max_depth(MAX_DEPTH)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| !(skip_bytecode && entry.depth() > 0 && python_bytecode(entry)))
    {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().is_symlink() {
            return Err(format!(
                "Package symlinks are not supported: {}",
                entry.path().display()
            ));
        }
        if entry.file_type().is_dir() {
            if entry.depth() >= MAX_DEPTH {
                return Err(format!("Package directory depth exceeds {MAX_DEPTH}"));
            }
            continue;
        }
        if !entry.file_type().is_file() {
            return Err("Package contains a non-regular file".into());
        }
        if files.len() >= MAX_FILES {
            return Err(format!("Package exceeds {MAX_FILES} files"));
        }
        let size = entry.metadata().map_err(|e| e.to_string())?.len();
        if size > (MAX_BYTES - total) as u64 {
            return Err("Package exceeds 32 MiB".into());
        }
        let mut bytes = vec![];
        fs::File::open(entry.path())
            .map_err(|e| e.to_string())?
            .take((MAX_BYTES - total) as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        total += bytes.len();
        if total > MAX_BYTES {
            return Err("Package exceeds 32 MiB".into());
        }
        let path = entry
            .path()
            .strip_prefix(source)
            .map_err(|e| e.to_string())?
            .to_path_buf();
        if path.to_str().is_none() {
            return Err("Package paths must be UTF-8".into());
        }
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            entry
                .metadata()
                .map_err(|e| e.to_string())?
                .permissions()
                .mode()
                & 0o111
                != 0
        };
        #[cfg(not(unix))]
        let executable = false;
        files.insert(path, PackageFile { bytes, executable });
    }
    Ok(files)
}

fn digest_files(files: &PackageFiles) -> String {
    let mut hash = Sha256::new();
    for (path, file) in files {
        let bytes = &file.bytes;
        let name = path.to_string_lossy().replace('\\', "/");
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
        hash.update([u8::from(file.executable)]);
    }
    format!("{:x}", hash.finalize())
}

impl PluginStore {
    #[must_use]
    pub fn for_workspace(workspace: impl AsRef<Path>) -> Self {
        Self::with_user_root(
            workspace,
            crate::somniq_config_dir_from_env().join("plugins"),
        )
    }

    /// The store for `workspace` with snapshots and approvals under
    /// `user_root`. [`Self::for_workspace`] uses the SomniQ config directory;
    /// tests pass a temporary one so they never write the user's approvals.
    #[must_use]
    pub fn with_user_root(workspace: impl AsRef<Path>, user_root: impl Into<PathBuf>) -> Self {
        let workspace = workspace.as_ref().to_path_buf();
        Self {
            root: crate::somniq_project_dir(&workspace).join("plugins"),
            workspace,
            user_root: user_root.into(),
            frozen: None,
        }
    }

    /// The store whose plugins apply to the current execution: the project
    /// named by [`ARIS_PLUGIN_PROJECT_ROOT_ENV`] when the run has one (a work
    /// task in a worktree), otherwise `cwd`.
    ///
    /// Inside a run bound by [`PluginRun`] the packages that run are the ones
    /// it froze. A run token this process did not issue, or one whose run has
    /// ended, resolves to no plugins at all.
    #[must_use]
    pub fn for_execution(cwd: impl AsRef<Path>) -> Self {
        let project = crate::execution_env_var_os(ARIS_PLUGIN_PROJECT_ROOT_ENV)
            .filter(|value| !value.is_empty())
            .map_or_else(|| cwd.as_ref().to_path_buf(), PathBuf::from);
        let mut store = Self::for_workspace(project);
        if let Some(token) =
            crate::execution_env_var_os(ARIS_PLUGIN_RUN_ENV).filter(|value| !value.is_empty())
        {
            let key = store.project_key();
            store.frozen = Some(lifecycle::resolve_run(&token.to_string_lossy(), &key));
        }
        store
    }

    fn registry_path(&self) -> PathBuf {
        self.root.join("registry.json")
    }
    /// Where the snapshot of `digest` is. One that collection retired comes
    /// back here when looked up (see [`collect`]).
    fn snapshot_path(&self, digest: &str) -> PathBuf {
        let path = self.user_root.join("packages").join(digest);
        if fs::symlink_metadata(&path).is_err() {
            self.restore_retired_snapshot(digest);
        }
        path
    }
    fn approvals_path(&self) -> PathBuf {
        self.user_root.join("approvals.json")
    }

    /// Approvals are per project. A canonical path keys them so the Extensions
    /// page, Chat and a work task bound to the same project agree.
    fn project_key(&self) -> String {
        crate::canonicalize(&self.workspace)
            .unwrap_or_else(|_| self.workspace.clone())
            .to_string_lossy()
            .into_owned()
    }

    fn reject_symlinks(paths: impl IntoIterator<Item = PathBuf>) -> Result<(), String> {
        for path in paths {
            match fs::symlink_metadata(path) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err("Plugin state directories and registry must not be symlinks".into())
                }
                Ok(_) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(())
    }

    fn approvals(&self) -> Result<Approvals, String> {
        Self::reject_symlinks([
            self.user_root.clone(),
            self.user_root.join("approvals.lock"),
            self.approvals_path(),
        ])?;
        let approvals: Approvals = match fs::read(self.approvals_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                format!(
                    "Plugin approvals file {} is unreadable: {e}",
                    self.approvals_path().display()
                )
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Approvals {
                schema: 1,
                projects: BTreeMap::new(),
            },
            Err(error) => return Err(error.to_string()),
        };
        if approvals.schema != 1
            || approvals
                .projects
                .values()
                .flat_map(BTreeMap::values)
                .any(|digest| !valid_digest(digest))
        {
            return Err("Invalid or unsupported plugin approvals file".into());
        }
        Ok(approvals)
    }

    /// The digest this computer approved for `name` in this project, if any.
    fn approved_digest(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self
            .approvals()?
            .projects
            .get(&self.project_key())
            .and_then(|packages| packages.get(name))
            .cloned())
    }

    /// Record (`Some`) or withdraw (`None`) this computer's approval.
    ///
    /// The approvals file is shared by every project, so the read/modify/write
    /// holds a cross-process lock beside it. Called inside [`Self::mutate`],
    /// which already holds the in-process locks of both files; the OS lock
    /// order (registry, then approvals) is fixed.
    fn set_approval(&self, name: &str, digest: Option<&str>) -> Result<(), String> {
        let path = self.approvals_path();
        {
            self.approvals()?;
            fs::create_dir_all(&self.user_root).map_err(|e| e.to_string())?;
            let lock = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(self.user_root.join("approvals.lock"))
                .map_err(|e| e.to_string())?;
            lock.lock().map_err(|e| e.to_string())?;
            let mut approvals = self.approvals()?;
            let key = self.project_key();
            match digest {
                Some(digest) => {
                    approvals
                        .projects
                        .entry(key)
                        .or_default()
                        .insert(name.to_string(), digest.to_string());
                }
                None => {
                    if let Some(packages) = approvals.projects.get_mut(&key) {
                        packages.remove(name);
                        if packages.is_empty() {
                            approvals.projects.remove(&key);
                        }
                    }
                }
            }
            let bytes = serde_json::to_vec_pretty(&approvals).map_err(|e| e.to_string())?;
            crate::atomic_file::write_replace_unlocked(&path, &bytes).map_err(|e| e.to_string())
        }
    }

    fn registry(&self) -> Result<Registry, String> {
        Self::reject_symlinks([
            self.root.parent().unwrap().to_path_buf(),
            self.root.clone(),
            self.root.join("registry.lock"),
            self.registry_path(),
            self.user_root.clone(),
            self.user_root.join("packages"),
            self.user_root.join("quarantine"),
        ])?;
        let registry: Registry = match fs::read(self.registry_path()) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| format!("Plugin registry: {e}"))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Registry {
                schema: 1,
                packages: BTreeMap::new(),
            },
            Err(error) => return Err(error.to_string()),
        };
        if registry.schema != 1
            || registry.packages.iter().any(|(name, record)| {
                name != &record.name || !valid_package_name(name) || !valid_digest(&record.digest)
            })
        {
            return Err("Invalid or unsupported plugin registry".into());
        }
        Ok(registry)
    }

    fn save(&self, registry: &Registry) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(registry).map_err(|e| e.to_string())?;
        // The caller holds the registry path lock for the whole read/modify/write.
        crate::atomic_file::write_replace_unlocked(&self.registry_path(), &bytes)
            .map_err(|e| e.to_string())?;
        // The trust store learns which snapshots this project now keeps.
        self.record_package_refs(registry);
        Ok(())
    }

    /// Run `action` holding this project's registry locks.
    ///
    /// The in-process locks of the registry AND the approvals file are taken
    /// together, up front: they are striped by path hash, so taking the second
    /// inside the first deadlocks whenever both paths land on one stripe.
    /// [`Self::freeze`] takes the registry stripe too, so a run never starts
    /// from a half-applied mutation.
    fn mutate<T>(&self, action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let paths = [self.registry_path(), self.approvals_path(), self.global_path()];
        crate::atomic_file::with_paths_locked(&paths, || {
            // Validate state paths before creating or opening anything there.
            self.registry()?;
            fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
            let lock = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(self.root.join("registry.lock"))
                .map_err(|e| e.to_string())?;
            // Several Desktop processes (windows, background runners) may
            // mutate the same project. The OS releases this advisory lock on close/crash.
            lock.try_lock()
                .map_err(|e| format!("Plugin registry is busy; retry the operation: {e}"))?;
            action()
        })
    }

    fn inspect(&self, files: &PackageFiles, source: &str) -> Result<PluginPreview, String> {
        let manifest: serde_json::Value = serde_json::from_slice(
            files
                .get(Path::new("package.json"))
                .ok_or("Missing package.json")?
                .bytes
                .as_slice(),
        )
        .map_err(|e| e.to_string())?;
        let name = manifest["name"]
            .as_str()
            .filter(|v| valid_package_name(v))
            .ok_or("Package requires a valid npm name")?;
        let version = manifest["version"]
            .as_str()
            .ok_or("Package requires a version")?;
        semver::Version::parse(version).map_err(|e| format!("Package version: {e}"))?;
        let digest = digest_files(files);
        let snapshot = self.snapshot_path(&digest);
        let mut diagnostics = vec![];
        let mut capabilities = if manifest.get("dsh").is_some() {
            dsh::capabilities(files, &manifest, &snapshot, &mut diagnostics)
        } else {
            PluginCapabilities::default()
        };
        ui::inspect_ui(files, &manifest, &mut capabilities, &mut diagnostics);
        // Each MCP server says what it needs, and what its command line runs
        // from outside the snapshot is named or refused.
        capabilities::inspect_capabilities(&manifest, &mut capabilities, &mut diagnostics);
        capabilities.skill_scripts = capabilities::skill_scripts(files, &capabilities);
        capabilities.enforcement = (!capabilities.mcp_servers.is_empty()).then(capabilities::capability_enforcement);
        for server in &mut capabilities.mcp_servers {
            match capabilities::launch_notes(server, &snapshot, &self.workspace) {
                Ok(notes) => server.launch = notes,
                Err(problem) => diagnostics.push(problem.at(format!("/dsh (serverName {})", server.name))),
            }
        }
        let mut skills = BTreeSet::new();
        let mut servers = BTreeSet::new();
        if capabilities
            .skills
            .iter()
            .any(|name| !skills.insert(name.to_ascii_lowercase()))
            || capabilities
                .mcp_servers
                .iter()
                .any(|server| !servers.insert(server.name.clone()))
        {
            diagnostics.push(Diagnostic::error(
                "duplicate-capability",
                "A package must not contribute duplicate skill or MCP names",
            ));
        }
        // Only when nothing else explains it: a declaration that failed to
        // validate also leaves no capabilities, and "empty" would send the
        // author to fix the wrong thing.
        if capabilities.skills.is_empty()
            && capabilities.mcp_servers.is_empty()
            && capabilities.ui_panels.is_empty()
            && capabilities.review_rubrics.is_empty()
            && !diagnostics.iter().any(|d| d.severity == "error")
        {
            diagnostics.push(Diagnostic::error(
                "empty",
                "Package contains no supported Skills, MCP servers, UI panels or review rubrics",
            ));
        }
        if capabilities.skills.iter().any(|name| {
            crate::activated_canonical_skill_name(name)
                .is_some_and(|canonical| !canonical.eq_ignore_ascii_case(name))
        }) {
            diagnostics.push(Diagnostic::error(
                "skill-alias",
                "A skill name is reserved by the activated SomniQ skill alias registry",
            ));
        }
        // A plugin adds skills; it never replaces one SomniQ ships, the review
        // and audit workflows included. Checked on every inspection, so an app
        // update that adds a built-in of the same name blocks the package
        // rather than letting it shadow the new built-in.
        let builtin: Vec<&str> = capabilities
            .skills
            .iter()
            .filter(|name| {
                crate::BUNDLED_SKILLS
                    .iter()
                    .any(|(bundled, _)| bundled.eq_ignore_ascii_case(name))
            })
            .map(String::as_str)
            .collect();
        if !builtin.is_empty() {
            diagnostics.push(Diagnostic::error(
                "skill-builtin",
                format!(
                    "Built-in SomniQ skills cannot be replaced by a plugin: {}",
                    builtin.join(", ")
                ),
            ));
        }
        Ok(PluginPreview {
            name: name.into(),
            version: version.into(),
            description: manifest["description"].as_str().unwrap_or_default().into(),
            source: source.into(),
            digest,
            capabilities,
            can_enable: !diagnostics.iter().any(|d| d.severity == "error"),
            diagnostics,
        })
    }

    pub fn preview(&self, source: impl AsRef<Path>) -> Result<PluginPreview, String> {
        let source = source.as_ref();
        let files = source_files(source)?;
        let absolute = crate::canonicalize(source).map_err(|e| e.to_string())?;
        let mut preview = self.inspect(&files, &absolute.to_string_lossy())?;
        // The files a server will be handed must be there to copy at approval.
        let declared = capabilities::declared_workspace_files(&preview.capabilities);
        let missing = capabilities::check_workspace_files(&self.workspace, &declared);
        if !missing.is_empty() {
            preview.diagnostics.extend(missing);
            preview.can_enable = false;
        }
        Ok(preview)
    }

    /// Install exactly the bytes reviewed in preview. New packages start disabled.
    pub fn install(
        &self,
        source: impl AsRef<Path>,
        expected_digest: &str,
    ) -> Result<InstalledPlugin, String> {
        let files = source_files(source.as_ref())?;
        let source = crate::canonicalize(source).map_err(|e| e.to_string())?;
        let preview = self.inspect(&files, &source.to_string_lossy())?;
        if preview.digest != expected_digest {
            return Err(
                "Package changed after preview; preview it again before installation".into(),
            );
        }
        self.mutate(|| {
            let mut registry = self.registry()?;
            if registry.packages.contains_key(&preview.name) {
                return Err(
                    "Package already installed; preview it again to upgrade the installed version"
                        .into(),
                );
            }
            self.reject_global_only(&preview.name)?;
            self.publish_snapshot(&files, &preview.digest)?;
            let record = Record {
                name: preview.name.clone(),
                version: preview.version.clone(),
                description: preview.description.clone(),
                source: preview.source.clone(),
                digest: preview.digest.clone(),
                enabled: false,
                history: vec![],
                original: Some(preview.digest.clone()),
                global: false,
            };
            registry
                .packages
                .insert(record.name.clone(), record.clone());
            self.save(&registry)?;
            Ok(self.view(&record))
        })
    }

    /// Make `packages/<digest>` hold exactly `files`.
    ///
    /// Snapshots are content-addressed and never modified in place, so this
    /// leaves every other version, and every run using one, untouched. An
    /// existing snapshot that no longer matches its digest is moved to
    /// quarantine for inspection, never recursively deleted.
    fn publish_snapshot(&self, files: &PackageFiles, digest: &str) -> Result<(), String> {
        let target = self.snapshot_path(digest);
        let target_exists = fs::symlink_metadata(&target).is_ok();
        let intact = target_exists
            && package_files(&target).is_ok_and(|files| digest_files(&files) == digest);
        if intact {
            return Ok(());
        }
        if target_exists {
            let quarantine = self.user_root.join("quarantine");
            fs::create_dir_all(&quarantine).map_err(|e| e.to_string())?;
            let archive = tempfile::Builder::new()
                .prefix("modified-")
                .tempdir_in(quarantine)
                .map_err(|e| e.to_string())?
                .keep();
            fs::rename(&target, archive.join("package")).map_err(|e| e.to_string())?;
        }
        // Another project may publish the same digest concurrently.
        let packages = self.user_root.join("packages");
        fs::create_dir_all(&packages).map_err(|e| e.to_string())?;
        let staging = tempfile::tempdir_in(&packages).map_err(|e| e.to_string())?;
        for (path, file) in files {
            let destination = staging.path().join(path);
            fs::create_dir_all(destination.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::write(&destination, &file.bytes).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    &destination,
                    fs::Permissions::from_mode(if file.executable { 0o755 } else { 0o644 }),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if let Err(error) = fs::rename(staging.path(), &target) {
            let published =
                package_files(&target).is_ok_and(|files| digest_files(&files) == digest);
            if !published {
                return Err(error.to_string());
            }
        }
        Ok(())
    }

    fn installed(package: PluginPreview, enabled: bool) -> InstalledPlugin {
        let status = if !package.can_enable {
            "blocked"
        } else if enabled {
            "enabled"
        } else {
            "disabled"
        };
        InstalledPlugin {
            package,
            enabled,
            status: status.into(),
            lifecycle: PluginLifecycle::default(),
            history: vec![],
            original_digest: None,
            global: false,
            workspace_files: vec![],
            workspace_files_digest: None,
        }
    }

    /// The package as it would run here. `enabled` is the project's request
    /// AND this computer's approval of exactly this digest; a request alone —
    /// workspace content the model or a cloned repository can write — never
    /// starts anything.
    fn inspect_record(&self, record: &Record) -> InstalledPlugin {
        let mut package = self.inspect_snapshot(record);
        if record.global {
            // Being on the global list is the approval (see [`global`]).
            let mut view = Self::installed(package, record.enabled);
            view.history = record.history.clone();
            view.original_digest = record.original.clone();
            view.global = true;
            return view;
        }
        let approval = self.approved_digest(&record.name);
        let approved = matches!(&approval, Ok(Some(digest)) if digest == &record.digest);
        match approval {
            Err(error) => {
                package.can_enable = false;
                package.diagnostics.push(Diagnostic::error("approvals", error));
            }
            Ok(_) if record.enabled && !approved => package.diagnostics.push(Diagnostic {
                severity: "warning".into(),
                ..Diagnostic::error(
                    "approval-required",
                    "This project asks to run this package, but this computer has not approved this version. Turn it on to review and approve it.",
                )
            }),
            Ok(_) => (),
        }
        // A server handed project files runs only with copies approved for
        // this very version, all of them still in the store.
        let declared = capabilities::declared_workspace_files(&package.capabilities);
        let mut files_approved = true;
        if !declared.is_empty() {
            let set = self.approved_file_set(&record.name, &record.digest).ok().flatten();
            files_approved = set.as_ref().is_some_and(|set| self.file_set_present(set));
            if record.enabled && approved && !files_approved {
                package.diagnostics.push(Diagnostic {
                    severity: "warning".into(),
                    ..Diagnostic::error(
                        "approval-required",
                        "The project files this plugin is handed have not been approved with this version; turn it on again to approve them.",
                    )
                });
            }
        }
        let mut view = Self::installed(package, record.enabled && approved && files_approved);
        view.history = record.history.clone();
        view.original_digest = record.original.clone();
        if !declared.is_empty() {
            view.workspace_files = self.workspace_file_states(&record.name, &record.digest, &declared);
            view.workspace_files_digest = self.current_files_digest(&declared);
        }
        view
    }

    fn inspect_snapshot(&self, record: &Record) -> PluginPreview {
        let snapshot = self.snapshot_path(&record.digest);
        if fs::symlink_metadata(&snapshot).is_err() {
            return Self::unavailable(
                record,
                "The reviewed snapshot of this package is not on this computer; remove it and install it again",
            );
        }
        let inspection = package_files(&snapshot).and_then(|files| {
            if digest_files(&files) != record.digest {
                return Err(
                    "Installed package snapshot was modified; disable and reinstall it".into(),
                );
            }
            let preview = self.inspect(&files, &record.source)?;
            if preview.name != record.name || preview.version != record.version {
                return Err("Registry identity does not match the installed snapshot".into());
            }
            Ok(preview)
        });
        inspection.unwrap_or_else(|error| Self::unavailable(record, error))
    }

    fn unavailable(record: &Record, error: impl Into<String>) -> PluginPreview {
        PluginPreview {
            name: record.name.clone(),
            version: record.version.clone(),
            description: record.description.clone(),
            source: record.source.clone(),
            digest: record.digest.clone(),
            capabilities: PluginCapabilities::default(),
            diagnostics: vec![Diagnostic::error("integrity", error)],
            can_enable: false,
        }
    }

    /// Every installed package with its configuration AND lifecycle state.
    pub fn list(&self) -> Result<Vec<InstalledPlugin>, String> {
        let runs = lifecycle::project_runs(&self.project_key());
        let disabled = self.builtin_disabled();
        let mut views: Vec<_> = self
            .effective_records()?
            .iter()
            .map(|record| self.inspect_record(record))
            .collect();
        Self::resolve_global_conflicts(&mut views);
        for view in &mut views {
            view.lifecycle = lifecycle::assess(self, view, &runs, &disabled);
        }
        Ok(views)
    }

    /// One package as the plugin page shows it.
    fn view(&self, record: &Record) -> InstalledPlugin {
        self.assessed(
            record,
            &lifecycle::project_runs(&self.project_key()),
            &self.builtin_disabled(),
        )
    }

    fn assessed(
        &self,
        record: &Record,
        runs: &[Arc<PluginSet>],
        disabled: &[String],
    ) -> InstalledPlugin {
        let mut view = self.inspect_record(record);
        view.lifecycle = lifecycle::assess(self, &view, runs, disabled);
        view
    }

    /// The enabled package (other than `name`) whose skills collide with
    /// `capabilities`, if any.
    fn skill_conflict(
        &self,
        registry: &Registry,
        name: &str,
        capabilities: &PluginCapabilities,
    ) -> Result<Option<String>, String> {
        let names: BTreeSet<_> = capabilities
            .skills
            .iter()
            .map(|v| v.to_ascii_lowercase())
            .collect();
        Ok(self
            .effective_records_of(registry)?
            .iter()
            .filter(|r| r.name != name)
            .map(|other| self.inspect_record(other))
            .find(|other| {
                other.enabled
                    && other.package.can_enable
                    && other
                        .package
                        .capabilities
                        .skills
                        .iter()
                        .any(|v| names.contains(&v.to_ascii_lowercase()))
            })
            .map(|other| other.package.name))
    }

    pub fn set_enabled(&self, name: &str, enabled: bool) -> Result<InstalledPlugin, String> {
        self.set_enabled_checked(name, enabled, None, None)
    }

    /// [`Self::set_enabled`] for exactly the version the user's view showed:
    /// refused when the installed digest changed since (an agent's upgrade
    /// between the page load and the click), so a click never approves bytes
    /// the user did not see.
    pub fn set_enabled_shown(
        &self,
        name: &str,
        enabled: bool,
        shown_digest: &str,
    ) -> Result<InstalledPlugin, String> {
        self.set_enabled_checked(name, enabled, Some(shown_digest), None)
    }

    /// [`Self::set_enabled_shown`] that also approves exactly the project
    /// files the view showed (their digest, `shown_files`): refused when they
    /// changed since.
    pub fn set_enabled_shown_files(
        &self,
        name: &str,
        enabled: bool,
        shown_digest: &str,
        shown_files: Option<&str>,
    ) -> Result<InstalledPlugin, String> {
        self.set_enabled_checked(name, enabled, Some(shown_digest), shown_files)
    }

    /// Enable exactly the version a user was shown and approved. Refused when
    /// the installed digest changed in between, checked under the same lock as
    /// the approval write, so a swap after the card cannot ride on the click.
    pub fn enable_approved(
        &self,
        name: &str,
        approved_digest: &str,
    ) -> Result<InstalledPlugin, String> {
        self.set_enabled_checked(name, true, Some(approved_digest), None)
    }

    /// [`Self::enable_approved`] binding the project files the card showed.
    pub fn enable_approved_files(
        &self,
        name: &str,
        approved_digest: &str,
        approved_files: Option<&str>,
    ) -> Result<InstalledPlugin, String> {
        self.set_enabled_checked(name, true, Some(approved_digest), approved_files)
    }

    fn set_enabled_checked(
        &self,
        name: &str,
        enabled: bool,
        expected_digest: Option<&str>,
        expected_files: Option<&str>,
    ) -> Result<InstalledPlugin, String> {
        let changed = self.mutate(|| {
            let mut registry = self.registry()?;
            if !registry.packages.contains_key(name) {
                // A global package is switched for this project only.
                let record = self
                    .effective_record(name)?
                    .filter(|record| record.global)
                    .ok_or("Plugin is not installed")?;
                if expected_digest.is_some_and(|expected| expected != record.digest) {
                    return Err(PACKAGE_CHANGED_SINCE_SHOWN.into());
                }
                if enabled {
                    let view = self.inspect_record(&Record { enabled: true, ..record.clone() });
                    if !view.package.can_enable {
                        return Err(
                            "Resolve the plugin compatibility or integrity diagnostics before enabling"
                                .into(),
                        );
                    }
                    if let Some(other) =
                        self.skill_conflict(&registry, name, &view.package.capabilities)?
                    {
                        return Err(format!("Skill name conflicts with enabled plugin {other}"));
                    }
                }
                self.set_global_opt_out(name, !enabled)?;
                let record = self.effective_record(name)?.ok_or("Plugin is not installed")?;
                return Ok(self.view(&record));
            }
            let record = registry
                .packages
                .get(name)
                .ok_or("Plugin is not installed")?;
            if expected_digest.is_some_and(|expected| expected != record.digest) {
                return Err(PACKAGE_CHANGED_SINCE_SHOWN.into());
            }
            let view = self.inspect_record(record);
            let digest = record.digest.clone();
            if enabled {
                if !view.package.can_enable {
                    return Err(
                        "Resolve the plugin compatibility or integrity diagnostics before enabling"
                            .into(),
                    );
                }
                if let Some(other) =
                    self.skill_conflict(&registry, name, &view.package.capabilities)?
                {
                    return Err(format!("Skill name conflicts with enabled plugin {other}"));
                }
            }
            // The approval is what lets a package run, so it is written first
            // when enabling and withdrawn first when disabling: a failure in
            // between leaves the package stopped, never running unrequested.
            // The project files a server is handed are copied and approved
            // with it: the bytes approved are the bytes that run.
            if enabled {
                let declared = capabilities::declared_workspace_files(&view.package.capabilities);
                if !declared.is_empty() {
                    self.approve_workspace_files(name, &digest, &declared, expected_files)?;
                }
            } else {
                self.withdraw_workspace_files(name)?;
            }
            self.set_approval(name, enabled.then_some(digest.as_str()))?;
            registry.packages.get_mut(name).unwrap().enabled = enabled;
            self.save(&registry)?;
            Ok(self.view(&registry.packages[name]))
        });
        // Copies a new approval replaced, or a withdrawn one left, can go.
        self.collect_unused();
        changed
    }

    /// Detach the package. Its snapshots and project-file copies are collected
    /// once no run, other project, global package or approval uses them (see
    /// [`collect`]); runs in flight keep valid paths.
    pub fn remove(&self, name: &str) -> Result<(), String> {
        self.remove_checked(name, None)
    }

    /// Remove exactly the version a user confirmed removing.
    pub fn remove_confirmed(&self, name: &str, confirmed_digest: &str) -> Result<(), String> {
        self.remove_checked(name, Some(confirmed_digest))
    }

    fn remove_checked(&self, name: &str, expected_digest: Option<&str>) -> Result<(), String> {
        self.reject_global_only(name)?;
        self.mutate(|| {
            let mut registry = self.registry()?;
            let Some(record) = registry.packages.get(name) else {
                return Err("Plugin is not installed".into());
            };
            if expected_digest.is_some_and(|expected| expected != record.digest) {
                return Err(PACKAGE_CHANGED_SINCE_SHOWN.into());
            }
            // A later install of the same name starts unapproved.
            self.set_approval(name, None)?;
            self.withdraw_workspace_files(name)?;
            registry.packages.remove(name);
            self.save(&registry)
        })?;
        self.collect_unused();
        Ok(())
    }

    /// The packages that run here: the frozen set inside a [`PluginRun`],
    /// otherwise what the registry and this computer's approvals allow now.
    /// Snapshot integrity is checked either way.
    fn running(&self) -> Result<Vec<InstalledPlugin>, String> {
        self.running_given(&self.builtin_disabled())
    }

    /// [`Self::running`] with the official plugins that are off already known.
    /// A package whose required official plugin is off does not run at all:
    /// no skills, no MCP servers, no panels.
    pub(super) fn running_given(&self, disabled: &[String]) -> Result<Vec<InstalledPlugin>, String> {
        let plugins: Vec<_> = match &self.frozen {
            Some(set) => set
                .plugins
                .iter()
                .map(|plugin| self.inspect_frozen(plugin))
                .filter(|p| p.package.can_enable)
                .collect(),
            None => {
                let mut views: Vec<_> = self
                    .effective_records()?
                    .iter()
                    .map(|record| self.inspect_record(record))
                    .collect();
                Self::resolve_global_conflicts(&mut views);
                views
                    .into_iter()
                    .filter(|p| p.enabled && p.package.can_enable)
                    .collect()
            }
        };
        Ok(plugins
            .into_iter()
            .filter(|p| missing_official(&p.package.capabilities, disabled).is_empty())
            .collect())
    }

    fn inspect_frozen(&self, plugin: &FrozenPlugin) -> InstalledPlugin {
        let record = Record {
            name: plugin.name.clone(),
            version: plugin.version.clone(),
            description: String::new(),
            source: String::new(),
            digest: plugin.digest.clone(),
            enabled: true,
            history: vec![],
            original: None,
            global: false,
        };
        Self::installed(self.inspect_snapshot(&record), true)
    }

    /// The skill directories of the packages that would run here: what the
    /// model may read of a package. Never the whole snapshot, which also holds
    /// the Reviewer's rubrics, MCP server code and page sources.
    pub(super) fn readable_dirs_of(&self, plugin: &InstalledPlugin) -> Vec<PathBuf> {
        let root = self.snapshot_path(&plugin.package.digest);
        plugin
            .package
            .capabilities
            .skill_roots
            .iter()
            .map(|path| root.join(path))
            .collect()
    }

    /// Skill directories of the packages that would run here. These are also
    /// the only package files the model may read (its read-only roots).
    pub fn active_skill_roots(&self) -> Result<Vec<PathBuf>, String> {
        Ok(self
            .running()?
            .iter()
            .flat_map(|p| self.readable_dirs_of(p))
            .collect())
    }

    /// The fingerprint of the plugin set this run froze, when it runs inside
    /// one: what a cache of anything derived from the running packages keys on.
    #[must_use]
    pub fn frozen_fingerprint(&self) -> Option<&str> {
        self.frozen.as_ref().map(|set| set.fingerprint.as_str())
    }

    /// The packs the packages that would run here declare (`somniq.agent`),
    /// with each tool spelled as the Chat's catalog will spell it.
    pub fn active_agent_packs(&self) -> Result<Vec<AgentPack>, String> {
        Ok(self
            .running()?
            .iter()
            .filter_map(|plugin| {
                let package = &plugin.package;
                let declaration = package.capabilities.agent.as_ref()?;
                let qualify = |names: &[String]| {
                    names
                        .iter()
                        .flat_map(|tool| {
                            package.capabilities.mcp_servers.iter().map(move |server| {
                                crate::mcp_tool_name(&mcp_runtime_name(&package.name, &server.name), tool)
                            })
                        })
                        .collect::<Vec<_>>()
                };
                Some(AgentPack::user(
                    &package.name,
                    declaration,
                    qualify(&declaration.required_tools),
                    qualify(&declaration.optional_tools),
                ))
            })
            .collect())
    }

    pub fn active_mcp_servers(&self) -> Result<BTreeMap<String, ScopedMcpServerConfig>, String> {
        Ok(self
            .running()?
            .iter()
            .flat_map(|plugin| mcp_entries(self, &plugin.package))
            .map(|entry| (entry.runtime_name, entry.config))
            .collect())
    }

    /// The MCP servers `name` would start here, keyed by runtime name; empty
    /// unless the package is approved, enabled and intact.
    pub fn package_mcp_servers(
        &self,
        name: &str,
    ) -> Result<BTreeMap<String, ScopedMcpServerConfig>, String> {
        Ok(self
            .running()?
            .iter()
            .filter(|plugin| plugin.package.name == name)
            .flat_map(|plugin| mcp_entries(self, &plugin.package))
            .map(|entry| (entry.runtime_name, entry.config))
            .collect())
    }
}

/// One MCP server a package declares, as the runtime names and starts it.
struct McpEntry {
    declared: String,
    runtime_name: String,
    config: ScopedMcpServerConfig,
}

/// The name a package's MCP server runs under. Each package gets a stable
/// prefix, so its servers never collide with another package's or a manually
/// configured one.
fn mcp_runtime_name(package: &str, server: &str) -> String {
    let hash = format!("{:x}", Sha256::digest(package.as_bytes()));
    format!("p{}_{server}", &hash[..8])
}

fn mcp_entries(store: &PluginStore, package: &PluginPreview) -> Vec<McpEntry> {
    let snapshot = store.snapshot_path(&package.digest);
    let data = store.plugin_data_dir(&package.name);
    package
        .capabilities
        .mcp_servers
        .iter()
        .map(|server| {
            // Host-only keys (a package's own `env` may not use SOMNIQ_*):
            // they make the server start as a plugin process, with a cleared
            // environment and its data directory as the working directory.
            let mut env = server.env.clone();
            env.insert(crate::PLUGIN_ROOT_ENV.into(), snapshot.to_string_lossy().into_owned());
            env.insert(crate::PLUGIN_DATA_ENV.into(), data.to_string_lossy().into_owned());
            if package.capabilities.ui_panels.iter().any(|panel| panel.chat.events) {
                env.insert(crate::PLUGIN_EVENTS_ENV.into(), data.join(PLUGIN_EVENT_OUTBOX).to_string_lossy().into_owned());
            }
            // What it declared, for the launcher to apply (and nothing more:
            // a server without a declaration does not get this far).
            if let Some(capability) = &server.capability {
                // The approved copies of its project files: the frozen run's
                // set when there is one, so a new approval waits for the next run.
                if !capability.workspace_files.is_empty() {
                    let frozen = store.frozen.as_ref().and_then(|set| {
                        set.plugins
                            .iter()
                            .find(|plugin| plugin.name == package.name && plugin.digest == package.digest)
                            .and_then(|plugin| plugin.files.clone())
                    });
                    let view = match frozen {
                        Some(files) => Some(store.user_root.join("file-views").join(files)),
                        None => store
                            .approved_file_set(&package.name, &package.digest)
                            .ok()
                            .flatten()
                            .map(|set| store.files_view_dir(&set)),
                    };
                    if let Some(view) = view {
                        env.insert(crate::PLUGIN_FILES_ENV.into(), view.to_string_lossy().into_owned());
                    }
                }
                if !capability.env.is_empty() {
                    env.insert(crate::PLUGIN_PASSTHROUGH_ENV.into(), capability.env.join(","));
                }
                if capability.network.access == NetworkAccess::Required {
                    env.insert(crate::PLUGIN_NETWORK_ENV.into(), "required".into());
                }
                if capability.workspace != WorkspaceAccess::None {
                    env.insert(crate::PLUGIN_WORKSPACE_ENV.into(), store.project_key());
                }
            }
            McpEntry {
                declared: server.name.clone(),
                runtime_name: mcp_runtime_name(&package.name, &server.name),
                config: ScopedMcpServerConfig {
                    scope: ConfigSource::Project,
                    config: McpServerConfig::Stdio(McpStdioServerConfig {
                        command: server.command.clone(),
                        args: server.args.clone(),
                        env,
                        request_timeout_secs: server.request_timeout_secs,
                    }),
                },
            }
        })
        .collect()
}

impl PluginStore {
    /// `<SomniQ config>/plugin-data/<project hash>/<package hash>`: the one
    /// directory a plugin process may treat as its own. Kept outside
    /// `plugins/`, so the trust store and writable data never mix.
    pub(super) fn plugin_data_dir(&self, name: &str) -> PathBuf {
        let short = |value: &str| format!("{:x}", Sha256::digest(value.as_bytes()))[..16].to_string();
        self.user_root
            .parent()
            .map_or_else(|| self.user_root.join("data"), Path::to_path_buf)
            .join("plugin-data")
            .join(short(&self.project_key()))
            .join(short(name))
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
