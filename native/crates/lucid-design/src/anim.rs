// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Keyframe sampling and easing for the Motion mode (`anim.ts`).
//!
//! Easing follows CSS Easing Functions Level 1: the named curves are the spec's cubic-bezier constants,
//! solved for the curve parameter by Newton-Raphson with a bisection fallback. A keyframe's ease shapes
//! the segment that starts at it.
//!
//! Transform convention, shared with the renderer and SVG export: a layer point `p` maps to the document
//! as `(x + anchorX, y + anchorY) + R(rotation) * scale * (p - anchor)`, with `R = [cos -sin; sin cos]`,
//! so positive degrees turn clockwise on a y-down screen. Group transforms apply to their children.

use crate::limits::MAX_FRAMES;
use crate::types::{AnimProp, Doc, Ease, Layer, Timeline, Track};

#[derive(Clone, Copy)]
enum Curve {
    Linear,
    Hold,
    /// Polynomial coefficients of B(s) with P0 = (0,0) and P3 = (1,1).
    Bezier {
        x: [f64; 3],
        y: [f64; 3],
    },
}

/// `((a s + b) s + c) s`.
fn sample([a, b, c]: [f64; 3], s: f64) -> f64 {
    ((a * s + b) * s + c) * s
}

fn coefficients(p1: f64, p2: f64) -> [f64; 3] {
    let c = 3.0 * p1;
    let b = 3.0 * (p2 - p1) - c;
    [1.0 - c - b, b, c]
}

/// The parameter at which the x curve reaches `target`.
fn solve(x: [f64; 3], target: f64) -> f64 {
    let mut s = target;
    for _ in 0..8 {
        let error = sample(x, s) - target;
        if error.abs() < 1e-7 {
            return s;
        }
        let slope = (3.0 * x[0] * s + 2.0 * x[1]) * s + x[2];
        if slope.abs() < 1e-6 {
            break;
        }
        s -= error / slope;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    s = target;
    for _ in 0..60 {
        let v = sample(x, s);
        if (v - target).abs() < 1e-7 {
            return s;
        }
        if target > v {
            lo = s;
        } else {
            hi = s;
        }
        s = f64::midpoint(lo, hi);
    }
    s
}

impl Curve {
    #[expect(
        clippy::float_cmp,
        reason = "control points that are exactly on the diagonal"
    )]
    fn bezier(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
            return Self::Linear;
        }
        let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
        if x1 == y1 && x2 == y2 {
            return Self::Linear;
        }
        Self::Bezier {
            x: coefficients(x1, x2),
            y: coefficients(y1, y2),
        }
    }

    fn of(ease: Ease) -> Self {
        match ease {
            Ease::Linear => Self::Linear,
            Ease::Hold => Self::Hold,
            Ease::Ease => Self::bezier(0.25, 0.1, 0.25, 1.0),
            Ease::EaseIn => Self::bezier(0.42, 0.0, 1.0, 1.0),
            Ease::EaseOut => Self::bezier(0.0, 0.0, 0.58, 1.0),
            Ease::EaseInOut => Self::bezier(0.42, 0.0, 0.58, 1.0),
            Ease::Cubic([x1, y1, x2, y2]) => {
                let unit = 0.0..=1.0;
                if unit.contains(&x1) && unit.contains(&x2) && y1.abs() <= 10.0 && y2.abs() <= 10.0
                {
                    Self::bezier(x1, y1, x2, y2)
                } else {
                    Self::Linear
                }
            }
        }
    }

    fn at(self, t: f64) -> f64 {
        match self {
            Self::Hold => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            _ if t <= 0.0 => 0.0,
            _ if t >= 1.0 => 1.0,
            Self::Linear => t,
            Self::Bezier { x, y } => sample(y, solve(x, t)),
        }
    }
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` as a progress to output function; `x1` and `x2` are clamped to
/// 0..1, and a value that is not finite gives linear.
pub fn cubic_bezier_ease(x1: f64, y1: f64, x2: f64, y2: f64) -> impl Fn(f64) -> f64 + Copy {
    let curve = Curve::bezier(x1, y1, x2, y2);
    move |t| curve.at(t)
}

/// The progress function of an ease. A cubic outside the ranges [`Ease::from_json`] accepts is linear.
pub fn ease_fn(ease: Ease) -> impl Fn(f64) -> f64 + Copy {
    let curve = Curve::of(ease);
    move |t| curve.at(t)
}

/// Value of a track at `t_ms` (keys sorted by `t`): the first value before the first key, the last after
/// the last, `None` without keys.
pub fn sample_track(track: &Track, t_ms: f64) -> Option<f64> {
    let keys = &track.keys;
    let (first, last) = (keys.first()?, keys.last()?);
    // NaN takes the first value too.
    if t_ms.is_nan() || t_ms <= first.t {
        return Some(first.v);
    }
    if t_ms >= last.t {
        return Some(last.v);
    }
    // The two keys around `t_ms`: the first is at least one and at most the last.
    let next = keys.partition_point(|k| k.t <= t_ms);
    let (a, b) = (&keys[next - 1], &keys[next]);
    let span = b.t - a.t;
    if span <= 0.0 {
        return Some(b.v);
    }
    Some(a.v + (b.v - a.v) * Curve::of(a.ease).at((t_ms - a.t) / span))
}

/// The animated transform of a layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerState {
    /// Offset.
    pub x: f64,
    /// Offset.
    pub y: f64,
    /// Never negative.
    pub scale: f64,
    /// Degrees.
    pub rotation: f64,
    /// 0..1.
    pub opacity: f64,
}

/// The layer's base properties overridden by its tracks at `t_ms`. A looping timeline wraps the time into
/// `[0, duration)`. An unknown layer is the identity at the origin.
pub fn layer_state_at(doc: &Doc, id: &str, t_ms: f64) -> LayerState {
    let mut state = doc.layers.get(id).map_or(
        LayerState {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            rotation: 0.0,
            opacity: 1.0,
        },
        |l| LayerState {
            x: l.x,
            y: l.y,
            scale: l.scale,
            rotation: l.rotation,
            opacity: l.opacity,
        },
    );
    let timeline = &doc.timeline;
    let duration = timeline.duration_ms;
    let mut t = if t_ms.is_finite() { t_ms } else { 0.0 };
    if timeline.looping && duration > 0.0 && (t >= duration || t < 0.0) {
        t = ((t % duration) + duration) % duration;
    }
    for track in timeline.tracks.iter().filter(|track| track.layer_id == id) {
        let Some(v) = sample_track(track, t).filter(|v| v.is_finite()) else {
            continue;
        };
        match track.prop {
            AnimProp::X => state.x = v,
            AnimProp::Y => state.y = v,
            AnimProp::Scale => state.scale = v,
            AnimProp::Rotation => state.rotation = v,
            AnimProp::Opacity => state.opacity = v,
        }
    }
    state.opacity = state.opacity.clamp(0.0, 1.0);
    if state.scale.is_nan() || state.scale < 0.0 {
        state.scale = 0.0;
    }
    state
}

/// Sample times in milliseconds for rendering at the timeline's fps: at least one frame, at most
/// [`MAX_FRAMES`].
pub fn frame_times(timeline: &Timeline) -> Vec<f64> {
    let fps = if timeline.fps.is_finite() {
        timeline.fps.clamp(1.0, 120.0)
    } else {
        30.0
    };
    let duration = if timeline.duration_ms.is_finite() {
        timeline.duration_ms.max(0.0)
    } else {
        0.0
    };
    let frames = (duration * fps / 1000.0 - 1e-9).ceil();
    let step = 1000.0 / fps;
    let mut out = vec![0.0];
    out.extend(
        std::iter::successors(Some(1_u32), |i| i.checked_add(1))
            .take(MAX_FRAMES - 1)
            .map(f64::from)
            .take_while(|&i| i < frames)
            .map(|i| i * step),
    );
    out
}

/// The layer's affine matrix `[a, b, c, d, e, f]` (canvas and SVG order), from `state` when animated.
pub fn layer_matrix(layer: &Layer, state: Option<&LayerState>) -> [f64; 6] {
    let (x, y, scale, rotation) = state
        .map_or((layer.x, layer.y, layer.scale, layer.rotation), |s| {
            (s.x, s.y, s.scale, s.rotation)
        });
    let radians = (rotation * std::f64::consts::PI) / 180.0;
    let (cos, sin) = (pxfm::f_cos(radians) * scale, pxfm::f_sin(radians) * scale);
    let (ax, ay) = (layer.anchor_x, layer.anchor_y);
    // The columns are (cos, sin) and (-sin, cos).
    [
        cos,
        sin,
        -sin,
        cos,
        x + ax - (cos * ax - sin * ay),
        y + ay - (sin * ax + cos * ay),
    ]
}
