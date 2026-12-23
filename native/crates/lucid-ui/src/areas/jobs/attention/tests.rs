// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden checks against `native/fixtures/lucid-ui/jobs/attention/golden.json` (exported from
//! `desktop/attention.ts`) and the card texts against `attention_bell.ts`.

use serde_json::Value as Json;

use super::settings::{BELL_NOTE, BROWSER_NOTE, ON_NOTE, SOUND_NOTE};
use super::{Kind, Prefs, age, bell_label, count_text, head_text, items_of};

const GOLDEN: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/lucid-ui/jobs/attention/golden.json"
));
const BELL_TS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../desktop/renderer/attention_bell.ts"
));

fn golden() -> Json {
    serde_json::from_str(GOLDEN).expect("golden.json parses")
}

#[test]
fn security_172_kind_labels_match_ts() {
    let g = golden();
    let labels = g["kind_label"].as_object().expect("kind_label");
    assert_eq!(labels.len(), 5);
    for (wire, label) in labels {
        let k = Kind::parse(wire).expect("known kind");
        assert_eq!(k.wire(), wire);
        assert_eq!(k.label(), label.as_str().expect("label"), "{wire}");
    }
}

#[test]
fn security_172_age_matches_ts() {
    for c in golden()["age"].as_array().expect("age") {
        let (at, now) = (
            c["at"].as_f64().expect("at"),
            c["now"].as_f64().expect("now"),
        );
        assert_eq!(age(at, now), c["out"].as_str().expect("out"), "{c}");
    }
}

#[test]
fn security_208_prefs_parse_and_serialize_match_ts() {
    for c in golden()["prefs"].as_array().expect("prefs") {
        assert_eq!(
            Prefs::parse(&c["input"]).serialize(),
            c["out"].as_str().expect("out"),
            "{c}"
        );
    }
}

#[test]
fn security_167_168_170_counts_and_labels() {
    assert_eq!(count_text(0), "0");
    assert_eq!(count_text(99), "99");
    assert_eq!(count_text(100), "99+");
    assert_eq!(bell_label(0), "Needs you: nothing open");
    assert_eq!(bell_label(3), "Needs you: 3 open");
    assert_eq!(head_text(0), "all clear");
    assert_eq!(head_text(2), "2 open");
}

#[test]
fn security_172_items_of_drops_malformed_rows() {
    let body = r#"{"ok":true,"data":{"items":[
        {"seq":1,"lane_id":"a","lane_name":"Alpha","kind":"stuck","at":5},
        {"seq":2,"lane_id":"b","lane_name":"Beta","kind":"bogus","at":5},
        {"seq":"3","lane_id":"c","lane_name":"C","kind":"done","at":5},
        null]}}"#;
    let listed = items_of(body).expect("a list");
    assert!(listed.partial);
    let items = listed.items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, Kind::Stuck);
    assert_eq!(items_of(r#"{"ok":false,"error":"forbidden"}"#), None);
}

#[test]
fn security_202_to_207_card_texts_are_the_ts_texts() {
    for k in super::NOTIFY_KINDS {
        let line = format!("\"{}\": \"{}\"", k.wire(), k.note().expect("note"));
        let bare = format!("{}: \"{}\"", k.wire(), k.note().expect("note"));
        assert!(BELL_TS.contains(&line) || BELL_TS.contains(&bare), "{line}");
    }
    for s in [
        BELL_NOTE.to_owned(),
        BROWSER_NOTE.to_owned(),
        format!("<b>Show system notifications</b> - {ON_NOTE}"),
        format!("<b>Play a sound</b> - {SOUND_NOTE}"),
    ] {
        assert!(BELL_TS.contains(&s), "{s}");
    }
}

#[test]
fn security_190_a_refused_or_wholly_malformed_list_is_no_list() {
    for body in [
        r#"{"ok":false,"data":{"items":[]}}"#,
        r#"{"data":{"items":[]}}"#,
        r#"{"ok":true,"data":{"items":[null,{"seq":1}]}}"#,
        r#"{"ok":true,"data":{}}"#,
        "",
    ] {
        assert_eq!(items_of(body), None, "{body}");
    }
    let empty = items_of(r#"{"ok":true,"data":{"items":[]}}"#).expect("an empty inbox");
    assert!(empty.items.is_empty() && !empty.partial);
}

#[test]
fn security_172_each_kind_has_its_own_icon_inside_the_slot() {
    let c = egui::pos2(50.0, 50.0);
    let drawn: Vec<_> = [
        Kind::NeedsApproval,
        Kind::NeedsInput,
        Kind::Stuck,
        Kind::Done,
        Kind::Failed,
    ]
    .into_iter()
    .map(|k| super::glyph::shapes(k, c, egui::Color32::WHITE))
    .collect();
    let slot = egui::Rect::from_center_size(c, egui::vec2(14.0, 14.0));
    for (i, shapes) in drawn.iter().enumerate() {
        assert!(!shapes.is_empty());
        for s in shapes {
            assert!(slot.contains_rect(s.visual_bounding_rect()), "{s:?}");
        }
        assert!(drawn.iter().skip(i + 1).all(|other| other != shapes));
    }
}
