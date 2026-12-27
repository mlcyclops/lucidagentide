// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use base64::Engine as _;
use lucid_relay_client::crypto::{RoomKey, open, pack_envelope, unpack_envelope};
use lucid_relay_client::frames::{Frame, PromptAudio, SttSource, read_frame};
use serde_json::Value;

fn bytes(v: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(v.as_str().expect("base64 text"))
        .expect("base64")
}

pub(super) fn run(cases: &[Value]) {
    for case in cases {
        let ok = case["ok"] == true;
        match case["fn"].as_str().expect("fn") {
            "envelope" => {
                let peer = u32::try_from(case["peer"].as_u64().expect("peer")).expect("u32");
                let (sealed, wire) = (bytes(&case["sealed"]), bytes(&case["wire"]));
                assert_eq!(pack_envelope(peer, &sealed), wire, "{case}");
                assert_eq!(unpack_envelope(&wire), Some((peer, &sealed[..])), "{case}");
            }
            "seal" => {
                let key = RoomKey::import(&bytes(&case["key"])).expect("key");
                let plain = open(&key, &bytes(&case["sealed"])).expect("open");
                let frame = read_frame(&plain).expect("json").expect("a frame");
                let side = match &frame {
                    Frame::Host(_) => "host",
                    Frame::Guest(_) | Frame::Write { .. } => "guest",
                    Frame::Signal(_) => "signal",
                };
                assert_eq!(case["side"], side, "{case}");
                let sent = case["json"].as_str().expect("json");
                // Half a surrogate pair cannot live in a Rust string; it reads as U+FFFD.
                let sent: Value =
                    serde_json::from_str(&sent.replace("\\ud800", "\\ufffd")).expect("the TS JSON");
                assert_eq!(frame.to_json(), sent, "{case}");
            }
            "audio" => {
                let field = |k: &str| case["audio"][k].as_str().expect("text").to_owned();
                let audio = PromptAudio {
                    b64: field("b64"),
                    mime: field("mime"),
                };
                assert_eq!(audio.is_valid(), ok, "{case}");
            }
            "stt" => {
                let s = case["s"].as_str().expect("s");
                assert_eq!(SttSource::parse(s).is_some(), ok, "{case}");
            }
            other => panic!("unknown case {other}"),
        }
    }
}
