# Changelog

All notable changes to feathermail are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.1] - 2026-12-13

### Changed

- Amazon SES message tags (`EmailTags` in v2, `Tags` in v1) become `name:value` tags, like Resend tags.

### Fixed

- A request with a very large number of tags no longer blocks the server: tags are deduplicated in linear time.

- Docker run examples publish SMTP and HTTP ports on localhost only.

## [0.2.0] - 2026-12-07

### Added

- MCP server at `/mcp`, so AI coding agents can wait for mail and read codes and links through tools instead of the CLI.
- Agent skill, installable with `npx skills add cloogmbh/feathermail`.
- Prebuilt binaries for Linux (x86_64, arm64), macOS (Apple silicon, Intel) and Windows (x86_64) on every release, with SHA-256 checksums.
- Install script for macOS and Linux, and a Homebrew formula (`brew install cloogmbh/tap/feathermail`).
- Documentation for the CLI, configuration, API, MCP, provider mocks and recipes, and a website at https://feathermail.cloo-gmbh.de.

### Security

- When bound to a loopback address (the default), the server answers only to loopback host names. A web page that points its own domain at 127.0.0.1 (DNS rebinding) can no longer read or change the inbox.

## [0.1.1] - 2026-12-07

### Added

- `POST /api/v1/send` stores a message built from JSON.

### Changed

- JSON request bodies may be as large as `--smtp-max-size` allows, instead of a fixed 2 MB.

## [0.1.0] - 2026-12-07

### Added

- SMTP server with `AUTH`, optional `STARTTLS`, `SIZE`, `PIPELINING`, `8BITMIME` and `SMTPUTF8`.
- Web UI with a live inbox, search, a sandboxed HTML view and detected verification codes.
- JSON API with long polling (`/api/v1/wait`) and Server-Sent Events.
- CLI built for tests and agents: `wait`, `codes`, `links`, `--json` and fixed exit codes.
- Storage in memory or as `.eml` files.
- Resend and Amazon SES (v1 and v2) API mocks.
- Release of caught mail to a real SMTP server, including self-signed upstreams.
- Multi-arch Docker image at `ghcr.io/cloogmbh/feathermail`.

[Unreleased]: https://github.com/cloogmbh/feathermail/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/cloogmbh/feathermail/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/cloogmbh/feathermail/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/cloogmbh/feathermail/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/cloogmbh/feathermail/releases/tag/v0.1.0
