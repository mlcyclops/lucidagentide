// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::collections::BTreeMap;

use lucid_features::lanes::channel::{
    CHANNEL_ROUTES, ChannelHeaders, ChannelTarget, LaneChannels, SpeakerIn, SpeakerIs,
    channel_admits, channel_proof, channel_request_mac, is_channel_key, is_channel_nonce,
    is_channel_time, read_engine_port, without_agent_token, write_engine_endpoint,
};
use lucid_features::lanes::holder::{HeldLaneRecord, holder_proof};
use serde_json::{Value, json};

use crate::check;

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn channels(lanes: &Value) -> LaneChannels {
    let channels = LaneChannels::new();
    for lane in lanes.as_array().expect("lanes") {
        channels.register(text(&lane[0]), text(&lane[1]));
    }
    channels
}

/// The request as the lane sent it: the lane it authenticates as, with what its reply is signed by.
fn authenticate(
    channels: &LaneChannels,
    request: &Value,
    mac: Option<&str>,
    now: &Value,
) -> Option<lucid_features::lanes::channel::ChannelRequest> {
    let headers = ChannelHeaders {
        nonce: Some(text(&request["nonce"])),
        time: Some(text(&request["time"])),
        mac,
    };
    let target = ChannelTarget::parse(text(&request["url"]))?;
    let body = text(&request["body"]).as_bytes();
    channels.authenticate(
        headers,
        text(&request["method"]),
        &target,
        body,
        now.as_i64().expect("now"),
    )
}

pub(crate) fn run(m: &Value) {
    check(m, "mac", |i| {
        let s = |n: usize| text(&i[n]);
        json!(channel_request_mac(
            s(0),
            s(1),
            s(2),
            s(3),
            s(4),
            s(5).as_bytes()
        ))
    });
    check(m, "proof", |i| {
        let status = u16::try_from(i[2].as_u64().expect("status")).expect("status");
        json!(channel_proof(
            text(&i[0]),
            text(&i[1]),
            status,
            text(&i[3]).as_bytes()
        ))
    });
    check(m, "holder_proof", |i| {
        json!(holder_proof(text(&i[0]), text(&i[1]), text(&i[2])))
    });
    check(m, "shapes", |i| {
        let s = text(i);
        json!([is_channel_key(s), is_channel_nonce(s), is_channel_time(s)])
    });
    check(m, "round_trip", |i| {
        let channels = channels(&i["lanes"]);
        let request = &i["request"];
        let ch =
            authenticate(&channels, request, request["mac"].as_str(), &i["now"]).expect("the lane");
        let status = u16::try_from(i["status"].as_u64().expect("status")).expect("status");
        let reply = text(&i["reply"]);
        // A reply without a body is signed over no bytes.
        let body = if status == 204 { "" } else { reply };
        json!({ "lane": ch.lane_id(), "proof": ch.proof(status, body.as_bytes()), "body": body })
    });
    check(m, "authenticate", |i| {
        let channels = channels(&i["lanes"]);
        let requests = i["requests"].as_array().expect("requests");
        requests
            .iter()
            .map(|r| {
                let ch = authenticate(&channels, &r["request"], r["mac"].as_str(), &r["now"]);
                ch.map_or(Value::Null, |ch| json!(ch.lane_id()))
            })
            .collect()
    });
    check(m, "admits", |i| {
        let lane = text(&i["lane"]);
        let channels = LaneChannels::new();
        let key = "0f".repeat(32);
        channels.register(lane, &key);
        let target = ChannelTarget::parse(text(&i["url"])).expect("a target");
        let body = text(&i["body"]).as_bytes();
        // Authenticated the real way, so the request in hand is the lane's.
        let (nonce, time) = ("00112233445566778899aabbccddeeff", "1800000000000");
        let mac = channel_request_mac(&key, nonce, "POST", &target.signed(), time, body);
        let headers = ChannelHeaders {
            nonce: Some(nonce),
            time: Some(time),
            mac: Some(&mac),
        };
        let ch = channels
            .authenticate(headers, "POST", &target, body, 1_800_000_000_000)
            .expect("the lane");
        json!(channel_admits(&ch, &target, body, |_| i["session"]
            .as_str()
            .map(str::to_owned)))
    });
    check(m, "without_agent_token", |i| {
        let env: Vec<(String, String)> = i
            .as_object()
            .expect("env")
            .iter()
            .map(|(k, v)| (k.clone(), text(v).to_owned()))
            .collect();
        let out: BTreeMap<String, String> = without_agent_token(&env).into_iter().collect();
        // As a set of variables: the fixture's order is the TS object's.
        let expected: BTreeMap<&String, &Value> = m["without_agent_token"]
            .as_array()
            .expect("cases")
            .iter()
            .find(|c| c["in"] == *i)
            .expect("this case")["out"]
            .as_object()
            .expect("env")
            .iter()
            .collect();
        assert_eq!(json!(out), json!(expected));
        m["without_agent_token"]
            .as_array()
            .expect("cases")
            .iter()
            .find(|c| c["in"] == *i)
            .expect("this case")["out"]
            .clone()
    });
    check(m, "routes", |_| {
        CHANNEL_ROUTES
            .iter()
            .map(|(route, speaker)| {
                let speaker = speaker.map(|s| {
                    let within = if s.within == SpeakerIn::Query {
                        "query"
                    } else {
                        "body"
                    };
                    let is = if s.is == SpeakerIs::Lane {
                        "lane"
                    } else {
                        "session"
                    };
                    json!([within, s.field, is])
                });
                json!([route, speaker])
            })
            .collect()
    });
    check(m, "record", |i| {
        let record: HeldLaneRecord = serde_json::from_str(text(i)).expect("a record");
        json!(serde_json::to_string(&record).expect("text"))
    });
    let dir = std::env::temp_dir().join(format!("lucid-lanes-diff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("folder");
    check(m, "endpoint", |i| {
        let path = dir.join("engine-endpoint.json");
        let port = u16::try_from(i[0].as_u64().expect("port")).expect("port");
        let pid = u32::try_from(i[1].as_u64().expect("pid")).expect("pid");
        write_engine_endpoint(&path, port, pid).expect("written");
        assert_eq!(read_engine_port(&path), Some(port));
        json!(std::fs::read_to_string(&path).expect("text"))
    });
    std::fs::remove_dir_all(&dir).expect("clean up");
}
