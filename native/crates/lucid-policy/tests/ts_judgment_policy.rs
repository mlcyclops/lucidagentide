// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Ported from `desktop/judgment_policy.test.ts`, one test per TS test.

use lucid_policy::judgment_policy::{
    JEV_SELECTOR, JudgeChainInput, JudgmentProvider, NO_JUDGE_SELECTOR, ResolvedJudgmentProvider,
    judge_chain, judgment_overlay_yaml, parse_judgment_provider, resolve_judgment_provider,
    write_judgment_overlay,
};

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test builder mirrors the TS fixture fields positionally"
)]
fn resolved(
    stored: JudgmentProvider,
    effective: JudgmentProvider,
    clamped: bool,
    locked: bool,
) -> ResolvedJudgmentProvider {
    ResolvedJudgmentProvider {
        stored,
        effective,
        clamped,
        locked,
    }
}

#[test]
fn ts_judgment_policy_lock_off_the_stored_choice_passes_through_unclamped() {
    for m in [
        JudgmentProvider::None,
        JudgmentProvider::Auto,
        JudgmentProvider::Typesafe,
        JudgmentProvider::Llm,
    ] {
        assert_eq!(
            resolve_judgment_provider(Some(m.as_str()), false),
            resolved(m, m, false, false)
        );
    }
}

#[test]
fn ts_judgment_policy_lock_on_a_judge_using_choice_is_pinned_to_llm_the_stored_choice_survives() {
    assert_eq!(
        resolve_judgment_provider(Some("typesafe"), true),
        resolved(
            JudgmentProvider::Typesafe,
            JudgmentProvider::Llm,
            true,
            true
        )
    );
    assert_eq!(
        resolve_judgment_provider(Some("auto"), true),
        resolved(JudgmentProvider::Auto, JudgmentProvider::Llm, true, true)
    );
}

#[test]
fn ts_judgment_policy_lock_on_with_llm_already_chosen_is_locked_but_not_clamped() {
    assert_eq!(
        resolve_judgment_provider(Some("llm"), true),
        resolved(JudgmentProvider::Llm, JudgmentProvider::Llm, false, true)
    );
}

#[test]
fn ts_judgment_policy_none_sends_nothing_anywhere_so_lockdown_keeps_it() {
    assert_eq!(
        resolve_judgment_provider(Some("none"), true),
        resolved(JudgmentProvider::None, JudgmentProvider::None, false, true)
    );
    assert_eq!(
        resolve_judgment_provider(None, true).effective,
        JudgmentProvider::None
    );
}

#[test]
fn ts_judgment_policy_an_unknown_or_absent_stored_value_is_the_default_none() {
    assert_eq!(parse_judgment_provider(None), JudgmentProvider::None);
    assert_eq!(
        parse_judgment_provider(Some("TYPESAFE")),
        JudgmentProvider::None
    );
    // TS passes the object { mode: "typesafe" }: a non-string is modelled as None.
    assert_eq!(parse_judgment_provider(None), JudgmentProvider::None);
    assert_eq!(parse_judgment_provider(Some("")), JudgmentProvider::None);
}

fn locals() -> Vec<String> {
    vec!["dgx-spark/glm-5.3-flash".into(), "ollama/qwen3".into()]
}
const CHAT: &str = "anthropic/claude-fable-5-1";

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test builder mirrors the TS fixture fields positionally"
)]
fn chain(
    effective: JudgmentProvider,
    key_set: bool,
    locals: Vec<String>,
    chat: &str,
) -> Vec<String> {
    judge_chain(&JudgeChainInput {
        effective,
        key_set,
        locals,
        chat_model: chat.to_string(),
    })
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

#[test]
fn ts_judgment_policy_none_is_no_judge_model_at_all_whatever_is_configured() {
    assert_eq!(
        chain(JudgmentProvider::None, true, locals(), CHAT),
        Vec::<String>::new()
    );
}

#[test]
fn ts_judgment_policy_llm_local_providers_first_then_the_chat_model_never_jev() {
    let mut want = locals();
    want.push(CHAT.into());
    assert_eq!(chain(JudgmentProvider::Llm, true, locals(), CHAT), want);
}

#[test]
fn ts_judgment_policy_typesafe_jev_first_then_the_same_auto_jev_only_with_a_saved_key() {
    let mut with_jev = vec![JEV_SELECTOR.to_string()];
    with_jev.extend(locals());
    with_jev.push(CHAT.into());
    let mut without = locals();
    without.push(CHAT.into());
    assert_eq!(
        chain(JudgmentProvider::Typesafe, false, locals(), CHAT),
        with_jev
    );
    assert_eq!(
        chain(JudgmentProvider::Auto, true, locals(), CHAT),
        with_jev
    );
    assert_eq!(
        chain(JudgmentProvider::Auto, false, locals(), CHAT),
        without
    );
}

#[test]
fn ts_judgment_policy_a_chat_model_that_is_itself_a_local_provider_model_appears_once() {
    let l0 = locals()[0].clone();
    assert_eq!(chain(JudgmentProvider::Llm, false, locals(), &l0), locals());
    assert_eq!(
        chain(JudgmentProvider::Llm, false, vec![], ""),
        Vec::<String>::new()
    );
}

#[test]
fn ts_judgment_policy_writes_the_judge_role_and_its_fallback_chain_never_the_legacy_key() {
    let y = judgment_overlay_yaml(&strs(&[
        "typesafe/jev-latest",
        "dgx-spark/glm-5.3-flash",
        "anthropic/claude-fable-5-1",
    ]));
    assert!(y.contains("modelRoles:\n  judge: \"typesafe/jev-latest\"\n"));
    assert!(y.contains(
        "fallbackChains:\n    judge: [\"dgx-spark/glm-5.3-flash\", \"anthropic/claude-fable-5-1\"]\n"
    ));
    assert!(!y.contains("judgmentProvider"));
}

#[test]
fn ts_judgment_policy_an_empty_chain_pins_the_role_to_a_selector_nothing_matches() {
    let y = judgment_overlay_yaml(&[]);
    assert!(y.contains(&format!("judge: \"{NO_JUDGE_SELECTOR}\"")));
    assert!(y.contains("judge: []"));
}

#[test]
fn ts_judgment_policy_write_judgment_overlay_replaces_the_file_wholesale_on_every_spawn() {
    let dir = std::env::temp_dir().join(format!(
        "lucid-jev-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("lucid-judgment.yml");
    write_judgment_overlay(&f, &strs(&["typesafe/jev-latest"])).unwrap();
    write_judgment_overlay(&f, &[]).unwrap();
    let body = std::fs::read_to_string(&f).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(body.contains(NO_JUDGE_SELECTOR));
    assert!(!body.contains("typesafe"));
}
