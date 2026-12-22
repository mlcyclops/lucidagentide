// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the lane card's middle: the transcript pane (`laneOutHtml`, `buildTurn`, `chipRow`, the catch-up
//! pair), the progress strip (`paintProgress`), the header ring (`paintRing`) and the copy buttons. Sizes follow
//! `.fleet-out`, `.fleet-tchip` and `.lane-progress` in `desktop/renderer/styles.css`.

use egui::{
    Color32, FontId, Frame, Label, Margin, RichText, ScrollArea, Sense, Stroke, Ui, WidgetInfo,
    vec2,
};
use lucid_ui_kit::markdown;
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::linediff::DiffKind;
use lucid_ui_kit::widgets::scroll_jump::{
    LANE_JUMP_SHOW_PX, ScrollMetrics, below_fold, page_down_target, should_show_jump,
};
use lucid_ui_kit::widgets::tip_text::tip_name;

use super::super::model::dock::Role;
use super::super::model::lane_view_model::QueueDir;
use super::super::wire::{Lane, base_name};
use super::progress::{Detail, ring as ring_view, strip};
use super::queue::Action;
use super::transcript::{
    ChipBody, ChipKind, ToolRow, ToolStatus, TurnRow, human_ms, lane_chip, lane_tool_doing,
    transcript_copy_text, turn_reply_text,
};
use super::{Card, Lanes, idle_label, push};

/// The transcript pane's height on a card.
const OUT_H: f32 = 170.0;
/// `setLaneNote`'s life, s.
const NOTE_S: f64 = 6.0;
/// The composer's growth cap (`autosizeLaneInput(t, 64)`).
const INPUT_CAP: f32 = 64.0;
/// `copyOut`: the "copied" beat.
const COPIED_S: f64 = 0.9;
/// The lane font's line height, for the page step's overlap.
const LINE_H: f32 = 18.0;

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

fn mono(text: &str, size: f32, color: Color32) -> RichText {
    RichText::new(text)
        .font(FontId::monospace(size))
        .color(color)
}

/// A one-line label cut with an ellipsis, the full text on hover (Invariant 11).
fn line(ui: &mut Ui, text: RichText, tip: &str) -> egui::Response {
    let r = ui.add(Label::new(text).truncate().show_tooltip_when_elided(false));
    if tip.is_empty() {
        r
    } else {
        r.on_hover_text(tip)
    }
}

/// A drawn icon (the bundled fonts carry no copy, check or chevron glyphs).
#[derive(Clone, Copy)]
enum Glyph {
    Copy,
    Check,
    Up,
    Down,
    End,
    Close,
    Send,
}

/// An icon-only button drawn with the painter: 24 px, framed on hover, named by its tip's title for
/// screen readers and tests (as the kit's `icon_button`).
fn paint_button(ui: &mut Ui, glyph: Glyph, tip: &str) -> egui::Response {
    named_button(ui, glyph, &tip_name(tip), tip)
}

/// [`paint_button`] with its own accessible name; off inside a disabled ui.
fn named_button(ui: &mut Ui, glyph: Glyph, name: &str, tip: &str) -> egui::Response {
    let enabled = ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), sense);
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let vis = ui.style().interact(&resp);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4, vis.bg_fill);
    }
    let ink = if enabled {
        vis.fg_stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    let stroke = Stroke::new(1.3, ink);
    let mid = rect.center();
    let pt = |x: f32, y: f32| mid + vec2(x, y);
    let pa = ui.painter();
    match glyph {
        Glyph::Copy => {
            let back = egui::Rect::from_min_size(pt(-4.5, -4.5), vec2(7.0, 7.0));
            pa.rect_stroke(back, 1, stroke, egui::StrokeKind::Middle);
            let front = back.translate(vec2(2.5, 2.5));
            pa.rect_filled(front, 1, ui.visuals().panel_fill);
            pa.rect_stroke(front, 1, stroke, egui::StrokeKind::Middle);
        }
        Glyph::Check => {
            pa.line(vec![pt(-4.0, 0.0), pt(-1.0, 3.5), pt(4.5, -3.5)], stroke);
        }
        Glyph::Up => {
            pa.line(vec![pt(-4.0, 2.0), pt(0.0, -2.0), pt(4.0, 2.0)], stroke);
        }
        Glyph::Send => {
            pa.line(vec![pt(-3.0, -4.0), pt(2.0, 0.0), pt(-3.0, 4.0)], stroke);
            pa.line(vec![pt(1.0, -4.0), pt(6.0, 0.0), pt(1.0, 4.0)], stroke);
        }
        Glyph::Close => {
            pa.line_segment([pt(-3.5, -3.5), pt(3.5, 3.5)], stroke);
            pa.line_segment([pt(-3.5, 3.5), pt(3.5, -3.5)], stroke);
        }
        Glyph::Down => {
            pa.line(vec![pt(-4.0, -2.0), pt(0.0, 2.0), pt(4.0, -2.0)], stroke);
        }
        Glyph::End => {
            pa.line(vec![pt(-4.0, -4.0), pt(0.0, 0.0), pt(4.0, -4.0)], stroke);
            pa.line(vec![pt(-4.0, 1.0), pt(0.0, 5.0), pt(4.0, 1.0)], stroke);
        }
    }
    lucid_ui_kit::widgets::tooltip(resp, tip)
}

/// The header's whole-transcript copy (`data-fleet-copy`).
pub(in super::super) fn copy_all_button(ui: &mut Ui, lanes: &mut Lanes, lane: &Lane) {
    let card = lanes.cards.entry(lane.id.clone()).or_default();
    let now = ui.input(|i| i.time);
    let lit = card
        .copied
        .as_ref()
        .is_some_and(|(k, at)| k == "all" && now - at < COPIED_S);
    let tip = "Copy this agent's transcript|Copy the whole transcript as plain text";
    // The text is built on the click only, never per frame.
    if paint_button(ui, if lit { Glyph::Check } else { Glyph::Copy }, tip).clicked() {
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

/// The header's progress ring (`paintRing`): a hollow ring while a turn runs, red for a gone process or a
/// likely-stuck call; hidden while idle.
pub(in super::super) fn ring(ui: &mut Ui, p: &Palette, lanes: &Lanes, lane: &Lane) {
    let Some((red, tip)) = ring_view(aged(ui, lanes, lane).as_ref()) else {
        return;
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
    let tone = if red { c(p, "red") } else { c(p, "cyan") };
    ui.painter().circle_stroke(
        rect.center(),
        5.5,
        Stroke::new(2.0, tone.gamma_multiply(0.45)),
    );
    lucid_ui_kit::widgets::tooltip(resp, &tip);
}

/// The transcript pane and the progress strip of one card.
pub(in super::super) fn lane_body(ui: &mut Ui, p: &Palette, lanes: &mut Lanes, lane: &Lane) {
    if let Some(t) = lanes.copy_out.take() {
        ui.ctx().copy_text(t);
        lanes.copy_written = true;
    }
    let progress = aged(ui, lanes, lane);
    let Lanes {
        cards,
        actions,
        links,
        ..
    } = lanes;
    let card = cards.entry(lane.id.clone()).or_default();
    // A reply's links go through `AreaCtx::open_external` (next frame), never egui's own open.
    let before = ui.ctx().output(|o| o.commands.len());
    pane(ui, p, card, lane);
    ui.ctx().output_mut(|o| {
        let mut n = 0;
        o.commands.retain(|c| {
            n += 1;
            match c {
                egui::OutputCommand::OpenUrl(u) if n > before => {
                    links.push(u.url.clone());
                    false
                }
                _ => true,
            }
        });
    });
    progress_strip(ui, p, lane, progress.as_ref());
    queue_strip(ui, p, card, lane, actions);
}

/// The transcript pane. Turns outside the viewport are skipped by their measured height, and a control only
/// counts while wholly in view (the catch-up corner excluded), so nothing scrolled away is clickable.
fn pane(ui: &mut Ui, p: &Palette, card: &mut Card, lane: &Lane) {
    let now = ui.input(|x| x.time);
    Frame::new()
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut area = ScrollArea::vertical()
                .id_salt(("lane-out", &lane.id))
                .max_height(OUT_H)
                .auto_shrink([false, true])
                // Auto-follow the newest line while the reader is at the bottom, never fight a scroll up.
                .stick_to_bottom(true);
            if let Some(y) = card.jump.take() {
                // egui does not clamp a set offset: the end is last frame's bottom.
                area = area.vertical_scroll_offset(y.min(card.bottom));
            }
            let out = area.show_viewport(ui, |ui, vp| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let gap = ui.spacing().item_spacing.y;
                let mut safe = ui.clip_rect();
                if card.jump_shown {
                    safe.max.y -= 32.0;
                }
                let origin = ui.cursor().top();
                // A new width rewraps every turn: measured heights no longer hold.
                let width = ui.available_width();
                if (width - card.heights_width).abs() > 0.5 {
                    card.heights.clear();
                    card.heights_width = width;
                }
                if card.log.turns.is_empty() {
                    ui.add(
                        Label::new(
                            RichText::new(idle_label(lane, card))
                                .size(12.0)
                                .color(c(p, "txt-4")),
                        )
                        .wrap(),
                    );
                }
                let mut toggle = None;
                let mut copy = None;
                for (i, t) in card.log.turns.iter().enumerate() {
                    let top = ui.cursor().top() - origin;
                    if let Some(&h) = card.heights.get(&t.id)
                        && (top + h < vp.top() || top > vp.bottom())
                    {
                        ui.add_space(h + gap);
                        continue;
                    }
                    let h = ui
                        .push_id(&t.id, |ui| {
                            turn(ui, p, card, i, t, safe, &mut toggle, &mut copy);
                        })
                        .response
                        .rect
                        .height();
                    card.heights.insert(t.id.clone(), h);
                }
                if !card.log.turns.is_empty() && super::lane_busy(&lane.status) {
                    // Deliberate: the TS live block streams tokens; a polled card says it is working instead.
                    ui.label(mono("working \u{258d}", 11.0, c(p, "cyan")));
                }
                note_line(ui, p, card, now);
                if let Some(id) = toggle {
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
            });
            if card.note.as_ref().is_some_and(|(_, at)| now - at >= NOTE_S) {
                card.note = None;
            }
            jump_pair(ui, card, &out);
        });
}

/// FLEET-087: a refused action's note, after the transcript and never part of it (`setLaneNote`).
fn note_line(ui: &mut Ui, p: &Palette, card: &Card, now: f64) {
    let Some((text, at)) = card.note.as_ref().filter(|(_, at)| now - at < NOTE_S) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(mono("!", 11.0, c(p, "red")));
        line(ui, RichText::new(text).size(11.5).color(c(p, "red")), text);
    });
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
    let at = r.right_bottom() - vec2(4.0, 2.0);
    let page = page_down_target(m, LINE_H, 80.0).min(bottom);
    let mut pick = None;
    let pad = egui::Rect::from_two_pos(at - vec2(62.0, 26.0), at);
    // A backing so the pair reads over the text it floats on.
    ui.painter()
        .rect_filled(pad.expand(2.0), 6, ui.visuals().extreme_bg_color);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(pad)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 8.0;
    if paint_button(&mut child, Glyph::Down, "Down one page").clicked() {
        pick = Some(page);
    }
    if paint_button(&mut child, Glyph::End, "Jump to the end").clicked() {
        pick = Some(bottom);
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
    p: &Palette,
    card: &Card,
    index: usize,
    turn_row: &TurnRow,
    safe: egui::Rect,
    toggle: &mut Option<String>,
    copy: &mut Option<usize>,
) {
    let t = turn_row;
    let now = ui.input(|x| x.time);
    let w = ui.available_width() - 40.0;
    let col = ui.vertical(|ui| {
        ui.set_width(w);
        // Room for the copy button and the gap to the next turn's.
        ui.set_min_height(24.0);
        match t.role {
            Role::User => {
                let r = Frame::new()
                    .fill(c(p, "bg-1"))
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(RichText::new(&t.text).size(12.0).color(c(p, "txt"))).wrap(),
                        );
                    });
                r.response.on_hover_text(&t.text);
            }
            Role::Assistant => {
                if let Some(th) = &t.thinking {
                    ui.add(
                        Label::new(RichText::new(th).italics().size(11.0).color(c(p, "txt-4")))
                            .wrap(),
                    );
                }
                for tool in &t.tools {
                    chip(ui, p, tool, safe, toggle);
                }
                if !t.text.trim().is_empty() {
                    match card.docs.get(&t.id) {
                        Some(doc) => markdown::show(ui, doc),
                        None => markdown::show(ui, &markdown::parse(&t.text)),
                    }
                }
                if let Some(e) = &t.error {
                    ui.horizontal(|ui| {
                        ui.label(mono("!", 11.0, c(p, "red")));
                        line(ui, RichText::new(e).size(11.5).color(c(p, "red")), e);
                    });
                }
            }
        }
    });
    // The copy button rides a sticky strip: at the top of the turn's visible part (`.fleet-turn-acts`), and only
    // while it fits wholly in view.
    let rect = col.response.rect;
    let y = rect
        .top()
        .max(safe.top() + 2.0)
        .min(rect.bottom() - 24.0)
        .max(rect.top());
    let btn = egui::Rect::from_min_size(egui::pos2(rect.right() + 8.0, y), vec2(24.0, 24.0));
    if !safe.contains_rect(btn) {
        return;
    }
    let lit = card
        .copied
        .as_ref()
        .is_some_and(|(k, at)| k == &t.id && now - at < COPIED_S);
    let tip = if t.role == Role::Assistant {
        "Copy this reply|The reply as the agent wrote it, tables and all"
    } else {
        "Copy this prompt"
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(btn));
    if paint_button(
        &mut child,
        if lit { Glyph::Check } else { Glyph::Copy },
        tip,
    )
    .clicked()
    {
        *copy = Some(index);
    }
}

/// The staged-prompt strip (`paintQueueStrip`): one chip per queued prompt, in run order, ellipsized on one line,
/// with Update, Push now, reorder and remove; right-click opens Copy prompt, Copy and remove and Steer.
fn queue_strip(
    ui: &mut Ui,
    p: &Palette,
    card: &mut Card,
    lane: &Lane,
    actions: &mut Vec<(String, Action)>,
) {
    let shown = card.queued.as_ref().unwrap_or(&lane.card.queued);
    if shown.is_empty() {
        return;
    }
    let running = super::queue::busy(lane) == push::Source::Busy;
    let mut act = None;
    // The engine works by index: after a change, no control until a status asked after it lands, so a
    // second press can never hit the row that moved into the first one's place.
    let held = card.held_at.is_some();
    Frame::new()
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if held {
                ui.disable();
            }
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (i, s) in shown.iter().enumerate() {
                let n = i + 1;
                Frame::new()
                    .fill(c(p, "bg-1"))
                    .stroke(Stroke::new(1.0, c(p, "line")))
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(6, 3))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        // Deliberate: two lines on a 300 px card (the TS chip is one line on a resizable card);
                        // the text still ellipsizes on its own line.
                        let mut text = None;
                        ui.horizontal(|ui| {
                            ui.label(mono(&n.to_string(), 11.0, c(p, "txt")).strong());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    staged_counts(ui, p, s);
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            // Senses clicks even when cut short, so the menu opens on any of it.
                                            text = Some(
                                                ui.add(
                                                    Label::new(
                                                        RichText::new(&s.text)
                                                            .size(11.5)
                                                            .color(c(p, "txt-2")),
                                                    )
                                                    .truncate()
                                                    .sense(Sense::click()),
                                                )
                                                .on_hover_text(&s.text),
                                            );
                                        },
                                    );
                                },
                            );
                        });
                        // `openStagedMenu`: the item menu on right-click of the chip's text.
                        if let Some(r) = text {
                            r.context_menu(|ui| {
                                if ui.button("Copy prompt").clicked() {
                                    act = Some(Action::Copy(i, false));
                                    ui.close();
                                }
                                if ui.button("Copy and remove").clicked() {
                                    act = Some(Action::Copy(i, true));
                                    ui.close();
                                }
                                // `canSteer`: text only, while a turn runs.
                                if running
                                    && s.images + s.files == 0
                                    && ui.button("Steer running turn").clicked()
                                {
                                    act = Some(Action::Steer(i));
                                    ui.close();
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if let Some(a) = staged_controls(ui, card, i, shown.len()) {
                                        act = Some(a);
                                    }
                                },
                            );
                        });
                    });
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

/// A staged chip's image and file counts.
fn staged_counts(ui: &mut Ui, p: &Palette, s: &super::queue::Staged) {
    if s.files > 0 {
        let f = if s.files == 1 { "" } else { "s" };
        ui.label(mono(&format!("{} file{f}", s.files), 10.5, c(p, "txt-3")))
            .on_hover_text(format!("{} file{f} ride with this prompt", s.files));
    }
    if s.images > 0 {
        let im = if s.images == 1 { "" } else { "s" };
        ui.label(mono(&format!("{} img", s.images), 10.5, c(p, "txt-3")))
            .on_hover_text(format!("{} image{im} ride with this prompt", s.images));
    }
}

/// A staged chip's controls, laid out right to left: remove, later, earlier, Push now, Update.
fn staged_controls(ui: &mut Ui, card: &Card, i: usize, len: usize) -> Option<Action> {
    let n = i + 1;
    let mut act = None;
    if named_button(
        ui,
        Glyph::Close,
        &format!("Remove staged prompt {n}"),
        "Remove",
    )
    .clicked()
    {
        act = Some(Action::Remove(i));
    }
    let down = &format!("Move staged prompt {n} down");
    if ui
        .add_enabled_ui(n < len, |ui| {
            named_button(ui, Glyph::Down, down, "Run later")
        })
        .inner
        .clicked()
    {
        act = Some(Action::Move(i, QueueDir::Later));
    }
    let up = &format!("Move staged prompt {n} up");
    if ui
        .add_enabled_ui(i > 0, |ui| named_button(ui, Glyph::Up, up, "Run earlier"))
        .inner
        .clicked()
    {
        act = Some(Action::Move(i, QueueDir::Earlier));
    }
    let (label, name, tip) = if card.pushing {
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
    if ui
        .add_enabled_ui(!card.pushing, |ui| text_button(ui, label, &name, tip))
        .inner
        .clicked()
    {
        act = Some(Action::Push(i));
    }
    if text_button(
        ui,
        "Update",
        &format!("Update staged prompt {n}"),
        "Update|Pull this prompt, its images and its files back into the composer to edit",
    )
    .clicked()
    {
        act = Some(Action::Update(i));
    }
    act
}

/// A text button with its own accessible name and tip; off inside a disabled ui.
fn text_button(ui: &mut Ui, label: &str, name: &str, tip: &str) -> egui::Response {
    let enabled = ui.is_enabled();
    let r = ui.add(egui::Button::new(RichText::new(label).size(11.0)).min_size(vec2(0.0, 22.0)));
    r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, name));
    lucid_ui_kit::widgets::tooltip(r, tip)
}

/// The pasted-image strip and the prompt bar (`paintAttachStrip`, `.fleet-compose`). The field takes a draft (an
/// Update loads one) and grows to [`INPUT_CAP`]; sending it is the composer PR's, so Send shows off.
pub(in super::super) fn composer(ui: &mut Ui, p: &Palette, lanes: &mut Lanes, lane: &Lane) {
    let card = lanes.cards.entry(lane.id.clone()).or_default();
    Frame::new()
        .inner_margin(Margin::symmetric(8, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !card.images.is_empty() {
                let mut drop = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, im) in card.images.iter().enumerate() {
                        let kind = im.mime_type.trim_start_matches("image/");
                        ui.label(mono(
                            &format!("image {} ({kind})", i + 1),
                            10.5,
                            c(p, "txt-2"),
                        ));
                        if named_button(
                            ui,
                            Glyph::Close,
                            &format!("Remove pasted image {}", i + 1),
                            "Remove this image",
                        )
                        .clicked()
                        {
                            drop = Some(i);
                        }
                    }
                });
                if let Some(i) = drop {
                    card.images.remove(i);
                }
            }
            ui.horizontal(|ui| {
                let w = ui.available_width() - 24.0 - 8.0;
                let hint = if super::queue::busy(lane) == push::Source::Busy {
                    "Stage the next prompt\u{2026}"
                } else {
                    "Prompt this agent\u{2026}"
                };
                let field = ScrollArea::vertical()
                    .id_salt(("lane-input", &lane.id))
                    .max_height(INPUT_CAP)
                    .max_width(w)
                    .show(ui, |ui| {
                        ui.add_enabled(
                            lane.status != "stopped",
                            egui::TextEdit::multiline(&mut card.draft)
                                .desired_rows(1)
                                .desired_width(w)
                                .hint_text(RichText::new(hint).color(c(p, "txt-4"))),
                        )
                    })
                    .inner;
                ui.ctx()
                    .accesskit_node_builder(field.id, |n| n.set_label("Prompt this agent"));
                if std::mem::take(&mut card.focus) {
                    field.request_focus();
                }
                ui.add_enabled_ui(false, |ui| {
                    paint_button(ui, Glyph::Send, "Send to this agent")
                        .on_disabled_hover_text("Arrives in the next fleet PR");
                });
            });
        });
}

/// The state mark's tooltip.
fn state_tip(s: ToolStatus, ms: Option<u64>) -> String {
    match (s, ms.map(human_ms)) {
        (ToolStatus::Done, Some(x)) => format!("done in {x}"),
        (ToolStatus::Done, None) => "done".to_owned(),
        (ToolStatus::Failed, Some(x)) => format!("failed after {x}"),
        (ToolStatus::Failed, None) => "failed".to_owned(),
    }
}

fn kind_glyph(k: ChipKind) -> &'static str {
    match k {
        ChipKind::Read => "\u{25cb}",
        ChipKind::Search => "\u{25cc}",
        ChipKind::Edit => "\u{258c}",
        ChipKind::Write => "\u{2295}",
        ChipKind::Run => "\u{203a}",
        ChipKind::Fetch => "\u{2193}",
        ChipKind::Task => "\u{22ef}",
        ChipKind::Other => "\u{25cf}",
    }
}

/// One tool call (`chipRow`): icon, tool word, doing line, file, diffstat, state mark, chevron; then the
/// drilldown when open.
fn chip(ui: &mut Ui, p: &Palette, t: &ToolRow, safe: egui::Rect, toggle: &mut Option<String>) {
    let fresh;
    let (ch, doing) = if let Some((ch, doing)) = &t.glance {
        (ch, doing.as_str())
    } else {
        fresh = (lane_chip(t), lane_tool_doing(t));
        (&fresh.0, fresh.1.as_str())
    };
    let tone = if ch.failed {
        c(p, "amber")
    } else {
        c(p, "accent-2")
    };
    let frame = Frame::new()
        .fill(c(p, "bg-1"))
        .stroke(Stroke::new(
            1.0,
            if ch.failed {
                tone.gamma_multiply(0.6)
            } else {
                c(p, "line")
            },
        ))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(mono(kind_glyph(ch.kind), 11.0, tone));
                ui.label(mono(&ch.k, 11.0, c(p, "txt")).strong());
                // The right-hand marks are laid out first, right to left, so the doing line takes what is left.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ch.has_body {
                        ui.label(mono(
                            if t.open { "\u{25be}" } else { "\u{25b8}" },
                            11.0,
                            c(p, "txt-3"),
                        ));
                    }
                    if let Some(s) = t.status {
                        let text = t.elapsed_ms.map(human_ms).unwrap_or_default();
                        ui.label(mono(&text, 10.5, c(p, "txt-4")))
                            .on_hover_text(state_tip(s, t.elapsed_ms));
                    }
                    if let Some(d) = ch.diffstat {
                        ui.label(mono(&format!("-{}", d.del), 10.5, c(p, "red")));
                        ui.label(mono(&format!("+{}", d.add), 10.5, c(p, "green")));
                    }
                    if let Some(code) = t.code.as_ref().filter(|c| !c.path.is_empty()) {
                        ui.scope(|ui| {
                            ui.set_max_width(80.0);
                            line(
                                ui,
                                mono(base_name(&code.path), 10.5, c(p, "txt-2")),
                                &code.path,
                            );
                        });
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        line(ui, RichText::new(doing).size(11.0).color(c(p, "txt-3")), "");
                    });
                });
            });
        });
    let tip = match &t.code {
        Some(code) if !code.path.is_empty() => format!("{}\n{}", ch.k, code.path),
        _ if !ch.detail.is_empty() => ch.detail.clone(),
        _ => ch.k.clone(),
    };
    // Only a chip wholly in view is a control: one scrolled half out is drawn, not offered.
    let resp = if ch.has_body && safe.contains_rect(frame.response.rect) {
        let r = frame.response.interact(Sense::click());
        let open = t.open;
        let name = format!("{}: {doing}", ch.k);
        r.widget_info(|| {
            let mut i = WidgetInfo::labeled(egui::Role::Button, true, &name);
            i.selected = Some(open);
            i
        });
        if r.clicked() {
            *toggle = Some(t.id.clone());
        }
        r
    } else {
        frame.response
    };
    resp.on_hover_text(tip);
    if t.open
        && let Some(body) = &t.body
    {
        drilldown(ui, p, body);
    }
}

/// The chevron drilldown (`chipBody`): diff rows colored, a command or title verbatim.
fn drilldown(ui: &mut Ui, p: &Palette, body: &ChipBody) {
    Frame::new()
        .fill(c(p, "bg-0"))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            match body {
                ChipBody::Diff(rows) => {
                    for r in rows {
                        let (fg, bg) = match r.kind {
                            DiffKind::Add => (c(p, "green"), c(p, "green").gamma_multiply(0.12)),
                            DiffKind::Del => (c(p, "red"), c(p, "red").gamma_multiply(0.12)),
                            DiffKind::Ctx => (c(p, "txt-3"), Color32::TRANSPARENT),
                        };
                        Frame::new().fill(bg).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(Label::new(mono(&r.text, 10.5, fg)).truncate());
                        });
                    }
                }
                ChipBody::Input(s) | ChipBody::Detail(s) => {
                    ui.add(Label::new(mono(s, 10.5, c(p, "txt-2"))).wrap());
                }
            }
        });
}

/// The progress strip (`paintProgress`), in the quiet default.
fn progress_strip(
    ui: &mut Ui,
    p: &Palette,
    lane: &Lane,
    progress: Option<&super::progress::Progress>,
) {
    let Some(s) = strip(progress, lane.card.waiting.as_ref(), Detail::Quiet) else {
        return;
    };
    Frame::new()
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
            if !s.est.is_empty() {
                line(ui, mono(&s.est, 10.5, c(p, "txt-3")), "");
            }
            if s.pill.is_some() || !s.signal.is_empty() || s.restart || s.stop_call {
                ui.horizontal(|ui| {
                    if let Some((state, text, tip)) = &s.pill {
                        let tone = match state.as_str() {
                            "streaming" | "working" => c(p, "green"),
                            "dead" | "stuck" => c(p, "red"),
                            "flat" => c(p, "amber"),
                            _ => c(p, "txt-3"),
                        };
                        let r = Frame::new()
                            .fill(tone.gamma_multiply(0.14))
                            .stroke(Stroke::new(1.0, tone.gamma_multiply(0.5)))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(6, 1))
                            .show(ui, |ui| {
                                ui.set_max_width(150.0);
                                line(ui, mono(text, 10.5, tone), "");
                            });
                        if !tip.is_empty() {
                            r.response.on_hover_text(tip);
                        }
                    }
                    if !s.signal.is_empty() {
                        line(ui, mono(&s.signal, 10.5, c(p, "txt-4")), "");
                    }
                });
            }
            if s.restart || s.stop_call {
                // Below the pill row so the card keeps its column width (Invariant 11).
                ui.horizontal(|ui| {
                    // Shown as the engine reports them; ending a call or respawning is a card action.
                    if s.stop_call {
                        ui.add_enabled(false, egui::Button::new("Stop command"))
                            .on_disabled_hover_text("Ends only the processes this tool call started. The agent is told why and continues.");
                    }
                    if s.restart {
                        ui.add_enabled(false, egui::Button::new("Restart this agent"));
                    }
                });
            }
            if let Some(w) = &s.wait {
                line(ui, RichText::new(w).size(11.0).color(c(p, "amber")), w);
            }
        });
}
