//! End-to-end: real binary, real SMTP sockets, checked through the API and the CLI.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use feathermail::base64;
use feathermail::client::Client;
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_feathermail");

struct Server {
    child: Child,
    smtp: String,
    url: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(extra: &[&str]) -> Server {
    let mut child = Command::new(BIN)
        .args([
            "serve",
            "--smtp",
            "127.0.0.1:0",
            "--http",
            "127.0.0.1:0",
            "--quiet",
        ])
        .args(extra)
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn feathermail");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let (mut smtp, mut url) = (String::new(), String::new());
    while smtp.is_empty() || url.is_empty() {
        let line = lines.next().expect("server output").unwrap();
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("SMTP") {
            smtp = rest.split_whitespace().next().unwrap().to_owned();
        } else if let Some(rest) = line.strip_prefix("Web") {
            url = rest.trim().to_owned();
        }
    }
    std::thread::spawn(move || lines.for_each(drop));
    Server { child, smtp, url }
}

fn cli(server: &Server, args: &[&str]) -> Output {
    Command::new(BIN)
        .arg("--url")
        .arg(&server.url)
        .args(args)
        .output()
        .expect("run cli")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}): {}", stdout(out)))
}

/// Speaks SMTP line by line and asserts every reply code.
struct Smtp {
    reader: BufReader<TcpStream>,
}

impl Smtp {
    fn connect(addr: &str) -> Self {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut s = Self {
            reader: BufReader::new(stream),
        };
        s.expect(220);
        s
    }

    fn expect(&mut self, code: u16) -> String {
        let mut all = String::new();
        loop {
            let mut line = String::new();
            self.reader.read_line(&mut line).unwrap();
            all.push_str(&line);
            assert!(
                line.starts_with(&code.to_string()),
                "expected {code}, got {all:?}"
            );
            if line.as_bytes().get(3) != Some(&b'-') {
                return all;
            }
        }
    }

    fn send(&mut self, line: &str, code: u16) -> String {
        self.reader
            .get_mut()
            .write_all(format!("{line}\r\n").as_bytes())
            .unwrap();
        self.expect(code)
    }

    fn mail(&mut self, from: &str, to: &[&str], body: &str) -> String {
        self.send(&format!("MAIL FROM:<{from}>"), 250);
        for rcpt in to {
            self.send(&format!("RCPT TO:<{rcpt}>"), 250);
        }
        self.send("DATA", 354);
        let reply = self.send(&format!("{body}\r\n."), 250);
        reply.trim().rsplit(' ').next().unwrap().to_owned()
    }
}

fn simple(subject: &str, to: &str, text: &str) -> String {
    format!("From: App <app@example.com>\r\nTo: {to}\r\nSubject: {subject}\r\n\r\n{text}")
}

#[test]
fn smtp_message_is_found_through_api_and_cli() {
    let server = start(&[]);
    let mut smtp = Smtp::connect(&server.smtp);
    let caps = smtp.send("EHLO test.local", 250);
    assert!(caps.contains("AUTH PLAIN LOGIN") && caps.contains("SIZE"));
    smtp.send("AUTH PLAIN AHVzZXIAc2VjcmV0", 235);
    let body = "From: Shop <shop@example.com>\r\nTo: Alice <alice@example.com>\r\nSubject: Verify your email\r\n\
MIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\n\
Your verification code is 482913.\r\n..dot-stuffed line\r\n--b\r\nContent-Type: text/html\r\n\r\n\
<a href=\"https://app.test/verify?t=1&amp;u=2\">Verify</a>\r\n--b--";
    let id = smtp.mail(
        "bounce@example.com",
        &["alice@example.com", "hidden@example.com"],
        body,
    );
    smtp.send("QUIT", 221);

    let list = json_of(&cli(&server, &["--json", "list"]));
    assert_eq!(list["total"], 1);
    let summary = &list["messages"][0];
    assert_eq!(summary["ID"], id.as_str());
    assert_eq!(summary["Subject"], "Verify your email");
    assert_eq!(summary["Username"], "user");
    assert_eq!(summary["Bcc"][0]["Address"], "hidden@example.com");

    let waited = cli(
        &server,
        &["wait", "--to", "alice@example.com", "--subject", "verify"],
    );
    assert!(waited.status.success());
    assert_eq!(stdout(&waited), id);
    assert_eq!(stdout(&cli(&server, &["codes", &id])), "482913");
    assert_eq!(
        stdout(&cli(&server, &["links"])),
        "https://app.test/verify?t=1&u=2"
    );

    let detail = json_of(&cli(&server, &["--json", "show", &id]));
    assert_eq!(detail["Read"], true);
    assert!(
        detail["Text"]
            .as_str()
            .unwrap()
            .contains("\n.dot-stuffed line")
    );

    let found = json_of(&cli(
        &server,
        &["--json", "search", "from:shop -subject:invoice"],
    ));
    assert_eq!(found["messages_count"], 1);
    let none = json_of(&cli(&server, &["--json", "search", "to:bob"]));
    assert_eq!(none["messages_count"], 0);

    let missing = cli(&server, &["show", "zzzzzzzzzz"]);
    assert_eq!(missing.status.code(), Some(3));
    let timeout = cli(
        &server,
        &[
            "--json",
            "wait",
            "--to",
            "nobody@example.com",
            "--timeout",
            "300ms",
        ],
    );
    assert_eq!(timeout.status.code(), Some(4));
    assert_eq!(json_of(&timeout)["ExitCode"], 4);

    assert!(cli(&server, &["delete", &id]).status.success());
    assert_eq!(json_of(&cli(&server, &["--json", "list"]))["total"], 0);
}

#[test]
fn wait_blocks_until_a_matching_message_arrives() {
    let server = start(&[]);
    let mut smtp = Smtp::connect(&server.smtp);
    smtp.send("HELO test", 250);
    smtp.mail(
        "app@example.com",
        &["old@example.com"],
        &simple("Old reset", "old@example.com", "x"),
    );

    let waiter = Command::new(BIN)
        .args([
            "--url",
            &server.url,
            "wait",
            "--new",
            "--subject",
            "reset",
            "--timeout",
            "10s",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    smtp.mail(
        "app@example.com",
        &["other@example.com"],
        &simple("Welcome", "other@example.com", "x"),
    );
    let id = smtp.mail(
        "app@example.com",
        &["bob@example.com"],
        &simple("Password reset", "bob@example.com", "x"),
    );
    let out = waiter.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(stdout(&out), id);
}

#[test]
fn limit_prunes_oldest_and_rejects_oversized_mail() {
    let server = start(&["--max", "2", "--smtp-max-size", "1"]);
    let mut smtp = Smtp::connect(&server.smtp);
    smtp.send("EHLO test", 250);
    let ids: Vec<String> = (0..3)
        .map(|i| {
            smtp.mail(
                "a@example.com",
                &["b@example.com"],
                &simple(&format!("n{i}"), "b@example.com", "x"),
            )
        })
        .collect();
    smtp.send("MAIL FROM:<a@example.com> SIZE=5000000", 552);
    smtp.send("MAIL FROM:<a@example.com>", 250);
    smtp.send("RCPT TO:<b@example.com>", 250);
    smtp.send("DATA", 354);
    let big = "x".repeat(1000);
    let writer = smtp.reader.get_mut();
    for _ in 0..1200 {
        writer.write_all(format!("{big}\r\n").as_bytes()).unwrap();
    }
    smtp.send(".", 552);

    let list = json_of(&cli(&server, &["--json", "list"]));
    let listed: Vec<&str> = list["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["ID"].as_str().unwrap())
        .collect();
    assert_eq!(listed, [ids[2].as_str(), ids[1].as_str()]);
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("feathermail-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn eml_count(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "eml")
        })
        .count()
}

#[test]
fn file_storage_survives_a_restart() {
    let dir = temp_dir("storage");
    let storage = dir.to_str().unwrap();
    let id = {
        let server = start(&["--storage", storage]);
        let mut smtp = Smtp::connect(&server.smtp);
        smtp.send("HELO test", 250);
        let id = smtp.mail(
            "a@example.com",
            &["b@example.com"],
            &simple("Kept", "b@example.com", "code 123456"),
        );
        assert!(cli(&server, &["tag", &id, "keep"]).status.success());
        assert!(cli(&server, &["show", &id]).status.success());
        id
    };
    assert_eq!(eml_count(&dir), 1);
    let server = start(&["--storage", storage]);
    let detail = json_of(&cli(&server, &["--json", "show", &id]));
    assert_eq!(detail["Subject"], "Kept");
    assert_eq!(detail["Tags"], json!(["keep"]));
    assert_eq!(stdout(&cli(&server, &["codes", &id])), "123456");
    assert!(cli(&server, &["clear"]).status.success());
    assert_eq!(eml_count(&dir), 0);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn provider_mocks_store_messages() {
    let server = start(&[]);
    let client = Client::new(&server.url).unwrap();
    let post = |path: &str, body: Value| {
        let r = client
            .request(
                "POST",
                path,
                Some(body.to_string().as_bytes()),
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        serde_json::from_slice::<Value>(&r.body).unwrap()
    };
    let resend = post(
        "/resend/emails",
        json!({ "from": "Acme <hi@acme.test>", "to": ["ana@example.com"], "bcc": "audit@example.com",
                "subject": "Dein Code", "text": "Code: 739104", "tags": [{ "name": "flow", "value": "signup" }] }),
    );
    let id = resend["id"].as_str().unwrap();
    let detail = json_of(&cli(&server, &["--json", "show", id]));
    assert_eq!(detail["Tags"], json!(["resend", "flow:signup"]));
    assert_eq!(detail["Bcc"][0]["Address"], "audit@example.com");
    assert_eq!(stdout(&cli(&server, &["codes", id])), "739104");

    let ses = post(
        "/ses/v2/email/outbound-emails",
        json!({ "FromEmailAddress": "ses@acme.test", "Destination": { "ToAddresses": ["ses@example.com"] },
                "Content": { "Simple": { "Subject": { "Data": "SES hello" }, "Body": { "Html": { "Data": "<p>Hi</p>" } } } } }),
    );
    let waited = cli(&server, &["wait", "tag:ses", "--subject", "SES hello"]);
    assert_eq!(stdout(&waited), ses["MessageId"].as_str().unwrap());

    let sent = post(
        "/api/v1/send",
        json!({ "From": { "Email": "app@acme.test", "Name": "Acme, Inc." }, "To": [{ "Email": "ana@example.com" }],
                "Bcc": ["audit@example.com"], "ReplyTo": [{ "Email": "help@acme.test" }],
                "Subject": "Your code", "Text": "Code: 528401", "HTML": "<p>Code: <b>528401</b></p>",
                "Tags": ["otp"], "Headers": { "X-Flow": "signup" },
                "Attachments": [{ "Content": "data:text/plain;base64,aGVsbG8=", "Filename": "hello.txt" }] }),
    );
    let id = sent["ID"].as_str().unwrap();
    let detail = json_of(&cli(&server, &["--json", "show", id]));
    assert_eq!(detail["From"]["Name"], "Acme, Inc.");
    assert_eq!(detail["ReplyTo"][0]["Address"], "help@acme.test");
    assert_eq!(detail["Bcc"][0]["Address"], "audit@example.com");
    assert_eq!(detail["Tags"], json!(["otp"]));
    assert_eq!(detail["Attachments"][0]["FileName"], "hello.txt");
    assert_eq!(stdout(&cli(&server, &["codes", id])), "528401");
    for body in [
        r#"{"From":{"Email":"not an address"},"To":[{"Email":"x@example.com"}]}"#,
        r#"{"From":{"Email":"a@acme.test"},"Headers":{"Subject":"x"}}"#,
    ] {
        let r = client
            .request(
                "POST",
                "/api/v1/send",
                Some(body.as_bytes()),
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(r.status, 400);
        assert!(serde_json::from_slice::<Value>(&r.body).unwrap()["Error"].is_string());
    }

    let bad = client
        .request(
            "POST",
            "/resend/emails",
            Some(br#"{"to":"x@example.com","subject":"s"}"#),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(bad.status, 422);

    let batch = post(
        "/resend/emails/batch",
        json!([{ "from": "hi@acme.test", "to": "a@example.com", "subject": "One", "text": "1" },
               { "from": "hi@acme.test", "to": "b@example.com", "subject": "Two", "html": "<p>2</p>" }]),
    );
    let second = batch["data"][1]["id"].as_str().unwrap();
    let got = client
        .request(
            "GET",
            &format!("/resend/emails/{second}"),
            None,
            Duration::from_secs(5),
        )
        .unwrap();
    let got: Value = serde_json::from_slice(&got.body).unwrap();
    assert_eq!(
        (got["subject"].as_str(), got["to"][0].as_str()),
        (Some("Two"), Some("b@example.com"))
    );

    let raw = "From: raw@acme.test\r\nTo: raw@example.com\r\nSubject: Raw\r\n\r\nCode 771204\r\n";
    let ses_raw = post(
        "/ses/v2/email/outbound-emails",
        json!({ "Content": { "Raw": { "Data": base64::encode(raw.as_bytes()) } },
                "EmailTags": [{ "Name": "flow", "Value": "reset" }] }),
    );
    let id = ses_raw["MessageId"].as_str().unwrap();
    assert_eq!(
        json_of(&cli(&server, &["--json", "show", id]))["Tags"],
        json!(["ses", "flow:reset"])
    );
    assert_eq!(stdout(&cli(&server, &["codes", id])), "771204");

    let form = "Action=SendEmail&Source=v1%40acme.test&Destination.ToAddresses.member.1=v1%40example.com\
        &Message.Subject.Data=Invite&Message.Body.Text.Data=Join+with+330912\
        &Tags.member.1.Name=flow&Tags.member.1.Value=invite";
    let host = server.url.trim_start_matches("http://");
    let mut stream = TcpStream::connect(host).unwrap();
    write!(
        stream,
        "POST /ses HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
        form.len()
    )
    .unwrap();
    let mut response = String::new();
    std::io::Read::read_to_string(&mut stream, &mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let id = response
        .split("<MessageId>")
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap();
    assert_eq!(
        json_of(&cli(&server, &["--json", "show", id]))["Tags"],
        json!(["ses", "flow:invite"])
    );
    assert_eq!(stdout(&cli(&server, &["codes", id])), "330912");
}

#[test]
fn release_relays_over_starttls_and_checks_certificates() {
    let upstream = start(&["--smtp-tls"]);
    let relay = format!("smtp://user:secret@{}", upstream.smtp);
    let strict = start(&["--relay", &relay]);
    let insecure = start(&["--relay", &relay, "--relay-insecure"]);

    for server in [&strict, &insecure] {
        let mut smtp = Smtp::connect(&server.smtp);
        smtp.send("HELO test", 250);
        smtp.mail(
            "app@example.com",
            &["ana@example.com"],
            &simple("Release me", "ana@example.com", "hello"),
        );
    }

    let rejected = cli(&strict, &["release", "latest"]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("certificate"),
        "{rejected:?}"
    );

    let released = cli(
        &insecure,
        &["--json", "release", "latest", "--to", "qa@example.com"],
    );
    assert!(released.status.success(), "{released:?}");
    let caught = json_of(&cli(&upstream, &["--json", "show"]));
    assert_eq!(caught["Subject"], "Release me");
    assert_eq!(caught["Username"], "user");
    assert_eq!(caught["Bcc"][0]["Address"], "qa@example.com");
    assert_eq!(json_of(&cli(&upstream, &["--json", "list"]))["total"], 1);
}

/// Raw HTTP so tests can set the headers browsers and MCP clients send.
fn http(server: &Server, method: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let host = server.url.trim_start_matches("http://");
    let mut stream = TcpStream::connect(host).unwrap();
    let mut head = format!(
        "{method} /mcp HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    stream
        .write_all(format!("{head}\r\n{body}").as_bytes())
        .unwrap();
    let mut raw = String::new();
    std::io::Read::read_to_string(&mut stream, &mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, body.to_owned())
}

fn rpc(server: &Server, method: &str, params: Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let (status, body) = http(server, "POST", &[], &body.to_string());
    assert_eq!(status, 200, "{body}");
    let response: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(response["id"], 1);
    response["result"].clone()
}

fn tool(server: &Server, name: &str, arguments: Value) -> Value {
    rpc(
        server,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
}

#[test]
fn mcp_tools_drive_an_email_flow() {
    let server = start(&[]);
    let init = rpc(
        &server,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
    );
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "feathermail");
    assert!(init["capabilities"]["tools"].is_object());
    let fallback = rpc(
        &server,
        "initialize",
        json!({ "protocolVersion": "1999-01-01" }),
    );
    assert_eq!(fallback["protocolVersion"], "2025-11-25");
    let names: Vec<Value> = rpc(&server, "tools/list", json!({}))["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].clone())
        .collect();
    assert_eq!(
        names,
        json!([
            "list_messages",
            "get_message",
            "wait_for_message",
            "get_codes",
            "get_links",
            "delete_messages"
        ])
        .as_array()
        .unwrap()
        .clone()
    );

    let mut smtp = Smtp::connect(&server.smtp);
    smtp.send("HELO test", 250);
    let id = smtp.mail(
        "app@example.com",
        &["alice@example.com"],
        &simple(
            "Verify your email",
            "alice@example.com",
            "Your code is 482913.\r\nhttps://app.test/verify?t=1",
        ),
    );

    let waited = tool(
        &server,
        "wait_for_message",
        json!({ "to": "alice@example.com", "subject": "verify your", "timeout_seconds": 5 }),
    );
    assert_eq!(waited["structuredContent"]["ID"], id.as_str());
    assert!(waited["isError"].is_null());
    let codes = tool(&server, "get_codes", json!({ "id": id }));
    assert_eq!(codes["structuredContent"]["Codes"], json!(["482913"]));
    assert_eq!(codes["content"][0]["text"], "482913");
    let links = tool(&server, "get_links", json!({}));
    assert_eq!(
        links["structuredContent"]["Links"],
        json!(["https://app.test/verify?t=1"])
    );
    let message = tool(&server, "get_message", json!({}));
    assert_eq!(message["structuredContent"]["Subject"], "Verify your email");
    assert_eq!(message["structuredContent"]["Read"], true);
    assert!(
        message["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Your code is 482913.")
    );
    let listed = tool(&server, "list_messages", json!({ "query": "to:alice" }));
    assert_eq!(
        listed["structuredContent"]["messages"][0]["ID"],
        id.as_str()
    );

    let timeout = tool(
        &server,
        "wait_for_message",
        json!({ "to": "nobody@example.com", "timeout_seconds": 0 }),
    );
    assert_eq!(timeout["isError"], true);
    let missing = tool(&server, "get_codes", json!({ "id": "zzzzzzzzzz" }));
    assert_eq!(missing["isError"], true);

    let deleted = tool(&server, "delete_messages", json!({}));
    assert_eq!(deleted["structuredContent"]["Deleted"], 1);
    let empty = tool(&server, "list_messages", json!({}));
    assert_eq!(empty["structuredContent"]["total"], 0);
}

#[test]
fn mcp_transport_follows_the_spec() {
    let server = start(&[]);
    let notification = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert_eq!(
        http(&server, "POST", &[], notification),
        (202, String::new())
    );
    assert_eq!(http(&server, "GET", &[], "").0, 405);
    assert_eq!(http(&server, "DELETE", &[], "").0, 405);

    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let host = server.url.trim_start_matches("http://").to_owned();
    let same = format!("http://{host}");
    assert_eq!(http(&server, "POST", &[("Origin", &same)], ping).0, 200);
    assert_eq!(
        http(&server, "POST", &[("Origin", "https://evil.test")], ping).0,
        403
    );
    assert_eq!(
        http(&server, "POST", &[("Sec-Fetch-Site", "cross-site")], ping).0,
        403
    );

    let modern = |method: &str| {
        json!({ "jsonrpc": "2.0", "id": 2, "method": method,
                "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } } })
        .to_string()
    };
    let headers = |method| {
        [
            ("MCP-Protocol-Version", "2026-07-28"),
            ("Mcp-Method", method),
        ]
    };
    let (status, body) = http(
        &server,
        "POST",
        &headers("server/discover"),
        &modern("server/discover"),
    );
    assert_eq!(status, 200, "{body}");
    let discover: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(discover["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(discover["result"]["resultType"], "complete");
    let (status, body) = http(&server, "POST", &headers("ping"), &modern("tools/list"));
    assert_eq!(status, 400);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"]["code"],
        -32020
    );
    let (status, body) = http(
        &server,
        "POST",
        &headers("resources/list"),
        &modern("resources/list"),
    );
    assert_eq!(status, 404);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"]["code"],
        -32601
    );
    let (status, _) = http(
        &server,
        "POST",
        &[],
        r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
    );
    assert_eq!(status, 400);
}

#[test]
fn foreign_host_names_are_refused_on_loopback() {
    let server = start(&[]);
    let addr = server.url.trim_start_matches("http://").to_owned();
    let port = addr.rsplit_once(':').unwrap().1.to_owned();
    let status = |host: &str| {
        let mut stream = TcpStream::connect(&addr).unwrap();
        let request =
            format!("GET /api/v1/messages HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut raw = String::new();
        std::io::Read::read_to_string(&mut stream, &mut raw).unwrap();
        raw.split_whitespace().nth(1).unwrap().to_owned()
    };
    assert_eq!(status(&format!("evil.test:{port}")), "403");
    assert_eq!(status(&format!("localhost:{port}")), "200");
    assert_eq!(status(&addr), "200");
}
