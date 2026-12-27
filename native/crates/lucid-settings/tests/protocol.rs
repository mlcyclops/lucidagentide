// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The document: its examples, its two lists and its table.

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::*;
use lucid_settings::json::same;
use lucid_settings::registry::{Effect, ORDINARY, SECURITY, UNLISTED};
use serde_json::{Value, json};

fn doc(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/parity")
        .join(name);
    std::fs::read_to_string(path)
        .expect(name)
        .replace("\r\n", "\n")
}

/// The keys of every object, in order.
fn keys(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                out.push(key.clone());
                keys(value, out);
            }
        }
        Value::Array(list) => list.iter().for_each(|value| keys(value, out)),
        _ => {}
    }
}

#[test]
fn every_example_of_the_document() {
    let examples: Vec<Value> =
        serde_json::from_str(&doc("settings-path-examples.json")).expect("examples");
    assert!(examples.len() >= 48, "{}", examples.len());
    for example in &examples {
        let name = example["name"].as_str().expect("a name");
        let scratch = Scratch::new();
        scratch.put(&serde_json::to_string_pretty(&example["file"]).expect("text"));
        let owner = owner(&scratch, &FakeClock::new(), &MemoryVault::with(&[]));
        let expires = NOW + example["expiresIn"].as_i64().unwrap_or(5000);
        let body = if let Some(body) = example["body"].as_str() {
            body.replace("$EXPIRES", &expires.to_string())
        } else {
            let mut message = json!({"v": 1, "id": "one", "expires": expires});
            for (key, value) in example["message"].as_object().expect("a message") {
                message[key] = value.clone();
            }
            message.to_string()
        };
        let answer = post(&owner, &body);
        let want = format!(
            "{} {}",
            example["status"],
            example["result"].as_str().expect("a result")
        );
        assert_eq!(told(&answer), want, "{name}: {}", answer.body);
        let after = scratch.json();
        assert!(same(&after, &example["after"]), "{name}: {after}");
        let (mut got, mut expected) = (vec![], vec![]);
        keys(&after, &mut got);
        keys(&example["after"], &mut expected);
        assert_eq!(got, expected, "{name}: the order of keys");
    }
}

#[test]
fn the_lists_and_the_table_are_those_of_the_document() {
    let doc = doc("settings-path.md");
    let part = |from: &str, to: &str| {
        let start = doc.find(from).expect(from) + from.len();
        &doc[start..start + doc[start..].find(to).expect(to)]
    };
    let quoted = |text: &str| -> Vec<String> {
        text.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    };
    let word = |effect: &Effect| format!("{effect:?}").to_lowercase();

    let mut table: Vec<(String, Vec<String>)> = part("### Security settings\n", "An empty cell")
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').collect();
            let name = if cells.get(1)?.contains("neither list") {
                "*".to_owned()
            } else {
                quoted(cells[1]).pop()?
            };
            Some((name, quoted(cells[2])))
        })
        .collect();
    assert_eq!(
        table.pop(),
        Some(("*".to_owned(), UNLISTED.iter().map(word).collect()))
    );
    let here: Vec<(String, Vec<String>)> = SECURITY
        .iter()
        .map(|(name, effects)| ((*name).to_owned(), effects.iter().map(word).collect()))
        .collect();
    assert_eq!(here, table);

    assert_eq!(
        ORDINARY,
        quoted(part("### Ordinary settings\n", "After a change"))
    );

    // Every word of the table is explained, and the other way round.
    let explained: BTreeSet<String> = part("| Word | The owner |", "Order:")
        .lines()
        .filter_map(|l| quoted(l.split('|').nth(1)?).pop())
        .collect();
    let used: BTreeSet<String> = here.into_iter().flat_map(|(_, effects)| effects).collect();
    assert_eq!(used, explained);
}

#[test]
fn the_maps_and_the_notes_are_those_of_the_document() {
    let doc = doc("settings-path.md");
    let names = |from: &str, to: &str| -> Vec<String> {
        let start = doc.find(from).expect(from) + from.len();
        let text = &doc[start..start + doc[start..].find(to).expect(to)];
        text.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        lucid_settings::registry::MAPS,
        names("with a path of two elements:", ".")
    );
    assert_eq!(
        lucid_settings::registry::NOTES,
        names("writes down for itself:", ".")
    );
}
