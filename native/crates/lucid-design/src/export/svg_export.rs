// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `Doc` to static or CSS-animated SVG (`svg_export.ts`).
//!
//! Built for hostile input:
//! - no user or model string reaches an attribute except through [`escape`]; layer names are not written
//!   at all, ids are re-validated and prefixed, colors re-normalized, numbers re-formatted;
//! - text content is escaped and split into `<tspan>` runs before every `:` and `(`, so even a scanner
//!   that strips whitespace never sees `javascript:` or `url(` in prose;
//! - raster layers appear only as `<image href="data:image/png;base64,...">` when the caller returns a
//!   well-formed PNG data URL, never an external reference;
//! - animation is CSS `@keyframes` (transform and opacity only, generated names) in one `<style>`; no
//!   SMIL, no script, no `url()`;
//! - the finished document must pass [`svg_safety_check`] or nothing is returned.
//!
//! Masks are not exported (their pixels are not in the document); hidden layers are omitted.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::{ExportError, invalid};
use crate::anim::{LayerState, frame_times, layer_matrix, layer_state_at};
use crate::color::normalize_color;
use crate::geom::js_max;
use crate::geom::path::{format_path_number, serialize_path};
use crate::jsnum::js_round;
use crate::limits::{MAX_LAYERS, MAX_SHAPES, MAX_TEXT};
use crate::svg_check::svg_safety_check;
use crate::types::{BlendMode, Doc, FontFamily, Layer, LayerData, ShapeKind, VPaint, VShape};
use crate::util::{clean_text, is_valid_id};

const MAX_DEPTH: usize = 32;
const MAX_MAGNITUDE: f64 = 1e9;
const DEFAULT_PRECISION: u32 = 3;
const DEFAULT_PREFIX: &str = "lc-";
const PNG_DATA_PREFIX: &str = "data:image/png;base64,";

/// How [`export_svg`] writes the document.
#[derive(Debug, Clone, Copy, Default)]
pub struct SvgOptions<'a> {
    /// Write the timeline as CSS keyframes.
    pub animate: bool,
    /// Decimal places for coordinates, capped at 6. Default 3.
    pub precision: Option<u32>,
    /// Prefix of emitted ids and classes: a letter and up to 15 of `[A-Za-z0-9_-]`. Anything else, or
    /// none, gives `lc-`.
    pub id_prefix: Option<&'a str>,
}

/// The five XML entities.
fn entity(c: char) -> Option<&'static str> {
    match c {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '"' => Some("&quot;"),
        '\'' => Some("&apos;"),
        _ => None,
    }
}

fn escape_into(c: char, out: &mut String) {
    match entity(c) {
        Some(e) => out.push_str(e),
        None => out.push(c),
    }
}

/// Text made safe for an attribute or element body.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    s.chars().for_each(|c| escape_into(c, &mut out));
    out
}

/// A number with at most `precision` decimals, clamped to ±1e9; 0 when not finite.
fn fmt(v: f64, precision: u32) -> String {
    if !v.is_finite() {
        return "0".to_owned();
    }
    let factor = f64::from(10_u32.pow(precision));
    let rounded = js_round(v.clamp(-MAX_MAGNITUDE, MAX_MAGNITUDE) * factor) / factor;
    format_path_number(rounded, usize::try_from(precision).expect("at most 6"))
}

/// The href only when it is a syntactically clean base64 PNG data URL.
fn safe_png_href(href: &str) -> Option<&str> {
    let data = href.strip_prefix(PNG_DATA_PREFIX)?;
    let clean = !data.is_empty()
        && data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    clean.then_some(href)
}

/// Escaped prose, broken into tspans before `:` and `(`.
fn text_content(s: &str) -> String {
    let mut out = String::from("<tspan>");
    for c in clean_text(s, MAX_TEXT).chars() {
        if c == ':' || c == '(' {
            out.push_str("</tspan><tspan>");
        }
        escape_into(c, &mut out);
    }
    out.push_str("</tspan>");
    out
}

/// ` fill="#rrggbb"` (and `-opacity` for an alpha), or ` fill="none"` for no or an unreadable color.
fn color_attrs(out: &mut String, name: &str, value: Option<&str>) {
    let color = value.and_then(normalize_color);
    let written = match color.as_deref() {
        None => write!(out, " {name}=\"none\""),
        // A normalized color is ASCII: `#rrggbb` or `#rrggbbaa`.
        Some(c) => match c.split_at_checked(7) {
            Some((rgb, alpha)) if !alpha.is_empty() => {
                let alpha = u8::from_str_radix(alpha, 16).expect("two hex digits");
                let opacity = fmt(f64::from(alpha) / 255.0, 4);
                write!(out, " {name}=\"{rgb}\" {name}-opacity=\"{opacity}\"")
            }
            _ => write!(out, " {name}=\"{c}\""),
        },
    };
    written.expect("writing to a String");
}

fn matrix_attr(m: &[f64; 6], precision: u32) -> String {
    let values = m.map(|v| fmt(v, precision.max(6)));
    format!("matrix({})", values.join(" "))
}

const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// The paint attributes, each with a leading space.
fn paint_attrs(paint: &VPaint, p: u32) -> String {
    let mut out = String::new();
    color_attrs(&mut out, "fill", paint.fill.as_deref());
    color_attrs(&mut out, "stroke", paint.stroke.as_deref());
    if paint.stroke.is_some() {
        let width = fmt(paint.stroke_width, p);
        write!(out, " stroke-width=\"{width}\"").expect("writing to a String");
        if let Some(cap) = paint.line_cap {
            write!(out, " stroke-linecap=\"{}\"", cap.as_str()).expect("writing to a String");
        }
        if let Some(join) = paint.line_join {
            write!(out, " stroke-linejoin=\"{}\"", join.as_str()).expect("writing to a String");
        }
    }
    if paint.opacity.is_finite() && paint.opacity < 1.0 {
        let opacity = fmt(paint.opacity.max(0.0), 4);
        write!(out, " opacity=\"{opacity}\"").expect("writing to a String");
    }
    out
}

#[expect(
    clippy::many_single_char_names,
    reason = "shape, precision and the SVG geometry names"
)]
fn shape_markup(s: &VShape, p: u32) -> Option<String> {
    let mut extra = paint_attrs(&s.paint, p);
    if let Some(t) = &s.transform
        && t.iter().all(|v| v.is_finite())
        && *t != IDENTITY
    {
        write!(extra, " transform=\"{}\"", matrix_attr(t, p)).expect("writing to a String");
    }
    let n = |v| fmt(v, p);
    match (s.kind, &s.d, s.rect, &s.text) {
        (ShapeKind::Path, Some(d), ..) if !d.is_empty() => {
            let precision = usize::try_from(p).expect("at most 6");
            let d = serialize_path(d, precision);
            (!d.is_empty()).then(|| format!("<path d=\"{}\"{extra}/>", escape(&d)))
        }
        (ShapeKind::Rect | ShapeKind::Ellipse, _, Some(r), _) => {
            let (x, y) = (r.x, r.y);
            let (w, h) = (js_max(0.0, r.w), js_max(0.0, r.h));
            Some(if s.kind == ShapeKind::Rect {
                let rx =
                    s.rx.filter(|rx| rx.is_finite() && *rx > 0.0)
                        .map_or_else(String::new, |rx| format!(" rx=\"{}\"", n(rx)));
                format!(
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{rx}{extra}/>",
                    n(x),
                    n(y),
                    n(w),
                    n(h)
                )
            } else {
                format!(
                    "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"{extra}/>",
                    n(x + w / 2.0),
                    n(y + h / 2.0),
                    n(w / 2.0),
                    n(h / 2.0)
                )
            })
        }
        (ShapeKind::Text, _, rect, Some(text)) => {
            let family = match text.family {
                FontFamily::SansSerif => "sans-serif",
                FontFamily::Serif => "serif",
                FontFamily::Monospace => "monospace",
            };
            Some(format!(
                "<text x=\"{}\" y=\"{}\" font-size=\"{}\" font-family=\"{family}\"{extra}>{}</text>",
                n(rect.map_or(0.0, |r| r.x)),
                n(rect.map_or(0.0, |r| r.y)),
                n(text.size),
                text_content(&text.content)
            ))
        }
        _ => None,
    }
}

/// A CSS transform equal to the layer matrix: `translate(x+ax, y+ay) rotate(r) scale(s)
/// translate(-ax, -ay)`. Every keyframe uses the same function list, so CSS interpolates each linearly.
fn css_transform(l: &Layer, s: &LayerState, p: u32) -> String {
    format!(
        "translate({}px,{}px) rotate({}deg) scale({}) translate({}px,{}px)",
        fmt(s.x + l.anchor_x, p),
        fmt(s.y + l.anchor_y, p),
        fmt(s.rotation, 4),
        fmt(s.scale, 5),
        fmt(-l.anchor_x, p),
        fmt(-l.anchor_y, p)
    )
}

#[derive(Clone, Copy)]
struct Sample {
    percent: f64,
    state: LayerState,
}

fn channels(s: &LayerState) -> [f64; 5] {
    [s.x, s.y, s.scale, s.rotation, s.opacity]
}

/// Drops interior samples on the straight line between their kept neighbors: linear timing reproduces
/// them.
fn simplify(samples: &[Sample]) -> Vec<Sample> {
    let [first, .., last] = samples else {
        return samples.to_vec();
    };
    let mut out = vec![*first];
    for pair in samples[1..].windows(2) {
        let (a, b, c) = (out[out.len() - 1], pair[0], pair[1]);
        let f = (b.percent - a.percent) / (c.percent - a.percent);
        let on_line = channels(&a.state)
            .into_iter()
            .zip(channels(&b.state))
            .zip(channels(&c.state))
            .all(|((a, b), c)| (a + (c - a) * f - b).abs() <= 1e-4 * b.abs().max(1.0));
        if !on_line {
            out.push(b);
        }
    }
    out.push(*last);
    out
}

/// The `@keyframes` rules and the class of each animated layer.
fn keyframes<'d>(
    doc: &'d Doc,
    prefix: &str,
    p: u32,
) -> (std::collections::HashMap<&'d str, String>, String) {
    let timeline = &doc.timeline;
    let duration = timeline.duration_ms;
    let mut classes = std::collections::HashMap::new();
    let mut css = String::new();
    if !duration.is_finite() || duration <= 0.0 {
        return (classes, css);
    }
    let times = frame_times(timeline);
    let mut ids: Vec<&'d str> = Vec::new();
    for track in &timeline.tracks {
        let id = track.layer_id.as_str();
        if !track.keys.is_empty()
            && is_valid_id(id)
            && doc.layers.contains_key(id)
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    let end = (duration - 1e-3).max(0.0);
    for (n, id) in ids.into_iter().take(MAX_LAYERS).enumerate() {
        let layer = &doc.layers[id];
        let (class, name) = (format!("{prefix}a{n}"), format!("{prefix}k{n}"));
        let mut samples: Vec<Sample> = times
            .iter()
            .map(|&t| Sample {
                percent: t / duration * 100.0,
                state: layer_state_at(doc, id, t),
            })
            .collect();
        samples.push(Sample {
            percent: 100.0,
            state: layer_state_at(doc, id, end),
        });
        write!(css, "@keyframes {name}{{").expect("writing to a String");
        for Sample { percent, state } in simplify(&samples) {
            write!(
                css,
                "{}%{{transform:{};opacity:{}}}",
                fmt(percent, 4),
                css_transform(layer, &state, p),
                fmt(state.opacity, 4)
            )
            .expect("writing to a String");
        }
        let seconds = fmt(duration / 1000.0, 3);
        let count = if timeline.looping { "infinite" } else { "1" };
        write!(
            css,
            "}}.{class}{{animation:{name} {seconds}s linear {count} both}}"
        )
        .expect("writing to a String");
        classes.insert(id, class);
    }
    (classes, css)
}

struct Writer<'d, F> {
    doc: &'d Doc,
    raster_href: F,
    prefix: &'d str,
    precision: u32,
    classes: std::collections::HashMap<&'d str, String>,
    visited: HashSet<&'d str>,
    out: String,
}

impl<'d, F: FnMut(&str) -> Option<String>> Writer<'d, F> {
    fn layer(&mut self, id: &'d str, depth: usize) {
        let doc = self.doc;
        if depth > MAX_DEPTH || self.visited.contains(id) || !is_valid_id(id) {
            return;
        }
        let Some(layer) = doc.layers.get(id) else {
            return;
        };
        self.visited.insert(id);
        if !layer.visible {
            return;
        }
        let p = self.precision;
        write!(self.out, "<g id=\"{}{id}\"", self.prefix).expect("writing to a String");
        if let Some(class) = self.classes.get(id) {
            write!(self.out, " class=\"{class}\"").expect("writing to a String");
        } else {
            let m = layer_matrix(layer, None);
            if m.iter().all(|v| v.is_finite()) && m != IDENTITY {
                let matrix = matrix_attr(&m, p);
                write!(self.out, " transform=\"{matrix}\"").expect("writing to a String");
            }
            if layer.opacity.is_finite() && layer.opacity < 1.0 {
                let opacity = fmt(layer.opacity.max(0.0), 4);
                write!(self.out, " opacity=\"{opacity}\"").expect("writing to a String");
            }
        }
        if layer.blend != BlendMode::Normal {
            let mode = layer.blend.as_str();
            write!(self.out, " style=\"mix-blend-mode:{mode}\"").expect("writing to a String");
        }
        self.out.push('>');
        match &layer.data {
            LayerData::Raster { width, height } => {
                if let Some(href) = (self.raster_href)(id)
                    && let Some(href) = safe_png_href(&href)
                {
                    write!(
                        self.out,
                        "<image width=\"{width}\" height=\"{height}\" preserveAspectRatio=\"none\" href=\"{href}\"/>"
                    )
                    .expect("writing to a String");
                }
            }
            LayerData::Vector { shapes } => {
                for shape in shapes.iter().take(MAX_SHAPES) {
                    if let Some(markup) = shape_markup(shape, p) {
                        self.out.push_str(&markup);
                    }
                }
            }
            LayerData::Group { children } => {
                for child in children {
                    self.layer(child, depth + 1);
                }
            }
        }
        self.out.push_str("</g>");
    }
}

fn prefix_of(asked: Option<&str>) -> &str {
    let valid = |p: &&str| {
        (1..=16).contains(&p.len())
            && p.starts_with(|c: char| c.is_ascii_alphabetic())
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    asked.filter(valid).unwrap_or(DEFAULT_PREFIX)
}

/// Serializes the document as SVG. `raster_href` returns a `data:image/png;base64,` URL for a raster
/// layer, or `None` to leave its pixels out.
///
/// # Errors
/// Only when the result would fail [`svg_safety_check`] (a guard against a bug here, and the size cap).
///
/// # Panics
/// Never: writing to a `String` cannot fail and the precision is at most 6.
pub fn export_svg(
    doc: &Doc,
    raster_href: impl FnMut(&str) -> Option<String>,
    opts: SvgOptions<'_>,
) -> Result<String, ExportError> {
    let precision = opts.precision.map_or(DEFAULT_PRECISION, |p| p.min(6));
    let prefix = prefix_of(opts.id_prefix);
    let (w, h) = (doc.width.max(1), doc.height.max(1));
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">"
    );
    // Animated layers get a generated class; their transform and opacity then come only from CSS.
    let (classes, css) = if opts.animate {
        keyframes(doc, prefix, precision)
    } else {
        Default::default()
    };
    if !css.is_empty() {
        write!(out, "<style>{css}</style>").expect("writing to a String");
    }
    if let Some(background) = doc.background.as_deref().and_then(normalize_color) {
        write!(out, "<rect width=\"{w}\" height=\"{h}\"").expect("writing to a String");
        color_attrs(&mut out, "fill", Some(&background));
        out.push_str("/>");
    }
    let mut writer = Writer {
        doc,
        raster_href,
        prefix,
        precision,
        classes,
        visited: HashSet::new(),
        out,
    };
    for id in &doc.order {
        writer.layer(id, 0);
    }
    let mut svg = writer.out;
    svg.push_str("</svg>");
    svg_safety_check(&svg).map_err(|reason| {
        invalid(format!(
            "exportSvg: refusing to emit an SVG that fails the safety check ({reason})"
        ))
    })?;
    Ok(svg)
}
