// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session Share, host side: the engine calls and what is known about the share.
//!
//! The engine mints the room, keys and links (`/api/collab/*`); this only asks. It fails closed:
//! a share is shown as stopped only after the engine confirmed the stop, Start is offered only
//! while a status read says nothing is shared, and a gated relay is refused here as the engine
//! would refuse it.

use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::remote::CollabShareStatus;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use crate::areas::{AreaCtx, EngineCall, EngineError};

const STATUS: &str = "/api/collab/status";
const START: &str = "/api/collab/start";
const STOP: &str = "/api/collab/stop";
const RELAY: &str = "/api/collab/relay";
/// The roster poll (`setInterval(pollRoster, 2500)`).
pub(super) const POLL_EVERY: f64 = 2.5;

/// The relay form's own refusals (`data-share-relay-save`).
const NO_RELAY_CHOSEN: &str = "Enter a self-hosted wss:// URL, or tick the public relay.";
const NOT_A_WS_URL: &str = "The relay URL must start with wss:// (or ws:// for a local test).";

/// A reply's `data`, or why there is none.
pub(super) type Answer = Result<Value, String>;

/// A reply as it waits to be applied. It is parsed before it gets here: the engine's raw answer
/// holds the room key, and only `CollabShareStatus` redacts it from `Debug`.
#[derive(Debug)]
enum Reply {
    /// A status read, stamped with the generation it was asked in.
    Status(u64, Parsed),
    Started(Parsed),
    Stopped(Parsed),
    /// Whether the answer named the saved relay.
    RelaySaved(Result<bool, String>),
}

/// A share status, or why there is none.
type Parsed = Result<CollabShareStatus, String>;

/// The action in flight; one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Busy {
    Starting,
    Stopping,
    Saving,
}

/// The relay setup form.
#[derive(Debug, Default)]
pub(super) struct RelayForm {
    pub(super) url: String,
    pub(super) public_opt_in: bool,
    pub(super) error: Option<String>,
    /// "Change relay" was pressed while a relay is configured.
    pub(super) changing: bool,
}

#[derive(Debug, Default)]
pub(super) struct Share {
    /// The last status the engine answered.
    pub(super) status: Option<CollabShareStatus>,
    /// Why the last status read failed; `status` may then be out of date.
    pub(super) unread: Option<String>,
    pub(super) busy: Option<Busy>,
    pub(super) form: RelayForm,
    /// Bumped by every action, so a status read asked before it cannot undo it.
    generation: u64,
    polling: bool,
    next_poll: f64,
    inbox: Arc<Mutex<Vec<Reply>>>,
}

pub(super) fn answer(reply: Result<String, EngineError>) -> Answer {
    let body = reply.map_err(|e| e.to_string())?;
    let mut v =
        lucid_base::json::parse(&body).map_err(|_| "The engine did not answer.".to_owned())?;
    if v.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(v.get_mut("data").map(Value::take).unwrap_or_default());
    }
    Err(v
        .get("error")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("The engine refused.")
        .to_owned())
}

fn parse_status(answer: Answer) -> Parsed {
    serde_json::from_value(answer?)
        .map_err(|_| "The engine's share status was not readable.".into())
}

fn failed(ctx: &AreaCtx<'_>, title: &str, why: String) {
    ctx.toast(
        ToastOpts::new(title, why)
            .tone(ToastTone::Danger)
            .timeout(5500.0),
    );
}

impl Share {
    /// Whether a share is live, as last answered.
    pub(super) fn live(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.active)
    }

    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Answer) -> Reply + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(wrap(answer(r)));
            }),
        );
    }

    /// Reads the status when it is due and no action is under way.
    pub(super) fn poll(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        if self.polling || self.busy.is_some() || now < self.next_poll {
            return;
        }
        self.polling = true;
        self.next_poll = now + POLL_EVERY;
        let generation = self.generation;
        self.send(ctx, EngineCall::get(STATUS), move |a| {
            Reply::Status(generation, parse_status(a))
        });
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, busy: Busy, call: EngineCall, wrap: fn(Answer) -> Reply) {
        self.busy = Some(busy);
        self.generation += 1;
        self.polling = false;
        self.send(ctx, call, wrap);
    }

    /// Starts a view-only share. Letting a guest drive needs the guest inbox, which is not ported,
    /// so `allowEdit` is always false.
    pub(super) fn start(&mut self, ctx: &AreaCtx<'_>) {
        if self.busy.is_some() || self.live() {
            return;
        }
        let body = json!({ "allowEdit": false }).to_string();
        self.act(ctx, Busy::Starting, EngineCall::post(START, body), |a| {
            Reply::Started(parse_status(a))
        });
    }

    pub(super) fn stop(&mut self, ctx: &AreaCtx<'_>) {
        if self.busy.is_some() {
            return;
        }
        self.act(ctx, Busy::Stopping, EngineCall::post(STOP, "{}"), |a| {
            Reply::Stopped(parse_status(a))
        });
    }

    /// Saves the relay form, or says what is wrong with it.
    pub(super) fn save_relay(&mut self, ctx: &AreaCtx<'_>) {
        if self.busy.is_some() {
            return;
        }
        let url = self.form.url.trim();
        let public = self.form.public_opt_in;
        let ws = ["ws://", "wss://"].iter().any(|p| {
            url.get(..p.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(p))
        });
        self.form.error = if url.is_empty() && !public {
            Some(NO_RELAY_CHOSEN.into())
        } else if !url.is_empty() && !ws {
            Some(NOT_A_WS_URL.into())
        } else {
            None
        };
        if self.form.error.is_some() {
            return;
        }
        let body = json!({ "url": url, "publicOptIn": public }).to_string();
        self.act(ctx, Busy::Saving, EngineCall::post(RELAY, body), |a| {
            Reply::RelaySaved(a.map(|data| data["relay"].is_object()))
        });
    }

    /// Applies the replies that came in.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) {
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for reply in replies {
            match reply {
                Reply::Status(generation, a) => {
                    if generation != self.generation {
                        continue;
                    }
                    self.polling = false;
                    match a {
                        Ok(status) => {
                            self.status = Some(status);
                            self.unread = None;
                        }
                        Err(why) => self.unread = Some(why),
                    }
                }
                Reply::Started(a) => {
                    self.done();
                    match a {
                        Ok(status) if status.active => {
                            self.apply(status);
                            ctx.toast(
                                ToastOpts::new(
                                    "Sharing started",
                                    "Copy the invite link and send it to your guest.",
                                )
                                .timeout(3200.0),
                            );
                        }
                        Ok(_) => failed(
                            ctx,
                            "Couldn't start sharing",
                            "The relay refused the connection.".into(),
                        ),
                        Err(why) => failed(ctx, "Couldn't start sharing", why),
                    }
                }
                Reply::Stopped(a) => {
                    self.done();
                    match a {
                        Ok(status) if !status.active => {
                            self.apply(status);
                            ctx.toast(
                                ToastOpts::new(
                                    "Sharing stopped",
                                    "The room is closed - guests were disconnected.",
                                )
                                .timeout(2000.0),
                            );
                        }
                        Ok(_) => failed(
                            ctx,
                            "Couldn't stop sharing",
                            "The share is still live.".into(),
                        ),
                        Err(why) => failed(
                            ctx,
                            "Couldn't stop sharing",
                            format!("The share may still be live. {why}"),
                        ),
                    }
                }
                Reply::RelaySaved(a) => {
                    self.done();
                    match a {
                        Ok(true) => {
                            self.form = RelayForm::default();
                            // The setup form must not flash back while the status is read again.
                            self.status = None;
                        }
                        Ok(false) => self.form.error = Some("The relay was not saved.".into()),
                        Err(why) => self.form.error = Some(why),
                    }
                }
            }
        }
    }

    /// The engine is not running: what it last said, links included, may name a room that died
    /// with it. Read again before showing anything.
    pub(super) fn forget(&mut self) {
        self.status = None;
        self.unread = None;
        self.generation += 1;
        self.polling = false;
        self.next_poll = 0.0;
    }

    /// An action was answered: read the status again at once.
    fn done(&mut self) {
        self.busy = None;
        self.next_poll = 0.0;
    }

    /// Hosting here replaced the relay: the form that was changing it is done with.
    pub(super) fn close_form(&mut self) {
        self.form.changing = false;
        self.form.error = None;
    }

    /// The relay changed under the screen: drops what was read and any read under way.
    pub(super) fn refresh(&mut self) {
        self.generation += 1;
        self.polling = false;
        self.next_poll = 0.0;
    }

    /// Takes a start or stop answer, which names no relay: keeps the one already known.
    fn apply(&mut self, mut status: CollabShareStatus) {
        if status.relay.is_none() {
            status.relay = self.status.take().and_then(|s| s.relay);
        }
        self.status = Some(status);
        self.unread = None;
    }
}
