//! Differential check for `signaling`: runs the Rust port on every fixture input.
//! Loopback and relay cases are op scripts; the Rust event log must equal the TS one.
use lucid_relay_client::signaling::{
    IceCandidate, LoopbackSignaling, RelaySignaling, SdpDescription, Side, SignalMessage,
    SignalingChannel, is_ice, is_sdp,
};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::rc::Rc;

fn text(v: &Value) -> &str {
    v.as_str()
        .unwrap_or_else(|| panic!("fixture value {v} is not a string"))
}

fn array(v: &Value) -> &[Value] {
    v.as_array()
        .unwrap_or_else(|| panic!("fixture value {v} is not an array"))
}

fn msg(v: &Value) -> SignalMessage {
    match text(&v["t"]) {
        "sdp" => SignalMessage::Sdp(SdpDescription {
            kind: text(&v["sdp"]["type"]).into(),
            sdp: text(&v["sdp"]["sdp"]).into(),
        }),
        "ice" => {
            let c = &v["candidate"];
            SignalMessage::Ice(IceCandidate {
                candidate: text(&c["candidate"]).into(),
                sdp_mid: c["sdpMid"].as_str().map(Into::into),
                sdp_m_line_index: c["sdpMLineIndex"].as_i64(),
                username_fragment: c["usernameFragment"].as_str().map(Into::into),
            })
        }
        "bye" => SignalMessage::Bye,
        t => panic!("unknown message t={t}"),
    }
}

fn to_json(m: &SignalMessage) -> Value {
    match m {
        SignalMessage::Sdp(d) => json!({"t": "sdp", "sdp": {"type": d.kind, "sdp": d.sdp}}),
        SignalMessage::Ice(c) => {
            let mut o = Map::new();
            o.insert("candidate".into(), json!(c.candidate));
            if let Some(v) = &c.sdp_mid {
                o.insert("sdpMid".into(), json!(v));
            }
            if let Some(v) = c.sdp_m_line_index {
                o.insert("sdpMLineIndex".into(), json!(v));
            }
            if let Some(v) = &c.username_fragment {
                o.insert("usernameFragment".into(), json!(v));
            }
            json!({"t": "ice", "candidate": o})
        }
        SignalMessage::Bye => json!({"t": "bye"}),
        other => panic!("unhandled signal message {other:?}"),
    }
}

type Log = Rc<RefCell<Vec<Value>>>;

fn recorder(log: &Log, tag: &str) -> Box<dyn FnMut(SignalMessage)> {
    let log = Rc::clone(log);
    let tag = tag.to_string();
    Box::new(move |m| log.borrow_mut().push(json!(["recv", tag, to_json(&m)])))
}

fn loopback(ops: &[Value]) -> Vec<Value> {
    let hub = LoopbackSignaling::new();
    let mut a = hub.endpoint(Side::A);
    let mut b = hub.endpoint(Side::B);
    let log: Log = Rc::default();
    for op in ops {
        let side = |v: &Value| v.as_str() == Some("a");
        match text(&op[0]) {
            "on" => {
                let cb = recorder(&log, text(&op[2]));
                if side(&op[1]) {
                    a.on_message(cb);
                } else {
                    b.on_message(cb);
                }
            }
            "send" => {
                if side(&op[1]) {
                    a.send(msg(&op[2]));
                } else {
                    b.send(msg(&op[2]));
                }
            }
            "close" => {
                if side(&op[1]) {
                    a.close();
                } else {
                    b.close();
                }
            }
            "pump" => {
                let n = hub.pump();
                log.borrow_mut().push(json!(["pumped", n]));
            }
            o => panic!("unknown loopback op {o}"),
        }
    }
    log.take()
}

fn relay(target: u32, ops: &[Value]) -> Vec<Value> {
    let log: Log = Rc::default();
    let sent = Rc::clone(&log);
    let mut s = RelaySignaling::new(
        Box::new(move |m, t| sent.borrow_mut().push(json!(["sent", to_json(m), t]))),
        target,
    );
    for op in ops {
        match text(&op[0]) {
            "on" => s.on_message(recorder(&log, text(&op[1]))),
            "send" => s.send(msg(&op[1])),
            "deliver" => s.deliver(msg(&op[1])),
            "close" => s.close(),
            "peer" => {
                let p = s.peer();
                log.borrow_mut().push(json!(["peer", p]));
            }
            o => panic!("unknown relay op {o}"),
        }
    }
    log.take()
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = text(&c["fn"]);
        let input = &c["input"];
        let ctx = format!("signaling {f} case {i}");
        let got = match f {
            "isSdp" => json!(is_sdp(&msg(input))),
            "isIce" => json!(is_ice(&msg(input))),
            "loopback" => Value::Array(loopback(array(input))),
            "relay" => Value::Array(relay(
                input["target"]
                    .as_u64()
                    .and_then(|t| u32::try_from(t).ok())
                    .unwrap_or_else(|| panic!("{ctx}: target is not a u32")),
                array(&input["ops"]),
            )),
            o => panic!("{ctx}: unknown fn {o}"),
        };
        assert_eq!(got, c["output"], "{ctx}");
        if f == "isSdp" || f == "isIce" {
            assert_eq!(
                to_json(&msg(input)),
                *input,
                "{ctx}: message JSON round trip"
            );
        }
    }
}
