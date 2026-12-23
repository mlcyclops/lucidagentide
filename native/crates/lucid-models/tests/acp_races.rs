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

/// A holder link that records what was asked of it.
#[derive(Default)]
struct Link {
    offset: u64,
    next: Option<Arc<Link>>,
    sink: Mutex<Option<HeldSink>>,
    sent: Mutex<Vec<String>>,
    killed: AtomicUsize,
    detached: AtomicBool,
    /// A write that began after the link was let go.
    late: AtomicBool,
}

impl Link {
    fn sink(&self) -> HeldSink {
        self.sink.lock().expect("sink").clone().expect("resumed")
    }

    fn resumed(&self) -> bool {
        self.sink.lock().expect("sink").is_some()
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
        *self.sink.lock().expect("sink") = Some(sink);
    }
    fn write(&self, data: &str) {
        self.late.fetch_or(self.detached.load(SeqCst), SeqCst);
        self.sent.lock().expect("sent").push(data.to_owned());
    }
    fn trim(&self, _: u64) {}
    fn keep_for(&self, _: Duration) {}
    fn send_kill(&self) {
        self.killed.fetch_add(1, SeqCst);
    }
    fn confirm_kill(&self) -> bool {
        self.killed.load(SeqCst) > 0
    }
    fn detach(&self) {
        self.detached.store(true, SeqCst);
    }
    fn reconnect(&self, _: u64) -> Result<Arc<dyn HeldIo>, String> {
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
    acp.attach_held(&held(&link));
    let first = acp.clone();
    assert!(thread::spawn(move || first.stop()).join().is_err());
    assert_eq!(seen.load(SeqCst), 1, "kills sent when on_exit ran");
    let (tell, answer) = mpsc::channel();
    thread::spawn(move || tell.send(acp.stop()));
    assert_eq!(
        answer.recv_timeout(Duration::from_secs(5)),
        Ok(true),
        "a later stop() still answers"
    );
}

#[test]
fn an_agent_launched_under_a_holder_while_the_client_was_stopped_is_ended() {
    let link = Arc::new(Link::default());
    let acp = client(Handlers::default());
    acp.start_held(|_, _| {
        assert!(acp.stop());
        Ok::<_, ()>(held(&link))
    })
    .expect("launched");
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
            || acp.attach_held(&io),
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
    acp.attach_held(&held(&lost));
    lost.sink().exit(1);
    let link = Arc::new(Link::default());
    acp.attach_held(&held(&link));
    assert!(link.detached.load(SeqCst) && !link.resumed());
    assert_eq!(link.killed.load(SeqCst), 0);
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
        acp.attach_held(&held(&first));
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
        acp.attach_held(&held(&first));
        first
            .sink()
            .stdout(format!("{whole}{{\"part").as_bytes(), len(whole) + 6);
        first.sink().closed();
        while !second.resumed() {
            assert_eq!(acp.consumed_offset(), len(whole), "round {n}");
        }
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
    acp.attach_held(&held(&link));
    let text = "{\"method\":\"x\"}\n";
    let sink = link.sink();
    let reader = thread::spawn(move || sink.stdout(text.as_bytes(), len(text)));
    inside.recv().expect("the handler runs");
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
        acp.attach_held(&held(&link));
        let text = "{\"id\":\"p\",\"method\":\"ask\"}\n";
        link.sink().stdout(text.as_bytes(), len(text));
        let responder = asked.recv().expect("responder");
        together(n, || responder.respond(json!(1)), || acp.detach());
        assert!(!link.late.load(SeqCst), "written after detach, round {n}");
        let sent = link.sent.lock().expect("sent").len();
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
        acp.attach_held(&held(&link));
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
    acp.attach_held(&held(&link));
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
    let deep = |depth: usize| {
        let value = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        let link = Arc::new(Link::default());
        let acp = client(Handlers::default());
        acp.attach_held(&held(&link));
        let opts = RequestOpts {
            timeout: Some(Duration::from_millis(500)),
            signal: None,
        };
        let pending = acp.request("m", None, opts);
        let text = format!("{{\"id\":1,\"result\":{value}}}\n");
        link.sink().stdout(text.as_bytes(), len(&text));
        pending.wait().map_err(|e| e.to_string())
    };
    assert!(deep(100).is_ok());
    assert_eq!(
        deep(200),
        Err("acp: the agent sent a message nested too deep to read".into())
    );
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
        assert!(thread::spawn(move || first.stop()).join().is_err());
        let (tell, answer) = mpsc::channel();
        thread::spawn(move || tell.send(acp.stop()));
        assert_eq!(answer.recv_timeout(Duration::from_secs(8)), Ok(true));
    }
}
