// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Full auto (P-AUTO.FULL2, ADR-0865): what the engine says of it, the risk note, and Share's switch for
//! prompts from an edit link. The window decides nothing: whether full auto is on, may be chosen or was
//! accepted before is the engine's word, and no answer or an unreadable one reads as off and not offered.

use std::sync::{Arc, Mutex, PoisonError};

use egui::Ui;
use lucid_ui_kit::look::look;
use lucid_ui_kit::type_scale::SMALL;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::picker::reply_data;
use crate::areas::fleet::{RiskBox, RiskPress, risk_dialog};
use crate::areas::{AreaCtx, EngineCall};

/// The tip of the badge that opens the switch, while full auto is on.
pub(crate) const ON_TIP: &str =
    "Full auto is on|The agent never asks. Click to change the model, mode or thinking.";
/// The badge's tip while the mode could not be read after full auto was on.
pub(crate) const MAY_BE_ON_TIP: &str =
    "Full auto may be on|The mode could not be read. Click to read it again.";
/// The badge's tip while the mode could not be read.
pub(crate) const UNREAD_TIP: &str =
    "Mode unknown|The mode could not be read. Click to read it again.";
/// Why the choice cannot be made.
pub(crate) const ORG_OFF: &str = "Your organization turned full auto off.";
/// Share's switch: its name, then what it means.
const GUEST_NAME: &str = "Prompts from the edit link follow my full auto";
const GUEST_WARNING: &str =
    "While this chat is in full auto, anyone with that link can run commands on this computer.";
const GUEST_READING: &str = "Reading the full auto setting\u{2026}";
const GUEST_UNREAD: &str = "Could not read the full auto setting";
const GUEST_OFF: &str = "Off, each risky step in this chat waits for you at this desk.";
/// How long a call may take, in seconds, before it is said that nothing came.
const GUEST_WITHIN: f64 = 10.0;

/// `FullAutoState` of a mode answer. The default is what nobody answered: not offered, nothing accepted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FullAutoState {
    /// The organization's policy lets it be chosen.
    pub(crate) allowed: bool,
    /// The risk note was accepted before.
    pub(crate) accepted: bool,
    /// Prompts from an edit link follow the main chat's full auto.
    pub(crate) guests: bool,
}

impl FullAutoState {
    /// Reads `{ allowed, accepted, guests }`; a field that is missing or no boolean is false.
    pub(crate) fn of(v: &Value) -> Self {
        let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
        Self {
            allowed: flag("allowed"),
            accepted: flag("accepted"),
            guests: flag("guests"),
        }
    }
}

/// What `GET /api/modes` says of full auto, for a screen that only shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    /// The main chat runs in full auto now.
    pub(crate) on: bool,
    /// What may be done with it.
    pub(crate) state: FullAutoState,
}

impl Seen {
    /// Reads the answer's `data`.
    pub(crate) fn of(data: &Value) -> Self {
        Self {
            on: data.get("ui").and_then(Value::as_str) == Some("auto"),
            state: FullAutoState::of(data.get("fullAuto").unwrap_or(&Value::Null)),
        }
    }
}

/// What a frame of the risk note came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteAnswer {
    Open,
    Cancel,
    Accept,
}

/// Gives a control the focus back after the note closed. egui counts the closed note as the top modal for
/// one more pass, and takes the focus from everything under it.
#[derive(Debug, Default)]
pub(crate) struct Refocus(Option<(egui::Id, u64)>);

impl Refocus {
    pub(crate) fn later(&mut self, egui: &egui::Context, id: egui::Id) {
        self.0 = Some((id, egui.cumulative_pass_nr() + 2));
        egui.request_repaint();
    }

    /// Call each frame where the control is drawn, before it.
    pub(crate) fn run(&mut self, ui: &Ui) {
        let Some((id, due)) = self.0 else {
            return;
        };
        if ui.ctx().cumulative_pass_nr() >= due {
            ui.memory_mut(|m| m.request_focus(id));
            self.0 = None;
        } else {
            ui.ctx().request_repaint();
        }
    }
}

/// The risk note of full auto (`withAutoRisk`): Fleet's, and one acceptance covers both.
#[derive(Debug)]
pub(crate) struct RiskNote {
    risk: RiskBox,
    /// The control that asked. Its owner gives it the focus back with [`Refocus`].
    pub(crate) opener: egui::Id,
}

impl RiskNote {
    pub(crate) fn opened_by(opener: egui::Id) -> Self {
        Self {
            risk: RiskBox::default(),
            opener,
        }
    }

    /// Draws the note. Accept with "all agents" ticked also turns Fleet's full auto-mode on.
    pub(crate) fn show(&mut self, egui: &egui::Context, ctx: &AreaCtx<'_>) -> NoteAnswer {
        let press = risk_dialog(egui, "main", None, &mut self.risk);
        match press {
            RiskPress::None => NoteAnswer::Open,
            RiskPress::Cancel => NoteAnswer::Cancel,
            RiskPress::Accept => {
                if self.risk.all {
                    let body = json!({ "on": true, "acceptRisk": true }).to_string();
                    // Fleet shows its own state.
                    ctx.engine()
                        .call(EngineCall::post("/api/fleet/auto", body), Box::new(|_| {}));
                }
                NoteAnswer::Accept
            }
        }
    }
}

/// `switchBlocker`'s two answers while a goal loop or a scheduled goal drives the chat (`acp_backend.ts`).
/// A scheduled goal says the first too: it runs as a loop.
const LOOP_OWNS: [&str; 2] = ["a goal loop is running", "an automation is running"];

/// Whether a `/api/session/busy` answer says a loop owns the chat. A mode read then may be the loop's, not
/// the chat's.
pub(crate) fn loop_owns(data: &Value) -> bool {
    let busy = data.get("busy").and_then(Value::as_str);
    busy.is_some_and(|b| LOOP_OWNS.contains(&b))
}

/// An answer about full auto and the number of the call it answers.
type Inbox = Arc<Mutex<Vec<(u64, Result<Value, String>)>>>;

/// Share's switch (`guestAutoHtml`): whether prompts from an edit link follow the main chat's full auto.
#[derive(Debug, Default)]
pub(crate) struct GuestSwitch {
    /// The engine's last word; `None` before one, and after a call that got no answer.
    on: Option<bool>,
    /// The number of the call that is out, and until when it may take.
    out: Option<(u64, f64)>,
    sent: u64,
    /// The pass it was last drawn in: a gap means the panel was closed, and it reads again.
    pass: Option<u64>,
    inbox: Inbox,
}

impl GuestSwitch {
    /// Whether the engine has said how it stands, and no change is on its way. The switch and its warning are drawn then.
    pub(crate) fn is_known(&self) -> bool {
        self.on.is_some() && self.out.is_none()
    }

    fn send(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, call: EngineCall) {
        self.sent += 1;
        self.out = Some((self.sent, ui.input(|i| i.time) + GUEST_WITHIN));
        let (n, inbox) = (self.sent, Arc::clone(&self.inbox));
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let data = reply_data(r).map_err(|e| e.to_string());
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((n, data));
            }),
        );
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let answers =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for (n, data) in answers {
            if self.out.is_none_or(|(out, _)| out != n) {
                continue;
            }
            self.out = None;
            // A read answers `{ fullAuto }`, a write the state itself.
            let guests = data.ok().and_then(|d| {
                let d = d.get("fullAuto").unwrap_or(&d);
                d.get("guests").and_then(Value::as_bool)
            });
            if let Some(g) = guests {
                self.on = Some(g);
            } else if self.on.is_some() {
                ctx.toast(
                    ToastOpts::new(
                        "Not saved",
                        "The engine did not answer, so the switch stands as it was.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
                );
            }
        }
    }

    /// Draws the switch and its words.
    pub(crate) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pass = ui.ctx().cumulative_pass_nr();
        if self.pass.is_none_or(|p| pass > p + 1) {
            self.on = None;
            self.send(ui, ctx, EngineCall::get("/api/modes"));
        }
        self.pass = Some(pass);
        self.drain(ctx);
        if let Some((_, until)) = self.out {
            let left = until - ui.input(|i| i.time);
            if left > 0.0 {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(left));
            } else {
                // A change may have landed all the same: only another read tells.
                (self.out, self.on) = (None, None);
            }
        }
        let l = look(ui.ctx());
        // Without the engine's word there is no box: an unchecked one would say "off", and it is on by default.
        let Some(mut on) = self.on else {
            if self.out.is_some() {
                SMALL.label(ui, GUEST_READING, l.txt_3);
            } else {
                SMALL.label(ui, GUEST_UNREAD, l.red_txt);
                if ui.button("Retry").clicked() {
                    self.send(ui, ctx, EngineCall::get("/api/modes"));
                }
            }
            return;
        };
        let box_ = egui::Checkbox::new(&mut on, GUEST_NAME);
        if ui.add_enabled(self.out.is_none(), box_).changed() {
            let body = json!({ "on": on }).to_string();
            self.send(ui, ctx, EngineCall::post("/api/collab/guest-auto", body));
        }
        for (text, ink) in [(GUEST_WARNING, l.txt), (GUEST_OFF, l.txt_3)] {
            SMALL.label(ui, text, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use super::{GuestSwitch, Seen};
    use crate::areas::{
        AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests, StreamCall,
    };

    /// Guests follow full auto; a write is lost while `lost` is set.
    #[derive(Debug, Default)]
    struct Share {
        lost: Cell<bool>,
        wrote: RefCell<Vec<String>>,
    }

    impl Engine for Share {
        fn call(&self, call: EngineCall, reply: EngineReply) {
            let Some(body) = call.body else {
                return reply(Ok(
                    r#"{"ok":true,"data":{"ui":"agent","fullAuto":{"guests":true}}}"#.to_owned(),
                ));
            };
            self.wrote.borrow_mut().push(body);
            reply(if self.lost.get() {
                Err(EngineError::NotStarted)
            } else {
                Ok(r#"{"ok":true,"data":{"guests":false}}"#.to_owned())
            });
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, _: StreamCall) -> EngineStream {
            EngineStream::new().0
        }
    }

    #[test]
    fn an_answer_without_full_auto_reads_as_off_and_not_offered() {
        for data in [
            serde_json::json!({}),
            serde_json::json!({ "ui": "agent" }),
            serde_json::json!({ "ui": 3, "fullAuto": { "allowed": "yes" } }),
        ] {
            assert_eq!(Seen::of(&data), Seen::default(), "{data}");
        }
    }

    /// Every read fails.
    #[derive(Debug, Default)]
    struct Deaf;

    impl Engine for Deaf {
        fn call(&self, _: EngineCall, reply: EngineReply) {
            reply(Err(EngineError::Failed("no".into())));
        }

        fn is_running(&self) -> bool {
            true
        }

        fn stream(&self, _: StreamCall) -> EngineStream {
            EngineStream::new().0
        }
    }

    #[test]
    fn a_guest_switch_that_could_not_be_read_is_not_drawn_as_off() {
        let requests = Requests::default();
        let mut h = Harness::new_ui_state(
            move |ui, switch: &mut GuestSwitch| {
                let theme = lucid_ui_kit::theme::lucid_dark();
                switch.ui(ui, &AreaCtx::new(theme, &requests, &Deaf));
            },
            GuestSwitch::default(),
        );
        h.run();
        let name = "Prompts from the edit link follow my full auto";
        assert!(h.query_by_label(name).is_none(), "no box without an answer");
        assert!(
            h.query_by_label("Could not read the full auto setting")
                .is_some()
        );
        assert!(h.query_by_label("Retry").is_some());
    }

    #[test]
    fn the_guest_switch_moves_only_when_the_engine_took_it() {
        let requests = Requests::default();
        let mut h = Harness::new_ui_state(
            move |ui, (engine, switch): &mut (Share, GuestSwitch)| {
                let theme = lucid_ui_kit::theme::lucid_dark();
                switch.ui(ui, &AreaCtx::new(theme, &requests, engine));
            },
            (Share::default(), GuestSwitch::default()),
        );
        let name = "Prompts from the edit link follow my full auto";
        let checked =
            |h: &Harness<'_, (Share, GuestSwitch)>| h.get_by_label(name).accesskit_node().toggled();
        h.run();
        let on = checked(&h);
        h.state().0.lost.set(true);
        h.get_by_label(name).click();
        h.run();
        assert_eq!(checked(&h), on, "a lost write leaves it");
        h.state().0.lost.set(false);
        h.get_by_label(name).click();
        h.run();
        assert_ne!(checked(&h), on);
        assert_eq!(h.state().0.wrote.borrow()[1], r#"{"on":false}"#);
    }
}
