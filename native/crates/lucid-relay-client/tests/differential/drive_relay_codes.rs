//! Differential check for `drive_relay_codes`: runs the Rust port on every fixture input.
//! PIN-encrypted bodies in the fixture were made by the TS (seeded salt/iv): Rust must decrypt them. A Rust
//! encryption is random, so `buildFileContent` with a PIN is checked by round trip, not by bytes.
use lucid_relay_client::drive_relay_codes::{
    ReconnectLink, ReconnectOpts, ReconnectResolution, RelayCode, append_code, build_code,
    build_file_content, choose_reconnect_link, file_is_encrypted, latest_valid_code, parse_codes,
    read_file_content, resolve_reconnect,
};
use serde_json::{Value, json};

fn text(v: &Value) -> &str {
    v.as_str()
        .unwrap_or_else(|| panic!("fixture value {v} is not a string"))
}

fn num(v: &Value) -> f64 {
    v.as_f64()
        .unwrap_or_else(|| panic!("fixture value {v} is not a number"))
}

fn flag(v: &Value) -> bool {
    v.as_bool()
        .unwrap_or_else(|| panic!("fixture value {v} is not a boolean"))
}

fn code(v: &Value) -> RelayCode {
    RelayCode {
        ts: num(&v["ts"]),
        room_id: text(&v["roomId"]).to_string(),
        expiry_ms: num(&v["expiryMs"]),
        link: text(&v["link"]).to_string(),
        edit: flag(&v["edit"]),
    }
}

fn codes(v: &Value) -> Vec<RelayCode> {
    v.as_array()
        .unwrap_or_else(|| panic!("fixture codes {v} is not an array"))
        .iter()
        .map(code)
        .collect()
}

fn opt_codes(v: &Value) -> Option<Vec<RelayCode>> {
    if v.is_null() { None } else { Some(codes(v)) }
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn check_build_file_content(ctx: &str, input: &Value, out: &Value) {
    let cs = codes(&input["codes"]);
    let pin = input["pin"].as_str();
    let got = build_file_content(&cs, pin);
    if pin.is_some_and(|p| !p.is_empty()) {
        assert!(file_is_encrypted(&got), "{ctx}: encrypted");
        let env: Value = serde_json::from_str(&got)
            .unwrap_or_else(|e| panic!("{ctx}: file body {got} is not JSON: {e}"));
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
            read_file_content(text(out), pin),
            Some(cs),
            "{ctx}: TS blob"
        );
    } else {
        assert_eq!(got, text(out), "{ctx}");
    }
}

fn check_resolve_reconnect(ctx: &str, input: &Value, out: &Value) {
    let got = resolve_reconnect(
        text(&input["text"]),
        input["pin"].as_str(),
        num(&input["now"]),
    );
    let want = match text(&out["status"]) {
        "ok" => ReconnectResolution::Ok {
            link: text(&out["link"]).into(),
            edit: flag(&out["edit"]),
        },
        "locked" => ReconnectResolution::Locked,
        "bad-pin" => ReconnectResolution::BadPin,
        "expired" => ReconnectResolution::Expired,
        "empty" => ReconnectResolution::Empty,
        s => panic!("{ctx}: unknown status {s}"),
    };
    assert_eq!(got, want, "{ctx}");
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = text(&c["fn"]);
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
                        link: text(&out["link"]).into(),
                        edit: flag(&out["edit"]),
                    })
                };
                assert_eq!(choose_reconnect_link(&opts), want, "{ctx}");
            }
            "buildCode" => {
                let got = build_code(
                    text(&input["link"]),
                    flag(&input["edit"]),
                    text(&input["roomId"]),
                    num(&input["now"]),
                    num(&input["ttlMs"]),
                );
                assert_eq!(got, code(out), "{ctx}");
            }
            "appendCode" => {
                let cap = input["cap"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or_else(|| panic!("{ctx}: cap is not a usize"));
                let got = append_code(&codes(&input["codes"]), code(&input["code"]), cap);
                assert_eq!(got, codes(out), "{ctx}");
            }
            "latestValidCode" => {
                let got = latest_valid_code(&codes(&input["codes"]), num(&input["now"]));
                let want = if out.is_null() { None } else { Some(code(out)) };
                assert_eq!(got, want, "{ctx}");
            }
            "parseCodes" => assert_eq!(parse_codes(input), codes(out), "{ctx}"),
            "buildFileContent" => check_build_file_content(&ctx, input, out),
            "readFileContent" => {
                let got = read_file_content(text(&input["text"]), input["pin"].as_str());
                assert_eq!(got, opt_codes(out), "{ctx}");
            }
            "fileIsEncrypted" => {
                assert_eq!(file_is_encrypted(text(input)), flag(out), "{ctx}");
            }
            "resolveReconnect" => check_resolve_reconnect(&ctx, input, out),
            other => panic!("{ctx}: unknown fn {other}"),
        }
    }
}
