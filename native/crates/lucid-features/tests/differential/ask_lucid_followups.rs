// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_features::ask_lucid_followups::{
    ASK_FOLLOWUPS_BRIEF, FOLLOWUP_LIMITS, MAX_FOLLOWUPS, split_followups,
};
use serde_json::{Value, json};

use crate::check;

pub(crate) fn run(m: &Value) {
    check(m, "split_followups", |i| {
        let r = split_followups(i.as_str().expect("a reply"));
        json!({ "text": r.text, "followups": r.followups, "dropped": r.dropped })
    });
    check(
        m,
        "constants",
        |_| json!({ "brief": ASK_FOLLOWUPS_BRIEF, "max": MAX_FOLLOWUPS, "limits": { "min": FOLLOWUP_LIMITS.min, "max": FOLLOWUP_LIMITS.max } }),
    );
}
