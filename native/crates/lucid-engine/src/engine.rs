// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Starting the TypeScript engine on a socket file, and starting it again when it ends.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use lucid_base::common_lock::group_lock;
use lucid_base::port_guard::HealthVerdict;
use serde::Serialize;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep};

use crate::health::{self, Asked, Identity};
use crate::internal::InternalCalls;
use crate::link::{Place, SocketFolder};
use crate::log::{self, log};
use crate::old_engine::OldEngine;
use crate::owner_switch::OwnerSwitch;
use crate::owners::{BOUND, Group, Owner, OwnerTable};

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
    /// As many as there are copies of this: one for each request on its way.
    _user: Arc<()>,
}

impl Engine {
    /// An engine that somebody else started and looks after.
    pub fn attached(addr: SocketAddr) -> Self {
        Self {
            place: Place::Port(addr),
            started: None,
        }
    }

    /// An engine this program started as process `pid` and that listens on `socket`, and the end at which its
    /// supervisor answers for it.
    pub fn started(socket: &Path, pid: u32) -> (Self, Lifeline) {
        Self::with_users(socket, pid, Arc::new(()))
    }

    fn with_users(socket: &Path, pid: u32, users: Arc<()>) -> (Self, Lifeline) {
        let (asks, asked) = mpsc::channel(64);
        let engine = Self {
            place: Place::Socket(socket.into()),
            started: Some(Started {
                asks,
                pid,
                _user: Arc::clone(&users),
            }),
        };
        (engine, Lifeline { asked, users })
    }

    /// Whether the engine runs at this moment. Asked after a connection stands and before anything is sent: while the
    /// engine runs, or is not yet waited for, no other process has its number.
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
}

/// The supervisor's end of the question whether an engine still runs. Dropping it says no, now and later.
#[derive(Debug)]
pub struct Lifeline {
    asked: mpsc::Receiver<oneshot::Sender<()>>,
    users: Arc<()>,
}

impl Lifeline {
    /// The next question. Sending on it means yes, dropping it no. `None` when no request can come any more.
    pub async fn asked(&mut self) -> Option<oneshot::Sender<()>> {
        self.asked.recv().await
    }

    /// Lets no further request go out, and waits until those that did are answered, or for `wait`.
    async fn finish(&mut self, wait: Duration) {
        self.asked.close();
        // The answer to those that asked before that is no.
        while self.asked.try_recv().is_ok() {}
        let answered = async {
            while Arc::strong_count(&self.users) > 1 {
                sleep(Duration::from_millis(5)).await;
            }
        };
        let _ = tokio::time::timeout(wait, answered).await;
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
    /// The UI token of this start.
    pub main_token: String,
    /// The key of the main-only vault routes.
    pub vault_token: Option<String>,
    /// The token for settings changes between programs (`docs/parity/settings-path.md`).
    pub settings_token: Option<String>,
    /// The token for [`crate::internal::InternalCalls`], which nobody else gets. Without it the engine takes none.
    pub internal_token: Option<String>,
}

/// The engine's start line (`docs/parity/engine-start-line.md`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartLine<'a> {
    v: u8,
    main_token: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    vault_token: Option<&'a str>,
    public_port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings_token: Option<&'a str>,
    engine_socket: &'a Path,
    #[serde(skip_serializing_if = "Option::is_none")]
    internal_token: Option<&'a str>,
    owners: BTreeMap<&'a str, Owner>,
}

impl HandOver {
    fn identity(&self) -> Identity {
        Identity {
            public_port: self.public_port,
            nonce: self.nonce.as_str().into(),
        }
    }

    fn line(&self, socket: &Path, owners: &OwnerTable) -> io::Result<Vec<u8>> {
        let mut line = serde_json::to_vec(&StartLine {
            v: 1,
            main_token: &self.main_token,
            vault_token: self.vault_token.as_deref(),
            public_port: self.public_port,
            settings_token: self.settings_token.as_deref(),
            engine_socket: socket,
            internal_token: self.internal_token.as_deref(),
            owners: owners
                .groups()
                .map(|g| (g.name(), Group::owner(g)))
                .collect(),
        })?;
        line.push(b'\n');
        Ok(line)
    }
}

/// Nothing of it is ever printed.
impl fmt::Debug for HandOver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandOver").finish_non_exhaustive()
    }
}

/// Starts `engine` and tells it what only it may know, as one line on its standard input. The one place that does.
fn hand_over(
    mut engine: Command,
    what: &HandOver,
    socket: &Path,
    owners: &OwnerTable,
) -> io::Result<Child> {
    let line = what.line(socket, owners)?;
    let mut child = engine
        // It stands in the engine's answer to a health question, for everybody to read.
        .env("LUCID_ENGINE_NONCE", &what.nonce)
        .env("LUCID_ENGINE_HANDOFF", "stdin")
        .env_remove(MAIN_TOKEN)
        .env_remove(VAULT_TOKEN)
        .env_remove(SETTINGS_TOKEN)
        .stdin(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        // An engine that ends before it has read the line says why itself.
        tokio::spawn(async move { input.write_all(&line).await });
    }
    Ok(child)
}

/// The variables in which this program is told the tokens. The engine gets them in its start line and not here.
pub const MAIN_TOKEN: &str = "LUCID_MAIN_TOKEN";
/// See [`MAIN_TOKEN`].
pub const VAULT_TOKEN: &str = "LUCID_VAULT_MAIN_TOKEN";
/// See [`MAIN_TOKEN`].
pub const SETTINGS_TOKEN: &str = "LUCID_SETTINGS_TOKEN";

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
/// How long requests may take to end before the engine is ended because a group changes its owner. Streams go on longer.
const SWITCH_WAIT: Duration = Duration::from_secs(3);
/// After this time a start without an end is worth a line in the log.
const LONG_START: Duration = Duration::from_secs(30);
/// The longest piece of the engine's output that is passed on at once.
const PIECE: u64 = 8 * 1024;
/// How often the engine looks whether this program still runs (`desktop/parent_watch.ts`; 2 s unless told otherwise).
const PARENT_WATCH_MS: &str = "250";

/// Runs the engine until `stop` resolves, then ends it. When it ends by itself it is started again, after a pause
/// that doubles from 0.5 s to 10 s. It never starts one while `old` says that another is in the way. `state` always
/// says where the engine is, or why it is not there. When `owners` wants other owners the engine is ended and started
/// again with them, once it says that it is not busy. When it does not come up with them, it goes on with the last ones
/// it ran with.
pub async fn supervise(
    command: EngineCommand,
    what: HandOver,
    sockets: SocketFolder,
    mut old: impl OldEngine,
    mut owners: OwnerSwitch,
    state: watch::Sender<EngineState>,
    stop: impl Future<Output = ()>,
) {
    tokio::pin!(stop);
    let calls = what
        .internal_token
        .as_deref()
        .map(|token| InternalCalls::new(state.subscribe(), what.public_port, token));
    let mut pause = FIRST_PAUSE;
    loop {
        let began = Instant::now();
        state.send_replace(EngineState::Down("it is starting".to_owned()));
        let waited = tokio::select! {
            waited = wait_for_old(&mut old, &state) => waited,
            () = &mut stop => return,
        };
        let started = waited.and_then(|()| owners.settle()).map(|owners| {
            let socket = sockets.next()?;
            Ok::<_, io::Error>((start(&command, &what, &socket, &owners)?, socket))
        });
        let reason = match started {
            Err(reason) => reason,
            Ok(Err(e)) => format!("it could not be started: {e}"),
            Ok(Ok((child, socket))) => {
                log(format_args!("the TypeScript engine starts"));
                let ended = run(
                    child,
                    &what,
                    &socket,
                    &mut old,
                    &mut owners,
                    calls.as_ref(),
                    &state,
                    &mut stop,
                )
                .await;
                old.ended();
                let _ = std::fs::remove_file(&socket);
                match ended {
                    Ended::Down(reason) => reason,
                    Ended::Switch => continue,
                    Ended::Stopped => return,
                }
            }
        };
        if owners.fall_back() {
            log(format_args!(
                "the TypeScript engine did not start with the new owners, the last ones count again: {reason}"
            ));
            continue;
        }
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

fn start(
    command: &EngineCommand,
    what: &HandOver,
    socket: &Path,
    owners: &OwnerTable,
) -> io::Result<Child> {
    let mut engine = Command::new(&command.program);
    engine
        .args(&command.args)
        .current_dir(&command.folder)
        // The engine ends when this process does.
        .env("LUCID_MAIN_PID", std::process::id().to_string())
        .env("LUCID_PARENT_WATCH_MS", PARENT_WATCH_MS)
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    engine.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    hand_over(engine, what, socket, owners)
}

/// How a run of the engine came to its end.
enum Ended {
    /// By itself or because it had to be ended, for this reason.
    Down(String),
    /// For another one with other owners.
    Switch,
    /// Because this program ends.
    Stopped,
}

/// Watches a started engine to its end.
#[expect(
    clippy::too_many_arguments,
    reason = "what one run needs, for one caller"
)]
async fn run(
    mut child: Child,
    what: &HandOver,
    socket: &Path,
    old: &mut impl OldEngine,
    owners: &mut OwnerSwitch,
    calls: Option<&InternalCalls>,
    state: &watch::Sender<EngineState>,
    stop: &mut (impl Future<Output = ()> + Unpin),
) -> Ended {
    if let Some(output) = child.stdout.take() {
        tokio::spawn(pass_output(output));
    }
    let Some(pid) = child.id() else {
        return Ended::Down("it ended at once".to_owned());
    };
    let folder = owners.folder().to_owned();
    let proven = async {
        prove(socket, pid, what).await?;
        same_release(&folder)
    };
    tokio::pin!(proven);
    let due = owners.due(calls.cloned());
    tokio::pin!(due);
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
                Ok(status) => return Ended::Down(format!("it ended with {status}")),
                Err(e) => format!("it could not be watched: {e}"),
            },
            () = &mut *stop => {
                state.send_replace(EngineState::Down("LUCID is closing".to_owned()));
                // Requests on their way are refused at once and not after the engine's end.
                drop(lifeline);
                end(child).await;
                return Ended::Stopped;
            }
            () = &mut due => {
                state.send_replace(EngineState::Down(SWITCHING.to_owned()));
                if let Some(line) = &mut lifeline {
                    line.finish(SWITCH_WAIT).await;
                    if !owners.wants_others() {
                        // Taken back in the meantime.
                        let (engine, again) = Engine::with_users(socket, pid, Arc::clone(&line.users));
                        *line = again;
                        state.send_replace(EngineState::Up(engine));
                        due.set(owners.due(calls.cloned()));
                        continue;
                    }
                }
                log(format_args!("a group changes its owner, the TypeScript engine starts again"));
                end(child).await;
                return Ended::Switch;
            }
            answers = &mut proven, if proving => match answers {
                Ok(()) => {
                    if let Err(e) = old.started(socket) {
                        log(format_args!("the engine could not be noted in the data folder: {e}"));
                    }
                    owners.worked();
                    let (engine, line) = Engine::started(socket, pid);
                    lifeline = Some(line);
                    state.send_replace(EngineState::Up(engine));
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
        return Ended::Down(reason);
    }
}

fn runs(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

/// Waits until the engine that runs as process `pid` answers on `socket`, with the nonce of this start.
async fn prove(socket: &Path, pid: u32, what: &HandOver) -> Result<(), String> {
    let place = Place::Socket(socket.into());
    let who = what.identity();
    loop {
        match health::ask(&place, Some(pid), &who, Duration::from_secs(5)).await {
            Asked::Answered(HealthVerdict::Ours) => return Ok(()),
            Asked::Another
            | Asked::Answered(
                HealthVerdict::ForeignMissingNonce | HealthVerdict::ForeignWrongNonce,
            ) => return Err(NOT_IT.to_owned()),
            // Busy with its start. When it ends, its supervisor stops asking.
            _ => sleep(Duration::from_millis(50)).await,
        }
    }
}

/// An engine takes the locks of its groups before it listens, and `center` is always its own. One that did not is not
/// told of owners by its start line.
fn same_release(folder: &Path) -> Result<(), String> {
    match group_lock(folder, BOUND, Duration::ZERO) {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err(OTHER_RELEASE.to_owned()),
        Err(e) => Err(format!(
            "the lock of the group {BOUND} in {} cannot be used: {e}",
            folder.display()
        )),
    }
}

const OTHER_RELEASE: &str = "it does not hold the locks of its groups; lucid-engine-rs and the TypeScript engine are \
     from different releases, install LUCID again";

/// Requests in this time are refused and not kept.
const SWITCHING: &str = "a group changes its owner";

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

    #[test]
    fn what_is_handed_over_is_not_printed() {
        assert_eq!(format!("{:?}", what("token")), "HandOver { .. }");
    }

    fn what(main_token: &str) -> HandOver {
        HandOver {
            public_port: 1,
            nonce: "nonce-of-this-start".to_owned(),
            main_token: main_token.to_owned(),
            vault_token: None,
            settings_token: None,
            internal_token: None,
        }
    }

    const TABLE: &str = r#"{ "version": 1, "groups": [
        { "name": "skills", "step": 1, "owner": "rust", "routes": [], "files": [] },
        { "name": "usage", "step": 1, "owner": "typescript", "routes": [], "files": [] }] }"#;

    /// The published cases: what an engine takes from a line, written by this side, is that line again.
    #[test]
    fn the_line_is_written_as_the_cases_have_it() {
        let cases = include_str!("../../../../desktop/engine_handoff_cases.json");
        let cases: serde_json::Value = serde_json::from_str(cases).expect("JSON");
        let mut written = 0;
        for case in cases["cases"].as_array().expect("cases") {
            let accept = &case["accept"];
            let text = |name: &str| accept[name].as_str().map(str::to_owned);
            // This side always names the owners.
            let (Some(socket), true) = (text("engineSocket"), accept["owners"].is_object()) else {
                continue;
            };
            let port = accept["publicPort"].as_u64().expect("a port");
            let what = HandOver {
                public_port: port.try_into().expect("a port"),
                nonce: String::new(),
                main_token: text("mainToken").expect("a token"),
                vault_token: text("vaultToken"),
                settings_token: text("settingsToken"),
                internal_token: text("internalToken"),
            };
            let table = OwnerTable::from_json(TABLE).expect("a table");
            let line = what.line(Path::new(&socket), &table).expect("a line");
            let line = line.strip_suffix(b"\n").expect("a newline");
            let line: serde_json::Value = serde_json::from_slice(line).expect("JSON");
            let case = case["line"].as_str().expect("a line");
            assert_eq!(
                line,
                serde_json::from_str::<serde_json::Value>(case).expect("JSON")
            );
            written += 1;
        }
        assert!(written > 0, "no case for this side");
    }

    /// An earlier engine that is there for `.0` more questions.
    struct Old(usize);

    impl OldEngine for Old {
        fn in_the_way(&mut self) -> impl Future<Output = Option<String>> + Send {
            let left = self.0.checked_sub(1);
            self.0 = left.unwrap_or(0);
            std::future::ready(left.map(|_| "an old one still uses the folder".to_owned()))
        }

        fn started(&mut self, _socket: &Path) -> io::Result<()> {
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
        let what = what("");
        let sockets = SocketFolder::new(&std::env::temp_dir().join("x".repeat(100)));
        let sockets = sockets.expect("a name");
        let (state, mut seen) = watch::channel(EngineState::Down(String::new()));
        let (_, wanted) = watch::channel(OwnerTable::embedded());
        let (owners, _) = OwnerSwitch::new(&std::env::temp_dir(), wanted);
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
                () = supervise(command, what, sockets, old, owners, state, std::future::pending()) => unreachable!(),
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
