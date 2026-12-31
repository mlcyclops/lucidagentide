// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A developer's server on this computer (`http://localhost:PORT`): what may open, and the check
//! before it does. Only the three literal names `localhost`, `127.0.0.1` and `[::1]` count. The
//! check asks, in this order, whether CUI lockdown is off, whether the egress rules allow the
//! address, and whether the server answers (`/api/preview/probe?remote=1`, asked again for a server
//! that is still starting). See `PORTING.md`.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Context, Id};
use lucid_api::knowledge::encode_uri_component;
use lucid_base::url_policy::{PLUGIN_PORT_MAX, PLUGIN_PORT_MIN, external_http_url};
use serde_json::Value;

use super::gate;
use crate::areas::{AreaCtx, EngineCall};
use crate::preview_curtain::{PROBE_RETRIES, PROBE_RETRY_MS, should_reprobe};

/// Engine, relay and whisper ports of a LUCID on this computer, its own or another install's.
const LUCID_PORTS: [u16; 6] = [5319, 5320, 8790, 8791, 9111, 9112];
const NAMES: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];
const LOCKED: &str = "CUI lockdown is on, and a local server's page can reach the network";
const NO_LOCK_ANSWER: &str = "the lockdown settings could not be read";
const OWN_PORT: &str = "that port belongs to LUCID";

/// An address of a server on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Server {
    /// As typed.
    typed: String,
    /// What the web view loads.
    pub(super) url: String,
    port: u16,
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
    Some(Server {
        typed: target.to_owned(),
        url,
        port,
    })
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
        self.read(ctx, "/api/asksage".to_owned(), |r, d| {
            r.only = Some(flag(d, "only"));
        });
        self.read(ctx, "/api/managed".to_owned(), |r, d| {
            r.managed = Some(flag(d, "asksageOnly"));
        });
        let path = format!(
            "/api/preview/egress-check?url={}",
            encode_uri_component(&self.server.typed)
        );
        self.read(ctx, path, |r, d| {
            r.allowed = Some(d.and_then(|d| d.get("allow")?.as_bool()));
        });
    }

    fn read(
        &self,
        ctx: &AreaCtx<'_>,
        path: String,
        land: impl FnOnce(&mut Replies, Option<&Value>) + Send + 'static,
    ) {
        let replies = Arc::clone(&self.replies);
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

    fn probe(&mut self, ctx: &AreaCtx<'_>) {
        self.probed = true;
        let replies = Arc::clone(&self.replies);
        let path = format!(
            "/api/preview/probe?path={}&remote=1",
            encode_uri_component(&self.server.typed)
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

/// A lock setting; a reply without it is a failed read, never "off".
fn flag(data: Option<&Value>, key: &str) -> Result<bool, ()> {
    data.and_then(|d| d.get(key)?.as_bool()).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
