// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a change of the settings asks of the running agent. When the TypeScript engine does not answer, it is asked
//! again as soon as it does.

use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::runtime::Handle;

use crate::internal::{CallError, InternalCalls};
use crate::log::log;

/// What the routes ask of the TypeScript engine. Each call blocks until it is done or has failed.
pub(crate) trait Agent: Send + Sync {
    /// Restarts the agent program, so that it starts with what is stored now.
    fn restart(&self);

    /// The same without ending the open chat.
    fn restart_keeping(&self);

    /// Makes the TypeScript engine read the stored credentials again, for itself and what it starts.
    fn reload_credentials(&self);

    /// Whether it runs and does not have the settings yet that it should have.
    fn is_behind(&self) -> bool {
        false
    }
}

/// How often it is looked whether the engine answers again.
const LOOK: Duration = Duration::from_secs(1);

/// One run of the engine, compared by its address.
type Run = Arc<dyn Any + Send + Sync>;

/// The calls [`Reminder`] makes. Each blocks.
pub(crate) trait Calls: Send + Sync + 'static {
    /// The engine that is up.
    fn up(&self) -> Option<Run>;
    /// Whether it answers at all.
    fn answers(&self) -> bool;
    fn call(&self, what: What) -> Result<(), CallError>;
}

/// Owed ones go out in this order: keys first, since an agent that restarts gets them from the engine, and a restart
/// that ends the chat last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum What {
    Reload,
    RestartKeeping,
    Restart,
}

/// The engine's internal calls, and the runtime they need on a thread of its own.
pub(crate) struct Internal(pub(crate) InternalCalls, pub(crate) Handle);

impl Calls for Internal {
    fn up(&self) -> Option<Run> {
        self.0.who_is_up().map(|who| -> Run { who })
    }

    fn answers(&self) -> bool {
        self.1.block_on(self.0.answers())
    }

    fn call(&self, what: What) -> Result<(), CallError> {
        self.1.block_on(async {
            match what {
                What::Reload => self.0.reload_credentials().await,
                What::RestartKeeping => self.0.restart_agent_keeping().await,
                What::Restart => self.0.restart_agent().await,
            }
        })
    }
}

/// The [`Agent`] that does not forget: what the engine did not get goes out once it answers again. An engine that was
/// started since read the settings at its start, so nothing is owed to it.
pub(crate) struct Reminder<C>(Arc<Shared<C>>);

struct Shared<C> {
    calls: C,
    look: Duration,
    owed: Mutex<Owed>,
}

#[derive(Default)]
struct Owed {
    what: Vec<What>,
    /// The engine it is owed to; `None` for the next one, when none was up.
    run: Option<Run>,
    /// Counts what came to be owed, so that a call that began before does not settle it.
    times: u64,
    /// A thread looks after it.
    looking: bool,
}

impl<C: Calls> Reminder<C> {
    pub(crate) fn new(calls: C) -> Self {
        Self::looking(calls, LOOK)
    }

    fn looking(calls: C, look: Duration) -> Self {
        Self(Arc::new(Shared {
            calls,
            look,
            owed: Mutex::default(),
        }))
    }

    fn ask(&self, what: What) {
        let run = self.0.calls.up();
        if self.0.ask(what) {
            return;
        }
        let mut owed = self.0.owed();
        if !same(owed.run.as_ref(), run.as_ref()) {
            owed.what.clear();
            owed.run = run;
        }
        owed.times += 1;
        if !owed.what.contains(&what) {
            owed.what.push(what);
        }
        if !std::mem::replace(&mut owed.looking, true) {
            let shared = Arc::clone(&self.0);
            std::thread::spawn(move || shared.look_after());
        }
    }
}

impl<C: Calls> Agent for Reminder<C> {
    fn restart(&self) {
        self.ask(What::Restart);
    }

    fn restart_keeping(&self) {
        self.ask(What::RestartKeeping);
    }

    fn reload_credentials(&self) {
        self.ask(What::Reload);
    }

    fn is_behind(&self) -> bool {
        let owed = self.0.owed();
        !owed.what.is_empty()
            && owed.run.is_some()
            && same(owed.run.as_ref(), self.0.calls.up().as_ref())
    }
}

impl<C: Calls> Shared<C> {
    fn owed(&self) -> MutexGuard<'_, Owed> {
        self.owed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks once. `false` when the engine did not get it, as far as anyone knows.
    fn ask(&self, what: What) -> bool {
        let times = self.owed().times;
        match self.calls.call(what) {
            Err(e @ (CallError::NotSent(_) | CallError::NoAnswer(_))) => {
                log(format_args!("settings: {what:?} waits for the engine: {e}"));
                return false;
            }
            Err(e) => log(format_args!("settings: {what:?} was not done: {e}")),
            Ok(()) => {}
        }
        let mut owed = self.owed();
        if owed.times == times {
            owed.what.retain(|w| *w != what);
        }
        true
    }

    /// Until nothing is owed.
    fn look_after(&self) {
        loop {
            std::thread::sleep(self.look);
            let up = self.calls.up();
            let next = {
                let mut owed = self.owed();
                if up.is_some() && owed.run.is_some() && !same(owed.run.as_ref(), up.as_ref()) {
                    owed.what.clear();
                }
                let Some(next) = owed.what.iter().min() else {
                    *owed = Owed {
                        times: owed.times,
                        ..Owed::default()
                    };
                    return;
                };
                *next
            };
            // One that hangs would do each of the calls that pile up.
            if up.is_some() && self.calls.answers() {
                self.ask(next);
            }
        }
    }
}

fn same(a: Option<&Run>, b: Option<&Run>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[derive(Default)]
    struct Engine {
        up: Option<Run>,
        hangs: bool,
        got: Vec<What>,
    }

    type Fake = Arc<Mutex<Engine>>;

    impl Calls for Fake {
        fn up(&self) -> Option<Run> {
            self.lock().expect("no panic").up.clone()
        }
        fn answers(&self) -> bool {
            !self.lock().expect("no panic").hangs
        }
        fn call(&self, what: What) -> Result<(), CallError> {
            let mut engine = self.lock().expect("no panic");
            if engine.hangs || engine.up.is_none() {
                return Err(CallError::NoAnswer("it took too long".into()));
            }
            engine.got.push(what);
            Ok(())
        }
    }

    /// An engine that is up and hangs.
    fn start() -> (Fake, Reminder<Fake>) {
        let engine = Fake::default();
        set(&engine, |e| {
            e.up = Some(Arc::new(1));
            e.hangs = true;
        });
        let agent = Reminder::looking(Arc::clone(&engine), Duration::from_millis(5));
        (engine, agent)
    }

    fn set(engine: &Fake, change: impl FnOnce(&mut Engine)) {
        change(&mut engine.lock().expect("no panic"));
    }

    fn got(engine: &Fake) -> Vec<What> {
        engine.lock().expect("no panic").got.clone()
    }

    fn settles(agent: &Reminder<Fake>) {
        let start = Instant::now();
        while agent.0.owed().looking {
            assert!(start.elapsed() < Duration::from_secs(10), "it still looks");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn an_engine_that_answers_is_asked_once() {
        let (engine, agent) = start();
        set(&engine, |e| e.hangs = false);
        agent.reload_credentials();
        agent.restart();
        assert!(!agent.is_behind());
        assert!(!agent.0.owed().looking);
        assert_eq!(got(&engine), [What::Reload, What::Restart]);
    }

    #[test]
    fn one_that_hangs_is_asked_again_when_it_answers() {
        let (engine, agent) = start();
        agent.restart();
        agent.reload_credentials();
        agent.restart();
        std::thread::sleep(Duration::from_millis(50));
        assert!(agent.is_behind());
        assert_eq!(got(&engine), []);
        set(&engine, |e| e.hangs = false);
        settles(&agent);
        assert!(!agent.is_behind());
        assert_eq!(got(&engine), [What::Reload, What::Restart]);
    }

    #[test]
    fn a_new_engine_is_not_asked_for_what_the_one_before_missed() {
        let (engine, agent) = start();
        agent.restart();
        set(&engine, |e| {
            e.up = Some(Arc::new(2));
            e.hangs = false;
        });
        assert!(!agent.is_behind());
        settles(&agent);
        assert_eq!(got(&engine), []);
    }

    #[test]
    fn a_change_while_none_is_up_goes_to_the_next() {
        let (engine, agent) = start();
        set(&engine, |e| e.hangs = false);
        set(&engine, |e| e.up = None);
        agent.restart();
        assert!(!agent.is_behind(), "no agent runs with old settings");
        set(&engine, |e| e.up = Some(Arc::new(2)));
        settles(&agent);
        assert_eq!(got(&engine), [What::Restart]);
    }
}
