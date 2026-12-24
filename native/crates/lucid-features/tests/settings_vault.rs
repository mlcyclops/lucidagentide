// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The owner of the settings file over the real vault. Fake secrets, temporary files.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

mod vault_common;

use std::fs;
use std::sync::Arc;

use lucid_features::settings_vault::SettingsVault;
use lucid_features::vault_destinations::DestinationSettings;
use lucid_settings::change::Change;
use lucid_settings::clock::SystemClock;
use lucid_settings::owner::{FollowUp, Owner};
use lucid_settings::registry::Effect;
use serde_json::{Value, json};
use vault_common::Engine;

struct Nothing;

impl FollowUp for Nothing {
    fn run(&self, _: Effect, _: &[Change]) -> Result<(), String> {
        Ok(())
    }
}

fn owner(e: &Engine) -> Owner {
    Owner::open(
        e.scratch.0.join("lucid-gui.json"),
        "token",
        Arc::new(SystemClock::default()),
        Arc::new(SettingsVault::new(Arc::clone(&e.store))),
        Box::new(Nothing),
        Arc::new(|_: &str| {}),
    )
    .unwrap()
}

fn file(e: &Engine) -> Value {
    serde_json::from_slice(&fs::read(e.scratch.0.join("lucid-gui.json")).unwrap()).unwrap()
}

#[test]
fn char_settings_vault_a_key_saved_in_settings_is_an_entry_of_the_vault() {
    let e = Engine::new();
    e.put("other", "stays");
    let owner = owner(&e);
    owner
        .update(|s| {
            s.values.insert("theme".into(), json!("lucid-dark"));
            s.values
                .insert("keys".into(), json!({"GROQ_API_KEY": "gsk-FAKE"}));
        })
        .unwrap();
    assert_eq!(e.get("key:GROQ_API_KEY").as_deref(), Some("gsk-FAKE"));
    assert!(!file(&e).to_string().contains("gsk-FAKE"));
    let shown = Owner::load(&owner).unwrap();
    assert_eq!(shown.values["keys"]["GROQ_API_KEY"], "gsk-FAKE");
    owner
        .update(|s| {
            s.values.insert("keys".into(), json!({}));
        })
        .unwrap();
    assert_eq!(e.get("key:GROQ_API_KEY"), None);
    assert_eq!(e.get("other").as_deref(), Some("stays"));
}

#[test]
fn char_settings_vault_the_destinations_are_a_setting() {
    let e = Engine::new();
    let owner = owner(&e);
    let settings: &dyn DestinationSettings = &owner;
    assert_eq!(settings.load().unwrap(), Vec::<Value>::new());
    let one = json!({"id": "dest-1", "name": "KV", "config": {}});
    settings.update(&mut |all| all.push(one.clone())).unwrap();
    assert_eq!(settings.load().unwrap(), std::slice::from_ref(&one));
    assert_eq!(file(&e)["vaultDestinations"], json!([one]));
    settings.update(&mut Vec::clear).unwrap();
    assert_eq!(file(&e).get("vaultDestinations"), None);
}
