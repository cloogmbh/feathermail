//! MCP server over Streamable HTTP at `/mcp`: stateless, one JSON response per
//! request. Serves modern clients (per-request `_meta`, `server/discover`) and
//! legacy clients that open with `initialize`.

use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{self, AppState, Shared};
use crate::mail::Summary;
use crate::search;

/// Newest first; all but the first open with an `initialize` handshake.
const SUPPORTED: &[&str] = &["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26"];
const LATEST: &str = SUPPORTED[0];
const LEGACY: &[&str] = SUPPORTED.split_at(1).1;
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";

const INSTRUCTIONS: &str = "feathermail catches the email an app sends during development and tests. \
To test an email flow: call delete_messages for a clean inbox, trigger the action in the app, then call \
wait_for_message with a filter such as to or subject (pass new: true to ignore mail that arrived earlier). \
Use get_codes or get_links on the returned ID to continue the flow, and get_message to check the content.";

#[derive(Debug, PartialEq)]
struct Request {
    /// `None` for a notification.
    id: Option<Value>,
    method: String,
    params: Value,
}

#[derive(Debug, PartialEq)]
struct RpcError(StatusCode, i64, String, Option<Value>);

fn error(status: StatusCode, code: i64, message: impl Into<String>) -> RpcError {
    RpcError(status, code, message.into(), None)
}

fn invalid(message: &str) -> RpcError {
    error(StatusCode::BAD_REQUEST, -32600, message)
}

fn mismatch(header: &str, sent: Option<&str>, body: &str) -> Result<(), RpcError> {
    match sent == Some(body) {
        true => Ok(()),
        false => Err(error(
            StatusCode::BAD_REQUEST,
            -32020,
            format!("Header mismatch: {header} header {sent:?} does not match body value {body:?}"),
        )),
    }
}

fn unsupported(requested: &str) -> RpcError {
    let data = json!({ "supported": SUPPORTED, "requested": requested });
    RpcError(
        StatusCode::BAD_REQUEST,
        -32022,
        "Unsupported protocol version".into(),
        Some(data),
    )
}

impl RpcError {
    fn into_response(self, id: Option<Value>) -> Response {
        let mut body = json!({ "jsonrpc": "2.0", "error": { "code": self.1, "message": self.2 } });
        if let Some(data) = self.3 {
            body["error"]["data"] = data;
        }
        if let Some(id) = id {
            body["id"] = id;
        }
        (self.0, Json(body)).into_response()
    }
}

fn parse(body: &[u8]) -> Result<Request, RpcError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|e| error(StatusCode::BAD_REQUEST, -32700, format!("Parse error: {e}")))?;
    let Value::Object(mut msg) = value else {
        return Err(invalid(if value.is_array() {
            "Batch requests are not supported: send one JSON-RPC message per POST"
        } else {
            "Expected a JSON-RPC request object"
        }));
    };
    if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(invalid("jsonrpc must be \"2.0\""));
    }
    let id = msg.remove("id");
    if id
        .as_ref()
        .is_some_and(|id| !id.is_string() && !id.is_number())
    {
        return Err(invalid("id must be a string or number"));
    }
    let Some(Value::String(method)) = msg.remove("method") else {
        return Err(invalid("method is required"));
    };
    let params = msg.remove("params").unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return Err(invalid("params must be an object"));
    }
    Ok(Request { id, method, params })
}

/// The request metadata headers the transport mirrors from the body.
#[derive(Default, Clone, Copy)]
struct Mirrored<'a> {
    version: Option<&'a str>,
    method: Option<&'a str>,
    name: Option<&'a str>,
}

/// Returns whether the request speaks the modern, `_meta` based protocol.
fn check_version(req: &Request, h: Mirrored) -> Result<bool, RpcError> {
    let Some(version) = req.params["_meta"][VERSION_KEY].as_str() else {
        return match h.version {
            Some(v) if v == LATEST => Err(error(
                StatusCode::BAD_REQUEST,
                -32020,
                format!(
                    "Header mismatch: MCP-Protocol-Version is {v} but _meta has no {VERSION_KEY}"
                ),
            )),
            Some(v) if !LEGACY.contains(&v) => Err(unsupported(v)),
            _ => Ok(false),
        };
    };
    mismatch("MCP-Protocol-Version", h.version, version)?;
    if version != LATEST {
        return Err(unsupported(version));
    }
    mismatch("Mcp-Method", h.method, &req.method)?;
    if req.method == "tools/call" {
        let name = h.name.map(|n| {
            n.strip_prefix("=?base64?")
                .and_then(|n| n.strip_suffix("?="))
                .and_then(|n| crate::base64::decode(n.as_bytes()))
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_else(|| n.to_owned())
        });
        let body = req.params["name"].as_str().unwrap_or_default();
        mismatch("Mcp-Name", name.as_deref(), body)?;
    }
    Ok(true)
}

fn legacy_version(requested: Option<&str>) -> &'static str {
    LEGACY
        .iter()
        .find(|v| Some(**v) == requested)
        .unwrap_or(&LEGACY[0])
}

/// A browser page may only call `/mcp` from the server's own loopback origin,
/// so a DNS rebinding page whose Origin matches its Host is still refused.
fn origin_allowed(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let origin = origin.to_str().ok().and_then(|o| o.split_once("://"));
    host.is_some_and(crate::api::is_loopback_host) && origin.map(|(_, rest)| rest) == host
}

pub async fn handle(State(state): Shared, headers: HeaderMap, body: Bytes) -> Response {
    if !origin_allowed(&headers) {
        return error(StatusCode::FORBIDDEN, -32600, "Origin not allowed").into_response(None);
    }
    let req = match parse(&body) {
        Ok(req) => req,
        Err(e) => return e.into_response(None),
    };
    let Some(id) = req.id.clone() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let mirrored = Mirrored {
        version: header("mcp-protocol-version"),
        method: header("mcp-method"),
        name: header("mcp-name"),
    };
    let result = match check_version(&req, mirrored) {
        Ok(modern) => dispatch(&state, &req, modern).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(mut result) => {
            result["resultType"] = json!("complete");
            Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
        }
        Err(e) => e.into_response(Some(id)),
    }
}

async fn dispatch(state: &AppState, req: &Request, modern: bool) -> Result<Value, RpcError> {
    let server_info = json!({ "name": "feathermail", "version": env!("CARGO_PKG_VERSION") });
    Ok(match req.method.as_str() {
        "initialize" => json!({
            "protocolVersion": legacy_version(req.params["protocolVersion"].as_str()),
            "capabilities": { "tools": {} },
            "serverInfo": server_info,
            "instructions": INSTRUCTIONS,
        }),
        "server/discover" => json!({
            "supportedVersions": SUPPORTED,
            "capabilities": { "tools": {} },
            "instructions": INSTRUCTIONS,
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info },
            "ttlMs": 3_600_000,
            "cacheScope": "public",
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools(), "ttlMs": 3_600_000, "cacheScope": "public" }),
        "tools/call" => {
            let name = req.params["name"].as_str().unwrap_or_default();
            if !tools()
                .as_array()
                .is_some_and(|t| t.iter().any(|t| t["name"] == name))
            {
                return Err(error(
                    StatusCode::OK,
                    -32602,
                    format!("Unknown tool: {name}"),
                ));
            }
            let args = req.params.get("arguments").cloned().unwrap_or(json!({}));
            let result = match serde_json::from_value::<Args>(args) {
                Ok(args) => run(state, name, args).await,
                Err(e) => Err(format!("Invalid arguments for {name}: {e}")),
            };
            match result {
                Ok((text, structured)) => {
                    let mut result = json!({ "content": [{ "type": "text", "text": text }] });
                    if !structured.is_null() {
                        result["structuredContent"] = structured;
                    }
                    result
                }
                Err(text) => {
                    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
                }
            }
        }
        // Modern clients tell an unknown method from a legacy endpoint by the 404.
        method => {
            let status = if modern {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::OK
            };
            return Err(error(status, -32601, format!("Method not found: {method}")));
        }
    })
}

fn tools() -> Value {
    let id = json!({ "type": "string", "description": "Message ID, or \"latest\" (the default)" });
    let read_only = json!({ "readOnlyHint": true });
    json!([
        {
            "name": "list_messages",
            "description": "List caught messages, newest first, optionally filtered with a search query.",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string", "description": "Search terms: from:, to:, subject:, body:, tag:, is:unread, has:attachment, \"exact phrase\", -term to exclude" },
                "limit": { "type": "integer", "minimum": 1, "description": "Maximum number of messages (default 20)" },
            } },
            "annotations": read_only,
        },
        {
            "name": "get_message",
            "description": "Read one message: summary and plain text body by default, or its HTML, all headers or raw source.",
            "inputSchema": { "type": "object", "properties": {
                "id": id,
                "format": { "type": "string", "enum": ["text", "html", "headers", "raw"], "description": "What to return (default text)" },
            } },
            "annotations": read_only,
        },
        {
            "name": "wait_for_message",
            "description": "Wait for a matching message and return its summary; mail that already arrived counts too unless new is true.",
            "inputSchema": { "type": "object", "properties": {
                "to": { "type": "string", "description": "Recipient contains this" },
                "from": { "type": "string", "description": "Sender contains this" },
                "subject": { "type": "string", "description": "Subject contains this" },
                "contains": { "type": "string", "description": "Text anywhere in the message" },
                "query": { "type": "string", "description": "Extra search terms, same syntax as list_messages" },
                "timeout_seconds": { "type": "integer", "minimum": 0, "maximum": 300, "description": "How long to wait (default 30, max 300)" },
                "new": { "type": "boolean", "description": "Only mail that arrives after this call" },
            } },
            "annotations": read_only,
        },
        {
            "name": "get_codes",
            "description": "Extract verification and one time codes from a message, best match first.",
            "inputSchema": { "type": "object", "properties": { "id": id } },
            "annotations": read_only,
        },
        {
            "name": "get_links",
            "description": "Extract the links from a message's text and HTML body.",
            "inputSchema": { "type": "object", "properties": { "id": id } },
            "annotations": read_only,
        },
        {
            "name": "delete_messages",
            "description": "Delete the given messages, or every message when ids is omitted.",
            "inputSchema": { "type": "object", "properties": {
                "ids": { "type": "array", "items": { "type": "string" }, "description": "Message IDs to delete; omit to delete all messages" },
            } },
            "annotations": { "destructiveHint": true, "idempotentHint": true },
        },
    ])
}

#[derive(Deserialize)]
struct Args {
    query: Option<String>,
    limit: Option<usize>,
    id: Option<String>,
    format: Option<String>,
    to: Option<String>,
    from: Option<String>,
    subject: Option<String>,
    contains: Option<String>,
    timeout_seconds: Option<u64>,
    new: Option<bool>,
    ids: Option<Vec<String>>,
}

/// Short text for the model plus the HTTP API's JSON (null for none), or the error text.
async fn run(state: &AppState, name: &str, a: Args) -> Result<(String, Value), String> {
    let id = a.id.as_deref().unwrap_or("latest");
    let missing = |e: api::ApiError| match e.0 {
        StatusCode::NOT_FOUND => {
            format!("No message {id:?}. Call list_messages to see what arrived.")
        }
        _ => e.1,
    };
    let lines = |items: &[String], what: &str, id: &str| match items.is_empty() {
        true => format!("No {what} found in message {id}."),
        false => items.join("\n"),
    };
    Ok(match (name, a.format.as_deref().unwrap_or("text")) {
        ("list_messages", _) => {
            let query = a.query.as_deref().unwrap_or_default();
            let page = api::list_page(state, query, 0, a.limit.unwrap_or(20));
            let head = format!("{} of {} messages", page.count, page.messages_count);
            let text = std::iter::once(head).chain(page.messages.iter().map(line));
            (text.collect::<Vec<_>>().join("\n"), to_value(&page))
        }
        ("get_message", format @ ("text" | "html")) => {
            let d = api::read_detail(state, id).await.map_err(missing)?;
            let body = match (format, d.text.trim(), d.html.trim()) {
                ("html", _, "") => "(no HTML part)",
                ("html", _, html) => html,
                (_, "", "") => "(empty body)",
                (_, "", _) => "(no plain text part: use format \"html\")",
                (_, text, _) => text,
            };
            let to: Vec<String> = d.to.iter().map(ToString::to_string).collect();
            let from = d.from.as_ref().map(ToString::to_string).unwrap_or_default();
            let text = format!(
                "ID: {}\nFrom: {from}\nTo: {}\nSubject: {}\nReceived: {}\nAttachments: {}\n\n{body}",
                d.id,
                to.join(", "),
                d.subject,
                d.created,
                d.attachments.len(),
            );
            (text, to_value(&d))
        }
        ("get_message", "headers") => {
            let msg = api::load(state, id).await.map_err(missing)?;
            let headers = to_value(&crate::mail::headers(&msg.raw));
            (headers.to_string(), headers)
        }
        ("get_message", "raw") => {
            let msg = api::load(state, id).await.map_err(missing)?;
            (String::from_utf8_lossy(&msg.raw).into_owned(), Value::Null)
        }
        ("get_message", other) => {
            return Err(format!(
                "Unknown format {other:?}: use text, html, headers or raw."
            ));
        }
        ("wait_for_message", _) => {
            let (to, from, subject) = (a.to.as_deref(), a.from.as_deref(), a.subject.as_deref());
            let query = search::with_filters(
                a.query.into_iter().collect(),
                to,
                from,
                subject,
                a.contains.as_deref(),
            );
            let secs = a.timeout_seconds.unwrap_or(30).min(300);
            let new = a.new.unwrap_or(false);
            match api::wait_for(state, &query, Duration::from_secs(secs), None, new).await {
                Ok(s) => (format!("Received {}", line(&s)), to_value(&s)),
                Err(e) if e.0 == StatusCode::REQUEST_TIMEOUT => {
                    return Err(format!(
                        "No message matching {:?} arrived within {secs}s. Check the filter and that the app sends mail to SMTP port {}.",
                        if query.is_empty() { "*" } else { &query },
                        state.smtp_port
                    ));
                }
                Err(e) => return Err(e.1),
            }
        }
        ("get_codes", _) => {
            let r = api::codes_of(state, id).await.map_err(missing)?;
            (lines(&r.codes, "codes", &r.id), to_value(&r))
        }
        ("get_links", _) => {
            let r = api::links_of(state, id).await.map_err(missing)?;
            (lines(&r.links, "links", &r.id), to_value(&r))
        }
        ("delete_messages", _) => {
            let deleted = match a.ids {
                Some(ids) => state.store.delete(&ids).await.len(),
                None => state.store.clear().await,
            };
            (
                format!("Deleted {deleted} messages."),
                json!({ "Deleted": deleted }),
            )
        }
        (other, _) => return Err(format!("Unknown tool: {other}")),
    })
}

fn line(s: &Summary) -> String {
    let from = s.from.as_ref().map(ToString::to_string).unwrap_or_default();
    format!("{}  {}  {from}  {:?}", s.id, s.created, s.subject)
}

fn to_value(value: &impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(body: &str) -> Request {
        parse(body.as_bytes()).unwrap()
    }

    #[test]
    fn parses_requests_and_notifications() {
        let r = req(r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#);
        assert_eq!(
            (r.id, r.method.as_str(), r.params),
            (Some(json!(7)), "tools/list", json!({}))
        );
        assert_eq!(
            req(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).id,
            None
        );
        assert_eq!(parse(b"{").unwrap_err().1, -32700);
        for bad in [
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
            r#"{"id":1,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[]}"#,
        ] {
            assert_eq!(parse(bad.as_bytes()).unwrap_err().1, -32600, "{bad}");
        }
    }

    #[test]
    fn negotiates_versions_per_era() {
        assert_eq!(legacy_version(Some("2025-06-18")), "2025-06-18");
        assert_eq!(legacy_version(Some(LATEST)), "2025-11-25");
        assert_eq!(legacy_version(None), "2025-11-25");

        let code = |r: &Request, h| check_version(r, h).map_err(|e| (e.0, e.1));
        let version = |v| Mirrored {
            version: Some(v),
            ..Default::default()
        };
        let legacy = req(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
        assert_eq!(code(&legacy, Mirrored::default()), Ok(false));
        assert_eq!(code(&legacy, version("2025-03-26")), Ok(false));
        assert_eq!(
            code(&legacy, version("2024-11-05")),
            Err((StatusCode::BAD_REQUEST, -32022))
        );
        assert_eq!(
            code(&legacy, version(LATEST)),
            Err((StatusCode::BAD_REQUEST, -32020))
        );

        let modern = req(&format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"get_codes","_meta":{{"{VERSION_KEY}":"{LATEST}"}}}}}}"#
        ));
        let ok = Mirrored {
            version: Some(LATEST),
            method: Some("tools/call"),
            name: Some("get_codes"),
        };
        assert_eq!(code(&modern, ok), Ok(true));
        assert_eq!(
            code(
                &modern,
                Mirrored {
                    name: Some("=?base64?Z2V0X2NvZGVz?="),
                    ..ok
                }
            ),
            Ok(true)
        );
        for bad in [
            Mirrored {
                name: Some("get_links"),
                ..ok
            },
            Mirrored { method: None, ..ok },
        ] {
            assert_eq!(code(&modern, bad), Err((StatusCode::BAD_REQUEST, -32020)));
        }
        let future = req(&format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"_meta":{{"{VERSION_KEY}":"2099-01-01"}}}}}}"#
        ));
        assert_eq!(
            code(&future, version("2099-01-01")),
            Err((StatusCode::BAD_REQUEST, -32022))
        );
    }

    #[test]
    fn only_loopback_origins_pass() {
        let allowed = |origin: &str, host: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::ORIGIN, origin.parse().unwrap());
            h.insert(header::HOST, host.parse().unwrap());
            origin_allowed(&h)
        };
        assert!(origin_allowed(&HeaderMap::new()));
        assert!(allowed("http://localhost:8025", "localhost:8025"));
        assert!(allowed("http://[::1]:8025", "[::1]:8025"));
        assert!(!allowed("http://evil.test:8025", "evil.test:8025"));
        assert!(!allowed("http://localhost:3000", "localhost:8025"));
        assert!(!allowed("null", "localhost:8025"));
    }
}
