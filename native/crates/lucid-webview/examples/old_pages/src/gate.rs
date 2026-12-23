// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which addresses the old window may load: itself, once, and what its own document gives to a frame, once each
//! time (`installAppNavigation` in `desktop/navigation_policy.ts`: only the host assigns a frame's address).

use std::cell::RefCell;

use lucid_base::url_policy::{external_http_url, plugin_origin, plugin_self_navigation};
use lucid_webview::nav::{NavDecision, NavGate};

/// Addresses given to frames and not loaded yet, at most.
const MAX_WAITING: usize = 32;

/// The gate of one old window.
pub struct WindowGate {
    page: NavGate,
    /// Given to a frame, not loaded yet.
    waiting: RefCell<Vec<String>>,
    /// Plugin pages shown so far; each may move within its own origin.
    plugins: RefCell<Vec<String>>,
}

impl WindowGate {
    /// A gate for `page` on `engine` (an origin such as `http://127.0.0.1:7811`).
    pub fn new(engine: &str, page: &str) -> Result<Self, String> {
        if !page
            .strip_prefix(engine)
            .is_some_and(|r| r.starts_with('/'))
        {
            return Err("not an address of the engine".to_owned());
        }
        let gate = NavGate::new();
        gate.host_load(page);
        Ok(Self {
            page: gate,
            waiting: RefCell::default(),
            plugins: RefCell::default(),
        })
    }

    /// The window's own document gives `url` to a frame.
    pub fn frame(&self, url: &str) {
        let Some(url) = external_http_url(url) else {
            return;
        };
        let mut waiting = self.waiting.borrow_mut();
        if waiting.len() == MAX_WAITING {
            waiting.remove(0);
        }
        waiting.push(url);
    }

    /// Whether the window or a frame may load `to`.
    pub fn navigate(&self, to: &str) -> bool {
        if self.page.navigate(to) == NavDecision::Allow {
            return true;
        }
        let mut waiting = self.waiting.borrow_mut();
        if let Some(i) = waiting.iter().position(|w| w == to) {
            waiting.remove(i);
            if plugin_origin(to).is_some() {
                self.plugins.borrow_mut().push(to.to_owned());
            }
            return true;
        }
        self.plugins
            .borrow()
            .iter()
            .any(|p| plugin_self_navigation(p, to))
    }

    /// The window's document arrived: its own redirects are over.
    pub fn committed(&self) {
        self.page.committed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGINE: &str = "http://127.0.0.1:7811";

    fn gate() -> WindowGate {
        let g = WindowGate::new(ENGINE, "http://127.0.0.1:7811/").unwrap();
        assert!(g.navigate("http://127.0.0.1:7811/"));
        g.committed();
        g
    }

    #[test]
    fn a_frame_loads_what_the_window_gave_it_once() {
        let g = gate();
        let game = "http://127.0.0.1:7811/api/preview/serve?path=a&k=1";
        assert!(!g.navigate(game));
        g.frame(game);
        assert!(g.navigate(game));
        assert!(!g.navigate(game));
    }

    #[test]
    fn nothing_else_loads() {
        let g = gate();
        g.frame("http://127.0.0.1:7811/trainer.html");
        g.frame("file:///etc/hostname");
        g.frame("javascript:alert(1)");
        for to in [
            "http://127.0.0.1:7811/",
            "http://127.0.0.1:7811/trainer.html?x",
            "http://localhost:7811/trainer.html",
            "https://example.com/",
            "file:///etc/hostname",
            "javascript:alert(1)",
            "data:text/html,x",
            "about:blank",
        ] {
            assert!(!g.navigate(to), "{to}");
        }
        assert!(g.navigate("http://127.0.0.1:7811/trainer.html"));
    }

    #[test]
    fn a_plugin_page_moves_within_its_own_origin_only() {
        let g = gate();
        let port = lucid_base::url_policy::PLUGIN_PORT_MIN;
        let (home, next) = (
            format!("http://127.0.0.1:{port}/"),
            format!("http://127.0.0.1:{port}/next"),
        );
        assert!(!g.navigate(&next));
        g.frame(&home);
        assert!(g.navigate(&home));
        assert!(g.navigate(&next));
        assert!(!g.navigate(&format!("http://127.0.0.1:{}/", port + 1)));
    }

    #[test]
    fn a_window_outside_the_engine_is_refused_before_a_view_exists() {
        for url in [
            "https://example.com/",
            "http://127.0.0.1:78112/",
            "http://127.0.0.1:7811.example.com/",
            "http://127.0.0.1:7811@example.com/",
        ] {
            assert!(WindowGate::new(ENGINE, url).is_err(), "{url}");
        }
    }

    #[test]
    fn a_long_list_of_unloaded_frames_forgets_the_oldest() {
        let g = gate();
        for i in 0..=MAX_WAITING {
            g.frame(&format!("http://127.0.0.1:7811/{i}"));
        }
        assert!(!g.navigate("http://127.0.0.1:7811/0"));
        assert!(g.navigate("http://127.0.0.1:7811/1"));
    }
}
