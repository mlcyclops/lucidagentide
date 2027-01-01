// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The routes of the chat: send, attach, status, stop and the answer to a question (`desktop/dev.ts`, `/api/chat*`),
//! and its models, modes and commands.

use std::fmt;
use std::sync::{Arc, Mutex};

use hyper::StatusCode;
use lucid_base::origin_guard::token_valid;
use lucid_session::turn_life::{Ask, Chat, Clocks, Files, MASTER, Note, NoteRefused, Sent, Window};
use lucid_session::util::js_trim;
use serde_json::{Map, Value, json};

use super::beside::locked;
use super::config::{Fresh, NotMade};
use super::grants;
use super::host::Host;
use super::idle::REPORT_MAX;
use super::ownership::Whose;
use super::secrets;
use super::stream::Lines;
use crate::internal::ChatAsk;
use crate::local::Asker;
use crate::log::log;
use crate::start_line::LeftChat;

/// Images of one message.
const IMAGES: usize = 6;

/// What a request of the group asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plan {
    Send,
    Attach,
    Stop,
    Answer,
    Status,
    Config(Fresh),
    Refresh,
    SetConfig,
    Modes,
    SetMode,
    SetUiMode,
    Commands,
    Interject,
    /// The agent takes the notes for it, and those of other agents.
    TakeNotes,
    /// The agent says what it has open.
    OpenWork,
    NewSession,
    Load,
    Busy,
    Needed,
    Health,
    StopCall,
    RecoveryState,
    Resume,
    Recover,
    /// `/api/secret/*`.
    Secret(secrets::Route, secrets::Method),
    /// `/api/sandbox/grant` and `/api/security/sandbox-grant/*`.
    Folder(grants::Route),
}

/// An answer, by how the TypeScript engine writes it.
#[derive(Debug)]
pub(crate) enum Answer {
    /// `json(..)`: status 200, not to be cached.
    Json(String),
    /// `Response.json(..)` with another status.
    Status(StatusCode, String),
    /// A line of JSON for each event.
    Stream(Lines),
}

impl Answer {
    pub(super) fn json(value: &Value) -> Self {
        Self::Json(value.to_string())
    }

    pub(super) fn refused(status: StatusCode, why: &str) -> Self {
        Self::Status(status, json!({ "ok": false, "error": why }).to_string())
    }

    /// What the engine says to a request its handler throws on.
    pub(super) fn internal_error() -> Self {
        Self::json(&json!({ "ok": false, "error": "internal error" }))
    }

    /// `made` as `data`, or why there is none.
    fn made(made: Result<Value, NotMade>) -> Self {
        match made {
            Ok(data) => Self::json(&json!({ "ok": true, "data": data })),
            Err(NotMade::Refused(why)) => Self::json(&json!({ "ok": false, "error": why })),
            Err(NotMade::NotTaken(why, now)) => {
                Self::json(&json!({ "ok": false, "error": why, "data": now }))
            }
            Err(NotMade::Broken(why)) => {
                log(format_args!("chat: {why}"));
                Self::internal_error()
            }
        }
    }

    /// A turn that did not begin.
    fn not_started(why: &str) -> Self {
        let error = json!({ "type": "error", "message": why });
        Self::Stream(Lines::of(&[error, json!({ "type": "done" })]))
    }

    fn watch(window: Window, first: &[Value]) -> Self {
        match Lines::watch(window, first) {
            Ok(lines) => Self::Stream(lines),
            Err(e) => {
                log(format_args!("chat: nobody can watch the turn: {e}"));
                Self::internal_error()
            }
        }
    }
}

/// The notes of the other agents for the chat, which the TypeScript engine has.
const NOTES_THERE: &str = "/api/interject/pending?target=master";

/// How long the end of a goal is waited for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Until {
    /// It knows.
    Told,
    /// Nothing of it works any more, as far as the wait for an answer is enough.
    Over,
}

/// The group's state.
pub struct ChatGroup {
    pub(super) host: Host,
    /// Reads and writes nothing before the first request: until then another engine may have the chat.
    pub(super) open: Mutex<Option<Chat>>,
    clocks: Clocks,
    pub(super) files: Files,
    /// Whose the chat is, as the engine was told that started last.
    pub(super) whose: Mutex<Whose>,
    ui_token: String,
    /// For the lanes, which are that engine's.
    pub(super) asker: Asker,
    /// The session of the run before this one.
    pub(super) previous: Mutex<Value>,
    /// What the next TypeScript engine is told of the chat it gets.
    pub(super) left: Arc<Mutex<Option<LeftChat>>>,
}

impl fmt::Debug for ChatGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatGroup").finish_non_exhaustive()
    }
}

impl ChatGroup {
    /// The chat of this engine. Nothing runs yet.
    pub fn new(host: Host, clocks: Clocks, files: Files, ui_token: String) -> Self {
        Self {
            host,
            open: Mutex::default(),
            clocks,
            files,
            whose: Mutex::default(),
            previous: Mutex::default(),
            left: Arc::default(),
            ui_token,
            asker: Asker::default(),
        }
    }

    /// What an engine that gets the chat from this one is told of it.
    pub fn left(&self) -> Arc<Mutex<Option<LeftChat>>> {
        Arc::clone(&self.left)
    }

    /// The session that is open. The chat does not begin for it.
    pub(crate) fn open_session(&self) -> Option<String> {
        let chat = locked(&self.open).clone()?;
        chat.session()
    }

    /// The chat, which begins with the first use.
    pub(super) fn chat(&self) -> Chat {
        locked(&self.open)
            .get_or_insert_with(|| self.begin())
            .clone()
    }

    /// Nothing runs in it yet.
    pub(super) fn begin(&self) -> Chat {
        let host = &self.host;
        host.restore();
        *locked(&self.previous) = super::recovery::previous(&self.files.last_session);
        let judge = Arc::new(host.rules());
        let app = Box::new(host.clone());
        let chat = Chat::new(app, judge, self.clocks, self.files.clone());
        host.link(&chat);
        chat
    }

    /// What a request of the group asks; `None` for one the group does not have.
    pub(crate) fn plan(method: &str, path: &str, query: Option<&str>) -> Option<Plan> {
        if let Some(route) = secrets::Route::of(path) {
            return Some(Plan::Secret(route, secrets::Method::of(method)));
        }
        Some(match (method, path) {
            ("POST", "/api/chat") => Plan::Send,
            ("POST", "/api/chat/attach") => Plan::Attach,
            ("POST", "/api/chat/cancel") => Plan::Stop,
            ("POST", "/api/chat/permission") => Plan::Answer,
            ("GET", "/api/chat/status") => Plan::Status,
            (_, "/api/config") => {
                Plan::Config(if param(query, "fresh").is_some_and(|value| value == "1") {
                    Fresh::Yes
                } else {
                    Fresh::No
                })
            }
            ("POST", "/api/config/refresh") => Plan::Refresh,
            ("POST", "/api/setConfig") => Plan::SetConfig,
            ("POST", "/api/modes") => Plan::SetMode,
            (_, "/api/modes") => Plan::Modes,
            ("POST", "/api/uimode") => Plan::SetUiMode,
            (_, "/api/commands") => Plan::Commands,
            ("POST", "/api/interject") => Plan::Interject,
            ("POST", "/api/newSession") => Plan::NewSession,
            ("POST", "/api/session/load") => Plan::Load,
            (_, "/api/session/busy") => Plan::Busy,
            ("POST", "/api/needed") => Plan::Needed,
            ("GET", "/api/session-health") => Plan::Health,
            ("POST", "/api/liveness/stop-call") => Plan::StopCall,
            ("GET", "/api/recovery/state") => Plan::RecoveryState,
            ("POST", "/api/recovery/resume") => Plan::Resume,
            ("POST", "/api/recovery/recover") => Plan::Recover,
            ("POST", _) => Plan::Folder(grants::Route::of(path)?),
            _ => return None,
        })
    }

    /// Whether `token`, the request's `x-lucid-token`, opens the route of `plan`.
    pub(crate) fn opens(&self, plan: Plan, token: Option<&str>) -> bool {
        // Only the agent of the chat may ask for a secret: the token of the window does not, so that the card says who
        // really asks.
        if matches!(plan, Plan::Secret(secrets::Route::Request, _)) {
            return self.host.launcher.may_ask_for_secrets(token);
        }
        token_valid(token, &self.ui_token)
    }

    /// What the agent of the chat asks of this program; `None` for what the TypeScript engine answers it.
    pub(crate) fn plan_of_agent(method: &str, path: &str) -> Option<Plan> {
        match (method, path) {
            ("GET", "/api/interject/pending") => Some(Plan::TakeNotes),
            ("POST", "/api/agent/open-work") => Some(Plan::OpenWork),
            ("POST", "/api/sandbox/grant") => Some(Plan::Folder(grants::Route::Grant)),
            _ => None,
        }
    }

    /// Whether the `t` of `query` is the token of the chat's agent.
    pub(crate) fn is_agent(&self, query: Option<&str>) -> bool {
        param(query, "t").is_some_and(|token| self.host.launcher.is_agent(&token))
    }

    pub(crate) fn ui_token(&self) -> &str {
        &self.ui_token
    }

    pub(crate) const fn asker(&self) -> &Asker {
        &self.asker
    }

    /// How the agent of the chat is started, for the lanes that start theirs the same way.
    #[must_use]
    pub fn launcher(&self) -> Arc<crate::chat::launch::Launcher> {
        Arc::clone(&self.host.launcher)
    }

    /// Ends the turn and the agent with everything it started. Blocks.
    pub fn shut_down(&self) {
        self.host.unlink();
        self.host.secrets.end_all(&self.host.launcher);
        let chat = locked(&self.open).clone();
        if let Some(chat) = chat
            && !chat.shut_down()
        {
            log(format_args!("chat: the agent may still run"));
        }
    }

    /// The answer to `plan`, with the request's `body`. Blocks, but not for a turn.
    pub(crate) fn answer(&self, plan: Plan, body: &[u8]) -> Answer {
        // First: it reads what was known and chosen before.
        let chat = &self.chat();
        match plan {
            Plan::Status => return self.status(),
            Plan::Config(fresh) => return Answer::json(&self.host.config(chat, fresh)),
            Plan::Refresh => return Answer::made(Ok(self.host.refresh(chat))),
            Plan::Modes => return Answer::made(self.host.modes(chat)),
            Plan::Commands => return Answer::made(self.host.commands(chat)),
            Plan::TakeNotes => return self.take_notes(),
            Plan::Busy => return self.session_busy(),
            Plan::Health => return self.health(),
            Plan::RecoveryState => return self.recovery_state(),
            Plan::Resume => return self.resume(body),
            Plan::Recover => return self.recover(),
            Plan::OpenWork => return self.open_work(body),
            Plan::Folder(route) => {
                let data = grants::answer(&self.host.launcher, route, body);
                return Answer::json(&json!({ "ok": true, "data": data }));
            }
            Plan::Secret(route, method) => {
                let asked = (route, method);
                return self
                    .host
                    .secrets
                    .answer(&self.host.launcher, chat, asked, body);
            }
            Plan::NewSession if serde_json::from_slice::<Map<_, _>>(body).is_err() => {
                return self.new_session(&Map::new());
            }
            Plan::Stop if body.is_empty() => return self.stop(&Map::new()),
            _ => {}
        }
        // Another value than an object has no fields, null and what is not JSON throw.
        let body = match serde_json::from_slice(body) {
            Ok(Value::Object(body)) => body,
            Ok(Value::Null) | Err(_) => return Answer::internal_error(),
            Ok(_) => Map::new(),
        };
        match plan {
            Plan::Send => self.send(body),
            Plan::Attach => self.attach(&body),
            Plan::Stop => self.stop(&body),
            Plan::Answer => self.permission(&body),
            Plan::SetMode => {
                let mode = match body.get("modeId") {
                    None | Some(Value::Null) => "default".to_owned(),
                    Some(Value::String(mode)) => mode.clone(),
                    Some(other) => other.to_string(),
                };
                Answer::made(self.host.omp_mode(chat, &mode))
            }
            Plan::SetUiMode => Answer::made(self.host.ui_mode(chat, &body)),
            Plan::Interject => self.interject(&body),
            Plan::NewSession => self.new_session(&body),
            Plan::Load => self.load(&body),
            Plan::Needed => self.needed(&body),
            Plan::StopCall => self.stop_call(&body),
            Plan::SetConfig => {
                let field = |name: &str| body.get(name).and_then(Value::as_str);
                Answer::made(match (field("configId"), field("value")) {
                    (Some(id), Some(value)) => self.host.choose(chat, id, value),
                    _ => Err(NotMade::Refused(
                        "configId and value must be strings".into(),
                    )),
                })
            }
            // Answered above.
            Plan::Status
            | Plan::Config(_)
            | Plan::Refresh
            | Plan::Modes
            | Plan::Commands
            | Plan::TakeNotes
            | Plan::OpenWork
            | Plan::Busy
            | Plan::Health
            | Plan::RecoveryState
            | Plan::Resume
            | Plan::Recover
            | Plan::Secret(..)
            | Plan::Folder(_) => Answer::internal_error(),
        }
    }

    fn status(&self) -> Answer {
        let turn = self.chat().status(None, None).map(|s| {
            json!({
                "turnId": s.turn_id, "sessionId": s.session_id, "startedAt": s.started_at,
                "running": s.running,
            })
        });
        Answer::json(&json!({ "data": turn }))
    }

    fn send(&self, mut body: Map<String, Value>) -> Answer {
        let Ok(request_id) = text(&body, "requestId").map(|id| id.map(str::to_owned)) else {
            return Answer::refused(StatusCode::BAD_REQUEST, "requestId must be a string");
        };
        let blocks = images(body.remove("images"));
        // Only a message over the edit link of a shared session carries a name, whatever the guest made of it.
        let guest = body.contains_key("from");
        // That engine waits until this chat has heard what it still wants of it.
        let chat = self.chat();
        // Its files, its account and the note on who watches are the TypeScript engine's.
        let ask = match self.host.ask(&body) {
            Ok(ChatAsk::Ready {
                text,
                shown,
                note,
                goal,
            }) => {
                // A note for a turn that runs goes by what that turn began with.
                if !chat.status(None, None).is_some_and(|turn| turn.running) {
                    let goal = goal.map(|goal| *goal);
                    self.host.approvals.sends(request_id.as_deref(), goal);
                }
                Ask {
                    text,
                    shown: Some(shown),
                    note: Some(note),
                    blocks,
                    request_id,
                    guest,
                }
            }
            Ok(ChatAsk::Refused { refused }) => return Answer::not_started(&refused),
            Err(e) => {
                log(format_args!("chat: a message was not taken: {e}"));
                return Answer::not_started("The chat stream failed.");
            }
        };
        let asked = ask.text.clone();
        let sent = chat.send(ask);
        if let Sent::Started(_) = sent {
            self.host.works_on(&asked);
        }
        match sent {
            Sent::Started(window)
            | Sent::Added(window)
            | Sent::NotAdded(window, NoteRefused::Empty) => Answer::watch(window, &[]),
            // The window puts the message back into the box.
            Sent::NotAdded(window, NoteRefused::Images) => Answer::watch(
                window,
                &[json!({ "type": "note", "text": IMAGES_NOT_ADDED, "returned": true })],
            ),
            Sent::NotAdded(window, why) => {
                let text = format!("Your message was not added to the running turn: {why}.");
                Answer::watch(window, &[json!({ "type": "note", "text": text })])
            }
        }
    }

    fn attach(&self, body: &Map<String, Value>) -> Answer {
        let (turn, request) = match named(body) {
            Ok(named) => named,
            Err(refused) => return refused,
        };
        match self.chat().attach(turn, request) {
            Some(window) => Answer::watch(window, &[]),
            None => Answer::refused(
                StatusCode::CONFLICT,
                "The requested chat turn is no longer available. A different turn will not be attached.",
            ),
        }
    }

    fn stop(&self, body: &Map<String, Value>) -> Answer {
        let (turn, request) = match named(body) {
            Ok(named) => named,
            Err(refused) => return refused,
        };
        let one = turn.is_some() || request.is_some();
        if one && self.chat().status(turn, request).is_none() {
            return Answer::refused(
                StatusCode::CONFLICT,
                "The requested chat turn is no longer available. A different turn will not be canceled.",
            );
        }
        // Whoever stops a round means the goal. What stops it there comes back here with the id of the round.
        if self.host.approvals.others_goal(request) {
            self.stop_goal(Until::Told);
        }
        self.chat().stop(turn, request);
        Answer::json(&json!({ "ok": true, "data": { "cancelled": true } }))
    }

    /// Ends the goal that runs in the chat, if one does.
    pub(super) fn stop_goal(&self, until: Until) {
        let body = json!({ "wait": until == Until::Over }).to_string();
        if self.asker.post("/api/goal/cancel", body.into()).is_none() {
            log(format_args!("chat: nobody said whether a goal was stopped"));
        }
    }

    /// A note for the agent of the chat, or of a lane.
    fn interject(&self, body: &Map<String, Value>) -> Answer {
        let field = |name: &str| match body.get(name) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
        };
        let is = |name: &str| body.get(name) == Some(&Value::Bool(true));
        let target = field("target");
        if js_trim(&target) != MASTER {
            return self.there("/api/interject", body);
        }
        let note = Note {
            text: field("text"),
            guest: is("guest"),
        };
        // The user's own push is for a turn that runs. Another one waits for the next.
        let taken = if is("live") {
            self.chat().note(note)
        } else {
            self.chat().notes().add(MASTER, note)
        };
        Answer::json(&match taken {
            Ok(pending) => json!({ "ok": true, "data": { "pending": pending } }),
            Err(why) => json!({ "ok": false, "code": why.code(), "error": why.to_string() }),
        })
    }

    /// The TypeScript engine's answer, for a lane.
    pub(super) fn there(&self, path: &'static str, body: &Map<String, Value>) -> Answer {
        let body = Value::Object(body.clone()).to_string();
        match self.asker.post(path, body.into()) {
            Some((StatusCode::OK, answer)) => {
                Answer::Json(String::from_utf8_lossy(&answer).into_owned())
            }
            Some((status, answer)) => {
                Answer::Status(status, String::from_utf8_lossy(&answer).into_owned())
            }
            None => {
                log(format_args!("chat: no answer to {path}"));
                Answer::internal_error()
            }
        }
    }

    fn open_work(&self, body: &[u8]) -> Answer {
        let report = (body.len() <= REPORT_MAX)
            .then(|| serde_json::from_slice(body).ok())
            .flatten();
        let work = self.host.launcher.open_work();
        let noted = report.is_some_and(|r| work.note(&r, self.chat().session().as_deref()));
        Answer::json(&json!({ "ok": true, "data": { "noted": noted } }))
    }

    /// The notes for the agent, which reads them after a tool.
    fn take_notes(&self) -> Answer {
        let notes = self.chat().hand_over_notes();
        // Those of other agents are there. The user's come without them.
        let there = self.asker.get(NOTES_THERE);
        let there = there.filter(|(status, _)| *status == StatusCode::OK);
        let mut there: Value = there
            .and_then(|(_, body)| serde_json::from_slice(&body).ok())
            .unwrap_or_default();
        let peer = match there["data"]["peer"].take() {
            Value::Array(peer) => peer,
            _ => Vec::new(),
        };
        Answer::json(&json!({ "ok": true, "data": { "notes": notes, "peer": peer } }))
    }

    /// Anything but a choice the question offers allows nothing.
    fn permission(&self, body: &Map<String, Value>) -> Answer {
        let id = body.get("id").and_then(Value::as_str).unwrap_or_default();
        let resolved = match body.get("optionId") {
            None | Some(Value::Null) => self.chat().answer(id, None),
            Some(Value::String(choice)) => self.chat().answer(id, Some(choice)),
            Some(_) => false,
        };
        Answer::json(&json!({ "ok": true, "data": { "resolved": resolved } }))
    }
}

/// The first value of `name` in a query.
fn param(query: Option<&str>, name: &str) -> Option<String> {
    let mut query = url::form_urlencoded::parse(query.unwrap_or_default().as_bytes());
    query
        .find(|(known, _)| known == name)
        .map(|(_, value)| value.into_owned())
}

/// A text of the body, or none. Err: something else.
fn text<'a>(body: &'a Map<String, Value>, name: &str) -> Result<Option<&'a str>, ()> {
    match body.get(name) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(()),
    }
}

/// The turn a request names, by its id and by the window's own.
fn named(body: &Map<String, Value>) -> Result<(Option<&str>, Option<&str>), Answer> {
    match (text(body, "turnId"), text(body, "requestId")) {
        (Ok(turn), Ok(request)) => Ok((turn, request)),
        _ => Err(Answer::refused(
            StatusCode::BAD_REQUEST,
            "turnId and requestId must be strings",
        )),
    }
}

/// What the person is told whose message has images while a turn runs (`interject_store.ts`).
const IMAGES_NOT_ADDED: &str = "Your message was not added to the running turn: it takes text only. The message is back in the box with its images; send it when the turn is over.";

/// The images of a message as blocks of `session/prompt`.
fn images(sent: Option<Value>) -> Vec<Value> {
    let Some(Value::Array(sent)) = sent else {
        return Vec::new();
    };
    let of = |image: &mut Value, name: &str| match image.get_mut(name).map(Value::take) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    };
    let images = sent.into_iter().filter_map(|mut image| {
        let data = of(&mut image, "data")?;
        Some((data, of(&mut image, "mimeType")?))
    });
    images
        .take(IMAGES)
        .filter(|(data, mime)| !data.is_empty() && !mime.is_empty())
        .map(|(data, mime)| json!({ "type": "image", "data": data, "mimeType": mime }))
        .collect()
}
