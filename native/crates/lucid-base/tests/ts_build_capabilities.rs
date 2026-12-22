// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/build_capabilities.test.ts` (15 tests).
#![expect(
    clippy::as_conversions,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "test helper takes ownership like the TS callback"
)]

use std::collections::HashMap;

use lucid_base::build_capabilities::{
    BUILD_CAPABILITIES_ENV, BUILD_CAPABILITIES_PACKAGE_KEY, BUILD_CAPABILITY_NAMES,
    BuildCapability, BuildCapabilitySource, build_capabilities, engine_build_capabilities_env,
    fix_build_capabilities, has_build_capability, is_build_capability,
    normalize_build_capabilities, package_json_from_asar, packaged_build_capabilities,
    parse_build_capabilities_list, resolve_build_capabilities, resolve_engine_build_capabilities,
    stamped_package_json,
};
use lucid_base::build_flavor::{AGENT_FLAVOR, BuildRuntimeInfo, build_info_view};
use serde_json::{Value, json};

use BuildCapability::*;

/// JSON.stringify({ name, lucidBuildFlavor, [KEY]: caps }) with the TS key order.
fn stamped(caps: Value) -> String {
    format!(
        "{{\"name\":\"lucidagentide\",\"lucidBuildFlavor\":\"agent\",\"{BUILD_CAPABILITIES_PACKAGE_KEY}\":{caps}}}"
    )
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn names(caps: &[BuildCapability]) -> Vec<&'static str> {
    caps.iter().map(|c| c.as_str()).collect()
}

#[test]
fn ts_build_capabilities_the_set_is_closed_and_exactly_the_ten_names_of_the_review_on_851() {
    assert_eq!(
        names(&BUILD_CAPABILITY_NAMES),
        [
            "github",
            "linear",
            "phonePush",
            "gitPush",
            "coordinator",
            "worktreeSetup",
            "jobPrecheck",
            "externalAgents",
            "terminal",
            "remoteChanges",
        ]
    );
    assert!(is_build_capability("terminal"));
    assert!(!is_build_capability("Terminal"));
    assert!(!is_build_capability("shell"));
    // isBuildCapability(1): a non-string cannot reach a &str parameter; the nearest input is "1".
    assert!(!is_build_capability("1"));
}

#[test]
fn ts_build_capabilities_normalize_keeps_known_names_once_in_canonical_order_and_drops_everything_else()
 {
    assert_eq!(
        normalize_build_capabilities(&json!(["terminal", "github", " terminal ", "github"])),
        [Github, Terminal]
    );
    assert_eq!(
        normalize_build_capabilities(&json!([
            "github",
            "bogus",
            "GITHUB",
            7,
            null,
            { "github": true }
        ])),
        [Github]
    );
    assert_eq!(normalize_build_capabilities(&json!("github")), []);
    assert_eq!(normalize_build_capabilities(&json!({ "github": true })), []);
    assert_eq!(normalize_build_capabilities(&Value::Null), []);
}

#[test]
fn ts_build_capabilities_the_comma_list_env_form_parses_the_same_way() {
    assert_eq!(
        parse_build_capabilities_list(Some("terminal, github,,bogus,terminal")),
        [Github, Terminal]
    );
    assert_eq!(parse_build_capabilities_list(Some("")), []);
    assert_eq!(parse_build_capabilities_list(None), []);
    // parseBuildCapabilitiesList(["github"]): a non-string cannot reach Option<&str>.
}

#[test]
fn ts_build_capabilities_absent_key_unreadable_file_malformed_json_non_object_and_non_array_mean_none()
 {
    let no_key = json!({ "name": "lucidagentide", "lucidBuildFlavor": "agent" }).to_string();
    assert_eq!(packaged_build_capabilities(Some(&no_key)), []);
    assert_eq!(packaged_build_capabilities(None), []);
    assert_eq!(packaged_build_capabilities(Some("{ not json")), []);
    assert_eq!(packaged_build_capabilities(Some("")), []);
    assert_eq!(packaged_build_capabilities(Some("null")), []);
    assert_eq!(packaged_build_capabilities(Some("[\"github\"]")), []);
    assert_eq!(
        packaged_build_capabilities(Some(&stamped(json!("github,terminal")))),
        []
    );
    assert_eq!(
        packaged_build_capabilities(Some(&stamped(json!({ "github": true })))),
        []
    );
    assert_eq!(packaged_build_capabilities(Some(&stamped(Value::Null))), []);
}

#[test]
fn ts_build_capabilities_a_stamped_array_yields_its_known_names_unknown_names_are_dropped_duplicates_collapse()
 {
    assert_eq!(
        packaged_build_capabilities(Some(&stamped(json!(["externalAgents"])))),
        [ExternalAgents]
    );
    assert_eq!(
        packaged_build_capabilities(Some(&stamped(json!([
            "terminal", "bogus", "terminal", "github"
        ])))),
        [Github, Terminal]
    );
    assert_eq!(packaged_build_capabilities(Some(&stamped(json!([])))), []);
}

#[test]
fn ts_build_capabilities_a_packaged_build_ignores_lucid_build_capabilities_entirely() {
    let e = env(&[(BUILD_CAPABILITIES_ENV, "terminal,github")]);
    let linear = stamped(json!(["linear"]));
    let x = json!({ "name": "x" }).to_string();
    let src = |package_json| BuildCapabilitySource {
        packaged: true,
        package_json,
        env: Some(&e),
    };
    assert_eq!(resolve_build_capabilities(&src(Some(&linear))), [Linear]);
    assert_eq!(resolve_build_capabilities(&src(Some(&x))), []);
    assert_eq!(resolve_build_capabilities(&src(None)), []);
}

#[test]
fn ts_build_capabilities_a_dev_run_honors_lucid_build_capabilities_and_ignores_the_package_key() {
    let e = env(&[(BUILD_CAPABILITIES_ENV, "terminal,github")]);
    assert_eq!(
        resolve_build_capabilities(&BuildCapabilitySource {
            packaged: false,
            package_json: None,
            env: Some(&e),
        }),
        [Github, Terminal]
    );
    let linear = stamped(json!(["linear"]));
    let empty = HashMap::new();
    assert_eq!(
        resolve_build_capabilities(&BuildCapabilitySource {
            packaged: false,
            package_json: Some(&linear),
            env: Some(&empty),
        }),
        []
    );
    assert_eq!(
        resolve_build_capabilities(&BuildCapabilitySource {
            packaged: false,
            package_json: None,
            env: None,
        }),
        []
    );
}

/// An Electron asar archive (the layout `@electron/asar` writes) holding `files`, as bytes.
fn asar(files: &[(&str, &str)], unpacked: Option<&str>) -> Vec<u8> {
    let mut table = serde_json::Map::new();
    let mut bodies: Vec<u8> = Vec::new();
    for (name, text) in files {
        let mut entry = json!({ "size": text.len(), "offset": bodies.len().to_string() });
        if unpacked == Some(*name) {
            entry["unpacked"] = json!(true);
        }
        table.insert(name.to_string(), entry);
        bodies.extend_from_slice(text.as_bytes());
    }
    let json = json!({ "files": table }).to_string().into_bytes();
    let padded = (json.len() + 3) & !3;
    let header_size = 8 + padded;
    let mut out = vec![0u8; 8 + header_size + bodies.len()];
    out[0..4].copy_from_slice(&4u32.to_le_bytes());
    out[4..8].copy_from_slice(&(header_size as u32).to_le_bytes());
    out[8..12].copy_from_slice(&((header_size - 4) as u32).to_le_bytes());
    out[12..16].copy_from_slice(&(json.len() as u32).to_le_bytes());
    out[16..16 + json.len()].copy_from_slice(&json);
    out[8 + header_size..].copy_from_slice(&bodies);
    out
}

/// A `ReadRange` over an in-memory file system.
fn mem_read(fs: HashMap<String, Vec<u8>>) -> impl Fn(&str, u64, u64) -> Option<Vec<u8>> {
    move |path, offset, length| {
        let f = fs.get(path)?;
        let start = (offset as usize).min(f.len());
        let end = (offset.saturating_add(length) as usize).min(f.len());
        Some(f[start..end.max(start)].to_vec())
    }
}

fn fs1(path: &str, bytes: Vec<u8>) -> HashMap<String, Vec<u8>> {
    HashMap::from([(path.to_string(), bytes)])
}

const R: &str = "/opt/Lucid/resources";

fn packaged_with(caps: Value) -> Option<String> {
    let bytes = asar(
        &[("package.json", &stamped(caps)), ("dist/main.js", "x")],
        None,
    );
    stamped_package_json(R, &mem_read(fs1(&format!("{R}/app.asar"), bytes)))
}

#[test]
fn ts_build_capabilities_the_stamped_package_json_is_read_out_of_app_asar_else_app_package_json_anything_else_is_null()
 {
    assert_eq!(
        packaged_build_capabilities(packaged_with(json!(["github", "terminal"])).as_deref()),
        [Github, Terminal]
    );
    let loose = stamped(json!(["linear"]));
    assert_eq!(
        stamped_package_json(
            R,
            &mem_read(fs1(
                &format!("{R}/app/package.json"),
                loose.clone().into_bytes()
            ))
        ),
        Some(loose)
    );
    assert_eq!(stamped_package_json(R, &mem_read(HashMap::new())), None);
    assert_eq!(
        stamped_package_json(
            R,
            &mem_read(fs1(
                &format!("{R}/app.asar"),
                b"not an asar at all".to_vec()
            ))
        ),
        None
    );
    assert_eq!(
        package_json_from_asar(
            "/a",
            &mem_read(fs1("/a", asar(&[("dist/main.js", "x")], None)))
        ),
        None
    );
    let gh = stamped(json!(["github"]));
    assert_eq!(
        package_json_from_asar(
            "/a",
            &mem_read(fs1(
                "/a",
                asar(&[("package.json", &gh)], Some("package.json"))
            ))
        ),
        None
    );
    let truncated = asar(&[("package.json", &gh)], None)[..40].to_vec();
    assert_eq!(
        package_json_from_asar("/a", &mem_read(fs1("/a", truncated))),
        None
    );
}

#[test]
fn ts_build_capabilities_a_packaged_engine_handed_a_wider_list_than_its_stamp_lucid_main_token_and_lucid_build_capabilities_set_by_hand_gets_the_stamp_never_more()
 {
    let wide = env(&[
        ("LUCID_MAIN_TOKEN", "x"),
        (BUILD_CAPABILITIES_ENV, "terminal,coordinator,github"),
    ]);
    let w = Some(&wide);
    assert_eq!(
        resolve_engine_build_capabilities(w, true, packaged_with(json!([])).as_deref()),
        []
    );
    assert_eq!(
        resolve_engine_build_capabilities(w, true, packaged_with(json!(["github"])).as_deref()),
        [Github]
    );
    let bare = json!({ "name": "lucidagentide" }).to_string();
    assert_eq!(resolve_engine_build_capabilities(w, true, Some(&bare)), []);
    assert_eq!(resolve_engine_build_capabilities(w, true, None), []);
}

#[test]
fn ts_build_capabilities_packaged_main_s_handoff_and_the_engine_s_own_read_of_the_same_stamp_agree_a_narrower_handoff_narrows()
 {
    let inherited = env(&[
        ("PATH", "/usr/bin"),
        (BUILD_CAPABILITIES_ENV, "terminal,coordinator,github"),
    ]);
    let pkg_text = packaged_with(json!(["github", "linear"]));
    let main_caps = resolve_build_capabilities(&BuildCapabilitySource {
        packaged: true,
        package_json: pkg_text.as_deref(),
        env: Some(&inherited),
    });
    assert_eq!(main_caps, [Github, Linear]);
    let mut engine_env = inherited;
    let (k, v) = engine_build_capabilities_env(&main_caps);
    engine_env.insert(k.to_string(), v);
    assert_eq!(
        resolve_engine_build_capabilities(Some(&engine_env), true, pkg_text.as_deref()),
        [Github, Linear]
    );
    let narrow = env(&[(BUILD_CAPABILITIES_ENV, "linear")]);
    assert_eq!(
        resolve_engine_build_capabilities(Some(&narrow), true, pkg_text.as_deref()),
        [Linear]
    );
    // no handoff: none
    assert_eq!(
        resolve_engine_build_capabilities(Some(&HashMap::new()), true, pkg_text.as_deref()),
        []
    );
}

#[test]
fn ts_build_capabilities_a_dev_engine_reads_the_variable_main_s_handoff_or_a_standalone_run_s_own()
{
    let e = env(&[(BUILD_CAPABILITIES_ENV, "terminal")]);
    assert_eq!(
        resolve_engine_build_capabilities(Some(&e), false, None),
        [Terminal]
    );
    let s = stamped(json!([]));
    assert_eq!(
        resolve_engine_build_capabilities(Some(&e), false, Some(&s)),
        [Terminal]
    );
    assert_eq!(
        resolve_engine_build_capabilities(Some(&HashMap::new()), false, None),
        []
    );
}

#[test]
fn ts_build_capabilities_the_handoff_carries_only_canonical_known_names() {
    assert_eq!(
        engine_build_capabilities_env(&[Terminal, Github, Terminal]),
        ("LUCID_BUILD_CAPABILITIES", "github,terminal".to_string())
    );
    assert_eq!(
        engine_build_capabilities_env(&[]),
        ("LUCID_BUILD_CAPABILITIES", String::new())
    );
}

// The only test in this binary that touches the process-wide list (first fix wins).
#[test]
fn ts_build_capabilities_none_until_fixed_the_first_fix_wins_and_cannot_be_widened_later() {
    assert_eq!(build_capabilities(), []);
    assert!(!has_build_capability(Github));
    assert_eq!(fix_build_capabilities(&[Github]), [Github]);
    assert!(has_build_capability(Github));
    assert!(!has_build_capability(Terminal));
    assert_eq!(fix_build_capabilities(&[Terminal, Github]), [Github]);
    assert!(!has_build_capability(Terminal));
    assert_eq!(build_capabilities(), [Github]);
    // Object.isFrozen: a &'static slice is immutable by type.
}

#[test]
fn ts_build_capabilities_empty_by_default_the_resolved_list_when_given() {
    let runtime = BuildRuntimeInfo {
        version: "2.8.2".into(),
        port: 5319,
        data_root: "/data".into(),
        settings_file: "/data/lucid-gui.json".into(),
        personal_dir: "/data/personal".into(),
        platform: "win32".into(),
        ..Default::default()
    };
    assert_eq!(build_info_view(&AGENT_FLAVOR, &runtime).capabilities, []);
    let with = BuildRuntimeInfo {
        capabilities: Some(vec![Github, Terminal]),
        ..runtime
    };
    assert_eq!(
        build_info_view(&AGENT_FLAVOR, &with).capabilities,
        [Github, Terminal]
    );
}

#[test]
fn ts_build_capabilities_neither_the_standard_build_nor_the_creator_overlay_names_a_capability() {
    // Reads the repo's packaging config, as the TS test does.
    let desktop = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../desktop");
    let pkg: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{desktop}/package.json")).unwrap())
            .unwrap();
    let extra = pkg["build"]["extraMetadata"].as_object();
    assert!(extra.is_none_or(|m| !m.contains_key(BUILD_CAPABILITIES_PACKAGE_KEY)));
    assert!(
        !pkg.as_object()
            .unwrap()
            .contains_key(BUILD_CAPABILITIES_PACKAGE_KEY)
    );
    // electron-builder.creator.cjs is JavaScript: the key must not appear in it at all.
    let creator =
        std::fs::read_to_string(format!("{desktop}/build/electron-builder.creator.cjs")).unwrap();
    assert!(!creator.contains(BUILD_CAPABILITIES_PACKAGE_KEY));
}
