// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The staged-prompt stack above the composer (`renderQueued` and `openQueuedMenu` in app.ts): one
//! pill per item in run order with its mode badge, the ellipsized prompt (full text on hover), an
//! image count, Update and Send now on "next turn" items, remove, and a context menu with Copy
//! prompt, Copy and remove, and Steer running turn.

use egui::{Align, Frame, Layout, RichText, Sense, Ui};
use lucid_ui_kit::widgets::{button, icon_button, one_line_label, tooltip};

use super::super::queue::{QueueEntry, QueueMode, can_steer};

/// What the user asked of one staged item (by index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum QueueAct {
    /// Remove it.
    Remove(usize),
    /// Pull it back into the composer.
    Update(usize),
    /// Send it now as the next turn (nothing is running).
    SendNow(usize),
    /// Copy its text.
    CopyPrompt(usize),
    /// Copy its text and remove it.
    CopyAndRemove(usize),
    /// Interject it into the running turn.
    Steer(usize),
}

/// Draws the stack; nothing when `items` is empty. `running`: a turn streams now.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "app.ts reads turnInFlight() and stopHoldsQueue, two flags"
)]
pub fn stack_ui(
    ui: &mut Ui,
    items: &[QueueEntry],
    running: bool,
    stop_holds: bool,
) -> Option<QueueAct> {
    let mut act = None;
    for (i, q) in items.iter().enumerate() {
        let hold = q.mode == QueueMode::Hold;
        let pill = Frame::new()
            .fill(ui.visuals().widgets.inactive.weak_bg_fill)
            .corner_radius(8.0)
            .inner_margin(4.0)
            .show(ui, |ui| {
                // One control high, so the badge, text and buttons share a center line.
                let row = egui::vec2(ui.available_width(), 28.0);
                ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                    let badge = if hold { "next turn" } else { "mid-turn" };
                    ui.label(RichText::new(badge).weak());
                    let n = q.atts.len();
                    if n > 0 {
                        tooltip(
                            ui.label(RichText::new(format!("{n} image{}", plural(n))).small()),
                            &format!("{n} image{} ride with this prompt", plural(n)),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "\u{d7}", "Remove staged prompt").clicked() {
                            act = Some(QueueAct::Remove(i));
                        }
                        if hold
                            && !running
                            && tooltip(
                                button(ui, "Send now"),
                                "Send now|Send this as the next turn",
                            )
                            .clicked()
                        {
                            act = Some(QueueAct::SendNow(i));
                        }
                        if hold && tooltip(
                            button(ui, "Update"),
                            "Update|Pull this prompt and its images back into the composer to edit",
                        )
                        .clicked()
                        {
                            act = Some(QueueAct::Update(i));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            one_line_label(ui, &q.text).interact(Sense::click())
                        })
                        .inner
                    })
                    .inner
                })
                .inner
            });
        // The text is the menu target: a sense over the whole pill would sit above its buttons.
        let tip = match (q.mode, stop_holds) {
            (QueueMode::Hold, true) => {
                "Held because you pressed Stop - it waits until you send|Right-click or long-press to copy it"
            }
            (QueueMode::Hold, false) => {
                "Sends automatically when the current turn ends|Right-click or long-press to copy it"
            }
            (QueueMode::Push, _) => {
                "Already pushed into the running turn - kept as a record|Right-click or long-press to copy it"
            }
        };
        let menu_target = tooltip(pill.inner, tip);
        menu_target.context_menu(|ui| {
            if ui.button("Copy prompt").clicked() {
                act = Some(QueueAct::CopyPrompt(i));
                ui.close();
            }
            if ui.button("Copy and remove").clicked() {
                act = Some(QueueAct::CopyAndRemove(i));
                ui.close();
            }
            if can_steer(hold, running, q.atts.len()) && ui.button("Steer running turn").clicked() {
                act = Some(QueueAct::Steer(i));
                ui.close();
            }
        });
    }
    act
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
