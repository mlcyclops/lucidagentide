// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Field readers and the document walk. `None` is an absent field (`undefined`); a JSON `null` is present
//! and fails like any other wrong type.

use std::collections::{BTreeMap, HashSet};
use std::fmt::{Arguments, Display};

use serde_json::{Map, Value};

use super::{
    MAX_COORD, MAX_DURATION_MS, MAX_PATH_COORD, MAX_ROTATION, MAX_SCALE, MAX_TREE_DEPTH, Refusal,
};
use crate::color::is_hex_color;
use crate::limits::{
    MAX_HINTS, MAX_KEYS, MAX_LABEL, MAX_LAYERS, MAX_PATH_CMDS, MAX_POINTS_PER_STROKE,
    MAX_RASTER_PIXELS, MAX_SHAPES, MAX_SIDE, MAX_STROKES_PER_HINT, MAX_TEXT,
};
use crate::types::{
    AnimProp, BlendMode, BrushStroke, Doc, Ease, FontFamily, HintIntent, Keyframe, LabelSource,
    Layer, LayerData, LayerKind, LayerMeta, LayerSource, LineCap, LineJoin, MaskHint, MaskRecord,
    PathCmd, Rect, ShapeKind, ShapeText, StrokeMode, StrokePoint, Timeline, Track, VPaint, VShape,
};
use crate::util::{clean_text, is_plain_record, is_valid_id};

const MAX_HINT_POINTS_TOTAL: usize = 200_000;

pub(super) type Checked<T> = Result<T, Refusal>;
pub(super) type Object = Map<String, Value>;

pub(super) fn fail<T>(path: Arguments<'_>, msg: impl Display) -> Checked<T> {
    Err(Refusal(format!("{path}: {msg}")))
}

pub(super) fn rec<'a>(v: Option<&'a Value>, path: Arguments<'_>) -> Checked<&'a Object> {
    match v.and_then(is_plain_record) {
        Some(o) => Ok(o),
        None => fail(path, "must be a plain object without prototype keys"),
    }
}

pub(super) fn arr<'a>(
    v: Option<&'a Value>,
    path: Arguments<'_>,
    max: usize,
) -> Checked<&'a [Value]> {
    let Some(a) = v.and_then(Value::as_array) else {
        return fail(path, "must be an array");
    };
    if a.len() > max {
        return fail(path, format_args!("too many entries (max {max})"));
    }
    Ok(a)
}

/// Reads every item of an array of at most `max`.
pub(super) fn list<'a, T>(
    v: Option<&'a Value>,
    path: Arguments<'_>,
    max: usize,
    mut item: impl FnMut(&'a Value, Arguments<'_>) -> Checked<T>,
) -> Checked<Vec<T>> {
    arr(v, path, max)?
        .iter()
        .enumerate()
        .map(|(i, x)| item(x, format_args!("{path}[{i}]")))
        .collect()
}

pub(super) fn num(v: Option<&Value>, path: Arguments<'_>, lo: f64, hi: f64) -> Checked<f64> {
    match v.and_then(Value::as_f64) {
        Some(n) if n >= lo && n <= hi => Ok(n),
        _ => fail(path, format_args!("must be a finite number in {lo}..{hi}")),
    }
}

pub(super) fn int<T>(v: Option<&Value>, path: Arguments<'_>, lo: T, hi: T) -> Checked<T>
where
    T: Copy + Display + Into<i64> + TryFrom<i64>,
{
    let range = lo.into()..=hi.into();
    let whole = v
        .and_then(Value::as_f64)
        .filter(|n| n.fract() == 0.0)
        // Saturates past i64, which no range here reaches.
        .map(|n| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "integral; a saturated value is refused by the range"
            )]
            let whole = n as i64;
            whole
        });
    match whole
        .filter(|n| range.contains(n))
        .and_then(|n| T::try_from(n).ok())
    {
        Some(n) => Ok(n),
        None => fail(path, format_args!("must be an integer in {lo}..{hi}")),
    }
}

pub(super) fn boolean(v: Option<&Value>, path: Arguments<'_>) -> Checked<bool> {
    match v.and_then(Value::as_bool) {
        Some(b) => Ok(b),
        None => fail(path, "must be a boolean"),
    }
}

/// A string of at most `max` UTF-16 units, with control and bidi characters stripped.
pub(super) fn text(v: Option<&Value>, path: Arguments<'_>, max: usize) -> Checked<String> {
    let Some(s) = v.and_then(Value::as_str) else {
        return fail(path, "must be a string");
    };
    if s.encode_utf16().count() > max {
        return fail(path, format_args!("too long (max {max})"));
    }
    Ok(clean_text(s, max))
}

pub(super) fn id(v: Option<&Value>, path: Arguments<'_>) -> Checked<String> {
    match v.and_then(Value::as_str).filter(|s| is_valid_id(s)) {
        Some(s) => Ok(s.to_owned()),
        None => fail(
            path,
            "must match /^[A-Za-z0-9_-]{1,64}$/ and not be a prototype key",
        ),
    }
}

/// A file-controlled object key, checked like any id.
pub(super) fn key(k: &str, what: Arguments<'_>) -> Checked<()> {
    if is_valid_id(k) {
        return Ok(());
    }
    fail(
        format_args!("{what} key"),
        "must match /^[A-Za-z0-9_-]{1,64}$/ and not be a prototype key",
    )
}

pub(super) fn one_of<T: Copy>(
    v: Option<&Value>,
    all: &[T],
    word: fn(T) -> &'static str,
    path: Arguments<'_>,
) -> Checked<T> {
    let found = v
        .and_then(Value::as_str)
        .and_then(|s| all.iter().copied().find(|&t| word(t) == s));
    if let Some(t) = found {
        return Ok(t);
    }
    let words: Vec<_> = all.iter().map(|&t| word(t)).collect();
    fail(path, format_args!("must be one of {}", words.join(", ")))
}

/// `read` of a field that may be absent.
pub(super) fn optional<'a, T>(
    v: Option<&'a Value>,
    read: impl FnOnce(Option<&'a Value>) -> Checked<T>,
) -> Checked<Option<T>> {
    v.map(|v| read(Some(v))).transpose()
}

fn rect(v: Option<&Value>, path: Arguments<'_>) -> Checked<Rect> {
    let o = rec(v, path)?;
    Ok(Rect {
        x: num(o.get("x"), format_args!("{path}.x"), -MAX_COORD, MAX_COORD)?,
        y: num(o.get("y"), format_args!("{path}.y"), -MAX_COORD, MAX_COORD)?,
        w: num(o.get("w"), format_args!("{path}.w"), 0.0, MAX_COORD)?,
        h: num(o.get("h"), format_args!("{path}.h"), 0.0, MAX_COORD)?,
    })
}

fn color(v: Option<&Value>, path: Arguments<'_>) -> Checked<Option<String>> {
    match v {
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if is_hex_color(s) => Ok(Some(s.to_ascii_lowercase())),
        _ => fail(path, "must be null, #rrggbb, or #rrggbbaa"),
    }
}

pub(super) fn ease(v: Option<&Value>, path: Arguments<'_>) -> Checked<Ease> {
    match v.and_then(Ease::from_json) {
        Some(e) => Ok(e),
        None => fail(
            path,
            "must be linear, hold, ease, ease-in, ease-out, ease-in-out, or { cubic: [x1, y1, x2, y2] }",
        ),
    }
}

fn check_area(width: u32, height: u32, path: Arguments<'_>) -> Checked<()> {
    if u64::from(width) * u64::from(height) > MAX_RASTER_PIXELS {
        return fail(
            path,
            format_args!("area {width}x{height} exceeds {MAX_RASTER_PIXELS} px"),
        );
    }
    Ok(())
}

/// Document-wide counts that the per-array caps are taken against.
#[derive(Default)]
struct Budget {
    shapes: usize,
    cmds: usize,
    hint_points: usize,
    keys: usize,
}

fn cmd(v: &Value, path: Arguments<'_>) -> Checked<PathCmd> {
    let o = rec(Some(v), path)?;
    let tags = ["M", "L", "C", "Q", "Z"];
    let tag = one_of(o.get("c"), &tags, |t| t, format_args!("{path}.c"))?;
    let at = |k: &str| {
        num(
            o.get(k),
            format_args!("{path}.{k}"),
            -MAX_PATH_COORD,
            MAX_PATH_COORD,
        )
    };
    Ok(match tag {
        "M" => PathCmd::M {
            x: at("x")?,
            y: at("y")?,
        },
        "L" => PathCmd::L {
            x: at("x")?,
            y: at("y")?,
        },
        "C" => PathCmd::C {
            x1: at("x1")?,
            y1: at("y1")?,
            x2: at("x2")?,
            y2: at("y2")?,
            x: at("x")?,
            y: at("y")?,
        },
        "Q" => PathCmd::Q {
            x1: at("x1")?,
            y1: at("y1")?,
            x: at("x")?,
            y: at("y")?,
        },
        _ => PathCmd::Z,
    })
}

fn paint(v: Option<&Value>, path: Arguments<'_>) -> Checked<VPaint> {
    let o = rec(v, path)?;
    Ok(VPaint {
        fill: color(o.get("fill"), format_args!("{path}.fill"))?,
        stroke: color(o.get("stroke"), format_args!("{path}.stroke"))?,
        stroke_width: num(
            o.get("strokeWidth"),
            format_args!("{path}.strokeWidth"),
            0.0,
            10_000.0,
        )?,
        opacity: num(o.get("opacity"), format_args!("{path}.opacity"), 0.0, 1.0)?,
        line_cap: optional(o.get("lineCap"), |v| {
            one_of(
                v,
                LineCap::ALL,
                LineCap::as_str,
                format_args!("{path}.lineCap"),
            )
        })?,
        line_join: optional(o.get("lineJoin"), |v| {
            one_of(
                v,
                LineJoin::ALL,
                LineJoin::as_str,
                format_args!("{path}.lineJoin"),
            )
        })?,
    })
}

fn shape_text(v: Option<&Value>, path: Arguments<'_>) -> Checked<ShapeText> {
    let o = rec(v, path)?;
    Ok(ShapeText {
        content: text(o.get("content"), format_args!("{path}.content"), MAX_TEXT)?,
        size: num(o.get("size"), format_args!("{path}.size"), 0.1, 100_000.0)?,
        family: one_of(
            o.get("family"),
            FontFamily::ALL,
            FontFamily::as_str,
            format_args!("{path}.family"),
        )?,
    })
}

fn matrix(v: Option<&Value>, path: Arguments<'_>) -> Checked<[f64; 6]> {
    let m = arr(v, path, 6)?;
    let Ok(m) = <&[Value; 6]>::try_from(m) else {
        return fail(path, "must have 6 numbers");
    };
    let mut out = [0.0; 6];
    for (i, (slot, x)) in out.iter_mut().zip(m).enumerate() {
        *slot = num(
            Some(x),
            format_args!("{path}[{i}]"),
            -MAX_PATH_COORD,
            MAX_PATH_COORD,
        )?;
    }
    Ok(out)
}

fn shape(v: &Value, path: Arguments<'_>, budget: &mut Budget) -> Checked<VShape> {
    let o = rec(Some(v), path)?;
    let shape = VShape {
        id: id(o.get("id"), format_args!("{path}.id"))?,
        kind: one_of(
            o.get("kind"),
            ShapeKind::ALL,
            ShapeKind::as_str,
            format_args!("{path}.kind"),
        )?,
        paint: paint(o.get("paint"), format_args!("{path}.paint"))?,
        d: optional(o.get("d"), |v| {
            let d = list(
                v,
                format_args!("{path}.d"),
                MAX_PATH_CMDS - budget.cmds,
                cmd,
            )?;
            budget.cmds += d.len();
            Ok(d)
        })?,
        rect: optional(o.get("rect"), |v| rect(v, format_args!("{path}.rect")))?,
        rx: optional(o.get("rx"), |v| {
            num(v, format_args!("{path}.rx"), 0.0, MAX_COORD)
        })?,
        text: optional(o.get("text"), |v| {
            shape_text(v, format_args!("{path}.text"))
        })?,
        transform: optional(o.get("transform"), |v| {
            matrix(v, format_args!("{path}.transform"))
        })?,
    };
    match shape.kind {
        ShapeKind::Path if shape.d.is_none() => fail(path, "a path shape needs d"),
        ShapeKind::Rect | ShapeKind::Ellipse if shape.rect.is_none() => fail(
            path,
            format_args!("a {} shape needs rect", shape.kind.as_str()),
        ),
        ShapeKind::Text if shape.text.is_none() => fail(path, "a text shape needs text"),
        _ => Ok(shape),
    }
}

fn meta(v: Option<&Value>, path: Arguments<'_>) -> Checked<LayerMeta> {
    let o = rec(v, path)?;
    Ok(LayerMeta {
        source: optional(o.get("source"), |v| {
            one_of(
                v,
                LayerSource::ALL,
                LayerSource::as_str,
                format_args!("{path}.source"),
            )
        })?,
        label: optional(o.get("label"), |v| {
            text(v, format_args!("{path}.label"), MAX_LABEL)
        })?,
        label_source: optional(o.get("labelSource"), |v| {
            one_of(
                v,
                LabelSource::ALL,
                LabelSource::as_str,
                format_args!("{path}.labelSource"),
            )
        })?,
        confidence: optional(o.get("confidence"), |v| {
            num(v, format_args!("{path}.confidence"), 0.0, 1.0)
        })?,
        depth: optional(o.get("depth"), |v| {
            num(v, format_args!("{path}.depth"), 0.0, 1.0)
        })?,
        bbox: optional(o.get("bbox"), |v| rect(v, format_args!("{path}.bbox")))?,
        area: optional(o.get("area"), |v| {
            num(v, format_args!("{path}.area"), 0.0, 1e15)
        })?,
    })
}

fn layer_data(
    o: &Object,
    path: Arguments<'_>,
    kind: LayerKind,
    budget: &mut Budget,
) -> Checked<LayerData> {
    Ok(match kind {
        LayerKind::Raster => {
            let width = int(o.get("width"), format_args!("{path}.width"), 1, MAX_SIDE)?;
            let height = int(o.get("height"), format_args!("{path}.height"), 1, MAX_SIDE)?;
            check_area(width, height, path)?;
            LayerData::Raster { width, height }
        }
        LayerKind::Vector => {
            let at = format_args!("{path}.shapes");
            let raw = arr(o.get("shapes"), at, MAX_SHAPES - budget.shapes)?;
            budget.shapes += raw.len();
            let shapes = raw
                .iter()
                .enumerate()
                .map(|(i, v)| shape(v, format_args!("{at}[{i}]"), budget))
                .collect::<Checked<Vec<_>>>()?;
            let mut seen = HashSet::new();
            if let Some(s) = shapes.iter().find(|s| !seen.insert(s.id.as_str())) {
                return fail(
                    format_args!("{path}.shapes"),
                    format_args!("duplicate shape id {}", s.id),
                );
            }
            LayerData::Vector { shapes }
        }
        LayerKind::Group => LayerData::Group {
            children: list(
                o.get("children"),
                format_args!("{path}.children"),
                MAX_LAYERS,
                |v, p| id(Some(v), p),
            )?,
        },
    })
}

fn layer(v: &Value, path: Arguments<'_>, budget: &mut Budget) -> Checked<Layer> {
    let o = rec(Some(v), path)?;
    let kind = one_of(
        o.get("kind"),
        LayerKind::ALL,
        LayerKind::as_str,
        format_args!("{path}.kind"),
    )?;
    let coord = |k: &str| num(o.get(k), format_args!("{path}.{k}"), -MAX_COORD, MAX_COORD);
    Ok(Layer {
        id: id(o.get("id"), format_args!("{path}.id"))?,
        name: text(o.get("name"), format_args!("{path}.name"), MAX_LABEL)?,
        visible: boolean(o.get("visible"), format_args!("{path}.visible"))?,
        locked: boolean(o.get("locked"), format_args!("{path}.locked"))?,
        opacity: num(o.get("opacity"), format_args!("{path}.opacity"), 0.0, 1.0)?,
        blend: one_of(
            o.get("blend"),
            BlendMode::ALL,
            BlendMode::as_str,
            format_args!("{path}.blend"),
        )?,
        x: coord("x")?,
        y: coord("y")?,
        scale: num(o.get("scale"), format_args!("{path}.scale"), 0.0, MAX_SCALE)?,
        rotation: num(
            o.get("rotation"),
            format_args!("{path}.rotation"),
            -MAX_ROTATION,
            MAX_ROTATION,
        )?,
        anchor_x: coord("anchorX")?,
        anchor_y: coord("anchorY")?,
        mask_id: optional(o.get("maskId"), |v| id(v, format_args!("{path}.maskId")))?,
        parent_id: optional(o.get("parentId"), |v| {
            id(v, format_args!("{path}.parentId"))
        })?,
        meta: optional(o.get("meta"), |v| meta(v, format_args!("{path}.meta")))?,
        data: layer_data(o, path, kind, budget)?,
    })
}

fn mask_record(v: &Value, path: Arguments<'_>) -> Checked<MaskRecord> {
    const EDGE: i32 = 10_000_000;
    let o = rec(Some(v), path)?;
    let width = int(o.get("width"), format_args!("{path}.width"), 1, MAX_SIDE)?;
    let height = int(o.get("height"), format_args!("{path}.height"), 1, MAX_SIDE)?;
    check_area(width, height, path)?;
    Ok(MaskRecord {
        id: id(o.get("id"), format_args!("{path}.id"))?,
        x: int(o.get("x"), format_args!("{path}.x"), -EDGE, EDGE)?,
        y: int(o.get("y"), format_args!("{path}.y"), -EDGE, EDGE)?,
        width,
        height,
    })
}

fn stroke_point(v: &Value, path: Arguments<'_>) -> Checked<StrokePoint> {
    let o = rec(Some(v), path)?;
    Ok(StrokePoint {
        x: num(o.get("x"), format_args!("{path}.x"), -MAX_COORD, MAX_COORD)?,
        y: num(o.get("y"), format_args!("{path}.y"), -MAX_COORD, MAX_COORD)?,
        p: optional(o.get("p"), |v| num(v, format_args!("{path}.p"), 0.0, 1.0))?,
    })
}

fn stroke(v: &Value, path: Arguments<'_>, budget: &mut Budget) -> Checked<BrushStroke> {
    let o = rec(Some(v), path)?;
    let points_path = format_args!("{path}.points");
    let raw = arr(o.get("points"), points_path, MAX_POINTS_PER_STROKE)?;
    budget.hint_points += raw.len();
    if budget.hint_points > MAX_HINT_POINTS_TOTAL {
        return fail(
            path,
            format_args!("hint strokes exceed {MAX_HINT_POINTS_TOTAL} points in total"),
        );
    }
    Ok(BrushStroke {
        points: list(
            o.get("points"),
            points_path,
            MAX_POINTS_PER_STROKE,
            stroke_point,
        )?,
        radius: num(o.get("radius"), format_args!("{path}.radius"), 0.01, 4096.0)?,
        hardness: num(o.get("hardness"), format_args!("{path}.hardness"), 0.0, 1.0)?,
        mode: one_of(
            o.get("mode"),
            StrokeMode::ALL,
            StrokeMode::as_str,
            format_args!("{path}.mode"),
        )?,
    })
}

fn hint(
    v: &Value,
    path: Arguments<'_>,
    masks: &BTreeMap<String, MaskRecord>,
    budget: &mut Budget,
) -> Checked<MaskHint> {
    let o = rec(Some(v), path)?;
    let mask_id = id(o.get("maskId"), format_args!("{path}.maskId"))?;
    if !masks.contains_key(&mask_id) {
        return fail(format_args!("{path}.maskId"), "unknown mask");
    }
    Ok(MaskHint {
        id: id(o.get("id"), format_args!("{path}.id"))?,
        mask_id,
        label: text(o.get("label"), format_args!("{path}.label"), MAX_LABEL)?,
        intent: one_of(
            o.get("intent"),
            HintIntent::ALL,
            HintIntent::as_str,
            format_args!("{path}.intent"),
        )?,
        strokes: list(
            o.get("strokes"),
            format_args!("{path}.strokes"),
            MAX_STROKES_PER_HINT,
            |v, p| stroke(v, p, budget),
        )?,
        bbox: rect(o.get("bbox"), format_args!("{path}.bbox"))?,
        area: num(o.get("area"), format_args!("{path}.area"), 0.0, 1e15)?,
        created_at: num(
            o.get("createdAt"),
            format_args!("{path}.createdAt"),
            0.0,
            1e15,
        )?,
    })
}

fn track(
    v: &Value,
    path: Arguments<'_>,
    layers: &BTreeMap<String, Layer>,
    duration_ms: f64,
    seen: &mut HashSet<(String, AnimProp)>,
    budget: &mut Budget,
) -> Checked<Track> {
    let o = rec(Some(v), path)?;
    let layer_id = id(o.get("layerId"), format_args!("{path}.layerId"))?;
    if !layers.contains_key(&layer_id) {
        return fail(format_args!("{path}.layerId"), "unknown layer");
    }
    let prop = one_of(
        o.get("prop"),
        AnimProp::ALL,
        AnimProp::as_str,
        format_args!("{path}.prop"),
    )?;
    if !seen.insert((layer_id.clone(), prop)) {
        return fail(
            path,
            format_args!("duplicate track for {layer_id}.{}", prop.as_str()),
        );
    }
    let mut previous = -1.0;
    let keys = list(
        o.get("keys"),
        format_args!("{path}.keys"),
        MAX_KEYS - budget.keys,
        |v, p| {
            let k = rec(Some(v), p)?;
            let key = Keyframe {
                t: num(k.get("t"), format_args!("{p}.t"), 0.0, duration_ms)?,
                v: num(
                    k.get("v"),
                    format_args!("{p}.v"),
                    -MAX_PATH_COORD,
                    MAX_PATH_COORD,
                )?,
                ease: ease(k.get("ease"), format_args!("{p}.ease"))?,
            };
            if key.t <= previous {
                return fail(
                    format_args!("{p}.t"),
                    "keys must be strictly increasing in t",
                );
            }
            previous = key.t;
            Ok(key)
        },
    )?;
    budget.keys += keys.len();
    Ok(Track {
        layer_id,
        prop,
        keys,
    })
}

fn timeline(
    v: Option<&Value>,
    path: Arguments<'_>,
    layers: &BTreeMap<String, Layer>,
    budget: &mut Budget,
) -> Checked<Timeline> {
    let o = rec(v, path)?;
    let duration_ms = num(
        o.get("durationMs"),
        format_args!("{path}.durationMs"),
        0.0,
        MAX_DURATION_MS,
    )?;
    let mut seen = HashSet::new();
    let tracks = list(
        o.get("tracks"),
        format_args!("{path}.tracks"),
        MAX_LAYERS * AnimProp::ALL.len(),
        |v, p| track(v, p, layers, duration_ms, &mut seen, budget),
    )?;
    Ok(Timeline {
        fps: num(o.get("fps"), format_args!("{path}.fps"), 1.0, 120.0)?,
        duration_ms,
        looping: boolean(o.get("loop"), format_args!("{path}.loop"))?,
        tracks,
    })
}

/// Every layer must hang off `order` exactly once through parent and children links that agree, with no
/// cycle and bounded depth. Iterative, so a hostile deep tree cannot overflow the stack.
fn check_tree(layers: &BTreeMap<String, Layer>, order: &[String]) -> Checked<()> {
    let at_order = format_args!("doc.order");
    for id in order {
        let Some(l) = layers.get(id) else {
            return fail(at_order, format_args!("unknown layer {id}"));
        };
        if l.parent_id.is_some() {
            return fail(
                at_order,
                format_args!("{id} has a parentId, so it cannot be top-level"),
            );
        }
    }
    for (id, l) in layers {
        if let Some(parent) = &l.parent_id
            && !layers
                .get(parent)
                .is_some_and(|p| p.children().contains(id))
        {
            return fail(
                format_args!("layers.{id}.parentId"),
                "must name a group that lists this layer",
            );
        }
        let mut seen = HashSet::new();
        for c in l.children() {
            let path = format_args!("layers.{id}.children");
            if !seen.insert(c.as_str()) {
                return fail(path, format_args!("duplicate child {c}"));
            }
            if layers.get(c).and_then(|c| c.parent_id.as_ref()) != Some(id) {
                return fail(
                    path,
                    format_args!("{c} must exist and name this group as parentId"),
                );
            }
        }
    }
    let at_layers = format_args!("doc.layers");
    let mut visited = HashSet::new();
    let mut stack: Vec<(&str, usize)> = order.iter().map(|id| (id.as_str(), 1)).collect();
    while let Some((id, depth)) = stack.pop() {
        if !visited.insert(id) {
            return fail(at_layers, format_args!("layer {id} is reachable twice"));
        }
        if depth > MAX_TREE_DEPTH {
            return fail(
                at_layers,
                format_args!("group nesting deeper than {MAX_TREE_DEPTH}"),
            );
        }
        // Both checks above passed for `order` and every child, so the layer exists.
        if let Some(l) = layers.get(id) {
            stack.extend(l.children().iter().map(|c| (c.as_str(), depth + 1)));
        }
    }
    if visited.len() != layers.len() {
        return fail(at_layers, "every layer must be reachable from doc.order");
    }
    Ok(())
}

/// The entries of a file-keyed map, each rebuilt by `read` and keyed by its own id.
fn keyed<T>(
    v: Option<&Value>,
    kind: &str,
    mut read: impl FnMut(&Value, Arguments<'_>) -> Checked<T>,
    own_id: fn(&T) -> &str,
) -> Checked<BTreeMap<String, T>> {
    let entries = rec(v, format_args!("doc.{kind}"))?;
    if entries.len() > MAX_LAYERS {
        return fail(
            format_args!("doc.{kind}"),
            format_args!("too many {kind} (max {MAX_LAYERS})"),
        );
    }
    let mut out = BTreeMap::new();
    for (k, v) in entries {
        key(k, format_args!("doc.{kind}"))?;
        let item = read(v, format_args!("{kind}.{k}"))?;
        if own_id(&item) != k {
            return fail(format_args!("{kind}.{k}.id"), "must equal its key");
        }
        out.insert(k.clone(), item);
    }
    Ok(out)
}

pub(super) fn doc(raw: &Value) -> Checked<Doc> {
    let o = rec(Some(raw), format_args!("doc"))?;
    if o.get("version").and_then(Value::as_f64) != Some(1.0) {
        return fail(format_args!("doc.version"), "must be 1");
    }
    let width = int(o.get("width"), format_args!("doc.width"), 1, MAX_SIDE)?;
    let height = int(o.get("height"), format_args!("doc.height"), 1, MAX_SIDE)?;
    check_area(width, height, format_args!("doc"))?;
    let mut budget = Budget::default();

    let masks = keyed(o.get("masks"), "masks", mask_record, |m| &m.id)?;
    let layers = keyed(
        o.get("layers"),
        "layers",
        |v, p| {
            let l = layer(v, p, &mut budget)?;
            if l.mask_id.as_ref().is_some_and(|m| !masks.contains_key(m)) {
                return fail(format_args!("{p}.maskId"), "unknown mask");
            }
            Ok(l)
        },
        |l| &l.id,
    )?;

    let order = list(
        o.get("order"),
        format_args!("doc.order"),
        MAX_LAYERS,
        |v, p| id(Some(v), p),
    )?;
    check_tree(&layers, &order)?;

    // The array is `doc.hints`, its items are `hints[i]`, as TypeScript names them.
    let hints = arr(o.get("hints"), format_args!("doc.hints"), MAX_HINTS)?
        .iter()
        .enumerate()
        .map(|(i, v)| hint(v, format_args!("hints[{i}]"), &masks, &mut budget))
        .collect::<Checked<Vec<_>>>()?;
    let mut seen = HashSet::new();
    if let Some(h) = hints.iter().find(|h| !seen.insert(h.id.as_str())) {
        return fail(
            format_args!("doc.hints"),
            format_args!("duplicate hint id {}", h.id),
        );
    }

    Ok(Doc {
        version: 1,
        id: id(o.get("id"), format_args!("doc.id"))?,
        name: text(o.get("name"), format_args!("doc.name"), MAX_LABEL)?,
        width,
        height,
        background: match o.get("background") {
            None | Some(Value::Null) => None,
            v => color(v, format_args!("doc.background"))?,
        },
        timeline: timeline(
            o.get("timeline"),
            format_args!("doc.timeline"),
            &layers,
            &mut budget,
        )?,
        layers,
        order,
        masks,
        hints,
    })
}
