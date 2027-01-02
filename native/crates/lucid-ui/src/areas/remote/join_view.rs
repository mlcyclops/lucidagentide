// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the join dock draws (`connectHtml`, `liveHtml` in `app.ts`).

use std::fmt::Write as _;

use egui::{
    Align, Color32, CursorIcon, Frame, Key, Layout, Margin, Rect, Role, ScrollArea, Sense, Stroke,
    Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::clip::report_clip;
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{LABEL, MICRO, NOTE, ROW, SMALL};

use super::dock::{self, Content, Sections, Tag, live_dot};
use super::join::{Join, Phase, Tool, Turn};
use super::view::{Part, foot, input, label, text};
use crate::areas::AreaCtx;

/// The join dock.
#[derive(Debug)]
pub(super) struct JoinDock<'a> {
    pub(super) join: &'a mut Join,
    /// Close was pressed under an ended session.
    pub(super) close: bool,
    /// Give the invite field the keyboard.
    pub(super) focus: &'a mut bool,
}

impl Content for JoinDock<'_> {
    fn title(&self) -> String {
        self.join.title()
    }

    fn head(&mut self, ui: &mut Ui) {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
        live_dot(ui, dot.center(), 8.0, self.join.is_linked());
    }

    fn body(&mut self, ui: &mut Ui, _sections: &mut Sections<'_>, ctx: &AreaCtx<'_>) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let inner = ui.max_rect().shrink2(vec2(12.0, 10.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            if self.join.phase == Phase::Asking {
                self.asking(ui, ctx);
            } else {
                self.session(ui, ctx);
            }
        });
    }
}

impl JoinDock<'_> {
    fn asking(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        ui.add_space(2.0);
        let words = "Watch someone's LUCID session live - or drive it with an edit link - while you keep using this one. End-to-end encrypted; the relay only ever sees ciphertext.";
        text(ui, SMALL, l.txt_3, &[Part::Plain(words)]);
        label(ui, "Invite link");
        let hint = "wss://relay\u{2026}/r/room.secret  (or paste the link you were sent)";
        let field = ui.add(input(&mut self.join.link, "Invite link").hint(hint));
        if std::mem::take(self.focus) {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if let Some(error) = self.join.link_error {
            ui.add_space(6.0);
            text(ui, LABEL, l.red, &[Part::Plain(error)]);
        }
        ui.add_space(8.0);
        if !ctx.engine().is_running() {
            let words = "The engine is not running, so nothing can be joined yet.";
            text(ui, LABEL, l.amber, &[Part::Plain(words)]);
        }
        let connect = Button::new("Connect").kind(ButtonKind::Ok).icon("eye");
        let up = ctx.engine().is_running();
        if foot(ui, &[(connect, up)]).is_some() || (enter && up) {
            self.join.connect(ctx);
        }
    }

    fn session(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        self.headline(ui, l);
        ui.add_space(9.0);
        let all = ui.available_rect_before_wrap();
        let foot_top = all.bottom() - 28.0;
        let mut bottom = foot_top - 12.0;
        let compose = self.join.drives().then(|| {
            let row =
                Rect::from_min_max(pos2(all.left(), bottom - 34.0), pos2(all.right(), bottom));
            bottom = row.top() - 11.0;
            row
        });
        // Measured first: the transcript takes what is left.
        if let Some(note) = self.join.said().map(str::to_owned) {
            let height = note_height(ui, &note, all.width());
            let at =
                Rect::from_min_max(pos2(all.left(), bottom - height), pos2(all.right(), bottom));
            ended(ui, l, at, &note);
            bottom = at.top() - 10.0;
        }
        self.transcript(ui, l, ctx, all.with_max_y(bottom));
        if let Some(row) = compose {
            ui.scope_builder(UiBuilder::new().max_rect(row), |ui| self.compose(ui, ctx));
        }
        let row = all.with_min_y(foot_top);
        ui.scope_builder(UiBuilder::new().max_rect(row), |ui| self.foot(ui, l, ctx));
    }

    /// `.join-head`.
    fn headline(&self, ui: &mut Ui, l: &Look) {
        let size = vec2(ui.available_width(), 21.0);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if self.join.drives() {
                dock::tag(ui, "can edit", Tag::Edit);
            } else {
                dock::tag(ui, "read-only", Tag::Plain);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (at, _) = ui.allocate_exact_size(vec2(13.0, 20.0), Sense::hover());
                if self.join.is_linked() {
                    live_dot(ui, at.center(), 9.0, true);
                } else {
                    let at = Rect::from_center_size(at.center(), Vec2::splat(13.0));
                    paint_icon(ui.painter(), at, "info", l.accent_2);
                }
                let verb = if self.join.is_redialing() {
                    "Reconnecting"
                } else if self.join.is_live() {
                    "Watching"
                } else {
                    "Ended"
                };
                let words = match &self.join.header {
                    Some(h) => format!(
                        "{verb} {} \u{b7} {} \u{b7} {}",
                        h.title, h.host_name, h.model
                    ),
                    None => format!("{verb} session"),
                };
                ROW.line_label(ui, &words, l.txt);
            });
        });
    }

    /// `.join-transcript`: follows its end while the user is there.
    fn transcript(&mut self, ui: &mut Ui, l: &'static Look, ctx: &AreaCtx<'_>, rect: Rect) {
        let rect = rect.with_max_y(rect.bottom().max(rect.top() + 40.0));
        ui.painter().rect(
            rect,
            10.0,
            l.bg_0,
            Stroke::new(1.0, l.line),
            egui::StrokeKind::Inside,
        );
        let inner = UiBuilder::new().max_rect(rect.shrink(1.0));
        ui.scope_builder(inner, |ui| {
            ScrollArea::vertical()
                .id_salt("join-transcript")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    report_clip(ui);
                    Frame::new().inner_margin(11).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 11.0;
                        if self.join.turns.is_empty() && !self.join.is_busy() {
                            if self.join.is_live() {
                                let words = self.join.waiting_words(ctx.time());
                                text(ui, NOTE, l.txt_3, &[Part::Plain(words)]);
                            }
                            return;
                        }
                        for (i, t) in self.join.turns.iter_mut().enumerate() {
                            turn(ui, l, i, t, Live::No);
                        }
                        if self.join.is_busy() {
                            let i = self.join.turns.len();
                            turn(ui, l, i, &mut self.join.pending, Live::Yes);
                        }
                    });
                });
        });
    }

    /// `.join-compose`. The draft lives in [`Join`], so a new frame of the session never drops it.
    fn compose(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let row = Layout::right_to_left(Align::Center);
        ui.with_layout(row, |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            let ready = !self.join.is_sending() && !self.join.draft.trim().is_empty();
            let send = Button::new("Send").kind(ButtonKind::Ok).icon("send");
            let mut go = ui.add_enabled(ready, send).clicked();
            if self.join.is_busy() {
                let stop = Button::new("Stop").tip("Stop|Stops the turn on the host");
                if ui.add(stop).clicked() {
                    self.join.stop_turn(ctx);
                }
            }
            let width = ui.available_width();
            let field = TextInput::new(&mut self.join.draft, "Prompt for the host")
                .hint("Drive the session\u{2026} (runs on the host, through their security gate)")
                .width(width);
            let field = ui.add(field);
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
                field.request_focus();
            }
            if go {
                self.join.send(ctx);
            }
        });
    }

    /// `.join-foot`.
    fn foot(&mut self, ui: &mut Ui, l: &Look, ctx: &AreaCtx<'_>) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if self.join.is_live() {
                let leave = Button::new("Leave").kind(ButtonKind::Danger).icon("close");
                if ui.add(leave).clicked() {
                    self.join.leave(ctx);
                }
            } else {
                self.close |= ui.add(Button::new("Close").icon("check")).clicked();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if self.join.header.is_none() {
                    return;
                }
                let mut words = format!("{} watching", self.join.watchers);
                if let Some(pct) = self.join.context_pct.filter(|p| p.is_finite()) {
                    let _ = write!(words, " \u{b7} context {:.0}%", pct.clamp(0.0, 100.0));
                }
                SMALL.line_label(ui, &words, l.txt_3);
            });
        });
    }
}

fn note_height(ui: &Ui, note: &str, width: f32) -> f32 {
    let g = NOTE.wrapped(ui.ctx(), note, Color32::WHITE, width - 42.0);
    g.size().y + 18.0
}

/// `.join-ended`: why it ended, or what happens to the link while it goes on.
fn ended(ui: &mut Ui, l: &Look, rect: Rect, note: &str) {
    ui.painter().rect(
        rect,
        8.0,
        l.bg_2,
        Stroke::new(1.0, l.line),
        egui::StrokeKind::Inside,
    );
    let icon = pos2(rect.left() + 18.0, rect.top() + 9.0 + NOTE.line_px() / 2.0);
    let icon = Rect::from_center_size(icon, Vec2::splat(13.0));
    paint_icon(ui.painter(), icon, "info", l.accent_2);
    let inner = Rect::from_min_max(rect.min + vec2(31.0, 9.0), rect.max - vec2(11.0, 9.0));
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        text(ui, NOTE, l.txt_2, &[Part::Plain(note)]);
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Live {
    Yes,
    No,
}

/// `.join-turn`. A settled turn out of view keeps its place without being laid out.
fn turn(ui: &mut Ui, l: &'static Look, i: usize, t: &mut Turn, live: Live) {
    let width = ui.available_width();
    if live == Live::No
        && let Some(size) = t.size.filter(|s| (s.x - width).abs() < 0.5)
        && !ui.is_rect_visible(Rect::from_min_size(ui.cursor().min, size))
    {
        ui.allocate_space(size);
        return;
    }
    let out = ui.scope(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 3.0;
        let (role, ink) = if t.from_host {
            ("host", l.accent_2)
        } else {
            ("assistant", l.txt_3)
        };
        MICRO.spacing(0.525).upper().line_label(ui, role, ink);
        if !t.thinking.trim().is_empty() {
            thinking(ui, l, i, t, live);
        }
        for tool in &t.tools {
            tool_line(ui, l, tool);
        }
        if !t.text.is_empty() || live == Live::Yes {
            answer(ui, l, &t.text, live);
        }
    });
    t.size = Some(vec2(width, out.response.rect.height()));
}

/// `.join-text`, with `.join-cursor` after a turn that streams. The cursor does not blink.
fn answer(ui: &mut Ui, l: &Look, words: &str, live: Live) {
    if live == Live::No {
        text(ui, ROW, l.txt, &[Part::Plain(words)]);
        return;
    }
    let galley = ROW.wrapped(ui.ctx(), words, l.txt, ui.available_width() - 9.0);
    let size = vec2(ui.available_width(), galley.size().y);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, words));
    let end = galley.pos_from_cursor(galley.end());
    let at = rect.min + vec2(end.left() + 2.0, end.center().y - 7.0);
    let cursor = Rect::from_min_size(at, vec2(6.0, 14.0));
    ui.painter().rect_filled(cursor, 0.0, l.accent_2);
    ui.painter().galley(rect.min, galley, l.txt);
}

/// `.join-think`: open while it streams, folded afterwards.
fn thinking(ui: &mut Ui, l: &Look, i: usize, t: &mut Turn, live: Live) {
    let open = t.open || live == Live::Yes;
    let word = LABEL.one_line(ui.ctx(), "thinking", l.txt_3, 200.0);
    let size = vec2(word.size().x + 16.0, word.size().y);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, open, format!("thinking {}", i + 1)));
    let icon = pos2(rect.left() + 5.5, rect.center().y);
    let icon = Rect::from_center_size(icon, Vec2::splat(11.0));
    paint_icon(ui.painter(), icon, "brain", l.accent_2);
    let ink = if r.hovered() || r.has_focus() {
        l.txt_2
    } else {
        l.txt_3
    };
    ui.painter()
        .galley_with_override_text_color(rect.min + vec2(16.0, 0.0), word, ink);
    if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        t.open = !t.open;
    }
    if open {
        let out = Frame::new()
            .fill(l.bg_1)
            .corner_radius(6)
            .inner_margin(Margin {
                left: 11,
                right: 9,
                top: 7,
                bottom: 7,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let words = t.thinking.trim();
                text(ui, LABEL.line(1.5), l.txt_3, &[Part::Plain(words)]);
            });
        let rect = out.response.rect;
        let bar = rect.with_max_x(rect.left() + 2.0);
        ui.painter().rect_filled(bar, 0.0, l.line_strong);
    }
}

/// `.join-tool`: one line, whatever the call.
fn tool_line(ui: &mut Ui, l: &Look, tool: &Tool) {
    let height = LABEL.line_px() + 8.0;
    let size = vec2(ui.available_width(), height);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    let detail = tool.path.as_deref().unwrap_or(&tool.detail);
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{} {detail}", tool.name)));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        7.0,
        l.bg_1,
        Stroke::new(1.0, l.line_soft),
        egui::StrokeKind::Inside,
    );
    let y = rect.center().y;
    let icon = Rect::from_center_size(pos2(rect.left() + 14.5, y), Vec2::splat(11.0));
    paint_icon(painter, icon, "command", l.accent_2);
    let left = icon.right() + 6.0;
    let room = rect.right() - 9.0 - left;
    let name = LABEL
        .weight(600.0)
        .one_line(ui.ctx(), &tool.name, l.txt, room);
    let after = left + name.size().x + 6.0;
    painter.galley(pos2(left, y - name.size().y / 2.0), name, l.txt);
    let style = if tool.path.is_some() {
        MICRO.mono()
    } else {
        LABEL
    };
    let g = style.one_line(
        ui.ctx(),
        detail,
        l.txt_3,
        (rect.right() - 9.0 - after).max(0.0),
    );
    painter.galley(pos2(after, y - g.size().y / 2.0), g, l.txt_3);
}
