// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The URL policy shared by the shell and the webview: what may go to the OS browser (`desktop/navigation_policy.ts`)
//! and what counts as a plugin loopback origin (`desktop/plugins/ports.ts`). URLs are parsed with the WHATWG parser of
//! the `url` crate, as `new URL()` does.

use url::Url;

/// Lowest loopback port a plugin may listen on.
pub const PLUGIN_PORT_MIN: u16 = 47100;
/// Highest loopback port a plugin may listen on.
pub const PLUGIN_PORT_MAX: u16 = 47899;

/// The OS opener accepts absolute HTTP(S) URLs, never local files or protocol handlers. Returns the canonical href,
/// or `None` for anything else (control characters, spaces, backslashes, embedded credentials, other schemes).
///
/// Quirk kept from the original: `http:///x` normalizes to `http://x/` and is accepted.
pub fn external_http_url(value: &str) -> Option<String> {
    if value
        .chars()
        .any(|c| c <= '\u{20}' || c == '\u{7f}' || c == '\\')
    {
        return None;
    }
    let head = value.get(..8).unwrap_or(value).to_ascii_lowercase();
    if !(head.starts_with("http://") || head.starts_with("https://")) {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let ok = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|h| !h.is_empty())
        && url.username().is_empty()
        && url.password().is_none();
    ok.then(|| url.into())
}

/// The plugin origin of `value` (http on `localhost` or `127.0.0.1`, a port in the plugin range), or `None`.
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

/// A plugin page moving within its own plugin origin. `from` is the frame's current URL.
pub fn plugin_self_navigation(from: &str, to: &str) -> bool {
    plugin_origin(from).is_some_and(|f| plugin_origin(to).is_some_and(|t| f == t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixture(text: &str) -> Value {
        serde_json::from_str(text).expect("fixture is JSON")
    }

    #[test]
    fn webview_golden() {
        let golden = fixture(include_str!("../../../fixtures/webview/navigation.json"));
        for case in golden["external_http_url"].as_array().expect("array") {
            let input = case[0].as_str().expect("input");
            assert_eq!(
                external_http_url(input).as_deref(),
                case[1].as_str(),
                "{input:?}"
            );
        }
        for case in golden["plugin_origin"].as_array().expect("array") {
            let input = case[0].as_str().expect("input");
            assert_eq!(
                plugin_origin(input).as_deref(),
                case[1].as_str(),
                "{input:?}"
            );
        }
        for case in golden["plugin_self_navigation"].as_array().expect("array") {
            let (a, b) = (case[0].as_str().expect("a"), case[1].as_str().expect("b"));
            assert_eq!(
                plugin_self_navigation(a, b),
                case[2].as_bool().expect("bool"),
                "{a} -> {b}"
            );
        }
    }

    #[test]
    fn shell_golden() {
        let urls = fixture(include_str!("../../../fixtures/lucid-shell/os/urls.json"));
        for row in urls.as_array().expect("array") {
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
        }
        let navs = fixture(include_str!(
            "../../../fixtures/lucid-shell/os/self_nav.json"
        ));
        for row in navs.as_array().expect("array") {
            let (from, to) = (
                row["from"].as_str().expect("from"),
                row["to"].as_str().expect("to"),
            );
            assert_eq!(
                plugin_self_navigation(from, to),
                row["allowed"],
                "{from} -> {to}"
            );
        }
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
}
