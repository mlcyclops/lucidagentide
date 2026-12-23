// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! List rows: sessions (`.sess`), options (`.cfg-opt`), palette entries (`.pal-item`), files (`.fb-item`).

use egui::{Rect, Response, Role, Sense, Ui, Widget, WidgetInfo, pos2, vec2};

use super::icon_button::accent_bar;
use super::{Chosen, paint_part};
use crate::look::{Look, Part, State, look};
use crate::paint::{fill_rect, paint_icon};
use crate::type_scale::{self as ts, TypeStyle};

/// Which list the row belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RowKind {
    /// `.cfg-opt`: an option in a panel or menu.
    #[default]
    Option,
    /// `.sess`: a session, title over details.
    Session,
    /// `.pal-item`: a command palette entry.
    Palette,
    /// `.fb-item`: a file or folder.
    File,
}

/// A clickable row the width of its list. Title, details and trailing text each stay on one line.
#[derive(Clone, Debug)]
#[must_use = "add it with `ui.add(..)`"]
pub struct ListRow<'a> {
    title: &'a str,
    detail: &'a str,
    lead: &'a str,
    trailing: &'a str,
    icon: Option<&'a str>,
    kind: RowKind,
    chosen: Chosen,
}

impl<'a> ListRow<'a> {
    /// A [`RowKind::Option`] row reading `title`.
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            detail: "",
            lead: "",
            trailing: "",
            icon: None,
            kind: RowKind::Option,
            chosen: Chosen::No,
        }
    }

    /// Its kind.
    pub fn kind(mut self, kind: RowKind) -> Self {
        self.kind = kind;
        self
    }

    /// The second line of a session: `lead` in cyan (the model), then `rest`.
    pub fn detail(mut self, lead: &'a str, rest: &'a str) -> Self {
        self.lead = lead;
        self.detail = rest;
        self
    }

    /// Mono text at the right end: an id, a shortcut.
    pub fn trailing(mut self, text: &'a str) -> Self {
        self.trailing = text;
        self
    }

    /// An `icons.ts` glyph before the title. An option row shows its tick there instead when chosen.
    pub fn icon(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self
    }

    /// Whether it is the chosen row.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "reads as egui's own `selected(bool)`"
    )]
    pub fn selected(mut self, selected: bool) -> Self {
        self.chosen = selected.into();
        self
    }

    fn style(&self, l: &'static Look) -> (&'static Part, TypeStyle, f32) {
        match self.kind {
            RowKind::Option => (&l.row_option, l.row_option.text, 14.0),
            RowKind::Session => (&l.row_session, ts::ROW_TITLE, 14.0),
            RowKind::Palette => (&l.row_palette, ts::ROW_LARGE, 17.0),
            RowKind::File => (&l.row_file, l.row_file.text, 16.0),
        }
    }
}

impl Widget for ListRow<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let l = look(ui.ctx());
        let (part, title_style, icon_size) = self.style(l);
        let two_lines =
            self.kind == RowKind::Session && !(self.detail.is_empty() && self.lead.is_empty());
        let title_h = title_style.line_px();
        let inner_h = if two_lines {
            title_h + part.gap + ts::LABEL.line_px()
        } else {
            title_h.max(icon_size)
        };
        let size = vec2(ui.available_width(), part.outer_height(inner_h));
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let on = self.chosen == Chosen::Yes;
        resp.widget_info(|| {
            let name = [self.title, self.lead, self.detail, self.trailing]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            WidgetInfo::selected(Role::Button, ui.is_enabled(), on, name)
        });
        if ui.is_rect_visible(rect) {
            self.draw(ui, rect, &resp, l);
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

impl ListRow<'_> {
    fn draw(&self, ui: &Ui, rect: Rect, resp: &Response, l: &'static Look) {
        let (part, title_style, icon_size) = self.style(l);
        let painted = paint_part(ui, rect, resp, part, self.chosen);
        let on = self.chosen == Chosen::Yes || painted.state == State::Selected;
        let lit = on || painted.hover > 0.5;
        let p = &painted.painter;
        let ctx = ui.ctx();
        let inner = rect - part.margin();
        let mut left = inner.left();
        let tick = self.kind == RowKind::Option && (on || self.icon.is_none());
        let icon = if tick {
            on.then_some("check")
        } else {
            self.icon
        };
        if self.icon.is_some() || self.kind == RowKind::Option {
            let at = Rect::from_center_size(
                pos2(left + icon_size / 2.0, inner.center().y),
                egui::Vec2::splat(if tick { 13.0 } else { icon_size }),
            );
            if let Some(name) = icon {
                paint_icon(p, at, name, if lit || tick { l.accent_2 } else { l.txt_3 });
            }
            left += icon_size + part.gap;
        }
        let mut right = inner.right();
        if !self.trailing.is_empty() {
            // `.cfg-opt .id` keeps 38% of the row at most, `.pal-item .hint` 40%.
            let (style, share) = match self.kind {
                RowKind::Palette => (ts::CODE_SMALL, 0.40),
                _ => (ts::TINY.mono(), 0.38),
            };
            let color = if self.kind == RowKind::Palette && lit {
                l.accent_2
            } else {
                l.txt_4
            };
            let g = style.one_line(ctx, self.trailing, color, inner.width() * share);
            right -= g.size().x;
            p.galley(pos2(right, inner.center().y - g.size().y / 2.0), g, color);
            right -= part.gap;
        }
        let title_color = match self.kind {
            RowKind::Palette => l.txt,
            // `.sess .t` is txt-2 until hovered or chosen.
            RowKind::Session if !lit => l.txt_2,
            RowKind::Session => l.txt,
            _ => painted.text,
        };
        let g = title_style.one_line(ctx, self.title, title_color, (right - left).max(0.0));
        if self.kind == RowKind::Session {
            p.galley(pos2(left, inner.top()), g, title_color);
            let y = inner.top() + title_style.line_px() + part.gap;
            let mut job = ts::LABEL
                .weight(600.0)
                .job(ctx, self.lead, l.cyan, f32::INFINITY);
            let (sep, gap) = if self.lead.is_empty() || self.detail.is_empty() {
                ("", 0.0)
            } else {
                ("\u{b7} ", 6.0)
            };
            job.append(
                &format!("{sep}{}", self.detail),
                gap,
                ts::LABEL.format(ctx, l.txt_3),
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(0.0));
            p.galley(pos2(left, y), p.layout_job(job), l.txt_3);
        } else {
            p.galley(
                pos2(left, inner.center().y - g.size().y / 2.0),
                g,
                title_color,
            );
        }
        self.edge(p, rect, on || (self.kind == RowKind::Palette && lit), l);
    }

    /// The bar at the left edge of a chosen session or palette row.
    fn edge(&self, p: &egui::Painter, rect: Rect, on: bool, l: &Look) {
        match self.kind {
            RowKind::Session if on => {
                let bar = Rect::from_min_max(
                    pos2(rect.left() + 1.0, rect.top() + 9.0),
                    pos2(rect.left() + 3.5, rect.bottom() - 9.0),
                );
                accent_bar(p, bar, &l.row_bar);
            }
            RowKind::Palette if on => {
                let bar = Rect::from_center_size(
                    pos2(rect.left() + 5.5, rect.center().y),
                    vec2(3.0, 18.0),
                );
                let part = &l.row_palette_bar;
                crate::paint::box_shadows(p, bar, 3.0, part.rest.shadows.iter());
                for f in &part.rest.fills {
                    fill_rect(p, bar, 3.0, f);
                }
            }
            _ => {}
        }
    }
}
