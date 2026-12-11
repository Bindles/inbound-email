use thiserror::Error;

/// What can go wrong while accepting an inbound message.
#[derive(Debug, Error)]
pub enum Error {
    /// The body is above [`Limits::max_bytes`](crate::Limits::max_bytes).
    #[error("the message is too large")]
    TooLarge,

    /// The message has too many attachments.
    #[error("the message has too many attachments")]
    TooManyAttachments,

    /// No `To` and no `Delivered-To` header.
    #[error("the message has no recipient")]
    NoRecipient,

    /// The MIME parser rejected the message.
    #[error("parse error: {0}")]
    Parse(String),

    /// A provider signature did not match.
    #[error("signature mismatch")]
    Signature,

    /// A provider timestamp is outside the accepted window.
    #[error("the message is too old")]
    Stale,

    /// A provider token was already used.
    #[error("replayed request")]
    Replay,

    /// A disk or storage failure.
    #[error("storage error: {0}")]
    Storage(#[source] std::io::Error),

    /// An I/O failure outside storage.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// Stored metadata is not valid JSON.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}
