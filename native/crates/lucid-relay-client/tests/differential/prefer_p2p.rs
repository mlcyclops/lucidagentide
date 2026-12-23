// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::cell::RefCell;
use std::rc::Rc;

use lucid_relay_client::frames::{Frame, HostFrame};
use lucid_relay_client::prefer_p2p::{Mode, P2PInner, PreferP2PTransport};
use lucid_relay_client::support::{CloseHandler, FrameHandler, OpenHandler};
use serde_json::Value;

#[derive(Default)]
struct Wire {
    log: RefCell<Vec<String>>,
    on_open: RefCell<Option<Rc<OpenHandler>>>,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
    on_close: RefCell<Option<Rc<CloseHandler>>>,
}

impl Wire {
    fn push(&self, line: String) {
        self.log.borrow_mut().push(line);
    }
}

struct Inner(Rc<Wire>);

fn message(frame: &Frame) -> &str {
    match frame {
        Frame::Host(HostFrame::Error { message, .. }) => message,
        _ => panic!("an error frame"),
    }
}

fn frame(i: usize) -> Frame {
    Frame::Host(HostFrame::Error {
        message: format!("f{i}"),
        wid: None,
    })
}

fn name(mode: Mode) -> &'static str {
    match mode {
        Mode::Relay => "relay",
        Mode::P2p => "p2p",
    }
}

impl P2PInner for Inner {
    fn set_on_open(&self, sink: OpenHandler) {
        *self.0.on_open.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.0.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_close(&self, sink: CloseHandler) {
        *self.0.on_close.borrow_mut() = Some(Rc::new(sink));
    }
    fn connect(&self) {
        self.0.push("connect".into());
    }
    fn send(&self, f: &Frame, peer: u32) {
        self.0.push(format!("p2p {} {peer}", message(f)));
    }
    fn close(&self) {
        self.0.push("p2p close".into());
    }
}

pub(super) fn run(cases: &[Value]) {
    for (script, case) in cases.iter().enumerate() {
        let wire = Rc::new(Wire::default());
        let w = Rc::clone(&wire);
        let t = PreferP2PTransport::new(Rc::new(Inner(Rc::clone(&wire))), 5, move |f, peer| {
            w.push(format!("relay {} {peer}", message(f)));
        });
        let w = Rc::clone(&wire);
        t.set_on_mode(move |m| w.push(format!("mode {}", name(m))));
        let w = Rc::clone(&wire);
        t.set_on_open(move || w.push("open".into()));
        let w = Rc::clone(&wire);
        t.set_on_frame(move |f, from| w.push(format!("frame {} {from}", message(&f))));
        let w = Rc::clone(&wire);
        t.set_on_close(move |r, again| w.push(format!("closed {r} {again}")));
        for (i, op) in case["ops"].as_array().expect("ops").iter().enumerate() {
            match op.as_str().expect("op") {
                "connect" => t.connect(),
                "up" => {
                    let sink = wire.on_open.borrow().clone();
                    if let Some(sink) = sink {
                        sink();
                    }
                }
                "down" => {
                    let sink = wire.on_close.borrow().clone();
                    if let Some(sink) = sink {
                        sink("gone", false);
                    }
                }
                "inbound" => {
                    let sink = wire.on_frame.borrow().clone();
                    if let Some(sink) = sink {
                        sink(frame(i), 0);
                    }
                }
                "send" => t.send(&frame(i), 9),
                "relay" => t.relay_deliver(frame(i), 5),
                "close" => t.close(),
                other => panic!("unknown op {other}"),
            }
            t.pump();
            wire.push(format!("mode is {}", name(t.mode())));
        }
        let want: Vec<&str> = case["output"]
            .as_array()
            .expect("output")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(*wire.log.borrow(), want, "script {script}");
    }
}
