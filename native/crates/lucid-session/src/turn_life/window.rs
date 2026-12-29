// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A window that watches a turn. It reads at its own pace: the turn never waits for it.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use super::{ChatEvent, locked};
use crate::agent_turn::TurnEvent;
use crate::turn_recovery::{Observer, TurnEvent as Seen};

/// From this many waiting events on, a text joins the one before it.
const BACKLOG: usize = 64;
/// A window this far behind is let go. It attaches again and gets the whole text at once.
const MOST: usize = 4096;

#[derive(Debug, Default)]
struct Mail {
    events: VecDeque<Seen<ChatEvent>>,
    /// Nothing more comes.
    closed: bool,
    lost: bool,
}

#[derive(Debug, Default)]
pub(super) struct Mailbox {
    mail: Mutex<Mail>,
    came: Condvar,
}

impl Mailbox {
    /// Err: the window is gone.
    fn push(&self, event: &Seen<ChatEvent>) -> Result<(), ()> {
        let mut mail = locked(&self.mail);
        if mail.closed {
            return Err(());
        }
        if mail.events.len() >= MOST {
            *mail = Mail {
                closed: true,
                lost: true,
                ..Mail::default()
            };
        } else {
            let crowded = mail.events.len() >= BACKLOG;
            match (mail.events.back_mut().filter(|_| crowded), event) {
                (
                    Some(Seen::Live(ChatEvent::Turn(TurnEvent::Token(all)))),
                    Seen::Live(ChatEvent::Turn(TurnEvent::Token(more))),
                )
                | (
                    Some(Seen::Live(ChatEvent::Turn(TurnEvent::Thinking(all)))),
                    Seen::Live(ChatEvent::Turn(TurnEvent::Thinking(more))),
                ) => all.push_str(more),
                _ => mail.events.push_back(event.clone()),
            }
            mail.closed = matches!(event, Seen::Done { .. });
        }
        drop(mail);
        self.came.notify_all();
        Ok(())
    }
}

/// What a window reads next.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "a reader must handle each")]
#[expect(
    clippy::large_enum_variant,
    reason = "read one at a time, never kept in numbers"
)]
pub enum Next {
    /// An event. The first is the whole state of the turn, the last [`Seen::Done`].
    Event(Seen<ChatEvent>),
    /// None came in time. The turn goes on.
    Quiet,
    /// The turn is over and everything was read.
    Over,
    /// This window fell too far behind and gets nothing more. The turn goes on: attach again.
    Behind,
}

/// One window on a turn. Dropping it leaves the turn alone.
#[derive(Debug)]
pub struct Window {
    mailbox: Arc<Mailbox>,
    pub(super) running: bool,
}

impl Window {
    pub(super) fn new() -> Self {
        Self {
            mailbox: Arc::default(),
            running: false,
        }
    }

    pub(super) fn observer(&self) -> Observer<ChatEvent> {
        let mailbox = Arc::clone(&self.mailbox);
        Box::new(move |event| mailbox.push(event))
    }

    /// Whether the turn ran when this window came.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Wait for the next event, at most `wait`.
    pub fn next(&self, wait: Duration) -> Next {
        let (mut mail, _) = self
            .mailbox
            .came
            .wait_timeout_while(locked(&self.mailbox.mail), wait, |mail| {
                mail.events.is_empty() && !mail.closed
            })
            .unwrap_or_else(PoisonError::into_inner);
        match mail.events.pop_front() {
            Some(event) => Next::Event(event),
            None if mail.lost => Next::Behind,
            None if mail.closed => Next::Over,
            None => Next::Quiet,
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        *locked(&self.mailbox.mail) = Mail {
            closed: true,
            ..Mail::default()
        };
    }
}
