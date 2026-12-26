// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Archive, restore, delete and clearing the ingest sessions (`app.ts` `archiveOne`,
//! `restoreOne`, `loadArchived`, `confirmDeleteSession`, `confirmClearIngest`): the engine calls,
//! the toasts that ask and report, and the two groups under the chats.
//!
//! The engine decides what may move or go. Toasts outlive the screen, so both their buttons and
//! the replies are read in the area's background pass.

use super::switch::restoring_toast;
use std::sync::{Arc, Mutex, PoisonError};

use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::sessions::{Listing, reply_data};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

const NO_ANSWER: &str = "The engine did not answer.";
/// A toast that asks replaces the one before it.
const DELETE_KEY: &str = "session-delete";
const CLEAR_KEY: &str = "session-ingest-clear";

/// The `/api/sessions/archived` answer never came.
#[derive(Debug)]
pub(super) struct Unread;

/// What a pressed toast button does.
#[derive(Debug)]
enum Intent {
    Undo(String),
    Delete { id: String, open: bool },
    ClearIngest,
}

/// A reply, landed on the next frame. `None` is no usable answer.
#[derive(Debug)]
enum Reply {
    Archived(Option<Value>),
    Restored(Option<Value>),
    /// Who Main is, asked before a delete.
    Main {
        id: String,
        title: String,
        data: Option<Value>,
    },
    Deleted {
        open: bool,
        data: Option<Value>,
    },
    Cleared(Option<Value>),
}

type Inbox<T> = Arc<Mutex<T>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The `data` of an archived list reply; `None` is no usable answer.
type Answer = Option<Value>;

/// The groups under the chats and the row actions.
#[derive(Debug, Default)]
pub(super) struct Shelf {
    pub(super) ingest_open: bool,
    pub(super) archived_open: bool,
    /// The Archived group's rows; `None` while they first load.
    pub(super) archived: Option<Result<Listing, Unread>>,
    /// The archived count the rows were last asked for.
    asked: Option<u64>,
    /// A new request drops the box of the one before it.
    rows: Inbox<Option<Answer>>,
    inbox: Inbox<Vec<Reply>>,
    offered: Vec<(ToastAction, Intent)>,
}

/// Whether an action's `data` says it happened, else the engine's reason.
fn outcome(data: Option<&Value>) -> Result<(), Option<&str>> {
    let Some(data) = data else {
        return Err(None);
    };
    if data.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let why = data.get("error").and_then(Value::as_str);
    Err(why.filter(|s| !s.is_empty()))
}

fn failed(title: &str, why: &str, tone: ToastTone, ms: f64) -> ToastOpts {
    ToastOpts::new(title, why)
        .tone(tone)
        .timeout(ms)
        .action(ToastAction::new("OK"))
}

impl Shelf {
    pub(super) fn toggle_archived(&mut self) {
        self.archived_open = !self.archived_open;
        self.archived = None;
        self.asked = None;
        self.rows = Inbox::default();
    }

    /// Reads the open Archived group again when the list's count moved (opened, restored,
    /// auto-archived). The painted rows stay until the answer.
    pub(super) fn follow(&mut self, count: u64, ctx: &AreaCtx<'_>) {
        if !self.archived_open || self.asked == Some(count) {
            return;
        }
        self.asked = Some(count);
        self.rows = Inbox::default();
        let rows = Arc::clone(&self.rows);
        ctx.engine().call(
            EngineCall::get("/api/sessions/archived"),
            Box::new(move |r| {
                *lock(&rows) = Some(r.ok().as_deref().and_then(reply_data));
            }),
        );
    }

    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        map: impl FnOnce(Option<Value>) -> Reply + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                lock(&inbox).push(map(r.ok().as_deref().and_then(reply_data)));
            }),
        );
    }

    fn post(path: &str, id: &str) -> EngineCall {
        EngineCall::post(path, json!({ "id": id }).to_string())
    }

    pub(super) fn archive(&self, id: &str, ctx: &AreaCtx<'_>) {
        let id = id.to_owned();
        self.send(ctx, Self::post("/api/session/archive", &id), |data| {
            // The id rides along for Undo.
            Reply::Archived(data.map(|mut d| {
                d["id"] = id.into();
                d
            }))
        });
    }

    pub(super) fn restore(&self, id: &str, ctx: &AreaCtx<'_>) {
        self.send(ctx, Self::post("/api/session/restore", id), Reply::Restored);
    }

    /// A delete first asks whether Main works, and which session it holds.
    pub(super) fn delete(&self, id: &str, title: &str, ctx: &AreaCtx<'_>) {
        // Deleting the session Main holds resets the conversation, under the restore's hold.
        if ctx.restoring() {
            restoring_toast(ctx);
            return;
        }
        let (id, title) = (id.to_owned(), title.to_owned());
        self.send(ctx, EngineCall::get("/api/session/busy"), |data| {
            Reply::Main { id, title, data }
        });
    }

    fn offer(&mut self, action: ToastAction, intent: Intent) -> ToastAction {
        self.offered.push((action.clone(), intent));
        action
    }

    pub(super) fn clear_ingest(&mut self, ctx: &AreaCtx<'_>) {
        let clear = self.offer(ToastAction::new("Clear").danger(), Intent::ClearIngest);
        ctx.toast(
            ToastOpts::new(
                "Clear ingest sessions?",
                "Deletes the throwaway 'Extract DURABLE facts\u{2026}' extraction sessions from disk. Your chats and your knowledge graph are NOT affected.",
            )
            .tone(ToastTone::Warn)
            .key(CLEAR_KEY)
            .action(ToastAction::new("Cancel"))
            .action(clear),
        );
    }

    /// Acts on pressed toast buttons and landed replies. True when the list should reload.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) -> bool {
        self.pressed(ctx);
        let rows = lock(&self.rows).take();
        if let Some(data) = rows {
            self.archived = Some(data.as_ref().and_then(Listing::parse).ok_or(Unread));
        }
        let replies = std::mem::take(&mut *lock(&self.inbox));
        let mut reload = false;
        for reply in replies {
            reload |= self.apply(reply, ctx);
        }
        reload
    }

    fn pressed(&mut self, ctx: &AreaCtx<'_>) {
        for (action, intent) in std::mem::take(&mut self.offered) {
            if !action.take_press() {
                if action.is_offered() {
                    self.offered.push((action, intent));
                }
                continue;
            }
            match intent {
                Intent::Undo(id) => self.restore(&id, ctx),
                // Offered before the hold, pressed during it.
                Intent::Delete { .. } if ctx.restoring() => restoring_toast(ctx),
                Intent::Delete { id, open } => {
                    self.send(ctx, Self::post("/api/session/delete", &id), move |data| {
                        Reply::Deleted { open, data }
                    });
                }
                Intent::ClearIngest => self.send(
                    ctx,
                    EngineCall::post("/api/sessions/ingest/clear", "{}"),
                    Reply::Cleared,
                ),
            }
        }
    }

    fn apply(&mut self, reply: Reply, ctx: &AreaCtx<'_>) -> bool {
        match reply {
            Reply::Archived(data) => match outcome(data.as_ref()) {
                Ok(()) => {
                    let id = data.as_ref().and_then(|d| d.get("id")?.as_str());
                    let undo = self.offer(
                        ToastAction::new("Undo"),
                        Intent::Undo(id.unwrap_or_default().to_owned()),
                    );
                    ctx.toast(
                        ToastOpts::new(
                            "Session archived",
                            "It is in the Archived group. Search still finds it.",
                        )
                        .timeout(5000.0)
                        .action(undo),
                    );
                    true
                }
                Err(why) => {
                    let why = why.unwrap_or(NO_ANSWER);
                    ctx.toast(failed("Couldn't archive", why, ToastTone::Warn, 6000.0));
                    false
                }
            },
            Reply::Restored(data) => match outcome(data.as_ref()) {
                Ok(()) => true,
                Err(why) => {
                    let why = why.unwrap_or(NO_ANSWER);
                    ctx.toast(failed("Couldn't restore", why, ToastTone::Warn, 6000.0));
                    false
                }
            },
            Reply::Main { id, title, data } => {
                self.ask_delete(&id, &title, data.as_ref(), ctx);
                false
            }
            Reply::Deleted { open, data } => match outcome(data.as_ref()) {
                Ok(()) => {
                    if open {
                        ctx.raise(ShellEvent::SessionReset);
                    }
                    ctx.toast(ToastOpts::new("Session deleted", "").timeout(1600.0));
                    true
                }
                Err(why) => {
                    let why = why.unwrap_or("Try again in a moment.");
                    ctx.toast(failed("Couldn't delete", why, ToastTone::Danger, 4000.0));
                    false
                }
            },
            Reply::Cleared(data) => {
                if outcome(data.as_ref()).is_err() {
                    ctx.toast(failed(
                        "Couldn't clear",
                        "Some sessions may still be open. Try again.",
                        ToastTone::Danger,
                        5000.0,
                    ));
                    return false;
                }
                let cleared = data.as_ref().and_then(|d| d.get("cleared")?.as_u64());
                let title = match cleared.unwrap_or(0) {
                    0 => "Nothing to clear".to_owned(),
                    1 => "Cleared 1 ingest session".to_owned(),
                    n => format!("Cleared {n} ingest sessions"),
                };
                ctx.toast(
                    ToastOpts::new(title, "Your chats and knowledge graph are unchanged.")
                        .timeout(3000.0),
                );
                true
            }
        }
    }

    fn ask_delete(&mut self, id: &str, title: &str, main: Option<&Value>, ctx: &AreaCtx<'_>) {
        let Some(main) = main else {
            ctx.toast(failed(
                "Couldn't delete",
                NO_ANSWER,
                ToastTone::Danger,
                4000.0,
            ));
            return;
        };
        let text = |key| main.get(key).and_then(Value::as_str);
        if text("busy").is_some_and(|b| !b.is_empty()) {
            ctx.toast(failed(
                "Finish the current turn first",
                "Stop or let the reply finish, then delete the session.",
                ToastTone::Warn,
                3000.0,
            ));
            return;
        }
        let open = text("sessionId") == Some(id);
        let delete = self.offer(
            ToastAction::new("Delete").danger(),
            Intent::Delete {
                id: id.to_owned(),
                open,
            },
        );
        ctx.toast(
            ToastOpts::new(
                "Delete session?",
                format!(
                    "\"{title}\" will be removed from history. This can't be undone. (Audit/provenance records are kept.)"
                ),
            )
            .tone(ToastTone::Warn)
            .timeout(8000.0)
            .key(DELETE_KEY)
            .action(delete)
            .action(ToastAction::new("Cancel")),
        );
    }
}
