# feathermail

A local mail catcher for development and tests. Your app sends email over SMTP (or through the Resend or Amazon SES SDK), feathermail catches it, and you read it in the browser, over a JSON API, or from a CLI built for test scripts and AI coding agents.

One static binary of about 3 MB that idles at under 4 MB of RAM.

## Quickstart

```sh
cargo install --git https://github.com/cloogmbh/feathermail
feathermail serve    # SMTP on localhost:1025, web UI on http://localhost:8025
```

Or with Docker: `docker run -p 1025:1025 -p 8025:8025 ghcr.io/cloogmbh/feathermail`.

Point your app at `localhost:1025` (no TLS, any or no credentials), send something, then:

```sh
feathermail list                                   # newest first
feathermail wait --to ana@example.com --timeout 30s  # blocks until it arrives, prints the ID
feathermail codes                                  # verification codes in the newest mail
feathermail links                                  # every link in it
feathermail open                                   # web UI in the browser
```

## What it does

- **SMTP server** with `AUTH PLAIN/LOGIN/CRAM-MD5` (any credentials pass), optional `STARTTLS` (self-signed or your own certificate), `SIZE`, `PIPELINING`, `8BITMIME`, `SMTPUTF8`.
- **Full MIME parsing**: text, HTML, attachments, inline images, headers, raw source. Envelope recipients missing from To and Cc show up as Bcc.
- **Storage** in memory with a limit (`--max`, default 500, oldest go first), or as plain files with `--storage DIR`: one `<id>.eml` and a small `<id>.json` per mail. Files were chosen over SQLite because they need no extra dependency, keep the binary static, and stay useful on their own: you can grep them or open them in any mail client. Search runs in memory either way.
- **JSON API** under `/api/v1` for test helpers and scripts.
- **Live updates** over Server-Sent Events at `/api/events`.
- **Release** a caught mail to a real SMTP server (`--relay smtp://user:pass@host:587`). STARTTLS is used whenever the upstream offers it, credentials only travel encrypted, and `--relay-insecure` accepts a self-signed upstream certificate.
- **Tags** from the `X-Tags` header, the API, or the CLI.
- **Provider mocks** for Resend and Amazon SES, so apps that send through an email API are caught too.

## CLI

Client commands talk to a running server (`--url` or `FEATHERMAIL_URL`, default `http://127.0.0.1:8025`). Every command accepts `--json` for stable machine output. `feathermail --help-agents` prints a short guide for AI agents (the same text as [AGENTS.md](AGENTS.md)).

| Command | Does |
|---|---|
| `serve` | Starts SMTP, web UI and API |
| `status` | Checks that the server runs, shows counts |
| `list [-n 20] [--unread]` | Newest messages |
| `show [ID] [--raw\|--html\|--headers]` | One message, the newest by default |
| `search QUERY` | `from:` `to:` `subject:` `body:` `tag:` `is:unread` `has:attachment` `"phrase"` `!term` |
| `wait [QUERY] [--to] [--from] [--subject] [--contains] [--timeout 30s] [--since 1m\|--new]` | Blocks until a match exists, prints its ID |
| `codes [ID]` | Verification and OTP codes, best first |
| `links [ID]` | Every link |
| `delete ID...`, `clear` | Removes messages |
| `open [ID]` | Opens the web UI |
| `release ID [--to addr]` | Sends a caught mail on through `--relay` |
| `tag ID TAG...` | Replaces the tags |

Exit codes: `0` ok, `1` error, `2` usage, `3` not found, `4` wait timed out, `5` server unreachable.

`wait` also returns mails that arrived before it was called, so a fast app cannot race your test. Use a unique recipient per test, `--new` to accept only later mail, or `feathermail clear` before the step.

## Configuration

| Flag | Env | Default |
|---|---|---|
| `--smtp` | `FEATHERMAIL_SMTP` | `127.0.0.1:1025` |
| `--http` | `FEATHERMAIL_HTTP` | `127.0.0.1:8025` |
| `--max` | `FEATHERMAIL_MAX` | `500` (`0` keeps everything) |
| `--storage` | `FEATHERMAIL_STORAGE` | memory only |
| `--smtp-max-size` | `FEATHERMAIL_SMTP_MAX_SIZE` | `25` (MB) |
| `--smtp-tls` | `FEATHERMAIL_SMTP_TLS` | off |
| `--smtp-tls-cert`, `--smtp-tls-key` | `FEATHERMAIL_SMTP_TLS_CERT`, `FEATHERMAIL_SMTP_TLS_KEY` | self-signed |
| `--relay` | `FEATHERMAIL_RELAY` | none |
| `--relay-insecure` | `FEATHERMAIL_RELAY_INSECURE` | off (verify the upstream certificate) |
| `--hostname` | `FEATHERMAIL_HOSTNAME` | `feathermail` |
| `--quiet` | `FEATHERMAIL_QUIET` | off |

The binary listens on localhost only. The Docker image listens on all interfaces.

## Docker

```sh
docker run --rm -p 1025:1025 -p 8025:8025 ghcr.io/cloogmbh/feathermail
docker run --rm -p 1025:1025 -p 8025:8025 -v feathermail:/data -e FEATHERMAIL_STORAGE=/data ghcr.io/cloogmbh/feathermail
```

Images for `linux/amd64` and `linux/arm64` are published for every release tag (`0.1.0`, `0.1`, `latest`).

The image is built `FROM scratch` with a static musl binary, runs as an unprivileged user and has a health check (`feathermail status`).

```yaml
# docker-compose.yml
services:
  mail:
    image: ghcr.io/cloogmbh/feathermail:0.1
    ports: ["1025:1025", "8025:8025"]
```

## Using it from your app

### Laravel

`.env`:

```ini
MAIL_MAILER=smtp
MAIL_HOST=127.0.0.1      # "mail" when feathermail runs as a Sail/compose service
MAIL_PORT=1025
MAIL_USERNAME=null
MAIL_PASSWORD=null
MAIL_ENCRYPTION=null
```

Using the `resend` mailer instead? Keep it and add `RESEND_BASE_URL=http://127.0.0.1:8025/resend`; the Resend PHP SDK reads that variable. For the `ses` or `ses-v2` mailer, give the AWS client an endpoint in `config/services.php` (`'ses' => [..., 'endpoint' => env('SES_ENDPOINT')]`) with `SES_ENDPOINT=http://127.0.0.1:8025/ses`.

A Pest or PHPUnit feature test can wait for the mail over HTTP:

```php
$mail = Http::timeout(35)->get('http://127.0.0.1:8025/api/v1/wait', [
    'query' => 'to:ana@example.com subject:verify', 'timeout' => 30,
])->throw()->json();
$codes = Http::get("http://127.0.0.1:8025/api/v1/message/{$mail['ID']}/codes")->json('Codes');
```

### Node (Nodemailer)

```js
import nodemailer from "nodemailer";

const transport = nodemailer.createTransport({ host: "127.0.0.1", port: 1025 });
await transport.sendMail({ from: "app@example.com", to: "ana@example.com", subject: "Hi", text: "Hello" });
```

Amazon SES through the AWS SDK:

```js
import { SESv2Client, SendEmailCommand } from "@aws-sdk/client-sesv2";

const ses = new SESv2Client({
  region: "eu-central-1",
  endpoint: process.env.SES_ENDPOINT,          // http://127.0.0.1:8025/ses in development
  credentials: { accessKeyId: "dev", secretAccessKey: "dev" },
});
```

### Next.js

Send from a server action or route handler with Nodemailer as above, or keep Resend and set the base URL in `.env.local`:

```ini
RESEND_API_KEY=re_dev
RESEND_BASE_URL=http://127.0.0.1:8025/resend
```

A Playwright test then reads the code the way a user would:

```ts
import { execFileSync } from "node:child_process";

const id = execFileSync("feathermail", ["wait", "--to", email, "--timeout", "30s"]).toString().trim();
const [code] = execFileSync("feathermail", ["codes", id]).toString().trim().split("\n");
await page.getByLabel("Code").fill(code);
```

## Provider mocks

| Provider | Point the SDK at | Endpoints |
|---|---|---|
| Resend | `RESEND_BASE_URL=http://localhost:8025/resend` (Node, PHP), `RESEND_API_URL` (Python) | `POST /emails`, `POST /emails/batch`, `GET /emails/{id}` |
| Amazon SES v1 | endpoint `http://localhost:8025/ses` | `SendEmail`, `SendRawEmail` |
| Amazon SES v2 | endpoint `http://localhost:8025/ses` | `SendEmail` with `Simple`, `Raw` or `Template` content |

Any API key or credentials work. Mails are tagged `resend` or `ses`; Resend tags become `name:value` tags. Templates are not rendered: the mail shows the template name and its data. Resend attachments given by remote `path` are skipped.

## API

Core endpoints:

| Method and path | Does |
|---|---|
| `GET /api/v1/messages?start&limit` | List, newest first |
| `GET /api/v1/search?query&start&limit` | Search |
| `DELETE /api/v1/search?query` | Delete matches |
| `PUT /api/v1/messages` `{"IDs":[],"Read":true}` | Mark read or unread (no IDs: all) |
| `DELETE /api/v1/messages` `{"IDs":[]}` | Delete (no body: all) |
| `GET /api/v1/message/{id}` | Full message, marks it read. `latest` works as ID |
| `GET /api/v1/message/{id}/headers`, `/raw`, `/part/{PartID}` | Headers, source, attachment |
| `POST /api/v1/message/{id}/release` `{"To":[]}` | Relay it on |
| `POST /api/v1/send` `{"From":{"Email":""},"To":[],"Subject":"","Text":""}` | Store a mail built from JSON (returns `{"ID"}`) |
| `GET`, `PUT /api/v1/tags` | Tags |
| `GET /api/v1/info`, `/livez`, `/readyz` | Status |
| `GET /view/{id}.html`, `.txt`, `.eml` | Rendered views and download |

feathermail additions: `GET /api/v1/wait?query&timeout&since&new` (long poll, `408` on timeout), `GET /api/v1/message/{id}/links`, `GET /api/v1/message/{id}/codes`, and `GET /api/events` (SSE with `new`, `update`, `delete`, `truncate` events).

## Security

feathermail is a development tool and has no login. It binds to localhost by default. Mail HTML is shown in a sandboxed iframe and served with a CSP sandbox, attachments other than images are downloaded instead of rendered, and state changing requests from other origins are rejected, so a web page you visit cannot clear your inbox or use your relay.

## License

MIT, see [LICENSE](LICENSE).

## Development

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```
