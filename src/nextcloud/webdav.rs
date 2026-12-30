use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::Method;
use serde::Serialize;

use super::client::{status_error, NextcloudClient};
use crate::error::{AppError, Result};
use crate::guardrails::decode_href_path;

const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<d:propfind xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns">
  <d:prop>
    <d:displayname/>
    <d:getlastmodified/>
    <d:getcontentlength/>
    <d:getcontenttype/>
    <d:getetag/>
    <d:resourcetype/>
    <oc:fileid/>
    <oc:size/>
    <oc:permissions/>
  </d:prop>
</d:propfind>"#;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DavEntry {
    pub path: String,
    pub name: String,
    pub href: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub file_id: Option<String>,
    pub permissions: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadedFile {
    pub path: String,
    pub mime_type: String,
    pub size: u64,
    pub bytes: Vec<u8>,
}

impl NextcloudClient {
    pub async fn list_files(&self, path: &str) -> Result<Vec<DavEntry>> {
        let entries = self.propfind(path, "1").await?;
        let normalized = path.trim_matches('/');
        Ok(entries
            .into_iter()
            .filter(|entry| entry.path != normalized)
            .collect())
    }

    pub async fn get_file_info(&self, path: &str) -> Result<DavEntry> {
        let mut entries = self.propfind(path, "0").await?;
        entries
            .pop()
            .ok_or_else(|| AppError::nextcloud(format!("no WebDAV metadata returned for `{path}`")))
    }

    pub async fn download_limited(&self, path: &str, max_bytes: u64) -> Result<DownloadedFile> {
        let url = self.files_url(path);
        let builder = self.request(Method::GET, &url).await?;
        let response = self.send(builder).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_error(status, response).await);
        }
        if let Some(len) = response.content_length() {
            if len > max_bytes {
                return Err(AppError::guardrail(format!(
                    "file `{path}` is {len} bytes, which exceeds the {max_bytes} byte cap"
                )));
            }
        }
        let mime_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let bytes = response.bytes().await?;
        if bytes.len() as u64 > max_bytes {
            return Err(AppError::guardrail(format!(
                "file `{path}` is {} bytes, which exceeds the {max_bytes} byte cap",
                bytes.len()
            )));
        }
        Ok(DownloadedFile {
            path: path.to_string(),
            mime_type,
            size: bytes.len() as u64,
            bytes: bytes.to_vec(),
        })
    }

    pub async fn read_text_file(&self, path: &str, max_bytes: u64) -> Result<(DavEntry, String)> {
        let info = self.get_file_info(path).await?;
        if info.is_dir {
            return Err(AppError::msg(format!(
                "`{path}` is a folder, not a text file"
            )));
        }
        let downloaded = self.download_limited(path, max_bytes).await?;
        let text = String::from_utf8(downloaded.bytes).map_err(|_| {
            AppError::msg(format!(
                "`{path}` is not valid UTF-8 text; use download_file_base64 for binary files"
            ))
        })?;
        Ok((info, text))
    }

    pub async fn upload_file(&self, path: &str, bytes: &[u8], overwrite: bool) -> Result<DavEntry> {
        if !overwrite && self.exists(path).await? {
            return Err(AppError::msg(format!(
                "`{path}` already exists; pass overwrite=true to replace it"
            )));
        }
        if let Some(parent) = parent_path(path) {
            if !parent.is_empty() && !self.exists(&parent).await? {
                self.create_folder(&parent, true).await?;
            }
        }
        let url = self.files_url(path);
        let builder = self
            .request(Method::PUT, &url)
            .await?
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(bytes.to_vec());
        self.send_checked(builder).await?;
        self.get_file_info(path).await
    }

    pub async fn create_folder(&self, path: &str, recursive: bool) -> Result<DavEntry> {
        if path.is_empty() {
            return Err(AppError::msg("cannot create the files root"));
        }
        if recursive {
            let mut current = String::new();
            for part in path.split('/') {
                if !current.is_empty() {
                    current.push('/');
                }
                current.push_str(part);
                if !self.exists(&current).await? {
                    self.mkcol(&current).await?;
                }
            }
        } else {
            self.mkcol(path).await?;
        }
        self.get_file_info(path).await
    }

    pub async fn move_file(&self, from: &str, to: &str, overwrite: bool) -> Result<DavEntry> {
        if !overwrite && self.exists(to).await? {
            return Err(AppError::msg(format!(
                "`{to}` already exists; pass overwrite=true to replace it"
            )));
        }
        let url = self.files_url(from);
        let dest = self.files_url(to);
        let builder = self
            .request(Method::from_bytes(b"MOVE").unwrap(), &url)
            .await?
            .header("Destination", dest)
            .header("Overwrite", if overwrite { "T" } else { "F" });
        self.send_checked(builder).await?;
        self.get_file_info(to).await
    }

    pub async fn delete_file(&self, path: &str) -> Result<()> {
        if path.is_empty() {
            return Err(AppError::msg("refusing to delete the files root"));
        }
        let url = self.files_url(path);
        let builder = self.request(Method::DELETE, &url).await?;
        self.send_checked(builder).await?;
        Ok(())
    }

    pub async fn search_files(
        &self,
        query: &str,
        path: &str,
        limit: usize,
    ) -> Result<Vec<DavEntry>> {
        match self.search_webdav(query, path).await {
            Ok(mut entries) => {
                entries.truncate(limit);
                Ok(entries)
            }
            Err(_) => self.search_fallback(query, path, limit).await,
        }
    }

    async fn search_webdav(&self, query: &str, path: &str) -> Result<Vec<DavEntry>> {
        let scope = if path.is_empty() {
            format!("/files/{}", self.username())
        } else {
            format!("/files/{}/{}", self.username(), path)
        };
        let literal = xml_escape(&format!("%{query}%"));
        let body = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<d:searchrequest xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">
  <d:basicsearch>
    <d:select>
      <d:prop>
        <d:displayname/>
        <d:getcontenttype/>
        <d:getcontentlength/>
        <d:getetag/>
        <d:resourcetype/>
        <oc:fileid/>
        <oc:size/>
      </d:prop>
    </d:select>
    <d:from>
      <d:scope>
        <d:href>{}</d:href>
        <d:depth>infinity</d:depth>
      </d:scope>
    </d:from>
    <d:where>
      <d:like>
        <d:prop><d:displayname/></d:prop>
        <d:literal>{}</d:literal>
      </d:like>
    </d:where>
    <d:orderby/>
  </d:basicsearch>
</d:searchrequest>"#,
            xml_escape(&scope),
            literal
        );
        let url = self.url("/remote.php/dav/");
        let builder = self
            .request(Method::from_bytes(b"SEARCH").unwrap(), &url)
            .await?
            .header(CONTENT_TYPE, HeaderValue::from_static("text/xml"))
            .body(body);
        let response = self.send_checked(builder).await?;
        let xml = response.text().await?;
        parse_multistatus(&xml, self.username())
    }

    async fn search_fallback(
        &self,
        query: &str,
        path: &str,
        limit: usize,
    ) -> Result<Vec<DavEntry>> {
        let needle = query.to_ascii_lowercase();
        let mut matches = Vec::new();
        let mut stack = vec![path.to_string()];
        while let Some(current) = stack.pop() {
            let entries = self.list_files(&current).await.unwrap_or_default();
            for entry in entries {
                if entry.name.to_ascii_lowercase().contains(&needle) {
                    matches.push(entry.clone());
                    if matches.len() >= limit {
                        return Ok(matches);
                    }
                }
                if entry.is_dir {
                    stack.push(entry.path);
                }
            }
        }
        Ok(matches)
    }

    async fn propfind(&self, path: &str, depth: &str) -> Result<Vec<DavEntry>> {
        let url = self.files_url(path);
        let builder = self
            .request(Method::from_bytes(b"PROPFIND").unwrap(), &url)
            .await?
            .header("Depth", depth)
            .header(CONTENT_TYPE, "application/xml")
            .body(PROPFIND_BODY);
        let response = self.send_checked(builder).await?;
        let xml = response.text().await?;
        parse_multistatus(&xml, self.username())
    }

    async fn mkcol(&self, path: &str) -> Result<()> {
        let url = self.files_url(path);
        let builder = self
            .request(Method::from_bytes(b"MKCOL").unwrap(), &url)
            .await?;
        self.send_checked(builder).await?;
        Ok(())
    }

    pub async fn exists(&self, path: &str) -> Result<bool> {
        let url = self.files_url(path);
        let builder = self
            .request(Method::from_bytes(b"PROPFIND").unwrap(), &url)
            .await?
            .header("Depth", "0")
            .header(CONTENT_TYPE, "application/xml")
            .body(PROPFIND_BODY);
        let response = self.send(builder).await?;
        let status = response.status().as_u16();
        Ok(status == 207 || (200..300).contains(&status))
    }
}

pub fn parse_multistatus(xml: &str, username: &str) -> Result<Vec<DavEntry>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut entries = Vec::new();
    let mut in_response = false;
    let mut in_prop = false;
    let mut current_tag = String::new();
    let mut href = String::new();
    let mut displayname = String::new();
    let mut content_type = String::new();
    let mut content_length = String::new();
    let mut etag = String::new();
    let mut last_modified = String::new();
    let mut file_id = String::new();
    let mut size = String::new();
    let mut permissions = String::new();
    let mut is_dir = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Start(e) => {
                let name = local_name(e.name().as_ref());
                if name == "response" {
                    in_response = true;
                    href.clear();
                    displayname.clear();
                    content_type.clear();
                    content_length.clear();
                    etag.clear();
                    last_modified.clear();
                    file_id.clear();
                    size.clear();
                    permissions.clear();
                    is_dir = false;
                } else if name == "prop" {
                    in_prop = true;
                } else if name == "collection" {
                    is_dir = true;
                }
                current_tag = name;
            }
            Event::Empty(e) => {
                let name = local_name(e.name().as_ref());
                if name == "collection" {
                    is_dir = true;
                }
            }
            Event::Text(e) => {
                if !in_response {
                    buf.clear();
                    continue;
                }
                let text = decode_xml_text(&e);
                match current_tag.as_str() {
                    "href" if href.is_empty() => href = text,
                    "displayname" if in_prop => displayname = text,
                    "getcontenttype" if in_prop => content_type = text,
                    "getcontentlength" if in_prop => content_length = text,
                    "getetag" if in_prop => etag = text,
                    "getlastmodified" if in_prop => last_modified = text,
                    "fileid" if in_prop => file_id = text,
                    "size" if in_prop => size = text,
                    "permissions" if in_prop => permissions = text,
                    _ => {}
                }
            }
            Event::End(e) => {
                let name = local_name(e.name().as_ref());
                if name == "prop" {
                    in_prop = false;
                } else if name == "response" && in_response {
                    entries.push(entry_from_parts(
                        username,
                        PropParts {
                            href: &href,
                            displayname: &displayname,
                            is_dir,
                            content_length: &content_length,
                            size: &size,
                            content_type: &content_type,
                            etag: &etag,
                            last_modified: &last_modified,
                            file_id: &file_id,
                            permissions: &permissions,
                        },
                    ));
                    in_response = false;
                }
                current_tag.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(entries)
}

struct PropParts<'a> {
    href: &'a str,
    displayname: &'a str,
    is_dir: bool,
    content_length: &'a str,
    size: &'a str,
    content_type: &'a str,
    etag: &'a str,
    last_modified: &'a str,
    file_id: &'a str,
    permissions: &'a str,
}

fn entry_from_parts(username: &str, parts: PropParts<'_>) -> DavEntry {
    let href = parts.href;
    let displayname = parts.displayname;
    let is_dir = parts.is_dir;
    let content_length = parts.content_length;
    let size = parts.size;
    let content_type = parts.content_type;
    let etag = parts.etag;
    let last_modified = parts.last_modified;
    let file_id = parts.file_id;
    let permissions = parts.permissions;
    let decoded = decode_href_path(href);
    let path = relative_files_path(&decoded, username);
    let name = if !displayname.is_empty() {
        displayname.to_string()
    } else {
        path.rsplit('/').next().unwrap_or("").to_string()
    };
    let size = parse_u64(size).or_else(|| parse_u64(content_length));
    DavEntry {
        path,
        name,
        href: href.to_string(),
        is_dir,
        size,
        content_type: nonempty(content_type),
        etag: nonempty(etag.trim_matches('"')),
        last_modified: nonempty(last_modified),
        file_id: nonempty(file_id),
        permissions: nonempty(permissions),
    }
}

pub fn relative_files_path(href: &str, username: &str) -> String {
    let decoded = href.trim_end_matches('/');
    let markers = [
        format!("/remote.php/dav/files/{username}/"),
        format!("/remote.php/dav/files/{username}"),
        format!("/files/{username}/"),
        format!("/files/{username}"),
    ];
    for marker in markers {
        if let Some(idx) = decoded.find(&marker) {
            let rest = &decoded[idx + marker.len()..];
            return rest.trim_matches('/').to_string();
        }
        if decoded.ends_with(marker.trim_end_matches('/')) {
            return String::new();
        }
    }
    decoded.trim_matches('/').to_string()
}

fn decode_xml_text(event: &quick_xml::events::BytesText<'_>) -> String {
    match event.decode() {
        Ok(decoded) => quick_xml::escape::unescape(&decoded)
            .map(|value| value.into_owned())
            .unwrap_or_else(|_| decoded.into_owned()),
        Err(_) => String::new(),
    }
}

fn local_name(raw: &[u8]) -> String {
    let name = String::from_utf8_lossy(raw);
    name.rsplit([':', '}'])
        .next()
        .unwrap_or(&name)
        .to_ascii_lowercase()
}

fn parse_u64(value: &str) -> Option<u64> {
    value.trim().parse().ok()
}

fn nonempty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parent_path(path: &str) -> Option<String> {
    path.rsplit_once('/').map(|(parent, _)| parent.to_string())
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">
  <d:response>
    <d:href>/remote.php/dav/files/alice/Documents/</d:href>
    <d:propstat>
      <d:prop>
        <d:displayname>Documents</d:displayname>
        <d:resourcetype><d:collection/></d:resourcetype>
        <oc:size>12</oc:size>
        <d:getetag>"abc"</d:getetag>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/files/alice/Documents/notes.md</d:href>
    <d:propstat>
      <d:prop>
        <d:displayname>notes.md</d:displayname>
        <d:resourcetype/>
        <d:getcontenttype>text/markdown</d:getcontenttype>
        <d:getcontentlength>42</d:getcontentlength>
        <oc:fileid>99</oc:fileid>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

    #[test]
    fn parses_propfind_multistatus() {
        let entries = parse_multistatus(SAMPLE, "alice").unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "Documents");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].path, "Documents/notes.md");
        assert_eq!(entries[1].content_type.as_deref(), Some("text/markdown"));
        assert_eq!(entries[1].size, Some(42));
        assert_eq!(entries[1].file_id.as_deref(), Some("99"));
    }
}
