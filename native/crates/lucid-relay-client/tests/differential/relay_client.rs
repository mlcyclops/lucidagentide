// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use lucid_relay_client::crypto::RoomKey;
use lucid_relay_client::relay_client::{
    CollabSocket, CollabSocketOptions, Role, SendError, SocketEvent, WebSocket,
};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use serde_json::{Value, json};

struct Scripted(RefCell<VecDeque<SocketEvent>>);

impl WebSocket for Scripted {
    fn is_open(&self) -> bool {
        true
    }
    fn send_text(&self, _: &str) -> Result<(), SendError> {
        Ok(())
    }
    fn send_binary(&self, _: &[u8]) -> Result<(), SendError> {
        Ok(())
    }
    fn close(&self, _: u16) {}
    fn poll(&self) -> Option<SocketEvent> {
        self.0.borrow_mut().pop_front()
    }
}

pub(super) fn run(cases: &[Value]) {
    for case in cases {
        let code = u16::try_from(case["code"].as_u64().expect("code")).expect("u16");
        let reason = case["reason"].as_str().expect("reason").to_owned();
        let url = RelayUrl::authorize("ws://d/r/x", &RelayPolicy::Open).expect("open");
        let dialed: Rc<RefCell<String>> = Rc::default();
        let seen = Rc::clone(&dialed);
        let mut opts = CollabSocketOptions::new(
            url,
            Role::Guest,
            RoomKey::import(&[3; 32]).expect("key"),
            Rc::new(move |url| {
                url.clone_into(&mut seen.borrow_mut());
                let events = [
                    SocketEvent::Open,
                    SocketEvent::Close {
                        code,
                        reason: reason.clone(),
                    },
                ];
                let ws: Rc<dyn WebSocket> = Rc::new(Scripted(RefCell::new(events.into())));
                ws
            }),
        );
        opts.keepalive_ms = Some(0);
        opts.max_connection_ms = Some(0);
        opts.clock = Some(std::sync::Arc::new(|| 0));
        let sock = CollabSocket::new(opts);
        let closes: Rc<RefCell<Vec<Value>>> = Rc::default();
        let log = Rc::clone(&closes);
        sock.set_on_close(move |why, again| log.borrow_mut().push(json!([why, again])));
        sock.connect();
        sock.pump();
        assert_eq!(case["url"], dialed.borrow().as_str(), "{case}");
        assert_eq!(
            case["closes"],
            Value::Array(closes.borrow().clone()),
            "{case}"
        );
        assert_eq!(case["closed"], sock.is_closed(), "{case}");
    }
}
