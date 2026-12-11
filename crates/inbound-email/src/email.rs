use bytes::Bytes;

/// The id of a message: `sha256(raw)` as lower-case hex.
pub type EmailId = String;

/// One parsed inbound message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    /// `sha256(raw)`, 64 lower-case hex chars.
    pub id: EmailId,
    /// The `Message-ID` header, when the sender set one.
    pub message_id: Option<String>,
    /// The envelope sender.
    pub from: Address,
    /// `To` recipients.
    pub to: Vec<Address>,
    /// `Cc` recipients.
    pub cc: Vec<Address>,
    /// The decoded subject.
    pub subject: String,
    /// The `text/plain` body, when present.
    pub text: Option<String>,
    /// The `text/html` body, when present.
    pub html: Option<String>,
    /// Every header, name lower-case, in order. Repeated headers stay repeated.
    pub headers: Vec<(String, String)>,
    /// The exact bytes the provider delivered.
    pub raw: Bytes,
    /// Inline parts with a filename or `Content-Disposition: attachment`.
    pub attachments: Vec<Attachment>,
    /// When the message was received.
    pub received_at: time::OffsetDateTime,
}

/// One mail address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// The display name, when present.
    pub name: Option<String>,
    /// The address itself.
    pub email: String,
}

/// One attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// The file name, when present.
    pub filename: Option<String>,
    /// The MIME type.
    pub content_type: String,
    /// The decoded bytes.
    pub bytes: Bytes,
}
