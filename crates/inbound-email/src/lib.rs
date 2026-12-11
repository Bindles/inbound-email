//! Inbound email for Rust, shaped like Rails' [Action Mailbox].
//!
//! A provider webhook arrives, the crate verifies it, parses the MIME message,
//! keeps the raw mail, routes it by recipient to a handler, and rejects
//! duplicates.
//!
//! | Rails Action Mailbox | inbound-email |
//! |---|---|
//! | `routes { mailbox :support }` | [`Router::route`] |
//! | `SupportMailbox#process` | [`Mailbox::receive`] |
//! | `Mail::InboundMessage` | [`Email`] |
//! | `create_and_extract_message_id!` | [`Storage::save`] returns [`Save::Duplicate`] |
//!
//! [Action Mailbox]: https://guides.rubyonrails.org/action_mailbox_basics.html

mod email;
mod error;
mod limits;
mod parse;
mod pattern;
pub mod providers;
mod router;
mod storage;

pub use email::{Address, Attachment, Email, EmailId};
pub use error::Error;
pub use limits::Limits;
pub use parse::parse;
pub use router::{Delivery, Mailbox, Match, Router};
pub use storage::{DiskStorage, MemoryStorage, Save, Storage};
