// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The surfaces an area opens in: the side panel beside the chat, the dock floating over it, the
//! full view, the drawer and the dialog (`docs/parity/visual/places.md`).

use egui::{
    Align, Align2, Area as EguiArea, AreaState, Color32, CursorIcon, FontId, Frame, Id, Key,
    LayerId, Layout, Modal, Modifiers, Order, Panel, Rect, RichText, Sense, Stroke, Ui, UiBuilder,
    UiKind, ViewportCommand, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::keep_clear;
use lucid_ui_kit::widgets::{button, tooltip};

use super::paint::{self, color};
use super::places::{self, Form, form};
use super::titlebar::{self, Look, QUIET, icon_button};
use super::{Shell, rail, signals, slot, statusbar};
use crate::areas::{AreaCtx, AreaId, ShellEvent};
use crate::old_window::{self, Wish};

/// `.set-head`: `padding: 13px 16px` around a 30 px button, and the line below.
const HEAD_H: f32 = 48.0;
/// `.set-close`.
const CLOSE: Look = Look {
    glyph: 16.0,
    radius: 8,
    ..QUIET
};
/// The bar over the old window.
const OLD_BAR_H: f32 = 34.0;
/// The part of a dock that moves it: `.share-dock-head`.
const DOCK_HEAD_H: f32 = 42.0;
/// `.share-dock-rz`.
const EDGE: f32 = 7.0;

/// Where the docks are; the window's bottom right until the user moves them.
#[derive(Debug, Default)]
pub(super) struct Docks {
    fleet: Option<Rect>,
    /// The width the user gave the Preview; `Some(None)` when none is kept.
    #[expect(
        clippy::option_option,
        reason = "not read yet, none kept, or the width"
    )]
    preview: Option<Option<f32>>,
}

/// `.preview-panel .set-head{padding:4px 10px;min-height:38px}`: a row of buttons, not a heading.
const PREVIEW_HEAD_H: f32 = 39.0;

/// `.set-head`: icon, title and the close button. Returns whether it was closed and the room left
/// between the two.
fn head(ui: &mut Ui, p: &Palette, id: AreaId) -> (bool, Rect) {
    let (high, pad, size) = match id {
        AreaId::Preview => (PREVIEW_HEAD_H, 10.0, 13.0),
        _ => (HEAD_H, 16.0, 14.0),
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    keep_clear(ui.ctx(), rect);
    let y = rect.center().y;
    let painter = ui.painter();
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, color(p, "line-soft")),
    );
    let font = FontId::proportional(size);
    let left = pad + 26.0;
    let room = rect.width() - left - pad - 44.0;
    let title = paint::line(ui, id.title(), font, color(p, "txt"), 0.0, room);
    // A narrow Preview needs the whole head for its buttons.
    let bare = id == AreaId::Preview && rect.width() < PREVIEW_TITLE_W;
    let end = if bare {
        rect.left() + pad
    } else {
        rect.left() + left + title.size().x + 9.0
    };
    if !bare {
        paint::icon(
            painter,
            pos2(rect.left() + pad + 8.5, y),
            17.0,
            id.icon(),
            color(p, "accent-2"),
        );
        paint::put(painter, rect.left() + left, y, title);
    }
    let closed = close(ui, p, pos2(rect.right() - pad - 15.0, y), id);
    let free = rect.with_min_x(end).with_max_x(rect.right() - pad - 36.0);
    (closed, free)
}

/// `.set-close` around `center`.
fn close(ui: &Ui, p: &Palette, center: egui::Pos2, id: AreaId) -> bool {
    let at = Rect::from_center_size(center, vec2(30.0, 30.0));
    let name = format!("Close {}", id.title());
    icon_button(ui, p, (at, at), "close", &name, "Close", CLOSE).clicked()
}

/// Where the Preview's width is kept, as in the original.
const PREVIEW_W: &str = "lucid.preview-w";
/// The least and, as a share of the window, the most it can be dragged to.
const PREVIEW_MIN: f32 = 360.0;
/// Under this width the Preview's head has no title.
const PREVIEW_TITLE_W: f32 = 460.0;
/// Beside Ask Lucid at the right the chat keeps this much of the room, down to [`PREVIEW_MIN`].
const CHAT_BESIDE_ASK: f32 = 390.0;

/// The layer of the open side panel. The docks share its order, so it can lie over them and still
/// under every popover and dialog.
pub(super) fn side_layer() -> LayerId {
    LayerId::new(Order::Middle, Id::unique("lucid-side-layer"))
}

/// `.modal-ov`. It also blurs what is under it by 3 px, which egui cannot do.
pub(super) fn modal_scrim(p: &Palette) -> Color32 {
    paint::alpha(p, "scrim-rgb", 0.6)
}

impl Shell {
    /// `data-resize="preview"`: the Preview's width, which its left edge drags. `width` is what it has
    /// until the user moves it.
    fn preview_width(&mut self, ui: &Ui, width: f32, window: f32) -> f32 {
        let kept = *self.docks.preview.get_or_insert_with(|| {
            let kept = self.prefs.get(PREVIEW_W)?.parse::<f32>().ok()?;
            (kept.is_finite() && kept > 0.0).then_some(kept)
        });
        let most = (window * 0.5).round();
        let fit = |w: f32| w.min(most).max(PREVIEW_MIN.min(most));
        let mut width = kept.map_or(width, fit);
        let all = ui.available_rect_before_wrap();
        if self.ask_right {
            width = width.min((all.width() - CHAT_BESIDE_ASK).max(PREVIEW_MIN));
        }
        let edge = Rect::from_x_y_ranges(
            all.right() - width - 3.0..=all.right() - width + 3.0,
            all.y_range(),
        );
        let grip = ui
            .interact(edge, Id::unique("lucid-preview-edge"), Sense::drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        let grip = tooltip(
            grip,
            "Drag to resize|Widen the preview or collapse toward the chat",
        );
        if let Some(to) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            self.docks.preview = Some(Some(fit((all.right() - to.x).round())));
            ui.ctx().request_repaint();
        }
        if grip.drag_stopped()
            && let Some(Some(w)) = self.docks.preview
        {
            // Not kept: the width holds for this run.
            let _ = self.prefs.set(PREVIEW_W, &w.to_string());
        }
        width
    }

    fn draw_area(&mut self, ui: &mut Ui, p: &'static Palette, id: AreaId) {
        let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref())
            .with_time(ui.input(|i| i.time));
        self.areas[slot(id)].ui(ui, &ctx);
    }

    /// `.kg`, `#preview`: a column beside the chat, drawn over the docks (places.md, Stacking).
    /// Returns the rect of the panel and of the area's content in it.
    pub(super) fn side_panel(
        &mut self,
        ui: &mut Ui,
        p: &'static Palette,
        id: AreaId,
    ) -> (Rect, Rect) {
        let window = ui.ctx().content_rect().width();
        let room = ui.available_width();
        let mut width =
            crate::areas::meetings::resize::chosen_width(ui.ctx(), self.prefs.as_ref(), id, room)
                .unwrap_or_else(|| places::side_width(id, window, room));
        if id == AreaId::Preview {
            width = self.preview_width(ui, width, window);
        }
        // The panel takes the room from the chat; its content lies in a layer above the docks.
        Panel::right("lucid-side")
            .frame(Frame::NONE)
            .exact_size(width.round())
            .resizable(false)
            .show(ui, |ui| {
                let all = ui.max_rect();
                let layer = side_layer();
                ui.ctx().memory_mut(|m| {
                    let state = AreaState {
                        pivot_pos: Some(all.min),
                        size: Some(all.size()),
                        ..AreaState::default()
                    };
                    m.areas_mut().set_state(layer, state);
                    // Every frame: a press on a dock raises the dock.
                    m.areas_mut().move_to_top(layer);
                });
                let over = UiBuilder::new().layer_id(layer).max_rect(all);
                let content = ui
                    .scope_builder(over, |ui| self.side_content(ui, p, id))
                    .inner;
                (all, content)
            })
            .inner
    }

    /// The side panel's ground, head and area. Returns the rect of the area.
    fn side_content(&mut self, ui: &mut Ui, p: &'static Palette, id: AreaId) -> Rect {
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0, color(p, "bg-1"));
        ui.painter().vline(
            all.left() + 0.5,
            all.y_range(),
            Stroke::new(1.0, color(p, "line-soft")),
        );
        ui.spacing_mut().item_spacing.y = 0.0;
        // These draw their own header (search, tabs, Close) and their own resize edge.
        let own = id == AreaId::Meetings;
        if !own {
            let (closed, free) = head(ui, p, id);
            if closed {
                self.nav = self.nav.to_chat();
            }
            let tools = UiBuilder::new()
                .max_rect(free)
                .layout(Layout::right_to_left(Align::Center));
            // A child of its own: the head's tools take no room from the body below.
            let mut tools = ui.new_child(tools);
            tools.reset_style();
            let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                .with_prefs(self.prefs.as_ref())
                .with_time(tools.input(|i| i.time));
            self.areas[slot(id)].head_ui(&mut tools, &ctx);
        }
        // The page fills the Preview from edge to edge.
        let mut body = ui.available_rect_before_wrap();
        match id {
            _ if own => {}
            AreaId::Preview => body = body.shrink2(vec2(1.0, 0.0)),
            _ => body = body.shrink2(vec2(14.0, 10.0)),
        }
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.reset_style();
            self.draw_area(ui, p, id);
        });
        body
    }

    /// `.orbit-view`, `.viz-view`: everything under the title bar.
    pub(super) fn full_view(&mut self, ui: &mut Ui, p: &'static Palette) -> Rect {
        let id = self.nav.main();
        ui.spacing_mut().item_spacing.y = 0.0;
        let free = !egui::Popup::is_any_open(ui.ctx()) && self.nav.overlay().is_none();
        let esc = free && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if head(ui, p, id).0 || esc {
            self.nav = self.nav.to_chat();
            ui.ctx().request_repaint();
        }
        let body = ui.available_rect_before_wrap().shrink2(vec2(16.0, 12.0));
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.reset_style();
            self.draw_area(ui, p, id);
        });
        body
    }

    /// The old window under a bar with its title and the way back. Returns the page's rect.
    pub(super) fn old_page(&mut self, ui: &mut Ui, p: &'static Palette) -> Rect {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (bar, body) = old_window::split(ui, OLD_BAR_H);
        let now = ui.input(|i| i.time);
        let Some(old) = &mut self.old else {
            return body;
        };
        let painter = ui.painter();
        painter.hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0, color(p, "line-soft")),
        );
        // A word, no tooltip: whatever is drawn over the page hides it.
        let inner = UiBuilder::new()
            .max_rect(bar.shrink2(vec2(8.0, 3.0)))
            .layout(Layout::left_to_right(Align::Center));
        let back = ui
            .scope_builder(inner, |ui| {
                let back = button(ui, "Back to LUCID").clicked();
                ui.add_space(10.0);
                ui.label(&old.place.title);
                if let Some(text) = old.notice(now) {
                    ui.add_space(10.0);
                    ui.add(egui::Label::new(RichText::new(text).weak()).truncate());
                }
                back
            })
            .inner;
        let on_top =
            self.floating.is_some() || self.prompt.is_some() || self.frame.search.is_open();
        let esc = !on_top && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if back || esc {
            old.leave(now);
        }
        let ctx =
            AreaCtx::new(p, &self.requests, self.engine.as_ref()).with_prefs(self.prefs.as_ref());
        for wish in old.ui(ui, &ctx, body) {
            match wish {
                // Once: the conversation looks at the session again, for what ran in the old window.
                Wish::Closed => {
                    if self.old.take().is_some() {
                        self.requests.raise(ShellEvent::of(old_window::Returned));
                    }
                }
                Wish::Minimize => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                Wish::Maximize => titlebar::toggle_maximized(ui),
            }
        }
        if self.old.is_none() {
            ui.request_repaint();
        }
        body
    }

    /// The dialog (`#settings`, `.modal`) or drawer (`.plg-drawer`) over the window. Esc, its
    /// close button, or a press outside it closes it, unless something is drawn above it.
    /// Returns what it drew and where.
    pub(super) fn overlay_ui(
        &mut self,
        ui: &Ui,
        p: &'static Palette,
        window: Rect,
    ) -> Option<(AreaId, Rect)> {
        let top = self.nav.overlay()?;
        // `#settings[data-layout="panel"]`: `min(560px, 92vw)` at the right, under the title bar.
        let panel = top == AreaId::Settings && signals::settings_panel(ui.ctx());
        let drawer = form(top) == Form::Drawer || panel;
        let rect = if panel {
            let w = (window.width() * 0.92).min(560.0);
            window
                .with_min_y(window.top() + titlebar::HEIGHT)
                .with_min_x((window.right() - w).round())
        } else if drawer {
            let work = Rect::from_min_max(
                window.min + vec2(rail::WIDTH, titlebar::HEIGHT),
                window.max - vec2(0.0, statusbar::HEIGHT),
            );
            // `drawerGeometry`: `max(320, min(1180, 88vw, room))`.
            let w = (window.width() * 0.88).min(1180.0).min(work.width());
            work.with_min_x(work.right() - w.max(320.0))
        } else {
            let size = places::dialog_size(top, window.size());
            // Settings centers under the title bar, the others in the window.
            let center = if top == AreaId::Settings {
                window.center() + vec2(0.0, titlebar::HEIGHT / 2.0)
            } else {
                window.center()
            };
            let at = Rect::from_center_size(center.round(), size.round());
            // The title bar stays in reach above every dialog.
            let under = window.top() + titlebar::HEIGHT;
            at.translate(vec2(0.0, (under - at.top()).max(0.0)))
        };
        let id = Id::unique("lucid-overlay");
        let scrim = match (drawer, top) {
            (true, _) => Color32::TRANSPARENT,
            (false, AreaId::Settings) => paint::alpha(p, "scrim-rgb", 0.55),
            (false, _) => modal_scrim(p),
        };
        let resp = Modal::new(id)
            .area(
                EguiArea::new(id)
                    .kind(UiKind::Modal)
                    .order(Order::Foreground)
                    .fixed_pos(rect.min),
            )
            .backdrop_color(scrim)
            .frame(Frame::NONE)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
                let painter = ui.painter();
                let sh = paint::alpha(p, "sh-rgb", 0.58);
                paint::shadow(painter, rect, 14, (18, 44, 12.0), sh);
                let radius = if drawer { 0 } else { 14 };
                painter.rect_filled(rect, radius, color(p, "bg-1"));
                paint::border(painter, rect, radius, color(p, "line-strong"));
                let inner = UiBuilder::new().max_rect(rect.shrink(1.0));
                ui.scope_builder(inner, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    // Settings draws its own head, with room at the right for the button.
                    let own_head = top == AreaId::Settings;
                    let closed = if own_head {
                        close(ui, p, rect.right_top() + vec2(-32.0, 29.0), top)
                    } else {
                        head(ui, p, top).0
                    };
                    let pad = if own_head {
                        egui::Vec2::ZERO
                    } else {
                        vec2(18.0, 12.0)
                    };
                    let body = ui.available_rect_before_wrap().shrink2(pad);
                    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                        ui.reset_style();
                        self.draw_area(ui, p, top);
                    });
                    closed
                })
                .inner
            });
        // Esc or a press outside belongs to a float or dialog drawn above the overlay. Ask Lucid
        // only takes Esc while he has the keyboard: the dialog can be opened under him.
        let his = self
            .focus_layer
            .is_some_and(|l| l.id == Id::unique("lucid-float"));
        let on_top = self.floating.is_some_and(|f| f != AreaId::AskLucid || his)
            || self.prompt.is_some()
            || self.frame.search.is_open();
        if resp.inner || (!on_top && resp.should_close()) {
            self.nav = self.nav.back();
            ui.ctx().request_repaint();
        }
        Some((top, rect))
    }

    /// The Fleet dock (`.share-dock.fleet-dock`): floats over the chat; its head moves it, its
    /// edges resize it. Returns where it is.
    pub(super) fn dock_ui(&mut self, ui: &Ui, p: &'static Palette, window: Rect) -> Option<Rect> {
        let id = self.nav.dock()?;
        if form(self.nav.main()) == Form::Full {
            return None;
        }
        if signals::is_dock_pill(ui.ctx()) {
            return Some(self.dock_pill_ui(ui, p, window, id));
        }
        let rect = places::clamp_dock(
            self.docks
                .fleet
                .unwrap_or_else(|| places::fleet_dock(window)),
            window,
        );
        let mut next = None;
        let mut closed = false;
        let layer = Id::unique("lucid-dock");
        EguiArea::new(layer)
            .order(Order::Middle)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
                let painter = ui.painter();
                let sh = paint::alpha(p, "sh-rgb", 0.5);
                paint::shadow(painter, rect, 12, (18, 48, 0.0), sh);
                painter.rect_filled(rect, 12, color(p, "bg-1"));
                paint::border(painter, rect, 12, color(p, "line"));
                // Before the content, so its controls win the press.
                let grip = rect.with_max_y(rect.top() + DOCK_HEAD_H);
                keep_clear(ui.ctx(), grip);
                let r = ui
                    .interact(grip, layer.with("grip"), Sense::drag())
                    .on_hover_cursor(CursorIcon::Grab);
                if r.dragged() {
                    next = Some(places::clamp_dock(rect.translate(r.drag_delta()), window));
                } else if r.drag_stopped() {
                    next = Some(places::snap_dock(rect, window, rail::WIDTH));
                }
                // The area draws its own head and padding, up to the border (`.share-dock-head`).
                let inner = UiBuilder::new().max_rect(rect.shrink(1.0));
                ui.scope_builder(inner, |ui| {
                    ui.set_clip_rect(rect.shrink(1.0).intersect(ui.clip_rect()));
                    self.draw_area(ui, p, id);
                });
                if let Some(r) = resize(ui, layer, rect) {
                    next = Some(places::clamp_dock(r, window));
                }
                // The area takes Esc first and minimizes to its pill; this closes a dock whose area
                // left the key alone. The agents keep running.
                closed = ui.rect_contains_pointer(rect)
                    && !egui::Popup::is_any_open(ui.ctx())
                    && self.nav.overlay().is_none()
                    && self.prompt.is_none()
                    && ui.input(|i| i.key_pressed(Key::Escape))
                    && ui.memory(|m| m.focused().is_none());
            });
        if let Some(r) = next {
            self.docks.fleet = Some(r);
            ui.ctx().request_repaint();
        }
        if closed {
            self.nav = self.nav.undock();
        }
        Some(rect)
    }

    /// The minimized Fleet dock (`#fleetDockPill`): the area draws its pill at the right end of the status
    /// bar and covers nothing else. Returns where it is.
    fn dock_pill_ui(&mut self, ui: &Ui, p: &'static Palette, window: Rect, id: AreaId) -> Rect {
        let at = window.right_bottom() - vec2(14.0, statusbar::HEIGHT / 2.0);
        EguiArea::new(Id::unique("lucid-dock-pill"))
            .order(Order::Middle)
            .pivot(Align2::RIGHT_CENTER)
            .fixed_pos(at)
            .show(ui.ctx(), |ui| self.draw_area(ui, p, id))
            .response
            .rect
    }
}

/// `.share-dock-rz`: the eight strips on a dock's edge. Returns the new rect while one is dragged.
pub(crate) fn resize(ui: &Ui, layer: Id, rect: Rect) -> Option<Rect> {
    let mut out = None;
    for (x, y) in [
        (-1, 0),
        (1, 0),
        (0, -1),
        (0, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ] {
        let corner = x != 0 && y != 0;
        let t = if corner { 15.0 } else { EDGE };
        let span = |side: i8, min: f32, max: f32| match side {
            -1 => min..=min + t,
            1 => max - t..=max,
            _ => min + 8.0..=max - 8.0,
        };
        let strip = Rect::from_x_y_ranges(
            span(x, rect.left(), rect.right()),
            span(y, rect.top(), rect.bottom()),
        );
        let cursor = match (x, y) {
            (_, 0) => CursorIcon::ResizeHorizontal,
            (0, _) => CursorIcon::ResizeVertical,
            _ if x == y => CursorIcon::ResizeNwSe,
            _ => CursorIcon::ResizeNeSw,
        };
        let r = ui
            .interact(strip, layer.with(("edge", x, y)), Sense::drag())
            .on_hover_cursor(cursor);
        if r.dragged() {
            let d = r.drag_delta();
            let mut to = rect;
            match x {
                -1 => to.min.x = (to.min.x + d.x).min(to.max.x - places::DOCK_MIN.x),
                1 => to.max.x += d.x,
                _ => {}
            }
            match y {
                -1 => to.min.y = (to.min.y + d.y).min(to.max.y - places::DOCK_MIN.y),
                1 => to.max.y += d.y,
                _ => {}
            }
            out = Some(to);
        }
    }
    out
}
