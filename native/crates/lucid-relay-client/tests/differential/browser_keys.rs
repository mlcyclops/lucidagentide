//! Differential check for `browser_keys`: runs the Rust port on every fixture input.
use lucid_relay_client::browser_keys::{parse_key_combo, supported_key_names};
use serde_json::{Value, json};

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("case.fn is a string");
        let got = match f {
            "supportedKeyNames" => json!(supported_key_names()),
            "parseKeyCombo" => match parse_key_combo(
                c["input"]
                    .as_str()
                    .expect("parseKeyCombo input is a string"),
            ) {
                Ok(k) => json!({
                    "keyCode": k.key_code,
                    "modifiers": k.modifiers.iter().map(|m| m.as_str()).collect::<Vec<_>>(),
                }),
                Err(e) => json!({ "error": e }),
            },
            other => panic!("browser_keys case {i}: unknown fn {other}"),
        };
        assert_eq!(
            got, c["output"],
            "browser_keys {f} case {i} input {}",
            c["input"]
        );
    }
}
