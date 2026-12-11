//! Offline consent state. This module does not provide a network capability.
use std::time::{Duration, Instant};
use url::Url;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub tab: u64,
    pub run: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PolicyError {
    InvalidDestination,
    Expired,
    Cancelled,
    Mismatch,
    AlreadyUsed,
}

/// A validated HTTPS URL, with the fragment removed before it can be approved.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Destination(Url);

impl Destination {
    pub fn parse(value: &str) -> Result<Self, PolicyError> {
        if value.len() > 8 * 1024 || value.chars().any(char::is_control) {
            return Err(PolicyError::InvalidDestination);
        }
        let mut url = Url::parse(value).map_err(|_| PolicyError::InvalidDestination)?;
        if url.scheme() != "https"
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(PolicyError::InvalidDestination);
        }
        url.set_fragment(None);
        if url.as_str().len() > 8 * 1024 {
            return Err(PolicyError::InvalidDestination);
        }
        Ok(Self(url))
    }

    pub(crate) fn url(&self) -> &Url {
        &self.0
    }

    /// Includes the query: trusted UI must show this exact value before approval.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// One-use, scoped consent. Only trusted host code may create an approval.
pub struct Approval {
    destination: Destination,
    scope: Scope,
    deadline: Instant,
    state: State,
}

#[derive(PartialEq, Eq)]
enum State {
    Pending,
    Cancelled,
    Used,
}

impl Approval {
    pub fn new(
        destination: Destination,
        scope: Scope,
        ttl: Duration,
        now: Instant,
    ) -> Option<Self> {
        Some(Self {
            destination,
            scope,
            deadline: now.checked_add(ttl)?,
            state: State::Pending,
        })
    }

    pub fn cancel(&mut self) {
        self.state = State::Cancelled;
    }

    /// Call immediately before dispatch. A failed scope or destination check does not
    /// consume a pending grant; cancellation and expiry always prevent its use.
    pub fn consume(
        &mut self,
        destination: &Destination,
        scope: Scope,
        now: Instant,
    ) -> Result<(), PolicyError> {
        self.check(destination, scope, now)?;
        self.state = State::Used;
        Ok(())
    }

    pub(crate) fn check(
        &self,
        destination: &Destination,
        scope: Scope,
        now: Instant,
    ) -> Result<(), PolicyError> {
        match self.state {
            State::Cancelled => return Err(PolicyError::Cancelled),
            State::Used => return Err(PolicyError::AlreadyUsed),
            State::Pending => {}
        }
        if now >= self.deadline {
            return Err(PolicyError::Expired);
        }
        if self.scope != scope || &self.destination != destination {
            return Err(PolicyError::Mismatch);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dest(s: &str) -> Destination {
        Destination::parse(s).unwrap()
    }
    fn scope() -> Scope {
        Scope {
            tab: 1,
            run: Some(2),
        }
    }

    #[test]
    fn exact_scope_query_and_single_use() {
        let now = Instant::now();
        let url = dest("https://example.com/path?q=one#local");
        assert_eq!(url.as_str(), "https://example.com/path?q=one");
        let mut grant = Approval::new(url.clone(), scope(), Duration::from_secs(1), now).unwrap();
        assert_eq!(
            grant.consume(&dest("https://example.com/path?q=two"), scope(), now),
            Err(PolicyError::Mismatch)
        );
        assert_eq!(
            grant.consume(&url, Scope { tab: 1, run: None }, now),
            Err(PolicyError::Mismatch)
        );
        assert_eq!(
            grant.consume(
                &url,
                Scope {
                    tab: 2,
                    run: Some(2)
                },
                now
            ),
            Err(PolicyError::Mismatch)
        );
        assert_eq!(grant.consume(&url, scope(), now), Ok(()));
        assert_eq!(
            grant.consume(&url, scope(), now),
            Err(PolicyError::AlreadyUsed)
        );
    }

    #[test]
    fn cancelled_and_expired_grants_cannot_dispatch() {
        let now = Instant::now();
        let url = dest("https://example.com/");
        let mut expired = Approval::new(url.clone(), scope(), Duration::from_secs(1), now).unwrap();
        assert_eq!(
            expired.consume(&url, scope(), now + Duration::from_secs(1)),
            Err(PolicyError::Expired)
        );
        let mut cancelled =
            Approval::new(url.clone(), scope(), Duration::from_secs(1), now).unwrap();
        cancelled.cancel();
        assert_eq!(
            cancelled.consume(&url, scope(), now),
            Err(PolicyError::Cancelled)
        );
    }

    #[test]
    fn rejects_credentials_and_non_https() {
        for url in [
            "http://example.com",
            "https://user@example.com",
            "https://user:pass@example.com",
            "file:///x",
            "not a url",
        ] {
            assert_eq!(
                Destination::parse(url),
                Err(PolicyError::InvalidDestination)
            );
        }
    }
}
