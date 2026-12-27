// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the single-threaded `desktop/acp.ts` gets for free and threads do not: two calls on one
//! client at the same moment, and handlers that panic. Each race runs in a loop for about two
//! seconds.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Barrier, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use lucid_models::acp::*;
use serde_json::json;

const BUDGET: Duration = Duration::from_secs(2);
/// More than anything here takes; a wait past it is a failure.
const SOON: Duration = Duration::from_secs(12);

/// Call `round` with 0, 1, 2 ... until the budget is spent.
fn rounds(mut round: impl FnMut(u32)) {
    let end = Instant::now() + BUDGET;
    let mut n = 0;
    while Instant::now() < end {
        round(n);
        n += 1;
    }
}

/// Shift one side of a race a little further each round.
fn drift(n: u32) {
    for _ in 0..(n % 400) * 20 {
        std::hint::spin_loop();
    }
}

fn until(what: &str, pred: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !pred() {
        assert!(Instant::now() < end, "not reached: {what}");
        thread::yield_now();
    }
}

/// What `call` answers, on its own thread; None when it panicked.
fn soon<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tell, answer) = mpsc::channel();
    thread::spawn(move || tell.send(call()));
    match answer.recv_timeout(SOON) {
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("no answer in {SOON:?}"),
        answer => answer.ok(),
    }
}

/// What went through a [`Link`], and whether it still takes anything.
#[derive(Default)]
struct Wire {
    sent: Vec<String>,
    shut: bool,
}

/// A holder link that records what was asked of it.
#[derive(Default)]
struct Link {
    offset: u64,
    next: Option<Arc<Link>>,
    /// Stdout delivered inside `resume`.
    replay: &'static str,
    sink: Mutex<Option<HeldSink>>,
    wire: Mutex<Wire>,
    /// Where the reconnect asked the replay to start.
    from: Mutex<Option<u64>>,
    /// A write does not return while this is set.
    stalled: AtomicBool,
    killed: AtomicUsize,
    /// How many more kills are not confirmed.
    unconfirmed: AtomicUsize,
    detached: AtomicBool,
}

impl Link {
    fn then(next: &Arc<Link>) -> Arc<Link> {
        Arc::new(Link {
            next: Some(Arc::clone(next)),
            ..Link::default()
        })
    }

    fn sink(&self) -> HeldSink {
        self.sink.lock().expect("sink").clone().expect("resumed")
    }

    fn resumed(&self) -> bool {
        self.sink.lock().expect("sink").is_some()
    }

    fn sent(&self) -> Vec<String> {
        self.wire.lock().expect("wire").sent.clone()
    }

    /// The connection is gone; the sink has not heard of it yet.
    fn shut(&self) {
        self.wire.lock().expect("wire").shut = true;
    }

    fn kills(&self) -> usize {
        self.killed.load(SeqCst)
    }
}

impl HeldIo for Link {
    fn child_pid(&self) -> u32 {
        1
    }
    fn offset(&self) -> u64 {
        self.offset
    }
    fn resume(&self, sink: HeldSink) {
        *self.sink.lock().expect("sink") = Some(sink.clone());
        if !self.replay.is_empty() {
            sink.stdout(self.replay.as_bytes(), self.offset + len(self.replay));
        }
    }
    fn write(&self, data: &str) -> bool {
        while self.stalled.load(SeqCst) {
            thread::yield_now();
        }
        let mut wire = self.wire.lock().expect("wire");
        if !wire.shut {
            wire.sent.push(data.trim_end().to_owned());
        }
        !wire.shut
    }
    fn trim(&self, offset: u64) -> bool {
        self.write(&format!("trim {offset}"))
    }
    fn keep_for(&self, keep: Duration) -> bool {
        self.write(&format!("keep {}", keep.as_secs()))
    }
    fn send_kill(&self) {
        self.killed.fetch_add(1, SeqCst);
    }
    fn confirm_kill(&self) -> bool {
        self.kills() > 0
            && self
                .unconfirmed
                .try_update(SeqCst, SeqCst, |n| n.checked_sub(1))
                .is_err()
    }
    fn detach(&self) {
        self.shut();
        self.detached.store(true, SeqCst);
    }
    fn reconnect(&self, from: u64) -> Result<Arc<dyn HeldIo>, String> {
        *self.from.lock().expect("from") = Some(from);
        Ok(held(self.next.as_ref().ok_or("no holder")?))
    }
}

fn held(link: &Arc<Link>) -> Arc<dyn HeldIo> {
    let link: Arc<Link> = Arc::clone(link);
    link
}

fn client(handlers: Handlers) -> AcpClient {
    AcpClient::new(AcpSpawn::new("x", vec![], "."), handlers, None)
}

fn len(text: &str) -> u64 {
    u64::try_from(text.len()).expect("len")
}

/// Both at once, from a common start; each round delays one of them.
fn together(n: u32, a: impl FnOnce() + Send, b: impl FnOnce() + Send) {
    let gate = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            gate.wait();
            if n.is_multiple_of(2) {
                drift(n);
            }
            a();
        });
        gate.wait();
        if !n.is_multiple_of(2) {
            drift(n);
        }
        b();
    });
}

#[test]
fn stop_sends_the_holders_kill_before_on_exit_even_when_on_exit_panics() {
    let link = Arc::new(Link::default());
    let (seen, killed) = (Arc::new(AtomicUsize::new(9)), Arc::clone(&link));
    let at_exit = Arc::clone(&seen);
    let acp = client(Handlers {
        on_exit: Box::new(move |_| {
            at_exit.store(killed.killed.load(SeqCst), SeqCst);
            panic!("a handler that panics");
        }),
        ..Handlers::default()
    });
    assert!(acp.attach_held(&held(&link)));
    let first = acp.clone();
    assert_eq!(soon(move || first.stop()), None);
    assert_eq!(seen.load(SeqCst), 1, "kills sent when on_exit ran");
    assert_eq!(
        soon(move || acp.stop()),
        Some(true),
        "a later stop() answers"
    );
}

#[test]
fn an_agent_launched_under_a_holder_while_the_client_was_stopped_is_ended() {
    let link = Arc::new(Link::default());
    let acp = client(Handlers::default());
    acp.start_held(|_, _| {
        assert!(!acp.stop(), "what is being launched may run already");
        Ok::<_, ()>(held(&link))
    })
    .expect("launched");
    assert!(acp.stop(), "ended by start_held");
    assert_eq!(link.killed.load(SeqCst), 1);
    assert!(!link.resumed());

    let launched = AtomicBool::new(false);
    acp.start_held(|_, _| {
        launched.store(true, SeqCst);
        Ok::<_, ()>(held(&link))
    })
    .expect("nothing to launch");
    assert!(!launched.load(SeqCst), "an ended client launches nothing");
}

#[test]
fn a_link_attached_while_the_client_stops_is_ended_too() {
    rounds(|n| {
        let link = Arc::new(Link::default());
        let acp = client(Handlers::default());
        let io = held(&link);
        together(
            n,
            || {
                acp.attach_held(&io);
            },
            || {
                acp.stop();
            },
        );
        assert_eq!(link.killed.load(SeqCst), 1, "round {n}");
    });
}

#[test]
fn a_link_attached_after_the_agent_was_lost_is_let_go_and_not_killed() {
    let acp = client(Handlers::default());
    let lost = Arc::new(Link::default());
    assert!(acp.attach_held(&held(&lost)));
    lost.sink().exit(1);
    let link = Arc::new(Link::default());
    assert!(!acp.attach_held(&held(&link)));
    assert!(link.detached.load(SeqCst) && !link.resumed());
    assert_eq!(link.kills(), 0);
    assert!(acp.stop());
    assert_eq!(link.kills(), 1, "stop() ends every agent it was given");
}

#[test]
fn a_detach_during_a_reconnect_lets_go_of_the_new_link() {
    rounds(|n| {
        let second = Arc::new(Link::default());
        let first = Arc::new(Link {
            next: Some(Arc::clone(&second)),
            ..Link::default()
        });
        let acp = client(Handlers::default());
        assert!(acp.attach_held(&held(&first)));
        first.sink().closed();
        drift(n);
        acp.detach();
        until("the new link to be let go", || second.detached.load(SeqCst));
    });
}

#[test]
fn the_handled_offset_never_counts_a_partial_line_during_a_reconnect() {
    let whole = "{\"method\":\"x\"}\n";
    rounds(|n| {
        let second = Arc::new(Link {
            offset: len(whole),
            ..Link::default()
        });
        let first = Arc::new(Link {
            next: Some(Arc::clone(&second)),
            ..Link::default()
        });
        let acp = client(Handlers::default());
        assert!(acp.attach_held(&held(&first)));
        first
            .sink()
            .stdout(format!("{whole}{{\"part").as_bytes(), len(whole) + 6);
        first.sink().closed();
        until("the new link to be wired", || {
            assert_eq!(acp.consumed_offset(), len(whole), "round {n}");
            second.resumed()
        });
    });
}

#[test]
fn a_line_counts_as_handled_only_once_its_handler_returned() {
    let link = Arc::new(Link::default());
    let (entered, inside) = mpsc::channel();
    let (open, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let acp = client(Handlers {
        on_notify: Box::new(move |_, _| {
            entered.send(()).expect("entered");
            gate.lock().expect("gate").recv().expect("opened");
        }),
        ..Handlers::default()
    });
    assert!(acp.attach_held(&held(&link)));
    let text = "{\"method\":\"x\"}\n";
    let sink = link.sink();
    let reader = thread::spawn(move || sink.stdout(text.as_bytes(), len(text)));
    inside.recv_timeout(SOON).expect("the handler runs");
    assert_eq!(acp.consumed_offset(), 0);
    open.send(()).expect("open");
    reader.join().expect("reader");
    assert_eq!(acp.consumed_offset(), len(text));
}

#[test]
fn an_answer_is_reported_only_when_it_was_sent_before_a_detach() {
    rounds(|n| {
        let link = Arc::new(Link::default());
        let (ask, asked) = mpsc::channel();
        let answered = Arc::new(AtomicBool::new(false));
        let told = Arc::clone(&answered);
        let acp = client(Handlers {
            on_request: Box::new(move |_, _, responder| {
                ask.send(responder).expect("asked");
            }),
            on_answered: Box::new(move |_| told.store(true, SeqCst)),
            ..Handlers::default()
        });
        assert!(acp.attach_held(&held(&link)));
        let text = "{\"id\":\"p\",\"method\":\"ask\"}\n";
        link.sink().stdout(text.as_bytes(), len(text));
        let responder = asked.recv_timeout(SOON).expect("responder");
        let answer = || {
            responder.respond(json!(1));
        };
        together(n, answer, || acp.detach());
        let sent = link.sent().len();
        assert_eq!(
            answered.load(SeqCst),
            sent == 1,
            "round {n}: {sent} answers sent"
        );
    });
}

#[test]
fn an_adopted_id_is_never_given_to_a_request_made_at_the_same_moment() {
    rounds(|n| {
        let link = Arc::new(Link::default());
        let acp = client(Handlers::default());
        assert!(acp.attach_held(&held(&link)));
        let adopted = Mutex::new(None);
        together(
            n,
            || *adopted.lock().expect("adopted") = Some(acp.adopt(1)),
            || {
                // The one that finds id 1 free may use it; the adopted reply must not be taken over.
                drop(acp.request("m", None, RequestOpts::default()));
            },
        );
        let text = "{\"id\":1,\"result\":1}\n";
        link.sink().stdout(text.as_bytes(), len(text));
        link.sink().exit(0);
        let adopted = adopted.into_inner().expect("adopted").expect("made");
        assert_eq!(adopted.wait(), Ok(json!(1)), "round {n}");
    });
}

#[test]
fn a_reply_that_arrived_before_the_abort_is_not_lost() {
    let link = Arc::new(Link::default());
    let acp = client(Handlers::default());
    assert!(acp.attach_held(&held(&link)));
    let signal = AbortSignal::new();
    let pending = acp.request(
        "session/new",
        None,
        RequestOpts {
            timeout: None,
            signal: Some(signal.clone()),
        },
    );
    let text = "{\"id\":1,\"result\":\"s1\"}\n";
    link.sink().stdout(text.as_bytes(), len(text));
    signal.abort();
    assert_eq!(pending.wait(), Ok(json!("s1")));
}

#[test]
fn a_reply_nested_too_deep_to_read_ends_the_client_instead_of_leaving_its_request_waiting() {
    let reply = |value: String| {
        let link = Arc::new(Link::default());
        let acp = client(Handlers::default());
        assert!(acp.attach_held(&held(&link)));
        let opts = RequestOpts {
            timeout: Some(SOON),
            signal: None,
        };
        let pending = acp.request("m", None, opts);
        let text = format!("{{\"id\":1,\"result\":{value}}}\n");
        link.sink().stdout(text.as_bytes(), len(&text));
        pending.wait().map_err(|e| e.to_string())
    };
    let deep = |depth: usize| reply(format!("{}{}", "[".repeat(depth), "]".repeat(depth)));
    assert!(deep(100).is_ok());
    let unheld = Err(
        "acp: the agent sent a message nested too deep or with a number too large to read".into(),
    );
    assert_eq!(deep(200), unheld);
    assert_eq!(reply("1e999".to_owned()), unheld);
}

/// A client whose agent asked `ask`, and the answer it is owed.
fn asked(link: &Arc<Link>) -> (AcpClient, Responder) {
    let (ask, asked) = mpsc::channel();
    let acp = client(Handlers {
        on_request: Box::new(move |_, _, responder| ask.send(responder).expect("asked")),
        ..Handlers::default()
    });
    assert!(acp.attach_held(&held(link)), "a fresh client attaches");
    link.sink().stdout(ASK.as_bytes(), len(ASK));
    let responder = asked.recv_timeout(SOON).expect("responder");
    (acp, responder)
}

const ASK: &str = "{\"id\":\"p\",\"method\":\"ask\"}\n";
const NOTE: &str = "{\"method\":\"x\"}\n";
const ANSWER: &str = "{\"jsonrpc\":\"2.0\",\"id\":\"p\",\"result\":1}";
const REQUEST: &str = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"m\"}";

#[test]
fn an_answer_and_a_request_sent_as_the_link_closes_reach_the_agent_once_and_in_order() {
    rounds(|n| {
        let second = Arc::new(Link::default());
        let first = Link::then(&second);
        let (acp, responder) = asked(&first);
        let mut pending = None;
        together(
            n,
            || {
                first.shut();
                drift(n / 7);
                first.sink().closed();
            },
            || {
                responder.respond(json!(1));
                pending = Some(acp.request("m", None, RequestOpts::default()));
            },
        );
        until("both to arrive", || {
            first.sent().len() + second.sent().len() >= 2
        });
        let all = [first.sent(), second.sent()].concat();
        assert_eq!(all, [ANSWER, REQUEST], "round {n}");
    });
}

#[test]
fn what_waited_for_a_link_that_closes_again_goes_to_the_one_after_it() {
    let third = Arc::new(Link::default());
    let second = Link::then(&third);
    let first = Link::then(&second);
    let (acp, responder) = asked(&first);
    first.shut();
    second.shut();
    responder.respond(json!(1));
    acp.hold_for(Duration::from_secs(9), Trim::Handled);
    first.sink().closed();
    until("the second link", || second.resumed());
    acp.notify("m", None);
    second.sink().stdout(NOTE.as_bytes(), len(NOTE));
    second.sink().closed();
    until("everything to arrive", || third.sent().len() >= 4);
    let trim = format!("trim {}", len(ASK));
    let last = "{\"jsonrpc\":\"2.0\",\"method\":\"m\"}";
    assert_eq!(third.sent(), [ANSWER, &trim, "keep 9", last]);
}

#[test]
fn a_second_agent_is_refused_and_stop_ends_both() {
    let (first, second) = (Arc::new(Link::default()), Arc::new(Link::default()));
    let acp = client(Handlers::default());
    assert!(acp.attach_held(&held(&first)));
    acp.start_held(|_, _| -> Result<_, ()> { panic!("launched a second agent") })
        .expect("nothing to launch");
    assert!(!acp.attach_held(&held(&second)));
    assert!(second.detached.load(SeqCst) && !second.resumed());
    drop(acp.request("m", None, RequestOpts::default()));
    assert_eq!((first.sent().len(), second.sent().len()), (1, 0));
    assert!(acp.stop());
    assert_eq!((first.kills(), second.kills()), (1, 1));
}

#[test]
fn attaching_the_same_link_again_changes_nothing() {
    let link = Arc::new(Link::default());
    let acp = client(Handlers::default());
    assert!(acp.attach_held(&held(&link)));
    assert!(acp.attach_held(&held(&link)));
    assert!(!link.detached.load(SeqCst));
}

#[test]
fn a_failed_launch_leaves_the_client_free_for_another() {
    let link = Arc::new(Link::default());
    let acp = client(Handlers::default());
    assert_eq!(acp.start_held(|_, _| Err("no holder")), Err("no holder"));
    acp.start_held(|_, _| Ok::<_, ()>(held(&link)))
        .expect("launched");
    assert!(link.resumed());
}

#[test]
fn stop_answers_false_until_the_kill_of_an_agent_that_came_late_is_confirmed() {
    let link = Arc::new(Link {
        unconfirmed: AtomicUsize::new(2),
        ..Link::default()
    });
    let acp = client(Handlers::default());
    acp.start_held(|_, _| {
        acp.stop();
        Ok::<_, ()>(held(&link))
    })
    .expect("launched");
    assert_eq!([acp.stop(), acp.stop(), acp.stop()], [false, true, true]);
    assert_eq!(link.kills(), 3, "a confirmed end is not asked for again");
}

#[test]
fn a_stop_after_a_reconnect_ends_the_agent_through_the_new_link() {
    let second = Arc::new(Link::default());
    let first = Link::then(&second);
    let acp = client(Handlers::default());
    assert!(acp.attach_held(&held(&first)));
    first.sink().closed();
    until("the new link", || second.resumed());
    assert!(acp.stop());
    assert_eq!((first.kills(), second.kills()), (0, 1));
}

#[test]
fn a_link_that_closes_during_a_handler_does_not_bring_its_line_again() {
    let second = Arc::new(Link::default());
    let first = Link::then(&second);
    let (entered, inside) = mpsc::channel();
    let (open, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let acp = client(Handlers {
        on_request: Box::new(move |_, _, responder| {
            entered.send(()).expect("entered");
            // Closed: opened for good.
            let _ = gate.lock().expect("gate").recv();
            responder.respond(json!(1));
        }),
        ..Handlers::default()
    });
    assert!(acp.attach_held(&held(&first)));
    let sink = first.sink();
    let reader = thread::spawn(move || sink.stdout(ASK.as_bytes(), len(ASK)));
    inside.recv_timeout(SOON).expect("the handler runs");
    first.shut();
    first.sink().closed();
    // The time a reconnect that does not wait for the handler would need.
    thread::sleep(Duration::from_millis(100));
    drop(open);
    reader.join().expect("reader");
    until("the new link", || second.resumed());
    let from = first.from.lock().expect("from").expect("asked");
    let replay = &ASK[usize::try_from(from).expect("offset")..];
    second.sink().stdout(replay.as_bytes(), len(ASK));
    until("the answer", || !second.sent().is_empty());
    assert_eq!(inside.try_iter().count(), 0, "handled again");
    assert_eq!(second.sent(), [ANSWER]);
}

#[test]
fn a_link_that_closed_or_was_replaced_is_not_listened_to() {
    let second = Arc::new(Link::default());
    let first = Link::then(&second);
    let seen = Arc::new(AtomicUsize::new(0));
    let (notes, errs) = (Arc::clone(&seen), Arc::clone(&seen));
    let acp = client(Handlers {
        on_notify: Box::new(move |_, _| _ = notes.fetch_add(1, SeqCst)),
        on_stderr: Box::new(move |_| _ = errs.fetch_add(1, SeqCst)),
        ..Handlers::default()
    });
    assert!(acp.attach_held(&held(&first)));
    let old = first.sink();
    old.closed();
    for replaced in [false, true] {
        old.stdout(NOTE.as_bytes(), len(NOTE));
        old.stderr(b"late");
        old.exit(1);
        old.closed();
        assert_eq!(
            (seen.load(SeqCst), acp.consumed_offset(), acp.is_dead()),
            (0, 0, false),
            "replaced: {replaced}"
        );
        until("the new link", || second.resumed());
    }
    second.sink().stdout(NOTE.as_bytes(), len(NOTE));
    assert_eq!((seen.load(SeqCst), acp.consumed_offset()), (1, len(NOTE)));
}

/// The error of a request open while `make` has its handler panic.
fn failed_by_a_panic(make: impl FnOnce(&HeldSink) + Send + 'static, next: Option<Arc<Link>>) {
    let link = Arc::new(Link {
        next,
        ..Link::default()
    });
    let acp = client(Handlers {
        on_notify: Box::new(|_, _| panic!("a handler that panics")),
        on_stderr: Box::new(|_| panic!("a handler that panics")),
        ..Handlers::default()
    });
    assert!(acp.attach_held(&held(&link)), "a fresh client attaches");
    let pending = acp.request("m", None, RequestOpts::default());
    let sink = link.sink();
    thread::spawn(move || make(&sink));
    let error = soon(move || pending.wait()).expect("waited");
    assert_eq!(
        error,
        Err(AcpError::Dead("acp: a message handler panicked".into())),
        "the open request"
    );
    assert!(acp.is_dead(), "the client ended");
    drop(link);
}

#[test]
fn a_handler_that_panics_on_a_held_agent_fails_the_open_requests() {
    failed_by_a_panic(|sink| sink.stdout(NOTE.as_bytes(), len(NOTE)), None);
    failed_by_a_panic(|sink| sink.stderr(b"x"), None);
}

#[test]
fn a_handler_that_panics_in_the_replay_of_a_reconnect_fails_the_open_requests() {
    let next = Link {
        replay: NOTE,
        ..Link::default()
    };
    failed_by_a_panic(HeldSink::closed, Some(Arc::new(next)));
}

#[test]
fn a_detach_does_not_wait_for_a_send_in_progress() {
    let link = Arc::new(Link::default());
    let acp = client(Handlers::default());
    assert!(acp.attach_held(&held(&link)));
    link.stalled.store(true, SeqCst);
    let (sender, detacher) = (acp.clone(), acp);
    let sending = thread::spawn(move || sender.notify("m", None));
    thread::sleep(Duration::from_millis(50));
    let (tell, done) = mpsc::channel();
    thread::spawn(move || {
        detacher.detach();
        tell.send(())
    });
    let answer = done.recv_timeout(SOON);
    link.stalled.store(false, SeqCst);
    sending.join().expect("sent");
    assert_eq!(answer, Ok(()));
    assert_eq!(link.sent(), Vec::<String>::new());
}

#[test]
fn a_reply_racing_a_timeout_is_delivered_or_prevented() {
    const REPLIES: u32 = 64;
    let lines: Vec<String> = (1..=REPLIES)
        .map(|id| format!("{{\"id\":{id},\"result\":1}}\n"))
        .collect();
    let text = lines.concat();
    rounds(|n| {
        let link = Arc::new(Link::default());
        let acp = client(Handlers::default());
        assert!(acp.attach_held(&held(&link)));
        let opts = RequestOpts {
            timeout: Some(Duration::from_nanos(1)),
            signal: None,
        };
        let pending: Vec<Pending> = (0..REPLIES)
            .map(|_| acp.request("m", None, opts.clone()))
            .collect();
        let sink = link.sink();
        thread::scope(|scope| {
            scope.spawn(|| sink.stdout(text.as_bytes(), len(&text)));
            let mut before = 0;
            for (i, pending) in (0..).zip(pending) {
                // Start with the handling of this reply, and give up a little later each time.
                until("the reply before", || acp.consumed_offset() >= before);
                before += len(&lines[usize::try_from(i).expect("index")]);
                for _ in 0..(n + i * 7) % 256 {
                    std::hint::spin_loop();
                }
                let got = pending.wait();
                assert!(
                    matches!(got, Ok(_) | Err(AcpError::TimedOut { .. })),
                    "round {n}: {got:?}"
                );
            }
        });
    });
}

#[test]
fn a_reply_counts_as_handled_for_whoever_waited_for_it() {
    let text = "{\"id\":1,\"result\":1}\n";
    rounds(|n| {
        let link = Arc::new(Link::default());
        let acp = client(Handlers::default());
        assert!(acp.attach_held(&held(&link)));
        let pending = acp.request("m", None, RequestOpts::default());
        let sink = link.sink();
        together(
            n,
            || sink.stdout(text.as_bytes(), len(text)),
            || {
                assert_eq!(pending.wait(), Ok(json!(1)));
                assert_eq!(acp.consumed_offset(), len(text), "round {n}");
            },
        );
    });
}

#[cfg(unix)]
mod process {
    use std::path::Path;
    use std::process::Command;

    use super::*;

    fn sh(script: &str) -> AcpSpawn {
        AcpSpawn::new(
            "/bin/sh",
            vec!["-c".into(), script.into()],
            std::env::temp_dir(),
        )
    }

    fn signal(pid: &str, name: &str) -> bool {
        Command::new("/bin/sh")
            .args(["-c", "kill \"$1\" \"$2\" 2>/dev/null", "sh", name, pid])
            .status()
            .expect("sh")
            .success()
    }

    /// The pids the scripts wrote that still run; they are killed so a failure leaves nothing.
    fn survivors(dir: &Path) -> Vec<String> {
        thread::sleep(Duration::from_millis(300));
        std::fs::read_dir(dir)
            .expect("dir")
            .filter_map(|f| std::fs::read_to_string(f.expect("entry").path()).ok())
            .map(|pid| pid.trim().to_owned())
            .filter(|pid| !pid.is_empty() && signal(pid, "-0"))
            .inspect(|pid| {
                signal(pid, "-KILL");
            })
            .collect()
    }

    #[test]
    fn stop_answers_true_only_when_a_start_at_the_same_moment_left_no_agent() {
        let dir = std::env::temp_dir().join(format!("lucid-acp-race-{}", std::process::id()));
        std::fs::create_dir(&dir).expect("temp dir");
        let mut unconfirmed = 0;
        rounds(|n| {
            let file = dir.join(n.to_string());
            let script = format!("echo $$ >'{}'; exec sleep 60", file.display());
            let acp = AcpClient::new(sh(&script), Handlers::default(), None);
            together(
                n * 7,
                || acp.start(),
                || unconfirmed += usize::from(!acp.stop()),
            );
            assert_eq!(acp.pid(), None, "round {n}");
        });
        let left = survivors(&dir);
        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert_eq!(left, Vec::<String>::new(), "agents that outlived stop()");
        assert_eq!(unconfirmed, 0);
    }

    #[test]
    fn a_second_start_does_not_replace_the_running_agent() {
        let acp = AcpClient::new(sh("exec sleep 60"), Handlers::default(), None);
        acp.start();
        let first = acp.pid().expect("running");
        acp.start();
        let second = acp.pid().expect("running");
        assert!(acp.stop());
        let left = signal(&first.to_string(), "-KILL");
        assert_eq!((second, left), (first, false));
    }

    #[test]
    fn a_link_attached_to_a_client_with_a_child_is_refused_and_stop_ends_both() {
        let acp = AcpClient::new(sh("exec sleep 60"), Handlers::default(), None);
        acp.start();
        let child = acp.pid().expect("running").to_string();
        let link = Arc::new(Link::default());
        let taken = acp.attach_held(&held(&link));
        let stopped = acp.stop();
        let left = signal(&child, "-KILL");
        assert_eq!((taken, stopped, left), (false, true, false));
        assert_eq!(link.kills(), 1);
    }

    #[test]
    fn a_client_with_a_link_starts_no_child() {
        let file = std::env::temp_dir().join(format!("lucid-acp-child-{}", std::process::id()));
        let script = format!("echo $$ >'{}'; exec sleep 60", file.display());
        let acp = AcpClient::new(sh(&script), Handlers::default(), None);
        assert!(acp.attach_held(&held(&Arc::new(Link::default()))));
        acp.start();
        thread::sleep(Duration::from_millis(300));
        let started = std::fs::read_to_string(&file);
        let _ = std::fs::remove_file(&file);
        if let Ok(pid) = &started {
            signal(pid.trim(), "-KILL");
        }
        assert!(started.is_err(), "started a second agent");
    }

    #[test]
    fn a_sandbox_release_runs_once_when_the_client_was_stopped_during_contain() {
        let ran = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&ran);
        let acp = AcpClient::new(sh("exec sleep 60"), Handlers::default(), None);
        acp.start_contained(|_| {
            assert!(acp.stop());
            Ok::<_, ()>(ContainedSpawn {
                cmd: "/bin/sh".into(),
                args: vec!["-c".into(), "exec sleep 60".into()],
                env: vec![],
                release: Some(Box::new(move || {
                    count.fetch_add(1, SeqCst);
                })),
            })
        })
        .expect("contained");
        assert_eq!((ran.load(SeqCst), acp.pid()), (1, None));
    }

    #[test]
    fn a_panicking_on_exit_does_not_make_a_later_stop_hang() {
        let acp = AcpClient::new(
            sh("exec sleep 60"),
            Handlers {
                on_exit: Box::new(|_| panic!("a handler that panics")),
                ..Handlers::default()
            },
            None,
        );
        acp.start();
        let first = acp.clone();
        assert_eq!(soon(move || first.stop()), None);
        assert_eq!(soon(move || acp.stop()), Some(true));
    }
}

#[test]
fn a_wait_with_clocks_looks_when_it_said_and_a_reply_ends_it_at_once() {
    let link = Arc::new(Link::default());
    let acp = client(Handlers::default());
    assert!(acp.attach_held(&held(&link)));
    let pending = acp.request("m", None, RequestOpts::default());
    let mut looks = 0;
    let started = Instant::now();
    let reply = pending.wait_looking(|| {
        looks += 1;
        if looks < 3 {
            return Duration::from_millis(60);
        }
        let link = Arc::clone(&link);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            let text = "{\"id\":1,\"result\":\"s1\"}\n";
            link.sink().stdout(text.as_bytes(), len(text));
        });
        Duration::from_hours(1)
    });
    assert_eq!(reply, Ok(json!("s1")));
    assert_eq!(looks, 3);
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(180) && took < SOON,
        "{took:?}"
    );
}
