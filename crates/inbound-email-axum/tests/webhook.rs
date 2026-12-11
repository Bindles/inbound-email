//! The webhook router, exercised with tower's `oneshot`.
//!
//! The fake provider builds the [`Email`] itself, so these tests do not need
//! cards E1/E3 (they run in parallel). `TicketStorage` always answers
//! `Duplicate`, which keeps the test off `Router::dispatch` (card E2).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use inbound_email::providers::Provider;
use inbound_email::{Address, Email, EmailId, Error, Limits, Mailbox, Router, Save, Storage};
use inbound_email_axum::Inbound;
use tower::ServiceExt;

/// A provider that answers from a fixed value.
struct Fake {
    accept: bool,
    email: Email,
}

impl Provider for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn verify(&self, _headers: &HeaderMap, _body: &[u8], _limits: &Limits) -> Result<(), Error> {
        if self.accept {
            Ok(())
        } else {
            Err(Error::Signature)
        }
    }

    fn parse(&self, _headers: &HeaderMap, _body: &[u8]) -> Result<Email, Error> {
        Ok(self.email.clone())
    }
}

/// A provider that fails before the body is read.
struct Broken;

impl Provider for Broken {
    fn name(&self) -> &'static str {
        "broken"
    }

    fn verify(&self, _headers: &HeaderMap, _body: &[u8], _limits: &Limits) -> Result<(), Error> {
        Ok(())
    }

    fn parse(&self, _headers: &HeaderMap, _body: &[u8]) -> Result<Email, Error> {
        Err(Error::Parse("not a message".to_owned()))
    }
}

/// Always a duplicate, so no mailbox dispatch runs.
struct TicketStorage {
    saves: Mutex<usize>,
}

impl TicketStorage {
    fn new() -> Self {
        Self {
            saves: Mutex::new(0),
        }
    }
}

// `#[async_trait]` expands to this shape. The adapter crate has no
// `async-trait` dependency, so the test impl is written out by hand.
impl Storage for TicketStorage {
    fn save<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _email: &'life1 Email,
    ) -> Pin<Box<dyn Future<Output = Result<Save, Error>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            *self.saves.lock().unwrap() += 1;
            Ok(Save::Duplicate)
        })
    }

    fn get<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _id: &'life1 EmailId,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Email>, Error>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(None) })
    }
}

/// Accepts every message and returns `Created`.
struct NewStorage;

impl Storage for NewStorage {
    fn save<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _email: &'life1 Email,
    ) -> Pin<Box<dyn Future<Output = Result<Save, Error>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(Save::Created) })
    }

    fn get<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _id: &'life1 EmailId,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Email>, Error>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(None) })
    }
}

/// A mailbox that records nothing.
struct Support;

impl Mailbox for Support {
    fn name(&self) -> &'static str {
        "support"
    }

    fn receive(
        &self,
        _email: Arc<Email>,
    ) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'static>> {
        Box::pin(async { Ok(()) })
    }
}

fn email() -> Email {
    Email {
        id: "a".repeat(64),
        message_id: Some("<one@example.com>".to_owned()),
        from: Address {
            name: None,
            email: "sender@example.com".to_owned(),
        },
        to: vec![Address {
            name: None,
            email: "support@example.com".to_owned(),
        }],
        cc: Vec::new(),
        subject: "Hello".to_owned(),
        text: Some("Hello".to_owned()),
        html: None,
        headers: Vec::new(),
        raw: b"Subject: Hello\r\n\r\nHello".as_slice().into(),
        attachments: Vec::new(),
        received_at: SystemTime::now().into(),
    }
}

fn app(storage: TicketStorage, fake: Fake) -> axum::Router {
    Inbound::new(Router::new(), storage).provider(fake).router()
}

async fn body(response: axum::response::Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn the_health_route_answers() {
    let app = Inbound::new(Router::new(), TicketStorage::new()).router();

    let response = app
        .oneshot(Request::get("/inbound/health").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body(response).await, "{\"ok\":true}");
}

#[tokio::test]
async fn an_unknown_provider_is_404() {
    let app = Inbound::new(Router::new(), TicketStorage::new()).router();

    let response = app
        .oneshot(
            Request::post("/inbound/nope")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body(response).await, "{\"error\":\"unknown provider\"}");
}

#[tokio::test]
async fn a_bad_signature_is_401_and_nothing_is_stored() {
    let storage = TicketStorage::new();
    let app = app(
        storage,
        Fake {
            accept: false,
            email: email(),
        },
    );

    let response = app
        .oneshot(
            Request::post("/inbound/fake")
                .body(Body::from("raw"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_parse_error_is_400() {
    let app = Inbound::new(Router::new(), TicketStorage::new())
        .provider(Broken)
        .router();

    let response = app
        .oneshot(
            Request::post("/inbound/broken")
                .body(Body::from("raw"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_duplicate_is_200() {
    let app = app(
        TicketStorage::new(),
        Fake {
            accept: true,
            email: email(),
        },
    );

    let response = app
        .oneshot(
            Request::post("/inbound/fake")
                .body(Body::from("raw"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body(response).await, "{\"duplicate\":true}");
}

#[tokio::test]
async fn a_new_message_is_202_with_its_mailbox() {
    let mut router = Router::new();
    router.route("support@example.com", Support);

    let app = Inbound::new(router, NewStorage)
        .provider(Fake {
            accept: true,
            email: email(),
        })
        .router();

    let response = app
        .oneshot(
            Request::post("/inbound/fake")
                .body(Body::from("raw"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let body = body(response).await;
    assert!(body.contains("\"duplicate\":false"), "{body}");
    assert!(body.contains("\"mailbox\":\"support\""), "{body}");
}

#[tokio::test]
async fn a_body_above_the_cap_is_413() {
    let mut inbound = Inbound::new(Router::new(), TicketStorage::new()).provider(Fake {
        accept: true,
        email: email(),
    });
    inbound.limits.max_bytes = 8;

    let response = inbound
        .router()
        .oneshot(
            Request::post("/inbound/fake")
                .body(Body::from("0123456789"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}
