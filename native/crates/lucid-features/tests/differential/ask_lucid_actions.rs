// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_features::ask_lucid_actions::{
    ACTION_LIMITS, ASK_ACTION_KINDS, ASK_ACTIONS_BRIEF, ASK_SETTING_KEYS, ASK_VIEWS, AskRisk,
    AskView, KnownIds, SettingValues, Withheld, action_details, action_text, known_from,
    parse_actions, settings_context, split_actions,
};
use serde_json::{Value, json};

use crate::check;

fn strings(v: &Value) -> Vec<String> {
    let all = v.as_array().expect("an array of ids");
    all.iter()
        .map(|s| s.as_str().expect("an id").to_owned())
        .collect()
}

fn known_json(k: &KnownIds) -> Value {
    json!({ "laneIds": k.lane_ids, "taskIds": k.task_ids, "hasGoal": k.has_goal })
}

fn constants() -> Value {
    let settings: Vec<Value> = ASK_SETTING_KEYS
        .into_iter()
        .map(|k| {
            let values = match k.values() {
                SettingValues::OneOf(all) => json!(all),
                _ => json!("id"),
            };
            json!([k.as_str(), k.label(), values])
        })
        .collect();
    let l = ACTION_LIMITS;
    json!({
        "brief": ASK_ACTIONS_BRIEF,
        "limits": { "name": l.name, "label": l.label, "why": l.why, "prompt": l.prompt, "title": l.title, "contract": l.contract, "check": l.check, "checks": l.checks, "instruction": l.instruction },
        "kinds": ASK_ACTION_KINDS.map(|k| json!([k.as_str(), k.label()])),
        "risks": { "low": AskRisk::Low.label(), "setting": AskRisk::Setting.label(), "write": AskRisk::Write.label(), "command": AskRisk::Command.label(), "external": AskRisk::External.label() },
        "views": ASK_VIEWS.map(AskView::as_str),
        "settings": settings,
    })
}

pub(crate) fn run(m: &Value) {
    check(m, "split_actions", |i| {
        let s = split_actions(i.as_str().expect("a reply"));
        json!({ "text": s.text, "blocks": s.blocks })
    });
    check(m, "parse_actions", |i| {
        let k = &i["known"];
        let known = KnownIds {
            lane_ids: strings(&k["laneIds"]),
            task_ids: strings(&k["taskIds"]),
            has_goal: k["hasGoal"].as_bool().expect("hasGoal"),
            images: k["images"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
        };
        let p = parse_actions(i["reply"].as_str().expect("a reply"), &known);
        let shown: Vec<Value> = p
            .actions
            .iter()
            .map(|a| json!({ "text": action_text(a), "rows": action_details(a) }))
            .collect();
        let mut out = serde_json::to_value(&p).expect("actions serialize");
        out["shown"] = json!(shown);
        out
    });
    check(m, "settings_context", |i| {
        serde_json::to_value(settings_context(i)).expect("a context serializes")
    });
    check(m, "known_from", |i| {
        let flag = |k: &str| i["withheld"][k].as_bool().expect(k);
        let withheld = Withheld {
            fleet: flag("fleet"),
            orbit: flag("orbit"),
        };
        known_json(&known_from(&i["status"], &i["snapshot"], withheld))
    });
    check(m, "constants", |_| constants());
}
