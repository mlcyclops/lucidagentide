// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The staged-prompt stack above the composer (`renderQueued` and `openQueuedMenu` in app.ts): one
//! pill per item in run order with its mode badge, the ellipsized prompt (full text on hover), an
//! image count, Update and Send now on "next turn" items, remove, and a context menu with Copy
//! prompt, Copy and remove, and Steer running turn.

use egui::{Align, Layout, Sense, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::keyed;
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::type_scale::{CAPTION, TINY, TypeStyle};
use lucid_ui_kit::widgets::tooltip;

use super::super::queue::{QueueEntry, QueueMode, can_steer};
use super::common::{PartSize, caps, close_button, part_button, text_width};

/// `.q-label`, `.q-text`, `.q-files`.
const BADGE: TypeStyle = TypeStyle::new(8.5).weight(700.0).spacing(0.6).upper();
const TEXT: TypeStyle = CAPTION;
const COUNT: TypeStyle = TINY.weight(600.0);
/// `.q-pill { gap }`.
const GAP: f32 = 7.0;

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
    clippy::too_many_lines,
    reason = "app.ts reads turnInFlight() and stopHoldsQueue, two flags; one pill, measured and then drawn"
)]
pub fn stack_ui(
    ui: &mut Ui,
    items: &[QueueEntry],
    running: bool,
    stop_holds: bool,
) -> Option<QueueAct> {
    let mut act = None;
    if items.is_empty() {
        return None;
    }
    let l = look(ui.ctx());
    ui.spacing_mut().item_spacing.y = 4.0;
    for (i, q) in items.iter().enumerate() {
        let hold = q.mode == QueueMode::Hold;
        let badge = if hold { "next turn" } else { "mid-turn" };
        let n = q.atts.len();
        let images = (n > 0).then(|| format!("{n} image{}", plural(n)));
        let mut buttons = Vec::new();
        if hold {
            buttons.push((
                "Update",
                "Update|Pull this prompt and its images back into the composer to edit",
                QueueAct::Update(i),
            ));
            if !running {
                buttons.push((
                    "Send now",
                    "Send now|Send this as the next turn",
                    QueueAct::SendNow(i),
                ));
            }
        }
        // `.queued-chip { padding: 0 2px; justify-content: flex-end }`, `.q-pill { max-width: 72% }`.
        let all = ui.available_width() - 4.0;
        let margin = l.queued.margin();
        let push = &l.queued_push;
        let fixed = margin.sum().x
            + text_width(ui, BADGE, &badge.to_uppercase())
            + GAP
            + images
                .as_deref()
                .map_or(0.0, |t| text_width(ui, COUNT, t) + GAP)
            + buttons
                .iter()
                .map(|(t, ..)| text_width(ui, push.text, t) + push.margin().sum().x + GAP)
                .sum::<f32>()
            + 18.0
            + GAP;
        let wanted = text_width(ui, TEXT, &q.text.replace('\n', " ")) + 1.0;
        let text_w = wanted.min((all * 0.72 - fixed).max(90.0)).max(20.0);
        let width = (fixed + text_w).min(all);
        // By the prompt itself: a sent one leaves, and a second Enter must not remove the next.
        let pill = keyed(ui, std::sync::Arc::as_ptr(q), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space((all - width).max(0.0) + 2.0);
                boxed(ui, &l.queued, None, |ui| {
                    let row = vec2(width - margin.sum().x, 18.0);
                    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        caps(ui, BADGE, badge, l.txt_4);
                        if let Some(t) = &images {
                            tooltip(
                                COUNT.line_label(ui, t, l.txt_3),
                                &format!("{t} ride with this prompt"),
                            );
                        }
                        let text = ui
                            .allocate_ui_with_layout(
                                vec2(text_w, 18.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_min_width(text_w);
                                    TEXT.line_label(ui, &q.text, l.txt_2)
                                        .interact(Sense::click())
                                },
                            )
                            .inner;
                        for (label, tip, what) in &buttons {
                            let b = part_button(ui, push, None, label, PartSize::Fit);
                            if tooltip(b, tip).clicked() {
                                act = Some(*what);
                            }
                        }
                        if close_button(ui, "Remove staged prompt") {
                            act = Some(QueueAct::Remove(i));
                        }
                        text
                    })
                    .inner
                })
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
        let menu_target = tooltip(pill, tip);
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
