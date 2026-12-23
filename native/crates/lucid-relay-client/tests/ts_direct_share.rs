// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/collab_p2p_relay_check.test.ts`: a direct share asks the engine's hosting check again
//! whenever its relay socket reconnects, and here before every dial. The test of `hostedAnswerToKeep` belongs to the Share dock.

#[expect(
    dead_code,
    reason = "ts_relay_client uses the rest of the socket double"
)]
mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::{ManualClock, MockWs, Sockets, factory};
use lucid_relay_client::direct_share::{
    DirectShare, DirectShareOpts, RelayAnswer, RelayCheck, RelayQuestion, ShareEndReason,
};
use lucid_relay_client::frames::{Access, SessionHeader};
use lucid_relay_client::host::HostHooks;
use lucid_relay_client::manager::StartError;
use lucid_relay_client::relay_policy::{ApprovedRelay, HostingPolicy, RelayTarget};
use serde_json::json;

const REFUSED: &str = "relay relay.example.org is not in the approved relay list (Acme)";

struct NoHooks;
impl HostHooks for NoHooks {}

/// Answers the question of the start first, then from a list, the last one for good; `None` never answers.
struct Engine {
    start: RefCell<Vec<Option<RelayAnswer>>>,
    answers: RefCell<Vec<Option<RelayAnswer>>>,
    asked: Cell<usize>,
    managed: Cell<bool>,
    ended: RefCell<Vec<(String, ShareEndReason)>>,
}

impl RelayCheck for Engine {
    fn ask(&self, relay: &RelayTarget) -> RelayQuestion {
        assert_eq!(relay.ws_base, "wss://relay.example.org", "the share's own");
        if let Some(answer) = self.start.borrow_mut().pop() {
            return Box::new(move || answer.clone());
        }
        let answers = self.answers.borrow();
        let at = self.asked.get().min(answers.len() - 1);
        self.asked.set(self.asked.get() + 1);
        let answer = answers[at].clone();
        Box::new(move || answer.clone())
    }
    fn managed(&self) -> bool {
        self.managed.get()
    }
    fn ended(&self, reason: &str, kind: ShareEndReason) {
        self.ended.borrow_mut().push((reason.to_owned(), kind));
    }
}

struct Run {
    share: DirectShare,
    engine: Rc<Engine>,
    sockets: Sockets,
    clock: ManualClock,
}

fn refused() -> RelayAnswer {
    RelayAnswer::Refused(REFUSED.to_owned())
}

const APPROVED: Option<RelayAnswer> = Some(RelayAnswer::Approved);
const MISSING: Option<RelayAnswer> = Some(RelayAnswer::Missing);

fn host(answers: &[Option<RelayAnswer>], managed: Option<()>) -> Run {
    let run = start(APPROVED, answers, managed).expect("started");
    run.socket(0).open();
    run.share.pump();
    run
}

fn start(
    first: Option<RelayAnswer>,
    answers: &[Option<RelayAnswer>],
    managed: Option<()>,
) -> Result<Run, StartError> {
    let engine = Rc::new(Engine {
        start: RefCell::new(vec![first]),
        answers: RefCell::new(answers.to_vec()),
        asked: Cell::new(0),
        managed: Cell::new(managed.is_some()),
        ended: RefCell::default(),
    });
    let relay = RelayTarget {
        ws_base: "wss://relay.example.org".into(),
        http_base: "https://relay.example.org".into(),
        label: "relay.example.org".into(),
        source: "self-hosted".into(),
        pwa_base: None,
        gated: false,
    };
    let sockets: Sockets = Rc::default();
    let clock = ManualClock::new();
    let check: Rc<dyn RelayCheck> = Rc::<Engine>::clone(&engine);
    let share = DirectShare::start(DirectShareOpts {
        relay: ApprovedRelay::check(relay, None, &HostingPolicy::unmanaged()).expect("approved"),
        header: SessionHeader {
            session_id: "s".into(),
            title: "t".into(),
            model: "m".into(),
            host_name: "h".into(),
            started_at: 1.0,
        },
        access: Access::View,
        hooks: Rc::new(NoHooks),
        options: None,
        sockets: factory(&sockets),
        peers: Rc::new(|_| unreachable!("no guest joins")),
        check,
        clock: Some(clock.clock()),
    })?;
    Ok(Run {
        share,
        engine,
        sockets,
        clock,
    })
}

impl Run {
    fn socket(&self, i: usize) -> Rc<MockWs> {
        Rc::clone(&self.sockets.borrow()[i])
    }
    fn lose(&self, i: usize) {
        self.socket(i).emit_close(1006, "dropped");
        self.share.pump();
    }
    /// Lets `ms` pass in steps of 100 ms, without another socket opening.
    fn wait(&self, ms: i64) {
        for _ in 0..ms / 100 {
            self.clock.advance(100);
            self.share.pump();
        }
    }
    fn active(&self) -> bool {
        self.share.status().is_some()
    }
    fn ended(&self) -> Vec<ShareEndReason> {
        self.engine.ended.borrow().iter().map(|e| e.1).collect()
    }
}

#[test]
fn the_first_open_asks_nothing_more_than_the_start() {
    let run = host(&[APPROVED], None);
    assert_eq!(run.engine.asked.get(), 0);
    let st = run.share.status().expect("up");
    assert_eq!(
        run.socket(0).url,
        format!("wss://relay.example.org/r/{}?role=host", st.room_id)
    );
}

#[test]
fn a_refused_reconnect_ends_the_share_with_the_reason() {
    let run = host(&[Some(refused())], None);
    run.lose(0);
    assert_eq!(run.engine.asked.get(), 1);
    assert!(!run.active());
    assert_eq!(
        *run.engine.ended.borrow(),
        [(REFUSED.to_owned(), ShareEndReason::RelayNotApproved)]
    );
    run.wait(60_000);
    assert_eq!(run.sockets.borrow().len(), 1, "nothing dials again");
}

#[test]
fn an_approved_reconnect_keeps_the_share() {
    let run = host(&[APPROVED], None);
    run.lose(0);
    assert_eq!(run.engine.asked.get(), 1);
    assert!(run.active());
    assert_eq!(run.ended(), []);
}

#[test]
fn the_reopened_socket_asks_again() {
    let run = host(&[APPROVED, APPROVED, Some(refused())], None);
    run.lose(0);
    assert!(run.active());
    run.wait(2_000);
    assert_eq!(run.sockets.borrow().len(), 2);
    run.socket(1).open();
    run.share.pump();
    assert_eq!(
        run.engine.asked.get(),
        3,
        "on the drop, the dial and the open"
    );
    assert!(!run.active());
    assert_eq!(run.ended(), [ShareEndReason::RelayNotApproved]);
    assert_eq!(run.socket(1).closed_with.get(), Some(1000));
}

#[test]
fn each_check_asks_three_times_without_an_answer() {
    let run = host(&[MISSING], None);
    run.lose(0);
    run.wait(20_000);
    assert_eq!(run.engine.asked.get(), 6, "on the drop and for the dial");
    assert_eq!(run.sockets.borrow().len(), 2);
    assert_eq!(run.ended(), []);
    assert!(run.active());
}

#[test]
fn without_an_answer_a_managed_device_ends_the_share() {
    let run = host(&[MISSING], Some(()));
    run.lose(0);
    run.wait(900);
    assert_eq!(run.engine.asked.get(), 1);
    run.wait(100);
    assert_eq!(run.engine.asked.get(), 2, "after one second");
    // The retry is due and asks too: at 1300 and 2300 ms.
    run.wait(1_900);
    assert_eq!(run.engine.asked.get(), 4);
    assert!(run.active());
    run.wait(100);
    assert_eq!(run.engine.asked.get(), 5, "after two more");
    assert_eq!(run.sockets.borrow().len(), 1, "nothing dialed");
    assert_eq!(run.ended(), [ShareEndReason::RelayUnreachable]);
    assert!(!run.active());
}

#[test]
fn a_late_answer_decides() {
    let run = host(&[MISSING, APPROVED], Some(()));
    run.lose(0);
    run.wait(20_000);
    assert_eq!(run.ended(), []);
    assert!(run.active());

    let run = host(&[MISSING, Some(refused())], None);
    run.lose(0);
    run.wait(20_000);
    assert_eq!(run.ended(), [ShareEndReason::RelayNotApproved]);
    assert!(!run.active());
}

#[test]
fn a_silent_engine_has_five_seconds_for_each_answer() {
    let run = host(&[None], Some(()));
    run.lose(0);
    run.wait(17_900);
    assert!(run.active());
    run.wait(100);
    assert_eq!(run.ended(), [ShareEndReason::RelayUnreachable]);
    assert!(!run.active());
}

#[test]
fn a_new_reconnect_does_not_put_off_an_open_check() {
    let run = host(&[None], Some(()));
    run.lose(0);
    for i in 1..14 {
        run.wait(1_600);
        if !run.active() {
            break;
        }
        if run.sockets.borrow().len() > i {
            run.socket(i).open();
            run.share.pump();
            run.lose(i);
        }
    }
    assert!(!run.active());
    assert_eq!(run.ended(), [ShareEndReason::RelayUnreachable], "told once");
}

#[test]
fn a_stopped_share_is_quiet() {
    let run = host(&[MISSING], Some(()));
    run.lose(0);
    run.share.stop();
    run.share.stop();
    run.wait(20_000);
    run.share
        .tap_event(&json!({ "type": "token", "text": "late" }));
    run.share.tap_user_turn("late", None);
    assert_eq!(run.engine.asked.get(), 1);
    assert_eq!(run.ended(), []);
    assert!(!run.active());
    assert_eq!(
        ShareEndReason::RelayNotApproved.as_str(),
        "relay_not_approved"
    );
    assert_eq!(
        ShareEndReason::RelayUnreachable.as_str(),
        "relay_unreachable"
    );
}

#[test]
fn a_start_the_check_refuses_dials_nothing() {
    let err = start(Some(refused()), &[APPROVED], None).err();
    assert_eq!(err, Some(StartError::Refused(REFUSED.into())));
}

#[test]
fn the_relay_is_dialed_only_when_the_start_is_answered() {
    let run = start(None, &[None, APPROVED], Some(())).expect("asked");
    run.wait(5_900);
    assert_eq!(run.sockets.borrow().len(), 0);
    assert!(run.active());
    // The second question went out at 6000 ms and is as silent; the third is answered.
    run.wait(8_000);
    assert_eq!(run.sockets.borrow().len(), 1);

    let run = start(None, &[None], Some(())).expect("asked");
    run.wait(18_000);
    assert_eq!(run.sockets.borrow().len(), 0);
    assert_eq!(run.ended(), [ShareEndReason::RelayUnreachable]);
}

#[test]
fn a_retry_waits_for_its_answer_and_a_refusal_ends_the_share() {
    let run = host(&[APPROVED, None, Some(refused())], None);
    run.lose(0);
    run.wait(5_000);
    assert_eq!(run.sockets.borrow().len(), 1);
    assert!(run.active());
    run.wait(3_000);
    assert_eq!(run.sockets.borrow().len(), 1);
    assert!(!run.active());
    assert_eq!(
        *run.engine.ended.borrow(),
        [(REFUSED.to_owned(), ShareEndReason::RelayNotApproved)]
    );
}
