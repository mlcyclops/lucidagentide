// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What floats over the page: the floating panel (`.share-dock`), the drawer (`#settings` docked right), the
//! dialog (`.modal`) and the scrims behind them.
//!
//! CSS blurs the page behind a scrim by 3 to 5px. egui cannot read back what it painted, so a scrim here
//! only dims, with the CSS color: the page behind stays sharp.

use egui::{
    Area, Color32, Context, Frame, Id, Key, Modal, Modifiers, Order, Rect, Role, ScrollArea, Sense,
    Shape, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use super::settle::Settling;
use super::{Button, IconButton, surface};
use crate::look::{Look, Part, look};
use crate::paint::{Fill, fill_rect, paint_icon};
use crate::type_scale::{NOTE, PANEL_TITLE, TITLE};
use crate::widgets::keep_clear;

/// The dimmed layer behind something modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Scrim {
    /// `.modal-ov`.
    Dialog,
    /// `.set-scrim`.
    Panel,
    /// `#scrim`, darker towards the bottom.
    Palette,
}

impl Scrim {
    fn part(self, l: &Look) -> &Part {
        match self {
            Self::Dialog => &l.scrim_dialog,
            Self::Panel => &l.scrim_panel,
            Self::Palette => &l.scrim_palette,
        }
    }

    /// Paints it over `rect`.
    pub fn paint(self, painter: &egui::Painter, rect: Rect) {
        for f in &self.part(look(painter.ctx())).rest.fills {
            fill_rect(painter, rect, 0.0, f);
        }
    }

    /// Its flat color, for a dialog that lays itself out.
    pub fn color(self, l: &Look) -> Color32 {
        match self.part(l).rest.fills.first() {
            Some(Fill::Solid(c)) => *c,
            _ => Color32::TRANSPARENT,
        }
    }
}

const QUESTION: &str = "lucid-dialog-up";

/// Says that a question that must be answered is up: call each frame it is drawn. A [`Dialog`] that
/// [settles](Dialog::settling) or is [over everything](Dialog::over_everything) says it by itself.
pub fn ask_question(ctx: &Context) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(Id::unique(QUESTION), frame));
}

/// Whether such a question was up in this frame or the one before. The window opens no panel over it.
pub fn question_up(ctx: &Context) -> bool {
    let at = ctx.data(|d| d.get_temp::<u64>(Id::unique(QUESTION)));
    at.is_some_and(|at| at + 1 >= ctx.cumulative_frame_nr())
}

/// `.modal`: a dialog in the middle of the window over a [`Scrim::Dialog`]. Escape or a press on the scrim asks
/// it to close.
#[derive(Clone, Copy, Debug)]
#[must_use = "call `show`"]
pub struct Dialog<'a> {
    id: Id,
    name: &'a str,
    width: f32,
    settling: Option<Settling>,
    order: Order,
}

impl<'a> Dialog<'a> {
    /// A 440px dialog. `name` is its accessible name, normally its title.
    pub fn new(id: Id, name: &'a str) -> Self {
        Self {
            id,
            name,
            width: 440.0,
            settling: None,
            order: Order::Foreground,
        }
    }

    /// Its [`Settling`]: while that holds, its content is disabled, only its controls look it, and nothing asks
    /// it to close. After its content moved it takes no press.
    pub fn settling(mut self, rule: Settling) -> Self {
        self.settling = Some(rule);
        self
    }

    /// Draws it above every other layer, tooltips and toasts included: a question the window
    /// cannot go on without.
    pub fn over_everything(mut self) -> Self {
        self.order = Order::Debug;
        self
    }

    /// Its width; it never passes 90% of the window.
    pub fn width(mut self, px: f32) -> Self {
        self.width = px;
        self
    }

    /// Draws it while `*open`, and sets `*open = false` when it is asked to close.
    pub fn show<R>(
        self,
        ctx: &Context,
        open: &mut bool,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        if !*open {
            return None;
        }
        if self.settling.is_some() || self.order == Order::Debug {
            ask_question(ctx);
        }
        let l = look(ctx);
        let part = &l.dialog;
        let held = self.settling.is_some_and(Settling::held);
        let add = |ui: &mut Ui| {
            let out = ui.scope(add);
            if let Some(rule) = self.settling {
                rule.painted(ui, out.response.rect);
            }
            out.inner
        };
        let window = ctx.content_rect();
        let width = self.width.min(window.width() * 0.9);
        let area = Modal::default_area(self.id)
            .order(self.order)
            .role(egui::accesskit::Role::Dialog)
            .accessible_name(self.name);
        let out = Modal::new(self.id)
            .area(area)
            .frame(Frame::NONE)
            .backdrop_color(Scrim::Dialog.color(l))
            .show(ctx, |ui| {
                if held {
                    ui.visuals_mut().disabled_alpha = 1.0;
                    ui.disable();
                }
                surface(ui, part, &part.rest, |ui| {
                    ui.set_width(width - part.margin().sum().x);
                    // A centered area offers only the room below its middle; ask for the full
                    // height, or a tall dialog scrolls its buttons away.
                    let max = (window.height() * 0.86 - part.margin().sum().y).max(0.0);
                    ScrollArea::vertical()
                        .max_height(max)
                        .min_scrolled_height(max)
                        .auto_shrink([false, true])
                        .show(ui, add)
                        .inner
                })
                .inner
            });
        // Asked either way: it also takes the Escape key.
        if out.should_close() && !held {
            *open = false;
        }
        Some(out.inner)
    }
}

/// Scrolls a control that just got the keyboard out from behind the pinned row's `band`. Once per control, so the
/// user's own scrolling is left alone.
fn uncover_focus(ui: &Ui, row: Id, band: egui::Rect) {
    let focused = ui.memory(egui::Memory::focused);
    let seen_id = row.with("uncovered");
    if ui.data(|d| d.get_temp::<Option<Id>>(seen_id)).flatten() == focused {
        return;
    }
    let control = focused.and_then(|id| ui.ctx().read_response(id));
    // A control of this layer that the band covers. The row's own buttons come after the band and are not moved.
    if let Some(control) = control
        && control.layer_id == ui.layer_id()
        && control.sense != Sense::hover()
        && control.rect.intersects(band)
        && control.rect.top() < band.top() + band.height() / 2.0
    {
        ui.scroll_to_rect(control.rect.expand2(vec2(0.0, band.height() + 8.0)), None);
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(seen_id, focused));
}

/// `.modal-icon`, `.modal-title` and `.modal-desc`: the centered top of a dialog.
pub fn dialog_header(ui: &mut Ui, icon: &str, title: &str, desc: &str) {
    let l = look(ui.ctx());
    let mark = &l.dialog_icon;
    let width = ui.available_width();
    let title_g = TITLE.one_line(ui.ctx(), title, l.txt, width);
    let mut job = NOTE.job(ui.ctx(), desc, l.txt_3, width.min(380.0));
    job.halign = egui::Align::Center;
    let desc_g = ui.painter().layout_job(job);
    let desc_h = if desc.is_empty() {
        0.0
    } else {
        desc_g.size().y + 15.0
    };
    let title_y = mark.size.y + 12.0;
    let desc_y = title_y + title_g.size().y + 7.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, desc_y + desc_h), Sense::hover());
    keep_clear(ui.ctx(), rect.intersect(ui.clip_rect()));
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{title}. {desc}")));
    let mid = rect.center().x;
    let at = Rect::from_min_size(pos2(mid - mark.size.x / 2.0, rect.top()), mark.size);
    mark.rest.paint(ui.painter(), at);
    paint_icon(
        ui.painter(),
        super::centered_square(at, 22.0),
        icon,
        mark.rest.text,
    );
    ui.painter().galley(
        pos2(mid - title_g.size().x / 2.0, rect.top() + title_y),
        title_g,
        l.txt,
    );
    ui.painter()
        .galley(pos2(mid, rect.top() + desc_y), desc_g, l.txt_3);
}

/// `.set-head`: a panel's title row with its icon and a close button. Returns whether close was pressed.
pub fn panel_header(ui: &mut Ui, icon: &str, title: &str) -> bool {
    let l = look(ui.ctx());
    let part = &l.panel_head;
    let size = vec2(ui.available_width(), part.outer_height(l.icon_ghost.size.y));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    keep_clear(ui.ctx(), rect.intersect(ui.clip_rect()));
    let inner = rect - part.margin();
    let at = Rect::from_min_size(
        pos2(inner.left(), inner.center().y - 8.0),
        Vec2::splat(16.0),
    );
    paint_icon(ui.painter(), at, icon, l.accent_2);
    let left = at.right() + 9.0;
    let close = Rect::from_center_size(
        pos2(inner.right() - l.icon_ghost.size.x / 2.0, inner.center().y),
        l.icon_ghost.size,
    );
    let title_g =
        PANEL_TITLE.one_line(ui.ctx(), title, l.txt, (close.left() - left - 8.0).max(0.0));
    let at = Rect::from_min_size(
        pos2(left, inner.center().y - title_g.size().y / 2.0),
        title_g.size(),
    );
    ui.interact(at, ui.next_auto_id().with("title"), Sense::hover())
        .widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
    ui.painter().galley(at.min, title_g, l.txt);
    line_under(ui, rect, l.line_soft);
    // A child, not `ui.put`: that would move the cursor back up beside the button.
    super::surface::child(ui, close)
        .add(IconButton::new("close", "Close"))
        .clicked()
}

fn line_under(ui: &Ui, rect: Rect, color: Color32) {
    let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 1.0), rect.max);
    ui.painter().rect_filled(line, 0.0, color);
}

/// `#settings` docked right: a panel the height of the window, over a [`Scrim::Panel`].
#[derive(Clone, Copy, Debug)]
#[must_use = "call `show`"]
pub struct Drawer<'a> {
    id: Id,
    icon: &'a str,
    title: &'a str,
    width: f32,
    top: f32,
}

impl<'a> Drawer<'a> {
    /// A 560px drawer under a 40px title bar.
    pub fn new(id: Id, icon: &'a str, title: &'a str) -> Self {
        Self {
            id,
            icon,
            title,
            width: 560.0,
            top: 40.0,
        }
    }

    /// Its width; it never passes 92% of the window.
    pub fn width(mut self, px: f32) -> Self {
        self.width = px;
        self
    }

    /// Where it starts: the title bar above it stays usable.
    pub fn top(mut self, px: f32) -> Self {
        self.top = px;
        self
    }

    /// Draws it while `*open`. Its close button, Escape and a press on the scrim set `*open = false`.
    pub fn show<R>(
        self,
        ctx: &Context,
        open: &mut bool,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        if !*open {
            return None;
        }
        let mut page = ctx.content_rect();
        page.min.y += self.top;
        let l = look(ctx);
        let scrim = Area::new(self.id.with("scrim"))
            .order(Order::Middle)
            .fixed_pos(page.min)
            .sense(Sense::click())
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(page.size(), Sense::click());
                Scrim::Panel.paint(ui.painter(), rect);
                resp.widget_info(|| {
                    WidgetInfo::labeled(Role::Unknown, true, "Close the panel behind")
                });
                resp
            });
        let width = self.width.min(page.width() * 0.92);
        let rect = Rect::from_min_max(pos2(page.right() - width, page.top()), page.max);
        let mut close = scrim.inner.clicked();
        let out = Area::new(self.id)
            .order(Order::Foreground)
            .role(egui::accesskit::Role::Dialog)
            .accessible_name(self.title)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(ctx.content_rect());
                l.drawer.rest.paint(ui.painter(), rect);
                let edge = Rect::from_min_max(rect.min, pos2(rect.left() + 1.0, rect.bottom()));
                ui.painter().rect_filled(edge, 0.0, l.line_strong);
                let inner = Rect::from_min_max(pos2(edge.right(), rect.top()), rect.max);
                let mut ui = super::surface::child(ui, inner);
                ui.set_clip_rect(inner);
                ui.spacing_mut().item_spacing.y = 0.0;
                close |= panel_header(&mut ui, self.icon, self.title);
                // `.set-body`.
                let pad = crate::look::MarginPx {
                    top: 12.0,
                    right: 14.0,
                    bottom: 20.0,
                    left: 14.0,
                };
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(&mut ui, |ui| {
                        Frame::new()
                            .inner_margin(pad.with_border(0.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                add(ui)
                            })
                            .inner
                    })
                    .inner
            });
        if close || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            *open = false;
        }
        Some(out.inner)
    }
}

/// `.share-dock`: a panel that floats over the page and moves by its header. It is not modal.
#[derive(Clone, Copy, Debug)]
#[must_use = "call `show`"]
pub struct Dock<'a> {
    id: Id,
    icon: &'a str,
    title: &'a str,
    rect: Rect,
}

impl<'a> Dock<'a> {
    /// A panel that first opens at `rect` (at least 296 by 200) and then stays where it was dragged.
    pub fn new(id: Id, icon: &'a str, title: &'a str, rect: Rect) -> Self {
        let rect = Rect::from_min_size(rect.min, rect.size().max(vec2(296.0, 200.0)));
        Self {
            id,
            icon,
            title,
            rect,
        }
    }

    /// Draws it while `*open`; its close button sets `*open = false`.
    pub fn show<R>(
        self,
        ctx: &Context,
        open: &mut bool,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        if !*open {
            return None;
        }
        let l = look(ctx);
        let size = self.rect.size();
        let moved_id = self.id.with("lucid-dock-pos");
        let pos = ctx.data(|d| d.get_temp(moved_id)).unwrap_or(self.rect.min);
        let out = Area::new(self.id)
            .order(Order::Foreground)
            .accessible_name(self.title)
            .current_pos(pos)
            .constrain_to(ctx.content_rect())
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let slot = ui.painter().add(Shape::Noop);
                let border = l.dock.rest.border.width;
                let mut ui = super::surface::child(ui, rect.shrink(border));
                ui.spacing_mut().item_spacing.y = 0.0;
                let drag = dock_header(&mut ui, self.icon, self.title, open);
                if drag.dragged() {
                    ui.data_mut(|d| d.insert_temp(moved_id, rect.min + drag.drag_delta()));
                }
                let face = if drag.dragged() {
                    &l.dock.pressed
                } else {
                    &l.dock.rest
                };
                let shape = face.shape(ui.painter(), rect, 1.0);
                ui.painter()
                    .with_clip_rect(ctx.content_rect())
                    .set(slot, shape);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(&mut ui, |ui| {
                        Frame::new()
                            .inner_margin(12)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                add(ui)
                            })
                            .inner
                    })
                    .inner
            });
        Some(out.inner)
    }
}

fn dock_header(ui: &mut Ui, icon: &str, title: &str, open: &mut bool) -> egui::Response {
    let l = look(ui.ctx());
    let part = &l.dock_head;
    let button = 26.0;
    let size = vec2(ui.available_width(), part.outer_height(button) + 1.0);
    let (rect, drag) = ui.allocate_exact_size(size, Sense::drag());
    keep_clear(ui.ctx(), rect);
    drag.widget_info(|| WidgetInfo::labeled(Role::Unknown, true, format!("Move {title}")));
    let top = egui::CornerRadius {
        nw: 11,
        ne: 11,
        ..egui::CornerRadius::ZERO
    };
    fill_rect(ui.painter(), rect, top, &l.bg_2.into());
    line_under(ui, rect, l.line_soft);
    let inner = rect - part.margin();
    let at = Rect::from_min_size(
        pos2(inner.left(), inner.center().y - 7.5),
        Vec2::splat(15.0),
    );
    paint_icon(ui.painter(), at, icon, l.accent_2);
    let left = at.right() + part.gap;
    let close = Rect::from_center_size(
        pos2(inner.right() - button / 2.0, inner.center().y),
        Vec2::splat(button),
    );
    let style = NOTE.weight(700.0).spacing(0.125);
    let g = style.one_line(
        ui.ctx(),
        title,
        l.txt,
        (close.left() - left - part.gap).max(0.0),
    );
    ui.painter()
        .galley(pos2(left, inner.center().y - g.size().y / 2.0), g, l.txt);
    if ui
        .put(close, IconButton::new("close", "Close").glyph_size(14.0))
        .clicked()
    {
        *open = false;
    }
    drag.on_hover_cursor(egui::CursorIcon::Grab)
}

/// `.modal-actions`: a centered row of dialog buttons. Returns the index of the one pressed. In a body
/// taller than its scroll area the row stays at the bottom edge of the view.
pub fn dialog_actions(
    ui: &mut Ui,
    buttons: impl IntoIterator<Item = Button<'static>>,
) -> Option<usize> {
    let size_id = ui.unique_id().with("lucid-dialog-actions");
    let (used, height): (f32, f32) = ui.data(|d| d.get_temp(size_id)).unwrap_or_default();
    ui.add_space(14.0);
    let natural = ui.cursor().min;
    let floor = ui.clip_rect().bottom();
    let pinned = height > 0.0 && natural.y + height > floor;
    let top = if pinned { floor - height } else { natural.y };
    let rect = egui::Rect::from_min_size(
        pos2(natural.x, top),
        vec2(ui.available_width(), height.max(1.0)),
    );
    if pinned {
        // An opaque band over the text that scrolls under the row, in the color of the dialog's lower edge. It
        // takes the presses beside the buttons, which would else reach what it covers.
        let band = rect.with_min_y(rect.top() - 8.0);
        ui.painter().rect_filled(band, 0.0, look(ui.ctx()).bg_1);
        ui.interact(band, size_id.with("band"), Sense::CLICK);
        uncover_focus(ui, size_id, band);
    }
    // One child in both places, so that a button keeps its id and its focus while the body scrolls.
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(size_id).max_rect(rect));
    let row = child.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        let pad = ((ui.available_width() - used) / 2.0).max(0.0);
        let start = ui.cursor().left() + pad;
        ui.add_space(pad - 9.0);
        let mut pressed = None;
        let mut end = start;
        for (i, b) in buttons.into_iter().enumerate() {
            let r = ui.add(b.in_dialog());
            end = r.rect.right();
            if r.clicked() {
                pressed = Some(i);
            }
        }
        (pressed, end - start)
    });
    let (pressed, now) = row.inner;
    let tall = row.response.rect.height();
    ui.allocate_space(vec2(rect.width(), tall));
    if (now - used).abs() > 0.5 || (tall - height).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(size_id, (now, tall)));
        ui.ctx().request_discard("dialog actions size");
    }
    pressed
}
