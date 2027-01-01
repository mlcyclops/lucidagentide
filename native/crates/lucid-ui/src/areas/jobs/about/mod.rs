// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! About, What's new and the update card (`about.ts`, `whats_new.ts`, `release_notes.ts`,
//! `update_card.ts` and their `app.ts` wiring, P-ABOUT.1, P-WHATSNEW.1, P-UPDATE.1).
//!
//! Mounting (none of these is an area of its own):
//! - The shell's left rail draws [`rail_about_button`] and calls [`AboutPanel::open`] on a press,
//!   then calls [`AboutPanel::ui`] every frame over the main area.
//! - At boot the shell calls [`AboutPanel::launch_whats_new`] once settings are read, and again
//!   about 1.5 s later while it answers [`WhatsNewDecision::Wait`].
//! - The shell owns one [`UpdateCard`], feeds it each updater state ([`UpdateCard::set_state`]),
//!   calls [`UpdateCard::ui`] every frame ([`UpdateCard::ui_behind_modal`] while a modal is up), and sends [`UpdateCard::take_choice`] and
//!   [`AboutPanel::take_check_for_updates`] back to the updater. Updater notices go through
//!   [`update_notice_toast`].
//!
//! The updater talks over Electron IPC, not the engine, so this module only reports what the user
//! picked; the engine is called only for the seen version (`POST /api/settings`).

pub mod model;

mod draw;
#[cfg(test)]
mod tests;

use egui::{Id, Rect, Response, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::super::{AreaCtx, AreaId, EngineCall};
pub use model::{
    ReleaseNotes, UpdatePhase, UpdateState, WhatsNewDecision, WhatsNewInput, latest_notes,
    notes_since, release_notes, should_show_whats_new,
};

/// The rail's About button (`#railAbout`): the open-book glyph, with a dot and the name
/// "About, update ready" while `card` is held for lack of room ([`UpdateCard::is_held`]).
/// The shell opens [`AboutPanel::open`] when it is clicked.
pub fn rail_about_button(ui: &mut Ui, ctx: &AreaCtx<'_>, card: &UpdateCard) -> Response {
    draw::rail_button(ui, ctx, card)
}

/// Shows an updater notice ("You have the latest version") as the "Updates" info toast
/// (IPC `lucid:updateNotice`, `initUpdateCard`).
pub fn update_notice_toast(ctx: &AreaCtx<'_>, text: &str) {
    ctx.toast(update_notice(text));
}

/// The toast of [`update_notice_toast`], for the shell between frames.
pub(crate) fn update_notice(text: &str) -> ToastOpts {
    ToastOpts::new("Updates", text)
        .tone(ToastTone::Info)
        .timeout(6000.0)
}

/// An open What's new popup.
#[derive(Debug)]
struct WhatsNew {
    notes: Vec<&'static ReleaseNotes>,
    /// The upgrade popup (not the About replay): closing it shows the "saved in About" hint.
    hint: bool,
}

/// What a press in a panel asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Close,
    Tour,
    Check,
    WhatsNew,
    Link(String),
    OpenAbout,
    HintDone,
}

/// Which panel is up.
#[derive(Debug)]
enum Shown {
    Nothing,
    About,
    WhatsNew(WhatsNew),
}

/// The "What's new is saved in About" hint card.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hint {
    Off,
    /// Shows from the next frame on.
    Due,
    /// Showing since this egui time (gone after 9 s).
    Since(f64),
}

/// About and What's new, single instance each, plus the "What's new is saved in About" hint.
#[derive(Debug)]
pub struct AboutPanel {
    version: String,
    can_update: bool,
    shown: Shown,
    hint: Hint,
    check: bool,
    /// Focus before a panel opened, given back on close.
    prior: Option<Id>,
    /// Focus to give back next frame, once the modal layer is gone.
    restore: Option<Id>,
    took_focus: bool,
}

impl AboutPanel {
    /// Panels for app version `version` (`APP_VERSION`, shown as `v<version>`).
    pub fn new(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            can_update: false,
            shown: Shown::Nothing,
            hint: Hint::Off,
            check: false,
            prior: None,
            restore: None,
            took_focus: false,
        }
    }

    /// The version About shows and What's new replays, once the engine named it.
    pub fn set_version(&mut self, version: impl Into<String>) {
        self.version = version.into();
    }

    /// Call when the updater answers that this build can check for updates (packaged and not
    /// managed by IT, `canCheckForUpdates`): only then does About show "Check for updates".
    pub fn allow_update_checks(&mut self) {
        self.can_update = true;
    }

    /// Opens About (replacing What's new); does nothing while About is open.
    pub fn open(&mut self) {
        if !matches!(self.shown, Shown::About) {
            self.shown = Shown::About;
            self.took_focus = false;
        }
    }

    /// Whether About or What's new is on screen (the update card holds meanwhile).
    pub fn is_open(&self) -> bool {
        !matches!(self.shown, Shown::Nothing)
    }

    /// Opens What's new over `notes` as a replay (no hint on close); nothing when a panel is
    /// open already or `notes` is empty.
    pub fn open_whats_new(&mut self, notes: Vec<&'static ReleaseNotes>) {
        if self.is_open() || notes.is_empty() {
            return;
        }
        self.shown = Shown::WhatsNew(WhatsNew { notes, hint: false });
        self.took_focus = false;
    }

    /// The boot decision (`maybeWhatsNew`): records the version in the engine settings on
    /// [`WhatsNewDecision::Show`] and [`WhatsNewDecision::Record`], and opens the popup on Show.
    /// On Wait the shell calls again shortly. `input.current` is normally this panel's version.
    pub fn launch_whats_new(
        &mut self,
        ctx: &AreaCtx<'_>,
        input: &WhatsNewInput<'_>,
    ) -> WhatsNewDecision {
        let notes = release_notes();
        // An open About or What's new counts as a modal on screen (app.ts `.modal-ov`).
        let mut input = *input;
        input.onboarding_active |= self.is_open();
        let d = should_show_whats_new(&input, notes);
        if matches!(d, WhatsNewDecision::Show | WhatsNewDecision::Record) {
            let body = serde_json::json!({ "whatsNewSeen": input.current }).to_string();
            // Fire and forget, as app.ts does (`.catch(() => null)`).
            ctx.engine()
                .call(EngineCall::post("/api/settings", body), Box::new(|_| {}));
        }
        if d == WhatsNewDecision::Show {
            let seen = input.seen.filter(|s| !s.is_empty());
            self.open_whats_new(notes_since(seen, input.current, notes));
            if let Shown::WhatsNew(w) = &mut self.shown {
                w.hint = true;
            }
        }
        d
    }

    /// Takes a press on "Check for updates"; the shell then asks the updater to check
    /// (`checkForUpdates`), which shows the card with `manual` set.
    pub fn take_check_for_updates(&mut self) -> bool {
        std::mem::take(&mut self.check)
    }

    /// Draws whichever panel is open and the hint card. Call every frame.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if let Some(id) = self.restore.take().filter(|_| !self.is_open()) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        if !self.is_open() && self.hint == Hint::Off {
            return;
        }
        if self.is_open() && self.prior.is_none() && !self.took_focus {
            self.prior = ui.memory(egui::Memory::focused);
        }
        let mut acts = Vec::new();
        match &self.shown {
            Shown::About => {
                let check = self.can_update.then_some(Act::Check);
                acts.extend(draw::about(
                    ui,
                    ctx,
                    &self.version,
                    check,
                    &mut self.took_focus,
                ));
            }
            Shown::WhatsNew(w) => {
                acts.extend(draw::whats_new(ui, ctx, &w.notes, &mut self.took_focus));
            }
            Shown::Nothing => {}
        }
        let now = ui.input(|i| i.time);
        if self.hint == Hint::Due {
            self.hint = Hint::Since(now);
        }
        if let Hint::Since(since) = self.hint {
            if now - since > 9.0 {
                self.hint = Hint::Off;
            } else {
                acts.extend(draw::hint(ui, ctx));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        for a in acts {
            self.act(ui, ctx, a);
        }
    }

    fn act(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, a: Act) {
        match a {
            Act::Link(url) => {
                // Our own constants and manifest links that passed `safe_link`; a refusal opens nothing.
                let _ = ctx.open_external(&url);
                return;
            }
            Act::OpenAbout => {
                self.hint = Hint::Off;
                self.open();
                return;
            }
            Act::HintDone => {
                self.hint = Hint::Off;
                return;
            }
            Act::Tour => ctx.open(AreaId::Onboarding),
            Act::Check => self.check = true,
            Act::Close | Act::WhatsNew => {}
        }
        match std::mem::replace(&mut self.shown, Shown::Nothing) {
            Shown::About if a == Act::WhatsNew => {
                // Read-only replay: the seen version is not touched. Focus stays owed to `prior`
                // unless there is nothing to replay.
                self.open_whats_new(latest_notes(&self.version, release_notes()));
                if self.is_open() {
                    return;
                }
            }
            Shown::WhatsNew(w) if w.hint => self.hint = Hint::Due,
            _ => {}
        }
        self.restore = self.prior.take();
        if self.restore.is_some() {
            ui.ctx().request_repaint();
        }
    }
}

/// The update card (`renderUpdateCard`): title, Download / Verify / Ready steps, the bar with
/// percent and time left, the detail line and the updater's choices.
#[derive(Debug, Default)]
pub struct UpdateCard {
    state: Option<UpdateState>,
    /// Percent shown, kept from going back within one version and phase.
    pct: u8,
    held: bool,
    choice: Option<(String, usize)>,
    announce: Option<String>,
    /// The choice to focus once the card is placed (a manual check focuses Later).
    focus: Option<usize>,
    /// A choice had focus last frame (Esc picks Later then).
    had_focus: bool,
    prior: Option<Id>,
}

impl UpdateCard {
    /// A hidden card.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows, repaints or (`None`) hides the card with the updater's latest state.
    pub fn set_state(&mut self, s: Option<UpdateState>) {
        let Some(s) = s else {
            *self = Self {
                announce: self.announce.take(),
                ..Self::default()
            };
            return;
        };
        let same_run = self
            .state
            .as_ref()
            .is_some_and(|o| o.version == s.version && o.phase == s.phase);
        self.pct = if same_run {
            self.pct.max(s.pct())
        } else {
            s.pct()
        };
        let fresh = self.state.is_none();
        let rebuilt = self
            .state
            .as_ref()
            .is_none_or(|o| o.choices != s.choices || (s.manual && !o.manual));
        if fresh && !s.manual && s.phase == UpdatePhase::Ready {
            self.announce = Some(model::ready_announcement(&s.version));
        }
        if rebuilt && s.manual && !s.choices.is_empty() {
            self.focus = Some(s.choices.len() - 1);
        }
        self.state = Some(s);
    }

    /// Whether the card wants to show but has no room clear of the avoided controls (the rail's
    /// About button flags it then).
    pub fn is_held(&self) -> bool {
        self.held
    }

    /// The version of the card and the index of the choice picked, to send back as `updateChoice`; the card is gone
    /// then. The version tells a press on this card from one on the card that replaces it.
    pub fn take_choice(&mut self) -> Option<(String, usize)> {
        self.choice.take()
    }

    /// The rail About button's accessible name (`heldFlag`).
    pub fn rail_label(&self) -> &'static str {
        if self.held {
            "About, update ready"
        } else {
            "About"
        }
    }

    /// The polite live-region line, "Update `<v>` ready", once an unasked update is ready.
    pub fn announcement(&self) -> Option<&str> {
        self.announce.as_deref()
    }

    /// Call instead of [`Self::ui`] while a modal is open (About included): the card hides
    /// like it does behind a blocking dialog, and the rail is not flagged.
    pub fn ui_behind_modal(&mut self, ui: &mut Ui) {
        self.announce_region(ui);
        self.held = false;
        // A hidden card has no focus, so the Esc that closes the modal is not its Later.
        self.had_focus = false;
    }

    fn announce_region(&self, ui: &mut Ui) {
        if let Some(text) = &self.announce {
            draw::live_region(ui, text);
        }
    }

    /// Draws the card parked clear of `avoid` (Ask Lucid, the composer, the rail, in window
    /// coordinates), or holds it when no spot clears them all.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, avoid: &[Rect]) {
        self.announce_region(ui);
        self.held = false;
        let Some(s) = &self.state else {
            return;
        };
        let view = ui.ctx().content_rect().size();
        let size = draw::card_size(ui, s);
        let spot = model::place_card(size, view, avoid);
        self.held = spot.is_none();
        let Some(spot) = spot else {
            self.had_focus = false;
            return;
        };
        if self.focus.is_some() && self.prior.is_none() {
            self.prior = ui.memory(egui::Memory::focused);
        }
        let picked = draw::card(
            ui,
            ctx,
            s,
            self.pct,
            spot.rect(size, view),
            &mut self.focus,
            &mut self.had_focus,
        );
        if let Some(i) = picked {
            self.choice = Some((s.version.clone(), i));
            if let Some(id) = self.prior.take() {
                ui.memory_mut(|m| m.request_focus(id));
            }
            self.state = None;
            self.held = false;
            self.focus = None;
        }
    }
}
