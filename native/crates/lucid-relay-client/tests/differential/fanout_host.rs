// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::cell::RefCell;
use std::rc::Rc;

use lucid_relay_client::fanout_host::{FanoutHostTransport, GuestLink, RelayControlMessage};
use lucid_relay_client::signaling::SignalMessage;
use serde_json::{Value, json};

type Log = Rc<RefCell<Vec<String>>>;
type Sinks = Rc<RefCell<Vec<Rc<dyn Fn(String, u32)>>>>;

struct Link {
    peer: u32,
    log: Log,
    sinks: Sinks,
}

impl Link {
    fn note(&self, line: String) {
        self.log.borrow_mut().push(line);
    }
}

impl GuestLink<String> for Link {
    fn set_on_frame(&self, sink: Box<dyn Fn(String, u32)>) {
        self.sinks.borrow_mut().push(Rc::from(sink));
    }
    fn connect(&self) {
        self.note(format!("connect {}", self.peer));
    }
    fn send(&self, frame: &String) {
        self.note(format!("send {} {frame}", self.peer));
    }
    fn close(&self) {
        self.note(format!("close {}", self.peer));
    }
    fn deliver_relay(&self, frame: String, from_peer: u32) {
        self.note(format!("relay {} {frame} {from_peer}", self.peer));
    }
    fn deliver_signal(&self, _: SignalMessage) {
        self.note(format!("signal {}", self.peer));
    }
}

#[test]
fn fanout_host_matches_ts() {
    let cases = super::cases("fanout_host");
    assert_eq!(cases.len(), 30);
    for (n, case) in cases.iter().enumerate() {
        let (log, sinks) = (Log::default(), Sinks::default());
        let (made_log, made_sinks) = (Rc::clone(&log), Rc::clone(&sinks));
        let fan = FanoutHostTransport::new(move |peer| Link {
            peer,
            log: Rc::clone(&made_log),
            sinks: Rc::clone(&made_sinks),
        });
        let into = Rc::clone(&log);
        fan.set_on_frame(move |f: String, from| {
            into.borrow_mut().push(format!("frame {f} {from}"));
        });
        let into = Rc::clone(&log);
        fan.set_on_control(move |m| {
            if let RelayControlMessage::PeerLeft { peer } = m {
                into.borrow_mut().push(format!("control peer-left {peer}"));
            }
        });
        let into = Rc::clone(&log);
        fan.set_on_close(move |reason, again| {
            into.borrow_mut().push(format!("closed {reason} {again}"));
        });
        for op in case["ops"].as_array().expect("ops") {
            let peer = op["peer"]
                .as_u64()
                .map_or(0, |p| u32::try_from(p).expect("small"));
            let frame = || op["frame"].as_str().expect("frame").to_owned();
            match op["op"].as_str().expect("op") {
                "join" => fan.on_relay_control(RelayControlMessage::PeerJoined { peer }),
                "leave" => fan.on_relay_control(RelayControlMessage::PeerLeft { peer }),
                "roomClosed" => fan.on_relay_control(RelayControlMessage::RoomClosed),
                "send" => fan.send(&frame(), peer),
                "session" => fan.on_relay_session(frame(), peer),
                "signal" => fan.on_relay_signal(SignalMessage::Bye, peer),
                "emit" => {
                    let index =
                        usize::try_from(op["index"].as_u64().expect("index")).expect("small");
                    let sink = Rc::clone(&sinks.borrow()[index]);
                    sink(frame(), peer);
                }
                "close" => fan.close(),
                other => panic!("unknown op {other}"),
            }
            log.borrow_mut()
                .push(format!("count {}", fan.guest_count()));
        }
        let got: Value = json!(*log.borrow());
        assert_eq!(got, case["output"], "case {n}");
    }
}
