// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Converts a sanitized SVG element tree into vector shapes (`svg_import.ts`).
//!
//! The caller parses the markup and hands over an [`SvgNode`] tree; this module never sees markup. Only
//! svg, g, path, rect, circle, ellipse, line, polyline, polygon and text are understood; every other
//! element (script, style, image, use, foreignObject, a, defs, filter, ...) is dropped with one warning
//! per tag name. Traversal is iterative (depth, node, shape and command caps), attribute parsing is
//! linear, every number is checked finite, and a paint that is not a color (including `url(...)`) falls
//! back. Hostile input yields warnings, never an error.

use std::collections::{HashMap, HashSet};

use crate::color::{Rgba, named_color, parse_color, to_hex};
use crate::geom::path::{Matrix2D, parse_path_data, scan_number_end};
use crate::limits::{MAX_PATH_CMDS, MAX_SHAPES, MAX_TEXT};
use crate::types::{
    FontFamily, LineCap, LineJoin, PathCmd, Rect, ShapeKind, ShapeText, VPaint, VShape,
};
use crate::util::{clean_text, js_trim};

/// Elements nested deeper than this are dropped.
pub const SVG_IMPORT_MAX_DEPTH: usize = 64;
/// Total elements visited; protects against very wide trees.
pub const SVG_IMPORT_MAX_NODES: usize = 200_000;
const MAX_WARNINGS: usize = 50;
/// Attribute values longer than this many UTF-16 units are ignored (numbers, colors, enums).
const MAX_SCALAR_ATTR: usize = 256;
/// Transform lists and point lists may be long but not unbounded.
const MAX_LIST_ATTR: usize = 1 << 20;

const IDENTITY: Matrix2D = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// One element of the tree the caller parsed.
#[derive(Debug, Default)]
pub struct SvgNode {
    /// Element name, any case. `#text` and `#comment` nodes are skipped.
    pub tag: String,
    /// Attributes by name.
    pub attrs: HashMap<String, String>,
    /// Child elements in document order.
    pub children: Vec<SvgNode>,
    /// The element's own text.
    pub text: Option<String>,
}

/// Dropping a tree must not recurse: its depth is the file's choice.
impl Drop for SvgNode {
    fn drop(&mut self) {
        let mut pending = std::mem::take(&mut self.children);
        while let Some(mut node) = pending.pop() {
            pending.append(&mut node.children);
        }
    }
}

/// What [`svg_nodes_to_shapes`] made of a tree.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgImportResult {
    /// Shapes in document order, ids `s0`, `s1`, ...
    pub shapes: Vec<VShape>,
    /// What was dropped or replaced, deduplicated and capped.
    pub warnings: Vec<String>,
}

/// Inherited presentation state while walking the tree.
#[derive(Clone, Copy)]
struct Context {
    matrix: Matrix2D,
    fill: Option<Rgba>,
    stroke: Option<Rgba>,
    stroke_width: f64,
    opacity: f64,
    fill_opacity: f64,
    stroke_opacity: f64,
    line_cap: Option<LineCap>,
    line_join: Option<LineJoin>,
}

impl Context {
    const ROOT: Self = Self {
        matrix: IDENTITY,
        fill: Some([0, 0, 0, 255]),
        stroke: None,
        stroke_width: 1.0,
        opacity: 1.0,
        fill_opacity: 1.0,
        stroke_opacity: 1.0,
        line_cap: None,
        line_join: None,
    };
}

#[derive(Default)]
struct Warnings {
    list: Vec<String>,
    seen: HashSet<String>,
}

impl Warnings {
    fn add(&mut self, message: &str) {
        if self.list.len() < MAX_WARNINGS && !self.seen.contains(message) {
            self.seen.insert(message.to_owned());
            self.list.push(message.to_owned());
        }
    }
}

fn is_wsp(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// `s.length > max` in UTF-16 units. A string has at least as many bytes as units.
fn longer_than(s: &str, max: usize) -> bool {
    s.len() > max && s.encode_utf16().count() > max
}

/// `s.slice(0, max)` in UTF-16 units, without splitting a surrogate pair.
fn units_prefix(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..at];
        }
    }
    s
}

fn attr<'a>(node: &'a SvgNode, name: &str) -> Option<&'a str> {
    node.attrs.get(name).map(String::as_str)
}

/// A finite number and the unit written after it.
fn number_and_unit(s: Option<&str>) -> Option<(f64, &str)> {
    let s = s.filter(|s| !longer_than(s, MAX_SCALAR_ATTR))?;
    let number = s.trim_matches(|c| u8::try_from(c).is_ok_and(is_wsp));
    let (digits, unit) = number.split_at(scan_number_end(number, 0)?);
    let v: f64 = digits.parse().ok()?;
    v.is_finite().then_some((v, unit))
}

/// A single number with an optional `px`. NaN otherwise.
fn parse_length(s: Option<&str>) -> f64 {
    match number_and_unit(s) {
        Some((v, "" | "px")) => v,
        _ => f64::NAN,
    }
}

/// [`parse_length`] that also takes a percentage, returned divided by 100.
fn parse_ratio(s: Option<&str>) -> f64 {
    match number_and_unit(s) {
        Some((v, "%")) => v / 100.0,
        _ => parse_length(s),
    }
}

/// Geometry attribute: a finite number, else 0.
fn num(node: &SvgNode, name: &str) -> f64 {
    let v = parse_length(attr(node, name));
    if v.is_nan() { 0.0 } else { v }
}

/// Whitespace or comma separated numbers; `None` on a malformed or non-finite entry or more than
/// `max_count`.
fn parse_number_list(s: &str, max_count: usize) -> Option<Vec<f64>> {
    if longer_than(s, MAX_LIST_ATTR) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        while bytes.get(i).is_some_and(|&c| is_wsp(c) || c == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            return Some(out);
        }
        let end = scan_number_end(s, i)?;
        let v: f64 = s.get(i..end)?.parse().ok()?;
        if !v.is_finite() || out.len() >= max_count {
            return None;
        }
        out.push(v);
        i = end;
    }
}

fn multiply(a: &Matrix2D, b: &Matrix2D) -> Matrix2D {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn finite(m: &[f64]) -> bool {
    m.iter().all(|v| v.is_finite())
}

/// The matrix of one `name(args)` entry.
#[expect(
    clippy::many_single_char_names,
    reason = "the SVG matrix is [a, b, c, d, e, f]"
)]
fn transform_entry(name: &str, args: &[f64]) -> Option<Matrix2D> {
    let radians = |degrees: f64| (degrees * std::f64::consts::PI) / 180.0;
    Some(match (name, args) {
        ("matrix", &[a, b, c, d, e, f]) => [a, b, c, d, e, f],
        ("translate", &[x]) => [1.0, 0.0, 0.0, 1.0, x, 0.0],
        ("translate", &[x, y]) => [1.0, 0.0, 0.0, 1.0, x, y],
        ("scale", &[s]) => [s, 0.0, 0.0, s, 0.0, 0.0],
        ("scale", &[x, y]) => [x, 0.0, 0.0, y, 0.0, 0.0],
        ("rotate", &[a] | &[a, _, _]) => {
            let (sin, cos) = radians(a).sin_cos();
            let (x, y) = match args {
                &[_, x, y] => (x, y),
                _ => (0.0, 0.0),
            };
            // rotate(a, x, y) = translate(x, y) rotate(a) translate(-x, -y)
            [
                cos,
                sin,
                -sin,
                cos,
                x - cos * x + sin * y,
                y - sin * x - cos * y,
            ]
        }
        ("skewX", &[a]) => [1.0, 0.0, radians(a).tan(), 1.0, 0.0, 0.0],
        ("skewY", &[a]) => [1.0, radians(a).tan(), 0.0, 1.0, 0.0, 0.0],
        _ => return None,
    })
}

/// Parses an SVG transform list (matrix, translate, scale, rotate, skewX, skewY), composed left to right.
/// `None` for any malformed, unknown or non-finite entry.
pub fn parse_transform(s: &str) -> Option<Matrix2D> {
    if longer_than(s, MAX_LIST_ATTR) {
        return None;
    }
    let bytes = s.as_bytes();
    let at = |i: usize| bytes.get(i).copied();
    let skip_wsp = |i: &mut usize| {
        while at(*i).is_some_and(is_wsp) {
            *i += 1;
        }
    };
    let mut i = 0;
    let mut matrix = IDENTITY;
    let mut args = Vec::with_capacity(6);
    loop {
        while at(i).is_some_and(|c| is_wsp(c) || c == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            return Some(matrix);
        }
        let start = i;
        while at(i).is_some_and(|c| c.is_ascii_alphabetic()) {
            i += 1;
        }
        let name = s.get(start..i)?;
        if name.is_empty() || name.len() > 9 {
            return None;
        }
        skip_wsp(&mut i);
        if at(i) != Some(b'(') {
            return None;
        }
        i += 1;
        args.clear();
        loop {
            skip_wsp(&mut i);
            match at(i) {
                None => return None,
                Some(b')') => {
                    i += 1;
                    break;
                }
                Some(b',') if !args.is_empty() => {
                    i += 1;
                    skip_wsp(&mut i);
                }
                Some(_) => {}
            }
            let end = scan_number_end(s, i)?;
            let v: f64 = s.get(i..end)?.parse().ok()?;
            if !v.is_finite() || args.len() >= 6 {
                return None;
            }
            args.push(v);
            i = end;
        }
        matrix = multiply(&matrix, &transform_entry(name, &args)?);
        if !finite(&matrix) {
            return None;
        }
    }
}

fn scalar_attr<'a>(node: &'a SvgNode, name: &str) -> Option<&'a str> {
    attr(node, name)
        .filter(|v| !longer_than(v, MAX_SCALAR_ATTR))
        .map(js_trim)
}

enum Paint {
    /// Absent or `inherit`.
    Inherit,
    /// `none` or a color.
    Set(Option<Rgba>),
    Unreadable,
}

fn paint_attr(node: &SvgNode, name: &str) -> Paint {
    let Some(raw) = attr(node, name) else {
        return Paint::Inherit;
    };
    let v = if longer_than(raw, MAX_SCALAR_ATTR) {
        ""
    } else {
        js_trim(raw)
    };
    match v {
        "inherit" => Paint::Inherit,
        "none" => Paint::Set(None),
        _ => parse_color(v)
            .or_else(|| named_color(v))
            .map_or(Paint::Unreadable, |c| Paint::Set(Some(c))),
    }
}

/// The node's own presentation attributes and transform on top of the inherited context.
fn apply_presentation(node: &SvgNode, parent: &Context, warn: &mut Warnings) -> Context {
    let mut ctx = *parent;
    match paint_attr(node, "fill") {
        Paint::Inherit => {}
        Paint::Set(c) => ctx.fill = c,
        Paint::Unreadable => {
            warn.add("unsupported fill value, using #000000");
            ctx.fill = Some([0, 0, 0, 255]);
        }
    }
    match paint_attr(node, "stroke") {
        Paint::Inherit => {}
        Paint::Set(c) => ctx.stroke = c,
        Paint::Unreadable => {
            warn.add("unsupported stroke value, stroke removed");
            ctx.stroke = None;
        }
    }
    let ratio = |name| parse_ratio(scalar_attr(node, name));
    let width = parse_length(scalar_attr(node, "stroke-width"));
    if width >= 0.0 {
        ctx.stroke_width = width;
    }
    let opacity = ratio("opacity");
    if !opacity.is_nan() {
        ctx.opacity = parent.opacity * opacity.clamp(0.0, 1.0);
    }
    let fill = ratio("fill-opacity");
    if !fill.is_nan() {
        ctx.fill_opacity = fill.clamp(0.0, 1.0);
    }
    let stroke = ratio("stroke-opacity");
    if !stroke.is_nan() {
        ctx.stroke_opacity = stroke.clamp(0.0, 1.0);
    }
    let cap = scalar_attr(node, "stroke-linecap");
    if let Some(cap) = LineCap::ALL.iter().find(|c| Some(c.as_str()) == cap) {
        ctx.line_cap = Some(*cap);
    }
    let join = scalar_attr(node, "stroke-linejoin");
    if let Some(join) = LineJoin::ALL.iter().find(|j| Some(j.as_str()) == join) {
        ctx.line_join = Some(*join);
    }
    if let Some(transform) = attr(node, "transform") {
        match parse_transform(transform)
            .map(|t| multiply(&parent.matrix, &t))
            .filter(|m| finite(m))
        {
            Some(m) => ctx.matrix = m,
            None => warn.add("invalid transform ignored"),
        }
    }
    ctx
}

fn paint_of(ctx: &Context) -> VPaint {
    let hex = |color: Option<Rgba>, alpha: f64| {
        color.map(|[r, g, b, a]| {
            to_hex(&[
                f64::from(r),
                f64::from(g),
                f64::from(b),
                f64::from(a) * alpha,
            ])
        })
    };
    VPaint {
        fill: hex(ctx.fill, ctx.fill_opacity),
        stroke: hex(ctx.stroke, ctx.stroke_opacity),
        stroke_width: ctx.stroke_width,
        opacity: ctx.opacity.clamp(0.0, 1.0),
        line_cap: ctx.line_cap,
        line_join: ctx.line_join,
    }
}

/// Text of the node and its descendants, whitespace collapsed (iterative, depth and size bounded).
fn collect_text(root: &SvgNode, depth_left: usize) -> String {
    let cap = MAX_TEXT * 4;
    let mut raw = String::new();
    let mut units = 0;
    let mut stack = vec![(root, 0)];
    let mut visited = 0;
    while units < cap && visited < SVG_IMPORT_MAX_NODES {
        let Some((node, depth)) = stack.pop() else {
            break;
        };
        visited += 1;
        if let Some(text) = &node.text {
            let part = units_prefix(text, cap - units);
            raw.push_str(part);
            units = if part.len() < text.len() {
                cap
            } else {
                units + part.encode_utf16().count()
            };
        }
        if depth < depth_left {
            stack.extend(node.children.iter().rev().map(|c| (c, depth + 1)));
        }
    }
    // Runs of whitespace become one space; none leads or trails.
    let words: Vec<&str> = raw
        .split(|c| u8::try_from(c).is_ok_and(is_wsp))
        .filter(|w| !w.is_empty())
        .collect();
    clean_text(&words.join(" "), MAX_TEXT)
}

fn font_family(raw: Option<&str>) -> FontFamily {
    let Some(raw) = raw else {
        return FontFamily::SansSerif;
    };
    let f = units_prefix(raw, MAX_SCALAR_ATTR).to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| f.contains(w));
    if has(&["mono", "courier", "consolas"]) {
        FontFamily::Monospace
    } else if f.contains("sans") {
        FontFamily::SansSerif
    } else if has(&["serif", "times", "georgia"]) {
        FontFamily::Serif
    } else {
        FontFamily::SansSerif
    }
}

/// First number of an x or y attribute (which may be a list on `<text>`).
fn first_number(node: &SvgNode, name: &str) -> f64 {
    attr(node, name)
        .and_then(|v| parse_number_list(units_prefix(v, MAX_SCALAR_ATTR), 64))
        .and_then(|list| list.first().copied())
        .unwrap_or(0.0)
}

/// `close` ends the path of a polygon.
fn points_to_path(
    node: &SvgNode,
    close: Option<PathCmd>,
    warn: &mut Warnings,
) -> Option<Vec<PathCmd>> {
    let raw = attr(node, "points")?;
    let Some(list) = parse_number_list(raw, MAX_PATH_CMDS * 2) else {
        warn.add("invalid points attribute");
        return None;
    };
    let mut points = list.as_chunks::<2>().0.iter();
    if points.len() < 2 {
        return None;
    }
    let &[x, y] = points.next()?;
    let mut d = vec![PathCmd::M { x, y }];
    d.extend(points.map(|&[x, y]| PathCmd::L { x, y }));
    d.extend(close);
    Some(d)
}

/// A shape with no id, path, box, radius, text or transform yet.
fn blank(kind: ShapeKind, paint: VPaint) -> VShape {
    VShape {
        id: String::new(),
        kind,
        paint,
        d: None,
        rect: None,
        rx: None,
        text: None,
        transform: None,
    }
}

fn path_shape(d: Vec<PathCmd>, paint: VPaint) -> VShape {
    VShape {
        d: Some(d),
        ..blank(ShapeKind::Path, paint)
    }
}

fn box_shape(kind: ShapeKind, paint: VPaint, x: f64, y: f64, w: f64, h: f64) -> Option<VShape> {
    finite(&[x, y, w, h]).then(|| VShape {
        rect: Some(Rect { x, y, w, h }),
        ..blank(kind, paint)
    })
}

fn rect_shape(node: &SvgNode, paint: VPaint) -> Option<VShape> {
    let (w, h) = (num(node, "width"), num(node, "height"));
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let (x, y) = (num(node, "x"), num(node, "y"));
    let mut shape = box_shape(ShapeKind::Rect, paint, x, y, w, h)?;
    let mut rx = parse_length(attr(node, "rx"));
    if rx.is_nan() {
        rx = parse_length(attr(node, "ry"));
    }
    if rx > 0.0 {
        shape.rx = Some(rx.min(w / 2.0).min(h / 2.0));
    }
    Some(shape)
}

fn ellipse_shape(cx: f64, cy: f64, rx: f64, ry: f64, paint: VPaint) -> Option<VShape> {
    if !(rx > 0.0 && ry > 0.0) {
        return None;
    }
    box_shape(
        ShapeKind::Ellipse,
        paint,
        cx - rx,
        cy - ry,
        2.0 * rx,
        2.0 * ry,
    )
}

fn text_shape(node: &SvgNode, paint: VPaint, depth: usize) -> Option<VShape> {
    let content = collect_text(node, SVG_IMPORT_MAX_DEPTH - depth);
    if content.is_empty() {
        return None;
    }
    let asked = parse_length(scalar_attr(node, "font-size"));
    let size = if asked > 0.0 && asked <= 100_000.0 {
        asked
    } else {
        16.0
    };
    Some(VShape {
        rect: Some(Rect {
            x: first_number(node, "x"),
            y: first_number(node, "y"),
            w: 0.0,
            h: 0.0,
        }),
        text: Some(ShapeText {
            content,
            size,
            family: font_family(attr(node, "font-family")),
        }),
        ..blank(ShapeKind::Text, paint)
    })
}

/// The shape of a geometry element, or `None` when it has nothing to draw.
fn build_shape(
    tag: &str,
    node: &SvgNode,
    ctx: &Context,
    warn: &mut Warnings,
    depth: usize,
) -> Option<VShape> {
    let paint = paint_of(ctx);
    match tag {
        "path" => {
            if let Ok(d) = parse_path_data(attr(node, "d")?) {
                (!d.is_empty()).then(|| path_shape(d, paint))
            } else {
                warn.add("invalid path data dropped");
                None
            }
        }
        "rect" => rect_shape(node, paint),
        "circle" => {
            let r = num(node, "r");
            ellipse_shape(num(node, "cx"), num(node, "cy"), r, r, paint)
        }
        "ellipse" => {
            let mut rx = parse_length(attr(node, "rx"));
            let mut ry = parse_length(attr(node, "ry"));
            // "auto": one radius given.
            if rx.is_nan() {
                rx = ry;
            }
            if ry.is_nan() {
                ry = rx;
            }
            ellipse_shape(num(node, "cx"), num(node, "cy"), rx, ry, paint)
        }
        "line" => {
            let d = vec![
                PathCmd::M {
                    x: num(node, "x1"),
                    y: num(node, "y1"),
                },
                PathCmd::L {
                    x: num(node, "x2"),
                    y: num(node, "y2"),
                },
            ];
            // A line has no fill area.
            Some(path_shape(
                d,
                VPaint {
                    fill: None,
                    ..paint
                },
            ))
        }
        "polyline" | "polygon" => {
            let close = (tag == "polygon").then_some(PathCmd::Z);
            points_to_path(node, close, warn).map(|d| path_shape(d, paint))
        }
        "text" => text_shape(node, paint, depth),
        _ => None,
    }
}

const GEOMETRY_TAGS: [&str; 8] = [
    "path", "rect", "circle", "ellipse", "line", "polyline", "polygon", "text",
];

/// Converts a tree into shapes (document order, ids `s0`, `s1`, ...). Paint and transforms are inherited
/// from ancestor svg and g elements. Unsupported elements are dropped with one warning per tag.
pub fn svg_nodes_to_shapes(root: &SvgNode) -> SvgImportResult {
    let mut warn = Warnings::default();
    let mut shapes: Vec<VShape> = Vec::new();
    let mut total_commands = 0;
    let mut visited = 0;
    let mut stack = vec![(root, 0, Context::ROOT)];
    while let Some((node, depth, ctx)) = stack.pop() {
        visited += 1;
        if visited > SVG_IMPORT_MAX_NODES {
            warn.add("element limit reached, rest dropped");
            break;
        }
        if depth > SVG_IMPORT_MAX_DEPTH {
            warn.add(&format!(
                "nesting deeper than {SVG_IMPORT_MAX_DEPTH} dropped"
            ));
            continue;
        }
        let tag = if longer_than(&node.tag, 64) {
            String::new()
        } else {
            node.tag.to_lowercase()
        };
        if tag.starts_with('#') {
            continue; // DOM text and comment nodes carried as children
        }
        if tag == "svg" || tag == "g" {
            let next = apply_presentation(node, &ctx, &mut warn);
            stack.extend(node.children.iter().rev().map(|c| (c, depth + 1, next)));
            continue;
        }
        if !GEOMETRY_TAGS.contains(&tag.as_str()) {
            let name = clean_text(&tag, 32);
            let name = if name.is_empty() { "?" } else { &name };
            warn.add(&format!("unsupported element <{name}> dropped"));
            continue;
        }
        if shapes.len() >= MAX_SHAPES {
            warn.add("shape limit reached, rest dropped");
            break;
        }
        let own = apply_presentation(node, &ctx, &mut warn);
        let Some(mut shape) = build_shape(&tag, node, &own, &mut warn, depth) else {
            continue;
        };
        let commands = shape.d.as_ref().map_or(0, Vec::len);
        if total_commands + commands > MAX_PATH_CMDS {
            warn.add("path command limit reached, shape dropped");
            continue;
        }
        total_commands += commands;
        shape.id = format!("s{}", shapes.len());
        if own.matrix != IDENTITY {
            shape.transform = Some(own.matrix);
        }
        shapes.push(shape);
    }
    SvgImportResult {
        shapes,
        warnings: warn.list,
    }
}
