# Recipes

Point your app's SMTP settings at `127.0.0.1:1025` with no TLS and no credentials. If feathermail runs as a Compose service, use the service name as host.

## Laravel

`.env`:

```ini
MAIL_MAILER=smtp
MAIL_HOST=127.0.0.1
MAIL_PORT=1025
MAIL_USERNAME=null
MAIL_PASSWORD=null
MAIL_ENCRYPTION=null
```

Using the `resend` mailer? Keep it and add `RESEND_BASE_URL=http://127.0.0.1:8025/resend`. For the `ses` or `ses-v2` mailer, give the AWS client an endpoint in `config/services.php` (`'ses' => [..., 'endpoint' => env('SES_ENDPOINT')]`) with `SES_ENDPOINT=http://127.0.0.1:8025/ses`.

A Pest or PHPUnit feature test can wait for the mail over HTTP:

```php
$mail = Http::timeout(35)->get('http://127.0.0.1:8025/api/v1/wait', [
    'query' => 'to:ana@example.com subject:verify',
    'timeout' => 30,
])->throw()->json();

$code = Http::get("http://127.0.0.1:8025/api/v1/message/{$mail['ID']}/codes")->json('Codes.0');
```

## Node

```js
import nodemailer from "nodemailer";

const transport = nodemailer.createTransport({ host: "127.0.0.1", port: 1025 });
await transport.sendMail({ from: "app@example.com", to: "ana@example.com", subject: "Hi", text: "Hello" });
```

Apps on Resend or Amazon SES keep their SDK, see [provider mocks](providers.md).

## Next.js and Playwright

Send from a server action or route handler with Nodemailer as above, or keep Resend and set the base URL in `.env.local`:

```ini
RESEND_API_KEY=re_dev
RESEND_BASE_URL=http://127.0.0.1:8025/resend
```

A Playwright test then reads the code the way a user would:

```ts
import { execFileSync } from "node:child_process";

const email = `ana+${Date.now()}@example.com`;
await page.getByLabel("Email").fill(email);
await page.getByRole("button", { name: "Sign up" }).click();

const id = execFileSync("feathermail", ["wait", "--to", email, "--timeout", "30s"]).toString().trim();
const [code] = execFileSync("feathermail", ["codes", id]).toString().trim().split("\n");
await page.getByLabel("Code").fill(code);
```

Without the CLI, the same works over HTTP:

```ts
const mail = await fetch(`http://127.0.0.1:8025/api/v1/wait?query=to:${email}&timeout=30`).then((r) => r.json());
const { Codes } = await fetch(`http://127.0.0.1:8025/api/v1/message/${mail.ID}/codes`).then((r) => r.json());
```

## Django

```python
EMAIL_HOST = "127.0.0.1"
EMAIL_PORT = 1025
```

## Rails

```ruby
config.action_mailer.delivery_method = :smtp
config.action_mailer.smtp_settings = { address: "127.0.0.1", port: 1025 }
```

## Docker Compose

```yaml
services:
  app:
    environment:
      SMTP_HOST: mail
      SMTP_PORT: 1025
  mail:
    image: ghcr.io/cloogmbh/feathermail:0.2
    ports:
      - "127.0.0.1:8025:8025"
```

## GitHub Actions

Run feathermail as a service container next to your end-to-end tests:

```yaml
jobs:
  e2e:
    runs-on: ubuntu-latest
    services:
      mail:
        image: ghcr.io/cloogmbh/feathermail:0.2
        ports:
          - 1025:1025
          - 8025:8025
    steps:
      - uses: actions/checkout@v7
      - run: curl -fsSL https://raw.githubusercontent.com/cloogmbh/feathermail/main/install.sh | sh
      - run: npm test
```

The install step is only needed when your tests call the `feathermail` CLI. Tests that use the HTTP API talk to `http://127.0.0.1:8025` directly.

## AI coding agents

Agents can use the [MCP server](mcp.md) built into feathermail, the [agent skill](../skills/feathermail/SKILL.md), or the CLI. `feathermail --help-agents` prints a short guide.
