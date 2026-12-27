use reqwest::Method;
use serde::{Deserialize, Serialize};

use super::client::{status_error, NextcloudClient};
use crate::error::{AppError, Result};

const NOTES_BASE: &str = "/index.php/apps/notes/api/v1/notes";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    #[serde(default)]
    pub etag: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub modified: i64,
    #[serde(default)]
    pub readonly: bool,
}

#[derive(Debug, Serialize)]
struct NoteWrite<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    favorite: Option<bool>,
}

impl NextcloudClient {
    pub async fn list_notes(&self, category: Option<&str>) -> Result<Vec<Note>> {
        let mut path = format!("{NOTES_BASE}?exclude=content");
        if let Some(category) = category.filter(|s| !s.is_empty()) {
            path.push_str("&category=");
            path.push_str(&crate::guardrails::encode_dav_path(category));
        }
        self.notes_json(Method::GET, &path, None::<&()>).await
    }

    pub async fn get_note(&self, id: i64) -> Result<Note> {
        self.notes_json(Method::GET, &format!("{NOTES_BASE}/{id}"), None::<&()>)
            .await
    }

    pub async fn create_note(
        &self,
        title: Option<&str>,
        content: Option<&str>,
        category: Option<&str>,
    ) -> Result<Note> {
        let body = NoteWrite {
            title,
            content,
            category,
            favorite: None,
        };
        self.notes_json(Method::POST, NOTES_BASE, Some(&body)).await
    }

    pub async fn update_note(
        &self,
        id: i64,
        title: Option<&str>,
        content: Option<&str>,
        category: Option<&str>,
        favorite: Option<bool>,
    ) -> Result<Note> {
        let body = NoteWrite {
            title,
            content,
            category,
            favorite,
        };
        self.notes_json(Method::PUT, &format!("{NOTES_BASE}/{id}"), Some(&body))
            .await
    }

    pub async fn delete_note(&self, id: i64) -> Result<()> {
        let _: serde_json::Value = self
            .notes_json(Method::DELETE, &format!("{NOTES_BASE}/{id}"), None::<&()>)
            .await
            .or_else(|err| {
                if err.to_string().contains("HTTP 204") {
                    Ok(serde_json::Value::Null)
                } else {
                    Err(err)
                }
            })?;
        Ok(())
    }

    async fn notes_json<T, B>(&self, method: Method, path: &str, body: Option<&B>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
        B: Serialize,
    {
        let url = self.url(path);
        let mut builder = self
            .request(method, &url)
            .await?
            .header("Accept", "application/json");
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let response = self.send(builder).await?;
        let status = response.status();
        if status.as_u16() == 404 {
            return Err(AppError::NotesUnavailable);
        }
        if status.as_u16() == 204 {
            return serde_json::from_value(serde_json::Value::Null)
                .or_else(|_| serde_json::from_str("null").map_err(Into::into));
        }
        if !status.is_success() {
            return Err(status_error(status, response).await);
        }
        let text = response.text().await?;
        if text.trim().is_empty() {
            return serde_json::from_str("null").map_err(Into::into);
        }
        serde_json::from_str(&text).map_err(|err| {
            AppError::nextcloud(format!("failed to parse Notes API response: {err}"))
        })
    }
}

pub fn parse_notes_list(raw: &str) -> Result<Vec<Note>> {
    serde_json::from_str(raw)
        .map_err(|err| AppError::nextcloud(format!("invalid notes JSON: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_notes_payload() {
        let raw = r#"[
            {"id": 1, "etag": "abc", "title": "Todo", "content": "Buy milk", "category": "", "favorite": false, "modified": 1700000000, "readonly": false}
        ]"#;
        let notes = parse_notes_list(raw).unwrap();
        assert_eq!(notes[0].title, "Todo");
        assert_eq!(notes[0].id, 1);
    }
}
