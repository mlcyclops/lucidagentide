// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The content security policies of a view: our own page around the content, and the content.

use url::{Position, Url};

use crate::views::Source;

/// The scheme a view's documents come from. Each view has a store and a document of its own.
pub const SCHEME: &str = "lucid-preview";

/// Where [`SCHEME`] ends up: `WebView2` maps a scheme of its own to a loopback-only host name.
#[cfg(windows)]
pub const ORIGIN: &str = "http://lucid-preview.localhost";
/// Where [`SCHEME`] ends up.
#[cfg(not(windows))]
pub const ORIGIN: &str = "lucid-preview://localhost";

/// Our page around the content.
pub const FRAME_PAGE: &str = include_str!("frame.html");

/// [`FRAME_PAGE`] with the ticket its messages carry.
pub fn frame_page(ticket: &str) -> String {
    FRAME_PAGE.replace("__LUCID_TICKET__", ticket)
}

/// `PREVIEW_FRAME_CSP` (`desktop/preview_resolve.ts`): inline code runs, nothing reaches a network.
/// The `sandbox` at the end repeats the frame's attribute, so the document has an origin of its own
/// however it is loaded.
const PAGE_CSP: &str = "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' blob:; \
    style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; \
    worker-src blob:; connect-src 'none'; form-action 'none'; base-uri 'none'; \
    sandbox allow-scripts allow-forms allow-modals";

/// The type of the app's own document that plays one file of the engine in a `<video>` or `<audio>`.
pub const MEDIA_PAGE: &str = "text/html; profile=media-player";

/// The one script of a [`MEDIA_PAGE`]: the player holds the keyboard after a click in it, so Escape is told from there.
pub const MEDIA_SCRIPT: &str = "addEventListener('keydown',function(e){if(e.key==='Escape')parent.postMessage({__lucid:'media-escape'},'*')})";

/// What [`MEDIA_PAGE`] may do: load media from this machine, which is where the engine is. No code runs but
/// [`MEDIA_SCRIPT`], named by its hash; `allow-scripts` is for it and for the media controls of `WebKit`.
const MEDIA_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; \
    script-src 'sha256-n9N//Vft/nPiU+daiKZP/if5E2iMuPGnCH5fqaxIMw8='; \
    media-src http://127.0.0.1:* http://localhost:*; base-uri 'none'; form-action 'none'; \
    sandbox allow-scripts";

/// A PDF runs no code of ours or its own; the engine's viewer draws it.
const PDF_CSP: &str = "script-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'";

/// The policy of a document of this type.
pub fn content_csp(mime: &str) -> &'static str {
    if mime == "application/pdf" {
        PDF_CSP
    } else if mime == MEDIA_PAGE {
        MEDIA_CSP
    } else {
        PAGE_CSP
    }
}

/// What the frame may load for `source`: the view's own documents, or the one address.
pub fn frame_src(source: &Source) -> String {
    match source {
        Source::Document { .. } => ORIGIN.split_once("://localhost").map_or_else(
            || ORIGIN.to_owned(),
            // An origin of a scheme that is not the web's can only be named by its scheme.
            |(scheme, _)| format!("{scheme}:"),
        ),
        Source::Remote { url, .. } => Url::parse(url)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            // A policy names a path without its query, and `;` and `,` end the policy.
            .map_or_else(
                || "'none'".to_owned(),
                |u| {
                    u[..Position::AfterPath]
                        .replace(';', "%3B")
                        .replace(',', "%2C")
                },
            ),
        // Neither is in our page: one document is the engine's, the other window has none of ours.
        Source::Window(_) | Source::Agent(_) => "'none'".to_owned(),
    }
}

/// The policy of our own page, which holds one frame limited to `frame_src`.
pub fn own_csp(frame_src: &str) -> String {
    format!(
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
         frame-src {frame_src}; base-uri 'none'; form-action 'none'"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(url: &str) -> String {
        frame_src(&Source::Remote {
            url: url.into(),
            sandbox: "",
        })
    }

    #[test]
    fn everything_our_page_says_carries_the_ticket() {
        let page = frame_page("K-1");
        assert!(page.contains("var ticket='K-1';"));
        // One way out, and it adds the ticket.
        assert_eq!(page.matches("ipc.postMessage").count(), 1);
    }

    #[test]
    fn the_media_page_loads_media_from_this_machine_and_runs_no_code_of_its_own() {
        let csp = content_csp(MEDIA_PAGE);
        assert!(csp.contains("default-src 'none';"), "{csp}");
        assert!(csp.contains("media-src http://127.0.0.1:*"), "{csp}");
        for part in ["connect-src", "allow-same-origin", "'unsafe-eval'"] {
            assert!(!csp.contains(part), "{part}: {csp}");
        }
        // The only script that runs is the one the hash names.
        let hash = {
            use base64::Engine as _;
            use sha2::Digest as _;
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(MEDIA_SCRIPT))
        };
        assert!(
            csp.contains(&format!("script-src 'sha256-{hash}';")),
            "{csp}"
        );
    }

    #[test]
    fn a_page_reaches_no_network_and_has_an_origin_of_its_own() {
        let csp = content_csp("text/html");
        for part in [
            "default-src 'none'",
            "connect-src 'none'",
            "form-action 'none'",
        ] {
            assert!(csp.contains(part), "{csp}");
        }
        assert!(csp.contains("sandbox allow-scripts allow-forms allow-modals"));
        assert!(!csp.contains("allow-same-origin") && !csp.contains("http"));
        assert_eq!(csp, content_csp("image/svg+xml"));
        assert!(content_csp("application/pdf").contains("script-src 'none'"));
    }

    #[test]
    fn the_frame_loads_the_one_address_and_nothing_can_widen_that() {
        assert_eq!(
            remote("https://example.com/a/b?token=1#x"),
            "https://example.com/a/b"
        );
        assert_eq!(
            remote("https://example.com/a;script-src *"),
            "https://example.com/a%3Bscript-src%20*"
        );
        assert_eq!(
            remote("https://example.com/a,b"),
            "https://example.com/a%2Cb"
        );
        assert_eq!(remote("javascript:alert(1)"), "'none'");
        assert_eq!(remote("not an address"), "'none'");
        assert!(own_csp("'none'").contains("frame-src 'none';"));
    }
}
