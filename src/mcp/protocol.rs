use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const PROTOCOL_VERSION: &str = "2025-03-26";
pub const SUPPORTED_VERSIONS: &[&str] = &["2025-03-26", "2025-06-18", "2024-11-05"];

#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: Option<String>,
    pub id: Option<Value>,
    pub method: Option<String>,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcResponse {
    pub fn result(id: Option<Value>, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(id: Option<Value>, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
                data: None,
            }),
        }
    }
}

pub fn initialize_result(requested: Option<&str>) -> Value {
    let version = requested
        .filter(|v| SUPPORTED_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": {
            "tools": {}
        },
        "serverInfo": {
            "name": "grok-nextcloud",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "Use these tools to work with a self-hosted Nextcloud instance. File paths are relative to the user's files root. Mutating tools are blocked when the server is started with --read-only."
    })
}

pub fn tool_text(value: impl Into<String>, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": value.into() }],
        "isError": is_error
    })
}

pub fn tool_json(value: &Value, is_error: bool) -> Value {
    tool_text(
        serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()),
        is_error,
    )
}

pub fn is_notification(req: &JsonRpcRequest) -> bool {
    req.id.is_none()
}
