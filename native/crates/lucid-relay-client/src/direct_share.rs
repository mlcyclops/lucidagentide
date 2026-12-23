// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the host half of `desktop/renderer/collab_p2p.ts`: a direct peer-to-peer share. The relay carries its
//! signaling and the fallback, so the engine's hosting check is asked again whenever the relay socket reconnects
//! (ADR-0847).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;

use crate::frames::{Access, CollabOptions, SessionHeader};
use crate::host::{HostHooks, HostStartOpts};
use crate::manager::{Room, ShareStatus, StartError};
use crate::relay_client::{CollabSocketOptions, Role, WebSocketFactory};
use crate::relay_policy::ApprovedRelay;
use crate::support::Clock;
use crate::webrtc_coordinator::{PeerFactory, WebRtcHostCoordinator, webrtc_host_coordinator};

/// How often a reconnect check asks before it goes without an answer.
const RECHECK_TRIES: u8 = 3;
/// The wait before the second question; before the third it is twice as long.
const RECHECK_WAIT_MS: i64 = 1_000;
/// A question open for longer counts as unanswered.
const RECHECK_ANSWER_MS: i64 = 5_000;

/// The engine's answer about the relay of a running share.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of answers")]
pub enum RelayAnswer {
    /// Still approved.
    Approved,
    /// Refused, with the reason.
    Refused(String),
    /// The engine could not be asked.
    Missing,
}

/// A question on its way: polled until it returns the answer.
pub type RelayQuestion = Box<dyn FnMut() -> Option<RelayAnswer>>;

/// Why the relay check ended a share: the closed set the audit trail takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum ShareEndReason {
    /// The policy refuses the relay.
    RelayNotApproved,
    /// No answer on a managed device.
    RelayUnreachable,
}

impl ShareEndReason {
    /// The name in the audit trail.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RelayNotApproved => "relay_not_approved",
            Self::RelayUnreachable => "relay_unreachable",
        }
    }
}

/// The engine's hosting check, as a direct share asks it.
pub trait RelayCheck {
    /// Asks about the share's relay, without blocking.
    fn ask(&self) -> RelayQuestion;
    /// Whether an organization manages this device; true also when that is not known.
    fn managed(&self) -> bool;
    /// The check ended the share.
    fn ended(&self, reason: &str, kind: ShareEndReason);
}

/// What a direct share is made from (`StartP2PHostOpts`). STUN and TURN settings are the peer factory's.
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct DirectShareOpts {
    /// The relay for signaling.
    pub relay: ApprovedRelay,
    /// The session. `started_at` is the share's.
    pub header: SessionHeader,
    /// Whether a guest with the full link may drive the session.
    pub access: Access,
    /// What a guest may reach.
    pub hooks: Rc<dyn HostHooks>,
    /// Models and folders offered to edit guests.
    pub options: Option<CollabOptions>,
    /// Dials the relay.
    pub sockets: WebSocketFactory,
    /// Makes the data channels.
    pub peers: PeerFactory,
    /// The engine's hosting check.
    pub check: Rc<dyn RelayCheck>,
    /// Milliseconds for every timer. `None` is monotonic for the relay check.
    pub clock: Option<Clock>,
}

impl std::fmt::Debug for DirectShareOpts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectShareOpts")
            .field("relay", &self.relay)
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

enum Step {
    /// Ask at this time.
    Wait(i64),
    /// Give up on the answer at this time.
    Asked(RelayQuestion, i64),
}

/// The check that one reconnect started.
struct Recheck {
    tries: u8,
    step: Step,
}

/// A running direct share.
pub struct DirectShare {
    coordinator: WebRtcHostCoordinator,
    /// With an empty roster.
    room: ShareStatus,
    check: Rc<dyn RelayCheck>,
    clock: Clock,
    /// Reconnects a check was started for.
    seen: Cell<u64>,
    rechecks: RefCell<Vec<Recheck>>,
    over: Cell<bool>,
}

impl std::fmt::Debug for DirectShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectShare")
            .field("room", &self.room)
            .field("over", &self.over.get())
            .finish_non_exhaustive()
    }
}

impl DirectShare {
    /// Mints a room and starts to host it.
    ///
    /// # Errors
    ///
    /// [`StartError`] when no key or link can be made.
    pub fn start(opts: DirectShareOpts) -> Result<Self, StartError> {
        let room = Room::mint(&opts.relay, opts.access, opts.header.started_at)?;
        let mut socket = CollabSocketOptions::new(room.url, Role::Host, room.key, opts.sockets);
        socket.clock.clone_from(&opts.clock);
        let mut host = HostStartOpts::new(opts.header);
        host.write_token = Some(room.write_token);
        host.allow_guest_write = opts.access == Access::Edit;
        host.options = opts.options;
        host.hooks = opts.hooks;
        let clock = opts.clock.unwrap_or_else(|| {
            let started = Instant::now();
            Arc::new(move || i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
        });
        Ok(Self {
            coordinator: webrtc_host_coordinator(socket, opts.peers, host),
            room: room.status,
            check: opts.check,
            clock,
            seen: Cell::new(0),
            rechecks: RefCell::default(),
            over: Cell::new(false),
        })
    }

    /// The share; `None` once it is over.
    #[must_use]
    pub fn status(&self) -> Option<ShareStatus> {
        (!self.over.get()).then(|| ShareStatus {
            participants: self.coordinator.host.participants(),
            ..self.room.clone()
        })
    }

    /// Mirrors one session event.
    pub fn tap_event(&self, event: &Value) {
        self.coordinator.host.push_event(event, None);
    }

    /// Journals and broadcasts a prompt; `from` defaults to the host.
    pub fn tap_user_turn(&self, text: &str, from: Option<&str>) {
        self.coordinator.host.push_user_turn(text, from);
    }

    /// Replaces the offered models and folders.
    pub fn set_options(&self, options: Option<CollabOptions>) {
        self.coordinator.host.set_options(options);
    }

    /// Ends the share. Idempotent.
    pub fn stop(&self) {
        if !self.over.replace(true) {
            self.rechecks.borrow_mut().clear();
            self.coordinator.close();
        }
    }

    /// Delivers what has arrived, fires due timers and runs the relay check.
    pub fn pump(&self) {
        if self.over.get() {
            return;
        }
        self.coordinator.pump();
        let now = (self.clock)();
        let reconnects = self.coordinator.reconnects();
        let mut open = std::mem::take(&mut *self.rechecks.borrow_mut());
        open.extend(
            (self.seen.replace(reconnects)..reconnects).map(|_| Recheck {
                tries: 0,
                step: Step::Wait(now),
            }),
        );
        // The app may stop the share from inside an answer.
        open.retain_mut(|recheck| !self.over.get() && self.advance(recheck, now));
        if !self.over.get() {
            self.rechecks.borrow_mut().append(&mut open);
        }
    }

    /// Runs one check as far as it goes; false when it is done.
    fn advance(&self, recheck: &mut Recheck, now: i64) -> bool {
        loop {
            match &mut recheck.step {
                Step::Wait(at) if *at > now => return true,
                Step::Wait(_) => {
                    recheck.tries += 1;
                    recheck.step =
                        Step::Asked(self.check.ask(), now.saturating_add(RECHECK_ANSWER_MS));
                }
                Step::Asked(question, until) => match question() {
                    Some(RelayAnswer::Approved) => return false,
                    Some(RelayAnswer::Refused(reason)) => {
                        self.end(&reason, ShareEndReason::RelayNotApproved);
                        return false;
                    }
                    None if *until > now => return true,
                    None | Some(RelayAnswer::Missing) if recheck.tries < RECHECK_TRIES => {
                        let wait = RECHECK_WAIT_MS * i64::from(recheck.tries);
                        recheck.step = Step::Wait(now.saturating_add(wait));
                    }
                    None | Some(RelayAnswer::Missing) => {
                        if self.check.managed() {
                            self.end(
                                "LUCID could not confirm the relay is still approved",
                                ShareEndReason::RelayUnreachable,
                            );
                        }
                        return false;
                    }
                },
            }
        }
    }

    fn end(&self, reason: &str, kind: ShareEndReason) {
        if !self.over.get() {
            self.stop();
            self.check.ended(reason, kind);
        }
    }
}
