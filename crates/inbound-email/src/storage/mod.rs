//! Where inbound mail is kept. Card E3 owns this module.

mod disk;
mod memory;

pub use disk::DiskStorage;
pub use memory::MemoryStorage;

use async_trait::async_trait;

use crate::{Email, EmailId, Error};

/// The result of saving a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Save {
    /// The message is new.
    Created,
    /// The same bytes were already stored.
    Duplicate,
}

/// Raw mail plus its metadata.
#[async_trait]
pub trait Storage: Send + Sync {
    /// Keep `email`. A duplicate is a normal answer, not an error.
    async fn save(&self, email: &Email) -> Result<Save, Error>;

    /// Read one message by id.
    async fn get(&self, id: &EmailId) -> Result<Option<Email>, Error>;
}
