# inbound-email

[![CI](https://github.com/Bindles/inbound-email/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Bindles/inbound-email/actions/workflows/ci.yml)

Inbound email for Rust, shaped like Rails' [Action Mailbox](https://guides.rubyonrails.org/action_mailbox_basics.html).

A provider webhook arrives. The crate verifies it, parses the MIME message,
keeps the raw bytes, routes the mail by recipient to a handler, and rejects
duplicates. Postmark and Mailgun are built in. The axum router is one layer on
top.

Part of [#rustports](https://github.com/Bindles/bindles#rust-ports).

**Status:** 0.1.0. 54 tests with `--all-features`. Format and clippy clean.
MSRV 1.89, edition 2021, MIT.

**Not on crates.io yet.** Until the first publish, depend on the git
repositories. The snippets below use git dependencies.

- [Why](#why)
- [Features](#features)
- [Install](#install)
- [Quick start](#quick-start)
- [Crates](#crates)
- [How a request flows](#how-a-request-flows)
- [Action Mailbox mapping](#action-mailbox-mapping)
- [Routing](#routing)
- [Providers](#providers)
- [Storage](#storage)
- [The parsed message](#the-parsed-message)
- [Limits](#limits)
- [Testing](#testing)
- [Demo](#demo)
- [Production notes](#production-notes)
- [Limits and roadmap](#limits-and-roadmap)
- [License](#license)

## Why

Rails apps get inbound mail with `routes { mailbox :support }`, a parsed
`Mail::InboundMessage`, raw mail on disk and a duplicate check, all from Action
Mailbox. In Rust you assemble that yourself from a web framework, a MIME parser,
an HMAC check and a storage layer, and the security order is easy to get wrong.

This crate gives you the same pipeline as one small library:

- **Verify before parse.** A bad signature never reaches the parser.
- **Cap before allocate.** Body size, attachment count and timestamp age are
  checked first.
- **Keep the raw mail.** The `.eml` bytes are the durable record; parsing can
  change later.
- **Dedupe by content.** `sha256(raw)` is the id. The same mail delivered twice
  is a no-op.
- **Route by recipient.** Exact address, plus tag, domain or catch-all. Screaming
  specificity order, like Action Mailbox.

No outbound network. No vendor SDK. One HTTP route.

## Features

- Postmark and Mailgun webhooks, behind features.
- MIME parse with `mail-parser`: headers, text, HTML, attachments, raw bytes.
- `Email` with id, message id, from, to, cc, subject, bodies, headers,
  attachments and receive time.
- `Router` with four pattern kinds and a documented specificity order.
- `Mailbox` trait, one method, async.
- `MemoryStorage` and `DiskStorage`; `Storage` is a two-method trait.
- `Limits`: body cap, attachment cap, timestamp age.
- axum 0.8 router with health check and exact status codes.
- Errors that map to HTTP: `401`, `400`, `404`, `413`, `500`.

Not in 0.1.0: SendGrid, an S3 store, an SMTP listener, DKIM checks, spam
scoring, forwarding. See [Limits and roadmap](#limits-and-roadmap).

## Install

```toml
[dependencies]
inbound-email = { git = "https://github.com/Bindles/inbound-email", features = ["postmark"] }  # or "mailgun", or both
inbound-email-axum = { git = "https://github.com/Bindles/inbound-email" }
axum = "0.8"
futures = "0.3"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

> **When the crate is published.** On crates.io the same dependency takes a version:
> `inbound-email = "0.1.0"` instead of `git = "..."`. The exact
> lines to change are in the
> [release checklist](https://github.com/Bindles/bindles/blob/main/RELEASE.md).

Providers are feature-gated. The default feature set is empty, and the axum
crate does not turn providers on for you. If you forget the feature, the
provider route answers `404`; it never accepts unverified mail.

## Quick start

```rust
use std::sync::Arc;

use inbound_email::providers::Postmark;
use inbound_email::{Email, Mailbox, MemoryStorage, Router};
use inbound_email_axum::Inbound;

struct Support;

impl Mailbox for Support {
    fn name(&self) -> &'static str {
        "support"
    }

    fn receive(
        &self,
        email: Arc<Email>,
    ) -> futures::future::BoxFuture<'static, Result<(), inbound_email::Error>> {
        println!("subject: {}", email.subject);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::main]
async fn main() {
    let mut router = Router::new();
    router.route("support@example.com", Support);
    router.route("*@replies.example.com", Support);

    let app = Inbound::new(router, MemoryStorage::default())
        .provider(Postmark::basic("inbound", "secret"))
        .router();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
```

The webhook URL for Postmark is `https://your-host/inbound/postmark`. For
Mailgun it is `/inbound/mailgun`.

## Crates

| Crate | What it adds |
|---|---|
| [`inbound-email`](crates/inbound-email) | Parser, router, storage, Postmark, Mailgun. No web framework. |
| [`inbound-email-axum`](crates/inbound-email-axum) | `Inbound`, `POST /inbound/{provider}`, `GET /inbound/health`. |

The core crate has no axum dependency. You can call `Provider::verify`,
`Provider::parse` and `Router::dispatch` from another framework.

## How a request flows

| Step | Check | Failure |
|---|---|---|
| 1 | Body larger than `limits.max_bytes` | `413 too large` |
| 2 | Provider name not registered, or not compiled in | `404 unknown provider` |
| 3 | Signature, credentials, timestamp age or replay | `401` |
| 4 | MIME parse on a blocking thread | `400` |
| 5 | More attachments than `limits.max_attachments` | `413 too many attachments` |
| 6 | `Storage::save` | `500` |
| 7 | Same bytes already stored | `200 {"duplicate":true}` |
| 8 | Route and call the mailbox | `202` with the mailbox name |

Accepted response:

```json
{"id":"<64 hex>","duplicate":false,"mailbox":"support"}
```

`mailbox` is `null` when no route matched. The mail is still stored; that is a
`202`, not a `404`. A missing route is a routing bug, not a delivery failure.

The handler runs after the raw mail is saved. If the mailbox returns an error,
the caller gets `500` but the mail stays stored. That is deliberate: a retry
from the provider dedupes on save, then runs the mailbox again.

## Action Mailbox mapping

| Rails Action Mailbox | inbound-email | Notes |
|---|---|---|
| `routes { mailbox :support }` | `router.route("support@example.com", Support)` | One route per pattern. |
| `SupportMailbox#process` | `Mailbox::receive` | Async, gets `Arc<Email>`. |
| `Mail::InboundMessage` | `Email` | Plain struct, no Rails types. |
| `create_and_extract_message_id!` | `Storage::save` returns `Save` | Id is `sha256(raw)`. |
| `Postmark::Inbound` controller | `providers::Postmark` + axum route | One route for both providers. |
| `ActionMailbox.ingress = :postmark` | `.provider(Postmark::basic(..))` | A missing provider is `404`. |
| `config.action_mailbox.incinerate_after` | Your job over `DiskStorage` | Not built in. |

`Message-ID` is kept as `email.message_id`, but it is not the dedupe key. Two
providers can change the envelope; the raw bytes are the stable identity.

## Routing

| Pattern | Score | Matches |
|---|---|---|
| `support@example.com` | 3 | that exact address |
| `support+*@example.com` | 2 | a plus tag on one local part |
| `*@replies.example.com` | 1 | any local part on one domain |
| `*` | 0 | everything |

Rules:

- The highest score wins. Ties go to the route registered first.
- `To` recipients are checked before `Cc`.
- The domain ignores case. The local part does not, as in Rails.
- `support+*@example.com` matches `support+refunds@example.com`; `*` does not
  cross `@`.
- The matched recipient is reported in `Delivery.recipient`.
- An invalid pattern panics at startup. A bad route should fail the process,
  not silently drop mail.

Register the catch-all last. Register a customer-specific address before its
domain route; the score already prefers it, but the order makes the intent
clear.

## Providers

| Provider | Constructor | Verification | Body |
|---|---|---|---|
| Postmark | `Postmark::basic(user, pass)` | HTTP Basic, constant-time compare | JSON with `RawEmail`, or the fields |
| Postmark | `Postmark::new(token)` | HMAC-SHA256 of the body | JSON with `RawEmail` |
| Mailgun | `Mailgun::new(signing_key)` | HMAC-SHA256 of `timestamp + token`, fresh within `max_age`, one use | multipart `body-mime` |

Postmark's current webhook documentation describes HTTP Basic auth, not a
signed header. Use `Postmark::basic` with a real Postmark webhook.
`Postmark::new` keeps the HMAC mode.

Mailgun signs `timestamp + token`. The crate checks:

1. The signature, in constant time.
2. The timestamp is no older than `limits.max_age` (default 300 s).
3. The token was not used before. A small LRU keeps recent tokens, so a replay
   inside the window is rejected with `401`.

A provider that is not compiled in is not registered. The route answers `404`,
not `401`. You cannot forget a feature and accept mail by accident.

`Provider` is a public trait. A new provider implements `name`, `verify` and
`parse`; the axum layer needs no change.

## Storage

### MemoryStorage

For tests and demos. One `HashMap` behind a lock. No expiry.

### DiskStorage

```rust
let storage = inbound_email::DiskStorage::new("/var/lib/mail/inbound")?;
```

Layout:

```text
/var/lib/mail/inbound/
  9f/
    9f2c1a4b6d8e0f3a5c7b9d1e...c3.eml
    9f2c1a4b6d8e0f3a5c7b9d1e...c3.json
```

- The directory is the first two hex chars of the id, so one directory does not
  hold every mail.
- `.eml` is the exact raw bytes. `.json` is the parsed metadata and
  attachments.
- `create_new` on the `.eml` is the duplicate check. The file system decides,
  so two processes that deliver the same bytes cannot both win.
- A crash between the two writes can leave the `.eml` without its sidecar. The
  next duplicate save repairs the sidecar before it answers.
- An id that is not 64 hex chars is rejected, so a crafted id cannot escape the
  root.
- `Storage::get` reads a message by id and rebuilds `Email`.

`Storage` is a two-method async trait: `save` and `get`. For S3, put the raw
bytes under `raw/{id}` and the metadata under `meta/{id}.json`, and use a
conditional put for the duplicate check.

## The parsed message

`Email` fields:

| Field | Type | Notes |
|---|---|---|
| `id` | `String` | `sha256(raw)`, 64 lower-case hex. |
| `message_id` | `Option<String>` | The `Message-ID` header, when set. |
| `from` | `Address` | Envelope sender. |
| `to`, `cc` | `Vec<Address>` | `Address { name, email }`. |
| `subject` | `String` | Decoded. |
| `text` | `Option<String>` | `text/plain`, when present. |
| `html` | `Option<String>` | `text/html`, when present. |
| `headers` | `Vec<(String, String)>` | Lower-case names, order kept, repeats kept. |
| `raw` | `Bytes` | The exact delivered bytes. |
| `attachments` | `Vec<Attachment>` | `filename`, `content_type`, `bytes`. |
| `received_at` | `OffsetDateTime` | When this crate accepted it. |

Headers stay a list, not a map, because a message can repeat a header. Use
`iter().find(..)` for the first `X-Spam-Score`, or a filter for all of them.

`text` and `html` are decoded strings. Never render `html` without a sanitizer;
it is untrusted input. The crate itself never renders it and never fetches a
remote image.

## Limits

| Limit | Default | Where |
|---|---|---|
| `max_bytes` | 25 MiB | axum body limit and a second check in the handler |
| `max_attachments` | 20 | after parse, before storage |
| `max_age` | 300 s | Mailgun timestamp |

Change them before `.router()`:

```rust
let mut inbound = Inbound::new(router, storage).provider(Postmark::basic("inbound", "secret"));
inbound.limits.max_bytes = 10 * 1024 * 1024;
inbound.limits.max_attachments = 5;
let app = inbound.router();
```

The axum body limit is set from `max_bytes` when the router is built. Mutate
`limits` before that call.

## Testing

```sh
cargo test --workspace --all-features
cargo clippy --workspace --all-features --all-targets -- -D warnings
cargo fmt --check
```

54 tests cover:

- MIME parsing: text, HTML, both, attachments, encoded subjects, repeated
  headers, malformed input.
- Address parsing and display names.
- All four route patterns, specificity, `To` before `Cc`, case rules.
- Postmark Basic and HMAC modes, wrong secret, missing header.
- Mailgun signature, stale timestamp, replay, wrong key.
- Memory and disk storage, duplicate saves, sidecar repair, path traversal.
- The axum router: `200`, `202`, `400`, `401`, `404`, `413`, health.

No network. No provider account.

## Example

The workspace example `axum-inbox` is a small server with one mailbox:

```sh
POSTMARK_USER=inbound POSTMARK_PASS=change-me cargo run -p axum-inbox
```

It binds `127.0.0.1:3000` and serves `/inbound/health` and
`/inbound/postmark`. The example already enables the `postmark` feature. Point
a Postmark webhook at it, or send a test body with `curl`. It uses
`MemoryStorage`, so a restart clears the inbox. The example README has the
exact curl call.

## Production notes

- **At-least-once.** Storage is idempotent, so a provider retry is safe. Your
  mailbox may run twice if the first call failed after a partial side effect.
  Make mailbox effects idempotent on `email.id`.
- **Multi-process replay.** The Mailgun replay cache is in memory, per process.
  With several instances, a replay can hit another instance. Use a shared
  cache (Redis `SET NX EX`) if that matters.
- **Spam and viruses.** This crate does not scan. Run a scanner on the stored
  `.eml`, or let the provider do it.
- **HTML.** Store it; do not serve it. If you show a message in a browser,
  sanitize and use a sandboxed iframe with a CSP.
- **Disk growth.** Nothing deletes old mail. Add a retention job over the
  directory or a lifecycle rule on the bucket.
- **Secrets.** The provider token is in memory and never logged. The raw body
  is never logged either.
- **TLS.** Terminate at a proxy. Postmark and Mailgun require HTTPS in
  production.
- **Time.** Mailgun freshness uses the host clock. Keep it on NTP.
- **Backpressure.** Parsing runs on `spawn_blocking`, so a burst uses the
  blocking pool. The body cap bounds one request; add a concurrency limit at
  the proxy.

## Limits and roadmap

| Not in 0.1.0 | Workaround |
|---|---|
| SendGrid, SES, Fastmail | Implement `Provider`; the axum layer needs no change. |
| S3 or database storage | Implement `Storage`. |
| SMTP listener | Use a provider webhook, or write a listener that calls `parse`. |
| DKIM or SPF checks | Trust the provider, or check the raw headers yourself. |
| Spam scoring | Provider filter, or a scanner on the `.eml`. |
| Forwarding and replies | Send with your own mail crate; this crate is inbound only. |
| Attachment limits per size | `max_attachments` caps the count; check sizes in your mailbox. |
| HTML sanitizing | Sanitize before rendering; the crate keeps the original. |

The plan for 0.2: an S3 store, SendGrid, and a retention helper.

## License

MIT.
