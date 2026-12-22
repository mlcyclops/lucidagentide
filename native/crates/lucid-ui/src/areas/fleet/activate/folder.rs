// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent module's Change folder form (`P-AGENT.FOLDER1` in
//! `desktop/renderer/agents_rail.ts`): Point at, Copy or Move, the "update the folder's path"
//! box, the engine's progress line with Stop while a copy can still be stopped, and the result.
//! The engine (`desktop/agent_folder.ts`) decides everything; every refusal and failure is its
//! own sentence, shown as it came.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{Frame, Key, Label, Margin, RichText, Ui, vec2};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, text_field};
use serde_json::{Value as Json, json};

use super::super::agents::norm_folder;
use crate::areas::{AreaCtx, EngineCall};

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
    // JS `toFixed(1)` takes the larger neighbour on an exact tie (1.25 GB is "1.3 GB"); `{:.1}`
    // rounds those to even, while `f64::round` goes away from zero like `toFixed` does.
    let tenths = |v: f64| (v * 10.0).round() / 10.0;
    if n >= G {
        format!("{:.1} GB", tenths(n / G))
    } else if n >= M {
        format!("{:.1} MB", tenths(n / M))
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
            inbox: Arc::default(),
        }
    }

    /// Sets the mode and the folder typed, as a user would.
    pub fn set(&mut self, mode: FolderMode, to: impl Into<String>) {
        self.mode = mode;
        self.to = to.into();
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
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or_default();
        Frame::new()
            .fill(col("bg-2"))
            .stroke(egui::Stroke::new(1.0, col("line")))
            .corner_radius(10)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.add(Label::new(RichText::new(&self.name).strong().size(14.0)).truncate());
                let path = RichText::new(&self.from).monospace().size(11.0);
                ui.add(Label::new(path.color(col("txt-3"))).truncate());
                let head = RichText::new("Change folder")
                    .size(12.0)
                    .color(col("txt-2"));
                ui.add(Label::new(head).selectable(false));
                ui.add_enabled_ui(!running, |ui| self.fields(ui, p));
                let mut out = ui.horizontal(|ui| self.actions(ui, ctx)).inner;
                if let Some(done) = self.take_changed() {
                    out = done;
                }
                if let Some((m, good)) = &self.msg {
                    let c = if *good { col("txt-2") } else { col("red-txt") };
                    ui.add(Label::new(RichText::new(m).size(11.5).color(c)).wrap());
                }
                for w in &self.warn {
                    let warn = RichText::new(w).size(11.5).color(col("amber-txt"));
                    ui.add(Label::new(warn).wrap());
                }
                out
            })
            .inner
    }

    /// The mode switch, its note, the folder field and the update-paths box.
    fn fields(&mut self, ui: &mut Ui, p: &Palette) {
        let col = |t: &str| p.color(t).unwrap_or_default();
        ui.horizontal(|ui| {
            for m in FolderMode::ALL {
                if ui.selectable_label(self.mode == m, m.label()).clicked() && self.mode != m {
                    self.mode = m;
                    self.stage = Stage::Idle;
                    self.msg = None;
                }
            }
        });
        let what = RichText::new(self.mode.what())
            .size(11.5)
            .color(col("txt-3"));
        ui.add(Label::new(what).wrap());
        let label = if self.mode == FolderMode::Point {
            "Folder to use"
        } else {
            "New folder (LUCID makes it)"
        };
        ui.add(Label::new(RichText::new(label).size(11.5)).truncate());
        ui.scope(|ui| {
            ui.spacing_mut().text_edit_width = ui.available_width();
            let f = text_field(ui, &mut self.to, label);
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
        });
        ui.checkbox(
            &mut self.rewrite,
            "Update the folder's path in its AGENTS.md, CLAUDE.md and skills",
        );
    }

    /// The Back and go row, the Move confirm in its place, or Stop while a copy can stop.
    fn actions(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> FolderOutcome {
        match self.stage {
            Stage::Running {
                cancellable,
                cancelling,
            } => {
                let stop = ui.add_enabled_ui(!cancelling, |ui| {
                    cancellable && button(ui, "Stop").clicked()
                });
                if stop.inner {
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
                ui.add(Label::new("Remove old folder?").truncate());
                if button(ui, "Move").clicked() || std::mem::take(&mut self.enter) {
                    self.stage = Stage::Idle;
                    self.start(ctx, ui);
                }
                if button(ui, "Cancel").clicked() {
                    self.stage = Stage::Idle;
                }
            }
            Stage::Idle => {
                if button(ui, "Back").clicked() {
                    return FolderOutcome::Closed;
                }
                if button(ui, self.mode.go()).clicked() || std::mem::take(&mut self.enter) {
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
