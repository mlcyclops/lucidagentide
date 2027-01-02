// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The floating dock Session Share and a joined session live in (`share_dock.ts`, `.share-dock`):
//! where it is, what is remembered of it, its frame, and the pill it minimizes to.

use lucid_ui_kit::widgets::keep_clear;
use std::collections::BTreeMap;

use egui::{
    Area as EguiArea, CornerRadius, CursorIcon, Id, LayerId, Order, Pos2, Rect, Response, Role,
    Sense, Shape, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::paint::{BoxShadow, alpha, box_shadows, fill_rect, hairline, mix, paint_icon};
use lucid_ui_kit::type_scale::{BUTTON, NOTE, SMALL};
use lucid_ui_kit::widgets::tooltip;
use serde_json::{Value, json};

use crate::areas::{AreaCtx, UiPrefs};
use crate::shell::places::{DOCK_MIN, clamp_dock, snap_dock};
use crate::shell::{rail, windows};

/// `DOCK_DEF_W`, `DOCK_DEF_H` and `MARGIN`.
const DEFAULT_W: f32 = 372.0;
const DEFAULT_H: f32 = 496.0;
const MARGIN: f32 = 12.0;
/// `.share-dock-head`: 8 px around 26 px buttons, and the line below.
const HEAD_H: f32 = 43.0;
/// `.share-dock-btn`.
const BUTTON_W: f32 = 26.0;

/// What tells the two docks apart.
#[derive(Debug)]
pub(super) struct Spec {
    /// Where its state is kept.
    pub(super) key: &'static str,
    pub(super) layer: &'static str,
    /// Its accessible name.
    pub(super) name: &'static str,
    pub(super) icon: &'static str,
    /// It first opens beside the rail instead of at the right.
    pub(super) left: bool,
    /// Tips (`Title|Description`) of its two buttons.
    pub(super) minimize: &'static str,
    pub(super) close: &'static str,
}

/// What a dock holds.
pub(super) trait Content {
    /// The words in the head.
    fn title(&self) -> String;
    /// More controls in the head, right to left, before the buttons.
    fn head(&mut self, ui: &mut Ui);
    fn body(&mut self, ui: &mut Ui, sections: &mut Sections<'_>, ctx: &AreaCtx<'_>);
    /// What lies over the body, from under the head.
    fn over(&mut self, _ui: &mut Ui, _dock: Rect) {}
}

/// What was pressed in a dock's head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    Minimize,
    Close,
}

/// A dock's place and shape, remembered under [`Spec::key`].
#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "independent flags")]
pub(super) struct Dock {
    spec: &'static Spec,
    shape: Option<Rect>,
    minimized: bool,
    collapsed: BTreeMap<String, bool>,
    loaded: bool,
    open: bool,
    /// Moved or resized since the last save.
    dirty: bool,
    /// Bring it to the front on the next draw.
    raise: bool,
    /// Take the keys on the next draw.
    take_focus: bool,
    /// What had the keys when it opened, to give them back.
    opener: Option<Id>,
}

impl Dock {
    pub(super) fn new(spec: &'static Spec) -> Self {
        Self {
            spec,
            shape: None,
            minimized: false,
            collapsed: BTreeMap::new(),
            loaded: false,
            open: false,
            dirty: false,
            raise: false,
            take_focus: false,
            opener: None,
        }
    }

    /// Open, also as a pill.
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// Drawn as a dock.
    pub(super) fn is_shown(&self) -> bool {
        self.open && !self.minimized
    }

    pub(super) fn is_minimized(&self) -> bool {
        self.open && self.minimized
    }

    /// Shows the dock, in front: a fresh one, or the one behind its pill.
    pub(super) fn open(&mut self, prefs: &dyn UiPrefs) {
        self.load(prefs);
        // The join dock (the left one) puts the keys in its link field itself.
        self.take_focus = !self.spec.left;
        self.open = true;
        self.raise = true;
        // A pill left from the last run must not hide what was just asked for.
        if std::mem::take(&mut self.minimized) {
            self.save(prefs);
        }
    }

    pub(super) fn minimize(&mut self, prefs: &dyn UiPrefs) {
        self.minimized = true;
        self.save(prefs);
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }

    /// Gives the keys back to what had them when it opened; call it every frame. Only once the click that
    /// closed it is over: a second pass of that frame would take them from the button again.
    pub(super) fn give_back(&mut self, ctx: &egui::Context) {
        if self.open || self.opener.is_none() {
            return;
        }
        if ctx.input(|i| i.pointer.any_click() || i.pointer.any_down()) {
            ctx.request_repaint();
            return;
        }
        // Not while the typing already belongs to a field.
        if let Some(id) = self.opener.take()
            && !ctx.text_edit_focused()
        {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    pub(super) fn layer(&self) -> LayerId {
        LayerId::new(Order::Middle, Id::unique(self.spec.layer))
    }

    /// `loadDockState`: anything unreadable leaves the first place.
    fn load(&mut self, prefs: &dyn UiPrefs) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let Some(v) = prefs
            .get(self.spec.key)
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        else {
            return;
        };
        let n = |k: &str| length(&v["shape"][k]);
        if let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("w"), n("h")) {
            self.shape = Some(Rect::from_min_size(pos2(x, y), vec2(w, h)));
        }
        self.minimized = v["minimized"].as_bool() == Some(true);
        self.collapsed = v["collapsed"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_bool()?)))
            .collect();
    }

    /// `saveDockState`. A store that cannot keep it costs only the memory of the shape.
    fn save(&self, prefs: &dyn UiPrefs) {
        let mut v = json!({ "minimized": self.minimized, "collapsed": self.collapsed });
        if let Some(r) = self.shape {
            v["shape"] = json!({ "x": r.left(), "y": r.top(), "w": r.width(), "h": r.height() });
        }
        let _ = prefs.set(self.spec.key, &v.to_string());
    }

    /// `defaultShape`; the join dock opens at the left, so the two never stack.
    fn place(&self, window: Rect) -> Rect {
        let rect = self.shape.unwrap_or_else(|| {
            let w = DEFAULT_W.min(window.width() - 2.0 * MARGIN).max(DOCK_MIN.x);
            let h = DEFAULT_H.min(window.height() - 96.0).max(DOCK_MIN.y);
            let x = if self.spec.left {
                window.left() + rail::WIDTH + MARGIN
            } else {
                window.right() - w - MARGIN
            };
            Rect::from_min_size(pos2(x, window.bottom() - h - 56.0), vec2(w, h))
        });
        clamp_dock(rect, window)
    }

    /// Draws the dock. Returns where it is and what was pressed in its head.
    pub(super) fn show(
        &mut self,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
        window: Rect,
        content: &mut dyn Content,
    ) -> (Rect, Option<Press>) {
        let l = look(ui.ctx());
        let rect = self.place(window);
        let layer = self.layer();
        let mut press = None;
        let mut next = None;
        let mut folded = false;
        if self.take_focus
            && let Some(id) = ui.memory(egui::Memory::focused)
        {
            self.opener = Some(id);
        }
        EguiArea::new(layer.id)
            .order(Order::Middle)
            .role(egui::accesskit::Role::Dialog)
            .accessible_name(self.spec.name)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
                // Before the content, so the controls on it win the press.
                let grip = ui
                    .interact(
                        rect.with_max_y(rect.top() + HEAD_H),
                        layer.id.with("grip"),
                        Sense::drag(),
                    )
                    .on_hover_cursor(CursorIcon::Grab);
                if grip.dragged() {
                    next = Some(clamp_dock(rect.translate(grip.drag_delta()), window));
                } else if grip.drag_stopped() {
                    next = Some(snap_dock(rect, window, rail::WIDTH));
                }
                let face = if grip.dragged() {
                    &l.dock.pressed
                } else {
                    &l.dock.rest
                };
                face.paint(ui.painter(), rect);
                let head = rect.with_max_y(rect.top() + HEAD_H);
                press = self.head(ui, l, head, content);
                let body = Rect::from_min_max(pos2(rect.left(), rect.top() + HEAD_H), rect.max)
                    .shrink2(vec2(1.0, 0.0));
                let body = body.with_max_y(body.bottom() - 1.0);
                let mut sections = Sections {
                    collapsed: &mut self.collapsed,
                    changed: false,
                };
                ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                    ui.set_clip_rect(body.intersect(ui.clip_rect()));
                    content.body(ui, &mut sections, ctx);
                });
                folded = sections.changed;
                corner(ui, l, rect);
                if let Some(r) = windows::resize(ui, layer.id, rect) {
                    next = Some(clamp_dock(r, window));
                }
                if grip.dragged() {
                    snap_edge(ui, l, rect, snap_dock(rect, window, rail::WIDTH));
                }
                content.over(ui, rect);
            });
        if std::mem::take(&mut self.raise) {
            ui.ctx().move_to_top(layer);
        }
        if let Some(r) = next {
            self.shape = Some(r);
            self.dirty = true;
            ui.ctx().request_repaint();
        }
        // Once the pointer let go, not on every step of a drag.
        if folded || (self.dirty && !ui.input(|i| i.pointer.any_down())) {
            self.dirty = false;
            self.save(ctx.prefs());
        }
        (rect, press)
    }

    /// `.share-dock-head`.
    fn head(
        &mut self,
        ui: &mut Ui,
        l: &Look,
        rect: Rect,
        content: &mut dyn Content,
    ) -> Option<Press> {
        keep_clear(ui.ctx(), rect);
        let top = CornerRadius {
            nw: 11,
            ne: 11,
            ..CornerRadius::ZERO
        };
        let inside = rect.shrink2(vec2(1.0, 0.0)).with_min_y(rect.top() + 1.0);
        fill_rect(ui.painter(), inside, top, &l.bg_2.into());
        let line = inside.with_min_y(inside.bottom() - 1.0);
        ui.painter().rect_filled(line, 0.0, l.line_soft);
        let y = rect.top() + 1.0 + 8.0 + BUTTON_W / 2.0;
        let icon = Rect::from_center_size(pos2(rect.left() + 19.0, y), vec2(14.0, 14.0));
        paint_icon(ui.painter(), icon, self.spec.icon, l.accent_2);
        let row = Rect::from_min_max(
            pos2(icon.right() + 8.0, y - BUTTON_W / 2.0),
            pos2(rect.right() - 9.0, y + BUTTON_W / 2.0),
        );
        let mut press = None;
        let row = UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::right_to_left(egui::Align::Center));
        ui.scope_builder(row, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let close = head_button(ui, l, self.spec.close, |p, at, ink| {
                paint_icon(p, at, "close", ink);
            });
            // Left set by the draw that opened it.
            if std::mem::take(&mut self.take_focus) {
                close.request_focus();
            }
            if close.clicked() {
                press = Some(Press::Close);
            }
            if head_button(ui, l, self.spec.minimize, up_arrow).clicked() {
                press = Some(Press::Minimize);
            }
            content.head(ui);
            let title = content.title();
            let style = NOTE.weight(700.0).spacing(0.125);
            let room = ui.available_width();
            let g = style.one_line(ui.ctx(), &title, l.txt, room);
            let (at, r) = ui.allocate_exact_size(vec2(room, g.size().y), Sense::hover());
            r.widget_info(|| WidgetInfo::labeled(Role::Heading, true, &title));
            ui.painter().galley(at.min, g, l.txt);
        });
        press
    }
}

/// A usable length out of JSON.
fn length(v: &Value) -> Option<f32> {
    let n: f32 = serde_json::from_value(v.clone()).ok()?;
    n.is_finite().then_some(n)
}

/// `SHARE_UP_ARROW`: a filled triangle in a 24 unit box.
fn up_arrow(painter: &egui::Painter, at: Rect, ink: egui::Color32) {
    let p = |x: f32, y: f32| at.min + vec2(x, y) * (at.width() / 24.0);
    painter.add(Shape::convex_polygon(
        vec![p(12.0, 8.0), p(18.0, 15.0), p(6.0, 15.0)],
        ink,
        Stroke::NONE,
    ));
}

/// `.share-dock-btn`, named by its tip.
fn head_button(
    ui: &mut Ui,
    l: &Look,
    tip: &str,
    glyph: impl FnOnce(&egui::Painter, Rect, egui::Color32),
) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(BUTTON_W, BUTTON_W), Sense::click());
    let name = tip.split('|').next().unwrap_or(tip);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let mut ink = l.txt_3;
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, 7.0, l.bg_0);
        ink = l.txt;
    }
    if r.has_focus() {
        box_shadows(ui.painter(), rect, 7.0, l.ring.iter());
    }
    let at = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
    glyph(ui.painter(), at, ink);
    tooltip(r.on_hover_cursor(CursorIcon::PointingHand), tip)
}

/// `.share-dock-rz.se::after`.
fn corner(ui: &Ui, l: &Look, rect: Rect) {
    let end = rect.max - vec2(4.0, 4.0);
    let ink = Stroke::new(2.0, l.txt_4);
    ui.painter()
        .line_segment([pos2(end.x, end.y - 6.0), end], ink);
    ui.painter()
        .line_segment([pos2(end.x - 6.0, end.y), end], ink);
}

/// `.snap-left`, `.snap-right`: the edge a dragged dock will snap to.
fn snap_edge(ui: &Ui, l: &Look, rect: Rect, to: Rect) {
    let x = if to.left() > rect.left() + 0.5 || to.right() < rect.right() - 0.5 {
        // It moves away from the window's edge: that edge pulled it.
        if to.left() > rect.left() {
            rect.left() + 1.0
        } else {
            rect.right() - 1.0
        }
    } else if to.right() > rect.right() + 0.5 {
        rect.right() - 1.0
    } else if to.left() < rect.left() - 0.5 {
        rect.left() + 1.0
    } else {
        return;
    };
    ui.painter().vline(
        x,
        rect.top() + 12.0..=rect.bottom() - 12.0,
        Stroke::new(2.0, l.accent),
    );
}

/// The folding sections of a dock (`dockSec`); which are folded is remembered.
#[derive(Debug)]
pub(super) struct Sections<'a> {
    collapsed: &'a mut BTreeMap<String, bool>,
    changed: bool,
}

/// How a section stands before the user touched it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum First {
    Open,
    Folded,
}

impl Sections<'_> {
    /// `.dock-sec`.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        id: &str,
        title: &str,
        first: First,
        body: impl FnOnce(&mut Ui),
    ) {
        let l = look(ui.ctx());
        let open = !self
            .collapsed
            .get(id)
            .copied()
            .unwrap_or(first == First::Folded);
        let slot = ui.painter().add(Shape::Noop);
        let out = egui::Frame::new().inner_margin(1).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let style = SMALL.weight(600.0);
            let size = vec2(ui.available_width(), 18.0 + style.line_px());
            let (rect, r) = ui.allocate_exact_size(size, Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), open, title));
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_expanded(open));
            if r.has_focus() {
                box_shadows(ui.painter(), rect.shrink(2.0), 7.0, l.ring.iter());
            }
            let ink = if r.hovered() { l.txt } else { l.txt_2 };
            let y = rect.center().y;
            let icon = Rect::from_center_size(pos2(rect.left() + 17.0, y), vec2(12.0, 12.0));
            let glyph = if open { "chevronDown" } else { "chevron" };
            paint_icon(ui.painter(), icon, glyph, l.txt_3);
            let left = icon.right() + 7.0;
            let g = style.one_line(ui.ctx(), title, ink, rect.right() - 11.0 - left);
            let at = pos2(left, y - g.size().y / 2.0);
            ui.painter().galley(at, g, ink);
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.collapsed.insert(id.to_owned(), open);
                self.changed = true;
            }
            if open {
                let pad = egui::Margin {
                    left: 11,
                    right: 11,
                    top: 2,
                    bottom: 11,
                };
                egui::Frame::new().inner_margin(pad).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    body(ui);
                });
            }
        });
        let box_ = egui::epaint::RectShape::new(
            out.response.rect,
            9.0,
            l.bg_2,
            Stroke::new(1.0, l.line),
            egui::StrokeKind::Inside,
        );
        ui.painter().set(slot, box_);
        ui.add_space(8.0);
    }
}

/// `.sd-live-dot`: green with a glow while `live`. It does not pulse: a still window costs nothing.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn live_dot(ui: &Ui, center: Pos2, size: f32, live: bool) {
    let l = look(ui.ctx());
    let at = Rect::from_center_size(center, vec2(size, size));
    if live {
        let glow = BoxShadow {
            offset: vec2(0.0, 0.0),
            blur: 7.0,
            spread: 0.0,
            color: l.green,
            inset: false,
        };
        box_shadows(ui.painter(), at, size / 2.0, [glow].iter());
    }
    let ink = if live { l.green } else { l.txt_4 };
    ui.painter().circle_filled(center, size / 2.0, ink);
}

/// What a minimized dock shows in the status bar.
#[derive(Debug)]
pub(super) struct Pill<'a> {
    /// Its accessible name.
    pub(super) name: &'a str,
    pub(super) tip: &'a str,
    /// Before the dot.
    pub(super) icon: Option<&'a str>,
    pub(super) live: bool,
    pub(super) count: Option<usize>,
}

/// `.share-dock-pill`.
pub(super) fn pill(ui: &mut Ui, pill: &Pill<'_>) -> Response {
    let l = look(ui.ctx());
    let count = pill.count.map(|n| {
        let style = BUTTON.weight(700.0);
        style.one_line(ui.ctx(), &n.to_string(), l.txt, 60.0)
    });
    let count_w = count
        .as_ref()
        .map_or(0.0, |galley| galley.size().x.max(12.0) + 6.0);
    let icon_w = pill.icon.map_or(0.0, |_| 18.0);
    let size = vec2(20.0 + icon_w + 8.0 + 6.0 + count_w + 13.0, 22.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, pill.name));
    let (fill, line) = match (r.hovered(), pill.live && pill.count.is_some()) {
        (true, _) => (l.bg_1, l.accent),
        (false, true) => (l.bg_2, mix(l.green, 0.45, l.line)),
        (false, false) => (l.bg_2, l.line),
    };
    let painter = ui.painter();
    if r.has_focus() {
        box_shadows(painter, rect, 11.0, l.ring.iter());
    }
    painter.rect(
        rect,
        11.0,
        fill,
        Stroke::new(1.0, line),
        egui::StrokeKind::Inside,
    );
    let mid = rect.center().y;
    let mut x = rect.left() + 10.0;
    if let Some(icon) = pill.icon {
        let at = Rect::from_center_size(pos2(x + 6.0, mid), vec2(12.0, 12.0));
        paint_icon(painter, at, icon, l.txt);
        x += icon_w;
    }
    live_dot(ui, pos2(x + 4.0, mid), 8.0, pill.live);
    x += 14.0;
    if let Some(digits) = count {
        let at = pos2(
            x + (count_w - 6.0 - digits.size().x) / 2.0,
            mid - digits.size().y / 2.0,
        );
        painter.galley(at, digits, l.txt);
        x += count_w;
    }
    let at = Rect::from_center_size(pos2(x + 6.5, mid), vec2(13.0, 13.0));
    up_arrow(painter, at, l.accent_2);
    tooltip(r.on_hover_cursor(CursorIcon::PointingHand), pill.tip)
}

/// `.share-dock-count`: the live dot and how many guests are here.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "plain on/offs that the caller has as bools"
)]
pub(super) fn count_button(ui: &mut Ui, n: usize, live: bool, open: bool) -> bool {
    let l = look(ui.ctx());
    let style = BUTTON.weight(700.0);
    let g = style.one_line(ui.ctx(), &n.to_string(), l.txt_2, 60.0);
    let size = vec2(20.0 + 8.0 + 6.0 + g.size().x, g.size().y + 6.0);
    let (rect, r) = ui.allocate_exact_size(size.ceil(), Sense::click());
    let name = format!("Connected participants: {n}");
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_expanded(open));
    let hot = r.hovered() || r.has_focus();
    let border = if hot { l.accent } else { l.line };
    ui.painter().rect(
        rect,
        rect.height() / 2.0,
        l.bg_0,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    live_dot(ui, pos2(rect.left() + 14.0, rect.center().y), 8.0, live);
    let at = pos2(rect.left() + 24.0, rect.center().y - g.size().y / 2.0);
    ui.painter()
        .galley_with_override_text_color(at, g, if hot { l.txt } else { l.txt_2 });
    tooltip(
        r.on_hover_cursor(CursorIcon::PointingHand),
        "Connected participants",
    )
    .clicked()
}

/// `.share-peer-tag`: an uppercase tag beside a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tag {
    Plain,
    /// `.lucid`: who runs the hosted relay.
    Accent,
    /// `.edit`: may drive.
    Edit,
}

/// Its width, to leave room for it.
fn tag_galley(ui: &Ui, text: &str, kind: Tag, room: f32) -> std::sync::Arc<egui::Galley> {
    let l = look(ui.ctx());
    let ink = match kind {
        Tag::Plain => l.txt_3,
        Tag::Accent => l.accent_2,
        Tag::Edit => l.green,
    };
    let style = lucid_ui_kit::type_scale::MICRO.spacing(0.42).upper();
    style.one_line(ui.ctx(), text, ink, (room - 14.0).max(0.0))
}

pub(super) fn tag(ui: &mut Ui, text: &str, kind: Tag) -> Response {
    let l = look(ui.ctx());
    let g = tag_galley(ui, text, kind, ui.available_width());
    let (rect, r) = ui.allocate_exact_size(
        vec2(g.size().x + 14.0, g.size().y + 4.0).ceil(),
        Sense::hover(),
    );
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let (fill, line) = match kind {
        Tag::Plain => (l.bg_0, l.line),
        Tag::Accent => (alpha(l.accent, 0.12), alpha(l.accent, 0.4)),
        Tag::Edit => (l.green_dim, alpha(l.green, 0.4)),
    };
    ui.painter().rect(
        rect,
        5.0,
        fill,
        Stroke::new(1.0, line),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, l.txt_3);
    r
}

/// A line over the full width, above a fixed foot.
pub(super) fn foot_line(ui: &Ui, rect: Rect) {
    let l = look(ui.ctx());
    hairline(ui.painter(), rect.with_max_y(rect.top() + 1.0), l.line_soft);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::MemPrefs;

    static RIGHT: Spec = Spec {
        key: "test.dock",
        layer: "test-dock",
        name: "Test",
        icon: "eye",
        left: false,
        minimize: "Minimize",
        close: "Close",
    };
    static LEFT: Spec = Spec {
        left: true,
        ..RIGHT
    };

    fn window(w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(w, h))
    }

    #[test]
    fn the_docks_open_in_opposite_corners_at_the_size_of_the_original() {
        let right = Dock::new(&RIGHT).place(window(1440.0, 900.0));
        assert_eq!(
            (right.min, right.size()),
            (pos2(1056.0, 348.0), vec2(372.0, 496.0))
        );
        let left = Dock::new(&LEFT).place(window(1440.0, 900.0));
        assert_eq!(left.min, pos2(66.0, 348.0));
        assert!(!left.intersects(right));
    }

    #[test]
    fn a_kept_shape_returns_clamped_and_a_bad_one_is_dropped() {
        let prefs = MemPrefs::default();
        let mut d = Dock::new(&RIGHT);
        d.open(&prefs);
        d.shape = Some(Rect::from_min_size(pos2(900.0, 300.0), vec2(400.0, 300.0)));
        d.collapsed.insert("sec-relay".into(), true);
        d.minimize(&prefs);
        let mut again = Dock::new(&RIGHT);
        again.open(&prefs);
        assert!(again.is_shown(), "asked for: shown, not a pill");
        assert_eq!(again.shape, d.shape);
        assert_eq!(again.collapsed.get("sec-relay"), Some(&true));
        // A smaller window: inside it, and back in place in a larger one.
        assert_eq!(again.place(window(940.0, 600.0)).right(), 928.0);
        assert_eq!(again.place(window(1440.0, 900.0)).left(), 900.0);

        for bad in ["nope", r#"{"shape":{"x":"a","y":1,"w":2,"h":3}}"#, "[]"] {
            prefs.set(RIGHT.key, bad).expect("memory store");
            let mut d = Dock::new(&RIGHT);
            d.open(&prefs);
            assert_eq!(d.shape, None, "{bad}");
        }
    }
}
