// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The names a vault secret may take (ADR-0849), written as data in the case file the TypeScript tests read
//! (`native/fixtures/policy_cases/README.md`). Port of `desktop/env_name_policy.test.ts`, and the states of
//! `desktop/env_name_answer.test.ts` that need no vault.

use std::path::Path;

use lucid_policy::env_names::*;
use lucid_policy::json::Value;

use EnvNameState::{Ask, In, Out};

const CASES: &str = include_str!("../../../fixtures/policy_cases/env_names.json");

#[test]
fn the_copy_equals_the_shared_case_file_where_both_exist() {
    let shared = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../desktop/fixtures/policy_cases/env_names.json");
    match std::fs::read_to_string(shared) {
        Ok(text) => assert!(text == CASES, "the copy of env_names.json differs"),
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}"),
    }
}

#[test]
fn every_name_case() {
    let cases = Value::parse(CASES).expect("the case file parses");
    let cases = cases.as_array().expect("a list");
    assert!(!cases.is_empty(), "no cases");
    let failed: Vec<&str> = cases
        .iter()
        .filter_map(|c| {
            let name = c.get("name").and_then(Value::as_str).expect("name");
            let is = |key| c.get(key).and_then(Value::as_bool);
            let same = c.get("group").and_then(Value::as_str)
                == Some(env_name_group(name).as_str())
                && is("workspace") == Some(may_hold_workspace_env(name))
                && is("global") == Some(may_hold_global_env(name));
            (!same).then_some(name)
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} failed: {failed:?}",
        failed.len(),
        cases.len()
    );
}

#[test]
fn a_name_that_is_not_shaped_like_a_credential_is_asked_once() {
    let sessions = Some(NameAnswer::Sessions);
    let not = Some(NameAnswer::NotSessions);
    let states = |name| [None, sessions, not].map(|a| workspace_name_state(name, a));
    assert_eq!(states("DATABASE_URL"), [Ask, In, Out]);
    assert_eq!(states("STRIPE_API_KEY"), [In, In, In]);
    assert_eq!(
        states("NODE_OPTIONS"),
        [Out, Out, Out],
        "an answer frees no reserved name"
    );
    for bad in ["", "1A", "A-B", "A=B", "A B", "É", &"A".repeat(129)] {
        assert_eq!(states(bad), [Out, Out, Out], "{bad:?}");
    }
    let applies =
        |shown, held, answer| answer_applies(shown, held, workspace_name_state(held, answer));
    assert!(applies("DATABASE_URL", "DATABASE_URL", None));
    assert!(!applies("DATABASE_URL", "OTHER_URL", None), "renamed since");
    assert!(
        !applies("DATABASE_URL", "DATABASE_URL", not),
        "answered before"
    );
    assert!(!applies("NODE_OPTIONS", "NODE_OPTIONS", None));
    assert_eq!(NameAnswer::parse("sessions"), sessions);
    assert_eq!(NameAnswer::parse("Sessions"), None);
}

#[test]
fn a_name_settings_configures_keeps_its_global_slot_and_no_workspace_gets_a_reserved_one() {
    let sessions = Some(NameAnswer::Sessions);
    for name in provider_config_envs() {
        assert_eq!(global_name_state(name, sessions), In, "{name}");
        assert!(may_hold_global_env(name), "{name}");
    }
    assert_eq!(workspace_name_state("NODE_EXTRA_CA_CERTS", sessions), Out);
    assert_eq!(global_name_state("DATABASE_URL", None), Ask);
    assert_eq!(global_name_state("node_extra_ca_certs", sessions), Out);
}

/// An address or a certificate file goes in with the user's yes only: Settings gives it on a save, and a restore, a pull
/// or an agent's request brings none.
#[test]
fn a_provider_field_that_is_a_reserved_name_is_asked_once_in_the_global_slot() {
    let mut asked = 0;
    for name in provider_config_envs() {
        let reserved = is_reserved_env_name(name) || name == "GOOGLE_APPLICATION_CREDENTIALS";
        asked += usize::from(reserved);
        let want = if reserved {
            [Ask, In, Out]
        } else {
            [In, In, In]
        };
        let answers = [
            None,
            Some(NameAnswer::Sessions),
            Some(NameAnswer::NotSessions),
        ];
        assert_eq!(answers.map(|a| global_name_state(name, a)), want, "{name}");
        let waits = answer_applies(name, name, global_name_state(name, None));
        assert_eq!(waits, reserved, "{name}");
    }
    assert!(asked >= 4, "{asked}");
    for name in [
        "AZURE_OPENAI_BASE_URL",
        "AZURE_OPENAI_RESOURCE_NAME",
        "NODE_EXTRA_CA_CERTS",
        "GOOGLE_APPLICATION_CREDENTIALS",
    ] {
        assert_eq!(global_name_state(name, None), Ask, "{name}");
    }
}

#[test]
fn an_unusual_name_is_explained() {
    let text = unusual_secret_name_text("DATABASE_URL").expect("a line");
    assert!(text.starts_with("DATABASE_URL is not a usual name for a secret."));
    assert_eq!(unusual_secret_name_text("DB_PASSWORD"), None);
}
