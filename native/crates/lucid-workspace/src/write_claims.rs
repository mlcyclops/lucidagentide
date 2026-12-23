// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Two workers wait for each other only on the SAME file (P-WAIT.1).
//!
//! The unit is a file and the moment is the write: a write claims its files for the caller's running
//! turn, another session's write to a claimed file waits until that turn ends, and
//! `WriteClaims::end_turn` drops the turn's claims. Reads and writes to other files never wait. A
//! wait is bounded by the caller, and two sessions waiting on each other's files are refused at once
//! instead of being left to time out.
//!
//! `WriteClaims::acquire` blocks the calling thread while it waits. Neither callback (`on_wait`, the
//! running probe) is called under the lock.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::ser::{Serialize, SerializeStruct, Serializer};

use crate::git_broker::w;
use crate::js::posix_normalize;

/// The longest one write may wait in the engine. omp fails a `tool_call` hook that runs past 30 s, so
/// the hook's own ask plus its network slack must stay under that.
pub const WRITE_WAIT_MAX: Duration = Duration::from_secs(25);

/// Which platform's path rules key a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "node has these two path flavours")]
pub enum PathRules {
    /// `path.posix`.
    Posix,
    /// `path.win32`: drive letters and either separator; keys are case-folded (NTFS).
    Windows,
}

impl PathRules {
    /// The rules of the host this engine runs on.
    pub const HOST: PathRules = if cfg!(windows) {
        PathRules::Windows
    } else {
        PathRules::Posix
    };
}

/// Canonical key for a checkout path: forward slashes, duplicate separators collapsed (a leading `//`
/// of a UNC share kept), trailing separator dropped unless the path is a root, lowercase under
/// [`PathRules::Windows`].
// Belongs to desktop/checkout_owners.ts (`normalizeCheckoutPath`), which is not ported yet.
pub fn normalize_checkout_path(p: &str, rules: PathRules) -> String {
    let is_sep = |c: char| c == '/' || c == '\\';
    let unc = p.chars().take(2).filter(|&c| is_sep(c)).count() == 2;
    let mut s = String::with_capacity(p.len() + 1);
    if unc {
        s.push('/');
    }
    let mut after_sep = false;
    for c in p.chars() {
        let sep = is_sep(c);
        if !(sep && after_sep) {
            s.push(if sep { '/' } else { c });
        }
        after_sep = sep;
    }
    while s.len() > 1 && s.ends_with('/') && !is_drive_root(&s) {
        s.pop();
    }
    match rules {
        PathRules::Windows => s.to_lowercase(),
        PathRules::Posix => s,
    }
}

/// `/^[A-Za-z]:\/$/`
fn is_drive_root(s: &str) -> bool {
    matches!(s.as_bytes(), [d, b':', b'/'] if d.is_ascii_alphabetic())
}

fn process_cwd() -> String {
    // node throws when the current folder is gone; "/" keys such a path consistently instead.
    std::env::current_dir().map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned())
}

/// `isAbsolute(p) ? resolve(p) : resolve(cwd, p)` under `rules`.
fn resolve(cwd: &str, p: &str, rules: PathRules) -> String {
    match rules {
        PathRules::Windows if w::is_absolute(p) => w::resolve(&[p]),
        PathRules::Windows => w::resolve(&[cwd, p]),
        PathRules::Posix => {
            let joined = if p.starts_with('/') {
                p.to_owned()
            } else if cwd.starts_with('/') {
                format!("{cwd}/{p}")
            } else {
                format!("{}/{cwd}/{p}", process_cwd())
            };
            let mut out = posix_normalize(&joined);
            if out.len() > 1 && out.ends_with('/') {
                out.pop();
            }
            out
        }
    }
}

/// `basename(key) || key`.
fn file_name(key: &str, rules: PathRules) -> String {
    let base = match rules {
        PathRules::Windows => w::basename(key),
        PathRules::Posix => key
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned(),
    };
    if base.is_empty() {
        key.to_owned()
    } else {
        base
    }
}

/// A session that writes files.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Claimant {
    /// Session id.
    pub id: String,
    /// Session name, as the operator or the engine chose it.
    pub name: String,
}

/// What a waiting worker is told.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct WaitView {
    /// The session holding the file.
    pub on: Claimant,
    /// A basename only: this view reaches phone guests, who get no file paths.
    pub file: String,
}

/// Why a write was not admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the three TS verdicts")]
pub enum HeldWhy {
    /// The holder was still running when the wait bound ran out.
    Busy,
    /// The holder is itself waiting on a file the asker claimed.
    Deadlock,
    /// The asker's own turn ended (Stop) while it waited.
    Ended,
}

/// A refused write.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Held {
    /// The session holding the file.
    pub on: Claimant,
    /// Basename of the held file.
    pub file: String,
    /// Why the write was not admitted.
    pub why: HeldWhy,
}

/// The answer to [`WriteClaims::acquire`]; serializes to the TS `{ held, on, file, why }` shape.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a held verdict must block the write"]
#[expect(clippy::exhaustive_enums, reason = "held or not")]
pub enum WriteVerdict {
    /// The write may run: every file is claimed for the caller, unless the caller's own turn ended
    /// meanwhile, which leaves nothing claimed.
    Claimed,
    /// Another session holds one of them; nothing was claimed.
    Held(Held),
}

impl Serialize for WriteVerdict {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("WriteVerdict", 4)?;
        match self {
            WriteVerdict::Claimed => s.serialize_field("held", &false)?,
            WriteVerdict::Held(h) => {
                s.serialize_field("held", &true)?;
                s.serialize_field("on", &h.on)?;
                s.serialize_field("file", &h.file)?;
                s.serialize_field("why", &h.why)?;
            }
        }
        s.end()
    }
}

/// The text a refused write hands the model: who holds the file (name and session id, which
/// `checkin_send` takes) and what to do instead.
pub fn write_refusal(held: &Held, waited: Duration) -> String {
    let Held { on, file, why } = held;
    let id = &on.id;
    let who = format!("\"{}\" (session id \"{id}\")", on.name);
    match why {
        HeldWhy::Deadlock => format!(
            "{file} is being edited by {who}, which is itself waiting for a file you are editing, so \
             waiting here would deadlock. Call checkin_send to \"{id}\" to agree who goes first, or \
             leave {file} for later."
        ),
        HeldWhy::Ended => {
            format!("Your turn ended while this write waited for {who} to finish with {file}.")
        }
        HeldWhy::Busy => format!(
            "{file} is being edited by {who}, whose turn is still running (waited {} s). Work on \
             other files first and retry this edit later, or call checkin_send to \"{id}\" to \
             coordinate. Do not change {file} another way (a shell command, a copy) to get around \
             this.",
            (waited.as_millis() + 500) / 1000
        ),
    }
}

struct Claim {
    owner: Claimant,
    /// Tells a re-claim from the claim a probe was asked about.
    seq: u64,
}

/// One `acquire` in progress.
struct Pending {
    me: String,
    /// The holder it waits for; `None` while it is not waiting.
    on: Option<String>,
    /// The holder's turn ended: look again.
    retry: bool,
    /// The caller's own turn ended.
    ended: bool,
}

#[derive(Default)]
struct State {
    claims: HashMap<String, Claim>,
    pending: HashMap<u64, Pending>,
    next: u64,
}

impl State {
    fn ticket(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Does `from` wait, directly or through other waiters, on `to`?
    fn reaches(&self, from: &str, to: &str) -> bool {
        let mut seen = HashSet::new();
        let mut stack = vec![from];
        while let Some(id) = stack.pop() {
            if id == to {
                return true;
            }
            if seen.insert(id) {
                stack.extend(
                    self.pending
                        .values()
                        .filter(|p| p.me == id && !p.retry && !p.ended)
                        .filter_map(|p| p.on.as_deref()),
                );
            }
        }
        false
    }
}

type Probe = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// The file claims of every running turn. Share one instance between the master and the fleet.
pub struct WriteClaims {
    state: Mutex<State>,
    changed: Condvar,
    rules: PathRules,
    is_running: OnceLock<Probe>,
}

impl fmt::Debug for WriteClaims {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WriteClaims")
            .field("rules", &self.rules)
            .finish_non_exhaustive()
    }
}

impl Default for WriteClaims {
    fn default() -> Self {
        Self::new()
    }
}

impl WriteClaims {
    /// Claims keyed by the host's path rules.
    pub fn new() -> Self {
        Self::with_rules(PathRules::HOST)
    }

    /// Claims keyed by `rules`.
    pub fn with_rules(rules: PathRules) -> Self {
        WriteClaims {
            state: Mutex::default(),
            changed: Condvar::new(),
            rules,
            is_running: OnceLock::new(),
        }
    }

    /// Answers "is session `id` running a turn right now?". [`WriteClaims::end_turn`] is the normal
    /// release; this is the backstop for a turn that ended on a path that skipped it, so a stale claim
    /// never makes anyone wait. Without a probe every claim is trusted. The first probe set stays.
    pub fn set_is_running(&self, probe: impl Fn(&str) -> bool + Send + Sync + 'static) {
        // A second probe is dropped: there is one engine to ask.
        let _ = self.is_running.set(Box::new(probe));
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("write claims lock poisoned")
    }

    /// Claims `paths` (relative ones against `cwd`) for `me`'s running turn, first waiting at most
    /// `wait` while another session's turn holds any of them. All or nothing: a call touching two
    /// files never holds one while it waits for the other. `on_wait` gets the view when the wait
    /// starts or its holder changes, and once `None` when an announced wait ends either way.
    pub fn acquire<P: AsRef<str>>(
        &self,
        me: &Claimant,
        paths: &[P],
        cwd: &str,
        wait: Duration,
        mut on_wait: impl FnMut(Option<&WaitView>),
    ) -> WriteVerdict {
        let mut seen = HashSet::new();
        let keys: Vec<String> = paths
            .iter()
            .map(|p| normalize_checkout_path(&resolve(cwd, p.as_ref(), self.rules), self.rules))
            .filter(|k| seen.insert(k.clone()))
            .collect();
        let token = {
            let mut state = self.lock();
            let token = state.ticket();
            state.pending.insert(
                token,
                Pending {
                    me: me.id.clone(),
                    on: None,
                    retry: false,
                    ended: false,
                },
            );
            token
        };
        // Removes the entry on every way out, a panicking callback included.
        let _leave = Leave(self, token);
        let mut announced: Option<String> = None;
        let verdict = self.wait_for(me, &keys, wait, token, &mut announced, &mut on_wait);
        if announced.is_some() {
            on_wait(None);
        }
        verdict
    }

    fn wait_for(
        &self,
        me: &Claimant,
        keys: &[String],
        wait: Duration,
        token: u64,
        announced: &mut Option<String>,
        on_wait: &mut impl FnMut(Option<&WaitView>),
    ) -> WriteVerdict {
        let started = Instant::now();
        // The claim the probe last confirmed; asked again after every wait.
        let mut confirmed = None;
        loop {
            let mut state = self.lock();
            let ended = state.pending.get(&token).is_some_and(|p| p.ended);
            let holder = keys.iter().find_map(|k| {
                let claim = state.claims.get(k).filter(|c| c.owner.id != me.id)?;
                Some((k, claim.owner.clone(), claim.seq))
            });
            let Some((key, on, seq)) = holder else {
                // A turn that already ended claims nothing.
                if !ended {
                    for key in keys {
                        let seq = state.ticket();
                        let owner = me.clone();
                        state.claims.insert(key.clone(), Claim { owner, seq });
                    }
                }
                return WriteVerdict::Claimed;
            };
            if confirmed != Some(seq)
                && let Some(is_running) = self.is_running.get()
            {
                drop(state);
                if is_running(&on.id) {
                    confirmed = Some(seq);
                } else {
                    let mut state = self.lock();
                    if state.claims.get(key).is_some_and(|c| c.seq == seq) {
                        state.claims.remove(key); // stale: its turn is over
                    }
                }
                continue;
            }
            let file = file_name(key, self.rules);
            let refuse = |on, file, why| WriteVerdict::Held(Held { on, file, why });
            if ended {
                return refuse(on, file, HeldWhy::Ended);
            }
            if state.reaches(&on.id, &me.id) {
                return refuse(on, file, HeldWhy::Deadlock);
            }
            let Some(left) = wait
                .checked_sub(started.elapsed())
                .filter(|left| !left.is_zero())
            else {
                return refuse(on, file, HeldWhy::Busy);
            };
            // Registered before the lock is released, so an `end_turn` from here on is not missed.
            if let Some(p) = state.pending.get_mut(&token) {
                p.on = Some(on.id.clone());
                p.retry = false;
            }
            if announced.as_deref() != Some(on.id.as_str()) {
                drop(state);
                *announced = Some(on.id.clone());
                on_wait(Some(&WaitView {
                    on: on.clone(),
                    file: file.clone(),
                }));
                state = self.lock();
            }
            let (mut state, _) = self
                .changed
                .wait_timeout_while(state, left, |s| {
                    s.pending.get(&token).is_some_and(|p| !p.retry && !p.ended)
                })
                .expect("write claims lock poisoned");
            if let Some(p) = state.pending.get_mut(&token) {
                p.on = None;
                if p.ended {
                    return refuse(on, file, HeldWhy::Ended);
                }
            }
            confirmed = None;
        }
    }

    /// `id`'s turn is over: its claims drop, whoever waited on them retries, and its own waits end.
    pub fn end_turn(&self, id: &str) {
        let mut state = self.lock();
        state.claims.retain(|_, c| c.owner.id != id);
        for p in state.pending.values_mut() {
            if p.me == id {
                p.ended = true;
            } else if p.on.as_deref() == Some(id) {
                p.retry = true;
            }
        }
        drop(state);
        self.changed.notify_all();
    }
}

struct Leave<'a>(&'a WriteClaims, u64);

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        self.0.lock().pending.remove(&self.1);
    }
}
