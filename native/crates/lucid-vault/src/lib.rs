// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-vault`: the credential vault, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).
//!
//! Each module mirrors one `desktop/*.ts` file.

pub mod auth_vault;
pub mod cred_env;
pub mod cred_vault;
pub mod device_code;
pub mod engine_vault;
pub mod env_file;
pub mod env_name_policy;
#[cfg(all(test, unix))]
#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;
pub mod files;
pub mod fips_crypto;
mod js;
pub mod market_auth_store;
pub mod market_token;
pub mod meetings_hub;
pub mod oauth_failure;
pub mod oauth_relogin;
pub mod oscrypt_seed;
pub mod personal;
pub mod secret_fallback;
pub mod secret_intake_view;
pub mod vault_backup;
pub mod vault_hint;
pub mod vault_store;
pub mod vault_types;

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

/// JS `Math.trunc` then `Number` to `i64`: truncates toward zero, saturates at the `i64` range, NaN gives 0 (Rust's float-to-int `as` semantics, which every call site wants for finite JS numbers).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "no TryFrom exists for f64 to i64; the saturating truncation is the intended behavior"
)]
pub(crate) fn trunc_i64(f: f64) -> i64 {
    f as i64
}
