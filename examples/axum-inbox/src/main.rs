//! A small axum app that accepts inbound email from Postmark.
//!
//! Run it with `POSTMARK_USER` and `POSTMARK_PASS` set to the Basic-auth
//! credentials you configured in Postmark, then point the inbound webhook at
//! `http://127.0.0.1:3000/inbound/postmark`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use inbound_email::providers::Postmark;
use inbound_email::{Email, Error, Mailbox, MemoryStorage, Router};
use inbound_email_axum::Inbound;

/// A mailbox that prints the subject and keeps going.
struct Support;

impl Mailbox for Support {
    fn name(&self) -> &'static str {
        "support"
    }

    fn receive(
        &self,
        email: Arc<Email>,
    ) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'static>> {
        println!(
            "support: {:?} from {} ({} attachments)",
            email.subject,
            email.from.email,
            email.attachments.len()
        );

        Box::pin(async { Ok(()) })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut router = Router::new();
    router.route("support@example.com", Support);

    let user = std::env::var("POSTMARK_USER").unwrap_or_else(|_| "inbound".to_owned());
    let pass = std::env::var("POSTMARK_PASS").unwrap_or_else(|_| "change-me".to_owned());
    let app = Inbound::new(router, MemoryStorage::default())
        .provider(Postmark::basic(user, pass))
        .router();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    println!("inbound inbox on http://127.0.0.1:3000/inbound/postmark");

    axum::serve(listener, app).await?;
    Ok(())
}
