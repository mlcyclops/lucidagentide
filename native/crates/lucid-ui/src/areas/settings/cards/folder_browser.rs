// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The in-app folder browser (`openFolderBrowser` in `desktop/renderer/app.ts`), shown when no
//! native folder dialog can open. `GET /api/fs/list?path=` (`desktop/fs_browse.ts` `listDir`) does
//! the listing: it starts at home, hides dotfolders, sorts, marks git repos, names the parent
//! (none at a filesystem top or a managed `WorkspaceRoots` root) and confines managed installs.
//! Also the `folder` / `git` icon the Workspace card shares.

use egui::{
    Align, CursorIcon, Id, Layout, Modal, Rect, Response, Role, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::form::skeleton;
use lucid_ui_kit::parts::{Button, ButtonKind, IconButton, Tone, badge, keyed};
use lucid_ui_kit::type_scale::{CODE_SMALL, PANEL_TITLE, ROW, ROW_LARGE, SMALL};
use serde_json::Value;

use super::super::fetch::{Call, arr, b, s};
use super::super::form::{icon_btn, rule};
use super::super::security::net_monitor::encode;
use super::workspace::data;
use crate::areas::{AreaCtx, EngineCall};

/// Which icon a folder gets.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Folder {
    /// An ordinary folder.
    Plain,
    /// A git repository.
    Repo,
}

impl Folder {
    /// From the `isGit` of a listing entry, a recent folder or the workspace.
    pub(super) fn of(v: &Value) -> Self {
        if b(v, "isGit") {
            Self::Repo
        } else {
            Self::Plain
        }
    }

    /// Its `icons.ts` name.
    pub(super) fn glyph(self) -> &'static str {
        match self {
            Self::Repo => "git",
            Self::Plain => "folder",
        }
    }
}

/// A standalone icon, named for screen readers.
pub(super) fn icon(ui: &mut Ui, kind: Folder) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
    let name = match kind {
        Folder::Repo => "git repository",
        Folder::Plain => "folder",
    };
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, name));
    paint_icon(ui.painter(), rect, kind.glyph(), look(ui.ctx()).accent_2);
    resp
}

/// `.fb-item`: a folder's icon and its one-line name, with a `git` badge on repos.
fn folder_row(ui: &mut Ui, kind: Folder, name: &str) -> Response {
    const PAD: f32 = 10.0;
    const ICON: f32 = 14.0;
    let l = look(ui.ctx());
    let repo = kind == Folder::Repo;
    let size = vec2(ui.available_width(), ROW_LARGE.line_px() + 16.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let on = resp.enabled();
    resp.widget_info(|| {
        let label = if repo {
            format!("{name}, git")
        } else {
            name.to_owned()
        };
        WidgetInfo::labeled(Role::Button, on, label)
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let lit = resp.hovered() || resp.has_focus();
    if lit {
        ui.painter().rect_filled(rect, 9.0, l.bg_2);
    }
    if resp.has_focus() {
        let ring = Stroke::new(2.0, l.accent_2);
        ui.painter()
            .rect_stroke(rect, 9.0, ring, StrokeKind::Inside);
    }
    let mid = rect.center().y;
    let at = pos2(rect.left() + PAD + ICON / 2.0, mid);
    let at = Rect::from_center_size(at, Vec2::splat(ICON));
    let ink = if resp.hovered() { l.accent_2 } else { l.txt_3 };
    paint_icon(ui.painter(), at, kind.glyph(), ink);
    let left = at.right() + 9.0;
    let mut right = rect.right() - PAD;
    if repo {
        let area = rect.with_min_x(left).with_max_x(right);
        let layout = Layout::right_to_left(Align::Center);
        let mut trail = ui.new_child(UiBuilder::new().max_rect(area).layout(layout));
        right = badge(&mut trail, "git", Tone::Green).rect.left() - 9.0;
    }
    let ink = if lit { l.txt } else { l.txt_2 };
    let g = ROW_LARGE.one_line(ui.ctx(), name, ink, (right - left).max(10.0));
    ui.painter()
        .galley(pos2(left, mid - g.size().y / 2.0), g, ink);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// What the user did with the browser.
pub(super) enum Outcome {
    /// Confirmed this folder.
    Open(String),
    /// Cancel, the close button, Esc or a press outside.
    Close,
}

/// The open dialog: the listing shown and the one being read.
#[derive(Debug)]
pub(super) struct FolderBrowser {
    call: Call,
    /// The last good `FsList`; null before the first one.
    listing: Value,
    /// The last read failed.
    failed: bool,
}

/// The browser's modal layer.
const MODAL_ID: &str = "lucid-folder-browser";

/// `.fb-empty`: a quiet line in the middle of the list.
fn quiet(ui: &mut Ui, text: &str) {
    ui.add_space(28.0);
    ui.vertical_centered(|ui| ROW.line_label(ui, text, look(ui.ctx()).txt_4));
}

impl FolderBrowser {
    /// Opens at the engine's default folder (home, or the first managed root).
    pub(super) fn new(ctx: &AreaCtx<'_>) -> Self {
        let mut it = Self {
            call: Call::default(),
            listing: Value::Null,
            failed: false,
        };
        it.read(ctx, "");
        it
    }

    fn read(&mut self, ctx: &AreaCtx<'_>, path: &str) {
        let route = if path.is_empty() {
            "/api/fs/list".to_owned()
        } else {
            format!("/api/fs/list?path={}", encode(path))
        };
        self.call.send(ctx, EngineCall::get(route));
    }

    /// Draws the dialog; `Some` once the user is done with it.
    pub(super) fn show(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Option<Outcome> {
        if let Some(r) = self.call.poll() {
            match r {
                Ok(v) if !s(data(&v), "path").is_empty() => {
                    self.listing = data(&v).clone();
                    self.failed = false;
                }
                _ => self.failed = true,
            }
        }
        let screen = ui.ctx().content_rect().size();
        let mut go: Option<String> = None;
        let mut out = None;
        let resp = Modal::new(Id::unique(MODAL_ID)).show(ui.ctx(), |ui| {
            ui.set_width((screen.x - 64.0).min(560.0));
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let d = &self.listing;
            let cur = s(d, "path");
            ui.horizontal(|ui| {
                icon(ui, Folder::Plain);
                let ink = look(ui.ctx()).txt;
                PANEL_TITLE.line_label(ui, "Choose or create a workspace folder", ink);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(IconButton::new("close", "Close")).clicked() {
                        out = Some(Outcome::Close);
                    }
                });
            });
            ui.horizontal(|ui| {
                let parent = s(d, "parent");
                ui.add_enabled_ui(!parent.is_empty(), |ui| {
                    if icon_btn(ui, "expand", "Up", ButtonKind::Default).clicked() {
                        go = Some(parent.to_owned());
                    }
                });
                if icon_btn(ui, "folder", "Home", ButtonKind::Default).clicked() {
                    go = Some(s(d, "home").to_owned());
                }
                let ink = look(ui.ctx()).txt_3;
                CODE_SMALL.line_label(ui, cur, ink);
            });
            rule(ui);
            let height = (screen.y - 280.0).clamp(120.0, 360.0);
            ScrollArea::vertical()
                .id_salt(("fb-list", cur))
                .auto_shrink([false, false])
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if self.failed {
                        quiet(ui, "Couldn't read that folder.");
                    } else if d.is_null() {
                        skeleton(ui, "Reading the folder");
                    } else if arr(d, "dirs").is_empty() {
                        quiet(ui, "No subfolders here.");
                    } else {
                        for x in arr(d, "dirs") {
                            let row =
                                |ui: &mut Ui| folder_row(ui, Folder::of(x), s(x, "name")).clicked();
                            if keyed(ui, s(x, "path"), row) {
                                go = Some(s(x, "path").to_owned());
                            }
                        }
                    }
                    lucid_ui_kit::clip::report_tight(ui.ctx(), ui.min_rect(), 2.0);
                });
            rule(ui);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!cur.is_empty(), |ui| {
                        if icon_btn(ui, "check", "Open this folder", ButtonKind::Ok).clicked() {
                            out = Some(Outcome::Open(cur.to_owned()));
                        }
                    });
                    if ui.add(Button::new("Cancel")).clicked() {
                        out = Some(Outcome::Close);
                    }
                    if !cur.is_empty() {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let name = cur.rsplit(['/', '\\']).find(|p| !p.is_empty());
                            let l = look(ui.ctx());
                            let hint = format!("Open {}", name.unwrap_or(cur));
                            SMALL.line_label(ui, &hint, l.txt_3);
                            if b(d, "isGit") {
                                badge(ui, "git", Tone::Green);
                            }
                        });
                    }
                });
            });
        });
        if let Some(p) = go.filter(|p| !p.is_empty()) {
            self.read(ctx, &p);
        }
        if out.is_none() && resp.should_close() {
            // Esc closes this dialog only, not Settings under it.
            ui.ctx()
                .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            out = Some(Outcome::Close);
        }
        out
    }
}
