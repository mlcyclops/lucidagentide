// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Op validation and the reducer.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Arguments;

use serde_json::Value;

use super::read::{
    Checked, arr, boolean, ease, fail, id, int, key, list, num, one_of, optional, rec, text,
};
use super::{
    MAX_COORD, MAX_DURATION_MS, MAX_PATH_COORD, MAX_ROTATION, MAX_SCALE, MAX_TREE_DEPTH, Refusal,
    new_id,
};
use crate::limits::{MAX_KEYS, MAX_LABEL, MAX_LAYERS, OPS_BATCH_MAX};
use crate::types::{
    AnimProp, BlendMode, DesignOp, Doc, Ease, Keyframe, LabelSource, Layer, LayerData, LayerMeta,
    LayerSource, ParamValue, Request, RequestKind, Track,
};
use crate::util::{clean_text, is_plain_record, js_trim};

const MAX_REQUEST_PARAMS: usize = 32;

/// Op names that would touch pixels. None is a [`DesignOp`]; agents get a specific refusal.
const PIXEL_OPS: [&str; 19] = [
    "paint",
    "erase",
    "fill",
    "brush",
    "draw",
    "pixels",
    "set-pixels",
    "write-pixels",
    "replace-pixels",
    "write-tile",
    "mask",
    "set-mask",
    "stroke",
    "crop",
    "resize",
    "filter",
    "adjust",
    "import-image",
    "set-raster",
];

fn params(v: Option<&Value>, path: Arguments<'_>) -> Checked<BTreeMap<String, ParamValue>> {
    let raw = rec(v, path)?;
    if raw.len() > MAX_REQUEST_PARAMS {
        return fail(
            path,
            format_args!("too many params (max {MAX_REQUEST_PARAMS})"),
        );
    }
    raw.iter()
        .map(|(k, v)| {
            key(k, path)?;
            let at = format_args!("{path}.{k}");
            let value = match v {
                Value::Bool(b) => ParamValue::Bool(*b),
                Value::Number(_) => {
                    ParamValue::Number(num(Some(v), at, -MAX_PATH_COORD, MAX_PATH_COORD)?)
                }
                Value::String(_) => ParamValue::Text(text(Some(v), at, MAX_LABEL)?),
                _ => return fail(at, "must be a number, string, or boolean"),
            };
            Ok((k.clone(), value))
        })
        .collect()
}

#[expect(clippy::too_many_lines, reason = "one short arm per op")]
fn read_op(v: &Value, path: Arguments<'_>) -> Checked<DesignOp> {
    let o = rec(Some(v), path)?;
    let Some(name) = o.get("op").and_then(Value::as_str) else {
        return fail(path, "op must be a string");
    };
    if PIXEL_OPS.contains(&name) {
        return fail(
            path,
            format_args!("pixel edits are not design ops ({name})"),
        );
    }
    let p = format_args!("{path} ({name})");
    let target = || id(o.get("id"), format_args!("{p}.id"));
    let coord = |k: &str| num(o.get(k), format_args!("{p}.{k}"), -MAX_COORD, MAX_COORD);
    let prop = |v| one_of(v, AnimProp::ALL, AnimProp::as_str, format_args!("{p}.prop"));
    Ok(match name {
        "rename" => {
            let name = text(o.get("name"), format_args!("{p}.name"), MAX_LABEL)?;
            if js_trim(&name).is_empty() {
                return fail(format_args!("{p}.name"), "must not be empty");
            }
            DesignOp::Rename {
                id: target()?,
                name,
            }
        }
        "visible" => DesignOp::Visible {
            id: target()?,
            value: boolean(o.get("value"), format_args!("{p}.value"))?,
        },
        "opacity" => DesignOp::Opacity {
            id: target()?,
            value: num(o.get("value"), format_args!("{p}.value"), 0.0, 1.0)?,
        },
        "blend" => DesignOp::Blend {
            id: target()?,
            value: one_of(
                o.get("value"),
                BlendMode::ALL,
                BlendMode::as_str,
                format_args!("{p}.value"),
            )?,
        },
        "reorder" => DesignOp::Reorder {
            id: target()?,
            index: usize::from(int::<u16>(
                o.get("index"),
                format_args!("{p}.index"),
                0,
                u16::try_from(MAX_LAYERS).expect("the layer cap fits u16"),
            )?),
        },
        "move" => DesignOp::Move {
            id: target()?,
            x: coord("x")?,
            y: coord("y")?,
        },
        "transform" => {
            let id = target()?;
            let scale = optional(o.get("scale"), |v| {
                num(v, format_args!("{p}.scale"), 0.0, MAX_SCALE)
            })?;
            let rotation = optional(o.get("rotation"), |v| {
                num(v, format_args!("{p}.rotation"), -MAX_ROTATION, MAX_ROTATION)
            })?;
            if scale.is_none() && rotation.is_none() {
                return fail(p, "needs scale and/or rotation");
            }
            DesignOp::Transform {
                id,
                scale,
                rotation,
            }
        }
        "label" => DesignOp::Label {
            id: target()?,
            label: text(o.get("label"), format_args!("{p}.label"), MAX_LABEL)?,
        },
        "delete" => DesignOp::Delete { id: target()? },
        "group" => {
            let at = format_args!("{p}.ids");
            let ids = list(o.get("ids"), at, MAX_LAYERS, |v, p| id(Some(v), p))?;
            if ids.is_empty() {
                return fail(at, "must not be empty");
            }
            let mut seen = HashSet::new();
            if !ids.iter().all(|i| seen.insert(i.as_str())) {
                return fail(at, "must not repeat");
            }
            let mut name = text(o.get("name"), format_args!("{p}.name"), MAX_LABEL)?;
            if js_trim(&name).is_empty() {
                "Group".clone_into(&mut name);
            }
            DesignOp::Group { ids, name }
        }
        "ungroup" => DesignOp::Ungroup { id: target()? },
        "keyframe" => DesignOp::Keyframe {
            id: target()?,
            prop: prop(o.get("prop"))?,
            t: num(o.get("t"), format_args!("{p}.t"), 0.0, MAX_DURATION_MS)?,
            v: coord("v")?,
            ease: optional(o.get("ease"), |v| ease(v, format_args!("{p}.ease")))?,
        },
        "clear-keyframes" => DesignOp::ClearKeyframes {
            id: target()?,
            prop: optional(o.get("prop"), prop)?,
        },
        "request" => DesignOp::Request(Request {
            kind: one_of(
                o.get("kind"),
                RequestKind::ALL,
                RequestKind::as_str,
                format_args!("{p}.kind"),
            )?,
            target: optional(o.get("target"), |v| id(v, format_args!("{p}.target")))?,
            params: optional(o.get("params"), |v| params(v, format_args!("{p}.params")))?,
        }),
        _ => {
            return fail(path, format_args!("unknown op {}", clean_text(name, 40)));
        }
    })
}

/// Validates an op batch from the wire: capped at [`OPS_BATCH_MAX`], every op rebuilt from known fields.
///
/// # Errors
///
/// One bad op refuses the whole batch.
pub fn validate_ops(raw: &Value) -> Result<Vec<DesignOp>, Refusal> {
    arr(Some(raw), format_args!("ops"), OPS_BATCH_MAX)?
        .iter()
        .enumerate()
        .map(|(i, v)| read_op(v, format_args!("op {i}")))
        .collect()
}

/// Who is editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a permission check: every actor must be handled"
)]
pub enum Actor {
    /// The person at the editor.
    User,
    /// A model: structure only, never a locked layer.
    Agent,
}

/// What [`apply_ops`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The edited copy.
    pub doc: Doc,
    /// Ops that took effect.
    pub applied: usize,
    /// One line per refused op.
    pub errors: Vec<String>,
    /// Pixel work to put to the user; never run here.
    pub requests: Vec<Request>,
}

/// Applies wire ops to a copy of a valid doc. Each op is re-validated, and a refused one adds an error and
/// changes nothing. `request` ops are only collected.
pub fn apply_ops(doc: &Doc, ops: &[Value], actor: Actor) -> Applied {
    let mut out = Applied {
        doc: doc.clone(),
        applied: 0,
        errors: Vec::new(),
        requests: Vec::new(),
    };
    if let Some(over) = ops.len().checked_sub(OPS_BATCH_MAX).filter(|&n| n > 0) {
        out.errors.push(format!(
            "ops: batch capped at {OPS_BATCH_MAX}, {over} op(s) ignored"
        ));
    }
    for (i, raw) in ops.iter().take(OPS_BATCH_MAX).enumerate() {
        match apply_raw(&mut out, raw, actor, i) {
            Ok(()) => {}
            Err(refusal) => out.errors.push(refusal.to_string()),
        }
    }
    out
}

fn apply_raw(out: &mut Applied, raw: &Value, actor: Actor, i: usize) -> Checked<()> {
    let path = format_args!("op {i}");
    let name = is_plain_record(raw).and_then(|o| o.get("op")?.as_str());
    if let Some(name) = name.filter(|n| actor == Actor::Agent && PIXEL_OPS.contains(n)) {
        return fail(
            path,
            format_args!("agents may not edit pixels ({name}); ask with a request op instead"),
        );
    }
    match read_op(raw, path)? {
        DesignOp::Request(request) => out.requests.push(request),
        op => {
            // `name` is Some: `read_op` accepted the record.
            let name = name.unwrap_or_default();
            apply_one(&mut out.doc, op, actor, format_args!("op {i} ({name})"))?;
            out.applied += 1;
        }
    }
    Ok(())
}

/// The layer, if it may be edited: agents are refused every op on a locked layer, and `geometry` ops
/// (move, transform, delete, keys, ungroup) are refused for everyone.
fn editable<'a>(
    doc: &'a mut Doc,
    id: &str,
    actor: Actor,
    edit: Edit,
    path: Arguments<'_>,
) -> Checked<&'a mut Layer> {
    let Some(layer) = doc.layers.get_mut(id) else {
        return fail(path, format_args!("unknown layer {id}"));
    };
    if layer.locked && (actor == Actor::Agent || edit == Edit::Geometry) {
        return fail(path, format_args!("layer {id} is locked"));
    }
    Ok(layer)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Appearance,
    Geometry,
}

fn siblings<'a>(doc: &'a Doc, parent: Option<&str>) -> &'a [String] {
    match parent {
        None => &doc.order,
        Some(p) => doc.layers.get(p).map_or(&[], Layer::children),
    }
}

fn set_siblings(doc: &mut Doc, parent: Option<&str>, list: Vec<String>) {
    let Some(parent) = parent else {
        doc.order = list;
        return;
    };
    if let Some(Layer {
        data: LayerData::Group { children },
        ..
    }) = doc.layers.get_mut(parent)
    {
        *children = list;
    }
}

/// The locked layer among `ids`, when an agent is asking.
fn locked_for<'a>(
    doc: &Doc,
    actor: Actor,
    mut ids: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    if actor != Actor::Agent {
        return None;
    }
    ids.find(|id| doc.layers.get(*id).is_some_and(|l| l.locked))
}

fn ancestor_depth(doc: &Doc, id: Option<&str>) -> usize {
    std::iter::successors(id, |&cur| doc.layers.get(cur)?.parent_id.as_deref())
        .take(MAX_TREE_DEPTH + 2)
        .count()
}

fn subtree_height(doc: &Doc, id: &str) -> usize {
    let mut max = 0;
    let mut stack = vec![(id, 1)];
    while let Some((cur, height)) = stack.pop() {
        max = max.max(height);
        if let Some(l) = doc.layers.get(cur)
            && height <= MAX_TREE_DEPTH
        {
            stack.extend(l.children().iter().map(|c| (c.as_str(), height + 1)));
        }
    }
    max
}

/// `id` and everything under it, in the order the TypeScript's `Set` holds them.
fn descendants<'a>(doc: &'a Doc, id: &'a str) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        if !seen.insert(cur) {
            continue;
        }
        out.push(cur);
        if let Some(l) = doc.layers.get(cur) {
            stack.extend(l.children().iter().map(String::as_str));
        }
    }
    out
}

fn key_range(prop: AnimProp, v: f64, path: Arguments<'_>) -> Checked<()> {
    match prop {
        AnimProp::Opacity if !(0.0..=1.0).contains(&v) => {
            fail(path, "opacity keys must be in 0..1")
        }
        AnimProp::Scale if !(0.0..=MAX_SCALE).contains(&v) => {
            fail(path, format_args!("scale keys must be in 0..{MAX_SCALE}"))
        }
        AnimProp::Rotation if v.abs() > MAX_ROTATION => fail(
            path,
            format_args!("rotation keys must be within +-{MAX_ROTATION}"),
        ),
        _ => Ok(()),
    }
}

fn meta_of(layer: &mut Layer) -> &mut LayerMeta {
    layer.meta.get_or_insert_default()
}

/// Every refusal comes before the first write, so a refused op leaves the doc as it was.
fn apply_one(doc: &mut Doc, op: DesignOp, actor: Actor, path: Arguments<'_>) -> Checked<()> {
    match op {
        DesignOp::Rename { id, name } => {
            let l = editable(doc, &id, actor, Edit::Appearance, path)?;
            l.name = name;
            // An agent's name is model output: the source flips to "agent" (unless it already came from a
            // model or a file) so the agent manifest treats the name as untrusted.
            let source = l.meta.as_ref().and_then(|m| m.source);
            if actor == Actor::Agent && matches!(source, None | Some(LayerSource::User)) {
                meta_of(l).source = Some(LayerSource::Agent);
            }
        }
        DesignOp::Visible { id, value } => {
            editable(doc, &id, actor, Edit::Appearance, path)?.visible = value;
        }
        DesignOp::Opacity { id, value } => {
            editable(doc, &id, actor, Edit::Appearance, path)?.opacity = value;
        }
        DesignOp::Blend { id, value } => {
            editable(doc, &id, actor, Edit::Appearance, path)?.blend = value;
        }
        DesignOp::Move { id, x, y } => {
            let l = editable(doc, &id, actor, Edit::Geometry, path)?;
            (l.x, l.y) = (x, y);
        }
        DesignOp::Transform {
            id,
            scale,
            rotation,
        } => {
            let l = editable(doc, &id, actor, Edit::Geometry, path)?;
            l.scale = scale.unwrap_or(l.scale);
            l.rotation = rotation.unwrap_or(l.rotation);
        }
        DesignOp::Label { id, label } => {
            let meta = meta_of(editable(doc, &id, actor, Edit::Appearance, path)?);
            meta.label = Some(label);
            meta.label_source = Some(match actor {
                Actor::Agent => LabelSource::Model,
                Actor::User => LabelSource::User,
            });
        }
        DesignOp::Reorder { id, index } => {
            let parent = editable(doc, &id, actor, Edit::Appearance, path)?
                .parent_id
                .clone();
            let mut list = siblings(doc, parent.as_deref()).to_vec();
            list.retain(|x| *x != id);
            list.insert(index.min(list.len()), id);
            set_siblings(doc, parent.as_deref(), list);
        }
        DesignOp::Delete { id } => delete(doc, &id, actor, path)?,
        DesignOp::Group { ids, name } => group(doc, &ids, name, actor, path)?,
        DesignOp::Ungroup { id } => ungroup(doc, &id, actor, path)?,
        DesignOp::Keyframe {
            id,
            prop,
            t,
            v,
            ease,
        } => {
            editable(doc, &id, actor, Edit::Geometry, path)?;
            let duration = doc.timeline.duration_ms;
            if t > duration {
                return fail(
                    path,
                    format_args!("t {t} is past the timeline duration {duration}"),
                );
            }
            key_range(prop, v, path)?;
            let key = Keyframe {
                t,
                v,
                ease: ease.unwrap_or(Ease::Linear),
            };
            keyframe(doc, id, prop, key, path)?;
        }
        DesignOp::ClearKeyframes { id, prop } => {
            editable(doc, &id, actor, Edit::Geometry, path)?;
            doc.timeline
                .tracks
                .retain(|t| t.layer_id != id || prop.is_some_and(|p| t.prop != p));
        }
        DesignOp::Request(_) => unreachable!("requests are collected by the caller"),
    }
    Ok(())
}

fn keyframe(
    doc: &mut Doc,
    layer_id: String,
    prop: AnimProp,
    key: Keyframe,
    path: Arguments<'_>,
) -> Checked<()> {
    let total: usize = doc.timeline.tracks.iter().map(|t| t.keys.len()).sum();
    let tracks = &mut doc.timeline.tracks;
    let at_track = tracks
        .iter()
        .position(|t| t.layer_id == layer_id && t.prop == prop);
    let keys: &[Keyframe] = at_track.map_or(&[], |i| &tracks[i].keys);
    let at = keys.partition_point(|k| k.t < key.t);
    // A key at the same time is replaced: not before the new one and not after it.
    let replaces = keys.get(at).is_some_and(|k| k.t <= key.t);
    if !replaces && total + 1 > MAX_KEYS {
        return fail(path, format_args!("keyframe cap {MAX_KEYS} reached"));
    }
    match at_track {
        Some(i) if replaces => tracks[i].keys[at] = key,
        Some(i) => tracks[i].keys.insert(at, key),
        None => tracks.push(Track {
            layer_id,
            prop,
            keys: vec![key],
        }),
    }
    Ok(())
}

fn delete(doc: &mut Doc, id: &str, actor: Actor, path: Arguments<'_>) -> Checked<()> {
    let parent = editable(doc, id, actor, Edit::Geometry, path)?
        .parent_id
        .clone();
    let walk = descendants(doc, id);
    if let Some(locked) = locked_for(doc, actor, walk.iter().copied()) {
        return fail(path, format_args!("descendant {locked} is locked"));
    }
    let gone: HashSet<String> = walk.into_iter().map(str::to_owned).collect();
    let mut list = siblings(doc, parent.as_deref()).to_vec();
    list.retain(|x| x != id);
    set_siblings(doc, parent.as_deref(), list);
    doc.layers.retain(|k, _| !gone.contains(k));
    doc.timeline.tracks.retain(|t| !gone.contains(&t.layer_id));
    Ok(())
}

fn group(
    doc: &mut Doc,
    ids: &[String],
    name: String,
    actor: Actor,
    path: Arguments<'_>,
) -> Checked<()> {
    let mut members = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(l) = doc.layers.get(id) else {
            return fail(path, format_args!("unknown layer {id}"));
        };
        members.push(l);
    }
    let parent = members.first().and_then(|m| m.parent_id.clone());
    for m in &members {
        if m.parent_id != parent {
            return fail(path, "grouped layers must share one parent");
        }
        if actor == Actor::Agent && m.locked {
            return fail(path, format_args!("layer {} is locked", m.id));
        }
    }
    if doc.layers.len() + 1 > MAX_LAYERS {
        return fail(path, format_args!("layer cap {MAX_LAYERS} reached"));
    }
    let height = ids
        .iter()
        .map(|id| subtree_height(doc, id))
        .max()
        .unwrap_or(0);
    if ancestor_depth(doc, parent.as_deref()) + 1 + height > MAX_TREE_DEPTH {
        return fail(
            path,
            format_args!("group nesting deeper than {MAX_TREE_DEPTH}"),
        );
    }
    let members: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let list = siblings(doc, parent.as_deref());
    let is_member = |x: &String| members.contains(x.as_str());
    let top = list.iter().rposition(is_member).unwrap_or(0);
    // The group takes the place of the topmost member.
    let insert_at = list[..top].iter().filter(|x| !is_member(x)).count();
    let (ordered, mut rest): (Vec<String>, Vec<String>) = list.iter().cloned().partition(is_member);
    let mut group_id = new_id("group");
    while doc.layers.contains_key(&group_id) {
        group_id = new_id("group");
    }
    rest.insert(insert_at.min(rest.len()), group_id.clone());
    for id in ids {
        if let Some(l) = doc.layers.get_mut(id) {
            l.parent_id = Some(group_id.clone());
        }
    }
    let group = Layer {
        id: group_id.clone(),
        name,
        visible: true,
        locked: false,
        opacity: 1.0,
        blend: BlendMode::Normal,
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        rotation: 0.0,
        anchor_x: 0.0,
        anchor_y: 0.0,
        mask_id: None,
        parent_id: parent.clone(),
        meta: Some(LayerMeta {
            source: Some(match actor {
                Actor::Agent => LayerSource::Agent,
                Actor::User => LayerSource::User,
            }),
            ..LayerMeta::default()
        }),
        data: LayerData::Group { children: ordered },
    };
    doc.layers.insert(group_id, group);
    set_siblings(doc, parent.as_deref(), rest);
    Ok(())
}

#[expect(
    clippy::float_cmp,
    reason = "only the exact identity transform may be dropped"
)]
fn ungroup(doc: &mut Doc, id: &str, actor: Actor, path: Arguments<'_>) -> Checked<()> {
    let Some(g) = doc.layers.get(id) else {
        return fail(path, format_args!("unknown layer {id}"));
    };
    let LayerData::Group { children } = &g.data else {
        return fail(path, format_args!("{id} is not a group"));
    };
    if g.locked {
        return fail(path, format_args!("layer {id} is locked"));
    }
    if g.scale != 1.0 || g.rotation != 0.0 {
        return fail(
            path,
            "reset the group's scale and rotation before ungrouping",
        );
    }
    if doc.timeline.tracks.iter().any(|t| t.layer_id == id) {
        return fail(path, "clear the group's keyframes before ungrouping");
    }
    if let Some(locked) = locked_for(doc, actor, children.iter().map(String::as_str)) {
        return fail(path, format_args!("child {locked} is locked"));
    }
    let Some(g) = doc.layers.remove(id) else {
        return Ok(());
    };
    let LayerData::Group { children } = g.data else {
        return Ok(());
    };
    for c in &children {
        if let Some(child) = doc.layers.get_mut(c) {
            child.x += g.x;
            child.y += g.y;
            child.opacity *= g.opacity;
            child.visible &= g.visible;
            child.parent_id.clone_from(&g.parent_id);
        }
    }
    // The children's x, y and opacity tracks move with the baked group transform.
    for t in &mut doc.timeline.tracks {
        if !children.contains(&t.layer_id) {
            continue;
        }
        let (add, mul) = match t.prop {
            AnimProp::X => (g.x, 1.0),
            AnimProp::Y => (g.y, 1.0),
            AnimProp::Opacity => (0.0, g.opacity),
            AnimProp::Scale | AnimProp::Rotation => continue,
        };
        for k in &mut t.keys {
            k.v = k.v * mul + add;
        }
    }
    let mut list = siblings(doc, g.parent_id.as_deref()).to_vec();
    let at = list.iter().position(|x| x == id);
    list.retain(|x| x != id);
    let at = at.unwrap_or(list.len()).min(list.len());
    list.splice(
        at..at,
        children.into_iter().filter(|c| doc.layers.contains_key(c)),
    );
    set_siblings(doc, g.parent_id.as_deref(), list);
    Ok(())
}
