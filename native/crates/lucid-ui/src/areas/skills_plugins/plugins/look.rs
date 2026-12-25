// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The look of the drawer's parts, from the `.plg-*` rules of `desktop/renderer/styles.css`: the
//! card grid, the cards with their pictures, the buttons, links and chips.

use std::cell::RefCell;
use std::collections::HashMap;

use egui::accesskit::Role;
use egui::{
    Color32, ColorImage, CornerRadius, Frame, Id, Margin, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::paint::{alpha, mix, paint_icon};
use lucid_ui_kit::parts::keyed;
use lucid_ui_kit::type_scale::{LABEL, NOTE, SUBTITLE, TAG, TINY, TypeStyle};

use super::super::catalog::PosterTone;
use super::posters;
use crate::areas::AreaCtx;

/// `.plg-grid{gap:14px}`.
const GRID_GAP: f32 = 14.0;
/// Widest decoded picture kept as a texture: a card is about 272 points, at twice the scale.
const PICTURE_W: u32 = 544;

/// A palette colour; every theme defines the names used here.
pub(super) fn tok(ctx: &AreaCtx<'_>, name: &str) -> Color32 {
    ctx.palette().color(name).unwrap_or(Color32::GRAY)
}

/// The colour of a `plg-tone-*` class.
pub(super) fn tone_color(ctx: &AreaCtx<'_>, t: PosterTone) -> Color32 {
    let name = match t {
        PosterTone::Accent => "accent",
        PosterTone::Cyan => "cyan",
        PosterTone::Green => "green",
        PosterTone::Amber => "amber",
        PosterTone::Blue => "blue",
        PosterTone::Violet => "violet",
    };
    tok(ctx, name)
}

/// Decoded card pictures. Dropped when the drawer closes, so a closed drawer holds no texture.
#[derive(Default)]
pub(super) struct Pictures(RefCell<HashMap<String, Option<TextureHandle>>>);

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pictures({})", self.0.borrow().len())
    }
}

impl Pictures {
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// The texture of `id`, decoded on first use; `None` when there is none or it does not decode.
    fn get(&self, ui: &Ui, id: &str) -> Option<TextureHandle> {
        if let Some(t) = self.0.borrow().get(id) {
            return t.clone();
        }
        let texture = posters::poster(id)
            .and_then(|b| image::load_from_memory(b).ok())
            .map(|i| {
                let i = if i.width() > PICTURE_W {
                    i.thumbnail(PICTURE_W, PICTURE_W)
                } else {
                    i
                }
                .into_rgba8();
                let size = [i.width(), i.height()].map(|n| usize::try_from(n).unwrap_or(0));
                ui.ctx().load_texture(
                    format!("plugin-poster-{id}"),
                    ColorImage::from_rgba_unmultiplied(size, i.as_raw()),
                    TextureOptions::LINEAR,
                )
            });
        self.0.borrow_mut().insert(id.to_owned(), texture.clone());
        texture
    }
}

/// What a card shows on top.
#[derive(Debug, Clone, Copy)]
pub(super) enum Art<'a> {
    /// The bundled picture of this id, the generated poster when it has none.
    Picture(&'a str, &'static str, PosterTone),
    /// The generated poster: glyph and tone.
    Generated(&'static str, PosterTone),
}

/// The parts of a card above its footer.
#[derive(Debug, Clone, Copy)]
pub(super) struct Card<'a> {
    pub(super) id: &'a str,
    pub(super) name: &'a str,
    pub(super) art: Art<'a>,
    /// The mono line under the name.
    pub(super) kind: &'a str,
    /// A chip beside it and its colour.
    pub(super) chip: Option<(&'a str, Color32)>,
    pub(super) pitch: &'a str,
    /// The "With LUCID Agent" line; empty draws none.
    pub(super) lucid: &'a str,
}

/// Columns of `.plg-grid` for a body `avail` points wide (the CSS asks the drawer, which is the
/// body and its padding).
pub(super) fn columns(avail: f32) -> (usize, f32) {
    let drawer = avail + 36.0;
    let cols: u16 = match drawer {
        w if w >= 1100.0 => 4,
        w if w >= 840.0 => 3,
        w if w >= 560.0 => 2,
        _ => 1,
    };
    let w = (avail - GRID_GAP * f32::from(cols - 1)) / f32::from(cols);
    (usize::from(cols), w.floor().max(1.0))
}

/// `.plg-grid`: rows of equal-width cards, each row as tall as its tallest card. `card` draws one
/// with the row's height to fill and returns the height its content needs.
pub(super) fn grid<T: Copy>(
    ui: &mut Ui,
    salt: &str,
    items: &[T],
    mut card: impl FnMut(&mut Ui, T, f32, f32) -> f32,
) {
    let (cols, w) = columns(ui.available_width());
    for (n, row) in items.chunks(cols).enumerate() {
        if n > 0 {
            ui.add_space(GRID_GAP - ui.spacing().item_spacing.y);
        }
        let id = ui.scope_id().with((salt, n, cols));
        let height = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
        let mut tallest = 0.0_f32;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GRID_GAP;
            for it in row {
                ui.vertical(|ui| {
                    ui.set_width(w);
                    tallest = tallest.max(card(ui, *it, w, height));
                });
            }
        });
        if (tallest - height).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, tallest));
            ui.ctx().request_repaint();
        }
    }
}

/// `.plg-card`: picture, name, kind line, pitch, the LUCID line, then `foot` at the bottom.
/// Returns the height its content needs, without the room added to reach `height`.
///
/// The ids of what it draws follow the plugin and not its place in the grid, so a held press and the
/// focus stay with the plugin when a search or a wider window moves the cards.
pub(super) fn card(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    pictures: &Pictures,
    w: f32,
    height: f32,
    c: &Card<'_>,
    foot: impl FnOnce(&mut Ui),
) -> f32 {
    keyed(ui, c.id, |ui| {
        card_ui(ui, ctx, pictures, w, height, c, foot)
    })
}

fn card_ui(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    pictures: &Pictures,
    w: f32,
    height: f32,
    c: &Card<'_>,
    foot: impl FnOnce(&mut Ui),
) -> f32 {
    let slot = ui.painter().add(Shape::Noop);
    let id = Id::NULL.with(("plg-card", c.id));
    let natural = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(height);
    let filler = (height - natural).max(0.0);
    let out = ui.vertical(|ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        art(ui, ctx, pictures, w, c.art, c.name);
        Frame::new()
            .inner_margin(Margin {
                left: 15,
                right: 15,
                top: 13,
                bottom: 14,
            })
            .show(ui, |ui| {
                ui.set_width(w - 30.0);
                SUBTITLE
                    .weight(700.0)
                    .line_label(ui, c.name, tok(ctx, "txt"));
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    let mono = lucid_ui_kit::type_scale::MICRO.mono().spacing(1.26);
                    upper(ui, mono, c.kind, tok(ctx, "cyan"));
                    if let Some((text, colour)) = c.chip {
                        chip(ui, text, colour);
                    }
                });
                ui.add_space(9.0);
                NOTE.line(1.5).label(ui, c.pitch, tok(ctx, "txt-2"));
                if !c.lucid.is_empty() {
                    ui.add_space(10.0);
                    lucid_line(ui, ctx, c.lucid);
                }
                ui.add_space(filler + 12.0);
                let line = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(line.0, 0.0, tok(ctx, "line-soft"));
                ui.add_space(12.0);
                ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                foot(ui);
            });
    });
    let rect = out.response.rect;
    let border = if ui.rect_contains_pointer(rect) {
        alpha(tok(ctx, "cyan"), 0.45)
    } else {
        tok(ctx, "line")
    };
    ui.painter().set(
        slot,
        Shape::rect_filled(rect, CornerRadius::same(14), tok(ctx, "bg-elev")),
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let needs = rect.height() - filler;
    ui.data_mut(|d| d.insert_temp(id, needs));
    needs
}

/// `.plg-lucid`.
fn lucid_line(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    let slot = ui.painter().add(Shape::Noop);
    let out = Frame::new()
        .inner_margin(Margin {
            left: 12,
            right: 10,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            upper(
                ui,
                TINY.weight(700.0).mono().spacing(1.2),
                "With LUCID Agent",
                tok(ctx, "accent-2"),
            );
            ui.add_space(2.0);
            NOTE.line(1.45).label(ui, text, tok(ctx, "txt-2"));
        });
    let rect = out.response.rect;
    let right = CornerRadius {
        nw: 0,
        sw: 0,
        ne: 8,
        se: 8,
    };
    ui.painter().set(
        slot,
        Shape::rect_filled(rect, right, alpha(tok(ctx, "accent"), 0.06)),
    );
    let bar = Rect::from_min_size(rect.min, vec2(2.0, rect.height()));
    ui.painter()
        .rect_filled(bar, 0.0, alpha(tok(ctx, "accent-2"), 0.55));
}

/// One line drawn in capitals, read out as written.
pub(super) fn upper(ui: &mut Ui, style: TypeStyle, text: &str, colour: Color32) -> Response {
    let galley = style
        .upper()
        .one_line(ui.ctx(), text, colour, ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().galley(rect.min, galley, colour);
    resp
}

/// `.plg-chip`: a rounded tag in `colour`.
pub(super) fn chip(ui: &mut Ui, text: &str, colour: Color32) -> Response {
    let galley = TAG.spacing(0.57).one_line(ui.ctx(), text, colour, 240.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(14.0, 5.0), Sense::hover());
    let round = CornerRadius::same(255);
    ui.painter().rect_filled(rect, round, alpha(colour, 0.12));
    ui.painter().rect_stroke(
        rect,
        round,
        Stroke::new(1.0, alpha(colour, 0.4)),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, colour);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    resp
}

/// The `data-kind` of an `.plg-act`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Buy and the other accent actions.
    Accent,
    /// `install` and `open`.
    Go,
    /// `update`.
    Update,
    /// `remove`.
    Remove,
    /// `visit` and `signin`.
    Quiet,
}

/// Whether a button takes presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Enabled {
    Yes,
    No,
}

impl From<bool> for Enabled {
    fn from(on: bool) -> Self {
        if on { Self::Yes } else { Self::No }
    }
}

/// `.plg-act`, read out as `name`; greyed out unless enabled.
pub(super) fn act(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    label: &str,
    name: &str,
    kind: Kind,
    enabled: Enabled,
) -> Response {
    let on = enabled == Enabled::Yes;
    let line = tok(ctx, "line");
    let (mut border, mut fill, mut text) = match kind {
        Kind::Accent => (
            mix(tok(ctx, "accent"), 0.5, line),
            tok(ctx, "accent-dim"),
            tok(ctx, "txt"),
        ),
        Kind::Go => tinted(ctx, "green", 0.14),
        Kind::Update => tinted(ctx, "amber", 0.14),
        Kind::Remove => tinted(ctx, "red", 0.12),
        Kind::Quiet => (tok(ctx, "line-strong"), tok(ctx, "bg-3"), tok(ctx, "txt-2")),
    };
    if !on {
        (border, fill, text) = (line, tok(ctx, "bg-3"), alpha(tok(ctx, "txt"), 0.7));
    }
    let galley = NOTE
        .weight(650.0)
        .one_line(ui.ctx(), label, text, ui.available_width() - 26.0);
    let size = vec2(galley.size().x + 28.0, 31.0);
    let sense = if on { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, name));
    if on && (resp.hovered() || resp.has_focus()) {
        fill = mix(tok(ctx, "txt"), 0.08, fill);
    }
    let round = CornerRadius::same(9);
    ui.painter().rect_filled(rect, round, fill);
    ui.painter()
        .rect_stroke(rect, round, Stroke::new(1.0, border), StrokeKind::Inside);
    focus_ring(ui, ctx, &resp, rect, 9);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, text);
    resp
}

fn tinted(ctx: &AreaCtx<'_>, name: &str, fill: f32) -> (Color32, Color32, Color32) {
    let c = tok(ctx, name);
    (alpha(c, 0.5), alpha(c, fill), tok(ctx, "txt"))
}

/// `:focus-visible{outline:2px solid var(--accent);outline-offset:2px}`.
pub(super) fn focus_ring(ui: &Ui, ctx: &AreaCtx<'_>, resp: &Response, rect: Rect, round: u8) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(round + 2),
            Stroke::new(2.0, tok(ctx, "accent")),
            StrokeKind::Outside,
        );
    }
}

/// `.plg-lic`: a text link that is a button, read out as `name`.
pub(super) fn link(ui: &mut Ui, ctx: &AreaCtx<'_>, label: &str, name: &str) -> Response {
    let colour = tok(ctx, "cyan");
    let galley = LABEL.one_line(ui.ctx(), label, colour, ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x, 24.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let at = pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    if resp.hovered() {
        let under = at.y + galley.size().y;
        ui.painter()
            .hline(rect.x_range(), under, Stroke::new(1.0, colour));
    }
    focus_ring(ui, ctx, &resp, rect, 4);
    ui.painter().galley(at, galley, colour);
    resp
}

/// `.plg-meta`: the mono fact at the foot's left.
pub(super) fn meta(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    lucid_ui_kit::type_scale::CAPTION
        .mono()
        .line_label(ui, text, tok(ctx, "txt-3"));
}

/// The footer row: `meta` and links at the left, `buttons` (right to left) at the right.
pub(super) fn foot_row(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    text: &str,
    links: impl FnOnce(&mut Ui),
    buttons: impl FnOnce(&mut Ui),
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().interact_size.y = 31.0;
        if !text.is_empty() {
            meta(ui, ctx, text);
        }
        links(ui);
    });
    ui.add_space(8.0 - ui.spacing().item_spacing.y);
    let size = vec2(ui.available_width(), 31.0);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::right_to_left(egui::Align::Center),
        buttons,
    );
}

/// The picture at the top of a card, 16 by 9 (`.plg-shot`).
fn art(ui: &mut Ui, ctx: &AreaCtx<'_>, pictures: &Pictures, w: f32, art: Art<'_>, name: &str) {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, (w * 9.0 / 16.0).round()), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, format!("{name} poster")));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let top = CornerRadius {
        nw: 13,
        ne: 13,
        sw: 0,
        se: 0,
    };
    let (glyph, tone) = match art {
        Art::Picture(id, glyph, tone) => {
            if let Some(t) = pictures.get(ui, id) {
                // `object-fit:cover; object-position:top`.
                let [tw, th] = t
                    .resolution()
                    .map(|n| u16::try_from(n).map_or(1.0, f32::from));
                let scale = (rect.width() / tw).max(rect.height() / th);
                let used = vec2(rect.width() / (tw * scale), rect.height() / (th * scale));
                let x = (1.0 - used.x) / 2.0;
                egui::Image::new(&t)
                    .uv(Rect::from_min_size(pos2(x, 0.0), used))
                    .corner_radius(top)
                    .paint_at(ui, rect);
                return;
            }
            (glyph, tone)
        }
        Art::Generated(glyph, tone) => (glyph, tone),
    };
    generated(ui, ctx, rect, top, name, glyph, tone);
}

/// `generatedPosterSvg`, drawn in its 720 by 405 view box.
fn generated(
    ui: &Ui,
    ctx: &AreaCtx<'_>,
    rect: Rect,
    round: CornerRadius,
    name: &str,
    glyph: &str,
    tone: PosterTone,
) {
    let k = rect.width() / 720.0;
    let at = |x: f32, y: f32| rect.min + vec2(x * k, y * k);
    let c = tone_color(ctx, tone);
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, round, tok(ctx, "bg-sunk"));
    p.rect_filled(rect, round, alpha(c, 0.16));
    let grid = Stroke::new(1.0, alpha(c, 0.11));
    for i in 1_u8..20 {
        p.vline(at(36.0 * f32::from(i), 0.0).x, rect.y_range(), grid);
    }
    for i in 1_u8..12 {
        p.hline(rect.x_range(), at(0.0, 36.0 * f32::from(i)).y, grid);
    }
    for (r, a) in [(150.0, 0.28), (112.0, 0.4)] {
        p.circle_stroke(at(520.0, 190.0), r * k, Stroke::new(1.0, alpha(c, a)));
    }
    paint_icon(
        &p,
        Rect::from_min_size(at(424.0, 94.0), vec2(192.0, 192.0) * k),
        glyph,
        c,
    );
    let tag = TAG
        .mono()
        .spacing(1.2)
        .one_line(ui.ctx(), "LUCID PLUGIN", c, rect.width());
    p.galley(at(44.0, 300.0) - vec2(0.0, tag.size().y / 2.0), tag, c);
    let title = tok(ctx, "txt");
    let g = NOTE
        .weight(700.0)
        .one_line(ui.ctx(), name, title, rect.width() * 0.6);
    p.galley(at(44.0, 345.0) - vec2(0.0, g.size().y / 2.0), g, title);
}
