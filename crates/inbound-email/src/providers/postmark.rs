//! Postmark inbound webhook.
//!
//! Postmark posts one JSON object per message. `RawEmail` carries the exact
//! RFC822 bytes as base64; when it is absent the message is rebuilt from
//! `From`, `To`, `Subject`, `MessageID`, `Date` and the text or HTML body, so
//! [`Email::id`](crate::Email::id) is defined in both modes.
//!
//! The signature contract in the spec is `X-Postmark-Signature`: hex
//! HMAC-SHA256 of the exact request body, keyed with the inbound token.
//!
//! Postmark's current docs say inbound webhooks are not signed and recommend
//! HTTP Basic auth plus IP allowlisting. [`Postmark::new`] keeps the HMAC mode
//! the spec names; [`Postmark::basic`] is the mode a real Postmark webhook
//! uses, and the demo app uses it.

use base64::Engine as _;
use hmac::{Hmac, Mac};
use http::HeaderMap;
use serde::Deserialize;
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::providers::Provider;
use crate::{Email, Error, Limits};

type HmacSha256 = Hmac<Sha256>;

/// Postmark inbound webhooks.
pub struct Postmark {
    auth: Auth,
}

enum Auth {
    /// `X-Postmark-Signature`: HMAC-SHA256 of the raw body.
    Hmac(String),
    /// `Authorization: Basic`, as Postmark's inbound webhooks recommend.
    Basic { user: String, pass: String },
}

impl Postmark {
    /// Verify `X-Postmark-Signature` with the inbound token.
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            auth: Auth::Hmac(token.into()),
        }
    }

    /// Require HTTP Basic auth, the mode Postmark's docs describe.
    pub fn basic(user: impl Into<String>, pass: impl Into<String>) -> Self {
        Self {
            auth: Auth::Basic {
                user: user.into(),
                pass: pass.into(),
            },
        }
    }
}

/// The fields this crate reads. Postmark sends more; serde ignores them.
#[derive(Debug, Default, Deserialize)]
struct Payload {
    #[serde(rename = "From", default)]
    from: Option<String>,
    #[serde(rename = "FromFull", default)]
    from_full: Option<FullAddress>,
    #[serde(rename = "To", default)]
    to: Option<String>,
    #[serde(rename = "ToFull", default)]
    to_full: Vec<FullAddress>,
    #[serde(rename = "Cc", default)]
    cc: Option<String>,
    #[serde(rename = "CcFull", default)]
    cc_full: Vec<FullAddress>,
    #[serde(rename = "Subject", default)]
    subject: Option<String>,
    #[serde(rename = "MessageID", default)]
    message_id: Option<String>,
    #[serde(rename = "Date", default)]
    date: Option<String>,
    #[serde(rename = "TextBody", default)]
    text: Option<String>,
    #[serde(rename = "HtmlBody", default)]
    html: Option<String>,
    #[serde(rename = "RawEmail", default)]
    raw: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct FullAddress {
    #[serde(rename = "Email", default)]
    email: Option<String>,
    #[serde(rename = "Name", default)]
    name: Option<String>,
}

impl Provider for Postmark {
    fn name(&self) -> &'static str {
        "postmark"
    }

    fn verify(&self, headers: &HeaderMap, body: &[u8], _limits: &Limits) -> Result<(), Error> {
        let (given, expected) = match &self.auth {
            Auth::Hmac(token) => {
                let given = headers
                    .get("x-postmark-signature")
                    .and_then(|value| value.to_str().ok())
                    .ok_or(Error::Signature)?
                    .trim()
                    .to_ascii_lowercase();

                (given, signature(token, body))
            }
            Auth::Basic { user, pass } => {
                let given = headers
                    .get(http::header::AUTHORIZATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or(Error::Signature)?
                    .trim()
                    .to_owned();

                let raw = format!("{user}:{pass}");
                let expected = format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD.encode(raw)
                );

                (given, expected)
            }
        };

        if bool::from(given.as_bytes().ct_eq(expected.as_bytes())) {
            Ok(())
        } else {
            Err(Error::Signature)
        }
    }

    fn parse(&self, _headers: &HeaderMap, body: &[u8]) -> Result<Email, Error> {
        let payload: Payload = serde_json::from_slice(body)
            .map_err(|error| Error::Parse(format!("postmark json: {error}")))?;

        let raw = match payload.raw.as_deref() {
            Some(encoded) => decode_base64(encoded)?,
            None => synthesize(&payload),
        };

        crate::parse::parse(&raw)
    }
}

/// Hex HMAC-SHA256 of `body` keyed with `token`.
fn signature(token: &str, body: &[u8]) -> String {
    let mut mac =
        HmacSha256::new_from_slice(token.as_bytes()).expect("HMAC accepts a key of any length");
    mac.update(body);

    mac.finalize()
        .into_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Decode `RawEmail`. Line breaks inside the base64 are ignored.
fn decode_base64(encoded: &str) -> Result<Vec<u8>, Error> {
    let compact: String = encoded
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();

    base64::engine::general_purpose::STANDARD
        .decode(compact)
        .map_err(|error| Error::Parse(format!("postmark RawEmail: {error}")))
}

/// Build an RFC822 message from the JSON fields, for a Postmark post without
/// `RawEmail`.
fn synthesize(payload: &Payload) -> Vec<u8> {
    let mut message = String::new();

    push_header(&mut message, "From", &from_value(payload));
    push_header(
        &mut message,
        "To",
        &addresses(payload.to_full.as_slice(), payload.to.as_deref()),
    );
    if let Some(cc) = addresses_value(payload.cc_full.as_slice(), payload.cc.as_deref()) {
        push_header(&mut message, "Cc", &cc);
    }
    push_header(
        &mut message,
        "Subject",
        &clean(payload.subject.as_deref().unwrap_or_default()),
    );
    if let Some(message_id) = payload.message_id.as_deref() {
        push_header(&mut message, "Message-ID", &clean(message_id));
    }
    if let Some(date) = payload.date.as_deref() {
        push_header(&mut message, "Date", &clean(date));
    }

    push_header(&mut message, "MIME-Version", "1.0");

    let (content_type, body) = match (payload.text.as_deref(), payload.html.as_deref()) {
        (Some(text), _) => ("text/plain; charset=utf-8", text),
        (None, Some(html)) => ("text/html; charset=utf-8", html),
        (None, None) => ("text/plain; charset=utf-8", ""),
    };
    push_header(&mut message, "Content-Type", content_type);
    message.push_str("\r\n");
    message.push_str(body);

    message.into_bytes()
}

/// The sender, preferring the structured `FromFull` object.
fn from_value(payload: &Payload) -> String {
    let full = payload.from_full.as_ref();
    let email = full
        .and_then(|address| address.email.as_deref())
        .or(payload.from.as_deref());
    let name = full.and_then(|address| address.name.as_deref());

    match (name, email) {
        (Some(name), Some(email)) if !name.is_empty() => {
            format!("{} <{}>", clean(name), clean(email))
        }
        (_, Some(email)) => clean(email),
        _ => String::new(),
    }
}

/// The `To` value, preferring the structured `ToFull` array.
fn addresses(full: &[FullAddress], plain: Option<&str>) -> String {
    addresses_value(full, plain).unwrap_or_default()
}

fn addresses_value(full: &[FullAddress], plain: Option<&str>) -> Option<String> {
    let joined = full
        .iter()
        .filter_map(|address| {
            let email = address.email.as_deref()?;
            Some(match address.name.as_deref() {
                Some(name) if !name.is_empty() => format!("{} <{}>", clean(name), clean(email)),
                _ => clean(email),
            })
        })
        .collect::<Vec<_>>()
        .join(", ");

    if !joined.is_empty() {
        Some(joined)
    } else {
        plain.map(clean).filter(|value| !value.is_empty())
    }
}

/// One `Name: value` line. A CR or LF in a value cannot start a new header.
fn push_header(message: &mut String, name: &str, value: &str) {
    message.push_str(name);
    message.push_str(": ");
    message.push_str(&clean(value));
    message.push_str("\r\n");
}

/// Replace CR and LF with a space, so a JSON value cannot inject a header.
fn clean(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use sha2::{Digest, Sha256};

    fn limits() -> Limits {
        Limits::default()
    }

    fn signed_headers(token: &str, body: &[u8]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let value = signature(token, body);
        headers.insert(
            "x-postmark-signature",
            http::HeaderValue::from_str(&value).unwrap(),
        );
        headers
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn raw_mail() -> &'static [u8] {
        b"From: sender@example.com\r\nTo: inbound@example.com\r\nSubject: Raw hello\r\nMessage-ID: <raw@example.com>\r\nDate: Fri, 5 Jun 2020 12:00:00 -0500\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nRaw body.\r\n"
    }

    const SYNTHESIZED: &str = r#"{"FromName":"Sender","From":"sender@example.com","To":"inbound@example.com","Subject":"Hello","MessageID":"<abc@example.com>","Date":"Fri, 5 Jun 2020 12:00:00 -0500","TextBody":"Hello there."}"#;

    #[test]
    fn a_valid_signature_is_accepted() {
        let postmark = Postmark::new("test-token");
        let headers = signed_headers("test-token", SYNTHESIZED.as_bytes());

        assert!(postmark
            .verify(&headers, SYNTHESIZED.as_bytes(), &limits())
            .is_ok());
    }

    #[test]
    fn a_wrong_token_is_rejected() {
        let postmark = Postmark::new("other-token");
        let headers = signed_headers("test-token", SYNTHESIZED.as_bytes());

        assert!(matches!(
            postmark.verify(&headers, SYNTHESIZED.as_bytes(), &limits()),
            Err(Error::Signature)
        ));
    }

    #[test]
    fn a_missing_signature_is_rejected() {
        let postmark = Postmark::new("test-token");

        assert!(matches!(
            postmark.verify(&HeaderMap::new(), SYNTHESIZED.as_bytes(), &limits()),
            Err(Error::Signature)
        ));
    }

    #[test]
    fn raw_email_is_kept_and_hashed() {
        let raw = raw_mail();
        let body = format!(
            r#"{{"From":"sender@example.com","To":"inbound@example.com","RawEmail":"{}"}}"#,
            STANDARD.encode(raw)
        );
        let postmark = Postmark::new("test-token");
        let headers = signed_headers("test-token", body.as_bytes());

        postmark
            .verify(&headers, body.as_bytes(), &limits())
            .unwrap();
        let email = postmark.parse(&headers, body.as_bytes()).unwrap();

        assert_eq!(email.raw.as_ref(), raw);
        assert_eq!(email.id, sha256_hex(raw));
        assert_eq!(email.text.as_deref().map(str::trim), Some("Raw body."));
        assert_eq!(email.subject, "Raw hello");
    }

    #[test]
    fn a_body_without_raw_email_is_synthesized() {
        let postmark = Postmark::new("test-token");
        let headers = signed_headers("test-token", SYNTHESIZED.as_bytes());

        postmark
            .verify(&headers, SYNTHESIZED.as_bytes(), &limits())
            .unwrap();
        let email = postmark.parse(&headers, SYNTHESIZED.as_bytes()).unwrap();

        assert_eq!(email.from.email, "sender@example.com");
        assert_eq!(email.to.len(), 1);
        assert_eq!(email.to[0].email, "inbound@example.com");
        assert_eq!(email.subject, "Hello");
        assert_eq!(email.text.as_deref(), Some("Hello there."));
        assert_eq!(email.html, None);
        assert!(email
            .message_id
            .as_deref()
            .is_some_and(|id| id.contains("abc@example.com")));
        assert_eq!(email.id.len(), 64);
        assert_eq!(email.id, sha256_hex(&email.raw));
    }

    #[test]
    fn an_html_only_body_is_synthesized_as_html() {
        let body = r#"{"From":"sender@example.com","To":"inbound@example.com","Subject":"Html","HtmlBody":"<p>Hi</p>"}"#;
        let postmark = Postmark::new("test-token");
        let headers = signed_headers("test-token", body.as_bytes());

        let email = postmark.parse(&headers, body.as_bytes()).unwrap();

        assert_eq!(email.html.as_deref(), Some("<p>Hi</p>"));
        assert_eq!(email.text, None);
    }

    #[test]
    fn a_body_that_is_not_json_is_a_parse_error() {
        let body = b"not json";
        let postmark = Postmark::new("test-token");
        let headers = signed_headers("test-token", body);

        postmark.verify(&headers, body, &limits()).unwrap();
        assert!(matches!(
            postmark.parse(&headers, body),
            Err(Error::Parse(_))
        ));
    }

    #[test]
    fn a_header_value_cannot_inject_a_header() {
        let body = r#"{"From":"a@example.com","To":"b@example.com\r\nBcc: c@example.com","Subject":"x\r\nX-Evil: 1","TextBody":"hi"}"#;
        let postmark = Postmark::new("test-token");
        let headers = signed_headers("test-token", body.as_bytes());

        let email = postmark.parse(&headers, body.as_bytes()).unwrap();

        assert!(!email.headers.iter().any(|(name, _)| name == "x-evil"));
        assert!(!email.headers.iter().any(|(name, _)| name == "bcc"));
    }
}
