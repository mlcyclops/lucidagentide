// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Starting the TypeScript engine on a socket file, and starting it again when it ends.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lucid_base::port_guard::HealthVerdict;
use lucid_settings::owner::ROUTE;
use lucid_settings::role::{OWNER_HOST_ENV, OWNER_URL_ENV, ROLE_ENV};
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWriteExt as _, BufReader,
};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep};

pub use crate::health::Identity;
use crate::health::{self, Asked};
use crate::internal::{EndNow, InternalCalls};
use crate::link::{Place, SocketFolder};
use crate::log::{self, log, tell};
use crate::old_engine::{InTheWay, OldEngine};
use crate::owner_switch::{Hold, NextStart, OwnerSwitch};
use crate::owners::{Group, Owner, OwnerTable};
use crate::proof::Secret;
use crate::start_line::{self, LeftChat, Told};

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

    /// An engine this program started as process `pid`, that listens on `socket` and proves itself as `who`, and the end
    /// at which its supervisor answers for it.
    pub fn started(socket: &Path, pid: u32, who: Identity) -> (Self, Lifeline) {
        Self::with_users(socket, pid, who, Arc::new(()))
    }

    fn with_users(socket: &Path, pid: u32, who: Identity, users: Arc<()>) -> (Self, Lifeline) {
        let (asks, asked) = mpsc::channel(64);
        let engine = Self {
            place: Place::Socket(socket.into()),
            started: Some(Started {
                asks,
                pid,
                who: Arc::new(who),
                _user: Arc::clone(&users),
            }),
        };
        (engine, Lifeline { asked, users })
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

    /// Who must answer on a connection before the first request goes out on it. `None` for an engine that somebody else started.
    pub(crate) fn identity(&self) -> Option<Arc<Identity>> {
        self.started.as_ref().map(|s| Arc::clone(&s.who))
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

/// What every engine of this program is given.
#[derive(Clone)]
pub struct HandOver {
    /// The port the engine gives out and accepts in `Host`.
    pub public_port: u16,
    /// What the engine answers to a health question.
    pub nonce: String,
    /// What this program was told for the engine.
    pub told: Told,
    /// The token for [`InternalCalls`], which nobody else gets. Without it the engine takes none.
    pub internal_token: Option<String>,
    /// What this program's chat left to the engine, empty while it has the chat itself.
    pub chat: Arc<Mutex<Option<LeftChat>>>,
    /// The key of this start for the door of the group `personal`. The engine gets it only while the owner table gives
    /// this program that group.
    pub personal_key: Option<String>,
}

/// Nothing of it is ever printed.
impl fmt::Debug for HandOver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandOver").finish_non_exhaustive()
    }
}

/// Starts `engine` and tells it what only it may know, as one line on its standard input. The one place that does.
/// `secret` is this start's own. With a settings token the engine owns the settings file, or sends its changes to this
/// program when `owners` gives this one the group.
fn hand_over(
    mut engine: Command,
    what: &HandOver,
    socket: &Path,
    secret: &Secret,
    owners: &OwnerTable,
) -> io::Result<Child> {
    let line = start_line::write(what, socket, secret, owners)?;
    for token in TOKENS {
        engine.env_remove(token);
    }
    // One of the two writes the settings file and takes the changes of the others (`docs/parity/settings-path.md`).
    engine.env_remove(OWNER_URL_ENV).env_remove(OWNER_HOST_ENV);
    if owners.is_ours("settings") {
        let port = what.public_port;
        engine
            .env(ROLE_ENV, "sender")
            .env(OWNER_URL_ENV, format!("http://127.0.0.1:{port}{ROUTE}"));
    } else if what.told.settings_token.is_some() {
        engine.env(ROLE_ENV, "owner");
    }
    engine
        // It stands in the engine's answer to a health question, for everybody to read.
        .env("LUCID_ENGINE_NONCE", &what.nonce)
        .env(start_line::ANNOUNCED, "stdin")
        .stdin(Stdio::piped());
    lucid_base::open_files::give_back(engine.as_std_mut());
    let mut child = engine.spawn()?;
    if let Some(mut input) = child.stdin.take() {
        // An engine that ends before it has read the line says why itself.
        tokio::spawn(async move { input.write_all(&line).await });
    }
    Ok(child)
}

/// The variables an engine without a start line reads its tokens from. This program reads none of them, and the engine
/// does not get them.
pub(crate) const TOKENS: [&str; 3] = [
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
pub(crate) const OLD_ENGINE_WAIT: Duration = Duration::from_secs(10);
/// How long requests may take to end before the engine is ended because a group changes its owner. Streams go on longer.
const SWITCH_WAIT: Duration = Duration::from_secs(3);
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
/// says where the engine is, or why it is not there. When `owners` wants other owners the engine is ended and started
/// again with them, once it says that it is not busy. When it does not come up with them, it goes on with the last ones
/// it ran with. `old` and `owners` stay the caller's, so that their locks outlast what it still has to end.
///
/// # Errors
/// The engine did not come up at the first try, and `first` says to give up then. This is the reason.
#[expect(
    clippy::too_many_arguments,
    reason = "what the program is made of, for one caller"
)]
pub async fn supervise(
    command: EngineCommand,
    first: FirstStart,
    what: HandOver,
    sockets: SocketFolder,
    old: &mut impl OldEngine,
    owners: &mut OwnerSwitch,
    state: watch::Sender<EngineState>,
    stop: impl Future<Output = ()>,
) -> Result<(), String> {
    tokio::pin!(stop);
    let calls = what
        .internal_token
        .as_deref()
        .map(|token| InternalCalls::new(state.subscribe(), what.public_port, token));
    let mut was_up = false;
    let mut pause = FIRST_PAUSE;
    // Held over a change of owner, from before the engine is ended until it is up again or the program goes on without
    // it: no request of this program is at work meanwhile.
    let mut hold = None;
    loop {
        let began = Instant::now();
        state.send_replace(EngineState::Down("it is starting".to_owned()));
        let waited = tokio::select! {
            waited = wait_for_old(old, &state) => waited,
            () = &mut stop => return Ok(()),
        };
        // What stands in the way of every start says nothing about the owners.
        let free = waited.is_ok();
        let settled = match waited {
            Ok(()) => tokio::select! {
                settled = next_owners(owners, old, &mut hold) => settled,
                () = &mut stop => return Ok(()),
            },
            Err(reason) => Err(reason),
        };
        let started = settled.map(|table| {
            let (socket, secret) = (sockets.next()?, Secret::new()?);
            let apart = old.not_shared();
            let child = start(&command, &what, &socket, &secret, &table, apart)?;
            let who = Identity {
                public_port: what.public_port,
                nonce: what.nonce.as_str().into(),
                secret: Some(secret),
            };
            Ok::<_, io::Error>((child, socket, who, table))
        });
        let reason = match started {
            Err(reason) => reason,
            Ok(Err(e)) => format!("it could not be started: {e}"),
            Ok(Ok((child, socket, who, table))) => {
                log(format_args!("the TypeScript engine starts"));
                let ended = run(
                    child,
                    &who,
                    &table,
                    &socket,
                    old,
                    owners,
                    &mut hold,
                    calls.as_ref(),
                    &state,
                    &mut stop,
                )
                .await;
                old.ended();
                let _ = std::fs::remove_file(&socket);
                // One that is ended for a change of owner ran, so a later failure does not end this program.
                was_up |= matches!(ended, Ended::Switch);
                match ended {
                    Ended::Down {
                        reason,
                        was_up: this,
                    } => {
                        was_up |= this;
                        reason
                    }
                    Ended::Switch => continue,
                    Ended::Stopped => return Ok(()),
                }
            }
        };
        let next = if free {
            owners.fall_back(&reason)
        } else {
            NextStart::Same
        };
        if next == NextStart::Others {
            log(format_args!(
                "the TypeScript engine did not start with the new owners, the last ones count again: {reason}"
            ));
            continue;
        }
        if next == NextStart::Same {
            // No other owners will be tried, so nothing waits for this engine any longer.
            hold = None;
        }
        if next == NextStart::Same && !was_up && first == FirstStart::GiveUp {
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

/// The owners of the next start of the engine. What this program gives up with them has ended when this returns, and
/// only then are the locks of those groups let go.
async fn next_owners(
    owners: &mut OwnerSwitch,
    old: &mut impl OldEngine,
    hold: &mut Option<Hold>,
) -> Result<OwnerTable, String> {
    let table = owners.settle(hold).await?;
    old.starting(&table).await;
    owners.left();
    Ok(table)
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
    owners: &OwnerTable,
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
        // Its own lines are the only ones on this program's stderr, so whoever reads that knows who wrote them.
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    engine.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    hand_over(engine, what, socket, secret, owners)
}

/// How a run of the engine came to its end.
enum Ended {
    /// By itself or because it had to be ended.
    Down {
        reason: String,
        /// It had taken requests.
        was_up: bool,
    },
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
    who: &Identity,
    table: &OwnerTable,
    socket: &Path,
    old: &mut impl OldEngine,
    owners: &mut OwnerSwitch,
    hold: &mut Option<Hold>,
    calls: Option<&InternalCalls>,
    state: &watch::Sender<EngineState>,
    stop: &mut (impl Future<Output = ()> + Unpin),
) -> Ended {
    let ended = |reason: String, was_up| Ended::Down { reason, was_up };
    pass_outputs(&mut child);
    let Some(pid) = child.id() else {
        return ended("it ended at once".to_owned(), false);
    };
    let proven = async {
        let owns = prove(socket, pid, who).await?;
        same_release(table, &owns)
    };
    tokio::pin!(proven);
    let keep_shut = owners.keep_shut();
    tokio::pin!(keep_shut);
    let calls = calls.cloned();
    let busy = || end_now(calls.clone());
    let say = |text: String| tell(&text);
    let due = owners.due(&busy, say);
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
            done = child.wait() => match done {
                Ok(status) => return ended(format!("it ended with {status}"), !proving),
                Err(e) => format!("it could not be watched: {e}"),
            },
            () = &mut *stop => {
                state.send_replace(EngineState::Down("LUCID is closing".to_owned()));
                // Requests on their way are refused at once and not after the engine's end.
                drop(lifeline);
                end(child).await;
                return Ended::Stopped;
            }
            change = &mut due => {
                last_words(old, lifeline.as_mut(), &mut child).await;
                // Without one the engine cannot say whether it is busy: what waits for it ends with it.
                *hold = hold.take().or(change);
                state.send_replace(EngineState::Down(SWITCHING.to_owned()));
                if let Some(line) = &mut lifeline {
                    line.finish(SWITCH_WAIT).await;
                    if !owners.wants_others() {
                        // Taken back in the meantime.
                        *hold = None;
                        let (engine, again) = Engine::with_users(socket, pid, who.clone(), Arc::clone(&line.users));
                        *line = again;
                        state.send_replace(EngineState::Up(engine));
                        due.set(owners.due(&busy, say));
                        continue;
                    }
                }
                // The app reads from it that the engine is away (`front_door::engine_is_down`).
                log(format_args!("the TypeScript engine starts again, because a group changes its owner"));
                end(child).await;
                return Ended::Switch;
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
                    owners.worked();
                    *hold = None;
                    // A wish that was put off for this engine counts now.
                    due.set(owners.due(&busy, say));
                    continue;
                }
                Err(reason) => reason,
            },
            () = &mut keep_shut => continue,
            () = &mut long_start, if proving && !told => {
                told = true;
                log(format_args!(
                    "the TypeScript engine runs for {} s and does not answer yet",
                    LONG_START.as_secs()
                ));
                state.send_replace(EngineState::Down(OVERDUE.to_owned()));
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

/// What the program asks of an engine that is about to end for others. It is asked meanwhile whether it runs, as every
/// request does.
async fn last_words(old: &mut impl OldEngine, line: Option<&mut Lifeline>, child: &mut Child) {
    // One that never came up knows nothing.
    let Some(line) = line else {
        return;
    };
    let ending = old.ending();
    tokio::pin!(ending);
    loop {
        tokio::select! {
            () = &mut ending => return,
            Some(yes) = line.asked() => if runs(child) {
                let _ = yes.send(());
            },
        }
    }
}

/// Whether the engine can be ended now. Without calls nobody can ask it that.
async fn end_now(calls: Option<InternalCalls>) -> EndNow {
    match calls {
        Some(calls) => calls.why_not_end().await,
        None => EndNow::Free,
    }
}

fn runs(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

/// Waits until the engine that runs as process `pid` answers on `socket` as `who`, and gives the groups it says it has taken.
async fn prove(socket: &Path, pid: u32, who: &Identity) -> Result<Vec<String>, String> {
    let place = Place::Socket(socket.into());
    loop {
        let (asked, owns) =
            health::ask_groups(&place, Some(pid), who, Duration::from_secs(5)).await;
        match asked {
            Asked::Answered(HealthVerdict::Ours) => return Ok(owns),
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

/// An engine takes its groups before it listens, and names them when it proves itself. One that does not is not told of
/// owners by its start line.
fn same_release(table: &OwnerTable, owns: &[String]) -> Result<(), String> {
    let mut its = table.groups().filter(|g| g.owner() == Owner::Typescript);
    if its.all(|g| owns.iter().any(|name| name == Group::name(g))) {
        Ok(())
    } else {
        Err(OTHER_RELEASE.to_owned())
    }
}

const OTHER_RELEASE: &str = "it does not name its groups; lucid-engine-rs and the TypeScript engine are \
     from different releases, install LUCID again";

/// Why the engine is down once its start is overdue ([`LONG_START`]): who waits for it gives up then.
pub(crate) const OVERDUE: &str = "it does not answer yet";

/// Requests in this time are refused and not kept.
const SWITCHING: &str = "a group changes its owner";

/// Another program is where the engine should be.
pub(crate) const NOT_IT: &str = "the program on its socket is not the engine that was started";

/// Passes on both streams of the engine.
fn pass_outputs(child: &mut Child) {
    if let Some(output) = child.stdout.take() {
        tokio::spawn(pass_output(output));
    }
    if let Some(output) = child.stderr.take() {
        tokio::spawn(pass_output(output));
    }
}

/// Passes the engine's output on.
async fn pass_output(output: impl AsyncRead + Unpin) {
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
    async fn reasons(mut old: Old, last: impl Fn(&str) -> bool) -> Vec<String> {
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
            internal_token: None,
            chat: Arc::default(),
            personal_key: None,
        };
        let sockets = SocketFolder::new(&std::env::temp_dir().join("x".repeat(100)), 1);
        let sockets = sockets.expect("a name");
        let (state, mut seen) = watch::channel(EngineState::Down(String::new()));
        let (_, wanted) = watch::channel(OwnerTable::embedded());
        let (mut owners, _) = OwnerSwitch::new(&std::env::temp_dir(), wanted);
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
                _ = supervise(command, first, what, sockets, &mut old, &mut owners, state, std::future::pending()) => unreachable!(),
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
