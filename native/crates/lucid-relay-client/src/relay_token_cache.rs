//! In-memory cache of the pushed relay auth token, expired early by a skew.

use crate::support::{Clock, system_clock};

pub struct RelayTokenCache {
    token: Option<String>,
    expires_at: i64,
    now: Clock,
    skew_ms: i64,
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

    pub fn present(&self) -> bool {
        self.get().is_some()
    }
}
