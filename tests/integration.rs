mod common;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};

use grok_nextcloud::config::{AppConfig, DEFAULT_MAX_DOWNLOAD_BYTES, DEFAULT_MAX_TEXT_BYTES};
use grok_nextcloud::mcp::{router, AppState};
use grok_nextcloud::nextcloud::NextcloudClient;
use serde_json::{json, Value};

static PORT: AtomicU16 = AtomicU16::new(18000);

struct Harness {
    mcp: SocketAddr,
    token: String,
    mock: common::MockState,
    _home: tempfile_dir::TempDir,
}

mod tempfile_dir {
    use std::path::PathBuf;
    pub struct TempDir(pub PathBuf);
    impl TempDir {
        pub fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("grok-nextcloud-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

async fn start(read_only: bool, allow_paths: Vec<String>) -> Harness {
    let (mock_addr, mock) = common::spawn_mock().await;
    let home = tempfile_dir::TempDir::new();
    let port = PORT.fetch_add(1, Ordering::SeqCst);
    let config = AppConfig {
        nextcloud_url: format!("http://{mock_addr}"),
        username: "alice".into(),
        app_password: "app-password".into(),
        read_only,
        allow_paths: allow_paths.clone(),
        bind: "127.0.0.1".into(),
        port,
        max_text_bytes: DEFAULT_MAX_TEXT_BYTES,
        max_download_bytes: DEFAULT_MAX_DOWNLOAD_BYTES,
        config_dir: home.0.clone(),
        config_path: home.0.join("config.toml"),
        token_path: home.0.join("mcp_token"),
    };
    let token = "test-mcp-token".to_string();
    let client = NextcloudClient::new(&config).unwrap();
    let state = AppState::new(config, token.clone(), client);
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    Harness {
        mcp: addr,
        token,
        mock,
        _home: home,
    }
}

async fn rpc(harness: &Harness, body: Value, token: Option<&str>) -> (reqwest::StatusCode, Value) {
    let client = reqwest::Client::new();
    let mut req = client
        .post(format!("http://{}/mcp", harness.mcp))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&body);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    let response = req.send().await.unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    let value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    (status, value)
}

#[tokio::test]
async fn health_is_unauthenticated() {
    let harness = start(false, vec![]).await;
    let response = reqwest::get(format!("http://{}/health", harness.mcp))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], true);
}

#[tokio::test]
async fn mcp_rejects_oversized_body() {
    let harness = start(false, vec![]).await;
    let oversized = vec![b'a'; grok_nextcloud::mcp::http::MAX_MCP_BODY_BYTES + 1];
    let response = reqwest::Client::new()
        .post(format!("http://{}/mcp", harness.mcp))
        .bearer_auth(&harness.token)
        .header("content-type", "application/json")
        .body(oversized)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
}

#[tokio::test]
async fn mcp_requires_bearer_token() {
    let harness = start(false, vec![]).await;
    let (status, _) = rpc(
        &harness,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
        None,
    )
    .await;
    assert_eq!(status, 401);

    let (status, _) = rpc(
        &harness,
        json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some("wrong"),
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn initialize_list_and_ping() {
    let harness = start(false, vec![]).await;
    let (status, body) = rpc(
        &harness,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"grok","version":"1"}}}),
        Some(&harness.token),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(body["result"]["serverInfo"]["name"], "grok-nextcloud");

    let client = reqwest::Client::new();
    let note = client
        .post(format!("http://{}/mcp", harness.mcp))
        .bearer_auth(&harness.token)
        .json(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .send()
        .await
        .unwrap();
    assert_eq!(note.status(), 202);

    let (_, ping) = rpc(
        &harness,
        json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
        Some(&harness.token),
    )
    .await;
    assert!(ping["result"].is_object());

    let (_, listed) = rpc(
        &harness,
        json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
        Some(&harness.token),
    )
    .await;
    let names: Vec<String> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    for expected in [
        "list_files",
        "upload_file",
        "server_status",
        "list_notes",
        "list_calendars",
        "search_contacts",
    ] {
        assert!(names.contains(&expected.to_string()), "missing {expected}");
    }
}

#[tokio::test]
async fn files_round_trip_and_search() {
    let harness = start(false, vec![]).await;
    let (_, listed) = call_tool(&harness, "list_files", json!({"path": ""})).await;
    assert_eq!(listed["result"]["isError"], false);
    let text = listed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Documents"));

    let (_, read) = call_tool(
        &harness,
        "read_text_file",
        json!({"path": "Documents/notes.md"}),
    )
    .await;
    let text = read["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Hello Nextcloud"));

    let (_, uploaded) = call_tool(
        &harness,
        "upload_file",
        json!({"path": "Documents/hello.txt", "content": "hi"}),
    )
    .await;
    assert_eq!(uploaded["result"]["isError"], false);

    let (_, conflict) = call_tool(
        &harness,
        "upload_file",
        json!({"path": "Documents/hello.txt", "content": "again"}),
    )
    .await;
    assert_eq!(conflict["result"]["isError"], true);

    let (_, search) = call_tool(&harness, "search_files", json!({"query": "notes"})).await;
    let text = search["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("notes.md"));
}

#[tokio::test]
async fn path_traversal_is_blocked() {
    let harness = start(false, vec![]).await;
    let (_, body) = call_tool(&harness, "read_text_file", json!({"path": "../secret.txt"})).await;
    assert_eq!(body["result"]["isError"], true);
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("traversal"));
}

#[tokio::test]
async fn read_only_blocks_mutating_tools() {
    let harness = start(true, vec![]).await;
    let (_, body) = call_tool(
        &harness,
        "upload_file",
        json!({"path": "x.txt", "content": "nope"}),
    )
    .await;
    assert_eq!(body["result"]["isError"], true);
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("read-only"));

    let (_, listed) = call_tool(&harness, "list_files", json!({})).await;
    assert_eq!(listed["result"]["isError"], false);
}

#[tokio::test]
async fn allow_path_blocks_outside_prefix() {
    let harness = start(false, vec!["Documents".into()]).await;
    let (_, ok) = call_tool(&harness, "list_files", json!({"path": "Documents"})).await;
    assert_eq!(ok["result"]["isError"], false);
    let (_, denied) = call_tool(&harness, "list_files", json!({"path": ""})).await;
    assert_eq!(denied["result"]["isError"], true);
}

#[tokio::test]
async fn ocs_status_search_and_shares() {
    let harness = start(false, vec![]).await;
    let (_, status) = call_tool(&harness, "server_status", json!({})).await;
    let text = status["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("31.0.0"));
    assert!(text.contains("Alice Example"));

    let (_, search) = call_tool(&harness, "unified_search", json!({"term": "notes"})).await;
    let text = search["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("match for notes"));

    let (_, created) = call_tool(
        &harness,
        "create_share",
        json!({"path": "Documents/notes.md"}),
    )
    .await;
    assert_eq!(created["result"]["isError"], false);
    let (_, listed) = call_tool(&harness, "list_shares", json!({})).await;
    let text = listed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("tok") || text.contains("Documents"));
}

#[tokio::test]
async fn notes_api_and_missing_app() {
    let harness = start(false, vec![]).await;
    let (_, listed) = call_tool(&harness, "list_notes", json!({})).await;
    let text = listed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Welcome"));

    let (_, created) = call_tool(
        &harness,
        "create_note",
        json!({"title": "New", "content": "Body"}),
    )
    .await;
    assert_eq!(created["result"]["isError"], false);

    harness.mock.disable_notes();
    let (_, missing) = call_tool(&harness, "list_notes", json!({})).await;
    assert_eq!(missing["result"]["isError"], true);
    let text = missing["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.to_lowercase().contains("notes app"));
}

#[tokio::test]
async fn calendars_and_contacts() {
    let harness = start(false, vec![]).await;
    let (_, calendars) = call_tool(&harness, "list_calendars", json!({})).await;
    let text = calendars["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Personal"));

    let (_, events) = call_tool(
        &harness,
        "list_events",
        json!({"start": "2026-01-01", "end": "2026-01-31"}),
    )
    .await;
    let text = events["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Standup"));

    let (_, books) = call_tool(&harness, "list_addressbooks", json!({})).await;
    let text = books["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Contacts"));

    let (_, contacts) = call_tool(&harness, "search_contacts", json!({"query": "Bob"})).await;
    let text = contacts["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Bob Builder"));
}

async fn call_tool(
    harness: &Harness,
    name: &str,
    arguments: Value,
) -> (reqwest::StatusCode, Value) {
    rpc(
        harness,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
        Some(&harness.token),
    )
    .await
}
