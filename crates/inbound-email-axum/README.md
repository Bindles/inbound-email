# inbound-email-axum

The webhook router for [`inbound-email`](https://crates.io/crates/inbound-email).

```rust
use inbound_email::{MemoryStorage, Router};
use inbound_email::providers::Postmark;
use inbound_email_axum::Inbound;

let inbound = Inbound::new(Router::new(), MemoryStorage::default())
    .provider(Postmark::basic("inbound", "secret"));
let app = inbound.router();   // POST /inbound/{provider}, GET /inbound/health
let _ = app;
```

## Routes

| Method | Path | Answer |
|---|---|---|
| POST | `/inbound/{provider}` | `202` with id and mailbox, `200` duplicate, `401`, `400`, `404`, `413` |
| GET | `/inbound/health` | `{"ok":true}` |

The success body is `{"id":"<64 hex>","duplicate":false,"mailbox":"support"}`.
`mailbox` is `null` when no route matches; the mail is stored either way.

## Order of checks

1. Body cap (`413`), before the body is buffered.
2. Provider lookup (`404`).
3. Verify (`401` on signature, stale timestamp or replay).
4. Parse on `tokio::task::spawn_blocking` (`400`).
5. Save (`200` on duplicate).
6. Dispatch (`202`).

A provider that is not compiled in answers `404`, so a disabled provider
cannot look like a broken signature.

## Limits

`Inbound.limits` is public; set `max_bytes`, `max_attachments` or `max_age`
before you call `router()`. The default is 25 MiB, 20 attachments, 300 s.

## Logging

The router logs neither raw bodies nor tokens.

MSRV 1.89, edition 2021, MIT.
