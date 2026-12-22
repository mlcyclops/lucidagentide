#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

pub(crate) fn fixture() -> serde_json::Value {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential.json"
    );
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}
