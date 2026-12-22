//! In-memory cache of the pushed relay auth token, expired early by a skew.

use crate::support::{Clock, system_clock};
use std::fmt;

/// Holds the relay auth token the app last pushed, so connects can attach it until it nears expiry.
pub struct RelayTokenCache {
    token: Option<String>,
    expires_at: i64,
    now: Clock,
    skew_ms: i64,
}

/// Redacts the token: debug output shows only whether one is cached.
impl fmt::Debug for RelayTokenCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelayTokenCache")
            .field("has_token", &self.token.is_some())
            .field("expires_at", &self.expires_at)
            .field("skew_ms", &self.skew_ms)
            .finish_non_exhaustive()
    }
}

impl RelayTokenCache {
    /// `skew_ms` defaults to 60 000; `now` to the system clock.
    pub fn new(now: Option<Clock>, skew_ms: Option<i64>) -> Self {
        Self {
            token: None,
            expires_at: 0,
            now: now.unwrap_or_else(system_clock),
            skew_ms: skew_ms.unwrap_or(60_000),
        }
    }

    /// An empty token or an expiry not after now clears the cache.
    pub fn set(&mut self, token: &str, expires_at: i64) {
        if token.is_empty() || expires_at <= (self.now)() {
            self.clear();
            return;
        }
        self.token = Some(token.to_string());
        self.expires_at = expires_at;
    }

    /// Forgets the token, so `get` returns `None` until the next `set`.
    pub fn clear(&mut self) {
        self.token = None;
        self.expires_at = 0;
    }

    /// The cached token while it has more than `skew_ms` left, else `None` (anonymous connect, fail-closed).
    pub fn get(&self) -> Option<String> {
        let t = self.token.as_ref()?;
        if self.expires_at - self.skew_ms <= (self.now)() {
            return None;
        }
        Some(t.clone())
    }

    /// Whether `get` would return a token right now.
    pub fn present(&self) -> bool {
        self.get().is_some()
    }
}
