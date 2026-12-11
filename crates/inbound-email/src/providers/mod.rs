//! Provider webhook formats.
//!
//! Each provider verifies its own signature and extracts the raw mail, then
//! hands the bytes to [`parse`](crate::parse). A provider that is not compiled
//! in answers `404`, not `401`.

#[cfg(feature = "mailgun")]
mod mailgun;
#[cfg(feature = "postmark")]
mod postmark;

#[cfg(feature = "mailgun")]
pub use mailgun::Mailgun;
#[cfg(feature = "postmark")]
pub use postmark::Postmark;

use http::HeaderMap;

use crate::{Email, Error, Limits};

/// One inbound webhook provider.
pub trait Provider: Send + Sync {
    /// The path segment: `postmark` or `mailgun`.
    fn name(&self) -> &'static str;

    /// Check the signature or credentials. No body is parsed on failure.
    fn verify(&self, headers: &HeaderMap, body: &[u8], limits: &Limits) -> Result<(), Error>;

    /// Extract the raw mail and parse it.
    fn parse(&self, headers: &HeaderMap, body: &[u8]) -> Result<Email, Error>;
}
