use std::io;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;

use crate::base64;
use crate::mail::Envelope;
use crate::store::Store;

const IDLE: Duration = Duration::from_secs(300);
const COMMAND_LIMIT: u64 = 4096;
const DATA_LINE_LIMIT: u64 = 1 << 20;

pub struct Config {
    pub hostname: String,
    pub max_size: usize,
    pub tls: Option<Arc<ServerConfig>>,
    pub quiet: bool,
}

pub async fn serve(listener: TcpListener, store: Arc<Store>, config: Arc<Config>) {
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(conn) => conn,
            Err(err) => {
                eprintln!("feathermail: smtp accept failed: {err}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let store = store.clone();
        let config = config.clone();
        tokio::spawn(async move {
            if let Err(err) = handle(stream, &store, &config).await
                && !config.quiet
                && err.kind() != io::ErrorKind::UnexpectedEof
            {
                eprintln!("feathermail: smtp {peer}: {err}");
            }
        });
    }
}

#[derive(Default)]
struct Session {
    from: Option<String>,
    rcpts: Vec<String>,
    username: String,
}

impl Session {
    fn reset(&mut self) {
        self.from = None;
        self.rcpts.clear();
    }
}

enum Next {
    Close,
    StartTls,
}

async fn handle(stream: TcpStream, store: &Store, config: &Config) -> io::Result<()> {
    let mut io = BufReader::new(stream);
    let mut session = Session::default();
    reply(
        &mut io,
        &format!("220 {} ESMTP feathermail", config.hostname),
    )
    .await?;
    if let Next::StartTls = run(&mut io, &mut session, store, config, false).await?
        && let Some(tls) = config.tls.clone()
    {
        let stream = TlsAcceptor::from(tls).accept(io.into_inner()).await?;
        let mut io = BufReader::new(stream);
        let mut session = Session::default();
        run(&mut io, &mut session, store, config, true).await?;
    }
    Ok(())
}

async fn reply<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut BufReader<S>,
    line: &str,
) -> io::Result<()> {
    let out = io.get_mut();
    out.write_all(line.as_bytes()).await?;
    out.write_all(b"\r\n").await?;
    out.flush().await
}

async fn read_line<S: AsyncRead + Unpin>(
    io: &mut BufReader<S>,
    buf: &mut Vec<u8>,
    limit: u64,
) -> io::Result<bool> {
    buf.clear();
    let mut limited = (&mut *io).take(limit);
    let n = tokio::time::timeout(IDLE, limited.read_until(b'\n', buf))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "idle timeout"))??;
    Ok(n > 0)
}

/// Parses `FROM:<addr> PARAMS` or `TO:<addr>` into the address and the parameters.
fn parse_path<'a>(arg: &'a str, prefix: &str) -> Option<(String, &'a str)> {
    let head = arg.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = arg[prefix.len()..].trim_start();
    let (addr, params) = match rest.strip_prefix('<') {
        Some(inner) => inner.split_once('>')?,
        None => rest.split_once(' ').unwrap_or((rest, "")),
    };
    let addr = match addr.split_once(':') {
        Some((route, mailbox)) if route.starts_with('@') => mailbox,
        _ => addr,
    };
    Some((addr.trim().to_owned(), params.trim()))
}

async fn run<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut BufReader<S>,
    session: &mut Session,
    store: &Store,
    config: &Config,
    tls: bool,
) -> io::Result<Next> {
    let mut line = Vec::new();
    loop {
        if !read_line(io, &mut line, COMMAND_LIMIT).await? {
            return Ok(Next::Close);
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        let (verb, arg) = text.split_once(' ').unwrap_or((text, ""));
        let arg = arg.trim();
        match verb.to_ascii_uppercase().as_str() {
            "EHLO" => {
                session.reset();
                let mut caps = vec![
                    format!(
                        "{} greets {}",
                        config.hostname,
                        if arg.is_empty() { "you" } else { arg }
                    ),
                    format!("SIZE {}", config.max_size),
                    "8BITMIME".into(),
                    "PIPELINING".into(),
                    "SMTPUTF8".into(),
                    "ENHANCEDSTATUSCODES".into(),
                    "AUTH PLAIN LOGIN CRAM-MD5".into(),
                ];
                if config.tls.is_some() && !tls {
                    caps.push("STARTTLS".into());
                }
                let last = caps.len() - 1;
                let lines: Vec<String> = caps
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("250{}{c}", if i == last { ' ' } else { '-' }))
                    .collect();
                reply(io, &lines.join("\r\n")).await?;
            }
            "HELO" => {
                session.reset();
                reply(io, &format!("250 {}", config.hostname)).await?;
            }
            "STARTTLS" => {
                if tls || config.tls.is_none() {
                    reply(io, "502 5.5.1 STARTTLS not available").await?;
                } else if !io.buffer().is_empty() {
                    reply(io, "501 5.5.4 No commands may follow STARTTLS").await?;
                } else {
                    reply(io, "220 2.0.0 Ready to start TLS").await?;
                    return Ok(Next::StartTls);
                }
            }
            "AUTH" => auth(io, session, arg).await?,
            "MAIL" => match parse_path(arg, "FROM:") {
                None => reply(io, "501 5.5.4 Syntax: MAIL FROM:<address>").await?,
                Some(_) if session.from.is_some() => {
                    reply(io, "503 5.5.1 Sender already given").await?
                }
                Some((from, params)) => {
                    let size = params
                        .split_whitespace()
                        .find_map(|p| {
                            p.get(..5)
                                .filter(|k| k.eq_ignore_ascii_case("SIZE="))
                                .and(p.get(5..))
                        })
                        .and_then(|v| v.parse::<usize>().ok());
                    if size.is_some_and(|s| s > config.max_size) {
                        reply(io, "552 5.3.4 Message size exceeds limit").await?;
                    } else {
                        session.from = Some(from);
                        session.rcpts.clear();
                        reply(io, "250 2.1.0 Ok").await?;
                    }
                }
            },
            "RCPT" => match parse_path(arg, "TO:") {
                _ if session.from.is_none() => reply(io, "503 5.5.1 Need MAIL first").await?,
                Some((to, _)) if !to.is_empty() => {
                    session.rcpts.push(to);
                    reply(io, "250 2.1.5 Ok").await?;
                }
                _ => reply(io, "501 5.5.4 Syntax: RCPT TO:<address>").await?,
            },
            "DATA" => {
                if session.rcpts.is_empty() {
                    reply(io, "503 5.5.1 Need RCPT first").await?;
                    continue;
                }
                reply(io, "354 End data with <CR><LF>.<CR><LF>").await?;
                let Some(data) = read_data(io, config.max_size).await? else {
                    session.reset();
                    reply(io, "552 5.3.4 Message size exceeds limit").await?;
                    continue;
                };
                let envelope = Envelope {
                    from: session.from.take().unwrap_or_default(),
                    to: std::mem::take(&mut session.rcpts),
                    username: session.username.clone(),
                };
                match store.insert(data, envelope, &[]).await {
                    Ok(summary) => {
                        if !config.quiet {
                            log_received(&summary);
                        }
                        reply(io, &format!("250 2.0.0 Ok: queued as {}", summary.id)).await?;
                    }
                    Err(err) => {
                        eprintln!("feathermail: could not store message: {err}");
                        reply(io, "451 4.3.0 Could not store message").await?;
                    }
                }
            }
            "RSET" => {
                session.reset();
                reply(io, "250 2.0.0 Ok").await?;
            }
            "NOOP" => reply(io, "250 2.0.0 Ok").await?,
            "VRFY" => reply(io, "252 2.5.0 Cannot verify, but will accept").await?,
            "HELP" => reply(io, "214 2.0.0 feathermail catches all mail").await?,
            "QUIT" => {
                reply(io, "221 2.0.0 Bye").await?;
                return Ok(Next::Close);
            }
            _ => reply(io, "502 5.5.2 Command not recognized").await?,
        }
    }
}

pub fn log_received(summary: &crate::mail::Summary) {
    let from = summary
        .from
        .as_ref()
        .map(|a| a.address.as_str())
        .unwrap_or("?");
    let to: Vec<&str> = summary
        .to
        .iter()
        .chain(&summary.cc)
        .chain(&summary.bcc)
        .map(|a| a.address.as_str())
        .collect();
    crate::say!(
        "received {} from {from} to {}: {}",
        summary.id,
        to.join(", "),
        summary.subject
    );
}

/// Reads the DATA section with dot-unstuffing. `None` when it exceeds `max` bytes.
async fn read_data<S: AsyncRead + Unpin>(
    io: &mut BufReader<S>,
    max: usize,
) -> io::Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    let mut line = Vec::new();
    let mut too_big = false;
    loop {
        if !read_line(io, &mut line, DATA_LINE_LIMIT).await? {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if line == b".\r\n" || line == b".\n" {
            return Ok((!too_big).then_some(data));
        }
        let content = line.strip_prefix(b".").unwrap_or(&line);
        if data.len() + content.len() > max {
            too_big = true;
            data = Vec::new();
        } else if !too_big {
            data.extend_from_slice(content);
        }
    }
}

/// Sends a prompt and returns the decoded client response, or `None` when cancelled.
async fn challenge<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut BufReader<S>,
    prompt: &str,
) -> io::Result<Option<String>> {
    reply(io, prompt).await?;
    let mut line = Vec::new();
    if !read_line(io, &mut line, COMMAND_LIMIT).await? {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let text = String::from_utf8_lossy(&line);
    let text = text.trim();
    if text == "*" {
        return Ok(None);
    }
    Ok(Some(decode(text)))
}

fn decode(b64: &str) -> String {
    base64::decode(b64.as_bytes())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// Accepts any credentials; only the username is kept, for display.
async fn auth<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut BufReader<S>,
    session: &mut Session,
    arg: &str,
) -> io::Result<()> {
    if !session.username.is_empty() {
        return reply(io, "503 5.5.1 Already authenticated").await;
    }
    let (mechanism, initial) = arg.split_once(' ').unwrap_or((arg, ""));
    let username = match mechanism.to_ascii_uppercase().as_str() {
        "PLAIN" => {
            let response = if initial.is_empty() || initial == "=" {
                challenge(io, "334 ").await?
            } else {
                Some(decode(initial))
            };
            response.map(|r| r.split('\0').nth(1).unwrap_or_default().to_owned())
        }
        "LOGIN" => {
            let user = if initial.is_empty() {
                challenge(io, "334 VXNlcm5hbWU6").await?
            } else {
                Some(decode(initial))
            };
            match user {
                Some(user) => challenge(io, "334 UGFzc3dvcmQ6").await?.map(|_| user),
                None => None,
            }
        }
        "CRAM-MD5" => {
            let nonce = format!("<{}@feathermail>", crate::id::next(crate::id::now_ms()));
            challenge(io, &format!("334 {}", base64::encode(nonce.as_bytes())))
                .await?
                .map(|r| r.split_whitespace().next().unwrap_or_default().to_owned())
        }
        _ => return reply(io, "504 5.5.4 Unrecognized authentication mechanism").await,
    };
    match username {
        Some(name) => {
            session.username = if name.is_empty() {
                "anonymous".into()
            } else {
                name
            };
            reply(io, "235 2.7.0 Authentication successful").await
        }
        None => reply(io, "501 5.7.0 Authentication cancelled").await,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_path;

    #[test]
    fn parses_envelope_paths() {
        assert_eq!(
            parse_path("FROM:<a@b.c> SIZE=10", "FROM:"),
            Some(("a@b.c".into(), "SIZE=10"))
        );
        assert_eq!(
            parse_path("from: <a@b.c>", "FROM:"),
            Some(("a@b.c".into(), ""))
        );
        assert_eq!(parse_path("FROM:<>", "FROM:"), Some((String::new(), "")));
        assert_eq!(
            parse_path("TO:<@relay.x:u@d.e>", "TO:"),
            Some(("u@d.e".into(), ""))
        );
        assert_eq!(parse_path("TO:u@d.e", "TO:"), Some(("u@d.e".into(), "")));
        assert_eq!(parse_path("XX:<a@b>", "TO:"), None);
    }
}
