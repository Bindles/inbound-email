//! Mailgun signature, replay and `body-mime` tests.
//!
//! Each test builds its own multipart body and raw mail inline, so the file
//! does not depend on another card's fixtures.

use std::time::Duration;

use hmac::{Hmac, Mac};
use http::HeaderMap;
use inbound_email::providers::{Mailgun, Provider};
use inbound_email::{Error, Limits};
use sha2::Sha256;

const KEY: &str = "test-signing-key";
const BOUNDARY: &str = "x-mailgun-boundary";
const RAW: &str = "From: Sender <sender@example.com>\r\n\
To: support@example.com\r\n\
Subject: Hello there\r\n\
Message-ID: <abc@example.com>\r\n\
Date: Fri, 11 Dec 2026 12:00:00 +0000\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Hello from Mailgun.\r\n";

fn sign(timestamp: i64, token: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(KEY.as_bytes()).expect("HMAC accepts any key length");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(token.as_bytes());

    mac.finalize()
        .into_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn headers(timestamp: i64, token: &str, signature: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_TYPE,
        format!("multipart/form-data; boundary={BOUNDARY}")
            .parse()
            .expect("a valid content type"),
    );
    headers.insert(
        "x-mailgun-signature",
        signature.parse().expect("a valid header value"),
    );
    headers.insert(
        "x-mailgun-timestamp",
        timestamp.to_string().parse().expect("a valid header value"),
    );
    headers.insert(
        "x-mailgun-token",
        token.parse().expect("a valid header value"),
    );
    headers
}

fn multipart(raw: &str, with_body: bool) -> Vec<u8> {
    let mut body = String::new();

    body.push_str(&format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"timestamp\"\r\n\r\n1700000000\r\n"
    ));
    body.push_str(&format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"token\"\r\n\r\ntok-abc\r\n"
    ));

    if with_body {
        body.push_str(&format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"body-mime\"\r\n\
             Content-Type: message/rfc822\r\n\r\n"
        ));
        body.push_str(raw);
        body.push_str("\r\n");
    }

    body.push_str(&format!("--{BOUNDARY}--\r\n"));
    body.into_bytes()
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[test]
fn a_valid_signature_is_accepted() {
    let timestamp = now();
    let token = "tok-valid";
    let mailgun = Mailgun::new(KEY);

    mailgun
        .verify(
            &headers(timestamp, token, &sign(timestamp, token)),
            b"",
            &Limits::default(),
        )
        .unwrap();
}

#[test]
fn a_wrong_signature_is_refused() {
    let timestamp = now();
    let token = "tok-wrong";
    let mut signature = sign(timestamp, token);

    // Flip the last hex digit, so the length still matches.
    let last = signature.pop().unwrap();
    signature.push(if last == '0' { '1' } else { '0' });

    assert!(matches!(
        Mailgun::new(KEY).verify(
            &headers(timestamp, token, &signature),
            b"",
            &Limits::default()
        ),
        Err(Error::Signature)
    ));
}

#[test]
fn a_missing_signature_is_refused() {
    let mut headers = headers(now(), "tok-missing", "");
    headers.remove("x-mailgun-signature");

    assert!(matches!(
        Mailgun::new(KEY).verify(&headers, b"", &Limits::default()),
        Err(Error::Signature)
    ));
}

#[test]
fn an_old_timestamp_is_stale() {
    let timestamp = now() - 3_600;
    let token = "tok-old";

    assert!(matches!(
        Mailgun::new(KEY).verify(
            &headers(timestamp, token, &sign(timestamp, token)),
            b"",
            &Limits::default()
        ),
        Err(Error::Stale)
    ));
}

#[test]
fn a_repeated_token_is_a_replay() {
    let timestamp = now();
    let token = "tok-once";
    let mailgun = Mailgun::new(KEY);
    let headers = headers(timestamp, token, &sign(timestamp, token));

    mailgun.verify(&headers, b"", &Limits::default()).unwrap();

    assert!(matches!(
        mailgun.verify(&headers, b"", &Limits::default()),
        Err(Error::Replay)
    ));
}

#[test]
fn the_window_comes_from_the_limits() {
    let timestamp = now() - 3_600;
    let token = "tok-window";
    let limits = Limits {
        max_age: Duration::from_secs(7_200),
        ..Limits::default()
    };

    Mailgun::new(KEY)
        .verify(
            &headers(timestamp, token, &sign(timestamp, token)),
            b"",
            &limits,
        )
        .unwrap();
}

#[test]
fn parse_reads_the_body_mime_part() {
    let headers = headers(now(), "tok-parse", "0");

    let email = Mailgun::new(KEY)
        .parse(&headers, &multipart(RAW, true))
        .unwrap();

    assert_eq!(email.subject, "Hello there");
    assert_eq!(email.to[0].email, "support@example.com");
    assert_eq!(email.raw.as_ref(), RAW.as_bytes());
}

#[test]
fn a_missing_body_mime_part_is_a_parse_error() {
    let headers = headers(now(), "tok-empty", "0");

    assert!(matches!(
        Mailgun::new(KEY).parse(&headers, &multipart(RAW, false)),
        Err(Error::Parse(_))
    ));
}
