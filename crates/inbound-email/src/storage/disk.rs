use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::{Address, Attachment, Email, EmailId, Error, Save, Storage};

/// One `.eml` and one `.json` file per message, under `root/<first two hex>/`.
pub struct DiskStorage {
    root: PathBuf,
}

impl DiskStorage {
    /// Open or create the store under `root`.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, Error> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(Error::Storage)?;

        Ok(Self { root })
    }

    /// The directory that holds one message, or an error for an id that is not
    /// 64 hex chars. A crafted id can never escape the root.
    fn dir(&self, id: &str) -> Result<PathBuf, Error> {
        let hex = id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit());

        if !hex {
            return Err(Error::Storage(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "an email id must be 64 hex chars",
            )));
        }

        Ok(self.root.join(&id[..2]))
    }
}

#[async_trait]
impl Storage for DiskStorage {
    async fn save(&self, email: &Email) -> Result<Save, Error> {
        let dir = self.dir(&email.id)?;
        fs::create_dir_all(&dir).map_err(Error::Storage)?;

        let eml = dir.join(format!("{}.eml", email.id));
        let json = dir.join(format!("{}.json", email.id));

        // `create_new` is the duplicate check: the file system decides, so two
        // processes that deliver the same bytes cannot both win.
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&eml) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                // The `.eml` is the duplicate marker. A crash between the two
                // files must not leave the mail unreadable, so repair a missing
                // sidecar before answering.
                if !json.exists() {
                    write_meta(&dir, email)?;
                }

                return Ok(Save::Duplicate);
            }
            Err(error) => return Err(Error::Storage(error)),
        };

        if let Err(error) = file.write_all(&email.raw) {
            let _ = fs::remove_file(&eml);
            return Err(Error::Storage(error));
        }

        drop(file);

        if let Err(error) = write_meta(&dir, email) {
            let _ = fs::remove_file(&eml);
            return Err(error);
        }

        Ok(Save::Created)
    }

    async fn get(&self, id: &EmailId) -> Result<Option<Email>, Error> {
        let dir = self.dir(id)?;
        let json = dir.join(format!("{id}.json"));

        let body = match fs::read(&json) {
            Ok(body) => body,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(Error::Storage(error)),
        };

        let meta: Meta = serde_json::from_slice(&body)?;
        let raw = fs::read(dir.join(format!("{id}.eml"))).map_err(Error::Storage)?;

        Ok(Some(meta.into_email(raw)?))
    }
}

/// Write the `.json` sidecar for `email` under `dir`.
fn write_meta(dir: &std::path::Path, email: &Email) -> Result<(), Error> {
    let meta = Meta::from_email(email)?;
    let body = serde_json::to_vec(&meta)?;

    fs::write(dir.join(format!("{}.json", email.id)), body).map_err(Error::Storage)
}

/// The metadata sidecar. `raw` is kept in the `.eml` file beside it.
#[derive(Serialize, Deserialize)]
struct Meta {
    id: EmailId,
    message_id: Option<String>,
    from: MetaAddress,
    to: Vec<MetaAddress>,
    cc: Vec<MetaAddress>,
    subject: String,
    text: Option<String>,
    html: Option<String>,
    headers: Vec<(String, String)>,
    attachments: Vec<MetaAttachment>,
    received_at: String,
}

#[derive(Serialize, Deserialize)]
struct MetaAddress {
    name: Option<String>,
    email: String,
}

#[derive(Serialize, Deserialize)]
struct MetaAttachment {
    filename: Option<String>,
    content_type: String,
    bytes: Vec<u8>,
}

impl Meta {
    fn from_email(email: &Email) -> Result<Self, Error> {
        let received_at = email.received_at.format(&Rfc3339).map_err(invalid_data)?;

        Ok(Self {
            id: email.id.clone(),
            message_id: email.message_id.clone(),
            from: MetaAddress::from(&email.from),
            to: email.to.iter().map(MetaAddress::from).collect(),
            cc: email.cc.iter().map(MetaAddress::from).collect(),
            subject: email.subject.clone(),
            text: email.text.clone(),
            html: email.html.clone(),
            headers: email.headers.clone(),
            attachments: email.attachments.iter().map(MetaAttachment::from).collect(),
            received_at,
        })
    }

    fn into_email(self, raw: Vec<u8>) -> Result<Email, Error> {
        let received_at =
            OffsetDateTime::parse(&self.received_at, &Rfc3339).map_err(invalid_data)?;

        Ok(Email {
            id: self.id,
            message_id: self.message_id,
            from: self.from.into(),
            to: self.to.into_iter().map(Address::from).collect(),
            cc: self.cc.into_iter().map(Address::from).collect(),
            subject: self.subject,
            text: self.text,
            html: self.html,
            headers: self.headers,
            raw: Bytes::from(raw),
            attachments: self.attachments.into_iter().map(Attachment::from).collect(),
            received_at,
        })
    }
}

impl From<&Address> for MetaAddress {
    fn from(address: &Address) -> Self {
        Self {
            name: address.name.clone(),
            email: address.email.clone(),
        }
    }
}

impl From<MetaAddress> for Address {
    fn from(address: MetaAddress) -> Self {
        Self {
            name: address.name,
            email: address.email,
        }
    }
}

impl From<&Attachment> for MetaAttachment {
    fn from(attachment: &Attachment) -> Self {
        Self {
            filename: attachment.filename.clone(),
            content_type: attachment.content_type.clone(),
            bytes: attachment.bytes.to_vec(),
        }
    }
}

impl From<MetaAttachment> for Attachment {
    fn from(attachment: MetaAttachment) -> Self {
        Self {
            filename: attachment.filename,
            content_type: attachment.content_type,
            bytes: Bytes::from(attachment.bytes),
        }
    }
}

fn invalid_data(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::Storage(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        error.into(),
    ))
}
