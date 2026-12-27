use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::client::{ocs_headers, status_error, NextcloudClient};
use crate::error::{AppError, Result};

#[derive(Debug, Clone, Serialize)]
pub struct ServerStatus {
    pub version: String,
    pub version_string: String,
    pub user_id: String,
    pub display_name: String,
    pub email: Option<String>,
    pub quota: QuotaInfo,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct QuotaInfo {
    pub free: Option<i64>,
    pub used: Option<i64>,
    pub total: Option<i64>,
    pub relative: Option<f64>,
    pub quota: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub provider: String,
    pub title: String,
    pub subline: Option<String>,
    pub resource_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShareInfo {
    pub id: String,
    pub path: Option<String>,
    pub share_type: Option<i64>,
    pub permissions: Option<i64>,
    pub url: Option<String>,
    pub token: Option<String>,
    pub expiration: Option<String>,
    pub share_with: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OcsEnvelope {
    ocs: OcsBody,
}

#[derive(Debug, Deserialize)]
struct OcsBody {
    meta: OcsMeta,
    data: Value,
}

#[derive(Debug, Deserialize)]
struct OcsMeta {
    #[serde(default)]
    status: String,
    #[serde(default)]
    statuscode: i64,
    #[serde(default)]
    message: String,
}

impl NextcloudClient {
    pub async fn server_status(&self) -> Result<ServerStatus> {
        let caps = self
            .ocs_get("/ocs/v2.php/cloud/capabilities?format=json")
            .await?;
        let user = self
            .ocs_get(&format!(
                "/ocs/v2.php/cloud/users/{}?format=json",
                urlencoding_minimal(self.username())
            ))
            .await?;

        let version = caps
            .pointer("/version/string")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let display_name = user
            .get("displayname")
            .or_else(|| user.get("display-name"))
            .and_then(Value::as_str)
            .unwrap_or(self.username())
            .to_string();
        let email = user
            .get("email")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let quota_val = user.get("quota").cloned().unwrap_or(Value::Null);
        Ok(ServerStatus {
            version: version.clone(),
            version_string: version,
            user_id: user
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(self.username())
                .to_string(),
            display_name,
            email,
            quota: QuotaInfo {
                free: json_i64(quota_val.get("free")),
                used: json_i64(quota_val.get("used")),
                total: json_i64(quota_val.get("total")),
                relative: quota_val.get("relative").and_then(Value::as_f64),
                quota: json_i64(quota_val.get("quota")),
            },
        })
    }

    pub async fn unified_search(
        &self,
        term: &str,
        providers: Option<Vec<String>>,
        limit: u32,
    ) -> Result<Vec<SearchHit>> {
        let provider_ids = if let Some(ids) = providers.filter(|v| !v.is_empty()) {
            ids
        } else {
            let data = self
                .ocs_get("/ocs/v2.php/search/providers?format=json")
                .await?;
            data.as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            item.get("id").and_then(Value::as_str).map(str::to_string)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };

        let mut hits = Vec::new();
        for provider in provider_ids {
            let path = format!(
                "/ocs/v2.php/search/providers/{}/search?term={}&limit={}&format=json",
                urlencoding_minimal(&provider),
                urlencoding_minimal(term),
                limit
            );
            match self.ocs_get(&path).await {
                Ok(data) => {
                    if let Some(entries) = data.get("entries").and_then(Value::as_array) {
                        for entry in entries {
                            hits.push(SearchHit {
                                provider: provider.clone(),
                                title: entry
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                subline: entry
                                    .get("subline")
                                    .and_then(Value::as_str)
                                    .map(ToOwned::to_owned),
                                resource_url: entry
                                    .get("resourceUrl")
                                    .and_then(Value::as_str)
                                    .map(ToOwned::to_owned),
                            });
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!(provider, error = %err, "unified search provider failed");
                }
            }
        }
        Ok(hits)
    }

    pub async fn list_shares(&self, path: Option<&str>) -> Result<Vec<ShareInfo>> {
        let mut url = "/ocs/v2.php/apps/files_sharing/api/v1/shares?format=json".to_string();
        if let Some(path) = path {
            url.push_str("&path=/");
            url.push_str(&urlencoding_minimal(path));
        }
        let data = self.ocs_get(&url).await?;
        Ok(parse_shares(&data))
    }

    pub async fn create_share(
        &self,
        path: &str,
        password: Option<&str>,
        expire_date: Option<&str>,
        permissions: Option<i64>,
    ) -> Result<ShareInfo> {
        let mut form = vec![
            ("path".to_string(), format!("/{path}")),
            ("shareType".to_string(), "3".to_string()),
            (
                "permissions".to_string(),
                permissions.unwrap_or(1).to_string(),
            ),
        ];
        if let Some(password) = password.filter(|s| !s.is_empty()) {
            form.push(("password".to_string(), password.to_string()));
        }
        if let Some(expire) = expire_date.filter(|s| !s.is_empty()) {
            form.push(("expireDate".to_string(), expire.to_string()));
        }
        let data = self
            .ocs_form(
                Method::POST,
                "/ocs/v2.php/apps/files_sharing/api/v1/shares?format=json",
                &form,
            )
            .await?;
        parse_shares(&Value::Array(vec![data]))
            .into_iter()
            .next()
            .ok_or_else(|| AppError::nextcloud("share created but response was empty"))
    }

    pub async fn delete_share(&self, share_id: &str) -> Result<()> {
        let path = format!(
            "/ocs/v2.php/apps/files_sharing/api/v1/shares/{}?format=json",
            urlencoding_minimal(share_id)
        );
        self.ocs_send(Method::DELETE, &path, None).await?;
        Ok(())
    }

    async fn ocs_get(&self, path: &str) -> Result<Value> {
        self.ocs_send(Method::GET, path, None).await
    }

    async fn ocs_form(
        &self,
        method: Method,
        path: &str,
        form: &[(String, String)],
    ) -> Result<Value> {
        self.ocs_send(method, path, Some(form)).await
    }

    async fn ocs_send(
        &self,
        method: Method,
        path: &str,
        form: Option<&[(String, String)]>,
    ) -> Result<Value> {
        let url = self.url(path);
        let mut builder = ocs_headers(self.request(method, &url).await?);
        if let Some(form) = form {
            builder = builder.form(form);
        }
        let response = self.send(builder).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_error(status, response).await);
        }
        let envelope: OcsEnvelope = response.json().await?;
        parse_ocs(envelope)
    }
}

fn parse_ocs(envelope: OcsEnvelope) -> Result<Value> {
    let code = envelope.ocs.meta.statuscode;
    if code == 100 || code == 200 || envelope.ocs.meta.status.eq_ignore_ascii_case("ok") {
        Ok(envelope.ocs.data)
    } else {
        Err(AppError::nextcloud(format!(
            "OCS error {code}: {}",
            envelope.ocs.meta.message
        )))
    }
}

pub fn parse_ocs_json(raw: &str) -> Result<Value> {
    let envelope: OcsEnvelope = serde_json::from_str(raw)?;
    parse_ocs(envelope)
}

fn parse_shares(data: &Value) -> Vec<ShareInfo> {
    let items = if let Some(arr) = data.as_array() {
        arr.clone()
    } else if data.is_object() {
        vec![data.clone()]
    } else {
        Vec::new()
    };
    items
        .into_iter()
        .map(|item| ShareInfo {
            id: json_string(item.get("id")).unwrap_or_default(),
            path: json_string(item.get("path")),
            share_type: json_i64(item.get("share_type").or_else(|| item.get("shareType"))),
            permissions: json_i64(item.get("permissions")),
            url: json_string(item.get("url")),
            token: json_string(item.get("token")),
            expiration: json_string(item.get("expiration")),
            share_with: json_string(item.get("share_with").or_else(|| item.get("shareWith"))),
        })
        .collect()
}

fn json_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn json_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn urlencoding_minimal(value: &str) -> String {
    crate::guardrails::encode_dav_path(value).replace("%2F", "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ocs_user_payload() {
        let raw = r#"{
            "ocs": {
                "meta": {"status": "ok", "statuscode": 100, "message": "OK"},
                "data": {
                    "id": "alice",
                    "displayname": "Alice A.",
                    "quota": {"free": 10, "used": 5, "total": 15, "relative": 33.3, "quota": 15}
                }
            }
        }"#;
        let data = parse_ocs_json(raw).unwrap();
        assert_eq!(data["displayname"], "Alice A.");
        assert_eq!(data["quota"]["used"], 5);
    }

    #[test]
    fn rejects_ocs_failure() {
        let raw = r#"{
            "ocs": {
                "meta": {"status": "failure", "statuscode": 404, "message": "missing"},
                "data": []
            }
        }"#;
        assert!(parse_ocs_json(raw).is_err());
    }
}
