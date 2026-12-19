//! The research team's role bindings: which model each role runs on, its
//! writing area and its resident conversation.
//!
//! Kept in `<SomniQ config>/plugins/team.json`, keyed by project like the
//! official plugin switches, never in the workspace: a role's model decides
//! what delegation costs and which provider sees the project, so repository
//! content must not be able to choose it. Only the desktop's settings page
//! writes the model; the agent's tools read it.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::PluginStore;
use crate::team::{valid_role, TEAM_MAIN_ROLE};

/// Roles one project may define.
pub const MAX_TEAM_ROLES: usize = 8;

/// One role of a project's research team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamRole {
    /// The model the role's background work and conversation run on.
    pub model: String,
    /// Its exclusive writing area and responsibilities, told to the member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Its resident conversation, created on first use and kept across
    /// model changes so the member's context carries over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// What the settings page sends for one role.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoleInput {
    pub model: String,
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectTeam {
    #[serde(default)]
    roles: BTreeMap<String, TeamRole>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TeamRolesFile {
    schema: u32,
    #[serde(default)]
    projects: BTreeMap<String, ProjectTeam>,
}

impl PluginStore {
    fn team_roles_path(&self) -> PathBuf {
        self.user_root.join("team.json")
    }

    fn read_team_roles(&self) -> Result<TeamRolesFile, String> {
        Self::reject_symlinks([self.user_root.clone(), self.team_roles_path()])?;
        let file: TeamRolesFile = match fs::read(self.team_roles_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| format!("Research team settings {} are unreadable: {e}", self.team_roles_path().display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => TeamRolesFile {
                schema: 1,
                ..TeamRolesFile::default()
            },
            Err(error) => return Err(error.to_string()),
        };
        if file.schema != 1 {
            return Err("Unsupported research team settings file".into());
        }
        Ok(file)
    }

    fn mutate_team_roles<T>(
        &self,
        change: impl FnOnce(&mut BTreeMap<String, TeamRole>) -> Result<T, String>,
    ) -> Result<T, String> {
        let path = self.team_roles_path();
        let project = self.project_key();
        crate::with_path_lock(&path, || {
            self.read_team_roles()?;
            fs::create_dir_all(&self.user_root).map_err(|e| e.to_string())?;
            let lock = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(self.user_root.join("team.lock"))
                .map_err(|e| e.to_string())?;
            lock.lock().map_err(|e| e.to_string())?;
            let mut file = self.read_team_roles()?;
            let roles = &mut file.projects.entry(project.clone()).or_default().roles;
            let result = change(roles)?;
            file.projects.retain(|_, team| !team.roles.is_empty());
            let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
            crate::atomic_file::write_replace_unlocked(&path, &bytes).map_err(|e| e.to_string())?;
            Ok(result)
        })
    }

    /// This project's roles (main is the conversation and never listed).
    pub fn team_roles(&self) -> Result<BTreeMap<String, TeamRole>, String> {
        let mut file = self.read_team_roles()?;
        Ok(file
            .projects
            .remove(&self.project_key())
            .map(|team| team.roles)
            .unwrap_or_default())
    }

    /// Bind a role to a model (`Some`) or remove it (`None`). The settings
    /// page's command calls this; no model tool reaches it. The role keeps
    /// its conversation when its model changes.
    pub fn set_team_role(
        &self,
        role: &str,
        input: Option<TeamRoleInput>,
    ) -> Result<BTreeMap<String, TeamRole>, String> {
        if !valid_role(role) || role == TEAM_MAIN_ROLE {
            return Err(format!(
                "`{role}` is not a role name: use a short lowercase name such as engineer or writer (main is this conversation)"
            ));
        }
        let input = match input {
            Some(input) => {
                let model = input.model.trim().to_string();
                if model.is_empty() || model.chars().count() > 120 {
                    return Err("a role needs a model".into());
                }
                let scope = input
                    .scope
                    .map(|scope| scope.trim().to_string())
                    .filter(|scope| !scope.is_empty());
                if scope.as_ref().is_some_and(|scope| scope.chars().count() > 500) {
                    return Err("a role's scope takes at most 500 characters".into());
                }
                Some((model, scope))
            }
            None => None,
        };
        self.mutate_team_roles(|roles| {
            match input {
                Some((model, scope)) => {
                    if !roles.contains_key(role) && roles.len() >= MAX_TEAM_ROLES {
                        return Err(format!("a team has at most {MAX_TEAM_ROLES} roles besides main"));
                    }
                    let session = roles.get(role).and_then(|current| current.session.clone());
                    roles.insert(role.to_string(), TeamRole { model, scope, session });
                }
                None => {
                    roles.remove(role);
                }
            }
            Ok(())
        })?;
        self.team_roles()
    }

    /// The role's resident conversation, recording `proposed` as it when the
    /// role has none yet. Errors when the role is not bound.
    pub fn bind_team_role_session(&self, role: &str, proposed: &str) -> Result<String, String> {
        self.mutate_team_roles(|roles| {
            let entry = roles
                .get_mut(role)
                .ok_or_else(|| format!("the team has no `{role}` role; the user sets roles on the Research team page"))?;
            Ok(entry.session.get_or_insert_with(|| proposed.to_string()).clone())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_store(dir: &tempfile::TempDir, name: &str) -> PluginStore {
        let workspace = dir.path().join(name);
        fs::create_dir_all(&workspace).unwrap();
        PluginStore::with_user_root(&workspace, dir.path().join("user"))
    }

    fn input(model: &str) -> Option<TeamRoleInput> {
        Some(TeamRoleInput { model: model.into(), scope: Some(" code/ ".into()) })
    }

    #[test]
    fn roles_are_per_project_and_keep_their_conversation_across_model_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_store(&dir, "project");
        assert!(store.team_roles().unwrap().is_empty());
        let roles = store.set_team_role("engineer", input("gpt-5.5")).unwrap();
        assert_eq!(roles["engineer"].scope.as_deref(), Some("code/"));
        assert_eq!(store.bind_team_role_session("engineer", "team-engineer-a").unwrap(), "team-engineer-a");
        assert_eq!(store.bind_team_role_session("engineer", "team-engineer-b").unwrap(), "team-engineer-a");
        let roles = store.set_team_role("engineer", input("claude-opus-5-5")).unwrap();
        assert_eq!(roles["engineer"].model, "claude-opus-5-5");
        assert_eq!(roles["engineer"].session.as_deref(), Some("team-engineer-a"));
        assert!(project_store(&dir, "other").team_roles().unwrap().is_empty(), "another project has its own team");
        store.set_team_role("engineer", None).unwrap();
        assert!(store.team_roles().unwrap().is_empty());
        assert!(store.bind_team_role_session("engineer", "x").is_err(), "an unbound role has no conversation");
    }

    #[test]
    fn names_models_and_size_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_store(&dir, "project");
        for bad in ["main", "Engineer", "", "a b"] {
            assert!(store.set_team_role(bad, input("m")).is_err(), "{bad:?}");
        }
        assert!(store.set_team_role("writer", input("  ")).is_err());
        for n in 0..MAX_TEAM_ROLES {
            store.set_team_role(&format!("role{n}"), input("m")).unwrap();
        }
        assert!(store.set_team_role("one-more", input("m")).is_err());
        store.set_team_role("role0", input("other")).unwrap();
    }

    #[test]
    fn a_broken_settings_file_is_an_error_not_an_empty_team() {
        let dir = tempfile::tempdir().unwrap();
        let store = project_store(&dir, "project");
        fs::create_dir_all(dir.path().join("user")).unwrap();
        fs::write(dir.path().join("user").join("team.json"), b"{nope").unwrap();
        assert!(store.team_roles().is_err());
        assert!(store.set_team_role("engineer", input("m")).is_err());
    }
}
