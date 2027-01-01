// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/manager.test.ts` (7 tests) and of the `CollabManager` tests in
//! `hosting_relay_policy.test.ts` (6) and `hosting_relay_lifecycle.test.ts` (6), over a mock transport; then the
//! manager over the real relay client.

#[expect(
    dead_code,
    reason = "ts_relay_client uses the rest of the socket double"
)]
mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::{ManualClock, Sockets, factory};
use lucid_policy::json::Value as Config;
use lucid_relay_client::fanout_host::RelayControlMessage;
use lucid_relay_client::frames::{
    Access, COLLAB_PROTOCOL_VERSION, CollabOptions, Frame, GuestFrame, SessionHeader,
};
use lucid_relay_client::host::{HostHooks, HostTransport};
use lucid_relay_client::intake::Intake;
use lucid_relay_client::link::parse_share_link;
use lucid_relay_client::manager::{
    CollabManager, Ended, RoomSetup, ShareApp, ShareStatus, ShareTransport, StartError,
};
use lucid_relay_client::relay_client::{CollabSocket, CollabSocketOptions};
use lucid_relay_client::relay_policy::{HostingPolicy, RelayTarget};
use lucid_relay_client::support::{
    CloseHandler, ControlHandler, FrameHandler, OpenHandler, system_clock,
};
use serde_json::json;

struct Wire {
    url: String,
    intake: Intake,
    sent: RefCell<Vec<Frame>>,
    closed: Cell<bool>,
    unopened: bool,
    on_open: RefCell<Option<Rc<OpenHandler>>>,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
    on_control: RefCell<Option<Rc<ControlHandler>>>,
    on_close: RefCell<Option<Rc<CloseHandler>>>,
}

impl Wire {
    fn open(&self) {
        let sink = self.on_open.borrow().clone().expect("wired");
        sink();
    }
    fn drop_connection(&self) {
        let sink = self.on_close.borrow().clone().expect("wired");
        sink("connection dropped", true);
    }
    fn hello(&self, peer: u32, name: &str) {
        let sink = self.on_frame.borrow().clone().expect("wired");
        let hello = GuestFrame::Hello {
            protocol: json!(COLLAB_PROTOCOL_VERSION),
            name: name.to_owned(),
            write_token: None,
            since: None,
        };
        sink(Frame::Guest(hello), peer);
    }
    fn count(&self, kind: &str) -> usize {
        self.sent
            .borrow()
            .iter()
            .filter(|f| f.kind() == kind)
            .count()
    }
}

impl HostTransport for Wire {
    fn intake(&self) -> Intake {
        self.intake.clone()
    }
    fn set_on_open(&self, sink: OpenHandler) {
        *self.on_open.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_control(&self, sink: ControlHandler) {
        *self.on_control.borrow_mut() = Some(Rc::new(sink));
    }
    fn connect(&self) {
        if !self.unopened {
            self.open();
        }
    }
    fn send(&self, frame: &Frame, _: u32) {
        self.sent.borrow_mut().push(frame.clone());
    }
    fn close(&self) {
        self.closed.set(true);
    }
}

impl ShareTransport for Wire {
    fn set_on_close(&self, sink: CloseHandler) {
        *self.on_close.borrow_mut() = Some(Rc::new(sink));
    }
}

struct NoHooks;
impl HostHooks for NoHooks {}

type Callback = Box<dyn FnOnce()>;

/// The app: a relay, a policy the test changes, and what the manager did with them.
struct App {
    relay: RefCell<Option<RelayTarget>>,
    policy: RefCell<HostingPolicy>,
    serving: RefCell<Option<String>>,
    /// Policy reads.
    asked: Cell<usize>,
    wires: RefCell<Vec<Rc<Wire>>>,
    tokens: RefCell<Vec<bool>>,
    ended: RefCell<Vec<(String, ShareStatus)>>,
    /// Ends because the relay is gone.
    gone: Cell<usize>,
    broken: Cell<bool>,
    /// The mock does not open when it connects.
    unopened: Cell<bool>,
    /// The policy refuses the relay after this many reads.
    refuse_after: Cell<Option<usize>>,
    /// Runs once while a start is under way.
    during_start: RefCell<Option<Callback>>,
    /// The real relay client in place of the mock.
    sockets: Option<(Sockets, ManualClock)>,
}

impl ShareApp for App {
    fn relay(&self) -> Option<RelayTarget> {
        self.relay.borrow().clone()
    }
    fn serving(&self) -> Option<String> {
        self.serving.borrow().clone()
    }
    fn policy(&self) -> HostingPolicy {
        if self
            .refuse_after
            .get()
            .is_some_and(|n| n <= self.asked.get())
        {
            self.refuse();
        }
        self.asked.set(self.asked.get() + 1);
        self.policy.borrow().clone()
    }
    fn session(&self) -> SessionHeader {
        let run = self.during_start.borrow_mut().take();
        if let Some(run) = run {
            run();
        }
        SessionHeader {
            session_id: "sess-1".into(),
            title: "Fix the guard".into(),
            model: "claude-opus-4-8".into(),
            host_name: "alice".into(),
            started_at: 0.0,
        }
    }
    fn transport(&self, room: RoomSetup) -> Result<Rc<dyn ShareTransport>, String> {
        if self.broken.get() {
            return Err("bad url".to_owned());
        }
        self.tokens.borrow_mut().push(room.sends_token);
        if let Some((sockets, clock)) = &self.sockets {
            let mut opts = CollabSocketOptions::new(room.url, room.key, factory(sockets));
            opts.clock = Some(clock.clock());
            return Ok(Rc::new(CollabSocket::new(opts)));
        }
        let wire = Rc::new(Wire {
            url: room.url.as_str().to_owned(),
            intake: Intake::new(room.key, system_clock()),
            sent: RefCell::default(),
            closed: Cell::new(false),
            unopened: self.unopened.get(),
            on_open: RefCell::default(),
            on_frame: RefCell::default(),
            on_control: RefCell::default(),
            on_close: RefCell::default(),
        });
        self.wires.borrow_mut().push(Rc::clone(&wire));
        Ok(wire)
    }
    fn now_ms(&self) -> f64 {
        1_720_000_000_000.0
    }
    fn hooks(&self) -> Rc<dyn HostHooks> {
        Rc::new(NoHooks)
    }
    fn options(&self) -> Option<CollabOptions> {
        None
    }
    fn relay_ended(&self, reason: &str, why: Ended, share: &ShareStatus) {
        if why == Ended::Unreachable {
            self.gone.set(self.gone.get() + 1);
        }
        self.ended
            .borrow_mut()
            .push((reason.to_owned(), share.clone()));
    }
}

impl App {
    fn wire(&self, i: usize) -> Rc<Wire> {
        Rc::clone(&self.wires.borrow()[i])
    }
    fn live(&self) -> usize {
        self.wires
            .borrow()
            .iter()
            .filter(|w| !w.closed.get())
            .count()
    }
    fn refuse(&self) {
        *self.policy.borrow_mut() = acme("relay.corp.example");
    }
}

fn acme(listed: &str) -> HostingPolicy {
    let text = format!(r#"{{ "orgName": "Acme", "collab": {{ "allowedRelays": ["{listed}"] }} }}"#);
    HostingPolicy::from_config(&Config::parse(&text).expect("json"))
}

fn relay(host: &str) -> RelayTarget {
    RelayTarget {
        ws_base: format!("wss://{host}"),
        http_base: format!("https://{host}"),
        label: host.to_owned(),
        source: "self-hosted".into(),
        pwa_base: None,
        gated: false,
    }
}

const REFUSED: &str = "relay relay.example.org is not in the approved relay list (Acme)";

fn setup(relay: Option<RelayTarget>) -> (CollabManager, Rc<App>) {
    setup_over(relay, None)
}

fn setup_over(
    relay: Option<RelayTarget>,
    sockets: Option<(Sockets, ManualClock)>,
) -> (CollabManager, Rc<App>) {
    let app = Rc::new(App {
        relay: RefCell::new(relay),
        policy: RefCell::new(acme("relay.example.org")),
        serving: RefCell::default(),
        asked: Cell::new(0),
        wires: RefCell::default(),
        tokens: RefCell::default(),
        ended: RefCell::default(),
        gone: Cell::new(0),
        broken: Cell::new(false),
        unopened: Cell::new(false),
        refuse_after: Cell::new(None),
        during_start: RefCell::default(),
        sockets,
    });
    let shared: Rc<dyn ShareApp> = Rc::<App>::clone(&app);
    (CollabManager::new(shared), app)
}

fn started(access: Access) -> (CollabManager, Rc<App>, ShareStatus) {
    let (manager, app) = setup(Some(relay("relay.example.org")));
    let status = manager.start(access).expect("started");
    (manager, app, status)
}

fn writes(link: &str) -> bool {
    parse_share_link(link).expect("link").write_token.is_some()
}

// --- manager.test.ts ---

#[test]
fn start_mints_links_builds_the_room_address_and_reports_the_share() {
    let (manager, app, st) = started(Access::View);
    assert_ne!(st.room_id, "");
    assert_eq!(st.relay_label, "relay.example.org");
    assert_eq!(st.relay_source, "self-hosted");
    assert!((st.started_at - 1_720_000_000_000.0).abs() < 0.5);
    assert_eq!(
        app.wire(0).url,
        format!("wss://relay.example.org/r/{}", st.room_id)
    );
    assert!(!writes(&st.links.view_link));
    assert!(writes(&st.links.full_link));
    assert!(
        st.links
            .browser_link
            .contains("https://relay.example.org/#")
    );
    assert!(!writes(&st.links.browser_link));
    assert_eq!(manager.status(), Some(st));
}

#[test]
fn a_phone_page_relay_points_the_browser_link_there_with_the_token_when_editing() {
    let hosted = RelayTarget {
        pwa_base: Some("https://lucid-agent.web.app/remote".into()),
        ..relay("relay.example.org")
    };
    let page = "https://lucid-agent.web.app/remote/#";
    let view = setup(Some(hosted.clone()))
        .0
        .start(Access::View)
        .expect("up");
    assert!(view.links.browser_link.contains(page));
    assert!(!writes(&view.links.browser_link));
    let edit = setup(Some(hosted)).0.start(Access::Edit).expect("up");
    assert!(edit.links.browser_link.contains(page));
    assert!(writes(&edit.links.browser_link));
    let (_, _, plain) = started(Access::Edit);
    assert!(
        plain
            .links
            .browser_link
            .contains("https://relay.example.org/#")
    );
}

#[test]
fn an_edit_share_carries_both_capabilities() {
    let hosted = RelayTarget {
        pwa_base: Some("https://lucid-agent.web.app/remote".into()),
        ..relay("relay.example.org")
    };
    let links = setup(Some(hosted)).0.start(Access::Edit).expect("up").links;
    assert!(writes(&links.browser_link));
    assert!(!writes(&links.browser_view_link));
    let room = |link: &str| parse_share_link(link).expect("link").room_id;
    assert_eq!(room(&links.browser_view_link), room(&links.browser_link));
    assert!(writes(&links.full_link));
    assert!(!writes(&links.view_link));
}

#[test]
fn no_relay_no_share() {
    let (manager, _) = setup(None);
    let err = manager.start(Access::View).expect_err("refused");
    assert!(err.to_string().contains("no collaboration relay"), "{err}");
    assert!(!manager.is_active());
    assert_eq!(manager.status(), None);
}

#[test]
fn session_events_reach_the_guests_and_the_roster_shows() {
    let (manager, app, _) = started(Access::View);
    let wire = app.wire(0);
    wire.hello(5, "bob");
    manager.tap_user_turn("please refactor", None);
    manager.tap_event(&json!({ "type": "token", "text": "working" }), None);
    manager.tap_event(&json!({ "type": "done", "text": "done" }), None);
    assert_eq!(wire.count("event"), 2);
    let guests = manager.status().expect("up").participants;
    assert_eq!(guests.len(), 1);
    assert_eq!(
        (guests[0].name.as_str(), guests[0].access),
        ("bob", Access::View)
    );
}

#[test]
fn stop_closes_the_transport_and_makes_every_tap_a_no_op() {
    let (manager, app, _) = started(Access::View);
    manager.stop("host ended the session");
    manager.stop("again");
    assert_eq!(manager.status(), None);
    assert!(app.wire(0).closed.get());
    manager.tap_event(&json!({ "type": "token", "text": "late" }), None);
    manager.tap_user_turn("late", None);
    manager.refresh_options();
    manager.pump();
    assert!(!manager.lane_watched("lane"));
    assert_eq!(app.wire(0).count("event"), 0);
}

#[test]
fn a_second_start_opens_a_new_room_and_ends_the_first() {
    let (manager, app, first) = started(Access::View);
    let second = manager.start(Access::View).expect("again");
    assert_eq!(app.wires.borrow().len(), 2);
    assert!(app.wire(0).closed.get());
    assert_ne!(second.room_id, first.room_id);
    assert_eq!(manager.status().expect("up").room_id, second.room_id);
}

// --- hosting_relay_policy.test.ts ---

#[test]
fn a_refused_relay_stops_the_start_before_any_transport_room_or_link() {
    let (manager, app) = setup(Some(relay("relay.example.org")));
    app.refuse();
    let err = manager.start(Access::View).expect_err("refused");
    assert_eq!(err, StartError::Refused(REFUSED.into()));
    assert_eq!(err.to_string(), REFUSED);
    assert_eq!(app.wires.borrow().len(), 0);
    assert_eq!(manager.status(), None);
}

#[test]
fn a_direct_share_gets_the_same_answer_for_its_signaling_relay() {
    let (manager, app) = setup(Some(relay("relay.example.org")));
    let ok = manager.authorized_relay().expect("approved");
    assert_eq!(ok.target().ws_base, "wss://relay.example.org");
    app.refuse();
    assert_eq!(
        manager.authorized_relay(),
        Err(StartError::Refused(REFUSED.into()))
    );
    *app.relay.borrow_mut() = None;
    assert_eq!(manager.authorized_relay(), Err(StartError::NoRelay));
}

#[test]
fn a_reconnect_is_checked_and_ends_the_share_once_refused() {
    let (manager, app, st) = started(Access::Edit);
    let before = app.asked.get();
    app.refuse();
    app.wire(0).hello(3, "bob");
    app.wire(0).drop_connection();
    app.wire(0).open();
    assert!(app.asked.get() > before);
    assert!(app.wire(0).closed.get());
    assert!(!manager.is_active());
    let ended = app.ended.borrow();
    assert_eq!(ended.len(), 1, "told once");
    assert_eq!(ended[0].0, REFUSED);
    assert_eq!(ended[0].1.room_id, st.room_id);
    assert_eq!(ended[0].1.participants.len(), 1, "as it was just before");
}

#[test]
fn a_planned_rotation_only_opens_and_is_checked_too() {
    let (manager, app, _) = started(Access::View);
    let before = app.asked.get();
    app.refuse();
    app.wire(0).open();
    assert!(app.asked.get() > before);
    assert!(app.wire(0).closed.get());
    assert!(!manager.is_active());
}

#[test]
fn a_share_goes_on_through_a_reconnect_while_approved() {
    let (manager, app, _) = started(Access::View);
    let before = app.asked.get();
    app.wire(0).drop_connection();
    app.wire(0).open();
    assert_eq!(app.asked.get(), before + 2);
    assert!(!app.wire(0).closed.get());
    assert!(manager.is_active());
    assert_eq!(app.ended.borrow().len(), 0);
}

#[test]
fn a_policy_that_becomes_unreadable_ends_the_share() {
    let (manager, app, _) = started(Access::View);
    *app.policy.borrow_mut() = HostingPolicy::unreadable();
    app.wire(0).drop_connection();
    assert!(!manager.is_active());
    assert!(manager.start(Access::View).is_err());
}

// --- hosting_relay_lifecycle.test.ts ---

#[test]
fn two_starts_at_once_leave_one_share_and_the_other_closed() {
    let (manager, app) = setup(Some(relay("relay.example.org")));
    let inner = manager.clone();
    *app.during_start.borrow_mut() = Some(Box::new(move || {
        inner.start(Access::View).expect("the newer start wins");
    }));
    assert_eq!(manager.start(Access::View), Err(StartError::Superseded));
    assert!(manager.is_active());
    assert_eq!((app.wires.borrow().len(), app.live()), (2, 1));
    manager.stop("done");
    assert_eq!(app.live(), 0);
}

#[test]
fn a_stop_while_a_start_is_under_way_keeps_the_share_down() {
    let (manager, app) = setup(Some(relay("relay.example.org")));
    let inner = manager.clone();
    *app.during_start.borrow_mut() = Some(Box::new(move || inner.stop("stop")));
    assert_eq!(manager.start(Access::View), Err(StartError::Superseded));
    assert!(!manager.is_active());
    assert_eq!(app.live(), 0);
}

#[test]
fn a_transport_that_cannot_start_leaves_the_manager_idle() {
    let (manager, app) = setup(Some(relay("relay.example.org")));
    app.broken.set(true);
    let err = manager.start(Access::View).expect_err("no transport");
    assert_eq!(err, StartError::Transport("bad url".into()));
    assert!(!manager.is_active());
    assert_eq!(manager.status(), None);
}

#[test]
fn the_transport_is_built_from_the_relay_that_was_checked() {
    let gated = RelayTarget {
        gated: true,
        ..relay("relay.example.org")
    };
    let (manager, app) = setup(Some(gated));
    let other = Rc::clone(&app);
    *app.during_start.borrow_mut() = Some(Box::new(move || {
        *other.relay.borrow_mut() = Some(relay("relay.example.net"));
    }));
    manager.start(Access::View).expect("up");
    assert!(app.wire(0).url.starts_with("wss://relay.example.org/r/"));
    assert_eq!(*app.tokens.borrow(), [true]);
}

#[test]
fn a_start_refused_while_a_share_runs_leaves_that_share() {
    let (manager, app, st) = started(Access::View);
    *app.relay.borrow_mut() = Some(relay("relay.example.net"));
    assert!(manager.start(Access::View).is_err());
    assert_eq!(manager.status().expect("still up").room_id, st.room_id);
    assert_eq!((app.wires.borrow().len(), app.live()), (1, 1));
}

#[test]
fn this_devices_own_relay_that_stops_serving_during_the_start_is_not_dialed() {
    let own = "ws://127.0.0.1:8790".to_owned();
    let (manager, app) = setup(Some(RelayTarget {
        ws_base: own.clone(),
        source: "embedded".into(),
        ..relay("this device")
    }));
    *app.serving.borrow_mut() = Some(own);
    manager.start(Access::View).expect("it serves");
    manager.stop("done");
    let later = Rc::clone(&app);
    *app.during_start.borrow_mut() = Some(Box::new(move || {
        *later.serving.borrow_mut() = None;
    }));
    assert_eq!(
        manager
            .start(Access::View)
            .expect_err("refused")
            .to_string(),
        "relay 127.0.0.1 is not in the approved relay list (Acme)"
    );
    assert_eq!(app.wires.borrow().len(), 1);
    assert!(!manager.is_active());
}

#[test]
fn a_late_event_of_an_ended_share_does_not_touch_the_next_one() {
    let (manager, app, _) = started(Access::View);
    manager.start(Access::View).expect("again");
    app.refuse();
    app.wire(0).open();
    app.wire(0).drop_connection();
    assert!(manager.is_active());
    assert_eq!(app.ended.borrow().len(), 0);
}

// --- hosting_relay_dial.test.ts ---

#[test]
fn the_open_that_follows_a_failed_first_dial_is_checked() {
    // The mock opens at once, so the share starts anew on a wire that has not.
    let (manager, app) = setup(Some(relay("relay.example.org")));
    app.unopened.set(true);
    manager.start(Access::View).expect("up");
    app.wire(0).drop_connection();
    assert!(manager.is_active());
    app.refuse();
    app.wire(0).open();
    assert!(!manager.is_active());
    assert_eq!(app.ended.borrow()[0].0, REFUSED);
}

#[test]
fn a_dial_the_socket_refused_ends_the_share_with_the_reason() {
    let (manager, app, _) = started(Access::View);
    let end = app.wire(0).on_close.borrow().clone().expect("wired");
    app.refuse();
    end(REFUSED, false);
    assert!(!manager.is_active());
    assert_eq!(app.ended.borrow()[0].0, REFUSED);
    assert_eq!(app.gone.get(), 0);
}

#[test]
fn a_relay_that_closes_for_good_ends_the_share_with_its_reason() {
    let (manager, app, _) = started(Access::View);
    let end = app.wire(0).on_close.borrow().clone().expect("wired");
    end("room closed", true);
    assert!(manager.is_active(), "it is dialed again");
    end("room closed", false);
    assert!(!manager.is_active());
    assert_eq!(app.ended.borrow()[0].0, "room closed");
    assert_eq!((app.gone.get(), app.live()), (1, 0));
}

#[test]
fn a_first_dial_refused_during_the_start_is_the_starts_error() {
    let sockets: Sockets = Rc::default();
    let (manager, app) = setup_over(
        Some(relay("relay.example.org")),
        Some((Rc::clone(&sockets), ManualClock::new())),
    );
    app.refuse_after.set(Some(2));
    assert_eq!(
        manager.start(Access::View),
        Err(StartError::Refused(REFUSED.into()))
    );
    assert_eq!(sockets.borrow().len(), 0);
    assert!(!manager.is_active());
}

// --- over the real relay client ---

#[test]
fn the_real_client_whose_first_dial_failed_is_not_dialed_again_once_refused() {
    let sockets: Sockets = Rc::default();
    let clock = ManualClock::new();
    let (manager, app) = setup_over(
        Some(relay("relay.example.org")),
        Some((Rc::clone(&sockets), clock.clone())),
    );
    manager.start(Access::View).expect("up");
    let first = Rc::clone(&sockets.borrow()[0]);
    first.emit_close(1006, "");
    manager.pump();
    assert!(manager.is_active());
    app.refuse();
    clock.advance(60_000);
    manager.pump();
    assert_eq!(sockets.borrow().len(), 1);
    assert!(!manager.is_active());
    assert_eq!(app.ended.borrow()[0].0, REFUSED);
}

#[test]
fn the_real_client_is_checked_on_its_drop_and_before_its_next_dial() {
    for refuse_after_drop in [false, true] {
        let sockets: Sockets = Rc::default();
        let clock = ManualClock::new();
        let (manager, app) = setup_over(
            Some(relay("relay.example.org")),
            Some((Rc::clone(&sockets), clock.clone())),
        );
        manager.start(Access::View).expect("up");
        let first = Rc::clone(&sockets.borrow()[0]);
        first.open();
        manager.pump();
        assert!(
            manager.is_active(),
            "the first open is the one start checked"
        );
        if !refuse_after_drop {
            app.refuse();
        }
        first.emit_close(1006, "");
        manager.pump();
        if refuse_after_drop {
            app.refuse();
            clock.advance(60_000);
            manager.pump();
        }
        assert!(!manager.is_active());
        assert_eq!(app.ended.borrow().len(), 1);
        clock.advance(600_000);
        manager.pump();
        assert_eq!(sockets.borrow().len(), 1, "nothing dials again");
        // Neither the share nor its transport holds the app.
        drop(manager);
        assert_eq!(Rc::strong_count(&app), 1);
    }
}

#[test]
fn debug_prints_neither_the_room_nor_a_link() {
    let (manager, _, st) = started(Access::Edit);
    let shown = format!("{manager:?} {st:?}");
    assert!(
        !shown.contains(&st.room_id) && !shown.contains("/r/"),
        "{shown}"
    );
}

// The control route of the transport reaches the host through the check.
#[test]
fn a_guest_the_relay_reports_gone_leaves_the_roster() {
    let (manager, app, _) = started(Access::View);
    app.wire(0).hello(5, "bob");
    let sink = app.wire(0).on_control.borrow().clone().expect("wired");
    sink(RelayControlMessage::PeerLeft { peer: 5 });
    assert_eq!(manager.status().expect("up").participants.len(), 0);
}
