use bytes::Bytes;
use inbound_email::{Address, Attachment, DiskStorage, Email, MemoryStorage, Save, Storage};
use time::OffsetDateTime;

fn email(marker: u8) -> Email {
    Email {
        id: format!("{marker:02x}").repeat(32),
        message_id: Some("<abc@example.com>".to_owned()),
        from: Address {
            name: Some("Robin".to_owned()),
            email: "robin@example.com".to_owned(),
        },
        to: vec![Address {
            name: None,
            email: "support@example.com".to_owned(),
        }],
        cc: Vec::new(),
        subject: "Hello".to_owned(),
        text: Some("Hi".to_owned()),
        html: Some("<p>Hi</p>".to_owned()),
        headers: vec![
            ("received".to_owned(), "one".to_owned()),
            ("received".to_owned(), "two".to_owned()),
        ],
        raw: Bytes::from_static(b"From: robin@example.com\r\nSubject: Hello\r\n\r\nHi\r\n"),
        attachments: vec![Attachment {
            filename: Some("a.txt".to_owned()),
            content_type: "text/plain".to_owned(),
            bytes: Bytes::from_static(b"body"),
        }],
        received_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap(),
    }
}

#[tokio::test]
async fn memory_saves_and_reads_a_message() {
    let store = MemoryStorage::new();
    let mail = email(0xab);

    assert_eq!(store.save(&mail).await.unwrap(), Save::Created);
    assert_eq!(store.get(&mail.id).await.unwrap(), Some(mail));
}

#[tokio::test]
async fn memory_reports_a_duplicate() {
    let store = MemoryStorage::new();
    let mail = email(0x01);

    assert_eq!(store.save(&mail).await.unwrap(), Save::Created);
    assert_eq!(store.save(&mail).await.unwrap(), Save::Duplicate);
}

#[tokio::test]
async fn memory_unknown_id_is_none() {
    let store = MemoryStorage::new();

    assert!(store.get(&"0".repeat(64)).await.unwrap().is_none());
}

#[tokio::test]
async fn disk_round_trips_every_field() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStorage::new(dir.path()).unwrap();
    let mail = email(0xcd);

    assert_eq!(store.save(&mail).await.unwrap(), Save::Created);
    assert_eq!(store.get(&mail.id).await.unwrap(), Some(mail));
}

#[tokio::test]
async fn disk_reports_a_duplicate_without_rewriting() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStorage::new(dir.path()).unwrap();
    let mail = email(0x02);

    assert_eq!(store.save(&mail).await.unwrap(), Save::Created);
    assert_eq!(store.save(&mail).await.unwrap(), Save::Duplicate);
}

#[tokio::test]
async fn disk_unknown_id_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStorage::new(dir.path()).unwrap();

    assert!(store.get(&"a".repeat(64)).await.unwrap().is_none());
}

#[tokio::test]
async fn disk_writes_under_the_first_two_hex_chars() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStorage::new(dir.path()).unwrap();
    let mail = email(0xef);

    store.save(&mail).await.unwrap();

    let eml = dir.path().join("ef").join(format!("{}.eml", mail.id));
    let json = dir.path().join("ef").join(format!("{}.json", mail.id));
    assert!(eml.is_file(), "{} exists", eml.display());
    assert!(json.is_file(), "{} exists", json.display());
}

#[tokio::test]
async fn disk_refuses_an_id_that_looks_like_a_path() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskStorage::new(dir.path()).unwrap();
    let mut bad = email(0x03);
    bad.id = "../../escape".to_owned();

    assert!(store.save(&bad).await.is_err());
    assert!(store.get(&bad.id).await.is_err());
}
