// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `personal`: the personal knowledge graph. Its passphrases, its keys and the open stores are only here.
//! The app's routes are answered by this module, the TypeScript engine asks through [`Personal::door`] (the cases of
//! `docs/parity/personal-door-cases.json`), and an import of a chat export runs as a job of its own.
//!
//! One lock covers the keys and every write, so a lock of the stores returns after the writes that had begun, and
//! nothing is written after it. Scans, model calls and key derivation run outside it.

mod door;
mod import;
mod records;

pub use door::{DOOR_PATH, DOOR_REQUEST_MAX, DoorReply};

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use lucid_base::scanner_sidecar::{Limits, Scanner};
use lucid_features::lanes::channel::LaneChannels;
use lucid_jobs::goal_memory::GoalStore;
use lucid_jobs::report_store::{BriefStore, Shelf};
use lucid_vault::fips_crypto::wipe;
use lucid_vault::personal::ops::{self, OFF, Scope};
use lucid_vault::personal::{Error, Graph, Object, Store, Text, Value, Which, json};
use lucid_vault::vault_hint::VaultScope;
use lucid_vault::vault_types::{Secret, VaultKey};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::internal::InternalCalls;
use crate::local::{Asked, Local, Outcome, js_string, truthy};
use crate::log::log;
use crate::owner_switch::Guards;
use crate::owners::OwnerTable;
use crate::settings_link::SettingsLink;
use crate::workspace::Workspace;

/// The group's name in the owner table.
const GROUP: &str = "personal";
/// The variable that names the folder of the stores; `~/.omp` without it.
const DIR_ENV: &str = "LUCID_PERSONAL_DIR";
/// The record of what left a store or came into one: counts and hashes, never content.
const AUDIT_FILE: &str = "lucid-personal-audit.ndjson";
const VAULT_FOLDER: &str = "lucid-vault";
const ARCHIVE_FOLDER: &str = "lucid-cui-archive";

/// What the group is made of.
pub struct Config {
    /// The user's home folder.
    pub home: PathBuf,
    /// The folder the engine is installed in; relative names are read against it, as the engine reads them.
    pub folder: PathBuf,
    /// The variables of this program.
    pub env: HashMap<String, String>,
    /// The settings file.
    pub settings_file: PathBuf,
    /// The link to the owner of the settings.
    pub settings: SettingsLink,
    /// The way to the engine's model, for an extraction by a model.
    pub complete: Option<InternalCalls>,
    /// The key of the door, 64 hex characters, which only the TypeScript engine gets.
    pub door_key: String,
}

/// Nothing of it is ever printed.
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config").finish_non_exhaustive()
    }
}

/// The open stores, and the counts of the ones locked since the start, for the hint of a locked vault.
#[derive(Default)]
struct Keys {
    main: Option<VaultKey>,
    cui: Option<VaultKey>,
    last_main: Option<usize>,
    last_cui: Option<usize>,
    /// How often each store was locked, so that an unlock that was under way then does not open it after all.
    locks_main: u64,
    locks_cui: u64,
}

impl Keys {
    fn of(&self, which: Which) -> Option<&VaultKey> {
        match which {
            Which::Main => self.main.as_ref(),
            Which::Cui => self.cui.as_ref(),
        }
    }

    const fn slot(&mut self, which: Which) -> &mut Option<VaultKey> {
        match which {
            Which::Main => &mut self.main,
            Which::Cui => &mut self.cui,
        }
    }

    const fn locks(&self, which: Which) -> u64 {
        match which {
            Which::Main => self.locks_main,
            Which::Cui => self.locks_cui,
        }
    }
}

#[derive(Clone, Copy)]
enum Link {
    Add,
    Remove,
}

/// The settings that matter here, as they are now.
struct Prefs {
    enabled: bool,
    ai_extract: bool,
    /// As written; "personal" when not set.
    scope: String,
}

impl Prefs {
    fn view(&self) -> VaultScope {
        view_of(&self.scope).unwrap_or(VaultScope::Personal)
    }
}

/// The view a name stands for. "" shows everything but CUI, as no filter does.
fn view_of(name: &str) -> Option<VaultScope> {
    match name {
        "work" => Some(VaultScope::Work),
        "personal" => Some(VaultScope::Personal),
        "cui" => Some(VaultScope::Cui),
        "combined" | "" => Some(VaultScope::Combined),
        _ => None,
    }
}

/// What the import job and the end of a group need from the front door.
struct AtWork {
    served: watch::Receiver<OwnerTable>,
    guards: Guards,
    runtime: Handle,
}

/// The personal store of one user.
pub struct Personal {
    me: Weak<Self>,
    store: Store,
    home: String,
    audit: PathBuf,
    vault_folder: PathBuf,
    archive_folder: PathBuf,
    settings: SettingsLink,
    workspace: Workspace,
    briefs: BriefStore,
    goals_home: PathBuf,
    scanner: Scanner,
    complete: Option<InternalCalls>,
    keys: Mutex<Keys>,
    /// Held while a key is derived from a passphrase, so that guesses wait for each other. Lock does not take it.
    deriving: Mutex<()>,
    /// Derivations under way, and the most there were at one time.
    under_way: (AtomicUsize, AtomicUsize),
    channel: LaneChannels,
    job: Mutex<Option<import::Job>>,
    at_work: OnceLock<AtWork>,
}

/// Nothing of it is ever printed.
impl fmt::Debug for Personal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Personal").finish_non_exhaustive()
    }
}

/// A change of a store that did not happen: the store would not, or the request asks for what cannot be.
enum Fail {
    Store(Error),
    Said(&'static str),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        Self::Store(e)
    }
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => e.fmt(f),
            Self::Said(text) => f.write_str(text),
        }
    }
}

/// `{ok:true}`.
fn yes() -> Object {
    Object::new().with("ok", true)
}

/// `{ok:false,error}`.
fn no(error: impl Into<Value>) -> Object {
    Object::new().with("ok", false).with("error", error)
}

/// `json({ok:true,data})`.
fn reply(data: impl Into<Value>) -> Outcome {
    let mut out = String::new();
    Object::new()
        .with("ok", true)
        .with("data", data.into())
        .write(&mut out);
    Outcome::Data(out.into())
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count of things in memory is far below 2^53"
)]
fn count(n: usize) -> Value {
    Value::Number(n as f64)
}

/// `String(value ?? "")` of a value of a body.
fn text(value: Option<&Value>) -> Text {
    match value {
        None | Some(Value::Null) => Text::default(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(Value::Array(items)) => {
            let mut units = Vec::new();
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    units.push(u16::from(b','));
                }
                units.extend(text(Some(item)).utf16());
            }
            Text::from_utf16(units)
        }
        Some(other) => {
            let mut out = String::new();
            other.write(&mut out);
            out.into()
        }
    }
}

/// `!!value`.
fn is_true(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => *n != 0.0 && !n.is_nan(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// Takes a passphrase or a key out of the body, so that it is wiped after use.
fn secret(body: &mut Object, name: &str) -> Secret {
    match body.remove(name) {
        Some(Value::String(s)) => Secret::from(s.into_string()),
        other => Secret::from(text(other.as_ref()).into_string()),
    }
}

/// The white space `String.prototype.trim` takes off.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}')
}

/// The members of the body, as the handlers of the engine see them: a body that is no JSON, or `null`, is their
/// thrown error, and one that is no object has no members.
fn members(body: &[u8]) -> Result<Object, Outcome> {
    match json::parse(body) {
        Some(Value::Object(o)) => Ok(o),
        None | Some(Value::Null) => Err(Outcome::failed(&"the body is no JSON object")),
        Some(_) => Ok(Object::new()),
    }
}

impl Personal {
    /// The group over the stores of `config`. Nothing is opened: every store is locked until it is unlocked.
    #[must_use]
    pub fn new(config: Config) -> Arc<Self> {
        let Config {
            home,
            folder,
            env,
            settings_file,
            settings,
            complete,
            mut door_key,
        } = config;
        let base = env
            .get(DIR_ENV)
            .filter(|d| !d.is_empty())
            .map_or_else(|| home.join(".omp"), |d| folder.join(d));
        let channel = LaneChannels::new();
        // Refused only when malformed: then no lane has this door and every call is refused.
        let _ = channel.register(GROUP, &door_key);
        // The channel keeps its own copy.
        wipe(&mut std::mem::take(&mut door_key).into_bytes());
        Arc::new_cyclic(|me| Self {
            me: Weak::clone(me),
            store: Store::new(&base),
            audit: base.join(AUDIT_FILE),
            vault_folder: base.join(VAULT_FOLDER),
            archive_folder: base.join(ARCHIVE_FOLDER),
            settings,
            workspace: Workspace::new(home.clone(), folder.clone(), settings_file),
            briefs: BriefStore::under_home(&home),
            goals_home: home.clone(),
            scanner: Scanner::new(env, folder.to_string_lossy(), Limits::default()),
            home: home.to_string_lossy().into_owned(),
            complete,
            keys: Mutex::default(),
            deriving: Mutex::default(),
            under_way: Default::default(),
            channel,
            job: Mutex::default(),
            at_work: OnceLock::new(),
        })
    }

    /// Has the import job hold a guard of `guards`, and locks the stores and stops the import whenever `served` no
    /// longer gives this program the group. Needs a runtime.
    pub fn start(self: &Arc<Self>, served: watch::Receiver<OwnerTable>, guards: Guards) {
        let _ = self.at_work.set(AtWork {
            served: served.clone(),
            guards,
            runtime: Handle::current(),
        });
        let this = Arc::clone(self);
        let mut served = served;
        tokio::spawn(async move {
            while served.changed().await.is_ok() {
                if served.borrow_and_update().is_ours(GROUP) {
                    continue;
                }
                let this = Arc::clone(&this);
                let closed = tokio::task::spawn_blocking(move || this.close(Duration::ZERO));
                if let Err(e) = closed.await {
                    log(format_args!("personal: the stores were not locked: {e}"));
                }
            }
        });
    }

    /// Stops a running import, waits up to `wait` for it to end, and locks the stores. For the end of the program, and
    /// for a change of the group's owner. Blocks.
    pub fn close(&self, wait: Duration) {
        self.stop_import(wait);
        self.lock_main();
    }

    /// Whether the scanner answers now. Blocks while its process starts. A message it has not answered for teaches
    /// nothing and counts as blocked, so a test of an import asks this first.
    #[doc(hidden)]
    #[must_use]
    pub fn scanner_answers(&self) -> bool {
        self.scanner.check("ready").is_ok()
    }

    fn keys(&self) -> MutexGuard<'_, Keys> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One derivation of a key from a passphrase: they run one after another.
    fn derive<T>(&self, derivation: impl FnOnce() -> T) -> T {
        let _one_at_a_time = self.deriving.lock().unwrap_or_else(PoisonError::into_inner);
        let (now, most) = &self.under_way;
        most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        let out = derivation();
        now.fetch_sub(1, Ordering::SeqCst);
        out
    }

    /// The most key derivations that ran at one time. Guesses of a passphrase wait for each other.
    pub fn most_derivations_at_once(&self) -> usize {
        self.under_way.1.load(Ordering::SeqCst)
    }

    /// Zeroes the key of the CUI store, after it has counted its facts for the hint.
    fn drop_cui(&self, keys: &mut Keys) {
        keys.locks_cui += 1;
        if let Some(key) = keys.cui.take()
            && let Ok(graph) = self.store.read(Which::Cui, &key)
        {
            keys.last_cui = Some(ops::scope_counts(&graph).cui);
        }
    }

    fn lock_cui(&self) {
        self.drop_cui(&mut self.keys());
    }

    /// Locks both stores.
    fn lock_main(&self) {
        let mut keys = self.keys();
        keys.locks_main += 1;
        if let Some(key) = keys.main.take()
            && let Ok(graph) = self.store.read(Which::Main, &key)
        {
            keys.last_main = Some(ops::active_facts(&graph));
        }
        self.drop_cui(&mut keys);
    }

    /// The graph a held key opens, `None` without a key. A key whose store is gone or was made anew, by another window
    /// or program, is dropped: the store is locked.
    fn read_held(&self, keys: &mut Keys, which: Which) -> Result<Option<Graph>, Error> {
        let Some(key) = keys.of(which) else {
            return Ok(None);
        };
        match self.store.read(which, key) {
            Ok(graph) => Ok(Some(graph)),
            Err(Error::Missing | Error::WrongKey) => {
                keys.slot(which).take();
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Holds the key a passphrase or a device check opened, unless the store was locked since `seen` was read.
    fn hold(&self, which: Which, seen: u64, key: VaultKey) -> Object {
        let mut keys = self.keys();
        if keys.locks(which) != seen {
            return no("The store was locked meanwhile. Unlock it again.");
        }
        *keys.slot(which) = Some(key);
        yes()
    }

    fn prefs(&self) -> Result<Prefs, String> {
        let settings = self
            .settings
            .values()
            .map_err(|e| format!("the settings cannot be read: {e}"))?;
        Ok(Prefs {
            enabled: truthy(settings.get("personalizationEnabled")),
            ai_extract: truthy(settings.get("personalAiExtract")),
            scope: settings
                .get("personalScope")
                .filter(|v| !v.is_null())
                .map_or_else(|| "personal".to_owned(), |v| js_string(Some(v))),
        })
    }

    /// Makes `edit` on the settings and waits until their owner has confirmed it. Blocks.
    fn change(
        &self,
        edit: impl FnOnce(&mut lucid_settings::change::Object) + Send + 'static,
    ) -> Result<(), Outcome> {
        Handle::current()
            .block_on(self.settings.change(edit))
            .map_err(|e| Outcome::failed(&e))
    }

    /// `personalStatus()`.
    fn status(&self) -> Result<Object, Outcome> {
        let prefs = self.prefs().map_err(|e| Outcome::failed(&e))?;
        let mut keys = self.keys();
        let mut counted = |which| {
            let graph = self.read_held(&mut keys, which);
            let graph = graph.map_err(|e| Outcome::failed(&e))?;
            Ok::<_, Outcome>(graph.map(|graph| ops::scope_counts(&graph)))
        };
        let cui = counted(Which::Cui)?;
        let main = counted(Which::Main)?;
        let counts = main.as_ref().map_or(Value::Null, |main| {
            Object::new()
                .with("work", count(main.work))
                .with("personal", count(main.personal))
                .with("cui", count(cui.as_ref().map_or(0, |cui| cui.cui)))
                .into()
        });
        Ok(Object::new()
            .with("enabled", prefs.enabled)
            .with("aiExtract", prefs.ai_extract)
            .with("configured", self.store.configured(Which::Main))
            .with("unlocked", keys.main.is_some())
            .with("scope", prefs.scope)
            .with("counts", counts)
            .with("cuiConfigured", self.store.configured(Which::Cui))
            .with("cuiUnlocked", keys.cui.is_some())
            .with("legacyCuiInMain", count(main.map_or(0, |main| main.cui))))
    }

    /// Sets one of the two switches to `!!enabled` of the body.
    fn switch(&self, name: &'static str, body: &Object) -> Result<Object, Outcome> {
        let on = is_true(body.get("enabled"));
        let saved = self.change(move |settings| {
            settings.insert(name.to_owned(), on.into());
        });
        // Fail closed: locked even when the setting was not saved.
        if !on && name == "personalizationEnabled" {
            self.lock_main();
        }
        saved?;
        self.status()
    }

    fn scope(&self, scope: String) -> Result<Object, Outcome> {
        let cui = scope == "cui";
        let saved = self.change(move |settings| {
            settings.insert("personalScope".to_owned(), scope.into());
        });
        if !cui {
            self.lock_cui();
        }
        saved?;
        self.status()
    }

    fn setup(&self, which: Which, passphrase: &Secret) -> Object {
        if which == Which::Cui && !self.prefs().is_ok_and(|p| p.enabled) {
            return no("Enable personalization first.");
        }
        let seen = self.keys().locks(which);
        match self.derive(|| self.store.setup(which, passphrase)) {
            Ok(key) => self.hold(which, seen, key),
            Err(Error::ShortPassphrase) => no("Passphrase must be at least 8 characters."),
            Err(Error::Exists) => no(match which {
                Which::Main => "A store already exists - unlock it instead.",
                Which::Cui => "A CUI store already exists - unlock it instead.",
            }),
            Err(e) => no(e.to_string()),
        }
    }

    fn unlock(&self, which: Which, passphrase: &Secret) -> Object {
        if !self.store.configured(which) {
            return no(match which {
                Which::Main => "No store yet - set a passphrase to create one.",
                Which::Cui => "No CUI store yet - set a passphrase to create one.",
            });
        }
        let seen = self.keys().locks(which);
        match self.derive(|| self.store.unlock(which, passphrase)) {
            Ok(key) => self.hold(which, seen, key),
            Err(e @ Error::Unreachable) => no(e.to_string()),
            Err(_) if which == Which::Cui => {
                no("Wrong passphrase, or the CUI store could not be read.")
            }
            Err(Error::Protectors(_, why)) => {
                no(format!("The store's protector file is unusable: {why}."))
            }
            Err(Error::ForeignProtectors) => {
                no("The protector file does not belong to this store.")
            }
            Err(e @ Error::Crypto(lucid_vault::fips_crypto::CryptoError::FipsRequired(_))) => {
                no(format!("FIPS mode refused the operation: {e}"))
            }
            Err(Error::Damaged(_)) if self.store.protectors_path().exists() => {
                no("The protector file does not belong to this store.")
            }
            Err(e) => {
                log(format_args!("personal: a store was not unlocked: {e}"));
                no("Wrong passphrase, or the store could not be read.")
            }
        }
    }

    /// The main store opened with the key a device check released.
    fn unlock_key(&self, dek: &Secret) -> Object {
        let seen = {
            let mut keys = self.keys();
            if matches!(self.read_held(&mut keys, Which::Main), Ok(Some(_))) {
                return yes();
            }
            keys.locks(Which::Main)
        };
        if self.store.unreachable(Which::Main) {
            return no(Error::Unreachable.to_string());
        }
        if !self.store.configured(Which::Main) {
            return no("No store yet - set a passphrase to create one.");
        }
        self.store.tidy();
        let Some(key) = released_key(dek.expose()) else {
            return no("Malformed key.");
        };
        match self.store.read(Which::Main, &key) {
            Ok(_) => self.hold(Which::Main, seen, key),
            Err(e) => {
                log(format_args!(
                    "personal: a released key does not open the store: {e}"
                ));
                no("That key does not open this store.")
            }
        }
    }

    fn passphrase(&self, which: Which, current: &Secret, next: &Secret) -> Object {
        let keys = self.keys();
        let Some(key) = keys.of(which) else {
            return no(match which {
                Which::Cui => "Unlock your CUI store first.",
                Which::Main => "Unlock your store first.",
            });
        };
        match self.store.change_passphrase(which, key, current, next) {
            Ok(()) => yes(),
            Err(e) => no(match e {
                Error::ShortPassphrase => {
                    "The new passphrase must be at least 8 characters.".into()
                }
                Error::SamePassphrase => {
                    "The new passphrase is the same as the current one.".into()
                }
                Error::WrongPassphrase => "The current passphrase is wrong.".into(),
                Error::NotPassphrase => "This store has no passphrase to change.".into(),
                Error::ForeignProtectors | Error::WrongKey => {
                    "The store and its protector file disagree - nothing was changed.".into()
                }
                Error::StoreNotRewritten(why) => format!(
                    "The new passphrase is set, but the store file could not be rewritten ({why}). Unlock with the \
                     new passphrase and change it once more to finish."
                ),
                other => other.to_string(),
            }),
        }
    }

    /// The nodes, edges and facts of a view, or `null` while off or locked.
    fn graph(&self, arg: Option<&str>) -> Result<Value, Outcome> {
        let prefs = self.prefs().map_err(|e| Outcome::failed(&e))?;
        let mut keys = self.keys();
        if !prefs.enabled || keys.main.is_none() {
            return Ok(Value::Null);
        }
        let view = view_of(arg.unwrap_or(&prefs.scope));
        let graph = match view.map(ops::store_of) {
            Some(which) => {
                let graph = self.read_held(&mut keys, which);
                graph.map_err(|e| Outcome::failed(&e))?
            }
            None => None,
        };
        // The main store's key may just have been found stale.
        if keys.main.is_none() {
            return Ok(Value::Null);
        }
        Ok(ops::graph_view(graph.as_ref(), view.unwrap_or(VaultScope::Personal)).into())
    }

    fn forget(&self, id: &Text) -> Object {
        let keys = self.keys();
        for which in [Which::Main, Which::Cui] {
            let Some(key) = keys.of(which) else {
                continue;
            };
            let found = self.store.update(which, key, |graph| {
                Ok::<_, Error>(ops::forget_fact(graph, id))
            });
            match found {
                Ok(true) => return yes(),
                Ok(false) => {}
                Err(e) => return no(e.to_string()),
            }
        }
        Object::new().with("ok", false)
    }

    /// One edit of the edges of the view that the settings name.
    fn edit_links(
        &self,
        edit: impl FnOnce(&mut Graph, VaultScope) -> Result<Object, &'static str>,
    ) -> Object {
        let prefs = self.prefs();
        let keys = self.keys();
        let Some(view) = prefs
            .ok()
            .filter(|p| p.enabled && keys.main.is_some())
            .map(|p| p.view())
        else {
            return no(OFF);
        };
        let which = ops::store_of(view);
        let Some(key) = keys.of(which) else {
            return no(ops::COMPARTMENT_LOCKED);
        };
        self.store
            .update(which, key, |graph| edit(graph, view).map_err(Fail::Said))
            .unwrap_or_else(|e| no(e.to_string()))
    }

    fn relate(&self, body: &Object, edit: Link) -> Object {
        let (from, to) = (text(body.get("from")), text(body.get("to")));
        let relation = body
            .get("relation")
            .filter(|v| **v != Value::Null)
            .map(|v| text(Some(v)));
        self.edit_links(|graph, view| match edit {
            Link::Remove => {
                let removed = ops::unrelate(graph, &from, &to, relation.as_ref())?;
                Ok(yes().with("removed", count(removed)))
            }
            Link::Add => {
                let id = ops::relate(graph, view, &from, &to, relation.as_ref())?;
                Ok(yes().with("id", id))
            }
        })
    }

    /// `/api/report/to-kg`: one report becomes one trusted fact.
    fn report(&self, asked: &Object) -> Result<Outcome, Outcome> {
        let brief = matches!(asked.get("kind"), Some(Value::String(s)) if s == "brief");
        let rel = text(asked.get("rel")).into_string();
        let scope = match asked.get("scope") {
            Some(Value::String(s)) if s == "work" => Scope::Work,
            Some(Value::String(s)) if s == "cui" => Scope::Cui,
            _ => Scope::Personal,
        };
        let markdown = if brief {
            let folder = if is_true(asked.get("archived")) {
                Shelf::Archived
            } else {
                Shelf::Active
            };
            self.briefs.read(&rel, folder).ok()
        } else {
            let workspace = self.workspace.current().map_err(|e| Outcome::failed(&e))?;
            GoalStore::new(&workspace)
                .with_home(&self.goals_home)
                .read_report(&rel)
                .ok()
        };
        let Some(markdown) = markdown else {
            let mut out = String::new();
            no("report not found").write(&mut out);
            return Ok(Outcome::Data(out.into()));
        };
        let title = heading(&markdown).unwrap_or(if brief {
            "Engineering Update"
        } else {
            "After-Action Report"
        });
        let added = self.add_report(scope, &title.into(), &markdown.as_str().into());
        let mut result = Object::new().with("ok", added.is_ok());
        let mut out = Object::new().with("ok", added.is_ok());
        if let Err(why) = &added {
            result.set("error", why.as_str());
        }
        out.set("data", result);
        if let Err(why) = added {
            out.set("error", why);
        }
        let mut text = String::new();
        out.write(&mut text);
        Ok(Outcome::Data(text.into()))
    }

    fn add_report(&self, scope: Scope, title: &Text, markdown: &Text) -> Result<(), String> {
        if !self.prefs()?.enabled {
            return Err(ops::REPORT_OFF.to_owned());
        }
        let keys = self.keys();
        let key = keys
            .of(scope.store())
            .ok_or_else(|| ops::report_locked(scope).to_owned())?;
        let added = self.store.update(scope.store(), key, |graph| {
            Ok::<_, Error>(ops::add_report(graph, scope, title, markdown))
        });
        added.map_err(|e| e.to_string())?
    }

    /// The answer to a request of the app's routes.
    fn route(&self, asked: &Asked<'_>, body: &[u8]) -> Result<Outcome, Outcome> {
        let path = asked.path;
        let data: Value = match path {
            "/api/personal" => self.status()?.into(),
            "/api/personal/enable" => self
                .switch("personalizationEnabled", &members(body)?)?
                .into(),
            "/api/personal/ai-extract" => self.switch("personalAiExtract", &members(body)?)?.into(),
            "/api/personal/scope" => {
                let body = members(body)?;
                let scope = match body.get("scope") {
                    None | Some(Value::Null) => "personal".to_owned(),
                    value => text(value).into_string(),
                };
                self.scope(scope)?.into()
            }
            "/api/personal/setup" | "/api/personal/cui/setup" => {
                let pass = secret(&mut members(body)?, "passphrase");
                self.setup(which_of(path), &pass).into()
            }
            "/api/personal/unlock" | "/api/personal/cui/unlock" => {
                let pass = secret(&mut members(body)?, "passphrase");
                self.unlock(which_of(path), &pass).into()
            }
            "/api/personal/unlock-key" => {
                let dek = secret(&mut members(body)?, "dek");
                self.unlock_key(&dek).into()
            }
            "/api/personal/passphrase" => {
                let mut body = members(body)?;
                let which = match body.get("which") {
                    Some(Value::String(s)) if s == "cui" => Which::Cui,
                    _ => Which::Main,
                };
                let current = secret(&mut body, "current");
                let next = secret(&mut body, "next");
                self.passphrase(which, &current, &next).into()
            }
            "/api/personal/lock" => {
                self.lock_main();
                self.status()?.into()
            }
            "/api/personal/cui/lock" => {
                self.lock_cui();
                self.status()?.into()
            }
            "/api/personal/graph" => self.graph(asked.param("scope").as_deref())?,
            "/api/personal/forget" => self.forget(&text(members(body)?.get("factId"))).into(),
            "/api/personal/relate" => self.relate(&members(body)?, Link::Add).into(),
            "/api/personal/unrelate" => self.relate(&members(body)?, Link::Remove).into(),
            "/api/personal/vault" => self.export_vault(&members(body)?).into(),
            "/api/personal/cui-archive" => self.export_archive(&members(body)?).into(),
            "/api/personal/exports" => self.exports()?,
            "/api/personal/cui/migrate" => self.migrate().into(),
            "/api/personal/cui/destroy" => self.destroy().into(),
            "/api/personal/import" => {
                let body = members(body)?;
                self.start_import(&body).into()
            }
            "/api/personal/import/status" => self.import_status(asked.param("jobId").as_deref()),
            "/api/personal/import/cancel" => {
                let body = members(body)?;
                let job = body
                    .get("jobId")
                    .filter(|v| **v != Value::Null)
                    .map(|v| text(Some(v)).into_string());
                self.cancel_import(job.as_deref()).into()
            }
            "/api/personal/import/estimate" => {
                let path = text(members(body)?.get("path")).into_string();
                self.estimate(&path).into()
            }
            "/api/report/to-kg" => return self.report(&members(body)?),
            _ => {
                return Err(Outcome::failed(&format_args!(
                    "no route of the group `personal`: {path}"
                )));
            }
        };
        Ok(reply(data))
    }
}

fn which_of(path: &str) -> Which {
    if path.starts_with("/api/personal/cui/") {
        Which::Cui
    } else {
        Which::Main
    }
}

/// `/^#\s+(.+)$/m`, trimmed.
fn heading(markdown: &str) -> Option<&str> {
    let end = |c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    markdown.match_indices('#').find_map(|(at, _)| {
        let begins = markdown.get(..at)?.chars().next_back().is_none_or(end);
        let rest = markdown.get(at + 1..)?;
        let title = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
        (begins && title.len() < rest.len() && !title.is_empty())
            .then(|| js_trim(title.split(end).next().unwrap_or_default()))
    })
}

/// The 32 bytes of `Buffer.from(text, "base64")`.
fn released_key(text: &str) -> Option<VaultKey> {
    use base64::Engine as _;
    use base64::engine::DecodePaddingMode;
    use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    // Node skips what is no base64 and reads both alphabets, up to the first `=`.
    let mut clean: String = text
        .chars()
        .take_while(|&c| c != '=')
        .filter_map(|c| match c {
            '-' => Some('+'),
            '_' => Some('/'),
            c => (c.is_ascii_alphanumeric() || c == '+' || c == '/').then_some(c),
        })
        .collect();
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    let decoded = LENIENT.decode(&clean);
    wipe(&mut clean.into_bytes());
    let mut decoded = decoded.ok()?;
    let key = <[u8; 32]>::try_from(decoded.as_slice())
        .ok()
        .map(VaultKey::from);
    wipe(&mut decoded);
    key
}

impl Local for Personal {
    fn group(&self) -> &'static str {
        GROUP
    }

    /// The two routes of the agent, which carry its token.
    fn engine_token(&self, asked: &Asked<'_>) -> bool {
        matches!(asked.path, "/api/kg/recall" | "/api/kg/retain")
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        self.route(asked, body).unwrap_or_else(|failed| failed)
    }
}
