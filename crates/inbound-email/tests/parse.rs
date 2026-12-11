use std::path::PathBuf;

use inbound_email::{parse, Error, Limits};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);

    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn sha256_hex(raw: &[u8]) -> String {
    Sha256::digest(raw)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn a_simple_message_parses_every_field() {
    let raw = fixture("simple.eml");
    let email = parse(&raw).unwrap();

    assert_eq!(email.id, sha256_hex(&raw));
    assert_eq!(email.id.len(), 64);
    assert_eq!(email.raw.as_ref(), raw.as_slice());

    assert_eq!(email.from.name.as_deref(), Some("Art Vandelay"));
    assert_eq!(email.from.email, "art@vandelay.com");

    assert_eq!(email.to.len(), 1);
    assert_eq!(email.to[0].name.as_deref(), Some("Support"));
    assert_eq!(email.to[0].email, "support@example.com");
    assert!(email.cc.is_empty());

    assert_eq!(email.subject, "Hello there");
    assert!(email.message_id.as_deref().unwrap().contains("simple-1"));
    assert!(email.text.as_deref().unwrap().contains("The first line."));
    assert!(email.html.is_none());
    assert!(email.attachments.is_empty());

    assert_eq!(email.received_at.year(), 2021);
    assert_eq!(email.received_at.month() as u8, 11);

    assert!(email.headers.iter().any(|(name, value)| {
        name == "to" && value.to_ascii_lowercase().contains("support@example.com")
    }));
    assert!(email
        .headers
        .iter()
        .all(|(name, _)| name == &name.to_ascii_lowercase()));
}

#[test]
fn an_alternative_message_keeps_both_bodies() {
    let email = parse(&fixture("alternative.eml")).unwrap();

    assert_eq!(email.text.as_deref(), Some("Plain text."));
    assert_eq!(email.html.as_deref(), Some("<p>HTML text.</p>"));
}

#[test]
fn a_quoted_printable_subject_is_decoded() {
    let email = parse(&fixture("encoded-subject.eml")).unwrap();

    assert_eq!(email.subject, "Hello, wörld!");
}

#[test]
fn a_base64_attachment_is_decoded() {
    let email = parse(&fixture("attachment.eml")).unwrap();

    assert_eq!(email.attachments.len(), 1);
    let attachment = &email.attachments[0];

    assert_eq!(attachment.filename.as_deref(), Some("tiny.gif"));
    assert_eq!(attachment.content_type, "image/gif");
    assert!(attachment.bytes.starts_with(b"GIF89a"));
    assert!(email.text.as_deref().unwrap().contains("See attached."));
}

#[test]
fn a_message_without_a_message_id_still_gets_an_id() {
    let raw = fixture("no-message-id.eml");
    let email = parse(&raw).unwrap();

    assert!(email.message_id.is_none());
    assert_eq!(email.id, sha256_hex(&raw));
    assert_eq!(email.to.len(), 1);
}

#[test]
fn repeated_headers_stay_in_order() {
    let email = parse(&fixture("duplicate-received.eml")).unwrap();

    let received: Vec<&str> = email
        .headers
        .iter()
        .filter(|(name, _)| name == "received")
        .map(|(_, value)| value.as_str())
        .collect();

    assert_eq!(received.len(), 2);
    assert!(
        received[0].starts_with("from one.example"),
        "{}",
        received[0]
    );
    assert!(
        received[1].starts_with("from two.example"),
        "{}",
        received[1]
    );
}

#[test]
fn a_large_body_parses() {
    let email = parse(&fixture("large.eml")).unwrap();

    assert!(email.text.as_deref().unwrap().len() > 150_000);
    assert_eq!(email.to.len(), 1);
}

#[test]
fn malformed_input_is_a_parse_error() {
    assert!(matches!(
        parse(&fixture("malformed.eml")),
        Err(Error::Parse(_))
    ));
}

#[test]
fn an_oversized_body_is_rejected_before_parsing() {
    let raw = vec![b'a'; Limits::default().max_bytes + 1];

    assert!(matches!(parse(&raw), Err(Error::TooLarge)));
}

#[test]
fn a_message_without_a_recipient_is_rejected() {
    let raw = b"From: ann@example.com\nSubject: No one\nContent-Type: text/plain\n\nBody.\n";

    assert!(matches!(parse(raw), Err(Error::NoRecipient)));
}
