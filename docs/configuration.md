# Configuration

`feathermail serve` takes flags, and each flag has an environment variable.

| Flag | Environment variable | Default |
|---|---|---|
| `--smtp` | `FEATHERMAIL_SMTP` | `127.0.0.1:1025` |
| `--http` | `FEATHERMAIL_HTTP` | `127.0.0.1:8025` |
| `--max` | `FEATHERMAIL_MAX` | `500` (`0` keeps everything) |
| `--storage` | `FEATHERMAIL_STORAGE` | memory only |
| `--smtp-max-size` | `FEATHERMAIL_SMTP_MAX_SIZE` | `25` (MB) |
| `--smtp-tls` | `FEATHERMAIL_SMTP_TLS` | off |
| `--smtp-tls-cert`, `--smtp-tls-key` | `FEATHERMAIL_SMTP_TLS_CERT`, `FEATHERMAIL_SMTP_TLS_KEY` | self-signed |
| `--relay` | `FEATHERMAIL_RELAY` | none |
| `--relay-insecure` | `FEATHERMAIL_RELAY_INSECURE` | off |
| `--hostname` | `FEATHERMAIL_HOSTNAME` | `feathermail` |
| `--quiet` | `FEATHERMAIL_QUIET` | off |

Client commands find the server through `--url` or `FEATHERMAIL_URL` (default `http://127.0.0.1:8025`).

## Listening addresses

The binary listens on `127.0.0.1` only, because feathermail has no login. To reach it from other machines, bind to another address on purpose (`--http 0.0.0.0:8025`) and put a proxy with authentication in front of the web UI. On a loopback address, requests are only answered when their host name is `localhost`, a `*.localhost` name or a loopback IP, which stops DNS rebinding pages from reading the inbox. The Docker image listens on all interfaces inside the container, so the port mapping decides who can reach it.

## Storage

By default, messages live in memory and the oldest go first once `--max` is reached. With `--storage DIR`, each message is written as `<id>.eml` plus a small `<id>.json` with its metadata, and the inbox survives restarts. The files are plain mail, so you can grep them or open them in any mail client. Search always runs in memory.

## SMTP

The SMTP server supports `AUTH PLAIN`, `LOGIN` and `CRAM-MD5` (any credentials pass), `SIZE`, `PIPELINING`, `8BITMIME` and `SMTPUTF8`. Messages larger than `--smtp-max-size` are rejected, and JSON bodies of the provider mocks follow the same limit.

`--smtp-tls` offers `STARTTLS` with a self-signed certificate created at startup. Pass `--smtp-tls-cert` and `--smtp-tls-key` with PEM files to use your own certificate. Clients that do not ask for TLS keep working in plain text.

## Releasing mail to a real server

`--relay smtp://user:pass@host:587` (or `smtps://host:465`) lets you send a caught message on with `feathermail release ID` or the API. `STARTTLS` is used whenever the upstream offers it, and credentials only travel encrypted. Add `--relay-insecure` for an upstream with a self-signed certificate.

## Docker

```sh
docker run --rm -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 ghcr.io/cloogmbh/feathermail
```

Keep messages across restarts with a volume:

```sh
docker run --rm -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 \
  -v feathermail:/data -e FEATHERMAIL_STORAGE=/data \
  ghcr.io/cloogmbh/feathermail
```

Images for `linux/amd64` and `linux/arm64` are published for every release as `X.Y.Z`, `X.Y` and `latest`. The image is built `FROM scratch` with a static binary, runs as an unprivileged user and has a health check.

Docker Compose:

```yaml
services:
  mail:
    image: ghcr.io/cloogmbh/feathermail:0.2
    ports:
      - "127.0.0.1:1025:1025"
      - "127.0.0.1:8025:8025"
```

Other services in the same Compose project reach it at `mail:1025`.
