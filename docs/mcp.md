# MCP

Every running feathermail serves a [Model Context Protocol](https://modelcontextprotocol.io) endpoint at `http://localhost:8025/mcp`. AI coding agents connect to it and test email flows with tools, without the CLI. There is nothing to install besides feathermail itself.

## Connect your agent

Claude Code:

```sh
claude mcp add --transport http feathermail http://localhost:8025/mcp
```

Codex:

```sh
codex mcp add feathermail --url http://localhost:8025/mcp
```

Cursor (`.cursor/mcp.json`):

```json
{ "mcpServers": { "feathermail": { "url": "http://localhost:8025/mcp" } } }
```

VS Code (`.vscode/mcp.json`):

```json
{ "servers": { "feathermail": { "type": "http", "url": "http://localhost:8025/mcp" } } }
```

Other clients: add a Streamable HTTP server with the URL `http://localhost:8025/mcp`. If feathermail runs on another port or host, change the URL to match.

## Tools

| Tool | Does |
|---|---|
| `wait_for_message` | Waits until a matching message exists and returns its summary. Filters: `to`, `from`, `subject`, `contains`, `query`. `timeout_seconds` defaults to 30 (at most 300), and `new` accepts only mail that arrives after the call. |
| `get_codes` | Verification and one-time codes in a message, best first |
| `get_links` | Every link in a message |
| `get_message` | A message with its text body, or `format` `html`, `headers` or `raw` |
| `list_messages` | Newest messages, optionally filtered with a [search query](cli.md#search-syntax) |
| `delete_messages` | Deletes the given `ids`, or every message when `ids` is omitted |

Message IDs default to the newest message. Results come as short text and as structured JSON in the same shape as the [API](api.md). A timeout or a missing message is reported as a tool error with a hint, so the agent can retry or check the app.

## A typical run

1. The agent triggers a sign-up in the app with a unique address, such as `ana+1712@example.com`.
2. `wait_for_message` with `to: "ana+1712@example.com"` returns the message once the app has sent it.
3. `get_codes` returns the code, and the agent enters it in the app. For a link, `get_links` returns it instead.

The [agent skills](../skills/) describe this loop for agents, so they reach for feathermail without being told.

## Notes

- `wait_for_message` keeps the request open until a message arrives, for up to `timeout_seconds`. Give your client a tool timeout that allows for it.
- Browsers may only call `/mcp` from feathermail's own loopback origin, which protects against DNS rebinding. Agents and other non-browser clients are not affected.
- The endpoint supports MCP protocol versions 2026-07-28, 2025-11-25, 2025-06-18 and 2025-03-26. It is stateless, answers with plain JSON, and does not open a server-initiated stream.
