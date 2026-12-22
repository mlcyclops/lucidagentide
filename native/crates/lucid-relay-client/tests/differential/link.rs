//! Differential check for `link`: runs the Rust port on every fixture input.
use lucid_relay_client::link::{self, LinkError, ParsedShareLink, RelayBases, RoomLinks};
use serde_json::{Value, json};

fn bytes(v: &Value) -> Vec<u8> {
    v.as_array()
        .expect("byte array")
        .iter()
        .map(|b| u8::try_from(b.as_u64().expect("byte")).expect("fixture byte fits u8"))
        .collect()
}

fn opt_bytes(v: &Value) -> Option<Vec<u8>> {
    if v.is_null() { None } else { Some(bytes(v)) }
}

fn s(v: &Value) -> &str {
    v.as_str().expect("string")
}

/// Compares a Rust result with the TS output; a TS `{error:true}` needs an Err, and a recorded message must match.
fn check<T>(
    name: &str,
    i: usize,
    got: Result<T, LinkError>,
    want: &Value,
    to_json: impl Fn(T) -> Value,
) {
    if want.get("error").and_then(Value::as_bool) == Some(true) && want.is_object() {
        match got {
            Ok(v) => panic!("{name} case {i}: expected error, got {}", to_json(v)),
            Err(e) => {
                if let Some(m) = want.get("message") {
                    assert_eq!(e.to_string(), s(m), "{name} case {i}: error message");
                }
            }
        }
    } else {
        match got {
            Ok(v) => assert_eq!(to_json(v), *want, "{name} case {i}"),
            Err(e) => panic!("{name} case {i}: unexpected error {e}, want {want}"),
        }
    }
}

fn parsed_json(p: &ParsedShareLink) -> Value {
    json!({ "roomId": p.room_id, "key": p.key, "writeToken": p.write_token, "relay": p.relay })
}

fn links_json(l: &RoomLinks) -> Value {
    json!({ "fullLink": l.full_link, "viewLink": l.view_link, "browserLink": l.browser_link, "browserViewLink": l.browser_view_link })
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = s(&c["fn"]);
        let inp = &c["input"];
        let want = &c["output"];
        match f {
            "generateRoomId" => {
                let id = link::generate_room_id();
                assert_eq!(
                    u64::try_from(id.len()).expect("length fits u64"),
                    want["length"].as_u64().expect("length"),
                    "{f} case {i}: length"
                );
                assert!(
                    id.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                    "{f} case {i}: {id} is not base64url"
                );
                assert_eq!(want["ok"], json!(true), "{f} case {i}: TS shape");
            }
            "formatShareLink" => {
                let wt = opt_bytes(&inp["writeToken"]);
                let got =
                    link::format_share_link(s(&inp["roomId"]), &bytes(&inp["key"]), wt.as_deref());
                check(f, i, got, want, |v| json!(v));
            }
            "formatBrowserLink" => {
                let got = link::format_browser_link(s(&inp["base"]), s(&inp["bare"]));
                assert_eq!(json!(got), *want, "{f} case {i}");
            }
            "formatRelayLink" | "formatPwaLink" => {
                let wt = opt_bytes(&inp["writeToken"]);
                let key = bytes(&inp["key"]);
                let got = if f == "formatRelayLink" {
                    link::format_relay_link(s(&inp["base"]), s(&inp["roomId"]), &key, wt.as_deref())
                } else {
                    link::format_pwa_link(s(&inp["base"]), s(&inp["roomId"]), &key, wt.as_deref())
                };
                check(f, i, got, want, |v| json!(v));
            }
            "mintRoomLinks" => {
                let r = &inp["relay"];
                let relay = RelayBases {
                    ws_base: s(&r["wsBase"]).to_string(),
                    http_base: s(&r["httpBase"]).to_string(),
                    pwa_base: r["pwaBase"].as_str().map(str::to_string),
                };
                let got = link::mint_room_links(
                    &relay,
                    s(&inp["roomId"]),
                    &bytes(&inp["key"]),
                    &bytes(&inp["writeToken"]),
                    inp["allowEdit"].as_bool().expect("allowEdit"),
                );
                check(f, i, got, want, |l| links_json(&l));
            }
            "parseShareLink" => check(f, i, link::parse_share_link(s(inp)), want, |p| {
                parsed_json(&p)
            }),
            other => panic!("link case {i}: unknown fn {other}"),
        }
    }
}
