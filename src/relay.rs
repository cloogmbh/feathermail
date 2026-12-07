//! Minimal SMTP client to release a caught message to a real server.

use std::io;
use std::str::FromStr;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;

use crate::base64;

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct RelayConfig {
    pub host: String,
    pub port: u16,
    pub implicit_tls: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    /// Accept any certificate, for upstreams with self-signed ones.
    pub insecure: bool,
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl FromStr for RelayConfig {
    type Err = String;

    /// `smtp://[user:pass@]host[:port]` (STARTTLS when offered) or `smtps://...` (implicit TLS).
    fn from_str(url: &str) -> Result<Self, String> {
        let (scheme, rest) = url
            .split_once("://")
            .ok_or("relay URL must start with smtp:// or smtps://")?;
        let implicit_tls = match scheme {
            "smtp" => false,
            "smtps" => true,
            _ => return Err(format!("unsupported relay scheme {scheme}://")),
        };
        let rest = rest.trim_end_matches('/');
        let (userinfo, hostport) = match rest.rsplit_once('@') {
            Some((u, h)) => (Some(u), h),
            None => (None, rest),
        };
        let (username, password) = match userinfo {
            Some(u) => {
                let (user, pass) = u.split_once(':').unwrap_or((u, ""));
                (Some(percent_decode(user)), Some(percent_decode(pass)))
            }
            None => (None, None),
        };
        let default_port = if implicit_tls { 465 } else { 587 };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().map_err(|_| format!("invalid relay port {p}"))?),
            None => (hostport, default_port),
        };
        if host.is_empty() {
            return Err("relay URL has no host".into());
        }
        Ok(Self {
            host: host.trim_matches(['[', ']']).to_owned(),
            port,
            implicit_tls,
            username,
            password,
            insecure: false,
        })
    }
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

async fn read_reply<S: AsyncRead + Unpin>(io: &mut BufReader<S>) -> io::Result<(u16, Vec<String>)> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if io.read_line(&mut line).await? == 0 {
            return Err(err("relay closed the connection"));
        }
        let code = line
            .get(..3)
            .and_then(|c| c.parse().ok())
            .ok_or_else(|| err(format!("bad reply: {line}")))?;
        let more = line.as_bytes().get(3) == Some(&b'-');
        lines.push(line.get(4..).unwrap_or_default().trim_end().to_owned());
        if !more {
            return Ok((code, lines));
        }
    }
}

async fn command<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut BufReader<S>,
    line: &str,
    expect: u16,
) -> io::Result<Vec<String>> {
    let out = io.get_mut();
    out.write_all(line.as_bytes()).await?;
    out.write_all(b"\r\n").await?;
    out.flush().await?;
    let (code, text) = read_reply(io).await?;
    if code / 100 != expect / 100 {
        let shown = if line.starts_with("AUTH") {
            "AUTH"
        } else {
            line
        };
        return Err(err(format!(
            "relay rejected `{shown}`: {code} {}",
            text.join(" ")
        )));
    }
    Ok(text)
}

/// Normalizes line endings to CRLF and dot-stuffs the message for DATA.
fn dot_stuff(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 64);
    let body = raw.strip_suffix(b"\n").unwrap_or(raw);
    for line in body.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.first() == Some(&b'.') {
            out.push(b'.');
        }
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    out
}

async fn deliver<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut BufReader<S>,
    caps: &[String],
    config: &RelayConfig,
    from: &str,
    to: &[String],
    raw: &[u8],
    encrypted: bool,
) -> io::Result<()> {
    if let (Some(user), Some(pass)) = (&config.username, &config.password) {
        if !encrypted && !is_loopback(&config.host) {
            return Err(err(
                "relay offers no TLS; refusing to send credentials in clear text (use smtps:// or a server with STARTTLS)",
            ));
        }
        let auth = caps
            .iter()
            .find(|c| c.to_ascii_uppercase().starts_with("AUTH"))
            .map(|c| c.to_ascii_uppercase())
            .ok_or_else(|| err("relay does not offer AUTH but credentials were given"))?;
        if auth.contains("PLAIN") {
            let token = base64::encode(format!("\0{user}\0{pass}").as_bytes());
            command(io, &format!("AUTH PLAIN {token}"), 235).await?;
        } else {
            command(io, "AUTH LOGIN", 334).await?;
            command(io, &base64::encode(user.as_bytes()), 334).await?;
            command(io, &base64::encode(pass.as_bytes()), 235).await?;
        }
    }
    command(io, &format!("MAIL FROM:<{from}>"), 250).await?;
    for rcpt in to {
        command(io, &format!("RCPT TO:<{rcpt}>"), 250).await?;
    }
    command(io, "DATA", 354).await?;
    let out = io.get_mut();
    out.write_all(&dot_stuff(raw)).await?;
    out.flush().await?;
    let (code, text) = read_reply(io).await?;
    if code != 250 {
        return Err(err(format!(
            "relay rejected message: {code} {}",
            text.join(" ")
        )));
    }
    let _ = command(io, "QUIT", 221).await;
    Ok(())
}

async fn session<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut BufReader<S>,
) -> io::Result<Vec<String>> {
    let (code, text) = read_reply(io).await?;
    if code != 220 {
        return Err(err(format!("relay greeting: {code} {}", text.join(" "))));
    }
    command(io, "EHLO feathermail", 250).await
}

async fn send_inner(config: &RelayConfig, from: &str, to: &[String], raw: &[u8]) -> io::Result<()> {
    let tcp = TcpStream::connect((config.host.as_str(), config.port)).await?;
    let server_name = ServerName::try_from(config.host.clone()).map_err(|e| err(e.to_string()))?;
    let connector = TlsConnector::from(crate::tls::client_config(config.insecure));
    if config.implicit_tls {
        let mut io = BufReader::new(connector.connect(server_name, tcp).await?);
        let caps = session(&mut io).await?;
        return deliver(&mut io, &caps, config, from, to, raw, true).await;
    }
    let mut io = BufReader::new(tcp);
    let caps = session(&mut io).await?;
    if caps.iter().any(|c| c.eq_ignore_ascii_case("STARTTLS")) {
        command(&mut io, "STARTTLS", 220).await?;
        let mut io = BufReader::new(connector.connect(server_name, io.into_inner()).await?);
        let caps = command(&mut io, "EHLO feathermail", 250).await?;
        return deliver(&mut io, &caps, config, from, to, raw, true).await;
    }
    deliver(&mut io, &caps, config, from, to, raw, false).await
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Rejects anything that could smuggle extra SMTP commands into MAIL or RCPT.
fn valid_address(addr: &str) -> bool {
    !addr
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ' '))
}

pub async fn send(config: &RelayConfig, from: &str, to: &[String], raw: &[u8]) -> io::Result<()> {
    if let Some(bad) = std::iter::once(from)
        .chain(to.iter().map(String::as_str))
        .find(|a| !valid_address(a))
    {
        return Err(err(format!("invalid address {bad:?}")));
    }
    if to.iter().any(|a| a.is_empty()) {
        return Err(err("empty recipient address"));
    }
    let result = tokio::time::timeout(TIMEOUT, send_inner(config, from, to, raw))
        .await
        .map_err(|_| err("relay timed out"))?;
    result.map_err(|e| {
        let msg = e.to_string();
        if msg.contains("certificate") && !config.insecure {
            err(format!(
                "{msg} (start the server with --relay-insecure to accept a self-signed certificate)"
            ))
        } else {
            e
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_relay_urls() {
        let c: RelayConfig = "smtp://user%40x.io:p%3Ass@mail.example.com:2525"
            .parse()
            .unwrap();
        assert_eq!(c.host, "mail.example.com");
        assert_eq!(c.port, 2525);
        assert_eq!(c.username.as_deref(), Some("user@x.io"));
        assert_eq!(c.password.as_deref(), Some("p:ss"));
        assert!(!c.implicit_tls);
        let c: RelayConfig = "smtps://smtp.example.com".parse().unwrap();
        assert_eq!((c.port, c.implicit_tls, c.username), (465, true, None));
        assert!("http://x".parse::<RelayConfig>().is_err());
    }

    #[test]
    fn rejects_injected_addresses() {
        assert!(valid_address("a@b.c"));
        assert!(valid_address(""));
        assert!(!valid_address("a@b.c>\r\nRCPT TO:<x@y.z"));
        assert!(!valid_address("a@b.c> SIZE=1"));
        assert!(
            is_loopback("127.0.0.1")
                && is_loopback("localhost")
                && !is_loopback("smtp.example.com")
        );
    }

    #[test]
    fn stuffs_dots_and_normalizes_newlines() {
        assert_eq!(dot_stuff(b"a\n.b\r\nc\n"), b"a\r\n..b\r\nc\r\n.\r\n");
    }
}
