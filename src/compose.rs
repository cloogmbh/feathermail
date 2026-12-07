//! Builds a MIME message from the structured fields a provider API receives.

use crate::base64;

#[derive(Debug, Default)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    pub content: Vec<u8>,
    pub content_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct Draft {
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub reply_to: Vec<String>,
    pub subject: String,
    pub text: Option<String>,
    pub html: Option<String>,
    pub headers: Vec<(String, String)>,
    pub attachments: Vec<Attachment>,
}

fn clean(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

fn encode_word(value: &str) -> String {
    if value.is_ascii() {
        clean(value)
    } else {
        format!("=?utf-8?b?{}?=", base64::encode(clean(value).as_bytes()))
    }
}

/// Encodes a non-ASCII display name in `Name <addr>`; the address stays as is.
fn encode_address(value: &str) -> String {
    let value = clean(value);
    match value.rsplit_once('<') {
        Some((name, addr)) if !name.is_ascii() => {
            format!("{} <{addr}", encode_word(name.trim().trim_matches('"')))
        }
        _ => value,
    }
}

fn address_list(values: &[String]) -> String {
    values
        .iter()
        .map(|v| encode_address(v))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Strips a display name: `"Name" <a@b.c>` becomes `a@b.c`.
pub fn bare_address(value: &str) -> String {
    let value = value.trim();
    match value.rsplit_once('<') {
        Some((_, rest)) => rest.trim_end_matches('>').trim().to_owned(),
        None => value.to_owned(),
    }
}

fn text_part(out: &mut String, subtype: &str, body: &str) {
    out.push_str(&format!(
        "Content-Type: text/{subtype}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        base64::encode_wrapped(body.as_bytes())
    ));
}

fn body_part(out: &mut String, draft: &Draft, boundary: &str) {
    match (&draft.text, &draft.html) {
        (Some(text), Some(html)) => {
            let alt = format!("{boundary}-alt");
            out.push_str(&format!(
                "Content-Type: multipart/alternative; boundary=\"{alt}\"\r\n\r\n"
            ));
            out.push_str(&format!("--{alt}\r\n"));
            text_part(out, "plain", text);
            out.push_str(&format!("--{alt}\r\n"));
            text_part(out, "html", html);
            out.push_str(&format!("--{alt}--\r\n"));
        }
        (None, Some(html)) => text_part(out, "html", html),
        (text, None) => text_part(out, "plain", text.as_deref().unwrap_or_default()),
    }
}

pub fn build(draft: &Draft, message_id: &str, date: &str) -> Vec<u8> {
    let mut out = String::new();
    out.push_str(&format!("From: {}\r\n", encode_address(&draft.from)));
    if !draft.to.is_empty() {
        out.push_str(&format!("To: {}\r\n", address_list(&draft.to)));
    }
    if !draft.cc.is_empty() {
        out.push_str(&format!("Cc: {}\r\n", address_list(&draft.cc)));
    }
    if !draft.reply_to.is_empty() {
        out.push_str(&format!("Reply-To: {}\r\n", address_list(&draft.reply_to)));
    }
    out.push_str(&format!("Subject: {}\r\n", encode_word(&draft.subject)));
    out.push_str(&format!(
        "Date: {date}\r\nMessage-ID: <{message_id}>\r\nMIME-Version: 1.0\r\n"
    ));
    for (name, value) in &draft.headers {
        let name: String = name
            .chars()
            .filter(|c| c.is_ascii_graphic() && *c != ':')
            .collect();
        if !name.is_empty() {
            out.push_str(&format!("{name}: {}\r\n", encode_word(value)));
        }
    }
    let boundary = format!(
        "feathermail-{}",
        message_id.split('@').next().unwrap_or("part")
    );
    if draft.attachments.is_empty() {
        body_part(&mut out, draft, &boundary);
        return out.into_bytes();
    }
    out.push_str(&format!(
        "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n--{boundary}\r\n"
    ));
    body_part(&mut out, draft, &boundary);
    for a in &draft.attachments {
        let name = clean(&a.filename).replace('"', "'");
        let content_type = if a.content_type.is_empty() {
            "application/octet-stream"
        } else {
            &a.content_type
        };
        out.push_str(&format!(
            "--{boundary}\r\nContent-Type: {}; name=\"{name}\"\r\n",
            clean(content_type)
        ));
        match &a.content_id {
            Some(cid) => out.push_str(&format!(
                "Content-ID: <{}>\r\nContent-Disposition: inline; filename=\"{name}\"\r\n",
                clean(cid).trim_matches(['<', '>'])
            )),
            None => out.push_str(&format!(
                "Content-Disposition: attachment; filename=\"{name}\"\r\n"
            )),
        }
        out.push_str(&format!(
            "Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
            base64::encode_wrapped(&a.content)
        ));
    }
    out.push_str(&format!("--{boundary}--\r\n"));
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{self, Envelope};

    #[test]
    fn built_message_parses_back() {
        let draft = Draft {
            from: "Jörg Shop <shop@example.com>".into(),
            to: vec!["alice@example.com".into()],
            cc: vec!["Carol <carol@example.com>".into()],
            subject: "Bestätige deine E-Mail".into(),
            text: Some("Dein Code: 123456".into()),
            html: Some("<p>Dein Code: <b>123456</b></p>".into()),
            headers: vec![("X-Entity-Ref".into(), "abc".into())],
            attachments: vec![Attachment {
                filename: "hello.txt".into(),
                content_type: "text/plain".into(),
                content: b"hello".to_vec(),
                content_id: None,
            }],
            ..Draft::default()
        };
        let raw = build(&draft, "abc@feathermail", "Mon, 7 Dec 2026 10:00:00 +0000");
        let (s, _) = mail::summarize("x".into(), &raw, &Envelope::default(), 0);
        assert_eq!(s.subject, "Bestätige deine E-Mail");
        assert_eq!(s.from.unwrap().name, "Jörg Shop");
        assert_eq!(s.cc[0].address, "carol@example.com");
        assert_eq!(s.attachments, 1);
        let d = mail::detail(
            &mail::summarize("x".into(), &raw, &Envelope::default(), 0).0,
            &Envelope::default(),
            &raw,
        );
        assert!(d.text.contains("123456"));
        assert!(d.html.contains("<b>123456</b>"));
        assert_eq!(mail::headers(&raw)["X-Entity-Ref"], ["abc"]);
        assert_eq!(bare_address("\"A\" <a@b.c>"), "a@b.c");
    }
}
