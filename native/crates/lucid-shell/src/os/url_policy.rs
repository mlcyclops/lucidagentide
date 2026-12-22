// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The open-external URL policy and the app window's navigation boundary (`desktop/navigation_policy.ts`), the plugin
//! loopback origin (`desktop/plugins/ports.ts`) and the Remote Spokes admin window's URL rules
//! (`desktop/admin_window.ts`). URLs are parsed with the WHATWG parser of the `url` crate, as `new URL()` does.

use url::Url;

/// Lowest port a plugin page may serve on.
pub const PLUGIN_PORT_MIN: u16 = 47100;
/// Highest port a plugin page may serve on.
pub const PLUGIN_PORT_MAX: u16 = 47899;

/// The OS opener accepts absolute HTTP(S) URLs, never local files or protocol handlers. Returns the canonical href,
/// or `None` for anything else (control characters, spaces, backslashes, embedded credentials, other schemes).
pub fn external_http_url(value: &str) -> Option<String> {
    if value
        .chars()
        .any(|c| c <= '\u{20}' || c == '\u{7f}' || c == '\\')
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let head = value.get(..8).unwrap_or(value).to_ascii_lowercase();
    if !(head.starts_with("http://") || head.starts_with("https://"))
        || !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.into())
}

/// The plugin origin of `url` (http on `localhost` or `127.0.0.1`, a port in the plugin range), or `None`.
pub fn plugin_origin(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    if u.scheme() != "http" || !matches!(u.host_str(), Some("localhost" | "127.0.0.1")) {
        return None;
    }
    // `Number(u.port)`: a default (empty) port is 0, outside the range.
    let port = u.port().unwrap_or(0);
    (PLUGIN_PORT_MIN..=PLUGIN_PORT_MAX)
        .contains(&port)
        .then(|| u.origin().ascii_serialization())
}

/// A subframe showing a plugin page navigating to the SAME plugin origin. `from` is the frame's current URL.
pub fn plugin_self_navigation(from: Option<&str>, to: &str) -> bool {
    from.and_then(plugin_origin)
        .is_some_and(|f| plugin_origin(to).as_deref() == Some(f.as_str()))
}

/// The app window's navigation boundary (`installAppNavigation`). Install on the app window only, never on the
/// intentionally navigable agent browser. Every decision is a pure answer; the caller prevents and opens.
#[derive(Debug, Clone)]
pub struct AppNavigation {
    origin: String,
    href: String,
    retry: StartupRetry,
}

/// Bookkeeping for the startup load retry.
#[derive(Debug, Clone, Copy, Default)]
struct StartupRetry {
    loaded: bool,
    pending: bool,
    retries: u32,
}

/// Chromium's `ERR_ABORTED`: an aborted navigation, never a startup failure.
pub const ERR_ABORTED: i32 = -3;
/// Startup load retries before the app gives up.
pub const MAX_STARTUP_RETRIES: u32 = 30;
/// Delay before a startup retry, in milliseconds.
pub const STARTUP_RETRY_DELAY_MS: u64 = 1000;

/// The app URL did not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadAppUrl(pub url::ParseError);

impl std::fmt::Display for BadAppUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "app URL does not parse: {}", self.0)
    }
}
impl std::error::Error for BadAppUrl {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

impl AppNavigation {
    /// The boundary for the app served at `app_url`.
    ///
    /// # Errors
    /// [`BadAppUrl`] when `app_url` does not parse (TS: `new URL` throws).
    pub fn new(app_url: &str) -> Result<Self, BadAppUrl> {
        let app = Url::parse(app_url).map_err(BadAppUrl)?;
        Ok(Self {
            origin: app.origin().ascii_serialization(),
            href: app.into(),
            retry: StartupRetry::default(),
        })
    }

    /// The URL to hand to the OS browser for a link leaving the app, or `None` (same origin or not http(s)).
    pub fn open_outside_app(&self, url: &str) -> Option<String> {
        let out = external_http_url(url)?;
        let origin = Url::parse(&out).ok()?.origin().ascii_serialization();
        (origin != self.origin).then_some(out)
    }

    /// `window.open`: always denied; returns the URL to open in the OS browser, if any.
    pub fn window_open(&self, url: &str) -> Option<String> {
        self.open_outside_app(url)
    }

    /// `will-navigate`: the navigation is ALWAYS prevented. Returns the URL to open in the OS browser, only when the
    /// app's main frame started it.
    pub fn will_navigate(&self, url: &str, initiator: Initiator) -> Option<String> {
        if initiator == Initiator::AppMainFrame {
            self.open_outside_app(url)
        } else {
            None
        }
    }

    /// `will-frame-navigate`: `true` lets it proceed. Only the host may assign a frame's src, except a plugin page
    /// moving within its own loopback origin.
    pub fn frame_navigation_allowed(
        frame: Frame,
        initiator: Initiator,
        frame_url: Option<&str>,
        url: &str,
    ) -> bool {
        frame == Frame::Main
            || initiator == Initiator::AppMainFrame
            || plugin_self_navigation(frame_url, url)
    }

    /// `will-redirect`: `true` lets it proceed. Only a subframe redirect the app's main frame started.
    pub fn redirect_allowed(frame: Frame, initiator: Initiator) -> bool {
        frame == Frame::Sub && initiator == Initiator::AppMainFrame
    }

    /// `dom-ready` or `did-finish-load`: the app is usable, no retry ever again.
    pub fn loaded(&mut self) {
        self.retry.loaded = true;
    }

    /// `did-fail-load`: `true` when the caller must schedule [`AppNavigation::retry_due`] after
    /// [`STARTUP_RETRY_DELAY_MS`]. Only a genuine main-frame startup failure of the app URL retries.
    pub fn load_failed(&mut self, code: i32, failed_url: &str, frame: Frame) -> bool {
        let r = &mut self.retry;
        if r.loaded
            || frame != Frame::Main
            || code == ERR_ABORTED
            || r.pending
            || r.retries >= MAX_STARTUP_RETRIES
            || external_http_url(failed_url).as_deref() != Some(self.href.as_str())
        {
            return false;
        }
        r.pending = true;
        r.retries += 1;
        true
    }

    /// The scheduled retry fired: the app URL to load now, or `None` when the app came up meanwhile. The caller still
    /// skips the load when the window is gone.
    pub fn retry_due(&mut self) -> Option<&str> {
        self.retry.pending = false;
        (!self.retry.loaded).then_some(self.href.as_str())
    }
}

/// Which frame an event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Frame {
    /// The window's top-level document.
    Main,
    /// A subframe (preview, plugin page).
    Sub,
}

/// Who started a navigation (`event.initiator === contents.mainFrame`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Initiator {
    /// The app's own main frame.
    AppMainFrame,
    /// Anything else (a subframe, a redirect from the network, no initiator).
    Other,
}

/// What the admin window does with a URL it is asked to open or navigate to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AdminNavigation {
    /// Same origin as the panel: stays in the window.
    Allow,
    /// An https page elsewhere: the system browser.
    External,
    /// Everything else.
    Deny,
}

/// `panel_origin` is [`plugin_origin`] of the panel URL. Same origin stays, https elsewhere goes out, the rest is
/// denied.
pub fn admin_navigation(panel_origin: &str, url: &str) -> AdminNavigation {
    if plugin_origin(url).as_deref() == Some(panel_origin) {
        return AdminNavigation::Allow;
    }
    match external_http_url(url) {
        Some(out) if out.starts_with("https:") => AdminNavigation::External,
        _ => AdminNavigation::Deny,
    }
}

/// What an Open does with the admin window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AdminOpenAction {
    /// The very URL is already shown: keep the page.
    Focus,
    /// Load the new URL (a fresh one-time `#bootstrap` secret).
    Load,
}

/// `current` is the window's URL, or "" for a window that loaded nothing.
pub fn admin_open_action(current: &str, next: &str) -> AdminOpenAction {
    if current == next {
        AdminOpenAction::Focus
    } else {
        AdminOpenAction::Load
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const APP: &str = "http://localhost:5319/";

    #[test]
    fn golden_urls() {
        let rows: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/os/urls.json"
        ))
        .expect("fixture");
        let fixture_app = AppNavigation::new("http://127.0.0.1:5319/").expect("app url");
        for row in rows.as_array().expect("array") {
            let input = row["input"].as_str().expect("input");
            assert_eq!(
                external_http_url(input).as_deref(),
                row["external"].as_str(),
                "external {input:?}"
            );
            assert_eq!(
                plugin_origin(input).as_deref(),
                row["plugin_origin"].as_str(),
                "plugin {input:?}"
            );
            let admin = match admin_navigation("http://localhost:47200", input) {
                AdminNavigation::Allow => "allow",
                AdminNavigation::External => "external",
                AdminNavigation::Deny => "deny",
            };
            assert_eq!(admin, row["admin"], "admin {input:?}");
            assert_eq!(
                fixture_app.open_outside_app(input).is_some(),
                row["open_outside_app"],
                "outside {input:?}"
            );
        }
    }

    #[test]
    fn golden_self_navigation() {
        let rows: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/os/self_nav.json"
        ))
        .expect("fixture");
        for row in rows.as_array().expect("array") {
            let (from, to) = (
                row["from"].as_str().expect("from"),
                row["to"].as_str().expect("to"),
            );
            assert_eq!(
                plugin_self_navigation(Some(from), to),
                row["allowed"],
                "{from} -> {to}"
            );
        }
        assert!(!plugin_self_navigation(None, "http://localhost:47200/"));
    }

    // navigation_policy.test.ts "accepts ordinary http(s) destinations and canonicalizes them"
    #[test]
    fn accepts_ordinary_http_destinations() {
        assert_eq!(
            external_http_url("http://example.com").as_deref(),
            Some("http://example.com/")
        );
    }

    // "refuses every non-web scheme" / "refuses embedded credentials, control characters, backslashes"
    #[test]
    fn refuses_non_web_and_credentials() {
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "lucid://auth?t=1",
            "https://user:pw@example.com/",
            "https:\\\\example.com",
            "   ",
        ] {
            assert_eq!(external_http_url(bad), None, "{bad}");
        }
    }

    // "an external link hands off to the OS browser instead of replacing the app"
    #[test]
    fn external_link_opens_outside() {
        let n = AppNavigation::new(APP).expect("app");
        assert_eq!(
            n.will_navigate(
                "https://aistudio.google.com/apikey",
                Initiator::AppMainFrame
            )
            .as_deref(),
            Some("https://aistudio.google.com/apikey")
        );
        assert_eq!(
            n.will_navigate("https://aistudio.google.com/apikey", Initiator::Other),
            None
        );
    }

    // "a same-origin document navigation is refused and NOT opened externally"
    #[test]
    fn same_origin_not_opened() {
        let n = AppNavigation::new(APP).expect("app");
        assert_eq!(
            n.will_navigate(
                "http://localhost:5319/api/preview/serve?path=x",
                Initiator::AppMainFrame
            ),
            None
        );
    }

    // "a top-frame redirect is stopped without an automatic OS handoff"
    #[test]
    fn top_frame_redirect_stopped() {
        assert!(!AppNavigation::redirect_allowed(
            Frame::Main,
            Initiator::AppMainFrame
        ));
        assert!(!AppNavigation::redirect_allowed(
            Frame::Sub,
            Initiator::Other
        ));
        assert!(AppNavigation::redirect_allowed(
            Frame::Sub,
            Initiator::AppMainFrame
        ));
    }

    // "window.open is denied, and only a real web URL reaches the OS"
    #[test]
    fn window_open_only_web() {
        let n = AppNavigation::new(APP).expect("app");
        assert!(
            n.window_open("https://docs.typesafe.ai/models.md")
                .is_some()
        );
        assert!(n.window_open("file:///c:/secrets.txt").is_none());
    }

    // "a sandboxed preview frame cannot navigate itself" and "P-PLUGINS.2"
    #[test]
    fn frame_navigation() {
        assert!(!AppNavigation::frame_navigation_allowed(
            Frame::Sub,
            Initiator::Other,
            None,
            "http://x/"
        ));
        assert!(AppNavigation::frame_navigation_allowed(
            Frame::Sub,
            Initiator::AppMainFrame,
            None,
            "http://x/"
        ));
        let plugin = Some("http://localhost:47200/home");
        assert!(AppNavigation::frame_navigation_allowed(
            Frame::Sub,
            Initiator::Other,
            plugin,
            "http://localhost:47200/settings"
        ));
        assert!(!AppNavigation::frame_navigation_allowed(
            Frame::Sub,
            Initiator::Other,
            plugin,
            "https://example.com/"
        ));
        assert!(!AppNavigation::frame_navigation_allowed(
            Frame::Sub,
            Initiator::Other,
            Some("http://localhost:5319/preview"),
            "http://localhost:5319/preview/next"
        ));
    }

    // "startup retry never restarts a running app" (all five cases)
    #[test]
    fn startup_retry() {
        let mut n = AppNavigation::new(APP).expect("app");
        n.loaded();
        assert!(!n.load_failed(-22, "https://aistudio.google.com/apikey", Frame::Sub));
        let mut n = AppNavigation::new(APP).expect("app");
        assert!(
            !n.load_failed(-22, APP, Frame::Sub),
            "subframe at cold start"
        );
        assert!(!n.load_failed(-3, APP, Frame::Main), "aborted");
        let mut late = AppNavigation::new(APP).expect("app");
        late.loaded();
        assert!(!late.load_failed(-105, APP, Frame::Main), "after load");
        assert!(n.load_failed(-102, APP, Frame::Main), "genuine failure");
        assert!(
            !n.load_failed(-102, APP, Frame::Main),
            "one pending at a time"
        );
        assert_eq!(n.retry_due(), Some(APP));
        assert!(n.load_failed(-102, APP, Frame::Main));
        n.loaded();
        assert_eq!(n.retry_due(), None, "abandoned once the app came up");
    }

    #[test]
    fn retry_cap() {
        let mut n = AppNavigation::new(APP).expect("app");
        for _ in 0..MAX_STARTUP_RETRIES {
            assert!(n.load_failed(-102, APP, Frame::Main));
            n.retry_due();
        }
        assert!(!n.load_failed(-102, APP, Frame::Main));
    }

    // admin_window.test.ts open action and navigation
    #[test]
    fn admin_rules() {
        assert_eq!(
            admin_open_action("", "http://localhost:47200/#b=1"),
            AdminOpenAction::Load
        );
        assert_eq!(
            admin_open_action("http://localhost:47200/#b=1", "http://localhost:47200/#b=1"),
            AdminOpenAction::Focus
        );
        assert_eq!(
            admin_open_action("http://localhost:47200/#b=1", "http://localhost:47200/#b=2"),
            AdminOpenAction::Load
        );
        assert_eq!(
            admin_navigation("http://localhost:47200", "http://127.0.0.1:47200/"),
            AdminNavigation::Deny
        );
        assert_eq!(
            admin_navigation("http://localhost:47200", "https://example.com/"),
            AdminNavigation::External
        );
    }
}
