// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A developer's server on this computer (`http://localhost:PORT`): what may open, and the check
//! before it does. Only the three literal names `localhost`, `127.0.0.1` and `[::1]` count. The
//! check asks, in this order, whether CUI lockdown is off, whether the egress rules allow the
//! address, and whether the server answers (`/api/preview/probe?remote=1`, asked again for a server
//! that is still starting). See `PORTING.md`.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, Context, CornerRadius, Frame, Id, Label, Margin, RichText, Stroke, Ui};
use lucid_api::knowledge::encode_uri_component;
use lucid_base::url_policy::{PLUGIN_PORT_MAX, PLUGIN_PORT_MIN, external_http_url};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::button;
use serde_json::Value;

use super::gate;
use crate::areas::{AreaCtx, EngineCall};
use crate::preview_curtain::{PROBE_RETRIES, PROBE_RETRY_MS, should_reprobe};

/// Engine, headroom, relay and whisper ports of a LUCID on this computer, its own or another
/// install's.
const LUCID_PORTS: [u16; 7] = [5319, 5320, 8787, 8790, 8791, 9111, 9112];
/// Between two looks at the lockdown settings while a local server's page is open.
const WATCH_S: f64 = 5.0;
/// Said to the user before the agent's server opens, and over an open one.
const ASK: &str = "The agent wants to show a server on this computer. Its page can use the network: it can send and receive data like any web page.";
const NETWORK: &str = "A server on this computer: its page can use the network.";
const REFUSED: &str = "The page tried to open another address. That was not loaded.";
const NAMES: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];
const LOCKED: &str = "CUI lockdown is on, and a local server's page can reach the network";
const NO_LOCK_ANSWER: &str = "the lockdown settings could not be read";
const OWN_PORT: &str = "that port belongs to LUCID";

/// An address of a server on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Server {
    /// What the web view loads, and what the egress rules and the probe are asked about.
    pub(super) url: String,
    port: u16,
}

impl Server {
    /// Scheme, name and port: what the user allows the agent once.
    pub(super) fn origin(&self) -> &str {
        let after = self.url.find("://").map_or(0, |i| i + 3);
        let end = self.url[after..]
            .find('/')
            .map_or(self.url.len(), |i| after + i);
        &self.url[..end]
    }
}

/// Whether `target` is an `http(s)` address of this computer in any spelling: also the ones that
/// [`server`] refuses, such as `127.1`, `0.0.0.0` or `app.localhost`.
pub(super) fn points_here(target: &str) -> bool {
    // The URL rules spell every IPv4 form the same way.
    let Some(url) = external_http_url(target) else {
        return false;
    };
    let authority = url.split("://").nth(1).unwrap_or_default();
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(|ip| {
        let ip = ip.to_canonical();
        ip.is_loopback() || ip.is_unspecified()
    })
}

/// The server `target` names, or `None` for anything that is not literally on this computer:
/// another scheme or host, a name that only looks like one (`localhost.example`, `127.1`,
/// `user@localhost`), or an address the URL rules refuse.
pub(super) fn server(target: &str) -> Option<Server> {
    let lower = target.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let port = NAMES.iter().find_map(|name| {
        let after = authority.strip_prefix(name)?;
        if after.is_empty() {
            return Some(if lower.starts_with("https") { 443 } else { 80 });
        }
        let digits = after.strip_prefix(':')?;
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse::<u16>().ok())?
    })?;
    let mut url = external_http_url(target)?;
    // A frame policy cannot name an IPv6 address, and without its name in the policy nothing
    // would hold the frame to this server. A browser finds a `::1` server under `localhost`.
    if authority.starts_with('[') {
        url = url.replacen("[::1]", "localhost", 1);
    }
    Some(Server { url, port })
}

fn id() -> Id {
    Id::unique("lucid-preview-engine-port")
}

/// Tells the panel which port this window's engine listens on, so it never shows it as a page.
pub fn set_engine_port(ctx: &Context, port: u16) {
    ctx.data_mut(|d| d.insert_temp(id(), port));
}

/// What [`set_engine_port`] was told.
pub(super) fn engine_port(ctx: &Context) -> Option<u16> {
    ctx.data(|d| d.get_temp(id()))
}

/// The replies of one attempt.
#[derive(Debug, Default)]
struct Replies {
    /// The user's and the organization's lock; `Err` when unreadable.
    only: Option<Result<bool, ()>>,
    managed: Option<Result<bool, ()>>,
    #[expect(
        clippy::option_option,
        reason = "not answered yet, unreadable, or yes or no"
    )]
    allowed: Option<Option<bool>>,
    /// Why the server is not ready, or `None` for one that is; with whether to ask again.
    probe: Option<Result<(), (String, bool)>>,
}

/// One server on its way through the check. Dropping it drops the answers still coming.
#[derive(Debug)]
pub(super) struct Check {
    pub(super) server: Server,
    attempt: u32,
    replies: Arc<Mutex<Replies>>,
    probed: bool,
    retry_at: Option<f64>,
}

/// What a check has to say.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Checked {
    /// Ask again later.
    Wait,
    /// Load it.
    Ready,
    /// The egress rules do not allow it.
    NotApproved,
    /// It may not open: why.
    Refused(String),
    /// Nothing answers there: why.
    Down(String),
}

impl Check {
    /// Starts the check. `own` is this window's engine port.
    pub(super) fn new(server: Server, own: Option<u16>, ctx: &AreaCtx<'_>) -> Self {
        let mut check = Self {
            server,
            attempt: 0,
            replies: Arc::default(),
            probed: false,
            retry_at: None,
        };
        if !check.blocked(own) {
            check.ask(ctx);
        }
        check
    }

    fn blocked(&self, own: Option<u16>) -> bool {
        let port = self.server.port;
        own == Some(port)
            || LUCID_PORTS.contains(&port)
            || (PLUGIN_PORT_MIN..=PLUGIN_PORT_MAX).contains(&port)
    }

    /// Seconds until the next attempt, for the repaint that makes it.
    pub(super) fn due_in(&self, now: f64) -> Option<f64> {
        self.retry_at.map(|at| (at - now).max(0.0))
    }

    fn ask(&mut self, ctx: &AreaCtx<'_>) {
        self.replies = Arc::default();
        self.probed = false;
        read_locks(&self.replies, ctx);
        let path = format!(
            "/api/preview/egress-check?url={}",
            encode_uri_component(&self.server.url)
        );
        read(&self.replies, ctx, path, |r, d| {
            r.allowed = Some(d.and_then(|d| d.get("allow")?.as_bool()));
        });
    }

    fn probe(&mut self, ctx: &AreaCtx<'_>) {
        self.probed = true;
        let replies = Arc::clone(&self.replies);
        let path = format!(
            "/api/preview/probe?path={}&remote=1",
            encode_uri_component(&self.server.url)
        );
        ctx.engine().call(
            EngineCall::get(path),
            Box::new(move |r| {
                let probe = r.ok().and_then(|body| gate::read(&body));
                let outcome = match probe {
                    Some(p) if p.resolves && p.bytes != Some(0) => Ok(()),
                    Some(p) if p.resolves => {
                        Err(("the server sent an empty page".to_owned(), true))
                    }
                    Some(p) => {
                        let again = should_reprobe(&p, 0);
                        let why = p.error.unwrap_or_else(|| "it did not answer".to_owned());
                        Err((why, again))
                    }
                    None => Err(("the engine did not answer".to_owned(), false)),
                };
                replies.lock().unwrap_or_else(PoisonError::into_inner).probe = Some(outcome);
            }),
        );
    }

    /// Moves the check on. `own` is this window's engine port.
    pub(super) fn poll(&mut self, own: Option<u16>, ctx: &AreaCtx<'_>) -> Checked {
        if self.blocked(own) {
            return Checked::Refused(OWN_PORT.to_owned());
        }
        if let Some(at) = self.retry_at {
            if ctx.time() >= at {
                self.retry_at = None;
                self.ask(ctx);
            }
            return Checked::Wait;
        }
        let replies = Arc::clone(&self.replies);
        let r = replies.lock().unwrap_or_else(PoisonError::into_inner);
        let (Some(only), Some(managed), Some(allowed)) = (r.only, r.managed, r.allowed) else {
            return Checked::Wait;
        };
        match (only, managed) {
            (Ok(true), _) | (_, Ok(true)) => return Checked::Refused(LOCKED.to_owned()),
            (Ok(false), Ok(false)) => {}
            _ => return Checked::Refused(NO_LOCK_ANSWER.to_owned()),
        }
        match allowed {
            Some(true) => {}
            Some(false) => return Checked::NotApproved,
            None => return Checked::Refused("its egress approval could not be checked".to_owned()),
        }
        if !self.probed {
            drop(r);
            self.probe(ctx);
            return Checked::Wait;
        }
        let Some(probe) = r.probe.clone() else {
            return Checked::Wait;
        };
        drop(r);
        match probe {
            Ok(()) => Checked::Ready,
            Err((_, true)) if self.attempt < PROBE_RETRIES => {
                self.attempt += 1;
                self.replies = Arc::default();
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_precision_loss,
                    reason = "a pause of well under a minute"
                )]
                let pause = PROBE_RETRY_MS as f64 / 1000.0;
                self.retry_at = Some(ctx.time() + pause);
                Checked::Wait
            }
            Err((why, _)) => Checked::Down(why),
        }
    }
}

/// Looks at the lockdown settings again while a local server's page is open.
#[derive(Debug, Default)]
pub(super) struct LockWatch {
    next_at: f64,
    replies: Arc<Mutex<Replies>>,
}

impl LockWatch {
    /// True when the lock is on, or cannot be read: the page is not to stay.
    pub(super) fn locked(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> bool {
        let now = ui.input(|i| i.time);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(WATCH_S));
        let (only, managed) = {
            let r = self.replies.lock().unwrap_or_else(PoisonError::into_inner);
            (r.only, r.managed)
        };
        if let (Some(only), Some(managed)) = (only, managed) {
            self.replies = Arc::default();
            return (only, managed) != (Ok(false), Ok(false));
        }
        // The page's own check has just read them.
        if self.next_at == 0.0 {
            self.next_at = now + WATCH_S;
        }
        if now >= self.next_at {
            self.next_at = now + WATCH_S;
            self.replies = Arc::default();
            read_locks(&self.replies, ctx);
        }
        false
    }
}

/// The question before the agent's server opens; true when the user pressed Open.
pub(super) fn question(ui: &mut Ui, server: &Server, palette: &Palette) -> bool {
    strip(ui, palette, |ui, color| {
        ui.add(Label::new(RichText::new(ASK).size(13.0).color(color)).wrap());
        // Another server is another button: a press that began on the last one's name is not for it.
        ui.push_id(server.origin(), |ui| {
            button(ui, &format!("Open {}", server.origin())).clicked()
        })
        .inner
    })
}

/// The line over an open local server's page.
pub(super) fn network_note(ui: &mut Ui, palette: &Palette) {
    strip(ui, palette, |ui, color| {
        ui.add(Label::new(RichText::new(NETWORK).size(12.0).color(color)).wrap());
        false
    });
}

/// Said when the view did not load an address the page or its server went to.
pub(super) fn refused_note(ui: &mut Ui, palette: &Palette) {
    strip(ui, palette, |ui, color| {
        let text = RichText::new(REFUSED).size(12.0).color(color);
        ui.add(Label::new(text).wrap());
        false
    });
}

/// A box above the page.
fn strip(ui: &mut Ui, palette: &Palette, add: impl FnOnce(&mut Ui, Color32) -> bool) -> bool {
    let color = |name| palette.color(name).unwrap_or(Color32::GRAY);
    Frame::new()
        .outer_margin(Margin::symmetric(12, 6))
        .inner_margin(Margin::symmetric(12, 8))
        .corner_radius(CornerRadius::same(10))
        .fill(color("bg-elev"))
        .stroke(Stroke::new(1.0, color("line-strong")))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui, color("txt-2"))
        })
        .inner
}

/// Asks for both locks; the answers land in `replies`.
fn read_locks(replies: &Arc<Mutex<Replies>>, ctx: &AreaCtx<'_>) {
    read(replies, ctx, "/api/asksage".to_owned(), |r, d| {
        r.only = Some(flag(d, "only"));
    });
    read(replies, ctx, "/api/managed".to_owned(), |r, d| {
        r.managed = Some(flag(d, "asksageOnly"));
    });
}

fn read(
    replies: &Arc<Mutex<Replies>>,
    ctx: &AreaCtx<'_>,
    path: String,
    land: impl FnOnce(&mut Replies, Option<&Value>) + Send + 'static,
) {
    let replies = Arc::clone(replies);
    ctx.engine().call(
        EngineCall::get(path),
        Box::new(move |r| {
            let data = r.ok().and_then(|body| {
                let mut reply: Value = serde_json::from_str(&body).ok()?;
                (reply.get("ok")? == &Value::Bool(true)).then_some(())?;
                Some(reply.get_mut("data")?.take())
            });
            land(
                &mut replies.lock().unwrap_or_else(PoisonError::into_inner),
                data.as_ref(),
            );
        }),
    );
}

/// A lock setting; a reply without it is a failed read, never "off".
fn flag(data: Option<&Value>, key: &str) -> Result<bool, ()> {
    data.and_then(|d| d.get(key)?.as_bool()).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_this_computer_is_known() {
        for here in [
            "https://localhost:1",
            "https://127.9.9.9/",
            "https://[::1]/",
            "https://[::ffff:127.0.0.1]/",
            "http://2130706433/",
            "http://127.1/",
            "http://0.0.0.0/",
            "https://LOCALHOST./",
            "https://a.localhost/",
        ] {
            assert!(points_here(here), "{here}");
        }
        for away in [
            "https://example.com/",
            "http://192.168.1.4/",
            "https://localhost.example/",
        ] {
            assert!(!points_here(away), "{away}");
        }
    }

    #[test]
    fn only_the_three_literal_names_are_this_computer() {
        for (typed, url, port) in [
            ("http://localhost:5173", "http://localhost:5173/", 5173),
            (
                "HTTP://LocalHost:3000/app?q=1",
                "http://localhost:3000/app?q=1",
                3000,
            ),
            ("http://127.0.0.1:8000/", "http://127.0.0.1:8000/", 8000),
            ("http://[::1]:4321/x", "http://localhost:4321/x", 4321),
            ("https://localhost", "https://localhost/", 443),
            ("http://localhost", "http://localhost/", 80),
        ] {
            let got = server(typed).unwrap_or_else(|| panic!("{typed} is refused"));
            assert_eq!((got.url.as_str(), got.port), (url, port), "{typed}");
        }
        for typed in [
            "http://localhost.evil.example:5173/",
            "http://127.0.0.1.nip.io/",
            "http://localhost@evil.example/",
            "http://user@localhost:5173/",
            "http://evil.example/http://localhost:1",
            "http://localhost.:5173/",
            "http://127.1:5173/",
            "http://2130706433/",
            "http://0x7f.0.0.1/",
            "http://0.0.0.0:5173/",
            "http://[::ffff:127.0.0.1]:5173/",
            "http://192.168.1.4:5173/",
            "http://localhost:99999/",
            "http://localhost:5173\\@evil.example/",
            "http://local host/",
            "ftp://localhost/",
            "localhost:5173",
            "file:///tmp/a.html",
        ] {
            assert_eq!(server(typed), None, "{typed}");
        }
    }
}
