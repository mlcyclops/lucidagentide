// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `workspace` card (`workspaceSection` in `desktop/renderer/app.ts`): the current folder, the
//! folder path with Browse and Open, a clone URL, the git token field and the recent folders.
//! Engine routes: `GET/POST /api/workspace`, `POST /api/workspace/clone`,
//! `POST /api/workspace/recent-remove` (`desktop/dev.ts`). Browse asks the window for a native folder
//! dialog, as the Electron app does, and opens [`super::folder_browser`] when none can open. A
//! switch or clone raises [`ShellEvent::WorkspaceOpened`], so every view starts over.
//!
//! The git token is saved as `git_pat` through the engine vault's UI routes (`GET /api/vault/list`,
//! `POST /api/vault/put`, `POST /api/vault/delete`, `desktop/vault_routes.ts:113-170`), where the
//! original calls the main process (`credStore`/`credList`/`credDelete`).

use std::borrow::Cow;
use std::path::PathBuf;

use crate::areas::settings::form::clicked_once;
use egui::{
    Color32, CornerRadius, CursorIcon, Rect, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::form::skeleton;
use lucid_ui_kit::parts::{ButtonKind, TextInput, Tone, badge, surface};
use lucid_ui_kit::type_scale::{CAPTION, CODE_SMALL, LABEL, ROW_LARGE};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, b, ready, s};
use super::super::form::{field_row, field_width, fill_btn, icon_btn, trail_width};
use super::folder_browser::{Folder, FolderBrowser, Outcome, icon};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, DialogTicket, EngineCall, FileDialog, FileDialogResult, ShellEvent};

/// The reply's `data` (every route answers `{ ok, data }`), or null.
pub(super) fn data(v: &Value) -> &Value {
    v.get("data").unwrap_or(&Value::Null)
}

/// A POST with a JSON body.
pub(super) fn post(path: &str, body: &Value) -> EngineCall {
    EngineCall::post(path, body.to_string())
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Workspace::default())
}

/// What the action in flight was, for its toast.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Act {
    #[default]
    None,
    Open,
    Clone,
    Forget,
}

struct Workspace {
    info: Fetch,
    path: String,
    clone_url: String,
    /// The git token field; masked, cleared once saved.
    pat: String,
    /// `sessionGitPat`: a token saved this session, still passed inline to a clone.
    session_pat: String,
    /// `GET /api/vault/list`, for whether `git_pat` is saved.
    vault: Fetch,
    /// Save or Remove of `git_pat`; `Some(true)` is a save.
    vault_call: Call,
    vault_save: bool,
    /// The token a Save sent, kept until the vault confirms it (then it becomes `session_pat`).
    pending_pat: String,
    call: Call,
    act: Act,
    /// The folder an Open was asked for, named in the toast when the reply has no name.
    asked: String,
    /// The folder shown when that Open was sent.
    before: String,
    /// The native folder dialog Browse asked for, until it ends.
    dialog: Option<DialogTicket>,
    /// The in-app folder browser, while open.
    browser: Option<FolderBrowser>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            info: Fetch::new("/api/workspace"),
            path: String::new(),
            clone_url: String::new(),
            pat: String::new(),
            session_pat: String::new(),
            vault: Fetch::new("/api/vault/list"),
            vault_call: Call::default(),
            vault_save: false,
            pending_pat: String::new(),
            call: Call::default(),
            act: Act::None,
            asked: String::new(),
            before: String::new(),
            dialog: None,
            browser: None,
        }
    }
}

/// Never prints the tokens.
impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace")
            .field("info", &self.info)
            .field("path", &self.path)
            .field("clone_url", &self.clone_url)
            .field("act", &self.act)
            .finish_non_exhaustive()
    }
}

impl Workspace {
    /// Whether the vault holds `git_pat` (`state.creds.some(c => c.ref === "git_pat")`).
    fn pat_saved(&mut self, ctx: &AreaCtx<'_>) -> bool {
        match self.vault.poll(ctx) {
            Load::Ready(v) => arr(data(v), "entries")
                .iter()
                .any(|e| s(e, "ref") == GIT_PAT),
            _ => false,
        }
    }

    /// `saveGitPat` / `clearGitPat` replies. A save changes anything only once confirmed; a
    /// remove clears on any non-error reply (`deleted: false` means nothing was there).
    fn vault_landed(&mut self, ctx: &AreaCtx<'_>, r: &Result<Value, String>) {
        let why = |r: &Result<Value, String>| match r {
            Ok(v) => match s(v, "error") {
                "" => "The engine did not confirm it.".to_owned(),
                e => e.to_owned(),
            },
            Err(e) => e.clone(),
        };
        let confirmed = r.as_ref().is_ok_and(|v| b(v, "ok"));
        if self.vault_save {
            if confirmed {
                self.session_pat = std::mem::take(&mut self.pending_pat);
                self.pat.clear();
                ctx.toast(
                    ToastOpts::new(
                        "Git token saved",
                        "Stored encrypted. Private-repo clones will use it now and in future sessions.",
                    )
                    .tone(ToastTone::Ok)
                    .timeout(4000.0),
                );
            } else {
                self.pending_pat.clear();
                ctx.toast(
                    ToastOpts::new("Couldn't save token", why(r))
                        .tone(ToastTone::Danger)
                        .timeout(5000.0),
                );
            }
        } else if confirmed {
            self.session_pat.clear();
            ctx.toast(
                ToastOpts::new(
                    "Git token removed",
                    "Private-repo clones will need a token again.",
                )
                .timeout(3000.0),
            );
        } else {
            ctx.toast(
                ToastOpts::new("Git token not removed", why(r))
                    .tone(ToastTone::Danger)
                    .timeout(6000.0),
            );
        }
        self.vault.reload(ctx);
    }

    /// `applyWorkspace`: switch folders, telling the user the agent restarts.
    fn open(&mut self, ctx: &AreaCtx<'_>, path: &str) {
        if !may_move(ctx) {
            return;
        }
        ctx.toast(
            ToastOpts::new(
                "Switching workspace…",
                "Restarting the agent in the new folder - ready in a moment.",
            )
            .timeout(4000.0),
        );
        path.clone_into(&mut self.asked);
        if let Load::Ready(v) = self.info.state() {
            s(data(v), "current").clone_into(&mut self.before);
        }
        self.act = Act::Open;
        self.call
            .send(ctx, post("/api/workspace", &json!({ "path": path })));
    }

    /// The engine moved to the folder in `v` (`adoptWorkspace`): every area starts over there.
    fn switched(&mut self, ctx: &AreaCtx<'_>, v: &Value) {
        ctx.raise(ShellEvent::WorkspaceOpened(PathBuf::from(s(
            data(v),
            "current",
        ))));
        self.info.reload(ctx);
    }

    fn landed(&mut self, ctx: &AreaCtx<'_>, r: Result<Value, String>) {
        let act = std::mem::take(&mut self.act);
        match (act, r) {
            // The engine answers ok with the folder it kept when the asked one does not exist.
            (Act::Open, Ok(v)) if kept(&self.before, &self.asked, s(data(&v), "current")) => {
                ctx.toast(
                    ToastOpts::new(
                        "Folder not found",
                        format!("{} does not exist. The workspace is unchanged.", self.asked),
                    )
                    .tone(ToastTone::Warn)
                    .timeout(5000.0),
                );
            }
            (Act::Open, Ok(v)) => {
                let name = s(data(&v), "name");
                let name = if name.is_empty() {
                    self.asked.as_str()
                } else {
                    name
                };
                ctx.toast(
                    ToastOpts::new("Workspace set", format!("Agent now works in {name}."))
                        .timeout(2600.0),
                );
                self.switched(ctx, &v);
            }
            (Act::Clone, Ok(v)) if b(data(&v), "cloned") => {
                // The original rebuilds the form, so a typed token never reaches the next host.
                self.pat.clear();
                self.clone_url.clear();
                ctx.toast(
                    ToastOpts::new(
                        "Cloned & opened",
                        format!("Agent now works in {}.", s(data(&v), "name")),
                    )
                    .timeout(3000.0),
                );
                self.switched(ctx, &v);
            }
            (Act::Clone, r) => {
                let why = r
                    .as_ref()
                    .map_or_else(String::as_str, |v| match s(data(v), "error") {
                        "" => "Check the URL and your git access.",
                        e => e,
                    });
                let why: String = why.chars().take(180).collect();
                ctx.toast(
                    ToastOpts::new("Clone failed", why)
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                );
            }
            (Act::Forget, Ok(_)) => self.info.reload(ctx),
            (_, Err(why)) => ctx.toast(
                ToastOpts::new("Workspace not changed", why)
                    .tone(ToastTone::Danger)
                    .timeout(5000.0),
            ),
            (Act::None, Ok(_)) => {}
        }
    }
}

/// Whether the engine may move to another folder now. It restarts its agent there, which would
/// drop a session being restored, so it may not during the restore. A move made before the
/// restore is decided takes the thread, as a session switch does.
fn may_move(ctx: &AreaCtx<'_>) -> bool {
    if ctx.restoring() {
        ctx.toast(
            ToastOpts::new(
                "Workspace is busy",
                "LUCID is restoring your previous session. Try again in a moment.",
            )
            .tone(ToastTone::Warn),
        );
        return false;
    }
    // With no engine nothing is sent.
    if ctx.engine().is_running() {
        ctx.recovery_moved_on();
    }
    true
}

/// Whether an Open left the folder as it was although another one was asked for.
fn kept(before: &str, asked: &str, now: &str) -> bool {
    let asked = asked.trim_end_matches(['/', '\\']);
    let same = asked
        .strip_prefix('~')
        .map_or_else(|| now == asked, |rest| now.ends_with(rest));
    !before.is_empty() && now == before && !same
}

/// The buttons after the path and after the token; the fields share the room that is left.
const OPEN: &[(&str, &str)] = &[("folder", "Browse"), ("", "Open")];
const TOKEN: &[(&str, &str)] = &[("shield", "Save"), ("", "Remove")];

impl Card for Workspace {
    /// Replies and the dialog's answer land even while the card is closed, so a switch always
    /// reaches the other areas.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.call.poll() {
            self.landed(ctx, r);
        }
        if let Some(r) = self.vault_call.poll() {
            self.vault_landed(ctx, &r);
        }
        if let Some(t) = self.dialog
            && let Some(r) = ctx.dialog_result(t)
        {
            self.dialog = None;
            match r {
                FileDialogResult::Picked(p) => self.open(ctx, &p.to_string_lossy()),
                FileDialogResult::Failed(_) => self.browser = Some(FolderBrowser::new(ctx)),
                FileDialogResult::Cancelled | FileDialogResult::PickedMany(_) => {}
            }
        }
    }

    /// Kept over a reopen while a switch, a token write or a dialog is under way.
    fn reopen(&mut self) -> bool {
        self.call.busy() || self.vault_call.busy() || self.dialog.is_some()
    }

    /// Reads the folder while the card is still closed, for the header's name.
    fn shown(&mut self, _ui: &Ui, ctx: &AreaCtx<'_>) -> bool {
        self.info.poll(ctx);
        true
    }

    fn sub(&self) -> Option<Cow<'static, str>> {
        match self.info.state() {
            Load::Ready(v) => Some(Cow::Owned(s(data(v), "name").to_owned())),
            _ => None,
        }
    }

    #[expect(clippy::too_many_lines, reason = "one card, top to bottom")]
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let saved = self.pat_saved(ctx);
        let busy = self.call.busy() || self.vault_call.busy() || self.dialog.is_some();
        let switching = self.act == Act::Open && self.call.busy();
        let Self {
            info,
            path,
            clone_url,
            pat,
            ..
        } = self;
        let Some(v) = ready(ui, info.poll(ctx)) else {
            return;
        };
        let ws = data(v);
        let mut todo: Option<Todo> = None;

        current_folder(ui, ws);
        if switching {
            skeleton(ui, "switching\u{2026}");
        }

        let rows: &[&[(&str, &str)]] = if saved { &[OPEN, TOKEN] } else { &[OPEN] };
        let w = field_width(ui, trail_width(ui, rows));
        ui.add_enabled_ui(!busy, |ui| {
            let name = "Folder path";
            field_row(
                ui,
                name,
                w,
                |ui| {
                    let field = TextInput::new(path, name).hint("e.g. ~/projects/my-app");
                    ui.add(field.width(w))
                },
                |ui| {
                    if icon_btn(ui, "folder", "Browse", ButtonKind::Ok).clicked() {
                        todo = Some(Todo::Browse);
                    }
                    if fill_btn(ui, "", "Open", ButtonKind::Default).clicked() {
                        todo = Some(Todo::OpenTyped);
                    }
                },
            );
            let name = "Clone a git repo";
            field_row(
                ui,
                name,
                w,
                |ui| {
                    let hint = "e.g. https://github.com/\u{2026} or gitlab.com/\u{2026}";
                    ui.add(TextInput::new(clone_url, name).hint(hint).width(w))
                },
                |ui| {
                    if fill_btn(ui, "git", "Clone", ButtonKind::Ok).clicked() {
                        todo = Some(Todo::Clone);
                    }
                },
            );
            let name = "Git access token";
            field_row(
                ui,
                name,
                w,
                |ui| {
                    let field = TextInput::new(pat, name).hint("For private repo clones");
                    ui.add(field.secret().width(w))
                },
                |ui| {
                    if !saved {
                        if fill_btn(ui, "shield", "Save", ButtonKind::Ok).clicked() {
                            todo = Some(Todo::SavePat);
                        }
                        return;
                    }
                    if icon_btn(ui, "shield", "Save", ButtonKind::Ok).clicked() {
                        todo = Some(Todo::SavePat);
                    }
                    if fill_btn(ui, "", "Remove", ButtonKind::Danger).clicked() {
                        todo = Some(Todo::ClearPat);
                    }
                },
            );
        });
        let quiet = look(ui.ctx()).txt_4;
        CAPTION.weight(600.0).label(
            ui,
            if saved {
                "A token is saved in the OS-encrypted vault - used only to clone private repos, \
                 never sent to the agent."
            } else {
                "Optional. A GitHub/GitLab personal access token for private-repo clones. Stored \
                 in the OS-encrypted vault; never sent to the agent."
            },
            quiet,
        );

        ui.add_enabled_ui(!busy, |ui| recent_row(ui, ws, &mut todo));

        if let Some(t) = todo {
            self.run(ctx, t);
        }
        if let Some(out) = self.browser.as_mut().and_then(|f| f.show(ui, ctx)) {
            self.browser = None;
            if let Outcome::Open(p) = out {
                self.open(ctx, &p);
            }
        }
    }
}

/// The folder in use (`.ws-current`): its icon, name and `git` badge, then the full path.
fn current_folder(ui: &mut Ui, ws: &Value) {
    let l = look(ui.ctx());
    let repo = b(ws, "isGit");
    surface(ui, &l.folder, &l.folder.rest, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(8.0, 5.0);
        ui.horizontal(|ui| {
            icon(ui, Folder::of(ws));
            let badge_w = if repo { 48.0 } else { 0.0 };
            let room = (ui.available_width() - badge_w).max(40.0);
            ui.scope(|ui| {
                ui.set_max_width(room);
                ROW_LARGE.weight(600.0).line_label(ui, s(ws, "name"), l.txt);
            });
            if repo {
                badge(ui, "git", Tone::Green);
            }
        });
        // `word-break: break-all`.
        let width = ui.available_width();
        let mut path = CODE_SMALL.job(ui.ctx(), s(ws, "current"), l.txt_4, width);
        path.wrap.break_anywhere = true;
        ui.add(egui::Label::new(path));
    });
}

/// The recent folders (`.ws-recent`): a chip per folder (tip: its path) and its remove button, two
/// rows high, then it scrolls.
fn recent_row(ui: &mut Ui, ws: &Value, todo: &mut Option<Todo>) {
    let recent = arr(ws, "recent");
    if recent.is_empty() {
        return;
    }
    ScrollArea::vertical()
        .id_salt("ws-recent")
        .max_height(66.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for r in recent {
                    let (p, name) = (s(r, "path"), s(r, "name"));
                    match recent_chip(ui, Folder::of(r), name, p) {
                        Some(Press::Open) => *todo = Some(Todo::Open(p.to_owned())),
                        Some(Press::Forget) => *todo = Some(Todo::Forget(p.to_owned())),
                        None => {}
                    }
                }
            });
        });
}

/// What was pressed on a [`recent_chip`].
#[derive(Clone, Copy)]
enum Press {
    Open,
    Forget,
}

/// `.ws-recent-item`: the folder and its remove button in one bordered box.
fn recent_chip(ui: &mut Ui, kind: Folder, name: &str, path: &str) -> Option<Press> {
    const ICON: f32 = 12.0;
    /// `.ws-recent-rm`: a 10px glyph, 7px at the sides and its line.
    const REMOVE_W: f32 = 25.0;
    let l = look(ui.ctx());
    let part = &l.recent;
    let g = LABEL.one_line(ui.ctx(), name, Color32::PLACEHOLDER, 180.0);
    let open_w = 10.0 + ICON + 6.0 + g.size().x + 4.0;
    let size = vec2((open_w + REMOVE_W + 2.0).ceil(), g.size().y + 12.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let inner = rect.shrink(1.0);
    let split = inner.right() - REMOVE_W;
    let id = ui.scope_id().with(("recent", path));
    let on = ui.is_enabled();
    let open = ui.interact(inner.with_max_x(split), id, Sense::click());
    open.widget_info(|| WidgetInfo::labeled(Role::Button, on, name));
    let away = ui.interact(inner.with_min_x(split), id.with("remove"), Sense::click());
    let label = format!("Remove {name} from recents");
    away.widget_info(|| WidgetInfo::labeled(Role::Button, on, &label));
    // One chip in two halves.
    lucid_ui_kit::clip::report_tight(ui.ctx(), rect, 0.0);
    if ui.is_rect_visible(rect) {
        let near = open.hovered() || away.hovered();
        let face = if near { &part.hover } else { &part.rest };
        face.paint(ui.painter(), rect);
        let (left, right) = (
            CornerRadius {
                ne: 0,
                se: 0,
                ..7.into()
            },
            CornerRadius {
                nw: 0,
                sw: 0,
                ..7.into()
            },
        );
        let ring = Stroke::new(2.0, l.accent_2);
        for (r, corners, fill) in [(&open, left, l.bg_3), (&away, right, l.red_dim)] {
            if r.hovered() {
                ui.painter().rect_filled(r.rect, corners, fill);
            }
            if r.has_focus() {
                let kind = StrokeKind::Inside;
                ui.painter().rect_stroke(r.rect, corners, ring, kind);
            }
        }
        let line = Rect::from_min_max(pos2(split, inner.top()), pos2(split + 1.0, inner.bottom()));
        ui.painter().rect_filled(line, 0.0, l.line);
        let mid = rect.center().y;
        let at = Rect::from_center_size(
            pos2(inner.left() + 9.0 + ICON / 2.0, mid),
            Vec2::splat(ICON),
        );
        paint_icon(ui.painter(), at, kind.glyph(), l.txt_3);
        let ink = if open.hovered() { l.txt } else { l.txt_2 };
        let at = pos2(at.right() + 6.0, mid - g.size().y / 2.0);
        ui.painter().galley_with_override_text_color(at, g, ink);
        let ink = if away.hovered() { l.red } else { l.txt_4 };
        let at = Rect::from_center_size(away.rect.center() + vec2(0.5, 0.0), Vec2::splat(10.0));
        paint_icon(ui.painter(), at, "close", ink);
    }
    let hand = CursorIcon::PointingHand;
    if tooltip(open.on_hover_cursor(hand), path).clicked() {
        return Some(Press::Open);
    }
    let away = tooltip(away.on_hover_cursor(hand), "Remove from recents");
    clicked_once(&away).then_some(Press::Forget)
}

impl Workspace {
    /// Acts on a click once the reply value is no longer borrowed.
    fn run(&mut self, ctx: &AreaCtx<'_>, todo: Todo) {
        match todo {
            Todo::Open(p) => self.open(ctx, &p),
            Todo::OpenTyped => {
                let p = self.path.trim().to_owned();
                if !p.is_empty() {
                    self.open(ctx, &p);
                }
            }
            Todo::Browse => {
                self.dialog = Some(ctx.file_dialog(FileDialog::PickFolder {
                    title: "Choose or create a workspace folder".to_owned(),
                    default_path: None,
                    button_label: "Open this folder".to_owned(),
                }));
            }
            Todo::Clone if !self.clone_url.trim().is_empty() => {
                if !may_move(ctx) {
                    return;
                }
                ctx.toast(
                    ToastOpts::new("Cloning…", "Fetching the repo - this can take a moment.")
                        .timeout(2500.0),
                );
                let url = self.clone_url.trim();
                let pat = match self.pat.trim() {
                    "" => self.session_pat.as_str(),
                    p => p,
                };
                let body = if pat.is_empty() {
                    json!({ "url": url })
                } else {
                    // The general token: the engine sends it to the public hosts only (ADR-0846).
                    json!({ "url": url, "pat": pat, "patSaved": true })
                };
                self.act = Act::Clone;
                self.call.send(ctx, post("/api/workspace/clone", &body));
            }
            Todo::Clone => {}
            Todo::SavePat if self.pat.trim().is_empty() => ctx.toast(
                ToastOpts::new(
                    "Enter a token",
                    "Paste a GitHub/GitLab personal access token first.",
                )
                .tone(ToastTone::Warn)
                .timeout(3000.0),
            ),
            // `saveGitPat` through the engine vault's UI route (`desktop/vault_routes.ts:117`).
            Todo::SavePat => {
                self.vault_save = true;
                self.pat.trim().clone_into(&mut self.pending_pat);
                let body = json!({ "ref": GIT_PAT, "kind": "apikey", "value": self.pending_pat, "label": "Git personal access token" });
                self.vault_call.send(ctx, post("/api/vault/put", &body));
            }
            Todo::ClearPat => {
                self.vault_save = false;
                self.vault_call
                    .send(ctx, post("/api/vault/delete", &json!({ "ref": GIT_PAT })));
            }
            Todo::Forget(p) => {
                self.act = Act::Forget;
                self.call.send(
                    ctx,
                    post("/api/workspace/recent-remove", &json!({ "path": p })),
                );
            }
        }
    }
}

/// A click this frame, acted on once the reply value is no longer borrowed.
enum Todo {
    Open(String),
    OpenTyped,
    Browse,
    Clone,
    Forget(String),
    SavePat,
    ClearPat,
}

/// The vault ref of the host-agnostic git token (ADR-0216, `desktop/git_url.ts:81`).
const GIT_PAT: &str = "git_pat";
