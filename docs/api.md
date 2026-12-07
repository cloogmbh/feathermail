# API

The web UI runs on a JSON API at `http://localhost:8025`. Responses use PascalCase keys, and every message ID also accepts `latest`.

## Messages

| Method and path | Does |
|---|---|
| `GET /api/v1/messages?start&limit` | Lists messages, newest first |
| `GET /api/v1/search?query&start&limit` | Searches with the [query syntax](cli.md#search-syntax) |
| `DELETE /api/v1/search?query` | Deletes every match |
| `PUT /api/v1/messages` `{"IDs":[],"Read":true}` | Marks messages read or unread (no IDs: all) |
| `DELETE /api/v1/messages` `{"IDs":[]}` | Deletes messages (no body: all) |
| `GET /api/v1/message/{id}` | Full message, and marks it read |
| `GET /api/v1/message/{id}/headers` | Headers |
| `GET /api/v1/message/{id}/raw` | Raw source |
| `GET /api/v1/message/{id}/part/{PartID}` | One attachment or inline part |
| `GET /api/v1/message/{id}/links` | Every link in the message |
| `GET /api/v1/message/{id}/codes` | Verification and one-time codes, best first |
| `POST /api/v1/message/{id}/release` `{"To":[]}` | Sends the message on through the configured relay |
| `POST /api/v1/send` | Stores a message built from JSON, see [provider mocks](providers.md#send-api) |
| `GET /api/v1/tags` | All tags in use |
| `PUT /api/v1/tags` `{"IDs":[],"Tags":[]}` | Replaces the tags of messages |
| `GET /view/{id}.html`, `.txt`, `.eml` | Rendered views and download |

## Waiting

`GET /api/v1/wait?query&timeout&since&new` is a long poll. It answers with the summary of the first matching message (`ID`, `From`, `To`, `Subject` and so on), or with `408` once `timeout` seconds have passed. Like `feathermail wait`, it also returns messages that arrived before the call unless `new` is set.

```sh
curl "http://localhost:8025/api/v1/wait?query=to:ana@example.com&timeout=30"
```

## Live events

`GET /api/events` is a Server-Sent Events stream with `new`, `update`, `delete` and `truncate` events. The web UI uses it to update the inbox without polling.

## Status

| Method and path | Does |
|---|---|
| `GET /api/v1/info` | Version, message counts, tags, storage mode and SMTP port |
| `GET /livez`, `GET /readyz` | Health checks |

## MCP

`POST /mcp` is a Model Context Protocol endpoint for AI coding agents. See [MCP](mcp.md).

## Requests from browsers

Requests that change something are rejected when they come from another origin, so a web page you visit cannot clear your inbox or release mail through your relay. Scripts, test runners and the CLI send no `Origin` header and are not affected.
