use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::protocol::{initialize_result, is_notification, JsonRpcRequest, JsonRpcResponse};
use super::tools::{call_tool, tool_definitions};
use crate::config::{extract_bearer_token, tokens_equal, AppConfig};
use crate::guardrails::Guardrails;
use crate::nextcloud::NextcloudClient;

/// Upper bound for a single MCP JSON-RPC POST body.
pub const MAX_MCP_BODY_BYTES: usize = 1_048_576;

#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub token: String,
    pub client: NextcloudClient,
    pub rails: Guardrails,
    sessions: Arc<Mutex<HashSet<String>>>,
}

impl AppState {
    pub fn new(config: AppConfig, token: String, client: NextcloudClient) -> Self {
        let rails = Guardrails::new(config.read_only, config.allow_paths.clone());
        Self {
            config,
            token,
            client,
            rails,
            sessions: Arc::new(Mutex::new(HashSet::new())),
        }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/mcp", get(mcp_get).post(mcp_post).delete(mcp_delete))
        .layer(DefaultBodyLimit::max(MAX_MCP_BODY_BYTES))
        .with_state(state)
}

pub async fn serve(state: AppState) -> crate::Result<()> {
    let addr: SocketAddr = format!("{}:{}", state.config.bind, state.config.port)
        .parse()
        .map_err(|err| crate::AppError::Config(format!("invalid bind address: {err}")))?;
    tracing::info!(%addr, read_only = state.config.read_only, "starting grok-nextcloud MCP server");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

async fn health() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "name": "grok-nextcloud",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

async fn mcp_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = authorize(&state, &headers) {
        return resp;
    }
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({"error": "SSE stream is not offered; POST JSON-RPC to /mcp"})),
    )
        .into_response()
}

async fn mcp_delete(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = authorize(&state, &headers) {
        return resp;
    }
    if let Some(session) = headers.get("mcp-session-id").and_then(|v| v.to_str().ok()) {
        state.sessions.lock().await.remove(session);
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn mcp_post(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(resp) = authorize(&state, &headers) {
        return resp;
    }

    let parsed: Value = match parse_bounded_mcp_json(&body) {
        Ok(value) => value,
        Err(McpBodyError::TooLarge) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(JsonRpcResponse::error(
                    None,
                    -32600,
                    "Request body exceeds the 1 MiB limit",
                )),
            )
                .into_response();
        }
        Err(McpBodyError::InvalidJson) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(JsonRpcResponse::error(None, -32700, "Parse error")),
            )
                .into_response();
        }
    };

    if let Some(batch) = parsed.as_array() {
        if batch.is_empty() {
            return (
                StatusCode::BAD_REQUEST,
                Json(JsonRpcResponse::error(None, -32600, "Invalid Request")),
            )
                .into_response();
        }
        let mut responses = Vec::new();
        let mut session_header = None;
        for item in batch {
            match serde_json::from_value::<JsonRpcRequest>(item.clone()) {
                Ok(req) => {
                    if is_notification(&req) {
                        handle_notification(&req).await;
                    } else {
                        let (resp, session) = handle_request(&state, req).await;
                        if session_header.is_none() {
                            session_header = session;
                        }
                        responses.push(resp);
                    }
                }
                Err(_) => responses.push(JsonRpcResponse::error(None, -32600, "Invalid Request")),
            }
        }
        if responses.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return json_rpc_response(
            Value::Array(
                responses
                    .into_iter()
                    .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
                    .collect(),
            ),
            session_header,
        );
    }

    let req: JsonRpcRequest = match serde_json::from_value(parsed) {
        Ok(req) => req,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(JsonRpcResponse::error(None, -32600, "Invalid Request")),
            )
                .into_response();
        }
    };

    if is_notification(&req) {
        handle_notification(&req).await;
        return StatusCode::ACCEPTED.into_response();
    }

    let (resp, session) = handle_request(&state, req).await;
    json_rpc_response(serde_json::to_value(resp).unwrap_or(Value::Null), session)
}

async fn handle_notification(req: &JsonRpcRequest) {
    match req.method.as_deref() {
        Some("notifications/initialized") | Some("notifications/cancelled") => {}
        Some(other) => tracing::debug!(method = other, "ignored notification"),
        None => {}
    }
}

async fn handle_request(
    state: &AppState,
    req: JsonRpcRequest,
) -> (JsonRpcResponse, Option<String>) {
    let method = req.method.clone().unwrap_or_default();
    match method.as_str() {
        "initialize" => {
            let requested = req.params.get("protocolVersion").and_then(Value::as_str);
            let session = uuid::Uuid::new_v4().to_string();
            state.sessions.lock().await.insert(session.clone());
            (
                JsonRpcResponse::result(req.id, initialize_result(requested)),
                Some(session),
            )
        }
        "ping" => (JsonRpcResponse::result(req.id, json!({})), None),
        "tools/list" => (
            JsonRpcResponse::result(req.id, json!({ "tools": tool_definitions() })),
            None,
        ),
        "tools/call" => {
            let name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                return (
                    JsonRpcResponse::error(req.id, -32602, "tools/call requires a tool name"),
                    None,
                );
            }
            let args = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let known = tool_definitions()
                .iter()
                .any(|tool| tool.get("name").and_then(Value::as_str) == Some(name));
            if !known {
                return (
                    JsonRpcResponse::error(req.id, -32602, format!("Unknown tool: {name}")),
                    None,
                );
            }
            let result = call_tool(
                &state.client,
                &state.rails,
                state.config.max_text_bytes,
                state.config.max_download_bytes,
                name,
                &args,
            )
            .await;
            (JsonRpcResponse::result(req.id, result), None)
        }
        other => (
            JsonRpcResponse::error(req.id, -32601, format!("Method not found: {other}")),
            None,
        ),
    }
}

fn json_rpc_response(body: Value, session: Option<String>) -> Response {
    let mut response = (StatusCode::OK, Json(body)).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(session) = session {
        if let Ok(value) = HeaderValue::from_str(&session) {
            response.headers_mut().insert("mcp-session-id", value);
        }
    }
    response
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpBodyError {
    TooLarge,
    InvalidJson,
}

/// Return the body only when it is within [`MAX_MCP_BODY_BYTES`].
///
/// The validated bytes leave through the return value so callers cannot parse
/// the original buffer without going through this check. CodeQL models this
/// function as an `unsafe-deserialization` barrier.
fn bounded_mcp_body(body: &[u8]) -> Option<&[u8]> {
    (body.len() <= MAX_MCP_BODY_BYTES).then_some(body)
}

fn parse_bounded_mcp_json(body: &[u8]) -> Result<Value, McpBodyError> {
    let body = bounded_mcp_body(body).ok_or(McpBodyError::TooLarge)?;
    serde_json::from_slice(body).map_err(|_| McpBodyError::InvalidJson)
}

fn authorize(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    if !is_allowed_origin(headers, &state.config.bind) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"jsonrpc": "2.0", "error": {"code": -32000, "message": "Invalid Origin header"}, "id": null})),
        )
            .into_response());
    }
    if !is_allowed_host(headers, &state.config.bind) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"jsonrpc": "2.0", "error": {"code": -32000, "message": "Invalid Host header"}, "id": null})),
        )
            .into_response());
    }
    let presented = extract_bearer_token(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    );
    match presented {
        Some(token) if tokens_equal(&state.token, &token) => Ok(()),
        _ => Err((
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({"error": "unauthorized"})),
        )
            .into_response()),
    }
}

fn is_allowed_origin(headers: &HeaderMap, bind: &str) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let Ok(url) = url::Url::parse(origin) else {
        return false;
    };
    let host = url.host_str().unwrap_or("");
    host == "127.0.0.1" || host == "localhost" || host == bind || host.ends_with(".ts.net")
}

fn is_allowed_host(headers: &HeaderMap, bind: &str) -> bool {
    let Some(host_header) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let hostname = host_header
        .split(':')
        .next()
        .unwrap_or("")
        .trim_matches(|c| c == '[' || c == ']');
    hostname == "127.0.0.1"
        || hostname == "localhost"
        || hostname == bind
        || hostname.ends_with(".ts.net")
        || hostname.starts_with("100.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_body_accepts_limit_and_rejects_one_more() {
        let at_limit = vec![b' '; MAX_MCP_BODY_BYTES];
        assert_eq!(
            bounded_mcp_body(&at_limit).map(<[u8]>::len),
            Some(MAX_MCP_BODY_BYTES)
        );
        let over = vec![b' '; MAX_MCP_BODY_BYTES + 1];
        assert!(bounded_mcp_body(&over).is_none());
    }

    #[test]
    fn oversized_valid_json_never_reaches_the_parser() {
        let mut body = Vec::with_capacity(MAX_MCP_BODY_BYTES + 3);
        body.push(b'"');
        body.resize(MAX_MCP_BODY_BYTES + 1, b'a');
        body.push(b'"');
        assert!(serde_json::from_slice::<Value>(&body).is_ok());
        assert_eq!(parse_bounded_mcp_json(&body), Err(McpBodyError::TooLarge));
    }
}
