// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a turn has to tell its window. A window that does not keep up gets fewer, longer pieces.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use lucid_models::acp::AcpError;
use serde_json::Value;

use super::TurnEvent;
use super::locked;

/// From this many waiting items on, a text joins the one before it.
const BACKLOG: usize = 64;

pub(super) enum Item {
    Event(TurnEvent),
    Reply(Result<Value, AcpError>),
}

#[derive(Default)]
pub(super) struct Inbox {
    items: Mutex<VecDeque<Item>>,
    came: Condvar,
}

impl Inbox {
    pub(super) fn push(&self, item: Item) {
        let mut items = locked(&self.items);
        let last = if items.len() < BACKLOG {
            None
        } else {
            items.back_mut()
        };
        match (last, item) {
            (Some(Item::Event(TurnEvent::Token(all))), Item::Event(TurnEvent::Token(more)))
            | (
                Some(Item::Event(TurnEvent::Thinking(all))),
                Item::Event(TurnEvent::Thinking(more)),
            ) => all.push_str(&more),
            (Some(Item::Event(TurnEvent::Usage(old))), Item::Event(TurnEvent::Usage(new))) => {
                *old = new;
            }
            (_, item) => items.push_back(item),
        }
        drop(items);
        self.came.notify_one();
    }

    /// The next item; None when none comes within `wait`.
    pub(super) fn next(&self, wait: Duration) -> Option<Item> {
        let (mut items, _) = self
            .came
            .wait_timeout_while(locked(&self.items), wait, |items| items.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        items.pop_front()
    }
}
