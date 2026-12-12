# axum-inbox

A small axum server that accepts inbound mail from Postmark.

It has one mailbox, `support`, and one route, `support@example.com`. Mail is
kept in `MemoryStorage`, so a restart clears the inbox. This is a wiring
example, not a production app.

Part of [#rustports](https://github.com/Bindles/bindles#rust-ports).

## Run it

```sh
POSTMARK_USER=inbound POSTMARK_PASS=change-me cargo run -p axum-inbox
```

The binary binds `127.0.0.1:3000` and prints:

```text
inbound inbox on http://127.0.0.1:3000/inbound/postmark
```

| Variable | Default | Meaning |
|---|---|---|
| `POSTMARK_USER` | `inbound` | Basic auth user from Postmark. |
| `POSTMARK_PASS` | `change-me` | Basic auth password from Postmark. |

The example enables the `postmark` feature itself, so `--features` is not
needed.

## Routes

| Method | Path | Answer |
|---|---|---|
| GET | `/inbound/health` | `200 {"ok":true}` |
| POST | `/inbound/postmark` | `202`, `200` duplicate, `400`, `401` or `413` |

## Send a test message

Postmark posts JSON. A Basic-auth call that reaches the mailbox:

```sh
curl -i -u inbound:change-me \
  -H 'Content-Type: application/json' \
  --data '{
    "From": "ada@example.com",
    "To": "support@example.com",
    "Subject": "Hello from the example",
    "TextBody": "This is the plain body.",
    "MessageID": "example-1"
  }' \
  http://127.0.0.1:3000/inbound/postmark
```

The answer is `202` with the mail id and the mailbox name. The server prints:

```text
support: Some("Hello from the example") from ada@example.com (0 attachments)
```

Send the same body again: the answer is `200 {"duplicate":true}` and the
mailbox does not run.

With a real Postmark webhook, set the URL to
`https://your-host/inbound/postmark` and put the same user and password in the
Postmark dashboard.

## What it shows

- `Router::route` with one exact address.
- `Inbound::new(router, MemoryStorage::default())`.
- `Postmark::basic(user, pass)`.
- A `Mailbox` that prints the subject, sender and attachment count.

## Limits

- `MemoryStorage`: no persistence, no `get` by id.
- One mailbox, one address.
- Basic auth only; no HMAC mode.
- No TLS. Postmark needs HTTPS in production, so put this behind a proxy.
- No attachment cap change; the default `Limits` apply.

For a store that survives a restart, use `DiskStorage::new(path)`. For the full
guide, see [the inbound-email guide](https://bindles-rust-ports-qr8ppo.freebuff.site/docs/inbound-email).

## Files

| File | What it shows |
|---|---|
| `src/main.rs` | The server, the mailbox and the provider. |
| `Cargo.toml` | The `postmark` feature and the two crates. |
