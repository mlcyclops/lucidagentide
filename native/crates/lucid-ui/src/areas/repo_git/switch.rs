// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Opening a session and starting a new one (`app.ts` `openSession`, `resumeSession`,
//! `confirmNewSession`, `newSession`, `showSwitchSheet`, `openInSpoke`,
//! `session_consent.ts`): the engine calls and the one dialog they need. The decisions are
//! [`crate::session_switch`]'s.
//!
//! One operation runs at a time and the last click wins: every new one drops the replies of
//! the one before it. The conversation is told with [`ShellEvent`]s, and only after the engine
//! confirmed, so it never shows a session Main did not load.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Key, Label, Modifiers, Rect, RichText, Ui, pos2, vec2};
use lucid_api::sessions::Force;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button};
use serde_json::{Value, json};

use super::sessions::{Listing, SessionRow, reply_data};
use crate::areas::fleet::parse_spawn;
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineStream, ShellEvent, StreamCall, StreamItem};
use crate::session_switch::{
    SwitchAnswer, SwitchGeneration, SwitchLane, SwitchOutcome, SwitchPlan, SwitchSheetCopy,
    SwitchState, plan_session_switch, spoke_name_for, switch_outcome, switch_sheet_copy,
};

/// Widest the dialog draws.
pub(super) const DIALOG_W: f32 = 460.0;
const CONSENT_TITLE: &str = "Open an imported session?";
const NEW_TITLE: &str = "Start a new session?";
const CANNOT_CHECK: &str = "Cannot check the active turn: the engine did not answer";
/// Its height before it was measured once.
const DIALOG_H: f32 = 240.0;
/// Room kept under the dialog, so it sits above the composer.
const DIALOG_LIFT: f32 = 160.0;

const UNCONFIRMED: &str =
    "The engine did not confirm the session switch. Reconnect to check before sending.";

/// `/api/session/busy`.
#[derive(Debug, Clone, Default)]
struct MainState {
    busy: Option<String>,
    session_id: Option<String>,
}

fn parse_main(data: &Value) -> MainState {
    let text = |key| {
        data.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    MainState {
        busy: text("busy"),
        session_id: text("sessionId"),
    }
}

/// The lanes of `/api/fleet/status`.
fn parse_lanes(data: &Value) -> Vec<SwitchLane> {
    let lanes = data.get("lanes").and_then(Value::as_array);
    lanes
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let text = |key| l.get(key).and_then(Value::as_str).map(str::to_owned);
            Some(SwitchLane {
                id: text("id")?,
                session_id: text("sessionId"),
                status: text("status").unwrap_or_default(),
            })
        })
        .collect()
}

/// The body of a switch route: `{ok:true}`, or a refusal with `heldBy` or `busy`
/// (`desktop/dev.ts` `switchRefused`, `sessionHeld`). Anything else is no answer.
fn parse_answer(body: &str) -> SwitchAnswer {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let text = |v: &Value, key| {
        v.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    SwitchAnswer {
        ok: v.get("ok").and_then(Value::as_bool) == Some(true),
        busy: text(&v, "busy"),
        session_id: text(&v, "sessionId"),
        held_by: v.get("heldBy").and_then(|h| text(h, "laneId")),
    }
}

/// `/api/session/busy` gave no usable answer.
#[derive(Debug)]
struct NoAnswer;

/// A session Main was confirmed to hold; `None` is a new one with no id yet.
#[derive(Debug)]
pub(super) struct Landed(pub(super) Option<String>);

/// A reply, landed on the next frame.
#[derive(Debug)]
enum Reply {
    Main(Result<MainState, NoAnswer>),
    Lanes(Vec<SwitchLane>),
    Workspace(Option<String>),
    Spawned(Result<(), String>),
}

/// Replies tagged with the operation that asked for them.
type Inbox = Arc<Mutex<Vec<(u64, Reply)>>>;

/// What runs now.
#[derive(Debug)]
enum Flight {
    /// Asking who holds what before opening `id`.
    Preflight {
        id: String,
        main: Option<Result<MainState, NoAnswer>>,
        lanes: Option<Vec<SwitchLane>>,
    },
    /// Asking whether Main works before a new session.
    NewCheck,
    /// The load or new-session request. A [`StreamCall::Lines`], because a 409's body says why.
    Switch {
        target: Option<String>,
        force: Force,
        answer: EngineStream,
        body: String,
    },
}

/// The one dialog of this flow.
#[derive(Debug)]
enum Dialog {
    /// An imported session asks first (ADR-0682).
    Consent { id: String },
    /// New session over a conversation.
    ConfirmNew,
    /// Main is working (ADR-0403).
    Sheet {
        target: Option<String>,
        copy: SwitchSheetCopy,
        /// Why the agent could not start.
        error: Option<String>,
        /// The spawn is under way.
        starting: bool,
        /// Give the safe choice the keyboard on the next draw.
        focus: bool,
    },
    /// The switch request got no answer.
    Unconfirmed {
        target: Option<String>,
        force: Force,
    },
    /// The turn state could not be read.
    CannotCheck { id: String },
}

pub(super) fn restoring_toast(ctx: &AreaCtx<'_>) {
    ctx.toast(
        ToastOpts::new(
            "Sessions are busy",
            "LUCID is restoring your previous session. Try again in a moment.",
        )
        .tone(ToastTone::Warn),
    );
}

/// A button the dialog was answered with.
#[derive(Debug, Clone, Copy)]
enum Choice {
    Close,
    Open,
    StartNew,
    Spoke,
    Stop,
    Reconnect,
}

/// The session switch flow of the area.
#[derive(Debug, Default)]
pub(super) struct Switcher {
    generation: SwitchGeneration,
    current: u64,
    inbox: Inbox,
    flight: Option<Flight>,
    dialog: Option<Dialog>,
    /// The conversation was told [`ShellEvent::SessionSwitching`] and not yet how it ended.
    unsettled: bool,
    /// The startup recovery holds Main: nothing here may change its session.
    restoring: bool,
    /// [`ShellEvent::SessionSwitching`]s this flow raised and has not yet heard back.
    own_holds: u32,
    /// The session Main holds, as this flow last learned it; the list highlights it.
    landed: Option<Landed>,
    /// Height of the dialog at its last draw.
    height: Option<f32>,
}

/// The sessions on screen: the list, then the search hits, which may be older than it holds,
/// then the Archived group.
pub(super) type Known<'a> = [Option<&'a Listing>; 3];

pub(super) fn row<'a>(list: Known<'a>, id: &str) -> Option<&'a SessionRow> {
    list.into_iter()
        .flatten()
        .flat_map(|l| l.rows.iter().chain(&l.ingest))
        .find(|r| r.id == id)
}

impl Switcher {
    /// Takes the session Main was last confirmed to hold, once.
    pub(super) fn take_landed(&mut self) -> Option<Landed> {
        self.landed.take()
    }

    pub(super) fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    /// The heading of the open dialog.
    pub(super) fn title(&self) -> Option<String> {
        Some(
            match self.dialog.as_ref()? {
                Dialog::Consent { .. } => CONSENT_TITLE,
                Dialog::ConfirmNew => NEW_TITLE,
                Dialog::Sheet { copy, .. } => &copy.title,
                Dialog::Unconfirmed { .. } => UNCONFIRMED,
                Dialog::CannotCheck { .. } => CANNOT_CHECK,
            }
            .to_owned(),
        )
    }

    /// Starts a new operation: earlier replies and the dialog are dropped.
    fn begin(&mut self) {
        self.current = self.generation.begin();
        self.flight = None;
        self.dialog = None;
        self.height = None;
    }

    fn call(&self, ctx: &AreaCtx<'_>, call: EngineCall, map: fn(Option<String>) -> Reply) {
        let (inbox, generation) = (Arc::clone(&self.inbox), self.current);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((generation, map(r.ok())));
            }),
        );
    }

    fn ask_main(&self, ctx: &AreaCtx<'_>) {
        self.call(ctx, EngineCall::get("/api/session/busy"), |body| {
            Reply::Main(
                body.as_deref()
                    .and_then(reply_data)
                    .as_ref()
                    .map(parse_main)
                    .ok_or(NoAnswer),
            )
        });
    }

    /// The conversation was told to wait. If not by this flow, the startup recovery is
    /// restoring the previous session: what is in flight here is dropped, so a switch cannot
    /// end that hold or be undone by the restore.
    pub(super) fn on_switching(&mut self, ctx: &AreaCtx<'_>) {
        // A switch can end in the frame it starts, so `unsettled` cannot tell whose this is.
        if self.own_holds > 0 {
            self.own_holds -= 1;
            return;
        }
        if self.flight.is_some() || self.dialog.is_some() {
            restoring_toast(ctx);
        }
        self.begin();
        self.restoring = true;
    }

    /// Whoever held the conversation let go.
    pub(super) fn on_switch_over(&mut self) {
        self.restoring = false;
    }

    /// A click on the row of session `id`.
    pub(super) fn click(&mut self, id: &str, list: Known<'_>, ctx: &AreaCtx<'_>) {
        if self.restoring {
            restoring_toast(ctx);
            return;
        }
        let clicked = row(list, id);
        if let Some(why) = clicked.and_then(SessionRow::why_closed) {
            ctx.toast(ToastOpts::new("This session can't be opened", why).tone(ToastTone::Warn));
        } else if clicked.is_some_and(|r| r.imported) {
            self.begin();
            self.dialog = Some(Dialog::Consent { id: id.to_owned() });
        } else {
            self.open(id.to_owned(), ctx);
        }
    }

    fn open(&mut self, id: String, ctx: &AreaCtx<'_>) {
        self.begin();
        self.flight = Some(Flight::Preflight {
            id,
            main: None,
            lanes: None,
        });
        self.ask_main(ctx);
        self.call(ctx, EngineCall::get("/api/fleet/status"), |body| {
            let data = body.as_deref().and_then(reply_data);
            // A failed status reads as no lanes: the load route still refuses a held session.
            Reply::Lanes(data.as_ref().map(parse_lanes).unwrap_or_default())
        });
    }

    /// The New session button.
    pub(super) fn new_session(&mut self, ctx: &AreaCtx<'_>) {
        if self.restoring {
            restoring_toast(ctx);
            return;
        }
        self.begin();
        self.flight = Some(Flight::NewCheck);
        self.ask_main(ctx);
    }

    /// Sends the load (`target`) or new-session request and holds the conversation.
    fn send(&mut self, target: Option<String>, force: Force, ctx: &AreaCtx<'_>) {
        self.begin();
        let stop = force == Force::Stop;
        let (path, body) = match &target {
            Some(id) => ("/api/session/load", json!({ "id": id, "force": stop })),
            None => ("/api/newSession", json!({ "force": stop })),
        };
        self.unsettled = true;
        // The startup recovery leaves a thread this takes. With no engine nothing is sent.
        if ctx.engine().is_running() {
            ctx.recovery_moved_on();
        }
        self.own_holds += 1;
        ctx.raise(ShellEvent::SessionSwitching);
        self.flight = Some(Flight::Switch {
            target,
            force,
            answer: ctx.engine().stream(StreamCall::Lines {
                path: path.into(),
                body: body.to_string(),
            }),
            body: String::new(),
        });
    }

    /// The conversation shows `id` now, as Main does.
    fn show(&mut self, id: String, ctx: &AreaCtx<'_>) {
        self.unsettled = false;
        self.landed = Some(Landed(Some(id.clone())));
        ctx.raise(ShellEvent::SessionOpened { id });
        ctx.open(AreaId::Chat);
    }

    /// Nothing more loads. A request this flow superseded may still have landed, so a held
    /// conversation is shown what Main holds.
    fn release(&mut self, main: Option<&str>, ctx: &AreaCtx<'_>) {
        if !std::mem::replace(&mut self.unsettled, false) {
            return;
        }
        ctx.raise(match main {
            Some(id) => ShellEvent::SessionOpened { id: id.to_owned() },
            None => ShellEvent::SessionKept,
        });
    }

    fn sheet(&mut self, target: Option<String>, main: Option<&str>, reason: &str, list: Known<'_>) {
        let main_title = main.and_then(|id| row(list, id)).map(|r| r.title.as_str());
        let target_title = target
            .as_deref()
            .map(|id| row(list, id).map_or("the selected session", |r| r.title.as_str()));
        let mut copy = switch_sheet_copy(main_title, target_title, reason);
        // This composer cannot attach to a lane yet, so the hint must not say it will.
        copy.spoke_hint = copy.spoke_hint.replace(
            ", and this composer drives it.",
            ", which you drive from Fleet.",
        );
        self.dialog = Some(Dialog::Sheet {
            copy,
            target,
            error: None,
            starting: false,
            focus: true,
        });
    }

    /// Applies what arrived since the last frame. True when the list should reload.
    pub(super) fn land(&mut self, list: Known<'_>, ctx: &AreaCtx<'_>) -> bool {
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for (generation, reply) in replies {
            if generation == self.current {
                self.apply(reply, list, ctx);
            }
        }
        self.poll_switch(list, ctx)
    }

    fn apply(&mut self, reply: Reply, list: Known<'_>, ctx: &AreaCtx<'_>) {
        match reply {
            Reply::Main(main) => match &mut self.flight {
                Some(Flight::Preflight { main: slot, .. }) => {
                    *slot = Some(main);
                    self.decide(list, ctx);
                }
                Some(Flight::NewCheck) => self.decide_new(&main.unwrap_or_default(), list, ctx),
                _ => {}
            },
            Reply::Lanes(lanes) => {
                if let Some(Flight::Preflight { lanes: slot, .. }) = &mut self.flight {
                    *slot = Some(lanes);
                    self.decide(list, ctx);
                }
            }
            Reply::Workspace(cwd) => self.spawn(&cwd.unwrap_or_default(), list, ctx),
            Reply::Spawned(Ok(())) => {
                self.dialog = None;
                ctx.toast(ToastOpts::new(
                    "Agent started",
                    "It runs in its own agent while Main keeps working. Drive it from Fleet.",
                ));
                ctx.open(AreaId::Fleet);
            }
            Reply::Spawned(Err(why)) => {
                if let Some(Dialog::Sheet {
                    error, starting, ..
                }) = &mut self.dialog
                {
                    *starting = false;
                    *error = Some(format!("The agent could not start: {why}."));
                }
            }
        }
    }

    /// Both preflight answers are in: do what `planSessionSwitch` says.
    fn decide(&mut self, list: Known<'_>, ctx: &AreaCtx<'_>) {
        if !matches!(
            self.flight,
            Some(Flight::Preflight {
                main: Some(_),
                lanes: Some(_),
                ..
            })
        ) {
            return;
        }
        let Some(Flight::Preflight {
            id,
            main: Some(main),
            lanes: Some(lanes),
        }) = self.flight.take()
        else {
            return;
        };
        let Ok(main) = main else {
            self.dialog = Some(Dialog::CannotCheck { id });
            return;
        };
        let plan = plan_session_switch(&SwitchState {
            busy: main.busy.clone(),
            main_session_id: main.session_id.clone(),
            target_id: id.clone(),
            lanes,
        });
        let kept = main.session_id.as_deref();
        match plan {
            // Main is working on this very session: show its live turn, load nothing.
            SwitchPlan::Load if main.busy.is_some() && kept == Some(id.as_str()) => {
                self.show(id, ctx);
            }
            SwitchPlan::Load => self.send(Some(id), Force::Refuse, ctx),
            SwitchPlan::Promote { .. } => {
                self.release(kept, ctx);
                drive_in_fleet(ctx);
            }
            SwitchPlan::Refuse { reason } => {
                self.release(kept, ctx);
                ctx.toast(
                    ToastOpts::new("This session is running in an agent", reason)
                        .tone(ToastTone::Warn)
                        .timeout(8000.0),
                );
            }
            SwitchPlan::Ask { reason } => {
                self.release(kept, ctx);
                self.sheet(Some(id), kept, &reason, list);
            }
        }
    }

    /// `confirmNewSession`: the sheet while Main works, a question over a conversation,
    /// otherwise just do it.
    fn decide_new(&mut self, main: &MainState, list: Known<'_>, ctx: &AreaCtx<'_>) {
        self.flight = None;
        let kept = main.session_id.as_deref();
        if let Some(reason) = &main.busy {
            self.release(kept, ctx);
            self.sheet(None, kept, reason, list);
        } else if kept.and_then(|id| row(list, id)).is_some() {
            // Only a session with turns is listed.
            self.dialog = Some(Dialog::ConfirmNew);
        } else {
            self.send(None, Force::Refuse, ctx);
        }
    }

    fn poll_switch(&mut self, list: Known<'_>, ctx: &AreaCtx<'_>) -> bool {
        let Some(Flight::Switch { answer, body, .. }) = &mut self.flight else {
            return false;
        };
        let mut ended = false;
        for item in answer.poll() {
            match item {
                StreamItem::Line(line) => body.push_str(&line),
                StreamItem::End(_) => ended = true,
                StreamItem::Event(_) | StreamItem::Stopped(_) => {}
            }
        }
        if !ended {
            return false;
        }
        let Some(Flight::Switch {
            target,
            force,
            body,
            ..
        }) = self.flight.take()
        else {
            return false;
        };
        match switch_outcome(&parse_answer(&body), target.as_deref()) {
            SwitchOutcome::Done => {
                if let Some(id) = target {
                    self.show(id, ctx);
                } else {
                    self.unsettled = false;
                    self.landed = Some(Landed(None));
                    ctx.raise(ShellEvent::SessionReset);
                    ctx.open(AreaId::Chat);
                }
                return true;
            }
            SwitchOutcome::Attach { .. } => {
                self.release(None, ctx);
                drive_in_fleet(ctx);
            }
            SwitchOutcome::ShowHolder { holder_id, reason } => {
                self.show(holder_id.clone(), ctx);
                self.sheet(target, Some(&holder_id), &reason, list);
            }
            SwitchOutcome::Recheck { reason } => {
                self.release(None, ctx);
                self.sheet(target, None, &reason, list);
            }
            SwitchOutcome::Unconfirmed => {
                self.dialog = Some(Dialog::Unconfirmed { target, force });
            }
        }
        false
    }

    /// `openInSpoke`, once the workspace folder is known.
    fn spawn(&mut self, cwd: &str, list: Known<'_>, ctx: &AreaCtx<'_>) {
        let Some(Dialog::Sheet { target, .. }) = &self.dialog else {
            return;
        };
        let mut body = json!({ "cwd": cwd, "name": "New session" });
        if let Some(id) = target {
            let row = row(list, id);
            body["name"] = spoke_name_for(row.map(|r| r.title.as_str())).into();
            body["sessionId"] = id.as_str().into();
            if let Some(model) = row.and_then(SessionRow::model_id) {
                body["model"] = model.into();
            }
        }
        self.call(
            ctx,
            EngineCall::post("/api/fleet/spawn", body.to_string()),
            |reply| {
                Reply::Spawned(
                    reply
                        .as_deref()
                        .map_or_else(|| Err("the engine did not answer".to_owned()), parse_spawn),
                )
            },
        );
    }

    /// Where the dialog floats: centered, above the composer.
    pub(super) fn rect(&self, window: Rect) -> Option<Rect> {
        self.dialog.as_ref()?;
        let width = DIALOG_W.min(window.width() - 32.0);
        let height = self.height.unwrap_or(DIALOG_H);
        let top = (window.max.y - DIALOG_LIFT - height).max(window.min.y + 8.0);
        Some(Rect::from_min_size(
            pos2(window.center().x - width / 2.0, top),
            vec2(width, window.max.y - top),
        ))
    }

    /// Draws the dialog and acts on its answer. True when it closed.
    pub(super) fn dialog_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        let Some(dialog) = &mut self.dialog else {
            return true;
        };
        ui.set_width(ui.available_width());
        let dismissable = !matches!(dialog, Dialog::Unconfirmed { .. });
        let mut choice = (dismissable
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
        .then_some(Choice::Close);
        choice = draw_dialog(ui, ctx, dialog).or(choice);
        let height = ui.min_rect().height() + 16.0;
        if self.height.replace(height) != Some(height) {
            ui.ctx().request_repaint();
        }
        if let Some(choice) = choice {
            self.answer(choice, ctx);
        }
        self.dialog.is_none()
    }

    fn answer(&mut self, choice: Choice, ctx: &AreaCtx<'_>) {
        if let Choice::Spoke = choice {
            if let Some(Dialog::Sheet {
                error, starting, ..
            }) = &mut self.dialog
            {
                *starting = true;
                *error = None;
            }
            self.call(ctx, EngineCall::get("/api/workspace"), |body| {
                let data = body.as_deref().and_then(reply_data);
                Reply::Workspace(data.and_then(|d| d.get("current")?.as_str().map(str::to_owned)))
            });
            return;
        }
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match (choice, dialog) {
            (Choice::Open, Dialog::Consent { id })
            | (Choice::Reconnect, Dialog::CannotCheck { id }) => self.open(id, ctx),
            (Choice::StartNew, Dialog::ConfirmNew) => self.send(None, Force::Refuse, ctx),
            (Choice::Stop, Dialog::Sheet { target, .. }) => self.send(target, Force::Stop, ctx),
            (Choice::Reconnect, Dialog::Unconfirmed { target, force }) => {
                self.send(target, force, ctx);
            }
            // Closed: an agent already starting still appears in Fleet.
            _ => self.begin(),
        }
    }
}

/// A session a lane holds is driven there: this composer cannot attach to a lane yet.
fn drive_in_fleet(ctx: &AreaCtx<'_>) {
    ctx.toast(
        ToastOpts::new(
            "This session is running in an agent",
            "Its card in Fleet drives it.",
        )
        .timeout(8000.0),
    );
    ctx.open(AreaId::Fleet);
}

fn heading(ui: &mut Ui, title: &str, body: &str) {
    ui.add(Label::new(RichText::new(title).strong()).wrap());
    if !body.is_empty() {
        ui.add(Label::new(body).wrap());
    }
}

fn draw_dialog(ui: &mut Ui, ctx: &AreaCtx<'_>, dialog: &mut Dialog) -> Option<Choice> {
    let mut choice = None;
    ui.spacing_mut().item_spacing.y = 8.0;
    let token = |ui: &Ui, name| {
        ctx.palette()
            .color(name)
            .unwrap_or_else(|| ui.visuals().text_color())
    };
    let mut pick = |ui: &mut Ui, label: &str, c: Choice| {
        let b = ui.vertical_centered_justified(|ui| button(ui, label)).inner;
        if b.clicked() {
            choice = Some(c);
        }
        b
    };
    match dialog {
        Dialog::Consent { .. } => {
            heading(
                ui,
                CONSENT_TITLE,
                "It came from a history file, so its content is untrusted. It passed the scanner, but opening it gives its turns to the model as context.",
            );
            pick(ui, "Cancel", Choice::Close);
            pick(ui, "Open", Choice::Open);
        }
        Dialog::ConfirmNew => {
            heading(
                ui,
                NEW_TITLE,
                "The current conversation leaves the composer view. It stays in Sessions history, so you can reopen it.",
            );
            pick(ui, "Start new session", Choice::StartNew);
            pick(ui, "Cancel", Choice::Close);
        }
        Dialog::Sheet {
            copy,
            error,
            starting,
            focus,
            ..
        } => {
            heading(ui, &copy.title, &copy.body);
            ui.add_enabled_ui(!*starting, |ui| {
                let safe = pick(ui, &copy.spoke, Choice::Spoke);
                if std::mem::replace(focus, false) {
                    safe.request_focus();
                }
                let dim = token(ui, "txt-3");
                ui.add(Label::new(RichText::new(&copy.spoke_hint).color(dim)).wrap());
                pick(ui, &copy.stop, Choice::Stop);
                pick(ui, &copy.stay, Choice::Close);
            });
            if let Some(error) = error {
                let red = token(ui, "red");
                ui.add(Label::new(RichText::new(error.as_str()).color(red)).wrap());
            }
        }
        Dialog::Unconfirmed { .. } => {
            heading(ui, UNCONFIRMED, "");
            pick(ui, "Reconnect", Choice::Reconnect);
        }
        Dialog::CannotCheck { .. } => {
            heading(ui, CANNOT_CHECK, "");
            pick(ui, "Reconnect", Choice::Reconnect);
            pick(ui, "Stay here", Choice::Close);
        }
    }
    choice
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_body_keeps_who_holds_the_session() {
        let held = parse_answer(r#"{"ok":false,"heldBy":{"laneId":"l1"},"error":"x"}"#);
        assert_eq!(held.held_by.as_deref(), Some("l1"));
        let busy = parse_answer(r#"{"ok":false,"busy":"a turn is running","sessionId":"s"}"#);
        assert_eq!(busy.busy.as_deref(), Some("a turn is running"));
        assert_eq!(busy.session_id.as_deref(), Some("s"));
        assert!(!busy.ok);
        assert!(!parse_answer("<html>").ok);
        assert!(!parse_answer(r#"{"ok":false,"error":"Could not restore"}"#).ok);
    }
}
