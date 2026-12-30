// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_skills::lock::Locks;
use lucid_skills::skill_publish::{
    LocalRegistryPublisher, RegistryPublisher, SkillResource, SkillSignature, build_skill_artifact,
    load_from_local_registry, safe_resource_path,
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

/// Whether the original published this case.
fn valid(want: &Value) -> bool {
    want["receipt"]["ok"] == true
}

/// The manifest without the two fields only this port writes: the second signature and the list of files.
fn as_the_original(manifest: &str) -> String {
    let (head, rest) = manifest
        .split_once("  \"manifestSignature\": ")
        .expect("manifestSignature");
    let (_, rest) = rest.split_once('\n').expect("its line");
    let (middle, rest) = rest.split_once("  \"files\": ").expect("files");
    let (_, tail) = rest.split_once("  \"publishedAt\": ").expect("publishedAt");
    format!("{head}{middle}  \"publishedAt\": {tail}")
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
        let locks = Locks::of_home(&root);
        let mut receipt =
            LocalRegistryPublisher::new(root.clone(), locks.clone()).publish(&artifact);
        let location = receipt.location.take();
        let manifest = location.map(|dir| {
            let path = std::path::Path::new(&dir).join("artifact.json");
            as_the_original(&timeless(&std::fs::read_to_string(path).expect("manifest")))
        });
        let loaded = receipt
            .ok
            .then(|| load_from_local_registry(&artifact.name, None, &root, &locks))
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
        // A resource path that is not a plain path under `res` refuses the
        // whole publish, and on Windows so does a name it cannot keep. Nothing is written.
        let plain = artifact
            .resources
            .iter()
            .all(|r| safe_resource_path(&r.path));
        let kept = !cfg!(windows) || !artifact.resources.iter().any(|r| r.path.contains('"'));
        if valid(&want) && !(plain && kept) {
            assert_eq!(got["receipt"]["ok"], false, "publish[{i}] {input}");
            assert_eq!(got["manifest"], Value::Null, "publish[{i}]");
            assert!(!root.join(&artifact.name).exists(), "publish[{i}] wrote");
            want = got.clone();
        }
        assert_eq!(got, want, "publish[{i}] {input}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
