// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One started sidecar process and the lines of its protocol.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Map, Value};

use super::client::{CANCEL_STEP, ScanUnavailable};
use super::start::SpawnSpec;
use crate::jsnode::js_trim;

/// How many lines of the sidecar wait to be looked at before the reading waits as well.
const LINES_WAITING: usize = 16;

/// The findings, not yet read, and the version of a well-formed answer.
pub(super) struct Reply {
    pub(super) findings: Vec<Value>,
    pub(super) scanner_version: String,
}

/// How one request to a running sidecar ended.
pub(super) enum Outcome {
    Answered(Result<Reply, ScanUnavailable>),
    TimedOut,
    /// The wait was given up; the sidecar goes on.
    Cancelled,
    /// The sidecar is gone, and why.
    Ended(String),
}

#[derive(Serialize)]
struct Request<'a> {
    id: &'a str,
    text: &'a str,
    policy: Map<String, Value>,
}

/// One started sidecar. Its pipes are served by two threads, so that a sidecar that reads or writes nothing
/// holds up no caller past its time.
pub(super) struct Sidecar {
    child: Child,
    /// To the thread that writes stdin, which closes when this is dropped.
    requests: Sender<Vec<u8>>,
    /// The whole lines of stdout; closed when the output ends.
    lines: Receiver<String>,
    /// When the output ended.
    ended: Arc<OnceLock<Instant>>,
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        // Nobody is left to tell about a failure; a killed child is gone at once.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Sidecar {
    pub(super) fn spawn(spec: &SpawnSpec, max_line: u64) -> std::io::Result<Self> {
        let mut command = Command::new(&spec.cmd);
        command
            .args(spec.args)
            .current_dir(&spec.cwd)
            .env_clear()
            .envs(&spec.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // CREATE_NO_WINDOW.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            unreachable!("both pipes were asked for");
        };
        let ended = Arc::new(OnceLock::new());
        let pipes = write_requests(stdin).and_then(|requests| {
            let lines = read_lines(stdout, max_line, Arc::clone(&ended))?;
            Ok((requests, lines))
        });
        match pipes {
            Ok((requests, lines)) => Ok(Self {
                child,
                requests,
                lines,
                ended,
            }),
            Err(e) => {
                // As in `drop`: there is no sidecar without both threads.
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }

    pub(super) fn pid(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// When the output ended, once it has.
    pub(super) fn ended(&self) -> Option<Instant> {
        self.ended.get().copied()
    }

    /// Sends one request and reads lines until one answers it, the sidecar ends, the time is up, or `cancel`
    /// is set.
    pub(super) fn ask(
        &mut self,
        id: &str,
        text: &str,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Outcome {
        let Some(deadline) = Instant::now().checked_add(timeout) else {
            return Outcome::TimedOut;
        };
        let request = Request {
            id,
            text,
            policy: Map::new(),
        };
        let mut line = serde_json::to_vec(&request).expect("strings serialize");
        line.push(b'\n');
        // A sidecar that is gone takes no request. Its exit is the reason, read below.
        let _ = self.requests.send(line);
        loop {
            // Asked before each line: `recv_timeout` hands out a line that waits even when no time is left.
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Outcome::TimedOut;
            }
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Outcome::Cancelled;
            }
            let step = cancel.map_or(left, |_| left.min(CANCEL_STEP));
            match self.lines.recv_timeout(step) {
                Ok(line) => {
                    if let Some(reply) = settle(&line, id) {
                        return Outcome::Answered(reply);
                    }
                }
                // The time left is asked about above.
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        // The output ended without an answer: the reason is how the sidecar ended.
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Outcome::Ended(exited(status)),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => return Outcome::TimedOut,
                Err(e) => return Outcome::Ended(format!("spawn error: {e}")),
            }
        }
    }
}

fn write_requests(mut stdin: ChildStdin) -> std::io::Result<Sender<Vec<u8>>> {
    let (tx, rx) = channel::<Vec<u8>>();
    std::thread::Builder::new().spawn(move || {
        for request in rx {
            if stdin
                .write_all(&request)
                .and_then(|()| stdin.flush())
                .is_err()
            {
                return;
            }
        }
    })?;
    Ok(tx)
}

/// The sidecar's output, line by line. A line over `max_line` bytes and a last one without an end are
/// dropped.
fn read_lines(
    stdout: ChildStdout,
    max_line: u64,
    ended: Arc<OnceLock<Instant>>,
) -> std::io::Result<Receiver<String>> {
    let (tx, rx) = sync_channel(LINES_WAITING);
    std::thread::Builder::new().spawn(move || {
        let mut out = BufReader::new(stdout);
        let mut line = Vec::new();
        let mut too_long = false;
        loop {
            line.clear();
            match (&mut out).take(max_line).read_until(b'\n', &mut line) {
                Ok(n) if n > 0 => {}
                _ => break,
            }
            let whole = line.ends_with(b"\n");
            // The pieces of a line over the limit are dropped, up to and with its end.
            if !too_long
                && whole
                && tx
                    .send(String::from_utf8_lossy(&line).into_owned())
                    .is_err()
            {
                return;
            }
            too_long = !whole;
        }
        // Set before the channel closes, so whoever sees it closed finds the time.
        let _ = ended.set(Instant::now());
        drop(tx);
    })?;
    Ok(rx)
}

/// What one line of the sidecar means for the request `id`: `None` when it is not an answer to it (empty,
/// not JSON, not an object, no id, another id), so the wait goes on.
fn settle(line: &str, id: &str) -> Option<Result<Reply, ScanUnavailable>> {
    let Value::Object(mut reply) = serde_json::from_str(js_trim(line)).ok()? else {
        return None;
    };
    if reply.get("id")?.as_str()? != id {
        return None;
    }
    if let Some(error) = reply.get("error") {
        return Some(Err(ScanUnavailable::reply(format!(
            "scanner error: {}",
            js_string(error)
        ))));
    }
    let (Some(Value::Array(findings)), Some(Value::String(scanner_version))) =
        (reply.remove("findings"), reply.remove("scanner_version"))
    else {
        return Some(Err(ScanUnavailable::malformed()));
    };
    Some(Ok(Reply {
        findings,
        scanner_version,
    }))
}

/// JavaScript's `String(v)` of a JSON value.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .map(|i| {
                    if i.is_null() {
                        String::new()
                    } else {
                        js_string(i)
                    }
                })
                .collect();
            parts.join(",")
        }
        Value::Object(_) => "[object Object]".to_owned(),
        other => other.to_string(),
    }
}

/// `exited code=<code> signal=<name>`, as Node reports the end of a child.
pub(super) fn exited(status: ExitStatus) -> String {
    let code = status
        .code()
        .map_or_else(|| "null".to_owned(), |c| c.to_string());
    format!("exited code={code} signal={}", signal_name(status))
}

#[cfg(unix)]
fn signal_name(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt as _;
    // The numbers are this platform's: SIGBUS is 7 on Linux and 10 on macOS.
    const NAMES: [(libc::c_int, &str); 18] = [
        (libc::SIGHUP, "SIGHUP"),
        (libc::SIGINT, "SIGINT"),
        (libc::SIGQUIT, "SIGQUIT"),
        (libc::SIGILL, "SIGILL"),
        (libc::SIGTRAP, "SIGTRAP"),
        (libc::SIGABRT, "SIGABRT"),
        (libc::SIGBUS, "SIGBUS"),
        (libc::SIGFPE, "SIGFPE"),
        (libc::SIGKILL, "SIGKILL"),
        (libc::SIGUSR1, "SIGUSR1"),
        (libc::SIGSEGV, "SIGSEGV"),
        (libc::SIGUSR2, "SIGUSR2"),
        (libc::SIGPIPE, "SIGPIPE"),
        (libc::SIGALRM, "SIGALRM"),
        (libc::SIGTERM, "SIGTERM"),
        (libc::SIGXCPU, "SIGXCPU"),
        (libc::SIGXFSZ, "SIGXFSZ"),
        (libc::SIGSYS, "SIGSYS"),
    ];
    let Some(signal) = status.signal() else {
        return "null".to_owned();
    };
    NAMES
        .iter()
        .find(|(n, _)| *n == signal)
        .map_or_else(|| format!("SIG{signal}"), |(_, name)| (*name).to_owned())
}

#[cfg(not(unix))]
fn signal_name(_: ExitStatus) -> String {
    "null".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Why the line refuses request `s1`; `None` when it does not answer it or answers it well.
    fn refused(line: &str) -> Option<String> {
        settle(line, "s1")?.err().map(|e| e.to_string())
    }

    fn answers(line: &str) -> bool {
        matches!(settle(line, "s1"), Some(Ok(_)))
    }

    #[test]
    fn a_line_settles_the_request_only_when_it_answers_it() {
        for line in [
            "",
            "not json",
            "[1]",
            "7",
            "{\"id\":7}",
            "{\"id\":\"\"}",
            "{\"id\":null,\"error\":\"x\"}",
            "{\"id\":\"s2\",\"findings\":[],\"scanner_version\":\"1\"}",
        ] {
            assert!(settle(line, "s1").is_none(), "{line}");
        }
        assert!(answers(
            "  {\"id\":\"s1\",\"findings\":[],\"scanner_version\":\"1\"}\r\n"
        ));
        for line in [
            "{\"id\":\"s1\"}",
            "{\"id\":\"s1\",\"findings\":{},\"scanner_version\":\"1\"}",
            "{\"id\":\"s1\",\"findings\":[],\"scanner_version\":1}",
        ] {
            assert_eq!(
                refused(line).as_deref(),
                Some("malformed scan response"),
                "{line}"
            );
        }
    }

    #[test]
    fn a_line_is_trimmed_as_javascript_trims() {
        let good = "{\"id\":\"s1\",\"findings\":[],\"scanner_version\":\"1\"}";
        assert!(answers(&format!("\u{feff}{good}\u{2028}")));
        // U+0085 is not white space to JavaScript, so `JSON.parse` refuses the line: no answer.
        assert!(settle(&format!("\u{85}{good}"), "s1").is_none());
    }

    #[test]
    fn an_error_field_refuses_whatever_else_the_answer_holds() {
        let reason = |error: &str| {
            refused(&format!(
                "{{\"id\":\"s1\",\"findings\":[],\"scanner_version\":\"1\",\"error\":{error}}}"
            ))
        };
        for (error, said) in [
            ("\"boom\"", "boom"),
            ("null", "null"),
            ("false", "false"),
            ("3", "3"),
            ("{\"a\":1}", "[object Object]"),
            ("[1,null,\"a\",[2,3]]", "1,,a,2,3"),
        ] {
            assert_eq!(reason(error), Some(format!("scanner error: {said}")));
        }
    }
}
