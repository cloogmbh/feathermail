# feathermail for agents

feathermail catches every email your app sends (SMTP on `localhost:1025`, web UI and API on `http://localhost:8025`). Use it to prove that an email went out and to read what is inside it.

## Loop for testing an email flow

1. Check the server: `feathermail status`. Exit code 5 means it is not running; start it in the background with `feathermail serve &`.
2. Trigger the action in the app (sign up, reset password, invite).
3. `ID=$(feathermail wait --to user@example.com --subject "verify" --timeout 30s)` blocks until a matching email exists and prints its ID. It also returns emails that arrived before the call, so a fast app never races you. Use a unique recipient per test, or `--new` to accept only emails that arrive after the call.
4. Read what you need from that ID:
   - `feathermail codes $ID`: verification and OTP codes, best first. Take the first line.
   - `feathermail links $ID`: every link, one per line (`| grep verify`).
   - `feathermail show $ID`: headers and text body. `--html`, `--raw`, `--headers` for the rest.
5. Clean up when the test isolation needs it: `feathermail clear`, or `feathermail delete $ID`.

## Output and exit codes

Every command takes `--json` for stable, PascalCase output shaped like the HTTP API. Plain output is short and line based, so it pipes well.

| Exit | Meaning |
|------|---------|
| 0 | ok |
| 1 | error |
| 2 | usage |
| 3 | not found (no such message, no codes, no links) |
| 4 | `wait` timed out |
| 5 | server unreachable |

## Searching

`feathermail search` and the positional terms of `wait` share one syntax: `from:`, `to:`, `subject:`, `body:`, `tag:`, `is:unread`, `has:attachment`, `"exact phrase"`, and `!term` to negate. Quote the whole query when a term starts with a dash: `feathermail search "to:ana -subject:invoice"`. IDs accept `latest` (the default for `show`, `codes`, `links`).

## Apps that send through an email API

The app keeps its provider SDK and points the base URL at feathermail; every API call becomes a caught email tagged with the provider:

- Resend: `RESEND_BASE_URL=http://localhost:8025/resend` (Node, PHP), `RESEND_API_URL` (Python). Any API key works.
- Amazon SES v1 and v2: set the SDK endpoint to `http://localhost:8025/ses` with any credentials.

## MCP

The same loop works through MCP tools when your client is connected to `http://localhost:8025/mcp` (`claude mcp add --transport http feathermail http://localhost:8025/mcp`): `wait_for_message`, `get_codes`, `get_links`, `get_message`, `list_messages`, `delete_messages`.

## Other servers

Point the CLI elsewhere with `--url http://host:port` or `FEATHERMAIL_URL`. Raw HTTP works too: `GET /api/v1/wait?query=to:ana&timeout=30` is the same long poll as `feathermail wait`.
