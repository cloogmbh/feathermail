# feathermail

The product name is always written **feathermail**: lowercase, one word, in code, docs, UI and commits. The company is written **Cloo GmbH**.

All copy is English only: web UI, CLI output, docs. MIT licensed.

This is a public open source repo. Describe feathermail on its own terms: never name or compare against other mail catchers in anything public (README, docs, site, code, comments, commit messages, repo metadata), and never name private projects or clients that use it.

A featherweight mail catcher: one static Rust binary that catches SMTP and provider API mail for development and tests. Lightness is the product, so every dependency and every resident byte needs a reason.

## Gate

```
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

Zero warnings. The end-to-end tests in `tests/e2e.rs` spawn the real binary on port 0 and talk SMTP over sockets.

## Conventions

- The server runs on a single-threaded Tokio runtime; CLI commands stay synchronous and use the small HTTP client in `src/client.rs`.
- The HTTP API under `/api/v1` uses PascalCase JSON and `latest` as an ID; test helpers depend on its shape, so keep it stable. Extensions (`wait`, `links`, `codes`, `/api/events` SSE, provider mocks) keep that style.
- CLI `--json` output and exit codes (0 ok, 1 error, 2 usage, 3 not found, 4 timeout, 5 unreachable) are a stable contract for agents. `AGENTS.md` is printed by `feathermail --help-agents`; keep it in sync with the CLI.
- Prefer about 100 lines of own code over a new crate (base64, HTTP client, link and code extraction are hand-written on purpose).
- The web UI lives in `web/` as plain HTML, CSS and JS, compiled in with `include_str!`; rebuild to see changes.
- The binary binds `127.0.0.1` by default because there is no login; only the Docker image binds `0.0.0.0` (port mapping decides exposure there). Keep it that way.
- Mail HTML and parts are untrusted: they are served sandboxed (CSP `sandbox`, `nosniff`), and state-changing requests from foreign origins are rejected.
- The MCP server (`src/mcp.rs`, `POST /mcp`) exposes the same operations as the CLI; keep tools, `AGENTS.md`, `docs/mcp.md` and the skills in `skills/` in sync.

## Docs, site and releases

- `README.md` stays short; reference lives in `docs/`. The website in `site/` (plain HTML and CSS) renders the same content and deploys to https://feathermail.cloo-gmbh.de as a Cloudflare Worker with static assets (`site/wrangler.jsonc`, `npx wrangler deploy` from `site/`). The pages are generated: edit the templates in `site/_build/` and run `python3 site/_build/build.py` after changing docs or the version, never the generated files (HTML, `robots.txt`, `sitemap.xml`, `llms.txt`, `llms-full.txt`). The logo is the single file `web/favicon.svg`, copied to `site/favicon.svg`.
- Release: bump `Cargo.toml`, move `CHANGELOG.md` entries under the new version, push tag `vX.Y.Z`. `release.yml` builds binaries and the GitHub Release (notes from the changelog) and updates the formula in `cloogmbh/homebrew-tap`; `image.yml` publishes the Docker image.
