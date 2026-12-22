//! Differential check for `signaling`: runs the Rust port on every fixture input.
//! Loopback and relay cases are op scripts; the Rust event log must equal the TS one.
use lucid_relay_client::signaling::{
    IceCandidate, LoopbackSignaling, RelaySignaling, SdpDescription, Side, SignalMessage,
    SignalingChannel, is_ice, is_sdp,
};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::rc::Rc;

fn msg(v: &Value) -> SignalMessage {
    match v["t"].as_str().unwrap() {
        "sdp" => SignalMessage::Sdp(SdpDescription {
            kind: v["sdp"]["type"].as_str().unwrap().into(),
            sdp: v["sdp"]["sdp"].as_str().unwrap().into(),
        }),
        "ice" => {
            let c = &v["candidate"];
            SignalMessage::Ice(IceCandidate {
                candidate: c["candidate"].as_str().unwrap().into(),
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
    }
}

type Log = Rc<RefCell<Vec<Value>>>;

fn recorder(log: &Log, tag: &str) -> Box<dyn FnMut(SignalMessage)> {
    let log = log.clone();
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
        match op[0].as_str().unwrap() {
            "on" => {
                let cb = recorder(&log, op[2].as_str().unwrap());
                if side(&op[1]) {
                    a.on_message(cb)
                } else {
                    b.on_message(cb)
                }
            }
            "send" => {
                if side(&op[1]) {
                    a.send(msg(&op[2]))
                } else {
                    b.send(msg(&op[2]))
                }
            }
            "close" => {
                if side(&op[1]) {
                    a.close()
                } else {
                    b.close()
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
    let sent = log.clone();
    let mut s = RelaySignaling::new(
        Box::new(move |m, t| sent.borrow_mut().push(json!(["sent", to_json(m), t]))),
        target,
    );
    for op in ops {
        match op[0].as_str().unwrap() {
            "on" => s.on_message(recorder(&log, op[1].as_str().unwrap())),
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

pub fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().unwrap();
        let input = &c["input"];
        let ctx = format!("signaling {f} case {i}");
        let got = match f {
            "isSdp" => json!(is_sdp(&msg(input))),
            "isIce" => json!(is_ice(&msg(input))),
            "loopback" => Value::Array(loopback(input.as_array().unwrap())),
            "relay" => Value::Array(relay(
                input["target"].as_u64().unwrap() as u32,
                input["ops"].as_array().unwrap(),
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
