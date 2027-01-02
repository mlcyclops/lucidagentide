// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the lane card's middle: the transcript pane (`laneOutHtml`, `buildTurn`, `chipRow`, the catch-up
//! pair), the progress strip (`paintProgress`), the staged prompts, the header ring (`paintRing`) and the copy
//! buttons. Sizes are those of `.fleet-out`, `.fleet-tchip`, `.fleet-queue` and `.lane-progress` in
//! `desktop/renderer/styles.css`.

use egui::{
    Color32, CursorIcon, Label, Rect, Role, ScrollArea, Sense, Shape, Stroke, Ui, UiBuilder, Vec2,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::markdown::{self, prose};
use lucid_ui_kit::paint::{alpha, hairline, mix, paint_icon};
use lucid_ui_kit::parts::thread::{chevron, turned};
use lucid_ui_kit::parts::{Chosen, context_menu, keyed, menu_item, paint_part};
use lucid_ui_kit::type_scale::{CAPTION, MICRO, TINY, TypeStyle};
use lucid_ui_kit::widgets::linediff::DiffKind;
use lucid_ui_kit::widgets::scroll_jump::{
    LANE_JUMP_SHOW_PX, ScrollMetrics, below_fold, page_down_target, should_show_jump,
};
use lucid_ui_kit::widgets::tooltip;

use super::super::model::dock::Role as TurnRole;
use super::super::model::lane_view_model::QueueDir;
use super::super::skin::{IconBtn, band, line, line_in, tag, tag_width, text_width};
use super::super::wire::{Lane, base_name};
use super::progress::{Detail, ring as ring_view, strip};
use super::queue::Action;
use super::transcript::{
    ChipBody, ChipKind, ToolRow, ToolStatus, TurnRow, human_ms, lane_chip, lane_tool_doing,
    transcript_copy_text, turn_reply_text,
};
use super::{Card, Lanes, idle_label, push};
use crate::areas::settings::form::clicked_once;

/// `.fleet-out { max-height }`, on a card no layout sized.
const OUT_H: f32 = 180.0;
/// `.fleet-out { padding }`.
const OUT_PAD: egui::Margin = egui::Margin::symmetric(9, 7);
/// `.fleet-out-wrap { margin-right }`: the scrollbar keeps clear of the card's edge.
const OUT_RIGHT: f32 = 12.0;
/// `.fleet-out { gap }`, and between the parts of a turn.
const GAP: f32 = 4.0;
/// `setLaneNote`'s life, s.
const NOTE_S: f64 = 6.0;
/// `copyOut`: the "copied" beat.
const COPIED_S: f64 = 0.9;
/// `.fleet-out`: 12 px at 1.5.
const TEXT: TypeStyle = TypeStyle::new(12.0).line(1.5);
/// `.fleet-turn-user`, `.fleet-out-empty`, `.fleet-errline`.
const SMALL_LINE: TypeStyle = CAPTION.line(1.5);
/// `.fleet-think`.
const THINK: TypeStyle = TypeStyle::new(11.5).line(1.5);
/// `.fleet-turn-copy`, and the room a reply's first block keeps for it.
const COPY: f32 = 22.0;
const COPY_ROOM: f32 = 28.0;

/// The header's whole-transcript copy (`data-fleet-copy`).
pub(in super::super) fn copy_all_button(ui: &mut Ui, lanes: &mut Lanes, lane: &Lane) {
    let card = lanes.cards.entry(lane.id.clone()).or_default();
    let now = ui.input(|i| i.time);
    let lit = card
        .copied
        .as_ref()
        .is_some_and(|(k, at)| k == "all" && now - at < COPIED_S);
    let l = look(ui.ctx());
    let btn = IconBtn {
        part: &l.lane_button,
        icon: (if lit { "check" } else { "copy" }, 15.0),
        name: "Copy this agent's transcript",
        tip: "Copy this agent's transcript|Copy the whole transcript as plain text",
        ink: lit.then_some(l.green),
    };
    // The text is built on the click only, never per frame.
    if btn.show(ui).clicked() {
        let t = transcript_copy_text(&card.log.turns);
        if !t.is_empty() {
            ui.ctx().copy_text(t);
            card.copied = Some(("all".to_owned(), now));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(COPIED_S));
        }
    }
}

/// The progress sample aged by local time since the status poll that carried it (`agedProgress`), and a
/// repaint a second on so the words keep moving while a turn runs.
fn aged(ui: &Ui, lanes: &Lanes, lane: &Lane) -> Option<super::progress::Progress> {
    let p = lane.card.progress.as_ref()?;
    let age = lanes
        .seen
        .map_or(0.0, |at| (ui.input(|i| i.time) - at).max(0.0));
    if p.state != "idle" && p.state != "dead" {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a non-negative age in ms"
    )]
    let ms = (age * 1000.0) as u64;
    Some(p.aged(ms))
}

/// The header's progress ring (`paintRing`): whether it is red (a gone process, a likely-stuck call) and
/// its tip; `None` while idle.
pub(in super::super) fn ring_of(ui: &Ui, lanes: &Lanes, lane: &Lane) -> Option<(bool, String)> {
    ring_view(aged(ui, lanes, lane).as_ref())
}

/// `.lane-ring`: the empty track of a running turn; the whole track is red when something is wrong.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
pub(in super::super) fn ring(ui: &mut Ui, spot: Rect, red: bool, tip: &str) {
    let l = look(ui.ctx());
    let at = Rect::from_center_size(spot.center(), Vec2::splat(15.0));
    let resp = ui.allocate_rect(at, Sense::hover());
    let ink = if red { l.red } else { l.line_strong };
    // `r="8"` and `stroke-width: 2.6` in a view box of 22.
    let k = 15.0 / 22.0;
    ui.painter()
        .circle_stroke(at.center(), 8.0 * k, Stroke::new(2.6 * k, ink));
    tooltip(resp, tip);
}

/// The transcript pane of one card, `fit` high where a dock preset sizes the card; returns its height.
pub(in super::super) fn lane_pane(
    ui: &mut Ui,
    lanes: &mut Lanes,
    lane: &Lane,
    fit: Option<f32>,
) -> f32 {
    if let Some(t) = lanes.copy_out.take() {
        ui.ctx().copy_text(t);
        lanes.copy_written = true;
    }
    let card = lanes.cards.entry(lane.id.clone()).or_default();
    let mut pressed = None;
    let height = pane(ui, card, lane, fit, &mut pressed);
    if let Some(url) = pressed {
        lanes.pressed = Some((lane.id.clone(), url));
    }
    height
}

/// The transcript pane. Turns outside the viewport are skipped by their measured height, and a control only
/// counts while wholly in view (the catch-up corner excluded), so nothing scrolled away is clickable.
fn pane(
    ui: &mut Ui,
    card: &mut Card,
    lane: &Lane,
    fit: Option<f32>,
    pressed: &mut Option<String>,
) -> f32 {
    let now = ui.input(|x| x.time);
    let all = ui.available_rect_before_wrap();
    let top = all.top();
    let room = all.with_max_x(all.right() - OUT_RIGHT);
    let shown = ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
        scrollbar(ui);
        // `min-height: 64px`; a sized card's pane fills what the bands leave.
        let (least, most) = fit.map_or((64.0, OUT_H), |h| (h, h));
        let mut area = ScrollArea::vertical()
            .id_salt(("lane-out", &lane.id))
            .max_height(most)
            .min_scrolled_height(least)
            .auto_shrink([false, fit.is_none()])
            // Auto-follow the newest line while the reader is at the bottom, never fight a scroll up.
            .stick_to_bottom(true);
        if let Some(y) = card.jump.take() {
            // egui does not clamp a set offset: the end is last frame's bottom.
            area = area.vertical_scroll_offset(y.min(card.bottom));
        }
        let out = area.show_viewport(ui, |ui, vp| {
            lucid_ui_kit::clip::report_clip(ui);
            egui::Frame::new().inner_margin(OUT_PAD).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height((least - OUT_PAD.sum().y - 1.0).max(0.0));
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                turns(ui, card, lane, vp, now, pressed);
            });
        });
        if card.note.as_ref().is_some_and(|(_, at)| now - at >= NOTE_S) {
            card.note = None;
        }
        jump_pair(ui, card, &out);
    });
    shown.response.rect.bottom() - top
}

/// The line of a turn at work, its caret a drawn block.
fn working(ui: &mut Ui) {
    let l = look(ui.ctx());
    let g = TEXT.one_line(ui.ctx(), "working", l.cyan, ui.available_width());
    let size = vec2(g.size().x + 10.0, TEXT.line_px());
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, "working"));
    let caret = Rect::from_center_size(
        egui::pos2(rect.right() - 3.5, rect.center().y),
        vec2(5.0, 12.0),
    );
    ui.painter().rect_filled(caret, 0.0, l.cyan);
    let at = egui::pos2(rect.left(), rect.center().y - g.size().y / 2.0);
    ui.painter().galley(at, g, l.cyan);
}

/// `.fleet-out::-webkit-scrollbar`: a 14 px lane with a 10 px thumb.
fn scrollbar(ui: &mut Ui) {
    let l = look(ui.ctx());
    let v = &mut ui.style_mut().visuals.widgets;
    v.inactive.bg_fill = l.scroll_thumb_h;
    v.hovered.bg_fill = l.scroll_thumb_a;
    v.active.bg_fill = l.accent;
    ui.visuals_mut().extreme_bg_color = Color32::TRANSPARENT;
    let s = &mut ui.spacing_mut().scroll;
    s.floating = false;
    s.foreground_color = false;
    s.dormant_background_opacity = 0.0;
    s.active_background_opacity = 0.0;
    s.interact_background_opacity = 0.0;
    s.bar_width = 10.0;
    s.bar_inner_margin = 2.0;
    s.bar_outer_margin = 2.0;
}

/// Everything in the pane: the turns, the working line, the note.
fn turns(
    ui: &mut Ui,
    card: &mut Card,
    lane: &Lane,
    vp: Rect,
    now: f64,
    pressed: &mut Option<String>,
) {
    let l = look(ui.ctx());
    let mut safe = ui.clip_rect();
    if card.jump_shown {
        safe.max.y -= 72.0;
    }
    let origin = ui.cursor().top();
    // A new width rewraps every turn: measured heights no longer hold.
    let width = ui.available_width();
    if (width - card.heights_width).abs() > 0.5 {
        card.heights.clear();
        card.heights_width = width;
    }
    if card.log.turns.is_empty() && card.live.is_empty() {
        let text = idle_label(lane, card);
        line(ui, SMALL_LINE, text, l.txt_4, text);
    }
    let mut toggle = None;
    let mut copy = None;
    for (i, t) in card.log.turns.iter().enumerate() {
        if i > 0 {
            ui.add_space(GAP);
        }
        let top = ui.cursor().top() - origin;
        if let Some(&h) = card.heights.get(&t.id)
            && (top + h < vp.top() || top > vp.bottom())
        {
            ui.add_space(h);
            continue;
        }
        let h = ui
            .push_id(&t.id, |ui| {
                turn(ui, card, i, t, safe, &mut toggle, &mut copy, pressed);
            })
            .response
            .rect
            .height();
        card.heights.insert(t.id.clone(), h);
    }
    let live = [card.live.settling.as_ref(), Some(&card.live.now)];
    let mut streams = false;
    for (i, b) in live.into_iter().enumerate() {
        let Some(b) = b.filter(|b| !b.is_empty()) else {
            continue;
        };
        if streams || !card.log.turns.is_empty() {
            ui.add_space(GAP);
        }
        streams = true;
        ui.push_id(("live", i), |ui| {
            live_block(ui, b, i == 1, safe, &mut toggle);
        });
    }
    if !streams && !card.log.turns.is_empty() && super::lane_busy(&lane.status) {
        // Nothing arrived yet, or the lane is past the cap of watches.
        ui.add_space(GAP);
        working(ui);
    }
    note_line(ui, card, now);
    if let Some(id) = toggle.filter(|id| !card.live.toggle(id)) {
        card.log.toggle_chip(&id);
        // The turn holding the chip changes height; it is re-measured when next drawn.
        if let Some(t) = card
            .log
            .turns
            .iter()
            .find(|t| t.tools.iter().any(|x| x.id == id))
        {
            card.heights.remove(&t.id);
        }
    }
    if let Some(i) = copy
        && let Some(t) = card.log.turns.get(i)
    {
        ui.ctx().copy_text(turn_reply_text(t));
        card.copied = Some((t.id.clone(), now));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(COPIED_S));
    }
}

/// `[data-lane-live]`: the running turn as it streams: its reasoning, its calls, its words as plain text
/// with a caret while `runs`. Markdown is read once the turn settled.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn live_block(
    ui: &mut Ui,
    b: &super::live::Block,
    runs: bool,
    safe: Rect,
    toggle: &mut Option<String>,
) {
    let l = look(ui.ctx());
    ui.spacing_mut().item_spacing = vec2(0.0, GAP);
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        if let Some(p) = &b.prompt {
            line(ui, SMALL_LINE, p, l.accent_2, p);
        }
        let words = b.thinking.trim();
        if !words.is_empty() {
            thinking(ui, words);
        }
        for t in &b.tools {
            chip(ui, t, safe, toggle);
        }
        // Shown for the whole turn, not just once words arrive: a stretch of calls alone still moves.
        let g = TEXT.wrapped(ui.ctx(), &b.text, l.txt, ui.available_width() - 8.0);
        let end = g.pos_from_cursor(g.end());
        let size = vec2(ui.available_width(), g.size().y.max(TEXT.line_px()));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        if !b.text.is_empty() {
            let at = Rect::from_min_size(rect.min, g.size());
            ui.put(at, Label::new(g));
        }
        if runs {
            let mid = rect.top() + end.center().y.max(TEXT.line_px() / 2.0);
            let caret =
                Rect::from_center_size(pos2(rect.left() + end.right() + 4.0, mid), vec2(5.0, 12.0));
            ui.painter().rect_filled(caret, 0.0, l.cyan);
        }
    });
}

/// `.fleet-errline`: what went wrong, on one line.
fn error_line(ui: &mut Ui, text: &str) {
    let l = look(ui.ctx());
    let (row, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), SMALL_LINE.line_px()),
        Sense::hover(),
    );
    let icon = Rect::from_center_size(pos2(row.left() + 5.5, row.center().y), Vec2::splat(11.0));
    paint_icon(ui.painter(), icon, "info", l.red);
    let words = row.with_min_x(row.left() + 16.0);
    line_in(ui, words, SMALL_LINE, text, l.red).on_hover_text(text);
}

/// FLEET-087: a refused action's note, after the transcript and never part of it (`setLaneNote`).
fn note_line(ui: &mut Ui, card: &Card, now: f64) {
    let Some((text, at)) = card.note.as_ref().filter(|(_, at)| now - at < NOTE_S) else {
        return;
    };
    ui.add_space(GAP);
    error_line(ui, text);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(NOTE_S - (now - at)));
}

/// The catch-up pair (`syncLaneJump`, `onLaneJumpClick`): shown only while scrolled away from the bottom, pinned
/// over the pane's bottom-right. A page down keeps a line of overlap; the end is instant.
fn jump_pair(ui: &mut Ui, card: &mut Card, out: &egui::scroll_area::ScrollAreaOutput<()>) {
    let m = ScrollMetrics::new(
        out.content_size.y,
        out.state.clamped_offset().y,
        out.inner_rect.height(),
    );
    let r = out.inner_rect;
    let bottom = (out.content_size.y - r.height()).max(0.0);
    card.bottom = bottom;
    // `paintLaneOutput`: within the lane's 28 px of the end when new content lands, keep following.
    // egui's own stick needs the exact end, so a small scroll would stop it.
    let growth = out.content_size.y - card.content_h;
    card.content_h = out.content_size.y;
    let below = below_fold(m);
    if growth > 0.5 && below > 0.5 && below - growth < LANE_JUMP_SHOW_PX {
        card.jump = Some(bottom);
        card.jump_shown = false;
        ui.ctx().request_repaint();
        return;
    }
    card.jump_shown = should_show_jump(m, LANE_JUMP_SHOW_PX);
    if !card.jump_shown {
        return;
    }
    let l = look(ui.ctx());
    let page = page_down_target(m, TEXT.line_px(), 80.0).min(bottom);
    let mut pick = None;
    // `.fleet-jump`: 20 px off the pane's right edge, 40 and 10 px over its bottom.
    let edge = r.right() + ui.spacing().scroll.allocated_width();
    for (up, icon, tip, to) in [
        (40.0, "chevronDown", "Down one page", page),
        (10.0, "chevronsDown", "Jump to the end", bottom),
    ] {
        let spot = Rect::from_min_size(
            pos2(edge - 20.0 - 24.0, r.bottom() - up - 24.0),
            Vec2::splat(24.0),
        );
        let btn = IconBtn {
            part: &l.lane_jump,
            icon: (icon, 13.0),
            name: tip,
            tip,
            ink: None,
        };
        let pressed = ui
            .scope_builder(UiBuilder::new().id_salt(tip).max_rect(spot), |ui| {
                btn.show(ui).clicked()
            })
            .inner;
        if pressed {
            pick = Some(to);
        }
    }
    if pick.is_some() {
        card.jump = pick;
        ui.ctx().request_repaint();
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one turn's draw: the card, its index, the visible rect and the two out-params"
)]
fn turn(
    ui: &mut Ui,
    card: &Card,
    index: usize,
    t: &TurnRow,
    safe: Rect,
    toggle: &mut Option<String>,
    copy: &mut Option<usize>,
    pressed: &mut Option<String>,
) {
    let l = look(ui.ctx());
    let reply = t.role == TurnRole::Assistant;
    let col = ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        if !reply {
            line(ui, SMALL_LINE, &t.text, l.accent_2, &t.text);
            return;
        }
        let mut first = true;
        // The first block keeps clear of the copy button.
        let mut block = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
            let lead = std::mem::take(&mut first);
            if !lead {
                ui.add_space(GAP);
            }
            let all = ui.available_rect_before_wrap();
            let room = if lead { COPY_ROOM } else { 0.0 };
            let at = all.with_max_x(all.right() - room);
            ui.scope_builder(UiBuilder::new().max_rect(at), add);
        };
        if let Some(th) = &t.thinking {
            block(ui, &mut |ui| thinking(ui, th));
        }
        for tool in &t.tools {
            block(ui, &mut |ui| chip(ui, tool, safe, toggle));
        }
        if !t.text.trim().is_empty() {
            block(ui, &mut |ui| {
                let out = match card.docs.get(&t.id) {
                    Some(doc) => prose::prose_lane(ui, doc),
                    None => prose::prose_lane(ui, &markdown::parse(&t.text)),
                };
                if out.link.is_some() {
                    *pressed = out.link;
                }
            });
        }
        if let Some(e) = &t.error {
            block(ui, &mut |ui| error_line(ui, e));
        }
    });
    if copy_button(ui, card, t, col.response.rect, safe) {
        *copy = Some(index);
    }
}

/// `.fleet-turn-copy` rides a sticky strip: at the top of the turn's visible part (`.fleet-turn-acts`), and
/// only while it fits wholly in view. A reply's shows faintly at rest, a prompt's under the pointer.
fn copy_button(ui: &mut Ui, card: &Card, t: &TurnRow, rect: Rect, safe: Rect) -> bool {
    let l = look(ui.ctx());
    let now = ui.input(|i| i.time);
    let reply = t.role == TurnRole::Assistant;
    // A prompt is one line: its button is no taller, so it never lies over the reply's under it.
    let size = vec2(COPY, if reply { COPY } else { 14.0 });
    let y = rect
        .top()
        .max(safe.top())
        .min(rect.bottom() - size.y)
        .max(rect.top());
    let btn = Rect::from_min_size(pos2(rect.right() - size.x, y), size);
    if !safe.contains_rect(btn) {
        return false;
    }
    let lit = card
        .copied
        .as_ref()
        .is_some_and(|(k, at)| k == &t.id && now - at < COPIED_S);
    let (name, tip) = if reply {
        (
            "Copy this reply",
            "Copy this reply|The reply as the agent wrote it, tables and all",
        )
    } else {
        ("Copy this prompt", "Copy this prompt")
    };
    let icon = IconBtn {
        part: &l.lane_copy,
        icon: (
            if lit { "check" } else { "copy" },
            if reply { 13.0 } else { 10.0 },
        ),
        name,
        tip,
        ink: lit.then_some(l.green),
    };
    let hot = ui.rect_contains_pointer(rect) || lit;
    ui.scope_builder(UiBuilder::new().id_salt("copy").max_rect(btn), |ui| {
        let focused = ui
            .memory(egui::Memory::focused)
            .is_some_and(|f| Some(f) == ui.data(|d| d.get_temp(ui.scope_id())));
        ui.set_opacity(match (hot || focused, reply) {
            (true, _) => 1.0,
            (false, true) => 0.7,
            (false, false) => 0.0,
        });
        let r = icon.sized(ui, size);
        ui.data_mut(|d| d.insert_temp(ui.scope_id(), r.id));
        r.clicked()
    })
    .inner
}

/// `.fleet-think`: the agent's reasoning beside a bar.
fn thinking(ui: &mut Ui, text: &str) {
    let l = look(ui.ctx());
    let room = ui.available_rect_before_wrap();
    let g = THINK.wrapped(ui.ctx(), text, l.txt_2, (room.width() - 10.0).max(40.0));
    let (rect, _) = ui.allocate_exact_size(vec2(room.width(), g.size().y + 2.0), Sense::hover());
    let bar = rect.with_max_x(rect.left() + 2.0);
    hairline(ui.painter(), bar, mix(l.accent, 0.35, l.line_strong));
    let words = Rect::from_min_size(rect.min + vec2(10.0, 1.0), g.size());
    ui.put(words, Label::new(g));
}

/// `.fleet-q-chip`, `.fleet-q-chip > b`, and its small buttons.
const STAGED: TypeStyle = MICRO.line(1.5);
const STAGED_NO: TypeStyle = TypeStyle::new(9.5).weight(700.0).line(1.5).mono();
const STAGED_COUNT: TypeStyle = TypeStyle::new(9.5).line(1.5).mono();
const STAGED_BTN: TypeStyle = TypeStyle::new(9.5).in_control();
/// `.fleet-q-btn` is 16 px square. Its box is 14 px high, so the rows keep 6 px between their buttons.
const STAGED_H: f32 = 14.0;
const STAGED_GAP: f32 = 6.0;

/// The staged-prompt strip (`paintQueueStrip`): one line per queued prompt, in run order, ellipsized,
/// with Update, Push now, reorder and remove; right-click opens Copy prompt, Copy and remove and Steer.
pub(in super::super) fn queue_strip(ui: &mut Ui, lanes: &mut Lanes, lane: &Lane) {
    let Lanes { cards, actions, .. } = lanes;
    let card = cards.entry(lane.id.clone()).or_default();
    let shown = card.queued.as_ref().unwrap_or(&lane.card.queued);
    if shown.is_empty() {
        return;
    }
    let l = look(ui.ctx());
    let running = super::queue::busy(lane) == push::Source::Busy;
    let mut act = None;
    // The engine works by index: after a change, no control until a status asked after it lands, so a
    // second press can never hit the row that moved into the first one's place.
    let held = card.held_at.is_some();
    band(ui, &l.lane_queue, l.line_soft, |ui| {
        if held {
            ui.disable();
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        // The engine takes the first prompt when a turn ends, and the rest move up: a press stays with
        // the prompt it began on.
        let mut twins = std::collections::HashMap::new();
        for (i, s) in shown.iter().enumerate() {
            let nth = twins.entry(&s.text).or_insert(0_usize);
            *nth += 1;
            let got = keyed(ui, ("staged", &s.text, *nth), |ui| {
                staged(ui, card, (i, shown.len()), s, running)
            });
            act = act.or(got);
        }
    });
    if let Some(a) = act {
        if !matches!(a, Action::Copy(_, false)) {
            card.held_at = Some(ui.input(|i| i.time));
        }
        actions.push((lane.id.clone(), a));
        ui.ctx().request_repaint();
    }
}

/// One staged prompt (`.fleet-q-chip`).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn staged(
    ui: &mut Ui,
    card: &Card,
    (i, len): (usize, usize),
    s: &super::queue::Staged,
    running: bool,
) -> Option<Action> {
    let l = look(ui.ctx());
    let place = i + 1;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let number = place.to_string();
    let number_w = text_width(ui, STAGED_NO, &number).max(12.0);
    let at = Rect::from_min_size(row.min, vec2(number_w, row.height()));
    let number_g = text_width(ui, STAGED_NO, &number);
    line_in(
        ui,
        at.with_min_x(at.right() - number_g),
        STAGED_NO,
        &number,
        l.txt_4,
    );
    let mut act = None;
    let mut right = staged_controls(ui, card, (i, len), row, &mut act);
    for (count, word, ride) in [
        (s.files, if s.files == 1 { "file" } else { "files" }, "file"),
        (s.images, "img", "image"),
    ] {
        if count == 0 {
            continue;
        }
        let text = format!("{count} {word}");
        let count_w = text_width(ui, STAGED_COUNT, &text);
        let spot = Rect::from_min_max(
            pos2(right - count_w - 0.5, row.top()),
            pos2(right, row.bottom()),
        );
        let plural = if count == 1 { "" } else { "s" };
        line_in(ui, spot, STAGED_COUNT, &text, l.txt_4)
            .on_hover_text(format!("{count} {ride}{plural} ride with this prompt"));
        right = spot.left() - STAGED_GAP;
    }
    // `openStagedMenu`: the item menu on right-click anywhere on the prompt's words.
    let words = Rect::from_min_max(pos2(at.right() + 5.0, row.top()), pos2(right, row.bottom()));
    let resp = ui
        .interact(words, ui.scope_id().with("words"), Sense::click())
        .on_hover_text(&s.text);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &s.text));
    let text_g = STAGED.one_line(ui.ctx(), &s.text, l.txt_2, words.width().max(0.0));
    let y = words.center().y - text_g.size().y / 2.0;
    ui.painter().galley(pos2(words.left(), y), text_g, l.txt_2);
    context_menu(&resp, |ui| {
        if menu_item(ui, true, "Copy prompt", "").clicked() {
            act = Some(Action::Copy(i, false));
            ui.close();
        }
        if menu_item(ui, true, "Copy and remove", "").clicked() {
            act = Some(Action::Copy(i, true));
            ui.close();
        }
        // `canSteer`: text only, while a turn runs.
        if running
            && s.images + s.files == 0
            && menu_item(ui, true, "Steer running turn", "").clicked()
        {
            act = Some(Action::Steer(i));
            ui.close();
        }
    });
    act
}

/// A staged prompt's buttons at the right of `row`: Update, Push now, earlier, later, remove. Returns
/// where they begin.
fn staged_controls(
    ui: &mut Ui,
    card: &Card,
    (i, len): (usize, usize),
    row: Rect,
    act: &mut Option<Action>,
) -> f32 {
    let n = i + 1;
    let (push_label, push_name, push_tip) = if card.pushing {
        (
            "Pushing\u{2026}",
            "Push in progress".to_owned(),
            "Pushing|A new agent on its own worktree is starting for a prompt from this one",
        )
    } else {
        (
            "Push now",
            format!("Push staged prompt {n} to a new parallel agent on its own worktree"),
            "Push now|Run this in parallel in a new agent on its own worktree while this one keeps working",
        )
    };
    let buttons = [
        (
            "Update",
            format!("Update staged prompt {n}"),
            "Update|Pull this prompt, its images and its files back into the composer to edit",
            true,
            Action::Update(i),
        ),
        (
            push_label,
            push_name,
            push_tip,
            !card.pushing,
            Action::Push(i),
        ),
        (
            "arrowUp",
            format!("Move staged prompt {n} up"),
            "Run earlier",
            i > 0,
            Action::Move(i, QueueDir::Earlier),
        ),
        (
            "arrowDown",
            format!("Move staged prompt {n} down"),
            "Run later",
            n < len,
            Action::Move(i, QueueDir::Later),
        ),
        (
            "close",
            format!("Remove staged prompt {n}"),
            "Remove",
            true,
            Action::Remove(i),
        ),
    ];
    let widths: Vec<f32> = buttons
        .iter()
        .map(|b| {
            if b.0.starts_with(char::is_uppercase) {
                (text_width(ui, STAGED_BTN, b.0) + 8.0).ceil()
            } else {
                16.0
            }
        })
        .collect();
    let start = row.right() - widths.iter().map(|w| w + STAGED_GAP).sum::<f32>();
    let mut x = start + STAGED_GAP;
    for ((label, name, tip, on, what), w) in buttons.into_iter().zip(widths) {
        let spot = Rect::from_center_size(pos2(x + w / 2.0, row.center().y), vec2(w, STAGED_H));
        x += w + STAGED_GAP;
        let pressed = ui
            .scope_builder(UiBuilder::new().id_salt(tip).max_rect(spot), |ui| {
                if !on {
                    ui.disable();
                }
                staged_button(ui, label, &name, tip)
            })
            .inner;
        // Moving a prompt keeps it in the strip; the other buttons take it out.
        let pressed = match what {
            Action::Move(..) => pressed.clicked(),
            _ => clicked_once(&pressed),
        };
        if pressed {
            *act = Some(what);
        }
    }
    start
}

/// `.fleet-q-btn`: a word, or an arrow or cross drawn as its character looks.
fn staged_button(ui: &mut Ui, label: &str, name: &str, tip: &str) -> egui::Response {
    let l = look(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let on = ui.is_enabled();
    r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, on, name));
    let painted = paint_part(
        ui,
        rect.expand2(vec2(0.0, 1.0)),
        &r,
        &l.lane_queue_button,
        Chosen::No,
    );
    let p = &painted.painter;
    let mid = rect.center();
    let ink = painted.text;
    let pen = Stroke::new(1.0, ink);
    let pt = |x: f32, y: f32| mid + vec2(x, y);
    match label {
        "arrowUp" | "arrowDown" => {
            let d = if label == "arrowUp" { -1.0 } else { 1.0 };
            p.line_segment([pt(0.0, -3.5 * d), pt(0.0, 3.5 * d)], pen);
            p.add(Shape::line(
                vec![pt(-2.5, d), pt(0.0, 3.5 * d), pt(2.5, d)],
                pen,
            ));
        }
        "close" => {
            p.line_segment([pt(-2.5, -2.5), pt(2.5, 2.5)], pen);
            p.line_segment([pt(-2.5, 2.5), pt(2.5, -2.5)], pen);
        }
        word => {
            let g = STAGED_BTN.one_line(ui.ctx(), word, ink, rect.width());
            p.galley(mid - g.size() / 2.0, g, ink);
        }
    }
    tooltip(r.on_hover_cursor(CursorIcon::PointingHand), tip)
}

/// The pasted-image strip over the composer (`paintAttachStrip`): the images an Update brought back ride the
/// next prompt the card actions' composer sends.
pub(in super::super) fn attach_strip(ui: &mut Ui, lanes: &mut Lanes, lane: &Lane) {
    let card = lanes.cards.entry(lane.id.clone()).or_default();
    if card.images.is_empty() {
        return;
    }
    let l = look(ui.ctx());
    band(ui, &l.lane_attach, l.line_soft, |ui| {
        let mut drop = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (i, im) in card.images.iter().enumerate() {
                let kind = im.mime_type.trim_start_matches("image/");
                tag(ui, &l.lane_usage, &format!("image {} ({kind})", i + 1));
                let btn = IconBtn {
                    part: &l.lane_queue_button,
                    icon: ("close", 9.0),
                    name: &format!("Remove pasted image {}", i + 1),
                    tip: "Remove this image",
                    ink: None,
                };
                if clicked_once(&btn.show(ui)) {
                    drop = Some(i);
                }
            }
        });
        if let Some(i) = drop {
            card.images.remove(i);
        }
    });
}

/// The state mark's tooltip.
fn state_tip(s: ToolStatus, ms: Option<u64>) -> String {
    match (s, ms.map(human_ms)) {
        (ToolStatus::Open, _) => "running".to_owned(),
        (ToolStatus::Done, Some(x)) => format!("done in {x}"),
        (ToolStatus::Done, None) => "done".to_owned(),
        (ToolStatus::Failed, Some(x)) => format!("failed after {x}"),
        (ToolStatus::Failed, None) => "failed".to_owned(),
    }
}

/// `CHIP_ICON`, and the glyph's color (`.fleet-tchip.<kind> .ic`).
fn kind_icon(l: &Look, k: ChipKind) -> (&'static str, Color32) {
    match k {
        ChipKind::Read | ChipKind::Search => ("search", l.cyan),
        ChipKind::Edit | ChipKind::Write => ("folder", l.txt_2),
        ChipKind::Run => ("command", l.amber),
        ChipKind::Fetch => ("link", l.cyan),
        ChipKind::Task => ("runs", l.accent_2),
        ChipKind::Other => ("command", l.accent_2),
    }
}

/// `.fleet-tchip`, its file, its counts and its state.
const TOOL: TypeStyle = MICRO.in_control().mono();
const TOOL_SMALL: TypeStyle = TINY.in_control().mono();
const TOOL_GAP: f32 = 5.0;
/// `.fleet-diff-path { max-width }`.
const FILE_MAX: f32 = 110.0;

/// `.fleet-tchip-state[data-state="open"]`: a ring with one lit quarter that turns.
fn running_mark(ui: &Ui, p: &egui::Painter, center: egui::Pos2) {
    let l = look(ui.ctx());
    let r = 3.25;
    p.circle_stroke(center, r, Stroke::new(1.5, alpha(l.cyan, 0.35)));
    let turn = (ui.input(|i| i.time) / 0.9).fract();
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a fraction of one turn"
    )]
    let from = turn as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_4 * 3.0;
    let arc = (0_u8..=6)
        .map(|i| {
            let a = from + f32::from(i) / 6.0 * std::f32::consts::FRAC_PI_2;
            center + r * vec2(a.cos(), a.sin())
        })
        .collect();
    p.add(egui::Shape::line(arc, Stroke::new(1.5, l.cyan)));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(80));
}

/// One tool call (`chipRow`): icon, tool word, doing line, file, diffstat, state mark, chevron; then the
/// drilldown when open.
#[expect(
    clippy::many_single_char_names,
    clippy::too_many_lines,
    reason = "one box drawn left to right; l, m, p, r and w are its own names"
)]
fn chip(ui: &mut Ui, t: &ToolRow, safe: Rect, toggle: &mut Option<String>) {
    let l = look(ui.ctx());
    let fresh;
    let (ch, doing) = if let Some((ch, doing)) = &t.glance {
        (ch, doing.as_str())
    } else {
        fresh = (lane_chip(t), lane_tool_doing(t));
        (&fresh.0, fresh.1.as_str())
    };
    let part = if ch.failed {
        &l.lane_tool_fail
    } else {
        &l.lane_tool
    };
    let m = part.margin();
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), part.height()), Sense::hover());
    let id = ui.scope_id().with(("lane-chip", &t.id));
    // Only a chip wholly in view is a control: one scrolled half out is drawn, not offered.
    let live = ch.has_body && safe.contains_rect(rect);
    let sense = if live { Sense::click() } else { Sense::hover() };
    let r = ui.interact(rect, id, sense);
    if live {
        let name = format!("{}: {doing}", ch.k);
        r.widget_info(|| WidgetInfo::labeled(Role::DisclosureTriangle, true, &name));
        ui.ctx()
            .accesskit_node_builder(id, |n| n.set_expanded(t.open));
        if r.clicked() {
            *toggle = Some(t.id.clone());
        }
    }
    let painted = paint_part(ui, rect, &r, part, Chosen::No);
    let p = &painted.painter;
    let mid = rect.center().y;
    let square = |x: f32, px: f32| Rect::from_center_size(pos2(x + px / 2.0, mid), Vec2::splat(px));
    let (icon, tint) = kind_icon(l, ch.kind);
    let (tint, strong) = if ch.failed {
        (l.amber, l.amber)
    } else {
        (tint, l.txt_2)
    };
    let mut x = rect.left() + m.leftf();
    paint_icon(p, square(x, 11.0), icon, tint);
    x += 11.0 + TOOL_GAP;
    let put = |x: f32, style: TypeStyle, text: &str, ink: Color32, max: f32| {
        let g = style.one_line(ui.ctx(), text, ink, max.max(0.0));
        let w = g.size().x;
        p.galley(pos2(x, mid - g.size().y / 2.0), g, ink);
        w
    };
    // The right-hand marks are placed first, so the doing line takes what is left.
    let mut right = rect.right() - m.rightf();
    if ch.has_body {
        right -= 11.0;
        chevron(
            p,
            square(right, 11.0),
            turned(ui.ctx(), id, t.open),
            l.txt_4,
        );
        right -= TOOL_GAP;
    }
    if t.status == Some(ToolStatus::Open) {
        right -= 10.0;
        running_mark(ui, p, pos2(right + 5.0, mid));
        right -= TOOL_GAP;
    } else if let Some(s) = t.status {
        let took = t.elapsed_ms.map(human_ms).unwrap_or_default();
        let w = text_width(ui, TOOL_SMALL, &took);
        let mark = 9.0;
        right -= w + mark + if took.is_empty() { 0.0 } else { 2.0 };
        let (glyph, ink) = match s {
            ToolStatus::Done => ("check", l.txt_4),
            ToolStatus::Failed | ToolStatus::Open => ("close", l.txt_3),
        };
        paint_icon(p, square(right, mark), glyph, ink);
        put(right + mark + 2.0, TOOL_SMALL, &took, ink, w + 1.0);
        right -= TOOL_GAP;
    }
    if let Some(d) = ch.diffstat {
        for (text, ink) in [
            (format!("-{}", d.del), l.red),
            (format!("+{}", d.add), l.green),
        ] {
            let w = text_width(ui, TOOL_SMALL, &text);
            right -= w;
            put(right, TOOL_SMALL, &text, ink, w + 1.0);
            right -= 4.0;
        }
        right -= TOOL_GAP - 4.0;
    }
    if let Some(code) = t.code.as_ref().filter(|c| !c.path.is_empty()) {
        let file = base_name(&code.path);
        let w = text_width(ui, TOOL_SMALL, file).min(FILE_MAX);
        right -= w;
        put(right, TOOL_SMALL, file, l.txt_3, w + 0.5);
        right -= TOOL_GAP;
    }
    x += put(x, TOOL.weight(600.0), &ch.k, strong, right - x) + TOOL_GAP;
    put(x, TOOL, doing, painted.text, right - x);
    let mut tip = match &t.code {
        Some(code) if !code.path.is_empty() => format!("{}|{}", ch.k, code.path),
        _ if !ch.detail.is_empty() => ch.detail.clone(),
        _ => ch.k.clone(),
    };
    if let Some(s) = t.status {
        tip.push_str(if tip.contains('|') { " \u{b7} " } else { "|" });
        tip.push_str(&state_tip(s, t.elapsed_ms));
    }
    tooltip(
        if live {
            r.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            r
        },
        &tip,
    );
    if t.open
        && let Some(body) = &t.body
    {
        drilldown(ui, body, id);
    }
}

/// `.fleet-tinline-pre`.
const DRILL: TypeStyle = TINY.line(1.5).mono();

/// The chevron drilldown (`chipBody`): diff rows colored, a command or title verbatim, scrolling in both
/// directions past 220 px.
fn drilldown(ui: &mut Ui, body: &ChipBody, id: egui::Id) {
    let l = look(ui.ctx());
    ui.add_space(2.0);
    let slot = ui.painter().add(Shape::Noop);
    let out = egui::Frame::new().inner_margin(1).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::both()
            .id_salt(id)
            .max_height(218.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(7, 5))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        let mut row = |text: &str, ink: Color32| {
                            let job = DRILL.job(ui.ctx(), text, ink, f32::INFINITY);
                            ui.add(Label::new(job).extend());
                        };
                        match body {
                            ChipBody::Diff(rows) => {
                                for r in rows {
                                    row(
                                        &r.text,
                                        match r.kind {
                                            DiffKind::Add => l.green,
                                            DiffKind::Del => l.red,
                                            DiffKind::Ctx => l.txt_3,
                                        },
                                    );
                                }
                            }
                            ChipBody::Input(s) | ChipBody::Detail(s) => row(s, l.txt_2),
                        }
                    });
            });
    });
    let rect = out.response.rect;
    lucid_ui_kit::parts::set_face(ui, slot, rect, &l.lane_tool_body.rest);
    ui.add_space(4.0);
}

/// `.lane-progress` under the transcript (`paintProgress`), in the quiet default. `buttons` ends the row of
/// the pill when `urgent`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
pub(in super::super) fn progress_strip(
    ui: &mut Ui,
    lanes: &Lanes,
    lane: &Lane,
    urgent: bool,
    buttons: impl FnOnce(&mut Ui),
) {
    let progress = aged(ui, lanes, lane);
    let Some(s) = strip(progress.as_ref(), lane.card.waiting.as_ref(), Detail::Quiet) else {
        return;
    };
    let l = look(ui.ctx());
    let text = l.lane_progress.text;
    band(ui, &l.lane_progress, l.line_soft, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
        if !s.est.is_empty() {
            line(ui, text, &s.est, l.txt_3, "");
        }
        if s.pill.is_some() || !s.signal.is_empty() || urgent {
            ui.horizontal(|ui| {
                if let Some((state, words, tip)) = &s.pill {
                    let part = match state.as_str() {
                        "streaming" | "working" => &l.alive_ok,
                        "dead" | "stuck" => &l.alive_dead,
                        "flat" => &l.alive_flat,
                        "idle" => &l.alive,
                        _ => &l.alive_wait,
                    };
                    // `max-width: 60%`.
                    let most = ui.available_width() * 0.6;
                    let w = tag_width(ui, part, words).min(most);
                    let r = ui
                        .scope(|ui| {
                            ui.set_max_width(w);
                            tag(ui, part, words)
                        })
                        .inner;
                    if !tip.is_empty() {
                        r.on_hover_text(tip);
                    }
                }
                if !s.signal.is_empty() {
                    let w = text_width(ui, text, &s.signal).min(ui.available_width());
                    ui.scope(|ui| {
                        ui.set_max_width(w + 0.5);
                        line(ui, text, &s.signal, l.txt_4, "");
                    });
                }
                if urgent {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    buttons(ui);
                }
            });
        }
        if let Some(w) = &s.wait {
            line(ui, text, w, l.amber_txt, w);
        }
    });
}
