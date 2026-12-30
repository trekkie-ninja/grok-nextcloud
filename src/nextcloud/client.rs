use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};

use crate::config::AppConfig;
use crate::error::{AppError, Result};

#[derive(Clone)]
pub struct NextcloudClient {
    http: Client,
    base_url: String,
    username: String,
    password: String,
}

impl std::fmt::Debug for NextcloudClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NextcloudClient")
            .field("base_url", &self.base_url)
            .field("username", &self.username)
            .field("password", &"[redacted]")
            .finish()
    }
}

impl NextcloudClient {
    pub fn new(config: &AppConfig) -> Result<Self> {
        let http = Client::builder()
            .user_agent(format!("grok-nextcloud/{}", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()?;
        Ok(Self {
            http,
            base_url: config.nextcloud_url.clone(),
            username: config.username.clone(),
            password: config.app_password.clone(),
        })
    }

    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    pub fn files_root(&self) -> String {
        format!("/remote.php/dav/files/{}", encode_user(&self.username))
    }

    pub fn files_url(&self, relative: &str) -> String {
        if relative.is_empty() {
            self.url(&format!("{}/", self.files_root()))
        } else {
            self.url(&format!(
                "{}/{}",
                self.files_root(),
                crate::guardrails::encode_dav_path(relative)
            ))
        }
    }

    pub async fn request(&self, method: Method, url: &str) -> Result<RequestBuilder> {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, self.basic_auth_header()?);
        Ok(self.http.request(method, url).headers(headers))
    }

    pub async fn send(&self, builder: RequestBuilder) -> Result<Response> {
        let response = builder.send().await?;
        Ok(response)
    }

    pub async fn send_checked(&self, builder: RequestBuilder) -> Result<Response> {
        let response = self.send(builder).await?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 207 {
            Ok(response)
        } else {
            Err(status_error(status, response).await)
        }
    }

    fn basic_auth_header(&self) -> Result<HeaderValue> {
        let raw = format!("{}:{}", self.username, self.password);
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, raw);
        HeaderValue::from_str(&format!("Basic {encoded}"))
            .map_err(|_| AppError::nextcloud("failed to build authorization header"))
    }
}

pub async fn status_error(status: StatusCode, response: Response) -> AppError {
    let body = response.text().await.unwrap_or_default();
    let snippet = truncate(&body, 240);
    if snippet.is_empty() {
        AppError::nextcloud(format!("HTTP {status}"))
    } else {
        AppError::nextcloud(format!("HTTP {status}: {snippet}"))
    }
}

fn encode_user(username: &str) -> String {
    crate::guardrails::encode_dav_path(username)
}

fn truncate(value: &str, max: usize) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.len() <= max {
        collapsed
    } else {
        format!("{}…", &collapsed[..max])
    }
}

pub fn ocs_headers(builder: RequestBuilder) -> RequestBuilder {
    builder
        .header("OCS-APIRequest", "true")
        .header("Accept", "application/json")
}
