// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Numbers written as `JSON.stringify` writes them: an integral value has no `.0`, so the JSON this crate
//! emits is what the TypeScript emits and typed readers of integer fields accept it.

use serde::{Serialize, Serializer};

/// An `f64` in JavaScript's JSON form. NaN and the infinities become `null` through `serialize_f64`.
pub(crate) struct Js(pub(crate) f64);

impl Serialize for Js {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "integral and at most 2^53, so the cast is exact"
    )]
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let v = self.0;
        if v.fract() == 0.0 && v.abs() <= 9_007_199_254_740_992.0 {
            s.serialize_i64(v as i64)
        } else {
            s.serialize_f64(v)
        }
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's serialize_with passes references"
)]
pub(crate) fn num<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    Js(*v).serialize(s)
}

#[expect(
    clippy::ref_option,
    reason = "serde's serialize_with passes references"
)]
pub(crate) fn opt<S: Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    v.map(Js).serialize(s)
}

#[expect(
    clippy::ref_option,
    reason = "serde's serialize_with passes references"
)]
pub(crate) fn six<S: Serializer>(v: &Option<[f64; 6]>, s: S) -> Result<S::Ok, S::Error> {
    v.map(|a| a.map(Js)).serialize(s)
}
