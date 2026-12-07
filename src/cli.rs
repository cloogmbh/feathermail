use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::api::{CodesResponse, LinksResponse, ListResponse};
use crate::client::{self, Client, encode_component};
use crate::mail::{Detail, Summary};
use crate::relay::RelayConfig;
use crate::server::{self, ServeConfig};

const AGENT_GUIDE: &str = include_str!("../AGENTS.md");
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Parser)]
#[command(
    name = "feathermail",
    version,
    about = "A featherweight mail catcher for development and tests",
    after_help = "Exit codes: 0 ok, 1 error, 2 usage, 3 not found, 4 timeout, 5 server unreachable.\nAI agents: run `feathermail --help-agents` for a short usage guide."
)]
pub struct Cli {
    /// Server URL that client commands talk to
    #[arg(
        long,
        global = true,
        env = "FEATHERMAIL_URL",
        default_value = "http://127.0.0.1:8025"
    )]
    url: String,
    /// Print machine-readable JSON
    #[arg(long, global = true)]
    json: bool,
    /// Print a short usage guide for AI coding agents
    #[arg(long)]
    help_agents: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the SMTP server, web UI and API
    Serve(ServeArgs),
    /// Check that the server runs and show message counts
    Status,
    /// List the newest messages
    List {
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
        /// Only unread messages
        #[arg(long)]
        unread: bool,
    },
    /// Show a message (default: the newest)
    Show {
        #[arg(default_value = "latest")]
        id: String,
        /// Print the raw source
        #[arg(long, conflicts_with_all = ["html", "headers"])]
        raw: bool,
        /// Print the HTML body
        #[arg(long, conflicts_with = "headers")]
        html: bool,
        /// Print the headers
        #[arg(long)]
        headers: bool,
    },
    /// Search: from:, to:, subject:, body:, tag:, is:unread, has:attachment, "phrase", !term
    ///
    /// Quote the query or put it after `--` when a term starts with a dash:
    /// feathermail search "from:shop -subject:invoice"
    Search {
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: usize,
    },
    /// Block until a matching message arrives, then print its ID
    Wait(WaitArgs),
    /// Print the links in a message (default: the newest)
    Links {
        #[arg(default_value = "latest")]
        id: String,
    },
    /// Print verification codes in a message, best first (default: the newest)
    Codes {
        #[arg(default_value = "latest")]
        id: String,
    },
    /// Delete messages
    Delete {
        #[arg(required = true, num_args = 1..)]
        ids: Vec<String>,
    },
    /// Delete all messages
    Clear,
    /// Open the web UI in the browser, optionally at a message
    Open { id: Option<String> },
    /// Send a caught message on to a real SMTP server (needs `serve --relay`)
    Release {
        id: String,
        /// Recipients (default: the original envelope recipients)
        #[arg(long = "to")]
        to: Vec<String>,
    },
    /// Replace the tags of a message
    Tag { id: String, tags: Vec<String> },
}

#[derive(Args)]
struct ServeArgs {
    /// SMTP listen address
    #[arg(long, env = "FEATHERMAIL_SMTP", default_value = "127.0.0.1:1025")]
    smtp: String,
    /// HTTP listen address for the web UI and API
    #[arg(long, env = "FEATHERMAIL_HTTP", default_value = "127.0.0.1:8025")]
    http: String,
    /// Keep at most this many messages (0: no limit)
    #[arg(long, env = "FEATHERMAIL_MAX", default_value_t = 500)]
    max: usize,
    /// Persist messages as .eml files in this directory (default: memory only)
    #[arg(long, env = "FEATHERMAIL_STORAGE")]
    storage: Option<PathBuf>,
    /// Largest accepted message in MB
    #[arg(long, env = "FEATHERMAIL_SMTP_MAX_SIZE", default_value_t = 25)]
    smtp_max_size: usize,
    /// Offer STARTTLS with a self-signed certificate
    #[arg(long, env = "FEATHERMAIL_SMTP_TLS")]
    smtp_tls: bool,
    /// PEM certificate for STARTTLS (implies --smtp-tls)
    #[arg(long, env = "FEATHERMAIL_SMTP_TLS_CERT", requires = "smtp_tls_key")]
    smtp_tls_cert: Option<PathBuf>,
    /// PEM private key for STARTTLS
    #[arg(long, env = "FEATHERMAIL_SMTP_TLS_KEY", requires = "smtp_tls_cert")]
    smtp_tls_key: Option<PathBuf>,
    /// Where `release` sends messages: smtp://user:pass@host:587 or smtps://host:465
    #[arg(long, env = "FEATHERMAIL_RELAY", hide_env_values = true, value_parser = parse_relay)]
    relay: Option<RelayConfig>,
    /// Skip certificate checks when relaying (self-signed upstreams)
    #[arg(long, env = "FEATHERMAIL_RELAY_INSECURE", requires = "relay")]
    relay_insecure: bool,
    /// Hostname in the SMTP greeting
    #[arg(long, env = "FEATHERMAIL_HOSTNAME", default_value = "feathermail")]
    hostname: String,
    /// Don't log received messages
    #[arg(short, long, env = "FEATHERMAIL_QUIET")]
    quiet: bool,
}

#[derive(Args)]
struct WaitArgs {
    /// Extra search terms (same syntax as `search`)
    query: Vec<String>,
    /// Recipient contains
    #[arg(long)]
    to: Option<String>,
    /// Sender contains
    #[arg(long)]
    from: Option<String>,
    /// Subject contains
    #[arg(long)]
    subject: Option<String>,
    /// Text anywhere in the message
    #[arg(long)]
    contains: Option<String>,
    /// How long to wait, e.g. 30s, 2m
    #[arg(long, default_value = "30s", value_parser = parse_duration)]
    timeout: Duration,
    /// Only messages received within this window, e.g. 1m
    #[arg(long, value_parser = parse_duration, conflicts_with = "new")]
    since: Option<Duration>,
    /// Only messages that arrive after this command starts
    #[arg(long)]
    new: bool,
}

fn parse_relay(s: &str) -> Result<RelayConfig, String> {
    s.parse()
}

fn parse_duration(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: f64 = num
        .parse()
        .map_err(|_| format!("invalid duration {s:?}, use e.g. 30s, 2m, 500ms"))?;
    let secs = match unit {
        "" | "s" => n,
        "ms" => n / 1000.0,
        "m" => n * 60.0,
        "h" => n * 3600.0,
        _ => return Err(format!("invalid duration unit in {s:?}, use ms, s, m or h")),
    };
    Ok(Duration::from_secs_f64(secs))
}

struct Failure {
    code: u8,
    message: String,
}

impl Failure {
    fn new(code: u8, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

const ERROR: u8 = 1;
const NOT_FOUND: u8 = 3;
const TIMED_OUT: u8 = 4;
const UNREACHABLE: u8 = 5;

type CliResult = Result<(), Failure>;

struct Ctx {
    client: Client,
    json: bool,
}

impl Ctx {
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        timeout: Duration,
    ) -> Result<Vec<u8>, Failure> {
        let body = body.map(|b| b.to_string());
        let response = self
            .client
            .request(method, path, body.as_deref().map(str::as_bytes), timeout)
            .map_err(|e| match e {
                client::Error::Unreachable(m) => Failure::new(
                    UNREACHABLE,
                    format!(
                        "{m}\nStart it with `feathermail serve` or set --url / FEATHERMAIL_URL."
                    ),
                ),
                client::Error::Protocol(m) => Failure::new(ERROR, m),
            })?;
        let text = || String::from_utf8_lossy(&response.body).trim().to_owned();
        match response.status {
            200..=299 => Ok(response.body),
            404 => Err(Failure::new(NOT_FOUND, text())),
            408 => Err(Failure::new(TIMED_OUT, text())),
            status => Err(Failure::new(
                ERROR,
                format!("server answered {status}: {}", text()),
            )),
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Failure> {
        let body = self.call("GET", path, None, TIMEOUT)?;
        serde_json::from_slice(&body)
            .map_err(|e| Failure::new(ERROR, format!("unexpected response from {path}: {e}")))
    }

    fn print<T: Serialize>(&self, value: &T) {
        println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_default()
        );
    }

    /// Resolves `latest` to a concrete ID so mutating commands act on a stable message.
    fn resolve(&self, id: &str) -> Result<String, Failure> {
        if !id.eq_ignore_ascii_case("latest") {
            return Ok(id.to_owned());
        }
        let list: ListResponse = self.get("/api/v1/messages?limit=1")?;
        list.messages
            .into_iter()
            .next()
            .map(|m| m.id)
            .ok_or_else(|| Failure::new(NOT_FOUND, "no messages"))
    }
}

pub fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.help_agents {
        print!("{AGENT_GUIDE}");
        return ExitCode::SUCCESS;
    }
    let json = cli.json;
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            if f.message.is_empty() {
                // The command already printed its JSON result.
            } else if json {
                println!("{}", json!({ "Error": f.message, "ExitCode": f.code }));
            } else {
                eprintln!("feathermail: {}", f.message);
            }
            ExitCode::from(f.code)
        }
    }
}

fn run(cli: Cli) -> CliResult {
    let Some(command) = cli.command else {
        use clap::CommandFactory;
        let _ = Cli::command().print_help();
        return Ok(());
    };
    if let Command::Serve(args) = command {
        return serve(args);
    }
    let ctx = Ctx {
        client: Client::new(&cli.url).map_err(|m| Failure::new(2, m))?,
        json: cli.json,
    };
    match command {
        Command::Serve(_) => unreachable!("handled above"),
        Command::Status => status(&ctx),
        Command::List { limit, unread } => {
            let path = if unread {
                format!("/api/v1/search?query=is:unread&limit={limit}")
            } else {
                format!("/api/v1/messages?limit={limit}")
            };
            list(&ctx, &path)
        }
        Command::Search { query, limit } => list(
            &ctx,
            &format!(
                "/api/v1/search?query={}&limit={limit}",
                encode_component(&query.join(" "))
            ),
        ),
        Command::Show {
            id,
            raw,
            html,
            headers,
        } => show(&ctx, &id, raw, html, headers),
        Command::Wait(args) => wait(&ctx, args),
        Command::Links { id } => {
            let r: LinksResponse =
                ctx.get(&format!("/api/v1/message/{}/links", encode_component(&id)))?;
            lines(&ctx, &r, &r.links, &format!("no links in {}", r.id))
        }
        Command::Codes { id } => {
            let r: CodesResponse =
                ctx.get(&format!("/api/v1/message/{}/codes", encode_component(&id)))?;
            lines(&ctx, &r, &r.codes, &format!("no codes in {}", r.id))
        }
        Command::Delete { ids } => {
            let ids = ids
                .iter()
                .map(|id| ctx.resolve(id))
                .collect::<Result<Vec<_>, _>>()?;
            ctx.call(
                "DELETE",
                "/api/v1/messages",
                Some(json!({ "IDs": ids })),
                TIMEOUT,
            )?;
            done(
                &ctx,
                &json!({ "Deleted": ids }),
                &format!("Deleted {}", ids.join(", ")),
            )
        }
        Command::Clear => {
            ctx.call("DELETE", "/api/v1/messages", None, TIMEOUT)?;
            done(&ctx, &json!({ "Cleared": true }), "Deleted all messages")
        }
        Command::Open { id } => open(&ctx, id),
        Command::Release { id, to } => {
            let id = ctx.resolve(&id)?;
            let path = format!("/api/v1/message/{}/release", encode_component(&id));
            ctx.call(
                "POST",
                &path,
                Some(json!({ "To": to })),
                Duration::from_secs(60),
            )?;
            done(
                &ctx,
                &json!({ "ID": id, "To": to }),
                &format!("Released {id}"),
            )
        }
        Command::Tag { id, tags } => {
            let id = ctx.resolve(&id)?;
            ctx.call(
                "PUT",
                "/api/v1/tags",
                Some(json!({ "IDs": [id], "Tags": tags })),
                TIMEOUT,
            )?;
            done(
                &ctx,
                &json!({ "ID": id, "Tags": tags }),
                &format!("Tagged {id}: {}", tags.join(", ")),
            )
        }
    }
}

fn serve(a: ServeArgs) -> CliResult {
    let config = ServeConfig {
        smtp: a.smtp,
        http: a.http,
        max: a.max,
        storage: a.storage,
        max_size: a.smtp_max_size.saturating_mul(1024 * 1024),
        tls: a.smtp_tls,
        tls_cert: a.smtp_tls_cert,
        tls_key: a.smtp_tls_key,
        relay: a.relay.map(|r| RelayConfig {
            insecure: a.relay_insecure,
            ..r
        }),
        hostname: a.hostname,
        quiet: a.quiet,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::new(ERROR, e.to_string()))?;
    runtime
        .block_on(server::run(config))
        .map_err(|m| Failure::new(ERROR, m))
}

fn done(ctx: &Ctx, value: &Value, text: &str) -> CliResult {
    if ctx.json {
        ctx.print(value);
    } else {
        println!("{text}");
    }
    Ok(())
}

fn lines<T: Serialize>(ctx: &Ctx, response: &T, items: &[String], empty: &str) -> CliResult {
    if ctx.json {
        ctx.print(response);
    } else {
        for item in items {
            println!("{item}");
        }
    }
    if items.is_empty() {
        Err(Failure::new(NOT_FOUND, if ctx.json { "" } else { empty }))
    } else {
        Ok(())
    }
}

fn status(ctx: &Ctx) -> CliResult {
    let info: Value = ctx.get("/api/v1/info")?;
    if ctx.json {
        ctx.print(&info);
    } else {
        println!(
            "feathermail {} at {}: {} {}, {} unread, storage {}",
            info["Version"].as_str().unwrap_or("?"),
            ctx.client.base_url(),
            info["Messages"],
            if info["Messages"] == 1 {
                "message"
            } else {
                "messages"
            },
            info["Unread"],
            info["Storage"].as_str().unwrap_or("?"),
        );
    }
    Ok(())
}

fn age(created: &str) -> String {
    let Some(then) = mail_parser::DateTime::parse_rfc3339(created) else {
        return String::new();
    };
    let secs = (crate::id::now_ms() / 1000) as i64 - then.to_timestamp();
    match secs {
        i64::MIN..60 => format!("{}s", secs.max(0)),
        60..3600 => format!("{}m", secs / 60),
        3600..86400 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86400),
    }
}

fn cell(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        format!("{s:<width$}")
    } else {
        format!("{}…", s.chars().take(width - 1).collect::<String>())
    }
}

fn row(s: &Summary) -> String {
    let from = s
        .from
        .as_ref()
        .map(|a| a.address.as_str())
        .unwrap_or_default();
    let to =
        s.to.iter()
            .chain(&s.cc)
            .chain(&s.bcc)
            .map(|a| a.address.as_str())
            .collect::<Vec<_>>()
            .join(", ");
    format!(
        "{}  {:>4}  {}  {}  {}",
        s.id,
        age(&s.created),
        cell(from, 26),
        cell(&to, 26),
        s.subject
    )
}

fn list(ctx: &Ctx, path: &str) -> CliResult {
    let response: ListResponse = ctx.get(path)?;
    if ctx.json {
        ctx.print(&response);
        return Ok(());
    }
    if response.messages.is_empty() {
        println!("No messages.");
        return Ok(());
    }
    println!(
        "{:<10}  {:>4}  {:<26}  {:<26}  SUBJECT",
        "ID", "AGE", "FROM", "TO"
    );
    for s in &response.messages {
        println!("{}", row(s));
    }
    if response.messages_count > response.count {
        println!(
            "… {} more, use --limit",
            response.messages_count - response.count
        );
    }
    Ok(())
}

fn show(ctx: &Ctx, id: &str, raw: bool, html: bool, headers: bool) -> CliResult {
    let id = encode_component(id);
    if raw {
        let body = ctx.call("GET", &format!("/api/v1/message/{id}/raw"), None, TIMEOUT)?;
        if ctx.json {
            ctx.print(&json!({ "Raw": String::from_utf8_lossy(&body) }));
        } else {
            print!("{}", String::from_utf8_lossy(&body));
        }
        return Ok(());
    }
    if headers {
        let map: Value = ctx.get(&format!("/api/v1/message/{id}/headers"))?;
        if ctx.json {
            ctx.print(&map);
        } else if let Some(map) = map.as_object() {
            for (name, values) in map {
                for v in values.as_array().into_iter().flatten() {
                    println!("{name}: {}", v.as_str().unwrap_or_default());
                }
            }
        }
        return Ok(());
    }
    let d: Detail = ctx.get(&format!("/api/v1/message/{id}"))?;
    if ctx.json {
        ctx.print(&d);
        return Ok(());
    }
    if html {
        println!("{}", d.html);
        return Ok(());
    }
    let join = |v: &[crate::mail::Address]| {
        v.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let field = |name: &str, value: String| {
        if !value.is_empty() {
            println!("{name:<9}{value}");
        }
    };
    field(
        "From",
        d.from.as_ref().map(ToString::to_string).unwrap_or_default(),
    );
    field("To", join(&d.to));
    field("Cc", join(&d.cc));
    field("Bcc", join(&d.bcc));
    field("Subject", d.subject.clone());
    field("Date", d.date.clone());
    field("ID", d.id.clone());
    field("Tags", d.tags.join(", "));
    let files: Vec<String> = d
        .attachments
        .iter()
        .chain(&d.inline)
        .map(|p| format!("{} ({}, {} B)", p.file_name, p.content_type, p.size))
        .collect();
    field("Files", files.join(", "));
    println!();
    println!("{}", d.text.trim_end());
    Ok(())
}

fn quote(value: &str) -> String {
    let value = value.replace('"', "");
    if value.contains(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value
    }
}

fn wait(ctx: &Ctx, a: WaitArgs) -> CliResult {
    let mut terms: Vec<String> = a.query.iter().map(|q| quote(q)).collect();
    for (field, value) in [("to", &a.to), ("from", &a.from), ("subject", &a.subject)] {
        if let Some(v) = value {
            terms.push(format!("{field}:{}", quote(v)));
        }
    }
    if let Some(v) = &a.contains {
        terms.push(quote(v));
    }
    let query = terms.join(" ");
    let mut path = format!(
        "/api/v1/wait?query={}&timeout={}",
        encode_component(&query),
        a.timeout.as_secs_f64()
    );
    if a.new {
        path.push_str("&new=true");
    } else if let Some(since) = a.since {
        path.push_str(&format!("&since={}", since.as_secs_f64()));
    }
    let body = ctx
        .call("GET", &path, None, a.timeout + Duration::from_secs(10))
        .map_err(|f| match f.code {
            TIMED_OUT => Failure::new(
                TIMED_OUT,
                format!(
                    "no message matching {:?} arrived within {:?}",
                    if query.is_empty() { "*" } else { &query },
                    a.timeout
                ),
            ),
            _ => f,
        })?;
    let summary: Summary =
        serde_json::from_slice(&body).map_err(|e| Failure::new(ERROR, e.to_string()))?;
    if ctx.json {
        ctx.print(&summary);
    } else {
        println!("{}", summary.id);
    }
    Ok(())
}

fn open(ctx: &Ctx, id: Option<String>) -> CliResult {
    let mut url = format!(
        "{}/",
        ctx.client
            .base_url()
            .replace("http://127.0.0.1:", "http://localhost:")
    );
    if let Some(id) = id {
        let id = ctx.resolve(&id)?;
        url.push_str(&format!("#/{id}"));
    } else {
        ctx.get::<Value>("/api/v1/info")?;
    }
    let launched = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(&url).status()
    } else if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .status()
    } else {
        std::process::Command::new("xdg-open").arg(&url).status()
    };
    let opened = launched.is_ok_and(|s| s.success());
    if ctx.json {
        ctx.print(&json!({ "URL": url, "Opened": opened }));
    } else {
        println!("{url}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_durations() {
        assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse_duration("2m").unwrap(), Duration::from_secs(120));
        assert_eq!(parse_duration("1.5").unwrap(), Duration::from_millis(1500));
        assert_eq!(parse_duration("250ms").unwrap(), Duration::from_millis(250));
        assert!(parse_duration("soon").is_err());
        assert!(parse_duration("3d").is_err());
    }
}
