use super::{gmail, graph, imap, model::Provider, oauth, vault::Grant};
use runtime::PermissionMode;
use serde_json::{json, Value};

const MAIL_TOOL_NAMES: &[&str] = &[
    "mail_accounts",
    "mail_folders",
    "mail_search",
    "mail_read",
    "mail_send",
    "mail_mark",
    "mail_move",
    "mail_literature_catch_up",
];

pub fn is_mail_tool(name: &str) -> bool {
    MAIL_TOOL_NAMES.contains(&name)
}

pub fn tool_specs() -> Vec<tools::ToolSpec> {
    vec![
        tools::ToolSpec {
            name: "mail_accounts",
            description: "List connected SomniQ mail accounts available to the agent.",
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: "mail_folders",
            description: "Return only the authorized folder for the id from mail_accounts.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" }
                },
                "required": ["accountId"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: "mail_search",
            description: "Search the first page of the authorized folder only. Use the id from mail_accounts as accountId.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" },
                    "folder": { "type": "string", "description": "Provider folder/label id, e.g. INBOX or inbox." },
                    "query": { "type": "string", "description": "Provider-supported search text." }
                },
                "required": ["accountId"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: "mail_read",
            description: "Read one authorized plain text message (requires body permission). Use accountId from mail_accounts.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" },
                    "messageId": { "type": "string" }
                },
                "required": ["accountId", "messageId"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::ReadOnly,
        },
        tools::ToolSpec {
            name: "mail_send",
            description: "Send an email from a connected account. Requires user approval in prompt mode.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" },
                    "to": { "type": "string" },
                    "cc": { "type": "string" },
                    "bcc": { "type": "string" },
                    "subject": { "type": "string" },
                    "body": { "type": "string" },
                    "attachments": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "filename": { "type": "string" },
                                "mimeType": { "type": "string" }
                            },
                            "required": ["path"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["to", "subject", "body"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        tools::ToolSpec {
            name: "mail_mark",
            description: "Mark, archive, star, unstar, or trash one email message.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" },
                    "messageId": { "type": "string" },
                    "unread": { "type": "boolean" },
                    "starred": { "type": "boolean" },
                    "archive": { "type": "boolean" },
                    "trash": { "type": "boolean" }
                },
                "required": ["messageId"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        tools::ToolSpec {
            name: "mail_move",
            description: "Move one email message to a provider folder or label.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" },
                    "messageId": { "type": "string" },
                    "folder": { "type": "string" }
                },
                "required": ["messageId", "folder"],
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
        tools::ToolSpec {
            name: "mail_literature_catch_up",
            description: "Scan recent inbox messages for literature/paper-help requests, then run the deterministic responder: extract the DOI/title/query, search the literature sources, download public PDFs into the workspace library, and (when Mail automation is configured with auto-send + an allowlist) reply with the PDFs attached. This is the building block for a scheduled literature-reply workflow — it works for every provider (Gmail/Outlook/IMAP) on a timer. Behaviour is governed by Settings > Mail automation (sources, max results/downloads, auto-send, allowlist); already-handled messages are skipped.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string", "description": "Restrict to one connected account; omit to sweep all connected accounts." },
                    "limit": { "type": "integer", "description": "How many recent inbox messages per account to inspect (1-25, default 12)." },
                    "retrySentWithoutAttachments": { "type": "boolean", "description": "Re-process messages already replied to that had no PDF attached." }
                },
                "additionalProperties": false
            }),
            required_permission: PermissionMode::WorkspaceWrite,
        },
    ]
}

/// Only this path is reachable from an agent. Do not reuse UI caches, automatic
/// prefetch, raw provider errors, arbitrary nextLink URLs or write dispatch.
pub(super) fn scoped(
    name: &str,
    input: &Value,
    g: &Grant,
    provider: Provider,
    check: impl Fn() -> Result<(), String>,
) -> Result<Value, String> {
    let folder = &g.folder;
    let denied = "Outside account grant";
    let query = input["query"].as_str().unwrap_or_default();
    if !matches!(name, "mail_search" | "mail_read" | "mail_folders")
        || input.get("pageToken").is_some()
        || input
            .get("folder")
            .is_some_and(|v| v.as_str() != Some(folder.as_str()))
        || query.len() > 512
        || query.chars().any(char::is_control)
    {
        return Err(denied.into());
    }
    if name == "mail_folders" {
        return Ok(json!({"folders":[{"id":folder}]}));
    }
    let id = input["messageId"].as_str().unwrap_or_default();
    if name == "mail_read"
        && (!g.body
            || id.is_empty()
            || id.len() > 2048
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_=+".contains(&b)))
    {
        return Err(denied.into());
    }
    check()?;
    let token = if provider == Provider::Imap {
        String::new()
    } else {
        oauth::ensure_access_token(&g.account)?
    };
    check()?;
    if name == "mail_search" {
        let list = match provider {
            Provider::Gmail => gmail::list_checked(&token, folder, query, None, &check)?,
            Provider::Outlook => graph::scoped_list(&token, folder, query)?,
            Provider::Imap => imap::scoped_list(&g.account, folder, query)?,
        };
        let rows: Vec<_> = list
            .messages
            .iter()
            .filter(|m| provider != Provider::Gmail || m.labels.contains(folder))
            .map(|m| json!({"id":m.id,"from":m.from,"subject":m.subject,"date":m.date}))
            .collect();
        Ok(json!({"messages":rows,"moreAvailable":list.next_page_token.is_some()}))
    } else {
        let m = match provider {
            Provider::Gmail => {
                let m = gmail::read(&token, id)?;
                if !m.labels.contains(folder) {
                    return Err(denied.into());
                }
                m
            }
            Provider::Outlook => graph::read_inner(&token, id, Some(folder))?,
            Provider::Imap => imap::scoped_read(&g.account, folder, id)?,
        };
        if m.id != id {
            return Err(denied.into());
        }
        Ok(
            json!({"id":m.id,"from":m.from,"subject":m.subject,"date":m.date,"bodyText":m.body_text.chars().take(8000).collect::<String>(),"truncated":m.body_text.chars().count()>8000}),
        )
    }
}
