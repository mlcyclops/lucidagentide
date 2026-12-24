// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Starting the TypeScript engine on a socket file, and starting it again when it ends.

use std::ffi::OsString;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use lucid_base::port_guard::HealthVerdict;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep};

pub use crate::health::Identity;
use crate::health::{self, Asked};
use crate::link::{Place, SocketFolder};
use crate::log::{self, log};
use crate::old_engine::{InTheWay, OldEngine};
use crate::proof::Secret;
use crate::start_line::{self, Told};

/// Where the TypeScript engine is.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum EngineState {
    /// It takes requests.
    Up(Engine),
    /// It does not run or is still starting, for this reason. Nothing is sent to it.
    Down(String),
}

/// An engine that takes requests.
#[derive(Debug, Clone)]
pub struct Engine {
    pub(crate) place: Place,
    /// `None` for an engine that somebody else started.
    started: Option<Started>,
}

#[derive(Debug, Clone)]
struct Started {
    /// Asks the supervisor whether the engine still runs.
    asks: mpsc::Sender<oneshot::Sender<()>>,
    /// The engine's process.
    pid: u32,
    who: Arc<Identity>,
}

impl Engine {
    /// An engine that somebody else started and looks after.
    pub fn attached(addr: SocketAddr) -> Self {
        Self {
            place: Place::Port(addr),
            started: None,
        }
    }

    /// An engine this program started as process `pid`, that listens on `socket` and proves itself as `who`, and the end
    /// at which its supervisor answers for it.
    pub fn started(socket: &Path, pid: u32, who: Identity) -> (Self, Lifeline) {
        let (asks, asked) = mpsc::channel(64);
        let engine = Self {
            place: Place::Socket(socket.into()),
            started: Some(Started {
                asks,
                pid,
                who: Arc::new(who),
            }),
        };
        (engine, Lifeline(asked))
    }

    /// Whether the engine runs at this moment. Asked after a connection stands and before anything is sent.
    pub(crate) async fn runs(&self) -> bool {
        let Some(started) = &self.started else {
            return true;
        };
        let (yes, answer) = oneshot::channel();
        // Both fail when the supervisor has let go of this engine.
        started.asks.send(yes).await.is_ok() && answer.await.is_ok()
    }

    /// Whether a connection whose other end is process `listener` leads to this engine. Any does for an engine that
    /// somebody else started.
    pub(crate) fn is(&self, listener: Option<u32>) -> bool {
        self.started
            .as_ref()
            .is_none_or(|s| Some(s.pid) == listener)
    }

    /// Whether a supervisor looks after it.
    pub(crate) fn is_supervised(&self) -> bool {
        self.started.is_some()
    }

    /// Whether it answers a question on a new connection within `wait`. One that somebody else started is not asked.
    pub(crate) async fn answers(&self, wait: Duration) -> bool {
        let Some(started) = &self.started else {
            return true;
        };
        let said = health::ask(&self.place, Some(started.pid), &started.who, wait).await;
        said == Asked::Answered(HealthVerdict::Ours)
    }

    /// Who must answer on a connection before the first request goes out on it. `None` for an engine that somebody else started.
    pub(crate) fn identity(&self) -> Option<Arc<Identity>> {
        self.started.as_ref().map(|s| Arc::clone(&s.who))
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

/// What every engine of this program is given.
#[derive(Debug, Clone)]
pub struct HandOver {
    /// The port the engine gives out and accepts in `Host`.
    pub public_port: u16,
    /// What the engine answers to a health question.
    pub nonce: String,
    /// What this program was told for the engine.
    pub told: Told,
}

/// Starts `engine` and tells it what only it may know, as one line on its standard input. The one place that does.
/// `secret` is this start's own.
fn hand_over(
    mut engine: Command,
    what: &HandOver,
    socket: &Path,
    secret: &Secret,
) -> io::Result<Child> {
    let line = start_line::write(&what.told, what.public_port, socket, secret)?;
    for token in TOKENS {
        engine.env_remove(token);
    }
    let mut child = engine
        // It stands in the engine's answer to a health question, for everybody to read.
        .env("LUCID_ENGINE_NONCE", &what.nonce)
        .env(start_line::ANNOUNCED, "stdin")
        .stdin(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        // An engine that ends before it has read the line says why itself.
        tokio::spawn(async move { input.write_all(&line).await });
    }
    Ok(child)
}

/// The variables an engine without a start line reads its tokens from. This program reads none of them, and the engine
/// does not get them.
const TOKENS: [&str; 3] = [
    "LUCID_MAIN_TOKEN",
    "LUCID_VAULT_MAIN_TOKEN",
    "LUCID_SETTINGS_TOKEN",
];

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

/// What becomes of an engine that cannot be brought up even once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a choice of the caller")]
pub enum FirstStart {
    /// Tried again like every later one, for a front door that somebody started by hand.
    Repeat,
    /// The front door ends and says why: the app that started it tells its user at once.
    GiveUp,
}

/// Runs the engine until `stop` resolves, then ends it. When it ends by itself it is started again, after a pause
/// that doubles from 0.5 s to 10 s. It never starts one while `old` says that another is in the way. `state` always
/// says where the engine is, or why it is not there.
///
/// # Errors
/// The engine did not come up at the first try, and `first` says to give up then. This is the reason.
pub async fn supervise(
    command: EngineCommand,
    first: FirstStart,
    what: HandOver,
    sockets: SocketFolder,
    mut old: impl OldEngine,
    state: watch::Sender<EngineState>,
    stop: impl Future<Output = ()>,
) -> Result<(), String> {
    tokio::pin!(stop);
    let mut was_up = false;
    let mut pause = FIRST_PAUSE;
    loop {
        let began = Instant::now();
        state.send_replace(EngineState::Down("it is starting".to_owned()));
        let waited = tokio::select! {
            waited = wait_for_old(&mut old, &state) => waited,
            () = &mut stop => return Ok(()),
        };
        let started = waited.map(|()| {
            let (socket, secret) = (sockets.next()?, Secret::new()?);
            let child = start(&command, &what, &socket, &secret, old.not_shared())?;
            let who = Identity {
                public_port: what.public_port,
                nonce: what.nonce.as_str().into(),
                secret: Some(secret),
            };
            Ok::<_, io::Error>((child, socket, who))
        });
        let reason = match started {
            Err(reason) => reason,
            Ok(Err(e)) => format!("it could not be started: {e}"),
            Ok(Ok((child, socket, who))) => {
                log(format_args!("the TypeScript engine starts"));
                let ended = run(child, &who, &socket, &mut old, &state, &mut stop).await;
                old.ended();
                let _ = std::fs::remove_file(&socket);
                let Some(ended) = ended else {
                    return Ok(());
                };
                was_up |= ended.was_up;
                ended.reason
            }
        };
        if !was_up && first == FirstStart::GiveUp {
            return Err(reason);
        }
        if began.elapsed() >= RAN_WELL {
            pause = FIRST_PAUSE;
        }
        let reason = format!("{reason}; next try within {} s", pause.as_secs_f32());
        log(format_args!("the TypeScript engine is down: {reason}"));
        state.send_replace(EngineState::Down(reason));
        tokio::select! {
            () = sleep(pause) => {}
            () = &mut stop => return Ok(()),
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
    let mut told = String::new();
    while let Some(way) = old.in_the_way().await {
        let given_up = match &way {
            InTheWay::Unusable(why) => Some(why.clone()),
            InTheWay::OtherLucid(why) if began.elapsed() >= OLD_ENGINE_WAIT => {
                Some(format!("{why}; close it, and then try again"))
            }
            InTheWay::OldEngine(why) if began.elapsed() >= OLD_ENGINE_WAIT => Some(format!(
                "{why} after {} s; end that engine or restart the computer",
                OLD_ENGINE_WAIT.as_secs()
            )),
            _ => None,
        };
        if let Some(why) = given_up {
            return Err(format!("it was not started, because {why}"));
        }
        let why = match way {
            InTheWay::OtherLucid(why) => format!("{why}; close it to go on here"),
            InTheWay::OldEngine(why) | InTheWay::Unusable(why) => why,
        };
        if told != why {
            log(format_args!("waiting: {why}"));
            state.send_replace(EngineState::Down(format!("it waits, because {why}")));
            told = why;
        }
        sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

fn start(
    command: &EngineCommand,
    what: &HandOver,
    socket: &Path,
    secret: &Secret,
    not_shared: Vec<(&'static str, String)>,
) -> io::Result<Child> {
    let mut engine = Command::new(&command.program);
    engine
        .args(&command.args)
        .current_dir(&command.folder)
        // The engine ends when this process does.
        .env("LUCID_MAIN_PID", std::process::id().to_string())
        .env("LUCID_PARENT_WATCH_MS", PARENT_WATCH_MS)
        .envs(not_shared)
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    engine.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    hand_over(engine, what, socket, secret)
}

/// How a started engine came to its end.
struct Ended {
    reason: String,
    /// It had taken requests.
    was_up: bool,
}

/// Watches a started engine to its end, or gives `None` when it ended because of `stop`.
async fn run(
    mut child: Child,
    who: &Identity,
    socket: &Path,
    old: &mut impl OldEngine,
    state: &watch::Sender<EngineState>,
    stop: &mut (impl Future<Output = ()> + Unpin),
) -> Option<Ended> {
    let ended = |reason: String, was_up| Some(Ended { reason, was_up });
    if let Some(output) = child.stdout.take() {
        tokio::spawn(pass_output(output));
    }
    let Some(pid) = child.id() else {
        return ended("it ended at once".to_owned(), false);
    };
    let proven = prove(socket, pid, who);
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
            done = child.wait() => match done {
                Ok(status) => return ended(format!("it ended with {status}"), !proving),
                Err(e) => format!("it could not be watched: {e}"),
            },
            () = &mut *stop => {
                state.send_replace(EngineState::Down("LUCID is closing".to_owned()));
                // Requests on their way are refused at once and not after the engine's end.
                drop(lifeline);
                end(child).await;
                return None;
            }
            answers = &mut proven, if proving => match answers {
                Ok(()) => {
                    if let Err(e) = old.started(socket) {
                        log(format_args!("the engine could not be noted in the data folder: {e}"));
                    }
                    let (engine, line) = Engine::started(socket, pid, who.clone());
                    lifeline = Some(line);
                    state.send_replace(EngineState::Up(engine));
                    log(format_args!("the TypeScript engine is up"));
                    continue;
                }
                Err(reason) => reason,
            },
            () = &mut long_start, if proving && !told => {
                told = true;
                log(format_args!(
                    "the TypeScript engine runs for {} s and does not answer yet",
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
        return ended(reason, !proving);
    }
}

fn runs(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

/// Waits until the engine that runs as process `pid` answers on `socket` as `who`.
async fn prove(socket: &Path, pid: u32, who: &Identity) -> Result<(), String> {
    let place = Place::Socket(socket.into());
    loop {
        match health::ask(&place, Some(pid), who, Duration::from_secs(5)).await {
            Asked::Answered(HealthVerdict::Ours) => return Ok(()),
            Asked::Another
            | Asked::Answered(
                HealthVerdict::ForeignMissingNonce | HealthVerdict::ForeignWrongNonce,
            ) => return Err(NOT_IT.to_owned()),
            // Not there yet, which costs next to nothing to ask. When it ends, its supervisor stops asking.
            Asked::Nobody => sleep(Duration::from_millis(10)).await,
            _ => sleep(Duration::from_millis(50)).await,
        }
    }
}

/// Another program is where the engine should be.
pub(crate) const NOT_IT: &str = "the program on its socket is not the engine that was started";

/// Passes the engine's output on.
async fn pass_output(output: ChildStdout) {
    let mut output = BufReader::new(output);
    loop {
        let mut piece = Vec::new();
        let read = (&mut output)
            .take(PIECE)
            .read_until(b'\n', &mut piece)
            .await;
        if !matches!(read, Ok(n) if n > 0) {
            return;
        }
        log::pass_on(piece);
    }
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

    /// An earlier engine that is there for `.0` more questions.
    struct Old(usize);

    impl OldEngine for Old {
        fn in_the_way(&mut self) -> impl Future<Output = Option<InTheWay>> + Send {
            let left = self.0.checked_sub(1);
            self.0 = left.unwrap_or(0);
            let why = "an old one still uses the folder";
            std::future::ready(left.map(|_| InTheWay::OldEngine(why.to_owned())))
        }

        fn started(&mut self, _socket: &Path) -> io::Result<()> {
            Ok(())
        }

        fn ended(&mut self) {}
    }

    /// The reasons `supervise` gives, up to the first one that `last` accepts.
    async fn reasons(old: Old, last: impl Fn(&str) -> bool) -> Vec<String> {
        let first = FirstStart::Repeat;
        let command = EngineCommand {
            program: "lucid-no-such-program".into(),
            args: Vec::new(),
            folder: std::env::temp_dir(),
        };
        let what = HandOver {
            public_port: 1,
            nonce: String::new(),
            told: Told::default(),
        };
        let sockets = SocketFolder::new(&std::env::temp_dir().join("x".repeat(100)), 1);
        let sockets = sockets.expect("a name");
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
                _ = supervise(command, first, what, sockets, old, state, std::future::pending()) => unreachable!(),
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
