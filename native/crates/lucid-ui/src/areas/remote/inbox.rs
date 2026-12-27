// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What guests with an edit link ask of this machine (`startCollabHostPoll`, `app.ts`): a prompt,
//! a stop, another model, another folder. The engine holds them in an inbox that is emptied by
//! reading it, so it is read only after the engine said the share is live and may be driven, and
//! what was read before a stop is dropped.
//!
//! Prompts and stops go to the conversation, which runs them as the user's own. A model or folder
//! was offered by the engine and checked there; it is switched here the way the pickers do it.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::remote::{CollabGuestInbox, GuestPick, GuestWorkspacePick};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::share::{Answer, READ_WITHIN, answer};
use crate::areas::chat::parts::guest::{GuestPrompt, GuestStop};
use crate::areas::providers::picker::{ModelConfig, clean_model_name};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

const INBOX: &str = "/api/collab/guest-inbox";

#[derive(Debug)]
enum Reply {
    /// The inbox, stamped with the share generation it was read in.
    Read(u64, Result<CollabGuestInbox, String>),
    Model(GuestPick, Answer),
    Folder(GuestWorkspacePick, Answer),
}

/// The guests' requests on their way in.
#[derive(Debug, Default)]
pub(super) struct Inbox {
    /// When the read under way was asked.
    reading: Option<f64>,
    replies: Arc<Mutex<Vec<Reply>>>,
}

/// A guest's name as shown: their own text, cut as the engine cuts it.
pub(crate) fn shown_name(from: &str) -> String {
    let name: String = from.trim().chars().take(48).collect();
    if name.is_empty() {
        "guest".to_owned()
    } else {
        name
    }
}

fn warn(ctx: &AreaCtx<'_>, title: String, why: impl Into<String>) {
    ctx.toast(
        ToastOpts::new(title, why)
            .tone(ToastTone::Warn)
            .timeout(5000.0),
    );
}

impl Inbox {
    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Answer) -> Reply + Send + 'static,
    ) {
        let replies = Arc::clone(&self.replies);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                replies
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(wrap(answer(r)));
            }),
        );
    }

    /// Reads the inbox, unless a read is still under way.
    pub(super) fn read(&mut self, ctx: &AreaCtx<'_>, generation: u64) {
        let now = ctx.time();
        if self.reading.is_some_and(|at| now < at + READ_WITHIN) {
            return;
        }
        self.reading = Some(now);
        self.send(ctx, EngineCall::get(INBOX), move |a| {
            let read = a.and_then(|v| {
                serde_json::from_value(v)
                    .map_err(|_| "It asked for something this version cannot read.".to_owned())
            });
            Reply::Read(generation, read)
        });
    }

    /// Applies the replies that came in. `live` is the generation of a share that guests may
    /// drive now, if there is one.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>, live: Option<u64>) {
        let replies =
            std::mem::take(&mut *self.replies.lock().unwrap_or_else(PoisonError::into_inner));
        for reply in replies {
            match reply {
                Reply::Read(generation, read) => {
                    self.reading = None;
                    if live != Some(generation) {
                        // The share ended or was stopped: its guests have no say any more.
                        continue;
                    }
                    match read {
                        Ok(inbox) => self.take(ctx, inbox),
                        Err(why) => warn(ctx, "A guest's request was lost".to_owned(), why),
                    }
                }
                Reply::Model(pick, a) => model_switched(ctx, &pick, a),
                Reply::Folder(pick, a) => folder_switched(ctx, &pick, a),
            }
        }
    }

    fn take(&self, ctx: &AreaCtx<'_>, inbox: CollabGuestInbox) {
        if inbox.abort {
            ctx.raise(ShellEvent::of(GuestStop));
        }
        if let Some(p) = inbox.prompt {
            ctx.raise(ShellEvent::of(GuestPrompt {
                from: shown_name(&p.from),
                text: p.text,
                images: p.images.unwrap_or_default(),
            }));
        }
        if let Some(pick) = inbox.model {
            let body = json!({ "configId": "model", "value": pick.value }).to_string();
            let call = EngineCall::post("/api/setConfig", body);
            self.send(ctx, call, move |a| Reply::Model(pick, a));
        }
        if let Some(pick) = inbox.workspace {
            if ctx.restoring() {
                warn(
                    ctx,
                    format!("{}'s folder was not opened", shown_name(&pick.from)),
                    "LUCID is restoring your previous session.",
                );
                return;
            }
            ctx.recovery_moved_on();
            let body = json!({ "path": pick.path }).to_string();
            let call = EngineCall::post("/api/workspace", body);
            self.send(ctx, call, move |a| Reply::Folder(pick, a));
        }
    }
}

/// `runGuestModelLocally`, once the engine confirmed it. Not the user's sticky default.
fn model_switched(ctx: &AreaCtx<'_>, pick: &GuestPick, a: Answer) {
    let who = shown_name(&pick.from);
    let config = a.map(|data| ModelConfig::from_json(&data));
    match config {
        Ok(c) if c.current == pick.value => {
            let name = c.options.iter().find(|o| o.value == pick.value);
            let name = name.map_or(pick.value.as_str(), |o| clean_model_name(&o.name));
            ctx.toast(ToastOpts::new(format!("{who} switched the model"), name).timeout(3500.0));
        }
        Ok(_) => warn(
            ctx,
            format!("{who} could not switch the model"),
            "The engine did not confirm the selected model.",
        ),
        Err(why) => warn(ctx, format!("{who} could not switch the model"), why),
    }
}

/// `runGuestWorkspaceLocally`, once the engine moved there: every area starts over.
fn folder_switched(ctx: &AreaCtx<'_>, pick: &GuestWorkspacePick, a: Answer) {
    let who = shown_name(&pick.from);
    match a {
        Ok(data) if data["current"].as_str() == Some(pick.path.as_str()) => {
            ctx.raise(ShellEvent::WorkspaceOpened(PathBuf::from(&pick.path)));
            let desc = pick.path.as_str();
            ctx.toast(ToastOpts::new(format!("{who} switched the folder"), desc).timeout(3500.0));
        }
        // The engine answers ok with the folder it kept when the asked one is gone.
        Ok(data) => {
            let kept = data.get("name").and_then(Value::as_str).unwrap_or("open");
            warn(
                ctx,
                format!("{who} could not switch the folder"),
                format!("The workspace is still {kept}."),
            );
        }
        Err(why) => warn(ctx, format!("{who} could not switch the folder"), why),
    }
}
