#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use serde_json::{json, Value};

#[derive(Clone, Default)]
pub struct MockState {
    inner: Arc<Mutex<MockInner>>,
}

#[derive(Default)]
struct MockInner {
    files: HashMap<String, MockFile>,
    notes: HashMap<i64, Value>,
    next_note_id: i64,
    shares: Vec<Value>,
    next_share_id: i64,
    notes_installed: bool,
    calendars_installed: bool,
    contacts_installed: bool,
}

#[derive(Clone)]
struct MockFile {
    is_dir: bool,
    content: Vec<u8>,
    content_type: String,
}

impl MockState {
    pub fn new() -> Self {
        let state = Self::default();
        {
            let mut inner = state.inner.lock().unwrap();
            inner.notes_installed = true;
            inner.calendars_installed = true;
            inner.contacts_installed = true;
            inner.next_note_id = 1;
            inner.next_share_id = 1;
            inner.files.insert(
                "".into(),
                MockFile {
                    is_dir: true,
                    content: Vec::new(),
                    content_type: "httpd/unix-directory".into(),
                },
            );
            inner.files.insert(
                "Documents".into(),
                MockFile {
                    is_dir: true,
                    content: Vec::new(),
                    content_type: "httpd/unix-directory".into(),
                },
            );
            inner.files.insert(
                "Documents/notes.md".into(),
                MockFile {
                    is_dir: false,
                    content: b"# Hello Nextcloud\n".to_vec(),
                    content_type: "text/markdown".into(),
                },
            );
            inner.notes.insert(
                1,
                json!({
                    "id": 1,
                    "etag": "n1",
                    "title": "Welcome",
                    "content": "First note",
                    "category": "",
                    "favorite": false,
                    "modified": 1,
                    "readonly": false
                }),
            );
            inner.next_note_id = 2;
        }
        state
    }

    pub fn disable_notes(&self) {
        self.inner.lock().unwrap().notes_installed = false;
    }
}

pub async fn spawn_mock() -> (SocketAddr, MockState) {
    let state = MockState::new();
    let app = Router::new()
        .route("/ocs/v2.php/cloud/capabilities", get(capabilities))
        .route("/ocs/v2.php/cloud/users/{user}", get(user_info))
        .route("/ocs/v2.php/search/providers", get(search_providers))
        .route(
            "/ocs/v2.php/search/providers/{provider}/search",
            get(search_provider),
        )
        .route(
            "/ocs/v2.php/apps/files_sharing/api/v1/shares",
            get(list_shares).post(create_share),
        )
        .route(
            "/ocs/v2.php/apps/files_sharing/api/v1/shares/{id}",
            any(delete_share),
        )
        .route(
            "/index.php/apps/notes/api/v1/notes",
            get(list_notes).post(create_note),
        )
        .route(
            "/index.php/apps/notes/api/v1/notes/{id}",
            get(get_note).put(update_note).delete(delete_note),
        )
        .fallback(any(dav_fallback))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, state)
}

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.starts_with("Basic "))
        .unwrap_or(false)
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, "unauthorized").into_response()
}

async fn capabilities(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    Json(json!({
        "ocs": {
            "meta": {"status": "ok", "statuscode": 200, "message": "OK"},
            "data": { "version": { "string": "31.0.0", "major": 31, "minor": 0, "micro": 0 } }
        }
    }))
    .into_response()
}

async fn user_info(headers: HeaderMap, Path(user): Path<String>) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    Json(json!({
        "ocs": {
            "meta": {"status": "ok", "statuscode": 200, "message": "OK"},
            "data": {
                "id": user,
                "displayname": "Alice Example",
                "email": "alice@example.com",
                "quota": { "free": 1000, "used": 200, "total": 1200, "relative": 16.6, "quota": 1200 }
            }
        }
    }))
    .into_response()
}

async fn search_providers(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    Json(json!({
        "ocs": {
            "meta": {"status": "ok", "statuscode": 200, "message": "OK"},
            "data": [{ "id": "files", "name": "Files" }]
        }
    }))
    .into_response()
}

async fn search_provider(
    headers: HeaderMap,
    Path(provider): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let term = query.get("term").cloned().unwrap_or_default();
    Json(json!({
        "ocs": {
            "meta": {"status": "ok", "statuscode": 200, "message": "OK"},
            "data": {
                "name": provider,
                "entries": [{
                    "title": format!("match for {term}"),
                    "subline": "/Documents/notes.md",
                    "resourceUrl": "/apps/files/?dir=/Documents"
                }]
            }
        }
    }))
    .into_response()
}

async fn list_shares(State(state): State<MockState>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let shares = state.inner.lock().unwrap().shares.clone();
    Json(json!({
        "ocs": { "meta": {"status": "ok", "statuscode": 200, "message": "OK"}, "data": shares }
    }))
    .into_response()
}

async fn create_share(State(state): State<MockState>, headers: HeaderMap, body: Bytes) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let form = String::from_utf8_lossy(&body);
    let mut path = String::new();
    for pair in form.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "path" {
                path = urlencoding_decode(v);
            }
        }
    }
    let mut inner = state.inner.lock().unwrap();
    let id = inner.next_share_id;
    inner.next_share_id += 1;
    let share = json!({
        "id": id,
        "path": path,
        "share_type": 3,
        "permissions": 1,
        "url": format!("https://cloud.example/s/{id}"),
        "token": format!("tok{id}")
    });
    inner.shares.push(share.clone());
    Json(json!({
        "ocs": { "meta": {"status": "ok", "statuscode": 200, "message": "OK"}, "data": share }
    }))
    .into_response()
}

async fn delete_share(
    State(state): State<MockState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    method: Method,
) -> Response {
    if method != Method::DELETE {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if !authorized(&headers) {
        return unauthorized();
    }
    let mut inner = state.inner.lock().unwrap();
    inner.shares.retain(|s| {
        s["id"].to_string().trim_matches('"') != id
            && s["id"] != json!(id.parse::<i64>().unwrap_or(-1))
    });
    Json(json!({
        "ocs": { "meta": {"status": "ok", "statuscode": 200, "message": "OK"}, "data": [] }
    }))
    .into_response()
}

async fn list_notes(State(state): State<MockState>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let inner = state.inner.lock().unwrap();
    if !inner.notes_installed {
        return StatusCode::NOT_FOUND.into_response();
    }
    let notes: Vec<Value> = inner.notes.values().cloned().collect();
    Json(notes).into_response()
}

async fn get_note(
    State(state): State<MockState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let inner = state.inner.lock().unwrap();
    if !inner.notes_installed {
        return StatusCode::NOT_FOUND.into_response();
    }
    match inner.notes.get(&id) {
        Some(note) => Json(note.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn create_note(
    State(state): State<MockState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let mut inner = state.inner.lock().unwrap();
    if !inner.notes_installed {
        return StatusCode::NOT_FOUND.into_response();
    }
    let id = inner.next_note_id;
    inner.next_note_id += 1;
    let note = json!({
        "id": id,
        "etag": format!("n{id}"),
        "title": body.get("title").and_then(Value::as_str).unwrap_or("Untitled"),
        "content": body.get("content").and_then(Value::as_str).unwrap_or(""),
        "category": body.get("category").and_then(Value::as_str).unwrap_or(""),
        "favorite": false,
        "modified": 2,
        "readonly": false
    });
    inner.notes.insert(id, note.clone());
    Json(note).into_response()
}

async fn update_note(
    State(state): State<MockState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let mut inner = state.inner.lock().unwrap();
    if !inner.notes_installed {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(note) = inner.notes.get_mut(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if let Some(title) = body.get("title") {
        note["title"] = title.clone();
    }
    if let Some(content) = body.get("content") {
        note["content"] = content.clone();
    }
    Json(note.clone()).into_response()
}

async fn delete_note(
    State(state): State<MockState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let mut inner = state.inner.lock().unwrap();
    if !inner.notes_installed {
        return StatusCode::NOT_FOUND.into_response();
    }
    inner.notes.remove(&id);
    StatusCode::NO_CONTENT.into_response()
}

async fn dav_fallback(
    State(state): State<MockState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let path = uri.path();
    if (path == "/remote.php/dav/" || path == "/remote.php/dav") && method.as_str() == "SEARCH" {
        return search_dav(&state, &body);
    }
    if let Some(rest) = path.strip_prefix("/remote.php/dav/files/alice") {
        return files_dav(&state, method, rest, &headers, &body);
    }
    if path.starts_with("/remote.php/dav/calendars/alice") {
        return calendars_dav(&state, method, path, &body);
    }
    if path.starts_with("/remote.php/dav/addressbooks/users/alice") {
        return contacts_dav(&state, method, path, &body);
    }
    StatusCode::NOT_FOUND.into_response()
}

fn files_dav(
    state: &MockState,
    method: Method,
    rest: &str,
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    let rel = decode_path(rest.trim_start_matches('/').trim_end_matches('/'));
    match method.as_str() {
        "PROPFIND" => propfind(state, &rel, headers),
        "GET" => {
            let inner = state.inner.lock().unwrap();
            match inner.files.get(&rel) {
                Some(file) if !file.is_dir => (
                    StatusCode::OK,
                    [("content-type", file.content_type.clone())],
                    file.content.clone(),
                )
                    .into_response(),
                Some(_) => StatusCode::METHOD_NOT_ALLOWED.into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
        "PUT" => {
            let mut inner = state.inner.lock().unwrap();
            inner.files.insert(
                rel,
                MockFile {
                    is_dir: false,
                    content: body.to_vec(),
                    content_type: "application/octet-stream".into(),
                },
            );
            StatusCode::CREATED.into_response()
        }
        "MKCOL" => {
            let mut inner = state.inner.lock().unwrap();
            if inner.files.contains_key(&rel) {
                return StatusCode::METHOD_NOT_ALLOWED.into_response();
            }
            inner.files.insert(
                rel,
                MockFile {
                    is_dir: true,
                    content: Vec::new(),
                    content_type: "httpd/unix-directory".into(),
                },
            );
            StatusCode::CREATED.into_response()
        }
        "MOVE" => {
            let dest = headers
                .get("destination")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let dest_rel = dest
                .split("/remote.php/dav/files/alice/")
                .nth(1)
                .map(decode_path)
                .unwrap_or_default();
            let mut inner = state.inner.lock().unwrap();
            if let Some(file) = inner.files.remove(&rel) {
                inner.files.insert(dest_rel, file);
                StatusCode::CREATED.into_response()
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        }
        "DELETE" => {
            let mut inner = state.inner.lock().unwrap();
            inner.files.remove(&rel);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn propfind(state: &MockState, rel: &str, headers: &HeaderMap) -> Response {
    let depth = headers
        .get("depth")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("1");
    let inner = state.inner.lock().unwrap();
    if !inner.files.contains_key(rel) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mut entries = vec![rel.to_string()];
    if depth != "0" {
        let prefix = if rel.is_empty() {
            String::new()
        } else {
            format!("{rel}/")
        };
        for key in inner.files.keys() {
            if key == rel {
                continue;
            }
            if rel.is_empty() {
                if !key.contains('/') {
                    entries.push(key.clone());
                }
            } else if let Some(rest) = key.strip_prefix(&prefix) {
                if !rest.contains('/') {
                    entries.push(key.clone());
                }
            }
        }
    }
    let mut xml = String::from(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">"#,
    );
    for key in entries {
        let file = inner.files.get(&key).unwrap();
        let href = if key.is_empty() {
            "/remote.php/dav/files/alice/".to_string()
        } else if file.is_dir {
            format!("/remote.php/dav/files/alice/{key}/")
        } else {
            format!("/remote.php/dav/files/alice/{key}")
        };
        let name = if key.is_empty() {
            "alice".to_string()
        } else {
            key.rsplit('/').next().unwrap_or(&key).to_string()
        };
        xml.push_str("<d:response>");
        xml.push_str(&format!("<d:href>{href}</d:href>"));
        xml.push_str("<d:propstat><d:prop>");
        xml.push_str(&format!("<d:displayname>{name}</d:displayname>"));
        if file.is_dir {
            xml.push_str("<d:resourcetype><d:collection/></d:resourcetype>");
        } else {
            xml.push_str("<d:resourcetype/>");
            xml.push_str(&format!(
                "<d:getcontenttype>{}</d:getcontenttype>",
                file.content_type
            ));
            xml.push_str(&format!(
                "<d:getcontentlength>{}</d:getcontentlength>",
                file.content.len()
            ));
        }
        xml.push_str(&format!("<oc:size>{}</oc:size>", file.content.len()));
        xml.push_str("</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
    }
    xml.push_str("</d:multistatus>");
    (
        StatusCode::MULTI_STATUS,
        [("content-type", "application/xml")],
        xml,
    )
        .into_response()
}

fn search_dav(state: &MockState, body: &Bytes) -> Response {
    let xml_in = String::from_utf8_lossy(body);
    let query = xml_in
        .split("<d:literal>")
        .nth(1)
        .and_then(|s| s.split("</d:literal>").next())
        .unwrap_or("")
        .trim_matches('%')
        .to_ascii_lowercase();
    let inner = state.inner.lock().unwrap();
    let mut xml = String::from(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">"#,
    );
    for (key, file) in inner.files.iter() {
        if key.is_empty() || file.is_dir {
            continue;
        }
        let name = key.rsplit('/').next().unwrap_or(key);
        if name.to_ascii_lowercase().contains(&query) {
            xml.push_str("<d:response>");
            xml.push_str(&format!(
                "<d:href>/remote.php/dav/files/alice/{key}</d:href>"
            ));
            xml.push_str("<d:propstat><d:prop>");
            xml.push_str(&format!("<d:displayname>{name}</d:displayname>"));
            xml.push_str("<d:resourcetype/>");
            xml.push_str("</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
        }
    }
    xml.push_str("</d:multistatus>");
    (
        StatusCode::MULTI_STATUS,
        [("content-type", "application/xml")],
        xml,
    )
        .into_response()
}

fn calendars_dav(state: &MockState, method: Method, path: &str, _body: &Bytes) -> Response {
    if !state.inner.lock().unwrap().calendars_installed {
        return StatusCode::NOT_FOUND.into_response();
    }
    if method.as_str() == "PROPFIND" {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/remote.php/dav/calendars/alice/</d:href>
    <d:propstat><d:prop><d:displayname>alice</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/calendars/alice/personal/</d:href>
    <d:propstat><d:prop><d:displayname>Personal</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
</d:multistatus>"#;
        return (
            StatusCode::MULTI_STATUS,
            [("content-type", "application/xml")],
            xml,
        )
            .into_response();
    }
    if method.as_str() == "REPORT" {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:response>
    <d:href>/remote.php/dav/calendars/alice/personal/standup.ics</d:href>
    <d:propstat>
      <d:prop>
        <c:calendar-data>BEGIN:VCALENDAR
BEGIN:VEVENT
UID:evt-1
SUMMARY:Standup
DTSTART:20260102T150000Z
DTEND:20260102T153000Z
LOCATION:Meet
END:VEVENT
END:VCALENDAR</c:calendar-data>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;
        let _ = path;
        return (
            StatusCode::MULTI_STATUS,
            [("content-type", "application/xml")],
            xml,
        )
            .into_response();
    }
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

fn contacts_dav(state: &MockState, method: Method, _path: &str, _body: &Bytes) -> Response {
    if !state.inner.lock().unwrap().contacts_installed {
        return StatusCode::NOT_FOUND.into_response();
    }
    if method.as_str() == "PROPFIND" {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/remote.php/dav/addressbooks/users/alice/</d:href>
    <d:propstat><d:prop><d:displayname>alice</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/addressbooks/users/alice/contacts/</d:href>
    <d:propstat><d:prop><d:displayname>Contacts</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
</d:multistatus>"#;
        return (
            StatusCode::MULTI_STATUS,
            [("content-type", "application/xml")],
            xml,
        )
            .into_response();
    }
    if method.as_str() == "REPORT" {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
  <d:response>
    <d:href>/remote.php/dav/addressbooks/users/alice/contacts/bob.vcf</d:href>
    <d:propstat>
      <d:prop>
        <c:address-data>BEGIN:VCARD
VERSION:3.0
UID:bob-1
FN:Bob Builder
EMAIL:bob@example.com
TEL:555-0100
END:VCARD</c:address-data>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;
        return (
            StatusCode::MULTI_STATUS,
            [("content-type", "application/xml")],
            xml,
        )
            .into_response();
    }
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

fn decode_path(path: &str) -> String {
    grok_nextcloud::guardrails::decode_href_path(path)
}

fn urlencoding_decode(value: &str) -> String {
    grok_nextcloud::guardrails::decode_href_path(&value.replace('+', " "))
}
