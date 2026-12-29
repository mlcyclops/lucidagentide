// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! CSS painting for egui: `color-mix`, gradient fills in a rounded rect, `box-shadow` (outer, inset,
//! spread, blurred) and SVG icons. Shadows, gradients and icons are drawn once into small textures and
//! reused; a texture nothing used lately is dropped.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use egui::load::SizeHint;
use egui::{
    Color32, ColorImage, Context, CornerRadius, Id, Mesh, Painter, Pos2, Rect, Shape,
    TextureHandle, TextureOptions, Vec2, pos2, vec2,
};

use crate::widgets::icons;

/// CSS `color-mix(in srgb, a share, b)`: `share` of `a` (0 to 1), the rest `b`.
pub fn mix(a: Color32, share: f32, b: Color32) -> Color32 {
    let [a, b] = [a, b].map(|c| c.to_array().map(f32::from));
    let ch = |i: usize| to_u8(a[i] * share + b[i] * (1.0 - share));
    Color32::from_rgba_premultiplied(ch(0), ch(1), ch(2), ch(3))
}

/// `color` at `opacity` (0 to 1) of what it is now: CSS `rgb(var(--x-rgb) / opacity)`.
pub fn alpha(color: Color32, opacity: f32) -> Color32 {
    mix(color, opacity, Color32::TRANSPARENT)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 and rounded"
)]
pub(crate) fn to_u8(x: f32) -> u8 {
    x.round().clamp(0.0, 255.0) as u8
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a texture side: finite, clamped to 0..=8192"
)]
fn to_px(x: f32) -> usize {
    x.round().clamp(0.0, 8192.0) as usize
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a texture side or index, far below 2^24"
)]
fn to_f32(n: usize) -> f32 {
    n as f32
}

/// One entry of a CSS `box-shadow` list, in CSS px.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the closed set of box-shadow parts"
)]
pub struct BoxShadow {
    /// Offset right and down.
    pub offset: Vec2,
    /// Blur radius (a Gaussian of half this deviation).
    pub blur: f32,
    /// Spread radius; negative shrinks.
    pub spread: f32,
    /// Color.
    pub color: Color32,
    /// `inset`: drawn inside the box.
    pub inset: bool,
}

/// How a radial gradient's ending shape is sized.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "the forms styles.css uses")]
pub enum RadialSize {
    /// Radii in px.
    Px(Vec2),
    /// Radii as a share of the box.
    Share(Vec2),
    /// `circle`: reaches the farthest corner.
    FarthestCorner,
}

/// A gradient's geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "the forms styles.css uses")]
pub enum GradientShape {
    /// `linear-gradient(<deg>deg, ..)`: 180 runs top to bottom, 90 left to right.
    Linear {
        /// CSS angle in degrees.
        deg: f32,
    },
    /// `radial-gradient(<size> at <center>, ..)`.
    Radial {
        /// The ending shape.
        size: RadialSize,
        /// Center as a share of the box.
        center: Vec2,
    },
}

/// A CSS gradient.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "geometry and stops are all a gradient has"
)]
pub struct Gradient {
    /// Its geometry.
    pub shape: GradientShape,
    /// Stops: position (0 to 1) and color, in order.
    pub stops: Vec<(f32, Color32)>,
}

impl Gradient {
    /// `linear-gradient(<deg>deg, from, to)`.
    pub fn linear(deg: f32, from: Color32, to: Color32) -> Self {
        Self {
            shape: GradientShape::Linear { deg },
            stops: vec![(0.0, from), (1.0, to)],
        }
    }

    /// The color at `t` along the gradient, interpolated premultiplied as CSS does.
    pub fn color_at(&self, t: f32) -> Color32 {
        let after = self.stops.iter().position(|s| s.0 > t);
        match after {
            Some(0) => self.stops[0].1,
            Some(i) => {
                let ((t0, c0), (t1, c1)) = (self.stops[i - 1], self.stops[i]);
                mix(c1, (t - t0) / (t1 - t0), c0)
            }
            None => self.stops.last().map_or(Color32::TRANSPARENT, |s| s.1),
        }
    }

    /// Position along the gradient of point `p` in a box of `size`.
    fn t_at(&self, p: Vec2, size: Vec2) -> f32 {
        match self.shape {
            GradientShape::Linear { deg } => {
                let dir = vec2(deg.to_radians().sin(), -deg.to_radians().cos());
                let len = (size.x * dir.x).abs() + (size.y * dir.y).abs();
                (p - size / 2.0).dot(dir) / len.max(f32::EPSILON) + 0.5
            }
            GradientShape::Radial {
                size: radius,
                center,
            } => {
                let c = size * center;
                let r = match radius {
                    RadialSize::Px(r) => r,
                    RadialSize::Share(s) => size * s,
                    RadialSize::FarthestCorner => {
                        Vec2::splat(vec2(c.x.max(size.x - c.x), c.y.max(size.y - c.y)).length())
                    }
                };
                ((p - c) / r.max(Vec2::splat(f32::EPSILON))).length()
            }
        }
    }

    /// Whether the texture is the same whatever the box's shape.
    fn is_shape_free(&self) -> bool {
        match self.shape {
            GradientShape::Linear { deg } => (deg % 90.0).abs() < f32::EPSILON,
            GradientShape::Radial { size, .. } => matches!(size, RadialSize::Share(_)),
        }
    }
}

/// One background layer.
#[derive(Clone, Debug, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "a color or a gradient")]
pub enum Fill {
    /// A flat color.
    Solid(Color32),
    /// A gradient.
    Gradient(Gradient),
}

impl From<Color32> for Fill {
    fn from(c: Color32) -> Self {
        Self::Solid(c)
    }
}

impl From<Gradient> for Fill {
    fn from(g: Gradient) -> Self {
        Self::Gradient(g)
    }
}

impl Fill {
    /// The same fill with every color passed through `f`.
    pub(crate) fn map(&self, f: impl Fn(Color32) -> Color32) -> Self {
        match self {
            Self::Solid(c) => Self::Solid(f(*c)),
            Self::Gradient(g) => Self::Gradient(Gradient {
                shape: g.shape,
                stops: g.stops.iter().map(|(t, c)| (*t, f(*c))).collect(),
            }),
        }
    }
}

// ---------------------------------------------------------------------------------------- textures

/// Passes a texture may sit unused before it is dropped.
const KEEP_PASSES: u64 = 600;

#[derive(Default)]
struct Cache {
    textures: HashMap<u64, (TextureHandle, u64)>,
    /// Drawings that change, by place: what is drawn, its texture, and the last pass that used it.
    live: HashMap<Id, (u64, TextureHandle, u64)>,
}

fn cache(ctx: &Context) -> Arc<Mutex<Cache>> {
    ctx.data_mut(|d| Arc::clone(d.get_temp_mut_or_default(Id::unique("lucid-ui-kit-textures"))))
}

fn hash_of(key: impl Hash) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// The texture for `key`, made by `make` on first use.
/// ponytail: one texture per distinct shape means one draw call each; pack them into an atlas if a
/// screen with hundreds of shadowed rows shows up in a profile.
fn texture(ctx: &Context, key: impl Hash, make: impl FnOnce() -> ColorImage) -> TextureHandle {
    let cache = cache(ctx);
    let key = hash_of(key);
    let pass = ctx.cumulative_pass_nr();
    let mut cache = cache
        .lock()
        .expect("a painter panicked while making a texture");
    if let Some((tex, used)) = cache.textures.get_mut(&key) {
        *used = pass;
        return tex.clone();
    }
    cache
        .textures
        .retain(|_, (_, used)| *used + KEEP_PASSES >= pass);
    let tex = ctx.load_texture("lucid-ui-kit", make(), TextureOptions::LINEAR);
    cache.textures.insert(key, (tex.clone(), pass));
    tex
}

const FULL_UV: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1.0, 1.0),
};

/// Fills `rect`, rounded by `radius` (egui clamps it to half the box), with `fill`.
pub fn fill_rect(painter: &Painter, rect: Rect, radius: impl Into<CornerRadius>, fill: &Fill) {
    painter.add(fill_shape(painter, rect, radius.into(), fill, 1.0));
}

/// The shape [`fill_rect`] paints, at `opacity`.
pub(crate) fn fill_shape(
    painter: &Painter,
    rect: Rect,
    radius: CornerRadius,
    fill: &Fill,
    opacity: f32,
) -> Shape {
    if !rect.is_positive() || !painter.is_visible() {
        return Shape::Noop;
    }
    match fill {
        Fill::Solid(Color32::TRANSPARENT) => Shape::Noop,
        Fill::Solid(c) => Shape::rect_filled(rect, radius, c.gamma_multiply(opacity)),
        Fill::Gradient(g) => {
            let tex = gradient_texture(painter.ctx(), g, rect.size());
            let uv = Rect::from_min_max(GRADIENT_INSET, pos2(1.0, 1.0) - GRADIENT_INSET.to_vec2());
            let tint = Color32::WHITE.gamma_multiply(opacity);
            if rect.size().min_elem() < THIN {
                let mut mesh = egui::Mesh::with_texture(tex.id());
                mesh.add_rect_with_uv(rect, uv, tint);
                return mesh.into();
            }
            egui::epaint::RectShape::filled(rect, radius, tint)
                .with_texture(tex.id(), uv)
                .into()
        }
    }
}

/// egui tessellates a box about this thin as a plain line, which drops its texture.
const THIN: f32 = 3.0;
const GRADIENT_SIDE: usize = 64;
/// Half a texel: the box's edges land on the centers of the outer texels.
const GRADIENT_INSET: Pos2 = pos2(0.5 / 64.0, 0.5 / 64.0);

fn gradient_texture(ctx: &Context, g: &Gradient, size: Vec2) -> TextureHandle {
    let shape = match g.shape {
        GradientShape::Linear { deg } => [deg, 0.0, 0.0, 0.0, 0.0],
        GradientShape::Radial { size, center } => {
            let (kind, s) = match size {
                RadialSize::Px(v) => (1.0, v),
                RadialSize::Share(v) => (2.0, v),
                RadialSize::FarthestCorner => (3.0, Vec2::ZERO),
            };
            [kind, s.x, s.y, center.x, center.y]
        }
    };
    let box_size = if g.is_shape_free() {
        Vec2::splat(1.0)
    } else {
        size.round()
    };
    let key = (
        "gradient",
        shape.map(f32::to_bits),
        box_size.x.to_bits(),
        box_size.y.to_bits(),
        g.stops
            .iter()
            .map(|(t, c)| (t.to_bits(), *c))
            .collect::<Vec<_>>(),
    );
    texture(ctx, key, || {
        let last = to_f32(GRADIENT_SIDE - 1);
        let mut pixels = Vec::with_capacity(GRADIENT_SIDE * GRADIENT_SIDE);
        for y in 0..GRADIENT_SIDE {
            for x in 0..GRADIENT_SIDE {
                let p = vec2(to_f32(x), to_f32(y)) / last * box_size;
                pixels.push(g.color_at(g.t_at(p, box_size)));
            }
        }
        ColorImage::new([GRADIENT_SIDE, GRADIENT_SIDE], pixels)
    })
}

/// Paints a `box-shadow` list around (or inside) `rect`, which is rounded by `radius`. As in CSS an outer
/// shadow never shows under the box, and the first entry paints on top. For inset shadows pass the
/// padding box: the rect inside the border.
pub fn box_shadows<'a>(
    painter: &Painter,
    rect: Rect,
    radius: f32,
    shadows: impl DoubleEndedIterator<Item = &'a BoxShadow>,
) {
    for s in shadows.rev() {
        painter.add(shadow_shape(painter, rect, radius, s, 1.0));
    }
}

/// The shape of one [`box_shadows`] entry, at `opacity`.
pub(crate) fn shadow_shape(
    painter: &Painter,
    rect: Rect,
    radius: f32,
    s: &BoxShadow,
    opacity: f32,
) -> Shape {
    let reach = 1.5 * s.blur + s.spread.abs() + s.offset.abs().max_elem() + 2.0;
    if s.color.a() == 0 || !rect.is_positive() || !painter.is_visible() {
        return Shape::Noop;
    }
    if !painter.clip_rect().intersects(rect.expand(reach)) {
        return Shape::Noop;
    }
    let ppp = painter.pixels_per_point();
    let rect = Rect::from_min_max(
        (rect.min.to_vec2() * ppp).round().to_pos2(),
        (rect.max.to_vec2() * ppp).round().to_pos2(),
    );
    let radius = (radius * ppp).min(rect.size().min_elem() / 2.0);
    let edge = (reach * ppp).ceil();
    // Past `core` px from an edge the shadow no longer changes along that edge, so the texture keeps
    // one texel of the middle and the mesh stretches it.
    let core = (radius + edge).ceil();
    let side = |len: f32| {
        if len > 2.0 * core + 2.0 {
            (2.0 * core + 1.0, true)
        } else {
            (len, false)
        }
    };
    let ((tex_w, stretch_x), (tex_h, stretch_y)) = (side(rect.width()), side(rect.height()));
    let shape = ShadowPx {
        size: vec2(tex_w, tex_h),
        radius,
        edge,
        offset: s.offset * ppp,
        blur: s.blur * ppp,
        spread: s.spread * ppp,
        inset: s.inset,
    };
    let tex = texture(painter.ctx(), shape.key(), || shape.image());

    // (screen, texture) coordinates of the cuts along one axis, in px.
    let cuts = |from: f32, to: f32, tex_len: f32, stretch: bool| -> Vec<(f32, f32)> {
        let end = tex_len + 2.0 * edge;
        if stretch {
            let mid = edge + core + 0.5;
            vec![
                (from - edge, 0.0),
                (from + core + 0.5, mid),
                (to - core - 0.5, mid),
                (to + edge, end),
            ]
        } else {
            vec![(from - edge, 0.0), (to + edge, end)]
        }
    };
    let xs = cuts(rect.left(), rect.right(), tex_w, stretch_x);
    let ys = cuts(rect.top(), rect.bottom(), tex_h, stretch_y);
    let full = vec2(tex_w, tex_h) + Vec2::splat(2.0 * edge);
    let mut mesh = Mesh::with_texture(tex.id());
    for wy in ys.windows(2) {
        for wx in xs.windows(2) {
            mesh.add_rect_with_uv(
                Rect::from_min_max(pos2(wx[0].0, wy[0].0) / ppp, pos2(wx[1].0, wy[1].0) / ppp),
                Rect::from_min_max(
                    pos2(wx[0].1 / full.x, wy[0].1 / full.y),
                    pos2(wx[1].1 / full.x, wy[1].1 / full.y),
                ),
                s.color.gamma_multiply(opacity),
            );
        }
    }
    Shape::mesh(mesh)
}

/// A shadow's texture, in physical px: the box is `size`, with `edge` px of room around it.
#[derive(Clone, Copy)]
struct ShadowPx {
    size: Vec2,
    radius: f32,
    edge: f32,
    offset: Vec2,
    blur: f32,
    spread: f32,
    inset: bool,
}

impl ShadowPx {
    fn key(&self) -> impl Hash + use<> {
        (
            "shadow",
            [
                self.size.x,
                self.size.y,
                self.radius,
                self.offset.x,
                self.offset.y,
                self.blur,
                self.spread,
            ]
            .map(f32::to_bits),
            self.inset,
        )
    }

    /// White, with the shadow's strength as alpha.
    fn image(&self) -> ColorImage {
        let (w, h) = (
            to_px(self.size.x + 2.0 * self.edge),
            to_px(self.size.y + 2.0 * self.edge),
        );
        let own = Rect::from_min_size(pos2(self.edge, self.edge), self.size);
        let grow = if self.inset {
            -self.spread
        } else {
            self.spread
        };
        let caster = own.expand(grow).translate(self.offset);
        let caster_radius = if self.radius > 0.0 {
            (self.radius + grow).max(0.0)
        } else {
            0.0
        };
        let mut field = coverage(w, h, caster, caster_radius);
        gaussian(&mut field, w, h, self.blur / 2.0);
        let hole = coverage(w, h, own, self.radius);
        let pixels = field
            .iter()
            .zip(&hole)
            .map(|(cast, own)| {
                let a = if self.inset {
                    own * (1.0 - cast)
                } else {
                    cast * (1.0 - own)
                };
                Color32::from_white_alpha(to_u8(a * 255.0))
            })
            .collect();
        ColorImage::new([w, h], pixels)
    }
}

/// How much of each pixel of a `w` by `h` image the rounded `rect` covers.
fn coverage(w: usize, h: usize, rect: Rect, radius: f32) -> Vec<f32> {
    let mut out = vec![0.0; w * h];
    if !rect.is_positive() {
        return out;
    }
    let radius = radius.min(rect.size().min_elem() / 2.0);
    let half = rect.size() / 2.0 - Vec2::splat(radius);
    let mut cells = out.iter_mut();
    for y in 0..h {
        for x in 0..w {
            let d = (pos2(to_f32(x) + 0.5, to_f32(y) + 0.5) - rect.center()).abs() - half;
            let outside = d.max(Vec2::ZERO).length() + d.max_elem().min(0.0) - radius;
            if let Some(cell) = cells.next() {
                *cell = (0.5 - outside).clamp(0.0, 1.0);
            }
        }
    }
    out
}

/// Three box blurs, which the CSS filter spec accepts for a Gaussian of deviation `sigma`.
fn gaussian(field: &mut [f32], w: usize, h: usize, sigma: f32) {
    if sigma <= 0.0 {
        return;
    }
    // One odd window with the Gaussian's variance over three passes: n^2 = 4 sigma^2 + 1.
    let reach = to_px(((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).max(1);
    let mut line = Vec::with_capacity(w.max(h));
    for _ in 0..3 {
        for y in 0..h {
            box_blur(field, y * w, 1, w, reach, &mut line);
        }
        for x in 0..w {
            box_blur(field, x, w, h, reach, &mut line);
        }
    }
}

/// Averages each of the `n` cells from `start`, `step` apart, with `reach` neighbours on both sides.
fn box_blur(
    field: &mut [f32],
    start: usize,
    step: usize,
    n: usize,
    reach: usize,
    line: &mut Vec<f32>,
) {
    line.clear();
    line.extend((0..n).map(|i| field[start + i * step]));
    let window = to_f32(2 * reach + 1);
    let mut sum: f32 = line.iter().take(reach).sum();
    for i in 0..n {
        sum += line.get(i + reach).copied().unwrap_or(0.0);
        field[start + i * step] = sum / window;
        if i >= reach {
            sum -= line[i - reach];
        }
    }
}

/// A straight line along the top of `rect`, as thick as `rect` is high and, like a CSS border, a whole
/// number of screen pixels (at least one), so it stays sharp at any scale.
pub fn hairline(painter: &Painter, rect: Rect, color: Color32) {
    let ppp = painter.pixels_per_point();
    let thick = (rect.height() * ppp + 0.01).floor().max(1.0) / ppp;
    let top = (rect.top() * ppp).round() / ppp;
    let line = Rect::from_min_size(
        egui::pos2(rect.left(), top),
        egui::vec2(rect.width(), thick),
    );
    painter.rect_filled(line, 0.0, color);
}

// ------------------------------------------------------------------------------------------- icons

/// Draws the `icons.ts` glyph `name` in the square `rect` with `color` as its `currentColor`. An unknown
/// name draws the `info` glyph, as in the original.
pub fn paint_icon(painter: &Painter, rect: Rect, name: &str, color: Color32) {
    svg(
        painter,
        rect,
        icons::icon_body(name),
        &|| icons::icon(name, 24, ""),
        0.0,
        color,
    );
}

/// The CSS `drop-shadow(0 0 <blur>px color)` glow of a glyph; draw it before [`paint_icon`].
pub fn paint_icon_glow(painter: &Painter, rect: Rect, name: &str, blur: f32, color: Color32) {
    svg(
        painter,
        rect,
        icons::icon_body(name),
        &|| icons::icon(name, 24, ""),
        blur,
        color,
    );
}

/// Draws a whole `<svg>` whose color is `currentColor` (such as [`icons::PI_MARK`]) in `rect`.
pub fn paint_svg(painter: &Painter, rect: Rect, markup: &'static str, color: Color32) {
    svg(painter, rect, markup, &|| markup.to_owned(), 0.0, color);
}

/// The CSS `drop-shadow(0 0 <blur>px color)` glow of a whole `<svg>`; draw it before [`paint_svg`].
pub fn paint_svg_glow(
    painter: &Painter,
    rect: Rect,
    markup: &'static str,
    blur: f32,
    color: Color32,
) {
    svg(painter, rect, markup, &|| markup.to_owned(), blur, color);
}

fn svg(
    painter: &Painter,
    rect: Rect,
    key: &'static str,
    markup: &dyn Fn() -> String,
    blur: f32,
    color: Color32,
) {
    if !rect.is_positive() || !painter.is_visible() || !painter.clip_rect().intersects(rect) {
        return;
    }
    let ppp = painter.pixels_per_point();
    let (w, h) = (to_px(rect.width() * ppp), to_px(rect.height() * ppp));
    // CSS `drop-shadow` takes the deviation itself, not twice it as `box-shadow` does.
    let edge = to_px((3.0 * blur * ppp).ceil());
    let tex = texture(painter.ctx(), ("icon", key, w, h, blur.to_bits()), || {
        let glyph = rasterize(&markup(), w, h);
        if edge == 0 {
            glyph
        } else {
            glow(&glyph, edge, blur * ppp)
        }
    });
    let min = (rect.min.to_vec2() * ppp).round() / ppp;
    let size = vec2(to_f32(w + 2 * edge), to_f32(h + 2 * edge)) / ppp;
    let at = Rect::from_min_size(min.to_pos2() - Vec2::splat(to_f32(edge) / ppp), size);
    painter.image(tex.id(), at, FULL_UV, color);
}

/// Draws a whole `<svg>` in its own colors that changes over time, such as a figure in motion, in `rect`. `id`
/// names the place it is drawn in, which keeps one texture; `markup` is called only when `key` or the size is
/// another one than at the last call.
pub fn paint_svg_live(
    painter: &Painter,
    id: Id,
    rect: Rect,
    key: impl Hash,
    markup: impl FnOnce() -> String,
) {
    if !rect.is_positive() || !painter.is_visible() || !painter.clip_rect().intersects(rect) {
        return;
    }
    let ctx = painter.ctx();
    let ppp = painter.pixels_per_point();
    let (w, h) = (to_px(rect.width() * ppp), to_px(rect.height() * ppp));
    let key = hash_of((key, w, h));
    let pass = ctx.cumulative_pass_nr();
    let cache = cache(ctx);
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let tex = if let Some((drawn, tex, used)) = cache.live.get_mut(&id) {
        *used = pass;
        if *drawn != key {
            *drawn = key;
            tex.set(rasterize(&markup(), w, h), TextureOptions::LINEAR);
        }
        tex.id()
    } else {
        cache
            .live
            .retain(|_, (_, _, used)| *used + KEEP_PASSES >= pass);
        let img = rasterize(&markup(), w, h);
        let tex = ctx.load_texture("lucid-ui-kit-live", img, TextureOptions::LINEAR);
        let drawn = tex.id();
        cache.live.insert(id, (key, tex, pass));
        drawn
    };
    drop(cache);
    let size = vec2(to_f32(w), to_f32(h)) / ppp;
    let min = ((rect.center() - size / 2.0).to_vec2() * ppp).round() / ppp;
    let at = Rect::from_min_size(min.to_pos2(), size);
    painter.image(tex, at, FULL_UV, Color32::WHITE);
}

/// Whether `markup` parses and draws anything: bad markup draws nothing without a word.
pub fn svg_draws(markup: &str) -> bool {
    rasterize(markup, 48, 48)
        .pixels()
        .iter()
        .any(|p| p.a() > 100)
}

/// A light that runs around the border of a rounded `rect` (`conic-gradient(from <deg>)` behind a border mask):
/// `light` along one turn, `width` thick, starting `deg` clockwise from the top.
pub fn ring_light(
    painter: &Painter,
    rect: Rect,
    radius: f32,
    width: f32,
    deg: f32,
    light: &Gradient,
) {
    let mut path = Vec::new();
    let border = egui::epaint::RoundedRect::new(rect.shrink(width / 2.0), radius);
    egui::epaint::tessellator::path::rounded_rectangle(&mut path, border);
    path.extend(path.first().copied());
    let c = rect.center();
    for side in path.windows(2) {
        let (a, b) = (side[0], side[1]);
        // Straight sides are one long step: cut into pieces short enough for the light to fade along them.
        let steps = to_px((b - a).length() / 3.0).max(1);
        for i in 0..steps {
            let at = |k: usize| a + (b - a) * (to_f32(k) / to_f32(steps));
            let (from, to) = (at(i), at(i + 1));
            let v = from + (to - from) / 2.0 - c;
            let turn = (v.x.atan2(-v.y).to_degrees() - deg).rem_euclid(360.0) / 360.0;
            let color = light.color_at(turn);
            if color.a() > 0 {
                painter.line_segment([from, to], egui::Stroke::new(width, color));
            }
        }
    }
}

fn rasterize(markup: &str, w: usize, h: usize) -> ColorImage {
    let mut white = markup.replace("currentColor", "#fff");
    // A second `xmlns` is a duplicate attribute, and the markup then draws nothing.
    if !white.contains("xmlns=") {
        white = white.replacen("<svg ", "<svg xmlns=\"http://www.w3.org/2000/svg\" ", 1);
    }
    let hint = SizeHint::Size {
        width: u32::try_from(w).unwrap_or(1),
        height: u32::try_from(h).unwrap_or(1),
        maintain_aspect_ratio: false,
    };
    // Every glyph of the icon table is parsed in a test; bad markup draws nothing.
    #[expect(
        clippy::default_trait_access,
        reason = "the type is resvg's, which is not a dependency of this crate"
    )]
    let options = Default::default();
    egui_extras::image::load_svg_bytes_with_size(white.as_bytes(), hint, &options)
        .unwrap_or_else(|_| ColorImage::filled([w.max(1), h.max(1)], Color32::TRANSPARENT))
}

fn glow(glyph: &ColorImage, edge: usize, sigma: f32) -> ColorImage {
    let [gw, gh] = glyph.resolution();
    let (w, h) = (gw + 2 * edge, gh + 2 * edge);
    let mut field = vec![0.0; w * h];
    for (y, row) in glyph.pixels().chunks(gw.max(1)).enumerate() {
        for (x, c) in row.iter().enumerate() {
            field[(y + edge) * w + x + edge] = f32::from(c.a());
        }
    }
    gaussian(&mut field, w, h, sigma);
    let pixels = field
        .iter()
        .map(|a| Color32::from_white_alpha(to_u8(*a)))
        .collect();
    ColorImage::new([w, h], pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn a_blurred_edge_follows_the_css_gaussian() {
        // `0 0 20px`: a Gaussian of deviation 10 across a long straight edge.
        let (w, h) = (200, 41);
        let mut f = coverage(
            w,
            h,
            Rect::from_min_max(pos2(100.0, -500.0), pos2(900.0, 500.0)),
            0.0,
        );
        // Rows past the box's own blur reach stay uniform.
        gaussian(&mut f, w, h, 10.0);
        let mid = &f[20 * w..21 * w];
        let peak = mid[199 - 40];
        for (x, want) in [(89, 0.1587), (99, 0.5), (109, 0.8413)] {
            // Normalize the vertical loss the short test image causes.
            assert!(
                close(mid[x] / peak, want, 0.04),
                "x {x}: {} vs {want}",
                mid[x] / peak
            );
        }
    }

    #[test]
    fn an_outer_shadow_never_shows_under_its_box() {
        let px = ShadowPx {
            size: vec2(40.0, 24.0),
            radius: 6.0,
            edge: 20.0,
            offset: vec2(0.0, 2.0),
            blur: 6.0,
            spread: 0.0,
            inset: false,
        };
        let img = px.image();
        assert_eq!(img.resolution(), [80, 64]);
        assert_eq!(img[(40, 32)].a(), 0, "center of the box");
        assert!(img[(40, 45)].a() > 60, "just below the box");
        let inset = ShadowPx { inset: true, ..px }.image();
        assert_eq!(inset[(40, 45)].a(), 0, "an inset shadow stays inside");
        assert!(inset[(40, 20)].a() > 60, "and starts at the top edge");
    }

    #[test]
    fn linear_gradient_angles_follow_css() {
        let g = Gradient::linear(180.0, Color32::BLACK, Color32::WHITE);
        let size = vec2(100.0, 50.0);
        assert!(close(g.t_at(vec2(30.0, 0.0), size), 0.0, 1e-4));
        assert!(close(g.t_at(vec2(30.0, 50.0), size), 1.0, 1e-4));
        // 135deg starts exactly in the top left corner and ends in the bottom right one.
        let g = Gradient::linear(135.0, Color32::BLACK, Color32::WHITE);
        assert!(close(g.t_at(Vec2::ZERO, size), 0.0, 1e-4));
        assert!(close(g.t_at(size, size), 1.0, 1e-4));
    }

    #[test]
    fn every_icon_rasterizes_to_visible_pixels() {
        for name in icons::icon_names() {
            let img = rasterize(&icons::icon(name, 24, ""), 24, 24);
            assert!(
                img.pixels().iter().any(|p| p.a() > 100),
                "{name} drew nothing"
            );
        }
        let pi = rasterize(icons::PI_MARK, 16, 16);
        assert!(
            pi.pixels().iter().any(|p| p.a() > 100),
            "PI_MARK drew nothing"
        );
        let own = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="#fff"/></svg>"##;
        let img = rasterize(own, 24, 24);
        assert!(
            img.pixels().iter().any(|p| p.a() > 100),
            "markup with its own xmlns drew nothing"
        );
    }
}
