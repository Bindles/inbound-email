use std::time::Duration;

/// Caps applied before parsing. They keep a bad webhook from allocating.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Largest accepted body, in bytes.
    pub max_bytes: usize,
    /// Most attachments kept in [`Email::attachments`](crate::Email::attachments).
    pub max_attachments: usize,
    /// Oldest accepted provider timestamp, for Mailgun.
    pub max_age: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 25 * 1024 * 1024,
            max_attachments: 20,
            max_age: Duration::from_secs(300),
        }
    }
}
