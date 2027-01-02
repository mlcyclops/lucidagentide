// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The owner: the one program that writes the settings file, and its route for everyone else's changes.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use lucid_base::common_lock::FileLock;
use lucid_base::origin_guard::{ReqShape, is_allowed_request, token_valid};
use serde_json::{Value, json};

use crate::change::{Change, Found, Message, Object, carries_secret, diff, read_message};
use crate::clock::Clock;
use crate::registry::{Effect, UNLISTED, effects};
use crate::settings::{SaveError, Settings};
use crate::vault_names::{
    Secret, Vault, fill_in, has_plain, keep_plain, may_have_secret, names, take_plain,
    unname_moved, without_plain,
};
use crate::{FileError, Log, file, json};

pub use crate::change::MAX_BODY;

/// The path of the route.
pub const ROUTE: &str = "/internal/settings/change";
/// The header with the token.
pub const TOKEN_HEADER: &str = "x-lucid-internal";
/// How many decided ids the owner remembers.
const REMEMBERED: usize = 256;

/// A request to [`ROUTE`], already parsed. The server stops reading a body after [`MAX_BODY`] bytes and one more.
pub struct Request<'a> {
    /// Method, `Host`, `Origin` and `Content-Type`.
    pub shape: &'a ReqShape,
    /// The port the `Host` header has to name.
    pub port: u16,
    /// The value of [`TOKEN_HEADER`].
    pub token: Option<&'a str>,
    /// The body.
    pub body: &'a [u8],
}

/// Without the token and the body.
impl fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Request")
            .field("shape", &self.shape)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// The answer, a JSON body with its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// HTTP status.
    pub status: u16,
    /// The body, `application/json`.
    pub body: String,
}

impl Response {
    fn refused(status: u16, error: &str) -> Self {
        Self {
            status,
            body: json!({"v": 1, "error": error}).to_string(),
        }
    }

    fn result(status: u16, result: &str, error: Option<&str>) -> Self {
        let mut body = json!({"v": 1, "result": result});
        if let Some(error) = error {
            body["error"] = json!(error);
        }
        Self {
            status,
            body: body.to_string(),
        }
    }

    fn done() -> Self {
        Self::result(200, "done", None)
    }

    fn invalid(error: &str) -> Self {
        Self::result(400, "invalid", Some(error))
    }

    fn expired() -> Self {
        Self::result(410, "expired", Some("the message has expired"))
    }

    fn failed(error: &str) -> Self {
        Self::result(500, "failed", Some(error))
    }
}

/// What the owner does after a change from outside, as its own routes do after the same change.
pub trait FollowUp: Send + Sync {
    /// Does it. `changes` are the ones of this message that were written, and only say what was touched: read the
    /// settings again for their values, since the work of two messages may run in another order than their writes.
    ///
    /// # Errors
    /// The text goes into the log and does not change the answer.
    fn run(&self, effect: Effect, changes: &[Change]) -> Result<(), String>;
}

/// The owner of a settings file.
pub struct Owner {
    path: PathBuf,
    token: String,
    clock: Arc<dyn Clock>,
    vault: Arc<dyn Vault>,
    follow_up: Box<dyn FollowUp>,
    log: Log,
    /// Held while the file is read, compared and written, and then [`file::lock`] too, always in this order.
    writing: Mutex<()>,
    /// Held while the work after a change runs, so that two messages do not restart an agent at once.
    following_up: Mutex<()>,
    messages: Mutex<Messages>,
}

impl fmt::Debug for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Owner")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Messages {
    decided: HashMap<String, Response>,
    /// Decided ids, the oldest first.
    order: VecDeque<String>,
    running: HashMap<String, Arc<Running>>,
}

/// A message the owner works on, for a second try of it that arrives meanwhile.
#[derive(Default)]
struct Running {
    answer: Mutex<Option<Response>>,
    ready: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives the answer to whoever waits for the same message, also when the work panics.
struct Working<'a> {
    owner: &'a Owner,
    id: &'a str,
    running: Arc<Running>,
    answer: Response,
    decided: bool,
}

impl Drop for Working<'_> {
    fn drop(&mut self) {
        let mut messages = lock(&self.owner.messages);
        messages.running.remove(self.id);
        if self.decided {
            messages
                .decided
                .insert(self.id.to_owned(), self.answer.clone());
            messages.order.push_back(self.id.to_owned());
            if messages.order.len() > REMEMBERED
                && let Some(oldest) = messages.order.pop_front()
            {
                messages.decided.remove(&oldest);
            }
        }
        drop(messages);
        *lock(&self.running.answer) = Some(self.answer.clone());
        self.running.ready.notify_all();
    }
}

/// The file is this owner's to write, until this goes away.
struct Writing<'a> {
    _everywhere: FileLock,
    _here: MutexGuard<'a, ()>,
}

/// What a process answers that is not the owner. Host and Origin come first, as on every route.
pub fn not_the_owner(request: &Request<'_>) -> Response {
    if is_allowed_request(request.shape, request.port) {
        Response::refused(404, "not found")
    } else {
        Response::refused(403, "forbidden")
    }
}

impl Owner {
    /// Takes over the file: repairs it if it is damaged and moves secrets it still holds into the vault.
    ///
    /// # Errors
    /// When the file exists and cannot be read, or cannot be repaired.
    pub fn open(
        path: impl Into<PathBuf>,
        token: impl Into<String>,
        clock: Arc<dyn Clock>,
        vault: Arc<dyn Vault>,
        follow_up: Box<dyn FollowUp>,
        log: Log,
    ) -> Result<Self, FileError> {
        let owner = Self {
            path: path.into(),
            token: token.into(),
            clock,
            vault,
            follow_up,
            log,
            writing: Mutex::default(),
            following_up: Mutex::default(),
            messages: Mutex::default(),
        };
        let settings = owner.load()?;
        if !settings.holds_plain() {
            owner.clean_copies();
        }
        Ok(owner)
    }

    /// The settings file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The settings with their secrets. Secrets the vault cannot give are missing.
    ///
    /// # Errors
    /// When the file exists and cannot be read, or cannot be repaired.
    pub fn load(&self) -> Result<Settings, FileError> {
        let here = lock(&self.writing);
        // Most of the time there is nothing to write, and then nobody has to wait for another program.
        let file = match file::read(&self.path)? {
            file::Found::Missing => Object::new(),
            file::Found::Good { settings, .. } if !has_plain(&settings) || !self.vault.opens() => {
                settings
            }
            _ => match self.alone(here) {
                Ok(writing) => return self.load_in(&writing),
                Err(e) => self.unrepaired(&e)?,
            },
        };
        Ok(self.with_secrets(file))
    }

    /// Keeps other threads and other programs from writing the file.
    fn alone<'a>(&self, here: MutexGuard<'a, ()>) -> Result<Writing<'a>, FileError> {
        Ok(Writing {
            _everywhere: file::lock(&self.path)?,
            _here: here,
        })
    }

    /// The profile while the file cannot be written: a damaged one is read from its copy.
    fn unrepaired(&self, why: &FileError) -> Result<Object, FileError> {
        let copy = file::read_as_it_is(&self.path, None)?;
        (self.log)(&format!("the settings file cannot be repaired yet: {why}"));
        Ok(copy)
    }

    fn load_in(&self, writing: &Writing<'_>) -> Result<Settings, FileError> {
        let file = match self.current(writing) {
            Ok((file, _)) => file,
            // It is damaged and cannot be repaired now, for example on a full disk: its copy is still the profile.
            Err(e @ FileError::Io(_)) => self.unrepaired(&e)?,
            Err(e) => return Err(e),
        };
        Ok(self.with_secrets(file))
    }

    fn with_secrets(&self, file: Object) -> Settings {
        let vault = self.vault.read().unwrap_or_else(|e| {
            (self.log)(&format!("the vault cannot be read: {e}"));
            BTreeMap::default()
        });
        let (shown, _) = fill_in(&file, &vault);
        Settings::loaded(file, shown)
    }

    /// The only way the owner writes its own changes: loads the settings, lets `change` change them and writes what
    /// changed, with nothing in between. So a new value that comes from the old one, such as a count, is right, and
    /// every secret an entry names is still there. Make the change from what `change` is given: a value kept from an
    /// earlier load may be out of date. `change` must not call this owner. The work after a change is the caller's.
    ///
    /// Settings loaded earlier cannot be saved:
    ///
    /// ```compile_fail
    /// use lucid_settings::{owner::Owner, settings::Settings};
    /// fn keep(owner: &Owner, mut earlier: Settings) {
    ///     let _ = owner.save(&mut earlier);
    /// }
    /// ```
    ///
    /// # Errors
    /// Nothing was saved.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<(), SaveError> {
        let writing = self.alone(lock(&self.writing))?;
        let mut settings = self.load_in(&writing)?;
        change(&mut settings);
        self.save_in(&writing, settings)
    }

    /// Sets back the settings that differ between `before` and `after`, where the file still holds the value of
    /// `after`.
    ///
    /// # Errors
    /// Nothing was set back.
    pub fn undo(&self, before: &Object, after: &Object) -> Result<(), SaveError> {
        self.update(|settings| settings.undo(before, after))
    }

    fn save_in(&self, writing: &Writing<'_>, settings: Settings) -> Result<(), SaveError> {
        if settings.changes_a_secret() && !self.vault.is_there() {
            return self.save_plain(writing, settings);
        }
        let (loaded, taken) = settings.take_out()?;
        let changes = diff(&loaded, &taken.file);
        // The secrets the file itself still holds move first, so that an old one cannot go over a new one.
        let (file, bytes) = self.current(writing)?;
        // The new secrets go in before the file that names them.
        let stored: Vec<_> = taken.entries.into_iter().chain(taken.keys).collect();
        // What each name held, taken in the same step that stores the new secret.
        let mut before: Option<Vec<(String, Option<Secret>)>> = None;
        if !stored.is_empty() {
            let known = self.vault.update(&mut |vault| {
                before = Some(
                    stored
                        .iter()
                        .map(|(name, _)| (name.clone(), vault.get(name).cloned()))
                        .collect(),
                );
                stored.clone()
            });
            if let Err(e) = known {
                // The vault was read and then could not store: nothing is saved, and it holds what it held.
                if before.is_some() {
                    return Err(e.into());
                }
                // A vault that cannot be read may start afresh with the first new secret; there is nothing to put
                // back.
                self.vault.write(&stored)?;
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        let mut new = file.clone();
        for change in &changes {
            change.apply(&mut new);
        }
        // What was loaded may hold secrets that have moved since: they do not come back into the file.
        if !has_plain(&file) && has_plain(&new) {
            take_plain(&mut new);
        }
        if let Err(e) = file::write(&self.path, bytes.as_deref(), &new, &|| true, &*self.log) {
            if let Some(before) = &before {
                self.put_back(&stored, before);
            }
            return Err(e.into());
        }
        self.remove_unused(&changes, &file, &new);
        Ok(())
    }

    /// [`Self::save_in`] on a machine without a vault.
    fn save_plain(&self, writing: &Writing<'_>, settings: Settings) -> Result<(), SaveError> {
        let (loaded, wanted) = settings.keep_in()?;
        let (mut file, bytes) = self.current(writing)?;
        for change in diff(&loaded, &wanted) {
            change.apply(&mut file);
        }
        file::write(&self.path, bytes.as_deref(), &file, &|| true, &*self.log).map_err(Into::into)
    }

    /// After a save that could not write the file: each name gets back what it held `before`, where it still holds
    /// what that save `stored`. Someone else may have stored a newer secret meanwhile, so the vault is read,
    /// compared and written in one step.
    fn put_back(&self, stored: &[(String, Option<Secret>)], before: &[(String, Option<Secret>)]) {
        let written = self.vault.update(&mut |now| {
            stored
                .iter()
                .zip(before)
                .filter(|((name, new), _)| now.get(name) == new.as_ref())
                .map(|(_, old)| old.clone())
                .collect()
        });
        if let Err(e) = written {
            (self.log)(&format!("an unused secret stays in the vault: {e}"));
        }
    }

    /// The file as it is now, repaired, with its secrets in the vault. Also its bytes.
    fn current(&self, _writing: &Writing<'_>) -> Result<(Object, Option<Vec<u8>>), FileError> {
        let (file, bytes) = file::read_and_repair(&self.path, self.clock.wall_ms(), &*self.log)?;
        if !has_plain(&file) || !self.vault.opens() {
            return Ok((file, bytes));
        }
        match self.move_secrets(&file) {
            Ok(moved) => {
                self.clean_copies();
                Ok(moved)
            }
            Err(why) => {
                (self.log)(&format!("the secrets stay in the settings file: {why}"));
                Ok((file, bytes))
            }
        }
    }

    /// Moves the secrets the file holds into the vault. What the file held wins over what is there under the name.
    fn move_secrets(&self, file: &Object) -> Result<(Object, Option<Vec<u8>>), String> {
        let mut moved = file.clone();
        let secrets = take_plain(&mut moved);
        // A vault that cannot be read is left as it is.
        self.vault
            .update(&mut |_| secrets.clone())
            .map_err(|e| e.to_string())?;
        let bytes = json::to_text(&Value::Object(moved.clone())).into_bytes();
        // The generation before is written without the secrets too.
        file::write(&self.path, Some(&bytes), &moved, &|| true, &*self.log)
            .map_err(|e| e.to_string())?;
        Ok((moved, Some(bytes)))
    }

    /// Takes the secrets the vault holds out of the older copies beside the file.
    fn clean_copies(&self) {
        if let Ok(vault) = self.vault.read()
            && let Err(e) = file::clean_copies(&self.path, &vault)
        {
            (self.log)(&format!(
                "a copy of the settings file may still hold a secret: {e}"
            ));
        }
    }

    /// Removes the secrets that `old` named and `new` does not.
    fn remove_unused(&self, changes: &[Change], old: &Object, new: &Object) {
        if !changes.iter().any(|c| may_have_secret(&c.key)) {
            return;
        }
        let used = names(new);
        let unused: Vec<_> = names(old)
            .difference(&used)
            .map(|name| (name.clone(), None))
            .collect();
        if unused.is_empty() {
            return;
        }
        // A vault that cannot be read is left as it is.
        if let Err(e) = self.vault.update(&mut |_| unused.clone()) {
            (self.log)(&format!("an unused secret stays in the vault: {e}"));
        }
    }

    /// Answers a request to [`ROUTE`]. Blocks until the change is on disk and the work after it is done.
    pub fn handle(&self, request: &Request<'_>) -> Response {
        if !is_allowed_request(request.shape, request.port) {
            return Response::refused(403, "forbidden");
        }
        if !token_valid(request.token, &self.token) {
            return Response::refused(403, "forbidden");
        }
        if !request.shape.method.eq_ignore_ascii_case("POST") {
            return Response::refused(405, "method not allowed");
        }
        let message = match read_message(request.body) {
            Ok(message) => message,
            Err(why) => return Response::invalid(why),
        };
        let mut working = match self.start(&message.id) {
            Ok(working) => working,
            Err(answer) => return answer,
        };
        self.decide(&message, &mut working);
        working.answer.clone()
    }

    /// Starts to work on a message, or gives the answer it has got already.
    fn start<'a>(&'a self, id: &'a str) -> Result<Working<'a>, Response> {
        let mut messages = lock(&self.messages);
        if let Some(answer) = messages.decided.get(id) {
            return Err(answer.clone());
        }
        if let Some(running) = messages.running.get(id).map(Arc::clone) {
            drop(messages);
            let answer = running
                .ready
                .wait_while(lock(&running.answer), |answer| answer.is_none())
                .unwrap_or_else(PoisonError::into_inner);
            return Err(answer.clone().expect("the wait ends with an answer"));
        }
        let running = Arc::<Running>::default();
        messages.running.insert(id.to_owned(), Arc::clone(&running));
        Ok(Working {
            owner: self,
            id,
            running,
            answer: Response::failed("the owner could not finish the change"),
            decided: false,
        })
    }

    fn decide(&self, message: &Message, working: &mut Working<'_>) {
        if self.is_over(message) {
            working.answer = Response::expired();
            return;
        }
        if message.changes.iter().any(carries_secret) {
            working.answer = Response::invalid("a change carries a secret");
            working.decided = true;
            return;
        }
        let written = match self.write(message) {
            Ok(Some(written)) => written,
            Ok(None) => {
                working.answer =
                    Response::result(409, "changed", Some("the setting was changed elsewhere"));
                working.decided = true;
                return;
            }
            Err(FileError::Expired) => {
                working.answer = Response::expired();
                return;
            }
            Err(e) => {
                (self.log)(&format!("a change was not saved: {e}"));
                working.answer = Response::failed("the settings file cannot be read or written");
                return;
            }
        };
        // It is on disk: whatever happens from here on, the answer is `done`.
        working.answer = Response::done();
        working.decided = true;
        // An agent that runs still has the old keys.
        let first: &[Effect] = if message.credentials { UNLISTED } else { &[] };
        // A message with no work does not wait for the work of another one. All its settings count, not only the
        // written ones: a second writer of the same value gets its answer when that work is done.
        if effects(message.changes.iter().map(|c| c.key.as_str()), first).is_empty() {
            return;
        }
        let _one_at_a_time = lock(&self.following_up);
        for effect in effects(written.iter().map(|c| c.key.as_str()), first) {
            if let Err(e) = self.follow_up.run(effect, &written) {
                (self.log)(&format!("after a change of the settings, {effect:?}: {e}"));
            }
        }
    }

    /// Compares and writes in one step. The changes that were written; `None` when the file holds something else.
    fn write(&self, message: &Message) -> Result<Option<Vec<Change>>, FileError> {
        let writing = self.alone(lock(&self.writing))?;
        let (file, bytes) = self.current(&writing)?;
        let seen = without_plain(&file);
        let mut new = file.clone();
        let mut written = Vec::new();
        for change in &message.changes {
            match change.find(&seen) {
                Found::Other => return Ok(None),
                Found::New => {}
                Found::Old => {
                    change.apply(&mut new);
                    written.push(change.clone());
                }
            }
        }
        if !written.is_empty() {
            unname_moved(&file, &mut new);
            keep_plain(&file, &mut new);
            file::write(
                &self.path,
                bytes.as_deref(),
                &new,
                &|| !self.is_over(message),
                &*self.log,
            )?;
            self.remove_unused(&written, &file, &new);
        }
        Ok(Some(written))
    }

    fn is_over(&self, message: &Message) -> bool {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "milliseconds since 1970 fit a double for the next 285,000 years"
        )]
        let now = self.clock.wall_ms() as f64;
        now >= message.expires
    }
}
