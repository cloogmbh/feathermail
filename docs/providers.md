# Provider mocks

Apps that send through an email API instead of SMTP keep their SDK. Point the SDK's base URL at feathermail, and every API call becomes a caught message. Any API key or credentials work.

| Provider | Point the SDK at | Endpoints |
|---|---|---|
| Resend | `RESEND_BASE_URL=http://localhost:8025/resend` (Node, PHP), `RESEND_API_URL` (Python) | `POST /emails`, `POST /emails/batch`, `GET /emails/{id}` |
| Amazon SES v1 | endpoint `http://localhost:8025/ses` | `SendEmail`, `SendRawEmail` |
| Amazon SES v2 | endpoint `http://localhost:8025/ses` | `SendEmail` with `Simple`, `Raw` or `Template` content |

Messages are tagged `resend` or `ses`, and Resend tags and SES message tags become `name:value` tags. Templates are not rendered: the message shows the template name and its data. Resend attachments given by a remote `path` are skipped, because fetching them would mean outbound requests.

## Resend

```ini
RESEND_API_KEY=re_dev
RESEND_BASE_URL=http://127.0.0.1:8025/resend
```

The Resend SDKs for Node and PHP read `RESEND_BASE_URL`, the Python SDK reads `RESEND_API_URL`.

## Amazon SES

Give the AWS SDK an endpoint and any credentials:

```js
import { SESv2Client } from "@aws-sdk/client-sesv2";

const ses = new SESv2Client({
  region: "eu-central-1",
  endpoint: "http://127.0.0.1:8025/ses",
  credentials: { accessKeyId: "dev", secretAccessKey: "dev" },
});
```

SDKs that read the standard AWS variables need no code change: `AWS_ENDPOINT_URL_SESV2=http://127.0.0.1:8025` works because the SES v2 path is also served at the root.

## Send API

`POST /api/v1/send` stores a message built from JSON and returns `{"ID": "..."}`. It is handy for scripts and for apps whose development transport is an HTTP call.

```json
{
  "From": { "Email": "app@example.com", "Name": "Example App" },
  "To": [{ "Email": "ana@example.com", "Name": "Ana" }],
  "Cc": [],
  "Bcc": ["audit@example.com"],
  "ReplyTo": [{ "Email": "support@example.com" }],
  "Subject": "Your sign-in code",
  "Text": "Your code is 482913.",
  "HTML": "<p>Your code is <b>482913</b>.</p>",
  "Attachments": [
    { "Content": "aGVsbG8=", "Filename": "hello.txt", "ContentType": "text/plain" }
  ],
  "Tags": ["auth"],
  "Headers": { "X-Request-Id": "42" }
}
```

`From.Email` is required. `Content` is base64, and a data URL works too. Set `ContentID` on an attachment to reference it inline from the HTML. Headers that the message builds itself (`From`, `To`, `Subject`, `Date` and similar) cannot be overridden through `Headers`. Invalid input gets `400` with `{"Error": "..."}`.
