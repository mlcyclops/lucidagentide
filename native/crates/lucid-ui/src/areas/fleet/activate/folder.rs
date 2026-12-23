// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent module's Change folder form (`P-AGENT.FOLDER1` in
//! `desktop/renderer/agents_rail.ts`): Point at, Copy or Move, the "update the folder's path"
//! box, the engine's progress line with Stop while a copy can still be stopped, and the result.
//! The engine (`desktop/agent_folder.ts`) decides everything; every refusal and failure is its
//! own sentence, shown as it came.

use lucid_base::number::to_fixed;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{Key, Ui, Vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{CAPTION, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value as Json, json};

use super::super::agents::{norm_folder, pop};
use super::super::skin::{self, check};
use crate::areas::{AreaCtx, DialogTicket, EngineCall, FileDialog, FileDialogResult};

/// `FOLD_POLL_MS`.
const POLL: Duration = Duration::from_millis(400);
/// `postReply`'s answer when the engine did not answer.
const NO_ANSWER: &str = "The engine did not answer. Try again in a moment.";

/// `FolderMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderMode {
    /// Use another folder as it is.
    Point,
    /// Copy everything to a new folder; the copy is a new Agent.
    Copy,
    /// Copy, check, then remove the old folder.
    Move,
}

impl FolderMode {
    const ALL: [Self; 3] = [Self::Point, Self::Copy, Self::Move];
    fn id(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Copy => "copy",
            Self::Move => "move",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Point => "Point at",
            Self::Copy => "Copy",
            Self::Move => "Move",
        }
    }
    fn go(self) -> &'static str {
        match self {
            Self::Point => "Point here",
            Self::Copy => "Copy",
            Self::Move => "Move",
        }
    }
    fn what(self) -> &'static str {
        match self {
            Self::Point => {
                "The Agent uses the folder you choose, as it is. Nothing is copied and the old folder stays."
            }
            Self::Copy => {
                "Copies everything to a new folder. The copy becomes a new Agent next to this one; the old folder stays."
            }
            Self::Move => {
                "Copies everything to a new folder, checks it, then removes the old folder. Stop its Fleet lanes first."
            }
        }
    }
}

/// JS `toLocaleString()` for a count in an en-US locale: thousands with commas.
fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn size(n: f64) -> String {
    const G: f64 = 1024.0 * 1024.0 * 1024.0;
    const M: f64 = 1024.0 * 1024.0;
    if n >= G {
        format!("{} GB", to_fixed(n / G, 1))
    } else if n >= M {
        format!("{} MB", to_fixed(n / M, 1))
    } else {
        format!("{} KB", (n / 1024.0).ceil())
    }
}

/// `foldProgressText` (FLEET-634): the progress line for one running change (a `FolderProgress`
/// object). `None` for an unknown phase.
pub fn progress_text(p: &Json) -> Option<String> {
    let n = |k: &str| p.get(k).and_then(Json::as_u64).unwrap_or(0);
    let f = |k: &str| p.get(k).and_then(Json::as_f64).unwrap_or(0.0);
    // PORT-QUIRK: counts follow an en-US `toLocaleString`, whatever the user's locale.
    Some(match p.get("phase")?.as_str()? {
        "waiting" => {
            "Getting ready: checking that no agent is working in this folder...".to_owned()
        }
        "moving" => "Moving the folder...".to_owned(),
        "counting" => "Counting the files to copy...".to_owned(),
        "copying" => format!(
            "Copying {} of {} files ({} of {})...",
            grouped(n("files")),
            grouped(n("totalFiles")),
            size(f("bytes")),
            size(f("totalBytes"))
        ),
        "verifying" => format!(
            "Checking all {} files against the original...",
            grouped(n("totalFiles"))
        ),
        "saving" => "Saving where the Agent lives now...".to_owned(),
        "repointing" => "Updating the folder's path in its instruction files...".to_owned(),
        "removing" => "Removing the old folder...".to_owned(),
        _ => return None,
    })
}

fn names(v: &Json, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect()
}

fn first_four(list: &[String]) -> String {
    let more = if list.len() > 4 { ", and more" } else { "" };
    format!(
        "{}{more}",
        list.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
    )
}

/// The result line `runFold` shows after a change (FLEET-637, 638, 923 counts), plus the warn
/// lines for files that still name the old folder and a Move's leftover (FLEET-922).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the `rewrite` flag the request carries"
)]
pub fn done_text(mode: FolderMode, rewrite: bool, v: &Json) -> (String, Vec<String>) {
    let done = match mode {
        FolderMode::Point => "The Agent now uses this folder.",
        FolderMode::Copy => "Copied. The copy is this new Agent; the old folder is unchanged.",
        FolderMode::Move => "Moved.",
    };
    let files = names(v, "files");
    let s = |n: usize| if n > 1 { "s" } else { "" };
    let mut text = done.to_owned();
    if !files.is_empty() {
        let _ = write!(
            text,
            " Updated its path in {} file{}: {}.",
            files.len(),
            s(files.len()),
            first_four(&files)
        );
    } else if rewrite {
        text.push_str(" No instruction file named the old folder.");
    }
    let count =
        |k: &str| usize::try_from(v.get(k).and_then(Json::as_u64).unwrap_or(0)).unwrap_or(0);
    if v.get("mainMoved").and_then(Json::as_bool) == Some(true) {
        text.push_str(" Main moved with it.");
    }
    let jobs = count("jobsMoved");
    if jobs > 0 {
        let _ = write!(
            text,
            " {jobs} schedule{} now run{} there.",
            s(jobs),
            if jobs > 1 { "" } else { "s" }
        );
    }
    let chats = count("sessionsMoved");
    if chats > 0 {
        let _ = write!(text, " {chats} chat{} moved with it.", s(chats));
    }
    if v.get("worktrees").and_then(Json::as_str) == Some("repaired") {
        text.push_str(" Git's worktrees now find it.");
    }
    let mut warn = Vec::new();
    let unchanged = names(v, "unchanged");
    if !unchanged.is_empty() {
        warn.push(format!(
            "Some files still name the old folder. LUCID could not write {}. Update them by hand.",
            first_four(&unchanged)
        ));
    }
    if let Some(l) = v
        .get("leftover")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
    {
        warn.push(format!("Part of the old folder is still there. {l}"));
    }
    (text, warn)
}

/// Whether the engine took a Stop (`agentFolderCancel` answering `cancelled: true`).
fn cancel_taken(body: &str) -> bool {
    serde_json::from_str::<Json>(body)
        .is_ok_and(|v| v.pointer("/data/cancelled").and_then(Json::as_bool) == Some(true))
}

/// A result line as a toast: its first sentence, then the rest.
fn headline(text: &str) -> (&str, &str) {
    text.split_once(". ").unwrap_or((text, ""))
}

/// Replies that landed since the last frame.
#[derive(Debug, Default)]
struct Inbox {
    /// The change answered: `Ok(view)` or the engine's sentence.
    result: Option<Result<Json, String>>,
    /// The latest progress list.
    progress: Option<Vec<Json>>,
    progress_pending: bool,
    /// Stop was not taken: the request failed or the engine had nothing to stop.
    cancel_failed: bool,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the form did this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderOutcome {
    /// Still open.
    Open,
    /// Back or Esc: the form closed with nothing changed.
    Closed,
    /// A change finished this frame (`folderChanged`): the host relocates the Agent record
    /// (`relocateAgent`) and keeps the form, showing its result, on the new folder's tile.
    Changed {
        /// The folder the Agent uses now, as the engine resolved it.
        path: String,
        /// How it got there: Copy adds a new Agent, Point and Move repoint this one.
        mode: FolderMode,
    },
}

/// Where the form's go row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Back and the go button.
    Idle,
    /// A Move asks "Remove old folder?" first.
    Confirm,
    /// A change runs; Stop shows while the engine can still stop it, disabled once pressed unless
    /// the engine did not take it.
    Running { cancellable: bool, cancelling: bool },
}

/// The Change folder form for one Agent.
///
/// Deliberate: `foldHtml`'s "Choose a folder" / "Choose where it goes" picker button is left
/// out (the kit has no native folder dialog yet; the path is typed), and so is the field
/// placeholder (the Agent's path, or that path with `-copy`): the field's label names it.
#[derive(Debug)]
pub struct FolderForm {
    from: String,
    name: String,
    mode: FolderMode,
    to: String,
    rewrite: bool,
    stage: Stage,
    polled_at: Option<f64>,
    /// The message line and whether it is good news.
    msg: Option<(String, bool)>,
    warn: Vec<String>,
    focus: bool,
    /// Enter was pressed in the folder field: press go (or the confirm) this frame.
    enter: bool,
    /// The new folder of a change that just landed, handed to the host once.
    changed: Option<String>,
    /// The Agent's own color, for the choice made.
    tint: Option<egui::Color32>,
    /// The OS folder dialog, while it is open.
    pick: Option<DialogTicket>,
    inbox: Arc<Mutex<Inbox>>,
}

impl FolderForm {
    /// A form for the Agent `name` at folder `from`, on Point at with the box ticked (`openFold`).
    pub fn new(from: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            name: name.into(),
            mode: FolderMode::Point,
            to: String::new(),
            rewrite: true,
            stage: Stage::Idle,
            polled_at: None,
            msg: None,
            warn: Vec::new(),
            focus: true,
            enter: false,
            changed: None,
            tint: None,
            pick: None,
            inbox: Arc::default(),
        }
    }

    /// Sets the mode and the folder typed, as a user would.
    pub fn set(&mut self, mode: FolderMode, to: impl Into<String>) {
        self.mode = mode;
        self.to = to.into();
    }

    /// The Agent's color, which marks the choice made.
    pub(in crate::areas::fleet) fn set_tint(&mut self, g: egui::Color32) {
        self.tint = Some(g);
    }

    /// A change runs: the host keeps the form until the answer landed, on screen or not.
    pub(in crate::areas::fleet) fn is_running(&self) -> bool {
        matches!(self.stage, Stage::Running { .. })
    }

    /// Lands the answer of a form that is not on screen; `Changed` once, else `Open`.
    pub(in crate::areas::fleet) fn settle(&mut self) -> FolderOutcome {
        self.land();
        self.take_changed().unwrap_or(FolderOutcome::Open)
    }

    /// Tells the landed result by toast, as `runFold` does once the user has moved on.
    pub(in crate::areas::fleet) fn toast(&self, ctx: &AreaCtx<'_>) {
        let Some((text, good)) = &self.msg else {
            return;
        };
        let result = if *good {
            let (title, desc) = headline(text);
            ToastOpts::new(format!("{}: {title}", self.name), desc).tone(ToastTone::Info)
        } else {
            ToastOpts::new("The Agent's folder did not change", text).tone(ToastTone::Warn)
        };
        ctx.toast(result.timeout(8000.0));
        for w in &self.warn {
            let (title, desc) = headline(w);
            ctx.toast(
                ToastOpts::new(title, desc)
                    .tone(ToastTone::Warn)
                    .timeout(12_000.0),
            );
        }
    }

    /// The finished change, handed to the host once.
    fn take_changed(&mut self) -> Option<FolderOutcome> {
        let path = self.changed.take()?;
        Some(FolderOutcome::Changed {
            path,
            mode: self.mode,
        })
    }

    fn start(&mut self, ctx: &AreaCtx<'_>, ui: &Ui) {
        let to = self.to.trim().to_owned();
        if to.is_empty() {
            self.msg = Some(("Choose the new folder first.".to_owned(), false));
            self.focus = true;
            return;
        }
        self.stage = Stage::Running {
            cancellable: false,
            cancelling: false,
        };
        self.warn.clear();
        let busy = match self.mode {
            FolderMode::Point => "Pointing the Agent at that folder...",
            FolderMode::Copy => "Copying the folder...",
            FolderMode::Move => "Moving the folder...",
        };
        self.msg = Some((busy.to_owned(), true));
        let body =
            json!({ "from": self.from, "to": to, "mode": self.mode.id(), "rewrite": self.rewrite });
        let inbox = Arc::clone(&self.inbox);
        let egui_ctx = ui.ctx().clone();
        ctx.engine().call(
            EngineCall::post("/api/agents/folder", body.to_string()),
            Box::new(move |r| {
                let v: Option<Json> = r.ok().and_then(|b| serde_json::from_str(&b).ok());
                let res = match v {
                    Some(mut v)
                        if v.get("ok").and_then(Json::as_bool) == Some(true)
                            && v.get("data").is_some_and(|d| !d.is_null()) =>
                    {
                        Ok(v["data"].take())
                    }
                    Some(v) => Err(v
                        .get("error")
                        .and_then(Json::as_str)
                        .filter(|e| !e.is_empty())
                        .unwrap_or(NO_ANSWER)
                        .to_owned()),
                    None => Err(NO_ANSWER.to_owned()),
                };
                lock(&inbox).result = Some(res);
                egui_ctx.request_repaint();
            }),
        );
    }

    fn poll(&mut self, ctx: &AreaCtx<'_>, ui: &Ui, now: f64) {
        if lock(&self.inbox).progress_pending
            || self.polled_at.is_some_and(|t| now - t < POLL.as_secs_f64())
        {
            return;
        }
        self.polled_at = Some(now);
        lock(&self.inbox).progress_pending = true;
        let inbox = Arc::clone(&self.inbox);
        let egui_ctx = ui.ctx().clone();
        ctx.engine().call(
            EngineCall::get("/api/agents/folder/progress"),
            Box::new(move |r| {
                let list = r
                    .ok()
                    .and_then(|b| serde_json::from_str::<Json>(&b).ok())
                    .and_then(|mut v| v.get_mut("data").map(Json::take))
                    .and_then(|d| {
                        if let Json::Array(a) = d {
                            Some(a)
                        } else {
                            None
                        }
                    });
                let mut i = lock(&inbox);
                i.progress_pending = false;
                // A failed poll changes nothing, as the TS `.catch(() => {})` does.
                if list.is_some() {
                    i.progress = list;
                }
                egui_ctx.request_repaint();
            }),
        );
        ui.ctx().request_repaint_after(POLL);
    }

    fn land(&mut self) {
        let mut i = lock(&self.inbox);
        if std::mem::take(&mut i.cancel_failed)
            && let Stage::Running { cancelling, .. } = &mut self.stage
        {
            *cancelling = false;
        }
        if let Some(list) = i.progress.take()
            && matches!(self.stage, Stage::Running { .. })
            && let Some(p) = list.iter().find(|p| {
                p.get("from")
                    .and_then(Json::as_str)
                    .is_some_and(|f| norm_folder(f) == norm_folder(&self.from))
            })
        {
            if let Some(t) = progress_text(p) {
                self.msg = Some((t, true));
            }
            let cancelling = matches!(
                self.stage,
                Stage::Running {
                    cancelling: true,
                    ..
                }
            );
            self.stage = Stage::Running {
                cancellable: p.get("cancellable").and_then(Json::as_bool) == Some(true),
                cancelling,
            };
        }
        if let Some(res) = i.result.take() {
            self.stage = Stage::Idle;
            match res {
                Ok(v) => {
                    let (text, warn) = done_text(self.mode, self.rewrite, &v);
                    if let Some(path) = v.get("path").and_then(Json::as_str) {
                        path.clone_into(&mut self.from);
                        self.changed = Some(path.to_owned());
                    }
                    self.msg = Some((text, true));
                    self.warn = warn;
                }
                Err(e) => self.msg = Some((e, false)),
            }
        }
    }

    /// Draws the form; Esc and Back close it (not while a change runs: the engine finishes it).
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> FolderOutcome {
        // Esc pressed while the change still ran does not close the form on a result that lands
        // this frame: the host has to hear of it first.
        let was_running = self.is_running();
        self.land();
        let now = ui.input(|i| i.time);
        let running = self.is_running();
        if running {
            self.poll(ctx, ui, now);
        }
        if !was_running && ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.stage == Stage::Confirm {
                self.stage = Stage::Idle;
            } else {
                return FolderOutcome::Closed;
            }
        }
        let l = look(ui.ctx());
        let mut out = pop::section(ui, (12, 10), true, |ui| {
            pop::label(ui, "Change folder", "");
            ui.add_space(8.0);
            ui.add_enabled_ui(!running, |ui| self.fields(ui, ctx));
            ui.add_space(8.0);
            let out = self.actions(ui, ctx);
            if let Some((m, good)) = &self.msg {
                ui.add_space(8.0);
                pop::message(ui, m, *good);
            }
            for w in &self.warn {
                ui.add_space(6.0);
                CAPTION.line(1.45).label(ui, w, l.amber_txt);
            }
            out
        });
        if let Some(done) = self.take_changed() {
            out = done;
        }
        out
    }

    /// The mode switch, its note, the folder field, the folder dialog and the update-paths box.
    fn fields(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        const NOTE: TypeStyle = CAPTION.line(1.45);
        const CHECK: TypeStyle = TypeStyle::new(11.5).line(1.4);
        let l = look(ui.ctx());
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let g = self.tint.unwrap_or(l.accent);
        let names = FolderMode::ALL.map(FolderMode::label);
        let chosen = FolderMode::ALL.iter().position(|m| *m == self.mode);
        if let Some(i) = pop::segments(ui, g, &names, chosen.unwrap_or(0))
            && FolderMode::ALL[i] != self.mode
        {
            self.mode = FolderMode::ALL[i];
            self.stage = Stage::Idle;
            self.msg = None;
        }
        ui.add_space(8.0);
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(2, 0))
            .show(ui, |ui| NOTE.label(ui, self.mode.what(), l.txt_3));
        ui.add_space(8.0);
        let label = if self.mode == FolderMode::Point {
            "Folder to use"
        } else {
            "New folder (LUCID makes it)"
        };
        pop::field_label(ui, label);
        let f = ui.add(TextInput::new(&mut self.to, label).part(&l.spawn_input));
        if std::mem::take(&mut self.focus) {
            f.request_focus();
        }
        // An edited path needs a new confirm (agents_rail.ts input handler).
        if f.changed() && self.stage == Stage::Confirm {
            self.stage = Stage::Idle;
        }
        // Enter in the field presses go, or the Move confirm when it shows.
        if f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.enter = true;
        }
        ui.add_space(8.0);
        self.pick_row(ui, ctx);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            let text = "Update the folder's path in its AGENTS.md, CLAUDE.md and skills";
            check(ui, &mut self.rewrite, text, text, (CHECK, l.txt_2));
        });
    }

    /// "Choose a folder": the OS dialog; a cancel leaves what is typed alone.
    fn pick_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let button = Button::new("Choose a folder").icon("folder");
        if ui.add_enabled(self.pick.is_none(), button).clicked() {
            let title = if self.mode == FolderMode::Point {
                "Choose the folder this Agent uses"
            } else {
                "Choose where the folder goes"
            };
            self.pick = Some(ctx.file_dialog(FileDialog::PickFolder {
                title: title.to_owned(),
                default_path: None,
                button_label: "Use this folder".to_owned(),
            }));
        }
        let Some(answer) = self.pick.and_then(|t| ctx.dialog_result(t)) else {
            return;
        };
        self.pick = None;
        match answer {
            FileDialogResult::Picked(path) => {
                self.to = path.to_string_lossy().into_owned();
                self.stage = Stage::Idle;
            }
            FileDialogResult::Failed(why) => {
                self.msg = Some((format!("The folder dialog did not open: {why}"), false));
            }
            FileDialogResult::Cancelled => {}
        }
    }

    /// The Back and go row, the Move confirm in its place, or Stop while a copy can stop.
    fn actions(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> FolderOutcome {
        match self.stage {
            Stage::Running {
                cancellable,
                cancelling,
            } => {
                let stop = Button::new("Stop");
                let mut pressed = false;
                if cancellable {
                    pop::ends(ui, stop.measure(ui), |ui| {
                        pressed = ui.add_enabled(!cancelling, stop).clicked();
                    });
                }
                if pressed {
                    self.stage = Stage::Running {
                        cancellable,
                        cancelling: true,
                    };
                    let body = json!({ "from": self.from }).to_string();
                    let inbox = Arc::clone(&self.inbox);
                    let egui_ctx = ui.ctx().clone();
                    ctx.engine().call(
                        EngineCall::post("/api/agents/folder/cancel", body),
                        Box::new(move |r| {
                            if !r.is_ok_and(|b| cancel_taken(&b)) {
                                lock(&inbox).cancel_failed = true;
                                egui_ctx.request_repaint();
                            }
                        }),
                    );
                }
            }
            Stage::Confirm => {
                let l = look(ui.ctx());
                let ask = "Remove old folder?";
                skin::line(ui, CAPTION.weight(600.0), ask, l.red_txt, ask);
                ui.add_space(8.0);
                let go = Button::new("Move").kind(ButtonKind::Danger);
                let no = Button::new("Cancel");
                let (mut yes, mut stay) = (std::mem::take(&mut self.enter), false);
                pop::ends(ui, go.measure(ui) + no.measure(ui) + 6.0, |ui| {
                    yes |= ui.add(go).clicked();
                    stay = ui.add(no).clicked();
                });
                if yes || stay {
                    self.stage = Stage::Idle;
                }
                if yes {
                    self.start(ctx, ui);
                }
            }
            Stage::Idle => {
                let back = Button::new("Back");
                let go = Button::new(self.mode.go()).kind(ButtonKind::Ok);
                let (mut leave, mut yes) = (false, std::mem::take(&mut self.enter));
                pop::ends(ui, back.measure(ui) + go.measure(ui) + 6.0, |ui| {
                    leave = ui.add(back).clicked();
                    yes |= ui.add(go).clicked();
                });
                if leave {
                    return FolderOutcome::Closed;
                }
                if yes {
                    if self.mode == FolderMode::Move && !self.to.trim().is_empty() {
                        self.stage = Stage::Confirm;
                    } else {
                        self.start(ctx, ui);
                    }
                }
            }
        }
        FolderOutcome::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_matches_golden() {
        let g: Json = serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/fleet/activate/golden.json"
        ))
        .expect("golden");
        let base = json!({ "files": 1234, "bytes": 5_000_000, "totalFiles": 98765, "totalBytes": 3_u64 * 1024 * 1024 * 1024 });
        for c in g["phases"].as_array().expect("phases") {
            let mut p = base.clone();
            p["phase"] = c["phase"].clone();
            assert_eq!(progress_text(&p).as_deref(), c["text"].as_str());
        }
        let small = json!({ "phase": "copying", "files": 3, "totalFiles": 7, "bytes": 10, "totalBytes": 2048 });
        assert_eq!(progress_text(&small).as_deref(), g["small"].as_str());
        assert_eq!(progress_text(&json!({ "phase": "?" })), None);
    }

    #[test]
    fn done_text_counts() {
        let v = json!({ "files": ["AGENTS.md", "a", "b", "c", "d"], "mainMoved": true, "jobsMoved": 1, "sessionsMoved": 2, "worktrees": "repaired", "unchanged": ["CLAUDE.md"], "leftover": "Delete /a yourself." });
        let (t, w) = done_text(FolderMode::Move, true, &v);
        assert_eq!(
            t,
            "Moved. Updated its path in 5 files: AGENTS.md, a, b, c, and more. Main moved with it. 1 schedule now runs there. 2 chats moved with it. Git's worktrees now find it."
        );
        assert_eq!(w.len(), 2);
        let (t, _) = done_text(FolderMode::Point, true, &json!({}));
        assert_eq!(
            t,
            "The Agent now uses this folder. No instruction file named the old folder."
        );
        assert_eq!(grouped(1_234_567), "1,234,567");
        // `toFixed(1)` on an exact tie: 1.25 GB reads "1.3 GB" in the TS.
        assert_eq!(size(1_342_177_280.0), "1.3 GB");
    }
}
