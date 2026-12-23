// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Geometry of the Design editor: path data, curve fitting, freehand outlines, brush masks and raster
//! tracing (`path.ts`, `fit.ts`, `freehand.ts`, `mask.ts`, `trace.ts`).

pub mod fit;
pub mod freehand;
pub mod mask;
pub mod path;
pub mod trace;

/// `Math.max` of two numbers: NaN wins, where `f64::max` drops it.
pub(crate) fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Math.min` of two numbers: NaN wins, where `f64::min` drops it.
pub(crate) fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// `Math.round`: halves go toward positive infinity.
pub(crate) fn js_round(v: f64) -> f64 {
    let floor = v.floor();
    if v - floor >= 0.5 { floor + 1.0 } else { floor }
}
