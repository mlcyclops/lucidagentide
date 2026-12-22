// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the card actions: the header's Next, Ask and More (`fleet_grid.ts` header and
//! `moreMenuItems`), a card's chips and tool row (`buildCard`, `paintFrame`), its Check in card,
//! approval and recovery bars, the staged strip (`lane_view.ts` `paintQueueStrip`), the composer,
//! and the full auto-mode risk modal (`autoRiskModal`).

use std::fmt::Write as _;

use egui::{
    Align, Button, Color32, ComboBox, Frame, Id, Key, Label, Layout, Margin, Modal, Popup,
    RichText, Stroke, TextEdit, Ui, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{icon_button, tooltip};

use super::super::model::boards::{BOARD_LAYOUTS, BoardsView, EVERYTHING, find_board};
use super::super::model::lane_view_model::{LaneActivity, lane_stages};
use super::super::wire::Lane;
use super::{Act, Actions, Ask, RiskModal, rules};
use crate::areas::AreaId;

/// `BOARD_AGENTS_MAX` in `desktop/renderer/fleet_boards_view.ts`.
const BOARD_AGENTS_MAX: usize = 200;
/// `BOARDS_MAX`.
const BOARDS_MAX: usize = 24;
/// How long (s) a card "Next that needs you" brought up stays outlined.
const FLASH: f64 = 1.6;

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

fn mono(text: &str, color: Color32) -> RichText {
    RichText::new(text)
        .font(egui::FontId::monospace(10.5))
        .color(color)
}

fn mini(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    ui.add(Button::new(text).min_size(vec2(0.0, 22.0)))
}

/// The header's actions: "Next that needs you (N)" (hidden at 0), Ask Lucid and the More menu.
pub(crate) fn header_tools(ui: &mut Ui, a: &mut Actions, needs: usize, layout: &str) {
    if needs > 0 && mini(ui, format!("Next that needs you ({needs})")).clicked() {
        a.push(Act::Next);
    }
    if tooltip(mini(ui, "Ask"), "Ask Lucid (Ctrl+Shift+L)").clicked() {
        a.push(Act::Open(AreaId::AskLucid));
    }
    let more = tooltip(
        mini(ui, "More"),
        "More|Orbit view, Visualize and this board's layout",
    );
    Popup::menu(&more).show(|ui| {
        ui.set_min_width(180.0);
        ui.spacing_mut().item_spacing.y = 6.0;
        if tooltip(ui.button("Orbit view"), "Orbit view|Back to the map of the hub and its agents. Same agents, same colors: the grid and the orbit are two faces of one fleet.").clicked() {
            a.push(Act::Open(AreaId::Orbit));
        }
        if tooltip(ui.button("Visualize"), "Visualize|Main, these agents and their subagents in 2D or 3D, with estimated tokens flowing between them. Hover for the rate, click a node for its actions.").clicked() {
            a.push(Act::Open(AreaId::Viz));
        }
        ui.separator();
        for l in BOARD_LAYOUTS {
            let label = if l.id() == "free" { "Free layout" } else { l.label() };
            let text = if l.id() == layout { format!("{label}  \u{2022}") } else { label.to_owned() };
            if ui.button(text).clicked() {
                a.push(Act::Layout(l.id()));
            }
        }
    });
}

/// A card's chips (usage, health, quiet) and its tool row: the model picker and the Boards, auto,
/// Check in, collapse and stop buttons.
pub(crate) fn card_tools(
    ui: &mut Ui,
    p: &Palette,
    a: &mut Actions,
    lane: &Lane,
    view: (Option<&BoardsView>, &str),
    models: &[String],
    now: (f64, f64),
) {
    let (now_ms, ui_time) = now;
    let x = &lane.acts;
    chips(ui, p, lane, now_ms);
    let flash = a
        .focus
        .as_ref()
        .is_some_and(|(k, at)| *k == lane.id && ui_time - at < FLASH);
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let opts = rules::model_options(&x.model, models);
        let mut pick = x.model.clone();
        let w = (ui.available_width() - 5.0 * 28.0 - 5.0 * 6.0).max(60.0);
        // `width` is only a minimum; the combo truncates its text to the space it is given.
        let combo = ui.scope(|ui| {
            ui.set_max_width(w);
            ComboBox::from_id_salt(("fleet-model", &lane.id))
            .width(w)
            .truncate()
            .selected_text(if x.model.is_empty() { "model" } else { x.model.as_str() })
            .show_ui(ui, |ui| {
                for m in &opts {
                    ui.selectable_value(&mut pick, m.clone(), m.as_str());
                }
            })
        }).inner;
        let cid = combo.response.id;
        ui.ctx().accesskit_node_builder(cid, |n| n.set_label("Agent model"));
        combo.response.on_hover_text(if x.model.is_empty() { "No model reported" } else { x.model.as_str() });
        if pick != x.model {
            a.push(Act::Model(lane.id.clone(), pick));
        }
        boards_button(ui, a, lane, view);
        let auto_tip = if x.auto {
            "Full auto-mode is ON|Every ask is approved automatically. Click to turn it off."
        } else {
            "Full auto-mode|Approve every ask automatically"
        };
        let auto = ui
            .scope(|ui| {
                if x.auto {
                    ui.visuals_mut().override_text_color = Some(c(p, "amber"));
                }
                icon_button(ui, "A", auto_tip)
            })
            .inner;
        if a.return_focus.as_deref() == Some(lane.id.as_str()) && a.modal.is_none() {
            auto.request_focus();
            a.return_focus = None;
        }
        if auto.clicked() {
            a.push(if x.auto { Act::AutoOff(lane.id.clone()) } else { Act::AutoAsk(lane.id.clone()) });
        }
        let run = a.run_of(&lane.id);
        if icon_button(ui, "?", "Check in|Status, turns, last activity, queue depth").clicked() {
            run.view.checkin = !run.view.checkin;
        }
        let (glyph, tip) = if run.view.collapsed {
            ("+", "Expand the agent card")
        } else {
            ("\u{2212}", "Collapse (keeps the header)")
        };
        if icon_button(ui, glyph, tip).clicked() {
            run.view.collapsed = !run.view.collapsed;
        }
        let stop_tip = if lane.status == "stopped" {
            "Dismiss|Remove this card from the grid. The agent's session history stays on disk and stays reviewable in the Timeline."
        } else {
            "Stop the agent. The card stays so you can read it, and Respawn revives it in place. Click again once stopped to dismiss it."
        };
        if icon_button(ui, "\u{d7}", stop_tip).clicked() {
            a.push(Act::Stop(lane.id.clone()));
        }
    });
    if flash {
        ui.painter().rect_stroke(
            row.response.rect.expand(2.0),
            4,
            Stroke::new(1.5, c(p, "accent-2")),
            egui::StrokeKind::Outside,
        );
        row.response.scroll_to_me(Some(Align::Center));
    }
}

/// The card's Boards menu (`openCardBoardsMenu`).
fn boards_button(
    ui: &mut Ui,
    a: &mut Actions,
    lane: &Lane,
    (view, current): (Option<&BoardsView>, &str),
) {
    let b = icon_button(
        ui,
        "#",
        "Boards|Add this agent to a board, or take it off the board shown",
    );
    Popup::menu(&b).show(|ui| {
        ui.set_min_width(200.0);
        ui.spacing_mut().item_spacing.y = 6.0;
        let list = view.map_or(&[][..], |v| v.boards.as_slice());
        let mut any = false;
        for bd in list.iter().filter(|bd| !bd.agents.contains(&lane.id)) {
            any = true;
            let room = bd.agents.len() < BOARD_AGENTS_MAX;
            let label = if room {
                format!("Add to board: {}", bd.name)
            } else {
                format!("Board full: {}", bd.name)
            };
            if ui
                .add_enabled(room, Button::new(label).truncate())
                .clicked()
            {
                a.push(Act::BoardAdd(bd.id.clone(), lane.id.clone()));
            }
        }
        if list.len() < BOARDS_MAX {
            any = true;
            if ui.button("Add to a new board").clicked() {
                a.push(Act::BoardNew(lane.id.clone()));
            }
        }
        if current != EVERYTHING
            && let Some(shown) = find_board(view, current).filter(|s| s.agents.contains(&lane.id))
        {
            any = true;
            if ui.button("Remove from this board").clicked() {
                a.push(Act::BoardDrop(shown.id.clone(), lane.id.clone()));
            }
        }
        if !any {
            ui.add_enabled(false, Button::new("Already on every board"));
        }
    });
}

fn bar(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(7.0, 6.0);
            add(ui);
        });
}

fn line(ui: &mut Ui, p: &Palette, text: &str, tip: &str) {
    ui.add(
        Label::new(RichText::new(text).size(12.0).color(c(p, "txt")))
            .truncate()
            .show_tooltip_when_elided(false),
    )
    .on_hover_text(tip);
}

/// The card body under the header: Check in card, approval bar, recovery bar, liveness actions,
/// the staged strip, the note line and the composer. Nothing when the card is collapsed.
/// `row` is the card's top and the height its compose bar sits below it, so cards in a row
/// line up; returns the natural height above the compose bar.
pub(crate) fn card_body(
    ui: &mut Ui,
    p: &Palette,
    a: &mut Actions,
    lane: &Lane,
    now_ms: f64,
    (start, target): (f32, f32),
) -> f32 {
    let id = lane.id.clone();
    if a.run_of(&id).view.collapsed {
        return ui.cursor().top() - start;
    }
    // The kit audit wants 6 px between controls of stacked sections.
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.add_space(6.0);
    if a.run_of(&id).view.checkin {
        checkin(ui, p, a, lane, now_ms);
    }
    if lane.status == "needs-approval" {
        approval(ui, p, a, lane);
    }
    let streaming = a.run_of(&id).streaming;
    if let Some((msg, retry)) = rules::recovery(rules::Recover {
        status: &lane.status,
        streaming,
        can_retry: lane.acts.can_retry,
    }) {
        bar(ui, c(p, "amber").gamma_multiply(0.12), |ui| {
            line(ui, p, msg, msg);
            ui.horizontal(|ui| {
                if retry && mini(ui, RichText::new("Retry").color(c(p, "green"))).clicked() {
                    a.push(Act::Retry(id.clone()));
                }
                if mini(ui, "Respawn").clicked() {
                    a.push(Act::Respawn(id.clone()));
                }
            });
        });
    }
    let live = lane.acts.liveness.as_str();
    if live == "dead" || live == "stuck" {
        bar(ui, c(p, "red").gamma_multiply(0.10), |ui| {
            ui.horizontal(|ui| {
                if live == "stuck" && lane.acts.can_stop_call {
                    let stopping = a.run_of(&id).stopping_call;
                    let label = if stopping { "Stopping..." } else { "Stop command" };
                    let r = ui.add_enabled(!stopping, Button::new(label).min_size(vec2(0.0, 22.0)));
                    if r.on_hover_text("Ends only the processes this tool call started. The agent is told why and continues.").clicked() {
                        a.push(Act::StopCall(id.clone()));
                    }
                }
                if mini(ui, "Restart this agent").clicked() {
                    a.push(Act::Respawn(id.clone()));
                }
            });
        });
    }
    if !lane.acts.queued.is_empty() {
        queue_strip(ui, p, a, lane);
    }
    if let Some(note) = a.run_of(&id).note.clone() {
        Frame::new()
            .inner_margin(Margin::symmetric(9, 4))
            .show(ui, |ui| {
                ui.add(
                    Label::new(
                        RichText::new(format!("\u{2022} {note}"))
                            .size(11.0)
                            .color(c(p, "txt-3")),
                    )
                    .truncate()
                    .show_tooltip_when_elided(false),
                )
                .on_hover_text(&note);
            });
    }
    let top = ui.cursor().top() - start;
    ui.add_space((target - top).max(0.0));
    compose(ui, p, a, lane);
    top
}

fn checkin(ui: &mut Ui, p: &Palette, a: &mut Actions, lane: &Lane, now_ms: f64) {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "whole seconds, clamped"
    )]
    let secs = ((now_ms - lane.acts.last_activity_at) / 1000.0)
        .round()
        .max(0.0) as i64;
    bar(ui, c(p, "bg-1"), |ui| {
        for t in [
            format!("Status: {}", lane.status),
            format!("Turns: {}", lane.turns),
            format!("Last activity: {secs}s ago"),
            format!("Queue depth: {}", lane.acts.queued.len()),
        ] {
            line(ui, p, &t, &t);
        }
        ui.horizontal(|ui| {
            let run = a.run_of(&lane.id);
            let (label, on) = match &run.ask {
                Ask::Ready => ("Ask for status", true),
                Ask::Sending => ("Sending...", false),
                Ask::Sent(t) => (*t, false),
            };
            let ask = ui
                .scope(|ui| {
                    ui.set_max_width(ui.available_width() - 70.0);
                    ui.add_enabled(on, Button::new(label).truncate().min_size(vec2(0.0, 22.0)))
                })
                .inner;
            if ask.clicked() {
                a.push(Act::StatusAsk(lane.id.clone()));
            }
            if mini(ui, "Close").clicked() {
                a.run_of(&lane.id).view.checkin = false;
            }
        });
    });
}

fn approval(ui: &mut Ui, p: &Palette, a: &mut Actions, lane: &Lane) {
    let red = c(p, "red");
    bar(ui, red.gamma_multiply(0.14), |ui| {
        let summary = lane
            .approval
            .as_ref()
            .map_or("The agent asks to run a gated action.", |x| {
                x.summary.as_str()
            });
        let tip = match &lane.approval {
            Some(x) if !x.kind.is_empty() => format!("{summary} ({})", x.kind),
            _ => summary.to_owned(),
        };
        line(ui, p, summary, &tip);
        ui.horizontal(|ui| {
            let green = c(p, "green");
            if mini(ui, RichText::new("Allow").color(green)).clicked() {
                a.push(Act::Answer(lane.id.clone(), true, false));
            }
            if mini(ui, RichText::new("Session").color(green))
                .on_hover_text(
                    "Approve this ask and every same-kind ask for the rest of this agent's session",
                )
                .clicked()
            {
                a.push(Act::Answer(lane.id.clone(), true, true));
            }
            if mini(ui, RichText::new("\u{d7} Deny").color(red)).clicked() {
                a.push(Act::Answer(lane.id.clone(), false, false));
            }
        });
    });
}

/// `paintQueueStrip` with the `push` go button left out (see the port notes).
fn queue_strip(ui: &mut Ui, p: &Palette, a: &mut Actions, lane: &Lane) {
    let id = &lane.id;
    let n = lane.acts.queued.len();
    Frame::new().inner_margin(Margin::symmetric(9, 4)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (i, q) in lane.acts.queued.iter().enumerate() {
            let row = ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}", i + 1)).strong().size(11.0));
                let has_media = q.images > 0 || q.files > 0;
                let mut media = String::new();
                if q.images > 0 {
                    let _ = write!(media, " {} img", q.images);
                }
                if q.files > 0 {
                    let _ = write!(media, " {} file{}", q.files, if q.files == 1 { "" } else { "s" });
                }
                let w = (ui.available_width() - 4.0 * 28.0 - 4.0 * 6.0).max(40.0);
                ui.scope(|ui| {
                    ui.set_max_width(w);
                    ui.add(Label::new(RichText::new(format!("{}{media}", q.text)).size(11.5).color(c(p, "txt-2"))).truncate().show_tooltip_when_elided(false))
                        .on_hover_text(&q.text);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "\u{d7}", &format!("Remove staged prompt {}", i + 1)).clicked() {
                        a.push(Act::QueueRemove(id.clone(), i));
                    }
                    // Deliberate: this composer holds text only, so a prompt with images or files
                    // is not pulled back into it, where they would be lost.
                    let upd_tip = if has_media {
                        "Update|This prompt carries images or files; this composer holds text only, so it stays staged"
                    } else {
                        "Update|Pull this prompt back into the composer to edit"
                    };
                    ui.add_enabled_ui(!has_media, |ui| {
                        if icon_button(ui, "E", upd_tip).clicked() {
                            a.push(Act::QueueTake(id.clone(), i));
                        }
                    });
                    ui.add_enabled_ui(i + 1 < n, |ui| {
                        if icon_button(ui, "v", &format!("Move staged prompt {} later", i + 1)).clicked() {
                            a.push(Act::QueueMove(id.clone(), i, 1));
                        }
                    });
                    ui.add_enabled_ui(i > 0, |ui| {
                        if icon_button(ui, "^", &format!("Move staged prompt {} earlier", i + 1)).clicked() {
                            a.push(Act::QueueMove(id.clone(), i, -1));
                        }
                    });
                });
            });
            row.response.interact(egui::Sense::click()).on_hover_text("Right-click to copy").context_menu(|ui| {
                if ui.button("Copy").clicked() {
                    a.push(Act::QueueCopy(id.clone(), i, false));
                }
                if ui.button("Copy and remove").clicked() {
                    a.push(Act::QueueCopy(id.clone(), i, true));
                }
            });
        }
    });
}

/// The lane composer: Enter sends (or stages on a busy lane), Shift+Enter is a newline.
fn compose(ui: &mut Ui, p: &Palette, a: &mut Actions, lane: &Lane) {
    let stopped = lane.status == "stopped";
    let id = lane.id.clone();
    Frame::new()
        .inner_margin(Margin::symmetric(8, 8))
        .show(ui, |ui| {
            let run = a.run_of(&id);
            let staging = lane_stages(LaneActivity {
                streaming: run.streaming,
                status: &lane.status,
            });
            let busy_hint = run.streaming || lane.status == "working";
            let in_flight = run.staging;
            let show_cancel = run.streaming || lane.status == "working";
            let mut send = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let field_id = Id::unique(("fleet-input", &id));
                // `desired_width` is the text width; the field adds its 4 px margin each side.
                let mut w = ui.available_width() - 28.0 - 6.0 - 8.0;
                if show_cancel {
                    w -= 70.0;
                }
                let focused = ui.memory(|m| m.has_focus(field_id));
                if focused && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift) {
                    ui.input_mut(|i| i.consume_key(i.modifiers, Key::Enter));
                    send = true;
                }
                let hint = if busy_hint {
                    "Stage the next prompt\u{2026}"
                } else {
                    "Prompt this agent\u{2026}"
                };
                let field = ui.add_enabled(
                    !stopped,
                    TextEdit::multiline(&mut a.run_of(&id).draft)
                        .id(field_id)
                        .desired_rows(1)
                        .desired_width(w)
                        .hint_text(RichText::new(hint).color(c(p, "txt-4"))),
                );
                ui.ctx()
                    .accesskit_node_builder(field.id, |n| n.set_label("Prompt this agent"));
                let tip = if in_flight {
                    "Staging\u{2026}|Waiting for the engine to confirm"
                } else if staging {
                    "Stage for later|Runs in order when this agent goes idle"
                } else {
                    "Send to this agent"
                };
                ui.add_enabled_ui(!stopped && !in_flight, |ui| {
                    let b = icon_button(ui, "\u{bb}", tip);
                    // The TS keeps `aria-label="Send to this agent"`; only the tip changes.
                    let on = b.enabled();
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, on, "Send to this agent")
                    });
                    if b.clicked() {
                        send = true;
                    }
                });
                if show_cancel
                    && mini(ui, RichText::new("\u{d7} Cancel").color(c(p, "red"))).clicked()
                {
                    a.push(Act::Cancel(id.clone()));
                }
            });
            if send && !stopped {
                a.push(Act::Send(id.clone()));
            }
        });
}

/// The full auto-mode risk modal; Esc and Cancel close it without action, and focus starts on Cancel.
pub(crate) fn risk_modal(ctx: &egui::Context, p: &Palette, a: &mut Actions) {
    let Some(m) = a.modal.as_mut() else { return };
    let mut close = false;
    let mut accept = None;
    Modal::new(Id::unique("fleet-auto-risk")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.label(RichText::new("Enable full auto-mode?").strong().size(16.0));
        for t in [
            "Every approval this agent asks for - commands, file edits, network access - will be granted automatically, without asking you.",
            "LUCID's security gate still scans every tool call and quarantines suspicious content. Auto-mode removes the human approval step only.",
            "By enabling it you accept the risk of the commands the agent chooses to run.",
        ] {
            ui.add(Label::new(RichText::new(t).color(c(p, "txt-2"))).wrap());
        }
        ui.checkbox(&mut m.all, "Apply to all agents, including new ones");
        ui.horizontal(|ui| {
            let cancel = mini(ui, "Cancel");
            if !m.focused {
                cancel.request_focus();
                m.focused = true;
            }
            if cancel.clicked() {
                close = true;
            }
            if mini(ui, RichText::new("Accept risk and enable").color(c(p, "red"))).clicked() {
                accept = Some((m.lane.clone(), m.all));
            }
        });
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            close = true;
        }
    });
    if let Some((lane, all)) = accept {
        a.push(Act::AutoAccept(lane, all));
        close = true;
    }
    if close {
        a.modal = None::<RiskModal>;
    }
}

/// The usage, health and quiet chips, a row only when one shows.
fn chips(ui: &mut Ui, p: &Palette, lane: &Lane, now_ms: f64) {
    let x = &lane.acts;
    let usage = x
        .usage
        .and_then(|(u, s, cost)| rules::usage_chip(u, s, cost));
    let health = x
        .health
        .as_ref()
        .map(|(act, why)| rules::health_chip(act, why));
    let quiet = rules::quiet_chip(&lane.status, now_ms, x.last_activity_at, x.open_calls);
    if usage.is_none() && health.is_none() && quiet.is_none() {
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if let Some(u) = &usage {
            tooltip(
                ui.label(mono(&u.text, c(p, u.tone))),
                &format!("{}|{}", u.title, u.desc),
            );
        }
        if let Some((t, tip)) = &health {
            ui.label(mono(t, c(p, "amber"))).on_hover_text(tip);
        }
        if let Some((t, tip)) = &quiet {
            ui.label(mono(t, c(p, "txt-3"))).on_hover_text(tip);
        }
    });
}
