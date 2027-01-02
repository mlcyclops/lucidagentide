// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The client of the sidecar (`ScannerClient`): one request at a time, a sidecar that hangs is killed, one
//! that died is started again after a pause that doubles while it keeps dying.
//!
//! A scan's request has an id nobody can write in advance, so a line the sidecar wrote before it had the
//! request answers nothing.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::gate::Finding;
use super::sidecar::{Outcome, Reply, Sidecar, exited};
use super::start::{python_for, resolve_sidecar_dir, scanner_spawn_spec};
use crate::jsnode::host_platform;

const RESTART_MIN: Duration = Duration::from_millis(500);
const RESTART_MAX: Duration = Duration::from_secs(30);

/// What bounds one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain settings record")]
pub struct Limits {
    /// How long the sidecar has to answer before it is killed.
    pub timeout: Duration,
    /// The most bytes one line of the sidecar may have; a longer one is passed over like one that is not
    /// JSON.
    pub max_answer: u64,
}

impl Default for Limits {
    /// 5 s, and 64 MiB: an answer lists every finding, so a text full of them has a long one.
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(5000),
            max_answer: 64 << 20,
        }
    }
}

/// One scan worth waiting for (`ScanWait`), the first of an import or one that got no answer before: a sidecar
/// that just ended is started again after its pause, and the answer may take `timeout`. Setting `cancel` gives
/// the wait up and leaves the sidecar running.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "a plain settings record")]
pub struct Wait<'a> {
    /// How long the scanner has for its answer.
    pub timeout: Duration,
    /// Set to stop waiting.
    pub cancel: Option<&'a AtomicBool>,
}

impl Wait<'_> {
    pub(super) fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

/// How often a wait looks whether it was given up.
pub(super) const CANCEL_STEP: Duration = Duration::from_millis(50);

/// Why there is no scan of a text (`ScanUnavailableError`). The gate blocks on it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{why}")]
pub struct ScanUnavailable {
    why: String,
    answered: bool,
}

impl ScanUnavailable {
    /// No answer came.
    pub(super) fn new(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            answered: false,
        }
    }

    /// The scanner answered, and not with a scan.
    pub(super) fn reply(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            answered: true,
        }
    }

    pub(super) fn malformed() -> Self {
        Self::reply("malformed scan response")
    }

    /// True when the scanner answered, with an error or a broken reply; false when no answer came.
    pub fn answered(&self) -> bool {
        self.answered
    }
}

/// The sidecar's answer for one text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanAnswer {
    findings: Vec<Finding>,
    scanner_version: String,
}

impl ScanAnswer {
    /// What the scanner found, in the order of the text.
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// The scanner that answered.
    pub fn scanner_version(&self) -> &str {
        &self.scanner_version
    }

    pub(super) fn into_findings(self) -> Vec<Finding> {
        self.findings
    }
}

/// The client of the Python scanner sidecar (`ScannerClient`). The first scan starts the sidecar; dropping
/// the client kills it, and a sidecar whose engine is gone ends when its input does.
///
/// All calls block. Requests go one at a time: a call waits for the one before it, and its own time starts
/// when its request is sent.
pub struct Scanner {
    env: HashMap<String, String>,
    repo: String,
    limits: Limits,
    state: Mutex<State>,
}

const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Scanner>();
};

impl std::fmt::Debug for Scanner {
    /// Without the environment, which holds whatever the user's does.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scanner")
            .field("repo", &self.repo)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct State {
    sidecar: Option<Sidecar>,
    /// Why the last sidecar ended, or was not started.
    down: Option<Down>,
    /// The pause before the next start; zero after an answer.
    backoff: Duration,
    /// The requests sent so far: the next one's id is one more.
    sent: u64,
    stopped: bool,
}

struct Down {
    why: String,
    restart_at: Instant,
}

impl Down {
    fn refusal(&self) -> ScanUnavailable {
        ScanUnavailable::new(format!(
            "scanner not running (last exit: {}; restart pending)",
            self.why
        ))
    }
}

impl State {
    /// Records that no sidecar runs since `at`, and how long until the next start.
    fn down(&mut self, why: String, at: Instant) -> &Down {
        self.backoff = next_backoff(self.backoff);
        self.down.insert(Down {
            why,
            restart_at: at + self.backoff,
        })
    }

    /// Notices a sidecar that ended since the last request.
    fn reap(&mut self) {
        if let Some(sidecar) = &mut self.sidecar
            && let Ok(Some(status)) = sidecar.try_wait()
        {
            let at = sidecar.ended().unwrap_or_else(Instant::now);
            self.sidecar = None;
            self.down(exited(status), at);
        }
    }
}

fn next_backoff(last: Duration) -> Duration {
    (last * 2).clamp(RESTART_MIN, RESTART_MAX)
}

enum NotStarted {
    /// Nothing to start, and why.
    Missing(String),
    /// The program did not start.
    Spawn(std::io::Error),
}

impl Scanner {
    /// A client that starts the sidecar of `env` (`LUCID_SCANNER_DIR`, `SCANNER_PYTHON`, PATH) and of the
    /// repo at `repo`. Nothing is started before the first request.
    pub fn new(env: HashMap<String, String>, repo: impl Into<String>, limits: Limits) -> Self {
        Self {
            env,
            repo: repo.into(),
            limits,
            state: Mutex::default(),
        }
    }

    /// Scans `text`.
    ///
    /// # Errors
    /// Every way of not getting a well-formed answer: the client is stopped, the system gives no random
    /// id, no folder or no Python, a sidecar that does not start or ends, an `error` answer, a malformed
    /// one, or none in time.
    ///
    /// # Panics
    /// When an earlier call panicked while it held the client. [`super::scan_and_decide`] blocks then.
    pub fn scan(&self, text: &str) -> Result<ScanAnswer, ScanUnavailable> {
        self.scan_waiting(text, None)
    }

    /// [`Self::scan`], and with `wait` a scan that is worth waiting for.
    ///
    /// # Errors
    /// As [`Self::scan`], and when the wait was given up.
    ///
    /// # Panics
    /// As [`Self::scan`].
    pub fn scan_waiting(
        &self,
        text: &str,
        wait: Option<&Wait<'_>>,
    ) -> Result<ScanAnswer, ScanUnavailable> {
        let unguessable = getrandom::u64()
            .map_err(|e| ScanUnavailable::new(format!("no random request id: {e}")))?;
        let reply = self.request(text, &format!("-{unguessable:016x}"), wait)?;
        let findings = reply
            .findings
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<_, _>>()
            .map_err(|_| ScanUnavailable::malformed())?;
        Ok(ScanAnswer {
            findings,
            scanner_version: reply.scanner_version,
        })
    }

    /// Asks for a scan of `text` and reads only that it was answered, for the check before a session
    /// starts. It says nothing about the text, and its id is the request's count alone (`s1` first).
    ///
    /// # Errors
    /// As [`Self::scan`], without looking into the findings.
    ///
    /// # Panics
    /// As [`Self::scan`].
    pub fn check(&self, text: &str) -> Result<(), ScanUnavailable> {
        self.request(text, "", None).map(drop)
    }

    /// The process id of the sidecar that runs, when one does.
    ///
    /// # Panics
    /// As [`Self::scan`].
    pub fn running_pid(&self) -> Option<u32> {
        let mut state = self.state.lock().expect("lock poisoned");
        state.reap();
        state.sidecar.as_ref().map(Sidecar::pid)
    }

    /// Kills the sidecar, and no request starts another. Waits for a request that is under way.
    ///
    /// # Panics
    /// As [`Self::scan`].
    pub fn stop(&self) {
        let mut state = self.state.lock().expect("lock poisoned");
        state.stopped = true;
        state.sidecar = None;
    }

    /// Sleeps out the pause before a restart, as far as `wait` allows.
    fn pause(&self, wait: &Wait<'_>) {
        let due = {
            let mut state = self.state.lock().expect("lock poisoned");
            state.reap();
            match &state.down {
                Some(down) if state.sidecar.is_none() => down.restart_at,
                _ => return,
            }
        };
        let end = Instant::now()
            .checked_add(wait.timeout)
            .map_or(due, |end| end.min(due));
        while !wait.cancelled() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(CANCEL_STEP));
        }
    }

    /// Sends `text` under the id `s<count><id_end>`.
    fn request(
        &self,
        text: &str,
        id_end: &str,
        wait: Option<&Wait<'_>>,
    ) -> Result<Reply, ScanUnavailable> {
        if let Some(wait) = wait {
            self.pause(wait);
            if wait.cancelled() {
                return Err(ScanUnavailable::new("scan cancelled"));
            }
        }
        let timeout = wait.map_or(self.limits.timeout, |w| w.timeout);
        let mut state = self.state.lock().expect("lock poisoned");
        if state.stopped {
            return Err(ScanUnavailable::new("scanner not running"));
        }
        state.reap();
        let mut sidecar = if let Some(running) = state.sidecar.take() {
            running
        } else {
            if let Some(down) = &state.down
                && Instant::now() < down.restart_at
            {
                return Err(down.refusal());
            }
            match self.start() {
                Ok(started) => started,
                Err(NotStarted::Missing(why)) => {
                    let why = format!("not started: {why}");
                    return Err(state.down(why, Instant::now()).refusal());
                }
                // What the TypeScript's scan finds then: no pipe to write to.
                Err(NotStarted::Spawn(e)) => {
                    state.down(format!("spawn error: {e}"), Instant::now());
                    return Err(ScanUnavailable::new("scanner stdin not writable"));
                }
            }
        };
        state.sent += 1;
        let id = format!("s{}{id_end}", state.sent);
        match sidecar.ask(&id, text, timeout, wait.and_then(|w| w.cancel)) {
            Outcome::Answered(reply) => {
                if reply.is_ok() {
                    state.backoff = Duration::ZERO;
                }
                state.sidecar = Some(sidecar);
                reply
            }
            Outcome::TimedOut => {
                drop(sidecar);
                let ms = timeout.as_millis();
                state.down(format!("no response within {ms}ms, killed"), Instant::now());
                Err(ScanUnavailable::new(format!("scan timeout after {ms}ms")))
            }
            // Its late answer has an id no later request waits for.
            Outcome::Cancelled => {
                state.sidecar = Some(sidecar);
                Err(ScanUnavailable::new("scan cancelled"))
            }
            Outcome::Ended(why) => {
                let error = ScanUnavailable::new(format!("scanner sidecar unavailable: {why}"));
                state.down(why, Instant::now());
                Err(error)
            }
        }
    }

    fn start(&self) -> Result<Sidecar, NotStarted> {
        let folder = resolve_sidecar_dir(&self.env, &self.repo);
        if !folder.usable {
            return Err(NotStarted::Missing(folder.note));
        }
        let py = python_for(&self.env, &folder.dir).map_err(NotStarted::Missing)?;
        let spec = scanner_spawn_spec(&py, &folder.dir, &self.env, host_platform());
        Sidecar::spawn(&spec, self.limits.max_answer).map_err(NotStarted::Spawn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pause_before_a_restart_is_half_a_second_and_doubles_up_to_30_s() {
        let mut pause = Duration::ZERO;
        let pauses: Vec<u128> = std::iter::from_fn(|| {
            pause = next_backoff(pause);
            Some(pause.as_millis())
        })
        .take(9)
        .collect();
        assert_eq!(
            pauses,
            [500, 1000, 2000, 4000, 8000, 16_000, 30_000, 30_000, 30_000]
        );
    }
}
