// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::collections::HashMap;

use lucid_base::build_capabilities::{
    BUILD_CAPABILITIES_ENV, BUILD_CAPABILITY_NAMES, BuildCapability, BuildCapabilitySource,
    engine_build_capabilities_env, is_build_capability, normalize_build_capabilities,
    package_json_from_asar, packaged_build_capabilities, parse_build_capabilities_list,
    resolve_build_capabilities, resolve_engine_build_capabilities, stamped_package_json,
};
use serde_json::{Value, json};

fn cases(f: &str) -> Vec<Value> {
    let all = super::common::fixture();
    let list = all["build_capabilities"][f].as_array().unwrap().clone();
    assert!(list.len() >= 10, "{f}: {} cases", list.len());
    list
}

fn names(caps: &[BuildCapability]) -> Value {
    json!(caps.iter().map(|c| c.as_str()).collect::<Vec<_>>())
}

fn cap(name: &str) -> BuildCapability {
    *BUILD_CAPABILITY_NAMES
        .iter()
        .find(|c| c.as_str() == name)
        .unwrap()
}

fn env_map(v: &Value) -> Option<HashMap<String, String>> {
    v.as_object().map(|m| {
        m.iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect()
    })
}

fn unhex(h: &str) -> Vec<u8> {
    (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect()
}

/// The in-memory `ReadRange` of the TS cases (offsets past the end read as empty).
fn mem_read(fs: &Value) -> impl Fn(&str, u64, u64) -> Option<Vec<u8>> {
    let fs: HashMap<String, Vec<u8>> = fs
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), unhex(v.as_str().unwrap())))
        .collect();
    move |path, offset, length| {
        let f = fs.get(path)?;
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(f.len());
        let end = usize::try_from(offset.saturating_add(length))
            .unwrap_or(usize::MAX)
            .min(f.len());
        Some(f[start..end.max(start)].to_vec())
    }
}

#[test]
fn diff_build_capabilities() {
    for c in cases("isBuildCapability") {
        let got = is_build_capability(c["input"].as_str().unwrap());
        assert_eq!(json!(got), c["output"], "isBuildCapability {}", c["input"]);
    }
    for c in cases("normalizeBuildCapabilities") {
        let got = names(&normalize_build_capabilities(&c["input"]));
        assert_eq!(got, c["output"], "normalize {}", c["input"]);
    }
    for c in cases("parseBuildCapabilitiesList") {
        let got = names(&parse_build_capabilities_list(c["input"].as_str()));
        assert_eq!(got, c["output"], "parseList {}", c["input"]);
    }
    for c in cases("packagedBuildCapabilities") {
        let got = names(&packaged_build_capabilities(c["input"].as_str()));
        assert_eq!(got, c["output"], "packaged {}", c["input"]);
    }
    for c in cases("resolveBuildCapabilities") {
        let i = &c["input"];
        let env = env_map(&i["env"]);
        let got = resolve_build_capabilities(&BuildCapabilitySource {
            packaged: i["packaged"].as_bool().unwrap(),
            package_json: i["packageJson"].as_str(),
            env: env.as_ref(),
        });
        assert_eq!(names(&got), c["output"], "resolve {i}");
    }
    for c in cases("engineBuildCapabilitiesEnv") {
        let caps: Vec<BuildCapability> = c["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| cap(v.as_str().unwrap()))
            .collect();
        let (k, v) = engine_build_capabilities_env(&caps);
        assert_eq!(k, BUILD_CAPABILITIES_ENV);
        assert_eq!(json!(v), c["output"], "engineEnv {}", c["input"]);
    }
    for c in cases("packageJsonFromAsar") {
        let i = &c["input"];
        let got = package_json_from_asar(i["path"].as_str().unwrap(), &mem_read(&i["fs"]));
        assert_eq!(json!(got), c["output"], "fromAsar {}", i["name"]);
    }
    for c in cases("stampedPackageJson") {
        let i = &c["input"];
        let got = stamped_package_json(i["dir"].as_str().unwrap(), &mem_read(&i["fs"]));
        assert_eq!(json!(got), c["output"], "stamped {}", i["dir"]);
    }
    for c in cases("resolveEngineBuildCapabilities") {
        let i = &c["input"];
        let env = env_map(&i["env"]);
        let got = resolve_engine_build_capabilities(
            env.as_ref(),
            i["packaged"].as_bool().unwrap(),
            i["stamped"].as_str(),
        );
        assert_eq!(names(&got), c["output"], "engine {i}");
    }
}
