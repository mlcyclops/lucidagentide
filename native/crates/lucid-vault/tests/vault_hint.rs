// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/vault_hint.test.ts`.

use lucid_vault::vault_hint::*;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirroring the TS lock-state fixture arguments"
)]
fn st(
    scope: VaultScope,
    pc: bool,
    pu: bool,
    cc: bool,
    cu: bool,
    count: Option<f64>,
) -> VaultLockState {
    VaultLockState {
        scope,
        personal_configured: pc,
        personal_unlocked: pu,
        cui_configured: cc,
        cui_unlocked: cu,
        count,
    }
}
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirroring the TS fixture arguments"
)]
fn personal(pc: bool, pu: bool, count: Option<f64>) -> VaultLockState {
    st(VaultScope::Personal, pc, pu, false, false, count)
}

#[test]
fn ts_vault_hint_configured_locked_personal_vault_an_existence_hint_that_asks_to_unlock() {
    let h = locked_vault_hint(&personal(true, false, None));
    assert!(h.contains("locked=\"true\""));
    assert!(h.contains("scope=\"personal\""));
    assert!(h.to_lowercase().contains("unlock"));
    assert!(h.to_lowercase().contains("ask"));
}

#[test]
fn ts_vault_hint_structurally_content_free_the_hint_carries_no_recall_block_and_no_untrusted_delimiters()
 {
    let h = locked_vault_hint(&personal(true, false, None));
    assert!(!h.contains("<user-profile"));
    assert!(!h.contains("UNTRUSTED_CONTENT"));
    assert!(h.starts_with("<encrypted-vault"));
}

#[test]
fn ts_vault_hint_unlocked_vault_no_hint_normal_recall_handles_it() {
    assert_eq!(locked_vault_hint(&personal(true, true, None)), "");
}

#[test]
fn ts_vault_hint_never_set_up_no_hint() {
    assert_eq!(locked_vault_hint(&personal(false, false, None)), "");
}

#[test]
fn ts_vault_hint_combined_scope_keys_on_the_main_store() {
    let s = st(VaultScope::Combined, true, false, false, false, None);
    assert!(locked_vault_hint(&s).contains("scope=\"personal\""));
}

#[test]
fn ts_vault_hint_cui_scope_hint_only_when_the_isolated_cui_store_is_configured_locked() {
    let cui = |cc, cu| st(VaultScope::Cui, false, false, cc, cu, None);
    assert!(locked_vault_hint(&cui(true, false)).contains("scope=\"CUI\""));
    assert_eq!(locked_vault_hint(&cui(true, true)), "");
    assert_eq!(locked_vault_hint(&cui(false, false)), "");
}

#[test]
fn ts_vault_hint_compartment_isolation_a_view_never_surfaces_the_other_compartments_lock() {
    assert_eq!(
        locked_vault_hint(&st(VaultScope::Cui, true, false, false, false, None)),
        ""
    );
    assert_eq!(
        locked_vault_hint(&st(VaultScope::Personal, true, true, true, false, None)),
        ""
    );
}

#[test]
fn ts_vault_hint_a_known_count_enriches_the_hint_without_becoming_content() {
    let h = locked_vault_hint(&personal(true, false, Some(47.0)));
    assert!(h.contains("facts=\"47\""));
    assert!(h.contains("about 47 stored facts"));
    assert!(!h.contains("<user-profile"));
}

#[test]
fn ts_vault_hint_no_zero_count_the_boolean_form_no_facts_attribute() {
    assert!(!locked_vault_hint(&personal(true, false, None)).contains("facts="));
    assert!(!locked_vault_hint(&personal(true, false, Some(0.0))).contains("facts="));
}

#[test]
fn ts_vault_hint_singular_fact_count_reads_naturally() {
    assert!(locked_vault_hint(&personal(true, false, Some(1.0))).contains("1 stored fact"));
}
