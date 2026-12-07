//! Tiny blocking HTTP/1.1 client for the CLI. It only talks to a feathermail
//! server, so plain HTTP with `Connection: close` is all it needs.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub struct Client {
    host: String,
    base_path: String,
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub enum Error {
    Unreachable(String),
    Protocol(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(m) | Self::Protocol(m) => f.write_str(m),
        }
    }
}

pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl Client {
    pub fn new(url: &str) -> Result<Self, String> {
        let rest = url
            .strip_prefix("http://")
            .ok_or_else(|| format!("server URL must start with http:// (got {url})"))?;
        let (host, path) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{}", p.trim_end_matches('/'))),
            None => (rest, String::new()),
        };
        if host.is_empty() {
            return Err(format!("server URL has no host: {url}"));
        }
        let host = if host.contains(':') && !host.ends_with(']') {
            host.to_owned()
        } else {
            format!("{host}:80")
        };
        Ok(Self {
            host,
            base_path: path.trim_end_matches('/').to_owned(),
        })
    }

    pub fn base_url(&self) -> String {
        format!("http://{}{}", self.host, self.base_path)
    }

    pub fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Response, Error> {
        let unreachable = |e: io::Error| {
            Error::Unreachable(format!(
                "cannot reach feathermail at {}: {e}",
                self.base_url()
            ))
        };
        let addrs: Vec<_> = self.host.to_socket_addrs().map_err(unreachable)?.collect();
        let mut stream = addrs
            .iter()
            .find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(3)).ok())
            .ok_or_else(|| {
                unreachable(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    "connection refused",
                ))
            })?;
        let protocol = |e: io::Error| Error::Protocol(format!("request to {path} failed: {e}"));
        stream.set_read_timeout(Some(timeout)).map_err(protocol)?;
        let body = body.unwrap_or_default();
        let head = format!(
            "{method} {}{path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            self.base_path,
            self.host,
            body.len()
        );
        stream.write_all(head.as_bytes()).map_err(protocol)?;
        stream.write_all(body).map_err(protocol)?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(protocol)?;
        parse_response(&raw).ok_or_else(|| {
            Error::Protocol(format!("invalid HTTP response from {}", self.base_url()))
        })
    }
}

fn parse_response(raw: &[u8]) -> Option<Response> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let chunked = lines.any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.eq_ignore_ascii_case("transfer-encoding") && v.trim().eq_ignore_ascii_case("chunked")
        })
    });
    let body = &raw[split + 4..];
    let body = if chunked {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    Some(Response { status, body })
}

fn dechunk(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = data.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&data[..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(data.get(..size)?);
        data = data.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_chunked_responses() {
        let r = parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, &b"ok"[..]));
        let r = parse_response(b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (404, &b"abcde"[..]));
    }

    #[test]
    fn parses_server_urls() {
        let c = Client::new("http://localhost:8025/").unwrap();
        assert_eq!(c.base_url(), "http://localhost:8025");
        let c = Client::new("http://mail.internal/feathermail").unwrap();
        assert_eq!(c.base_url(), "http://mail.internal:80/feathermail");
        assert!(Client::new("https://x").is_err());
        assert_eq!(encode_component("to:a@b c"), "to%3Aa%40b%20c");
    }
}
