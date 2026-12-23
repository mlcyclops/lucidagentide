// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/browser_snapshot.test.ts` (P-JEV.4, ADR-0379). The TS tests check that each page script parses
//! as one JS expression; here `tests/differential.rs` holds every script byte for byte to the TS one, which
//! those tests parse.

use lucid_features::browser_snapshot::{
    BrowserAction, BrowserActionKind, BrowserFreshness, BrowserPage, MARKER_JS, MAX_ACTIONS,
    SNAPSHOT_JS, freshness_js, freshness_of, is_browser_action, is_browser_page_shape, settle_js,
    target_js,
};
use serde_json::{Value, json};

// Every character class that can break out of a string literal inside a template-built script.
const HOSTILE: &str =
    "she said \"hi\" and 'bye' `tick` </script><script>alert(1)</script> \u{2028}\u{2029} \\ ${x}";

fn action(value: &Value) -> BrowserAction {
    BrowserAction::from_value(value).expect("a valid action")
}

fn hostile(kind: &str) -> BrowserAction {
    action(
        &json!({ "id": "e1", "kind": kind, "label": HOSTILE, "node": 7, "value": HOSTILE, "role": HOSTILE }),
    )
}

fn bare_page() -> Value {
    json!({
        "url": "https://one.test/", "title": "One", "w": 1180, "h": 800, "text": "hello",
        "scroll": { "y": 0, "height": 2000 }, "actions": [], "marker": ["m", 1], "page_key": ["k", 2],
        "guards": { "7": { "tag": "BUTTON" }, "9": null }, "omitted_actions": 0,
    })
}

fn page() -> BrowserPage {
    let mut v = bare_page();
    v["fingerprint"] = json!("abc");
    BrowserPage::from_value(&v).expect("a page")
}

fn reference(value: &Value) -> Value {
    serde_json::to_value(freshness_of(&page(), &action(value))).expect("a reference serializes")
}

/// The JSON argument a built script is called with.
fn argument(code: &str) -> Value {
    let at = code
        .rfind("})(")
        .map(|i| i + 3)
        .or_else(|| code.rfind("}))(").map(|i| i + 4));
    let tail = &code[at.expect("a call")..];
    serde_json::from_str(tail.strip_suffix(')').expect("a closed call")).expect("a JSON literal")
}

#[test]
fn ts_scripts_the_fixed_ones_are_whole_expressions() {
    for code in [SNAPSHOT_JS, MARKER_JS, &freshness_js(None)] {
        assert!(
            code.starts_with("(() => {") && code.ends_with("})()"),
            "{code:.80}"
        );
    }
    assert!(SNAPSHOT_JS.contains(&format!("actions.splice({MAX_ACTIONS});")));
    assert!(MARKER_JS.contains(SNAPSHOT_JS));
}

#[test]
fn ts_scripts_action_built_ones_carry_their_arguments_for_every_kind() {
    for (raw, node, value) in [
        (
            json!({ "id": "e1", "kind": "click", "label": "Go", "node": 1 }),
            json!(1),
            Value::Null,
        ),
        (
            json!({ "id": "e2", "kind": "fill", "label": "S", "node": 2, "value": "" }),
            json!(2),
            json!(""),
        ),
        (
            json!({ "id": "e3", "kind": "select", "label": "C", "node": 3, "value": "CH" }),
            json!(3),
            json!("CH"),
        ),
        (
            json!({ "id": "scroll_down", "kind": "scroll", "label": "Scroll down", "delta": 560 }),
            Value::Null,
            Value::Null,
        ),
        (
            json!({ "id": "wait", "kind": "wait", "label": "Wait" }),
            Value::Null,
            Value::Null,
        ),
    ] {
        let a = action(&raw);
        let kind = a.kind.as_str();
        assert_eq!(
            argument(&target_js(&a)),
            json!({ "node": node, "kind": kind, "value": value })
        );
        assert_eq!(
            argument(&settle_js(&a)),
            json!({ "node": node, "kind": kind })
        );
    }
}

#[test]
fn ts_scripts_a_hostile_label_or_value_cannot_break_out_of_its_literal() {
    let fill = hostile("fill");
    for code in [
        freshness_js(Some(&fill)).into_owned(),
        target_js(&fill),
        settle_js(&fill),
        freshness_js(Some(&hostile("select"))).into_owned(),
    ] {
        assert!(!code.contains('\u{2028}') && !code.contains('\u{2029}'));
    }
    // The embedded value round-trips: a select compares `o.value === action.value` against it.
    assert_eq!(
        argument(&target_js(&hostile("select"))),
        json!({ "node": 7, "kind": "select", "value": HOSTILE })
    );
}

#[test]
fn ts_freshness_click_and_select_take_the_page_key_and_the_targets_guard() {
    let want = json!({ "page_key": ["k", 2], "guard": { "tag": "BUTTON" } });
    assert_eq!(
        reference(&json!({ "id": "e1", "kind": "click", "label": "Go", "node": 7 })),
        want
    );
    assert_eq!(
        reference(&json!({ "id": "e2", "kind": "select", "label": "C", "node": 7, "value": "x" })),
        want
    );
}

#[test]
fn ts_freshness_a_node_without_a_guard_yields_null() {
    assert_eq!(
        reference(&json!({ "id": "e1", "kind": "click", "label": "Go", "node": 42 })),
        json!({ "page_key": ["k", 2], "guard": null })
    );
}

#[test]
fn ts_freshness_fill_scroll_and_wait_take_the_full_marker() {
    for raw in [
        json!({ "id": "e2", "kind": "fill", "label": "S", "node": 7 }),
        json!({ "id": "scroll_down", "kind": "scroll", "label": "Down", "delta": 560 }),
        json!({ "id": "wait", "kind": "wait", "label": "Wait" }),
    ] {
        assert_eq!(reference(&raw), json!({ "marker": ["m", 1] }));
    }
}

#[test]
fn ts_freshness_the_probe_and_the_reference_agree_on_when_to_scope() {
    let click = action(&json!({ "id": "e1", "kind": "click", "label": "Go", "node": 7 }));
    let fill = action(&json!({ "id": "e2", "kind": "fill", "label": "S", "node": 7 }));
    assert_ne!(freshness_js(Some(&click)), MARKER_JS);
    assert!(freshness_js(Some(&click)).contains("pageKey()"));
    assert_eq!(freshness_js(Some(&fill)), MARKER_JS);
    assert!(freshness_of(&page(), &click).marker.is_none());
    assert!(freshness_of(&page(), &fill).marker.is_some());
}

#[test]
fn ts_action_accepts_each_valid_kind() {
    for raw in [
        json!({ "id": "e1", "kind": "click", "label": "Go", "node": 1 }),
        json!({ "id": "e2", "kind": "fill", "label": "Search", "node": 0 }),
        json!({ "id": "e3", "kind": "select", "label": "Country", "node": 3, "value": "CH" }),
        json!({ "id": "scroll_up", "kind": "scroll", "label": "Up", "delta": -560 }),
        json!({ "id": "wait", "kind": "wait", "label": "Wait" }),
    ] {
        assert!(is_browser_action(&raw), "{raw}");
    }
}

#[test]
fn ts_action_rejects_a_click_without_an_integer_node() {
    for node in [Value::Null, json!(1.5), json!("1"), json!(1e300)] {
        let raw = json!({ "id": "e1", "kind": "click", "label": "Go", "node": node });
        assert!(!is_browser_action(&raw), "{raw}");
    }
    assert!(!is_browser_action(
        &json!({ "id": "e1", "kind": "click", "label": "Go" })
    ));
}

#[test]
fn ts_action_rejects_a_scroll_without_a_delta_an_unknown_kind_and_non_objects() {
    for raw in [
        json!({ "id": "scroll_down", "kind": "scroll", "label": "Down" }),
        json!({ "id": "x", "kind": "navigate", "label": "Go", "node": 1 }),
        json!({ "id": "x", "kind": "click", "node": 1 }),
        json!({ "id": 1, "kind": "wait", "label": "Wait" }),
        json!({ "id": "x", "kind": ["wait"], "label": "Wait" }),
        json!({ "id": "x", "kind": "fill", "label": "S", "node": 1, "value": 5 }),
        Value::Null,
        json!("click"),
    ] {
        assert!(!is_browser_action(&raw), "{raw}");
    }
}

#[test]
fn ts_page_accepts_what_the_snapshot_returns() {
    assert!(is_browser_page_shape(&bare_page()));
}

#[test]
fn ts_page_rejects_one_missing_guards_or_marker_and_a_null_result() {
    let without = |key: &str| {
        let mut v = bare_page();
        v.as_object_mut().unwrap().remove(key);
        v
    };
    for bad in [
        without("guards"),
        without("marker"),
        without("page_key"),
        without("url"),
        without("scroll"),
        without("omitted_actions"),
        Value::Null,
    ] {
        assert!(!is_browser_page_shape(&bad), "{bad}");
    }
    let mut no_guards = bare_page();
    no_guards["guards"] = Value::Null;
    assert!(!is_browser_page_shape(&no_guards));
}

#[test]
fn a_typed_page_needs_a_fingerprint_and_only_valid_actions() {
    assert!(BrowserPage::from_value(&bare_page()).is_none());
    let mut v = bare_page();
    v["fingerprint"] = json!("abc");
    v["actions"] = json!([{ "id": "e1", "kind": "click", "label": "Go", "node": 3 }]);
    let p = BrowserPage::from_value(&v).unwrap();
    assert_eq!(p.actions[0].kind, BrowserActionKind::Click);
    // It serializes back to what came in.
    assert_eq!(serde_json::to_value(&p).unwrap(), v);
    v["actions"] = json!([{ "id": "e1", "kind": "shell", "label": "rm" }]);
    assert!(BrowserPage::from_value(&v).is_none());
}

#[test]
fn a_cut_emoji_in_the_page_text_does_not_lose_the_page() {
    let text = r#"{"url":"u","title":"t","w":1,"h":1,"text":"cut \ud83d","scroll":{"y":0,"height":1},"actions":[],"marker":1,"page_key":1,"guards":{},"omitted_actions":0,"fingerprint":"f"}"#;
    assert_eq!(BrowserPage::parse(text).unwrap().text, "cut \u{fffd}");
    assert!(BrowserPage::parse("not json").is_none());
}

#[test]
fn debug_output_does_not_print_page_text_field_values_or_addresses() {
    let mut v = bare_page();
    v["fingerprint"] = json!("abc");
    v["url"] = json!("https://one.test/?token=SECRET");
    v["text"] = json!("SECRET");
    v["page_key"] = json!(["SECRET"]);
    v["actions"] =
        json!([{ "id": "e1", "kind": "fill", "label": "SECRET", "node": 3, "value": "SECRET" }]);
    let p = BrowserPage::from_value(&v).unwrap();
    let shown = format!("{p:?} {:?}", freshness_of(&p, &p.actions[0]));
    let scoped = action(&json!({ "id": "e1", "kind": "click", "label": "Go", "node": 3 }));
    let shown = format!("{shown} {:?}", freshness_of(&p, &scoped));
    assert!(!shown.contains("SECRET"), "{shown}");
}

#[test]
fn a_freshness_reference_reads_back_with_a_null_guard_apart_from_a_missing_one() {
    for sent in [
        json!({ "page_key": [1, "u"], "guard": null }),
        json!({ "page_key": [1, "u"] }),
        json!({ "marker": [2] }),
    ] {
        let read = BrowserFreshness::from_value(&sent).expect("an object");
        assert_eq!(serde_json::to_value(read).unwrap(), sent);
    }
    for not_an_object in [json!(null), json!([1]), json!("x")] {
        assert!(BrowserFreshness::from_value(&not_an_object).is_none());
    }
}
