// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Closing asks first when it would lose work (`confirmWindowClose`, `app.ts`). Every way to close
//! reaches the window as `close_requested`: the title bar's button, Alt+F4, the window manager and
//! Cmd+Q (the app turns it into a close). The answer needs no engine, so a hung one holds nothing.

use egui::{Context, Id, Key, LayerId, Modifiers, Order, TextEdit, Ui, ViewportCommand};
use lucid_ui_kit::parts::{Button, ButtonKind, Dialog, dialog_header};

/// Work that closing the window would lose.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AtRisk {
    /// A turn or a goal loop of the conversation runs.
    Turn,
    /// A Fleet agent works.
    Agent,
    /// The message box holds a prompt that was not sent.
    Composer,
    /// The box of a Fleet agent's card holds unsent text; the agent's name, empty when unknown.
    FleetAgent(String),
    /// Ask Lucid's box holds unsent text.
    AskLucid,
    /// A prompt staged behind a turn has not run.
    Staged,
    /// A prompt held while offline has not been sent.
    Held,
    /// A prompt waits to be sent again: for the link, or for a model or account switch.
    Resend,
}

/// The words of the question: what runs, where unsent text is, and what closing does. A draft in
/// the message box alone reads as in the old app.
fn words(risks: &[AtRisk]) -> String {
    let mut said = Vec::new();
    if risks.contains(&AtRisk::Turn) {
        said.push("A turn is still streaming and will be cut off.".to_owned());
    } else if risks.contains(&AtRisk::Agent) {
        said.push("An agent is still working and will be cut off.".to_owned());
    }
    let agents: Vec<&str> = risks
        .iter()
        .filter_map(|r| match r {
            AtRisk::FleetAgent(name) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let mut places = Vec::new();
    if risks.contains(&AtRisk::Composer) {
        places.push("the composer".to_owned());
    }
    match agents.as_slice() {
        [] => {}
        [""] => places.push("a Fleet agent's box".to_owned()),
        [name] => places.push(format!("the box of agent \"{name}\"")),
        many => places.push(format!("the boxes of {} Fleet agents", many.len())),
    }
    if risks.contains(&AtRisk::AskLucid) {
        places.push("Ask Lucid".to_owned());
    }
    if risks.contains(&AtRisk::Staged) {
        places.push("a staged prompt".to_owned());
    }
    if risks.contains(&AtRisk::Held) {
        places.push("a prompt waiting for the connection".to_owned());
    }
    if risks.contains(&AtRisk::Resend) {
        places.push("a prompt waiting to be sent again".to_owned());
    }
    match places.as_slice() {
        [] => {}
        [one] if one == "the composer" => {
            said.push("You have an unsent prompt in the composer.".to_owned());
        }
        [one] => said.push(format!("You have unsent text in {one}.")),
        [first @ .., last] => said.push(format!(
            "You have unsent text in {} and {last}.",
            first.join(", ")
        )),
    }
    said.push("Closing now loses it.".to_owned());
    said.join(" ")
}

const TITLE: &str = "Close LUCID?";

/// How many passes after "Stay" ask for the keyboard again.
const GIVE_BACK_PASSES: u8 = 3;

fn give_back_id() -> Id {
    Id::unique("lucid-close-give-back")
}

/// The question while it is up.
#[derive(Clone, Debug)]
pub(super) struct Question {
    words: String,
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
    /// The user answered "Stay", and nobody has been told yet; else as `Watching`.
    Stayed,
    /// The question is up.
    Asking(Question),
    /// The user chose, or the app closes itself: the next close goes through.
    Allowed,
}

impl CloseGuard {
    pub(super) fn is_asking(&self) -> bool {
        matches!(self, Self::Asking(_))
    }

    /// Whether the user answered "Stay" since this was last asked.
    pub(super) fn take_stayed(&mut self) -> bool {
        let stayed = matches!(self, Self::Stayed);
        if stayed {
            *self = Self::Watching;
        }
        stayed
    }

    pub(super) fn allow(&mut self) {
        *self = Self::Allowed;
    }

    /// Gives the keyboard back after "Stay". For a pass or two the question's modal layer still
    /// counts, and egui takes focus from whatever lies under it, so asking once is not enough.
    fn give_back(&self, ctx: &Context) {
        let key = give_back_id();
        let Some((id, tries)) = ctx.data(|d| d.get_temp::<(Id, u8)>(key)) else {
            return;
        };
        if tries == 0 || self.is_asking() {
            ctx.data_mut(|d| d.remove::<(Id, u8)>(key));
            return;
        }
        ctx.memory_mut(|m| m.request_focus(id));
        ctx.data_mut(|d| d.insert_temp(key, (id, tries - 1)));
        ctx.request_repaint();
    }

    /// Holds back a close asked for in this pass while `risks` names something it would lose.
    /// Asked again while the question is up, the window stays and no second question opens. It
    /// needs no drawing, so it works for a window that is minimized or covered, which is then
    /// brought up.
    pub(super) fn hold(&mut self, ctx: &Context, risks: impl FnOnce() -> Vec<AtRisk>) {
        // The press on the window's X takes the focus from a text box before the close is asked
        // for, so the last box typed in is noted while it has it.
        self.give_back(ctx);
        let last = Id::unique("lucid-close-last-box");
        let focused = ctx.memory(egui::Memory::focused);
        if let Some(id) = focused.filter(|id| TextEdit::load_state(ctx, *id).is_some()) {
            ctx.data_mut(|d| d.insert_temp(last, id));
        }
        if matches!(self, Self::Allowed) || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if !self.is_asking() {
            let risks = risks();
            if risks.is_empty() {
                return;
            }
            let opener = focused.or_else(|| ctx.data(|d| d.get_temp(last)));
            // Nothing typed now may reach the message box behind the question.
            if let Some(id) = opener {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            *self = Self::Asking(Question {
                words: words(&risks),
                opener,
                focused: Focused::NotYet,
            });
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        // A close from the taskbar of a minimized window: the question must be seen.
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// Escape is "Stay". Read before anything else takes the key: the question lies over all of
    /// it.
    pub(super) fn escape(&mut self, ui: &Ui) {
        if let Self::Asking(q) = self
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            let opener = q.opener;
            self.stay(ui, opener);
        }
    }

    fn stay(&mut self, ui: &Ui, opener: Option<Id>) {
        *self = Self::Stayed;
        if let Some(id) = opener {
            ui.data_mut(|d| d.insert_temp(give_back_id(), (id, GIVE_BACK_PASSES)));
        }
        ui.ctx().request_repaint();
    }

    /// Draws the question. Escape and a press beside it mean "Stay", which also has the keyboard,
    /// so that Enter loses nothing.
    pub(super) fn ui(&mut self, ui: &mut Ui) {
        let Self::Asking(q) = self else { return };
        let opener = q.opener;
        let mut open = true;
        let layer = LayerId::new(Order::Debug, Id::unique("lucid-close-guard"));
        let pressed = Dialog::new(layer.id, TITLE)
            .over_everything()
            .show(ui.ctx(), &mut open, |ui| {
                dialog_header(ui, "close", TITLE, &q.words);
                buttons(ui, &mut q.focused)
            })
            .flatten();
        // Over a tooltip-high layer too, such as a toast's, whatever else asks for the top.
        ui.ctx().move_to_top(layer);
        if pressed == Some(Choice::Close) {
            *self = Self::Allowed;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        } else if pressed == Some(Choice::Stay) || !open {
            self.stay(ui, opener);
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
fn buttons(ui: &mut Ui, focused: &mut Focused) -> Option<Choice> {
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
        // Not in the unseen first pass of a new dialog: nothing keeps the focus there.
        if *focused == Focused::NotYet && !ui.is_sizing_pass() {
            stay.request_focus();
            *focused = Focused::Yes;
        }
        if close.clicked() {
            Some(Choice::Close)
        } else {
            stay.clicked().then_some(Choice::Stay)
        }
    })
    .inner
}
