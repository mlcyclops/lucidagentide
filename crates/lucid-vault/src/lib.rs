// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Rust port of the LUCID desktop vault helpers. Each module mirrors one `desktop/*.ts` file.

pub mod device_code;
pub mod market_token;
pub mod oauth_failure;
pub mod oscrypt_seed;
pub mod secret_intake_view;
pub mod vault_hint;

/// JS `String.prototype.trim` whitespace set (differs from `char::is_whitespace`: includes U+FEFF, excludes U+0085).
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// JS `String.prototype.trim`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}
