// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The commit panel (`desktop/renderer/git_ai_panel.ts`, P-GITAI.1, ADR-0783), a popover on the
//! Review changes dialog's Commit button: the lane's staged files, a message the user writes or
//! drafts with AI, and Commit. The engine does the work (`desktop/git_ai.ts`,
//! `POST /api/git-ai/*`), including the per-agent memory of the last hook rejection.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Context, Id, Key, Rect, ScrollArea, TextEdit, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, ButtonKind, set_face, surface};
use lucid_ui_kit::type_scale::{CAPTION, MICRO, SMALL, TypeStyle};
use lucid_ui_kit::widgets::{Popover, clipboard_menu, tooltip};
use serde_json::Value as Json;

use super::super::skin::{line, text_width};
use crate::areas::{AreaCtx, EngineCall, EngineError};

const NO_ANSWER: &str = "The engine did not answer. Try again in a moment.";
/// `MESSAGE_MAX` of the engine.
const MESSAGE_MAX: usize = 4_000;
/// Content width of the card.
const WIDTH: f32 = 340.0;
const POPOVER: &str = "fleet-commit";

/// How a note reads (`data-tone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Bad,
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Status,
    Draft,
    Commit,
}

impl Action {
    fn path(self) -> &'static str {
        match self {
            Self::Status => "/api/git-ai/status",
            Self::Draft => "/api/git-ai/draft",
            Self::Commit => "/api/git-ai/commit",
        }
    }
}

/// The last commit a hook rejected (`FailureView`).
#[derive(Debug)]
struct Failure {
    hook: String,
    output: String,
    omitted: u64,
    message: String,
}

/// `StatusView`.
#[derive(Debug)]
struct Status {
    files: Vec<String>,
    files_more: u64,
    /// The line saying which hooks Commit runs.
    hooks: String,
    /// Why Commit is refused here.
    blocked: Option<String>,
}

type Answers = Arc<Mutex<Vec<(Action, Result<Json, String>)>>>;

/// The open panel. Dropping it drops the answers still on their way.
#[derive(Debug, Default)]
pub(super) struct Panel {
    lane: String,
    branch: String,
    status: Option<Status>,
    /// Why the last status read failed.
    status_error: Option<String>,
    failure: Option<Failure>,
    message: String,
    /// The message as it was when Draft or Commit was pressed.
    asked_with: String,
    note: Option<(String, Tone)>,
    /// A draft or commit is out: the buttons are off.
    busy: bool,
    /// Frames left to try to focus the message box.
    focus: u8,
    answers: Answers,
}

fn text_of(v: &Json, key: &str) -> String {
    v.get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn strings_of(v: &Json, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Json::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn failure_of(v: &Json) -> Option<Failure> {
    let f = v.get("failure").filter(|f| f.is_object())?;
    Some(Failure {
        hook: text_of(f, "hook"),
        output: text_of(f, "output"),
        omitted: f.get("omittedLines").and_then(Json::as_u64).unwrap_or(0),
        message: text_of(f, "message"),
    })
}

/// `call`: the data of an `{ok:true, data}` reply, else the engine's reason.
fn answer(r: Result<String, EngineError>) -> Result<Json, String> {
    let mut v = r
        .ok()
        .and_then(|b| serde_json::from_str::<Json>(&b).ok())
        .ok_or(NO_ANSWER)?;
    if v.get("ok").and_then(Json::as_bool) == Some(true)
        && let Some(data) = v.get_mut("data").filter(|d| !d.is_null())
    {
        return Ok(data.take());
    }
    Err(v
        .get("error")
        .and_then(Json::as_str)
        .filter(|e| !e.is_empty())
        .unwrap_or(NO_ANSWER)
        .to_owned())
}

/// `stagedLine`.
fn staged_line(files: u64) -> String {
    match files {
        0 => "Nothing is staged. Stage the files to commit first.".to_owned(),
        1 => "1 staged file".to_owned(),
        n => format!("{n} staged files"),
    }
}

/// `hooksLine`.
fn hooks_line(hooks: &[String]) -> String {
    if hooks.is_empty() {
        "This repository has no commit hooks to run.".to_owned()
    } else {
        format!("Runs this repository's hooks: {}.", hooks.join(", "))
    }
}

/// `draftNote`, with `en-US` thousands separators; `cut` is the cap a longer diff was cut at.
fn draft_note(cut: Option<u64>) -> String {
    let Some(cap) = cut else {
        return "Drafted from the staged diff. Read it before you commit.".to_owned();
    };
    let digits = cap.to_string();
    let mut shown = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(d);
    }
    format!("Drafted from the first {shown} characters of the diff. Read it before you commit.")
}

impl Panel {
    /// Opens the panel of `lane` and reads its status.
    pub(super) fn open(lane: String, ctx: &AreaCtx<'_>) -> Self {
        let panel = Self {
            lane,
            focus: 4,
            ..Self::default()
        };
        panel.call(Action::Status, ctx);
        panel
    }

    fn call(&self, action: Action, ctx: &AreaCtx<'_>) {
        let mut body = serde_json::json!({ "laneId": self.lane });
        if action == Action::Commit {
            body["message"] = Json::from(self.message.as_str());
        }
        let answers = Arc::clone(&self.answers);
        ctx.engine().call(
            EngineCall::post(action.path(), body.to_string()),
            Box::new(move |r| {
                answers
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((action, answer(r)));
            }),
        );
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let got = std::mem::take(&mut *self.answers.lock().unwrap_or_else(PoisonError::into_inner));
        for (action, r) in got {
            match (action, r) {
                (Action::Status, Ok(d)) => self.land_status(&d),
                (Action::Status, Err(e)) => self.status_error = Some(e),
                (Action::Draft | Action::Commit, Err(e)) => {
                    self.busy = false;
                    self.note = Some((e, Tone::Bad));
                }
                (Action::Draft, Ok(_)) if self.message != self.asked_with => {
                    self.busy = false;
                    self.note = Some((
                        "The draft was not used: you changed the message while it was written."
                            .to_owned(),
                        Tone::Ok,
                    ));
                }
                (Action::Draft, Ok(d)) => {
                    self.busy = false;
                    self.message = text_of(&d, "message");
                    let cut = d.get("truncated").and_then(Json::as_bool) == Some(true);
                    let cap = d.get("cap").and_then(Json::as_u64).unwrap_or(0);
                    self.note = Some((draft_note(cut.then_some(cap)), Tone::Ok));
                    self.focus = 2;
                }
                (Action::Commit, Ok(d)) => {
                    self.busy = false;
                    if let Some(head) = d.get("head").and_then(Json::as_str) {
                        // Words typed since belong to the next commit.
                        if self.message == self.asked_with {
                            self.message.clear();
                        }
                        let note = if head.is_empty() {
                            d.get("note")
                                .and_then(Json::as_str)
                                .unwrap_or("Committed.")
                                .to_owned()
                        } else {
                            format!("Committed {head}.")
                        };
                        self.note = Some((note, Tone::Ok));
                    } else {
                        self.note = Some((text_of(&d, "text"), Tone::Bad));
                        self.failure = failure_of(&d);
                    }
                    self.call(Action::Status, ctx);
                }
            }
        }
    }

    fn land_status(&mut self, d: &Json) {
        self.status_error = None;
        self.branch = text_of(d, "branch");
        self.status = Some(Status {
            files: strings_of(d, "files"),
            files_more: d.get("filesMore").and_then(Json::as_u64).unwrap_or(0),
            hooks: hooks_line(&strings_of(d, "hooks")),
            blocked: d
                .get("commitBlocked")
                .and_then(Json::as_str)
                .map(str::to_owned),
        });
        self.failure = failure_of(d);
        if let Some(f) = &self.failure
            && self.message.is_empty()
        {
            self.message.clone_from(&f.message);
        }
    }

    /// Draws the card next to `anchor`. `false` once it was closed; Escape hands focus to
    /// `opener`, a press elsewhere leaves focus where it went.
    pub(super) fn show(
        &mut self,
        egui: &Context,
        ctx: &AreaCtx<'_>,
        anchor: Rect,
        opener: Id,
    ) -> bool {
        self.land(ctx);
        let escape = egui.input(|i| i.key_pressed(Key::Escape));
        let mut open = true;
        let mut pressed = None;
        Popover::new(POPOVER).show(egui, anchor, &mut open, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
            pressed = self.body(ui);
        });
        if let Some(action) = pressed {
            self.busy = true;
            self.asked_with.clone_from(&self.message);
            let doing = if action == Action::Draft {
                "Drafting from the staged diff\u{2026}"
            } else {
                "Committing. Your hooks run first\u{2026}"
            };
            self.note = Some((doing.to_owned(), Tone::Busy));
            self.call(action, ctx);
        }
        if !open && escape {
            egui.memory_mut(|m| m.request_focus(opener));
        }
        open
    }

    fn body(&mut self, ui: &mut Ui) -> Option<Action> {
        let l = look(ui.ctx());
        ui.horizontal(|ui| {
            let w = text_width(ui, HEAD, "Commit");
            ui.scope(|ui| {
                ui.set_max_width(w + 1.0);
                line(ui, HEAD, "Commit", l.txt_3, "");
            });
            let room = ui.available_width();
            let w = text_width(ui, BRANCH, &self.branch).min(220.0).min(room);
            ui.add_space(room - w - 1.0);
            line(ui, BRANCH, &self.branch, l.cyan, &self.branch);
        });
        self.staged(ui);
        self.message_box(ui);
        let pressed = self.actions(ui);
        if let Some((note, tone)) = &self.note {
            let ink = match tone {
                Tone::Ok => l.green_txt,
                Tone::Bad => l.red_txt,
                Tone::Busy => l.txt_2,
            };
            TEXT.label(ui, note, ink);
        }
        if let Some(f) = &self.failure {
            hook_output(ui, f);
        }
        pressed
    }

    /// The staged files, the hooks Commit runs and why it is off.
    fn staged(&self, ui: &mut Ui) {
        let l = look(ui.ctx());
        match (&self.status_error, &self.status) {
            (Some(e), _) => {
                TEXT.label(ui, e, l.red_txt);
            }
            (None, None) => {
                TEXT.label(ui, "Reading the staged files\u{2026}", l.txt_2);
            }
            (None, Some(s)) => {
                let shown = u64::try_from(s.files.len()).unwrap_or(u64::MAX);
                let text = staged_line(shown.saturating_add(s.files_more));
                TEXT.label(ui, &text, l.txt_2);
            }
        }
        let Some(s) = &self.status else { return };
        if !s.files.is_empty() {
            file_list(ui, s);
        }
        TEXT.label(ui, &s.hooks, l.txt_2);
        if let Some(why) = &s.blocked {
            TEXT.label(ui, why, l.red_txt);
        }
    }

    fn message_box(&mut self, ui: &mut Ui) {
        let l = look(ui.ctx());
        let part = &l.commit_message;
        let id = ui.make_persistent_id("gitai-msg");
        let slot = ui.painter().add(egui::Shape::Noop);
        let out = egui::Frame::new()
            .inner_margin(part.margin())
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let edit = ui.add(
                    TextEdit::multiline(&mut self.message)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .desired_rows(4)
                        .char_limit(MESSAGE_MAX)
                        .font(egui::FontId::monospace(part.text.size))
                        .text_color(l.txt)
                        .desired_width(f32::INFINITY)
                        .hint_text(egui::RichText::new("Commit message").monospace()),
                );
                edit.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::MultilineTextInput,
                        true,
                        "Commit message",
                    )
                });
                edit
            });
        let mut edit = out.inner;
        clipboard_menu(&mut edit, &mut self.message);
        let face = if edit.has_focus() {
            &part.focus
        } else {
            &part.rest
        };
        set_face(ui, slot, out.response.rect, face);
        if self.focus > 0 {
            if edit.has_focus() {
                self.focus = 0;
            } else {
                self.focus -= 1;
                edit.request_focus();
                ui.ctx().request_repaint();
            }
        }
    }

    /// Draft with AI and Commit; returns the one pressed.
    fn actions(&self, ui: &mut Ui) -> Option<Action> {
        let status = self.status.as_ref();
        let nothing = status.is_some_and(|s| s.files.is_empty() && s.files_more == 0);
        let blocked = status.is_some_and(|s| s.blocked.is_some());
        let draft_on = !self.busy && !nothing;
        let mut pressed = None;
        ui.horizontal(|ui| {
            let draft = Button::new("Draft with AI").icon("sparkle").icon_size(11.0);
            let commit = Button::new("Commit")
                .icon("check")
                .icon_size(11.0)
                .kind(ButtonKind::Ok);
            let used = draft.measure(ui) + commit.measure(ui) + 8.0;
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space((ui.available_width() - used).max(0.0));
            let r = ui.add_enabled(draft_on, draft);
            if tooltip(
                r,
                "Draft with AI|Write a message from the staged diff. It only fills the box; nothing is committed.",
            )
            .clicked()
            {
                pressed = Some(Action::Draft);
            }
            ui.add_space(8.0);
            let r = ui.add_enabled(draft_on && !blocked, commit);
            if tooltip(
                r,
                "Commit|Commit the staged files with this message. This repository's own hooks run first.",
            )
            .clicked()
            {
                pressed = Some(Action::Commit);
            }
        });
        pressed
    }
}

/// `.gitai-text`, `.gitai-files` and `.cfg-lbl` of the panel.
const TEXT: TypeStyle = SMALL.line(1.45);
const FILE: TypeStyle = CAPTION.line(1.6).mono();
const HEAD: TypeStyle = MICRO.spacing(1.3).upper();
const BRANCH: TypeStyle = TypeStyle::new(11.5).weight(600.0).spacing(0.0);

/// The staged file names, one line each with the full name on hover.
fn file_list(ui: &mut Ui, s: &Status) {
    let l = look(ui.ctx());
    ScrollArea::vertical()
        .id_salt("gitai-files")
        .max_height(96.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for f in &s.files {
                line(ui, FILE, f, l.txt_2, f);
            }
            if s.files_more > 0 {
                line(ui, FILE, &format!("and {} more", s.files_more), l.txt_2, "");
            }
        });
}

/// The rejecting hook's output, its last lines.
fn hook_output(ui: &mut Ui, f: &Failure) {
    let l = look(ui.ctx());
    line(ui, HEAD, &format!("{} hook output", f.hook), l.txt_3, "");
    let part = &l.commit_output;
    surface(ui, part, &part.rest, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical()
            .id_salt("gitai-out")
            .max_height(162.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let cut = if f.omitted > 0 {
                    format!("[{} earlier lines not shown]\n", f.omitted)
                } else {
                    String::new()
                };
                part.text.label(ui, &format!("{cut}{}", f.output), l.txt_2);
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_like_the_renderer() {
        assert_eq!(staged_line(1), "1 staged file");
        assert_eq!(staged_line(201), "201 staged files");
        assert_eq!(
            hooks_line(&["pre-commit".into(), "commit-msg".into()]),
            "Runs this repository's hooks: pre-commit, commit-msg."
        );
        assert_eq!(
            draft_note(Some(40_000)),
            "Drafted from the first 40,000 characters of the diff. Read it before you commit."
        );
    }

    #[test]
    fn answers_like_the_renderer() {
        let ok = |s: &str| answer(Ok(s.to_owned()));
        assert_eq!(
            ok(r#"{"ok":true,"data":{"head":"a"}}"#),
            Ok(serde_json::json!({"head": "a"}))
        );
        assert_eq!(ok(r#"{"ok":false,"error":"no"}"#), Err("no".to_owned()));
        assert_eq!(ok(r#"{"ok":true,"data":null}"#), Err(NO_ANSWER.to_owned()));
        assert_eq!(ok("<html>"), Err(NO_ANSWER.to_owned()));
        assert_eq!(
            answer(Err(EngineError::NotStarted)),
            Err(NO_ANSWER.to_owned())
        );
    }
}
