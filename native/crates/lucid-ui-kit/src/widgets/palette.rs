// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The command palette (`desktop/renderer/ui.ts` `createPalette`, P-SEARCH.1, `.palette` and
//! `.pal-*` in `styles.css`): a search field over the app's actions ranked by [`rank_palette`];
//! arrows move, Enter opens, Escape or a press off the card closes, Ctrl+K toggles and `/` opens
//! it while no text field has focus. A dialog that owns the keyboard keeps both keys.

use std::collections::HashMap;

use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Margin, Modal,
    Modifiers, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, pos2, vec2,
};

use super::palette_rank::{Rankable, rank_palette};
use crate::paint::{self, Fill, Gradient};
use crate::parts::keyed;
use crate::theme::Palette;

/// `.palette` width: `min(580px, 92vw)`.
const WIDTH: f32 = 580.0;
/// A `.pal-item` row.
const ROW: f32 = 38.0;

/// The command palette state; call [`CommandPalette::show`] every frame.
#[derive(Debug, Default)]
pub struct CommandPalette {
    open: bool,
    query: String,
    sel: usize,
    /// Title and hint of the highlighted row as last drawn: it stays highlighted when the list
    /// changes under it.
    on: Option<(String, String)>,
    focus: bool,
    /// The text field that had the focus when it opened; it gets it back.
    back: Option<Id>,
    /// The focus to give back next frame, once the dialog's layer is gone.
    /// The number is the frames to wait first.
    restore: Option<(Id, u8)>,
}

impl CommandPalette {
    /// Open it with an empty query and the field focused.
    pub fn open(&mut self) {
        *self = Self {
            open: true,
            focus: true,
            ..Self::default()
        };
    }

    /// Close it.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Whether it is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    fn shortcuts(&mut self, ctx: &Context) {
        // A dialog above the palette keeps its keys (`ABOVE_PALETTE`).
        let covered = !self.open && ctx.memory(|m| m.top_modal_layer().is_some());
        if covered {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            if self.open {
                self.dismiss(ctx, 0);
            } else {
                self.open_from(ctx);
            }
        } else if !self.open
            && !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Slash))
        {
            // The key's text event must not land in the field that opens now.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
            });
            self.open_from(ctx);
        }
    }

    fn open_from(&mut self, ctx: &Context) {
        let back = ctx
            .egui_wants_keyboard_input()
            .then(|| ctx.memory(egui::Memory::focused))
            .flatten();
        self.open();
        self.back = back;
    }

    /// Closes; the field it came from gets the focus back.
    fn dismiss(&mut self, ctx: &Context, wait: u8) {
        self.close();
        self.restore = self.back.take().map(|id| (id, wait));
        ctx.request_repaint();
    }

    /// Handle the open shortcuts and, while open, draw it over `items`. Returns the item the user
    /// opened (Enter or a click); the palette closes first, as in the original.
    pub fn show<'a, T: Rankable>(
        &mut self,
        ctx: &Context,
        p: &Palette,
        items: &'a [T],
    ) -> Option<&'a T> {
        if !self.open
            && let Some((id, frames)) = self.restore.take()
        {
            // What a picked row opened keeps the focus it took.
            let taken = |m: &egui::Memory| m.focused().is_some() || m.top_modal_layer().is_some();
            match frames {
                0 => ctx.memory_mut(|m| m.request_focus(id)),
                1 if ctx.memory(taken) => {}
                1 => ctx.memory_mut(|m| m.request_focus(id)),
                _ => {
                    self.restore = Some((id, frames - 1));
                    ctx.request_repaint();
                }
            }
        }
        self.shortcuts(ctx);
        if !self.open {
            return None;
        }
        // Keys first: a single-line TextEdit would take Enter as "done" and drop focus.
        let (down, up, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        let color = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let screen = ctx.content_rect();
        let id = Id::unique("lucid-command-palette");
        let area = Modal::default_area(id).anchor(
            Align2::CENTER_TOP,
            vec2(0.0, (screen.height() * 0.16).round()),
        );
        let card = Frame::new()
            .fill(color("bg-1"))
            .stroke(Stroke::new(1.0, color("line-strong")))
            .corner_radius(16);
        let scrim = paint::alpha(color("scrim-rgb"), 0.6);
        let mut picked = None;
        let modal = Modal::new(id)
            .area(area)
            .frame(card)
            .backdrop_color(scrim)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.set_width(WIDTH.min(screen.width() * 0.92));
                self.input(ui, p);
                line(ui, color("line-soft"));
                let ranked = rank_palette(items, &self.query);
                if let Some((title, hint)) = &self.on
                    && !ranked.get(self.sel).is_some_and(|r| is(*r, title, hint))
                    && let Some(at) = ranked.iter().position(|r| is(*r, title, hint))
                {
                    self.sel = at;
                }
                self.sel = self.sel.min(ranked.len().saturating_sub(1));
                if down {
                    self.sel = (self.sel + 1).min(ranked.len().saturating_sub(1));
                }
                if up {
                    self.sel = self.sel.saturating_sub(1);
                }
                if enter {
                    picked = ranked.get(self.sel).copied();
                }
                Frame::new().inner_margin(8).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if ranked.is_empty() {
                        empty(ui, color("txt-4"), self.query.trim());
                        return;
                    }
                    let high = 380.0_f32.min(screen.height() * 0.56) - 16.0;
                    ScrollArea::vertical().max_height(high).show(ui, |ui| {
                        if let Some(item) = self.rows(ui, p, &ranked, down || up) {
                            picked = Some(item);
                        }
                    });
                });
                let on = ranked.get(self.sel);
                if !on.is_some_and(|r| self.on.as_ref().is_some_and(|(t, h)| is(*r, t, h))) {
                    self.on = on.map(|r| {
                        (
                            r.title().to_owned(),
                            r.hint().unwrap_or_default().to_owned(),
                        )
                    });
                }
                line(ui, color("line-soft"));
                foot(ui, p);
            });
        if picked.is_some() {
            // What the row opens takes the focus first.
            self.dismiss(ctx, 2);
        } else if modal.should_close() {
            self.dismiss(ctx, 0);
        }
        picked
    }

    /// The rows; returns the one clicked. `moved` says an arrow moved the highlight.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "one flag, named where it is passed"
    )]
    fn rows<'a, T: Rankable>(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        ranked: &[&'a T],
        moved: bool,
    ) -> Option<&'a T> {
        let mut picked = None;
        let mut focused = None;
        let mut twins = HashMap::new();
        for (i, item) in ranked.iter().enumerate() {
            // Models and sessions come in while it is open. A press stays with the row it began on.
            let nth = twins.entry((item.title(), item.hint())).or_insert(0_usize);
            *nth += 1;
            let key = ("pal-item", item.title(), item.hint(), *nth);
            let r = keyed(ui, key, |ui| row(ui, p, *item, i == self.sel));
            // Only a moving pointer selects (ui.ts mousemove): a resting one must not override the
            // keyboard.
            if r.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                self.sel = i;
            }
            // Tab moves the highlight, so Enter runs the row with the ring.
            if r.gained_focus() {
                self.sel = i;
                r.scroll_to_me(None);
            }
            if r.has_focus() {
                focused = Some(i);
            }
            if r.clicked() {
                picked = Some(*item);
            }
            if i == self.sel && moved {
                r.scroll_to_me(None);
            }
        }
        // The highlight left the row with the ring (arrows, pointer, a new list): the field takes the
        // focus back.
        if focused.is_some_and(|i| i != self.sel) {
            self.focus = true;
            ui.ctx().request_repaint();
        }
        picked
    }

    /// `.pal-input`: the magnifier and the field.
    fn input(&mut self, ui: &mut Ui, p: &Palette) {
        let color = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        Frame::new()
            .inner_margin(Margin::symmetric(17, 14))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (at, _) = ui.allocate_exact_size(vec2(17.0, 21.0), Sense::hover());
                    ui.add_space(10.0);
                    let mut field = ui.add(
                        TextEdit::singleline(&mut self.query)
                            .id(super::field_id(ui, "Command palette search"))
                            .hint_text(
                                egui::RichText::new(
                                    "Search views, settings, sessions, agents, commands\u{2026}",
                                )
                                .size(15.0),
                            )
                            .font(FontId::proportional(15.0))
                            .frame(Frame::NONE)
                            .desired_width(f32::INFINITY),
                    );
                    super::clipboard_menu(&mut field, &mut self.query);
                    ui.ctx().accesskit_node_builder(field.id, |n| {
                        n.set_label("Search views, settings, sessions, agents and commands");
                    });
                    if std::mem::take(&mut self.focus) {
                        field.request_focus();
                    }
                    if field.changed() {
                        self.sel = 0; // Enter always takes the best match
                        self.on = None;
                    }
                    let ink = if field.has_focus() {
                        color("accent-2")
                    } else {
                        color("txt-3")
                    };
                    let icon = Rect::from_center_size(at.center(), vec2(17.0, 17.0));
                    paint::paint_icon(ui.painter(), icon, "search", ink);
                });
            });
    }
}

fn is<T: Rankable>(row: &T, title: &str, hint: &str) -> bool {
    row.title() == title && row.hint().unwrap_or_default() == hint
}

fn line(ui: &mut Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0, color);
}

/// `.pal-empty`.
fn empty(ui: &mut Ui, ink: Color32, query: &str) {
    let text = format!("Nothing matches \u{201c}{query}\u{201d}");
    ui.vertical_centered(|ui| {
        ui.add_space(10.0);
        ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(ink)).truncate());
        ui.add_space(10.0);
    });
}

/// One `.pal-item`: glyph, title, hint.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
fn row<T: Rankable + ?Sized>(ui: &mut Ui, p: &Palette, item: &T, on: bool) -> egui::Response {
    let color = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    r.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, item.title()));
    let painter = ui.painter();
    let mid = rect.center().y;
    if on {
        let dim = color("accent-dim");
        let fill = Fill::Gradient(Gradient::linear(90.0, dim, paint::alpha(dim, 0.55)));
        paint::fill_rect(painter, rect, 10, &fill);
        let bar = Rect::from_min_size(pos2(rect.left() + 4.0, mid - 9.0), vec2(3.0, 18.0));
        painter.rect_filled(bar, CornerRadius::same(3), color("accent"));
    }
    let glyph = if on { "accent-2" } else { "txt-3" };
    let icon = Rect::from_center_size(pos2(rect.left() + 13.0 + 8.5, mid), vec2(17.0, 17.0));
    paint::paint_icon(painter, icon, item.icon(), color(glyph));
    let hint = item.hint().filter(|h| !h.is_empty()).map(|h| {
        let ink = color(if on { "accent-2" } else { "txt-4" });
        cut(ui, h, FontId::monospace(11.0), ink, rect.width() * 0.4)
    });
    let left = rect.left() + 13.0 + 17.0 + 11.0;
    let mut right = rect.right() - 13.0;
    if let Some(h) = hint {
        right -= h.size().x;
        ui.painter()
            .galley(pos2(right, mid - h.size().y / 2.0), h, Color32::WHITE);
        right -= 11.0;
    }
    let title = cut(
        ui,
        item.title(),
        FontId::proportional(13.5),
        color("txt"),
        right - left,
    );
    let painter = ui.painter();
    painter.galley(
        pos2(left, mid - title.size().y / 2.0),
        title,
        Color32::WHITE,
    );
    if r.has_focus() {
        painter.rect_stroke(
            rect,
            10,
            Stroke::new(1.0, color("accent")),
            StrokeKind::Inside,
        );
    }
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// `text` on one line, ended with an ellipsis at `width` (at a character boundary).
fn cut(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// `.pal-foot`: the keys, on one line.
fn foot(ui: &mut Ui, p: &Palette) {
    let ink = p.color("txt-4").unwrap_or(Color32::GRAY);
    Frame::new()
        .inner_margin(Margin::symmetric(17, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let text = |ui: &mut Ui, t: &str| {
                    ui.label(egui::RichText::new(t).size(11.0).color(ink));
                };
                arrow(ui, p, -1.0);
                arrow(ui, p, 1.0);
                text(ui, "move");
                ui.add_space(10.0);
                kbd(ui, p, "Enter");
                text(ui, "open");
                ui.add_space(10.0);
                kbd(ui, p, "Esc");
                text(ui, "close");
            });
        });
}

/// `.pal-foot kbd`.
fn keycap(ui: &mut Ui, p: &Palette, width: f32) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    let color = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    ui.painter().rect(
        r,
        5,
        color("bg-2"),
        Stroke::new(1.0, color("line")),
        StrokeKind::Inside,
    );
    ui.painter().hline(
        r.x_range().shrink(3.0),
        r.bottom() - 1.0,
        Stroke::new(1.0, color("line-strong")),
    );
    r
}

fn kbd(ui: &mut Ui, p: &Palette, name: &str) {
    let ink = p.color("txt-3").unwrap_or(Color32::GRAY);
    let galley = ui
        .painter()
        .layout_no_wrap(name.to_owned(), FontId::monospace(10.5), ink);
    let r = keycap(ui, p, galley.size().x + 12.0);
    let at = r.center() - galley.size() / 2.0;
    ui.painter().galley(at, galley, ink);
}

/// An arrow key, drawn: the fallback fonts have no arrow glyph.
fn arrow(ui: &mut Ui, p: &Palette, dir: f32) {
    let ink = p.color("txt-3").unwrap_or(Color32::GRAY);
    let c = keycap(ui, p, 18.0).center();
    let stroke = Stroke::new(1.0, ink);
    let tip = c + vec2(0.0, 4.0 * dir);
    let painter = ui.painter();
    painter.line_segment([c - vec2(0.0, 4.0 * dir), tip], stroke);
    painter.line_segment([tip, tip + vec2(-3.0, -3.0 * dir)], stroke);
    painter.line_segment([tip, tip + vec2(3.0, -3.0 * dir)], stroke);
}
