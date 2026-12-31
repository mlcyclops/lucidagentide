// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Message links in Main and Fleet. Only a native click can ask the question. Neither the
//! destination nor the answer goes to the engine, and no path is probed before approval.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::{Context, Id, Ui};
use lucid_base::chat_document::{confirmed_file, proposal};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, ButtonKind, Dialog, dialog_actions, dialog_header, settling};
use lucid_ui_kit::type_scale::BODY;
use lucid_ui_kit::widgets::ToastOpts;

use super::{ChatArea, ChatPart};
use crate::areas::preview::Desktop;
use crate::areas::settings::fetch::Call;
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

const UNAVAILABLE: &str = "Opening documents is unavailable in this window.";
const REFUSED: &str = "Choose a supported document path or an HTTP or HTTPS address.";
const TIMEOUT: f64 = 10.0;

fn click_id(egui: &Context) -> Id {
    Id::unique(("chat-message-link", egui.cumulative_pass_nr()))
}

pub(in crate::areas::chat) fn clicked(egui: &Context, url: String) {
    let id = click_id(egui);
    egui.data_mut(|d| d.insert_temp(id, url));
}

#[derive(Debug, Default)]
pub(super) struct Part(Links<Option<String>>);

impl ChatPart for Part {
    fn on_reset(&mut self, _chat: &mut ChatArea) {
        self.0.cancel();
    }

    fn on_shell_event(&mut self, _chat: &mut ChatArea, event: &ShellEvent, _ctx: &AreaCtx<'_>) {
        if matches!(event, ShellEvent::SessionSwitching)
            || event.get::<crate::areas::fleet::MainMoved>().is_some()
            || event.get::<crate::old_window::Returned>().is_some()
        {
            self.0.cancel();
        }
    }

    fn thread_ui(&mut self, chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let id = click_id(ui.ctx());
        if let Some(url) = ui.ctx().data_mut(|d| d.remove_temp::<String>(id)) {
            self.0
                .click(ui.ctx(), ctx, url, chat.opened.id.clone(), None);
        }
        self.0.show(ui.ctx(), ctx, |session| {
            !chat.opened.switching && session == &chat.opened.id
        });
    }
}

/// A single question tied to the session or lane that painted the link.
#[derive(Debug, Default)]
pub(in crate::areas) struct Links<S> {
    pending: Option<Box<Pending<S>>>,
    opening: Option<Receiver<bool>>,
}

#[derive(Debug)]
struct Pending<S> {
    source: S,
    frame: u64,
    deadline: f64,
    stage: Stage,
}

#[derive(Debug)]
enum Stage {
    Workspace(String, Call),
    Confirm(PathBuf),
    Policy(PathBuf, Call),
}

fn refused(ctx: &AreaCtx<'_>, why: &str) {
    ctx.toast(ToastOpts::new("Link not opened", why));
}

impl<S> Links<S> {
    pub(in crate::areas) fn cancel(&mut self) {
        self.pending = None;
    }

    /// A lane supplies its own cwd. Only Main may look up the current workspace, never a root
    /// from the message, a recent folder or the process working directory.
    pub(in crate::areas) fn click(
        &mut self,
        egui: &Context,
        ctx: &AreaCtx<'_>,
        href: String,
        source: S,
        lane: Option<&str>,
    ) {
        if ctx.open_external(&href).is_ok() {
            return;
        }
        if self.pending.is_some() || self.opening.is_some() {
            return refused(ctx, "Finish opening the previous document first.");
        }
        if Desktop::of(egui).is_none() {
            return refused(ctx, UNAVAILABLE);
        }
        let stage = if let Some(path) = proposal(&href, lane.map(Path::new)) {
            Stage::Confirm(path)
        } else if lane.is_none() {
            let mut read = Call::default();
            read.send(ctx, EngineCall::get("/api/workspace"));
            Stage::Workspace(href, read)
        } else {
            return refused(ctx, REFUSED);
        };
        self.pending = Some(Box::new(Pending {
            source,
            stage,
            frame: egui.cumulative_frame_nr(),
            deadline: egui.input(|i| i.time) + TIMEOUT,
        }));
    }

    pub(in crate::areas) fn show(
        &mut self,
        egui: &Context,
        ctx: &AreaCtx<'_>,
        current: impl FnOnce(&S) -> bool,
    ) {
        if let Some(rx) = &self.opening {
            match rx.try_recv() {
                Ok(true) => self.opening = None,
                Ok(false) | Err(TryRecvError::Disconnected) => {
                    self.opening = None;
                    refused(
                        ctx,
                        "The document is missing, unsafe or could not be opened.",
                    );
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(mut question) = self.pending.take() else {
            return;
        };
        let frame = egui.cumulative_frame_nr();
        if frame > question.frame + 1 || !current(&question.source) || ctx.restoring() {
            return refused(ctx, "The conversation changed. Click the link again.");
        }
        question.frame = frame;
        match question.advance(egui, ctx) {
            Ok(Action::Wait) => self.pending = Some(question),
            Ok(Action::Cancel) => {}
            Ok(Action::Open(path)) => self.open(egui, ctx, path),
            Err(why) => refused(ctx, why),
        }
    }

    /// Network drives and the desktop opener can both block. Leave the UI thread free.
    fn open(&mut self, egui: &Context, ctx: &AreaCtx<'_>, path: PathBuf) {
        let Some(open_file) = Desktop::of(egui).map(|desktop| desktop.open_file) else {
            return refused(ctx, UNAVAILABLE);
        };
        let (tx, rx) = mpsc::channel();
        let wake = egui.clone();
        let worker = std::thread::Builder::new().spawn(move || {
            let opened = confirmed_file(&path) && path.to_str().is_some_and(|s| open_file(s));
            let _ = tx.send(opened);
            wake.request_repaint();
        });
        if worker.is_ok() {
            self.opening = Some(rx);
        } else {
            refused(ctx, UNAVAILABLE);
        }
    }
}

enum Action {
    Wait,
    Cancel,
    Open(PathBuf),
}

impl<S> Pending<S> {
    fn advance(&mut self, egui: &Context, ctx: &AreaCtx<'_>) -> Result<Action, &'static str> {
        let now = egui.input(|i| i.time);
        if !matches!(self.stage, Stage::Confirm(_)) {
            if now >= self.deadline {
                return Err("The workspace or policy check timed out. Click the link again.");
            }
            egui.request_repaint_after(Duration::from_secs_f64(self.deadline - now));
        }
        if let Stage::Workspace(href, read) = &mut self.stage {
            let Some(reply) = read.poll() else {
                return Ok(Action::Wait);
            };
            let body = reply.map_err(|_| REFUSED)?;
            let root = body["data"]["current"]
                .as_str()
                .filter(|_| body["ok"] == true);
            self.stage = Stage::Confirm(proposal(href, root.map(Path::new)).ok_or(REFUSED)?);
        }
        if let Stage::Confirm(path) = &mut self.stage {
            match confirm(egui, path.to_str().ok_or(REFUSED)?) {
                Some(true) => {
                    // Ask the engine for its effective policy after approval. Dropping this
                    // question also discards a late answer from a previous session or lane.
                    let mut read = Call::default();
                    read.send(ctx, EngineCall::get("/api/managed"));
                    self.stage = Stage::Policy(std::mem::take(path), read);
                    self.deadline = now + TIMEOUT;
                    egui.request_repaint();
                }
                Some(false) => return Ok(Action::Cancel),
                None => return Ok(Action::Wait),
            }
        }
        if let Stage::Policy(path, read) = &mut self.stage {
            let Some(reply) = read.poll() else {
                return Ok(Action::Wait);
            };
            if let Ok(policy) = reply
                && policy["ok"] == true
                && policy["data"]["chatDocumentsBlocked"] == false
            {
                return Ok(Action::Open(std::mem::take(path)));
            }
            return Err("Your security policy blocks opening documents or could not be verified.");
        }
        Ok(Action::Wait)
    }
}

/// Escape, a backdrop click and Cancel all discard the question. Only a settled button press
/// can approve the exact, unabridged path shown here. Never interpret it as markdown.
fn confirm(egui: &Context, path: &str) -> Option<bool> {
    let id = Id::unique("chat-open-document");
    let title = "Open this document?";
    let mut open = true;
    let answer = Dialog::new(id, title)
        .width(560.0)
        .settling(settling(egui, id, path))
        .show(egui, &mut open, |ui| {
            dialog_header(
                ui,
                "file",
                title,
                "Your default app will open this file. Only open documents you trust. This does not give the agent access.",
            );
            let job = BODY.mono().job(ui.ctx(), path, look(ui.ctx()).txt, ui.available_width());
            ui.add(egui::Label::new(job).wrap());
            dialog_actions(ui, [Button::new("Cancel"), Button::new("Open once").kind(ButtonKind::Primary)])
        })
        .flatten();
    if open {
        answer.map(|i| i == 1)
    } else {
        Some(false)
    }
}
