// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The title bar (`.titlebar`, app.ts `buildShell`): the LUCID mark, the model chip, the areas'
//! chips, search, zoom, the bell, Ask Lucid and the window buttons. The window has no frame of
//! its own (`frame: false`, desktop/main.ts:722), so the bar moves and maximizes it.

use egui::{
    Align, Area as EguiArea, Color32, CursorIcon, FontId, Id, Key, Layout, Order, PointerButton,
    Rect, Response, Role, Sense, Ui, UiBuilder, ViewportCommand, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::paint::paint_svg;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::icons::PI_MARK;
use lucid_ui_kit::widgets::tooltip;

use super::Shell;
use super::frame::ZOOM_STEP;
use super::paint::{self, color};
use crate::areas::ModeMark;
use crate::areas::providers::ShowModels;
use crate::areas::providers::full_auto::{MAY_BE_ON_TIP, ON_TIP, UNREAD_TIP};
use crate::areas::{AreaCtx, AreaId, LoginDot, ShellEvent};

/// `.titlebar` height.
pub(super) const HEIGHT: f32 = 40.0;
/// Its padding: `0 10px 0 14px`, and the gap between its parts.
const PAD: (f32, f32) = (14.0, 10.0);
const GAP: f32 = 12.0;
/// Height of a chip: 12 px text, `padding: 4px 10px`, the border.
const CHIP_H: f32 = 24.0;
/// The search field: `min(340px, 50%)` of the free room by 28; an icon under 200 px of room, gone
/// under 40.
const SEARCH: (f32, f32) = (340.0, 28.0);
const SEARCH_ICON_ROOM: f32 = 40.0;
/// `.win-ctrls button`, and the dead strip before Close.
const WIN_BUTTON: (f32, f32) = (30.0, 26.0);
const CLOSE_GAP: f32 = 12.0;
const ASK_LUCID: &str = "Ask Lucid";

/// What an icon button looks like.
#[derive(Debug, Clone, Copy)]
pub(super) struct Look {
    /// Side of the glyph.
    pub(super) glyph: f32,
    pub(super) radius: u8,
    /// Tokens: ink at rest and hovered, and the grounds.
    pub(super) ink: (&'static str, &'static str),
    pub(super) fill: (Option<&'static str>, &'static str),
}

/// `.win-ctrls button`, `.zoom-btn`: nothing at rest, a ground on hover.
pub(super) const QUIET: Look = Look {
    glyph: 15.0,
    radius: 6,
    ink: ("txt-3", "txt"),
    fill: (None, "bg-3"),
};

/// An icon button painted in `rect`. It takes presses in `hit`, which may be smaller so that two
/// buttons that sit close cannot be mistaken for each other. `name` is what screen readers say.
pub(super) fn icon_button(
    ui: &Ui,
    p: &Palette,
    (rect, hit): (Rect, Rect),
    icon: &str,
    name: &str,
    tip: &str,
    look: Look,
) -> Response {
    let r = ui.interact(hit, ui.scope_id().with(name), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let hot = r.hovered() || r.is_pointer_button_down_on();
    let painter = ui.painter();
    if let Some(token) = if hot { Some(look.fill.1) } else { look.fill.0 } {
        painter.rect_filled(rect, look.radius, color(p, token));
    }
    let ink = color(p, if hot { look.ink.1 } else { look.ink.0 });
    paint::icon(painter, rect.center(), look.glyph, icon, ink);
    if r.has_focus() {
        paint::focus_ring(painter, p, rect, look.radius);
    }
    tooltip(r.on_hover_cursor(CursorIcon::PointingHand), tip)
}

/// The bar's ground: three gradient stops, the hairline above and the border below.
fn ground(ui: &Ui, p: &Palette, bar: Rect) {
    let painter = ui.painter();
    let middle = bar.top() + bar.height() * 0.52;
    let (top, bottom) = bar.split_top_bottom_at_y(middle);
    let [a, b, c] = ["tb-1", "tb-2", "tb-3"].map(|t| color(p, t));
    paint::gradient(painter, top, 0.0, a, b);
    paint::gradient(painter, bottom, 0.0, b, c);
    paint::hairline(painter, bar, 0.18, paint::alpha(p, "tint-rgb", 0.06));
    painter.hline(
        bar.x_range(),
        bar.bottom() - 0.5,
        egui::Stroke::new(1.0, color(p, "line-soft")),
    );
}

/// `-webkit-app-region: drag`: the bar moves the window, a double press maximizes it. Under every
/// control, which is drawn later and so wins the press.
fn drag(ui: &Ui, bar: Rect) {
    let r = ui.interact(
        bar,
        Id::unique("lucid-window-drag"),
        // Not `click_and_drag()`: that also takes the focus, and there is nothing here to press.
        Sense::CLICK | Sense::DRAG,
    );
    if r.double_clicked() {
        toggle_maximized(ui);
    } else if r.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

pub(super) fn toggle_maximized(ui: &Ui) {
    let on = ui.input(|i| i.viewport().maximized).unwrap_or(false);
    ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!on));
}

/// Where Minimize, Maximize and Close stand, from the right edge `right` leftwards.
fn button_rects(bar: Rect, right: f32) -> [Rect; 3] {
    let (w, h) = WIN_BUTTON;
    let at = |right: f32| Rect::from_center_size(pos2(right - w / 2.0, bar.center().y), vec2(w, h));
    let close = at(right);
    let max = at(close.left() - 2.0 - CLOSE_GAP);
    [at(max.left() - 2.0), max, close]
}

/// While a dialog's scrim covers the bar, the bar still moves the window, and the window buttons under it
/// still take a press: the window has no other frame. Nothing here takes the focus from the dialog.
pub(super) fn window_grip(ui: &Ui, bar: Rect) {
    let layer = Id::unique("lucid-window-grip");
    let area = egui::Area::new(layer)
        .order(egui::Order::Foreground)
        .fixed_pos(bar.min)
        .show(ui.ctx(), |ui| {
            ui.set_min_size(bar.size());
            let sense = Sense::CLICK | Sense::DRAG;
            let r = ui.interact(bar, layer.with("bar"), sense);
            if r.double_clicked() {
                toggle_maximized(ui);
            } else if r.drag_started_by(PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            let rects = button_rects(bar, bar.right() - PAD.1);
            for (n, rect) in rects.into_iter().enumerate() {
                let r = ui
                    .interact(rect, layer.with(n), Sense::CLICK)
                    .on_hover_cursor(CursorIcon::PointingHand);
                if !r.clicked() {
                    continue;
                }
                match n {
                    0 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => toggle_maximized(ui),
                    _ => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
                }
            }
        });
    ui.ctx().move_to_top(area.response.layer_id);
}

/// The window buttons, from the right edge `right` leftwards. Returns their left edge.
fn window_buttons(ui: &Ui, p: &Palette, bar: Rect, right: f32) -> f32 {
    let [min, max, close] = button_rects(bar, right);
    // The two sit 2 px apart; each takes presses only in its middle.
    let hit = |r: Rect| r.shrink2(vec2(2.0, 0.0));
    if icon_button(
        ui,
        p,
        (min, hit(min)),
        "minus",
        "Minimize window",
        "Minimize",
        QUIET,
    )
    .clicked()
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
    let small = Look {
        glyph: 13.0,
        ..QUIET
    };
    let full = ui.input(|i| i.viewport().maximized).unwrap_or(false);
    let tip = if full { "Restore" } else { "Maximize" };
    if icon_button(
        ui,
        p,
        (max, hit(max)),
        "square",
        "Maximize window",
        tip,
        small,
    )
    .clicked()
    {
        toggle_maximized(ui);
    }
    let danger = Look {
        glyph: 14.0,
        ink: ("txt-3", "on-fill"),
        fill: (None, "red"),
        ..QUIET
    };
    if icon_button(
        ui,
        p,
        (close, close),
        "close",
        "Close window",
        "Close",
        danger,
    )
    .clicked()
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }
    min.left()
}

/// `.brand`: the wordmark and the pi. Returns its response.
fn brand(ui: &mut Ui, p: &Palette, sense: Sense) -> Response {
    let accent = color(p, "accent");
    let style = TypeStyle::new(14.0).weight(800.0).spacing(2.5);
    let word = style.one_line(ui.ctx(), "LUCID", accent, f32::INFINITY);
    let size = vec2(word.size().x + 8.0 + 16.0, CHIP_H);
    let (rect, r) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    // `lucidGlow` at rest: `text-shadow: 0 0 10px`, which egui cannot blur; a soft light behind.
    let glow = Rect::from_center_size(
        pos2(rect.left() + word.size().x / 2.0, rect.center().y),
        vec2(word.size().x, 4.0),
    );
    paint::shadow(painter, glow, 2, (0, 18, 0.0), accent.gamma_multiply(0.14));
    paint::put(painter, rect.left(), rect.center().y, word);
    let pi = pos2(rect.right() - 8.0, rect.center().y);
    let pi = Rect::from_center_size(pi, vec2(16.0, 16.0));
    paint_svg(painter, pi, PI_MARK, color(p, "cyan"));
    if r.has_focus() {
        paint::focus_ring(painter, p, rect.expand(2.0), 4);
    }
    r
}

/// A chip of the bar: an optional dot or glyph, one line of text, an optional chevron.
struct Chip<'a> {
    name: &'a str,
    text: &'a str,
    icon: Option<&'a str>,
    /// Token of a status dot before the text.
    dot: Option<&'a str>,
    /// A short word in full auto's amber, ahead of the text.
    word: Option<&'a str>,
    chevron: bool,
    max_w: f32,
}

fn chip(ui: &mut Ui, p: &Palette, chip: &Chip<'_>, tip: &str) -> Response {
    let icon_w = match chip.icon {
        Some(_) if chip.text.is_empty() => 14.0,
        Some(_) => 19.0,
        None => 0.0,
    };
    let word = chip.word.map(|w| {
        let ink = color(p, "amber-txt");
        paint::line(ui, w, FontId::proportional(11.0), ink, 0.0, chip.max_w)
    });
    let word_w = word.as_ref().map_or(0.0, |w| w.size().x + 7.0);
    let lead = icon_w + word_w + if chip.dot.is_some() { 13.0 } else { 0.0 };
    let tail = if chip.chevron { 20.0 } else { 0.0 };
    let text = paint::line(
        ui,
        chip.text,
        FontId::proportional(12.0),
        Color32::PLACEHOLDER,
        0.0,
        chip.max_w - 22.0 - lead - tail,
    );
    let size = vec2(text.size().x + 22.0 + lead + tail, CHIP_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, chip.name));
    let hot = resp.hovered();
    let painter = ui.painter();
    paint::pill(painter, p, rect, hot);
    let ink = color(p, if hot { "txt" } else { "txt-2" });
    let (mut x, y) = (rect.left() + 11.0, rect.center().y);
    if let Some(token) = chip.dot {
        let at = pos2(x + 3.0, y);
        painter.circle_filled(at, 5.0, color(p, token).gamma_multiply(0.16));
        painter.circle_filled(at, 3.0, color(p, token));
        x += 13.0;
    }
    if let Some(icon) = chip.icon {
        // The note is only ever full auto's, in its amber.
        let tint = if icon == "info" {
            color(p, "amber-txt")
        } else if hot {
            color(p, "accent-2")
        } else {
            ink.gamma_multiply(0.85)
        };
        paint::icon(painter, pos2(x + 7.0, y), 14.0, icon, tint);
        x += 19.0;
    }
    if let Some(word) = word {
        painter.galley(pos2(x, y - word.size().y / 2.0), word, ink);
        x += word_w;
    }
    painter.galley(pos2(x, y - text.size().y / 2.0), text, ink);
    if chip.chevron {
        paint::icon(painter, pos2(rect.right() - 17.5, y), 13.0, "chevron", ink);
    }
    if resp.has_focus() {
        paint::focus_ring(painter, p, rect, 14);
    }
    tooltip(resp.on_hover_cursor(CursorIcon::PointingHand), tip)
}

/// The bar of a window that shows no shell yet (the splash, a failed start): the mark and the
/// window buttons, so the frameless window can still be moved and closed.
pub(super) fn bare_titlebar(ui: &mut Ui, theme_id: &str) {
    let p = theme::palette(theme_id).unwrap_or_else(theme::lucid_dark);
    egui::Panel::top("lucid-bare-titlebar")
        .frame(egui::Frame::NONE)
        .exact_size(HEIGHT)
        .resizable(false)
        .show(ui, |ui| {
            let bar = ui.max_rect();
            ground(ui, p, bar);
            drag(ui, bar);
            window_buttons(ui, p, bar, bar.right() - PAD.1);
            let left = UiBuilder::new()
                .max_rect(bar.with_min_x(bar.left() + PAD.0))
                .layout(Layout::left_to_right(Align::Center));
            ui.scope_builder(left, |ui| brand(ui, p, Sense::hover()));
        });
}

impl Shell {
    pub(super) fn titlebar(&mut self, ui: &mut Ui, p: &'static Palette) {
        let bar = ui.max_rect();
        ground(ui, p, bar);
        drag(ui, bar);
        let right = bar.right() - PAD.1;
        let row = |from: f32, to: f32| {
            UiBuilder::new()
                .max_rect(Rect::from_x_y_ranges(from..=to.max(from), bar.y_range()))
                .layout(Layout::left_to_right(Align::Center))
        };
        let used = ui
            .scope_builder(row(bar.left() + PAD.0, right), |ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                self.left_group(ui, p, bar.width());
                ui.min_rect().right()
            })
            .inner;
        // The right group's width is last frame's: it is drawn last, so that Tab walks the bar
        // from left to right. Without room for all of it, Ask Lucid gives up his words.
        let font = FontId::proportional(12.0);
        let words = paint::line(
            ui,
            ASK_LUCID,
            font,
            Color32::PLACEHOLDER,
            0.0,
            f32::INFINITY,
        );
        let words = words.size().x + 5.0;
        let short = used + GAP + self.bar_end_w > right;
        let end = right - self.bar_end_w + if short { words } else { 0.0 };
        // The areas' chips take what is left, and leave the bar when that is too little.
        // The chips leave the search its icon in a folded (narrow or zoomed) window.
        let kept = if self.frame.folded() {
            GAP + SEARCH_ICON_ROOM
        } else {
            0.0
        };
        let used = ui
            .scope_builder(row(used + GAP, end - GAP - kept), |ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                    .with_prefs(self.prefs.as_ref());
                for a in &mut self.areas {
                    a.titlebar_chip_ui(ui, &ctx);
                }
                // Nothing drawn leaves the row's left edge.
                if ui.min_rect().width() > 0.0 {
                    ui.min_rect().right()
                } else {
                    used
                }
            })
            .inner;
        self.search_field(ui, p, bar, (used + GAP, end - GAP));
        let drawn = ui
            .scope_builder(row(end, right), |ui| self.right_group(ui, p, bar, short))
            .inner;
        let w = drawn + if short { words } else { 0.0 };
        if (w - self.bar_end_w).abs() > 0.5 {
            self.bar_end_w = w;
            ui.ctx().request_repaint();
        }
    }

    fn left_group(&mut self, ui: &mut Ui, p: &'static Palette, bar_w: f32) {
        let r = brand(ui, p, Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "LUCID"));
        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.toggle_sidebar();
        }
        let (id, name) = self.frame.model();
        // P-AUTO.FULL2: full auto shows on the badge that opens its switch.
        let mark = self
            .areas
            .iter()
            .map(|a| a.mode_mark())
            .find(|m| *m != ModeMark::Off)
            .unwrap_or_default();
        // A word, not a bolt: the bolt is the Fleet's.
        let word = (mark == ModeMark::Full).then_some("AUTO");
        let (said, tip, icon) = match mark {
            ModeMark::Full => (". Full auto is on", Some(ON_TIP), None),
            ModeMark::UnreadWasFull => (
                ". Full auto may be on: the mode could not be read",
                Some(MAY_BE_ON_TIP),
                Some("info"),
            ),
            ModeMark::Unread => (
                ". The mode could not be read",
                Some(UNREAD_TIP),
                Some("info"),
            ),
            _ => ("", None, None),
        };
        let lost = self.requests.login_dot() == LoginDot::Lost;
        // A lost sign-in is said beside the mode: the dot alone is only a colour.
        let (login_said, login_tip) = if lost {
            (
                ". A sign-in is needed",
                " A saved sign-in ended: log in again.",
            )
        } else {
            ("", "")
        };
        let label = format!("Model: {name}{said}{login_said}");
        let mut tip = tip.map_or_else(
            || format!("Model \u{b7} mode \u{b7} thinking|{id}. Click to choose"),
            str::to_owned,
        );
        tip.push_str(login_tip);
        let model = chip(
            ui,
            p,
            &Chip {
                name: &label,
                text: name,
                icon,
                word,
                dot: Some(if lost {
                    "amber"
                } else if self.engine.is_running() {
                    "green"
                } else {
                    "txt-4"
                }),
                chevron: true,
                max_w: bar_w * 0.24,
            },
            &tip,
        );
        self.model_chip = Some(model.rect);
        self.requests.set_model_chip(model.rect, model.id);
        if model.clicked() {
            self.open_area(ui.ctx(), AreaId::Providers);
            AreaCtx::new(p, &self.requests, self.engine.as_ref()).raise(ShellEvent::of(ShowModels));
        }
    }

    /// `.tb-search`, centered in the room between the two groups.
    fn search_field(&mut self, ui: &Ui, p: &Palette, bar: Rect, (from, to): (f32, f32)) {
        let room = to - from;
        if room < SEARCH.1 {
            return;
        }
        let small = room <= 200.0;
        let w = if small {
            SEARCH.1
        } else {
            (room * 0.5).min(SEARCH.0)
        };
        let rect = Rect::from_center_size(
            pos2(f32::midpoint(from, to), bar.center().y),
            vec2(w, SEARCH.1),
        );
        let r = ui.interact(rect, Id::unique("lucid-search-field"), Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Search LUCID"));
        let hot = r.hovered();
        let painter = ui.painter();
        if hot {
            let halo = paint::alpha(p, "accent-rgb", 0.08);
            painter.rect_filled(rect.expand(3.0), 17, halo);
        }
        paint::gradient(painter, rect, 14.0, color(p, "bg-1"), color(p, "bg-2"));
        paint::border(
            painter,
            rect,
            14,
            color(p, if hot { "line-strong" } else { "line" }),
        );
        let ink = color(p, if hot { "txt-3" } else { "txt-4" });
        let glyph = if hot { color(p, "accent-2") } else { ink };
        let y = rect.center().y;
        if small {
            paint::icon(painter, rect.center(), 14.0, "search", glyph);
        } else {
            paint::icon(painter, pos2(rect.left() + 19.0, y), 14.0, "search", glyph);
            let key = Rect::from_center_size(pos2(rect.right() - 16.0, y), vec2(20.0, 19.0));
            let font = FontId::proportional(12.5);
            let text = paint::line(
                ui,
                "Search LUCID",
                font,
                ink,
                0.0,
                key.left() - rect.left() - 42.0,
            );
            paint::put(painter, rect.left() + 34.0, y, text);
            paint::gradient(painter, key, 5.0, color(p, "bg-3"), color(p, "bg-2"));
            paint::border(painter, key, 5, color(p, "line"));
            let slash = paint::line(
                ui,
                "/",
                FontId::monospace(10.5),
                color(p, "txt-3"),
                0.0,
                20.0,
            );
            paint::put(painter, key.center().x - slash.size().x / 2.0, y, slash);
        }
        if r.has_focus() {
            paint::focus_ring(painter, p, rect, 14);
        }
        let tip = "Search everything|Views, settings and commands. Press / (outside a text field) or Ctrl+K from anywhere.";
        if tooltip(r.on_hover_cursor(CursorIcon::Text), tip).clicked() {
            self.frame.search.open();
        }
    }

    /// Zoom, the bell, Ask Lucid (his glyph only when `short`) and the window buttons, in that
    /// order for Tab too. Returns how wide they are.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    fn right_group(&mut self, ui: &mut Ui, p: &'static Palette, bar: Rect, short: bool) -> f32 {
        ui.spacing_mut().item_spacing.x = GAP;
        self.zoom_button(ui, p);
        let ctx =
            AreaCtx::new(p, &self.requests, self.engine.as_ref()).with_prefs(self.prefs.as_ref());
        self.mounts.bell.ui(ui, &ctx);
        let ask = chip(
            ui,
            p,
            &Chip {
                name: ASK_LUCID,
                text: if short { "" } else { ASK_LUCID },
                icon: Some("spark"),
                word: None,
                dot: None,
                chevron: false,
                max_w: 120.0,
            },
            "Ask Lucid|A side conversation that does not interrupt your session. Lucid can see your fleet agents, the Fleet Orbit and the knowledge graph.",
        );
        if ask.clicked() {
            self.open_area(ui.ctx(), AreaId::AskLucid);
        }
        let right = bar.right() - PAD.1;
        let buttons = window_buttons(ui, p, bar, right);
        ask.rect.right() - ui.min_rect().left() + GAP + 4.0 + right - buttons
    }

    /// `.zoom-wrap`: one magnifier; hovering it, or a press that pins it, drops the zoom controls.
    fn zoom_button(&mut self, ui: &mut Ui, p: &'static Palette) {
        let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
        let lit = self.frame.zoom_pinned;
        let look = Look {
            glyph: 16.0,
            radius: 8,
            fill: (lit.then_some("bg-3"), "bg-3"),
            ..QUIET
        };
        let r = icon_button(ui, p, (rect, rect), "zoom", "Text zoom", "", look);
        let layer = Id::unique("lucid-zoom");
        let card = ui.ctx().read_response(layer.with("card")).map(|r| r.rect);
        // The strip between the icon and the card counts too, so the pointer can cross it.
        let bridge = |c: Rect| c.union(rect).expand2(vec2(8.0, 0.0));
        let hover = ui.input(|i| i.pointer.hover_pos());
        let near = r.hovered()
            || hover.is_some_and(|q| card.is_some_and(|c| bridge(c).contains(q)))
                && self.zoom_shown;
        if r.clicked() {
            self.frame.zoom_pinned = !lit;
        }
        let pressed_away = ui.input(|i| i.pointer.any_pressed())
            && hover.is_some_and(|q| !rect.contains(q) && card.is_none_or(|c| !c.contains(q)));
        if lit
            && (pressed_away || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)))
        {
            self.frame.zoom_pinned = false;
        }
        self.zoom_shown = near || r.has_focus() || self.frame.zoom_pinned;
        if !self.zoom_shown {
            return;
        }
        let size = vec2(94.0, 26.0);
        EguiArea::new(layer)
            .order(Order::Foreground)
            .fixed_pos(pos2(rect.right() - size.x, rect.bottom() + 6.0))
            .show(ui.ctx(), |ui| {
                let (card, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.interact(card, layer.with("card"), Sense::hover());
                let painter = ui.painter();
                paint::shadow(
                    painter,
                    card,
                    13,
                    (8, 20, 4.0),
                    paint::alpha(p, "sh-rgb", 0.44),
                );
                paint::gradient(painter, card, 13.0, color(p, "bg-1"), color(p, "bg-2"));
                paint::border(painter, card, 13, color(p, "line"));
                let zoom = self.frame.zoom();
                let button = |x: f32| {
                    let r = Rect::from_center_size(pos2(x, card.center().y), vec2(20.0, 18.0));
                    (r, r)
                };
                let look = Look {
                    glyph: 13.0,
                    radius: 9,
                    fill: (None, "bg-4"),
                    ..QUIET
                };
                let mut to = None;
                let out = button(card.left() + 14.0);
                if icon_button(ui, p, out, "minus", "Zoom out", "Zoom out|Ctrl+-", look).clicked() {
                    to = Some(zoom - ZOOM_STEP);
                }
                let level = Rect::from_center_size(card.center(), vec2(34.0, 18.0));
                let r = ui.interact(level, layer.with("level"), Sense::click());
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Reset zoom"));
                let ink = color(p, if r.hovered() { "txt" } else { "txt-2" });
                let text = format!("{:.0}%", zoom * 100.0);
                let text = paint::line(ui, &text, FontId::monospace(10.5), ink, 0.0, 40.0);
                paint::put(
                    ui.painter(),
                    level.center().x - text.size().x / 2.0,
                    level.center().y,
                    text,
                );
                if r.has_focus() {
                    paint::focus_ring(ui.painter(), p, level, 6);
                }
                if tooltip(r, "Reset zoom|Ctrl+0").clicked() {
                    to = Some(1.0);
                }
                let more = button(card.right() - 14.0);
                if icon_button(ui, p, more, "plus", "Zoom in", "Zoom in|Ctrl++", look).clicked() {
                    to = Some(zoom + ZOOM_STEP);
                }
                if let Some(to) = to {
                    self.frame.set_zoom(to, self.prefs.as_ref());
                }
            });
    }
}
