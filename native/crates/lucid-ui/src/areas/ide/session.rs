// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Editor's state: which document is open, the save and its banners, Save As, and the
//! unsaved draft (`ide_panel.ts` `openIde`, `save`, `reloadFromDisk`, `requestClose`).

use std::fmt;

use lucid_api::creator::{EditorReadResult, EditorSaveResult};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::json;

use super::io::{self, DRAFT_KEY, Draft, Inbox, NO_ANSWER, Reply};
use super::lang::guess_language;
use super::viewer::{Binding, Status, Viewer, base_name};
use crate::areas::{AreaCtx, DialogTicket, EngineCall, FileDialog, FileDialogResult, ShellEvent};

/// `SAVE_TIMEOUT_MS`.
const SAVE_TIMEOUT: f64 = 20.0;
/// How long typed text may wait before it is kept for a restart.
const DRAFT_EVERY: f64 = 1.0;

/// The reload was answered after the user typed on.
const TYPED_MEANWHILE: &str =
    "You typed while the file was read from disk. Reloading drops what you typed.";

/// "Open in editor" on a tool step (`openStepInEditor`). The code is not shown by `Debug`.
#[derive(PartialEq, Eq)]
pub(crate) struct OpenStep {
    /// The file the step wrote, when it named one.
    pub(crate) path: Option<String>,
    /// The content it wrote.
    pub(crate) content: Option<String>,
    /// The patch it applied.
    pub(crate) patch: Option<String>,
}

impl fmt::Debug for OpenStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenStep").finish_non_exhaustive()
    }
}

/// Open the workspace `DESIGN.md` (`openDesignInIde`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct OpenDesign;

/// Whether a save may replace a newer file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Write {
    /// The engine refuses when the disk changed.
    Checked,
    /// The user chose to replace it.
    Overwrite,
}

/// What the strip over the document asks.
#[derive(Debug)]
pub(super) enum Banner {
    /// Close asked with unsaved text.
    Unsaved,
    /// Another document asked with unsaved text.
    Replace,
    Conflict(String),
    Blocked(String),
    Failed(String),
    TimedOut {
        write: Write,
    },
    Restored,
}

/// A banner button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    DiscardClose,
    DiscardOpen,
    Keep,
    Overwrite,
    Reload,
    Retry,
}

impl Action {
    pub(super) fn is_destructive(self) -> bool {
        matches!(
            self,
            Self::DiscardClose | Self::DiscardOpen | Self::Overwrite
        )
    }
}

impl Banner {
    pub(super) fn message(&self) -> &str {
        match self {
            Self::Unsaved | Self::Replace => "You have unsaved changes.",
            Self::Conflict(m) | Self::Blocked(m) | Self::Failed(m) => m,
            Self::TimedOut { .. } => "Saving took too long - the scanner may be busy. Try again.",
            Self::Restored => "Unsaved changes from your last session were restored.",
        }
    }

    pub(super) fn actions(&self) -> &'static [(&'static str, Action)] {
        match self {
            Self::Unsaved => &[
                ("Discard & close", Action::DiscardClose),
                ("Keep editing", Action::Keep),
            ],
            Self::Replace => &[
                ("Discard & open", Action::DiscardOpen),
                ("Keep editing", Action::Keep),
            ],
            Self::Conflict(_) => &[
                ("Overwrite", Action::Overwrite),
                ("Reload from disk", Action::Reload),
                ("Cancel", Action::Keep),
            ],
            Self::Blocked(_) | Self::Failed(_) => &[("OK", Action::Keep)],
            Self::TimedOut { .. } => &[("Retry", Action::Retry), ("OK", Action::Keep)],
            Self::Restored => &[
                ("OK", Action::Keep),
                ("Discard changes", Action::DiscardOpen),
            ],
        }
    }

    pub(super) fn is_danger(&self) -> bool {
        matches!(
            self,
            Self::Blocked(_) | Self::Failed(_) | Self::TimedOut { .. }
        )
    }
}

/// A document waiting to be opened because the current one has unsaved text.
struct Waiting {
    title: String,
    code: String,
    language: String,
    bound: Option<Binding>,
}

impl fmt::Debug for Waiting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Waiting").finish_non_exhaustive()
    }
}

/// A save on its way.
struct Saving {
    id: u64,
    since: f64,
    /// The text sent, with `\n` endings.
    sent: String,
    path: String,
    write: Write,
}

impl fmt::Debug for Saving {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Saving")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// A file read that decides what opens.
struct Fallback {
    id: u64,
    path: String,
    content: Option<String>,
    patch: Option<String>,
}

impl fmt::Debug for Fallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fallback")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The binding of a file read, held until its `OpenInIde` arrives.
struct Bind {
    code: String,
    bound: Binding,
}

impl fmt::Debug for Bind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bind").finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
pub(super) struct Session {
    pub(super) doc: Option<Viewer>,
    pub(super) open: bool,
    pub(super) banner: Option<Banner>,
    /// The folder chosen for Save As and the name being typed.
    pub(super) naming: Option<(String, String)>,
    inbox: Inbox,
    waiting: Option<Waiting>,
    bind: Option<Bind>,
    reading: Option<Fallback>,
    pick: Option<DialogTicket>,
    /// The Save As destination, until it is saved.
    target: Option<String>,
    saving: Option<Saving>,
    /// Counts requests, so a late answer is dropped.
    count: u64,
    /// The reload on its way: its request, and `edits` when it was sent.
    reloading: Option<(u64, u64)>,
    /// Counts the changes the user typed.
    edits: u64,
    draft_due: Option<f64>,
    draft_kept: bool,
    restored: bool,
}

impl Session {
    pub(super) fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    fn next_id(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    fn dirty(&self) -> bool {
        self.doc.as_ref().is_some_and(Viewer::dirty)
    }

    /// Opens `code` read-only, or asks first when the open document has unsaved text.
    pub(super) fn request_open(&mut self, title: &str, code: &str, language: &str) {
        let bound = self.bind.take().filter(|b| b.code == code).map(|b| b.bound);
        if self.dirty() {
            self.waiting = Some(Waiting {
                title: title.to_owned(),
                code: code.to_owned(),
                language: language.to_owned(),
                bound,
            });
            self.banner = Some(Banner::Replace);
        } else {
            self.load(title, code, language, bound);
        }
        self.open = true;
    }

    fn load(&mut self, title: &str, code: &str, language: &str, bound: Option<Binding>) {
        self.doc
            .get_or_insert_with(Viewer::new)
            .open(title, code, language, bound);
        self.reloading = None;
        self.banner = None;
        self.naming = None;
        self.pick = None;
        self.target = None;
        self.saving = None;
        self.waiting = None;
    }

    pub(super) fn request_close(&mut self) {
        if self.dirty() {
            self.banner = Some(Banner::Unsaved);
        } else {
            self.banner = None;
            self.open = false;
        }
    }

    pub(super) fn open_step(&mut self, step: &OpenStep, ctx: &AreaCtx<'_>) {
        let path = step.path.as_deref().map(str::trim).unwrap_or_default();
        let fallback = Fallback {
            id: self.next_id(),
            path: path.to_owned(),
            content: step.content.clone(),
            patch: step.patch.clone(),
        };
        if is_file_path(path) {
            self.read(fallback, ctx);
        } else {
            show_fallback(fallback, None, ctx);
        }
    }

    fn read(&mut self, fallback: Fallback, ctx: &AreaCtx<'_>) {
        let id = fallback.id;
        io::send::<EditorReadResult>(ctx, &self.inbox, read_call(&fallback.path), move |r| {
            Reply::Opened(id, r)
        });
        self.reading = Some(fallback);
    }

    pub(super) fn open_design(&mut self, ctx: &AreaCtx<'_>) {
        io::send(
            ctx,
            &self.inbox,
            EngineCall::get("/api/design"),
            Reply::Design,
        );
    }

    /// Saves the document through the gate; a document without a file asks where first.
    pub(super) fn save(&mut self, write: Write, ctx: &AreaCtx<'_>) {
        if self.saving.is_some() || self.pick.is_some() || self.naming.is_some() {
            return;
        }
        let Some(doc) = self.doc.as_mut().filter(|d| d.editing()) else {
            return;
        };
        let target = self.target.as_ref();
        let Some(path) = target
            .cloned()
            .or_else(|| doc.bound.as_ref().map(|b| b.path.clone()))
        else {
            self.pick = Some(ctx.file_dialog(FileDialog::PickFolder {
                title: "Choose a folder to save into".to_owned(),
                default_path: None,
                button_label: "Save here".to_owned(),
            }));
            return;
        };
        let base_sha = match target {
            Some(_) => None,
            None => doc.bound.as_ref().and_then(|b| b.sha.as_deref()),
        };
        let mut body = json!({ "path": path, "content": doc.disk_text(), "overwrite": write == Write::Overwrite });
        if let Some(sha) = base_sha {
            body["baseSha"] = json!(sha);
        }
        // The answer of a reload would put older text over what is saved now.
        self.reloading = None;
        doc.set_status(Status::Saving);
        let sent = doc.text().to_owned();
        self.banner = None;
        let id = self.next_id();
        self.saving = Some(Saving {
            id,
            since: ctx.time(),
            sent,
            path,
            write,
        });
        io::send::<EditorSaveResult>(
            ctx,
            &self.inbox,
            EngineCall::post("/api/editor/save", body.to_string()),
            move |r| Reply::Saved(id, r),
        );
    }

    pub(super) fn name_chosen(&mut self, ctx: &AreaCtx<'_>) {
        let Some((dir, name)) = self.naming.take() else {
            return;
        };
        let name = name.trim().trim_start_matches(['/', '\\']);
        if name.is_empty() {
            return;
        }
        let dir = dir.trim_end_matches(['/', '\\']);
        self.target = Some(format!("{dir}/{name}"));
        self.save(Write::Checked, ctx);
    }

    pub(super) fn act(&mut self, action: Action, ctx: &AreaCtx<'_>) {
        let banner = self.banner.take();
        match action {
            Action::DiscardClose => {
                self.discard();
                self.open = false;
            }
            Action::DiscardOpen => match self.waiting.take() {
                Some(w) => self.load(&w.title, &w.code, &w.language, w.bound),
                None => self.discard(),
            },
            Action::Keep => {
                self.waiting = None;
                // Cancelling a Save As asks for a new place next time.
                if matches!(banner, Some(Banner::Conflict(_) | Banner::TimedOut { .. })) {
                    self.target = None;
                }
                if let Some(doc) = self.doc.as_mut() {
                    doc.settle();
                }
            }
            Action::Overwrite => self.save(Write::Overwrite, ctx),
            Action::Retry => {
                if let Some(Banner::TimedOut { write }) = banner {
                    self.save(write, ctx);
                }
            }
            Action::Reload => self.reload(ctx),
        }
        self.sync_draft(ctx);
    }

    /// Drops the unsaved text.
    fn discard(&mut self) {
        self.target = None;
        if let Some(doc) = self.doc.as_mut() {
            let base = doc.base().to_owned();
            let sha = doc.bound.as_ref().and_then(|b| b.sha.clone());
            let crlf = doc.crlf();
            let content = if crlf {
                base.replace('\n', "\r\n")
            } else {
                base
            };
            doc.reloaded(&content, sha);
            doc.stop_editing();
        }
    }

    fn reload(&mut self, ctx: &AreaCtx<'_>) {
        let Some(path) = self.target.clone().or_else(|| {
            let doc = self.doc.as_ref()?;
            doc.bound.as_ref().map(|b| b.path.clone())
        }) else {
            return;
        };
        let id = self.next_id();
        self.reloading = Some((id, self.edits));
        io::send::<EditorReadResult>(ctx, &self.inbox, read_call(&path), move |r| {
            Reply::Reloaded(id, r)
        });
    }

    /// The user typed.
    pub(super) fn edited(&mut self, now: f64) {
        self.edits += 1;
        self.draft_due.get_or_insert(now + DRAFT_EVERY);
    }

    /// When the window must wake for a timer.
    pub(super) fn next_wake(&self) -> Option<f64> {
        let timeout = self.saving.as_ref().map(|s| s.since + SAVE_TIMEOUT);
        match (self.draft_due, timeout) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub(super) fn background(&mut self, ctx: &AreaCtx<'_>) {
        if !std::mem::replace(&mut self.restored, true) {
            self.restore(ctx);
        }
        for reply in io::drain(&self.inbox) {
            match reply {
                Reply::Opened(id, r) => self.opened(id, r, ctx),
                Reply::Reloaded(id, r) => {
                    if let Some((_, edits)) = self.reloading.take_if(|(sent, _)| *sent == id) {
                        self.reload_answered(edits, r);
                    }
                }
                Reply::Saved(id, r) if self.saving.as_ref().is_some_and(|s| s.id == id) => {
                    self.save_answered(r);
                    self.sync_draft(ctx);
                }
                Reply::Design(r) => self.design_answered(r, ctx),
                Reply::Saved(..) => {}
            }
        }
        if let Some(ticket) = self.pick
            && let Some(result) = ctx.dialog_result(ticket)
        {
            self.pick = None;
            self.folder_chosen(result, ctx);
        }
        if let Some(s) = &self.saving
            && ctx.time() - s.since >= SAVE_TIMEOUT
        {
            let write = s.write;
            self.saving = None;
            if let Some(doc) = self.doc.as_mut() {
                doc.set_status(Status::TimedOut);
            }
            self.banner = Some(Banner::TimedOut { write });
        }
        if self.draft_due.is_some_and(|due| ctx.time() >= due) {
            self.sync_draft(ctx);
        }
    }

    fn folder_chosen(&mut self, result: FileDialogResult, ctx: &AreaCtx<'_>) {
        let name = self.doc.as_ref().map(Viewer::suggested_name);
        match (result, name) {
            (FileDialogResult::Picked(dir), Some(name)) => match dir.into_os_string().into_string()
            {
                Ok(dir) => self.naming = Some((dir, name)),
                Err(_) => self.fail("That folder name cannot be used.".to_owned()),
            },
            (FileDialogResult::Failed(why), _) => {
                ctx.toast(ToastOpts::new("Couldn't choose a folder", why));
            }
            _ => {}
        }
    }

    fn fail(&mut self, message: String) {
        if let Some(doc) = self.doc.as_mut() {
            doc.set_status(Status::Failed);
        }
        self.banner = Some(Banner::Failed(message));
    }

    fn save_answered(&mut self, reply: Option<EditorSaveResult>) {
        let Some(saving) = self.saving.take() else {
            return;
        };
        // Only a conflict is answered at the same place; any other end of a Save As asks again.
        if reply.as_ref().is_none_or(|r| r.conflict != Some(true)) {
            self.target = None;
        }
        let Some(r) = reply else {
            return self.fail(NO_ANSWER.to_owned());
        };
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        if r.conflict == Some(true) {
            doc.set_status(Status::Conflict);
            self.banner = Some(Banner::Conflict(
                r.error
                    .unwrap_or_else(|| "This file changed on disk.".to_owned()),
            ));
        } else if r.blocked == Some(true) {
            doc.set_status(Status::Blocked);
            self.banner =
                Some(Banner::Blocked(r.reason.unwrap_or_else(|| {
                    "The security gate blocked this save.".to_owned()
                })));
        } else if !r.ok {
            self.fail(
                r.error
                    .unwrap_or_else(|| "Couldn't save that file.".to_owned()),
            );
        } else {
            doc.saved(saving.sent, r.path.unwrap_or(saving.path), r.sha256);
        }
    }

    /// `edits` is the count when the read was sent.
    fn reload_answered(&mut self, edits: u64, reply: Option<EditorReadResult>) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        if edits != self.edits && doc.dirty() && reply.as_ref().is_some_and(|r| r.ok) {
            doc.set_status(Status::Conflict);
            self.banner = Some(Banner::Conflict(TYPED_MEANWHILE.to_owned()));
            return;
        }
        match reply {
            Some(EditorReadResult {
                ok: true,
                content: Some(content),
                path,
                sha256,
                ..
            }) => {
                if let Some(path) = self.target.take().and(path) {
                    doc.bound = Some(Binding { path, sha: None });
                }
                doc.reloaded(&content, sha256);
                self.draft_due = Some(0.0);
            }
            _ => doc.set_status(Status::ReloadFailed),
        }
    }

    fn opened(&mut self, id: u64, reply: Option<EditorReadResult>, ctx: &AreaCtx<'_>) {
        let Some(fallback) = self.reading.take_if(|f| f.id == id) else {
            return;
        };
        match reply {
            Some(EditorReadResult {
                ok: true,
                content: Some(content),
                path,
                sha256,
                ..
            }) => {
                let path = path.unwrap_or(fallback.path);
                let title = base_name(&path).to_owned();
                self.bind = Some(Bind {
                    code: content.clone(),
                    bound: Binding { path, sha: sha256 },
                });
                ctx.raise(ShellEvent::OpenInIde {
                    title,
                    code: content,
                    language: String::new(),
                });
            }
            refused => {
                let why = refused.and_then(|r| r.error);
                show_fallback(fallback, why.as_deref(), ctx);
            }
        }
    }

    fn design_answered(&mut self, reply: Option<io::Design>, ctx: &AreaCtx<'_>) {
        let Some(design) = reply else {
            ctx.toast(warn("Couldn't open DESIGN.md", NO_ANSWER));
            return;
        };
        if !design.exists {
            ctx.toast(warn(
                "No DESIGN.md yet",
                "Ask the agent to build one from your design first (/figma \u{b7} Build a DESIGN.md).",
            ));
            return;
        }
        let name = design.name.unwrap_or_else(|| "DESIGN.md".to_owned());
        let fallback = Fallback {
            id: self.next_id(),
            path: design.path.unwrap_or_default(),
            content: design.content,
            patch: None,
        };
        // Read through the editor route, so a save knows what was on disk.
        if is_file_path(&fallback.path) {
            self.read(fallback, ctx);
        } else {
            ctx.raise(ShellEvent::OpenInIde {
                title: name,
                code: fallback.content.unwrap_or_default(),
                language: "markdown".to_owned(),
            });
        }
    }

    fn restore(&mut self, ctx: &AreaCtx<'_>) {
        let Some(draft) = ctx
            .prefs()
            .get(DRAFT_KEY)
            .and_then(|s| lucid_base::json::parse(&s).ok())
            .and_then(|v| serde_json::from_value::<Draft>(v).ok())
        else {
            return;
        };
        self.doc.get_or_insert_with(Viewer::new).restore(draft);
        self.draft_kept = true;
        self.banner = Some(Banner::Restored);
        self.open = true;
    }

    /// Keeps the unsaved document, or forgets it once there is none.
    fn sync_draft(&mut self, ctx: &AreaCtx<'_>) {
        self.draft_due = None;
        let written = match self.doc.as_ref().filter(|d| d.dirty()) {
            Some(doc) => {
                let draft = Draft {
                    title: doc.title().to_owned(),
                    lang: doc.lang().to_owned(),
                    base: doc.base().to_owned(),
                    text: doc.text().to_owned(),
                    crlf: doc.crlf(),
                    path: doc.bound.as_ref().map(|b| b.path.clone()),
                    sha: doc.bound.as_ref().and_then(|b| b.sha.clone()),
                };
                self.draft_kept = true;
                serde_json::to_string(&draft)
                    .map_err(|e| e.to_string())
                    .and_then(|s| ctx.prefs().set(DRAFT_KEY, &s).map_err(|e| e.to_string()))
            }
            None if self.draft_kept => {
                self.draft_kept = false;
                ctx.prefs().remove(DRAFT_KEY).map_err(|e| e.to_string())
            }
            None => return,
        };
        if let Err(e) = written {
            ctx.toast(warn("Unsaved text not backed up", format!("{e}.")).key("ide-draft"));
        }
    }
}

fn warn(title: &str, desc: impl Into<String>) -> ToastOpts {
    let mut t = ToastOpts::new(title, desc);
    t.tone = ToastTone::Warn;
    t
}

fn read_call(path: &str) -> EngineCall {
    EngineCall::post("/api/editor/file", json!({ "path": path }).to_string())
}

/// The paths `openStepInEditor` reads from disk: `file://`, a drive, `/`, `~/` or a UNC share.
fn is_file_path(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with("file://")
        || path.starts_with('/')
        || path.starts_with("~/")
        || path.starts_with("~\\")
        || path.starts_with("\\\\")
        || matches!(b, [d, b':', s, ..] if d.is_ascii_alphabetic() && matches!(s, b'\\' | b'/'))
}

/// What the step carries when there is no readable file. `why` is the engine's reason for refusing it.
fn show_fallback(f: Fallback, why: Option<&str>, ctx: &AreaCtx<'_>) {
    let name = match base_name(&f.path) {
        "" => "Code",
        n => n,
    };
    let (title, code, language) = if let Some(content) = f.content {
        (name.to_owned(), content, guess_language(&f.path))
    } else if let Some(patch) = f.patch {
        (format!("{name} - patch"), patch, "diff".to_owned())
    } else {
        ctx.toast(warn("Couldn't open the file", why.unwrap_or(NO_ANSWER)));
        return;
    };
    ctx.raise(ShellEvent::OpenInIde {
        title,
        code,
        language,
    });
}

#[cfg(test)]
mod tests {
    use super::is_file_path;

    #[test]
    fn only_absolute_paths_are_read_from_disk() {
        for p in ["/a", "~/a", "C:\\a", "c:/a", "\\\\host\\share", "file:///a"] {
            assert!(is_file_path(p), "{p}");
        }
        for p in ["", "a/b", "C:a", "./a"] {
            assert!(!is_file_path(p), "{p}");
        }
    }
}
