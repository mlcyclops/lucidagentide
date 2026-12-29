// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JavaScript `Math.round`, copied from the private helper in `lucid_ui_kit::widgets::format` (kit candidate:
//! make that one pub and drop this copy).

/// JavaScript `Math.round`: halves round toward positive infinity.
pub(crate) fn js_round(x: f64) -> f64 {
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 { 0.0 } else { r } // no "-0"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_round_halves_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-0.4).to_bits(), 0.0_f64.to_bits());
    }
}
