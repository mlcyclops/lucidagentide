// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::as_conversions,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "test helper takes the same reference shape as the API under test"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::collections::HashMap;

use lucid_base::build_capabilities::{BUILD_CAPABILITY_NAMES, BuildCapability};
use lucid_base::build_flavor::{
    AGENT_FLAVOR, BuildFeatures, BuildFlavor, BuildFlavorInfo, BuildRuntimeInfo, CREATOR_FLAVOR,
    UI_MODES, build_info_view, flavor_info, normalize_build_flavor, normalize_ui_mode,
    resolve_build_flavor, ui_mode_posture,
};
use serde_json::{Value, json};

fn features(f: &BuildFeatures) -> Value {
    json!({
        "creatorMode": f.creator_mode,
        "integrationRegistry": f.integration_registry,
        "localMonitoring": f.local_monitoring,
        "cpuGpuOdometer": f.cpu_gpu_odometer,
        "creatorLibrary": f.creator_library,
    })
}

fn info_json(i: &BuildFlavorInfo) -> Value {
    json!({
        "flavor": i.flavor.as_str(),
        "creatorBuild": i.creator_build,
        "appId": i.app_id,
        "productName": i.product_name,
        "displayName": i.display_name,
        "artifactStem": i.artifact_stem,
        "defaultPort": i.default_port,
        "defaultRelayPort": i.default_relay_port,
        "defaultWhisperPort": i.default_whisper_port,
        "authProtocol": i.auth_protocol,
        "features": features(&i.features),
    })
}

fn flavor(s: &str) -> BuildFlavor {
    match s {
        "agent" => BuildFlavor::Agent,
        "creator" => BuildFlavor::Creator,
        _ => panic!("flavor {s}"),
    }
}

fn cap(name: &str) -> BuildCapability {
    *BUILD_CAPABILITY_NAMES
        .iter()
        .find(|c| c.as_str() == name)
        .unwrap()
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn runtime(r: &Value) -> BuildRuntimeInfo {
    BuildRuntimeInfo {
        version: r["version"].as_str().unwrap().into(),
        port: r["port"].as_u64().unwrap() as u16,
        data_root: r["dataRoot"].as_str().unwrap().into(),
        crash_dump_dir: opt_str(&r["crashDumpDir"]),
        settings_file: r["settingsFile"].as_str().unwrap().into(),
        personal_dir: r["personalDir"].as_str().unwrap().into(),
        platform: r["platform"].as_str().unwrap().into(),
        port_rolled_from: r["portRolledFrom"].as_u64().map(|p| p as u16),
        port_roll_holder: opt_str(&r["portRollHolder"]),
        capabilities: r["capabilities"].as_array().map(|a| {
            a.iter()
                .map(|v| cap(v.as_str().unwrap()))
                .collect::<Vec<_>>()
        }),
    }
}

#[test]
fn diff_build_flavor() {
    let all = super::common::fixture();
    let fx = &all["build_flavor"];
    let cases = |f: &str| {
        let list = fx[f].as_array().unwrap().clone();
        assert!(!list.is_empty(), "{f}");
        list
    };

    for c in cases("normalizeBuildFlavor") {
        let got = normalize_build_flavor(&c["input"]).as_str();
        assert_eq!(
            json!(got),
            c["output"],
            "normalizeBuildFlavor {}",
            c["input"]
        );
    }
    for c in cases("flavorInfo") {
        let got = flavor_info(flavor(c["input"].as_str().unwrap()));
        assert_eq!(info_json(got), c["output"]);
    }
    // The constants themselves, field for field.
    assert_eq!(info_json(&AGENT_FLAVOR), cases("flavorInfo")[0]["output"]);
    assert_eq!(info_json(&CREATOR_FLAVOR), cases("flavorInfo")[1]["output"]);

    for c in cases("resolveBuildFlavor") {
        let i = &c["input"];
        let env: Option<HashMap<String, String>> = i["env"].as_object().map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect()
        });
        let pkg = (!i["pkg"].is_null()).then_some(&i["pkg"]);
        let got = resolve_build_flavor(env.as_ref(), pkg).as_str();
        assert_eq!(json!(got), c["output"], "resolveBuildFlavor {i}");
    }
    for c in cases("normalizeUiMode") {
        let i = &c["input"];
        let got = normalize_ui_mode(&i["raw"], i["creatorBuild"].as_bool().unwrap()).as_str();
        assert_eq!(json!(got), c["output"], "normalizeUiMode {i}");
    }
    let postures = cases("uiModePosture");
    assert_eq!(postures.len(), UI_MODES.len());
    for (mode, c) in UI_MODES.iter().zip(&postures) {
        assert_eq!(json!(mode.as_str()), c["input"]);
        let p = ui_mode_posture(*mode);
        let got =
            json!({ "ompMode": p.omp_mode.as_str(), "permissionMode": p.permission_mode.as_str() });
        assert_eq!(got, c["output"], "uiModePosture {}", c["input"]);
    }
    for c in cases("buildInfoView") {
        let i = &c["input"];
        let info = flavor_info(flavor(i["flavor"].as_str().unwrap()));
        let v = build_info_view(info, &runtime(&i["runtime"]));
        let got = json!({
            "flavor": v.flavor.as_str(),
            "creatorBuild": v.creator_build,
            "appId": v.app_id,
            "productName": v.product_name,
            "displayName": v.display_name,
            "version": v.version,
            "defaultPort": v.default_port,
            "port": v.port,
            "authProtocol": v.auth_protocol,
            "dataRoot": v.data_root,
            "crashDumpDir": v.crash_dump_dir,
            "settingsFile": v.settings_file,
            "personalDir": v.personal_dir,
            "vaultScope": v.vault_scope.as_str(),
            "features": features(&v.features),
            "platform": v.platform,
            "portRolledFrom": v.port_rolled_from,
            "portRollHolder": v.port_roll_holder,
            "capabilities": v.capabilities.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        });
        assert_eq!(got, c["output"], "buildInfoView {i}");
    }
}
