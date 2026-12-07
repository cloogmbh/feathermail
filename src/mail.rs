use std::collections::{BTreeMap, HashSet};

use mail_parser::{AddressList, DateTime, Message, MessageParser, MessagePart, PartKind};
use serde::{Deserialize, Serialize};

use crate::search::SearchIndex;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Address {
    pub name: String,
    pub address: String,
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.name.is_empty() {
            f.write_str(&self.address)
        } else {
            write!(f, "{} <{}>", self.name, self.address)
        }
    }
}

/// What the SMTP transaction (or provider API call) said, as opposed to the headers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Envelope {
    pub from: String,
    pub to: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
}

/// Message summary as the API returns it, kept in memory for every stored message.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Summary {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "MessageID")]
    pub message_id: String,
    pub read: bool,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub reply_to: Vec<Address>,
    pub subject: String,
    pub created: String,
    pub username: String,
    pub tags: Vec<String>,
    pub size: u64,
    pub attachments: usize,
    pub snippet: String,
    #[serde(skip)]
    pub created_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Part {
    #[serde(rename = "PartID")]
    pub part_id: String,
    pub file_name: String,
    pub content_type: String,
    #[serde(rename = "ContentID")]
    pub content_id: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ListUnsubscribe {
    pub header: String,
    pub links: Vec<String>,
    pub errors: String,
    pub header_post: String,
}

/// Full message as the API returns it, built on demand from the raw source.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Detail {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "MessageID")]
    pub message_id: String,
    pub read: bool,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub reply_to: Vec<Address>,
    pub return_path: String,
    pub subject: String,
    pub list_unsubscribe: ListUnsubscribe,
    pub date: String,
    pub created: String,
    pub tags: Vec<String>,
    pub username: String,
    pub text: String,
    #[serde(rename = "HTML")]
    pub html: String,
    pub size: u64,
    pub inline: Vec<Part>,
    pub attachments: Vec<Part>,
}

pub fn parse(raw: &[u8]) -> Option<Message<'_>> {
    MessageParser::new().parse(raw)
}

pub fn rfc3339(ms: u64) -> String {
    DateTime::from_timestamp((ms / 1000) as i64).to_rfc3339()
}

fn addresses(list: Option<AddressList<'_>>) -> Vec<Address> {
    list.map(|list| {
        list.mailboxes()
            .filter_map(|m| {
                let address = m.address().unwrap_or_default().trim().to_owned();
                let name = m.name().unwrap_or_default().trim().to_owned();
                (!address.is_empty() || !name.is_empty()).then_some(Address { name, address })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Envelope recipients that appear in neither To nor Cc were blind copies.
fn bcc(
    header_bcc: Vec<Address>,
    to: &[Address],
    cc: &[Address],
    envelope: &Envelope,
) -> Vec<Address> {
    let visible: HashSet<String> = to
        .iter()
        .chain(cc)
        .chain(&header_bcc)
        .map(|a| a.address.to_lowercase())
        .collect();
    let mut out = header_bcc;
    for rcpt in &envelope.to {
        if !visible.contains(&rcpt.to_lowercase()) {
            out.push(Address {
                name: String::new(),
                address: rcpt.clone(),
            });
        }
    }
    out
}

fn text_body(message: &Message<'_>) -> String {
    (0..message.text_body().len())
        .filter_map(|i| message.body_text(i))
        .collect::<Vec<_>>()
        .join("\n")
}

fn html_body(message: &Message<'_>) -> String {
    let has_html = message
        .html_body()
        .any(|p| matches!(p.kind(), PartKind::Html));
    if !has_html {
        return String::new();
    }
    (0..message.html_body().len())
        .filter_map(|i| message.body_html(i))
        .collect::<Vec<_>>()
        .join("\n")
}

fn collapse_whitespace(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if out.chars().count() >= max_chars {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.chars().count() > max_chars {
        out = out.chars().take(max_chars).collect();
    }
    out
}

fn x_tags(message: &Message<'_>) -> Vec<String> {
    message
        .headers()
        .all("X-Tags")
        .filter_map(|h| std::str::from_utf8(h.raw_value()).ok().map(str::to_owned))
        .flat_map(|v| {
            v.split(',')
                .map(|t| t.trim().to_owned())
                .collect::<Vec<_>>()
        })
        .filter(|t| !t.is_empty())
        .collect()
}

pub fn summarize(
    id: String,
    raw: &[u8],
    envelope: &Envelope,
    created_ms: u64,
) -> (Summary, SearchIndex) {
    let mut summary = Summary {
        id,
        size: raw.len() as u64,
        created: rfc3339(created_ms),
        created_ms,
        username: envelope.username.clone(),
        ..Summary::default()
    };
    let envelope_from = (!envelope.from.is_empty()).then(|| Address {
        name: String::new(),
        address: envelope.from.clone(),
    });
    let Some(message) = parse(raw) else {
        summary.from = envelope_from;
        summary.snippet = collapse_whitespace(&String::from_utf8_lossy(raw), 200);
        summary.bcc = envelope
            .to
            .iter()
            .map(|a| Address {
                name: String::new(),
                address: a.clone(),
            })
            .collect();
        let index = SearchIndex::new(&summary, envelope, &String::from_utf8_lossy(raw));
        return (summary, index);
    };

    summary.message_id = message.message_id().unwrap_or_default().to_owned();
    summary.from = addresses(message.from())
        .into_iter()
        .next()
        .or(envelope_from);
    summary.to = addresses(message.to());
    summary.cc = addresses(message.cc());
    summary.bcc = bcc(addresses(message.bcc()), &summary.to, &summary.cc, envelope);
    summary.reply_to = addresses(message.reply_to());
    summary.subject = message.subject().unwrap_or_default().to_owned();
    summary.tags = x_tags(&message);
    summary.attachments = message.attachments().filter(|p| !is_inline(p)).count();

    let text = text_body(&message);
    summary.snippet = collapse_whitespace(&text, 200);
    let names: Vec<String> = message
        .attachments()
        .filter_map(|p| p.attachment_name().map(str::to_owned))
        .collect();
    let body = format!("{text}\n{}", names.join("\n"));
    let index = SearchIndex::new(&summary, envelope, &body);
    (summary, index)
}

fn is_inline(part: &MessagePart<'_>) -> bool {
    let attachment = part
        .content_disposition()
        .is_some_and(|d| d.is_attachment());
    part.content_id().is_some() && !attachment
}

fn content_type(part: &MessagePart<'_>) -> String {
    match part.content_type() {
        Some(ct) => match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub).to_lowercase(),
            None => ct.ctype().to_lowercase(),
        },
        None => "application/octet-stream".into(),
    }
}

fn part_info(part: &MessagePart<'_>) -> Part {
    let content_type = content_type(part);
    let file_name = part
        .attachment_name()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if part.is_message() {
                "message.eml".into()
            } else {
                format!("part-{}", part.id())
            }
        });
    Part {
        part_id: part.id().to_string(),
        file_name,
        content_type,
        content_id: part.content_id().unwrap_or_default().to_owned(),
        size: part.decoded_len() as u64,
    }
}

fn header_text(message: &Message<'_>, name: &str) -> String {
    message
        .headers()
        .get(name)
        .map(|h| unfold(h.raw_value()))
        .unwrap_or_default()
}

fn unfold(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn angle_links(value: &str) -> Vec<String> {
    value
        .split('<')
        .skip(1)
        .filter_map(|s| s.split_once('>').map(|(link, _)| link.trim().to_owned()))
        .collect()
}

pub fn detail(summary: &Summary, envelope: &Envelope, raw: &[u8]) -> Detail {
    let mut detail = Detail {
        id: summary.id.clone(),
        message_id: summary.message_id.clone(),
        read: summary.read,
        from: summary.from.clone(),
        to: summary.to.clone(),
        cc: summary.cc.clone(),
        bcc: summary.bcc.clone(),
        reply_to: summary.reply_to.clone(),
        return_path: envelope.from.clone(),
        subject: summary.subject.clone(),
        created: summary.created.clone(),
        date: summary.created.clone(),
        tags: summary.tags.clone(),
        username: summary.username.clone(),
        size: summary.size,
        ..Detail::default()
    };
    let Some(message) = parse(raw) else {
        detail.text = String::from_utf8_lossy(raw).into_owned();
        return detail;
    };
    if let Some(date) = message.date() {
        detail.date = date.to_rfc3339();
    }
    if let Some(rp) = message.return_address() {
        detail.return_path = rp.to_owned();
    }
    detail.text = text_body(&message);
    detail.html = html_body(&message);
    let unsubscribe = header_text(&message, "List-Unsubscribe");
    detail.list_unsubscribe = ListUnsubscribe {
        links: angle_links(&unsubscribe),
        header: unsubscribe,
        errors: String::new(),
        header_post: header_text(&message, "List-Unsubscribe-Post"),
    };
    for part in message.attachments() {
        if is_inline(&part) {
            detail.inline.push(part_info(&part));
        } else {
            detail.attachments.push(part_info(&part));
        }
    }
    detail
}

pub struct PartData {
    pub content_type: String,
    pub file_name: String,
    pub body: Vec<u8>,
}

pub fn part(raw: &[u8], part_id: &str) -> Option<PartData> {
    let id: u32 = part_id.parse().ok()?;
    let message = parse(raw)?;
    let part = message.part(id)?;
    let info = part_info(&part);
    Some(PartData {
        content_type: info.content_type,
        file_name: info.file_name,
        body: part.decoded().into_owned(),
    })
}

pub fn headers(raw: &[u8]) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(message) = parse(raw) {
        for header in message.headers() {
            map.entry(header.raw_name().to_owned())
                .or_default()
                .push(unfold(header.raw_value()));
        }
    }
    map
}

/// The HTML body with `cid:` references pointing at the part endpoint, for display.
pub fn html_for_view(id: &str, detail: &Detail) -> String {
    let mut html = detail.html.clone();
    for part in detail.inline.iter().chain(&detail.attachments) {
        if part.content_id.is_empty() {
            continue;
        }
        let cid = part.content_id.trim_matches(['<', '>']);
        let url = format!("/api/v1/message/{id}/part/{}", part.part_id);
        html = html.replace(&format!("cid:{cid}"), &url);
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULTIPART: &[u8] = b"From: \"Shop\" <shop@example.com>\r\n\
To: Alice <alice@example.com>\r\n\
Cc: carol@example.com\r\n\
Subject: =?utf-8?q?Your_order_=E2=9C=93?=\r\n\
Message-ID: <abc@example.com>\r\n\
X-Tags: orders, test\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
\r\n\
--outer\r\n\
Content-Type: multipart/related; boundary=\"rel\"\r\n\
\r\n\
--rel\r\n\
Content-Type: multipart/alternative; boundary=\"alt\"\r\n\
\r\n\
--alt\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Hello Alice, your code is 482913.\r\n\
--alt\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<p>Hello <b>Alice</b> <img src=\"cid:logo@shop\"></p>\r\n\
--alt--\r\n\
--rel\r\n\
Content-Type: image/png\r\n\
Content-ID: <logo@shop>\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
iVBORw0KGgo=\r\n\
--rel--\r\n\
--outer\r\n\
Content-Type: application/pdf; name=\"invoice.pdf\"\r\n\
Content-Disposition: attachment; filename=\"invoice.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjQK\r\n\
--outer--\r\n";

    fn envelope() -> Envelope {
        Envelope {
            from: "bounce@example.com".into(),
            to: vec![
                "alice@example.com".into(),
                "carol@example.com".into(),
                "hidden@example.com".into(),
            ],
            username: String::new(),
        }
    }

    #[test]
    fn summarizes_multipart_message() {
        let (s, index) = summarize("id1".into(), MULTIPART, &envelope(), 1_800_000_000_000);
        assert_eq!(s.subject, "Your order ✓");
        assert_eq!(
            s.from.as_ref().unwrap().to_string(),
            "Shop <shop@example.com>"
        );
        assert_eq!(s.to[0].address, "alice@example.com");
        assert_eq!(s.cc[0].address, "carol@example.com");
        assert_eq!(
            s.bcc.iter().map(|a| a.address.as_str()).collect::<Vec<_>>(),
            ["hidden@example.com"]
        );
        assert_eq!(s.message_id, "abc@example.com");
        assert_eq!(s.tags, ["orders", "test"]);
        assert_eq!(s.attachments, 1);
        assert_eq!(s.snippet, "Hello Alice, your code is 482913.");
        assert!(index.body.contains("invoice.pdf"));
    }

    #[test]
    fn builds_detail_with_parts_and_inline_images() {
        let (s, _) = summarize("id1".into(), MULTIPART, &envelope(), 0);
        let d = detail(&s, &envelope(), MULTIPART);
        assert!(d.text.contains("482913"));
        assert!(d.html.contains("<b>Alice</b>"));
        assert_eq!(d.inline.len(), 1);
        assert_eq!(d.inline[0].content_type, "image/png");
        assert_eq!(d.attachments.len(), 1);
        assert_eq!(d.attachments[0].file_name, "invoice.pdf");
        let pdf = part(MULTIPART, &d.attachments[0].part_id).unwrap();
        assert_eq!(pdf.body, b"%PDF-1.4\n");
        let html = html_for_view("id1", &d);
        assert!(html.contains(&format!("/api/v1/message/id1/part/{}", d.inline[0].part_id)));
        assert_eq!(
            headers(MULTIPART)["Subject"],
            ["=?utf-8?q?Your_order_=E2=9C=93?="]
        );
    }

    #[test]
    fn plain_message_without_headers_still_summarizes() {
        let (s, _) = summarize("id2".into(), b"just a body\r\n", &envelope(), 0);
        assert_eq!(s.from.unwrap().address, "bounce@example.com");
        assert_eq!(s.subject, "");
    }
}
