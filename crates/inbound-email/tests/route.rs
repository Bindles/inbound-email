//! Route matching: each pattern type, specificity, ties, case rules and
//! dispatch.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures::future::BoxFuture;
use inbound_email::{Address, Delivery, Email, Error, Mailbox, Router};

struct Recorder {
    name: &'static str,
    seen: Arc<Mutex<Vec<String>>>,
    fails: bool,
}

impl Recorder {
    fn new(name: &'static str) -> (Self, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorder = Self {
            name,
            seen: seen.clone(),
            fails: false,
        };

        (recorder, seen)
    }

    fn failing(name: &'static str) -> Self {
        Self {
            name,
            seen: Arc::new(Mutex::new(Vec::new())),
            fails: true,
        }
    }
}

impl Mailbox for Recorder {
    fn name(&self) -> &'static str {
        self.name
    }

    fn receive(&self, email: Arc<Email>) -> BoxFuture<'static, Result<(), Error>> {
        let seen = self.seen.clone();
        let fails = self.fails;

        Box::pin(async move {
            let recipient = email
                .to
                .first()
                .map(|address| address.email.clone())
                .unwrap_or_default();
            seen.lock().unwrap().push(recipient);

            if fails {
                Err(Error::Parse("the mailbox failed".to_owned()))
            } else {
                Ok(())
            }
        })
    }
}

fn email(to: &[&str], cc: &[&str]) -> Email {
    let address = |value: &str| Address {
        name: None,
        email: value.to_owned(),
    };

    Email {
        id: "0".repeat(64),
        message_id: None,
        from: address("sender@example.com"),
        to: to.iter().map(|value| address(value)).collect(),
        cc: cc.iter().map(|value| address(value)).collect(),
        subject: String::new(),
        text: None,
        html: None,
        headers: Vec::new(),
        raw: Bytes::new(),
        attachments: Vec::new(),
        received_at: time::OffsetDateTime::UNIX_EPOCH,
    }
}

#[test]
fn each_pattern_type_routes() {
    let mut router = Router::new();
    router
        .route("*", Recorder::new("any").0)
        .route("*@replies.example.com", Recorder::new("domain").0)
        .route("support+*@example.com", Recorder::new("plus").0)
        .route("support@example.com", Recorder::new("exact").0);

    let name = |to: &str| {
        router
            .matches(&email(&[to], &[]))
            .map(|found| found.mailbox.name())
    };

    assert_eq!(name("support@example.com"), Some("exact"));
    assert_eq!(name("support+docs@example.com"), Some("plus"));
    assert_eq!(name("hello@replies.example.com"), Some("domain"));
    assert_eq!(name("anyone@elsewhere.test"), Some("any"));
}

#[test]
fn the_plus_pattern_needs_a_tag() {
    let mut router = Router::new();
    router.route("support+*@example.com", Recorder::new("plus").0);

    assert!(router
        .matches(&email(&["support+team@example.com"], &[]))
        .is_some());
    assert!(router
        .matches(&email(&["support@example.com"], &[]))
        .is_none());
    assert!(router
        .matches(&email(&["support+@example.com"], &[]))
        .is_none());
}

#[test]
fn the_domain_ignores_case_and_the_local_part_does_not() {
    let mut router = Router::new();
    router.route("Support@Example.COM", Recorder::new("exact").0);

    assert!(router
        .matches(&email(&["Support@example.com"], &[]))
        .is_some());
    assert!(router
        .matches(&email(&["support@example.com"], &[]))
        .is_none());
}

#[test]
fn the_highest_score_wins_in_either_order() {
    for exact_first in [true, false] {
        let mut router = Router::new();
        if exact_first {
            router
                .route("support@example.com", Recorder::new("exact").0)
                .route("*", Recorder::new("any").0);
        } else {
            router
                .route("*", Recorder::new("any").0)
                .route("support@example.com", Recorder::new("exact").0);
        }

        let found = router
            .matches(&email(&["support@example.com"], &[]))
            .unwrap();
        assert_eq!(found.mailbox.name(), "exact");
    }
}

#[test]
fn ties_go_to_the_earlier_registration() {
    let mut router = Router::new();
    router
        .route("*@example.com", Recorder::new("first").0)
        .route("*@EXAMPLE.com", Recorder::new("second").0);

    let found = router.matches(&email(&["hi@example.com"], &[])).unwrap();
    assert_eq!(found.mailbox.name(), "first");
}

#[test]
fn to_is_checked_before_cc() {
    let mut router = Router::new();
    router.route("*@example.com", Recorder::new("any").0);

    let found = router
        .matches(&email(&["one@example.com"], &["two@example.com"]))
        .unwrap();
    assert_eq!(found.recipient, "one@example.com");

    let found = router.matches(&email(&[], &["two@example.com"])).unwrap();
    assert_eq!(found.recipient, "two@example.com");
}

#[test]
fn no_route_matches_nothing() {
    let router = Router::new();
    assert!(router.matches(&email(&["a@example.com"], &[])).is_none());
}

#[test]
#[should_panic(expected = "invalid route pattern")]
fn an_unsupported_pattern_panics() {
    Router::new().route("support@*", Recorder::new("bad").0);
}

#[tokio::test]
async fn dispatch_calls_the_mailbox_once() {
    let (mailbox, seen) = Recorder::new("support");
    let mut router = Router::new();
    router.route("support@example.com", mailbox);

    let delivery = router
        .dispatch(Arc::new(email(&["support@example.com"], &[])))
        .await
        .unwrap();

    assert_eq!(
        delivery,
        Some(Delivery {
            mailbox: "support",
            recipient: "support@example.com".to_owned(),
        })
    );

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0], "support@example.com");
}

#[tokio::test]
async fn dispatch_skips_when_nothing_matches() {
    let mut router = Router::new();
    router.route("support@example.com", Recorder::new("support").0);

    let delivery = router
        .dispatch(Arc::new(email(&["other@example.com"], &[])))
        .await
        .unwrap();

    assert_eq!(delivery, None);
}

#[tokio::test]
async fn a_mailbox_error_is_returned() {
    let mut router = Router::new();
    router.route("*", Recorder::failing("broken"));

    let result = router
        .dispatch(Arc::new(email(&["a@example.com"], &[])))
        .await;

    assert!(matches!(result, Err(Error::Parse(_))));
}
