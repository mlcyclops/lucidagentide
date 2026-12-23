// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What `desktop/preview_pick.test.ts` does not reach: lone surrogates, hostile messages and `Debug`.

#[path = "support/bun.rs"]
mod bun;

use bun::frame_js;
use lucid_attach::preview_pick::{PickContext, parse_pick_result};
use serde_json::json;

/// A page can hold lone surrogates, and the in-frame cuts can split a pair. Either would reach the host as a
/// `\udxxx` escape that a Rust JSON parser rejects, losing the whole message; `bun`'s reply is parsed by one.
#[test]
fn char_preview_pick_no_message_from_the_frame_carries_a_lone_surrogate() {
    let out = frame_js(
        r##"const emoji = "\u{1F600}";
    const el = h("p", { id: "x", class: "a".repeat(55) + emoji }, "t".repeat(199) + emoji);
    el.outerHTML = "<p>\uDC00</p>";
    const root = h("html", {}, h("body", {}, el));
    const f = frame(root, (s) => query(root, s), () => "\uD800", 0, "#" + "h".repeat(198) + emoji);
    f.run("pick({ pick: 'start' })");
    f.fire("mousemove", el);
    const hover = f.posted.at(-1);
    f.fire("click", el);
    return { hover, detail: f.posted.at(-1).detail, label: core.pickLabel(el) };"##,
    );
    let d = &out["detail"];
    assert_eq!(d["text"], format!("{}\u{FFFD}\u{2026}", "t".repeat(199)));
    assert_eq!(d["html"], "<p>\u{FFFD}</p>");
    assert_eq!(d["hash"], format!("#{}\u{FFFD}", "h".repeat(198)));
    let label = format!("p#x.{}\u{FFFD}\u{2026}", "a".repeat(55));
    assert_eq!(out["label"], label);
    assert_eq!(out["hover"]["label"], label);
    assert!(parse_pick_result(d).is_some());
}

#[test]
fn char_preview_pick_caps_count_utf16_units_and_never_split_a_pair() {
    let p = parse_pick_result(&json!({
        "selector": "a", "tag": "\u{1F600}".repeat(40), "label": format!("x{}", "\u{1F600}".repeat(40)),
    }))
    .expect("a pick");
    assert_eq!(p.tag, "\u{1F600}".repeat(30));
    assert_eq!(p.label, format!("x{}", "\u{1F600}".repeat(39)));
}

#[test]
fn char_preview_pick_debug_output_does_not_print_page_or_note_text() {
    let p = parse_pick_result(&json!({
        "selector": "#SECRET", "tag": "SECRET", "label": "SECRET", "text": "SECRET", "html": "SECRET",
        "hash": "SECRET", "styles": {"layout": {"display": "SECRET"}},
    }))
    .expect("a pick");
    let ctx = PickContext {
        page: "SECRET",
        note: "SECRET",
        shot: "SECRET",
    };
    let shown = format!("{p:?} {ctx:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
}
