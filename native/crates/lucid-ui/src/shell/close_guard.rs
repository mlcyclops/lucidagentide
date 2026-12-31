// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Closing asks first when it would lose work (`confirmWindowClose`, `app.ts`). Every way to close
//! reaches the window as `close_requested`: the title bar's button, Alt+F4, the window manager and
//! Cmd+Q (the app turns it into a close). The answer needs no engine, so a hung one holds nothing.

use egui::{Id, Key, Modifiers, Ui, ViewportCommand};
use lucid_ui_kit::parts::{Button, ButtonKind, Dialog, dialog_header};

/// Work that closing the window would lose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AtRisk {
    /// A turn or a goal loop of the conversation runs.
    Turn,
    /// A Fleet agent works.
    Agent,
    /// The message box holds a prompt that was not sent.
    Draft,
}

impl AtRisk {
    /// `{reason} Closing now loses it.`
    fn text(self) -> &'static str {
        match self {
            Self::Turn => "A turn is still streaming and will be cut off. Closing now loses it.",
            Self::Agent => "An agent is still working and will be cut off. Closing now loses it.",
            Self::Draft => "You have an unsent prompt in the composer. Closing now loses it.",
        }
    }
}

const TITLE: &str = "Close LUCID?";

/// The question while it is up.
#[derive(Clone, Copy, Debug)]
pub(super) struct Question {
    risk: AtRisk,
    /// What had the keyboard; "Stay" gives it back.
    opener: Option<Id>,
    /// Whether the dialog has taken the keyboard.
    focused: Focused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focused {
    NotYet,
    Yes,
}

/// Where the question stands.
#[derive(Debug, Default)]
pub(super) enum CloseGuard {
    /// A close goes through when nothing is at risk.
    #[default]
    Watching,
    /// The question is up.
    Asking(Question),
    /// The user chose, or the app closes itself: the next close goes through.
    Allowed,
}

impl CloseGuard {
    pub(super) fn is_asking(&self) -> bool {
        matches!(self, Self::Asking(_))
    }

    pub(super) fn allow(&mut self) {
        *self = Self::Allowed;
    }

    /// Holds back a close asked for in this frame while `risk` says what it would lose. Asked
    /// again while the question is up, the window stays and no second question opens.
    pub(super) fn hold(&mut self, ui: &Ui, risk: impl FnOnce() -> Option<AtRisk>) {
        // Read before anything else takes the key: the question lies over all of it.
        if let Self::Asking(q) = *self
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.stay(ui, q);
        }
        if matches!(self, Self::Allowed) || !ui.input(|i| i.viewport().close_requested()) {
            return;
        }
        if !self.is_asking() {
            let Some(risk) = risk() else { return };
            let opener = ui.memory(egui::Memory::focused);
            // Nothing typed now may reach the message box behind the question.
            if let Some(id) = opener {
                ui.memory_mut(|m| m.surrender_focus(id));
            }
            *self = Self::Asking(Question {
                risk,
                opener,
                focused: Focused::NotYet,
            });
        }
        ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
        // A close from the taskbar of a minimized window: the question must be seen.
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Minimized(false));
        ui.ctx().send_viewport_cmd(ViewportCommand::Focus);
        ui.ctx().request_repaint();
    }

    fn stay(&mut self, ui: &Ui, q: Question) {
        *self = Self::Watching;
        if let Some(id) = q.opener {
            ui.memory_mut(|m| m.request_focus(id));
        }
        ui.ctx().request_repaint();
    }

    /// Draws the question. Escape and a press beside it mean "Stay", which also has the keyboard,
    /// so that Enter loses nothing.
    pub(super) fn ui(&mut self, ui: &mut Ui) {
        let Self::Asking(q) = *self else { return };
        let mut open = true;
        let pressed = Dialog::new(Id::unique("lucid-close-guard"), TITLE)
            .show(ui.ctx(), &mut open, |ui| {
                dialog_header(ui, "close", TITLE, q.risk.text());
                buttons(ui, q.focused)
            })
            .flatten();
        if let Self::Asking(q) = self {
            q.focused = Focused::Yes;
        }
        if pressed == Some(Choice::Close) {
            *self = Self::Allowed;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        } else if pressed == Some(Choice::Stay) || !open {
            self.stay(ui, q);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Close,
    Stay,
}

/// `.modal-actions`, as [`lucid_ui_kit::parts::dialog_actions`] draws it, but "Stay" takes the
/// keyboard when the dialog opens.
fn buttons(ui: &mut Ui, focused: Focused) -> Option<Choice> {
    const GAP: f32 = 9.0;
    let close = Button::new("Close anyway")
        .kind(ButtonKind::Danger)
        .in_dialog();
    let stay = Button::new("Stay").in_dialog();
    let wide = close.measure(ui) + GAP + stay.measure(ui);
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(((ui.available_width() - wide) / 2.0).max(0.0));
        let close = ui.add(close);
        ui.add_space(GAP);
        let stay = ui.add(stay);
        if focused == Focused::NotYet {
            stay.request_focus();
        }
        if close.clicked() {
            Some(Choice::Close)
        } else {
            stay.clicked().then_some(Choice::Stay)
        }
    })
    .inner
}
