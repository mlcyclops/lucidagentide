// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The managed whisper-server, started by the first clip that needs it and stopped when idle
//! (`docs/parity/lean-start.md`): a port of `IdleStop` and `WhisperOnDemand` of `desktop/lean_start.ts`, with two
//! inputs of its own, [`WhisperOnDemand::keep_up`] and [`WhisperOnDemand::released`].
//!
//! What is done with the server is [`Effects`]. The time is tokio's clock, which a test pauses. A start and the wait
//! for the idle stop are tasks of a tokio runtime, which every call but [`WhisperOnDemand::new`] therefore needs.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until, timeout};

/// How long a clip waits for a start: above the 30 s that a start gives the server to answer.
pub(super) const START_WAIT: Duration = Duration::from_secs(45);

/// What the life of the server is made of. [`Self::wanted`], [`Self::owned`] and [`Self::stop`] may be called while
/// [`WhisperOnDemand`] holds its lock: they return soon and do not call into it.
pub(super) trait Effects: Send + Sync + 'static {
    /// Whether the settings ask for the managed server and this computer can run it.
    fn wanted(&self) -> bool;
    /// Whether a server answers on the managed port, no matter who started it.
    fn healthy(&self) -> impl Future<Output = bool> + Send;
    /// Starts the server; returns when it answers (`true`) or has failed. Its future may be dropped at any await
    /// ([`WhisperOnDemand::released`], which then calls [`Self::stop`]): `stop` ends what the start has set going by
    /// then, also outside the future, and nothing of it starts a server afterwards.
    fn start(&self) -> impl Future<Output = bool> + Send;
    /// Whether this engine started the server that runs.
    fn owned(&self) -> bool;
    /// Ends the server this engine started, also one whose start is under way. Returns when it is let go of.
    fn stop(&self);
}

/// The managed whisper-server while it is needed.
#[derive(Debug)]
pub(super) struct WhisperOnDemand<E> {
    inner: Arc<Inner<E>>,
    start_wait: Duration,
}

#[derive(Debug)]
struct Inner<E> {
    effects: E,
    idle: Duration,
    state: Mutex<State>,
}

#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about the clips, the share and the server"
)]
struct State {
    /// The clips that wait for the server or are transcribed.
    using: usize,
    /// A share that may edit is active.
    kept_up: bool,
    starts: Starts,
    /// The last start. It is under way while its channel is open.
    starting: Option<Starting>,
    /// Whether the last start got as far as [`Effects::start`], rather than only asking for a server that answers.
    entered: bool,
    last_use: Instant,
    /// Whether a task waits to stop the idle server.
    watching: bool,
    /// That task has stopped the server since the last start began.
    idled: bool,
}

/// Whether a clip may start the server, and wait for a start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Starts {
    Allowed,
    /// The user stopped the server in the settings.
    Stopped,
    /// The group is the other engine's. No way back.
    Released,
}

#[derive(Debug)]
struct Starting {
    /// Closed when the start has ended.
    ended: watch::Receiver<()>,
    task: JoinHandle<()>,
    /// A clip has waited for it in vain. No later clip waits for it.
    late: bool,
}

impl Starting {
    fn under_way(&self) -> bool {
        self.ended.has_changed().is_ok()
    }
}

/// One clip in use, until it is dropped: with its answer, or with a request that was given up.
#[derive(Debug)]
pub(super) struct Clip<E: Effects>(Arc<Inner<E>>);

impl<E: Effects> Drop for Clip<E> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.using -= 1;
        self.0.used(&mut state);
    }
}

impl<E: Effects> WhisperOnDemand<E> {
    /// A server that is stopped when nobody has used it for `idle`.
    pub(super) fn new(effects: E, idle: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                effects,
                idle,
                state: Mutex::new(State {
                    using: 0,
                    kept_up: false,
                    starts: Starts::Allowed,
                    starting: None,
                    entered: false,
                    last_use: Instant::now(),
                    watching: false,
                    idled: false,
                }),
            }),
            start_wait: START_WAIT,
        }
    }

    /// How long a clip waits for a start, in place of [`START_WAIT`].
    #[cfg(test)]
    fn start_wait(mut self, wait: Duration) -> Self {
        self.start_wait = wait;
        self
    }

    /// Runs `transcribe` with a [`Self::clip`] in use.
    #[cfg(test)]
    async fn with_server<T>(&self, transcribe: impl Future<Output = T>) -> T {
        let _clip = self.clip().await;
        transcribe.await
    }

    /// A clip is in use until what this returns is dropped, and the server is up for it when this returns (TS `use`).
    /// If it cannot be started, this returns all the same, and who transcribes says so.
    pub(super) async fn clip(&self) -> Clip<E> {
        self.inner.lock().using += 1;
        let clip = Clip(Arc::clone(&self.inner));
        self.ready().await;
        clip
    }

    async fn ready(&self) {
        let Some(mut ended) = self.start_to_wait_for() else {
            return;
        };
        if timeout(self.start_wait, ended.changed()).await.is_err()
            && let Some(starting) = &mut self.inner.lock().starting
            && starting.ended.same_channel(&ended)
        {
            starting.late = true;
        }
    }

    /// The end of the start a clip waits for: of the one under way, else of a new one if one is wanted.
    fn start_to_wait_for(&self) -> Option<watch::Receiver<()>> {
        let mut state = self.inner.lock();
        // Stopped by the user or released: no clip starts it or waits for it. Otherwise a start that is under way is
        // waited for, whatever the settings say about a new one meanwhile.
        if state.starts != Starts::Allowed {
            return None;
        }
        if let Some(starting) = state.starting.as_ref().filter(|s| s.under_way()) {
            return (!starting.late).then(|| starting.ended.clone());
        }
        if !self.inner.effects.wanted() {
            return None;
        }
        let (end, ended) = watch::channel(());
        let inner = Arc::clone(&self.inner);
        let task = tokio::spawn(async move {
            // Dropped with the task, however it ends.
            let _end = end;
            if !inner.effects.healthy().await && inner.enter_start() && inner.effects.start().await
            {
                // A start can outlast every clip and the wait for the idle stop, which found no server yet.
                let mut state = inner.lock();
                if !state.watching && !state.idled && state.using == 0 {
                    inner.used(&mut state);
                }
            }
        });
        state.entered = false;
        state.idled = false;
        state.starting = Some(Starting {
            ended: ended.clone(),
            task,
            late: false,
        });
        Some(ended)
    }

    /// The user started or stopped the server in the settings. Stopped means that no clip starts it again.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the one flag of TS `switched(on)`"
    )]
    pub(super) fn switched(&self, on: bool) {
        let mut state = self.inner.lock();
        if state.starts != Starts::Released {
            state.starts = if on { Starts::Allowed } else { Starts::Stopped };
        }
        if on {
            self.inner.used(&mut state);
        }
    }

    /// While `on`, a share that may edit is active and the server is not stopped for being idle. The idle time begins
    /// when that ends.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the state of the share, which the caller has as a flag"
    )]
    pub(super) fn keep_up(&self, on: bool) {
        let mut state = self.inner.lock();
        if state.kept_up == on {
            return;
        }
        state.kept_up = on;
        if !on {
            self.inner.used(&mut state);
        }
    }

    /// The group goes to the other engine, for good: a start under way ends, no new one begins and nothing is stopped
    /// for being idle any more. When this returns, the server of a start that was under way is stopped. Any other that
    /// runs is the caller's to stop: clips may be using it. A group that comes back gets a new `WhisperOnDemand`.
    pub(super) async fn released(&self) {
        let starting = {
            let mut state = self.inner.lock();
            state.starts = Starts::Released;
            state.starting.take().filter(Starting::under_way)
        };
        let Some(starting) = starting else {
            return;
        };
        starting.task.abort();
        // A task that is being polled goes on to its next await: only when it has ended does it spawn nothing more.
        let _ = starting.task.await;
        if self.inner.lock().entered {
            self.inner.effects.stop();
        }
    }
}

impl<E: Effects> Inner<E> {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that [`Effects::start`] is called now; `false`: released meanwhile, so it must not be.
    fn enter_start(&self) -> bool {
        let mut state = self.lock();
        state.entered = state.starts != Starts::Released;
        state.entered
    }

    /// The server is used now. One task waits for the idle stop while a server runs, none without it.
    fn used(self: &Arc<Self>, state: &mut State) {
        state.last_use = Instant::now();
        if !state.watching {
            state.watching = true;
            tokio::spawn(Arc::clone(self).stop_when_idle(state.last_use + self.idle));
        }
    }

    async fn stop_when_idle(self: Arc<Self>, mut at: Instant) {
        loop {
            sleep_until(at).await;
            // The last check and the stop are one step under the lock, so no clip begins in between.
            let mut state = self.lock();
            if state.starts == Starts::Released || !self.effects.owned() {
                state.watching = false; // the next use waits again
                return;
            }
            let now = Instant::now();
            if state.using > 0 || state.kept_up {
                state.last_use = now; // the idle time begins when the work ends
            }
            at = state.last_use + self.idle;
            if at <= now {
                state.watching = false;
                state.idled = true;
                self.effects.stop();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde::Serialize;
    use tokio::sync::Notify;
    use tokio::time::sleep;

    use super::*;

    const IDLE: Duration = ms(50);

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// The server and the settings, stood in for. `tests/whisper_on_demand.ts` has the same one.
    #[derive(Debug)]
    struct Server {
        born: Instant,
        world: Mutex<World>,
    }

    #[derive(Debug)]
    #[expect(
        clippy::struct_excessive_bools,
        reason = "the independent switches of a stand-in"
    )]
    struct World {
        /// Every call, with the time it was made.
        calls: Vec<(u128, String)>,
        wanted: bool,
        /// Settings that ask for no new server while one starts.
        unwanted_while_starting: bool,
        /// Another program's server answers on the port.
        foreign: bool,
        /// How long the question for a server that answers takes.
        probe: u64,
        /// How long a start takes; `None`: it never ends.
        takes: Option<u64>,
        comes_up: bool,
        /// This engine has a server process.
        spawned: bool,
        up: bool,
        starting: bool,
        /// Counts the ends of a server, so that a start whose server was ended brings none up.
        ended: u32,
        starts: u32,
        stops: u32,
    }

    impl Server {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                born: Instant::now(),
                world: Mutex::new(World {
                    calls: Vec::new(),
                    wanted: true,
                    unwanted_while_starting: false,
                    foreign: false,
                    probe: 0,
                    takes: Some(20),
                    comes_up: true,
                    spawned: false,
                    up: false,
                    starting: false,
                    ended: 0,
                    starts: 0,
                    stops: 0,
                }),
            })
        }

        fn world(&self) -> MutexGuard<'_, World> {
            self.world.lock().expect("lock poisoned")
        }

        fn call(&self, what: impl Into<String>) -> MutexGuard<'_, World> {
            let mut world = self.world();
            world
                .calls
                .push((self.born.elapsed().as_millis(), what.into()));
            world
        }

        fn end(world: &mut World) {
            world.spawned = false;
            world.up = false;
            world.ended += 1;
        }

        fn counts(&self) -> (u32, u32) {
            let world = self.world();
            (world.starts, world.stops)
        }

        fn up(&self) -> bool {
            self.world().up
        }
    }

    impl Effects for Arc<Server> {
        fn wanted(&self) -> bool {
            let world = self.call("wanted");
            world.wanted && !(world.unwanted_while_starting && world.starting)
        }

        async fn healthy(&self) -> bool {
            let (takes, answers) = {
                let world = self.call("healthy");
                (world.probe, world.up || world.foreign)
            };
            if takes > 0 {
                sleep(ms(takes)).await;
            }
            answers
        }

        async fn start(&self) -> bool {
            let (takes, comes_up, ended) = {
                let mut world = self.call("start");
                world.starts += 1;
                world.spawned = true;
                world.starting = true;
                (world.takes, world.comes_up, world.ended)
            };
            match takes {
                Some(takes) => sleep(ms(takes)).await,
                None => std::future::pending().await,
            }
            let mut world = self.world();
            world.starting = false;
            if world.ended == ended {
                world.up = comes_up;
                world.spawned = comes_up;
            }
            world.ended == ended && comes_up
        }

        fn owned(&self) -> bool {
            self.call("owned").spawned
        }

        fn stop(&self) {
            let mut world = self.call("stop");
            world.stops += 1;
            Server::end(&mut world);
        }
    }

    type Whisper = Arc<WhisperOnDemand<Arc<Server>>>;

    fn server() -> (Arc<Server>, Whisper) {
        let server = Server::new();
        let whisper = Arc::new(WhisperOnDemand::new(Arc::clone(&server), IDLE));
        (server, whisper)
    }

    /// A clip that takes `takes` ms. It says whether the server was up and how long it took.
    fn clip(
        server: &Arc<Server>,
        whisper: &Whisper,
        takes: u64,
    ) -> tokio::task::JoinHandle<(bool, u128)> {
        let (server, whisper) = (Arc::clone(server), Arc::clone(whisper));
        let at = Instant::now();
        tokio::spawn(async move {
            let up = whisper
                .with_server(async {
                    sleep(ms(takes)).await;
                    server.up()
                })
                .await;
            (up, at.elapsed().as_millis())
        })
    }

    async fn done(clip: tokio::task::JoinHandle<(bool, u128)>) -> (bool, u128) {
        clip.await.expect("the clip ran")
    }

    #[tokio::test(start_paused = true)]
    async fn first_clips_start_it_once_and_it_stops_when_idle_never_during_a_clip() {
        let (server, whisper) = server();
        let clips = [0, 0, 200].map(|takes| clip(&server, &whisper, takes));
        for running in clips {
            assert!(done(running).await.0);
        }
        assert_eq!(server.counts(), (1, 0));
        sleep(ms(49)).await;
        assert_eq!(server.counts(), (1, 0));
        sleep(ms(2)).await;
        assert_eq!(server.counts(), (1, 1));
        assert!(done(clip(&server, &whisper, 0)).await.0);
        assert_eq!(server.counts(), (2, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn another_programs_server_is_used_and_left_alone() {
        let (server, whisper) = server();
        server.world().foreign = true;
        done(clip(&server, &whisper, 0)).await;
        sleep(ms(120)).await;
        assert_eq!(server.counts(), (0, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn other_settings_or_a_server_the_user_stopped_no_clip_starts_it() {
        let (other, whisper) = server();
        other.world().wanted = false;
        done(clip(&other, &whisper, 0)).await;
        assert_eq!(other.counts(), (0, 0));

        let (server, whisper) = server();
        whisper.switched(false);
        done(clip(&server, &whisper, 0)).await;
        assert_eq!(server.counts().0, 0);
        whisper.switched(true);
        done(clip(&server, &whisper, 0)).await;
        assert_eq!(server.counts().0, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_clip_waits_for_the_start_under_way_also_when_no_new_start_is_wanted() {
        let (server, whisper) = server();
        {
            let mut world = server.world();
            world.unwanted_while_starting = true;
            world.takes = Some(40);
        }
        let first = clip(&server, &whisper, 0);
        sleep(ms(5)).await;
        assert!(server.world().starting);
        let second = clip(&server, &whisper, 0);
        assert_eq!(done(first).await, (true, 40));
        assert_eq!(done(second).await, (true, 35));
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_that_never_ends_holds_a_clip_for_the_limit_and_no_later_clip() {
        let server = Server::new();
        server.world().takes = None;
        let whisper = Arc::new(WhisperOnDemand::new(Arc::clone(&server), IDLE).start_wait(ms(80)));
        let (first, second) = (clip(&server, &whisper, 0), clip(&server, &whisper, 0));
        assert_eq!(done(first).await.1, 80);
        assert_eq!(done(second).await.1, 80);
        assert_eq!(done(clip(&server, &whisper, 0)).await.1, 0);
        whisper.switched(false);
        assert_eq!(done(clip(&server, &whisper, 0)).await.1, 0);
        assert_eq!(server.counts().0, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_clip_after_the_server_was_switched_off_does_not_wait_for_the_start_under_way() {
        let (server, whisper) = server();
        server.world().takes = Some(300);
        let first = clip(&server, &whisper, 0);
        sleep(ms(5)).await;
        whisper.switched(false);
        assert_eq!(done(clip(&server, &whisper, 0)).await.1, 0);
        assert_eq!(done(first).await.1, 300);
    }

    #[tokio::test(start_paused = true)]
    async fn a_clip_that_is_given_up_does_not_keep_the_server() {
        let (server, whisper) = server();
        let running = clip(&server, &whisper, 1_000);
        sleep(ms(30)).await;
        running.abort();
        sleep(IDLE + ms(1)).await;
        assert_eq!(server.counts(), (1, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_share_that_may_edit_holds_off_the_idle_stop() {
        let (server, whisper) = server();
        done(clip(&server, &whisper, 0)).await;
        whisper.keep_up(true);
        sleep(IDLE * 10 + ms(7)).await;
        assert_eq!(server.counts(), (1, 0));
        whisper.keep_up(false);
        sleep(ms(40)).await;
        whisper.keep_up(false); // said again: the idle time does not begin again
        sleep(ms(9)).await;
        assert_eq!(server.counts(), (1, 0));
        sleep(ms(2)).await;
        assert_eq!(server.counts(), (1, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn released_ends_the_start_under_way_and_no_new_one_begins() {
        let (server, whisper) = server();
        server.world().takes = None;
        let waiting = clip(&server, &whisper, 0);
        sleep(ms(5)).await;
        whisper.released().await;
        assert_eq!(done(waiting).await, (false, 5));
        assert_eq!(server.counts(), (1, 1));
        whisper.switched(true);
        assert_eq!(done(clip(&server, &whisper, 0)).await.1, 0);
        whisper.released().await;
        assert_eq!(server.counts(), (1, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn released_leaves_a_server_that_runs_to_the_caller() {
        let (server, whisper) = server();
        done(clip(&server, &whisper, 0)).await;
        whisper.released().await;
        sleep(IDLE * 10).await;
        assert_eq!(server.counts(), (1, 0));
        assert!(server.up());
    }

    #[tokio::test(start_paused = true)]
    async fn released_while_a_clip_asks_for_the_server_leaves_it_to_the_clip_that_uses_it() {
        let (server, whisper) = server();
        let first = clip(&server, &whisper, 1_000);
        sleep(ms(30)).await;
        server.world().probe = 500;
        let second = clip(&server, &whisper, 0);
        sleep(ms(5)).await;
        whisper.released().await;
        assert_eq!(server.counts(), (1, 0));
        assert_eq!(done(second).await, (true, 5));
        assert!(done(first).await.0);
    }

    /// A server whose process appears a while into one poll of its start, which then waits for it to answer.
    #[derive(Debug, Default)]
    struct SlowSpawn {
        spawning: Notify,
        runs: AtomicBool,
    }

    impl Effects for Arc<SlowSpawn> {
        fn wanted(&self) -> bool {
            true
        }

        fn healthy(&self) -> impl Future<Output = bool> + Send {
            std::future::ready(false)
        }

        async fn start(&self) -> bool {
            self.spawning.notify_one();
            std::thread::sleep(ms(2)); // the poll that an abort cannot interrupt
            self.runs.store(true, Ordering::SeqCst);
            std::future::pending().await
        }

        fn owned(&self) -> bool {
            self.runs.load(Ordering::SeqCst)
        }

        fn stop(&self) {
            self.runs.store(false, Ordering::SeqCst);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn released_during_a_spawn_leaves_no_server() {
        for run in 0..100 {
            let server = Arc::new(SlowSpawn::default());
            let whisper = Arc::new(WhisperOnDemand::new(Arc::clone(&server), IDLE));
            let clip = {
                let whisper = Arc::clone(&whisper);
                tokio::spawn(async move { whisper.with_server(async {}).await })
            };
            server.spawning.notified().await;
            whisper.released().await;
            clip.await.expect("the clip ran"); // it goes on when the start's task has ended
            assert!(!server.owned(), "run {run} left a server");
        }
    }

    // The same scripts of events through `desktop/lean_start.ts` and this module. All times are whole seconds plus, for
    // an event, its number, and the start limit ends on a half second: no two events and no unrelated timers fall on
    // the same moment, where the two runtimes may order them differently.

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase", tag = "op")]
    enum Op {
        Clip { takes: u64 },
        Switched { on: bool },
        Wanted { on: bool },
        Foreign { on: bool },
        NextStart { takes: Option<u64>, comes_up: bool },
        Die,
    }

    #[derive(Serialize)]
    struct Event {
        at: u64,
        #[serde(flatten)]
        op: Op,
    }

    #[derive(Serialize)]
    struct Script {
        idle: u64,
        wait: u64,
        events: Vec<Event>,
    }

    /// Long after the last event of a script.
    const AFTER: u64 = 100_000;

    /// A seeded source of scripts.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }

        fn flip(&mut self) -> bool {
            self.below(2) == 0
        }
    }

    fn script(rng: &mut Rng) -> Script {
        let mut at = 0;
        let events = (1..=3 + rng.below(20))
            .map(|number| {
                let gap = if rng.flip() { 2 } else { 9 };
                at += 1 + rng.below(gap);
                let op = match rng.below(20) {
                    0..10 => Op::Clip {
                        takes: rng.below(6) * 1_000,
                    },
                    10..12 => Op::Switched { on: rng.flip() },
                    12 => Op::Wanted { on: rng.flip() },
                    13 => Op::Foreign {
                        on: rng.below(4) == 0,
                    },
                    14..18 => Op::NextStart {
                        takes: (rng.below(8) > 0).then(|| rng.below(8) * 1_000),
                        comes_up: rng.below(4) > 0,
                    },
                    _ => Op::Die,
                };
                Event {
                    at: at * 1_000 + number,
                    op,
                }
            })
            .collect();
        Script {
            idle: (1 + rng.below(6)) * 1_000,
            wait: (1 + rng.below(9)) * 1_000 + 500,
            events,
        }
    }

    async fn run(script: &Script) -> Vec<(u128, String)> {
        let server = Server::new();
        let whisper = Arc::new(
            WhisperOnDemand::new(Arc::clone(&server), ms(script.idle)).start_wait(ms(script.wait)),
        );
        let born = server.born;
        let mut clips = 0;
        for event in &script.events {
            sleep_until(born + ms(event.at)).await;
            match event.op {
                Op::Clip { takes } => {
                    clips += 1;
                    let (server, whisper, n) = (Arc::clone(&server), Arc::clone(&whisper), clips);
                    tokio::spawn(async move {
                        whisper
                            .with_server(async {
                                let up = server.up();
                                drop(server.call(format!("clip {n} begins, up {up}")));
                                if takes > 0 {
                                    sleep(ms(takes)).await;
                                }
                                drop(server.call(format!("clip {n} ends")));
                            })
                            .await;
                    });
                }
                Op::Switched { on } => whisper.switched(on),
                Op::Wanted { on } => server.world().wanted = on,
                Op::Foreign { on } => server.world().foreign = on,
                Op::NextStart { takes, comes_up } => {
                    let mut world = server.world();
                    world.takes = takes;
                    world.comes_up = comes_up;
                }
                Op::Die => Server::end(&mut server.world()),
            }
        }
        sleep(ms(AFTER)).await;
        std::mem::take(&mut server.world().calls)
    }

    /// The clips that one start lets go on do so in the order of the runtime, which the two do not share: neighbouring
    /// clip lines of one moment are sorted, every other line keeps its place.
    fn ordered(mut calls: Vec<(u128, String)>) -> Vec<(u128, String)> {
        for run in calls
            .chunk_by_mut(|a, b| a.0 == b.0 && a.1.starts_with("clip") && b.1.starts_with("clip"))
        {
            run.sort();
        }
        calls
    }

    fn typescript(scripts: &[Script]) -> Vec<Vec<(u128, String)>> {
        let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/whisper_on_demand.ts");
        let mut bun = Command::new("bun")
            .arg(runner)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("bun is on PATH");
        let input = serde_json::to_vec(&serde_json::json!({ "after": AFTER, "scripts": scripts }))
            .expect("JSON");
        bun.stdin
            .take()
            .expect("piped")
            .write_all(&input)
            .expect("written");
        let out = bun.wait_with_output().expect("bun ran");
        assert!(out.status.success(), "bun: {}", out.status);
        serde_json::from_slice(&out.stdout).expect("the calls")
    }

    #[tokio::test(start_paused = true)]
    async fn the_same_events_give_the_calls_of_the_typescript() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let scripts: Vec<Script> = (0..2_000).map(|_| script(&mut rng)).collect();
        let theirs = typescript(&scripts);
        assert_eq!(theirs.len(), scripts.len(), "a log for each script");
        for (n, (script, theirs)) in scripts.iter().zip(theirs).enumerate() {
            assert_eq!(
                ordered(run(script).await),
                ordered(theirs),
                "script {n}: {}",
                serde_json::to_string(script).expect("JSON")
            );
        }
    }
}
