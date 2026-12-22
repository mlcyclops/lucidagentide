//! Differential check for `drive_relay_codes`: runs the Rust port on every fixture input.
//! PIN-encrypted bodies in the fixture were made by the TS (seeded salt/iv): Rust must decrypt them. A Rust
//! encryption is random, so `buildFileContent` with a PIN is checked by round trip, not by bytes.
use lucid_relay_client::drive_relay_codes::{
    ReconnectLink, ReconnectOpts, ReconnectResolution, RelayCode, append_code, build_code,
    build_file_content, choose_reconnect_link, file_is_encrypted, latest_valid_code, parse_codes,
    read_file_content, resolve_reconnect,
};
use serde_json::{Value, json};

fn code(v: &Value) -> RelayCode {
    RelayCode {
        ts: v["ts"].as_f64().unwrap(),
        room_id: v["roomId"].as_str().unwrap().to_string(),
        expiry_ms: v["expiryMs"].as_f64().unwrap(),
        link: v["link"].as_str().unwrap().to_string(),
        edit: v["edit"].as_bool().unwrap(),
    }
}

fn codes(v: &Value) -> Vec<RelayCode> {
    v.as_array().unwrap().iter().map(code).collect()
}

fn opt_codes(v: &Value) -> Option<Vec<RelayCode>> {
    if v.is_null() { None } else { Some(codes(v)) }
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

pub fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().unwrap();
        let input = &c["input"];
        let out = &c["output"];
        let ctx = format!("drive_relay_codes {f} case {i}");
        match f {
            "chooseReconnectLink" => {
                let opts = ReconnectOpts {
                    allow_edit: input["allowEdit"].as_bool().unwrap_or(false),
                    full_link: opt_str(&input["fullLink"]),
                    view_link: opt_str(&input["viewLink"]),
                    last_was_edit: input["lastWasEdit"].as_bool().unwrap_or(false),
                };
                let want = if out.is_null() {
                    None
                } else {
                    Some(ReconnectLink {
                        link: out["link"].as_str().unwrap().into(),
                        edit: out["edit"].as_bool().unwrap(),
                    })
                };
                assert_eq!(choose_reconnect_link(&opts), want, "{ctx}");
            }
            "buildCode" => {
                let got = build_code(
                    input["link"].as_str().unwrap(),
                    input["edit"].as_bool().unwrap(),
                    input["roomId"].as_str().unwrap(),
                    input["now"].as_f64().unwrap(),
                    input["ttlMs"].as_f64().unwrap(),
                );
                assert_eq!(got, code(out), "{ctx}");
            }
            "appendCode" => {
                let got = append_code(
                    &codes(&input["codes"]),
                    code(&input["code"]),
                    input["cap"].as_u64().unwrap() as usize,
                );
                assert_eq!(got, codes(out), "{ctx}");
            }
            "latestValidCode" => {
                let got =
                    latest_valid_code(&codes(&input["codes"]), input["now"].as_f64().unwrap());
                let want = if out.is_null() { None } else { Some(code(out)) };
                assert_eq!(got, want, "{ctx}");
            }
            "parseCodes" => assert_eq!(parse_codes(input), codes(out), "{ctx}"),
            "buildFileContent" => {
                let cs = codes(&input["codes"]);
                let pin = input["pin"].as_str();
                let got = build_file_content(&cs, pin);
                if pin.is_some_and(|p| !p.is_empty()) {
                    assert!(file_is_encrypted(&got), "{ctx}: encrypted");
                    let env: Value = serde_json::from_str(&got).unwrap();
                    assert_eq!(env["v"], json!(1), "{ctx}: v");
                    assert_eq!(env["enc"], json!("pin"), "{ctx}: enc");
                    assert_eq!(
                        read_file_content(&got, pin),
                        Some(cs.clone()),
                        "{ctx}: round trip"
                    );
                    assert_eq!(
                        read_file_content(&got, Some("definitely-wrong")),
                        None,
                        "{ctx}: wrong pin"
                    );
                    // the TS blob decrypts in Rust too (interop)
                    assert_eq!(
                        read_file_content(out.as_str().unwrap(), pin),
                        Some(cs),
                        "{ctx}: TS blob"
                    );
                } else {
                    assert_eq!(got, out.as_str().unwrap(), "{ctx}");
                }
            }
            "readFileContent" => {
                let got = read_file_content(input["text"].as_str().unwrap(), input["pin"].as_str());
                assert_eq!(got, opt_codes(out), "{ctx}");
            }
            "fileIsEncrypted" => assert_eq!(
                file_is_encrypted(input.as_str().unwrap()),
                out.as_bool().unwrap(),
                "{ctx}"
            ),
            "resolveReconnect" => {
                let got = resolve_reconnect(
                    input["text"].as_str().unwrap(),
                    input["pin"].as_str(),
                    input["now"].as_f64().unwrap(),
                );
                let want = match out["status"].as_str().unwrap() {
                    "ok" => ReconnectResolution::Ok {
                        link: out["link"].as_str().unwrap().into(),
                        edit: out["edit"].as_bool().unwrap(),
                    },
                    "locked" => ReconnectResolution::Locked,
                    "bad-pin" => ReconnectResolution::BadPin,
                    "expired" => ReconnectResolution::Expired,
                    "empty" => ReconnectResolution::Empty,
                    s => panic!("{ctx}: unknown status {s}"),
                };
                assert_eq!(got, want, "{ctx}");
            }
            other => panic!("{ctx}: unknown fn {other}"),
        }
    }
}
