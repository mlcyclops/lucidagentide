// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JavaScript behaviour more than one ported module needs and no dependency exports.

use serde::Serializer;

/// Serializes a number with no `.0` on an integer and `null` when not finite, as `JSON.stringify` does.
/// Below 1e-5 and from 1e16 up the spelling differs (`5e-6` for `0.000005`); it reads back equal.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde `serialize_with` passes a reference"
)]
pub(crate) fn number<S: Serializer>(x: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "an integer no larger than 2^53 converts exactly"
        )]
        let n = *x as i64;
        serializer.serialize_i64(n)
    } else {
        serializer.serialize_f64(*x)
    }
}

/// [`number`] for an optional field; `None` is `null`.
#[expect(
    clippy::ref_option,
    reason = "serde `serialize_with` passes a reference"
)]
pub(crate) fn opt_number<S: Serializer>(x: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match x {
        Some(x) => number(x, serializer),
        None => serializer.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_as_javascript_does() {
        #[derive(serde::Serialize)]
        struct N(#[serde(serialize_with = "number")] f64);
        let text = |x| serde_json::to_string(&N(x)).expect("a number prints");
        assert_eq!(text(3.0), "3");
        assert_eq!(text(-0.0), "0");
        assert_eq!(text(1.5), "1.5");
        assert_eq!(text(f64::NAN), "null");
        assert_eq!(text(5e-6), "5e-6");
        assert_eq!(text(7.1e-6), "7.1e-6");
        assert_eq!(text(1e16), "1e+16");
    }
}
