// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Fleet grid dock: the header HUD (`paintHeadroom`), the board tabs
//! (`paintTabs`, `paintNeeds`), the lane cards (`buildCard`, `paintFrame`) and the empty texts
//! (`paintEmpty`). Sizes follow `.fleet-*` in `desktop/renderer/styles.css`.

use std::fmt::Write as _;

use egui::{
    Align, Button, Color32, CornerRadius, FontId, Frame, Label, Layout, Margin, RichText, Sense,
    Stroke, TextEdit, Ui, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{icon_button, tooltip};

use super::Fleet;
use super::headroom::{Meter, lanes_chip, meters};
use super::model::boards::{
    AgentState, EVERYTHING, LiveAgent, agents_on, board_has_needs, find_board, needs_you,
};
use super::wire::{FleetStatus, Lane};

/// `CARD_DEF_W` in `lane_layout.ts`.
const CARD_W: f32 = 300.0;
/// `CARD_GAP`.
const CARD_GAP: f32 = 10.0;
/// `CARD_MIN_H`.
const CARD_MIN_H: f32 = 150.0;
/// `.fleet-cwd-chip` in the roomy card head: `max-width: 110px`.
const CHIP_MAX_W: f32 = 110.0;
/// `.fleet-board-tab`: `max-width: 180px`.
const TAB_MAX_W: f32 = 180.0;
/// Shown on every control this read-only slice draws but does not wire.
const NOT_YET: &str = "Arrives in the next fleet PR";

const EMPTY_NONE: &str = "No agents yet - start one with + Agent. Each agent is a headless LUCID engine working its own folder.";
const EMPTY_BOARD: &str = "No agents on this board yet. Open Everything and use the board button on an agent's card, or start a new agent while this board is shown.";
const EVERYTHING_TIP: &str = "Everything|Every agent on this computer and on your remote computers. A board shows just the ones you pick.";
const HEADROOM_TIP: &str = "Local headroom|Live CPU and memory. Agents are UNLIMITED - a new one is refused only while a metric stays at or above the tick for 30 seconds straight, so a burst never blocks you.";

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

/// The lane color (`--lane`) and card border of a shown status (`.fleet-card.lane-*`).
fn lane_colors(p: &Palette, shown: &str) -> (Color32, Color32) {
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
    // The kit audit wants 6 px between any two controls; egui's default row gap is 3.
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    let live: Vec<LiveAgent> = f
        .last
        .as_ref()
        .map(|st| {
            st.lanes
                .iter()
                .map(|l| LiveAgent {
                    key: l.id.clone(),
                    needs: needs_you(AgentState::Local {
                        displayed: &l.shown,
                    }),
                })
                .collect()
        })
        .unwrap_or_default();
    header(ui, p, f, &live);
    tabs(ui, p, f, &live);
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut lanes = std::mem::take(&mut f.lanes);
            body(ui, p, f, &live, &mut lanes);
            f.lanes = lanes;
        });
}

fn header(ui: &mut Ui, p: &Palette, f: &Fleet, live: &[LiveAgent]) {
    ui.horizontal(|ui| {
        ui.add(Label::new(RichText::new("LUCID Fleet").strong().size(14.0)).selectable(false));
        let hr = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if f.offline {
                ui.label(mono("fleet offline", c(p, "txt-4")));
            } else if let Some(st) = &f.last {
                headroom(ui, p, st);
            }
        });
        tooltip(hr.response, HEADROOM_TIP);
        // "Next that needs you (N)", shown only when N > 0. Jumping arrives with the write side.
        let n = live.iter().filter(|a| a.needs).count();
        if n > 0 {
            ui.add_enabled(
                false,
                Button::new(format!("Next that needs you ({n})")).min_size(vec2(0.0, 24.0)),
            )
            .on_disabled_hover_text(NOT_YET);
        }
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

/// The tab row: Everything plus one tab per board. With no boards there is no row, as with
/// the TS handle hidden (P-FLEET.HEAD1).
fn tabs(ui: &mut Ui, p: &Palette, f: &mut Fleet, live: &[LiveAgent]) {
    let Some(view) = &f.boards else { return };
    if view.boards.is_empty() {
        return;
    }
    // Deliberate: the row shows open. The TS slides it open from a handle under the header
    // and remembers that in storage; the handle arrives with the write side.
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        let everything = std::iter::once((EVERYTHING, "Everything", None));
        let boards = view
            .boards
            .iter()
            .map(|b| (b.id.as_str(), b.name.as_str(), Some(b)));
        for (id, name, board) in everything.chain(boards) {
            let on = f.current == id;
            let text = RichText::new(name).color(if on { c(p, "accent-2") } else { c(p, "txt-3") });
            let resp = ui
                .scope(|ui| {
                    ui.set_max_width(TAB_MAX_W);
                    ui.add(
                        Button::selectable(on, text)
                            .truncate()
                            .min_size(vec2(0.0, 24.0)),
                    )
                })
                .inner;
            let resp = if board.is_none() {
                tooltip(resp, EVERYTHING_TIP)
            } else {
                resp
            };
            if resp.clicked() {
                pick = Some(id.to_owned());
            }
            // `paintNeeds`: a tab's dot shows whenever an agent it shows needs you.
            if board_has_needs(board, live) {
                let (rect, dot) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.5, c(p, "red"));
                dot.on_hover_text("An agent here needs you");
            }
        }
    });
    if let Some(id) = pick {
        f.current = id;
    }
}

fn body(ui: &mut Ui, p: &Palette, f: &Fleet, live: &[LiveAgent], lanes: &mut super::lane::Lanes) {
    // PORT-QUIRK: an offline first poll paints no empty text and no cards, only "fleet
    // offline" in the header: `refresh()` returns before `paintEmpty`.
    let Some(st) = &f.last else { return };
    let keys: Vec<&str> = live.iter().map(|a| a.key.as_str()).collect();
    let board = find_board(f.boards.as_ref(), &f.current);
    // The board decides which cards show, the grid order decides where (`applyOrder` filters
    // `layout.order` by the shown set), so cards never follow the board's own order.
    let on = agents_on(board, &keys);
    let shown: Vec<&Lane> = st.lanes.iter().filter(|l| on.contains(&l.id)).collect();
    let empty = if st.lanes.is_empty() {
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
    let avail = ui.available_width();
    let w = CARD_W.min(avail);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive column count"
    )]
    let cols = (((avail + CARD_GAP) / (w + CARD_GAP)).floor() as usize).max(1);
    ui.spacing_mut().item_spacing.y = CARD_GAP;
    for (i, row) in shown.chunks(cols).enumerate() {
        // Cards in a row share one height (`lane_layout.ts`): the tallest card's top part,
        // measured last frame, pads the others so every compose bar lines up.
        let key = ui.scope_id().with(("fleet-row-top", i, cols));
        let target = ui.ctx().data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
        let mut tallest = 0.0_f32;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = CARD_GAP;
            for lane in row {
                let top = ui
                    .push_id(("fleet-lane", &lane.id), |ui| {
                        card(ui, p, lane, w, target, lanes)
                    })
                    .inner;
                tallest = tallest.max(top);
            }
        });
        if (tallest - target).abs() > 0.5 {
            ui.ctx().data_mut(|d| d.insert_temp(key, tallest));
            ui.ctx().request_repaint();
        }
    }
}

/// Draws one card, padded so its compose bar sits `target` below its top; returns the
/// natural height of everything above the compose bar.
fn card(
    ui: &mut Ui,
    p: &Palette,
    lane: &Lane,
    w: f32,
    target: f32,
    lanes: &mut super::lane::Lanes,
) -> f32 {
    let (accent, border) = lane_colors(p, &lane.shown);
    let mut top = 0.0;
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
                    ui.set_min_height(CARD_MIN_H - 2.0);
                    let start = ui.cursor().top();
                    ui.spacing_mut().item_spacing.y = 0.0;
                    card_head(ui, p, lane, accent, lanes);
                    super::lane::lane_body(ui, p, lanes, lane);
                    if lane.status == "needs-approval" {
                        approval(ui, p, lane);
                    }
                    top = ui.cursor().top() - start;
                    ui.add_space((target - top).max(0.0));
                    compose(ui, p);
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
            ui.spacing_mut().item_spacing = vec2(7.0, 4.0);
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
                let name_w = (ui.available_width() - chip_w - 7.0 - 56.0).max(20.0);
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
                super::lane::ring(ui, p, lanes, lane);
                super::lane::copy_all_button(ui, lanes, lane);
            });
            // The status, in words a glance reads; the TS says it with the LED and the border
            // only, and in the name's tooltip.
            ui.label(RichText::new(&lane.shown).size(11.0).color(accent));
        });
}

fn approval(ui: &mut Ui, p: &Palette, lane: &Lane) {
    let red = c(p, "red");
    Frame::new()
        .fill(red.gamma_multiply(0.14))
        .inner_margin(Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(7.0, 6.0);
            let summary = lane
                .approval
                .as_ref()
                .map_or("The agent asks to run a gated action.", |a| {
                    a.summary.as_str()
                });
            let tip = match &lane.approval {
                Some(a) if !a.kind.is_empty() => format!("{summary} ({})", a.kind),
                _ => summary.to_owned(),
            };
            ui.add(
                Label::new(RichText::new(summary).size(12.0).color(c(p, "txt")))
                    .truncate()
                    .show_tooltip_when_elided(false),
            )
            .on_hover_text(tip);
            // Shown as the engine reports the ask; answering it arrives with the write side.
            ui.horizontal(|ui| {
                for (label, color) in [
                    ("Allow", c(p, "green")),
                    ("Session", c(p, "green")),
                    ("Deny", red),
                ] {
                    ui.add_enabled(
                        false,
                        Button::new(RichText::new(label).color(color)).min_size(vec2(0.0, 22.0)),
                    )
                    .on_disabled_hover_text(NOT_YET);
                }
            });
        });
}

/// The lane's prompt bar, a minimal slot: a disabled one-line field and a disabled send. The
/// chat unit's composer replaces it (the TS `fleet-compose` row with the plus, mic and cancel).
fn compose(ui: &mut Ui, p: &Palette) {
    Frame::new()
        .inner_margin(Margin::symmetric(8, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_enabled_ui(false, |ui| {
                    let mut text = String::new();
                    let w = ui.available_width() - 28.0 - 8.0;
                    let field = ui.add(
                        TextEdit::singleline(&mut text)
                            .hint_text(
                                RichText::new("Prompt this agent\u{2026}").color(c(p, "txt-4")),
                            )
                            .desired_width(w),
                    );
                    ui.ctx()
                        .accesskit_node_builder(field.id, |n| n.set_label("Prompt this agent"));
                    field.on_disabled_hover_text(NOT_YET);
                    icon_button(ui, "\u{bb}", "Send to this agent").on_disabled_hover_text(NOT_YET);
                });
            });
        });
}
