use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Method;
use serde::Serialize;

use super::client::{status_error, NextcloudClient};
use super::webdav::parse_multistatus;
use crate::error::{AppError, Result};
use crate::guardrails::decode_href_path;

#[derive(Debug, Clone, Serialize)]
pub struct CalendarInfo {
    pub href: String,
    pub name: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CalendarEvent {
    pub calendar: String,
    pub href: String,
    pub uid: Option<String>,
    pub summary: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub location: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AddressbookInfo {
    pub href: String,
    pub name: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContactInfo {
    pub addressbook: String,
    pub href: String,
    pub uid: Option<String>,
    pub full_name: Option<String>,
    pub emails: Vec<String>,
    pub phones: Vec<String>,
}

impl NextcloudClient {
    pub async fn list_calendars(&self) -> Result<Vec<CalendarInfo>> {
        let url = self.url(&format!(
            "/remote.php/dav/calendars/{}/",
            crate::guardrails::encode_dav_path(self.username())
        ));
        let xml = self.dav_propfind(&url, "1").await.map_err(|err| {
            if err.to_string().contains("HTTP 404") {
                AppError::CalendarsUnavailable
            } else {
                err
            }
        })?;
        let entries = parse_multistatus(&xml, self.username())?;
        Ok(entries
            .into_iter()
            .filter(|e| {
                e.is_dir
                    && !e
                        .href
                        .trim_end_matches('/')
                        .ends_with(&format!("calendars/{}", self.username()))
            })
            .filter(|e| !e.name.is_empty() && e.name != self.username())
            .map(|e| CalendarInfo {
                href: e.href,
                name: e.path.rsplit('/').next().unwrap_or(&e.name).to_string(),
                display_name: if e.name.is_empty() {
                    e.path.clone()
                } else {
                    e.name
                },
            })
            .collect())
    }

    pub async fn list_events(
        &self,
        calendar: Option<&str>,
        start: &str,
        end: &str,
    ) -> Result<Vec<CalendarEvent>> {
        let calendars = if let Some(name) = calendar.filter(|s| !s.is_empty()) {
            vec![CalendarInfo {
                href: format!("/remote.php/dav/calendars/{}/{}/", self.username(), name),
                name: name.to_string(),
                display_name: name.to_string(),
            }]
        } else {
            self.list_calendars().await?
        };

        let start_ics = to_ics_datetime(start);
        let end_ics = to_ics_datetime(end);
        let mut events = Vec::new();
        for cal in calendars {
            let href = if cal.href.starts_with("http") {
                cal.href.clone()
            } else if cal.href.starts_with('/') {
                self.url(&cal.href)
            } else {
                self.url(&format!(
                    "/remote.php/dav/calendars/{}/{}/",
                    self.username(),
                    cal.name
                ))
            };
            let body = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop>
    <d:getetag/>
    <c:calendar-data/>
  </d:prop>
  <c:filter>
    <c:comp-filter name="VCALENDAR">
      <c:comp-filter name="VEVENT">
        <c:time-range start="{start_ics}" end="{end_ics}"/>
      </c:comp-filter>
    </c:comp-filter>
  </c:filter>
</c:calendar-query>"#
            );
            match self.dav_report(&href, &body).await {
                Ok(xml) => {
                    for (item_href, data) in parse_calendar_data(&xml)? {
                        let parsed = parse_vevent(&data);
                        events.push(CalendarEvent {
                            calendar: cal.display_name.clone(),
                            href: item_href,
                            uid: parsed.uid,
                            summary: parsed.summary,
                            start: parsed.start,
                            end: parsed.end,
                            location: parsed.location,
                        });
                    }
                }
                Err(err) => {
                    tracing::debug!(calendar = %cal.name, error = %err, "calendar query failed");
                }
            }
        }
        Ok(events)
    }

    pub async fn list_addressbooks(&self) -> Result<Vec<AddressbookInfo>> {
        let url = self.url(&format!(
            "/remote.php/dav/addressbooks/users/{}/",
            crate::guardrails::encode_dav_path(self.username())
        ));
        let xml = self.dav_propfind(&url, "1").await.map_err(|err| {
            if err.to_string().contains("HTTP 404") {
                AppError::ContactsUnavailable
            } else {
                err
            }
        })?;
        let entries = parse_multistatus(&xml, self.username())?;
        Ok(entries
            .into_iter()
            .filter(|e| e.is_dir)
            .filter(|e| {
                let href = e.href.trim_end_matches('/');
                !href.ends_with(&format!("addressbooks/users/{}", self.username()))
            })
            .map(|e| AddressbookInfo {
                href: e.href,
                name: e.name.clone(),
                display_name: e.name,
            })
            .collect())
    }

    pub async fn search_contacts(&self, query: &str) -> Result<Vec<ContactInfo>> {
        let books = match self.list_addressbooks().await {
            Ok(books) => books,
            Err(AppError::ContactsUnavailable) => return Err(AppError::ContactsUnavailable),
            Err(err) => return Err(err),
        };
        if books.is_empty() {
            return Ok(Vec::new());
        }
        let needle = query.to_ascii_lowercase();
        let mut contacts = Vec::new();
        for book in books {
            let href = if book.href.starts_with('/') {
                self.url(&book.href)
            } else {
                book.href.clone()
            };
            let body = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<c:addressbook-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
  <d:prop>
    <d:getetag/>
    <c:address-data/>
  </d:prop>
  <c:filter test="anyof">
    <c:prop-filter name="FN">
      <c:text-match collation="i;unicode-casemap" match-type="contains">{}</c:text-match>
    </c:prop-filter>
    <c:prop-filter name="EMAIL">
      <c:text-match collation="i;unicode-casemap" match-type="contains">{}</c:text-match>
    </c:prop-filter>
  </c:filter>
</c:addressbook-query>"#,
                xml_escape(query),
                xml_escape(query)
            );
            let xml = match self.dav_report(&href, &body).await {
                Ok(xml) => xml,
                Err(_) => continue,
            };
            for (item_href, data) in parse_address_data(&xml)? {
                let contact = parse_vcard(&book.display_name, &item_href, &data);
                let hay = format!(
                    "{} {} {}",
                    contact.full_name.clone().unwrap_or_default(),
                    contact.emails.join(" "),
                    contact.phones.join(" ")
                )
                .to_ascii_lowercase();
                if needle.is_empty() || hay.contains(&needle) {
                    contacts.push(contact);
                }
            }
        }
        Ok(contacts)
    }

    async fn dav_propfind(&self, url: &str, depth: &str) -> Result<String> {
        let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:displayname/>
    <d:resourcetype/>
  </d:prop>
</d:propfind>"#;
        let builder = self
            .request(Method::from_bytes(b"PROPFIND").unwrap(), url)
            .await?
            .header("Depth", depth)
            .header("Content-Type", "application/xml")
            .body(body);
        let response = self.send_checked(builder).await?;
        Ok(response.text().await?)
    }

    async fn dav_report(&self, url: &str, body: &str) -> Result<String> {
        let builder = self
            .request(Method::from_bytes(b"REPORT").unwrap(), url)
            .await?
            .header("Depth", "1")
            .header("Content-Type", "application/xml")
            .body(body.to_string());
        let response = self.send(builder).await?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 207 {
            Ok(response.text().await?)
        } else {
            Err(status_error(status, response).await)
        }
    }
}

fn parse_calendar_data(xml: &str) -> Result<Vec<(String, String)>> {
    parse_named_data(xml, "calendar-data")
}

fn parse_address_data(xml: &str) -> Result<Vec<(String, String)>> {
    parse_named_data(xml, "address-data")
}

fn parse_named_data(xml: &str, data_tag: &str) -> Result<Vec<(String, String)>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut items = Vec::new();
    let mut href = String::new();
    let mut data = String::new();
    let mut current = String::new();
    let mut in_response = false;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Start(e) => {
                current = local_name(e.name().as_ref());
                if current == "response" {
                    in_response = true;
                    href.clear();
                    data.clear();
                }
            }
            Event::Text(e) => {
                if !in_response {
                    buf.clear();
                    continue;
                }
                let text = String::from_utf8_lossy(e.as_ref()).into_owned();
                if current == "href" && href.is_empty() {
                    href = decode_href_path(&text);
                } else if current == data_tag {
                    data.push_str(&text);
                }
            }
            Event::CData(e) => {
                if !in_response {
                    buf.clear();
                    continue;
                }
                let text = String::from_utf8_lossy(e.as_ref()).into_owned();
                if current == data_tag {
                    data.push_str(&text);
                }
            }
            Event::End(e) => {
                let name = local_name(e.name().as_ref());
                if name == "response" && in_response {
                    if !data.trim().is_empty() {
                        items.push((href.clone(), data.clone()));
                    }
                    in_response = false;
                }
                current.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(items)
}

struct ParsedEvent {
    uid: Option<String>,
    summary: Option<String>,
    start: Option<String>,
    end: Option<String>,
    location: Option<String>,
}

fn parse_vevent(ics: &str) -> ParsedEvent {
    let unfolded = unfold_ics(ics);
    let mut uid = None;
    let mut summary = None;
    let mut start = None;
    let mut end = None;
    let mut location = None;
    let mut in_event = false;
    for line in unfolded.lines() {
        let line = line.trim_end();
        if line == "BEGIN:VEVENT" {
            in_event = true;
            continue;
        }
        if line == "END:VEVENT" {
            break;
        }
        if !in_event {
            continue;
        }
        if let Some(value) = ics_value(line, "UID") {
            uid = Some(value);
        } else if let Some(value) = ics_value(line, "SUMMARY") {
            summary = Some(value);
        } else if let Some(value) = ics_value(line, "DTSTART") {
            start = Some(value);
        } else if let Some(value) = ics_value(line, "DTEND") {
            end = Some(value);
        } else if let Some(value) = ics_value(line, "LOCATION") {
            location = Some(value);
        }
    }
    ParsedEvent {
        uid,
        summary,
        start,
        end,
        location,
    }
}

fn parse_vcard(addressbook: &str, href: &str, vcard: &str) -> ContactInfo {
    let unfolded = unfold_ics(vcard);
    let mut uid = None;
    let mut full_name = None;
    let mut emails = Vec::new();
    let mut phones = Vec::new();
    for line in unfolded.lines() {
        if let Some(value) = ics_value(line, "UID") {
            uid = Some(value);
        } else if let Some(value) = ics_value(line, "FN") {
            full_name = Some(value);
        } else if let Some(value) = ics_value(line, "EMAIL") {
            emails.push(value);
        } else if let Some(value) = ics_value(line, "TEL") {
            phones.push(value);
        }
    }
    ContactInfo {
        addressbook: addressbook.to_string(),
        href: href.to_string(),
        uid,
        full_name,
        emails,
        phones,
    }
}

fn ics_value(line: &str, key: &str) -> Option<String> {
    let upper = line.to_ascii_uppercase();
    if upper.starts_with(key) {
        let rest = &line[key.len()..];
        if rest.starts_with(':') || rest.starts_with(';') {
            return line.split_once(':').map(|(_, v)| v.trim().to_string());
        }
    }
    None
}

fn unfold_ics(input: &str) -> String {
    input
        .replace("\r\n ", "")
        .replace("\n ", "")
        .replace("\r\n\t", "")
        .replace("\n\t", "")
}

fn to_ics_datetime(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.ends_with('Z') && trimmed.contains('T') {
        return trimmed.replace(['-', ':'], "");
    }
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        return format!("{}T000000Z", trimmed.replace('-', ""));
    }
    trimmed.replace(['-', ':'], "")
}

fn local_name(raw: &[u8]) -> String {
    let name = String::from_utf8_lossy(raw);
    name.rsplit([':', '}'])
        .next()
        .unwrap_or(&name)
        .to_ascii_lowercase()
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vevent_fields() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\nSUMMARY:Standup\nDTSTART:20260102T150000Z\nDTEND:20260102T153000Z\nLOCATION:Meet\nEND:VEVENT\nEND:VCALENDAR\n";
        let parsed = parse_vevent(ics);
        assert_eq!(parsed.summary.as_deref(), Some("Standup"));
        assert_eq!(parsed.location.as_deref(), Some("Meet"));
    }

    #[test]
    fn converts_date_range() {
        assert_eq!(to_ics_datetime("2026-01-02"), "20260102T000000Z");
        assert_eq!(to_ics_datetime("2026-01-02T15:00:00Z"), "20260102T150000Z");
    }
}
