// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The shared cases of the promotion gate (keystone 2), the file `harness/memory/promotion_gate.test.ts` runs, and what
//! only this side has: a database that cannot be read.

use std::collections::HashMap;

use lucid_policy::promotion_gate::{
    Promotion, Provenance, TrustLabel, Verdict, gate, most_severe, needs_review,
};
use serde_json::Value;

const CASES: &str = include_str!("../../../../harness/memory/promotion_gate_cases.json");

#[derive(Default)]
struct Db {
    labels: HashMap<String, String>,
    actions: HashMap<String, Vec<String>>,
    broken_labels: bool,
    broken_actions: bool,
}

impl Provenance for Db {
    type Error = &'static str;

    fn label(&mut self, artifact: &str) -> Result<Option<String>, Self::Error> {
        if self.broken_labels {
            return Err("labels");
        }
        Ok(self.labels.get(artifact).cloned())
    }

    fn actions(&mut self, artifact: &str) -> Result<Vec<String>, Self::Error> {
        if self.broken_actions {
            return Err("actions");
        }
        Ok(self.actions.get(artifact).cloned().unwrap_or_default())
    }
}

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().expect("a list")
}

#[test]
fn most_severe_and_needs_review_answer_the_shared_cases() {
    let cases: Value = serde_json::from_str(CASES).expect("cases");
    for case in list(&cases["mostSevere"]) {
        let floor = TrustLabel::parse(text(&case["floor"])).expect("a floor");
        let got = most_severe(list(&case["inputs"]).iter().map(Value::as_str), floor);
        assert_eq!(got.as_str(), text(&case["want"]), "{case}");
    }
    for case in list(&cases["needsReview"]) {
        let want = case["want"].as_bool().expect("a bool");
        assert_eq!(needs_review(case["label"].as_str()), want, "{case}");
    }
}

#[test]
fn the_gate_answers_the_shared_cases() {
    let cases: Value = serde_json::from_str(CASES).expect("cases");
    let gate_cases = list(&cases["gate"]);
    assert!(gate_cases.len() >= 20, "the cases are there");
    for case in gate_cases {
        let name = text(&case["name"]);
        let mut db = Db::default();
        for (id, label) in case["artifacts"].as_object().expect("artifacts") {
            db.labels.insert(id.clone(), text(label).to_owned());
        }
        for (n, step) in list(&case["steps"]).iter().enumerate() {
            let at = format!("{name}, step {n}");
            if let Some(approval) = step.get("approve") {
                db.actions
                    .entry(text(&approval[0]).to_owned())
                    .or_default()
                    .push(text(&approval[1]).to_owned());
                continue;
            }
            let (input, want) = (&step["promote"], &step["want"]);
            let derived: Vec<&str> = input
                .get("derivedFrom")
                .map(|d| list(d).iter().map(text).collect())
                .unwrap_or_default();
            let promotion = Promotion {
                trust: TrustLabel::parse(text(&input["trustLabel"])).expect("a label"),
                source: input.get("sourceArtifactId").map(text),
                derived_from: &derived,
            };
            let got = gate(&promotion, &mut db).expect("the database reads");
            let promoted = matches!(got, Verdict::Promote { .. });
            assert_eq!(Some(promoted), want["promoted"].as_bool(), "{at}: {got:?}");
            assert_eq!(got.reason(), text(&want["reason"]), "{at}");
            assert_eq!(
                got.source_trust().map(TrustLabel::as_str),
                want["sourceTrust"].as_str(),
                "{at}"
            );
            let event = got.blocked_event().map(
                |(artifact, reason)| serde_json::json!({ "artifact": artifact, "reason": reason }),
            );
            assert_eq!(event.as_ref(), want.get("event"), "{at}");
            if let Verdict::Promote { source, .. } = got {
                assert_eq!(source, want["source"].as_str(), "{at}");
            }
        }
    }
}

#[test]
fn a_database_that_cannot_be_read_promotes_nothing() {
    let mut db = Db {
        broken_labels: true,
        ..Db::default()
    };
    let derived = ["a"];
    let promotion = Promotion {
        trust: TrustLabel::Trusted,
        source: None,
        derived_from: &derived,
    };
    assert_eq!(gate(&promotion, &mut db), Err("labels"));

    db.broken_labels = false;
    db.broken_actions = true;
    db.labels.insert("a".to_owned(), "suspicious".to_owned());
    assert_eq!(gate(&promotion, &mut db), Err("actions"));
}
