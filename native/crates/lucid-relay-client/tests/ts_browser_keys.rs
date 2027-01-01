//! Port of `desktop/browser_keys.test.ts`.
use KeyModifier::*;
use lucid_relay_client::browser_keys::{
    KeyCombo, KeyModifier, parse_key_combo, supported_key_names,
};

fn combo(input: &str) -> KeyCombo {
    match parse_key_combo(input) {
        Ok(c) => c,
        Err(e) => panic!("expected {input:?} to parse, got: {e}"),
    }
}

fn error_of(input: &str) -> String {
    match parse_key_combo(input) {
        Ok(c) => panic!(
            "expected {input:?} to be refused, got keyCode {:?}",
            c.key_code
        ),
        Err(e) => e,
    }
}

fn kc(key: &str, modifiers: &[KeyModifier]) -> KeyCombo {
    KeyCombo {
        key_code: key.to_string(),
        modifiers: modifiers.to_vec(),
    }
}

#[test]
fn ts_browser_keys_named_keys_normalize_to_their_accelerator_spelling_case_insensitively() {
    assert_eq!(combo("Escape"), kc("Escape", &[]));
    assert_eq!(combo("esc"), kc("Escape", &[]));
    assert_eq!(combo("ENTER"), kc("Return", &[]));
    assert_eq!(combo("return"), kc("Return", &[]));
    assert_eq!(combo("pgdn"), kc("PageDown", &[]));
    assert_eq!(combo("ArrowDown"), kc("Down", &[]));
    assert_eq!(combo("  Tab  "), kc("Tab", &[]));
}

#[test]
fn ts_browser_keys_single_printable_characters_pass_through_as_themselves() {
    assert_eq!(combo("a").key_code, "a");
    assert_eq!(combo("7").key_code, "7");
    assert_eq!(combo("/").key_code, "/");
}

#[test]
fn ts_browser_keys_function_keys_accept_f1_through_f24_and_reject_f0_and_f25() {
    assert_eq!(combo("F1").key_code, "F1");
    assert_eq!(combo("f12").key_code, "F12");
    assert_eq!(combo("F24").key_code, "F24");
    assert!(error_of("F0").contains("unknown key"));
    assert!(error_of("F25").contains("unknown key"));
}

#[test]
fn ts_browser_keys_aliases_fold_onto_the_electron_tokens_meta_covering_cmd_super_win() {
    assert_eq!(combo("Control+a"), kc("a", &[Control]));
    assert_eq!(combo("ctrl+a").modifiers, vec![Control]);
    assert_eq!(combo("Cmd+c").modifiers, vec![Meta]);
    assert_eq!(combo("super+c").modifiers, vec![Meta]);
    assert_eq!(combo("option+f").modifiers, vec![Alt]);
}

#[test]
fn ts_browser_keys_modifier_order_is_stable_regardless_of_how_the_agent_spelled_it() {
    assert_eq!(combo("Shift+Control+t").modifiers, vec![Control, Shift]);
    assert_eq!(combo("Control+Shift+t").modifiers, vec![Control, Shift]);
    assert_eq!(
        combo("meta+alt+shift+control+k").modifiers,
        vec![Control, Alt, Shift, Meta]
    );
}

#[test]
fn ts_browser_keys_a_repeated_modifier_is_not_sent_twice() {
    assert_eq!(combo("Control+ctrl+a").modifiers, vec![Control]);
}

#[test]
fn ts_browser_keys_modifiers_combine_with_named_keys() {
    assert_eq!(combo("Shift+Tab"), kc("Tab", &[Shift]));
    assert_eq!(combo("Control+Home"), kc("Home", &[Control]));
}

#[test]
fn ts_browser_keys_empty_input_explains_itself_with_examples() {
    assert!(error_of("").contains("Control+a"));
    assert!(error_of("   ").contains("Escape"));
}

#[test]
fn ts_browser_keys_an_unknown_modifier_is_named_not_silently_dropped() {
    assert!(error_of("hyper+a").contains("unknown modifier \"hyper\""));
}

#[test]
fn ts_browser_keys_an_unknown_key_name_lists_what_is_supported() {
    let err = error_of("pgdown");
    assert!(err.contains("unknown key \"pgdown\""));
    assert!(err.contains("PageDown"));
}

#[test]
fn ts_browser_keys_a_multi_character_non_name_is_refused_rather_than_guessed_at() {
    assert!(error_of("abc").contains("unknown key"));
}

#[test]
fn ts_browser_keys_an_implausibly_long_string_is_refused_before_parsing() {
    assert!(error_of(&format!("{}a", "Control+".repeat(20))).contains("too long"));
}

#[test]
fn ts_browser_keys_a_trailing_plus_is_the_key_itself_with_modifiers_still_parsed() {
    assert_eq!(combo("+"), kc("+", &[]));
    assert_eq!(combo("Control++"), kc("+", &[Control]));
}

#[test]
fn ts_browser_keys_supportedkeynames_covers_the_named_keys_the_parser_accepts() {
    let names = supported_key_names();
    for n in ["Escape", "Return", "Tab", "PageDown", "Up", "Space"] {
        assert!(names.iter().any(|x| x == n), "missing {n}");
    }
    assert!(names.iter().any(|x| x == "F1 to F24"));
}
