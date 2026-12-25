// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `.btn-mini`, `.perm-btn` and the other labelled buttons.

use egui::{Response, Role, Sense, Ui, Widget, WidgetInfo, pos2, vec2};

use super::{Chosen, paint_part};
use crate::look::{Look, Part, State, look};
use crate::paint::{alpha, paint_icon, paint_icon_glow};
use crate::type_scale::ROW;
use crate::widgets::tooltip;

/// Which button of `styles.css` this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ButtonKind {
    /// `.btn-mini`: the everyday button.
    #[default]
    Default,
    /// `.btn-mini.ok`: turns green under the pointer.
    Ok,
    /// `.btn-mini.danger`: destroys something.
    Danger,
    /// `.btn-mini.warn`.
    Warn,
    /// `.btn-mini.armed`: a destructive button waiting for its second press.
    Armed,
    /// `.perm-btn`: an answer in a question card.
    Large,
    /// `.perm-btn.ok`: the accent gradient; the main action of a card or dialog.
    Primary,
    /// `.perm-btn.no`: refuses; red under the pointer.
    Refuse,
    /// `.coach-btn`: an outline without a fill.
    Outline,
    /// `.share-hosted-cta`: the one big call to action of a panel.
    Hero,
    /// `.btn-link`: underlined accent text.
    Link,
}

impl ButtonKind {
    fn part(self, l: &Look) -> &Part {
        match self {
            Self::Default => &l.button,
            Self::Ok => &l.button_ok,
            Self::Danger => &l.button_danger,
            Self::Warn => &l.button_warn,
            Self::Armed => &l.button_armed,
            Self::Large => &l.button_large,
            Self::Primary => &l.button_primary,
            Self::Refuse => &l.button_refuse,
            Self::Outline => &l.button_outline,
            Self::Hero => &l.button_hero,
            Self::Link => &l.button_link,
        }
    }
}

/// A button with a one-line label, cut with an ellipsis when the room runs out.
#[derive(Clone, Debug)]
#[must_use = "add it with `ui.add(..)`"]
pub struct Button<'a> {
    label: &'a str,
    icon: Option<&'a str>,
    icon_size: f32,
    kind: ButtonKind,
    tip: &'a str,
    width: Option<f32>,
    pad_x: Option<f32>,
    ring: bool,
    glyph: Option<egui::Vec2>,
}

impl<'a> Button<'a> {
    /// A [`ButtonKind::Default`] button reading `label`.
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            icon_size: 12.0,
            kind: ButtonKind::Default,
            tip: "",
            width: None,
            pad_x: None,
            ring: false,
            glyph: None,
        }
    }

    /// Its kind.
    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    /// An `icons.ts` glyph before the label.
    pub fn icon(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self
    }

    /// The glyph's size; 12px, the app's usual one, unless set.
    pub fn icon_size(mut self, px: f32) -> Self {
        self.icon_size = px;
        self
    }

    /// A tip (`Title|Description`) shown on hover.
    pub fn tip(mut self, tip: &'a str) -> Self {
        self.tip = tip;
        self
    }

    /// A fixed width; the label stays centered.
    pub fn width(mut self, px: f32) -> Self {
        self.width = Some(px);
        self
    }

    /// How wide it draws itself without a fixed width.
    pub fn measure(&self, ui: &Ui) -> f32 {
        let part = self.kind.part(look(ui.ctx()));
        if let Some(pad) = self.glyph {
            return self.icon_size + 2.0 * (part.rest.border.width + pad.x);
        }
        let text = if self.kind == ButtonKind::Link {
            &ROW
        } else {
            &part.text
        };
        let pad = self
            .pad_x
            .map_or(part.pad.left + part.pad.right, |x| 2.0 * x);
        let icon = self.icon.map_or(0.0, |_| self.icon_size + part.gap);
        let g = text.one_line(
            ui.ctx(),
            self.label,
            egui::Color32::PLACEHOLDER,
            f32::INFINITY,
        );
        (g.size().x + icon + pad + 2.0 * part.rest.border.width)
            .ceil()
            .max(part.size.x)
    }

    /// The faint green line inside a button that saves a field (`.prov-row .btn-mini.ok`).
    pub fn ringed(mut self) -> Self {
        self.ring = true;
        self
    }

    /// The padding of `.modal-actions .btn-mini`: 6px and 16px.
    pub fn in_dialog(mut self) -> Self {
        self.pad_x = Some(16.0);
        self
    }
}

impl Button<'_> {
    /// The button as its icon alone (`.acct-ico`), `pad` around it. The label is its name.
    pub fn glyph(mut self, pad: egui::Vec2) -> Self {
        self.glyph = Some(pad);
        self
    }

    fn glyph_ui(&self, ui: &mut Ui, part: &Part, pad: egui::Vec2) -> Response {
        let size = egui::Vec2::splat(self.icon_size + 2.0 * part.rest.border.width) + 2.0 * pad;
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), self.label));
        if ui.is_rect_visible(rect) {
            let painted = paint_part(ui, rect, &resp, part, Chosen::No);
            let at = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(self.icon_size));
            if let Some(name) = self.icon {
                paint_icon(&painted.painter, at, name, painted.text);
            }
        }
        let tip = if self.tip.is_empty() {
            self.label
        } else {
            self.tip
        };
        tooltip(resp.on_hover_cursor(egui::CursorIcon::PointingHand), tip)
    }
}

impl Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let l = look(ui.ctx());
        let part = self.kind.part(l);
        if let Some(pad) = self.glyph {
            return self.glyph_ui(ui, part, pad);
        }
        // `.btn-link` inherits the font of the text around it: the 13px row.
        let text = if self.kind == ButtonKind::Link {
            &ROW
        } else {
            &part.text
        };
        let ctx = ui.ctx().clone();
        let border = part.rest.border.width;
        let (pad_l, pad_r) = match self.pad_x {
            Some(x) => (x + border, x + border),
            None => (part.pad.left + border, part.pad.right + border),
        };
        let icon_w = self.icon.map_or(0.0, |_| self.icon_size + part.gap);
        let room = self
            .width
            .unwrap_or_else(|| ui.available_width().min(part.size.x.max(4096.0)));
        let text_room = (room - pad_l - pad_r - icon_w).max(0.0);
        let galley = text.one_line(&ctx, self.label, egui::Color32::PLACEHOLDER, text_room);
        let content = icon_w + galley.size().x;
        let w = self
            .width
            .unwrap_or((content + pad_l + pad_r).ceil().max(part.size.x));
        // The dialog's 6px above and below against the usual 4px.
        let extra = if self.pad_x.is_some() { 4.0 } else { 0.0 };
        let height = part.outer_height(text.line_px().max(if self.icon.is_some() {
            self.icon_size
        } else {
            0.0
        })) + extra;
        let (rect, resp) = ui.allocate_exact_size(vec2(w, height), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), self.label));
        if ui.is_rect_visible(rect) {
            let painted = paint_part(ui, rect, &resp, part, Chosen::No);
            if self.ring {
                let ink = alpha(l.green, 0.22 + 0.23 * painted.hover);
                let inner = rect.shrink(border);
                let edge = egui::Stroke::new(1.0, ink);
                let radius = part.rest.radius - border;
                let kind = egui::StrokeKind::Inside;
                painted.painter.rect_stroke(inner, radius, edge, kind);
            }
            let shift = match painted.state {
                State::Hover | State::Pressed => part.face(painted.state).shift_y,
                _ => 0.0,
            };
            let mut x = rect.left() + ((w - content) / 2.0).max(pad_l);
            let mid = rect.center().y + shift;
            if let Some(name) = self.icon {
                // `.btn-mini:hover .ic`: up a pixel, 8% larger, with an accent glow.
                let size = self.icon_size * (1.0 + 0.08 * painted.hover);
                let at = egui::Rect::from_center_size(
                    pos2(x + self.icon_size / 2.0, mid - painted.hover),
                    egui::Vec2::splat(size),
                );
                if painted.hover > 0.0 {
                    let glow = alpha(l.accent, 0.45 * painted.hover);
                    paint_icon_glow(&painted.painter, at, name, 5.0, glow);
                }
                paint_icon(&painted.painter, at, name, painted.text);
                x += icon_w;
            }
            let at = pos2(x, mid - galley.size().y / 2.0);
            if self.kind == ButtonKind::Link {
                let y = (at.y + galley.size().y * 0.78).round() + 0.5;
                painted.painter.hline(
                    at.x..=at.x + galley.size().x,
                    y,
                    egui::Stroke::new(1.0, painted.text),
                );
            }
            painted
                .painter
                .galley_with_override_text_color(at, galley, painted.text);
        }
        tooltip(
            resp.on_hover_cursor(egui::CursorIcon::PointingHand),
            self.tip,
        )
    }
}
