---
name: feathermail-setup
description: Set up feathermail as a project's local mail catcher. Use when a project needs to catch email in development, tests or CI, or when switching its development mail to feathermail.
---

# Setting up feathermail in a project

Goal: in development and tests, every email the app sends lands in feathermail and never in a real inbox. Production mail settings stay untouched.

## Steps

1. **Find how the app sends mail.** Search the code and env files for the mailer: SMTP settings (`MAIL_HOST`, `SMTP_URL`, `EMAIL_HOST`, nodemailer `createTransport`), a provider SDK (Resend, Amazon SES), or the framework's mail config. Note every path: auth mails and notification mails sometimes use different transports. Done when each mail-sending path has its transport named.
2. **Run feathermail** the way the project runs its other local services:
   - Docker Compose project: add a service.
     ```yaml
     feathermail:
       image: ghcr.io/cloogmbh/feathermail:0.2
       ports:
         - "127.0.0.1:1025:1025"
         - "127.0.0.1:8025:8025"
     ```
     Pick other host ports if 1025 or 8025 are taken, and keep the container ports.
   - Otherwise: install the binary (`brew install cloogmbh/tap/feathermail`, or `curl -fsSL https://raw.githubusercontent.com/cloogmbh/feathermail/main/install.sh | sh`) and document `feathermail serve`.
3. **Point every transport at it** in the development config (`.env.example`, `.env.development`, `docker-compose.yml`, framework dev settings):
   - SMTP: host `127.0.0.1` (or the Compose service name from other containers), port `1025`, no TLS, no credentials.
   - Resend: `RESEND_BASE_URL=http://127.0.0.1:8025/resend` (Node, PHP) or `RESEND_API_URL` (Python), any API key.
   - Amazon SES: SDK endpoint `http://127.0.0.1:8025/ses`, or `AWS_ENDPOINT_URL_SESV2=http://127.0.0.1:8025`, any credentials.
   - Anything that defaults to logging mail in development: switch it to one of the transports above so the mail becomes testable.
4. **CI**: run feathermail as a service container in the jobs that run end-to-end tests (same image, ports `1025` and `8025`), with the same environment as development.
5. **Verify** by triggering one real mail from each path found in step 1 and catching it: `feathermail wait --to <recipient> --timeout 30s`. Done when every path delivered a mail into feathermail. The `feathermail` skill covers testing the flows from here.
6. **Document** the inbox URL (`http://localhost:8025`) where the project lists its local services.

Full reference: https://feathermail.cloo-gmbh.de/docs/
