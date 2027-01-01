// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Document creation, fail-closed validation and the op reducer (`doc.ts`).
//!
//! Three trust boundaries meet here:
//! * [`validate_doc`]: a doc from disk, the renderer or the server is rebuilt field by field into a fresh
//!   value (capped strings, finite numbers, valid ids). Anything unexpected is a refusal, never a repair.
//! * [`validate_ops`]: an agent's op batch is checked the same way before it is queued.
//! * [`apply_ops`]: an agent edits STRUCTURE only. Pixel work does not exist as an op; agents ask with a
//!   `request` op, which is only collected here and needs the user's approval.

use std::collections::{BTreeMap, HashSet};
use std::hash::{BuildHasher, RandomState};

use serde_json::Value;

use crate::color::normalize_color;
use crate::limits::{MAX_LABEL, MAX_LAYERS, MAX_RASTER_PIXELS, MAX_SIDE};
use crate::types::{Doc, Layer, Timeline};
use crate::util::clean_text;

mod ops;
mod read;

pub use ops::{Actor, Applied, apply_ops, validate_ops};

const MAX_COORD: f64 = 1e7;
const MAX_PATH_COORD: f64 = 1e9;
const MAX_SCALE: f64 = 1000.0;
const MAX_ROTATION: f64 = 36_000.0;
const MAX_DURATION_MS: f64 = 3_600_000.0;
const MAX_TREE_DEPTH: usize = 32;

/// Why a document or an op batch was refused, as `<path>: <reason>`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refusal(String);

/// Structural validation. Returns a freshly built doc with cleaned strings; unknown fields are dropped.
///
/// # Errors
///
/// The first field that is missing, mistyped, out of range or inconsistent.
pub fn validate_doc(raw: &Value) -> Result<Doc, Refusal> {
    read::doc(raw)
}

/// `<prefix>_<10 base36 chars>`; the prefix is reduced to 16 of `[A-Za-z0-9_-]`. Unique, not secret.
pub fn new_id(prefix: &str) -> String {
    let mut id: String = prefix
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(16)
        .collect();
    if id.is_empty() {
        id.push_str("id");
    }
    id.push('_');
    // `RandomState` is seeded from the OS and differs on every `new`.
    let seed = RandomState::new();
    for i in 0..10_u8 {
        // Below 36, so both conversions succeed.
        let digit = u32::try_from(seed.hash_one(i) % 36).unwrap_or(0);
        id.push(char::from_digit(digit, 36).unwrap_or('0'));
    }
    id
}

/// A blank document.
///
/// # Errors
///
/// A side or area outside the limits, or a background that is not a hex or `rgb()` color.
pub fn create_doc(
    name: &str,
    width: u32,
    height: u32,
    background: Option<&str>,
) -> Result<Doc, Refusal> {
    let side = 1..=MAX_SIDE;
    if !side.contains(&width) || !side.contains(&height) {
        return Err(Refusal(format!(
            "createDoc: width and height must be integers in 1..{MAX_SIDE}"
        )));
    }
    if u64::from(width) * u64::from(height) > MAX_RASTER_PIXELS {
        return Err(Refusal(format!(
            "createDoc: area exceeds {MAX_RASTER_PIXELS} px"
        )));
    }
    let background = background
        .map(|c| {
            normalize_color(c).ok_or_else(|| {
                Refusal("createDoc: background must be a #hex or rgb()/rgba() color".to_owned())
            })
        })
        .transpose()?;
    let mut name = clean_text(name, MAX_LABEL);
    if name.is_empty() {
        "Untitled".clone_into(&mut name);
    }
    Ok(Doc {
        version: 1,
        id: new_id("doc"),
        name,
        width,
        height,
        background,
        layers: BTreeMap::new(),
        order: Vec::new(),
        masks: BTreeMap::new(),
        hints: Vec::new(),
        timeline: Timeline {
            fps: 30.0,
            duration_ms: 3000.0,
            looping: true,
            tracks: Vec::new(),
        },
    })
}

/// A layer in drawing order.
#[derive(Debug, Clone, Copy)]
pub struct Flat<'a> {
    /// The layer.
    pub layer: &'a Layer,
    /// 0 for a top-level layer.
    pub depth: usize,
    /// Position in the flattened list.
    pub z: usize,
}

/// Layers bottom to top with groups expanded, a group before its children. Cycle-safe and iterative.
pub fn flatten_layers(doc: &Doc) -> Vec<Flat<'_>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<(&str, usize)> = doc.order.iter().rev().map(|id| (id.as_str(), 0)).collect();
    while out.len() < MAX_LAYERS {
        let Some((id, depth)) = stack.pop() else {
            break;
        };
        let Some(layer) = doc.layers.get(id) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        out.push(Flat {
            layer,
            depth,
            z: out.len(),
        });
        if depth < MAX_TREE_DEPTH {
            stack.extend(
                layer
                    .children()
                    .iter()
                    .rev()
                    .map(|c| (c.as_str(), depth + 1)),
            );
        }
    }
    out
}
