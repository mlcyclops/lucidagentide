// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's browser window: which addresses it may load ([`Gate`]) and what is said to it ([`Do`], [`Done`], [`Page`]).
//!
//! The window is one of its own, not a view in LUCID's (`agentWin` in `desktop/main.ts`). It is opened with
//! [`crate::views::Source::Agent`], and closed by its own X ([`crate::views::Event::Closed`]) or by dropping its
//! [`crate::views::View`].

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::LazyLock;

use lucid_policy::egress_policy::is_private_or_lan_host;
use lucid_policy::managed_config::{ManagedEgressPolicy, managed_config};
use lucid_policy::network_whitelist::{
    embedded_ipv4, is_metadata_host, managed_host_problem, normalize_host,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::message::LucidMessage;

/// The window's name. The site it shows stands behind it.
pub const WINDOW_TITLE: &str = "LUCID agent browser";
/// The window's size in points (`desktop/main.ts`).
pub const WINDOW_SIZE: (i32, i32) = (1180, 800);

/// The agent's window to open.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "plain data the app fills in")]
pub struct AgentWindow {
    /// The port of LUCID's engine, which no page may reach.
    pub engine_port: u16,
    /// The folder of the window's cookies and storage.
    pub store: PathBuf,
}

/// A press, a release or a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::exhaustive_enums, reason = "what a mouse does")]
pub enum Mouse {
    /// Moves with no button held.
    Move,
    /// Moves with the left button held.
    Drag,
    /// The left button goes down.
    LeftDown,
    /// The left button comes up.
    LeftUp,
    /// The right button goes down.
    RightDown,
    /// The right button comes up.
    RightUp,
}

/// A modifier held during a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::exhaustive_enums, reason = "the four there are")]
pub enum Modifier {
    /// Ctrl.
    Control,
    /// Alt, Option.
    Alt,
    /// Shift.
    Shift,
    /// The Windows key, Cmd.
    Meta,
}

/// One thing the window is asked to do.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Do {
    /// Loads an address the user approved. Done when the page has loaded.
    Load(String),
    /// The mouse, in points of the page.
    Mouse(Mouse, f64, f64),
    /// Presses and releases a key. Its name is Electron's (`Escape`, `F5`) or one character.
    Key(String, Vec<Modifier>),
    /// Types characters into what has the focus. The value is how many keys that took: a long text may be put in as one.
    Text(String),
    /// Replaces all of what has the focus.
    Fill(String),
    /// Runs an expression in a world of its own, so the page's scripts cannot reach it. A promise is waited for. The
    /// value is its result.
    Script(String),
    /// Photographs the page, at most this many pixels wide. The value is a [`Shot`].
    Shot(u32),
    /// The value is the page's `[width, height]` in points.
    Size,
}

/// Without what is typed, run or loaded.
impl fmt::Debug for Do {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Load(_) => "Load",
            Self::Mouse(..) => "Mouse",
            Self::Key(..) => "Key",
            Self::Text(_) => "Text",
            Self::Fill(_) => "Fill",
            Self::Script(_) => "Script",
            Self::Shot(_) => "Shot",
            Self::Size => "Size",
        })
    }
}

/// A photograph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Shot {
    /// PNG, base64.
    pub png: String,
    /// Its width in pixels.
    pub width: u32,
}

/// What the page is now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Page {
    /// Its title, which it chose itself.
    pub title: String,
    /// Its address.
    pub url: String,
    /// The last navigation that was stopped, until the next page.
    pub stopped: Option<Stopped>,
}

/// A navigation that was stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::exhaustive_structs, reason = "plain data the app reads")]
pub struct Stopped {
    /// Where it would have gone, in few words.
    pub at: String,
    /// A `browser_open` that the user approves may go there.
    pub may_open: bool,
}

/// The answer to one [`Do`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Done {
    /// The number the question had.
    pub n: u64,
    /// The value, or why it did not work.
    pub result: Result<Value, String>,
    /// The page after it.
    pub page: Page,
}

/// The kinds of [`LucidMessage`] the window sends.
const DONE: &str = "agent-done";
const PAGE: &str = "agent-page";

/// What the window says.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Said {
    /// A question is answered.
    Done(Done),
    /// The page changed.
    Page(Page),
}

impl Said {
    /// Reads a message of the window.
    pub fn from_message(m: LucidMessage) -> Option<Self> {
        let mut fields = Value::Object(m.fields);
        let page = serde_json::from_value(fields.get_mut("page")?.take()).ok()?;
        match m.kind.as_str() {
            PAGE => Some(Self::Page(page)),
            DONE => Some(Self::Done(Done {
                n: fields["n"].as_u64()?,
                result: match fields["error"].as_str() {
                    Some(e) => Err(e.to_owned()),
                    None => Ok(fields["value"].take()),
                },
                page,
            })),
            _ => None,
        }
    }

    /// As a message, which [`Said::from_message`] reads.
    pub fn into_message(self) -> LucidMessage {
        let mut fields = Map::new();
        let (kind, page) = match self {
            Self::Page(page) => (PAGE, page),
            Self::Done(done) => {
                fields.insert("n".to_owned(), done.n.into());
                match done.result {
                    Ok(value) => fields.insert("value".to_owned(), value),
                    Err(e) => fields.insert("error".to_owned(), e.into()),
                };
                (DONE, done.page)
            }
        };
        let page = serde_json::to_value(page).unwrap_or_default();
        fields.insert("page".to_owned(), page);
        LucidMessage {
            kind: kind.to_owned(),
            fields,
        }
    }
}

/// Why an address is not loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refused {
    /// Not a web address.
    NotWeb,
    /// It carries a user name or a password.
    Credentials,
    /// LUCID's own engine.
    Engine,
    /// An address on this computer or its network, a cloud machine's credentials, or a host the organization's lists
    /// stop: `browser_open` has to name it, so that the user is asked.
    NeedsApproval(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotWeb => f.write_str("only http(s) URLs can be opened"),
            Self::Credentials => {
                f.write_str("an address with a user name or password in it is not opened")
            }
            Self::Engine => f.write_str("LUCID's own address is not opened"),
            Self::NeedsApproval(host) => {
                write!(f, "{host} needs a browser_open of its own")
            }
        }
    }
}

impl std::error::Error for Refused {}

impl Refused {
    /// What is told of a page that wanted to go to `to`, whose words it chose itself.
    #[cfg(any(test, web_host))]
    pub(crate) fn stopped(&self, to: &str) -> Stopped {
        let url = Url::parse(to).ok();
        let (at, may_open) = match self {
            Self::NeedsApproval(place) => (place.clone(), true),
            Self::Engine => ("LUCID itself".to_owned(), false),
            Self::Credentials => {
                let host = url.as_ref().and_then(Url::host_str).unwrap_or("a site");
                (format!("{host} with a password in the address"), false)
            }
            Self::NotWeb => (
                url.map_or_else(
                    || "an address that is none".to_owned(),
                    |u| {
                        format!(
                            "a {}: link",
                            u.scheme().chars().take(20).collect::<String>()
                        )
                    },
                ),
                false,
            ),
        };
        Stopped { at, may_open }
    }
}

/// Decides every navigation of the window, its frames and redirects included.
pub struct Gate {
    engine_port: u16,
    /// Hosts that `browser_open` named, of those that need it.
    approved: RefCell<BTreeSet<String>>,
    /// Whether the organization's lists stop this address.
    managed: fn(&str) -> bool,
}

impl fmt::Debug for Gate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gate")
            .field("engine_port", &self.engine_port)
            .field("approved", &self.approved)
            .finish_non_exhaustive()
    }
}

/// Host and port, where 80 and 443 count as one: a site moves from one to the other by itself.
fn place(url: &Url, host: &str) -> String {
    match url.port_or_known_default() {
        Some(80 | 443) | None => host.to_owned(),
        Some(port) => format!("{host}:{port}"),
    }
}

/// On this computer or its network, or a cloud machine's credentials.
fn is_near(host: &str) -> bool {
    let v4 = embedded_ipv4(host);
    let host = v4.as_deref().unwrap_or(host);
    // `0.0.0.0` and `::` reach this computer too.
    host.starts_with("0.") || host == "::" || is_private_or_lan_host(host) || is_metadata_host(host)
}

fn managed(url: &str) -> bool {
    static LISTS: LazyLock<Option<ManagedEgressPolicy>> =
        LazyLock::new(|| managed_config().policy.config()?.egress_policy());
    managed_host_problem(LISTS.as_ref(), url).is_some()
}

impl Gate {
    /// A gate that has nothing approved yet.
    pub fn new(engine_port: u16) -> Self {
        Self {
            engine_port,
            approved: RefCell::default(),
            managed,
        }
    }

    /// The rules for any address. `Ok`: the address as it is loaded, and the place that has to be approved first.
    fn check(&self, to: &str) -> Result<(Url, Option<String>), Refused> {
        let url = Url::parse(to).map_err(|_| Refused::NotWeb)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Refused::NotWeb);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Refused::Credentials);
        }
        // On any host: a name can point to this computer.
        if url.port_or_known_default() == Some(self.engine_port) {
            return Err(Refused::Engine);
        }
        let host = normalize_host(url.as_str()).ok_or(Refused::NotWeb)?;
        let asks = is_near(&host) || (self.managed)(url.as_str());
        let place = asks.then(|| place(&url, &host));
        Ok((url, place))
    }

    /// The user approved `to` as the target of a `browser_open`. The address to load.
    ///
    /// # Errors
    /// It is not an address this window loads.
    pub fn open(&self, to: &str) -> Result<String, Refused> {
        let (url, place) = self.check(to)?;
        self.approved.borrow_mut().extend(place);
        Ok(url.into())
    }

    /// Whether the window or one of its frames may go to `to`.
    ///
    /// # Errors
    /// Why not.
    pub fn navigate(&self, to: &str) -> Result<(), Refused> {
        // Documents a page makes itself; they reach nothing it could not reach before.
        if ["about:blank", "about:srcdoc", "data:", "blob:"]
            .iter()
            .any(|own| to.starts_with(own))
        {
            return Ok(());
        }
        match self.check(to)?.1 {
            Some(place) if !self.approved.borrow().contains(&place) => {
                Err(Refused::NeedsApproval(place))
            }
            _ => Ok(()),
        }
    }
}

/// A `WebKit` content rule: no request of a page reaches `port`, whatever name it gives this computer.
#[cfg(any(test, all(web_host, not(windows))))]
pub(crate) fn port_rule(port: u16) -> String {
    serde_json::json!([{
        "trigger": { "url-filter": format!("^[a-z]+://[^/]*:{port}/") },
        "action": { "type": "block" },
    }])
    .to_string()
}

/// The window's title for a page: its site is said by us, because the page chooses its own title.
pub fn window_title(url: &str) -> String {
    match Url::parse(url).map(|u| u.origin()) {
        Ok(origin) if origin.is_tuple() => {
            format!("{WINDOW_TITLE}: {}", origin.ascii_serialization())
        }
        _ => WINDOW_TITLE.to_owned(),
    }
}

/// `AGENT_FX_CSS` (`desktop/main.ts`): a breathing glow at the page's edge tells which window the agent drives, and a
/// flash each picture it takes. A constructed sheet, so the page's own content policy does not stop it.
#[cfg(any(test, web_host))]
pub(crate) const GLOW: &str = r"(() => {
  if (globalThis.__lucidGlow) return;
  globalThis.__lucidGlow = true;
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(`
@keyframes lucidAgentBreathe {
  0%, 100% { box-shadow: inset 0 0 0 3px rgba(198, 75, 214, .55), inset 0 0 44px rgba(198, 75, 214, .16); }
  50% { box-shadow: inset 0 0 0 3px rgba(70, 200, 220, .70), inset 0 0 72px rgba(70, 200, 220, .28); }
}
@keyframes lucidSnapFlash {
  0% { filter: brightness(1.85) saturate(1.25); }
  100% { filter: none; }
}
html { animation: lucidAgentBreathe 3.2s ease-in-out infinite; }
html.lucid-snap-flash { animation: lucidAgentBreathe 3.2s ease-in-out infinite, lucidSnapFlash .45s ease-out 1; }
`);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
})()";

/// Flashes the page once, for a picture (`GLOW` has the animation).
pub const FLASH: &str = r#"(() => { const h = document.documentElement; h.classList.remove("lucid-snap-flash"); void h.offsetWidth; h.classList.add("lucid-snap-flash"); setTimeout(() => h.classList.remove("lucid-snap-flash"), 500); })()"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Gate {
        Gate {
            managed: |url| url.contains("denied.example"),
            ..Gate::new(5319)
        }
    }

    #[test]
    fn only_a_web_address_without_a_password_is_opened() {
        let g = gate();
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "lucid://auth?t=1",
            "ftp://example.com/",
            "example.com",
        ] {
            assert_eq!(g.open(bad), Err(Refused::NotWeb), "{bad}");
        }
        assert_eq!(
            Refused::NotWeb.to_string(),
            "only http(s) URLs can be opened",
            "the old app's words"
        );
        for bad in ["https://a:b@example.com/", "https://a@example.com/"] {
            assert_eq!(g.open(bad), Err(Refused::Credentials), "{bad}");
            assert_eq!(g.navigate(bad), Err(Refused::Credentials), "{bad}");
        }
        assert_eq!(
            g.open("HTTPS://Example.com"),
            Ok("https://example.com/".into())
        );
    }

    #[test]
    fn the_engine_is_out_of_reach_even_when_approved() {
        let g = gate();
        let _ = g.open("http://127.0.0.1:3000/");
        for to in [
            "http://127.0.0.1:5319/",
            "http://localhost:5319/api/chat?t=1",
            "http://[::1]:5319/",
            "http://0.0.0.0:5319/",
            "http://2130706433:5319/",
            "https://rebound.example.com:5319/",
        ] {
            assert_eq!(g.open(to), Err(Refused::Engine), "{to}");
            assert_eq!(g.navigate(to), Err(Refused::Engine), "{to}");
        }
    }

    #[test]
    fn a_page_reaches_this_network_only_where_browser_open_named_it() {
        assert_eq!(gate().navigate("https://example.com/next"), Ok(()));
        for to in [
            "http://127.0.0.1:3000/",
            "http://localhost:3000/",
            "http://a.localhost/",
            "http://0.0.0.0:3000/",
            "http://[::]:3000/",
            "http://[::1]:3000/",
            "http://[::ffff:127.0.0.1]:3000/",
            "http://127.1:3000/",
            "http://192.168.1.1/",
            "http://10.0.0.4/",
            "http://printer/",
            "http://nas.local/",
            "http://169.254.169.254/latest/meta-data/",
            "http://metadata.google.internal/",
            "https://denied.example/",
        ] {
            // One of its own each: two of these are the same place.
            let g = gate();
            assert!(
                matches!(g.navigate(to), Err(Refused::NeedsApproval(_))),
                "{to}"
            );
            // The refusal approves nothing.
            assert!(g.navigate(to).is_err(), "{to}");
            assert!(g.open(to).is_ok(), "{to}");
            assert_eq!(g.navigate(to), Ok(()), "{to}");
        }
    }

    #[test]
    fn an_approval_is_for_one_host_and_port() {
        let g = gate();
        g.open("http://localhost:3000/a").expect("opened");
        assert_eq!(g.navigate("http://localhost:3000/b?c"), Ok(()));
        assert_eq!(
            g.navigate("http://localhost:4000/"),
            Err(Refused::NeedsApproval("localhost:4000".into()))
        );
        assert!(g.navigate("http://127.0.0.1:3000/").is_err());
        // A device that moves its visitors to https by itself.
        g.open("http://192.168.1.1/").expect("opened");
        assert_eq!(g.navigate("https://192.168.1.1/login"), Ok(()));
    }

    #[test]
    fn a_stopped_page_is_told_in_words_that_are_true() {
        let g = gate();
        let told = |to: &str| {
            let s = g.navigate(to).expect_err("stopped").stopped(to);
            (s.at, s.may_open)
        };
        assert_eq!(told("http://nas:8080/x?y"), ("nas:8080".into(), true));
        // `browser_open` would refuse these too, so nobody is sent there.
        assert_eq!(
            told("http://127.0.0.1:5319/api"),
            ("LUCID itself".into(), false)
        );
        assert_eq!(told("mailto:a@b.c"), ("a mailto: link".into(), false));
        let secret = told("https://u:T-MARKER@example.com/");
        assert_eq!(
            secret,
            ("example.com with a password in the address".into(), false)
        );
    }

    #[test]
    fn a_frame_shows_its_own_documents_and_no_other_scheme() {
        let g = gate();
        for own in [
            "about:blank",
            "about:srcdoc",
            "data:text/html,x",
            "blob:https://example.com/1",
        ] {
            assert_eq!(g.navigate(own), Ok(()), "{own}");
        }
        for other in [
            "file:///etc/passwd",
            "lucid://auth",
            "mailto:a@b.c",
            "about:config",
        ] {
            assert_eq!(g.navigate(other), Err(Refused::NotWeb), "{other}");
        }
    }

    #[test]
    fn what_the_window_says_arrives_whole() {
        let page = Page {
            title: "T \"x\"".into(),
            url: "https://example.com/".into(),
            stopped: Some(Stopped {
                at: "localhost:3000".into(),
                may_open: true,
            }),
        };
        for said in [
            Said::Page(page.clone()),
            Said::Done(Done {
                n: 7,
                result: Ok(serde_json::json!({ "error": "no error" })),
                page: page.clone(),
            }),
            Said::Done(Done {
                n: 8,
                result: Err("why".into()),
                page,
            }),
        ] {
            assert_eq!(Said::from_message(said.clone().into_message()), Some(said));
        }
    }

    #[test]
    fn the_title_names_the_site_and_not_the_pages_words() {
        assert_eq!(
            window_title("https://example.com/a?token=1"),
            "LUCID agent browser: https://example.com"
        );
        assert_eq!(window_title("about:blank"), "LUCID agent browser");
        assert_eq!(window_title(""), "LUCID agent browser");
    }

    #[test]
    fn the_rule_names_the_port_and_not_a_longer_one() {
        let rule = port_rule(5319);
        assert!(rule.contains("^[a-z]+://[^/]*:5319/"), "{rule}");
        assert!(GLOW.contains("lucid-snap-flash") && FLASH.contains("lucid-snap-flash"));
    }

    #[test]
    fn a_log_has_nothing_that_was_typed() {
        for what in [
            Do::Text("T-MARKER".into()),
            Do::Fill("T-MARKER".into()),
            Do::Load("https://example.com/?T-MARKER".into()),
        ] {
            assert!(!format!("{what:?}").contains("MARKER"));
        }
    }
}
