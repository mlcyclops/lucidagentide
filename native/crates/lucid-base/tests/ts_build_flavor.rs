// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/build_flavor.test.ts` (13 tests).
#![expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "test helper takes the same reference shape as the API under test"
)]

use std::collections::HashMap;

use lucid_base::build_flavor::{
    AGENT_FLAVOR, BuildFeatures, BuildFlavor, BuildRuntimeInfo, CREATOR_FLAVOR, OmpMode,
    PermissionMode, UiMode, UiModePosture, build_info_view, flavor_info, normalize_build_flavor,
    normalize_ui_mode, resolve_build_flavor, ui_mode_posture,
};
use serde_json::{Value, json};

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn features(f: &BuildFeatures) -> [bool; 5] {
    let BuildFeatures {
        creator_mode,
        integration_registry,
        local_monitoring,
        cpu_gpu_odometer,
        creator_library,
    } = *f;
    [
        creator_mode,
        integration_registry,
        local_monitoring,
        cpu_gpu_odometer,
        creator_library,
    ]
}

#[test]
fn ts_build_flavor_the_two_flavors_never_share_an_identity_that_would_collide_side_by_side() {
    let (a, c) = (&AGENT_FLAVOR, &CREATOR_FLAVOR);
    assert_ne!(a.app_id, c.app_id);
    assert_ne!(a.product_name, c.product_name);
    assert_ne!(a.artifact_stem, c.artifact_stem);
    assert_ne!(a.default_port, c.default_port);
    assert_ne!(a.default_relay_port, c.default_relay_port);
    assert_ne!(a.default_whisper_port, c.default_whisper_port);
    assert_ne!(a.auth_protocol, c.auth_protocol);
}

#[test]
fn ts_build_flavor_the_standard_build_keeps_its_shipped_values_a_creator_change_must_never_move_them()
 {
    assert_eq!(AGENT_FLAVOR.app_id, "com.lucidagentide.desktop");
    assert_eq!(AGENT_FLAVOR.product_name, "LucidAgentIDE");
    assert_eq!(AGENT_FLAVOR.default_port, 5319);
    assert_eq!(AGENT_FLAVOR.default_relay_port, 8790);
    assert_eq!(AGENT_FLAVOR.default_whisper_port, 9111);
    assert_eq!(AGENT_FLAVOR.auth_protocol, "lucid");
    assert!(!AGENT_FLAVOR.creator_build);
}

#[test]
fn ts_build_flavor_creator_runs_on_5320_and_claims_its_own_scheme_never_lucid() {
    assert_eq!(CREATOR_FLAVOR.default_port, 5320);
    assert_eq!(CREATOR_FLAVOR.auth_protocol, "lucid-creator");
    assert!(CREATOR_FLAVOR.creator_build);
}

#[test]
fn ts_build_flavor_only_the_creator_flavor_carries_creator_features() {
    assert!(features(&CREATOR_FLAVOR.features).iter().all(|on| *on));
    assert!(features(&AGENT_FLAVOR.features).iter().all(|on| !*on));
}

#[test]
fn ts_build_flavor_anything_unrecognized_is_the_standard_build_a_typo_can_never_unlock_creator() {
    for raw in [
        json!(""),
        json!("  "),
        json!("Creatorr"),
        json!("creater"),
        json!("nonsense"),
        Value::Null,
        json!(7),
        json!({}),
    ] {
        assert_eq!(normalize_build_flavor(&raw), BuildFlavor::Agent, "{raw}");
    }
    assert_eq!(
        normalize_build_flavor(&json!("Creator")),
        BuildFlavor::Creator
    );
    assert_eq!(
        normalize_build_flavor(&json!(" creator ")),
        BuildFlavor::Creator
    );
}

#[test]
fn ts_build_flavor_packaged_metadata_wins_then_env_then_standard_an_inherited_lucid_build_flavor_never_flips_an_installed_app()
 {
    let creator_env = env(&[("LUCID_BUILD_FLAVOR", "creator")]);
    let agent_env = env(&[("LUCID_BUILD_FLAVOR", "agent")]);
    let empty = HashMap::new();
    let creator = json!("creator");
    let agent = json!("agent");
    assert_eq!(
        resolve_build_flavor(Some(&creator_env), None),
        BuildFlavor::Creator
    );
    assert_eq!(
        resolve_build_flavor(Some(&empty), Some(&creator)),
        BuildFlavor::Creator
    );
    // The Agent engine exports LUCID_BUILD_FLAVOR=agent to every shell it starts; Creator launched from one stays Creator.
    assert_eq!(
        resolve_build_flavor(Some(&agent_env), Some(&creator)),
        BuildFlavor::Creator
    );
    assert_eq!(
        resolve_build_flavor(Some(&creator_env), Some(&agent)),
        BuildFlavor::Agent
    );
    assert_eq!(resolve_build_flavor(Some(&empty), None), BuildFlavor::Agent);
    assert_eq!(
        resolve_build_flavor(None, Some(&Value::Null)),
        BuildFlavor::Agent
    );
}

#[test]
fn ts_build_flavor_flavor_info_round_trips_the_constants() {
    assert!(std::ptr::eq(
        flavor_info(BuildFlavor::Creator),
        &raw const CREATOR_FLAVOR
    ));
    assert!(std::ptr::eq(
        flavor_info(BuildFlavor::Agent),
        &raw const AGENT_FLAVOR
    ));
}

#[test]
fn ts_build_flavor_creator_is_accepted_only_in_a_creator_build_a_standard_build_folds_it_to_agent()
{
    assert_eq!(normalize_ui_mode(&json!("creator"), true), UiMode::Creator);
    assert_eq!(normalize_ui_mode(&json!("creator"), false), UiMode::Agent);
    assert_eq!(normalize_ui_mode(&json!("CREATOR"), true), UiMode::Creator);
}

#[test]
fn ts_build_flavor_ask_and_plan_are_unchanged_in_both_builds_and_garbage_is_agent() {
    for creator_build in [true, false] {
        assert_eq!(normalize_ui_mode(&json!("ask"), creator_build), UiMode::Ask);
        assert_eq!(
            normalize_ui_mode(&json!("plan"), creator_build),
            UiMode::Plan
        );
        assert_eq!(
            normalize_ui_mode(&json!("bogus"), creator_build),
            UiMode::Agent
        );
        assert_eq!(
            normalize_ui_mode(&Value::Null, creator_build),
            UiMode::Agent
        );
    }
}

#[test]
fn ts_build_flavor_creator_posture_is_byte_identical_to_agent_it_is_a_workspace_never_a_permission_change()
 {
    assert_eq!(
        ui_mode_posture(UiMode::Creator),
        ui_mode_posture(UiMode::Agent)
    );
    assert_eq!(
        ui_mode_posture(UiMode::Creator),
        UiModePosture {
            omp_mode: OmpMode::Default,
            permission_mode: PermissionMode::Auto
        }
    );
}

#[test]
fn ts_build_flavor_ask_still_forwards_every_tool_permission_and_plan_is_still_read_only() {
    assert_eq!(
        ui_mode_posture(UiMode::Ask),
        UiModePosture {
            omp_mode: OmpMode::Default,
            permission_mode: PermissionMode::Ask
        }
    );
    assert_eq!(
        ui_mode_posture(UiMode::Plan),
        UiModePosture {
            omp_mode: OmpMode::Plan,
            permission_mode: PermissionMode::Auto
        }
    );
}

fn runtime() -> BuildRuntimeInfo {
    BuildRuntimeInfo {
        version: "1.14.0".into(),
        port: 5320,
        data_root: "/data/LucidCreator".into(),
        settings_file: "/data/LucidCreator/lucid-gui.json".into(),
        personal_dir: "/data/LucidCreator/personal".into(),
        platform: "darwin".into(),
        ..Default::default()
    }
}

#[test]
fn ts_build_flavor_reports_the_running_port_beside_the_flavor_default_and_scopes_the_vault() {
    let v = build_info_view(&CREATOR_FLAVOR, &runtime());
    assert_eq!(v.flavor, BuildFlavor::Creator);
    assert!(v.creator_build);
    assert_eq!(v.default_port, 5320);
    assert_eq!(v.port, 5320);
    assert_eq!(v.vault_scope, BuildFlavor::Creator);
    assert!(v.features.cpu_gpu_odometer);
}

#[test]
fn ts_build_flavor_carries_no_credential_shaped_field_at_all_paths_only() {
    // TS serializes with JSON.stringify; the Rust view has no serializer, so its Debug form (every field
    // name and value) is checked, with the banned names in Rust's snake_case spelling.
    let text = format!("{:?}", build_info_view(&CREATOR_FLAVOR, &runtime()));
    for banned in ["token", "secret", "api_key", "vault_ref", "password"] {
        assert!(!text.contains(banned), "{banned}");
    }
}
