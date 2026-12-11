use std::fmt::Write as _;
use std::num::NonZeroUsize;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use http::HeaderMap;
use lru::LruCache;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use time::OffsetDateTime;

use crate::providers::Provider;
use crate::{Email, Error, Limits};

type HmacSha256 = Hmac<Sha256>;

/// A token is refused for this long after it is first seen.
const REPLAY_WINDOW: Duration = Duration::from_secs(10 * 60);

/// The LRU bound on remembered tokens: about a day of Mailgun traffic.
const REPLAY_CAPACITY: usize = 100_000;

/// Mailgun: `X-Mailgun-Signature` is HMAC-SHA256 of `timestamp + token`.
///
/// The body is `multipart/form-data`; the raw mail is the `body-mime` part.
/// A timestamp outside [`Limits::max_age`] is [`Error::Stale`], and a token is
/// accepted once per process.
pub struct Mailgun {
    signing_key: String,
    tokens: Mutex<LruCache<String, Instant>>,
}

impl Mailgun {
    /// Use the account's HTTP webhook signing key.
    pub fn new(signing_key: impl Into<String>) -> Self {
        Self {
            signing_key: signing_key.into(),
            tokens: Mutex::new(LruCache::new(
                NonZeroUsize::new(REPLAY_CAPACITY).expect("the capacity is not zero"),
            )),
        }
    }

    /// Hex HMAC-SHA256 of `timestamp + token`, keyed with the signing key.
    fn signature(&self, timestamp: &str, token: &str) -> String {
        let mut mac = HmacSha256::new_from_slice(self.signing_key.as_bytes())
            .expect("HMAC accepts a key of any length");
        mac.update(timestamp.as_bytes());
        mac.update(token.as_bytes());

        hex(&mac.finalize().into_bytes())
    }

    /// Remember `token` unless it was seen in the last ten minutes.
    ///
    /// Returns `true` for a new token and `false` for a replay.
    fn remember(&self, token: &str) -> bool {
        let now = Instant::now();
        let mut tokens = self
            .tokens
            .lock()
            .unwrap_or_else(|error| error.into_inner());

        if let Some(first_seen) = tokens.get(token) {
            let fresh = now.duration_since(*first_seen) < REPLAY_WINDOW;
            if fresh {
                return false;
            }
            tokens.pop(token);
        }

        tokens.put(token.to_owned(), now);
        true
    }
}

impl Provider for Mailgun {
    fn name(&self) -> &'static str {
        "mailgun"
    }

    fn verify(&self, headers: &HeaderMap, _body: &[u8], limits: &Limits) -> Result<(), Error> {
        let signature = header(headers, "x-mailgun-signature").ok_or(Error::Signature)?;
        let timestamp = header(headers, "x-mailgun-timestamp").ok_or(Error::Signature)?;
        let token = header(headers, "x-mailgun-token").ok_or(Error::Signature)?;

        if !equal(&self.signature(timestamp, token), signature) {
            return Err(Error::Signature);
        }

        let seconds: i64 = timestamp.parse().map_err(|_| Error::Stale)?;
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let max_age = limits.max_age.as_secs().min(i64::MAX as u64) as i64;

        if (now - seconds).abs() > max_age {
            return Err(Error::Stale);
        }

        if !self.remember(token) {
            return Err(Error::Replay);
        }

        Ok(())
    }

    fn parse(&self, headers: &HeaderMap, body: &[u8]) -> Result<Email, Error> {
        let boundary = boundary(headers)?;
        let raw = body_mime(body, &boundary)?;

        crate::parse::parse(&raw)
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn equal(expected: &str, given: &str) -> bool {
    let given = given.trim().to_ascii_lowercase();

    expected.len() == given.len() && bool::from(expected.as_bytes().ct_eq(given.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);

    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }

    out
}

/// The `boundary` parameter of the request's `Content-Type`.
fn boundary(headers: &HeaderMap) -> Result<String, Error> {
    let content_type = headers
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| Error::Parse("missing content type".to_owned()))?;

    for parameter in content_type.split(';').skip(1) {
        let Some((name, value)) = parameter.split_once('=') else {
            continue;
        };

        if !name.trim().eq_ignore_ascii_case("boundary") {
            continue;
        }

        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(value);

        if !value.is_empty() {
            return Ok(value.to_owned());
        }
    }

    Err(Error::Parse("missing multipart boundary".to_owned()))
}

/// The bytes of the part named `body-mime`.
///
/// A small parser is enough for Mailgun: the request carries a handful of text
/// fields and one `message/rfc822` part, never nested multipart.
fn body_mime(body: &[u8], boundary: &str) -> Result<Vec<u8>, Error> {
    let delimiter = format!("--{boundary}");
    let starts = line_starts(body, delimiter.as_bytes());

    for (index, start) in starts.iter().enumerate() {
        let after = &body[start + delimiter.len()..];

        if after.starts_with(b"--") {
            break;
        }

        let end = starts.get(index + 1).copied().unwrap_or(body.len());
        let part = strip_leading_break(&body[start + delimiter.len()..end]);
        let Some((headers, content)) = split_headers(part) else {
            continue;
        };

        if disposition_name(headers) == Some("body-mime") {
            return Ok(strip_trailing_break(content).to_vec());
        }
    }

    Err(Error::Parse("no body-mime part".to_owned()))
}

/// Every position where `needle` starts a line.
fn line_starts(body: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut offset = 0;

    while let Some(position) = find(&body[offset..], needle) {
        let absolute = offset + position;

        if absolute == 0 || body[absolute - 1] == b'\n' {
            found.push(absolute);
        }

        offset = absolute + needle.len();
    }

    found
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }

    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn strip_leading_break(part: &[u8]) -> &[u8] {
    part.strip_prefix(b"\r\n")
        .or_else(|| part.strip_prefix(b"\n"))
        .unwrap_or(part)
}

fn strip_trailing_break(content: &[u8]) -> &[u8] {
    content
        .strip_suffix(b"\r\n")
        .or_else(|| content.strip_suffix(b"\n"))
        .unwrap_or(content)
}

fn split_headers(part: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some(index) = find(part, b"\r\n\r\n") {
        return Some((&part[..index], &part[index + 4..]));
    }

    find(part, b"\n\n").map(|index| (&part[..index], &part[index + 2..]))
}

/// The `name` parameter of `Content-Disposition`, when the part has one.
fn disposition_name(headers: &[u8]) -> Option<&str> {
    let headers = std::str::from_utf8(headers).ok()?;

    let disposition = headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;

        name.trim()
            .eq_ignore_ascii_case("content-disposition")
            .then_some(value)
    })?;

    for parameter in disposition.split(';').skip(1) {
        let Some((name, value)) = parameter.split_once('=') else {
            continue;
        };

        if !name.trim().eq_ignore_ascii_case("name") {
            continue;
        }

        let value = value.trim();

        return Some(
            value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap_or(value),
        );
    }

    None
}
