# inbound-email

Inbound email for Rust: verify a provider webhook, parse MIME, route by
recipient, keep the raw mail. This is the core crate; it has no HTTP server.

```rust
use inbound_email::parse;

#[tokio::main]
async fn main() -> Result<(), inbound_email::Error> {
let raw = b"From: a@example.com\r\nTo: support@example.com\r\nSubject: Hi\r\n\r\nHello\r\n";
let email = parse(raw)?;

assert_eq!(email.to[0].email, "support@example.com");
assert_eq!(email.text.as_deref(), Some("Hello\r\n"));
Ok(())
}
```

## `Email`

`id` is `sha256(raw)` in lower-case hex, so two deliveries of the same bytes
have the same id even without a `Message-ID`. Header names are lower-case;
repeated headers stay repeated and in order. `text` and `html` are decoded
UTF-8; a part in another charset is converted when possible, otherwise it stays
in `raw` only. Attachments are parts with a filename or
`Content-Disposition: attachment`.

## Routing

```rust,ignore
let mut router = Router::new();
router.route("support@example.com", SupportMailbox);
router.route("*@replies.example.com", RepliesMailbox);
```

| Pattern | Score |
|---|---|
| `support@example.com` | 3 |
| `support+*@example.com` | 2 |
| `*@replies.example.com` | 1 |
| `*` | 0 |

A `Mailbox` has a name and one `receive(Arc<Email>)` future. No match is
`Ok(None)`, not an error.

## Storage

`Storage::save` returns `Save::Created` or `Save::Duplicate`; a duplicate is a
normal answer. `DiskStorage` writes `<id>.eml` and `<id>.json` under
`<root>/<first two hex>/`, with `create_new` making the duplicate check atomic.
`MemoryStorage` is for tests.

## Limits

`Limits` defaults to 25 MiB, 20 attachments and a 300 s timestamp window. The
axum adapter applies `max_bytes` before it reads the body.

## Errors

`TooLarge`, `TooManyAttachments`, `NoRecipient`, `Parse`, `Signature`, `Stale`,
`Replay`, `Storage`, `Io`, `Json`. The axum adapter maps signature, stale and
replay to `401`, too large to `413`, parse to `400`, and storage or I/O to
`500`.

## Features

`postmark` and `mailgun`. Each provider module is off by default. Postmark's
real webhook uses Basic auth (`Postmark::basic`); `Postmark::new` keeps the
HMAC mode.

MSRV 1.89, edition 2021, MIT.
