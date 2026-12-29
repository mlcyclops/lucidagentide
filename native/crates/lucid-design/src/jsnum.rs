// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Numbers as JavaScript treats them. `JSON.stringify` writes an integral value without `.0`, so the JSON
//! this crate emits is what the TypeScript emits and typed readers of integer fields accept it;
//! `Math.round` takes halves up.
//!
//! Transcendental math never goes to the platform's libm (`clippy.toml` refuses those methods): macOS,
//! Windows and Linux differ in the last bit, and that bit picks between the mirror-image split points of a
//! drawing on a grid. [`hypot`] is here; `sin`, `cos`, `tan`, `atan2` and `cbrt` are `pxfm`'s, correctly
//! rounded on every system.

use serde::{Serialize, Serializer};

/// `Math.hypot` with the bits JavaScript on Linux (glibc) gives, from operations IEEE 754 defines
/// exactly. C. Borges, "An Improved Algorithm for hypot(a,b)", arXiv:1904.09481.
pub(crate) fn hypot(x: f64, y: f64) -> f64 {
    // Powers of two: the rounding threshold, the ranges whose squares leave f64, and the rescaling.
    const EPS: f64 = f64::from_bits(0x3C90_0000_0000_0000); // 2^-54
    const LARGE: f64 = f64::from_bits(0x5FE0_0000_0000_0000); // 2^511
    const TINY: f64 = f64::from_bits(0x2340_0000_0000_0000); // 2^-459
    const SCALE: f64 = f64::from_bits(0x1A70_0000_0000_0000); // 2^-600
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let (a, b) = (x.abs(), y.abs());
    let (big, small) = if a < b { (b, a) } else { (a, b) };
    if small <= big * EPS {
        big + small
    } else if big > LARGE {
        hypot_kernel(big * SCALE, small * SCALE) / SCALE
    } else if small < TINY {
        hypot_kernel(big / SCALE, small / SCALE) * SCALE
    } else {
        hypot_kernel(big, small)
    }
}

/// `sqrt(a² + b²)` for `a >= b` of ordinary size, with one correction step.
fn hypot_kernel(a: f64, b: f64) -> f64 {
    let h = (a * a + b * b).sqrt();
    let (t1, t2) = if h <= 2.0 * b {
        let delta = h - b;
        (a * (2.0 * delta - a), (delta - 2.0 * (a - b)) * delta)
    } else {
        let delta = h - a;
        (
            2.0 * delta * (a - 2.0 * b),
            (4.0 * delta - b) * b + delta * delta,
        )
    };
    h - (t1 + t2) / (2.0 * h)
}

/// `Math.round`: halves go toward positive infinity, where [`f64::round`] takes them away from zero.
pub(crate) fn js_round(v: f64) -> f64 {
    let floor = v.floor();
    if v - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `Math.round` then clamp to a byte, as writing into a `Uint8ClampedArray` does. NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 first"
)]
pub(crate) fn to_u8(v: f64) -> u8 {
    js_round(v).clamp(0.0, 255.0) as u8
}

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

#[cfg(test)]
mod tests {
    use super::hypot;

    /// Bits of Bun 1.4.4 `Math.hypot` on Linux. In the first eight, `libm::hypot` and the plain
    /// `sqrt(x*x + y*y)` both give other bits.
    #[test]
    #[rustfmt::skip]
    fn hypot_has_javascripts_bits() {
        for (x, y, want) in [
            (0xbfec_13de_b7b8_27be, 0xbfec_13df_4023_7096, 0x3ff3_da97_a42b_1793_u64),
            (0x4037_a978_d4fd_f3c0, 0xc06c_a9eb_851e_b852, 0x406c_d0e1_f4ec_f956),
            (0x400f_7d5f_d6de_fac1, 0x400f_7d60_5f9f_3aca, 0x4016_4440_d32a_fb6e),
            (0x4073_83c6_a7ef_9db2, 0xc056_a418_9374_bc6b, 0x4074_51ad_6dff_b840),
            (0xc01e_c00c_77ad_8019, 0xc01e_c00b_e703_181e, 0x4025_be60_d434_024e),
            (0xc071_47eb_851e_b852, 0xc073_4706_24dd_2f1a, 0x4079_e3a2_4200_ad26),
            (0xc011_0cd6_1172_19ac, 0xc011_0cd6_3e95_49ab, 0x4018_1ccf_a091_6f52),
            (0x405c_12d0_e560_4188, 0x4062_aa87_2b02_0c4a, 0x4067_5adf_3e2e_4f3c),
            (0x4008_0000_0000_0000, 0x4010_0000_0000_0000, 0x4014_0000_0000_0000), // 3, 4
            (0x7e37_e43c_8800_759c, 0xfe37_e43c_8800_759c, 0x7e40_e4d5_0f99_b211), // 1e300
            (0x0000_0000_0000_17b8, 0x0000_0000_0000_1fa0, 0x0000_0000_0000_2788), // subnormal
            (0x1672_5eed_8ffb_39c1, 0x1668_7e92_154e_f7ac, 0x1676_1437_4b20_b553), // 1.5e-200
        ] {
            let (x, y) = (f64::from_bits(x), f64::from_bits(y));
            assert_eq!(hypot(x, y).to_bits(), want, "hypot({x}, {y})");
            assert_eq!(hypot(y, -x).to_bits(), want, "hypot({y}, {})", -x);
        }
        assert_eq!(hypot(f64::NAN, f64::NEG_INFINITY).to_bits(), f64::INFINITY.to_bits());
        assert!(hypot(f64::NAN, 1.0).is_nan());
        assert_eq!(hypot(-0.0, 0.0).to_bits(), 0);
    }
}
