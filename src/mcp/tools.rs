use serde_json::{json, Value};

use super::protocol::{tool_json, tool_text};
use crate::error::AppError;
use crate::guardrails::Guardrails;
use crate::nextcloud::NextcloudClient;

pub fn tool_definitions() -> Vec<Value> {
    vec![
        tool(
            "list_files",
            "List files and folders in a Nextcloud directory.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Directory path relative to the user's files root. Defaults to /." }
                }
            }),
            true,
        ),
        tool(
            "get_file_info",
            "Get WebDAV metadata for a file or folder.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path relative to the user's files root." }
                },
                "required": ["path"]
            }),
            true,
        ),
        tool(
            "read_text_file",
            "Read a UTF-8 text file, subject to a size cap.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "max_bytes": { "type": "integer", "description": "Optional smaller size cap in bytes." }
                },
                "required": ["path"]
            }),
            true,
        ),
        tool(
            "download_file_base64",
            "Download a file as base64 with MIME type, subject to a size cap.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "max_bytes": { "type": "integer" }
                },
                "required": ["path"]
            }),
            true,
        ),
        tool(
            "upload_file",
            "Upload a text or base64 file. overwrite defaults to false.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string", "description": "File contents as text, or base64 when encoding=base64." },
                    "encoding": { "type": "string", "enum": ["text", "base64"], "description": "Defaults to text." },
                    "overwrite": { "type": "boolean", "description": "Defaults to false." }
                },
                "required": ["path", "content"]
            }),
            false,
        ),
        tool(
            "create_folder",
            "Create a folder. Set recursive=true to create missing parents.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "recursive": { "type": "boolean" }
                },
                "required": ["path"]
            }),
            false,
        ),
        tool(
            "move_file",
            "Move or rename a file or folder.",
            json!({
                "type": "object",
                "properties": {
                    "from": { "type": "string" },
                    "to": { "type": "string" },
                    "overwrite": { "type": "boolean" }
                },
                "required": ["from", "to"]
            }),
            false,
        ),
        tool(
            "delete_file",
            "Delete a file or folder.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                },
                "required": ["path"]
            }),
            false,
        ),
        tool(
            "search_files",
            "Search files by name using WebDAV SEARCH, with a directory walk fallback.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "path": { "type": "string" },
                    "limit": { "type": "integer" }
                },
                "required": ["query"]
            }),
            true,
        ),
        tool(
            "server_status",
            "Return Nextcloud version, user display name, and storage quota.",
            json!({
                "type": "object",
                "properties": {}
            }),
            true,
        ),
        tool(
            "unified_search",
            "Search across Nextcloud unified search providers.",
            json!({
                "type": "object",
                "properties": {
                    "term": { "type": "string" },
                    "providers": { "type": "array", "items": { "type": "string" } },
                    "limit": { "type": "integer" }
                },
                "required": ["term"]
            }),
            true,
        ),
        tool(
            "list_shares",
            "List shares owned by the authenticated user.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                }
            }),
            true,
        ),
        tool(
            "create_share",
            "Create a public share link. Defaults to a read-only public link.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "password": { "type": "string" },
                    "expire_date": { "type": "string", "description": "YYYY-MM-DD" },
                    "permissions": { "type": "integer", "description": "Defaults to 1 (read)." }
                },
                "required": ["path"]
            }),
            false,
        ),
        tool(
            "delete_share",
            "Delete a share by ID.",
            json!({
                "type": "object",
                "properties": {
                    "share_id": { "type": "string" }
                },
                "required": ["share_id"]
            }),
            false,
        ),
        tool(
            "list_notes",
            "List notes from the Nextcloud Notes app.",
            json!({
                "type": "object",
                "properties": {
                    "category": { "type": "string" }
                }
            }),
            true,
        ),
        tool(
            "get_note",
            "Get a single note by ID.",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "integer" }
                },
                "required": ["id"]
            }),
            true,
        ),
        tool(
            "create_note",
            "Create a note in the Notes app.",
            json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "content": { "type": "string" },
                    "category": { "type": "string" }
                }
            }),
            false,
        ),
        tool(
            "update_note",
            "Update a note in the Notes app.",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "integer" },
                    "title": { "type": "string" },
                    "content": { "type": "string" },
                    "category": { "type": "string" },
                    "favorite": { "type": "boolean" }
                },
                "required": ["id"]
            }),
            false,
        ),
        tool(
            "delete_note",
            "Delete a note by ID.",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "integer" }
                },
                "required": ["id"]
            }),
            false,
        ),
        tool(
            "list_calendars",
            "List CalDAV calendars for the authenticated user.",
            json!({
                "type": "object",
                "properties": {}
            }),
            true,
        ),
        tool(
            "list_events",
            "List calendar events in a date range.",
            json!({
                "type": "object",
                "properties": {
                    "calendar": { "type": "string", "description": "Calendar name. Defaults to all calendars." },
                    "start": { "type": "string", "description": "Start date or datetime, e.g. 2026-01-01." },
                    "end": { "type": "string", "description": "End date or datetime, e.g. 2026-01-31." }
                },
                "required": ["start", "end"]
            }),
            true,
        ),
        tool(
            "list_addressbooks",
            "List CardDAV address books.",
            json!({
                "type": "object",
                "properties": {}
            }),
            true,
        ),
        tool(
            "search_contacts",
            "Search contacts by name, email, or phone.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" }
                },
                "required": ["query"]
            }),
            true,
        ),
    ]
}

fn tool(name: &str, description: &str, schema: Value, read_only: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": { "readOnlyHint": read_only }
    })
}

pub async fn call_tool(
    client: &NextcloudClient,
    rails: &Guardrails,
    max_text_bytes: u64,
    max_download_bytes: u64,
    name: &str,
    args: &Value,
) -> Value {
    if let Err(err) = rails.check_tool(name) {
        return tool_text(err.to_string(), true);
    }
    match dispatch(
        client,
        rails,
        max_text_bytes,
        max_download_bytes,
        name,
        args,
    )
    .await
    {
        Ok(value) => value,
        Err(err) => tool_text(friendly_error(&err), true),
    }
}

async fn dispatch(
    client: &NextcloudClient,
    rails: &Guardrails,
    max_text_bytes: u64,
    max_download_bytes: u64,
    name: &str,
    args: &Value,
) -> crate::Result<Value> {
    match name {
        "list_files" => {
            let path = rails.check_path(opt_str(args, "path").unwrap_or(""))?;
            let entries = client.list_files(&path).await?;
            Ok(tool_json(&json!(entries), false))
        }
        "get_file_info" => {
            let path = rails.check_path(req_str(args, "path")?)?;
            Ok(tool_json(&json!(client.get_file_info(&path).await?), false))
        }
        "read_text_file" => {
            let path = rails.check_path(req_str(args, "path")?)?;
            let cap = opt_u64(args, "max_bytes")
                .unwrap_or(max_text_bytes)
                .min(max_text_bytes);
            let (info, text) = client.read_text_file(&path, cap).await?;
            Ok(tool_json(&json!({ "info": info, "content": text }), false))
        }
        "download_file_base64" => {
            let path = rails.check_path(req_str(args, "path")?)?;
            let cap = opt_u64(args, "max_bytes")
                .unwrap_or(max_download_bytes)
                .min(max_download_bytes);
            let file = client.download_limited(&path, cap).await?;
            let encoded =
                base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &file.bytes);
            Ok(tool_json(
                &json!({
                    "path": file.path,
                    "mime_type": file.mime_type,
                    "size": file.size,
                    "base64": encoded
                }),
                false,
            ))
        }
        "upload_file" => {
            let path = rails.check_path(req_str(args, "path")?)?;
            let content = req_str(args, "content")?;
            let encoding = opt_str(args, "encoding").unwrap_or("text");
            let overwrite = opt_bool(args, "overwrite").unwrap_or(false);
            let bytes = if encoding.eq_ignore_ascii_case("base64") {
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, content)
                    .map_err(|err| AppError::msg(format!("invalid base64 content: {err}")))?
            } else {
                content.as_bytes().to_vec()
            };
            Ok(tool_json(
                &json!(client.upload_file(&path, &bytes, overwrite).await?),
                false,
            ))
        }
        "create_folder" => {
            let path = rails.check_path(req_str(args, "path")?)?;
            let recursive = opt_bool(args, "recursive").unwrap_or(false);
            Ok(tool_json(
                &json!(client.create_folder(&path, recursive).await?),
                false,
            ))
        }
        "move_file" => {
            let from = rails.check_path(req_str(args, "from")?)?;
            let to = rails.check_path(req_str(args, "to")?)?;
            let overwrite = opt_bool(args, "overwrite").unwrap_or(false);
            Ok(tool_json(
                &json!(client.move_file(&from, &to, overwrite).await?),
                false,
            ))
        }
        "delete_file" => {
            let path = rails.check_path(req_str(args, "path")?)?;
            client.delete_file(&path).await?;
            Ok(tool_json(&json!({ "deleted": path }), false))
        }
        "search_files" => {
            let query = req_str(args, "query")?;
            let path = rails.check_path(opt_str(args, "path").unwrap_or(""))?;
            let limit = opt_u64(args, "limit").unwrap_or(50) as usize;
            Ok(tool_json(
                &json!(client.search_files(query, &path, limit).await?),
                false,
            ))
        }
        "server_status" => Ok(tool_json(&json!(client.server_status().await?), false)),
        "unified_search" => {
            let term = req_str(args, "term")?;
            let providers = args.get("providers").and_then(|v| {
                v.as_array().map(|items| {
                    items
                        .iter()
                        .filter_map(|i| i.as_str().map(ToOwned::to_owned))
                        .collect::<Vec<_>>()
                })
            });
            let limit = opt_u64(args, "limit").unwrap_or(10) as u32;
            Ok(tool_json(
                &json!(client.unified_search(term, providers, limit).await?),
                false,
            ))
        }
        "list_shares" => {
            let path = match opt_str(args, "path") {
                Some(path) => Some(rails.check_path(path)?),
                None => None,
            };
            Ok(tool_json(
                &json!(client.list_shares(path.as_deref()).await?),
                false,
            ))
        }
        "create_share" => {
            let path = rails.check_path(req_str(args, "path")?)?;
            Ok(tool_json(
                &json!(
                    client
                        .create_share(
                            &path,
                            opt_str(args, "password"),
                            opt_str(args, "expire_date"),
                            args.get("permissions").and_then(Value::as_i64),
                        )
                        .await?
                ),
                false,
            ))
        }
        "delete_share" => {
            let share_id = req_str(args, "share_id")?;
            client.delete_share(share_id).await?;
            Ok(tool_json(&json!({ "deleted": share_id }), false))
        }
        "list_notes" => Ok(tool_json(
            &json!(client.list_notes(opt_str(args, "category")).await?),
            false,
        )),
        "get_note" => {
            let id = req_i64(args, "id")?;
            Ok(tool_json(&json!(client.get_note(id).await?), false))
        }
        "create_note" => Ok(tool_json(
            &json!(
                client
                    .create_note(
                        opt_str(args, "title"),
                        opt_str(args, "content"),
                        opt_str(args, "category"),
                    )
                    .await?
            ),
            false,
        )),
        "update_note" => {
            let id = req_i64(args, "id")?;
            Ok(tool_json(
                &json!(
                    client
                        .update_note(
                            id,
                            opt_str(args, "title"),
                            opt_str(args, "content"),
                            opt_str(args, "category"),
                            opt_bool(args, "favorite"),
                        )
                        .await?
                ),
                false,
            ))
        }
        "delete_note" => {
            let id = req_i64(args, "id")?;
            client.delete_note(id).await?;
            Ok(tool_json(&json!({ "deleted": id }), false))
        }
        "list_calendars" => Ok(tool_json(&json!(client.list_calendars().await?), false)),
        "list_events" => {
            let start = req_str(args, "start")?;
            let end = req_str(args, "end")?;
            Ok(tool_json(
                &json!(
                    client
                        .list_events(opt_str(args, "calendar"), start, end)
                        .await?
                ),
                false,
            ))
        }
        "list_addressbooks" => Ok(tool_json(&json!(client.list_addressbooks().await?), false)),
        "search_contacts" => {
            let query = req_str(args, "query")?;
            Ok(tool_json(
                &json!(client.search_contacts(query).await?),
                false,
            ))
        }
        other => Err(AppError::msg(format!("unknown tool: {other}"))),
    }
}

fn friendly_error(err: &AppError) -> String {
    match err {
        AppError::NotesUnavailable => {
            "The Nextcloud Notes app is not installed or is unavailable on this instance. Install the Notes app to use note tools.".into()
        }
        AppError::CalendarsUnavailable => {
            "Calendars are unavailable on this Nextcloud instance. Enable the Calendar app to use calendar tools.".into()
        }
        AppError::ContactsUnavailable => {
            "Contacts are unavailable on this Nextcloud instance. Enable the Contacts app to use address book tools.".into()
        }
        other => other.to_string(),
    }
}

fn req_str<'a>(args: &'a Value, key: &str) -> crate::Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::msg(format!("missing required string argument `{key}`")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn opt_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

fn opt_u64(args: &Value, key: &str) -> Option<u64> {
    args.get(key)
        .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|n| n as u64)))
}

fn req_i64(args: &Value, key: &str) -> crate::Result<i64> {
    args.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
        .ok_or_else(|| AppError::msg(format!("missing required integer argument `{key}`")))
}
