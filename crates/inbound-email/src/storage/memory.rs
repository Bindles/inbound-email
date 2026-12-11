use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;

use crate::{Email, EmailId, Error, Save, Storage};

/// In-memory storage, for tests.
#[derive(Default)]
pub struct MemoryStorage {
    emails: RwLock<HashMap<EmailId, Arc<Email>>>,
}

impl MemoryStorage {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<EmailId, Arc<Email>>> {
        self.emails
            .read()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<EmailId, Arc<Email>>> {
        self.emails
            .write()
            .unwrap_or_else(|error| error.into_inner())
    }
}

#[async_trait]
impl Storage for MemoryStorage {
    async fn save(&self, email: &Email) -> Result<Save, Error> {
        let mut emails = self.write();

        if emails.contains_key(&email.id) {
            return Ok(Save::Duplicate);
        }

        emails.insert(email.id.clone(), Arc::new(email.clone()));
        Ok(Save::Created)
    }

    async fn get(&self, id: &EmailId) -> Result<Option<Email>, Error> {
        Ok(self.read().get(id).map(|email| email.as_ref().clone()))
    }
}
