// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Navigation policy, ported from `desktop/navigation_policy.ts` and `desktop/plugins/ports.ts`.

use url::Url;

/// Lowest loopback port a plugin may listen on (`PLUGIN_PORT_MIN`).
pub const PLUGIN_PORT_MIN: u16 = 47100;
/// Highest loopback port a plugin may listen on (`PLUGIN_PORT_MAX`).
pub const PLUGIN_PORT_MAX: u16 = 47899;

/// `externalHttpUrl`: the normalized href of an absolute http(s) URL with a host and no
/// credentials, else `None`. Rejects control characters, spaces and backslashes before parsing.
///
/// Quirk kept from the original: `http:///x` normalizes to `http://x/` and is accepted.
pub fn external_http_url(value: &str) -> Option<String> {
    if value
        .chars()
        .any(|c| c <= '\u{20}' || c == '\u{7f}' || c == '\\')
    {
        return None;
    }
    let lower = value.get(..8).unwrap_or(value).to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let ok = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|h| !h.is_empty())
        && url.username().is_empty()
        && url.password().is_none();
    ok.then(|| url.into())
}

/// `pluginOrigin`: the origin of an `http` URL on `localhost` or `127.0.0.1` whose port
/// is in the plugin range, else `None`.
pub fn plugin_origin(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if url.scheme() != "http" || !matches!(url.host_str(), Some("localhost" | "127.0.0.1")) {
        return None;
    }
    // `Number(u.port)` is 0 for the default port, which is outside the range.
    let port = url.port().unwrap_or(0);
    (PLUGIN_PORT_MIN..=PLUGIN_PORT_MAX)
        .contains(&port)
        .then(|| url.origin().ascii_serialization())
}

/// `pluginSelfNavigation`: a plugin page moving within its own plugin origin.
pub fn plugin_self_navigation(from: &str, to: &str) -> bool {
    plugin_origin(from).is_some_and(|f| plugin_origin(to).is_some_and(|t| f == t))
}

/// What a host does with one navigation or new-window request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NavDecision {
    /// Let the view load it.
    Allow,
    /// Cancel it; nothing else happens.
    Block,
    /// Cancel it and hand this http(s) URL to the OS browser.
    OpenExternal(String),
}

#[derive(Debug, Default)]
struct GateState {
    /// The URL the host is about to load (normalized), allowed exactly once.
    expected: Option<String>,
    /// The URL the view last navigated to with permission.
    current: String,
    /// Origin of a host load that has been allowed but not yet committed. Server redirects
    /// within it pass, as Electron's `will-redirect` lets a host-initiated load redirect.
    in_flight: Option<String>,
}

/// Per-view navigation gate, the native form of `will-frame-navigate` in
/// `installAppNavigation`: only the host assigns a view's URL ([`NavGate::host_load`]);
/// every navigation the page starts is blocked, except a plugin page moving within its own
/// plugin origin when [`NavGate::with_plugin_self_navigation`] is set. Fail-closed.
///
/// `wry` sends the host's own loads through the same navigation handler as page-initiated
/// ones, so the host announces each load first; nothing else tells them apart.
#[derive(Debug, Default)]
pub struct NavGate {
    plugin_self_navigation: bool,
    open_outside: Option<String>,
    state: std::sync::Mutex<GateState>,
}

impl NavGate {
    /// A gate that blocks everything the page starts.
    pub fn new() -> Self {
        Self::default()
    }

    /// Also allow a plugin page to navigate within its own plugin origin (P-PLUGINS.2).
    #[must_use]
    pub fn with_plugin_self_navigation(mut self) -> Self {
        self.plugin_self_navigation = true;
        self
    }

    /// Send `window.open` requests for http(s) URLs outside `app_origin` to the OS browser, as
    /// `openOutsideApp` does. Set it only on views whose sandbox allows popups. Page-initiated
    /// navigations are never sent outside: that would turn a script's `location.href` into
    /// egress with no user action.
    #[must_use]
    pub fn with_open_outside(mut self, app_origin: impl Into<String>) -> Self {
        self.open_outside = Some(app_origin.into());
        self
    }

    /// Record that the host is about to load `url` (a new src, or a reload of the current
    /// URL). The next navigation to exactly that URL is allowed.
    pub fn host_load(&self, url: &str) {
        let normalized = Url::parse(url).map_or_else(|_| url.to_owned(), String::from);
        self.state().expected = Some(normalized);
    }

    /// Decide one navigation of the view to `to`.
    pub fn navigate(&self, to: &str) -> NavDecision {
        let mut st = self.state();
        let parsed = Url::parse(to).ok();
        // Opaque origins (file:, data:) all serialize as "null", so they never match.
        let origin = parsed
            .as_ref()
            .map(Url::origin)
            .filter(url::Origin::is_tuple)
            .map(|o| o.ascii_serialization());
        let normalized = parsed.map_or_else(|| to.to_owned(), String::from);
        let allowed = if st.expected.as_deref() == Some(normalized.as_str()) {
            st.expected = None;
            st.in_flight = origin;
            true
        } else if st.in_flight.is_some() && st.in_flight == origin {
            // A same-origin server redirect of the announced load (`/` -> `/login`).
            // Cross-origin redirects stay blocked: nothing tells them apart from a
            // navigation the old document starts while the load is in flight.
            true
        } else {
            self.plugin_self_navigation && plugin_self_navigation(&st.current, to)
        };
        if allowed {
            st.current = normalized;
            return NavDecision::Allow;
        }
        NavDecision::Block
    }

    /// The view committed a document (wry `PageLoadEvent::Started`, which `WebKitGTK` sends on
    /// commit). Ends the redirect window of the last host load.
    pub fn committed(&self) {
        self.state().in_flight = None;
    }

    /// Decide a `window.open` or `target=_blank` request: never a new view.
    pub fn new_window(&self, to: &str) -> NavDecision {
        match (external_http_url(to), &self.open_outside) {
            (Some(url), Some(app))
                if Url::parse(&url).is_ok_and(|u| u.origin().ascii_serialization() != *app) =>
            {
                NavDecision::OpenExternal(url)
            }
            _ => NavDecision::Block,
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, GateState> {
        // A poisoned lock only means a panic elsewhere; the state is two strings and stays valid.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("../../../fixtures/webview/navigation.json"))
            .expect("fixture is JSON")
    }

    fn opt(v: &Value) -> Option<String> {
        v.as_str().map(str::to_owned)
    }

    #[test]
    fn external_http_url_matches_typescript() {
        for case in golden()["external_http_url"].as_array().expect("array") {
            let input = case[0].as_str().expect("input");
            assert_eq!(external_http_url(input), opt(&case[1]), "{input:?}");
        }
    }

    #[test]
    fn plugin_origin_matches_typescript() {
        for case in golden()["plugin_origin"].as_array().expect("array") {
            let input = case[0].as_str().expect("input");
            assert_eq!(plugin_origin(input), opt(&case[1]), "{input:?}");
        }
    }

    #[test]
    fn plugin_self_navigation_matches_typescript() {
        for case in golden()["plugin_self_navigation"]
            .as_array()
            .expect("array")
        {
            let (a, b) = (case[0].as_str().expect("a"), case[1].as_str().expect("b"));
            assert_eq!(
                plugin_self_navigation(a, b),
                case[2].as_bool().expect("bool"),
                "{a} -> {b}"
            );
        }
    }

    #[test]
    fn only_host_loads_pass() {
        let g = NavGate::new();
        assert_eq!(
            g.navigate("http://127.0.0.1:3000/x"),
            NavDecision::Block,
            "nothing announced"
        );
        g.host_load("http://127.0.0.1:3000/x");
        assert_eq!(g.navigate("http://127.0.0.1:3000/x"), NavDecision::Allow);
        g.committed();
        // Same-origin page-initiated navigation is blocked, as will-frame-navigate does.
        assert_eq!(g.navigate("http://127.0.0.1:3000/y"), NavDecision::Block);
        assert_eq!(
            g.navigate("http://127.0.0.1:3000/x"),
            NavDecision::Block,
            "token is single use"
        );
        assert_eq!(g.navigate("file:///etc/passwd"), NavDecision::Block);
        assert_eq!(g.new_window("http://127.0.0.1:3000/x"), NavDecision::Block);
    }

    #[test]
    fn host_load_matches_normalized_url() {
        let g = NavGate::new();
        g.host_load("HTTP://127.0.0.1:3000");
        assert_eq!(g.navigate("http://127.0.0.1:3000/"), NavDecision::Allow);
    }

    #[test]
    fn only_new_windows_open_outside() {
        let g = NavGate::new().with_open_outside("http://127.0.0.1:3000");
        assert_eq!(
            g.new_window("https://example.com"),
            NavDecision::OpenExternal("https://example.com/".into())
        );
        // A page script setting location.href must not reach the OS browser.
        assert_eq!(g.navigate("https://example.com/?leak"), NavDecision::Block);
        assert_eq!(g.new_window("http://127.0.0.1:3000/z"), NavDecision::Block);
        assert_eq!(g.new_window("javascript:alert(1)"), NavDecision::Block);
    }

    #[test]
    fn host_load_may_redirect_within_its_origin_until_commit() {
        let g = NavGate::new();
        g.host_load("http://127.0.0.1:3000/");
        assert_eq!(g.navigate("http://127.0.0.1:3000/"), NavDecision::Allow);
        assert_eq!(
            g.navigate("http://127.0.0.1:3000/login"),
            NavDecision::Allow
        );
        assert_eq!(g.navigate("https://example.com/"), NavDecision::Block);
        g.committed();
        assert_eq!(
            g.navigate("http://127.0.0.1:3000/other"),
            NavDecision::Block
        );

        g.host_load("file:///tmp/a.html");
        assert_eq!(g.navigate("file:///tmp/a.html"), NavDecision::Allow);
        assert_eq!(g.navigate("file:///etc/passwd"), NavDecision::Block);
    }

    #[test]
    fn plugin_views_stay_on_their_origin() {
        let g = NavGate::new().with_plugin_self_navigation();
        g.host_load("http://127.0.0.1:47100/");
        assert_eq!(g.navigate("http://127.0.0.1:47100/"), NavDecision::Allow);
        assert_eq!(g.navigate("http://127.0.0.1:47100/b"), NavDecision::Allow);
        assert_eq!(g.navigate("http://127.0.0.1:47101/"), NavDecision::Block);
        assert_eq!(g.navigate("https://example.com/"), NavDecision::Block);
    }
}
