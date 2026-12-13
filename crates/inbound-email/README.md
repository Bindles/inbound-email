# inbound-email

Inbound email for Rust, shaped like Rails' Action Mailbox.

Parse a raw MIME message, keep it, route it by recipient, reject duplicates.
Providers verify their own webhook before the parser sees a byte. This crate
has no web framework; `inbound-email-axum` adds the routes.

Part of [#rustports](https://github.com/Bindles/bindles#rust-ports).

- [Install](#install)
- [Parse](#parse)
- [Email](#email)
- [Router](#router)
- [Mailbox](#mailbox)
- [Storage](#storage)
- [Providers](#providers)
- [Limits](#limits)
- [Errors](#errors)
- [Tests](#tests)
- [Limits of the crate](#limits-of-the-crate)

## Install

```toml
[dependencies]
inbound-email = { git = "https://github.com/Bindles/inbound-email", features = ["postmark"] }
futures = "0.3"
```

> **When the crate is published.** On crates.io the same dependency takes a
> version: `inbound-email = "0.1.0"` instead of `git = "..."`. The exact lines
> to change are in the
> [release checklist](https://github.com/Bindles/bindles/blob/main/RELEASE.md).

Features:

| Feature | Adds |
|---|---|
| `postmark` | `providers::Postmark` |
| `mailgun` | `providers::Mailgun` |
| *(none)* | Parser, router, storage. Providers absent. |

Both provider features can be on at once. A provider that is not compiled in
cannot be registered, so its route is `404`.

## Parse

```rust
let raw = std::fs::read("message.eml")?;
let email = inbound_email::parse(&raw)?;

println!("{} from {}", email.subject, email.from.email);
```

`parse` uses the default `Limits`. It rejects a body over 25 MiB, a message with
no recipient, and invalid MIME. It does not verify a signature; that is the
provider's job.

Parsing is CPU-bound. In a web handler, run it on a blocking thread. The axum
crate does that with `spawn_blocking`.

## Email

| Field | Type | Notes |
|---|---|---|
| `id` | `EmailId` (`String`) | `sha256(raw)`, 64 lower-case hex. |
| `message_id` | `Option<String>` | `Message-ID` header. |
| `from` | `Address` | `{ name: Option<String>, email: String }`. |
| `to` | `Vec<Address>` | `To` header. |
| `cc` | `Vec<Address>` | `Cc` header. |
| `subject` | `String` | Decoded. |
| `text` | `Option<String>` | Plain body. |
| `html` | `Option<String>` | HTML body. Untrusted. |
| `headers` | `Vec<(String, String)>` | Lower-case names, order and repeats kept. |
| `raw` | `Bytes` | Exact delivered bytes. |
| `attachments` | `Vec<Attachment>` | `{ filename, content_type, bytes }`. |
| `received_at` | `OffsetDateTime` | Acceptance time. |

The id is content-addressed. Two deliveries of the same bytes have the same id,
even if a provider changes the envelope or a header order. `Message-ID` is not
the key; a sender can reuse or omit it.

## Router

```rust
let mut router = inbound_email::Router::new();
router.route("support@example.com", Support);
router.route("billing+*@example.com", Billing);
router.route("*@replies.example.com", Replies);
router.route("*", CatchAll);
```

| Pattern | Score | Matches |
|---|---|---|
| `local@domain` | 3 | exact address |
| `local+*@domain` | 2 | plus tag on one local part |
| `*@domain` | 1 | any local part on one domain |
| `*` | 0 | anything |

- Highest score wins; ties go to the first route.
- `To` is checked before `Cc`.
- Domain case is ignored; local-part case is kept.
- An invalid pattern panics. A bad route should stop the process at startup.

`Router::matches` returns `Option<Match>` without calling the mailbox. Useful
for a dry run or a test.

`Router::dispatch` calls the mailbox once and returns `Option<Delivery>` with
the mailbox name and matched recipient. `None` means no route matched; the mail
is already stored by the caller, so that is not an error.

## Mailbox

```rust
use std::sync::Arc;
use inbound_email::{Email, Mailbox};

struct Support;

impl Mailbox for Support {
    fn name(&self) -> &'static str {
        "support"
    }

    fn receive(
        &self,
        email: Arc<Email>,
    ) -> futures::future::BoxFuture<'static, Result<(), inbound_email::Error>> {
        Box::pin(async move {
            println!("{}", email.subject);
            Ok(())
        })
    }
}
```

`receive` gets `Arc<Email>`, so a handler can clone it into a task. An error is
reported to the HTTP caller; the raw mail is already stored. Make the handler
idempotent on `email.id`.

## Storage

```rust
use inbound_email::{DiskStorage, MemoryStorage};

let memory = MemoryStorage::default();
let disk = DiskStorage::new("/var/lib/mail")?;
```

| Store | Use | Duplicate check |
|---|---|---|
| `MemoryStorage` | Tests, demos | A map keyed by id. |
| `DiskStorage` | One host, simple ops | `create_new` on `<id>.eml`. |

`DiskStorage` writes `root/<first two hex>/<id>.eml` and `<id>.json`. It
repairs a missing `.json` on a duplicate save. An id that is not 64 hex chars
is refused, so a crafted id cannot escape the root.

`Storage` has two methods:

```rust
async fn save(&self, email: &Email) -> Result<Save, Error>;
async fn get(&self, id: &EmailId) -> Result<Option<Email>, Error>;
```

`Save` is `Created` or `Duplicate`. A duplicate is a normal answer, not an
error. For S3, use a conditional put on `raw/{id}` as the duplicate check.

## Providers

| Provider | Constructor | Verify | Parse |
|---|---|---|---|
| Postmark | `Postmark::basic(user, pass)` | HTTP Basic, constant time | JSON `RawEmail` or fields |
| Postmark | `Postmark::new(token)` | HMAC of the body | JSON `RawEmail` |
| Mailgun | `Mailgun::new(signing_key)` | HMAC of `timestamp + token`, fresh, one use | multipart `body-mime` |

`Provider` is a public trait:

```rust
fn name(&self) -> &'static str;
fn verify(&self, headers: &HeaderMap, body: &[u8], limits: &Limits) -> Result<(), Error>;
fn parse(&self, headers: &HeaderMap, body: &[u8]) -> Result<Email, Error>;
```

`verify` runs first. A failure is `Error::Signature`, `Error::Stale` or
`Error::Replay`, all `401` at the edge. `parse` never sees an unverified body.

The replay cache is per process and in memory. With several instances, use a
shared cache for Mailgun.

## Limits

```rust
let limits = inbound_email::Limits {
    max_bytes: 10 * 1024 * 1024,
    max_attachments: 5,
    max_age: std::time::Duration::from_secs(60),
};
```

| Field | Default | Applies to |
|---|---|---|
| `max_bytes` | 25 MiB | Parse and the axum body limit |
| `max_attachments` | 20 | After parse, before storage |
| `max_age` | 300 s | Mailgun timestamp |

`parse` uses the default values. The axum crate applies the `Limits` on
`Inbound`.

## Errors

| Variant | Meaning | HTTP |
|---|---|---|
| `TooLarge` | Body over the cap | 413 |
| `TooManyAttachments` | Over the attachment cap | 413 |
| `NoRecipient` | No `To` or `Delivered-To` | 400 |
| `Parse` | Invalid MIME | 400 |
| `Signature` | Bad signature or Basic credentials | 401 |
| `Stale` | Mailgun timestamp too old | 401 |
| `Replay` | Mailgun token reused | 401 |
| `Storage` | Disk failure | 500 |
| `Io` | Other I/O | 500 |
| `Json` | Corrupt metadata | 500 |

## Tests

```sh
cargo test -p inbound-email --all-features
```

The tests use hand-written `.eml` fixtures. They cover:

- text only, HTML only, both, and a missing body.
- encoded subjects and display names.
- repeated headers and unusual header case.
- attachments with and without a filename.
- malformed MIME.
- every route pattern and specificity tie.
- Postmark Basic and HMAC: good, wrong, missing.
- Mailgun: good, stale, replay, wrong key.
- memory and disk storage: create, duplicate, repair, bad id.
- the default limits.

No network and no provider account.

## Limits of the crate

- Inbound only. No sending, forwarding or replies.
- No DKIM, SPF or spam check.
- No attachment size cap, only a count cap.
- No retention. Disk mail stays until you delete it.
- The Mailgun replay cache is not shared between processes.
- HTML is stored as received; sanitize before you render it.

## License

MIT.
