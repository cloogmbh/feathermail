---
name: feathermail
description: Test email flows with feathermail, the local mail catcher. Use when verifying that an app sent an email (sign-up, password reset, invitation, magic link, notification), or when a flow needs the code or link inside one.
---

# Testing email flows with feathermail

feathermail catches every email the app sends in development: SMTP on `localhost:1025`, web UI, API and MCP on `http://localhost:8025`. Nothing reaches a real inbox, so every email flow can be tested end to end.

## Loop

1. **Check the server.** `feathermail status` (exit code 5: not running). Start it in the background with `feathermail serve`, or `docker run -d -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 ghcr.io/cloogmbh/feathermail`. If the app does not send to it yet, use the `feathermail-setup` skill first.
2. **Pick a unique recipient** for this run, such as `ana+<timestamp>@example.com`, so earlier mail never matches.
3. **Trigger the action** in the app: submit the form, call the endpoint, run the job.
4. **Wait for the mail.** It is proof the email went out:
   ```sh
   ID=$(feathermail wait --to ana+1712@example.com --subject verify --timeout 30s)
   ```
   Exit code 4 means nothing matched in time: the app did not send, sent to another address, or its queue worker is not running. Check the app's logs and queue before retrying.
5. **Read what the flow needs** from that ID:
   - `feathermail codes $ID`: verification and one-time codes, best first. Use the first line.
   - `feathermail links $ID | grep reset`: the action link. Open it in the browser or request it to continue the flow.
   - `feathermail show $ID`: headers and text body, to check recipient, subject, language and content. `--html` for the HTML body.
6. **Continue the flow** with the code or link, and verify the outcome the user would see (verified account, new password works, invitation accepted).

## Tools

- **MCP**: when feathermail's MCP tools are connected (`wait_for_message`, `get_codes`, `get_links`, `get_message`, `list_messages`, `delete_messages`), use them in the same loop instead of the CLI.
- **CLI**: every command takes `--json`. Exit codes: 0 ok, 1 error, 2 usage, 3 not found, 4 wait timed out, 5 server unreachable. `feathermail --help-agents` prints the full guide.
- **HTTP**: `GET http://localhost:8025/api/v1/wait?query=to:ana@example.com&timeout=30` is the same long poll, for test code without the CLI.

## Search syntax

`wait` and `search` take `from:`, `to:`, `subject:`, `body:`, `tag:`, `is:unread`, `has:attachment`, `"exact phrase"` and `!term`. Quote the whole query when it contains spaces.

## Notes

- `wait` also returns mail that arrived before the call, so a fast app never races the test. Pass `--new` to accept only later mail.
- Apps on Resend or Amazon SES show up tagged `resend` or `ses` when their SDK points at feathermail.
- `feathermail clear` empties the inbox. Use it only when the test needs a clean slate, since other work may rely on caught mail.
