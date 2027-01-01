// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_base::native_dialog as d;
use serde_json::{Value, json};

#[test]
fn diff_native_dialog() {
    let fx = super::common::fixture();
    let fx = &fx["native_dialog"];
    let rows = |key: &str| fx[key].as_array().expect("fixture rows").iter();
    let text = |v: &Value| v.as_str().expect("fixture string").to_owned();
    assert_eq!(fx["marks"], json!([d::PICKED_MARK, d::CANCEL_MARK]));
    assert_eq!(fx["script"], Value::from(d::win_pick_script()));
    for row in rows("parse") {
        let got = match d::parse_win_pick(&text(&row[0])) {
            d::PickParse::Picked(path) => json!({"status": "picked", "path": path}),
            d::PickParse::Cancelled => json!({"status": "cancelled"}),
            d::PickParse::Error => json!({"status": "error"}),
        };
        assert_eq!(got, row[1], "{}", row[0]);
    }
    for row in rows("reason") {
        let got = d::win_pick_failure_reason(&text(&row[0]));
        assert_eq!(Value::from(got), row[1], "{}", row[0]);
    }
    for row in rows("mac") {
        let title = text(&row[0]);
        assert_eq!(
            json!([
                title,
                d::escape_apple_script(&title),
                d::mac_pick_source(&title)
            ]),
            *row
        );
    }
    for row in rows("linux") {
        let commands = d::linux_pick_commands(&text(&row[0]), row[1].as_str());
        assert_eq!(json!(commands), row[2], "{} {}", row[0], row[1]);
    }
}
