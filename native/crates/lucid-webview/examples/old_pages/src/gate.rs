// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which addresses one page view may load: the page itself, and the frames named when it was opened.

use lucid_webview::nav::{NavDecision, NavGate};

/// The gate of one page view. Every address passes once; everything else is refused.
pub struct PageGate {
    page: NavGate,
    frames: Vec<NavGate>,
}

impl PageGate {
    /// A gate for `page` and its `frames`, all on `engine` (an origin such as `http://127.0.0.1:7811`).
    pub fn new(engine: &str, page: &str, frames: &[String]) -> Result<Self, String> {
        let gate = |url: &str| {
            let rest = url.strip_prefix(engine).unwrap_or_default();
            if !rest.starts_with('/') {
                return Err("not an address of the engine".to_owned());
            }
            let g = NavGate::new();
            g.host_load(url);
            Ok(g)
        };
        Ok(Self {
            page: gate(page)?,
            frames: frames.iter().map(|f| gate(f)).collect::<Result<_, _>>()?,
        })
    }

    /// Whether the view may load `to`.
    pub fn navigate(&self, to: &str) -> bool {
        self.page.navigate(to) == NavDecision::Allow
            || self.frames.iter().any(|f| {
                let ok = f.navigate(to) == NavDecision::Allow;
                // No commit event comes for a frame, and the engine redirects none of them.
                f.committed();
                ok
            })
    }

    /// The page's document arrived: its own redirects are over.
    pub fn committed(&self) {
        self.page.committed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGINE: &str = "http://127.0.0.1:7811";

    fn gate() -> PageGate {
        let g = PageGate::new(
            ENGINE,
            "http://127.0.0.1:7811/a.html",
            &["http://127.0.0.1:7811/game.html".to_owned()],
        )
        .unwrap();
        assert!(g.navigate("http://127.0.0.1:7811/a.html"));
        g.committed();
        g
    }

    #[test]
    fn a_page_and_its_frame_load_once() {
        let g = gate();
        assert!(g.navigate("http://127.0.0.1:7811/game.html"));
        assert!(!g.navigate("http://127.0.0.1:7811/game.html"));
        assert!(!g.navigate("http://127.0.0.1:7811/a.html"));
    }

    #[test]
    fn nothing_else_loads() {
        let g = gate();
        assert!(g.navigate("http://127.0.0.1:7811/game.html"));
        for to in [
            "http://127.0.0.1:7811/",
            "http://127.0.0.1:7811/other.html",
            "http://localhost:7811/game.html",
            "https://example.com/",
            "file:///etc/hostname",
            "data:text/html,x",
            "about:blank",
        ] {
            assert!(!g.navigate(to), "{to}");
        }
    }

    #[test]
    fn a_page_outside_the_engine_is_refused_before_a_view_exists() {
        for url in [
            "https://example.com/",
            "http://127.0.0.1:78112/a.html",
            "http://127.0.0.1:7811.example.com/",
            "http://127.0.0.1:7811@example.com/",
        ] {
            assert!(PageGate::new(ENGINE, url, &[]).is_err(), "{url}");
            assert!(
                PageGate::new(ENGINE, "http://127.0.0.1:7811/", &[url.to_owned()]).is_err(),
                "{url}"
            );
        }
    }
}
