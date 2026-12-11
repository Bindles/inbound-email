//! MIME parsing. Card E1 owns this file.

use bytes::Bytes;
use mail_parser::{
    Addr, Address as MailAddress, DateTime, Message, MessageParser, MessagePart, MimeHeaders,
};
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::email::{Address, Attachment, Email};
use crate::{Error, Limits};

/// Parse one raw RFC822 message.
///
/// The id is `sha256(raw)`, so the same bytes always get the same id. Header
/// names are lower-case, repeated headers stay in order, and the exact bytes
/// are kept in [`Email::raw`].
///
/// The caps in [`Limits::default`] are applied here: [`Error::TooLarge`]
/// before parsing and [`Error::TooManyAttachments`] while collecting parts. A
/// provider with a smaller cap checks the body first; this is the last line of
/// defence.
pub fn parse(raw: &[u8]) -> Result<Email, Error> {
    let limits = Limits::default();
    if raw.len() > limits.max_bytes {
        return Err(Error::TooLarge);
    }

    let message = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| Error::Parse("the message is not RFC822".to_owned()))?;

    if message.headers().is_empty() {
        return Err(Error::Parse("the message has no headers".to_owned()));
    }

    let headers: Vec<(String, String)> = message
        .headers_raw()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();

    let has_delivered_to = headers
        .iter()
        .any(|(name, _)| name.as_str() == "delivered-to");

    let to = addresses(message.to());
    if to.is_empty() && !has_delivered_to {
        return Err(Error::NoRecipient);
    }

    Ok(Email {
        id: id(raw),
        message_id: message.message_id().map(str::to_owned),
        from: from(message.from().and_then(|address| address.first())),
        to,
        cc: addresses(message.cc()),
        subject: message.subject().unwrap_or_default().to_owned(),
        text: text_body(&message),
        html: html_body(&message),
        headers,
        raw: Bytes::copy_from_slice(raw),
        attachments: attachments(&message, limits.max_attachments)?,
        received_at: received_at(message.date()),
    })
}

/// `sha256(raw)` as 64 lower-case hex chars.
fn id(raw: &[u8]) -> String {
    Sha256::digest(raw)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn addresses(address: Option<&MailAddress<'_>>) -> Vec<Address> {
    address
        .map(|address| address.iter().map(convert).collect())
        .unwrap_or_default()
}

fn from(address: Option<&Addr<'_>>) -> Address {
    address.map(convert).unwrap_or(Address {
        name: None,
        email: String::new(),
    })
}

fn convert(address: &Addr<'_>) -> Address {
    Address {
        name: address.name().map(str::to_owned),
        email: address.address().unwrap_or_default().trim().to_owned(),
    }
}

/// A real `text/plain` part. mail-parser can synthesise an HTML view of a
/// text-only message; the contract keeps `html` for a body the sender wrote.
fn text_body(message: &Message<'_>) -> Option<String> {
    message
        .text_bodies()
        .filter(|part| is_text(part, "plain"))
        .find_map(|part| part.text_contents().map(str::to_owned))
}

fn html_body(message: &Message<'_>) -> Option<String> {
    message
        .html_bodies()
        .filter(|part| is_text(part, "html"))
        .find_map(|part| part.text_contents().map(str::to_owned))
}

fn is_text(part: &MessagePart<'_>, subtype: &str) -> bool {
    part.content_type().is_some_and(|content_type| {
        content_type.ctype().eq_ignore_ascii_case("text")
            && content_type
                .subtype()
                .is_some_and(|value| value.eq_ignore_ascii_case(subtype))
    })
}

/// Parts with a file name or `Content-Disposition: attachment`, up to `max`.
fn attachments(message: &Message<'_>, max: usize) -> Result<Vec<Attachment>, Error> {
    let mut kept = Vec::new();

    for part in message.attachments() {
        let disposition = part.content_disposition();
        let filename = disposition
            .and_then(|disposition| disposition.attribute("filename"))
            .or_else(|| {
                part.content_type()
                    .and_then(|content_type| content_type.attribute("name"))
            });
        let named_attachment = disposition.is_some_and(|disposition| disposition.is_attachment());

        if filename.is_none() && !named_attachment {
            continue;
        }

        kept.push(Attachment {
            filename: filename.map(str::to_owned),
            content_type: content_type(part),
            bytes: Bytes::copy_from_slice(part.contents()),
        });

        if kept.len() > max {
            return Err(Error::TooManyAttachments);
        }
    }

    Ok(kept)
}

fn content_type(part: &MessagePart<'_>) -> String {
    part.content_type()
        .map(|content_type| match content_type.subtype() {
            Some(subtype) => format!("{}/{subtype}", content_type.ctype()),
            None => content_type.ctype().to_owned(),
        })
        .unwrap_or_else(|| "application/octet-stream".to_owned())
}

fn received_at(date: Option<&DateTime>) -> OffsetDateTime {
    date.and_then(|date| OffsetDateTime::parse(&date.to_rfc3339(), &Rfc3339).ok())
        .unwrap_or_else(OffsetDateTime::now_utc)
}
