// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/acp.test.ts` and of the "a held connection the holder drops" cases of
//! `desktop/lane_holder.test.ts`, plus characterization of the rest of `desktop/acp.ts`. The agent
//! is a `/bin/sh` script where TS used `bun -e`.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use lucid_models::acp::*;
#[cfg(unix)]
use serde_json::Value;
use serde_json::json;

#[cfg(unix)]
fn bounded(ms: u64) -> RequestOpts {
    RequestOpts {
        timeout: Some(Duration::from_millis(ms)),
        signal: None,
    }
}

fn until(what: &str, pred: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !pred() {
        assert!(Instant::now() < end, "not reached: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn line() -> String {
    format!("{}\n", json!({ "jsonrpc": "2.0", "method": "x" }))
}

/// A holder link that records what the client sent and hands out `next` when asked to reconnect.
struct FakeIo {
    offset: u64,
    sent: Mutex<Vec<String>>,
    trimmed: Mutex<Vec<u64>>,
    kept: Mutex<Vec<Duration>>,
    sink: Mutex<Option<HeldSink>>,
    detached: AtomicUsize,
    #[expect(
        clippy::type_complexity,
        reason = "one injected reconnect of a test double"
    )]
    next: Box<dyn Fn(u64) -> Result<Arc<dyn HeldIo>, String> + Send + Sync>,
}

impl FakeIo {
    fn new(
        offset: u64,
        next: impl Fn(u64) -> Result<Arc<dyn HeldIo>, String> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            offset,
            sent: Mutex::default(),
            trimmed: Mutex::default(),
            kept: Mutex::default(),
            sink: Mutex::default(),
            detached: AtomicUsize::new(0),
            next: Box::new(next),
        })
    }

    fn sink(&self) -> HeldSink {
        self.sink.lock().expect("sink").clone().expect("resumed")
    }

    fn sent(&self) -> Vec<String> {
        self.sent.lock().expect("sent").clone()
    }

    fn resumed(&self) -> bool {
        self.sink.lock().expect("sink").is_some()
    }
}

impl HeldIo for FakeIo {
    fn child_pid(&self) -> u32 {
        1
    }
    fn offset(&self) -> u64 {
        self.offset
    }
    fn resume(&self, sink: HeldSink) {
        *self.sink.lock().expect("sink") = Some(sink);
    }
    fn write(&self, data: &str) -> bool {
        self.sent.lock().expect("sent").push(data.to_owned());
        true
    }
    fn trim(&self, offset: u64) -> bool {
        self.trimmed.lock().expect("trimmed").push(offset);
        true
    }
    fn keep_for(&self, keep: Duration) -> bool {
        self.kept.lock().expect("kept").push(keep);
        true
    }
    fn send_kill(&self) {}
    fn confirm_kill(&self) -> bool {
        true
    }
    fn detach(&self) {
        self.detached.fetch_add(1, Ordering::SeqCst);
    }
    fn reconnect(&self, from: u64) -> Result<Arc<dyn HeldIo>, String> {
        (self.next)(from)
    }
}

/// A client that was never started, counting its exits.
fn idle_client() -> (AcpClient, Arc<AtomicUsize>) {
    let exits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&exits);
    let handlers = Handlers {
        on_exit: Box::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        }),
        ..Handlers::default()
    };
    let spawn = AcpSpawn::new("x", vec![], ".");
    (AcpClient::new(spawn, handlers, None), exits)
}

fn held(io: &Arc<FakeIo>) -> Arc<dyn HeldIo> {
    let io: Arc<FakeIo> = Arc::clone(io);
    io
}

#[test]
fn ts_acp_the_client_attaches_again_from_the_last_handled_line_and_sends_go_to_the_new_link() {
    let (client, exits) = idle_client();
    let handled = u64::try_from(line().len()).expect("len");
    let second = FakeIo::new(handled, |_| Err("not again".into()));
    let (open, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let first = {
        let (second, asked) = (held(&second), Arc::clone(&asked));
        FakeIo::new(0, move |from| {
            asked.lock().expect("asked").push(from);
            gate.lock().expect("gate").recv().expect("opened");
            Ok(Arc::clone(&second))
        })
    };
    assert!(client.attach_held(&held(&first)));
    first
        .sink()
        .stdout(format!("{}{{\"partial", line()).as_bytes(), handled + 9);
    first.sink().closed();
    client.notify("session/cancel", Some(json!({ "sessionId": "s" })));
    assert_eq!(first.sent(), Vec::<String>::new());
    open.send(()).expect("open");
    until("the queued notification", || second.sent().len() == 1);
    assert_eq!(*asked.lock().expect("asked"), [handled]);
    assert!(second.sent()[0].contains("session/cancel"));
    assert_eq!(client.consumed_offset(), handled);
    assert_eq!((client.is_dead(), exits.load(Ordering::SeqCst)), (false, 0));
}

#[test]
fn ts_acp_a_failed_reconnect_or_a_second_close_with_nothing_handled_ends_the_client() {
    let (failing, exits) = idle_client();
    let lost = FakeIo::new(0, |_| Err("the holder is gone".into()));
    assert!(failing.attach_held(&held(&lost)));
    lost.sink().closed();
    until("the client to end", || failing.is_dead());
    assert_eq!(exits.load(Ordering::SeqCst), 1);

    let (looping, ended) = idle_client();
    let again = FakeIo::new(0, |_| Err("never asked".into()));
    let first = {
        let again = held(&again);
        FakeIo::new(0, move |_| Ok(Arc::clone(&again)))
    };
    assert!(looping.attach_held(&held(&first)));
    first.sink().closed();
    until("the new link to be wired", || again.resumed());
    again.sink().closed();
    until("the client to end", || looping.is_dead());
    assert_eq!(ended.load(Ordering::SeqCst), 1);
}

#[test]
fn acp_a_held_agent_is_adopted_trimmed_kept_and_let_go() {
    let (client, exits) = idle_client();
    let io = FakeIo::new(100, |_| Err("no".into()));
    assert!(client.attach_held(&held(&io)));
    assert_eq!((client.pid(), client.is_held()), (Some(1), true));
    let turn = client.adopt(7);
    assert_eq!(client.last_request_id(), 7);
    client.reserve_ids(3);
    assert_eq!(client.last_request_id(), 7);
    let reply = "{\"id\":7,\"result\":{\"stopReason\":\"end_turn\"}}\n";
    let partial = "{\"half";
    let end = 100 + u64::try_from(reply.len() + partial.len()).expect("len");
    io.sink()
        .stdout(format!("{reply}{partial}").as_bytes(), end);
    assert_eq!(turn.wait().expect("adopted")["stopReason"], "end_turn");
    let handled = 100 + u64::try_from(reply.len()).expect("len");
    client.hold_for(Duration::from_secs(60), Trim::Handled);
    client.hold_for(Duration::from_secs(5), Trim::Keep);
    assert_eq!(*io.trimmed.lock().expect("trimmed"), [handled]);
    assert_eq!(
        *io.kept.lock().expect("kept"),
        [Duration::from_secs(60), Duration::from_secs(5)]
    );
    let waiting = client.request("session/prompt", None, RequestOpts::default());
    assert!(io.sent()[0].contains("\"id\":8"), "{:?}", io.sent());
    client.detach();
    let error = waiting.wait().expect_err("detached");
    assert!(error.to_string().contains("detached"), "{error}");
    assert_eq!(io.detached.load(Ordering::SeqCst), 1);
    assert_eq!(
        exits.load(Ordering::SeqCst),
        0,
        "nobody is told the agent ended"
    );
}

#[test]
fn acp_a_held_exit_reports_the_code_and_the_last_stderr_line() {
    let (client, exits) = idle_client();
    let io = FakeIo::new(0, |_| Err("no".into()));
    assert!(client.attach_held(&held(&io)));
    let waiting = client.request("initialize", None, RequestOpts::default());
    io.sink().stderr(b"first\nbo");
    io.sink().stderr(b"om\n\n");
    io.sink().exit(2);
    assert_eq!(
        waiting.wait().expect_err("exited").to_string(),
        "acp: agent process exited (code 2) - last stderr: boom"
    );
    assert_eq!(exits.load(Ordering::SeqCst), 1);
    assert_eq!(client.pid(), None);
    assert!(client.stop());
}

#[test]
fn ts_acp_rpc_error_turns_code_message_data_into_a_readable_error() {
    let e = rpc_error(
        &json!({ "code": -32603, "message": "Internal error", "data": { "details": "403 Request not allowed" } }),
    );
    assert!(!e.to_string().contains("[object Object]"));
    for part in ["Internal error", "403 Request not allowed", "code -32603"] {
        assert!(e.message.contains(part), "{}", e.message);
    }
    assert_eq!(e.code, Some(json!(-32603)));
    assert_eq!(
        rpc_error(&json!({ "code": 1, "message": "boom", "data": "boom" })).message,
        "boom (code 1)"
    );
    assert_eq!(rpc_error(&json!({})).message, "agent returned an error");
    assert_eq!(rpc_error(&json!("plain")).message, "plain");
    let printed = format!("{e:?}");
    assert!(!printed.contains("403"), "{printed}");
}

#[test]
fn acp_log_path_is_the_named_file_else_under_home() {
    let home = std::path::Path::new("/home/n");
    assert_eq!(
        acp_log_path(Some(" /t/a.log "), home),
        std::path::Path::new("/t/a.log")
    );
    let default = home.join(".omp").join("lucid-acp.log");
    assert_eq!(acp_log_path(None, home), default);
    assert_eq!(acp_log_path(Some("  "), home), default);
}

#[cfg(unix)]
mod process {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    /// Answers every request with `{ok:true}`.
    const ECHO: &str = r#"while IFS= read -r l; do
  id=$(printf %s "$l" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  m=$(printf %s "$l" | sed -n 's/.*"method":"\([^"]*\)".*/\1/p')
  [ -n "$id" ] && printf '{"jsonrpc":"2.0","id":%s,"result":{"ok":true,"method":"%s"}}\n' "$id" "$m"
done"#;
    /// Accepts the request and never replies: a spawned but mute omp.
    const MUTE: &str = "exec sleep 60";
    /// Dies the moment it receives anything.
    const DIES: &str = "read -r l; exit 7";

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "lucid-acp-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            fs::create_dir(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sh(script: &str) -> AcpSpawn {
        AcpSpawn::new(
            "/bin/sh",
            vec!["-c".into(), script.into()],
            std::env::temp_dir(),
        )
    }

    fn start_with(script: &str, handlers: Handlers) -> AcpClient {
        let client = AcpClient::new(sh(script), handlers, None);
        client.start();
        client
    }

    fn start(script: &str) -> AcpClient {
        start_with(script, Handlers::default())
    }

    fn call(client: &AcpClient, method: &str) -> Result<Value, AcpError> {
        client.request(method, None, bounded(10_000)).wait()
    }

    fn fails(client: &AcpClient, method: &str) -> String {
        call(client, method).expect_err(method).to_string()
    }

    #[test]
    fn ts_acp_happy_path_still_resolves_with_the_agents_result() {
        let acp = start(ECHO);
        let r = acp
            .request(
                "initialize",
                Some(json!({ "protocolVersion": 1 })),
                bounded(10_000),
            )
            .wait()
            .expect("reply");
        assert_eq!(r, json!({ "ok": true, "method": "initialize" }));
        assert!(acp.stop());
    }

    #[test]
    fn ts_acp_a_mute_child_rejects_on_the_timeout_instead_of_hanging_forever() {
        let acp = start(MUTE);
        let error = acp
            .request("initialize", None, bounded(250))
            .wait()
            .expect_err("mute");
        assert_eq!(error.to_string(), "acp: initialize timed out after 250ms");
        assert!(acp.stop());
    }

    #[test]
    fn ts_acp_a_child_that_exits_mid_request_rejects_every_in_flight_request() {
        let acp = start(DIES);
        let a = acp.request("initialize", None, RequestOpts::default());
        let b = acp.request("session/new", None, RequestOpts::default());
        for pending in [a, b] {
            let error = pending.wait().expect_err("exited").to_string();
            assert!(error.contains("exited (code 7)"), "{error}");
        }
        assert!(acp.is_dead());
    }

    #[test]
    fn ts_acp_a_request_after_the_child_is_gone_rejects_immediately() {
        let acp = start(DIES);
        assert!(fails(&acp, "initialize").contains("exited"));
        assert!(fails(&acp, "session/new").contains("exited"));
    }

    #[test]
    fn ts_acp_an_unspawnable_binary_rejects_and_the_owner_is_told_once() {
        let exits = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&exits);
        let handlers = Handlers {
            on_exit: Box::new(move |code| seen.lock().expect("exits").push(code)),
            ..Handlers::default()
        };
        let spawn = AcpSpawn::new(
            "lucid-no-such-binary-xyz",
            vec!["acp".into()],
            std::env::temp_dir(),
        );
        let acp = AcpClient::new(spawn, handlers, None);
        acp.start();
        assert!(fails(&acp, "initialize").contains("failed to start"));
        assert_eq!(*exits.lock().expect("exits"), [None]);
    }

    #[test]
    fn ts_acp_an_aborted_signal_rejects_the_in_flight_request() {
        let acp = start(MUTE);
        let signal = AbortSignal::new();
        let opts = RequestOpts {
            timeout: None,
            signal: Some(signal.clone()),
        };
        let pending = acp.request("session/prompt", Some(json!({})), opts);
        let aborter = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            signal.abort();
        });
        let error = pending.wait().expect_err("canceled");
        assert_eq!(error.to_string(), "acp: session/prompt canceled");
        aborter.join().expect("aborter");
        assert!(acp.stop());
    }

    #[test]
    fn ts_acp_an_already_aborted_signal_rejects_without_sending_anything() {
        let dir = Dir::new();
        let got = dir.0.join("in");
        let acp = start(&format!(
            "while IFS= read -r l; do printf '%s\\n' \"$l\" >>'{}'; done",
            got.display()
        ));
        let signal = AbortSignal::new();
        signal.abort();
        let opts = RequestOpts {
            timeout: None,
            signal: Some(signal),
        };
        let error = acp
            .request("session/prompt", None, opts)
            .wait()
            .expect_err("canceled");
        assert_eq!(error.to_string(), "acp: session/prompt canceled");
        acp.notify("after", None);
        let read = || fs::read_to_string(&got).unwrap_or_default();
        until("the later message", || read().ends_with('\n'));
        assert_eq!(read(), "{\"jsonrpc\":\"2.0\",\"method\":\"after\"}\n");
        assert!(acp.stop());
    }

    #[test]
    fn ts_acp_stop_settles_anything_still_waiting() {
        let acp = start(MUTE);
        let pending = acp.request("initialize", None, RequestOpts::default());
        assert!(acp.stop());
        assert!(
            pending
                .wait()
                .expect_err("stopped")
                .to_string()
                .contains("stopped")
        );
        assert!(acp.stop(), "idempotent");
        acp.start();
        assert_eq!(acp.pid(), None, "a stopped client stays stopped");
    }

    #[test]
    fn acp_a_client_that_was_not_started_refuses_and_drops_notifications() {
        let acp = AcpClient::new(sh(ECHO), Handlers::default(), None);
        acp.notify("x", None);
        assert_eq!(call(&acp, "initialize"), Err(AcpError::NotStarted));
        assert_eq!((acp.pid(), acp.last_request_id()), (None, 0));
        assert!(acp.stop());
    }

    #[test]
    fn acp_a_child_that_ignores_sigterm_is_killed_and_the_stop_confirmed() {
        let (tell, ready) = mpsc::channel();
        let handlers = Handlers {
            on_stderr: Box::new(move |_| {
                let _ = tell.send(());
            }),
            ..Handlers::default()
        };
        // The trap is set once the shell speaks; `sleep` inherits the ignored signal.
        let acp = start_with("trap '' TERM; echo ready >&2; exec sleep 60", handlers);
        let pid = acp.pid().expect("running");
        ready
            .recv_timeout(Duration::from_secs(10))
            .expect("the trap is set");
        let began = Instant::now();
        assert!(acp.stop());
        assert!(
            began.elapsed() >= Duration::from_secs(5),
            "SIGTERM was not ignored, so SIGKILL was never tried"
        );
        assert!(!std::path::Path::new(&format!("/proc/{pid}/exe")).exists());
    }

    #[test]
    fn acp_stop_from_on_exit_neither_deadlocks_nor_claims_success_early() {
        let slot: Arc<Mutex<Option<AcpClient>>> = Arc::default();
        let inner_answer = Arc::new(Mutex::new(None));
        let (client, answer) = (Arc::clone(&slot), Arc::clone(&inner_answer));
        let handlers = Handlers {
            on_exit: Box::new(move |_| {
                let client = client.lock().expect("slot").clone().expect("set");
                *answer.lock().expect("answer") = Some(client.stop());
            }),
            ..Handlers::default()
        };
        let acp = start_with(MUTE, handlers);
        *slot.lock().expect("slot") = Some(acp.clone());
        assert!(acp.stop());
        assert_eq!(*inner_answer.lock().expect("answer"), Some(false));
    }

    #[test]
    fn acp_a_tool_process_holding_the_pipes_does_not_delay_the_end() {
        // The background process holds the pipes far longer than the limit below.
        let acp = start("read -r l; sleep 40 & exit 3");
        let began = Instant::now();
        assert!(fails(&acp, "initialize").contains("exited (code 3)"));
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn acp_the_exit_message_quotes_the_last_stderr_line_and_stderr_is_forwarded_and_logged() {
        let dir = Dir::new();
        let log = dir.0.join("acp.log");
        let seen = Arc::new(Mutex::new(String::new()));
        let into = Arc::clone(&seen);
        let handlers = Handlers {
            on_stderr: Box::new(move |s| into.lock().expect("seen").push_str(s)),
            ..Handlers::default()
        };
        let script = "read -r l; printf 'warming\\nboom: no auth  \\n\\n' >&2; exit 1";
        let acp = AcpClient::new(sh(script), handlers, Some(log.clone()));
        acp.start();
        assert_eq!(
            fails(&acp, "initialize"),
            "acp: agent process exited (code 1) - last stderr: boom: no auth"
        );
        assert!(seen.lock().expect("seen").contains("boom: no auth"));
        let text = fs::read_to_string(&log).expect("log");
        assert!(text.contains("[acp spawn "), "{text}");
        assert!(text.contains("cmd=/bin/sh cwd="), "{text}");
        assert!(text.contains("boom: no auth"), "{text}");
    }

    #[test]
    fn acp_the_log_keeps_the_newest_bytes_past_its_bound() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = Dir::new();
        let log = dir.0.join("acp.log");
        fs::write(&log, "o".repeat(520 * 1024)).expect("seed");
        let acp = AcpClient::new(
            sh("echo newest >&2"),
            Handlers::default(),
            Some(log.clone()),
        );
        acp.start();
        until("the exit", || acp.is_dead());
        let text = fs::read_to_string(&log).expect("log");
        assert!(text.len() <= 256 * 1024 + 64, "{}", text.len());
        assert!(text.ends_with("newest\n"));

        let fresh = dir.0.join("new.log");
        let acp = AcpClient::new(sh("true"), Handlers::default(), Some(fresh.clone()));
        acp.start();
        let mode = fs::metadata(&fresh).expect("log").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    /// Sends one request of its own, then writes our reply to `file`.
    fn asks(file: &std::path::Path) -> String {
        format!(
            "printf '{{\"jsonrpc\":\"2.0\",\"id\":\"p1\",\"method\":\"session/request_permission\",\"params\":{{\"n\":1}}}}\\n'
IFS= read -r l; printf '%s' \"$l\" >'{0}.tmp'; mv '{0}.tmp' '{0}'; exec sleep 60",
            file.display()
        )
    }

    type OnRequest = Box<dyn Fn(&str, &Value, Responder) + Send + Sync>;

    fn reply_of(on_request: Option<OnRequest>) -> (Value, usize) {
        let dir = Dir::new();
        let file = dir.0.join("reply");
        let answered = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&answered);
        let mut handlers = Handlers {
            on_answered: Box::new(move |id| {
                assert_eq!(id, "p1", "answered id");
                count.fetch_add(1, Ordering::SeqCst);
            }),
            ..Handlers::default()
        };
        if let Some(on_request) = on_request {
            handlers.on_request = on_request;
        }
        let acp = start_with(&asks(&file), handlers);
        until("our reply", || file.exists());
        let reply = serde_json::from_str(&fs::read_to_string(&file).expect("reply")).expect("json");
        until("on_answered", || answered.load(Ordering::SeqCst) == 1);
        assert!(acp.stop(), "stop");
        (reply, answered.load(Ordering::SeqCst))
    }

    #[test]
    fn acp_an_agent_request_is_answered_with_the_handlers_result() {
        let (reply, answered) = reply_of(Some(Box::new(|method, params, responder| {
            assert_eq!(method, "session/request_permission");
            assert_eq!(params["n"], 1);
            thread::spawn(move || responder.respond(json!({ "outcome": "cancelled" })));
        })));
        assert_eq!(
            reply,
            json!({ "jsonrpc": "2.0", "id": "p1", "result": { "outcome": "cancelled" } })
        );
        assert_eq!(answered, 1);
    }

    #[test]
    fn acp_a_request_nobody_answers_is_refused_never_approved() {
        for handler in [
            None,
            Some({
                let drops: OnRequest = Box::new(|_, _, responder| drop(responder));
                drops
            }),
            Some({
                let fails: OnRequest = Box::new(|_, _, responder| responder.fail("no"));
                fails
            }),
        ] {
            let (reply, _) = reply_of(handler);
            assert_eq!(reply["error"]["code"], -32000, "{reply}");
            assert_eq!(reply.get("result"), None, "{reply}");
        }
    }

    #[test]
    fn acp_a_replayed_request_the_previous_engine_answered_is_skipped() {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let skipped = Arc::new(AtomicUsize::new(0));
        let saw = Arc::clone(&skipped);
        let handlers = Handlers {
            on_request: Box::new(move |_, _, r| {
                count.fetch_add(1, Ordering::SeqCst);
                r.respond(Value::Null);
            }),
            skip_request: Box::new(move |id| {
                saw.fetch_add(1, Ordering::SeqCst);
                id == 4
            }),
            ..Handlers::default()
        };
        let acp = start_with(
            "printf '{\"id\":4,\"method\":\"m\"}\\n'; exec sleep 60",
            handlers,
        );
        until("the replayed request", || {
            skipped.load(Ordering::SeqCst) == 1
        });
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        assert!(acp.stop());
    }

    #[test]
    fn acp_messages_arrive_whole_and_in_order_before_the_reply_that_follows_them() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let into = Arc::clone(&seen);
        let handlers = Handlers {
            on_notify: Box::new(move |method, params| {
                into.lock()
                    .expect("seen")
                    .push((method.to_owned(), params.clone()));
            }),
            ..Handlers::default()
        };
        // Junk, a character split across two writes, half an emoji, then the reply.
        let script = r#"read -r l
printf '\n  \nnot json\n{half\n[1]\nnull\n{"method":"a","params":"\303'
sleep 0.2
printf '\251"}\n{"method":"b","params":"\\ud83d"}\n'
printf '{"id":1,"error":null,"result":{"n":1}}\n'
exec sleep 60"#;
        let acp = start_with(script, handlers);
        assert_eq!(call(&acp, "m").expect("reply"), json!({ "n": 1 }));
        assert_eq!(
            *seen.lock().expect("seen"),
            [
                ("a".to_owned(), json!("é")),
                ("b".to_owned(), json!("\u{fffd}"))
            ]
        );
        assert!(acp.stop());
    }

    #[test]
    fn acp_an_error_reply_rejects_with_the_agents_words() {
        let acp = start(
            "read -r l; printf '{\"id\":1,\"error\":{\"code\":-32603,\"message\":\"Internal error\",\"data\":\"403\"}}\\n'; exec sleep 60",
        );
        assert_eq!(fails(&acp, "m"), "Internal error: 403 (code -32603)");
        assert!(acp.stop());
    }

    #[test]
    fn acp_a_line_over_the_bound_ends_the_agent() {
        let acp = start("read -r l; head -c 70000000 /dev/zero | tr '\\0' a; exec sleep 60");
        let error = acp
            .request("m", None, bounded(60_000))
            .wait()
            .expect_err("too long")
            .to_string();
        assert_eq!(error, "acp: the agent sent a message over 64 MiB");
        assert!(acp.stop());
    }

    #[test]
    fn acp_an_agent_that_never_reads_cannot_block_the_caller() {
        let acp = start(MUTE);
        let big = "x".repeat(1024 * 1024);
        let began = Instant::now();
        let pending = acp.request("m", Some(json!(big)), bounded(100));
        assert!(pending.wait().is_err());
        assert!(began.elapsed() < Duration::from_secs(30));
        for _ in 0..80 {
            acp.notify("m", Some(json!(big)));
        }
        until("the backlog to end the client", || acp.is_dead());
        assert!(acp.stop());
    }

    #[test]
    fn acp_the_child_gets_the_overlay_on_top_of_the_environment_and_debug_hides_values() {
        let mut spawn = sh(
            "read -r l; printf '{\"id\":1,\"result\":\"%s:%s\"}\\n' \"$LUCID_T\" \"${HOME:+home}\"; exec sleep 60",
        );
        spawn.env = vec![("LUCID_T".into(), "secret-value".into())];
        let printed = format!("{spawn:?}");
        assert!(
            printed.contains("LUCID_T") && !printed.contains("secret-value"),
            "{printed}"
        );
        let acp = AcpClient::new(spawn, Handlers::default(), None);
        acp.start();
        assert_eq!(call(&acp, "m").expect("reply"), "secret-value:home");
        assert!(acp.stop());
    }

    #[test]
    fn acp_a_contained_spawn_runs_what_the_sandbox_returns_and_releases_once_started() {
        let released = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&released);
        let spawn = AcpSpawn::new("/no/such/agent", vec![], std::env::temp_dir());
        let acp = AcpClient::new(spawn, Handlers::default(), None);
        acp.start_contained(|asked| {
            assert_eq!(asked.cmd, "/no/such/agent");
            Ok::<_, String>(ContainedSpawn {
                cmd: "/bin/sh".into(),
                args: vec!["-c".into(), ECHO.into()],
                env: vec![],
                release: Some(Box::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                })),
            })
        })
        .expect("contained");
        assert_eq!(released.load(Ordering::SeqCst), 0, "nothing printed yet");
        call(&acp, "m").expect("reply");
        call(&acp, "m").expect("reply");
        assert!(acp.stop());
        assert_eq!(released.load(Ordering::SeqCst), 1);
        let refused = AcpClient::new(sh(ECHO), Handlers::default(), None);
        assert_eq!(
            refused.start_contained(|_| Err("no sandbox")),
            Err("no sandbox")
        );
        assert_eq!(refused.pid(), None);
    }
}
