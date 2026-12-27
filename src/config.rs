use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

pub const PRODUCT_NAME: &str = "grok-nextcloud";
pub const DEFAULT_BIND: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 17375;
pub const DEFAULT_MAX_TEXT_BYTES: u64 = 1_048_576;
pub const DEFAULT_MAX_DOWNLOAD_BYTES: u64 = 5_242_880;

const CONFIG_FILE: &str = "config.toml";
const TOKEN_FILE: &str = "mcp_token";

#[derive(Clone)]
pub struct AppConfig {
    pub nextcloud_url: String,
    pub username: String,
    pub app_password: String,
    pub read_only: bool,
    pub allow_paths: Vec<String>,
    pub bind: String,
    pub port: u16,
    pub max_text_bytes: u64,
    pub max_download_bytes: u64,
    pub config_dir: PathBuf,
    pub config_path: PathBuf,
    pub token_path: PathBuf,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig")
            .field("nextcloud_url", &self.nextcloud_url)
            .field("username", &self.username)
            .field("app_password", &"[redacted]")
            .field("read_only", &self.read_only)
            .field("allow_paths", &self.allow_paths)
            .field("bind", &self.bind)
            .field("port", &self.port)
            .field("max_text_bytes", &self.max_text_bytes)
            .field("max_download_bytes", &self.max_download_bytes)
            .field("config_dir", &self.config_dir)
            .field("config_path", &self.config_path)
            .field("token_path", &self.token_path)
            .finish()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nextcloud_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app_password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    allow_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_text_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_download_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct ConfigOverrides {
    pub nextcloud_url: Option<String>,
    pub username: Option<String>,
    pub app_password: Option<String>,
    pub read_only: Option<bool>,
    pub allow_paths: Vec<String>,
    pub bind: Option<String>,
    pub port: Option<u16>,
}

pub fn config_dir() -> Result<PathBuf> {
    if let Ok(home) = env::var("GROK_NEXTCLOUD_HOME") {
        if !home.trim().is_empty() {
            return Ok(PathBuf::from(home));
        }
    }

    if cfg!(windows) {
        if let Ok(appdata) = env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return Ok(PathBuf::from(appdata).join(PRODUCT_NAME));
            }
        }
        let home = env::var("USERPROFILE")
            .map_err(|_| AppError::Config("could not determine Windows config directory".into()))?;
        return Ok(PathBuf::from(home)
            .join("AppData")
            .join("Roaming")
            .join(PRODUCT_NAME));
    }

    if cfg!(target_os = "macos") {
        let home = env::var("HOME").map_err(|_| AppError::Config("HOME is not set".into()))?;
        return Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join(PRODUCT_NAME));
    }

    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return Ok(PathBuf::from(xdg).join(PRODUCT_NAME));
        }
    }
    let home = env::var("HOME").map_err(|_| AppError::Config("HOME is not set".into()))?;
    Ok(PathBuf::from(home).join(".config").join(PRODUCT_NAME))
}

pub fn config_file_path() -> Result<PathBuf> {
    Ok(config_dir()?.join(CONFIG_FILE))
}

pub fn token_file_path() -> Result<PathBuf> {
    Ok(config_dir()?.join(TOKEN_FILE))
}

pub fn ensure_config_dir() -> Result<PathBuf> {
    let dir = config_dir()?;
    fs::create_dir_all(&dir)?;
    restrict_dir_permissions(&dir)?;
    Ok(dir)
}

pub fn load_config(overrides: &ConfigOverrides) -> Result<AppConfig> {
    let dir = config_dir()?;
    let config_path = dir.join(CONFIG_FILE);
    let token_path = dir.join(TOKEN_FILE);
    let file = read_file_config(&config_path)?;

    let nextcloud_url = first_nonempty([
        overrides.nextcloud_url.clone(),
        env_nonempty("NEXTCLOUD_URL"),
        file.nextcloud_url.clone(),
    ])
    .ok_or_else(|| {
        AppError::Config(
            "Nextcloud URL is missing. Set NEXTCLOUD_URL or run `grok-nextcloud init`.".into(),
        )
    })?;

    let username = first_nonempty([
        overrides.username.clone(),
        env_nonempty("NEXTCLOUD_USERNAME"),
        file.username.clone(),
    ])
    .ok_or_else(|| {
        AppError::Config(
            "Nextcloud username is missing. Set NEXTCLOUD_USERNAME or run `grok-nextcloud init`."
                .into(),
        )
    })?;

    let app_password = first_nonempty([
        overrides.app_password.clone(),
        env_nonempty("NEXTCLOUD_APP_PASSWORD"),
        file.app_password.clone(),
    ])
    .ok_or_else(|| {
        AppError::Config(
            "Nextcloud app password is missing. Set NEXTCLOUD_APP_PASSWORD or run `grok-nextcloud init`."
                .into(),
        )
    })?;

    let read_only = overrides
        .read_only
        .or_else(|| env_flag("GROK_NEXTCLOUD_READ_ONLY"))
        .or(file.read_only)
        .unwrap_or(false);

    let mut allow_paths = if !overrides.allow_paths.is_empty() {
        overrides.allow_paths.clone()
    } else if let Some(raw) = env_nonempty("GROK_NEXTCLOUD_ALLOW_PATH") {
        raw.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        file.allow_paths.clone()
    };
    allow_paths = allow_paths
        .into_iter()
        .map(|p| p.trim().trim_matches('/').to_string())
        .filter(|p| !p.is_empty())
        .collect();

    let bind = first_nonempty([
        overrides.bind.clone(),
        env_nonempty("GROK_NEXTCLOUD_BIND"),
        file.bind.clone(),
    ])
    .unwrap_or_else(|| DEFAULT_BIND.to_string());

    let port = overrides
        .port
        .or_else(|| {
            env::var("GROK_NEXTCLOUD_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
        })
        .or(file.port)
        .unwrap_or(DEFAULT_PORT);

    Ok(AppConfig {
        nextcloud_url: normalize_base_url(&nextcloud_url)?,
        username,
        app_password,
        read_only,
        allow_paths,
        bind,
        port,
        max_text_bytes: file.max_text_bytes.unwrap_or(DEFAULT_MAX_TEXT_BYTES),
        max_download_bytes: file
            .max_download_bytes
            .unwrap_or(DEFAULT_MAX_DOWNLOAD_BYTES),
        config_dir: dir,
        config_path,
        token_path,
    })
}

pub fn save_file_config(
    nextcloud_url: &str,
    username: &str,
    app_password: &str,
    read_only: bool,
) -> Result<PathBuf> {
    let dir = ensure_config_dir()?;
    let path = dir.join(CONFIG_FILE);
    let file = FileConfig {
        nextcloud_url: Some(normalize_base_url(nextcloud_url)?),
        username: Some(username.to_string()),
        app_password: Some(app_password.to_string()),
        read_only: Some(read_only),
        allow_paths: Vec::new(),
        bind: Some(DEFAULT_BIND.to_string()),
        port: Some(DEFAULT_PORT),
        max_text_bytes: Some(DEFAULT_MAX_TEXT_BYTES),
        max_download_bytes: Some(DEFAULT_MAX_DOWNLOAD_BYTES),
    };
    let serialized = toml::to_string_pretty(&file)
        .map_err(|err| AppError::Config(format!("failed to serialize config: {err}")))?;
    write_restricted(&path, serialized.as_bytes())?;
    Ok(path)
}

pub fn load_or_create_mcp_token() -> Result<String> {
    if let Some(token) = env_nonempty("GROK_NEXTCLOUD_MCP_TOKEN") {
        return Ok(token);
    }
    let dir = ensure_config_dir()?;
    let path = dir.join(TOKEN_FILE);
    if path.exists() {
        let token = fs::read_to_string(&path)?.trim().to_string();
        if token.is_empty() {
            return Err(AppError::Config("MCP token file is empty".into()));
        }
        restrict_file_permissions(&path)?;
        return Ok(token);
    }
    let token = generate_bearer_token();
    write_restricted(&path, format!("{token}\n").as_bytes())?;
    Ok(token)
}

pub fn generate_bearer_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, bytes)
}

pub fn tokens_equal(expected: &str, actual: &str) -> bool {
    use subtle::ConstantTimeEq;
    if expected.len() != actual.len() {
        return false;
    }
    expected.as_bytes().ct_eq(actual.as_bytes()).into()
}

pub fn extract_bearer_token(header: Option<&str>) -> Option<String> {
    let header = header?.trim();
    let mut parts = header.splitn(2, char::is_whitespace);
    let scheme = parts.next()?;
    let token = parts.next()?.trim();
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() {
        Some(token.to_string())
    } else {
        None
    }
}

pub fn normalize_base_url(url: &str) -> Result<String> {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::Config("Nextcloud URL is empty".into()));
    }
    let parsed = url::Url::parse(trimmed)?;
    match parsed.scheme() {
        "http" | "https" => Ok(trimmed.to_string()),
        other => Err(AppError::Config(format!(
            "Nextcloud URL must use http or https, got {other}"
        ))),
    }
}

fn read_file_config(path: &Path) -> Result<FileConfig> {
    if !path.exists() {
        return Ok(FileConfig::default());
    }
    let raw = fs::read_to_string(path)?;
    toml::from_str(&raw).map_err(|err| AppError::Config(format!("invalid config file: {err}")))
}

fn env_nonempty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_flag(key: &str) -> Option<bool> {
    env_nonempty(key)
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

fn first_nonempty(values: [Option<String>; 3]) -> Option<String> {
    values.into_iter().flatten().find(|v| !v.trim().is_empty())
}

fn write_restricted(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        restrict_dir_permissions(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    restrict_file_permissions(path)?;
    Ok(())
}

fn restrict_file_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn restrict_dir_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

pub fn prompt_line(label: &str, default: Option<&str>) -> io::Result<String> {
    let mut stdout = io::stdout();
    match default {
        Some(value) if !value.is_empty() => write!(stdout, "{label} [{value}]: ")?,
        _ => write!(stdout, "{label}: ")?,
    }
    stdout.flush()?;
    let mut buf = String::new();
    io::stdin().read_line(&mut buf)?;
    let trimmed = buf.trim();
    if trimmed.is_empty() {
        Ok(default.unwrap_or("").to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_password_in_debug() {
        let cfg = AppConfig {
            nextcloud_url: "https://cloud.example".into(),
            username: "alice".into(),
            app_password: "super-secret".into(),
            read_only: false,
            allow_paths: vec![],
            bind: DEFAULT_BIND.into(),
            port: DEFAULT_PORT,
            max_text_bytes: DEFAULT_MAX_TEXT_BYTES,
            max_download_bytes: DEFAULT_MAX_DOWNLOAD_BYTES,
            config_dir: PathBuf::from("/tmp"),
            config_path: PathBuf::from("/tmp/config.toml"),
            token_path: PathBuf::from("/tmp/mcp_token"),
        };
        let debug = format!("{cfg:?}");
        assert!(!debug.contains("super-secret"));
        assert!(debug.contains("[redacted]"));
    }

    #[test]
    fn bearer_token_is_url_safe() {
        let token = generate_bearer_token();
        assert!(token.len() >= 40);
        assert!(token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn extracts_bearer_header() {
        assert_eq!(
            extract_bearer_token(Some("Bearer abc_123")),
            Some("abc_123".into())
        );
        assert_eq!(extract_bearer_token(Some("Basic abc")), None);
    }

    #[test]
    fn constant_time_token_compare() {
        assert!(tokens_equal("same-token", "same-token"));
        assert!(!tokens_equal("same-token", "other-token"));
        assert!(!tokens_equal("short", "longer"));
    }
}
