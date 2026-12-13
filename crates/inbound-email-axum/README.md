# inbound-email-axum

The webhook router for [`inbound-email`](https://github.com/Bindles/inbound-email),
on axum 0.8.

Two routes: a health check and one webhook path per provider. The handler
checks the body cap, finds the provider, verifies the signature, parses on a
blocking thread, stores the raw mail, dedupes, and dispatches to a mailbox.

Part of [#rustports](https://github.com/Bindles/bindles#rust-ports).

- [Install](#install)
- [Mount](#mount)
- [Routes](#routes)
- [Status codes](#status-codes)
- [Limits](#limits)
- [Example](#example)
- [Security](#security)
- [Tests](#tests)
- [Limits of the crate](#limits-of-the-crate)

## Install

```toml
[dependencies]
inbound-email = { git = "https://github.com/Bindles/inbound-email", features = ["postmark"] }
inbound-email-axum = { git = "https://github.com/Bindles/inbound-email" }
axum = "0.8"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

> **When the crate is published.** On crates.io the same dependency takes a version:
> `inbound-email-axum = "0.1.0"` instead of `git = "..."`. The exact
> lines to change are in the
> [release checklist](https://github.com/Bindles/bindles/blob/main/RELEASE.md).

Not on crates.io yet. Use the git dependencies above.

The provider features live on `inbound-email`. This crate does not enable them.
A missing feature means the provider is not registered and the route is `404`.

## Mount

```rust
use inbound_email::providers::Postmark;
use inbound_email::{MemoryStorage, Router};
use inbound_email_axum::Inbound;

let mut router = Router::new();
router.route("support@example.com", Support);

let app = Inbound::new(router, MemoryStorage::default())
    .provider(Postmark::basic("inbound", "secret"))
    .router();
```

`Inbound` holds the router, the storage, the limits and the providers. `router`
consumes it and returns an `axum::Router` with state. Mount it at the root:

```rust
let app = axum::Router::new()
    .merge(inbound.router())
    .route("/healthz", axum::routing::get(|| async { "ok" }));
```

or nest it under a prefix:

```rust
let app = axum::Router::new().nest("/mail", inbound.router());
```

With the nest, the webhook URL is `/mail/inbound/postmark`.

## Routes

| Method | Path | What it does |
|---|---|---|
| GET | `/inbound/health` | `200 {"ok":true}`. No auth. |
| POST | `/inbound/{provider}` | One provider webhook. |

The `{provider}` segment is `postmark` or `mailgun`, the value `Provider::name`
returns. A later provider with the same name replaces the earlier one.

Point the provider dashboard at the full URL:

- Postmark: `https://your-host/inbound/postmark`
- Mailgun: `https://your-host/inbound/mailgun`

## Status codes

| Status | Body | When |
|---|---|---|
| 202 | `{"id":"...","duplicate":false,"mailbox":"support"}` | Stored and dispatched. |
| 200 | `{"duplicate":true}` | Same bytes already stored. |
| 400 | `bad request` | Invalid MIME, no recipient, parse error. |
| 401 | `unauthorized` | Bad signature, stale timestamp, replay. |
| 404 | `unknown provider` | Not registered or not compiled in. |
| 413 | `too large` | Over the body cap or the attachment cap. |
| 500 | `server error` | Storage or mailbox failure. |

`mailbox` is `null` when no route matched. A stored mail with no route is still
`202`; the raw mail is safe and a later route change can replay it.

The handler never returns the message body, a header or a token. Errors are
short fixed strings, so a probe cannot use them to learn about the message.

## Limits

```rust
let mut inbound = Inbound::new(router, storage)
    .provider(Postmark::basic("inbound", "secret"));

inbound.limits.max_bytes = 10 * 1024 * 1024;
inbound.limits.max_attachments = 5;

let app = inbound.router();
```

`max_bytes` becomes the axum `DefaultBodyLimit` when `router` runs, and the
handler checks it again. Change `limits` before `router()`. `max_age` applies
to Mailgun.

## Example

```rust
use std::sync::Arc;

use inbound_email::providers::Mailgun;
use inbound_email::{Email, Mailbox, Router};
use inbound_email_axum::Inbound;

struct Inbox;

impl Mailbox for Inbox {
    fn name(&self) -> &'static str {
        "inbox"
    }

    fn receive(
        &self,
        email: Arc<Email>,
    ) -> futures::future::BoxFuture<'static, Result<(), inbound_email::Error>> {
        println!("{}", email.subject);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut router = Router::new();
    router.route("*@inbox.example.com", Inbox);

    let storage = inbound_email::DiskStorage::new("/var/lib/mail")?;
    let app = Inbound::new(router, storage)
        .provider(Mailgun::new(std::env::var("MAILGUN_SIGNING_KEY")?))
        .router();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    axum::serve(listener, app).await?;
    Ok(())
}
```

A local test with Postmark Basic auth:

```sh
curl -i -u inbound:secret \
  -H 'Content-Type: application/json' \
  --data '{"From":"ada@example.com","To":"support@example.com","Subject":"Hi","TextBody":"Hello","MessageID":"m1"}' \
  http://127.0.0.1:3000/inbound/postmark
```

The exact Postmark JSON fields depend on the webhook type. `RawEmail` is the
safest body: the provider puts the original MIME there.

## Security

- Verify before parse. The signature check is the first work after the cap.
- The body cap is enforced twice: axum before buffering and the handler for
  clarity.
- Parsing runs on `spawn_blocking`, so a slow message cannot stall the reactor.
- Raw bodies and tokens are never logged.
- No outbound requests. No remote image fetch.
- The health route reveals only that the process is up.
- Put the router behind TLS. A webhook with a secret over plain HTTP leaks the
  secret on the first request.

## Tests

```sh
cargo test -p inbound-email-axum --all-features
```

The tests call the router with `tower::ServiceExt::oneshot`. They check:

- health returns `200 {"ok":true}`.
- unknown provider returns `404`.
- missing and wrong credentials return `401`.
- invalid MIME returns `400`.
- a body over the cap returns `413`.
- a first delivery returns `202` with the mailbox name.
- a repeat returns `200 {"duplicate":true}`.
- a provider that is not compiled in returns `404`.

## Limits of the crate

- One route shape: `POST /inbound/{provider}`.
- No request logging, metrics or tracing spans.
- No queue between the webhook and the mailbox; the mailbox runs inline.
- No auth for the health route.
- No built-in TLS.

## License

MIT.
