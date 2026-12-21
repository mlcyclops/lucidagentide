//! Fetch one public web page as text, fail-closed. Resolver and transport are injected.

use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UrlFetchDefaults {
    pub max_bytes: usize,
    pub timeout_ms: u64,
    pub redirects: u32,
}

pub const URL_FETCH_DEFAULTS: UrlFetchDefaults = UrlFetchDefaults {
    max_bytes: 2 * 1024 * 1024,
    timeout_ms: 15_000,
    redirects: 3,
};

#[derive(Debug, Clone, Default)]
pub struct SafeFetchOptions {
    /// Default: `URL_FETCH_DEFAULTS.max_bytes`.
    pub max_bytes: Option<usize>,
    /// Default: `URL_FETCH_DEFAULTS.timeout_ms`.
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafeFetchResult {
    Page {
        text: String,
        title: String,
        final_url: String,
    },
    Refused {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlText {
    pub text: String,
    pub title: String,
}

/// Every address `host` resolves to; `Err` means the lookup failed.
pub trait Resolver {
    fn resolve(&self, host: &str) -> Result<Vec<String>, String>;
}

/// One GET. `headers` are (lowercase name, value) pairs and include `host`, `accept`, `user-agent`.
#[derive(Debug, Clone)]
pub struct Request {
    pub headers: Vec<(String, String)>,
    /// TLS server name and certificate name to verify (the real host); `None` for http and IP literals.
    pub tls_server_name: Option<String>,
    /// The whole fetch is over at this instant; a transport must give up by then.
    pub deadline: Instant,
}

/// Response header names are lowercase. `body` yields chunks.
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Iterator<Item = Vec<u8>>>,
}

pub trait Transport {
    fn get(&self, url: &str, req: &Request) -> Result<Response, String>;
}

/// Why an address may not be fetched, or `None` for a public one.
pub fn blocked_address(_ip: &str) -> Option<&'static str> {
    todo!()
}

pub fn html_to_text(_html: &str) -> HtmlText {
    todo!()
}

/// Never panics: every refusal and failure is a one-line reason.
pub fn safe_fetch_text(
    _url: &str,
    _options: &SafeFetchOptions,
    _resolver: &dyn Resolver,
    _transport: &dyn Transport,
) -> SafeFetchResult {
    todo!()
}
