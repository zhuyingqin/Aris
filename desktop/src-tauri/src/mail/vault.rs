//! Account references are random grant ids, not credentials. Bind the actual
//! desktop project and chat at turn creation and recheck on each delivery.
use super::{
    agent_tools,
    model::Provider,
    research_site::{self, browser},
    sealed, sites,
    store::{self, StoreFile},
};
use crate::projects::ProjectState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Site {
    pub id: String,
    pub name: String,
    pub url: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Grant {
    pub id: String,
    pub account: String,
    pub project: String,
    pub session: String,
    pub folder: String,
    pub body: bool,
    #[serde(default)]
    pub browse: bool,
    #[serde(default)]
    pub status: bool,
    #[serde(default)]
    pub pdf: bool,
    pub expires: i64,
    owner: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Event {
    at: i64,
    action: String,
    target: String,
    project: String,
    session: String,
    result: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(super) struct Vault {
    sites: Vec<Site>,
    grants: Vec<Grant>,
    events: Vec<Event>,
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn owner() -> String {
    let cfg = crate::config::load_object();
    format!(
        "{}:{}",
        cfg.get("newapi_base_url")
            .and_then(Value::as_str)
            .unwrap_or("local"),
        cfg.get("newapi_user_id").unwrap_or(&Value::Null)
    )
}
impl Vault {
    fn record(&mut self, action: &str, target: &str, project: &str, session: &str, result: &str) {
        self.events.insert(
            0,
            Event {
                at: now(),
                action: action.into(),
                target: target.into(),
                project: project.into(),
                session: session.into(),
                result: result.into(),
            },
        );
        self.events.truncate(100);
    }
    pub(super) fn revoke_account(&mut self, id: &str) {
        let old = self.grants.len();
        self.grants.retain(|g| g.account != id);
        if old != self.grants.len() {
            self.record("revoke", id, "", "", "ok");
        }
    }
    fn allows(&self, ctx: &Access, id: &str, at: i64) -> Option<&Grant> {
        self.grants.iter().find(|g| {
            g.id == id
                && g.project == ctx.project
                && g.session == ctx.session
                && g.owner == ctx.owner
                && g.expires > at
                && ctx.ids.contains(&g.id)
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Change {
    Inspect,
    #[serde(rename = "oauthClient")]
    OAuthClient {
        provider: Provider,
        client: String,
        secret: String,
    },
    AddSite {
        name: String,
        url: String,
    },
    OpenSite {
        id: String,
    },
    RemoveSite {
        id: String,
    },
    Grant {
        account: String,
        project: String,
        session: String,
        folder: String,
        body: bool,
        #[serde(default)]
        browse: bool,
        #[serde(default)]
        status: bool,
        #[serde(default)]
        pdf: bool,
        hours: u32,
    },
    Revoke {
        id: String,
    },
}
fn check_session(app: &AppHandle, project: &str, session: &str) -> Result<(), String> {
    if project.is_empty()
        || session.is_empty()
        || crate::projects::active_project_id(&app.state::<ProjectState>())? != project
    {
        return Err("Project changed; reopen settings".into());
    }
    let rows = crate::sessions::chat_ui_sessions_list()?;
    if !rows.as_array().is_some_and(|rows| {
        rows.iter().any(|s| {
            s["id"] == session
                && s["projectId"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .unwrap_or("default")
                    == project
                && s["remoteAgent"].is_null()
                && s["ownerKind"].is_null()
                && s["workflowRunId"].is_null()
        })
    }) {
        return Err("Choose a local chat in this project".into());
    }
    Ok(())
}
fn view(data: &StoreFile) -> Value {
    let vault = &data.vault;
    let accounts: Vec<_> = data.accounts.iter().map(|a| a.view()).collect();
    let grants: Vec<_> = vault
        .grants
        .iter()
        .map(|g| {
            json!({
                "id":g.id, "account":g.account, "project":g.project, "session":g.session,
                "folder":g.folder, "body":g.body, "browse":g.browse, "status":g.status, "pdf":g.pdf, "expires":g.expires
            })
        })
        .collect();
    json!({
        "accounts": accounts,
        "readOnly": data.accounts.iter().filter(|a|a.read_only).map(|a|a.id()).collect::<Vec<_>>(),
        "sites":vault.sites, "grants":grants, "events":vault.events,
        "webSupported":cfg!(target_os="windows"),
        "gmailConfigured": !data.oauth.gmail_client_id.is_empty() && !data.oauth.gmail_client_secret.is_empty(),
        "outlookConfigured":store::effective_outlook_client_id(&data.oauth).is_some(),
        "outlookBundled":store::bundled_outlook_client_id().is_some()
    })
}

fn configure_client(
    s: &mut StoreFile,
    provider: Provider,
    client: &str,
    secret: &str,
) -> Result<(), String> {
    if s.accounts.iter().any(|a| a.provider == provider) {
        return Err("Disconnect this provider's mailboxes before changing its OAuth client".into());
    }
    if client.len() > 512
        || secret.len() > 2048
        || !client
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || secret.chars().any(char::is_control)
    {
        return Err("Invalid OAuth client".into());
    }
    match provider {
        Provider::Gmail if client.is_empty() == secret.is_empty() => {
            s.oauth.gmail_client_id = client.into();
            s.oauth.gmail_client_secret = secret.into();
        }
        Provider::Outlook if store::bundled_outlook_client_id().is_none() && secret.is_empty() => {
            s.oauth.outlook_client_id = client.into()
        }
        _ => return Err("Check your OAuth client fields".into()),
    }
    s.vault
        .record("oauthClient", provider.as_str(), "", "", "ok");
    Ok(())
}

static SITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[tauri::command]
pub(crate) async fn vault_manage(
    window: WebviewWindow,
    app: AppHandle,
    change: Change,
) -> Result<Value, String> {
    if window.label() != "main" {
        return Err("Open account settings in the main window".into());
    }
    super::offload(move || manage(&app, change)).await
}
fn manage(app: &AppHandle, change: Change) -> Result<Value, String> {
    match change {
        Change::Inspect => return store::snapshot().map(|s| view(&s)),
        Change::OAuthClient {
            provider,
            client,
            secret,
        } => {
            store::with_store(|s| configure_client(s, provider, client.trim(), secret.trim()))?;
        }
        Change::AddSite { name, url } => {
            if !cfg!(target_os = "windows") {
                return Err("Isolated web profiles require Windows".into());
            }
            let site = sites::new(&name, &url)?;
            store::with_store(|s| {
                s.vault.record("addSite", &site.name, "", "", "ok");
                s.vault.sites.push(site);
                Ok(())
            })?;
        }
        Change::OpenSite { ref id } | Change::RemoveSite { ref id } => {
            let _lock = SITE_LOCK.lock().map_err(|_| "Website busy")?;
            let site = store::snapshot()?
                .vault
                .sites
                .into_iter()
                .find(|s| s.id == *id)
                .ok_or("Unknown website")?;
            let remove = matches!(change, Change::RemoveSite { .. });
            if remove {
                store::with_store(|s| {
                    s.vault.revoke_account(id);
                    Ok(())
                })?;
            }
            sites::open(app, &site, remove)?;
            store::with_store(|s| {
                if remove {
                    s.vault.revoke_account(id);
                    s.vault.sites.retain(|x| x.id != *id);
                }
                s.vault.record(
                    if remove { "removeSite" } else { "openSite" },
                    &site.name,
                    "",
                    "",
                    "ok",
                );
                Ok(())
            })?;
        }
        Change::Grant {
            account,
            project,
            session,
            folder,
            body,
            browse,
            status,
            pdf,
            hours,
        } => {
            check_session(app, &project, &session)?;
            if ![1, 24, 168, 720].contains(&hours) {
                return Err("Invalid grant duration".into());
            }
            let owner = owner();
            store::with_store(|s| {
                if let Some(a) = s
                    .accounts
                    .iter()
                    .find(|a| a.id() == account && a.view().connected)
                {
                    if browse
                        || status
                        || pdf
                        || folder.trim().is_empty()
                        || folder.len() > 512
                        || folder.chars().any(char::is_control)
                        || (a.provider == Provider::Outlook && !super::graph::known_folder(&folder))
                    {
                        return Err("Choose a valid mail folder".into());
                    }
                } else if !s.vault.sites.iter().any(|site| site.id == account)
                    || !folder.is_empty()
                    || body
                {
                    return Err("Connection unavailable".into());
                }
                let v = &mut s.vault;
                v.grants.retain(|g| {
                    !(g.account == account && g.project == project && g.session == session)
                });
                v.record("grant", &account, &project, &session, "ok");
                v.grants.push(Grant {
                    id: sealed::id(),
                    account,
                    project,
                    session,
                    folder,
                    body,
                    browse,
                    status,
                    pdf,
                    expires: now() + 3600 * i64::from(hours),
                    owner,
                });
                Ok(())
            })?;
        }
        Change::Revoke { id } => store::with_store(|s| {
            let v = &mut s.vault;
            let i = v
                .grants
                .iter()
                .position(|g| g.id == id)
                .ok_or("Grant no longer exists")?;
            let g = v.grants.remove(i);
            v.record("revoke", &g.account, &g.project, &g.session, "ok");
            Ok(())
        })?,
    }
    store::snapshot().map(|s| view(&s))
}

#[derive(Clone)]
pub(crate) struct Access {
    project: String,
    session: String,
    owner: String,
    ids: Vec<String>,
    app: Option<AppHandle>,
    web_model: Option<String>,
    web_scopes: (bool, bool, bool),
    browser: browser::Turn,
    refused: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Access {
    pub(crate) fn for_chat(
        app: &AppHandle,
        project: &str,
        session: &str,
        web_model: Option<String>,
    ) -> Option<Self> {
        let v = store::snapshot().ok()?.vault;
        if v.grants.is_empty() {
            return None;
        }
        let owner = owner();
        let ids: Vec<_> = v
            .grants
            .iter()
            .filter(|g| {
                g.project == project
                    && g.session == session
                    && g.owner == owner
                    && g.expires > now()
                    && (web_model.is_none() || v.sites.iter().any(|site| site.id == g.account))
            })
            .map(|g| g.id.clone())
            .collect();
        let granted = |action| {
            v.grants
                .iter()
                .any(|g| ids.contains(&g.id) && has_scope(g, action))
        };
        let web_scopes = (granted(STATUS), granted(PDF), granted(browser::NAME));
        (!ids.is_empty()).then(|| Self {
            project: project.into(),
            session: session.into(),
            owner,
            ids,
            app: Some(app.clone()),
            web_model,
            web_scopes,
            browser: Default::default(),
            refused: Default::default(),
        })
    }
    pub(crate) fn web_catalog(&self) -> Vec<tools::ToolSpec> {
        let (status, pdf, browse) = self.web_scopes;
        research_tools()
            .into_iter()
            .filter(|spec| match spec.name {
                STATUS => status,
                PDF => pdf,
                browser::NAME => browse,
                _ => true,
            })
            .collect()
    }
    pub(crate) fn execute(
        &self,
        name: &str,
        input: &Value,
        cancelled: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<String, String> {
        let deny = "No matching account grant. Check Settings → Accounts & access.";
        if self.web_model.is_some() {
            if !website_tool(name) || self.refused.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(deny.into());
            }
            check_session(self.app.as_ref().ok_or(deny)?, &self.project, &self.session)?;
        } else if !allowed_tool(name) {
            return Err(deny.into());
        }
        if website_tool(name) && !valid_site_input(name, input) {
            return Err(deny.into());
        }
        let state = store::snapshot()?;
        if owner() != self.owner {
            return Err(deny.into());
        }
        let v = &state.vault;
        if matches!(name, "mail_accounts" | "website_accounts") {
            let rows: Vec<_> = self.ids.iter()
                .filter_map(|id| v.allows(self, id, now()))
                .filter_map(|g| {
                    if name == "website_accounts" {
                        v.sites.iter().find(|site| site.id == g.account)
                            .map(|site| json!({"id": g.id, "name": site.name, "browse":g.browse,"status":g.status, "pdf":g.pdf || g.browse, "computerUse":self.web_model.is_some()}))
                    } else {
                        state.accounts.iter().find(|a| a.id() == g.account)
                            .map(|a| json!({"id": g.id, "provider": a.provider, "folder": g.folder, "body": g.body}))
                    }
                }).collect();
            return Ok(json!(rows).to_string());
        }
        let id = input["accountId"].as_str().unwrap_or_default();
        let Some(g) = v.allows(self, id, now()) else {
            store::with_store(|s| {
                s.vault
                    .record(name, "", &self.project, &self.session, "denied");
                Ok(())
            })?;
            return Err(deny.into());
        };
        let check = || {
            if !cancelled.load(std::sync::atomic::Ordering::SeqCst)
                && !runtime::is_interrupted()
                && owner() == self.owner
                && store::snapshot()?.vault.allows(self, id, now()).is_some()
            {
                Ok(())
            } else {
                Err(deny.to_string())
            }
        };
        let research = matches!(name, STATUS | PDF | browser::NAME);
        let result = if research {
            let app = self.app.as_ref().ok_or(deny)?;
            let card_id = format!("site-{}", sealed::id());
            let context = crate::computer_tools::ComputerToolContext {
                app,
                session_id: &self.session,
                tool_use_id: &card_id,
                cancelled,
                approval_available: true,
                model_label: self.web_model.as_deref().ok_or(deny)?,
            };
            let valid =
                || check().is_ok() && check_session(app, &self.project, &self.session).is_ok();
            match v.sites.iter().find(|site| site.id == g.account) {
                Some(site) if has_scope(g, name) => {
                    if name == browser::NAME {
                        self.browser
                            .run(&context, site, &self.project, input, valid)
                    } else {
                        research_site::run(
                            &context,
                            site,
                            &self.project,
                            name,
                            self.browser.window(&site.id),
                            valid,
                        )
                    }
                }
                _ => Err(research_site::DENIED.into()),
            }
        } else if name == "website_open" {
            let _lock = SITE_LOCK.lock().map_err(|_| deny)?;
            let site = v.sites.iter().find(|s| s.id == g.account).ok_or(deny)?;
            check()?;
            sites::open(self.app.as_ref().ok_or(deny)?, site, false)
                .map(|_| json!({"opened":true,"loginVerified":false}))
        } else {
            let a = state
                .accounts
                .iter()
                .find(|a| a.id() == g.account)
                .ok_or(deny)?;
            agent_tools::scoped(name, input, g, a.provider, check)
        };
        if research
            && result
                .as_ref()
                .err()
                .is_some_and(|e| e == research_site::DENIED)
        {
            // A declined card cannot be replayed or replaced with a different
            // account request by the model until a new user turn begins.
            self.refused
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let same_owner = owner() == self.owner
            && !cancelled.load(std::sync::atomic::Ordering::SeqCst)
            && (!research
                || check_session(self.app.as_ref().ok_or(deny)?, &self.project, &self.session)
                    .is_ok());
        let valid = store::with_store(|s| {
            let allowed = same_owner && s.vault.allows(self, id, now()).is_some();
            let action = if name == browser::NAME {
                format!("browser.{}", input["action"].as_str().unwrap_or_default())
            } else {
                name.into()
            };
            s.vault.record(
                &action,
                &g.account,
                &self.project,
                &self.session,
                if !allowed
                    || result
                        .as_ref()
                        .err()
                        .is_some_and(|e| e == research_site::DENIED)
                {
                    "denied"
                } else if result.is_ok() {
                    "ok"
                } else {
                    "failed"
                },
            );
            Ok(allowed)
        })?;
        if !valid {
            return Err(deny.into());
        }
        // Only the fixed research error vocabulary is safe to deliver; never
        // include WebView2 exceptions, page URLs or paths from the library.
        if research {
            return result.map(|v| v.to_string());
        }
        result.map(|v| v.to_string()).map_err(|_| {
            "Account action refused or unavailable. Check the authorized folder, access level and connection in Settings.".into()
        })
    }
}
pub(super) const STATUS: &str = "website_submission_status";
pub(super) const PDF: &str = "website_import_pdf";
pub(crate) fn website_tool(name: &str) -> bool {
    matches!(
        name,
        "website_accounts" | "website_open" | STATUS | PDF | browser::NAME
    )
}
fn has_scope(g: &Grant, name: &str) -> bool {
    g.folder.is_empty()
        && !g.body
        && match name {
            STATUS => g.status,
            PDF => g.pdf || g.browse,
            browser::NAME => g.browse,
            _ => false,
        }
}
fn valid_site_input(name: &str, input: &Value) -> bool {
    if name == browser::NAME {
        return browser::valid_input(input);
    }
    input.as_object().is_some_and(|obj| {
        if name == "website_accounts" {
            obj.is_empty()
        } else {
            obj.len() == 1 && input["accountId"].as_str().is_some_and(|id| !id.is_empty())
        }
    })
}
pub(crate) fn research_tools() -> Vec<tools::ToolSpec> {
    let mut specs = site_tools();
    specs.push(browser::spec());
    for (name, description, required_permission) in [
        (STATUS, "Preview the current isolated page's visible manuscript table locally; return only user-confirmed fields. Requires status=true. No navigation.", runtime::PermissionMode::ReadOnly),
        (PDF, "After explicit confirmation import one authorized same-origin article PDF from the current page into this project's library. Requires pdf=true. Returns a receipt only.", runtime::PermissionMode::WorkspaceWrite),
    ] {
        specs.push(tools::ToolSpec { name, description, input_schema: specs[1].input_schema.clone(), required_permission });
    }
    specs
}
pub(crate) fn allowed_tool(name: &str) -> bool {
    matches!(
        name,
        "mail_accounts"
            | "mail_search"
            | "mail_read"
            | "mail_folders"
            | "website_accounts"
            | "website_open"
    )
}
pub(crate) fn site_tools() -> Vec<tools::ToolSpec> {
    vec![
        tools::ToolSpec {
            name: "website_accounts",
            description: "List website aliases authorized for this chat. No secrets or page access.",
            input_schema: json!({"type":"object", "properties":{}, "additionalProperties":false}),
            required_permission: runtime::PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: "website_open",
            description: "Open the saved website in its separate visible profile for the user. Does not verify login or read the page.",
            input_schema: json!({
                "type":"object", "properties":{"accountId":{"type":"string"}},
                "required":["accountId"], "additionalProperties":false
            }),
            required_permission: runtime::PermissionMode::WorkspaceWrite,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grant() -> Grant {
        Grant {
            id: "grant".into(),
            account: "gmail:user@example.org".into(),
            project: "p".into(),
            session: "s".into(),
            owner: "owner".into(),
            folder: "INBOX".into(),
            body: false,
            browse: false,
            status: false,
            pdf: false,
            expires: 100,
        }
    }
    fn ctx() -> Access {
        Access {
            project: "p".into(),
            session: "s".into(),
            owner: "owner".into(),
            ids: vec!["grant".into()],
            app: None,
            web_model: None,
            web_scopes: (false, false, false),
            browser: Default::default(),
            refused: Default::default(),
        }
    }
    #[test]
    fn vault_scope_rechecks_identity_expiry_and_revocation() {
        let mut v = Vault::default();
        v.grants.push(grant());
        assert!(v.allows(&ctx(), "grant", 99).is_some());
        for other in [
            Access {
                project: "else".into(),
                ..ctx()
            },
            Access {
                session: "other".into(),
                ..ctx()
            },
            Access {
                owner: "different".into(),
                ..ctx()
            },
            Access {
                ids: vec![],
                ..ctx()
            },
        ] {
            assert!(v.allows(&other, "grant", 99).is_none());
        }
        assert!(v.allows(&ctx(), "grant", 100).is_none());
        assert!(v.allows(&ctx(), "missing", 99).is_none());
        v.revoke_account(&grant().account);
        assert!(v.allows(&ctx(), "grant", 99).is_none());
        assert_eq!(v.events.len(), 1);
    }
    #[test]
    fn vault_rejects_writes_scope_escape_and_provider_cursors_before_io() {
        let g = grant();
        for (action, input) in [
            ("mail_search", json!({"folder":"other"})),
            ("mail_search", json!({"query":"a\r\nb"})),
            (
                "mail_search",
                json!({"pageToken":"https://untrusted.invalid"}),
            ),
            ("mail_read", json!({"messageId":"abc"})),
            ("mail_send", json!({})),
            ("mail_literature_catch_up", json!({})),
        ] {
            assert!(
                agent_tools::scoped(action, &input, &g, Provider::Gmail, || panic!(
                    "no provider access"
                ))
                .is_err()
            );
        }
        assert_eq!(
            agent_tools::scoped(
                "mail_folders",
                &json!({}),
                &g,
                Provider::Gmail,
                || unreachable!()
            )
            .unwrap()["folders"][0]["id"],
            "INBOX"
        );
        assert!(agent_tools::scoped(
            "mail_read",
            &json!({"messageId":"../other"}),
            &Grant { body: true, ..g },
            Provider::Outlook,
            || unreachable!()
        )
        .is_err());
        for name in [
            "Bash",
            "mail_send",
            "mail_move",
            "mail_mark",
            "mail_literature_catch_up",
            "computer_act",
            "DataScript",
        ] {
            assert!(!allowed_tool(name));
        }
    }
    #[test]
    fn website_grants_do_not_upgrade_or_cross_scopes() {
        let mut access = ctx();
        assert_eq!(access.web_catalog().len(), 2);
        access.web_scopes = (true, false, false);
        assert!(access.web_catalog().iter().any(|s| s.name == STATUS));
        assert!(!access.web_catalog().iter().any(|s| s.name == PDF));
        let mut old = serde_json::to_value(grant()).unwrap();
        access.web_scopes = (false, true, true);
        assert!(access.web_catalog().iter().any(|s| s.name == browser::NAME));
        old.as_object_mut().unwrap().remove("browse");
        old.as_object_mut().unwrap().remove("pdf");
        old.as_object_mut().unwrap().remove("status");
        old["folder"] = json!("");
        let mut g: Grant = serde_json::from_value(old).unwrap();
        assert!(!has_scope(&g, STATUS) && !has_scope(&g, PDF) && !has_scope(&g, browser::NAME));
        g.status = true;
        assert!(has_scope(&g, STATUS) && !has_scope(&g, PDF));
        g.status = false;
        g.pdf = true;
        assert!(!has_scope(&g, STATUS) && has_scope(&g, PDF));
        assert!(!has_scope(&g, browser::NAME));
        g.pdf = false;
        g.browse = true;
        assert!(has_scope(&g, browser::NAME) && has_scope(&g, PDF) && !has_scope(&g, STATUS));
        g.folder = "INBOX".into();
        assert!(!has_scope(&g, PDF) && !has_scope(&g, browser::NAME));
        for key in ["url", "selector", "script", "path", "cookie", "action"] {
            assert!(!valid_site_input(PDF, &json!({"accountId":"id",(key):"x"})));
        }
        assert!(valid_site_input(STATUS, &json!({"accountId":"id"})));
        assert!(!valid_site_input(
            "website_accounts",
            &json!({"accountId":"id"})
        ));
    }
    #[test]
    fn vault_settings_dto_omits_credentials_and_bounds_audit() {
        let mut s:StoreFile=serde_json::from_value(json!({"accounts":[{"provider":"gmail","email":"a","refreshToken":"hidden-refresh","accessToken":"hidden-access"}],"oauth":{"gmailClientSecret":"hidden-client"}})).unwrap();
        for _ in 0..105 {
            s.vault.record("grant", "account", "p", "s", "ok");
        }
        assert_eq!(s.vault.events.len(), 100);
        assert!(!view(&s).to_string().contains("hidden-"));
        assert!(serde_json::from_value::<Change>(
            json!({"kind":"openSite","id":"a","url":"https://other.example"})
        )
        .is_err());
    }
}

#[cfg(test)]
mod client_tests {
    use super::*;
    #[test]
    fn vault_oauth_client_is_write_only_and_can_be_cleared() {
        let mut data = StoreFile::default();
        assert!(configure_client(&mut data, Provider::Gmail, "client", "").is_err());
        configure_client(&mut data, Provider::Gmail, "client-id", "client-secret").unwrap();
        let ui = view(&data);
        assert_eq!(ui["gmailConfigured"], true);
        assert!(!ui.to_string().contains("client-secret"));
        configure_client(&mut data, Provider::Gmail, "", "").unwrap();
        assert_eq!(view(&data)["gmailConfigured"], false);
    }
}
