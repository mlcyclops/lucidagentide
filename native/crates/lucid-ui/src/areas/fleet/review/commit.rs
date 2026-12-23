// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The commit panel (`desktop/renderer/git_ai_panel.ts`, P-GITAI.1, ADR-0783), a popover on the
//! Review changes dialog's Commit button: the lane's staged files, a message the user writes or
//! drafts with AI, and Commit. The engine does the work (`desktop/git_ai.ts`,
//! `POST /api/git-ai/*`), including the per-agent memory of the last hook rejection.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{
    Button, Color32, Context, FontId, Id, Key, Label, Rect, RichText, ScrollArea, TextEdit, Ui,
    vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{Popover, tooltip};
use serde_json::Value as Json;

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
                        self.message.clear();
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
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            pressed = self.body(ui, ctx.palette());
        });
        if let Some(action) = pressed {
            self.busy = true;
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

    fn body(&mut self, ui: &mut Ui, p: &Palette) -> Option<Action> {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Commit").strong().size(13.0));
            ui.add(Label::new(text(p, &self.branch, "txt-3")).truncate());
        });
        self.staged(ui, p);
        self.message_box(ui);
        let pressed = self.actions(ui);
        if let Some((note, tone)) = &self.note {
            let token = match tone {
                Tone::Ok => "green-txt",
                Tone::Bad => "red-txt",
                Tone::Busy => "txt-2",
            };
            ui.label(text(p, note, token));
        }
        if let Some(f) = &self.failure {
            hook_output(ui, p, f);
        }
        pressed
    }

    /// The staged files, the hooks Commit runs and why it is off.
    fn staged(&self, ui: &mut Ui, p: &Palette) {
        match (&self.status_error, &self.status) {
            (Some(e), _) => {
                ui.label(text(p, e, "red-txt"));
            }
            (None, None) => {
                ui.label(text(p, "Reading the staged files\u{2026}", "txt-2"));
            }
            (None, Some(s)) => {
                let shown = u64::try_from(s.files.len()).unwrap_or(u64::MAX);
                let line = staged_line(shown.saturating_add(s.files_more));
                ui.label(text(p, &line, "txt-2"));
            }
        }
        let Some(s) = &self.status else { return };
        if !s.files.is_empty() {
            file_list(ui, p, s);
        }
        ui.label(text(p, &s.hooks, "txt-2"));
        if let Some(why) = &s.blocked {
            ui.label(text(p, why, "red-txt"));
        }
    }

    fn message_box(&mut self, ui: &mut Ui) {
        let id = ui.make_persistent_id("gitai-msg");
        let edit = ui.add(
            TextEdit::multiline(&mut self.message)
                .id(id)
                .desired_rows(4)
                .char_limit(MESSAGE_MAX)
                .font(FontId::monospace(12.0))
                .desired_width(f32::INFINITY)
                .hint_text("Commit message"),
        );
        edit.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Commit message")
        });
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
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let commit = ui.add_enabled(
                    draft_on && !blocked,
                    Button::new("Commit").min_size(vec2(0.0, 26.0)),
                );
                if tooltip(
                    commit,
                    "Commit|Commit the staged files with this message. This repository's own hooks run first.",
                )
                .clicked()
                {
                    pressed = Some(Action::Commit);
                }
                let draft = ui.add_enabled(
                    draft_on,
                    Button::new("Draft with AI").min_size(vec2(0.0, 26.0)),
                );
                if tooltip(
                    draft,
                    "Draft with AI|Write a message from the staged diff. It only fills the box; nothing is committed.",
                )
                .clicked()
                {
                    pressed = Some(Action::Draft);
                }
            });
        });
        pressed
    }
}

fn color(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

fn text(p: &Palette, s: &str, token: &str) -> RichText {
    RichText::new(s).size(12.0).color(color(p, token))
}

fn mono(p: &Palette, s: &str) -> RichText {
    RichText::new(s)
        .font(FontId::monospace(11.0))
        .color(color(p, "txt-2"))
}

/// The staged file names, one line each with the full name on hover.
fn file_list(ui: &mut Ui, p: &Palette, s: &Status) {
    ScrollArea::vertical()
        .id_salt("gitai-files")
        .max_height(96.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for f in &s.files {
                ui.add(
                    Label::new(mono(p, f))
                        .truncate()
                        .show_tooltip_when_elided(false),
                )
                .on_hover_text(f);
            }
            if s.files_more > 0 {
                ui.label(mono(p, &format!("and {} more", s.files_more)));
            }
        });
}

/// The rejecting hook's output, its last lines.
fn hook_output(ui: &mut Ui, p: &Palette, f: &Failure) {
    ui.label(
        RichText::new(format!("{} hook output", f.hook))
            .strong()
            .size(12.0),
    );
    ScrollArea::vertical()
        .id_salt("gitai-out")
        .max_height(180.0)
        .show(ui, |ui| {
            let cut = if f.omitted > 0 {
                format!("[{} earlier lines not shown]\n", f.omitted)
            } else {
                String::new()
            };
            ui.label(mono(p, &format!("{cut}{}", f.output)));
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
