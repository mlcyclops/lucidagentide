// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JS string helpers shared by the creator modules.

/// TS `parts.join("/")` then collapse runs of `/`.
pub(crate) fn join(parts: &[&str]) -> String {
    let joined = parts.join("/");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    out
}

/// JS `s.slice(0, max)` in UTF-16 units; a surrogate pair split at the boundary drops its dangling half.
pub(crate) fn slice_utf16(s: &str, max: usize) -> String {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > max {
            return s[..i].to_string();
        }
    }
    s.to_string()
}

/// JS `Math.round`: ties go towards positive infinity.
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}
