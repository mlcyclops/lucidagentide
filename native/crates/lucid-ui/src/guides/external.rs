// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A link clicked inside a previewed guide (`desktop/renderer/app.ts`, the
//! `preview-external-link` listener; the guides' external-link rows such as PLAY-780, PLAY-791,
//! PLAY-820 and PLAY-832). The page can only ask: the user confirms before anything opens.

use lucid_base::url_policy;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use lucid_webview::message::LucidMessage;

/// A link the user is asked to confirm.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct LinkRequest {
    /// The validated, normalized URL to open after confirmation.
    pub url: String,
    /// The question to show.
    pub toast: ToastOpts,
}

/// The confirmation for a `preview-external-link` message from the preview frame, or `None` for
/// any other message and for a URL that `externalHttpUrl` refuses. The message is untrusted.
pub fn link_request(msg: &LucidMessage) -> Option<LinkRequest> {
    if msg.kind != "preview-external-link" {
        return None;
    }
    let url = url_policy::external_http_url(msg.fields.get("url")?.as_str()?)?;
    let mut toast = ToastOpts::new("Open this preview link in your browser?", url.clone());
    toast = toast.tone(ToastTone::Info);
    toast.meta =
        Some("The external site receives your visit. LUCID and your draft stay open.".into());
    Some(LinkRequest { url, toast })
}

#[cfg(test)]
mod tests {
    use lucid_ui_kit::widgets::ToastTone;
    use lucid_webview::message::parse;

    use super::{LinkRequest, link_request};

    fn request(body: &str) -> Option<LinkRequest> {
        link_request(&parse(body).expect("a __lucid message"))
    }

    fn link(url: &str) -> Option<LinkRequest> {
        request(&format!(
            r#"{{"__lucid":"preview-external-link","url":{}}}"#,
            serde_json::Value::from(url)
        ))
    }

    #[test]
    fn an_http_link_asks_first() {
        let r = link("https://console.x.ai").expect("accepted");
        assert_eq!(r.url, "https://console.x.ai/");
        assert_eq!(r.toast.title, "Open this preview link in your browser?");
        assert_eq!(r.toast.desc, "https://console.x.ai/");
        assert_eq!(
            r.toast.meta.as_deref(),
            Some("The external site receives your visit. LUCID and your draft stay open.")
        );
        assert_eq!(r.toast.tone, ToastTone::Info);
        assert_eq!(r.toast.timeout_ms, None);
    }

    #[test]
    fn refused_urls_give_nothing() {
        for url in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://user:pw@example.com/",
            "https://exa mple.com/",
            "https:\\\\example.com",
            "/api/guides",
        ] {
            assert_eq!(link(url), None, "{url:?}");
        }
    }

    #[test]
    fn other_messages_give_nothing() {
        for body in [
            r#"{"__lucid":"preview-health","url":"https://x.ai"}"#,
            r#"{"__lucid":"preview-external-link"}"#,
            r#"{"__lucid":"preview-external-link","url":7}"#,
        ] {
            assert_eq!(request(body), None, "{body}");
        }
    }
}
