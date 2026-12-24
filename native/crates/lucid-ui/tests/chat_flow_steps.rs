// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Running step times and the kept Timeline dock.

mod chat_fake;
mod chat_flow_fake;
mod lockdown_off;

use chat_flow_fake::*;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::MemPrefs;
use lucid_ui::areas::UiPrefs;
use std::rc::Rc;

#[test]
fn a_running_step_says_how_long() {
    let engine = running(&[r#"{"type":"tool","id":"c1","name":"bash","detail":"cargo test"}"#]);
    let mut h = chat(&engine);
    send(&mut h, "go");
    for _ in 0..24 {
        h.step();
    }
    let row = h.get_by_label_contains("running ");
    let name = row.accesskit_node().label().expect("a name");
    let (_, ran) = name.split_once("running ").expect("elapsed");
    assert!(ran.ends_with(" s") && ran != "0 s", "{name}");
}

#[test]
fn the_dock_reopens_where_it_was_left() {
    let list = r#"{"ok":true,"data":{"entries":[],"total":0,"selfTest":0}}"#;
    let engine = Fake::default()
        .on("/api/timeline", Ok(list))
        .on("/api/timeline", Ok(list));
    let prefs = Rc::new(MemPrefs::default());
    let mut h = chat_with(&engine, &prefs, WIDE);
    click(&mut h, "Timeline - review any session");
    assert_eq!(prefs.get("lucid.timelineDock.open").as_deref(), Some("1"));
    assert!(
        prefs
            .get("lucid.timelineDock.v1")
            .expect("place")
            .contains("shape")
    );
    drop(h);
    let mut h = chat_with(&engine, &prefs, WIDE);
    assert!(has(&h, "Refresh"), "open after a restart");
    click(&mut h, "Close the timeline");
    assert_eq!(prefs.get("lucid.timelineDock.open").as_deref(), Some("0"));
    drop(h);
    let h = chat_with(&engine, &prefs, WIDE);
    assert!(!has(&h, "Refresh"), "stays closed");
}
