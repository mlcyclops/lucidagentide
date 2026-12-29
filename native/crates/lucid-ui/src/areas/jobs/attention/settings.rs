// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Settings > Notifications (`attentionSettingsHtml`, `attentionSettingChange`, `secNotifications`).

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Checkbox, RichText, Ui};
use serde_json::{Value as Json, json};

use super::{NOTIFY_KINDS, PREFS_KEY, Prefs};
use crate::areas::{AreaCtx, EngineCall};

/// The card's title (`setCard` title).
pub const TITLE: &str = "Notifications";
/// The card's subtitle (`setCard` sub).
pub const SUB: &str = "needs you \u{b7} sound \u{b7} per kind";
/// The master switch's note.
pub(super) const ON_NOTE: &str = "LUCID tells you when an agent needs you, even while its window is in the background. Nothing is shown for the agent you are looking at.";
/// The sound switch's note.
pub(super) const SOUND_NOTE: &str = "the system's notification sound.";
/// The note under the switches.
pub(super) const BELL_NOTE: &str = "The Needs you bell in the title bar lists every open item, whatever these switches say. A failed or canceled turn only marks the bell.";
/// The note a browser view adds.
pub(super) const BROWSER_NOTE: &str = "System notifications come from the LUCID desktop app. In this browser view the bell shows them.";

/// Where the card runs (`bridge.isElectron`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Host {
    /// The desktop app, which shows OS notifications.
    Desktop,
    /// A plain browser view: only the bell shows items, and the card says so.
    Browser,
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq)]
enum Load {
    /// Not asked yet.
    Idle,
    /// Asking the engine.
    Loading,
    /// The stored switches.
    Ready(Prefs),
    /// The engine did not answer.
    Failed(String),
}

/// The Settings > Notifications card (APPB-145).
///
/// Mount: the settings overlay's Appearance category draws it as its `notifications` card
/// (`app.ts` `secNotifications`, searchable as "needs you", "bell", "sound", "stuck") by calling
/// [`NotificationsCard::ui`] each frame inside the card frame it draws for every card, with
/// [`TITLE`] and [`SUB`] as the card heading. Each switch is saved at once as the engine-kept
/// preference [`super::PREFS_KEY`] through `/api/ui/prefs`.
#[derive(Debug)]
pub struct NotificationsCard {
    host: Host,
    load: Load,
    /// Why the last save failed, shown under the switches until the next change.
    save_err: Option<String>,
    /// Saves sent so far; a failure of any but the latest is ignored.
    saves: u64,
    inbox: Arc<Mutex<Vec<Reply>>>,
}

/// A `/api/ui/prefs` reply: the stored switches, or why there are none.
#[derive(Debug)]
enum Reply {
    Read(Result<Prefs, String>),
    Saved(u64, Result<Prefs, String>),
}

impl NotificationsCard {
    /// A card for `host`.
    pub fn new(host: Host) -> Self {
        Self {
            host,
            load: Load::Idle,
            save_err: None,
            saves: 0,
            inbox: Arc::default(),
        }
    }

    /// The switches as last read or saved, `None` while loading or failed.
    pub fn prefs(&self) -> Option<Prefs> {
        match self.load {
            Load::Ready(p) => Some(p),
            _ => None,
        }
    }

    fn call(
        &self,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Result<Prefs, String>) -> Reply + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        let repaint = ui.ctx().clone();
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let p = r.map_err(|e| e.to_string()).and_then(|b| prefs_of(&b));
                let rep = wrap(p);
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(rep);
                repaint.request_repaint();
            }),
        );
    }

    /// Draws the switches and notes; reads the stored switches on first draw.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        // Taken before the loop: a reply handled below may call the engine, which may answer
        // at once and lock the inbox again.
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for rep in replies {
            match rep {
                Reply::Read(Ok(p)) => self.load = Load::Ready(p),
                // A reply to an older save must not undo a newer click: local state wins.
                // An older save's failure needs no reload: every save posts all switches, so
                // the newer one carries them, and a reload now could return the older state.
                Reply::Saved(n, Err(_)) if n != self.saves => {}
                Reply::Saved(_, Ok(_)) => {}
                Reply::Read(Err(e)) => self.load = Load::Failed(e),
                Reply::Saved(_, Err(e)) => {
                    // What the engine holds is the truth: read it back.
                    self.save_err = Some(format!("The change was not saved: {e}"));
                    self.load = Load::Loading;
                    self.call(ui, ctx, EngineCall::get("/api/ui/prefs"), Reply::Read);
                }
            }
        }
        if self.load == Load::Idle {
            self.load = Load::Loading;
            self.call(ui, ctx, EngineCall::get("/api/ui/prefs"), Reply::Read);
        }
        let mut p = match &self.load {
            Load::Ready(p) => *p,
            Load::Idle | Load::Loading => {
                ui.weak("Reading the notification settings...");
                return;
            }
            Load::Failed(e) => {
                ui.label(format!("Could not read the notification settings: {e}"));
                if ui.button("Retry").clicked() {
                    self.load = Load::Idle;
                }
                return;
            }
        };
        let before = p;
        toggle(ui, &mut p.enabled, "Show system notifications", ON_NOTE);
        // `#attnOn` off disables the rest (`disabled` on render).
        ui.add_enabled_ui(before.enabled, |ui| {
            toggle(ui, &mut p.sound, "Play a sound", SOUND_NOTE);
            for (on, kind) in p.kinds.iter_mut().zip(NOTIFY_KINDS) {
                toggle(ui, on, kind.label(), kind.note().unwrap_or_default());
            }
        });
        ui.add_space(6.0);
        ui.weak(BELL_NOTE);
        if self.host == Host::Browser {
            ui.weak(BROWSER_NOTE);
        }
        if let Some(e) = &self.save_err {
            ui.colored_label(
                ctx.palette()
                    .color("red")
                    .unwrap_or(ui.visuals().error_fg_color),
                e,
            );
        }
        if p != before {
            self.save_err = None;
            self.load = Load::Ready(p);
            let body = json!({ "key": PREFS_KEY, "value": p.serialize() }).to_string();
            self.saves += 1;
            let n = self.saves;
            self.call(ui, ctx, EngineCall::post("/api/ui/prefs", body), move |r| {
                Reply::Saved(n, r)
            });
        }
    }
}

/// One `.set-toggle`: the switch with its bold label, the note under it.
fn toggle(ui: &mut Ui, on: &mut bool, label: &str, note: &str) {
    ui.add(Checkbox::new(on, RichText::new(label).strong()));
    ui.indent(label, |ui| ui.weak(note));
}

/// The stored switches in a `/api/ui/prefs` reply (`{ ok, data: { prefs } }`); a missing key is
/// the defaults, a reply with no `prefs` object is an error.
fn prefs_of(body: &str) -> Result<Prefs, String> {
    let j = lucid_base::json::parse(body)
        .map_err(|_| "the engine sent an unreadable reply".to_owned())?;
    match j
        .get("data")
        .and_then(|d| d.get("prefs"))
        .filter(|p| p.is_object())
    {
        Some(prefs) => Ok(Prefs::parse(prefs.get(PREFS_KEY).unwrap_or(&Json::Null))),
        None => Err(j
            .get("error")
            .and_then(Json::as_str)
            .unwrap_or("the engine did not answer")
            .to_owned()),
    }
}
