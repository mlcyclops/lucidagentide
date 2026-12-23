// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::path::PathBuf;

use lucid_skills::kgw_assets::{
    AssetKind, AssetOrigin, NewAsset, list_assets, remove_asset, sniff_asset, store_asset,
};
use serde_json::{Value, json};

fn png() -> Vec<u8> {
    let mut b = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    b.resize(32, 0);
    b
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
        .collect()
}

fn root(label: &str, i: usize) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("lucid-kgw-diff-{}-{label}-{i}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp dir");
    dir
}

fn cases(v: &Value) -> &[Value] {
    let cases = v.as_array().expect("cases");
    assert_ne!(cases.len(), 0, "no cases");
    cases
}

/// An index that does not parse is left as it is by a list and set aside by a store.
fn refused(dir: &std::path::Path, text: &str) {
    let data = png();
    let new = NewAsset {
        kind: AssetKind::Image,
        name: "new.png",
        data: &data,
        origin: None,
    };
    assert_eq!(list_assets(None, dir).len(), 0, "{text:?}");
    let kept = std::fs::read_to_string(dir.join("assets.json")).expect("index");
    assert_eq!(kept, text, "a list changed the index");
    store_asset(&new, dir, 7).expect("stored");
    let aside = std::fs::read_dir(dir)
        .expect("dir")
        .map(|e| e.expect("entry").path())
        .find(|p| p.to_string_lossy().contains("assets.json.unreadable-7-"))
        .expect("set aside");
    assert_eq!(
        std::fs::read_to_string(aside).expect("kept"),
        text,
        "set aside whole"
    );
}

pub(crate) fn run(m: &Value) {
    for c in cases(&m["sniff"]) {
        let got = sniff_asset(&bytes(c["in"].as_str().expect("hex"))).map(|s| {
            let kind = serde_json::to_value(s.kind).expect("kind");
            json!({ "kind": kind, "mime": s.mime, "ext": s.ext })
        });
        assert_eq!(got.unwrap_or(Value::Null), c["out"], "{}", c["in"]);
    }
    for (i, c) in cases(&m["names"]).iter().enumerate() {
        let dir = root("name", i);
        let data = png();
        let new = NewAsset {
            kind: AssetKind::Image,
            name: c["in"].as_str().expect("name"),
            data: &data,
            origin: None,
        };
        let got = store_asset(&new, &dir, 0).map_or_else(|e| e, |a| a.name);
        assert_eq!(json!(got), c["out"], "{}", c["in"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    for (i, c) in cases(&m["index"]).iter().enumerate() {
        let dir = root("index", i);
        let input = &c["in"];
        for id in input["ids"].as_array().expect("ids") {
            std::fs::write(dir.join(id.as_str().expect("id")), "").expect("asset");
        }
        let index = dir.join("assets.json");
        std::fs::write(&index, input["index"].as_str().expect("index")).expect("index");
        let text = input["index"].as_str().expect("index");
        // Stricter than the original: an index that does not parse is set aside, never overwritten.
        if serde_json::from_str::<Value>(text).map_or(true, |v| !v["assets"].is_array()) {
            refused(&dir, text);
            let _ = std::fs::remove_dir_all(&dir);
            continue;
        }
        let listed = list_assets(None, &dir);
        let audio = list_assets(Some(AssetKind::Audio), &dir);
        let data = png();
        let new = NewAsset {
            kind: AssetKind::Image,
            name: "new.png",
            data: &data,
            origin: Some(AssetOrigin::Painted),
        };
        let ok = store_asset(&new, &dir, 1_790_000_000_000).is_ok();
        let after_store = std::fs::read_to_string(&index).expect("index");
        let removed =
            remove_asset(input["remove"].as_str().expect("remove"), &dir).expect("the lock");
        let after_remove = std::fs::read_to_string(&index).expect("index");
        let got = json!({ "listed": listed, "audio": audio, "ok": ok, "afterStore": after_store,
            "removed": removed, "afterRemove": after_remove });
        assert_eq!(got, c["out"], "index[{i}] {input}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
