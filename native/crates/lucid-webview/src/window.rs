// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The whole old window (`desktop/renderer`) as one view beside the Rust window (ADR-R010): what it is given when it
//! opens ([`OldWindow`]), which addresses it may load ([`WindowGate`]) and which messages are its own ([`message`]).
//!
//! It loads itself, once, and what its own document gives to a frame, once each time (`installAppNavigation` in
//! `desktop/navigation_policy.ts`: only the host assigns a frame's address).

use std::cell::RefCell;
use std::fmt;
use std::path::PathBuf;

use lucid_base::url_policy::{external_http_url, plugin_origin, plugin_self_navigation};
use serde_json::{Map, Value, json};

use crate::message::LucidMessage;
use crate::nav::{NavDecision, NavGate};

/// What stands in for Electron's preload.
const SHELL: &str = include_str!("window.js");
/// What the trial program (`examples/old_pages`) adds to the window.
#[cfg(feature = "trial")]
#[derive(Debug)]
pub struct Trial {
    /// Goes into our own script.
    pub shell: &'static str,
    /// Runs in the window and in its frames.
    pub everywhere: &'static str,
    /// Goes behind the address.
    pub query: &'static str,
}

/// Set once, before the first opening.
#[cfg(feature = "trial")]
pub static TRIAL: std::sync::OnceLock<Trial> = std::sync::OnceLock::new();

/// The longest message the window may send: `saveTextFile` hands over a whole file.
const MESSAGE_MAX: usize = 32 * 1024 * 1024;

/// The old window to open.
#[derive(Clone, PartialEq, Eq)]
pub struct OldWindow {
    /// The engine's origin, for example `http://127.0.0.1:5319`.
    pub engine: String,
    /// The engine's token for the user interface.
    pub token: String,
    /// Random for each opening. The window's own document sends it with every message.
    pub ticket: String,
    /// The place it opens at (`desktop/renderer/companion.ts`).
    pub place: String,
    /// The functions of `window.lucid` the app answers.
    pub calls: Vec<String>,
    /// The folder of the window's own settings (its local storage).
    pub store: PathBuf,
}

/// Without the token and the ticket.
impl fmt::Debug for OldWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OldWindow")
            .field("engine", &self.engine)
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

impl OldWindow {
    /// The one address of the window.
    pub fn address(&self) -> String {
        #[cfg(feature = "trial")]
        if let Some(trial) = TRIAL.get() {
            return format!("{}/{}", self.engine, trial.query);
        }
        format!("{}/", self.engine)
    }

    /// The script that runs before the window's own, in the engine's own document at the top only.
    pub fn script(&self) -> String {
        let settings = json!({
            "token": self.token,
            "ticket": self.ticket,
            "openAt": self.place,
            "calls": self.calls,
        });
        #[cfg(feature = "trial")]
        let shell = SHELL.replace("/*TRIAL*/", TRIAL.get().map_or("", |t| t.shell));
        #[cfg(not(feature = "trial"))]
        let shell = SHELL;
        format!(
            "if (window.top === window && location.origin === {}) {{ const SETTINGS = {settings};\n{shell}\n}}",
            json!(self.engine)
        )
    }

    /// The same window as `other`, apart from the place: it need not load again.
    pub fn same(&self, other: &Self) -> bool {
        (&self.engine, &self.token, &self.store) == (&other.engine, &other.token, &other.store)
    }
}

/// What the window's own document says.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Said {
    /// A frame is about to load this address.
    Frame(String),
    /// Text zoom.
    Zoom(f64),
    /// For the app.
    App(LucidMessage),
}

/// Reads a message, or `None` when it is too long, not understood or carries another ticket.
pub fn message(body: &str, ticket: &str) -> Option<Said> {
    if body.len() > MESSAGE_MAX {
        return None;
    }
    let Value::Object(mut m) = serde_json::from_str(body).ok()? else {
        return None;
    };
    if m.remove("ticket")?.as_str()? != ticket || ticket.is_empty() {
        return None;
    }
    if let Some(url) = m.get("frame").and_then(Value::as_str) {
        return Some(Said::Frame(url.to_owned()));
    }
    if let Some(zoom) = m.get("zoom").and_then(Value::as_f64) {
        return Some(Said::Zoom(zoom.clamp(0.5, 2.0)));
    }
    let kind = ["call", "window", "leave"]
        .into_iter()
        .find(|k| m.contains_key(*k))?;
    Some(Said::App(LucidMessage {
        kind: kind.to_owned(),
        fields: m,
    }))
}

/// The page's answer to a call of its own, for [`crate::views::View::tell`].
pub fn answer(call: u64, value: &Value) -> Map<String, Value> {
    Map::from_iter([("answer".to_owned(), json!([call, value]))])
}

/// Addresses given to frames and not loaded yet, at most.
const MAX_WAITING: usize = 32;

/// The gate of one old window.
#[derive(Debug)]
pub struct WindowGate {
    page: NavGate,
    /// Given to a frame, not loaded yet.
    waiting: RefCell<Vec<String>>,
    /// Plugin pages shown so far; each may move within its own origin.
    plugins: RefCell<Vec<String>>,
}

impl WindowGate {
    /// A gate for `page` on `engine` (an origin such as `http://127.0.0.1:7811`).
    ///
    /// # Errors
    /// `page` is not on `engine`.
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

    fn window() -> OldWindow {
        OldWindow {
            engine: ENGINE.into(),
            token: "T-MARKER".into(),
            ticket: "K-MARKER".into(),
            place: "world".into(),
            calls: vec!["openExternal".into()],
            store: "/tmp/x".into(),
        }
    }

    #[test]
    fn a_message_needs_the_ticket() {
        let app = |s| message(s, "K1");
        assert_eq!(app(r#"{"ticket":"K1","zoom":9}"#), Some(Said::Zoom(2.0)));
        assert!(
            matches!(app(r#"{"ticket":"K1","call":1,"name":"x"}"#), Some(Said::App(m)) if m.kind == "call")
        );
        for bad in [
            r#"{"zoom":1}"#,
            r#"{"ticket":"K2","zoom":1}"#,
            r#"{"ticket":["K1"],"zoom":1}"#,
            r#"{"ticket":"K1"}"#,
            r#"{"ticket":"K1","other":1}"#,
            r#"["K1"]"#,
            "K1",
            "",
        ] {
            assert_eq!(app(bad), None, "{bad}");
        }
        assert_eq!(message(r#"{"ticket":"","zoom":1}"#, ""), None);
    }

    #[test]
    fn the_address_and_the_log_have_neither_token_nor_ticket() {
        let w = window();
        for text in [w.address(), format!("{w:?}")] {
            assert!(!text.contains("MARKER"), "{text}");
        }
        assert!(w.script().contains("T-MARKER"));
        assert!(w.script().starts_with(
            "if (window.top === window && location.origin === \"http://127.0.0.1:7811\")"
        ));
    }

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
