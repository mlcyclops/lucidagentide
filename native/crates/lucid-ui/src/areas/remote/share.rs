// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session Share, host side: the engine calls and what is known about the share.
//!
//! The engine mints the room, keys and links (`/api/collab/*`); this only asks. It fails closed:
//! a share is shown as stopped only after the engine confirmed the stop, Start is offered only
//! while a status read says nothing is shared, and a gated relay is refused here as the engine
//! would refuse it. Whether guests may drive is what the engine says of the live share, never
//! what was ticked here.

use std::sync::{Arc, Mutex, PoisonError};

use crate::areas::providers::full_auto::GuestSwitch;
use lucid_api::remote::{CollabParticipant, CollabRelay, CollabShareStatus};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use crate::areas::providers::picker_families::parse_favs;
use crate::areas::{AreaCtx, EngineCall, EngineError};

const STATUS: &str = "/api/collab/status";
const START: &str = "/api/collab/start";
const STOP: &str = "/api/collab/stop";
const RELAY: &str = "/api/collab/relay";
/// The roster poll (`setInterval(pollRoster, 2500)`).
const POLL_EVERY: f64 = 2.5;
/// The guest inbox poll (`startCollabHostPoll`): a share that guests may drive is read this often
/// even with the dock closed.
const INBOX_EVERY: f64 = 2.0;
/// How long a status read may take, and a start, stop or relay change.
pub(super) const READ_WITHIN: f64 = 10.0;
pub(super) const ACT_WITHIN: f64 = 30.0;
pub(super) const NO_ANSWER: &str = "The engine has not answered yet.";
/// The favorite models a guest's picker offers (`FAVS_KEY`).
const FAVS_KEY: &str = "lucid.model-favs";
/// `SHARE_SNAPSHOT_KEY`: what the dock paints before the first answer. Never a link or a key.
const SNAPSHOT_KEY: &str = "lucid.shareDock.snapshot";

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
#[expect(clippy::struct_excessive_bools, reason = "independent flags")]
pub(super) struct Share {
    /// The last status the engine answered.
    pub(super) status: Option<CollabShareStatus>,
    /// Why the last status read failed; `status` may then be out of date.
    pub(super) unread: Option<String>,
    pub(super) busy: Option<Busy>,
    /// A Stop got no answer or failed: `status` may be out of date until it is read again.
    pub(super) stop_unsure: bool,
    pub(super) form: RelayForm,
    /// "Let a guest drive this session" for the next share.
    pub(super) allow_edit: bool,
    /// Whether prompts from an edit link follow the main chat's full auto (P-AUTO.FULL2).
    pub(super) guest_auto: GuestSwitch,
    /// `status` is the relay of the last run, not an answer: it is painted, never acted on.
    pub(super) cached: bool,
    /// The snapshot last written, so an unchanged relay is not written again.
    snapshot: Option<String>,
    /// The engine said guests may drive: their inbox is due.
    inbox_due: bool,
    /// When the action under way began.
    busy_at: f64,
    /// Bumped by every action, so a status read asked before it cannot undo it.
    generation: u64,
    polling: bool,
    /// When the status was last asked for; `None` asks at once.
    asked_at: Option<f64>,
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

    /// Who is here, as last answered.
    pub(super) fn guests(&self) -> &[CollabParticipant] {
        self.status.as_ref().map_or(&[], |s| &s.participants)
    }

    /// Whether guests may drive this machine: a live share the engine says allows it.
    pub(super) fn drives(&self) -> bool {
        self.live()
            && self
                .status
                .as_ref()
                .is_some_and(|s| s.allow_edit == Some(true))
    }

    /// Bumped whenever what was asked before no longer counts.
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the guest inbox should be read now; true once per status answer.
    pub(super) fn take_inbox_due(&mut self) -> bool {
        std::mem::take(&mut self.inbox_due)
    }

    /// Reads the status when it is due: once at the start, on [`Self::refresh`], and while a share
    /// is live as long as someone looks (`watched`) or guests may drive it. Returns when to come
    /// back.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "whether the dock or its pill shows"
    )]
    pub(super) fn poll(&mut self, ctx: &AreaCtx<'_>, watched: bool) -> Option<f64> {
        let now = ctx.time();
        if let Some(busy) = self.busy {
            let due = self.busy_at + ACT_WITHIN;
            if now < due {
                return Some(due);
            }
            // A late answer is still taken when it comes.
            self.busy = None;
            self.asked_at = None;
            let title = match busy {
                Busy::Starting => "Couldn't start sharing",
                Busy::Stopping => "Couldn't stop sharing",
                Busy::Saving => "Couldn't save the relay",
            };
            self.stop_unsure = busy == Busy::Stopping;
            failed(ctx, title, format!("{NO_ANSWER} The share may be live."));
        }
        let asked = self.asked_at.unwrap_or(f64::NEG_INFINITY);
        if self.polling {
            if now < asked + READ_WITHIN {
                return Some(asked + READ_WITHIN);
            }
            self.generation += 1;
            self.unread = Some(NO_ANSWER.to_owned());
        } else if self.asked_at.is_some() {
            let every = if self.drives() {
                INBOX_EVERY
            } else if watched && (self.live() || self.unread.is_some()) {
                POLL_EVERY
            } else {
                return None;
            };
            if now < asked + every {
                return Some(asked + every);
            }
        }
        self.polling = true;
        self.asked_at = Some(now);
        let generation = self.generation;
        self.send(ctx, EngineCall::get(STATUS), move |a| {
            Reply::Status(generation, parse_status(a))
        });
        Some(now + READ_WITHIN)
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, busy: Busy, call: EngineCall, wrap: fn(Answer) -> Reply) {
        self.busy = Some(busy);
        self.busy_at = ctx.time();
        self.generation += 1;
        self.polling = false;
        self.send(ctx, call, wrap);
    }

    /// Whether what a guest may do is known and said. One who only watches needs no such words.
    pub(super) fn is_told(&self) -> bool {
        !self.allow_edit || self.guest_auto.is_known()
    }

    /// Starts a share; guests may drive it when the box was ticked. The favorites go with it: a
    /// guest who may drive picks a model from them.
    pub(super) fn start(&mut self, ctx: &AreaCtx<'_>) {
        if self.busy.is_some()
            || self.live()
            || self.cached
            || self.unread.is_some()
            || !self.is_told()
        {
            return;
        }
        let favs = parse_favs(ctx.prefs().get(FAVS_KEY).as_deref());
        let body = json!({ "allowEdit": self.allow_edit, "favModels": favs }).to_string();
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
                            self.keep_snapshot(ctx, status.relay.as_ref());
                            self.status = Some(status);
                            self.cached = false;
                            self.unread = None;
                            self.stop_unsure = false;
                            self.inbox_due = self.drives();
                        }
                        Err(why) => self.unread = Some(why),
                    }
                }
                Reply::Started(a) => {
                    self.done();
                    match a {
                        Ok(status) if status.active => {
                            self.apply(status);
                            // What the engine started, not what was ticked.
                            let (title, desc) = if self.drives() {
                                (
                                    "Sharing started (edit)",
                                    "Guests with this link can drive the session.",
                                )
                            } else {
                                (
                                    "Sharing started",
                                    "Copy the invite link and send it to your guest.",
                                )
                            };
                            ctx.toast(ToastOpts::new(title, desc).timeout(3200.0));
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
                            self.stop_unsure = false;
                            self.apply(status);
                            ctx.toast(
                                ToastOpts::new(
                                    "Sharing stopped",
                                    "The room is closed - guests were disconnected.",
                                )
                                .timeout(2000.0),
                            );
                        }
                        Ok(_) => {
                            self.stop_unsure = false;
                            failed(
                                ctx,
                                "Couldn't stop sharing",
                                "The share is still live.".into(),
                            );
                        }
                        Err(why) => {
                            self.stop_unsure = true;
                            failed(
                                ctx,
                                "Couldn't stop sharing",
                                format!("The share may still be live. {why}"),
                            );
                        }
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

    /// Paints the relay of the last run until the engine answers (`cachedShareSnapshot`).
    pub(super) fn show_cached(&mut self, ctx: &AreaCtx<'_>) {
        if self.status.is_some() {
            return;
        }
        let relay = ctx
            .prefs()
            .get(SNAPSHOT_KEY)
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .map(|mut v| v["relay"].take())
            .filter(Value::is_object);
        let Some(relay) = relay else { return };
        let idle =
            json!({ "active": false, "participantCount": 0, "participants": [], "relay": relay });
        self.status = serde_json::from_value(idle).ok();
        self.cached = self.status.is_some();
    }

    /// Keeps the relay's name for the next first paint. Its addresses stay out: they can carry a
    /// password.
    fn keep_snapshot(&mut self, ctx: &AreaCtx<'_>, relay: Option<&CollabRelay>) {
        let relay = relay.map(|r| {
            json!({
                "wsBase": "", "httpBase": "",
                "label": r.label, "source": r.source, "gated": r.gated,
            })
        });
        let raw = json!({ "relay": relay }).to_string();
        if self.snapshot.as_ref() != Some(&raw) && ctx.prefs().set(SNAPSHOT_KEY, &raw).is_ok() {
            self.snapshot = Some(raw);
        }
    }

    /// The engine is not running: what it last said, links included, may name a room that died
    /// with it. Read again before showing anything.
    pub(super) fn forget(&mut self) {
        self.status = None;
        self.cached = false;
        self.unread = None;
        self.busy = None;
        self.refresh();
    }

    /// An action was answered: read the status again at once.
    fn done(&mut self) {
        self.busy = None;
        self.asked_at = None;
    }

    /// Hosting here replaced the relay: the form that was changing it is done with.
    pub(super) fn close_form(&mut self) {
        self.form.changing = false;
        self.form.error = None;
    }

    /// What was read may be out of date: drops any read under way and reads again.
    pub(super) fn refresh(&mut self) {
        self.generation += 1;
        self.polling = false;
        self.asked_at = None;
        self.inbox_due = false;
    }

    /// [`Self::refresh`], unless an answer is already on its way.
    pub(super) fn refresh_unless_asked(&mut self) {
        if !self.polling && self.busy.is_none() {
            self.refresh();
        }
    }

    /// Takes a start or stop answer, which names no relay: keeps the one already known.
    fn apply(&mut self, mut status: CollabShareStatus) {
        if status.relay.is_none() {
            status.relay = self.status.take().and_then(|s| s.relay);
        }
        self.status = Some(status);
        self.cached = false;
        self.unread = None;
    }
}
