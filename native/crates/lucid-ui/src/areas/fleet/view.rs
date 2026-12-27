// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Fleet grid dock: the header HUD (`paintHeadroom`), the board tabs
//! (`paintTabs`, `paintNeeds`), the lane cards (`buildCard`, `paintFrame`) and the empty texts
//! (`paintEmpty`). Sizes follow `.fleet-*` in `desktop/renderer/styles.css`.

use std::fmt::Write as _;

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Label, Layout, Margin, RichText, Sense, Stroke,
    Ui, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::tooltip;

use super::Fleet;
use super::actions::{self, Actions};
use super::dock;
use super::headroom::{Meter, lanes_chip, meters};
use super::model::boards::{LiveAgent, agents_on, board_layout_of, find_board};
use super::wire::{FleetStatus, Lane};

/// `.fleet-cwd-chip` in the roomy card head: `max-width: 110px`.
const CHIP_MAX_W: f32 = 110.0;

const EMPTY_NONE: &str = "No agents yet - start one with + Agent. Each agent is a headless LUCID engine working its own folder.";
const EMPTY_BOARD: &str = "No agents on this board yet. Open Everything and use the board button on an agent's card, or start a new agent while this board is shown.";
const HEADROOM_TIP: &str = "Local headroom|Live CPU and memory. Agents are UNLIMITED - a new one is refused only while a metric stays at or above the tick for 30 seconds straight, so a burst never blocks you.";

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

/// The lane color (`--lane`) and card border of a shown status (`.fleet-card.lane-*`).
pub(super) fn lane_colors(p: &Palette, shown: &str) -> (Color32, Color32) {
    let line = c(p, "line");
    match shown {
        "working" => (c(p, "cyan"), c(p, "cyan").gamma_multiply(0.5)),
        "awaiting-input" => (c(p, "blue"), c(p, "blue")),
        "needs-approval" | "likely-stuck" | "error" => (c(p, "red"), c(p, "red")),
        "done" => (c(p, "green"), c(p, "green").gamma_multiply(0.55)),
        _ => (c(p, "txt-4"), line),
    }
}

/// Draws the whole dock body for this frame.
pub(super) fn draw(ui: &mut Ui, p: &Palette, f: &mut Fleet) {
    let menu_was_open = egui::Popup::is_any_open(ui.ctx());
    // The kit audit wants 6 px between any two controls; egui's default row gap is 3.
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    let live = dock::live_agents(f);
    header(ui, p, f, &live);
    dock::tabs(ui, p, f, &live);
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            lucid_ui_kit::clip::report_clip(ui);
            body(ui, p, f, &live);
        });
    // The risk modal takes Esc before the dock reads it as minimize.
    actions::risk_modal(ui.ctx(), p, &mut f.acts);
    if menu_was_open {
        // A popup open as the frame began took this Esc to close; it never minimizes too.
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }
    dock::overlays(ui, f);
}

fn header(ui: &mut Ui, p: &Palette, f: &mut Fleet, live: &[LiveAgent]) {
    // Wrapped: on a narrow window the controls after the headroom drop to a second line as one
    // right-aligned group (last frame's width decides) instead of running under the Agents rail
    // or splitting.
    ui.horizontal_wrapped(|ui| {
        ui.add(Label::new(RichText::new("LUCID Fleet").strong().size(14.0)).selectable(false));
        f.spawn.add_button(ui);
        let hr = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if f.offline {
                ui.label(mono("fleet offline", c(p, "txt-4")));
            } else if let Some(st) = &f.last {
                headroom(ui, p, st);
            }
        });
        tooltip(hr.response, HEADROOM_TIP);
        let width_id = ui.scope_id().with("fleet-header-controls");
        let need = ui.data(|d| d.get_temp::<f32>(width_id)).unwrap_or(0.0);
        if ui.max_rect().right() - ui.cursor().left() < need {
            // Right-aligned on its own line, so More's menu opens over the grid, not the tabs.
            ui.end_row();
            ui.add_space((ui.max_rect().right() - ui.cursor().left() - need).max(0.0));
        }
        let group = ui.horizontal(|ui| {
            f.automations.button(ui);
            f.jobs.header_button(ui);
            super::builder::entry(ui, &mut f.builder);
            dock::header_controls(ui, f, live);
            ui.min_rect().width()
        });
        let w = group.inner;
        ui.data_mut(|d| d.insert_temp(width_id, w));
    });
}

fn mono(text: &str, color: Color32) -> RichText {
    RichText::new(text)
        .font(FontId::monospace(10.5))
        .color(color)
}

fn headroom(ui: &mut Ui, p: &Palette, st: &FleetStatus) {
    let r = &st.resources;
    for m in meters(r) {
        meter(ui, p, &m, r.pressure_pct);
    }
    let (text, tip) = lanes_chip(r, st.lanes.len());
    let chip = Frame::new()
        .fill(c(p, "bg-1"))
        .stroke(Stroke::new(1.0, c(p, "line")))
        .corner_radius(5)
        .inner_margin(Margin::symmetric(4, 0))
        .show(ui, |ui| ui.label(mono(&text, c(p, "txt-2"))));
    tooltip(chip.response, &tip);
}

fn meter(ui: &mut Ui, p: &Palette, m: &Meter, line: f64) {
    ui.label(mono(m.label, c(p, "txt-4")));
    let (rect, _) = ui.allocate_exact_size(vec2(44.0, 5.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 3, c(p, "bg-0"));
    if let Some(pct) = m.pct {
        let mut fill = rect;
        fill.set_width(rect.width() * f32::from(pct) / 100.0);
        painter.rect_filled(fill, 3, c(p, m.tone.token()));
    }
    // The line tick (`::after` at `--wm`).
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a percent; f32 holds it exactly enough for a pixel"
    )]
    let x = rect.left() + rect.width() * (line as f32 / 100.0).clamp(0.0, 1.0);
    painter.vline(
        x,
        rect.y_range().expand(1.0),
        Stroke::new(1.0, c(p, "txt-2").gamma_multiply(0.8)),
    );
    let val = m.pct.map_or_else(|| "--".to_owned(), |v| format!("{v}%"));
    ui.add_sized(vec2(26.0, 14.0), Label::new(mono(&val, c(p, "txt-3"))));
    if let Some(hot) = &m.hot {
        let tone = if hot.over { c(p, "red") } else { c(p, "amber") };
        let chip = Frame::new()
            .stroke(Stroke::new(1.0, tone.gamma_multiply(0.5)))
            .corner_radius(5)
            .inner_margin(Margin::symmetric(4, 0))
            .show(ui, |ui| ui.label(mono(&hot.text, tone)));
        chip.response.on_hover_text(&hot.tip);
    }
}

fn body(ui: &mut Ui, p: &Palette, f: &mut Fleet, live: &[LiveAgent]) {
    f.spawn
        .card(ui, p, f.last.as_ref().map_or(0, |s| s.lanes.len()));
    // PORT-QUIRK: an offline first poll paints no empty text and no cards, only "fleet
    // offline" in the header: `refresh()` returns before `paintEmpty`.
    let Fleet {
        last,
        boards,
        current,
        acts,
        clock,
        lanes,
        dock,
        spinups,
        policy,
        ..
    } = f;
    let Some(st) = last.as_ref() else { return };
    // `getModelOptions`: a card offers no model that lockdown forbids or that is unavailable.
    let mut models: Vec<String> = st
        .lanes
        .iter()
        .map(|l| l.acts.model.as_str())
        .filter(|m| !m.is_empty() && policy.allows(m))
        .map(str::to_owned)
        .collect();
    models.sort();
    models.dedup();
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "epoch ms fits f64"
    )]
    let now_ms = clock.map_or_else(
        || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_millis() as f64)
        },
        |c| c(),
    );
    let now = (now_ms, ui.input(|i| i.time));
    let view = (boards.as_ref(), current.as_str());
    let keys: Vec<&str> = live.iter().map(|a| a.key.as_str()).collect();
    let board = find_board(view.0, view.1);
    // The board decides which cards show, the grid order decides where (`applyOrder` filters
    // `layout.order` by the shown set), so cards never follow the board's own order.
    let on = agents_on(board, &keys);
    let shown: Vec<&Lane> = st.lanes.iter().filter(|l| on.contains(&l.id)).collect();
    // `paintEmpty`: an open New agent form hides the empty text.
    let empty = if f.spawn.is_open() {
        None
    } else if st.lanes.is_empty() {
        Some(EMPTY_NONE)
    } else if board.is_some() && shown.is_empty() {
        Some(EMPTY_BOARD)
    } else {
        None
    };
    if let Some(text) = empty {
        ui.add(Label::new(RichText::new(text).size(12.0).color(c(p, "txt-3"))).wrap());
        return;
    }
    let lay = board_layout_of(view.0, view.1);
    let mut paint = |ui: &mut Ui,
                     lane: &Lane,
                     size: (f32, f32, bool),
                     target: f32,
                     extra: &mut dyn FnMut(&mut Ui)| {
        let r = ui.scope(|ui| {
            card(
                ui,
                p,
                lane,
                size,
                target,
                extra,
                acts,
                lanes,
                (&models, now),
            )
        });
        // A starting lane's spin-up walker rides over its card.
        spinups.draw(ui, p, &lane.id, r.response.rect, now.1 * 1000.0);
        r.inner
    };
    dock::body(ui, p, dock, &lay, &shown, &mut paint);
}

type CardCtx<'a> = (&'a [String], (f64, f64));

/// One lane card at `w` by at least `h`, padded so its compose bar sits `target` below its
/// top; `extra` adds the dock's chips beside the status. With `fit` (a dock preset sized the
/// card) the transcript pane shrinks so the card keeps to `h`, by the rest of the card's height
/// measured last pass. Returns the natural height of
/// everything above the compose bar, so the dock can line a row up.
#[expect(
    clippy::too_many_arguments,
    reason = "the card's shared state, borrowed apart"
)]
fn card(
    ui: &mut Ui,
    p: &Palette,
    lane: &Lane,
    (w, h, fit): (f32, f32, bool),
    target: f32,
    extra: &mut dyn FnMut(&mut Ui),
    acts: &mut Actions,
    lanes: &mut super::lane::Lanes,
    (models, now): CardCtx<'_>,
) -> f32 {
    let (accent, border) = lane_colors(p, &lane.shown);
    let mut top = 0.0;
    let key = ui.scope_id().with(("fleet-card-chrome", &lane.id));
    // Last pass's height of everything but the transcript pane, and of the composer.
    let chrome = ui.ctx().data(|d| d.get_temp::<(f32, f32)>(key));
    // The pane frame's 4 px margins top and bottom sit outside the scroll height.
    let fit_out = chrome
        .filter(|_| fit)
        .map(|(c, _)| (h - 2.0 - c - 8.0).max(40.0));
    // A fitted card keeps its composer on its bottom edge.
    let target = match chrome.filter(|_| fit) {
        Some((_, comp)) => target.max(h - 2.0 - comp),
        None => target,
    };
    ui.scope(|ui| {
        if lane.shown == "stopped" {
            ui.multiply_opacity(0.55);
        }
        Frame::new()
            .fill(c(p, "bg-2"))
            .stroke(Stroke::new(1.0, border))
            .corner_radius(10)
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(w - 2.0);
                    ui.set_min_height(h - 2.0);
                    let start = ui.cursor().top();
                    ui.spacing_mut().item_spacing.y = 0.0;
                    card_head(ui, p, lane, accent, lanes, extra);
                    Frame::new()
                        .inner_margin(Margin::symmetric(10, 0))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            actions::card_tools(ui, p, acts, lane, models, now);
                        });
                    // The kit audit wants 6 px between the tool row and the pane's buttons.
                    ui.add_space(6.0);
                    let pane_h = super::lane::lane_body(ui, p, lanes, lane, fit_out);
                    super::shots::draw_strip(ui, p, &lane.id, &lane.name);
                    top = actions::card_body(ui, p, acts, lane, now.0, (start, target), lanes);
                    let natural = ui.cursor().top() - start - (target - top).max(0.0);
                    let now_chrome = (natural - pane_h, natural - top);
                    let moved = |(c, k): (f32, f32)| {
                        (c - now_chrome.0).abs() > 0.5 || (k - now_chrome.1).abs() > 0.5
                    };
                    if fit && chrome.is_none_or(moved) {
                        ui.ctx().data_mut(|d| d.insert_temp(key, now_chrome));
                        dock::settle(ui, "fleet card fit");
                    }
                });
            });
    });
    top
}

fn card_head(
    ui: &mut Ui,
    p: &Palette,
    lane: &Lane,
    accent: Color32,
    lanes: &mut super::lane::Lanes,
    extra: &mut dyn FnMut(&mut Ui),
) {
    let fill = if lane.shown == "needs-approval" {
        c(p, "red").gamma_multiply(0.14)
    } else {
        Color32::TRANSPARENT
    };
    Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius {
            nw: 10,
            ne: 10,
            sw: 0,
            se: 0,
        })
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            // The band spans the card, not just its buttons.
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(7.0, 6.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.5, accent);
                let chip_font = FontId::monospace(10.5);
                let chip_w = (ui
                    .painter()
                    .layout_no_wrap(lane.chip.clone(), chip_font.clone(), Color32::WHITE)
                    .size()
                    .x
                    + 14.0)
                    .min(CHIP_MAX_W);
                // The ring, the copy button and Changes sit right of the chip.
                let name_w =
                    (ui.available_width() - chip_w - 7.0 - 56.0 - super::review::CHANGES_W - 7.0)
                        .max(20.0);
                let shown_name = if lane.name.is_empty() {
                    &lane.id
                } else {
                    &lane.name
                };
                let mut tip = format!(
                    "{shown_name} \u{b7} {} \u{b7} {} turns",
                    lane.status, lane.turns
                );
                if lane.respawns > 0 {
                    let _ = write!(
                        tip,
                        " \u{b7} respawned {}\u{d7}, memory carried",
                        lane.respawns
                    );
                }
                ui.allocate_ui_with_layout(
                    vec2(name_w, 18.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(name_w);
                        // Invariant 11: one line, cut with an ellipsis.
                        ui.add(
                            Label::new(
                                RichText::new(shown_name)
                                    .strong()
                                    .size(13.5)
                                    .color(c(p, "txt")),
                            )
                            .truncate()
                            .show_tooltip_when_elided(false),
                        )
                        .on_hover_text(tip);
                    },
                );
                if !lane.chip.is_empty() {
                    let chip = Frame::new()
                        .fill(c(p, "bg-1"))
                        .stroke(Stroke::new(1.0, c(p, "line")))
                        .corner_radius(5)
                        .inner_margin(Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.set_max_width(CHIP_MAX_W - 14.0);
                            ui.add(
                                Label::new(
                                    RichText::new(&lane.chip)
                                        .font(chip_font)
                                        .color(c(p, "txt-3")),
                                )
                                .truncate()
                                .show_tooltip_when_elided(false),
                            );
                        });
                    chip.response.on_hover_text(&lane.cwd);
                }
                super::review::changes_button(ui, &lane.id, shown_name);
                super::lane::ring(ui, p, lanes, lane);
                super::lane::copy_all_button(ui, lanes, lane);
            });
            // The status, in words a glance reads; the TS says it with the LED and the border
            // only, and in the name's tooltip.
            ui.horizontal(|ui| {
                ui.label(RichText::new(&lane.shown).size(11.0).color(accent));
                extra(ui);
            });
        });
}
