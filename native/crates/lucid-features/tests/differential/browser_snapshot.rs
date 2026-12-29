// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_features::browser_snapshot::{
    BROWSER_POLICY_WORLD, BrowserAction, BrowserPage, MARKER_JS, MAX_ACTIONS, SNAPSHOT_JS,
    freshness_js, freshness_of, is_browser_action, is_browser_page_shape, settle_js, target_js,
};
use serde_json::{Value, json};

use crate::check;

pub(crate) fn run(m: &Value) {
    check(
        m,
        "scripts",
        |_| json!({ "snapshot": SNAPSHOT_JS, "marker": MARKER_JS, "none": freshness_js(None), "world": BROWSER_POLICY_WORLD, "max": MAX_ACTIONS }),
    );
    check(m, "built", |i| {
        let a = BrowserAction::from_value(&i["action"]).expect("a valid action");
        let page = BrowserPage::from_value(&i["page"]).expect("a page");
        let fresh = freshness_js(Some(&a));
        let fresh = if fresh == MARKER_JS { "marker" } else { &fresh };
        json!({ "fresh": fresh, "target": target_js(&a), "settle": settle_js(&a), "of": freshness_of(&page, &a) })
    });
    check(m, "is_action", |i| json!(is_browser_action(i)));
    check(m, "is_page", |i| json!(is_browser_page_shape(i)));
}
