// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The JavaScript string rules more than one module needs.

/// JS `\s` and what `String.prototype.trim` strips: Unicode white space plus U+FEFF, without U+0085.
pub(crate) fn is_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// JS `String.prototype.trim`.
pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// JS `String.prototype.length`.
pub(crate) fn len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// JS `slice(0, n)` in UTF-16 units; a cut inside a surrogate pair drops the whole pair (a Rust string
/// cannot hold the lone half).
pub(crate) fn clip(s: &str, n: usize) -> &str {
    let mut units = 0;
    let end = s
        .char_indices()
        .find(|(_, c)| {
            units += c.len_utf16();
            units > n
        })
        .map_or(s.len(), |(i, _)| i);
    &s[..end]
}
