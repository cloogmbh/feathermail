# Security policy

## Supported versions

Security fixes go into the latest release. Please update before reporting.

## Reporting a vulnerability

Report vulnerabilities privately through [GitHub's private vulnerability reporting](https://github.com/cloogmbh/feathermail/security/advisories/new), or by email to info@cloo-gmbh.de. Please do not open a public issue.

Include the version, how to reproduce the problem and what an attacker could do with it. We aim to answer within a few working days, will tell you when a fix is released, and credit you if you want.

## Scope

feathermail is a development tool without a login. These are part of its design and not vulnerabilities:

- Anyone who can reach the HTTP port can read and delete caught mail. The binary binds to localhost by default for that reason.
- The SMTP server accepts any credentials.

These are in scope, among others:

- A web page in the developer's browser reading or changing the inbox, or releasing mail through the relay.
- Script execution from mail content in the web UI.
- Crashes or memory exhaustion caused by a single crafted message within the configured size limit.
- Credentials sent in plain text to a relay.
