# inbound-email

[![CI](https://github.com/Bindles/inbound-email/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Bindles/inbound-email/actions/workflows/ci.yml)

Inbound email for Rust, shaped like Rails' [Action Mailbox](https://guides.rubyonrails.org/action_mailbox_basics.html).

[Website](https://bindles-rust-ports-qr8ppo.freebuff.site/inbound-email) ·
[Source](https://github.com/Bindles/inbound-email) ·
[Blog: from webhook to inbox](https://bindles-rust-ports-qr8ppo.freebuff.site/blog/webhook-to-inbox)

Part of [#rustports](https://github.com/Bindles/bindles#rust-ports-rustports).

A provider webhook arrives, the crate verifies it, parses the MIME message,
keeps the raw bytes, routes the mail by recipient to a handler, and rejects
duplicates.

## Crates

| Crate | What it adds |
|---|---|
| [`inbound-email`](crates/inbound-email) | Parser, router, storage, Postmark and Mailgun |
| [`inbound-email-axum`](crates/inbound-email-axum) | `POST /inbound/{provider}` |

## Quick start

Providers are behind features; the default set is empty. Enable the one you
use (`postmark` or `mailgun`) in `Cargo.toml`. The axum crate does not enable
them for you.

```rust
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use inbound_email::{Email, Error, Mailbox, MemoryStorage, Router};
use inbound_email::providers::Postmark;
use inbound_email_axum::Inbound;

struct Support;

impl Mailbox for Support {
    fn name(&self) -> &'static str { "support" }

    fn receive(
        &self,
        email: Arc<Email>,
    ) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'static>> {
        println!("{}", email.subject);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::main]
async fn main() {
let mut router = Router::new();
router.route("support@example.com", Support);

let app = Inbound::new(router, MemoryStorage::default())
    .provider(Postmark::basic("inbound", "secret"))
    .router();   // POST /inbound/{provider}, GET /inbound/health
let _ = app;
}
```

## How a request flows

1. Body cap (`413`).
2. Provider lookup (`404` when the provider is not registered or not compiled in).
3. Signature or credential check (`401`).
4. MIME parse on a blocking thread (`400`).
5. `Storage::save`; the same bytes are `200 {"duplicate":true}`.
6. Dispatch to the matching mailbox (`202`).

```json
{"id":"<64 hex>","duplicate":false,"mailbox":"support"}
```

## Routes

| Pattern | Score | Matches |
|---|---|---|
| `support@example.com` | 3 | that address |
| `support+*@example.com` | 2 | a plus tag of one local part |
| `*@replies.example.com` | 1 | any local part on one domain |
| `*` | 0 | everything |

Highest score wins; ties go to the earlier route. The domain match ignores
case; the local part does not, which is Rails' behaviour.

## Storage

- `MemoryStorage`: tests and demos.
- `DiskStorage::new(root)`: `<id>.eml` plus `<id>.json` under
  `root/<first two hex>/`. The `.eml` is created with `create_new`, so two
  deliveries of the same bytes cannot both win.

`Storage` is a two-method async trait. Swap in S3 or a database later.

## Providers

| Provider | Verification | Body |
|---|---|---|
| Postmark | Basic auth (`Postmark::basic`), or HMAC of the body (`Postmark::new`) | JSON, `RawEmail` or fields |
| Mailgun | HMAC-SHA256 of `timestamp + token`, fresh within `max_age`, one use | multipart, `body-mime` |

Postmark's current webhook docs describe HTTP Basic auth rather than a signed
header, so `Postmark::basic` is the mode to use with a real Postmark webhook.
`Postmark::new` keeps the HMAC mode the spec names.

Not compiled in means `404`, never a silent accept.

## In iron

No crate. Mount the axum router:

```rust,ignore
let mut app = iron::Application::new("inbox");
app.mount(inbound_email_axum::router(inbound));
```

## Security

- Verify before parse. A bad signature never reaches the MIME parser.
- Cap the body, the attachment count and the timestamp before allocating.
- Store raw bytes; never render HTML from them.
- No outbound network calls.
- Constant-time signature compare with `subtle`.

## Status

0.1.0. Core parser, router, memory and disk storage, Postmark, Mailgun, the
axum router and a runnable demo. 54 tests with `--all-features`, format and
clippy clean. MSRV 1.89, edition 2021, MIT.

Not in 0.1.0 yet: SendGrid, the laravel-rust service provider, an S3 store, and
an SMTP listener.

## License

MIT.
