// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The shared document model (`types.ts`). It serializes to the JSON the Electron renderer and the engine
//! read; the only way in from untrusted JSON is [`crate::doc::validate_doc`] and
//! [`crate::doc::validate_ops`], so none of these types implement `Deserialize`.

use std::collections::BTreeMap;

use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::jsnum::{self, Js};

/// A closed set of wire strings: the enum, `ALL`, `as_str` and `Serialize`.
macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[expect(clippy::exhaustive_enums, reason = "closed set of the file format: a match must fail to compile on a new variant")]
        pub enum $name {
            $($(#[$vmeta])* #[doc = concat!("`", $word, "`")] $variant),+
        }

        impl $name {
            /// Every value, in the TypeScript's order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The wire string.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $word),+
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }
    };
}

words! {
    /// The 16 W3C blend modes.
    BlendMode {
        Normal = "normal", Multiply = "multiply", Screen = "screen", Overlay = "overlay",
        Darken = "darken", Lighten = "lighten", ColorDodge = "color-dodge", ColorBurn = "color-burn",
        HardLight = "hard-light", SoftLight = "soft-light", Difference = "difference",
        Exclusion = "exclusion", Hue = "hue", Saturation = "saturation", Color = "color",
        Luminosity = "luminosity",
    }
}

words! {
    /// A layer property a timeline track can animate.
    AnimProp { X = "x", Y = "y", Scale = "scale", Rotation = "rotation", Opacity = "opacity" }
}

words! {
    /// What the user wants done with a traced region.
    HintIntent { Isolate = "isolate", Remove = "remove", Keep = "keep", Refine = "refine" }
}

words! {
    /// Pixel work an agent may ask the user to approve.
    RequestKind {
        Decompose = "decompose", SegmentHint = "segment-hint", Matte = "matte", Upscale = "upscale",
        Vectorize = "vectorize", Label = "label",
    }
}

words! {
    /// Where a layer came from.
    LayerSource { User = "user", Decompose = "decompose", Segment = "segment", Import = "import", Agent = "agent" }
}

words! {
    /// Who wrote a label. `Model` labels are untrusted.
    LabelSource { User = "user", Model = "model" }
}

words! {
    /// The three layer kinds.
    LayerKind { Raster = "raster", Vector = "vector", Group = "group" }
}

words! {
    /// Vector shape kinds.
    ShapeKind { Path = "path", Rect = "rect", Ellipse = "ellipse", Text = "text" }
}

words! {
    /// Stroke end cap.
    LineCap { Butt = "butt", Round = "round", Square = "square" }
}

words! {
    /// Stroke corner join.
    LineJoin { Miter = "miter", Round = "round", Bevel = "bevel" }
}

words! {
    /// Font family of a text shape.
    FontFamily { SansSerif = "sans-serif", Serif = "serif", Monospace = "monospace" }
}

words! {
    /// Whether a brush stroke adds to or cuts from a mask.
    StrokeMode { Add = "add", Subtract = "subtract" }
}

/// An axis-aligned rectangle in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rect {
    /// Left.
    #[serde(serialize_with = "jsnum::num")]
    pub x: f64,
    /// Top.
    #[serde(serialize_with = "jsnum::num")]
    pub y: f64,
    /// Width.
    #[serde(serialize_with = "jsnum::num")]
    pub w: f64,
    /// Height.
    #[serde(serialize_with = "jsnum::num")]
    pub h: f64,
}

/// Straight (non-premultiplied) RGBA8, row-major, `rgba.len() == width * height * 4`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterData {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Four bytes a pixel.
    pub rgba: Vec<u8>,
}

/// 0..255 coverage, row-major, `alpha.len() == width * height`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskData {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// One byte a pixel.
    pub alpha: Vec<u8>,
}

/// Facts about a layer's origin.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerMeta {
    /// Where the layer came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<LayerSource>,
    /// Display label; UNTRUSTED when `label_source` is `Model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Who wrote the label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_source: Option<LabelSource>,
    /// 0..1.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::opt")]
    pub confidence: Option<f64>,
    /// 0 near .. 1 far (from a depth model), for ordering.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::opt")]
    pub depth: Option<f64>,
    /// In document pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bbox: Option<Rect>,
    /// Covered pixels.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::opt")]
    pub area: Option<f64>,
}

/// One layer: the fields every kind has, plus [`LayerData`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Layer {
    /// Unique in the document; the key of [`Doc::layers`] and of its pixels in a tile store.
    pub id: String,
    /// Shown in the layers panel.
    pub name: String,
    /// Drawn or not.
    pub visible: bool,
    /// Refuses geometry edits, and every edit by an agent.
    pub locked: bool,
    /// 0..1.
    #[serde(serialize_with = "jsnum::num")]
    pub opacity: f64,
    /// Blend mode.
    pub blend: BlendMode,
    /// Offset of the layer origin in document pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub x: f64,
    /// Offset of the layer origin in document pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub y: f64,
    /// Uniform scale about the anchor.
    #[serde(serialize_with = "jsnum::num")]
    pub scale: f64,
    /// Degrees about the anchor.
    #[serde(serialize_with = "jsnum::num")]
    pub rotation: f64,
    /// In layer pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub anchor_x: f64,
    /// In layer pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub anchor_y: f64,
    /// Key of [`Doc::masks`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_id: Option<String>,
    /// The group that lists this layer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Origin facts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<LayerMeta>,
    /// What the kind adds.
    #[serde(flatten)]
    pub data: LayerData,
}

impl Layer {
    /// The kind tag.
    pub const fn kind(&self) -> LayerKind {
        match self.data {
            LayerData::Raster { .. } => LayerKind::Raster,
            LayerData::Vector { .. } => LayerKind::Vector,
            LayerData::Group { .. } => LayerKind::Group,
        }
    }

    /// The child ids of a group; empty for the other kinds.
    pub fn children(&self) -> &[String] {
        match &self.data {
            LayerData::Group { children } => children,
            _ => &[],
        }
    }
}

/// The kind-specific part of a [`Layer`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set of the file format: a match must fail to compile on a new variant"
)]
pub enum LayerData {
    /// Pixels live in a tile store keyed by the layer id.
    Raster {
        /// Pixels across.
        width: u32,
        /// Pixels down.
        height: u32,
    },
    /// Shapes, bottom to top.
    Vector {
        /// The shapes.
        shapes: Vec<VShape>,
    },
    /// A folder of layers.
    Group {
        /// Child ids, bottom to top.
        children: Vec<String>,
    },
}

/// One path command.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "c")]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set of the file format: a match must fail to compile on a new variant"
)]
pub enum PathCmd {
    /// Move to.
    M {
        /// End x.
        #[serde(serialize_with = "jsnum::num")]
        x: f64,
        /// End y.
        #[serde(serialize_with = "jsnum::num")]
        y: f64,
    },
    /// Line to.
    L {
        /// End x.
        #[serde(serialize_with = "jsnum::num")]
        x: f64,
        /// End y.
        #[serde(serialize_with = "jsnum::num")]
        y: f64,
    },
    /// Cubic curve to.
    C {
        /// First control x.
        #[serde(serialize_with = "jsnum::num")]
        x1: f64,
        /// First control y.
        #[serde(serialize_with = "jsnum::num")]
        y1: f64,
        /// Second control x.
        #[serde(serialize_with = "jsnum::num")]
        x2: f64,
        /// Second control y.
        #[serde(serialize_with = "jsnum::num")]
        y2: f64,
        /// End x.
        #[serde(serialize_with = "jsnum::num")]
        x: f64,
        /// End y.
        #[serde(serialize_with = "jsnum::num")]
        y: f64,
    },
    /// Quadratic curve to.
    Q {
        /// Control x.
        #[serde(serialize_with = "jsnum::num")]
        x1: f64,
        /// Control y.
        #[serde(serialize_with = "jsnum::num")]
        y1: f64,
        /// End x.
        #[serde(serialize_with = "jsnum::num")]
        x: f64,
        /// End y.
        #[serde(serialize_with = "jsnum::num")]
        y: f64,
    },
    /// Close the subpath.
    Z,
}

/// Fill and stroke of a shape. Colors are `#rrggbb` or `#rrggbbaa`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VPaint {
    /// Fill color, or none.
    pub fill: Option<String>,
    /// Stroke color, or none.
    pub stroke: Option<String>,
    /// Stroke width in pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub stroke_width: f64,
    /// 0..1.
    #[serde(serialize_with = "jsnum::num")]
    pub opacity: f64,
    /// End cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_cap: Option<LineCap>,
    /// Corner join.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_join: Option<LineJoin>,
}

/// The text of a text shape.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShapeText {
    /// At most [`crate::limits::MAX_TEXT`] UTF-16 units.
    pub content: String,
    /// Font size in pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub size: f64,
    /// Font family.
    pub family: FontFamily,
}

/// One vector shape. A validated path has `d`, a rect or ellipse has `rect`, a text has `text`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VShape {
    /// Unique in its layer.
    pub id: String,
    /// What to draw.
    pub kind: ShapeKind,
    /// Fill and stroke.
    pub paint: VPaint,
    /// Path commands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub d: Option<Vec<PathCmd>>,
    /// Box of a rect or ellipse.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    /// Corner radius.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::opt")]
    pub rx: Option<f64>,
    /// Text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<ShapeText>,
    /// Affine `[a, b, c, d, e, f]` in SVG matrix order.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::six")]
    pub transform: Option<[f64; 6]>,
}

/// Where a mask sits. Pixels live in a tile store keyed `mask:<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MaskRecord {
    /// Key of [`Doc::masks`].
    pub id: String,
    /// Left in document pixels.
    pub x: i32,
    /// Top in document pixels.
    pub y: i32,
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
}

/// One sample of a brush stroke.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct StrokePoint {
    /// Document x.
    #[serde(serialize_with = "jsnum::num")]
    pub x: f64,
    /// Document y.
    #[serde(serialize_with = "jsnum::num")]
    pub y: f64,
    /// Pen pressure 0..1.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::opt")]
    pub p: Option<f64>,
}

/// A brush stroke of a mask hint.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BrushStroke {
    /// Samples in order.
    pub points: Vec<StrokePoint>,
    /// Brush radius in pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub radius: f64,
    /// 0 soft .. 1 hard.
    #[serde(serialize_with = "jsnum::num")]
    pub hardness: f64,
    /// Add or subtract.
    pub mode: StrokeMode,
}

/// What the USER traced and typed; the agent's instruction source.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskHint {
    /// Unique among the hints.
    pub id: String,
    /// Key of [`Doc::masks`].
    pub mask_id: String,
    /// The user's words.
    pub label: String,
    /// What to do with the region.
    pub intent: HintIntent,
    /// The traced strokes.
    pub strokes: Vec<BrushStroke>,
    /// Bounds of the region.
    pub bbox: Rect,
    /// Covered pixels.
    #[serde(serialize_with = "jsnum::num")]
    pub area: f64,
    /// Epoch milliseconds.
    #[serde(serialize_with = "jsnum::num")]
    pub created_at: f64,
}

/// Easing of the segment that starts at a keyframe.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set of the file format: a match must fail to compile on a new variant"
)]
pub enum Ease {
    /// `linear`
    Linear,
    /// `hold`: keeps the value until the next key.
    Hold,
    /// `ease`
    Ease,
    /// `ease-in`
    EaseIn,
    /// `ease-out`
    EaseOut,
    /// `ease-in-out`
    EaseInOut,
    /// `cubic-bezier(x1, y1, x2, y2)`
    Cubic([f64; 4]),
}

impl Ease {
    const NAMED: [(&'static str, Self); 6] = [
        ("linear", Self::Linear),
        ("hold", Self::Hold),
        ("ease", Self::Ease),
        ("ease-in", Self::EaseIn),
        ("ease-out", Self::EaseOut),
        ("ease-in-out", Self::EaseInOut),
    ];

    /// Reads a well-formed ease: a name, or `{ "cubic": [x1, y1, x2, y2] }` with `x1`, `x2` in 0..1 and
    /// `y1`, `y2` within +-10 (`isEase`).
    pub fn from_json(v: &Value) -> Option<Self> {
        if let Some(name) = v.as_str() {
            return Self::NAMED
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, e)| *e);
        }
        let c = v.as_object()?.get("cubic")?.as_array()?;
        let [x1, y1, x2, y2] = c.as_slice() else {
            return None;
        };
        let c = [x1.as_f64()?, y1.as_f64()?, x2.as_f64()?, y2.as_f64()?];
        let unit = 0.0..=1.0;
        (unit.contains(&c[0]) && unit.contains(&c[2]) && c[1].abs() <= 10.0 && c[3].abs() <= 10.0)
            .then_some(Self::Cubic(c))
    }
}

impl Serialize for Ease {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if let Self::Cubic(c) = self {
            let mut map = s.serialize_map(Some(1))?;
            map.serialize_entry("cubic", &c.map(Js))?;
            return map.end();
        }
        let name = Self::NAMED.iter().find(|(_, e)| e == self).map(|(n, _)| *n);
        s.serialize_str(name.expect("every ease but Cubic is named"))
    }
}

/// A value at a time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Keyframe {
    /// Milliseconds.
    #[serde(serialize_with = "jsnum::num")]
    pub t: f64,
    /// Value of the property.
    #[serde(serialize_with = "jsnum::num")]
    pub v: f64,
    /// Easing towards the next key.
    pub ease: Ease,
}

/// The keys of one property of one layer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// Animated layer.
    pub layer_id: String,
    /// Animated property.
    pub prop: AnimProp,
    /// Strictly increasing in `t`.
    pub keys: Vec<Keyframe>,
}

/// Motion settings and tracks.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    /// Frames per second, 1..120.
    #[serde(serialize_with = "jsnum::num")]
    pub fps: f64,
    /// Length.
    #[serde(serialize_with = "jsnum::num")]
    pub duration_ms: f64,
    /// Plays again from the start.
    #[serde(rename = "loop")]
    pub looping: bool,
    /// At most one per layer and property.
    pub tracks: Vec<Track>,
}

/// The design document (`DesignDoc`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Doc {
    /// Always 1.
    pub version: u8,
    /// Document id.
    pub id: String,
    /// Shown in the title.
    pub name: String,
    /// Canvas width.
    pub width: u32,
    /// Canvas height.
    pub height: u32,
    /// `#rrggbb`, `#rrggbbaa`, or transparent.
    pub background: Option<String>,
    /// Every layer by id.
    pub layers: BTreeMap<String, Layer>,
    /// Top-level ids, bottom to top.
    pub order: Vec<String>,
    /// Every mask by id.
    pub masks: BTreeMap<String, MaskRecord>,
    /// The user's traced hints.
    pub hints: Vec<MaskHint>,
    /// Motion.
    pub timeline: Timeline,
}

/// A value of a request parameter.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set of the file format: a match must fail to compile on a new variant"
)]
pub enum ParamValue {
    /// A flag.
    Bool(bool),
    /// A number.
    Number(f64),
    /// Cleaned text.
    Text(String),
}

impl Serialize for ParamValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Bool(b) => s.serialize_bool(*b),
            Self::Number(n) => Js(*n).serialize(s),
            Self::Text(t) => s.serialize_str(t),
        }
    }
}

/// Pixel work an agent asks for; the UI shows it for approval and nothing else runs it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Request {
    /// What to run.
    pub kind: RequestKind,
    /// The layer to run it on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Extra settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<BTreeMap<String, ParamValue>>,
}

/// One edit of the document's structure. No op touches pixels.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set of the file format: a match must fail to compile on a new variant"
)]
pub enum DesignOp {
    /// Sets a layer's name.
    Rename {
        /// Layer.
        id: String,
        /// New name, not blank.
        name: String,
    },
    /// Shows or hides.
    Visible {
        /// Layer.
        id: String,
        /// Shown.
        value: bool,
    },
    /// Sets the opacity.
    Opacity {
        /// Layer.
        id: String,
        /// 0..1.
        #[serde(serialize_with = "jsnum::num")]
        value: f64,
    },
    /// Sets the blend mode.
    Blend {
        /// Layer.
        id: String,
        /// Mode.
        value: BlendMode,
    },
    /// Moves within its siblings.
    Reorder {
        /// Layer.
        id: String,
        /// Position from the bottom, clamped.
        index: usize,
    },
    /// Sets the offset.
    Move {
        /// Layer.
        id: String,
        /// Document x.
        #[serde(serialize_with = "jsnum::num")]
        x: f64,
        /// Document y.
        #[serde(serialize_with = "jsnum::num")]
        y: f64,
    },
    /// Sets scale and/or rotation.
    Transform {
        /// Layer.
        id: String,
        /// Scale.
        #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::opt")]
        scale: Option<f64>,
        /// Degrees.
        #[serde(skip_serializing_if = "Option::is_none", serialize_with = "jsnum::opt")]
        rotation: Option<f64>,
    },
    /// Sets the display label.
    Label {
        /// Layer.
        id: String,
        /// Label.
        label: String,
    },
    /// Removes a layer and its descendants.
    Delete {
        /// Layer.
        id: String,
    },
    /// Folds siblings into a new group.
    Group {
        /// Members.
        ids: Vec<String>,
        /// Group name.
        name: String,
    },
    /// Dissolves a group, baking its transform into the children.
    Ungroup {
        /// Group.
        id: String,
    },
    /// Adds or replaces a key.
    Keyframe {
        /// Layer.
        id: String,
        /// Property.
        prop: AnimProp,
        /// Milliseconds.
        #[serde(serialize_with = "jsnum::num")]
        t: f64,
        /// Value.
        #[serde(serialize_with = "jsnum::num")]
        v: f64,
        /// Easing; linear when absent.
        #[serde(skip_serializing_if = "Option::is_none")]
        ease: Option<Ease>,
    },
    /// Removes a layer's keys, all of them or one property's.
    ClearKeyframes {
        /// Layer.
        id: String,
        /// Property.
        #[serde(skip_serializing_if = "Option::is_none")]
        prop: Option<AnimProp>,
    },
    /// Asks the user to approve pixel work.
    Request(Request),
}
