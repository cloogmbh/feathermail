# CLI

`feathermail serve` runs the server. Every other command is a client that talks to a running server at `--url` or `FEATHERMAIL_URL` (default `http://127.0.0.1:8025`).

| Command | Does |
|---|---|
| `serve` | Starts SMTP, web UI and API (see [configuration](configuration.md)) |
| `status` | Checks that the server runs and shows counts |
| `list [-n 20] [--unread]` | Newest messages |
| `show [ID] [--raw\|--html\|--headers]` | One message, the newest by default |
| `search QUERY` | Messages matching a query |
| `wait [QUERY] [--to] [--from] [--subject] [--contains] [--timeout 30s] [--since 1m\|--new]` | Blocks until a match exists, prints its ID |
| `codes [ID]` | Verification and one-time codes, best first |
| `links [ID]` | Every link |
| `delete ID...`, `clear` | Removes messages |
| `open [ID]` | Opens the web UI in the browser |
| `release ID [--to addr]` | Sends a caught mail on through `--relay` |
| `tag ID TAG...` | Replaces the tags of a message |

IDs accept `latest`, which is the default for `show`, `codes` and `links`.

## Waiting for a mail

```sh
ID=$(feathermail wait --to ana@example.com --subject verify --timeout 30s)
```

`wait` returns the newest matching message, including messages that arrived before the call, so a fast app cannot race your test. To keep tests apart, use a unique recipient per test, pass `--new` to accept only mail that arrives after the call, pass `--since 1m` to limit how far back it looks, or run `feathermail clear` before the step.

## Search syntax

`search` and the positional query of `wait` share one syntax:

| Term | Matches |
|---|---|
| `from:ana` | Sender name or address, including the envelope sender |
| `to:ana@example.com` | To, Cc, Bcc and envelope recipients |
| `subject:invoice` | Subject |
| `body:welcome` | Text and HTML body |
| `tag:auth` | Tag |
| `message-id:abc` | Message-ID header |
| `is:unread`, `is:read`, `is:tagged` | Read state, or any tag set |
| `has:attachment` | Messages with attachments |
| `"exact phrase"` | A phrase anywhere |
| `!term` or `-term` | Negates a term |

Quote the whole query when it contains spaces or starts with a dash: `feathermail search "to:ana !subject:invoice"`.

## Output and exit codes

Every command accepts `--json` for stable, PascalCase output shaped like the [API](api.md). Plain output is short and line based, so it pipes well.

| Exit code | Meaning |
|---|---|
| `0` | OK |
| `1` | Error |
| `2` | Usage error |
| `3` | Not found (no such message, no codes, no links) |
| `4` | `wait` timed out |
| `5` | Server unreachable |

Run `feathermail --help-agents` for a compact guide written for AI coding agents.
