//! Mock HTTP APIs of email providers. Apps keep their provider SDK and point its
//! base URL at feathermail; every accepted email is stored like an SMTP message.
//!
//! - Send API: `POST /api/v1/send`
//! - Resend: `POST /resend/emails`, `POST /resend/emails/batch`, `GET /resend/emails/{id}`
//! - Amazon SES v1 (Query API): `POST /ses` with `Action=SendEmail|SendRawEmail`
//! - Amazon SES v2: `POST /ses/v2/email/outbound-emails`

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Form, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use mail_parser::DateTime;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::AppState;
use crate::base64;
use crate::compose::{self, Attachment, Draft, bare_address};
use crate::id;
use crate::mail::{self, Envelope, Summary};

type Shared = State<Arc<AppState>>;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/send", post(send_message))
        .route("/resend/emails", post(resend_send))
        .route("/resend/emails/batch", post(resend_batch))
        .route("/resend/emails/{id}", get(resend_get))
        .route("/", post(ses_v1))
        .route("/ses", post(ses_v1))
        .route("/ses/", post(ses_v1))
        .route("/v2/email/outbound-emails", post(ses_v2))
        .route("/ses/v2/email/outbound-emails", post(ses_v2))
}

async fn store(
    state: &AppState,
    raw: Vec<u8>,
    envelope: Envelope,
    tags: &[String],
) -> Result<Summary, String> {
    let summary = state
        .store
        .insert(raw, envelope, tags)
        .await
        .map_err(|e| e.to_string())?;
    if !state.quiet {
        crate::smtp::log_received(&summary);
    }
    Ok(summary)
}

async fn store_draft(
    state: &AppState,
    draft: &Draft,
    bcc: &[String],
    tags: &[String],
) -> Result<Summary, String> {
    let now = id::now_ms();
    let message_id = format!("{}@feathermail", id::next(now));
    let raw = compose::build(
        draft,
        &message_id,
        &DateTime::from_timestamp((now / 1000) as i64).to_rfc822(),
    );
    let envelope = Envelope {
        from: bare_address(&draft.from),
        to: draft
            .to
            .iter()
            .chain(&draft.cc)
            .chain(bcc)
            .map(|a| bare_address(a))
            .collect(),
        username: String::new(),
    };
    store(state, raw, envelope, tags).await
}

// ---------- Send API ----------

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct SendAddress {
    email: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SendAttachment {
    content: String,
    #[serde(default)]
    filename: String,
    #[serde(default)]
    content_type: String,
    #[serde(default, rename = "ContentID")]
    content_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SendRequest {
    from: SendAddress,
    #[serde(default)]
    to: Vec<SendAddress>,
    #[serde(default)]
    cc: Vec<SendAddress>,
    #[serde(default)]
    bcc: Vec<String>,
    #[serde(default)]
    reply_to: Vec<SendAddress>,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    text: String,
    #[serde(default, rename = "HTML")]
    html: String,
    #[serde(default)]
    attachments: Vec<SendAttachment>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
}

const RESERVED_HEADERS: [&str; 10] = [
    "to",
    "from",
    "cc",
    "bcc",
    "reply-to",
    "date",
    "subject",
    "content-type",
    "mime-version",
    "x-tags",
];

fn plain_address(addr: &str) -> bool {
    addr.contains('@')
        && !addr
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | ','))
}

fn mailbox(field: &str, a: &SendAddress) -> Result<String, String> {
    let email = a.email.trim();
    if !plain_address(email) {
        return Err(format!("invalid {field} address: {email}"));
    }
    let name = a.name.replace(['"', '\\'], "");
    Ok(if name.trim().is_empty() {
        email.to_owned()
    } else {
        format!("\"{}\" <{email}>", name.trim())
    })
}

fn mailboxes(field: &str, list: &[SendAddress]) -> Result<Vec<String>, String> {
    list.iter().map(|a| mailbox(field, a)).collect()
}

fn send_draft(send: SendRequest) -> Result<(Draft, Vec<String>, Vec<String>), String> {
    if let Some(bad) = send.bcc.iter().find(|a| !plain_address(a.trim())) {
        return Err(format!("invalid Bcc address: {bad}"));
    }
    if let Some(key) = send
        .headers
        .keys()
        .find(|k| RESERVED_HEADERS.contains(&k.to_ascii_lowercase().as_str()))
    {
        return Err(format!("cannot overwrite header: \"{key}\""));
    }
    let mut attachments = Vec::new();
    for a in send.attachments {
        // Data URLs work too: everything up to the last comma is a prefix.
        let data = a.content.rsplit(',').next().unwrap_or_default();
        let content = base64::decode(data.as_bytes())
            .ok_or_else(|| format!("attachment {} is not base64", a.filename))?;
        attachments.push(Attachment {
            filename: a.filename,
            content_type: a.content_type,
            content,
            content_id: Some(a.content_id).filter(|c| !c.is_empty()),
        });
    }
    let draft = Draft {
        from: mailbox("From", &send.from)?,
        to: mailboxes("To", &send.to)?,
        cc: mailboxes("Cc", &send.cc)?,
        reply_to: mailboxes("Reply-To", &send.reply_to)?,
        subject: send.subject,
        text: Some(send.text).filter(|t| !t.is_empty()),
        html: Some(send.html).filter(|h| !h.is_empty()),
        headers: send.headers.into_iter().collect(),
        attachments,
    };
    let bcc = send.bcc.iter().map(|a| a.trim().to_owned()).collect();
    Ok((draft, bcc, send.tags))
}

/// `POST /api/v1/send`: stores a message built from JSON fields.
async fn send_message(State(state): Shared, body: axum::body::Bytes) -> Response {
    let error =
        |status: StatusCode, msg: String| (status, Json(json!({ "Error": msg }))).into_response();
    let send: SendRequest = match serde_json::from_slice(&body) {
        Ok(send) => send,
        Err(e) => return error(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let (draft, bcc, tags) = match send_draft(send) {
        Ok(parts) => parts,
        Err(msg) => return error(StatusCode::BAD_REQUEST, msg),
    };
    match store_draft(&state, &draft, &bcc, &tags).await {
        Ok(summary) => Json(json!({ "ID": summary.id })).into_response(),
        Err(msg) => error(StatusCode::INTERNAL_SERVER_ERROR, msg),
    }
}

// ---------- Resend ----------

#[derive(Deserialize, Default)]
#[serde(untagged)]
enum OneOrMany {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn into_vec(self) -> Vec<String> {
        match self {
            Self::None => Vec::new(),
            Self::One(s) => vec![s],
            Self::Many(v) => v,
        }
    }
}

#[derive(Deserialize)]
struct ResendAttachment {
    content: Option<String>,
    filename: Option<String>,
    path: Option<String>,
    content_type: Option<String>,
    content_id: Option<String>,
}

#[derive(Deserialize)]
struct ResendTag {
    name: String,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct ResendTemplate {
    id: String,
    #[serde(default)]
    variables: Value,
}

#[derive(Deserialize)]
struct ResendEmail {
    from: Option<String>,
    #[serde(default)]
    to: OneOrMany,
    subject: Option<String>,
    #[serde(default)]
    cc: OneOrMany,
    #[serde(default)]
    bcc: OneOrMany,
    #[serde(default, alias = "replyTo")]
    reply_to: OneOrMany,
    html: Option<String>,
    text: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, Value>,
    #[serde(default)]
    attachments: Vec<ResendAttachment>,
    #[serde(default)]
    tags: Vec<ResendTag>,
    template: Option<ResendTemplate>,
}

fn resend_error(status: StatusCode, name: &str, message: impl Into<String>) -> Response {
    let message = message.into();
    (
        status,
        Json(json!({ "statusCode": status.as_u16(), "name": name, "message": message })),
    )
        .into_response()
}

fn resend_draft(email: ResendEmail) -> Result<(Draft, Vec<String>, Vec<String>), String> {
    let to = email.to.into_vec();
    if to.is_empty() {
        return Err("Missing `to` field.".into());
    }
    let Some(from) = email.from.filter(|f| !f.trim().is_empty()) else {
        return Err("Missing `from` field.".into());
    };
    let mut text = email.text;
    let mut subject = email.subject;
    if let Some(template) = &email.template {
        let variables = serde_json::to_string_pretty(&template.variables).unwrap_or_default();
        text.get_or_insert_with(|| format!("Resend template {}\n\n{variables}", template.id));
        subject.get_or_insert_with(|| format!("Template {}", template.id));
    }
    let Some(subject) = subject else {
        return Err("Missing `subject` field.".into());
    };
    let mut attachments = Vec::new();
    for a in email.attachments {
        let Some(content) = a.content else {
            // Remote `path` attachments would need an outbound fetch; skip them.
            if let Some(path) = a.path {
                eprintln!(
                    "feathermail: resend attachment {path} skipped (remote paths are not fetched)"
                );
            }
            continue;
        };
        let content =
            base64::decode(content.as_bytes()).ok_or("Attachment content must be base64.")?;
        attachments.push(Attachment {
            filename: a.filename.unwrap_or_else(|| "attachment".into()),
            content_type: a.content_type.unwrap_or_default(),
            content,
            content_id: a.content_id,
        });
    }
    let headers = email
        .headers
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string()),
            )
        })
        .collect();
    let draft = Draft {
        from,
        to,
        cc: email.cc.into_vec(),
        reply_to: email.reply_to.into_vec(),
        subject,
        text,
        html: email.html,
        headers,
        attachments,
    };
    let mut tags = vec!["resend".to_owned()];
    tags.extend(email.tags.into_iter().map(|t| tag(t.name, t.value)));
    Ok((draft, email.bcc.into_vec(), tags))
}

/// Provider tags become `name:value`, or just `name` without a value.
fn tag(name: String, value: String) -> String {
    if value.is_empty() {
        name
    } else {
        format!("{name}:{value}")
    }
}

async fn resend_one(state: &AppState, body: Value) -> Result<String, Response> {
    let email: ResendEmail = serde_json::from_value(body).map_err(|e| {
        resend_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation_error",
            e.to_string(),
        )
    })?;
    let (draft, bcc, tags) = resend_draft(email)
        .map_err(|m| resend_error(StatusCode::UNPROCESSABLE_ENTITY, "validation_error", m))?;
    let summary = store_draft(state, &draft, &bcc, &tags)
        .await
        .map_err(|m| resend_error(StatusCode::INTERNAL_SERVER_ERROR, "application_error", m))?;
    Ok(summary.id)
}

async fn resend_send(State(state): Shared, Json(body): Json<Value>) -> Response {
    match resend_one(&state, body).await {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(response) => response,
    }
}

async fn resend_batch(State(state): Shared, Json(body): Json<Vec<Value>>) -> Response {
    let mut ids = Vec::new();
    for email in body {
        match resend_one(&state, email).await {
            Ok(id) => ids.push(json!({ "id": id })),
            Err(response) => return response,
        }
    }
    Json(json!({ "data": ids })).into_response()
}

async fn resend_get(State(state): Shared, Path(id): Path<String>) -> Response {
    let Some(msg) = state.store.message(&id).await else {
        return resend_error(StatusCode::NOT_FOUND, "not_found", "Email not found");
    };
    let d = mail::detail(&msg.summary, &msg.envelope, &msg.raw);
    let list = |v: &[mail::Address]| v.iter().map(|a| a.address.clone()).collect::<Vec<_>>();
    Json(json!({
        "object": "email",
        "id": d.id,
        "to": list(&d.to),
        "from": d.from.map(|a| a.to_string()).unwrap_or_default(),
        "created_at": d.created,
        "subject": d.subject,
        "html": if d.html.is_empty() { Value::Null } else { Value::String(d.html) },
        "text": d.text,
        "cc": list(&d.cc),
        "bcc": list(&d.bcc),
        "reply_to": list(&d.reply_to),
        "last_event": "delivered",
    }))
    .into_response()
}

// ---------- Amazon SES v2 ----------

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct SesDestination {
    to_addresses: Vec<String>,
    cc_addresses: Vec<String>,
    bcc_addresses: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SesData {
    data: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct SesBody {
    text: Option<SesData>,
    html: Option<SesData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SesHeader {
    name: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SesAttachment {
    raw_content: String,
    file_name: String,
    content_type: Option<String>,
    content_id: Option<String>,
    content_disposition: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SesSimple {
    subject: Option<SesData>,
    #[serde(default)]
    body: SesBody,
    #[serde(default)]
    headers: Vec<SesHeader>,
    #[serde(default)]
    attachments: Vec<SesAttachment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SesTemplate {
    template_name: Option<String>,
    template_arn: Option<String>,
    template_data: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct SesContent {
    simple: Option<SesSimple>,
    raw: Option<SesData>,
    template: Option<SesTemplate>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SesTag {
    name: String,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct SesV2Request {
    from_email_address: Option<String>,
    destination: SesDestination,
    reply_to_addresses: Vec<String>,
    content: SesContent,
    email_tags: Vec<SesTag>,
}

fn ses_v2_error(message: impl Into<String>) -> Response {
    let message = message.into();
    (
        StatusCode::BAD_REQUEST,
        [("x-amzn-ErrorType", "BadRequestException")],
        Json(json!({ "message": message })),
    )
        .into_response()
}

async fn ses_v2(State(state): Shared, body: axum::body::Bytes) -> Response {
    let req: SesV2Request = match serde_json::from_slice(&body) {
        Ok(req) => req,
        Err(e) => return ses_v2_error(format!("Invalid request: {e}")),
    };
    let mut tags = vec!["ses".to_owned()];
    tags.extend(req.email_tags.into_iter().map(|t| tag(t.name, t.value)));
    let dest = req.destination;
    let result = if let Some(raw) = req.content.raw {
        let Some(raw) = base64::decode(raw.data.as_bytes()) else {
            return ses_v2_error("Content.Raw.Data must be base64");
        };
        let envelope = Envelope {
            from: req
                .from_email_address
                .as_deref()
                .map(bare_address)
                .unwrap_or_default(),
            to: dest
                .to_addresses
                .iter()
                .chain(&dest.cc_addresses)
                .chain(&dest.bcc_addresses)
                .map(|a| bare_address(a))
                .collect(),
            username: String::new(),
        };
        store(&state, raw, envelope, &tags).await
    } else {
        let Some(from) = req.from_email_address else {
            return ses_v2_error("FromEmailAddress is required");
        };
        let mut draft = Draft {
            from,
            to: dest.to_addresses,
            cc: dest.cc_addresses,
            reply_to: req.reply_to_addresses,
            ..Draft::default()
        };
        if let Some(simple) = req.content.simple {
            draft.subject = simple.subject.map(|s| s.data).unwrap_or_default();
            draft.text = simple.body.text.map(|t| t.data);
            draft.html = simple.body.html.map(|t| t.data);
            draft.headers = simple
                .headers
                .into_iter()
                .map(|h| (h.name, h.value))
                .collect();
            for a in simple.attachments {
                let Some(content) = base64::decode(a.raw_content.as_bytes()) else {
                    return ses_v2_error("Attachment RawContent must be base64");
                };
                let inline = a
                    .content_disposition
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case("INLINE"));
                draft.attachments.push(Attachment {
                    filename: a.file_name,
                    content_type: a.content_type.unwrap_or_default(),
                    content,
                    content_id: a.content_id.filter(|_| inline),
                });
            }
        } else if let Some(t) = req.content.template {
            let name = t.template_name.or(t.template_arn).unwrap_or_default();
            draft.subject = format!("Template {name}");
            draft.text = Some(format!(
                "SES template {name}\n\n{}",
                t.template_data.unwrap_or_default()
            ));
        } else {
            return ses_v2_error("Content must contain Simple, Raw or Template");
        }
        store_draft(&state, &draft, &dest.bcc_addresses, &tags).await
    };
    match result {
        Ok(summary) => Json(json!({ "MessageId": summary.id })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "message": e })),
        )
            .into_response(),
    }
}

// ---------- Amazon SES v1 (Query API) ----------

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn ses_v1_xml(status: StatusCode, body: String) -> Response {
    (status, [(header::CONTENT_TYPE, "text/xml")], body).into_response()
}

fn ses_v1_error(code: &str, message: &str) -> Response {
    ses_v1_xml(
        StatusCode::BAD_REQUEST,
        format!(
            "<ErrorResponse xmlns=\"http://ses.amazonaws.com/doc/2010-12-01/\"><Error><Type>Sender</Type><Code>{code}</Code><Message>{}</Message></Error><RequestId>{}</RequestId></ErrorResponse>",
            xml_escape(message),
            id::next(id::now_ms())
        ),
    )
}

/// Values of `Prefix.1`, `Prefix.2`, … in index order.
fn members(params: &[(String, String)], prefix: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = params
        .iter()
        .filter_map(|(k, v)| k.strip_prefix(prefix)?.parse().ok().map(|n| (n, v.clone())))
        .collect();
    found.sort_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, v)| v).collect()
}

async fn ses_v1(State(state): Shared, Form(params): Form<Vec<(String, String)>>) -> Response {
    let get = |key: &str| {
        params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let action = get("Action").unwrap_or_default();
    let mut ses_tags: BTreeMap<usize, (String, String)> = BTreeMap::new();
    for (key, value) in &params {
        let Some((n, field)) = key
            .strip_prefix("Tags.member.")
            .and_then(|rest| rest.split_once('.'))
        else {
            continue;
        };
        let Ok(n) = n.parse() else { continue };
        let entry = ses_tags.entry(n).or_default();
        match field {
            "Name" => entry.0 = value.clone(),
            "Value" => entry.1 = value.clone(),
            _ => {}
        }
    }
    let mut tags = vec!["ses".to_owned()];
    tags.extend(
        ses_tags
            .into_values()
            .filter(|(name, _)| !name.is_empty())
            .map(|(name, value)| tag(name, value)),
    );
    let result = match action.as_str() {
        "SendRawEmail" => {
            let Some(raw) = get("RawMessage.Data").and_then(|d| base64::decode(d.as_bytes()))
            else {
                return ses_v1_error("InvalidParameterValue", "RawMessage.Data must be base64");
            };
            let envelope = Envelope {
                from: get("Source")
                    .as_deref()
                    .map(bare_address)
                    .unwrap_or_default(),
                to: members(&params, "Destinations.member.")
                    .iter()
                    .map(|a| bare_address(a))
                    .collect(),
                username: String::new(),
            };
            store(&state, raw, envelope, &tags).await
        }
        "SendEmail" => {
            let Some(from) = get("Source") else {
                return ses_v1_error("InvalidParameterValue", "Source is required");
            };
            let draft = Draft {
                from,
                to: members(&params, "Destination.ToAddresses.member."),
                cc: members(&params, "Destination.CcAddresses.member."),
                reply_to: members(&params, "ReplyToAddresses.member."),
                subject: get("Message.Subject.Data").unwrap_or_default(),
                text: get("Message.Body.Text.Data"),
                html: get("Message.Body.Html.Data"),
                ..Draft::default()
            };
            let bcc = members(&params, "Destination.BccAddresses.member.");
            store_draft(&state, &draft, &bcc, &tags).await
        }
        other => {
            return ses_v1_error(
                "InvalidAction",
                &format!("feathermail does not mock the SES action {other:?}"),
            );
        }
    };
    match result {
        Ok(summary) => ses_v1_xml(
            StatusCode::OK,
            format!(
                "<{action}Response xmlns=\"http://ses.amazonaws.com/doc/2010-12-01/\"><{action}Result><MessageId>{}</MessageId></{action}Result><ResponseMetadata><RequestId>{}</RequestId></ResponseMetadata></{action}Response>",
                summary.id,
                id::next(id::now_ms())
            ),
        ),
        Err(e) => ses_v1_error("InternalFailure", &e),
    }
}
