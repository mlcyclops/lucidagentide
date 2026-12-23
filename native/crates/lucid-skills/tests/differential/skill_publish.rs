// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_skills::skill_publish::{
    LocalRegistryPublisher, RegistryPublisher, SkillResource, SkillSignature, build_skill_artifact,
    load_from_local_registry,
};
use serde_json::{Value, json};

fn s(v: &Value) -> &str {
    v.as_str().expect("text")
}

/// The manifest with its time replaced, as the generator records it.
fn timeless(text: &str) -> String {
    let (head, rest) = text.split_once("\"publishedAt\": \"").expect("publishedAt");
    let (_, tail) = rest.split_once('"').expect("end of the time");
    format!("{head}\"publishedAt\": \"T\"{tail}")
}

pub(crate) fn run(m: &Value) {
    let cases = m.as_array().expect("cases");
    assert_ne!(cases.len(), 0, "no cases");
    for (i, c) in cases.iter().enumerate() {
        let root = std::env::temp_dir().join(format!("lucid-pub-diff-{}-{i}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a temp dir");
        let input = &c["in"];
        let resources = input["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .map(|r| SkillResource {
                path: s(&r["path"]).into(),
                content: s(&r["content"]).into(),
            })
            .collect();
        let sign = |content: &str| SkillSignature {
            // JS `length`
            signature: format!("sig-{}", content.encode_utf16().count()),
            key_id: "k1".into(),
        };
        let artifact = build_skill_artifact(
            s(&input["name"]),
            s(&input["version"]),
            s(&input["content"]),
            resources,
            (input["signed"] == true).then_some(&sign),
        );
        let mut receipt = LocalRegistryPublisher::new(root.clone()).publish(&artifact);
        let location = receipt.location.take();
        let manifest = location.map(|dir| {
            let path = std::path::Path::new(&dir).join("artifact.json");
            timeless(&std::fs::read_to_string(path).expect("manifest"))
        });
        let loaded = receipt
            .ok
            .then(|| load_from_local_registry(&artifact.name, None, &root))
            .flatten()
            .map(|a| {
                let resources: Vec<Value> = a
                    .resources
                    .iter()
                    .map(|r| json!({ "path": r.path, "content": r.content }))
                    .collect();
                json!({ "name": a.name, "version": a.version, "content": a.content, "signature": a.signature,
                    "keyId": a.key_id, "registryRef": a.registry_ref, "resources": resources })
            });
        let got = json!({ "digest": artifact.digest, "receipt": receipt, "manifest": manifest, "loaded": loaded });
        let mut want = c["out"].clone();
        // Stricter than the original on Windows, which has no `"` in a name: nothing is written for
        // such a skill, where the original stops at that file.
        if cfg!(windows) && artifact.resources.iter().any(|r| r.path.contains('"')) {
            want["receipt"]["ok"] = json!(false);
            want["receipt"]["reason"] = json!("a name or resource path that Windows cannot keep");
            want["manifest"] = Value::Null;
            want["loaded"] = Value::Null;
            assert!(!root.join(&artifact.name).exists(), "publish[{i}] wrote");
        }
        assert_eq!(got, want, "publish[{i}] {input}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
