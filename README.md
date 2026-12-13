<p align="center">
  <img src="web/favicon.svg" width="72" height="72" alt="">
</p>

<h1 align="center">feathermail</h1>

<p align="center">
  The local email inbox for development and end-to-end tests.<br>
  Your app sends to <code>localhost:1025</code>. You read the mail in your browser, and your tests wait for it and pull out the code or link.
</p>

<p align="center">
  <a href="https://github.com/cloogmbh/feathermail/actions/workflows/ci.yml"><img src="https://github.com/cloogmbh/feathermail/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/cloogmbh/feathermail/releases/latest"><img src="https://img.shields.io/github/v/release/cloogmbh/feathermail" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/cloogmbh/feathermail" alt="MIT license"></a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/inbox-dark.png">
  <img src="docs/assets/inbox-light.png" alt="The feathermail inbox showing a sign-in mail with its detected code and a copy button">
</picture>

Point your app's SMTP settings, or its Resend or Amazon SES SDK, at feathermail. Sign-up codes, password resets and invites land in a local inbox instead of a real one, so you can click through a flow while you build it and assert on it in your end-to-end tests. Read the mail in the browser, through a JSON API, with a CLI made for test scripts, or through the built-in MCP server for AI coding agents.

- **Nothing to set up.** Start it, point your app at `localhost:1025`, open `localhost:8025`.
- **Built for end-to-end tests.** `feathermail wait` blocks until the mail arrives, `codes` pulls out the verification code, `links` lists every link.
- **Ready for agents.** A built-in MCP server and agent skills let coding agents test sign-up and reset flows on their own.
- **Works with provider SDKs.** Keep Resend or Amazon SES in your code and change only the base URL.
- **Light.** One thread, a 4 MB binary, a 4 MB Docker image built `FROM scratch`.

## Install

Homebrew:

```sh
brew install cloogmbh/tap/feathermail
```

Install script for macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/cloogmbh/feathermail/main/install.sh | sh
```

Docker:

```sh
docker run --rm -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 ghcr.io/cloogmbh/feathermail
```

Or download a binary for Linux, macOS or Windows from the [latest release](https://github.com/cloogmbh/feathermail/releases/latest), or build it with Cargo:

```sh
cargo install --locked --git https://github.com/cloogmbh/feathermail
```

## Quickstart

```sh
feathermail serve
```

SMTP now listens on `localhost:1025` (no TLS, any or no credentials) and the inbox is at http://localhost:8025. Send a mail from your app, then:

```sh
feathermail list                                      # newest first
feathermail wait --to ana@example.com --timeout 30s   # blocks until it arrives, prints its ID
feathermail codes                                     # verification codes in the newest mail
feathermail links                                     # every link in it
```

## In your tests

A Playwright test that signs up and enters the code from the mail:

```ts
import { execFileSync } from "node:child_process";

const id = execFileSync("feathermail", ["wait", "--to", email, "--timeout", "30s"]).toString().trim();
const [code] = execFileSync("feathermail", ["codes", id]).toString().trim().split("\n");
await page.getByLabel("Code").fill(code);
```

Every command takes `--json` and uses fixed exit codes, so scripts and agents can rely on the output. `wait` also returns mail that arrived before the call, so a fast app never races your test. [More recipes](docs/recipes.md) cover Laravel, Node, Next.js and GitHub Actions.

## For AI coding agents

Connect the MCP server that every running feathermail serves at `/mcp`:

```sh
claude mcp add --transport http feathermail http://localhost:8025/mcp
```

Agents then get tools such as `wait_for_message`, `get_codes` and `get_links`. Other clients take the same URL, see [MCP](docs/mcp.md).

To teach your agent the whole workflow, from wiring a project to feathermail to testing its email flows, install the agent skills:

```sh
npx skills add cloogmbh/feathermail
```

## Features

- **SMTP server** with `AUTH PLAIN`, `LOGIN` and `CRAM-MD5` (any credentials pass), optional `STARTTLS`, `SIZE`, `PIPELINING`, `8BITMIME` and `SMTPUTF8`.
- **Full MIME parsing**: text, HTML, attachments, inline images, headers and raw source. Envelope recipients missing from To and Cc show up as Bcc.
- **Web UI** with a live inbox, search, a sandboxed HTML view and a copy button for detected codes. Light and dark mode.
- **Storage** in memory with a limit, or as plain `.eml` files you can grep or open in any mail client.
- **JSON API** with long polling and Server-Sent Events for live updates.
- **Provider mocks** for Resend and Amazon SES (v1 and v2), plus a JSON send endpoint.
- **Release** a mail to a real SMTP server when you want to see it in a real inbox.

## Documentation

The full documentation is also at [feathermail.cloo-gmbh.de/docs](https://feathermail.cloo-gmbh.de/docs/).

- [CLI](docs/cli.md): commands, search syntax and exit codes
- [Configuration](docs/configuration.md): flags, environment variables, storage, TLS, relay and Docker
- [API](docs/api.md): HTTP endpoints and live events
- [Provider mocks](docs/providers.md): Resend, Amazon SES and the send API
- [MCP](docs/mcp.md): connecting Claude Code, Cursor, VS Code, Codex and other agents
- [Recipes](docs/recipes.md): Laravel, Node, Next.js, Playwright and CI
- [Agent skills](skills/): `feathermail` for testing email flows, `feathermail-setup` for wiring a project
- [AGENTS.md](AGENTS.md): the short guide for AI coding agents, also printed by `feathermail --help-agents`

## Security

feathermail is a development tool and has no login. The binary listens on localhost only, mail HTML is rendered in a sandbox, and requests from other origins cannot change anything, so a web page you visit cannot clear your inbox or use your relay. Do not expose it to the internet without a proxy that adds authentication. To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build, test and keep the binary light.

## License

[MIT](LICENSE)
