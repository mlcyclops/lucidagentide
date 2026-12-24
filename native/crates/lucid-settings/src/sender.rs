// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sender reads the settings file itself and sends what it wants changed to the owner. The reader only reads.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::change::{Change, MAX_BODY, Object, carries_secret, diff, message_body};
use crate::clock::Clock;
use crate::file::{Found, read, read_as_it_is};
use crate::registry::{Effect, NOTES, effects, is_security};
use crate::settings::{SaveError, Settings};
use crate::vault_names::{Vault, fill_in, names, without_plain};
use crate::{FileError, Log};

/// How long a change the user waits for is tried.
const WINDOW: Duration = Duration::from_secs(5);
/// Between two tries of it.
const PAUSE: Duration = Duration::from_millis(100);
/// How much longer than that a try listens.
const LISTEN: Duration = Duration::from_secs(1);
/// Between two tries of a note.
const NOTE_PAUSE: Duration = Duration::from_secs(1);
/// How long a request waits for the owner to use new keys.
const CREDENTIALS_WAIT: Duration = Duration::from_secs(5);
/// When it is not known whether a change was saved, its secrets are looked at again after this.
const LOOK_AGAIN: Duration = Duration::from_secs(10);

/// What became of one try.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Delivery {
    /// No connection: no byte of the request can have reached the owner.
    NotReached,
    /// The request went out, or part of it, and no whole answer came back.
    NoAnswer,
    /// An answer.
    Answer {
        /// HTTP status.
        status: u16,
        /// The body.
        body: Vec<u8>,
    },
}

/// Sends a body to the owner: `POST`, `content-type: application/json`, the token in
/// [`TOKEN_HEADER`](crate::owner::TOKEN_HEADER), on a direct connection through no proxy
/// ([`OwnerAddress`](crate::role::OwnerAddress)).
pub trait Transport: Send + Sync {
    /// Sends it once and returns after `timeout` at the latest. When the time ends before there is a connection (on
    /// Windows even a refused one takes two seconds), that is [`Delivery::NotReached`].
    fn send(&self, body: &str, timeout: Duration) -> Delivery;
}

/// Why a change was not saved. The text is for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotSaved {
    /// The file holds something else by now.
    #[error("The setting was not saved: it was changed elsewhere. Check the current value.")]
    Changed,
    /// The change builds on one that was not saved.
    #[error("The setting was not saved, because the change before it was not saved.")]
    BuiltOnRefused,
    /// The owner refused the message.
    #[error("The setting was not saved: LUCID refused the change.")]
    Invalid,
    /// The owner could not be reached or could not write. The file does not have the change.
    #[error("The setting was not saved. Try again.")]
    NotSaved,
    /// The change went out and no answer came.
    #[error("LUCID could not confirm that the setting was saved. Check the current value.")]
    Unconfirmed,
}

/// The file as someone reads it who does not write it.
struct View {
    path: PathBuf,
    vault: Arc<dyn Vault>,
    log: Log,
    last: Mutex<Option<Object>>,
}

impl View {
    fn open(path: PathBuf, vault: Arc<dyn Vault>, log: Log) -> Result<Self, FileError> {
        let view = Self {
            path,
            vault,
            log,
            last: Mutex::default(),
        };
        view.file()?;
        Ok(view)
    }

    /// The settings in the file. Read each time: size and time do not tell whether it changed.
    fn file(&self) -> Result<Object, FileError> {
        let mut last = lock(&self.last);
        let file = read_as_it_is(&self.path, last.as_ref())?;
        *last = Some(file.clone());
        Ok(file)
    }

    /// What `file` gives, with the secrets.
    fn load(&self, file: impl Fn() -> Result<Object, FileError>) -> Result<Settings, FileError> {
        let mut now = file()?;
        for tries_left in (0..5).rev() {
            let vault = self.vault.read().unwrap_or_else(|e| {
                (self.log)(&format!("the vault cannot be read: {e}"));
                BTreeMap::default()
            });
            let (shown, missing) = fill_in(&now, &vault);
            if missing && tries_left > 0 {
                // The owner may have replaced the file and removed the old secret since the file was read.
                let again = file()?;
                if names(&again) != names(&now) {
                    now = again;
                    continue;
                }
            }
            return Ok(Settings::loaded(now, shown));
        }
        unreachable!("the last try returns")
    }
}

/// A process that only reads settings.
pub struct Reader(View);

impl fmt::Debug for Reader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Reader").field(&self.0.path).finish()
    }
}

impl Reader {
    /// Reads the file once.
    ///
    /// # Errors
    /// The process does not start: the file cannot be read, or it is damaged and has no copy.
    pub fn open(
        path: impl Into<PathBuf>,
        vault: Arc<dyn Vault>,
        log: Log,
    ) -> Result<Self, FileError> {
        View::open(path.into(), vault, log).map(Self)
    }

    /// The settings with their secrets, as they are in the file.
    ///
    /// # Errors
    /// When the file exists and cannot be read.
    pub fn load(&self) -> Result<Settings, FileError> {
        self.0.load(|| self.0.file())
    }

    /// A reader does not save.
    ///
    /// # Errors
    /// Always.
    pub fn save(&self, settings: Settings) -> Result<(), SaveError> {
        drop(settings);
        Err(SaveError::ReadOnly)
    }
}

/// One message, until it is decided.
struct Message {
    id: String,
    changes: Vec<Change>,
    /// The names of the secrets stored for it.
    stored: Vec<String>,
    saved_at: Duration,
    /// Set and read with the state locked.
    result: OnceLock<Result<(), NotSaved>>,
    /// Nobody waits for the result. Set and read with the state locked.
    alone: AtomicBool,
}

/// Something the engine writes down for itself. Nobody waits for it.
struct Note {
    id: String,
    change: Change,
    /// Whether a message with this change may have reached the owner.
    out: bool,
    /// A newer change, from the value of this one, for after it.
    next: Option<Change>,
}

impl Note {
    fn new(change: Change) -> Self {
        Self {
            id: new_id(),
            change,
            out: false,
            next: None,
        }
    }

    /// The newest change alone counts, once the one before is certainly not on its way.
    fn renew(&mut self) {
        if let Some(next) = self.next.take() {
            self.change.to = next.to;
            self.id = new_id();
        }
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Default)]
struct State {
    /// The first one is on its way.
    queue: VecDeque<Arc<Message>>,
    /// The owner's last answer to one of them.
    last_answer: Duration,
    notes: VecDeque<Note>,
    /// How many times keys changed, and up to where the owner knows.
    keys_changed: u64,
    keys_known: u64,
    /// The message about them that is on its way.
    credentials: Option<(String, u64)>,
    closed: bool,
}

struct Shared {
    view: View,
    clock: Arc<dyn Clock>,
    transport: Box<dyn Transport>,
    /// Called when a change is confirmed that the process's own environment comes from.
    environment: Box<dyn Fn() + Send + Sync>,
    state: Mutex<State>,
    changed: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A process that sends its changes to the owner. Dropping it ends the notes; changes someone waits for are still
/// decided.
pub struct Sender(Arc<Shared>);

impl fmt::Debug for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Sender").field(&self.0.view.path).finish()
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        lock(&self.0.state).closed = true;
        self.0.changed.notify_all();
    }
}

/// The changes of one save, on their way to the owner. The reply to the user waits for them; code that acts on a
/// security setting waits before it acts.
#[must_use = "a change may be refused: wait for it, or say that nobody does with `forget`"]
pub struct Saving {
    shared: Arc<Shared>,
    message: Option<Arc<Message>>,
    keys: Option<u64>,
}

impl fmt::Debug for Saving {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Saving")
            .field("message", &self.message.as_ref().map(|m| &m.changes))
            .finish_non_exhaustive()
    }
}

impl Saving {
    /// Waits until the owner has decided. After a change of `keys` it also waits up to five seconds until the owner
    /// uses them, and never fails because of that.
    ///
    /// # Errors
    /// The change was not saved, or that is not known.
    pub fn wait(mut self) -> Result<(), NotSaved> {
        let shared = Arc::clone(&self.shared);
        let mut state = lock(&shared.state);
        if let Some(message) = self.message.take() {
            while message.result.get().is_none() {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if let Some(Err(why)) = message.result.get() {
                return Err(*why);
            }
        }
        if let Some(keys) = self.keys {
            let until = Instant::now() + CREDENTIALS_WAIT;
            while state.keys_known < keys && !state.closed {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                state = shared
                    .changed
                    .wait_timeout(state, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
        Ok(())
    }

    /// Nobody waits. When the change is not saved, a line in the log says so.
    pub fn forget(self) {}
}

impl Drop for Saving {
    fn drop(&mut self) {
        let Some(message) = self.message.take() else {
            return;
        };
        // Whoever comes second, this or the decision, writes the line.
        let state = lock(&self.shared.state);
        message.alone.store(true, Ordering::Relaxed);
        let result = message.result.get().copied();
        drop(state);
        if let Some(Err(why)) = result {
            self.shared.log_refusal(&message, why);
        }
    }
}

impl Sender {
    /// Reads the file once and starts the two threads that send changes and notes. `environment` is called after the
    /// owner has confirmed a change of a setting the process's own environment comes from.
    ///
    /// # Errors
    /// The process does not start: the file cannot be read, or it is damaged and has no copy.
    ///
    /// # Panics
    /// When the system cannot start a thread.
    pub fn open(
        path: impl Into<PathBuf>,
        clock: Arc<dyn Clock>,
        vault: Arc<dyn Vault>,
        transport: Box<dyn Transport>,
        environment: Box<dyn Fn() + Send + Sync>,
        log: Log,
    ) -> Result<Self, FileError> {
        let shared = Arc::new(Shared {
            view: View::open(path.into(), vault, log)?,
            clock,
            transport,
            environment,
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        let threads: [(_, fn(&Shared)); 2] = [
            ("settings-changes", Shared::send_changes),
            ("settings-notes", Shared::send_notes),
        ];
        for (name, work) in threads {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name(name.to_owned())
                .spawn(move || work(&shared))
                .expect("the system starts a thread");
        }
        Ok(Self(shared))
    }

    /// The settings with their secrets: the file, with the sender's own open changes on top, except security
    /// settings, which show the value in the file until the owner has confirmed them.
    ///
    /// # Errors
    /// When the file exists and cannot be read.
    pub fn load(&self) -> Result<Settings, FileError> {
        self.0.view.load(|| self.0.file_with_open_changes())
    }

    /// Sends what changed in these settings since they were loaded, and uses them up. After a refusal, or for the next
    /// change, load again: a change is told apart from what was loaded.
    ///
    /// Saved settings are gone:
    ///
    /// ```compile_fail
    /// use lucid_settings::{sender::Sender, settings::Settings};
    /// fn twice(sender: &Sender, mut settings: Settings) {
    ///     let _ = sender.save(&mut settings);
    ///     let _ = sender.save(&mut settings);
    /// }
    /// ```
    ///
    /// # Errors
    /// Nothing was sent, and nothing was changed.
    pub fn save(&self, settings: Settings) -> Result<Saving, SaveError> {
        let shared = &self.0;
        let (loaded, taken) = settings.take_out()?;
        let (notes, changes): (Vec<_>, Vec<_>) =
            diff(&without_plain(&loaded), &without_plain(&taken.file))
                .into_iter()
                .partition(|c| NOTES.contains(&c.key.as_str()));
        if let Some(change) = changes.iter().find(|c| carries_secret(c)) {
            return Err(SaveError::PlainSecret(change.key.clone()));
        }
        // A key the file still holds would win over the new one.
        let in_file = loaded.get("keys");
        if let Some((name, _)) = taken
            .keys
            .iter()
            .find(|(name, _)| in_file.is_some_and(|keys| keys.get(&name["key:".len()..]).is_some()))
        {
            return Err(SaveError::PlainSecret(name.clone()));
        }
        let id = new_id();
        if message_body(&id, i64::MAX, &changes).len() > MAX_BODY {
            return Err(SaveError::TooLarge);
        }
        let stored: Vec<String> = taken.entries.iter().map(|(name, _)| name.clone()).collect();
        let secrets: Vec<_> = taken
            .entries
            .into_iter()
            .chain(taken.keys.iter().cloned())
            .collect();
        if taken.unseen {
            // A secret that has to go, and that a vault which cannot be read may hold: nothing is saved.
            shared.view.vault.update(&mut |_| secrets.clone())?;
        } else if !secrets.is_empty() {
            shared.view.vault.write(&secrets)?;
        }
        let mut state = lock(&shared.state);
        for note in notes {
            state.add_note(note);
        }
        let message = (!changes.is_empty()).then(|| {
            let message = Arc::new(Message {
                id,
                changes,
                stored,
                saved_at: shared.clock.monotonic(),
                result: OnceLock::new(),
                alone: AtomicBool::new(false),
            });
            state.queue.push_back(Arc::clone(&message));
            message
        });
        let keys = (!taken.keys.is_empty()).then(|| {
            state.keys_changed += 1;
            state.keys_changed
        });
        drop(state);
        shared.changed.notify_all();
        Ok(Saving {
            shared: Arc::clone(shared),
            message,
            keys,
        })
    }

    /// Sets back the settings that differ between `before` and `after`, where they still have the value of `after`.
    ///
    /// # Errors
    /// Nothing was sent, and nothing was changed.
    pub fn undo(&self, before: &Object, after: &Object) -> Result<Saving, SaveError> {
        let mut settings = self.load()?;
        settings.undo(before, after);
        self.save(settings)
    }

    /// Waits while a change of a security setting is open. A request that changes something calls this first.
    pub fn wait_for_security_settings(&self) {
        let open = |state: &mut State| {
            let mut changes = state.queue.iter().flat_map(|message| &message.changes);
            changes.any(|change| is_security(&change.key))
        };
        drop(
            self.0
                .changed
                .wait_while(lock(&self.0.state), open)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

impl State {
    fn add_note(&mut self, change: Change) {
        let same =
            |note: &&mut Note| note.change.key == change.key && note.change.entry == change.entry;
        match self.notes.iter_mut().find(same) {
            Some(note) => {
                note.next = Some(Change {
                    from: note.change.to.clone(),
                    ..change
                });
                if !note.out {
                    note.renew();
                }
            }
            None => self.notes.push_back(Note::new(change)),
        }
    }
}

/// What an answer of the owner means.
enum Answer {
    Done,
    Changed,
    Invalid,
    /// `expired` or `failed`: the owner has not written.
    NotWritten,
    /// Nothing the protocol knows.
    None,
}

fn answer(status: u16, body: &[u8]) -> Answer {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    if body["v"].as_f64() != Some(1.0) {
        return Answer::None;
    }
    match (status, body["result"].as_str()) {
        (200, Some("done")) => Answer::Done,
        (409, Some("changed")) => Answer::Changed,
        (400, Some("invalid")) => Answer::Invalid,
        (410, Some("expired")) | (500, Some("failed")) => Answer::NotWritten,
        _ => Answer::None,
    }
}

fn millis(time: Duration) -> i64 {
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

impl Shared {
    fn log(&self, line: &str) {
        (self.view.log)(line);
    }

    fn log_refusal(&self, message: &Message, why: NotSaved) {
        self.log(&format!("{:?}: {why}", message.changes));
    }

    fn file_with_open_changes(&self) -> Result<Object, FileError> {
        // A change leaves the queue only after it is in the file, and both are looked at under one lock.
        let state = lock(&self.state);
        let mut file = self.view.file()?;
        let open = state.queue.iter().flat_map(|message| &message.changes);
        for change in open.filter(|change| !is_security(&change.key)) {
            change.apply(&mut file);
        }
        for note in &state.notes {
            note.change.apply(&mut file);
            if let Some(next) = &note.next {
                next.apply(&mut file);
            }
        }
        Ok(file)
    }

    /// Sends the changes someone waits for, one message at a time.
    fn send_changes(&self) {
        loop {
            let state = self
                .changed
                .wait_while(lock(&self.state), |s| s.queue.is_empty() && !s.closed)
                .unwrap_or_else(PoisonError::into_inner);
            let Some(message) = state.queue.front().map(Arc::clone) else {
                return;
            };
            let start = message.saved_at.max(state.last_answer);
            drop(state);
            let result = self.decide(&message, start + WINDOW);
            if result.is_ok()
                && message
                    .changes
                    .iter()
                    .any(|c| effects([c.key.as_str()], &[]).contains(&Effect::Env))
            {
                (self.environment)();
            }
            self.finish(&message, result);
        }
    }

    /// Tries one message until it is decided or its time is over.
    fn decide(&self, message: &Message, until: Duration) -> Result<(), NotSaved> {
        // Whether a try went out that may still have been written.
        let mut unsure = false;
        loop {
            let left = until.saturating_sub(self.clock.monotonic());
            if left.is_zero() {
                break;
            }
            let expires = self.clock.wall_ms().saturating_add(millis(left));
            let body = message_body(&message.id, expires, &message.changes);
            let answer = match self.transport.send(&body, left + LISTEN) {
                Delivery::NotReached => None,
                Delivery::NoAnswer => Some(Answer::None),
                Delivery::Answer { status, body } => Some(answer(status, &body)),
            };
            if !matches!(answer, None | Some(Answer::None)) {
                lock(&self.state).last_answer = self.clock.monotonic();
            }
            match answer {
                Some(Answer::Done) => return Ok(()),
                Some(Answer::Changed) => return Err(NotSaved::Changed),
                Some(Answer::Invalid) => return Err(NotSaved::Invalid),
                // The owner answers a second try after the first one is decided, so this holds for every try so far.
                Some(Answer::NotWritten) => unsure = false,
                Some(Answer::None) => unsure = true,
                None => {}
            }
            self.clock.sleep(PAUSE);
        }
        // No answer: the file decides.
        let saved = matches!(read(&self.view.path), Ok(Found::Good { settings, .. })
            if message.changes.iter().all(|change| change.is_in(&settings)));
        if saved {
            Ok(())
        } else if unsure {
            Err(NotSaved::Unconfirmed)
        } else {
            Err(NotSaved::NotSaved)
        }
    }

    /// Takes a decided message out of the queue, and with a refused one every message that builds on it.
    fn finish(&self, message: &Arc<Message>, result: Result<(), NotSaved>) {
        let mut decided = vec![(Arc::clone(message), result)];
        let mut state = lock(&self.state);
        state.queue.pop_front();
        if result.is_err() {
            let mut refused = message.changes.clone();
            state.queue.retain(|later| {
                let builds_on = later
                    .changes
                    .iter()
                    .any(|change| refused.iter().any(|r| r.overlaps(change)));
                if builds_on {
                    refused.extend(later.changes.iter().cloned());
                    decided.push((Arc::clone(later), Err(NotSaved::BuiltOnRefused)));
                }
                !builds_on
            });
        }
        for (message, result) in &decided {
            let _ = message.result.set(*result);
        }
        let alone: Vec<_> = decided
            .iter()
            .map(|(message, _)| message.alone.load(Ordering::Relaxed))
            .collect();
        drop(state);
        self.changed.notify_all();
        for ((message, result), alone) in decided.into_iter().zip(alone) {
            if let (true, Err(why)) = (alone, result) {
                self.log_refusal(&message, why);
            }
            match result {
                Ok(()) => {}
                Err(NotSaved::Unconfirmed) => self.remove_secrets_later(message),
                Err(_) => remove_secrets(&self.view, &message.stored),
            }
        }
    }

    fn remove_secrets_later(&self, message: Arc<Message>) {
        if message.stored.is_empty() {
            return;
        }
        let view = View {
            path: self.view.path.clone(),
            vault: Arc::clone(&self.view.vault),
            log: Arc::clone(&self.view.log),
            last: Mutex::default(),
        };
        let clock = Arc::clone(&self.clock);
        let started = std::thread::Builder::new()
            .name("settings-secrets".to_owned())
            .spawn(move || {
                clock.sleep(LOOK_AGAIN);
                remove_secrets(&view, &message.stored);
            });
        if started.is_err() {
            self.log("an unused secret stays in the vault: no thread");
        }
    }

    /// Sends the notes, one message at a time, until the owner answers each.
    fn send_notes(&self) {
        loop {
            let mut state = self
                .changed
                .wait_while(lock(&self.state), |s| {
                    s.notes.is_empty() && s.keys_known == s.keys_changed && !s.closed
                })
                .unwrap_or_else(PoisonError::into_inner);
            if state.closed {
                return;
            }
            let answered = if state.keys_known < state.keys_changed {
                let now = state.keys_changed;
                let (id, known) = state
                    .credentials
                    .get_or_insert_with(|| (new_id(), now))
                    .clone();
                drop(state);
                self.tell_about_keys(&id, known)
            } else {
                let note = state.notes.front_mut().expect("a note is waiting");
                let sent = Note {
                    id: note.id.clone(),
                    change: note.change.clone(),
                    out: note.out,
                    next: None,
                };
                note.out = true;
                drop(state);
                self.send_note(&sent)
            };
            if !answered {
                self.clock.sleep(NOTE_PAUSE);
            }
        }
    }

    fn try_note(&self, id: &str, changes: &[Change]) -> Option<Answer> {
        let expires = self.clock.wall_ms().saturating_add(millis(WINDOW));
        let body = message_body(id, expires, changes);
        match self.transport.send(&body, WINDOW + LISTEN) {
            Delivery::NotReached => None,
            Delivery::NoAnswer => Some(Answer::None),
            Delivery::Answer { status, body } => Some(answer(status, &body)),
        }
    }

    /// Whether the owner has decided.
    fn tell_about_keys(&self, id: &str, known: u64) -> bool {
        match self.try_note(id, &[]) {
            Some(Answer::Done) => {}
            Some(Answer::Changed | Answer::Invalid) => {
                self.log("the owner of the settings refused the message about new keys");
            }
            _ => return false,
        }
        let mut state = lock(&self.state);
        state.keys_known = known;
        state.credentials = None;
        drop(state);
        self.changed.notify_all();
        true
    }

    /// Whether the owner has decided.
    fn send_note(&self, sent: &Note) -> bool {
        let change = &sent.change;
        let answer = self.try_note(&sent.id, std::slice::from_ref(change));
        // Only this thread takes notes out, so the first one is still the one that was sent.
        let mut state = lock(&self.state);
        let note = state.notes.front_mut().expect("the note that was sent");
        match answer {
            Some(Answer::Done) => {
                if let Some(next) = note.next.take() {
                    *note = Note::new(next);
                } else {
                    state.notes.pop_front();
                }
                true
            }
            Some(Answer::Changed) => {
                let newest = note.next.as_ref().map_or(&change.to, |next| &next.to);
                match self.count_again(change, newest.as_ref()) {
                    Ok(Some(again)) => *note = Note::new(again),
                    Ok(None) => {
                        state.notes.pop_front();
                        self.log(&format!(
                            "a note was changed elsewhere and is dropped: {change}"
                        ));
                    }
                    // The same message again gets the same answer, and then the file may be readable.
                    Err(_) => return false,
                }
                true
            }
            Some(Answer::Invalid) => {
                state.notes.pop_front();
                self.log(&format!(
                    "the owner refused a note, it is dropped: {change}"
                ));
                true
            }
            // The change is certainly not on its way, so a newer value takes its place.
            answer => {
                let written_maybe = match answer {
                    Some(Answer::NotWritten) => false,
                    None => sent.out,
                    _ => true,
                };
                note.out = written_maybe;
                if !written_maybe {
                    note.renew();
                }
                false
            }
        }
    }

    /// An entry of `judgeFailures` counts in its field `failures`: when the owner has another value, the new failures
    /// are added to that one. `None` for every other note, and for a count that did not go up.
    fn count_again(
        &self,
        sent: &Change,
        newest: Option<&Value>,
    ) -> Result<Option<Change>, FileError> {
        if sent.key != "judgeFailures" {
            return Ok(None);
        }
        let Some(entry) = &sent.entry else {
            return Ok(None);
        };
        let file = self.view.file()?;
        let now = file.get(&sent.key).and_then(|counts| counts.get(entry));
        let failures = |value: Option<&Value>| {
            let count = value.and_then(|v| v.get("failures"));
            count.and_then(Value::as_f64).unwrap_or(0.0)
        };
        let more = failures(newest) - failures(sent.from.as_ref());
        let Some(mut to) = newest.filter(|v| v.is_object() && more > 0.0).cloned() else {
            return Ok(None);
        };
        to["failures"] = json!(failures(now) + more);
        Ok(Some(Change {
            from: now.cloned(),
            to: Some(to),
            ..sent.clone()
        }))
    }
}

/// Removes the secrets of a change that was not saved, unless an entry of the file names them after all.
fn remove_secrets(view: &View, stored: &[String]) {
    if stored.is_empty() {
        return;
    }
    // Without a readable file nothing is removed: an unused secret does less harm than a missing one.
    let used = match read(&view.path) {
        Ok(Found::Good { settings, .. }) => names(&settings),
        Ok(Found::Missing) => BTreeSet::default(),
        _ => {
            return (view.log)(
                "an unused secret may stay in the vault: the settings file cannot be read",
            );
        }
    };
    let unused: Vec<_> = stored
        .iter()
        .filter(|name| !used.contains(*name))
        .map(|name| (name.clone(), None))
        .collect();
    // A vault that cannot be read is left as it is.
    if !unused.is_empty()
        && let Err(e) = view.vault.update(&mut |_| unused.clone())
    {
        (view.log)(&format!("an unused secret stays in the vault: {e}"));
    }
}
