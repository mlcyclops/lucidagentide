// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A room to host for the tests, under a policy a test can change.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use lucid_relay_client::relay_policy::{HostUrl, HostingFacts, HostingPolicy, RelayTarget};

pub(crate) struct Facts {
    pub(crate) policy: RefCell<HostingPolicy>,
    /// How often the policy was read.
    pub(crate) asked: Cell<usize>,
}

impl HostingFacts for Facts {
    fn policy(&self) -> HostingPolicy {
        self.asked.set(self.asked.get() + 1);
        self.policy.borrow().clone()
    }
    fn serving(&self) -> Option<String> {
        None
    }
}

/// `<ws_base>/r/<room>` on an unmanaged device, until the test changes the policy.
pub(crate) fn host_url(ws_base: &str, room: &str) -> (HostUrl, Rc<Facts>) {
    let facts = Rc::new(Facts {
        policy: RefCell::new(HostingPolicy::unmanaged()),
        asked: Cell::new(0),
    });
    let relay = RelayTarget {
        ws_base: ws_base.to_owned(),
        http_base: String::new(),
        label: String::new(),
        source: String::new(),
        pwa_base: None,
        gated: false,
    };
    let source: Rc<dyn HostingFacts> = Rc::<Facts>::clone(&facts);
    let url = HostUrl::approve(relay, room, source).expect("unmanaged");
    (url, facts)
}
