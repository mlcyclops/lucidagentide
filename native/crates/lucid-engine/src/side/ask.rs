// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `ask`: Ask Lucid and the buddy's ideas (`/api/ask-lucid`, `/warm` and `/api/buddy/suggest` of
//! `desktop/dev.ts`). The prompts and the scan of each block are those of [`lucid_features`]; what the fleet, the
//! stored sessions and the knowledge graph hold comes from the TypeScript engine. So does the block of a
//! question's attached files.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{self, ScopedJoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_features::agent_buddy::{
    BuddyDeps, BuddyReply, BuddyRequest, BuddyTarget, parse_buddy_request, suggest_for_buddy,
};
use lucid_features::ask_lucid::{parse_question, sanitize_history};
use lucid_features::ask_lucid_service::{
    AskDeps, AskExtras, AskImage, AskPhase, AskReply, CompletionFailed, ReadFailed, ScanFailed,
    ScanVerdict, answer_ask_lucid,
};
use lucid_models::short_answers::{Image, Progress, Question};
use serde_json::{Value, json};

use super::{Models, Side};
use crate::local::{Asked, Feed, Local, Outcome, Writer, body_json};

/// `idleMs` of both.
const IDLE: Duration = Duration::from_secs(45);
/// How long the buddy's answer for one agent stands.
const BUDDY_CACHE: Duration = Duration::from_secs(20);
/// A sign of life this often. The original counts from its last line; the window ignores one more or less.
const PING: Duration = Duration::from_secs(15);

type Read = Result<Value, ReadFailed>;
type Ideas = Arc<OnceLock<BuddyReply>>;

/// The group.
pub struct Ask {
    inner: Arc<Inner>,
}

struct Inner {
    side: Arc<Side>,
    /// The models that answered a picture with an error in this run.
    no_pictures: Mutex<HashSet<String>>,
    /// By surface and agent, with when each was asked.
    buddies: Mutex<HashMap<String, (Instant, Ideas)>>,
}

impl fmt::Debug for Ask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ask").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `{ ok, data, error }` of a reply of either kind.
fn envelope(reply: &impl serde::Serialize) -> Value {
    let data = serde_json::to_value(reply).unwrap_or_default();
    let mut out = json!({ "ok": data["ok"] });
    if let Some(error) = data.get("error").filter(|e| e.is_string()) {
        out["error"] = error.clone();
    }
    out["data"] = data;
    out
}

impl Inner {
    fn view(&self, view: &str, arg: &str) -> Read {
        self.side.view(view, arg).map_err(|why| {
            crate::log::log(format_args!("side: {view} cannot be read: {why}"));
            ReadFailed
        })
    }

    fn verdict(&self, text: &str) -> ScanVerdict {
        match self.side.scan(text) {
            Ok(()) => ScanVerdict {
                block: false,
                reason: String::new(),
            },
            Err(reason) => ScanVerdict {
                block: true,
                reason,
            },
        }
    }

    /// The models of now and a session opened for the next question.
    fn warm(&self) {
        let newest = self.side.models().newest;
        self.side.warm(Some(newest).filter(|m| !m.is_empty()));
    }

    /// The block of the files staged under `ids`, or why the question is refused. Without an answer from the
    /// engine that builds and scans it, the question is refused.
    fn attached(&self, ids: &Value) -> Result<String, String> {
        if ids.is_null() || ids.as_array().is_some_and(Vec::is_empty) {
            return Ok(String::new());
        }
        let seen = self.side.view("attached", &ids.to_string());
        let seen = seen.map_err(|why| {
            crate::log::log(format_args!(
                "side: the attached files cannot be read: {why}"
            ));
            "The attached files could not be read.".to_owned()
        })?;
        match (seen["block"].as_str(), seen["refused"].as_str()) {
            (Some(block), _) => Ok(block.to_owned()),
            (_, why) => Err(why
                .unwrap_or("The attached files could not be read.")
                .to_owned()),
        }
    }

    /// Answers one question. `say` gets the phases, for a window that shows them.
    fn answer(
        &self,
        body: &Value,
        question: &str,
        attached: &str,
        say: &dyn Fn(Value),
    ) -> AskReply {
        let models = self.side.models();
        let history = sanitize_history(&body["history"]);
        let extras = AskExtras {
            attached_files: attached,
            ..AskExtras::from_body(body)
        };
        thread::scope(|scope| {
            // The three slow reads run side by side, as in the original.
            let deps = Deps {
                inner: self,
                models: &models,
                say,
                ran_on: RefCell::default(),
                fleet: RefCell::new(Some(scope.spawn(|| self.view("status", "")))),
                sessions: RefCell::new(Some(scope.spawn(|| self.view("sessions", "")))),
                knowledge: RefCell::new(Some(scope.spawn(|| self.view("knowledge", question)))),
            };
            answer_ask_lucid(question, &history, &deps, &extras)
        })
    }

    fn ideas(&self, request: &BuddyRequest) -> BuddyReply {
        let key = match &request.target {
            BuddyTarget::Lane(id) => format!("lane:{id}"),
            _ => "main:".to_owned(),
        };
        let cell = {
            let mut kept = lock(&self.buddies);
            kept.retain(|_, (at, _)| at.elapsed() < BUDDY_CACHE);
            let entry = kept.entry(key);
            Arc::clone(
                &entry
                    .or_insert_with(|| (Instant::now(), Ideas::default()))
                    .1,
            )
        };
        // A second window that asks meanwhile waits for the same answer.
        cell.get_or_init(|| {
            let models = self.side.models();
            suggest_for_buddy(
                request,
                &Buddy {
                    inner: self,
                    models: &models,
                },
            )
        })
        .clone()
    }
}

type Slot<'s> = RefCell<Option<ScopedJoinHandle<'s, Read>>>;

fn joined(slot: &Slot<'_>) -> Read {
    let running = slot.borrow_mut().take();
    running
        .and_then(|read| read.join().ok())
        .unwrap_or(Err(ReadFailed))
}

/// What one question reads and asks.
struct Deps<'a, 's> {
    inner: &'a Inner,
    models: &'a Models,
    say: &'a dyn Fn(Value),
    /// The model omp ran it on, when it is not the one asked for.
    ran_on: RefCell<Option<String>>,
    fleet: Slot<'s>,
    sessions: Slot<'s>,
    knowledge: Slot<'s>,
}

impl Deps<'_, '_> {
    fn phase(&self, phase: &str, model: Option<&str>) {
        let mut event = json!({ "type": "phase", "phase": phase });
        if let Some(model) = model {
            event["model"] = model.into();
        }
        (self.say)(event);
    }
}

impl AskDeps for Deps<'_, '_> {
    fn fleet_status(&self) -> Read {
        joined(&self.fleet)
    }

    fn orbit(&self) -> Read {
        self.inner.view("goal", "")
    }

    fn knowledge(&self, _: &str) -> Read {
        joined(&self.knowledge)
    }

    fn lane_transcript(&self, lane_id: &str) -> Read {
        self.inner.view("transcript", lane_id)
    }

    fn sessions(&self) -> Read {
        joined(&self.sessions)
    }

    fn session_tail(&self, session_id: &str) -> Read {
        self.inner.view("tail", session_id)
    }

    fn current_session_id(&self) -> Option<String> {
        let open = self.inner.view("session", "").ok()?;
        open.as_str().map(str::to_owned)
    }

    fn scan(&self, text: &str) -> Result<ScanVerdict, ScanFailed> {
        Ok(self.inner.verdict(text))
    }

    fn pin_model(&self) -> Result<Option<String>, String> {
        self.inner
            .side
            .pin(Some(&self.models.newest), &self.models.current)
    }

    fn model_used(&self) -> Option<String> {
        self.ran_on.borrow().clone()
    }

    fn on_phase(&self, phase: AskPhase, model: Option<&str>) {
        self.phase(phase.as_str(), model);
    }

    fn complete(
        &self,
        system: &str,
        user: &str,
        model: Option<&str>,
        images: &[AskImage<'_>],
    ) -> Result<String, CompletionFailed> {
        let side = &self.inner.side;
        let recommended = Some(self.models.recommended.as_str()).filter(|m| !m.is_empty());
        let fallback = recommended
            .filter(|m| Some(*m) != model)
            .and_then(|m| side.pin(Some(m), &self.models.current).ok().flatten());
        let question = Question {
            system: system.to_owned(),
            user: user.to_owned(),
            model: model.map(str::to_owned),
            fallback,
            idle: Some(IDLE),
            images: images
                .iter()
                .map(|image| Image {
                    data: image.data.to_owned(),
                    mime_type: image.mime_type.to_owned(),
                })
                .collect(),
            signal: None,
        };
        let answer = side.ask(&question, |progress| match progress {
            Progress::Queued => self.phase("queued", None),
            Progress::Starting => self.phase("starting", None),
            Progress::Model(Some(ran)) if Some(ran.as_str()) != model => {
                self.phase("asking", Some(&ran));
                *self.ran_on.borrow_mut() = Some(ran);
            }
            Progress::Writing => self.phase("writing", None),
            _ => {}
        });
        Ok(answer.text)
    }

    fn vision_refused(&self, model: Option<&str>) -> bool {
        lock(&self.inner.no_pictures).contains(model.unwrap_or_default())
    }

    fn note_vision_refused(&self, model: Option<&str>) {
        lock(&self.inner.no_pictures).insert(model.unwrap_or_default().to_owned());
    }

    fn on_lockdown_block(&self, reason: &str) {
        self.inner.side.refused("ask-lucid-lockdown", reason);
    }

    fn now(&self) -> f64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        since.map_or(0.0, |d| d.as_secs_f64() * 1000.0).floor()
    }
}

/// What the buddy reads and asks.
struct Buddy<'a> {
    inner: &'a Inner,
    models: &'a Models,
}

impl BuddyDeps for Buddy<'_> {
    fn fleet_status(&self) -> Read {
        self.inner.view("status", "")
    }

    fn lane_transcript(&self, lane_id: &str) -> Read {
        self.inner.view("transcript", lane_id)
    }

    fn current_session_id(&self) -> Option<String> {
        let open = self.inner.view("session", "").ok()?;
        open.as_str().map(str::to_owned)
    }

    fn session_tail(&self, session_id: &str) -> Read {
        self.inner.view("buddy-tail", session_id)
    }

    fn scan(&self, text: &str) -> Result<ScanVerdict, ScanFailed> {
        Ok(self.inner.verdict(text))
    }

    fn pin_model(&self) -> Result<Option<String>, String> {
        self.inner
            .side
            .pin(Some(&self.models.buddy), &self.models.current)
    }

    fn complete(
        &self,
        system: &str,
        user: &str,
        model: Option<&str>,
    ) -> Result<String, CompletionFailed> {
        let question = Question {
            system: system.to_owned(),
            user: user.to_owned(),
            model: model.map(str::to_owned),
            idle: Some(IDLE),
            ..Question::default()
        };
        Ok(self.inner.side.ask(&question, |_| {}).text)
    }
}

impl Ask {
    /// Nothing is started before the first question.
    #[must_use]
    pub fn new(side: Arc<Side>) -> Self {
        Self {
            inner: Arc::new(Inner {
                side,
                no_pictures: Mutex::default(),
                buddies: Mutex::default(),
            }),
        }
    }

    fn ask(&self, body: Value) -> Outcome {
        let question = match parse_question(&body["text"]) {
            Ok(question) => question.to_owned(),
            Err(why) => return Outcome::json(&envelope(&AskReply::refused(why))),
        };
        let attached = match self.inner.attached(&body["attachments"]) {
            Ok(attached) => attached,
            Err(why) => return Outcome::json(&envelope(&AskReply::refused(&why))),
        };
        let inner = Arc::clone(&self.inner);
        if body["stream"] != true {
            let reply = inner.answer(&body, &question, &attached, &|_| {});
            thread::spawn(move || inner.warm());
            return Outcome::json(&envelope(&reply));
        }
        let (writer, feed) = Feed::channel();
        inner.side.ping(&writer, PING);
        let label = "ask-lucid".to_owned();
        let run = move |writer: Writer| {
            let say = |event: Value| writer.line(&event);
            let reply = inner.answer(&body, &question, &attached, &say);
            say(json!({ "type": "reply", "data": reply }));
            drop(writer);
            inner.warm();
        };
        match thread::Builder::new()
            .name(label)
            .spawn(move || run(writer))
        {
            Ok(_) => Outcome::Stream(feed),
            Err(e) => Outcome::failed(&e),
        }
    }

    fn suggest(&self, body: &Value) -> Outcome {
        match parse_buddy_request(body) {
            Ok(request) => Outcome::json(&envelope(&self.inner.ideas(&request))),
            Err(why) => Outcome::json(&envelope(&BuddyReply::refused(why))),
        }
    }
}

impl Local for Ask {
    fn group(&self) -> &'static str {
        "ask"
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        if asked.method == "POST" && asked.path == "/api/ask-lucid/warm" {
            let inner = Arc::clone(&self.inner);
            thread::spawn(move || inner.warm());
            return Outcome::json(&json!({ "ok": true }));
        }
        let body = match body_json(body) {
            Ok(body) => body,
            Err(answer) => return answer,
        };
        match (asked.method, asked.path) {
            ("POST", "/api/ask-lucid") => self.ask(body),
            ("POST", "/api/buddy/suggest") => self.suggest(&body),
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}
