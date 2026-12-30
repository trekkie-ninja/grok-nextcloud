use crate::error::{AppError, Result};

pub const MUTATING_TOOLS: &[&str] = &[
    "upload_file",
    "create_folder",
    "move_file",
    "delete_file",
    "create_share",
    "delete_share",
    "create_note",
    "update_note",
    "delete_note",
];

#[derive(Debug, Clone)]
pub struct Guardrails {
    pub read_only: bool,
    pub allow_paths: Vec<String>,
}

impl Guardrails {
    pub fn new(read_only: bool, allow_paths: Vec<String>) -> Self {
        Self {
            read_only,
            allow_paths: allow_paths
                .into_iter()
                .filter_map(|p| normalize_dav_path(&p).ok())
                .collect(),
        }
    }

    pub fn check_tool(&self, name: &str) -> Result<()> {
        if self.read_only && MUTATING_TOOLS.contains(&name) {
            return Err(AppError::guardrail(format!(
                "`{name}` is blocked because grok-nextcloud is running in read-only mode"
            )));
        }
        Ok(())
    }

    pub fn check_path(&self, path: &str) -> Result<String> {
        let normalized = normalize_dav_path(path)?;
        if self.allow_paths.is_empty() {
            return Ok(normalized);
        }
        let allowed = self.allow_paths.iter().any(|prefix| {
            normalized == *prefix
                || normalized.starts_with(&format!("{prefix}/"))
                || prefix.is_empty()
        });
        if !allowed {
            return Err(AppError::guardrail(format!(
                "path `{normalized}` is outside the configured --allow-path prefixes"
            )));
        }
        Ok(normalized)
    }
}

/// Normalize a user-supplied WebDAV path relative to the user's files root.
///
/// Rejects null bytes, `..` traversal, Windows separators, and absolute escapes.
pub fn normalize_dav_path(path: &str) -> Result<String> {
    if path.contains('\0') {
        return Err(AppError::guardrail(
            "path contains a null byte and was rejected",
        ));
    }
    if path.contains('\\') {
        return Err(AppError::guardrail(
            "path contains a backslash and was rejected",
        ));
    }

    let trimmed = path.trim();
    let without_scheme = trimmed
        .strip_prefix("webdav://")
        .or_else(|| trimmed.strip_prefix("nc://"))
        .unwrap_or(trimmed);

    let mut parts = Vec::new();
    for raw in without_scheme.split('/') {
        if raw.is_empty() || raw == "." {
            continue;
        }
        if raw == ".." {
            return Err(AppError::guardrail("path traversal (`..`) is not allowed"));
        }
        if raw.contains('\0') {
            return Err(AppError::guardrail(
                "path contains a null byte and was rejected",
            ));
        }
        parts.push(raw);
    }
    Ok(parts.join("/"))
}

pub fn encode_dav_path(path: &str) -> String {
    path.split('/')
        .filter(|part| !part.is_empty())
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_segment(segment: &str) -> String {
    let mut out = String::new();
    for byte in segment.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn decode_href_path(href: &str) -> String {
    percent_decode(href)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn from_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_parent_segments() {
        let err = normalize_dav_path("../etc/passwd").unwrap_err();
        assert!(err.to_string().contains("traversal"));
        let err = normalize_dav_path("Documents/../../secret").unwrap_err();
        assert!(err.to_string().contains("traversal"));
    }

    #[test]
    fn rejects_null_bytes() {
        let err = normalize_dav_path("notes/\0/secret").unwrap_err();
        assert!(err.to_string().contains("null"));
    }

    #[test]
    fn normalizes_relative_paths() {
        assert_eq!(
            normalize_dav_path("/Documents/./notes.md").unwrap(),
            "Documents/notes.md"
        );
        assert_eq!(normalize_dav_path("").unwrap(), "");
        assert_eq!(normalize_dav_path("/").unwrap(), "");
    }

    #[test]
    fn allow_path_prefix_enforced() {
        let rails = Guardrails::new(false, vec!["Documents".into()]);
        assert_eq!(
            rails.check_path("Documents/a.txt").unwrap(),
            "Documents/a.txt"
        );
        assert!(rails.check_path("Photos/a.txt").is_err());
        assert!(rails.check_path("Documents").is_ok());
    }

    #[test]
    fn read_only_blocks_mutating_tools() {
        let rails = Guardrails::new(true, vec![]);
        assert!(rails.check_tool("upload_file").is_err());
        assert!(rails.check_tool("list_files").is_ok());
        assert!(rails.check_tool("delete_note").is_err());
    }

    #[test]
    fn encodes_path_segments() {
        assert_eq!(encode_dav_path("My Docs/a b.txt"), "My%20Docs/a%20b.txt");
    }
}
