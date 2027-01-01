// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Fleet grid dock: the header HUD (`paintHeadroom`), the board tabs
//! (`paintTabs`, `paintNeeds`), the lane cards (`buildCard`, `paintFrame`) and the empty texts
//! (`paintEmpty`), in the sizes of `.fleet-*` in `desktop/renderer/styles.css`.

use std::fmt::Write as _;

use egui::{Color32, CornerRadius, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::paint::{BoxShadow, alpha, box_shadows, hairline, paint_icon};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::{NOTE, SMALL, TypeStyle};
use lucid_ui_kit::widgets::tooltip;

use super::Fleet;
use super::actions::{self, Actions, Tool, model_width};
use super::dock;
use super::headroom::{Meter, Tone, lanes_chip, meters};
use super::model::boards::{BoardLayout, LiveAgent, agents_on, board_layout_of, find_board};
use super::skin::{self, at, flow, lane_look, line_in, tag, tag_width, text_width};
use super::spawn::ModelOption;
use super::wire::{FleetStatus, Lane};

/// `.fleet-cwd-chip.spoke-repo-tag { max-width }`.
const CHIP_MAX_W: f32 = 132.0;
/// `.fleet-headroom`.
const HUD: TypeStyle = TypeStyle::new(9.5).mono();
/// `.share-dock-head`, the height of its buttons and the room between its rows.
const HEAD_ROW: f32 = 26.0;
const HEAD_ROW_GAP: f32 = 6.0;

const EMPTY_NONE: &str = "No agents yet - start one with + Agent. Each agent is a headless LUCID engine working its own folder.";
const EMPTY_BOARD: &str = "No agents on this board yet. Open Everything and use the board button on an agent's card, or start a new agent while this board is shown.";
const HEADROOM_TIP: &str = "Local headroom|Live CPU and memory. Agents are UNLIMITED - a new one is refused only while a metric stays at or above the tick for 30 seconds straight, so a burst never blocks you.";

/// The lane color (`--lane`) and card border of a shown status (`.fleet-card.lane-*`).
pub(super) fn lane_colors(ui: &Ui, shown: &str) -> (Color32, Color32) {
    let (part, lane) = lane_look(look(ui.ctx()), shown);
    (lane, part.rest.border.color)
}

/// Draws the whole dock body for this frame.
pub(super) fn draw(ui: &mut Ui, p: &Palette, f: &mut Fleet) {
    let menu_was_open = egui::Popup::is_any_open(ui.ctx());
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let live = dock::live_agents(f);
    header(ui, f, &live);
    dock::tabs(ui, f, &live);
    // `.fleet-body { padding: 10px }`; the scrollbar keeps to the panel's edge.
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            lucid_ui_kit::clip::report_clip(ui);
            egui::Frame::new().inner_margin(10).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                body(ui, p, f, &live);
            });
        });
    // The risk modal takes Esc before the dock reads it as minimize.
    actions::risk_modal(ui.ctx(), &mut f.acts, f.last.as_ref().map(|s| &s.lanes[..]));
    // A sheet's popup closes itself: the sheet is drawn later and must still see the key.
    if menu_was_open && !f.jobs.is_open() && !f.automations.is_open() {
        // A popup open as the frame began took this Esc to close; it never minimizes too.
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }
    dock::overlays(ui, f);
}

/// The panel's head: grip, title, headroom, then its buttons, wrapped as `.fleet-dock .share-dock-head`
/// wraps.
fn header(ui: &mut Ui, f: &mut Fleet, live: &[LiveAgent]) {
    #[derive(Clone, Copy)]
    enum Item {
        Grip,
        Title,
        Headroom,
        Button(dock::HeadButton),
    }
    let l = look(ui.ctx());
    let title = NOTE.weight(700.0).spacing(0.125);
    let readings = if f.offline { None } else { f.last.as_ref() };
    let hud_w = if f.offline {
        text_width(ui, HUD, "fleet offline")
    } else {
        readings.map_or(0.0, |st| headroom_width(ui, st))
    };
    let mut items = vec![
        (Item::Grip, 14.0),
        (Item::Title, text_width(ui, title, "LUCID Fleet").ceil()),
    ];
    if hud_w > 0.0 {
        items.push((Item::Headroom, hud_w));
    }
    for b in dock::head_buttons(live) {
        items.push((Item::Button(b), dock::head_button_width(ui, b)));
    }
    let widths: Vec<f32> = items.iter().map(|i| i.1).collect();
    let all = ui.available_rect_before_wrap();
    // `padding: 8px 8px 8px 11px`.
    let spots = flow(&widths, 8.0, all.width() - 19.0, 1);
    // A row without the minimize button is as high as its small buttons.
    let heights: Vec<f32> = (0..=spots.last().map_or(0, |s| s.row))
        .map(|r| {
            let tall = items.iter().zip(&spots).any(|((i, _), s)| {
                s.row == r && matches!(i, Item::Button(dock::HeadButton::Minimize))
            });
            if tall { HEAD_ROW } else { l.button.height() }
        })
        .collect();
    let top_of = |row: u8| {
        let above = heights.iter().take(usize::from(row)).sum::<f32>();
        8.0 + above + f32::from(row) * HEAD_ROW_GAP
    };
    let last = spots.last().map_or(0, |s| s.row);
    let height = top_of(last) + heights[usize::from(last)] + 9.0;
    let rect = Rect::from_min_size(all.min, vec2(all.width(), height));
    let round = CornerRadius {
        nw: 11,
        ne: 11,
        ..CornerRadius::ZERO
    };
    ui.painter().rect_filled(rect, round, l.bg_2);
    let edge = rect.with_min_y(rect.bottom() - 1.0);
    hairline(ui.painter(), edge, l.line_soft);
    for ((item, _), s) in items.into_iter().zip(spots) {
        let y = rect.top() + top_of(s.row);
        let spot = Rect::from_min_size(
            pos2(rect.left() + 11.0 + s.x, y),
            vec2(s.w, heights[usize::from(s.row)]),
        );
        match item {
            Item::Grip => {
                let at = Rect::from_center_size(spot.center(), Vec2::splat(14.0));
                paint_icon(ui.painter(), at, "bolt", l.accent_2);
            }
            Item::Title => at(ui, spot, "title", |ui| {
                line_in(ui, spot, title, "LUCID Fleet", l.txt);
            }),
            Item::Headroom => at(ui, spot, "headroom", |ui| {
                let r = ui.interact(spot, ui.scope_id().with("hud"), Sense::hover());
                tooltip(r, HEADROOM_TIP);
                match f.last.as_ref().filter(|_| !f.offline) {
                    Some(st) => headroom(ui, spot, l, st),
                    None => {
                        line_in(ui, spot, HUD, "fleet offline", l.txt_4);
                    }
                }
            }),
            Item::Button(b) => at(ui, spot, b.key(), |ui| dock::head_button(ui, f, live, b)),
        }
    }
    ui.allocate_rect(rect, Sense::hover());
}

/// The number of a meter keeps this much room (`.fleet-hr-val { min-width }`).
const VAL_W: f32 = 26.0;
const BAR: Vec2 = vec2(44.0, 5.0);
const HUD_GAP: f32 = 5.0;

fn value(m: &Meter) -> String {
    m.pct.map_or_else(|| "--".to_owned(), |v| format!("{v}%"))
}

fn headroom_width(ui: &Ui, st: &FleetStatus) -> f32 {
    let l = look(ui.ctx());
    let (text, _) = lanes_chip(&st.resources, st.lanes.len());
    let mut w = tag_width(ui, &l.fleet_count, &text);
    for m in meters(&st.resources) {
        w += text_width(ui, HUD, m.label) + BAR.x + 3.0 * HUD_GAP;
        w += text_width(ui, HUD, &value(&m)).max(VAL_W);
        if let Some(hot) = &m.hot {
            w += tag_width(ui, &l.fleet_hot, &hot.text).max(l.fleet_hot.size.x) + HUD_GAP;
        }
    }
    w.ceil()
}

fn headroom(ui: &mut Ui, spot: Rect, l: &Look, st: &FleetStatus) {
    let r = &st.resources;
    let mid = spot.center().y;
    let mut x = spot.left();
    let mut take = |w: f32| {
        let at = Rect::from_min_size(pos2(x, spot.top()), vec2(w, spot.height()));
        x += w + HUD_GAP;
        at
    };
    for m in meters(r) {
        let w = text_width(ui, HUD, m.label);
        line_in(ui, take(w + 0.5), HUD, m.label, l.txt_4);
        let bar = Rect::from_center_size(pos2(take(BAR.x).center().x, mid), BAR);
        meter(ui, l, bar, &m, r.pressure_pct);
        let val = value(&m);
        let w = text_width(ui, HUD, &val).max(VAL_W);
        line_in(ui, take(w), HUD, &val, l.txt_3);
        if let Some(hot) = &m.hot {
            let part = if hot.over {
                &l.fleet_hot_over
            } else {
                &l.fleet_hot
            };
            let w = tag_width(ui, part, &hot.text).max(part.size.x);
            at(
                ui,
                take(w),
                if m.label == "CPU" { "cpu" } else { "mem" },
                |ui| tag(ui, part, &hot.text).on_hover_text(&hot.tip),
            );
        }
    }
    let (text, tip) = lanes_chip(r, st.lanes.len());
    let w = tag_width(ui, &l.fleet_count, &text);
    let chip = at(ui, take(w), "count", |ui| tag(ui, &l.fleet_count, &text));
    tooltip(chip, &tip);
}

fn meter(ui: &Ui, l: &Look, bar: Rect, m: &Meter, line: f64) {
    let painter = ui.painter();
    painter.rect_filled(bar, 3.0, l.bg_0);
    if let Some(pct) = m.pct {
        let w = bar.width() * f32::from(pct) / 100.0;
        let ink = match m.tone {
            Tone::Green => l.green,
            Tone::Amber => l.amber,
            Tone::Red => l.red,
        };
        painter.rect_filled(bar.with_max_x(bar.left() + w), 3.0, ink);
    }
    // The line tick (`::after` at `--wm`).
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a percent; f32 holds it exactly enough for a pixel"
    )]
    let x = bar.left() + bar.width() * (line as f32 / 100.0).clamp(0.0, 1.0);
    let tick = Rect::from_min_max(pos2(x, bar.top() - 1.0), pos2(x + 1.0, bar.bottom() + 1.0));
    hairline(painter, tick, alpha(l.txt_2, 0.8));
}

/// `.fleet-empty`: why there are no cards.
fn empty_note(ui: &mut Ui, text: &str) {
    let l = look(ui.ctx());
    let room = ui.available_rect_before_wrap();
    // `padding: 10px 4px; gap: 7px` around a 13px icon.
    let g = SMALL.wrapped(ui.ctx(), text, l.txt_3, (room.width() - 28.0).max(40.0));
    let size = vec2(room.width(), g.size().y + 20.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let icon = Rect::from_center_size(pos2(rect.left() + 10.5, rect.center().y), Vec2::splat(13.0));
    paint_icon(ui.painter(), icon, "info", l.txt_4);
    let words = Rect::from_min_size(rect.min + vec2(24.0, 10.0), g.size());
    let r = ui.allocate_rect(words, Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().galley(words.min, g, l.txt_3);
}

fn body(ui: &mut Ui, p: &Palette, f: &mut Fleet, live: &[LiveAgent]) {
    let free = board_layout_of(f.boards.as_ref(), &f.current).layout == BoardLayout::Free;
    f.spawn
        .card(ui, f.last.as_ref().map_or(0, |s| s.lanes.len()), free);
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
        card_models,
        ..
    } = f;
    let Some(st) = last.as_ref() else { return };
    // `getModelOptions`: a card offers no model that lockdown forbids or that is unavailable. Until the
    // engine's list is here, the models already running stand in for it.
    let mut running = Vec::new();
    let models = card_models.offered().unwrap_or_else(|| {
        let ids: std::collections::BTreeSet<&str> = st
            .lanes
            .iter()
            .map(|l| l.acts.model.as_str())
            .filter(|m| !m.is_empty() && policy.allows(m))
            .collect();
        running.extend(ids.into_iter().map(|m| ModelOption {
            value: m.to_owned(),
            label: m.to_owned(),
        }));
        &running
    });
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
        empty_note(ui, text);
        return;
    }
    let lay = board_layout_of(view.0, view.1);
    let mut paint =
        |ui: &mut Ui, lane: &Lane, place: dock::Place, extra: &mut dock::HeadExtras<'_>| {
            // The card's buttons have the same names as its neighbors': the group says whose they are.
            let who = if lane.name.is_empty() {
                &lane.id
            } else {
                &lane.name
            };
            let group = egui::UiBuilder::new()
                .accessibility_role(egui::accesskit::Role::Group)
                .accessibility_label(format!("Agent {who}"));
            let r = ui.scope_builder(group, |ui| {
                card(ui, p, lane, place, extra, acts, lanes, (models, now))
            });
            // A starting lane's spin-up walker walks along the top of its composer, never on it.
            if let Some(y) = ui.data(|d| d.get_temp::<f32>(compose_top(&lane.id))) {
                let over = r.response.rect.with_max_y(y);
                spinups.draw(ui, p, lane, over, now.1 * 1000.0);
            }
            r.inner
        };
    dock::body(ui, dock, &lay, &shown, &mut paint);
}

/// Where a card's composer begins, for the walker on its edge.
fn compose_top(lane: &str) -> egui::Id {
    egui::Id::unique(("fleet-compose-top", lane))
}

type CardCtx<'a> = (&'a [ModelOption], (f64, f64));

/// One lane card at its place, padded so its compose bar sits `target` below its top; `extra` draws the dock's own controls of the head. With `fit` (a dock preset sized the
/// card) the transcript pane takes what is left of `h`, by the rest of the card's height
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
    dock::Place {
        w,
        h,
        fit,
        head_only,
        target,
    }: dock::Place,
    extra: &mut dock::HeadExtras<'_>,
    acts: &mut Actions,
    lanes: &mut super::lane::Lanes,
    (models, now): CardCtx<'_>,
) -> f32 {
    let l = look(ui.ctx());
    let (part, _) = lane_look(l, &lane.shown);
    let mut top = 0.0;
    let key = ui.scope_id().with(("fleet-card-chrome", &lane.id));
    // Last pass's height of everything but the transcript pane, and of the composer.
    let chrome = ui.ctx().data(|d| d.get_temp::<(f32, f32)>(key));
    let fit_out = chrome.filter(|_| fit).map(|(c, _)| (h - 2.0 - c).max(40.0));
    // A fitted card keeps its composer on its bottom edge.
    let target = match chrome.filter(|_| fit) {
        Some((_, comp)) => target.max(h - 2.0 - comp),
        None => target,
    };
    ui.scope(|ui| {
        ui.multiply_opacity(part.rest.opacity);
        let slot = ui.painter().add(Shape::Noop);
        let out = egui::Frame::new().inner_margin(1).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(w - 2.0);
                let collapsed = head_only || acts.collapsed(&lane.id);
                if !collapsed {
                    ui.set_min_height(h - 2.0);
                }
                let start = ui.cursor().top();
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                card_head(ui, lane, acts, lanes, extra, (models, now));
                if collapsed {
                    top = ui.cursor().top() - start;
                    ui.data_mut(|d| d.remove::<f32>(compose_top(&lane.id)));
                    return;
                }
                actions::checkin_card(ui, acts, lane, now.0);
                let pane_h = super::lane::lane_pane(ui, lanes, lane, fit_out);
                super::shots::draw_strip(ui, p, &lane.id, &lane.name);
                top = actions::card_body(ui, acts, lane, (start, target), lanes);
                let y = start + top.max(target);
                ui.data_mut(|d| d.insert_temp(compose_top(&lane.id), y));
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
        let rect = out.response.rect;
        let mut face = part.rest.clone();
        // Drawn over the head and the bands, which run to the card's edge.
        let border = std::mem::take(&mut face.border);
        face.opacity = 1.0;
        skin::card_ground(ui, slot, rect, &face);
        let kind = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(rect, face.radius, border, kind);
        if matches!(lane.shown.as_str(), "needs-approval" | "likely-stuck") {
            // `inset 0 0 18px 3px`, halfway through its pulse.
            let glow = BoxShadow {
                offset: Vec2::ZERO,
                blur: 18.0,
                spread: 3.0,
                color: alpha(l.red, 0.6 * 0.5),
                inset: true,
            };
            box_shadows(ui.painter(), rect, face.radius, [glow].iter());
        }
        if acts.flashes(&lane.id, now.1) {
            ui.painter().rect_stroke(
                rect,
                face.radius,
                Stroke::new(2.0, l.accent_2),
                egui::StrokeKind::Outside,
            );
        }
    });
    top
}

/// One thing in a card's head, left to right.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HeadItem {
    Grip,
    Led,
    Name,
    Repo,
    Group,
    Usage,
    Health,
    Quiet,
    Ring,
    Boards,
    Changes,
    Copy,
    Act(Tool),
}

impl HeadItem {
    fn key(self) -> &'static str {
        match self {
            Self::Grip => "grip",
            Self::Led => "led",
            Self::Name => "name",
            Self::Repo => "repo",
            Self::Group => "group",
            Self::Usage => "usage",
            Self::Health => "health",
            Self::Quiet => "quiet",
            Self::Ring => "ring",
            Self::Boards => "boards",
            Self::Changes => "changes",
            Self::Copy => "copy",
            Self::Act(Tool::Model) => "model",
            Self::Act(Tool::Auto) => "auto",
            Self::Act(Tool::Checkin) => "checkin",
            Self::Act(Tool::Collapse) => "collapse",
            Self::Act(Tool::Stop) => "stop",
        }
    }
}

/// `.fleet-card-head .fleet-card-btn`.
const BTN: f32 = 26.0;
/// `.fleet-card-head`: 7 px beside each other, rows 33 px apart as measured.
const CARD_GAP_X: f32 = 7.0;
const CARD_GAP_Y: f32 = 7.0;

/// `--repo-hue`: the ink, ground and edge of the codebase's chip (`.spoke-repo-tag`).
fn repo_colors(l: &Look, hue: u16) -> (Color32, Color32, Color32) {
    let hsl = super::agents::hsl;
    let edge = alpha(hsl(hue, 0.6, 0.55), 0.38);
    if l.id == "lucid-light" {
        (hsl(hue, 0.65, 0.32), alpha(hsl(hue, 0.6, 0.5), 0.12), edge)
    } else {
        (hsl(hue, 0.75, 0.72), alpha(hsl(hue, 0.6, 0.5), 0.14), edge)
    }
}

/// `.spoke-repo-tag` in a card's head.
const REPO: TypeStyle = TypeStyle::new(10.5).weight(600.0).line(1.5).mono();

/// The line under a codebase's heading (`.fleet-group-head.fleet-repo-head`).
pub(super) fn repo_line(lane: &Lane) -> Color32 {
    alpha(super::agents::hsl(lane.repo_hue, 0.6, 0.55), 0.45)
}

/// The codebase's chip with its left edge at `at`, no wider than `room`; returns its width.
pub(super) fn repo_tag(ui: &mut Ui, at: egui::Pos2, room: f32, lane: &Lane) -> f32 {
    let w = (text_width(ui, REPO, &lane.chip) + 14.0)
        .ceil()
        .min(150.0)
        .min(room);
    let spot = Rect::from_min_size(pos2(at.x, at.y - 11.0), vec2(w, 22.0));
    repo_chip(ui, spot, lane);
    w
}

fn repo_chip(ui: &mut Ui, spot: Rect, lane: &Lane) {
    let l = look(ui.ctx());
    let (ink, ground, edge) = repo_colors(l, lane.repo_hue);
    let h = REPO.line_px() + 6.0;
    let rect = Rect::from_center_size(spot.center(), vec2(spot.width(), h));
    ui.painter().rect_filled(rect, 5.0, ground);
    let kind = egui::StrokeKind::Inside;
    ui.painter()
        .rect_stroke(rect, 5.0, Stroke::new(1.0, edge), kind);
    let words = rect.shrink2(vec2(7.0, 0.0));
    line_in(ui, words, REPO, &lane.chip, ink).on_hover_text(&lane.cwd);
}

fn name_tip(lane: &Lane, name: &str) -> String {
    let mut tip = format!("{name} \u{b7} {} \u{b7} {} turns", lane.status, lane.turns);
    if lane.respawns > 0 {
        let _ = write!(
            tip,
            " \u{b7} respawned {}\u{d7}, memory carried",
            lane.respawns
        );
    }
    tip
}

/// `.fleet-card-head`: one row that wraps where the card is narrow.
fn card_head(
    ui: &mut Ui,
    lane: &Lane,
    acts: &mut Actions,
    lanes: &mut super::lane::Lanes,
    extra: &mut dock::HeadExtras<'_>,
    ctx: CardCtx<'_>,
) {
    let l = look(ui.ctx());
    let name = if lane.name.is_empty() {
        &lane.id
    } else {
        &lane.name
    };
    let tags = actions::head_tags(l, lane, ctx.1.0);
    let ring = super::lane::ring_of(ui, lanes, lane);
    let mut items = vec![(HeadItem::Led, 9.0), (HeadItem::Name, 90.0)];
    if extra.grip {
        items.insert(0, (HeadItem::Grip, 10.0));
    }
    if !lane.chip.is_empty() {
        let w = (text_width(ui, REPO, &lane.chip) + 14.0).ceil();
        items.push((HeadItem::Repo, w.min(CHIP_MAX_W)));
    }
    items.push((
        HeadItem::Group,
        dock::group_width(ui, extra.group.as_deref()),
    ));
    let which = [HeadItem::Usage, HeadItem::Health, HeadItem::Quiet];
    for (item, t) in which.into_iter().zip(&tags) {
        if let Some(t) = t {
            items.push((item, tag_width(ui, t.part, &t.text)));
        }
    }
    if ring.is_some() {
        items.push((HeadItem::Ring, 15.0));
    }
    items.push((HeadItem::Act(Tool::Model), model_width(ui, lane, ctx.0)));
    items.extend(
        [
            HeadItem::Boards,
            HeadItem::Changes,
            HeadItem::Copy,
            HeadItem::Act(Tool::Auto),
            HeadItem::Act(Tool::Checkin),
            HeadItem::Act(Tool::Collapse),
            HeadItem::Act(Tool::Stop),
        ]
        .map(|i| (i, BTN)),
    );
    let part = if lane.shown == "needs-approval" {
        &l.lane_head_approval
    } else {
        &l.lane_head
    };
    let pad = part.margin();
    let all = ui.available_rect_before_wrap();
    let widths: Vec<f32> = items.iter().map(|i| i.1).collect();
    let spots = flow(&widths, CARD_GAP_X, all.width() - pad.sum().x, 2);
    let rows = f32::from(spots.last().map_or(0, |s| s.row) + 1);
    // Every row holds a 26 px button but a first one of words alone.
    let heights: Vec<f32> = (0..=spots.last().map_or(0, |s| s.row))
        .map(|r| {
            let tall = items.iter().zip(&spots).any(|((i, _), s)| {
                s.row == r
                    && matches!(
                        i,
                        HeadItem::Act(_) | HeadItem::Boards | HeadItem::Changes | HeadItem::Copy
                    )
            });
            if tall { BTN } else { REPO.line_px() + 6.0 }
        })
        .collect();
    let inner = heights.iter().sum::<f32>() + (rows - 1.0) * CARD_GAP_Y;
    let rect = Rect::from_min_size(all.min, vec2(all.width(), inner + pad.sum().y + 1.0));
    skin::head_ground(ui, rect, part);
    for ((item, _), s) in items.into_iter().zip(spots) {
        let row = usize::from(s.row);
        let above = heights.iter().take(row).sum::<f32>() + f32::from(s.row) * CARD_GAP_Y;
        let spot = Rect::from_min_size(
            rect.min + vec2(pad.leftf() + s.x, pad.topf() + above),
            vec2(s.w, heights[row]),
        );
        at(ui, spot, item.key(), |ui| match item {
            HeadItem::Grip => (extra.draw)(ui, dock::HeadPart::Grip, spot),
            HeadItem::Led => led(ui, spot, lane),
            HeadItem::Name => {
                let style = l.lane_name.text;
                line_in(ui, spot, style, name, l.txt).on_hover_text(name_tip(lane, name));
            }
            HeadItem::Repo => repo_chip(ui, spot, lane),
            HeadItem::Group => (extra.draw)(ui, dock::HeadPart::Group, spot),
            HeadItem::Usage => head_tag(ui, tags[0].as_ref()),
            HeadItem::Health => head_tag(ui, tags[1].as_ref()),
            HeadItem::Quiet => head_tag(ui, tags[2].as_ref()),
            HeadItem::Ring => {
                if let Some((red, tip)) = &ring {
                    super::lane::ring(ui, spot, *red, tip);
                }
            }
            HeadItem::Boards => (extra.draw)(ui, dock::HeadPart::Boards, spot),
            HeadItem::Changes => {
                super::review::changes_button(ui, &lane.id, name);
            }
            HeadItem::Copy => super::lane::copy_all_button(ui, lanes, lane),
            HeadItem::Act(tool) => actions::tool(ui, acts, lane, tool, ctx.0),
        });
    }
    ui.allocate_rect(rect, Sense::hover());
}

/// A mono tag of the head with its tip.
fn head_tag(ui: &mut Ui, t: Option<&actions::HeadTag>) {
    if let Some(t) = t {
        tooltip(tag(ui, t.part, &t.text), &t.tip);
    }
}

/// `.fleet-led`: the lane's color with its glow. The status it stands for is its accessible name.
fn led(ui: &mut Ui, spot: Rect, lane: &Lane) {
    let l = look(ui.ctx());
    let (_, ink) = lane_look(l, &lane.shown);
    let dot = Rect::from_center_size(spot.center(), Vec2::splat(9.0));
    let r = ui.allocate_rect(dot, Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &lane.shown));
    let glow = BoxShadow {
        offset: Vec2::ZERO,
        blur: 6.0,
        spread: 0.0,
        color: alpha(ink, 0.35),
        inset: false,
    };
    box_shadows(ui.painter(), dot, 4.5, [glow].iter());
    ui.painter().circle_filled(dot.center(), 4.5, ink);
}
