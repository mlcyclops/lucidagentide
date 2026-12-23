// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `.fb-x`, `.btn-icon`, `.rail-btn`, `.send-btn` and the other icon-only buttons.

use egui::{CornerRadius, Rect, Response, Role, Sense, Ui, Widget, WidgetInfo, pos2, vec2};

use super::{Chosen, centered_square, chip, paint_part};
use crate::look::{Look, Part, State, look};
use crate::paint::{alpha, box_shadows, fill_rect, paint_icon, paint_icon_glow};
use crate::widgets::tip_text::tip_name;
use crate::widgets::tooltip;

/// Which icon button of `styles.css` this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum IconButtonKind {
    /// `.fb-x`: 28px, no box until hovered. Close, more, anything in a header.
    #[default]
    Ghost,
    /// `.btn-mini.btn-icon`: a boxed 30px button beside labelled ones.
    Boxed,
    /// `.side-new`: 24px on a filled ground.
    Small,
    /// `.win-ctrls button`: minimize and maximize.
    Window,
    /// `.win-ctrls button.close`: red under the pointer.
    WindowClose,
    /// `.rail-btn`: 40px, for the activity rail.
    Rail,
    /// `.ctool.ctool-icon`: a tool under the prompt box.
    Tool,
    /// `.send-btn`: the accent gradient.
    Send,
    /// `.send-btn.stop`.
    Stop,
    /// `.toast .h button`: 22px.
    Toast,
    /// `.jump-down`: the round button that leads down a long thread.
    Jump,
}

impl IconButtonKind {
    fn part(self, l: &Look) -> &Part {
        match self {
            Self::Ghost => &l.icon_ghost,
            Self::Boxed => &l.icon_boxed,
            Self::Small => &l.icon_small,
            Self::Window => &l.icon_window,
            Self::WindowClose => &l.icon_window_close,
            Self::Rail => &l.icon_rail,
            Self::Tool => &l.icon_tool,
            Self::Send => &l.icon_send,
            Self::Stop => &l.icon_stop,
            Self::Toast => &l.icon_toast,
            Self::Jump => &l.icon_jump,
        }
    }

    /// The glyph size `app.ts` passes to `icon()` for this button.
    fn glyph(self) -> f32 {
        match self {
            Self::Ghost => 16.0,
            Self::Boxed | Self::WindowClose | Self::Toast => 14.0,
            Self::Small | Self::Window | Self::Tool => 15.0,
            Self::Rail => 20.0,
            Self::Send | Self::Stop | Self::Jump => 18.0,
        }
    }

    fn has_hover_glow(self) -> bool {
        matches!(self, Self::Boxed | Self::Rail)
    }
}

/// An icon-only button. Its tip (`Title|Description`) shows on hover and names it for screen readers.
#[derive(Clone, Debug)]
#[must_use = "add it with `ui.add(..)`"]
pub struct IconButton<'a> {
    icon: &'a str,
    tip: &'a str,
    kind: IconButtonKind,
    glyph: Option<f32>,
    chosen: Chosen,
    count: u32,
}

impl<'a> IconButton<'a> {
    /// A [`IconButtonKind::Ghost`] button with the `icons.ts` glyph `icon`. An icon button whose `tip` has
    /// no name is a bug (#773).
    pub fn new(icon: &'a str, tip: &'a str) -> Self {
        Self {
            icon,
            tip,
            kind: IconButtonKind::Ghost,
            glyph: None,
            chosen: Chosen::No,
            count: 0,
        }
    }

    /// Its kind.
    pub fn kind(mut self, kind: IconButtonKind) -> Self {
        self.kind = kind;
        self
    }

    /// The glyph's size, when it is not the kind's usual one.
    pub fn glyph_size(mut self, px: f32) -> Self {
        self.glyph = Some(px);
        self
    }

    /// Whether it is the current one of its group (`.rail-btn.active`).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "reads as egui's own `selected(bool)`"
    )]
    pub fn selected(mut self, selected: bool) -> Self {
        self.chosen = selected.into();
        self
    }

    /// A count on the button's corner; 0 shows none.
    pub fn count(mut self, n: u32) -> Self {
        self.count = n;
        self
    }
}

/// The icon a legacy text glyph stands for, or the name itself when it is one.
pub(crate) fn icon_for(glyph: &str) -> Option<&str> {
    Some(match glyph {
        "\u{d7}" | "x" | "\u{2715}" => "close",
        "+" => "plus",
        "\u{2026}" => "more",
        "\u{2212}" | "-" => "minus",
        name => {
            return crate::widgets::icons::icon_names()
                .any(|n| n == name)
                .then_some(name);
        }
    })
}

impl Widget for IconButton<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let l = look(ui.ctx());
        let part = self.kind.part(l);
        let size = if self.kind == IconButtonKind::Tool {
            // `.ctool-icon` has no size of its own: its padding goes around the glyph.
            let glyph = self.glyph.unwrap_or(self.kind.glyph());
            let edge = 2.0 * part.rest.border.width;
            vec2(
                glyph + part.pad.left + part.pad.right + edge,
                glyph + part.pad.top + part.pad.bottom + edge,
            )
        } else {
            vec2(
                part.size.x,
                if part.size.y > 0.0 {
                    part.size.y
                } else {
                    l.button.height()
                },
            )
        };
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let name = tip_name(self.tip);
        debug_assert!(
            !name.is_empty(),
            "icon button {:?} needs a name in its tip",
            self.icon
        );
        resp.widget_info(|| {
            WidgetInfo::selected(
                Role::Button,
                ui.is_enabled(),
                self.chosen == Chosen::Yes,
                &name,
            )
        });
        if ui.is_rect_visible(rect) {
            self.draw(ui, rect, &resp, part, l);
        }
        tooltip(
            resp.on_hover_cursor(egui::CursorIcon::PointingHand),
            self.tip,
        )
    }
}

impl IconButton<'_> {
    fn draw(&self, ui: &Ui, rect: Rect, resp: &Response, part: &Part, l: &Look) {
        let painted = paint_part(ui, rect, resp, part, self.chosen);
        let glyph = self.glyph.unwrap_or(self.kind.glyph());
        let (mut size, mut lift) = (glyph, 0.0);
        if self.kind.has_hover_glow() {
            size *= 1.0 + 0.08 * painted.hover;
            lift = painted.hover;
        }
        if painted.state == State::Pressed {
            size = glyph * 0.96;
            lift = 0.0;
        }
        let at = centered_square(rect, size).translate(vec2(0.0, -lift));
        if let Some(name) = icon_for(self.icon) {
            if self.kind.has_hover_glow() && painted.hover > 0.0 && painted.state != State::Pressed
            {
                let glow = alpha(l.accent, 0.45 * painted.hover);
                paint_icon_glow(&painted.painter, at, name, 5.0, glow);
            }
            paint_icon(&painted.painter, at, name, painted.text);
        } else {
            let style = crate::type_scale::NOTE.weight(600.0);
            let g = style.one_line(ui.ctx(), self.icon, painted.text, rect.width());
            let pos = rect.center() - g.size() / 2.0;
            painted.painter.galley(pos, g, painted.text);
        }
        let active = self.chosen == Chosen::Yes || painted.state == State::Selected;
        if self.kind == IconButtonKind::Rail && active {
            // `.rail-btn.active::before`: left -10, 8 from top and bottom, 3 wide.
            let bar = Rect::from_min_max(
                pos2(rect.left() - 10.0, rect.top() + 8.0),
                pos2(rect.left() - 7.0, rect.bottom() - 8.0),
            );
            accent_bar(&painted.painter, bar, &l.rail_bar);
        }
        if self.count > 0 {
            chip::corner_count(ui, rect, self.count, &l.count);
        }
    }
}

/// A chosen item's bar at its left edge: square on the left, rounded by 3px on the right, glowing.
pub(crate) fn accent_bar(painter: &egui::Painter, bar: Rect, part: &Part) {
    box_shadows(painter, bar, 0.0, part.rest.shadows.iter());
    let radius = CornerRadius {
        ne: 3,
        se: 3,
        ..CornerRadius::ZERO
    };
    for f in &part.rest.fills {
        fill_rect(painter, bar, radius, f);
    }
}
