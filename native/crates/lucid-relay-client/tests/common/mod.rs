// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A hand-driven socket double and a manual clock for the `relay_client` tests.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use lucid_relay_client::crypto::{
    RoomKey, ShareKey, generate_room_key, open, pack_envelope, seal, unpack_envelope,
};
use lucid_relay_client::frames::{Frame, HostFrame};
use lucid_relay_client::relay_client::{SendError, SocketEvent, WebSocket};

/// Mirrors the TS `MockWS`: `close` records the code and emits nothing (a dead socket never does).
#[derive(Default)]
pub(crate) struct MockWs {
    pub(crate) url: String,
    open: Cell<bool>,
    events: RefCell<VecDeque<SocketEvent>>,
    pub(crate) texts: RefCell<Vec<String>>,
    pub(crate) binaries: RefCell<Vec<Vec<u8>>>,
    /// Wire order of sends: `true` for a text frame.
    pub(crate) order: RefCell<Vec<bool>>,
    pub(crate) closed_with: Cell<Option<u16>>,
}

impl MockWs {
    pub(crate) fn open(&self) {
        self.open.set(true);
        self.events.borrow_mut().push_back(SocketEvent::Open);
    }
    pub(crate) fn emit_binary(&self, bytes: Vec<u8>) {
        self.events
            .borrow_mut()
            .push_back(SocketEvent::Binary(bytes));
    }
    pub(crate) fn emit_text(&self, text: &str) {
        self.events
            .borrow_mut()
            .push_back(SocketEvent::Text(text.to_owned()));
    }
    pub(crate) fn emit_close(&self, code: u16, reason: &str) {
        self.open.set(false);
        self.events.borrow_mut().push_back(SocketEvent::Close {
            code,
            reason: reason.to_owned(),
        });
    }
    pub(crate) fn text(&self, i: usize) -> serde_json::Value {
        serde_json::from_str(&self.texts.borrow()[i]).expect("json text frame")
    }
}

impl WebSocket for MockWs {
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn send_text(&self, data: &str) -> Result<(), SendError> {
        self.texts.borrow_mut().push(data.to_owned());
        self.order.borrow_mut().push(true);
        Ok(())
    }
    fn send_binary(&self, data: &[u8]) -> Result<(), SendError> {
        self.binaries.borrow_mut().push(data.to_vec());
        self.order.borrow_mut().push(false);
        Ok(())
    }
    fn close(&self, code: u16) {
        self.closed_with.set(Some(code));
        self.open.set(false);
    }
    fn poll(&self) -> Option<SocketEvent> {
        self.events.borrow_mut().pop_front()
    }
}

pub(crate) type Sockets = Rc<RefCell<Vec<Rc<MockWs>>>>;

pub(crate) fn factory(sockets: &Sockets) -> lucid_relay_client::relay_client::WebSocketFactory {
    let sockets = Rc::clone(sockets);
    Rc::new(move |url| {
        let ws = Rc::new(MockWs {
            url: url.to_owned(),
            ..MockWs::default()
        });
        sockets.borrow_mut().push(Rc::clone(&ws));
        let ws: Rc<dyn WebSocket> = ws;
        ws
    })
}

#[derive(Clone)]
pub(crate) struct ManualClock(pub Arc<AtomicI64>);

impl ManualClock {
    pub(crate) fn new() -> Self {
        Self(Arc::new(AtomicI64::new(1_000_000)))
    }
    pub(crate) fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
    pub(crate) fn clock(&self) -> lucid_relay_client::support::Clock {
        let t = Arc::clone(&self.0);
        Arc::new(move || t.load(Ordering::SeqCst))
    }
}

pub(crate) fn new_key() -> RoomKey {
    RoomKey::import(&generate_room_key().expect("rng")).expect("32 bytes")
}

/// A host's key, and what a guest makes of the link.
pub(crate) fn share_key() -> (ShareKey, RoomKey) {
    let share = ShareKey::generate().expect("rng");
    let room = RoomKey::import(share.link_bytes()).expect("32 bytes");
    (share, room)
}

pub(crate) fn error_frame(message: &str) -> Frame {
    Frame::Host(HostFrame::Error {
        message: message.to_owned(),
        wid: None,
    })
}

pub(crate) fn envelope(key: &RoomKey, peer: u32, frame: &Frame) -> Vec<u8> {
    pack_envelope(peer, &seal(key, frame).expect("seal"))
}

pub(crate) fn unseal(key: &RoomKey, wire: &[u8]) -> Frame {
    let (_, sealed) = unpack_envelope(wire).expect("envelope");
    let bytes = open(key, sealed).expect("open");
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    Frame::from_json(&json).expect("a frame")
}

/// Any text, sealed as a frame is: `seal` itself writes frames only.
pub(crate) fn seal_text(raw_key: &[u8; 32], text: &str) -> Vec<u8> {
    use aes_gcm::aead::{Aead, KeyInit};
    let mut out = vec![0; 12];
    getrandom::getrandom(&mut out).expect("rng");
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(raw_key).expect("key");
    let sealed = cipher.encrypt(aes_gcm::Nonce::from_slice(&out), text.as_bytes());
    out.extend(sealed.expect("seal"));
    out
}
