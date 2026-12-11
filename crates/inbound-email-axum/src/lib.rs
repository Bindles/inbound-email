//! axum webhook router for [`inbound_email`].
//!
//! ```ignore
//! use inbound_email::{MemoryStorage, Router};
//! use inbound_email_axum::Inbound;
//! use inbound_email::providers::Postmark;
//!
//! let inbound = Inbound::new(Router::new(), MemoryStorage::default())
//!     .provider(Postmark::new("token"));
//! let app = inbound.router();   // POST /inbound/{provider}, GET /inbound/health
//! ```
//!
//! The handler checks the body cap first (`413`), then finds the provider
//! (`404`), verifies the signature (`401`), parses on a blocking thread
//! (`400`), stores the raw mail (a duplicate is `200`), and dispatches to a
//! mailbox (`202`). Raw bodies and tokens are never logged.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use inbound_email::providers::Provider;
use inbound_email::{Error, Limits, Router, Save, Storage};

/// The webhook router and the services it uses.
pub struct Inbound {
    /// Mailbox routes.
    pub router: Arc<Router>,
    /// Where raw mail is kept.
    pub storage: Arc<dyn Storage>,
    /// Caps applied to every request.
    pub limits: Limits,
    /// Registered providers, by path segment.
    providers: HashMap<&'static str, Arc<dyn Provider>>,
}

impl Inbound {
    /// Serve `router`, keeping mail in `storage`.
    pub fn new(router: Router, storage: impl Storage + 'static) -> Self {
        Self {
            router: Arc::new(router),
            storage: Arc::new(storage),
            limits: Limits::default(),
            providers: HashMap::new(),
        }
    }

    /// Accept one more provider. A later provider with the same name wins.
    pub fn provider(mut self, provider: impl Provider + 'static) -> Self {
        self.providers.insert(provider.name(), Arc::new(provider));
        self
    }

    /// `POST /inbound/{provider}` and `GET /inbound/health`.
    pub fn router(self) -> axum::Router {
        let limit = self.limits.max_bytes;

        axum::Router::new()
            .route("/inbound/health", get(health))
            .route("/inbound/{provider}", post(receive))
            .layer(DefaultBodyLimit::max(limit))
            .with_state(Arc::new(self))
    }
}

async fn health() -> Response {
    json(StatusCode::OK, "{\"ok\":true}".to_owned())
}

async fn receive(
    State(inbound): State<Arc<Inbound>>,
    Path(name): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if body.len() > inbound.limits.max_bytes {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "too large");
    }

    let Some(provider) = inbound.providers.get(name.as_str()).cloned() else {
        return error(StatusCode::NOT_FOUND, "unknown provider");
    };

    if let Err(failure) = provider.verify(&headers, &body, &inbound.limits) {
        return error(status_for(&failure), message_for(&failure));
    }

    let parse_headers = headers.clone();
    let parse_body = body.clone();
    let parsed =
        tokio::task::spawn_blocking(move || provider.parse(&parse_headers, &parse_body)).await;

    let email = match parsed {
        Ok(Ok(email)) => email,
        Ok(Err(failure)) => return error(status_for(&failure), message_for(&failure)),
        Err(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, "server error"),
    };

    if email.attachments.len() > inbound.limits.max_attachments {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "too many attachments");
    }

    match inbound.storage.save(&email).await {
        Ok(Save::Created) => {}
        Ok(Save::Duplicate) => return json(StatusCode::OK, "{\"duplicate\":true}".to_owned()),
        Err(failure) => return error(status_for(&failure), message_for(&failure)),
    }

    let id = email.id.clone();
    let delivered = inbound.router.dispatch(Arc::new(email)).await;

    match delivered {
        Ok(delivery) => {
            let mailbox = match delivery {
                Some(delivery) => format!("\"{}\"", escape(delivery.mailbox)),
                None => "null".to_owned(),
            };

            json(
                StatusCode::ACCEPTED,
                format!("{{\"id\":\"{id}\",\"duplicate\":false,\"mailbox\":{mailbox}}}"),
            )
        }
        Err(failure) => error(status_for(&failure), message_for(&failure)),
    }
}

/// Map a failure to the status the spec fixes.
fn status_for(failure: &Error) -> StatusCode {
    match failure {
        Error::Signature | Error::Stale | Error::Replay => StatusCode::UNAUTHORIZED,
        Error::TooLarge | Error::TooManyAttachments => StatusCode::PAYLOAD_TOO_LARGE,
        Error::NoRecipient | Error::Parse(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// A short public message. Internal details stay out of the response.
fn message_for(failure: &Error) -> &'static str {
    match status_for(failure) {
        StatusCode::UNAUTHORIZED => "unauthorized",
        StatusCode::PAYLOAD_TOO_LARGE => "too large",
        StatusCode::BAD_REQUEST => "invalid message",
        _ => "server error",
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    json(status, format!("{{\"error\":\"{message}\"}}"))
}

/// A JSON response without a serde dependency.
fn json(status: StatusCode, body: String) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// Escape a string for a JSON string literal.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());

    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }

    out
}
