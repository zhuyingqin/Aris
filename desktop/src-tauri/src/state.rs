use std::{env, io, path::PathBuf};

const CONFIG_HOME_DIR: &str = "SomniQ";
const LEGACY_CONFIG_HOME_DIR: &str = "aris";

const DESKTOP_ALLOWED_AGENT_TOOLS: &[&str] = &[
    "read_file",
    "write_file",
    "write_files",
    "append_file",
    "begin_large_write",
    "append_write_chunk",
    "commit_large_write",
    "abort_large_write",
    "edit_file",
    "multi_edit",
    "glob_search",
    "grep_search",
    "WebFetch",
    "WebSearch",
    "LiteratureSearch",
    "LiteratureCitations",
    "RetrievalPlan",
    // The four retrieval-protocol tools travel together. Without the seal a
    // sub-agent on a candidate turn is told to call a tool it was never given:
    // fetching is refused until the corpus is sealed, recording evidence is
    // refused until the corpus is sealed, and the only other way out is to
    // spend the full discovery allowance and let the runtime seal it.
    "RetrievalCorpusSeal",
    "RetrievalEvidence",
    "RetrievalLedger",
    "LiteratureSearchPreview",
    "LiteratureLibraryQuery",
    "LiteratureLibraryManage",
    "LiteratureLibraryUpsert",
    "LiteraturePdfDownload",
    "LaTeXCompile",
    "TodoWrite",
    "memory",
    "session_search",
    "LlmReview",
    "Skill",
    "ToolSearch",
    "Sleep",
    "SendUserMessage",
    "StructuredOutput",
];

pub fn default_workspace_dir() -> PathBuf {
    config_dir().join("desktop-workspace")
}

pub fn workspace_dir() -> PathBuf {
    runtime::execution_env_var_os("ARIS_WORKSPACE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(default_workspace_dir)
}

pub fn runtime_dir() -> PathBuf {
    runtime::execution_env_var_os("ARIS_RUNTIME_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| config_dir().join("desktop-runtime"))
}

pub fn desktop_runtime_dir() -> PathBuf {
    config_dir().join("desktop-runtime")
}

/// Return the pre-SomniQ configuration directory when the user has not
/// explicitly selected a custom config root.
pub(crate) fn legacy_config_dir() -> Option<PathBuf> {
    if std::env::var_os("ARIS_CONFIG_ROOT").is_some() {
        return None;
    }
    Some(
        PathBuf::from(runtime::home_dir())
            .join(".config")
            .join(LEGACY_CONFIG_HOME_DIR),
    )
}

pub fn config_dir() -> PathBuf {
    std::env::var("ARIS_CONFIG_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let dir = PathBuf::from(runtime::home_dir())
                .join(".config")
                .join(CONFIG_HOME_DIR);
            if let Some(legacy) = legacy_config_dir() {
                let _ = migrate_dir(&legacy, &dir);
            }
            dir
        })
}

pub fn skills_dir() -> PathBuf {
    config_dir().join("skills")
}

pub fn mail_dir() -> PathBuf {
    let dir = config_dir().join("mail");
    let legacy = PathBuf::from(runtime::home_dir())
        .join(".aris")
        .join("mail");
    let _ = migrate_dir(&legacy, &dir);
    dir
}

pub fn apply_bundle_cache_environment() {
    let report = runtime::extract_bundle();
    if let Some(dir) = &report.used_dir {
        let dir_str = dir.display().to_string().replace('\\', "/");
        env::set_var("ARIS_CACHE_DIR", dir_str);
    } else {
        env::remove_var("ARIS_CACHE_DIR");
    }
}

pub fn project_runtime_dir(project_id: &str) -> PathBuf {
    if project_id == "default" {
        desktop_runtime_dir()
    } else {
        desktop_runtime_dir().join("projects").join(project_id)
    }
}

pub fn valid_project_id(project_id: &str) -> bool {
    project_id == "default"
        || project_id.strip_prefix("project-").is_some_and(|suffix| {
            suffix.len() == 16 && suffix.chars().all(|ch| ch.is_ascii_hexdigit())
        })
}

pub fn sessions_dir_for_project(project_id: &str) -> PathBuf {
    project_runtime_dir(project_id).join("sessions")
}

pub fn apply_project_environment(workspace: &PathBuf, project_id: &str) -> io::Result<()> {
    // The process environment never belongs to a run: no plugin run token.
    build_project_execution_context(workspace, project_id, None)?.apply_to_current_process()
}

/// Prepare the immutable environment inherited by one project-bound Chat
/// turn. Unlike [`apply_project_environment`], this does not change the
/// Desktop process's active project or working directory.
///
/// Built inside a run (a Desktop tool call re-binds its project for its own
/// work), the context stays in that run and keeps its frozen plugin set.
pub(crate) fn project_execution_context(
    workspace: &PathBuf,
    project_id: &str,
) -> io::Result<runtime::ProjectExecutionContext> {
    build_project_execution_context(
        workspace,
        project_id,
        runtime::plugins::current_plugin_run(),
    )
}

/// The registered project whose plugins apply to work in `workspace`: a work
/// task's worktree belongs to the project it was created from.
pub(crate) fn plugin_project_root(workspace: &PathBuf, project_id: &str) -> PathBuf {
    crate::projects::project_path_for_registered_id(project_id).unwrap_or_else(|| workspace.clone())
}

/// Freeze the plugin set one run of `project_id` starts with.
///
/// Every Chat turn and WorkTask run holds one of these for as long as it
/// runs; inside [`project_run_execution_context`] plugins resolve only from
/// it, so the plugin page can enable, disable or upgrade a package without
/// changing what an in-flight run, its revisions or its review can use.
pub(crate) fn begin_plugin_run(
    workspace: &PathBuf,
    project_id: &str,
    label: impl Into<String>,
) -> runtime::plugins::PluginRun {
    runtime::plugins::PluginRun::begin(
        &runtime::plugins::PluginStore::for_workspace(plugin_project_root(workspace, project_id)),
        label,
    )
}

/// [`project_execution_context`] for one run: plugins (and the plugin
/// snapshots readable as read-only roots) come from the set `run` froze.
pub(crate) fn project_run_execution_context(
    workspace: &PathBuf,
    project_id: &str,
    run: &runtime::plugins::PluginRun,
) -> io::Result<runtime::ProjectExecutionContext> {
    build_project_execution_context(workspace, project_id, Some(run.binding()))
}

fn build_project_execution_context(
    workspace: &PathBuf,
    project_id: &str,
    run: Option<runtime::plugins::PluginRunBinding>,
) -> io::Result<runtime::ProjectExecutionContext> {
    let project_runtime = project_runtime_dir(project_id);
    let run_state = project_runtime.join("run-state");
    let sessions = project_runtime.join("sessions");
    let agent_store = project_runtime.join("agents");

    if project_id == "default" {
        migrate_legacy_desktop_dirs(workspace, &project_runtime)?;
    }
    std::fs::create_dir_all(workspace)?;
    std::fs::create_dir_all(tools::layout::project_data_dir_at(workspace))?;
    std::fs::create_dir_all(&run_state)?;
    std::fs::create_dir_all(&sessions)?;
    std::fs::create_dir_all(&agent_store)?;
    crate::projects::recover_project_writes(project_id, workspace);
    // Plugins belong to the registered project, not to whatever directory the
    // turn runs in: a work task's worktree must load the same approved set.
    let plugin_root = plugin_project_root(workspace, project_id);

    let mut context = runtime::ProjectExecutionContext::new(workspace)
        .with_env("ARIS_WORKSPACE_ROOT", workspace.as_os_str())
        .with_env(
            runtime::plugins::ARIS_PLUGIN_PROJECT_ROOT_ENV,
            plugin_root.as_os_str(),
        )
        .with_env("ARIS_RUNTIME_ROOT", project_runtime.as_os_str())
        .with_env("ARIS_DESKTOP_PROJECT_ID", project_id)
        .with_env("ARIS_RUN_STATE_DIR", run_state.as_os_str())
        .with_env("ARIS_SESSIONS_DIR", sessions.as_os_str())
        .with_env("ARIS_AGENT_STORE_DIR", agent_store.as_os_str())
        .with_env("CLAWD_AGENT_STORE", agent_store.as_os_str())
        .with_env(
            "CLAWD_TODO_STORE",
            project_runtime.join("tasks.json").into_os_string(),
        )
        .with_env("ARIS_ALLOWED_TOOLS", DESKTOP_ALLOWED_AGENT_TOOLS.join(","));
    let plugin_dirs = match &run {
        Some(run) => run.readable_dirs().to_vec(),
        None => runtime::plugins::PluginStore::for_workspace(&plugin_root)
            .active_skill_roots()
            .unwrap_or_default(),
    };
    context = match readonly_roots_value(&agent_store, plugin_dirs)? {
        Some(value) => context.with_env("ARIS_READONLY_ROOTS", value),
        None => context.without_env("ARIS_READONLY_ROOTS"),
    };
    // Outside a run nothing is frozen: clearing the token also keeps it out of
    // the process environment when this context is applied to the process.
    Ok(match run {
        Some(run) => run.bind(context),
        None => context.without_env(runtime::plugins::ARIS_PLUGIN_RUN_ENV),
    })
}

/// Read-only roots for one project's turns. `agent_store` is this project's
/// sub-agent store (`agents/agent-*.md`): the parent agent kept trying to
/// read a sub-agent's full report there and got "outside the isolated
/// workspace". Only this project's store is added, never the runtime root,
/// so other projects' agents and the session logs stay unreadable.
///
/// The reviewed snapshots of this project's approved plugins are read-only
/// roots too: they live outside every workspace so that workspace content
/// cannot change what runs, and a plugin skill's `references/` must still be
/// readable. Only the snapshots this run uses, never the whole cache.
fn readonly_roots_value(
    agent_store: &std::path::Path,
    plugin_dirs: Vec<PathBuf>,
) -> io::Result<Option<std::ffi::OsString>> {
    let user_skills = skills_dir();
    std::fs::create_dir_all(&user_skills)?;
    let mut roots = vec![user_skills, agent_store.to_path_buf()];
    if let Some(cache_dir) =
        runtime::extraction_report().and_then(|report| report.used_dir.as_ref())
    {
        roots.push(cache_dir.join("skills"));
    }
    roots.extend(plugin_dirs);
    roots.retain(|path| path.exists());
    if roots.is_empty() {
        return Ok(None);
    }
    let joined = env::join_paths(&roots).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid read-only root path: {error}"),
        )
    })?;
    Ok(Some(joined))
}

fn migrate_legacy_desktop_dirs(workspace: &PathBuf, runtime: &PathBuf) -> io::Result<()> {
    let legacy_claude = workspace.join(".claude");
    migrate_dir(&legacy_claude.join("run-state"), &runtime.join("run-state"))?;
    migrate_dir(&legacy_claude.join("sessions"), &runtime.join("sessions"))?;
    migrate_dir(&workspace.join(".clawd-agents"), &runtime.join("agents"))?;
    let _ = std::fs::remove_dir(&legacy_claude);
    Ok(())
}

fn migrate_dir(from: &PathBuf, to: &PathBuf) -> io::Result<()> {
    if !from.exists() || to.exists() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        // `rename` cannot move across volumes/drives (Windows
        // ERROR_NOT_SAME_DEVICE = 17, Unix EXDEV = 18). The runtime dir and the
        // legacy workspace may live on different drives, so fall back to a
        // recursive copy followed by removal of the source.
        Err(error) if is_cross_device(&error) => {
            copy_dir_recursive(from, to)?;
            std::fs::remove_dir_all(from)
        }
        Err(error) => Err(error),
    }
}

fn is_cross_device(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(17) | Some(18))
}

fn copy_dir_recursive(from: &PathBuf, to: &PathBuf) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

pub fn state_root() -> PathBuf {
    if let Some(path) = runtime::execution_env_var_os("ARIS_RUN_STATE_DIR") {
        return PathBuf::from(path);
    }
    runtime_dir().join("run-state")
}

pub fn events_path() -> PathBuf {
    state_root().join("events.jsonl")
}

pub fn sessions_dir() -> PathBuf {
    if let Some(path) = runtime::execution_env_var_os("ARIS_SESSIONS_DIR") {
        return PathBuf::from(path);
    }
    runtime_dir().join("sessions")
}

/// `~/.config/SomniQ/config.json` — mirror of `ArisConfig::config_path()`.
pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

#[cfg(test)]
#[path = "tests/state.rs"]
mod tests;
