// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-CMD.1: the agent created a "/" command (`onSlashCommandCreated` in app.ts). It is saved
//! through the engine, which validates and scans it; only a saved command is announced and listed.

use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::agents::UserCommand;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::ChatArea;
use super::super::events::ChatEvent;
use super::ChatPart;
use crate::areas::{AreaCtx, EngineCall};

type Inbox = Arc<Mutex<Vec<Result<UserCommand, String>>>>;

#[derive(Debug, Default)]
pub(super) struct Part {
    inbox: Inbox,
}

/// The saved command of a `POST /api/usercommand` reply, or why it was not saved.
fn saved(body: &str) -> Result<UserCommand, String> {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let d = &v["data"];
    if d["ok"] == true
        && let Ok(c) = serde_json::from_value(d["command"].clone())
    {
        return Ok(c);
    }
    let why = d["reason"].as_str().or_else(|| d["errors"][0].as_str());
    Err(why.unwrap_or("rejected at the security gate").to_owned())
}

impl ChatPart for Part {
    fn on_turn_event(
        &mut self,
        _chat: &mut ChatArea,
        event: &ChatEvent,
        ctx: &AreaCtx<'_>,
        _now: f64,
    ) {
        let ChatEvent::SlashCommandCreated(command) = event else {
            return;
        };
        let command: Value = serde_json::from_str(command).unwrap_or_default();
        let body = json!({ "command": command }).to_string();
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::post("/api/usercommand", body),
            Box::new(move |r| {
                let r = r.map_err(|_| "LUCID's engine did not answer.".to_owned());
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(r.and_then(|b| saved(&b)));
            }),
        );
    }

    fn background(&mut self, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        let got = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for r in got {
            match r {
                Ok(c) => {
                    let args = c.body.contains("$ARGS")
                        || ('1'..='9').any(|d| c.body.contains(&format!("${d}")));
                    let desc = if c.mode == "skill" {
                        format!("Type /{} to activate it as a skill.", c.name)
                    } else {
                        let takes = if args { " (takes arguments)" } else { "" };
                        format!("Type /{} to run it{takes}.", c.name)
                    };
                    ctx.toast(ToastOpts::new(format!("Created /{}", c.name), desc).timeout(4200.0));
                    chat.composer.add_command(c);
                }
                Err(why) => ctx.toast(
                    ToastOpts::new("Couldn't create the command", why).tone(ToastTone::Danger),
                ),
            }
        }
    }
}
