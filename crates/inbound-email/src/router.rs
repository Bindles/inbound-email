use std::sync::Arc;

use futures::future::BoxFuture;

use crate::pattern::Pattern;
use crate::{Email, Error};

/// One handler. A mailbox receives the parsed message once.
pub trait Mailbox: Send + Sync + 'static {
    /// The name the adapter reports as `mailbox`.
    fn name(&self) -> &'static str;

    /// Handle one message. An error is reported to the caller; the raw mail is
    /// already stored.
    fn receive(&self, email: Arc<Email>) -> BoxFuture<'static, Result<(), Error>>;
}

/// The mailbox that matches an email, and the recipient it matched.
pub struct Match<'a> {
    /// The handler.
    pub mailbox: &'a dyn Mailbox,
    /// The address that matched.
    pub recipient: String,
}

/// The result of a dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    /// The mailbox name.
    pub mailbox: &'static str,
    /// The address that matched.
    pub recipient: String,
}

struct Route {
    pattern: Pattern,
    mailbox: Arc<dyn Mailbox>,
}

impl Route {
    /// The first recipient of `email` that this route matches. `To` is checked
    /// before `Cc`.
    fn recipient(&self, email: &Email) -> Option<String> {
        email
            .to
            .iter()
            .chain(email.cc.iter())
            .find(|address| self.pattern.matches(&address.email))
            .map(|address| address.email.clone())
    }
}

/// Ordered mailbox routes. The most specific route wins; ties go to the
/// earlier registration.
///
/// ```ignore
/// let mut router = Router::new();
/// router.route("support@example.com", Support);
/// router.route("*@replies.example.com", Replies);
/// router.route("*", CatchAll);
/// ```
#[derive(Default)]
pub struct Router {
    routes: Vec<Route>,
}

impl Router {
    /// An empty router.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a route. Supported patterns, in specificity order:
    ///
    /// | Pattern | Matches | Score |
    /// |---|---|---|
    /// | `support@example.com` | that address | 3 |
    /// | `support+*@example.com` | `support+<tag>@example.com` | 2 |
    /// | `*@replies.example.com` | any local part on that domain | 1 |
    /// | `*` | anything | 0 |
    ///
    /// The domain ignores case; the local part does not.
    ///
    /// # Panics
    ///
    /// Panics when `pattern` is not one of the shapes above, so a bad route
    /// fails at startup instead of silently dropping mail.
    pub fn route(&mut self, pattern: &str, mailbox: impl Mailbox) -> &mut Self {
        let pattern = Pattern::parse(pattern)
            .unwrap_or_else(|| panic!("inbound-email: invalid route pattern {pattern:?}"));

        self.routes.push(Route {
            pattern,
            mailbox: Arc::new(mailbox),
        });

        self
    }

    /// The mailbox that would receive `email`, if any.
    pub fn matches(&self, email: &Email) -> Option<Match<'_>> {
        let mut best: Option<(u8, usize, String)> = None;

        for (index, route) in self.routes.iter().enumerate() {
            let Some(recipient) = route.recipient(email) else {
                continue;
            };

            let score = route.pattern.score();
            let better = match &best {
                None => true,
                Some((best_score, _, _)) => score > *best_score,
            };

            if better {
                best = Some((score, index, recipient));
            }
        }

        best.map(|(_, index, recipient)| Match {
            mailbox: self.routes[index].mailbox.as_ref(),
            recipient,
        })
    }

    /// Deliver `email` to its mailbox. `Ok(None)` means no route matched; the
    /// mail is still stored by the caller.
    pub async fn dispatch(&self, email: Arc<Email>) -> Result<Option<Delivery>, Error> {
        let Some(found) = self.matches(&email) else {
            return Ok(None);
        };

        let mailbox = found.mailbox.name();
        let recipient = found.recipient.clone();
        found.mailbox.receive(email).await?;

        Ok(Some(Delivery { mailbox, recipient }))
    }
}
