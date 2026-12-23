// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The in-app folder browser (`openFolderBrowser` in `desktop/renderer/app.ts`), shown when no
//! native folder dialog can open. `GET /api/fs/list?path=` (`desktop/fs_browse.ts` `listDir`) does
//! the listing: it starts at home, hides dotfolders, sorts, marks git repos, names the parent
//! (none at a filesystem top or a managed `WorkspaceRoots` root) and confines managed installs.
//! Also the painted `folder` / `git` icons the Workspace card shares.

use egui::{
    Align, Color32, CornerRadius, Id, Layout, Modal, Painter, Rect, Response, RichText, ScrollArea,
    Sense, Spinner, Stroke, StrokeKind, TextStyle, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::widgets::{button, icon_button, one_line_label};
use serde_json::Value;

use super::super::fetch::{Call, arr, b, s};
use super::super::security::net_monitor::encode;
use super::workspace::data;
use crate::areas::{AreaCtx, EngineCall};

/// Icon edge, points.
const ICON: f32 = 14.0;
/// Row and pill height.
const ROW_H: f32 = 28.0;
/// Inner side padding of a row or pill.
const PAD: f32 = 8.0;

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
}

/// Paints the kit's `folder` or `git` glyph (`icons_table`, a 24 unit view box) into `rect`.
fn paint_icon(painter: &Painter, rect: Rect, kind: Folder, color: Color32) {
    let k = rect.width() / 24.0;
    let p = |x: f32, y: f32| rect.min + vec2(x * k, y * k);
    let stroke = Stroke::new(1.3, color);
    if kind == Folder::Repo {
        for (x, y) in [(7.0, 6.8), (7.0, 17.2), (17.0, 7.9)] {
            painter.circle_stroke(p(x, y), 1.9 * k, stroke);
        }
        painter.line_segment([p(7.0, 8.5), p(7.0, 15.5)], stroke);
        painter.line(
            vec![p(17.0, 9.6), p(16.4, 12.6), p(13.0, 14.5), p(7.0, 14.5)],
            stroke,
        );
    } else {
        painter.line(
            [
                (4.0, 7.0),
                (5.0, 6.0),
                (8.8, 6.0),
                (10.5, 8.0),
                (19.0, 8.0),
                (20.0, 9.5),
                (20.0, 17.0),
                (19.0, 18.0),
                (5.0, 18.0),
                (4.0, 17.0),
                (4.0, 7.0),
            ]
            .into_iter()
            .map(|(x, y)| p(x, y))
            .collect(),
            stroke,
        );
    }
}

/// A standalone icon, named for screen readers.
pub(super) fn icon(ui: &mut Ui, kind: Folder) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ICON + 2.0, ICON + 2.0), Sense::hover());
    let name = match kind {
        Folder::Repo => "git repository",
        Folder::Plain => "folder",
    };
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, name));
    paint_icon(ui.painter(), rect, kind, ui.visuals().text_color());
    resp
}

/// How wide an [`icon_row`] is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    /// As wide as its name (a recent-folder pill).
    Pill,
    /// The whole width, with a `git` badge on repos (a browser row).
    Full,
}

/// A button holding a folder or git icon and a one-line name.
pub(super) fn icon_row(ui: &mut Ui, kind: Folder, name: &str, row: Row) -> Response {
    let badge = kind == Folder::Repo && row == Row::Full;
    let font = TextStyle::Body.resolve(ui.style());
    let badge_w = if badge { 32.0 } else { 0.0 };
    let chrome = 2.0 * PAD + ICON + 6.0 + badge_w;
    let limit = match row {
        Row::Full => ui.available_width(),
        Row::Pill => ui.max_rect().width() - 40.0,
    };
    let ink = ui.visuals().text_color();
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font.clone(), ink);
    job.wrap.max_width = (limit - chrome).max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let width = match row {
        Row::Full => limit,
        Row::Pill => chrome + galley.size().x,
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    let enabled = resp.enabled();
    resp.widget_info(|| {
        let label = if badge {
            format!("{name}, git")
        } else {
            name.to_owned()
        };
        WidgetInfo::labeled(egui::Role::Button, enabled, label)
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let vis = *ui.style().interact(&resp);
    let painter = ui.painter();
    if resp.hovered() || resp.has_focus() || row == Row::Pill {
        painter.rect_filled(rect, CornerRadius::same(6), vis.weak_bg_fill);
    }
    if resp.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.0),
            CornerRadius::same(6),
            ui.visuals().selection.stroke,
            StrokeKind::Inside,
        );
    }
    let icon = Rect::from_center_size(
        pos2(rect.left() + PAD + ICON / 2.0, rect.center().y),
        vec2(ICON, ICON),
    );
    paint_icon(painter, icon, kind, ink);
    let y = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(icon.right() + 6.0, y), galley, ink);
    if badge {
        painter.text(
            pos2(rect.right() - PAD, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            "git",
            font,
            ui.visuals().weak_text_color(),
        );
    }
    resp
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
                ui.strong("Choose or create a workspace folder");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "×", "Close").clicked() {
                        out = Some(Outcome::Close);
                    }
                });
            });
            ui.horizontal(|ui| {
                let parent = s(d, "parent");
                ui.add_enabled_ui(!parent.is_empty(), |ui| {
                    if button(ui, "Up").clicked() {
                        go = Some(parent.to_owned());
                    }
                });
                if button(ui, "Home").clicked() {
                    go = Some(s(d, "home").to_owned());
                }
                ui.add(egui::Label::new(RichText::new(cur).weak().monospace()).truncate());
            });
            ui.separator();
            let height = (screen.y - 280.0).clamp(120.0, 360.0);
            ScrollArea::vertical()
                .id_salt(("fb-list", cur))
                .auto_shrink([false, false])
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if self.failed {
                        one_line_label(ui, "Couldn't read that folder.");
                    } else if d.is_null() {
                        ui.horizontal(|ui| {
                            ui.add(Spinner::new());
                            one_line_label(ui, "Reading the folder");
                        });
                    } else if arr(d, "dirs").is_empty() {
                        one_line_label(ui, "No subfolders here.");
                    } else {
                        for x in arr(d, "dirs") {
                            if icon_row(ui, Folder::of(x), s(x, "name"), Row::Full).clicked() {
                                go = Some(s(x, "path").to_owned());
                            }
                        }
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!cur.is_empty(), |ui| {
                        if button(ui, "Open this folder").clicked() {
                            out = Some(Outcome::Open(cur.to_owned()));
                        }
                    });
                    if button(ui, "Cancel").clicked() {
                        out = Some(Outcome::Close);
                    }
                    if !cur.is_empty() {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let name = cur.rsplit(['/', '\\']).find(|p| !p.is_empty());
                            let badge = if b(d, "isGit") { "  git" } else { "" };
                            let hint = format!("Open {}{badge}", name.unwrap_or(cur));
                            one_line_label(ui, &hint);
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
