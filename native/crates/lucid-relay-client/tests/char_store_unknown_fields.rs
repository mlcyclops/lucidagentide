//! TS `PairingStore` keeps the parsed pairing objects, so unknown per-pairing fields survive every save.
use lucid_relay_client::store::{PairOptions, PairingStore};
use serde_json::{Value, json};

const HASH: &str = "$argon2id$v=19$m=65536,t=2,p=1$x$y";

#[test]
fn unknown_pairing_fields_survive_mutations() {
    let dir = std::env::temp_dir().join(format!("lrc-unknown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("pairings.json");
    let extra = json!({ "a": [1, { "b": null }], "c": "d" });
    let body = json!({ "pairings": [
        { "id": "0011223344556677", "name": "keep", "workspace": "/w", "hash": HASH,
          "createdAt": "2026-01-01T00:00:00.000Z", "lanes": ["l1"], "future": extra },
        { "id": "8899aabbccddeeff", "name": "gone", "workspace": "/w", "hash": HASH,
          "createdAt": "2026-01-01T00:00:00.000Z", "lanes": [], "x": 1 },
    ]});
    std::fs::write(&file, body.to_string()).unwrap();

    let mut s = PairingStore::open(&file);
    assert!(s.broken().is_none());
    s.pair("other", "/w", PairOptions::default()).unwrap();
    s.unpair("gone").unwrap();
    s.add_lane("0011223344556677", "l2").unwrap();

    let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let p = &v["pairings"][0];
    assert_eq!(p["future"], extra);
    assert_eq!(p["lanes"], json!(["l1", "l2"]));
    assert_eq!(v["pairings"].as_array().unwrap().len(), 2);
    assert!(v["pairings"][1].get("future").is_none());
    assert_eq!(
        PairingStore::open(&file)
            .by_id("0011223344556677")
            .unwrap()
            .extra["future"],
        extra
    );
    let _ = std::fs::remove_dir_all(&dir);
}
