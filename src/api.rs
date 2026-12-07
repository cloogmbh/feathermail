use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

use crate::extract;
use crate::id::now_ms;
use crate::mail::{self, Summary};
use crate::relay::{self, RelayConfig};
use crate::search;
use crate::store::{Event, Store};

pub struct AppState {
    pub store: Arc<Store>,
    pub relay: Option<RelayConfig>,
    pub started: Instant,
    pub quiet: bool,
    pub smtp_port: u16,
    /// Largest accepted message in bytes, also the cap for JSON send requests.
    pub max_size: usize,
    /// Bound to a loopback address: only loopback Host names are served.
    pub loopback_only: bool,
}

pub type Shared = State<Arc<AppState>>;

pub struct ApiError(pub StatusCode, pub String);

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, msg.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "message not found".into())
}

type ApiResult<T = Response> = Result<T, ApiError>;

pub fn router(state: Arc<AppState>) -> Router {
    // JSON carries attachments as base64, a third larger than the mail itself.
    let body_limit = state.max_size / 3 * 4 + 64 * 1024;
    Router::new()
        .route(
            "/",
            get(|| {
                asset(
                    "text/html; charset=utf-8",
                    include_str!("../web/index.html"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../web/app.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| asset("text/css; charset=utf-8", include_str!("../web/style.css"))),
        )
        .route(
            "/favicon.svg",
            get(|| asset("image/svg+xml", include_str!("../web/favicon.svg"))),
        )
        .route("/livez", get(|| async { "ok" }))
        .route("/readyz", get(|| async { "ok" }))
        .route("/api/v1/info", get(info))
        .route(
            "/api/v1/messages",
            get(list).put(set_read).delete(delete_messages),
        )
        .route("/api/v1/search", get(list).delete(delete_search))
        .route("/api/v1/wait", get(wait))
        .route("/api/v1/message/{id}", get(message))
        .route("/api/v1/message/{id}/headers", get(headers))
        .route("/api/v1/message/{id}/raw", get(raw))
        .route("/api/v1/message/{id}/part/{part}", get(part))
        .route("/api/v1/message/{id}/links", get(links))
        .route("/api/v1/message/{id}/codes", get(codes))
        .route("/api/v1/message/{id}/release", post(release))
        .route("/api/v1/tags", get(tags).put(set_tags))
        .route("/api/events", get(events))
        .route("/view/{file}", get(view))
        .route(
            "/mcp",
            post(crate::mcp::handle).get(no_stream).delete(no_stream),
        )
        .merge(crate::providers::router())
        .layer(axum::extract::DefaultBodyLimit::max(body_limit))
        .layer(axum::middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

/// `localhost`, `*.localhost`, `127.x.x.x` or `[::1]`, with or without a port.
pub fn is_loopback_host(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let name = name.to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name == "[::1]"
        || name
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Blocks cross-site browser requests that change state (CSRF from any page the
/// developer visits) and stops browsers from sniffing message content as HTML.
/// On a loopback bind it also refuses foreign Host names, which is what a DNS
/// rebinding page sends after pointing its own domain at 127.0.0.1.
async fn guard(
    State(state): Shared,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let headers = request.headers();
    let foreign_host = state.loopback_only
        && headers
            .get(header::HOST)
            .is_some_and(|h| !h.to_str().is_ok_and(is_loopback_host));
    if foreign_host {
        return (
            StatusCode::FORBIDDEN,
            "feathermail only answers to localhost; bind --http to another address to serve other host names",
        )
            .into_response();
    }
    let writes = !matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    );
    let cross_site = headers
        .get("sec-fetch-site")
        .is_some_and(|v| v.as_bytes() == b"cross-site");
    let foreign_origin = headers.get(header::ORIGIN).is_some_and(|origin| {
        let origin = origin.to_str().unwrap_or_default();
        let host = headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default();
        origin.split_once("://").map(|(_, rest)| rest) != Some(host)
    });
    if writes && (cross_site || foreign_origin) {
        return (
            StatusCode::FORBIDDEN,
            "cross-origin requests are not allowed",
        )
            .into_response();
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// No server initiated stream and no sessions to end, so only POST is served.
async fn no_stream() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

async fn asset(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Info {
    version: &'static str,
    messages: usize,
    unread: usize,
    tags: std::collections::BTreeMap<String, usize>,
    storage: &'static str,
    relay: bool,
    smtp_port: u16,
    runtime_stats: RuntimeStats,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct RuntimeStats {
    uptime: u64,
}

async fn info(State(state): Shared) -> Json<Info> {
    let stats = state.store.stats();
    Json(Info {
        version: env!("CARGO_PKG_VERSION"),
        messages: stats.total,
        unread: stats.unread,
        tags: stats.tags,
        storage: if state.store.is_persistent() {
            "files"
        } else {
            "memory"
        },
        relay: state.relay.is_some(),
        smtp_port: state.smtp_port,
        runtime_stats: RuntimeStats {
            uptime: state.started.elapsed().as_secs(),
        },
    })
}

#[derive(Deserialize)]
struct ListParams {
    #[serde(default)]
    start: usize,
    limit: Option<usize>,
    #[serde(default)]
    query: String,
}

#[derive(Serialize, Deserialize)]
pub struct ListResponse {
    pub total: usize,
    pub unread: usize,
    pub count: usize,
    pub messages_count: usize,
    pub messages_unread: usize,
    pub start: usize,
    pub tags: Vec<String>,
    pub messages: Vec<Summary>,
}

async fn list(State(state): Shared, Query(p): Query<ListParams>) -> Json<ListResponse> {
    Json(list_page(&state, &p.query, p.start, p.limit.unwrap_or(50)))
}

pub fn list_page(state: &AppState, query: &str, start: usize, limit: usize) -> ListResponse {
    let query = search::Query::parse(query);
    let all = state.store.search(&query, None);
    let stats = state.store.stats();
    let messages_unread = all.iter().filter(|s| !s.read).count();
    let messages_count = all.len();
    let messages: Vec<Summary> = all.into_iter().skip(start).take(limit).collect();
    ListResponse {
        total: stats.total,
        unread: stats.unread,
        count: messages.len(),
        messages_count,
        messages_unread,
        start,
        tags: stats.tags.into_keys().collect(),
        messages,
    }
}

#[derive(Deserialize, Default)]
struct IdsBody {
    #[serde(rename = "IDs", default)]
    ids: Vec<String>,
    #[serde(rename = "Read", default)]
    read: bool,
    #[serde(rename = "Tags", default)]
    tags: Vec<String>,
}

fn ids_body(body: &[u8]) -> ApiResult<IdsBody> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(IdsBody::default());
    }
    serde_json::from_slice(body)
        .map_err(|e| ApiError::bad_request(format!("invalid JSON body: {e}")))
}

async fn set_read(State(state): Shared, body: Bytes) -> ApiResult<&'static str> {
    let body = ids_body(&body)?;
    let ids = (!body.ids.is_empty()).then_some(body.ids.as_slice());
    state.store.set_read(ids, body.read).await;
    Ok("ok")
}

async fn delete_messages(State(state): Shared, body: Bytes) -> ApiResult<&'static str> {
    let body = ids_body(&body)?;
    if body.ids.is_empty() {
        state.store.clear().await;
    } else {
        state.store.delete(&body.ids).await;
    }
    Ok("ok")
}

async fn delete_search(
    State(state): Shared,
    Query(p): Query<ListParams>,
) -> ApiResult<&'static str> {
    let query = search::Query::parse(&p.query);
    if query.is_empty() {
        return Err(ApiError::bad_request("query is required"));
    }
    let ids: Vec<String> = state
        .store
        .search(&query, None)
        .into_iter()
        .map(|s| s.id)
        .collect();
    state.store.delete(&ids).await;
    Ok("ok")
}

pub async fn load(state: &AppState, id: &str) -> ApiResult<crate::store::Message> {
    state.store.message(id).await.ok_or_else(not_found)
}

async fn message(State(state): Shared, Path(id): Path<String>) -> ApiResult<Json<mail::Detail>> {
    read_detail(&state, &id).await.map(Json)
}

/// The full message; opening it marks it read, like a mail client would.
pub async fn read_detail(state: &AppState, id: &str) -> ApiResult<mail::Detail> {
    let msg = load(state, id).await?;
    let mut detail = mail::detail(&msg.summary, &msg.envelope, &msg.raw);
    if !msg.summary.read {
        state
            .store
            .set_read(Some(std::slice::from_ref(&msg.summary.id)), true)
            .await;
        detail.read = true;
    }
    Ok(detail)
}

async fn headers(State(state): Shared, Path(id): Path<String>) -> ApiResult<Response> {
    let msg = load(&state, &id).await?;
    Ok(Json(mail::headers(&msg.raw)).into_response())
}

async fn raw(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    let msg = load(&state, &id).await?;
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        msg.raw.to_vec(),
    )
        .into_response())
}

const INLINE_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/bmp",
];

async fn part(State(state): Shared, Path((id, part)): Path<(String, String)>) -> ApiResult {
    let msg = load(&state, &id).await?;
    let data = mail::part(&msg.raw, &part)
        .ok_or(ApiError(StatusCode::NOT_FOUND, "part not found".into()))?;
    let name: String = data
        .file_name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Only raster images render inline; anything else (HTML, SVG, PDF) downloads.
    let inline = INLINE_TYPES.contains(&data.content_type.as_str());
    let disposition = HeaderValue::from_str(&format!(
        "{}; filename=\"{name}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        crate::client::encode_component(&data.file_name)
    ))
    .unwrap_or(HeaderValue::from_static("attachment"));
    let content_type = HeaderValue::from_str(&data.content_type)
        .unwrap_or(HeaderValue::from_static("application/octet-stream"));
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("sandbox; default-src 'none'"),
            ),
        ],
        data.body,
    )
        .into_response())
}

#[derive(Serialize, Deserialize)]
pub struct LinksResponse {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "Links")]
    pub links: Vec<String>,
}

async fn links(State(state): Shared, Path(id): Path<String>) -> ApiResult<Json<LinksResponse>> {
    links_of(&state, &id).await.map(Json)
}

pub async fn links_of(state: &AppState, id: &str) -> ApiResult<LinksResponse> {
    let msg = load(state, id).await?;
    let detail = mail::detail(&msg.summary, &msg.envelope, &msg.raw);
    Ok(LinksResponse {
        id: msg.summary.id,
        links: extract::links(&detail.text, &detail.html),
    })
}

#[derive(Serialize, Deserialize)]
pub struct CodesResponse {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "Codes")]
    pub codes: Vec<String>,
}

async fn codes(State(state): Shared, Path(id): Path<String>) -> ApiResult<Json<CodesResponse>> {
    codes_of(&state, &id).await.map(Json)
}

pub async fn codes_of(state: &AppState, id: &str) -> ApiResult<CodesResponse> {
    let msg = load(state, id).await?;
    let detail = mail::detail(&msg.summary, &msg.envelope, &msg.raw);
    Ok(CodesResponse {
        id: msg.summary.id,
        codes: extract::codes(&detail.subject, &detail.text),
    })
}

#[derive(Deserialize, Default)]
struct ReleaseBody {
    #[serde(rename = "To", default)]
    to: Vec<String>,
}

async fn release(
    State(state): Shared,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<&'static str> {
    let relay = state.relay.as_ref().ok_or_else(|| {
        ApiError::bad_request("release needs a relay: start the server with --relay")
    })?;
    let body: ReleaseBody = if body.is_empty() {
        ReleaseBody::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::bad_request(format!("invalid JSON body: {e}")))?
    };
    let msg = load(&state, &id).await?;
    let to = if body.to.is_empty() {
        msg.envelope.to.clone()
    } else {
        body.to
    };
    if to.is_empty() {
        return Err(ApiError::bad_request("no recipients"));
    }
    let from = match msg.envelope.from.as_str() {
        "" => msg
            .summary
            .from
            .as_ref()
            .map(|a| a.address.clone())
            .unwrap_or_default(),
        from => from.to_owned(),
    };
    relay::send(relay, &from, &to, &msg.raw)
        .await
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok("ok")
}

async fn tags(State(state): Shared) -> Json<Vec<String>> {
    Json(state.store.stats().tags.into_keys().collect())
}

async fn set_tags(State(state): Shared, body: Bytes) -> ApiResult<&'static str> {
    let body = ids_body(&body)?;
    if body.ids.is_empty() {
        return Err(ApiError::bad_request("IDs are required"));
    }
    state.store.set_tags(&body.ids, &body.tags).await;
    Ok("ok")
}

#[derive(Deserialize)]
struct WaitParams {
    #[serde(default)]
    query: String,
    timeout: Option<f64>,
    since: Option<f64>,
    #[serde(default)]
    new: bool,
}

async fn wait(State(state): Shared, Query(p): Query<WaitParams>) -> ApiResult<Json<Summary>> {
    let timeout = Duration::from_secs_f64(p.timeout.unwrap_or(30.0).clamp(0.0, 3600.0));
    wait_for(&state, &p.query, timeout, p.since, p.new)
        .await
        .map(Json)
}

/// Long poll: returns the newest message matching `query`, waiting for one to arrive.
pub async fn wait_for(
    state: &AppState,
    query: &str,
    timeout: Duration,
    since: Option<f64>,
    new: bool,
) -> ApiResult<Summary> {
    let query = search::Query::parse(query);
    let mut rx = state.store.subscribe();
    let after = if new {
        Some(now_ms())
    } else {
        since.map(|s| now_ms().saturating_sub((s.max(0.0) * 1000.0) as u64))
    };
    if !new && let Some(found) = state.store.search(&query, after).into_iter().next() {
        return Ok(found);
    }
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return Err(ApiError(StatusCode::REQUEST_TIMEOUT, "no matching message arrived in time".into())),
            event = rx.recv() => match event {
                Ok(Event::New(summary)) if state.store.matches(&summary.id, &query, after) => return Ok(summary),
                Err(RecvError::Lagged(_)) => {
                    if let Some(found) = state.store.search(&query, after).into_iter().next() {
                        return Ok(found);
                    }
                }
                Err(RecvError::Closed) => return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE, "shutting down".into())),
                Ok(_) => {}
            },
        }
    }
}

async fn events(State(state): Shared) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let rx = state.store.subscribe();
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let data = match rx.recv().await {
            Ok(event) => serde_json::to_string(&event).unwrap_or_default(),
            Err(RecvError::Lagged(_)) => r#"{"Type":"reload"}"#.to_owned(),
            Err(RecvError::Closed) => return None,
        };
        Some((Ok(SseEvent::default().data(data)), rx))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// Mail HTML can't run scripts or reach the API, even when opened directly.
const VIEW_CSP: &str = "sandbox allow-popups allow-popups-to-escape-sandbox; default-src 'none'; \
img-src * data: blob:; style-src * 'unsafe-inline'; font-src * data:; media-src * data:";

async fn view(State(state): Shared, Path(file): Path<String>) -> ApiResult {
    let (id, ext) = file.rsplit_once('.').ok_or_else(not_found)?;
    let msg = load(&state, id).await?;
    let detail = mail::detail(&msg.summary, &msg.envelope, &msg.raw);
    match ext {
        "html" => {
            let html = format!(
                "<base target=\"_blank\">\n{}",
                mail::html_for_view(&msg.summary.id, &detail)
            );
            Ok((
                [
                    (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                    (header::CONTENT_SECURITY_POLICY, VIEW_CSP),
                ],
                html,
            )
                .into_response())
        }
        "txt" => Ok((
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            detail.text,
        )
            .into_response()),
        "eml" => Ok((
            [
                (header::CONTENT_TYPE, "message/rfc822".to_owned()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}.eml\"", msg.summary.id),
                ),
            ],
            msg.raw.to_vec(),
        )
            .into_response()),
        _ => Err(not_found()),
    }
}

#[cfg(test)]
mod tests {
    use super::is_loopback_host;

    #[test]
    fn loopback_hosts() {
        for host in [
            "localhost:8025",
            "LOCALHOST",
            "app.localhost:8025",
            "127.0.0.1:8025",
            "127.0.0.2",
            "[::1]:8025",
            "[::1]",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "evil.test:8025",
            "localhost.evil.test",
            "10.0.0.1:8025",
            "",
            "[::2]:8025",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }
}
