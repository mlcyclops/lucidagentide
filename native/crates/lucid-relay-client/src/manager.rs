// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/manager.ts`: the one share the engine hosts over a relay. It checks the relay against
//! the managed policy before any room, key or link exists, before every dial, and again whenever the transport closes
//! or reopens (ADR-0847).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use serde_json::Value;

use crate::crypto::{CryptoError, ShareKey, generate_write_token};
use crate::frames::{Access, CollabOptions, Frame, Participant, SessionHeader};
use crate::host::{CollabHost, HostHooks, HostStartOpts, HostTransport};
use crate::intake::Intake;
use crate::link::{LinkError, RelayBases, RoomLinks, generate_room_id, mint_room_links};
use crate::relay_client::CollabSocket;
use crate::relay_policy::{
    ApprovedRelay, AskDial, HostUrl, HostingFacts, HostingPolicy, RelayTarget, ask_facts,
};
use crate::support::{CloseHandler, ControlHandler, FrameHandler, OpenHandler};

/// A [`HostTransport`] over a connection that can drop and come back.
pub trait ShareTransport: HostTransport {
    /// Sets the handler for a close; its flag says whether a retry is coming.
    fn set_on_close(&self, sink: CloseHandler);
    /// Delivers what has arrived and fires due timers.
    fn pump(&self) {}
}

impl ShareTransport for CollabSocket {
    fn set_on_close(&self, sink: CloseHandler) {
        Self::set_on_close(self, sink);
    }
    fn pump(&self) {
        Self::pump(self);
    }
}

/// What a transport is made from.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the arguments of the TS factory")]
pub struct RoomSetup {
    /// The room address on the relay that was checked. The socket asks the check again before each dial.
    pub url: HostUrl,
    /// The room key.
    pub key: ShareKey,
    /// Whether the relay is to get the sign-in token.
    pub sends_token: bool,
}

/// The app's side of a share (`CollabManagerDeps`). Every method runs with no internal borrow held, so it may call
/// back into the manager.
pub trait ShareApp {
    /// The relay to host through; `None` when none is configured.
    fn relay(&self) -> Option<RelayTarget>;
    /// The address of the relay this device serves right now.
    fn serving(&self) -> Option<String>;
    /// The managed policy in force right now, read anew: a running share is checked against it. One that is there
    /// but cannot be read is [`HostingPolicy::unreadable`].
    fn policy(&self) -> HostingPolicy;
    /// The session a guest is told about. The manager sets `started_at`.
    fn session(&self) -> SessionHeader;
    /// Makes the transport of a room, not yet connected: a [`CollabSocket`] from the address and key as they are.
    ///
    /// # Errors
    ///
    /// Why it cannot be made.
    fn transport(&self, room: RoomSetup) -> Result<Rc<dyn ShareTransport>, String>;
    /// UNIX milliseconds.
    fn now_ms(&self) -> f64;
    /// What a guest may reach.
    fn hooks(&self) -> Rc<dyn HostHooks>;
    /// The models and folders offered to edit guests.
    fn options(&self) -> Option<CollabOptions> {
        None
    }
    /// A running share ended without its host. `share` is its status just before.
    fn relay_ended(&self, reason: &str, why: Ended, share: &ShareStatus);
}

/// What ended a running share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the two ways there are")]
pub enum Ended {
    /// The relay check refused its relay.
    Refused,
    /// Its relay closed the room for good or is gone.
    Unreachable,
}

/// Why a share did not start. The text is safe to show.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of failures here")]
pub enum StartError {
    /// No relay is configured.
    NoRelay,
    /// The managed policy refuses the relay.
    Refused(String),
    /// Another start or a stop came in between.
    Superseded,
    /// No room key could be made.
    Crypto(CryptoError),
    /// No links could be made.
    Link(LinkError),
    /// No transport could be made.
    Transport(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRelay => f.write_str(
                "no collaboration relay is configured - set a self-hosted relay URL in Settings, or opt into the public relay",
            ),
            Self::Superseded => {
                f.write_str("the share was stopped or replaced while it was starting")
            }
            Self::Refused(why) | Self::Transport(why) => f.write_str(why),
            Self::Crypto(e) => e.fmt(f),
            Self::Link(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for StartError {}

/// A running share. `Debug` leaves out the room id and the links.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct ShareStatus {
    /// The room.
    pub room_id: String,
    /// Every link to it.
    pub links: RoomLinks,
    /// The relay's label.
    pub relay_label: String,
    /// The relay's source.
    pub relay_source: String,
    /// UNIX milliseconds.
    pub started_at: f64,
    /// Whether a guest with the full link may drive the session.
    pub access: Access,
    /// The joined guests.
    pub participants: Vec<Participant>,
}

impl std::fmt::Debug for ShareStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShareStatus")
            .field("relay_source", &self.relay_source)
            .field("access", &self.access)
            .field("guests", &self.participants.len())
            .finish_non_exhaustive()
    }
}

/// Everything of a room that does not change while it is shared.
pub(crate) struct Room {
    pub(crate) url: HostUrl,
    pub(crate) key: ShareKey,
    pub(crate) write_token: Vec<u8>,
    /// With an empty roster.
    pub(crate) status: ShareStatus,
}

impl Room {
    /// Mints a room on `relay`, which `ask` is asked about before each dial.
    pub(crate) fn mint(
        relay: &ApprovedRelay,
        access: Access,
        started_at: f64,
        ask: AskDial,
    ) -> Result<Self, StartError> {
        let target = relay.target();
        let room_id = generate_room_id();
        let key = ShareKey::generate().map_err(StartError::Crypto)?;
        let write_token = generate_write_token().map_err(StartError::Crypto)?;
        let bases = RelayBases {
            ws_base: target.ws_base.clone(),
            http_base: target.http_base.clone(),
            pwa_base: target.pwa_base.clone(),
        };
        let edit = access == Access::Edit;
        Ok(Self {
            url: relay.room(&room_id, ask),
            status: ShareStatus {
                links: mint_room_links(&bases, &room_id, key.link_bytes(), &write_token, edit)
                    .map_err(StartError::Link)?,
                room_id,
                relay_label: target.label.clone(),
                relay_source: target.source.clone(),
                started_at,
                access,
                participants: Vec::new(),
            },
            write_token: write_token.to_vec(),
            key,
        })
    }
}

struct Share {
    host: CollabHost,
    transport: Rc<dyn ShareTransport>,
    /// With an empty roster.
    room: ShareStatus,
}

/// The app's facts as long as the manager lives; after that nothing is approved.
struct Facts(Weak<Inner>);

impl HostingFacts for Facts {
    fn policy(&self) -> HostingPolicy {
        self.0
            .upgrade()
            .map_or_else(HostingPolicy::unreadable, |inner| inner.app.policy())
    }
    fn serving(&self) -> Option<String> {
        self.0.upgrade()?.app.serving()
    }
}

struct Inner {
    app: Rc<dyn ShareApp>,
    /// Counts starts and stops: a share or a start is current while its number is.
    generation: Cell<u64>,
    share: RefCell<Option<Share>>,
}

/// The one hosted share. A handle: clones share it.
#[derive(Clone)]
pub struct CollabManager {
    inner: Rc<Inner>,
}

impl std::fmt::Debug for CollabManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollabManager")
            .field("active", &self.is_active())
            .finish_non_exhaustive()
    }
}

impl CollabManager {
    /// Idle.
    #[must_use]
    pub fn new(app: Rc<dyn ShareApp>) -> Self {
        Self {
            inner: Rc::new(Inner {
                app,
                generation: Cell::new(0),
                share: RefCell::new(None),
            }),
        }
    }

    /// Whether a share is up.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.inner.share.borrow().is_some()
    }

    fn check(&self, relay: RelayTarget) -> Result<ApprovedRelay, String> {
        let app = &self.inner.app;
        ApprovedRelay::check(relay, app.serving().as_deref(), &app.policy())
    }

    /// The relay a direct peer-to-peer share may signal through, checked as a hosted share is.
    ///
    /// # Errors
    ///
    /// [`StartError::NoRelay`] or [`StartError::Refused`].
    pub fn authorized_relay(&self) -> Result<ApprovedRelay, StartError> {
        let relay = self.inner.app.relay().ok_or(StartError::NoRelay)?;
        self.check(relay).map_err(StartError::Refused)
    }

    /// Starts sharing, in place of a running share. A refused start leaves a running share alone.
    ///
    /// # Errors
    ///
    /// [`StartError`]; no share came up then.
    pub fn start(&self, access: Access) -> Result<ShareStatus, StartError> {
        let relay = self.authorized_relay()?;
        self.stop("restarting the share");
        let generation = self.inner.generation.get();
        let app = &self.inner.app;
        let facts = Rc::new(Facts(Rc::downgrade(&self.inner)));
        let ask = ask_facts(relay.target().clone(), facts);
        let room = Room::mint(&relay, access, app.now_ms(), ask)?;
        let mut header = app.session();
        header.started_at = room.status.started_at;
        let mut opts = HostStartOpts::new(header);
        opts.write_token = Some(room.write_token);
        opts.allow_guest_write = access == Access::Edit;
        opts.options = app.options();
        opts.hooks = app.hooks();
        // The app ran since the check: the relay, this device's own above all, is asked about again before it is
        // dialed.
        let relay = self
            .check(relay.target().clone())
            .map_err(StartError::Refused)?;
        let transport = app
            .transport(RoomSetup {
                url: room.url,
                key: room.key,
                sends_token: relay.sends_token(),
            })
            .map_err(StartError::Transport)?;
        if self.inner.generation.get() != generation {
            transport.close();
            return Err(StartError::Superseded);
        }

        let watch = Rc::new(Watch {
            manager: Rc::downgrade(&self.inner),
            generation,
            relay: relay.target().clone(),
            opened: Cell::new(false),
        });
        let on_close = Rc::clone(&watch);
        transport.set_on_close(Box::new(move |reason, will_reconnect| {
            if will_reconnect {
                // The next open is a reconnect, also when the first dial never opened.
                on_close.opened.set(true);
            }
            // A terminal close may be a refused dial: then the share ends with that reason. Any other ends it with its
            // own.
            if on_close.still_approved()
                && !will_reconnect
                && let Some(inner) = on_close.manager.upgrade()
            {
                CollabManager { inner }.relay_gone(reason);
            }
        }));
        let host = CollabHost::new(
            Watched {
                transport: Rc::clone(&transport),
                watch,
            },
            opts,
        );
        *self.inner.share.borrow_mut() = Some(Share {
            host: host.clone(),
            transport,
            room: room.status,
        });
        host.start();
        self.status()
            .ok_or_else(|| match self.check(relay.target().clone()) {
                Err(why) => StartError::Refused(why),
                Ok(_) => StartError::Superseded,
            })
    }

    /// Ends the share. Idempotent.
    pub fn stop(&self, reason: &str) {
        self.inner.generation.set(self.inner.generation.get() + 1);
        let share = self.inner.share.borrow_mut().take();
        if let Some(share) = share {
            share.host.stop(reason);
        }
    }

    /// Ends the running share because its relay is gone for good.
    pub fn relay_gone(&self, reason: &str) {
        if let Some(share) = self.status() {
            self.stop("the relay closed the room");
            self.inner
                .app
                .relay_ended(reason, Ended::Unreachable, &share);
        }
    }

    /// The running share.
    #[must_use]
    pub fn status(&self) -> Option<ShareStatus> {
        self.inner.share.borrow().as_ref().map(|s| ShareStatus {
            participants: s.host.participants(),
            ..s.room.clone()
        })
    }

    /// Delivers what the transport has received and fires due timers.
    pub fn pump(&self) {
        let transport = self
            .inner
            .share
            .borrow()
            .as_ref()
            .map(|s| Rc::clone(&s.transport));
        if let Some(transport) = transport {
            transport.pump();
        }
        if let Some(host) = self.host() {
            host.settle();
        }
    }

    /// The lanes a guest watches now.
    #[must_use]
    pub fn watched_lanes(&self) -> Vec<String> {
        self.host().map(|h| h.watched_lanes()).unwrap_or_default()
    }

    fn host(&self) -> Option<CollabHost> {
        self.inner.share.borrow().as_ref().map(|s| s.host.clone())
    }

    /// Forwards a session event, or with `lane` one of a fleet lane, to the guests.
    pub fn tap_event(&self, event: &Value, lane: Option<&str>) {
        if let Some(host) = self.host() {
            host.push_event(event, lane);
        }
    }

    /// Whether any guest watches `lane_id`.
    #[must_use]
    pub fn lane_watched(&self, lane_id: &str) -> bool {
        self.host().is_some_and(|h| h.lane_watched(lane_id))
    }

    /// Journals and broadcasts a prompt; `from` defaults to the host.
    pub fn tap_user_turn(&self, text: &str, from: Option<&str>) {
        if let Some(host) = self.host() {
            host.push_user_turn(text, from);
        }
    }

    /// Reads the offered models and folders again and tells the guests.
    pub fn refresh_options(&self) {
        if let Some(host) = self.host() {
            host.set_options(self.inner.app.options());
        }
    }
}

/// The relay check of one share.
struct Watch {
    manager: Weak<Inner>,
    generation: u64,
    relay: RelayTarget,
    /// The next open is not the one a start has checked.
    opened: Cell<bool>,
}

impl Watch {
    /// Checks the relay again and ends the share when it is refused. False once the share is over.
    fn still_approved(&self) -> bool {
        let Some(inner) = self.manager.upgrade() else {
            return false;
        };
        let manager = CollabManager { inner };
        let current = || manager.inner.generation.get() == self.generation;
        if !current() {
            return false;
        }
        let Err(reason) = manager.check(self.relay.clone()) else {
            return current();
        };
        if current()
            && let Some(share) = manager.status()
        {
            manager.stop("the relay is no longer approved");
            manager
                .inner
                .app
                .relay_ended(&reason, Ended::Refused, &share);
        }
        false
    }
}

/// The transport as the host sees it: every open after the first or after a close is checked before the host hears of it.
struct Watched {
    transport: Rc<dyn ShareTransport>,
    watch: Rc<Watch>,
}

impl HostTransport for Watched {
    fn intake(&self) -> Intake {
        self.transport.intake()
    }
    fn set_on_open(&self, sink: OpenHandler) {
        let watch = Rc::clone(&self.watch);
        self.transport.set_on_open(Box::new(move || {
            if !watch.opened.replace(true) || watch.still_approved() {
                sink();
            }
        }));
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        self.transport.set_on_frame(sink);
    }
    fn listing(&self) -> bool {
        self.transport.listing()
    }
    fn set_on_control(&self, sink: ControlHandler) {
        self.transport.set_on_control(sink);
    }
    fn connect(&self) {
        self.transport.connect();
    }
    fn send(&self, frame: &Frame, target_peer: u32) {
        self.transport.send(frame, target_peer);
    }
    fn close(&self) {
        self.transport.close();
    }
}
