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
use super::super::wire::{Lane, base_name};
use super::progress::{Detail, ring as ring_view, strip};
use super::transcript::{
    ChipBody, ChipKind, ToolRow, ToolStatus, TurnRow, human_ms, lane_chip, lane_tool_doing,
    transcript_copy_text, turn_reply_text,
};
use super::{Card, Lanes, idle_label};

/// The transcript pane's height on a card.
const OUT_H: f32 = 290.0;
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
fn line(ui: &mut Ui, text: RichText, tip: &str) {
    let r = ui.add(Label::new(text).truncate().show_tooltip_when_elided(false));
    if !tip.is_empty() {
        r.on_hover_text(tip);
    }
}

/// A drawn icon (the bundled fonts carry no copy, check or chevron glyphs).
#[derive(Clone, Copy)]
enum Glyph {
    Copy,
    Check,
    Down,
    End,
}

/// An icon-only button drawn with the painter: 24 px, framed on hover, named by its tip's title for
/// screen readers and tests (as the kit's `icon_button`).
fn paint_button(ui: &mut Ui, glyph: Glyph, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let name = tip_name(tip);
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &name));
    let vis = ui.style().interact(&resp);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4, vis.bg_fill);
    }
    let stroke = Stroke::new(1.3, vis.fg_stroke.color);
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
    let progress = aged(ui, lanes, lane);
    let card = lanes.cards.entry(lane.id.clone()).or_default();
    // A reply's links go through `AreaCtx::open_external` (next frame), never egui's own open.
    let before = ui.ctx().output(|o| o.commands.len());
    pane(ui, p, card, lane);
    ui.ctx().output_mut(|o| {
        let mut n = 0;
        o.commands.retain(|c| {
            n += 1;
            match c {
                egui::OutputCommand::OpenUrl(u) if n > before => {
                    lanes.links.push(u.url.clone());
                    false
                }
                _ => true,
            }
        });
    });
    progress_strip(ui, p, lane, progress.as_ref());
}

fn pane(ui: &mut Ui, p: &Palette, card: &mut Card, lane: &Lane) {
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
                area = area.vertical_scroll_offset(y);
            }
            let out = area.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if card.log.turns.is_empty() {
                    ui.add(
                        Label::new(
                            RichText::new(idle_label(lane, card))
                                .size(12.0)
                                .color(c(p, "txt-4")),
                        )
                        .wrap(),
                    );
                    return;
                }
                let mut toggle = None;
                let mut copy = None;
                for (i, t) in card.log.turns.iter().enumerate() {
                    ui.push_id(&t.id, |ui| {
                        turn(ui, p, card, i, t, &mut toggle, &mut copy);
                    });
                }
                if super::lane_busy(&lane.status) {
                    // Deliberate: the TS live block streams tokens; a polled card says it is working instead.
                    ui.label(mono("working \u{258d}", 11.0, c(p, "cyan")));
                }
                if let Some(id) = toggle {
                    card.log.toggle_chip(&id);
                }
                if let Some(i) = copy
                    && let Some(t) = card.log.turns.get(i)
                {
                    let text = turn_reply_text(t);
                    let id = t.id.clone();
                    let now = ui.input(|x| x.time);
                    ui.ctx().copy_text(text);
                    card.copied = Some((id, now));
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(COPIED_S));
                }
            });
            let m = ScrollMetrics::new(
                out.content_size.y,
                out.state.clamped_offset().y,
                out.inner_rect.height(),
            );
            // `paintLaneOutput`: within the lane's 28 px of the end when new content lands, keep following.
            // egui's own stick needs the exact end, so a small scroll would stop it.
            let growth = out.content_size.y - card.content_h;
            card.content_h = out.content_size.y;
            let bottom = (out.content_size.y - out.inner_rect.height()).max(0.0);
            let below = below_fold(m);
            if growth > 0.5 && below > 0.5 && below - growth < LANE_JUMP_SHOW_PX {
                card.jump = Some(bottom);
                ui.ctx().request_repaint();
            }
            // The catch-up pair shows only while scrolled away from the bottom (`syncLaneJump`).
            if card.jump.is_none() && should_show_jump(m, LANE_JUMP_SHOW_PX) {
                let r = out.inner_rect;
                let at = r.right_bottom() - vec2(4.0, 4.0);
                let page = page_down_target(m, LINE_H, 80.0).min(bottom);
                let mut pick = None;
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_two_pos(at - vec2(64.0, 28.0), at)),
                    |ui| {
                        ui.horizontal(|ui| {
                            if paint_button(ui, Glyph::Down, "Down one page").clicked() {
                                pick = Some(page);
                            }
                            if paint_button(ui, Glyph::End, "Jump to the end").clicked() {
                                pick = Some(bottom);
                            }
                        });
                    },
                );
                if pick.is_some() {
                    card.jump = pick;
                    ui.ctx().request_repaint();
                }
            }
        });
}

fn turn(
    ui: &mut Ui,
    p: &Palette,
    card: &Card,
    index: usize,
    t: &TurnRow,
    toggle: &mut Option<String>,
    copy: &mut Option<usize>,
) {
    let now = ui.input(|x| x.time);
    ui.horizontal_top(|ui| {
        let w = ui.available_width() - 40.0;
        ui.vertical(|ui| {
            ui.set_width(w);
            match t.role {
                Role::User => {
                    let r = Frame::new()
                        .fill(c(p, "bg-1"))
                        .corner_radius(6)
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.add(
                                Label::new(RichText::new(&t.text).size(12.0).color(c(p, "txt")))
                                    .wrap(),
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
                        chip(ui, p, tool, toggle);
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
        let reply = t.role == Role::Assistant;
        let lit = card
            .copied
            .as_ref()
            .is_some_and(|(k, at)| k == &t.id && now - at < COPIED_S);
        let tip = if reply {
            "Copy this reply|The reply as the agent wrote it, tables and all"
        } else {
            "Copy this prompt"
        };
        if paint_button(ui, if lit { Glyph::Check } else { Glyph::Copy }, tip).clicked() {
            *copy = Some(index);
        }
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
fn chip(ui: &mut Ui, p: &Palette, t: &ToolRow, toggle: &mut Option<String>) {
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
    let resp = if ch.has_body {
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
