//! Recipient patterns. Card E2 owns this file.

/// One pattern added by [`Router::route`](crate::Router::route).
///
/// Specificity, highest first: exact address, plus tag, domain, catch-all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pattern {
    /// `support@example.com`
    Exact { local: String, domain: String },
    /// `support+*@example.com`
    Plus { local: String, domain: String },
    /// `*@replies.example.com`
    Domain(String),
    /// `*`
    Any,
}

impl Pattern {
    /// Read one pattern. `None` means the pattern is not supported.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();

        if raw == "*" {
            return Some(Self::Any);
        }

        let (local, domain) = raw.rsplit_once('@')?;
        if local.is_empty() || domain.is_empty() || domain.contains('*') {
            return None;
        }

        if local == "*" {
            return Some(Self::Domain(domain.to_owned()));
        }

        if let Some(base) = local.strip_suffix("+*") {
            if base.is_empty() || base.contains('*') {
                return None;
            }

            return Some(Self::Plus {
                local: base.to_owned(),
                domain: domain.to_owned(),
            });
        }

        if local.contains('*') {
            return None;
        }

        Some(Self::Exact {
            local: local.to_owned(),
            domain: domain.to_owned(),
        })
    }

    /// The specificity of this pattern: 3, 2, 1 or 0.
    pub(crate) fn score(&self) -> u8 {
        match self {
            Self::Exact { .. } => 3,
            Self::Plus { .. } => 2,
            Self::Domain(_) => 1,
            Self::Any => 0,
        }
    }

    /// Does `address` match? The domain ignores case; the local part does not.
    pub(crate) fn matches(&self, address: &str) -> bool {
        let Some((local, domain)) = address.rsplit_once('@') else {
            return false;
        };

        if local.is_empty() || domain.is_empty() {
            return false;
        }

        match self {
            Self::Exact {
                local: want,
                domain: want_domain,
            } => local == want && domain.eq_ignore_ascii_case(want_domain),
            Self::Plus {
                local: want,
                domain: want_domain,
            } => {
                domain.eq_ignore_ascii_case(want_domain)
                    && local
                        .strip_prefix(want.as_str())
                        .and_then(|rest| rest.strip_prefix('+'))
                        .is_some_and(|tag| !tag.is_empty())
            }
            Self::Domain(want_domain) => domain.eq_ignore_ascii_case(want_domain),
            Self::Any => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_shape_parses_with_its_score() {
        assert_eq!(Pattern::parse("*").unwrap().score(), 0);
        assert_eq!(Pattern::parse("*@a.test").unwrap().score(), 1);
        assert_eq!(Pattern::parse("support+*@a.test").unwrap().score(), 2);
        assert_eq!(Pattern::parse("support@a.test").unwrap().score(), 3);
    }

    #[test]
    fn unsupported_shapes_are_rejected() {
        for raw in [
            "",
            "@",
            "support@",
            "@a.test",
            "a@*",
            "*+x@a.test",
            "a*b@a.test",
        ] {
            assert!(Pattern::parse(raw).is_none(), "{raw:?} was accepted");
        }
    }
}
