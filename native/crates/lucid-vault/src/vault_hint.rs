// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The content-free "a locked vault exists" hint (port of `vault_hint.ts`).

/// Memory scope the hint is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum VaultScope {
    /// Work scope.
    Work,
    /// Personal scope.
    Personal,
    /// CUI scope (its own isolated store).
    Cui,
    /// Combined scope.
    Combined,
}

/// What is known about the vault locks, with no decrypt needed.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the TS lock-state object, one flag per store state"
)]
pub struct VaultLockState {
    /// Current scope.
    pub scope: VaultScope,
    /// The main store file exists.
    pub personal_configured: bool,
    /// The main store is unlocked.
    pub personal_unlocked: bool,
    /// The CUI store file exists.
    pub cui_configured: bool,
    /// The CUI store is unlocked.
    pub cui_unlocked: bool,
    /// Fact count known from this session's lock (a JS number; `None` or not above 0 gives the boolean form).
    pub count: Option<f64>,
}

/// JS `Number.prototype.toString` (radix 10) for a finite or infinite positive number.
pub(crate) fn js_num(n: f64) -> String {
    if n.is_infinite() {
        return "Infinity".into();
    }
    let sci = format!("{n:e}");
    let (mant, exp) = sci.split_once('e').expect("exponent form");
    let exp: i32 = exp.parse().expect("exponent");
    let digits: String = mant.chars().filter(|ch| *ch != '.').collect();
    let ndigits = i32::try_from(digits.len()).expect("a float has at most 17 digits");
    let point = exp + 1;
    let to_len = |v: i32| usize::try_from(v).expect("caller guards the sign");
    if ndigits <= point && point <= 21 {
        format!("{digits}{}", "0".repeat(to_len(point - ndigits)))
    } else if 0 < point && point <= 21 {
        let at = to_len(point);
        format!("{}.{}", &digits[..at], &digits[at..])
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat(to_len(-point)))
    } else {
        let sign = if point - 1 < 0 { '-' } else { '+' };
        let m = if ndigits == 1 {
            digits
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        format!("{m}e{sign}{}", (point - 1).abs())
    }
}

/// The hint for a configured-but-locked vault in the current scope, or `""` when nothing is locked.
#[expect(
    clippy::float_cmp,
    reason = "exact JS `=== 1` on the count, so 1 reads singular and 1.5 plural"
)]
pub fn locked_vault_hint(s: &VaultLockState) -> String {
    let cui_locked = s.scope == VaultScope::Cui && s.cui_configured && !s.cui_unlocked;
    let main_locked = s.scope != VaultScope::Cui && s.personal_configured && !s.personal_unlocked;
    if !cui_locked && !main_locked {
        return String::new();
    }
    let which = if cui_locked { "CUI" } else { "personal" };
    let count = s.count.filter(|c| *c > 0.0);
    let count_attr = count.map_or(String::new(), |c| format!(" facts=\"{}\"", js_num(c)));
    let count_phrase = count.map_or(String::new(), |c| {
        format!(
            " (about {} stored fact{})",
            js_num(c),
            if c == 1.0 { "" } else { "s" }
        )
    });
    format!(
        "<encrypted-vault locked=\"true\" scope=\"{which}\"{count_attr}>\n\
         The user has a LOCKED, encrypted {which} memory vault{count_phrase}. Its contents are unreadable this \
         turn by design. If the answer would clearly benefit from the user's saved preferences, decisions, or \
         context, briefly ASK them to unlock it (open the Knowledge panel and enter the passphrase) \u{2014} never \
         guess or fabricate what it might contain.\n\
         </encrypted-vault>"
    )
}
