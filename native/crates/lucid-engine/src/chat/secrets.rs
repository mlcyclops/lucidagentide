// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent asks the user for a secret (`request_secret`, ADR-0476): `desktop/secret_intake.ts` and
//! `desktop/secret_routes.ts`.
//!
//! omp's tool posts here with a token that only the agent of the chat got at its start. The request waits while the
//! window shows its dialog, and ends in exactly one answer: stored, or why not. The value comes in on routes that take
//! the window's token only, goes into the vault and nowhere else: no answer, event, audit record, log line or `Debug`
//! output has it. A request does not outlive the turn that asked.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_session::turn_life::{Chat, Say};
use lucid_session::util::{js_trim, len_utf16};
use lucid_skills::commands::secret_leaks;
use lucid_vault::engine_vault::is_env_name;
use lucid_vault::env_name_policy::{is_reserved_env_name, provider_key_envs};
use lucid_vault::secret_fallback::{
    DirOptions, FallbackOptions, FallbackRead, FallbackSession, MAX_SECRET_FILE_BYTES,
    decode_secret_file, start_fallback,
};
use lucid_vault::vault_types::VaultKind;
use lucid_workspace::agent_folder::real_path;
use serde_json::{Map, Value, json};

use super::beside::locked;
use super::launch::Launcher;
use super::routes::Answer;
use crate::log::log;
use crate::proof::Secret;

/// How long one poll of the agent is held before it is told to ask again.
const HOLD: Duration = Duration::from_secs(25);
/// How long a request waits for the user.
const TIMEOUT: Duration = Duration::from_mins(10);
/// Requests waiting at once; a further one is refused, so dialogs do not stack.
const MAX_PENDING: usize = 3;
/// Answers the agent has not collected yet.
const MAX_UNCOLLECTED: usize = 32;
/// How often it is looked whether the turn of a request is over.
const LOOK: Duration = Duration::from_millis(250);

/// How a route was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Post,
    Other,
}

impl Method {
    pub(super) fn of(method: &str) -> Self {
        if method == "POST" {
            Self::Post
        } else {
            Self::Other
        }
    }
}

/// What a request of `/api/secret/*` asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// The agent's, by its own token.
    Request,
    Pending,
    Submit,
    SubmitFile,
    Cancel,
    Fallback,
    FallbackWait,
}

impl Route {
    pub(super) fn of(path: &str) -> Option<Self> {
        Some(match path.strip_prefix("/api/secret/")? {
            "request" => Self::Request,
            "pending" => Self::Pending,
            "submit" => Self::Submit,
            "submit-file" => Self::SubmitFile,
            "cancel" => Self::Cancel,
            "fallback" => Self::Fallback,
            "fallback/wait" => Self::FallbackWait,
            _ => return None,
        })
    }
}

/// Whether the user confirmed in the dialog that a saved entry may be replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Replace {
    Confirmed,
    Unasked,
}

/// What the agent's tool sent, checked.
struct Asked {
    name: String,
    kind: VaultKind,
    purpose: String,
    env_name: Option<String>,
    scoped: bool,
}

/// How a fallback ended: the metadata of what was stored, or why nothing was.
#[derive(Default)]
struct Outcome {
    ended: Mutex<Option<Result<Value, String>>>,
    is: Condvar,
}

struct TextFile {
    file: Arc<FallbackSession>,
    outcome: Arc<Outcome>,
}

struct Open {
    id: String,
    /// As the window shows it. No value.
    view: Value,
    asked: Asked,
    /// The workspace it is kept to.
    workspace: Option<String>,
    reference: String,
    /// The turn that asked.
    turn: String,
    text_file: Option<TextFile>,
}

#[derive(Default)]
struct State {
    open: Vec<Open>,
    /// What the agent gets for a request that ended, until it asks.
    answered: BTreeMap<String, Value>,
}

impl State {
    fn at(&self, id: &str) -> Option<usize> {
        self.open.iter().position(|o| o.id == id)
    }
}

/// The requests that wait, of the chat's agent.
#[derive(Default)]
pub(super) struct Intake {
    state: Mutex<State>,
    ended: Condvar,
    /// The way into the turn that runs.
    say: Mutex<Option<Say>>,
}

impl fmt::Debug for Intake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Intake").finish_non_exhaustive()
    }
}

/// What one request of the routes needs.
struct Ctx<'a> {
    intake: &'a Arc<Intake>,
    launcher: &'a Arc<Launcher>,
    chat: &'a Chat,
}

/// A refusal to the window.
fn fail(status: StatusCode, why: &str, code: Option<&str>) -> Answer {
    let mut body = json!({ "ok": false, "error": why });
    if let Some(code) = code {
        body["code"] = code.into();
    }
    Answer::Status(status, body.to_string())
}

fn ok(data: &Value) -> Answer {
    Answer::json(&json!({ "ok": true, "data": data }))
}

fn not_stored(reason: &str) -> Value {
    json!({ "stored": false, "reason": reason })
}

/// Why nothing was stored for the window.
struct Refused {
    status: StatusCode,
    code: &'static str,
    why: String,
}

impl Refused {
    fn new(status: StatusCode, code: &'static str, why: impl Into<String>) -> Self {
        Self {
            status,
            code,
            why: why.into(),
        }
    }

    fn gone() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "not-found",
            "this request is no longer waiting (it was answered, canceled or timed out)",
        )
    }
}

/// Control, zero-width and bidi characters: never shown in the dialog, which they could disguise, or audited.
const fn unsafe_text(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

fn shown(body: &Map<String, Value>, key: &str) -> String {
    let text = body.get(key).and_then(Value::as_str).unwrap_or_default();
    let text = text.replace(unsafe_text, " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Only the five known fields are read. A name or purpose that looks like a secret is refused, so that one which was
/// pasted into the chat cannot come back through here.
fn parse(body: &Map<String, Value>) -> Result<Asked, String> {
    let (name, purpose) = (shown(body, "name"), shown(body, "purpose"));
    if name.is_empty() {
        return Err("`name` is required (what the secret is, e.g. \"OpenAI API key\")".into());
    }
    if len_utf16(&name) > 80 {
        return Err("`name` must be at most 80 characters".into());
    }
    if purpose.is_empty() {
        return Err("`purpose` is required (one sentence the user reads: why you need it)".into());
    }
    if len_utf16(&purpose) > 400 {
        return Err("`purpose` must be at most 400 characters".into());
    }
    // One place for each kind of value found, as the original lists them.
    let leaks: Vec<&str> = [("name", &name), ("purpose", &purpose)]
        .into_iter()
        .flat_map(|(place, text)| secret_leaks(text).into_iter().map(move |_| place))
        .collect();
    if !leaks.is_empty() {
        return Err(format!(
            "the {} looks like it contains a secret value; never pass secret values, the user types them into the dialog",
            leaks.join(" and ")
        ));
    }
    let word = |key: &str| js_trim(body.get(key).and_then(Value::as_str).unwrap_or_default());
    let kind = word("kind").to_lowercase();
    let kind = VaultKind::from_name(&kind).unwrap_or(VaultKind::Other);
    let env = word("envName");
    if !env.is_empty() && !is_env_name(env) {
        return Err(
            "`envName` must be an environment variable name (letters, digits, underscore)".into(),
        );
    }
    if !env.is_empty() && is_reserved_env_name(env) {
        return Err(format!(
            "`envName` {env} is reserved: it changes how programs run or where they connect (PATH, NODE_*, GIT_*, PYTHON*, *_PROXY, *_BASE_URL, *_ENDPOINT, certificate settings, LUCID_*), so no secret may take it"
        ));
    }
    // A global `key:<ENV>` reaches every later session of every workspace: only a provider's own key may be one.
    let scoped = matches!(body.get("workspaceScoped"), Some(Value::Bool(true)))
        || body.get("workspaceScoped").and_then(Value::as_str) == Some("true")
        || (!env.is_empty() && !provider_key_envs().contains(env));
    if scoped && env.is_empty() {
        return Err("a workspace-scoped secret needs an `envName`".into());
    }
    Ok(Asked {
        name,
        kind,
        purpose,
        env_name: (!env.is_empty()).then(|| env.to_owned()),
        scoped,
    })
}

/// The value as stored: without a byte order mark and the space around it; PEM and JSON with LF line ends.
fn normalized(value: &str, kind: VaultKind) -> String {
    let value = value.strip_prefix('\u{feff}').unwrap_or(value);
    if matches!(kind, VaultKind::Pem | VaultKind::Json) {
        js_trim(&value.replace("\r\n", "\n").replace('\r', "\n")).to_owned()
    } else {
        js_trim(value).to_owned()
    }
}

/// A file the user picked, straight into memory: an absolute path, a regular file of the size of a secret.
fn picked(path: &str) -> Result<String, &'static str> {
    if path.is_empty() || !Path::new(path).is_absolute() {
        return Err("pick a file");
    }
    // Asked before it is opened: to open a pipe waits for its other end.
    let file = fs::metadata(path).map_err(|_| "the file could not be opened")?;
    if !file.is_file() {
        return Err("that is not a file");
    }
    if file.len() > MAX_SECRET_FILE_BYTES {
        return Err("the file is larger than a secret should be");
    }
    let file = File::open(path).map_err(|_| "the file could not be opened")?;
    let mut bytes = Vec::with_capacity(usize::try_from(MAX_SECRET_FILE_BYTES).expect("64 KiB") + 1);
    file.take(MAX_SECRET_FILE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| "the file could not be read")?;
    let text = decode_secret_file(&bytes);
    bytes.fill(0);
    std::hint::black_box(&bytes);
    Ok(text)
}

fn millis() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Intake {
    /// A turn began: what is asked from now on is shown there.
    pub(super) fn turn(&self, say: Say) {
        *locked(&self.say) = Some(say);
    }

    /// Ends what waits, because nobody can answer it any more.
    pub(super) fn end_all(self: &Arc<Self>, launcher: &Launcher) {
        let ids: Vec<String> = locked(&self.state)
            .open
            .iter()
            .map(|o| o.id.clone())
            .collect();
        for id in ids {
            let mut state = locked(&self.state);
            self.finish(
                launcher,
                &mut state,
                &id,
                not_stored("cancelled"),
                "block",
                "the chat ended",
            );
        }
    }

    /// Gives the one answer of the request `id`. False when it had one.
    fn finish(
        &self,
        launcher: &Launcher,
        state: &mut State,
        id: &str,
        answer: Value,
        decision: &'static str,
        reason: &str,
    ) -> bool {
        let Some(at) = state.at(id) else {
            return false;
        };
        let open = state.open.remove(at);
        if let Some(text_file) = open.text_file {
            text_file.file.dispose();
        }
        while state.answered.len() >= MAX_UNCOLLECTED {
            state.answered.pop_first();
        }
        state.answered.insert(open.id, answer);
        launcher.audit_secret(decision, reason);
        self.ended.notify_all();
        true
    }

    /// The answer to `route`, with the request's `body`. Blocks: a poll of the agent for some seconds, the wait for a
    /// text file until the user saved it.
    pub(super) fn answer(
        self: &Arc<Self>,
        launcher: &Arc<Launcher>,
        chat: &Chat,
        (route, method): (Route, Method),
        body: &[u8],
    ) -> Answer {
        let ctx = Ctx {
            intake: self,
            launcher,
            chat,
        };
        if route != Route::Pending && method == Method::Other {
            return fail(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", None);
        }
        let body = match serde_json::from_slice(body) {
            Ok(Value::Object(body)) => body,
            _ => Map::new(),
        };
        let word = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or_default();
        let id = word("id");
        let confirmed = match body.get("confirmReplace") {
            Some(Value::Bool(true)) => Replace::Confirmed,
            _ => Replace::Unasked,
        };
        let stored = |made: Result<Value, Refused>| match made {
            Ok(meta) => ok(&meta),
            Err(r) => fail(r.status, &r.why, Some(r.code)),
        };
        match route {
            Route::Request => ctx.request(&body),
            Route::Submit => stored(ctx.submit(id, word("value"), "dialog", confirmed)),
            Route::SubmitFile => match picked(word("path")) {
                Ok(text) => stored(ctx.submit(id, &text, "file", confirmed)),
                Err(why) => fail(StatusCode::BAD_REQUEST, why, Some("file")),
            },
            Route::Cancel => {
                let mut state = locked(&self.state);
                let cancelled = self.finish(
                    launcher,
                    &mut state,
                    id,
                    not_stored("cancelled"),
                    "block",
                    "the user canceled",
                );
                ok(&json!({ "cancelled": cancelled }))
            }
            Route::Fallback => match ctx.text_file(id, confirmed) {
                Ok(path) => ok(&json!({ "path": path })),
                Err(why) => fail(StatusCode::CONFLICT, &why, Some("fallback")),
            },
            Route::FallbackWait => match self.await_text_file(id) {
                Ok(meta) => ok(&meta),
                Err(why) => fail(StatusCode::CONFLICT, &why, Some("fallback")),
            },
            Route::Pending => {
                let open = &locked(&self.state).open;
                let requests: Vec<&Value> = open.iter().map(|o| &o.view).collect();
                ok(&json!({ "requests": requests }))
            }
        }
    }

    fn await_text_file(&self, id: &str) -> Result<Value, String> {
        let outcome = {
            let state = locked(&self.state);
            let open = state.at(id).map(|at| &state.open[at]);
            open.and_then(|o| o.text_file.as_ref())
                .map(|f| Arc::clone(&f.outcome))
        };
        let outcome = outcome.ok_or("no text file is open for this request")?;
        let mut ended = locked(&outcome.ended);
        loop {
            if let Some(ended) = ended.as_ref() {
                return ended.clone();
            }
            ended = outcome
                .is
                .wait(ended)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    /// The answer to the request `id`, held for a while; `None` while it still waits.
    fn wait(&self, id: &str) -> Value {
        let state = locked(&self.state);
        let (mut state, _) = self
            .ended
            .wait_timeout_while(state, HOLD, |state| state.at(id).is_some())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.at(id).is_some() {
            return json!({ "pending": true, "id": id });
        }
        let answer = state.answered.remove(id);
        answer.unwrap_or_else(|| not_stored("unknown request (it ended long ago or never existed)"))
    }
}

impl Ctx<'_> {
    /// Whether the turn `turn` still runs.
    fn runs(chat: &Chat, turn: &str) -> bool {
        chat.status(None, None)
            .is_some_and(|now| now.running && now.turn_id == turn)
    }

    /// One call of `request_secret`: it opens a request, polls it or withdraws it.
    fn request(&self, body: &Map<String, Value>) -> Answer {
        let intake = self.intake;
        let id = body.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            return match self.open(body) {
                Ok(id) => ok(&intake.wait(&id)),
                Err(reason) => ok(&not_stored(&reason)),
            };
        }
        if body.get("withdraw") == Some(&Value::Bool(true)) {
            let mut state = locked(&intake.state);
            let cancelled = not_stored("cancelled");
            intake.finish(
                self.launcher,
                &mut state,
                id,
                cancelled,
                "block",
                "the agent withdrew the request",
            );
            // Nobody is left to collect it.
            state.answered.remove(id);
            return ok(&not_stored("cancelled"));
        }
        ok(&intake.wait(id))
    }

    fn open(&self, body: &Map<String, Value>) -> Result<String, String> {
        let asked = parse(body).map_err(|why| format!("invalid request: {why}"))?;
        let turn = self.chat.status(None, None).filter(|t| t.running);
        let turn = turn.ok_or("cancelled")?.turn_id;
        let current = self.launcher.workspace();
        let workspace = if asked.scoped {
            let gone = || "the current workspace folder does not exist".to_owned();
            let path = current.as_deref().and_then(Path::to_str).ok_or_else(gone)?;
            Some(real_path(path).map_err(|_| gone())?)
        } else {
            None
        };
        let env = asked.env_name.as_deref().unwrap_or_default();
        let reference = self
            .launcher
            .secret_ref(env, workspace.as_deref(), &asked.name)?;
        let held = self.launcher.held_secret(&reference);
        let id = uuid::Uuid::new_v4().to_string();
        let now = millis();
        let view = json!({
            "id": id, "requester": "Main agent", "name": asked.name, "kind": asked.kind.as_str(),
            "purpose": asked.purpose, "envName": asked.env_name,
            "workspace": workspace.as_deref().and_then(|w| Path::new(w).file_name()).and_then(|n| n.to_str()),
            "ref": reference, "replaces": held.is_some(), "replacesLabel": held,
            "createdAt": now, "expiresAt": now + u64::try_from(TIMEOUT.as_millis()).unwrap_or_default(),
        });
        let say = locked(&self.intake.say).clone().ok_or("cancelled")?;
        let reason = format!(
            "asked the user for \"{}\" ({}) as {reference}",
            asked.name,
            asked.kind.as_str()
        );
        {
            let mut state = locked(&self.intake.state);
            if state.open.len() >= MAX_PENDING {
                return Err("busy: other secret requests are already waiting for the user".into());
            }
            state.open.push(Open {
                id: id.clone(),
                view: view.clone(),
                asked,
                workspace,
                reference,
                turn: turn.clone(),
                text_file: None,
            });
        }
        self.launcher.audit_secret("prompt", &reason);
        self.watch(id.clone(), turn);
        say.event(json!({ "type": "secret-request", "request": view }));
        Ok(id)
    }

    /// Ends the request `id` at its deadline, and when its turn is over: nobody waits for an answer then.
    fn watch(&self, id: String, turn: String) {
        let (intake, launcher, chat) = (
            Arc::clone(self.intake),
            Arc::clone(self.launcher),
            self.chat.clone(),
        );
        let deadline = Instant::now() + TIMEOUT;
        let watches = move || {
            loop {
                let runs = Self::runs(&chat, &turn);
                let mut state = locked(&intake.state);
                if state.at(&id).is_none() {
                    return;
                }
                if Instant::now() >= deadline {
                    intake.finish(
                        &launcher,
                        &mut state,
                        &id,
                        not_stored("timeout"),
                        "block",
                        "no answer before the deadline",
                    );
                } else if !runs {
                    intake.finish(
                        &launcher,
                        &mut state,
                        &id,
                        not_stored("cancelled"),
                        "block",
                        "the turn is over",
                    );
                } else {
                    let _ = intake.ended.wait_timeout(state, LOOK);
                }
            }
        };
        // Without the thread the request still ends with the next answer to it.
        if let Err(e) = thread::Builder::new()
            .name("secret request".into())
            .spawn(watches)
        {
            log(format_args!("chat: a secret request has no deadline: {e}"));
        }
    }

    /// Stores the user's value for the request `id`, which ends it. A refusal leaves it waiting.
    fn submit(
        &self,
        id: &str,
        value: &str,
        via: &str,
        confirmed: Replace,
    ) -> Result<Value, Refused> {
        let turn = {
            let state = locked(&self.intake.state);
            let at = state.at(id).ok_or_else(Refused::gone)?;
            state.open[at].turn.clone()
        };
        let runs = Self::runs(self.chat, &turn);
        // Held to the end: a request has one answer, and one value is stored for it.
        let mut state = locked(&self.intake.state);
        let at = state.at(id).ok_or_else(Refused::gone)?;
        if !runs {
            self.intake.finish(
                self.launcher,
                &mut state,
                id,
                not_stored("cancelled"),
                "block",
                "the turn is over",
            );
            return Err(Refused::gone());
        }
        let open = &state.open[at];
        let clean = normalized(value, open.asked.kind);
        if clean.is_empty() {
            return Err(Refused::new(
                StatusCode::BAD_REQUEST,
                "empty",
                "nothing was captured",
            ));
        }
        let (name, env) = (open.asked.name.clone(), open.asked.env_name.clone());
        let broken = |why: String| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "refused",
                format!("the secret was not stored: {why}"),
            )
        };
        // Without an env name the ref is a free `secret:<label>` slot: asked again, so that an entry which was made
        // since the dialog opened is not overwritten.
        let reference = match env {
            Some(_) => open.reference.clone(),
            None => self
                .launcher
                .secret_ref("", open.workspace.as_deref(), &name)
                .map_err(broken)?,
        };
        if let Some(held) = self.launcher.held_secret(&reference)
            && confirmed == Replace::Unasked
        {
            self.launcher.audit_secret(
                "block",
                &format!("replacing {reference} was not confirmed for \"{name}\""),
            );
            return Err(Refused::new(
                StatusCode::CONFLICT,
                "confirm-replace",
                format!("this replaces your saved {held}; confirm the replacement first"),
            ));
        }
        let (kind, workspace) = (open.asked.kind, open.workspace.as_deref());
        let meta = self
            .launcher
            .store_secret(&reference, &clean, kind, &name, workspace, env.as_deref())
            .map_err(|why| {
                self.launcher.audit_secret(
                    "block",
                    &format!("the vault refused \"{name}\" as {reference}: {why}"),
                );
                broken(why)
            })?;
        let answer = json!({ "stored": true, "ref": reference, "envName": env });
        let said = format!("stored \"{name}\" as {reference} via {via}");
        self.intake
            .finish(self.launcher, &mut state, id, answer, "allow", &said);
        Ok(meta)
    }

    /// Opens an empty file for the value in the user's editor, for a dialog that captures nothing.
    fn text_file(&self, id: &str, confirmed: Replace) -> Result<PathBuf, String> {
        let gone = "this request is no longer waiting";
        let (label, reference) = {
            let state = locked(&self.intake.state);
            let open = &state.open[state.at(id).ok_or(gone)?];
            if let Some(text_file) = &open.text_file
                && text_file.file.try_wait().is_none()
            {
                return Ok(text_file.file.path().to_path_buf());
            }
            let label = open
                .asked
                .env_name
                .clone()
                .unwrap_or_else(|| open.asked.name.clone());
            let reference = open
                .asked
                .env_name
                .is_some()
                .then(|| open.reference.clone());
            (label, reference)
        };
        // As submit: nobody is asked to paste a value that would be refused at the end.
        if let Some(held) = reference.and_then(|r| self.launcher.held_secret(&r))
            && confirmed == Replace::Unasked
        {
            return Err(format!(
                "this replaces your saved {held}; confirm the replacement first"
            ));
        }
        let dir = DirOptions {
            workspace: self.launcher.workspace(),
            ..DirOptions::new(self.launcher.host_env())
        };
        let file = start_fallback(&FallbackOptions {
            timeout: TIMEOUT,
            ..FallbackOptions::new(&label, dir)
        })
        .map_err(|why| {
            self.launcher.audit_secret(
                "block",
                &format!("text-file fallback refused for \"{label}\": {why}"),
            );
            why.to_string()
        })?;
        let file = Arc::new(file);
        let outcome = Arc::new(Outcome::default());
        {
            let mut state = locked(&self.intake.state);
            // It ended while the file was made: dropping the session removes it.
            let at = state.at(id).ok_or(gone)?;
            state.open[at].text_file = Some(TextFile {
                file: Arc::clone(&file),
                outcome: Arc::clone(&outcome),
            });
        }
        let path = file.path().to_path_buf();
        let (intake, launcher, chat, id) = (
            Arc::clone(self.intake),
            Arc::clone(self.launcher),
            self.chat.clone(),
            id.to_owned(),
        );
        let reads = move || {
            let read = file.wait();
            let ctx = Ctx {
                intake: &intake,
                launcher: &launcher,
                chat: &chat,
            };
            let ended = match read {
                FallbackRead::Closed => {
                    Err("the text file was closed before anything was saved".to_owned())
                }
                FallbackRead::Refused(why) => Err(why),
                FallbackRead::Value(value) => ctx
                    .submit(&id, &value, "text-file", confirmed)
                    .map_err(|r| {
                        if r.code == "empty" {
                            "the saved file was empty".to_owned()
                        } else {
                            r.why
                        }
                    }),
            };
            *locked(&outcome.ended) = Some(ended);
            outcome.is.notify_all();
        };
        thread::Builder::new()
            .name("secret file".into())
            .spawn(reads)
            .map_err(|_| "the text file could not be prepared".to_owned())?;
        Ok(path)
    }
}

/// A token for the agent of one start.
pub(super) fn token() -> Option<Secret> {
    Secret::new().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(value: Value) -> Result<(String, Option<String>, bool), String> {
        let Value::Object(body) = value else {
            unreachable!()
        };
        parse(&body).map(|a| (a.name, a.env_name, a.scoped))
    }

    #[test]
    fn a_request_is_checked_as_the_other_engine_checks_it() {
        let good = json!({ "name": " Open\u{202e}AI  key ", "purpose": "to call it", "envName": "OPENAI_API_KEY" });
        assert_eq!(
            asked(good).unwrap(),
            ("Open AI key".into(), Some("OPENAI_API_KEY".into()), false)
        );
        let own = json!({ "name": "db", "purpose": "to read", "envName": "DB_PASSWORD" });
        assert!(
            asked(own).unwrap().2,
            "another name than a provider's is the workspace's"
        );
        for (bad, why) in [
            (json!({ "purpose": "p" }), "`name` is required"),
            (
                json!({ "name": "n".repeat(81), "purpose": "p" }),
                "at most 80",
            ),
            (json!({ "name": "n" }), "`purpose` is required"),
            (
                json!({ "name": "n", "purpose": "p".repeat(401) }),
                "at most 400",
            ),
            (
                json!({ "name": "n", "purpose": "use sk-abcdefghijklmnopqrstuvwx" }),
                "the purpose looks like",
            ),
            (
                json!({ "name": "n", "purpose": "p", "envName": "A B" }),
                "environment variable name",
            ),
            (
                json!({ "name": "n", "purpose": "p", "envName": "NODE_OPTIONS" }),
                "is reserved",
            ),
            (
                json!({ "name": "n", "purpose": "p", "workspaceScoped": true }),
                "needs an `envName`",
            ),
        ] {
            let said = asked(bad).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn a_value_is_trimmed_and_a_key_file_has_unix_lines() {
        assert_eq!(normalized("\u{feff} sk-1 \r\n", VaultKind::Apikey), "sk-1");
        assert_eq!(normalized("a\r\nb\rc\r\n", VaultKind::Pem), "a\nb\nc");
    }
}
