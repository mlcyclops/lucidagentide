// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Starting the TypeScript engine on a private port, and starting it again when it ends.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use lucid_base::port_guard::HealthVerdict;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep};

use crate::health::{self, Asked, Identity};
use crate::log::{self, log};
use crate::old_engine::OldEngine;

/// Where the TypeScript engine is.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum EngineState {
    /// It takes requests.
    Up(Engine),
    /// It does not run or is still starting, for this reason. Nothing is sent to its port.
    Down(String),
}

/// An engine that takes requests.
#[derive(Debug, Clone)]
pub struct Engine {
    pub(crate) addr: SocketAddr,
    /// `None` for an engine that somebody else started.
    started: Option<Started>,
}

#[derive(Debug, Clone)]
struct Started {
    /// Asks the supervisor whether the engine still runs.
    asks: mpsc::Sender<oneshot::Sender<()>>,
    who: Identity,
}

impl Engine {
    /// An engine that somebody else started and looks after.
    pub fn attached(addr: SocketAddr) -> Self {
        Self {
            addr,
            started: None,
        }
    }

    /// An engine this program started and told `what`, and the end at which its supervisor answers for it.
    pub fn started(addr: SocketAddr, what: &HandOver) -> (Self, Lifeline) {
        let (asks, asked) = mpsc::channel(64);
        let started = Started {
            asks,
            who: what.identity(),
        };
        let engine = Self {
            addr,
            started: Some(started),
        };
        (engine, Lifeline(asked))
    }

    /// Whether the engine runs at this moment. Asked after a connection stands and before anything is sent: an engine
    /// that runs then holds its port, so the connection leads to it.
    pub(crate) async fn runs(&self) -> bool {
        let Some(started) = &self.started else {
            return true;
        };
        let (yes, answer) = oneshot::channel();
        // Both fail when the supervisor has let go of this engine.
        started.asks.send(yes).await.is_ok() && answer.await.is_ok()
    }

    /// Who has to be at the other end of a connection. Nobody in particular for an engine that somebody else started.
    pub(crate) fn identity(&self) -> Option<&Identity> {
        self.started.as_ref().map(|s| &s.who)
    }
}

/// The supervisor's end of the question whether an engine still runs. Dropping it says no, now and later.
#[derive(Debug)]
pub struct Lifeline(mpsc::Receiver<oneshot::Sender<()>>);

impl Lifeline {
    /// The next question. Sending on it means yes, dropping it no. `None` when no request can come any more.
    pub async fn asked(&mut self) -> Option<oneshot::Sender<()>> {
        self.0.recv().await
    }
}

/// How the TypeScript engine is started.
#[derive(Debug, Clone)]
pub struct EngineCommand {
    /// The program.
    pub program: OsString,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// Its process folder: where the engine is installed. The engine never gets the folder this program happens to
    /// run in.
    pub folder: PathBuf,
}

/// What the engine is told at its start and nobody else is.
#[derive(Clone)]
pub struct HandOver {
    /// The port the engine gives out and accepts in `Host`.
    pub public_port: u16,
    /// What the engine answers to a health question.
    pub nonce: String,
}

impl HandOver {
    fn identity(&self) -> Identity {
        Identity {
            public_port: self.public_port,
            nonce: self.nonce.as_str().into(),
        }
    }
}

/// Nothing of it is ever printed.
impl fmt::Debug for HandOver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandOver").finish_non_exhaustive()
    }
}

/// Starts `engine` and tells it what only it may know. The one place that does: when this becomes a line on the
/// engine's standard input, only this function changes.
///
/// Until then the environment carries it, as in the original.
fn hand_over(mut engine: Command, what: &HandOver) -> io::Result<Child> {
    engine
        .env("LUCID_PUBLIC_PORT", what.public_port.to_string())
        .env("LUCID_ENGINE_NONCE", &what.nonce)
        .stdin(Stdio::null())
        .spawn()
}

const FIRST_PAUSE: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
/// An engine that ran this long had started well; the next pause is the first one again.
const RAN_WELL: Duration = Duration::from_secs(60);
/// How long the engine may take to end when asked, before it is killed.
#[cfg(unix)]
const STOP_WAIT: Duration = Duration::from_secs(5);
/// How long a start waits for the end of an earlier engine on the same data folder. That one ends by itself soon after
/// the program that started it.
const OLD_ENGINE_WAIT: Duration = Duration::from_secs(10);
/// After this time a start without an end is worth a line in the log.
const LONG_START: Duration = Duration::from_secs(30);
/// The longest piece of the engine's output that is passed on at once.
const PIECE: u64 = 8 * 1024;
/// How often the engine looks whether this program still runs (`desktop/parent_watch.ts`; 2 s unless told otherwise).
const PARENT_WATCH_MS: &str = "250";

/// Runs the engine until `stop` resolves, then ends it. When it ends by itself it is started again, after a pause
/// that doubles from 0.5 s to 10 s. It never starts one while `old` says that another is in the way. `state` always
/// says where the engine is, or why it is not there.
pub async fn supervise(
    command: EngineCommand,
    what: HandOver,
    mut old: impl OldEngine,
    state: watch::Sender<EngineState>,
    stop: impl Future<Output = ()>,
) {
    tokio::pin!(stop);
    let mut pause = FIRST_PAUSE;
    loop {
        let began = Instant::now();
        state.send_replace(EngineState::Down("it is starting".to_owned()));
        let waited = tokio::select! {
            waited = wait_for_old(&mut old, &state) => waited,
            () = &mut stop => return,
        };
        let reason = match waited.map(|()| start(&command, &what)) {
            Err(reason) => reason,
            Ok(Err(e)) => format!("it could not be started: {e}"),
            Ok(Ok(child)) => {
                log(format_args!("the TypeScript engine starts"));
                let ended = run(child, &what, &mut old, &state, &mut stop).await;
                old.ended();
                match ended {
                    Some(reason) => reason,
                    None => return,
                }
            }
        };
        if began.elapsed() >= RAN_WELL {
            pause = FIRST_PAUSE;
        }
        let reason = format!("{reason}; next try within {} s", pause.as_secs_f32());
        log(format_args!("the TypeScript engine is down: {reason}"));
        state.send_replace(EngineState::Down(reason));
        tokio::select! {
            () = sleep(pause) => {}
            () = &mut stop => return,
        }
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// Waits until no other engine is in the way, or gives the reason why it stopped waiting.
async fn wait_for_old(
    old: &mut impl OldEngine,
    state: &watch::Sender<EngineState>,
) -> Result<(), String> {
    let began = Instant::now();
    let mut told = false;
    while let Some(why) = old.in_the_way().await {
        if began.elapsed() >= OLD_ENGINE_WAIT {
            return Err(format!(
                "it was not started, because {why} after {} s; end that engine or restart the computer",
                OLD_ENGINE_WAIT.as_secs()
            ));
        }
        if !told {
            told = true;
            log(format_args!("waiting: {why}"));
            state.send_replace(EngineState::Down(format!("it waits, because {why}")));
        }
        sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

fn start(command: &EngineCommand, what: &HandOver) -> io::Result<Child> {
    let mut engine = Command::new(&command.program);
    engine
        .args(&command.args)
        .current_dir(&command.folder)
        // A free one of its choice; it says which.
        .env("PORT", "0")
        // The engine ends when this process does.
        .env("LUCID_MAIN_PID", std::process::id().to_string())
        .env("LUCID_PARENT_WATCH_MS", PARENT_WATCH_MS)
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    engine.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    hand_over(engine, what)
}

/// Watches a started engine to its end and gives the reason for it, or `None` when it ended because of `stop`.
async fn run(
    mut child: Child,
    what: &HandOver,
    old: &mut impl OldEngine,
    state: &watch::Sender<EngineState>,
    stop: &mut (impl Future<Output = ()> + Unpin),
) -> Option<String> {
    let (tell_port, port) = oneshot::channel();
    if let Some(output) = child.stdout.take() {
        tokio::spawn(pass_output(output, what.public_port, tell_port));
    }
    let proven = prove(port, what);
    tokio::pin!(proven);
    let mut lifeline: Option<Lifeline> = None;
    let long_start = sleep(LONG_START);
    tokio::pin!(long_start);
    let mut told = false;
    loop {
        let proving = lifeline.is_none();
        let asked = async {
            match &mut lifeline {
                Some(lifeline) => lifeline.asked().await,
                None => std::future::pending().await,
            }
        };
        let reason = tokio::select! {
            ended = child.wait() => match ended {
                Ok(status) => return Some(format!("it ended with {status}")),
                Err(e) => format!("it could not be watched: {e}"),
            },
            () = &mut *stop => {
                state.send_replace(EngineState::Down("LUCID is closing".to_owned()));
                // Requests on their way are refused at once and not after the engine's end.
                drop(lifeline);
                end(child).await;
                return None;
            }
            port = &mut proven, if proving => match port {
                Ok(port) => {
                    if let Err(e) = old.started(port) {
                        log(format_args!("the engine could not be noted in the data folder: {e}"));
                    }
                    let (engine, line) = Engine::started((Ipv4Addr::LOCALHOST, port).into(), what);
                    lifeline = Some(line);
                    state.send_replace(EngineState::Up(engine));
                    continue;
                }
                Err(reason) => reason,
            },
            () = &mut long_start, if proving && !told => {
                told = true;
                log(format_args!(
                    "the TypeScript engine runs for {} s and has not said on which port",
                    LONG_START.as_secs()
                ));
                continue;
            }
            Some(yes) = asked => {
                // Asked of the system, at this moment.
                if runs(&mut child) {
                    let _ = yes.send(());
                }
                continue;
            }
        };
        state.send_replace(EngineState::Down(reason.clone()));
        drop(lifeline);
        end(child).await;
        return Some(reason);
    }
}

/// Whether the engine runs and has not begun to end.
fn runs(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None)) && !child.id().is_some_and(is_ending)
}

/// Linux marks a process as ending before it closes the first of its files.
#[cfg(target_os = "linux")]
fn is_ending(pid: u32) -> bool {
    /// `PF_EXITING` in the kernel's `sched.h`.
    const EXITING: u32 = 0x4;
    // The name stands in brackets and may hold anything; the seventh field after it are the flags.
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        let fields = stat.rsplit_once(')').map_or("", |(_, fields)| fields);
        let flags = fields.split_whitespace().nth(6);
        flags
            .and_then(|f| f.parse::<u32>().ok())
            .is_some_and(|f| f & EXITING != 0)
    })
}

#[cfg(not(target_os = "linux"))]
fn is_ending(_pid: u32) -> bool {
    false
}

/// The port the engine has named, once whoever listens there has answered with the nonce of this start.
async fn prove(port: oneshot::Receiver<u16>, what: &HandOver) -> Result<u16, String> {
    let Ok(port) = port.await else {
        // Its output has ended without a port. The engine's own end says more.
        return std::future::pending().await;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let who = what.identity();
    loop {
        match health::ask(addr, &who, Duration::from_secs(5)).await {
            Asked::Answered(HealthVerdict::Ours) => return Ok(port),
            Asked::Answered(
                HealthVerdict::ForeignMissingNonce | HealthVerdict::ForeignWrongNonce,
            ) => {
                return Err("the program on its port is not the engine that was started".to_owned());
            }
            // Busy with its start. When it ends, its supervisor stops asking.
            _ => sleep(Duration::from_millis(50)).await,
        }
    }
}

/// Passes the engine's output on and tells its port from the first line that names it (`dev.ts`, after the bind).
/// That line is meant for this program and goes no further.
async fn pass_output(output: ChildStdout, public_port: u16, tell_port: oneshot::Sender<u16>) {
    let mut output = BufReader::new(output);
    let mut tell_port = Some(tell_port);
    let mut at_start = true;
    loop {
        let mut piece = Vec::new();
        let read = (&mut output)
            .take(PIECE)
            .read_until(b'\n', &mut piece)
            .await;
        if !matches!(read, Ok(n) if n > 0) {
            return;
        }
        let port = private_port(&piece, public_port).filter(|_| at_start);
        at_start = piece.ends_with(b"\n");
        if let Some((port, tell_port)) = port.and_then(|p| Some((p, tell_port.take()?))) {
            let _ = tell_port.send(port);
        } else {
            log::pass_on(piece);
        }
    }
}

/// The port in `[engine] listening on private port N, given out as M`.
fn private_port(line: &[u8], public_port: u16) -> Option<u16> {
    let (port, given) = std::str::from_utf8(line)
        .ok()?
        .trim_end()
        .strip_prefix("[engine] listening on private port ")?
        .split_once(", given out as ")?;
    (given.parse() == Ok(public_port)).then(|| port.parse().ok())?
}

/// Asks the engine to end, so that it can stop its own child programs, and kills it when it does not.
async fn end(mut child: Child) {
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process};
        // The child is not reaped yet, so the number is still its own.
        let pid = child.id().and_then(|id| Pid::from_raw(id.cast_signed()));
        if pid.is_some_and(|pid| kill_process(pid, Signal::TERM).is_ok())
            && tokio::time::timeout(STOP_WAIT, child.wait()).await.is_ok()
        {
            return;
        }
    }
    if let Err(e) = child.kill().await {
        log(format_args!(
            "the TypeScript engine could not be stopped: {e}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_comes_from_the_engines_own_line_only() {
        for (line, port) in [
            (
                "[engine] listening on private port 41000, given out as 5319\n",
                Some(41000),
            ),
            (
                "[engine] listening on private port 41000, given out as 5319\r\n",
                Some(41000),
            ),
            (
                "[engine] listening on private port 41000, given out as 5320\n",
                None,
            ),
            (
                "x [engine] listening on private port 41000, given out as 5319\n",
                None,
            ),
            (
                "[engine] listening on private port 70000, given out as 5319\n",
                None,
            ),
            ("\n", None),
        ] {
            assert_eq!(private_port(line.as_bytes(), 5319), port, "{line}");
        }
    }

    /// Ended and not yet waited for: the system still lists it, and it is no engine any more.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_ends_is_not_running() {
        assert!(!is_ending(std::process::id()), "this one runs");
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .expect("sleep is there");
        assert!(!is_ending(child.id()), "it runs");
        child.kill().expect("it can be killed");
        let began = std::time::Instant::now();
        while !is_ending(child.id()) {
            assert!(began.elapsed() < Duration::from_secs(10), "it has ended");
            std::thread::sleep(Duration::from_millis(5));
        }
        child.wait().expect("it was not waited for");
    }

    #[test]
    fn what_is_handed_over_is_not_printed() {
        let what = HandOver {
            public_port: 54321,
            nonce: "nonce-of-this-start".to_owned(),
        };
        assert_eq!(format!("{what:?}"), "HandOver { .. }");
    }

    /// An earlier engine that is there for `.0` more questions.
    struct Old(usize);

    impl OldEngine for Old {
        fn in_the_way(&mut self) -> impl Future<Output = Option<String>> + Send {
            let left = self.0.checked_sub(1);
            self.0 = left.unwrap_or(0);
            std::future::ready(left.map(|_| "an old one still uses the folder".to_owned()))
        }

        fn started(&mut self, _port: u16) -> io::Result<()> {
            Ok(())
        }

        fn ended(&mut self) {}
    }

    /// The reasons `supervise` gives, up to the first one that `last` accepts.
    async fn reasons(old: Old, last: impl Fn(&str) -> bool) -> Vec<String> {
        let command = EngineCommand {
            program: "lucid-no-such-program".into(),
            args: Vec::new(),
            folder: std::env::temp_dir(),
        };
        let what = HandOver {
            public_port: 1,
            nonce: String::new(),
        };
        let (state, mut seen) = watch::channel(EngineState::Down(String::new()));
        let all = async {
            let mut all = Vec::new();
            loop {
                seen.changed().await.expect("supervise runs");
                if let EngineState::Down(reason) = &*seen.borrow_and_update() {
                    all.push(reason.clone());
                    if last(reason) {
                        return all;
                    }
                }
            }
        };
        let watched = async {
            tokio::select! {
                all = all => all,
                () = supervise(command, what, old, state, std::future::pending()) => unreachable!(),
            }
        };
        tokio::time::timeout(Duration::from_secs(300), watched)
            .await
            .expect("the reason comes")
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_waits_for_the_end_of_an_old_engine() {
        let all = reasons(Old(5), |r| r.contains("could not be started")).await;
        assert!(
            all.iter()
                .any(|r| r == "it waits, because an old one still uses the folder"),
            "{all:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_pause_between_starts_grows_to_ten_seconds() {
        let count = std::cell::Cell::new(0);
        let all = reasons(Old(0), |r| {
            count.set(count.get() + usize::from(r.contains("next try")));
            count.get() == 7
        })
        .await;
        let pauses: Vec<&str> = all
            .iter()
            .filter_map(|r| r.split_once("next try within "))
            .map(|(_, pause)| pause)
            .collect();
        assert_eq!(
            pauses,
            ["0.5 s", "1 s", "2 s", "4 s", "8 s", "10 s", "10 s"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_old_engine_that_stays_is_named_and_nothing_starts_beside_it() {
        let began = Instant::now();
        let all = reasons(Old(usize::MAX), |r| r.contains("after 10 s")).await;
        assert!(began.elapsed() >= OLD_ENGINE_WAIT, "it waits first");
        assert!(
            !all.iter().any(|r| r.contains("could not be started")),
            "{all:?}"
        );
        assert!(
            all.last()
                .is_some_and(|r| r.contains("an old one still uses the folder")),
            "{all:?}"
        );
    }
}
