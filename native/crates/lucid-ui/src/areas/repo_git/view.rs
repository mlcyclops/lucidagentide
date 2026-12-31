// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the workspace bar (`renderWorkspaceBar`, `.ws-bar`), the session list and its search draw
//! (`sessRow`, `sessSkeleton`, `.sess`, `.sess-find` in `styles.css`).

use std::collections::HashMap;

use egui::text::LayoutJob;
use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Key, Label, Layout, Margin, Modifiers, Rect,
    Response, RichText, Role, Sense, Stroke, StrokeKind, TextFormat, TextStyle, Ui, Vec2,
    WidgetInfo, pos2, vec2,
};
use lucid_api::sessions::Lanes;
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::{clipboard_menu, field_id, tooltip};

use super::archive::Unread;
use super::glyph::{self, Glyph};

use super::search::{Found, mark_spans};
use super::sessions::{Closed, Listing, SessionRow};
use crate::areas::settings::form::clicked_once;
use crate::session_switch::{BadgeTone, LiveBadge};
use crate::shell::signals;

/// `renderSessionList`'s empty line.
const EMPTY: &str = "No sessions yet - send a prompt to start one. They persist here across runs.";
/// `renderSessions`' line when the list never loaded.
const ERROR: &str = "Couldn't load history - the GUI server looks out of date. Relaunch it (launcher, then G), or restart bun run desktop:web.";
/// Placeholder cards while the list first loads.
const SKELETONS: usize = 5;
/// Gap between rows.
const ROW_GAP: f32 = 8.0;

/// What the area knows about the list.
#[derive(Debug, Clone, Copy)]
pub(super) enum State<'a> {
    Loading,
    Failed,
    Ready {
        list: &'a Listing,
        /// The highlighted session.
        active: Option<&'a str>,
        names: &'a HashMap<String, String>,
        now_ms: f64,
    },
    Found {
        found: &'a Found,
        query: &'a str,
        names: &'a HashMap<String, String>,
        now_ms: f64,
    },
    SearchFailed,
}

/// What the workspace bar shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WsBar {
    /// The engine has not answered and nothing is cached.
    Loading,
    /// The workspace could not be read.
    Hidden,
    Ready {
        name: String,
        /// Where Main works and where its commits go, only for a hosted repo.
        repo: Option<(String, String)>,
    },
}

/// The pill naming the workspace; true when pressed.
pub(super) fn workspace_bar(ui: &mut Ui, palette: &Palette, bar: &WsBar) -> bool {
    if *bar == WsBar::Hidden {
        return false;
    }
    let second = matches!(bar, WsBar::Ready { repo: Some(_), .. });
    // `padding: 9px 11px` around a 15 px line, and the border.
    let height = if second { 53.0 } else { 35.0 };
    let size = vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let label = match bar {
        WsBar::Ready {
            name,
            repo: Some((left, push)),
        } => format!("Workspace: {name}, {left} \u{2192} {push}"),
        WsBar::Ready { name, .. } => format!("Workspace: {name}"),
        _ => "loading workspace\u{2026}".to_owned(),
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));

    let hot = response.hovered() || response.has_focus();
    let (fill, line) = if hot {
        ("bg-3", "line-strong")
    } else {
        ("bg-2", "line")
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(9),
        color(palette, fill, ui),
        Stroke::new(1.0, color(palette, line, ui)),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(11.0, 9.0));
    let top = inner.top() + 8.5;
    let square = |x: f32, y: f32, size: f32| {
        egui::Rect::from_min_size(pos2(x, y - size / 2.0), vec2(size, size))
    };
    let accent = color(palette, "accent-2", ui);
    let txt = color(palette, "txt-2", ui);
    let dim = color(palette, "txt-3", ui);
    let font = FontId::proportional(12.5);
    let text_x = inner.left() + 22.0;
    if let WsBar::Ready { name, repo } = bar {
        let icon = if repo.is_some() {
            Glyph::Git
        } else {
            Glyph::Folder
        };
        glyph::paint(painter, square(inner.left(), top, 14.0), icon, accent);
        glyph::paint(
            painter,
            square(inner.right() - 12.0, top, 12.0),
            Glyph::Sliders,
            accent.gamma_multiply(0.5),
        );
        let room = inner.right() - 20.0 - text_x;
        let bold = TypeStyle::new(12.5).weight(600.0);
        let galley = bold.one_line(ui.ctx(), name, txt, room);
        painter.galley(pos2(text_x, top - galley.size().y / 2.0), galley, txt);
        if let Some((left, push)) = repo {
            let y = inner.bottom() - 7.0;
            let small = FontId::proportional(11.0);
            let room = inner.right() - text_x;
            // The left part keeps at most half when both do not fit.
            let push_w = glyph::one_line(ui, push, small.clone(), dim, f32::INFINITY)
                .size()
                .x;
            let left = glyph::one_line(
                ui,
                left,
                small.clone(),
                dim,
                (room - push_w - 20.0).max(room * 0.5 - 10.0),
            );
            let left_w = left.size().x;
            painter.galley(pos2(text_x, y - left.size().y / 2.0), left, dim);
            let x = text_x + left_w + 5.0;
            glyph::paint(
                painter,
                square(x, y, 10.0),
                Glyph::ArrowRight,
                color(palette, "green", ui),
            );
            let x = x + 15.0;
            let push = glyph::one_line(ui, push, small, dim, inner.right() - x);
            painter.galley(pos2(x, y - push.size().y / 2.0), push, dim);
        }
    } else {
        // No spinner: the sidebar is always on screen, and it would repaint the whole window for
        // as long as the engine takes to start.
        glyph::paint(painter, square(inner.left(), top, 14.0), Glyph::Folder, dim);
        let galley = glyph::one_line(ui, &label, font, dim, inner.right() - text_x);
        painter.galley(pos2(text_x, top - galley.size().y / 2.0), galley, dim);
    }
    tooltip(response, "Workspace \u{b7} click to change").clicked()
}

/// The search box and the Agents toggle above the list.
#[derive(Debug)]
pub(super) struct Bar<'a> {
    pub(super) text: &'a mut String,
    /// Whether agent sessions are shown.
    pub(super) spokes: Lanes,
    /// How many are not.
    pub(super) hidden: u64,
}

/// What the user pressed.
#[derive(Debug)]
pub(super) enum Act {
    Open(String),
    New,
    /// The search box's content changed.
    Typed,
    ToggleSpokes,
    Archive(String),
    Restore(String),
    Delete(String),
    ToggleIngest,
    ToggleArchived,
    ClearIngest,
    /// The History button, at this rect.
    History(Rect),
    /// The auto-archive rule button, at this rect.
    ArchiveRule(Rect),
}

/// The two groups under the chats.
#[derive(Debug, Clone, Copy)]
pub(super) struct Groups<'a> {
    pub(super) ingest_open: bool,
    pub(super) archived_open: bool,
    /// The Archived group's rows; `None` while they load.
    pub(super) archived: Option<&'a Result<Listing, Unread>>,
}

const ARCHIVED_LOADING: &str = "Loading archived sessions\u{2026}";
const ARCHIVED_EMPTY: &str = "Nothing archived yet.";
const ARCHIVED_ERROR: &str =
    "Couldn't load archived sessions. Close and open the group to try again.";
/// Side of a row's action button, the gap between two and their inset in the card.
const ACTION: f32 = 24.0;
const ACTION_GAP: f32 = 6.0;
const ACTION_INSET: f32 = 6.0;
/// Height of a group's header.
const HEADER: f32 = 30.0;

const HISTORY_TIP: &str =
    "History|Export this project's sessions to one plain-text file, or import one. Works offline.";

const RULE_TIP: &str =
    "Auto-archive|Archive sessions you have not touched for a while, automatically or right now.";
const SEARCH_NAME: &str = "Search sessions by title or by what was said";
const SEARCH_ERROR: &str =
    "Search did not answer. The engine may be restarting; try again in a moment.";
/// Side of the search glyph and of the Agents button.
const TOGGLE: f32 = 28.0;

pub(super) fn draw(
    ui: &mut Ui,
    palette: &Palette,
    bar: Bar<'_>,
    state: State<'_>,
    groups: Groups<'_>,
) -> Option<Act> {
    let mut act = side_head(ui, palette);
    ui.add_space(ROW_GAP);
    if let Some(found) = find_bar(ui, palette, bar) {
        act = Some(found);
    }
    ui.add_space(ROW_GAP);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = ROW_GAP;
            match state {
                State::Loading => skeleton(ui, palette),
                State::Failed => {
                    ui.add(Label::new(RichText::new(ERROR).weak()).wrap());
                }
                State::Ready {
                    list,
                    active,
                    names,
                    now_ms,
                } => {
                    let style = RowStyle {
                        active,
                        query: "",
                        names,
                        now_ms,
                    };
                    let bare = list.rows.is_empty() && list.ingest.is_empty();
                    if bare {
                        note(ui, EMPTY);
                    }
                    rows(ui, palette, &list.rows, style, &mut act);
                    let style = RowStyle {
                        active: None,
                        ..style
                    };
                    ingest_group(ui, palette, list, groups, style, &mut act);
                    // Archiving the last chat must not hide the group that restores it.
                    if !bare || list.archived > 0 {
                        archived_group(ui, palette, list.archived, groups, style, &mut act);
                    }
                }
                State::SearchFailed => note(ui, SEARCH_ERROR),
                State::Found {
                    found,
                    query,
                    names,
                    now_ms,
                } => {
                    let hidden = match found.listing.hidden_spokes {
                        0 => String::new(),
                        n => format!(" {n} more in agent sessions; turn on Agents to see them."),
                    };
                    let shown = u64::try_from(found.listing.rows.len()).unwrap_or(u64::MAX);
                    if shown == 0 {
                        note(ui, &format!("No sessions match \"{query}\".{hidden}"));
                        return;
                    }
                    let total = found.total;
                    let count = match total {
                        1 if shown == 1 => "1 match".to_owned(),
                        _ if total == shown => format!("{total} matches"),
                        _ => format!("Newest {shown} of {total} matches"),
                    };
                    line(ui, RichText::new(count).small().weak());
                    let style = RowStyle {
                        active: None,
                        query,
                        names,
                        now_ms,
                    };
                    rows(ui, palette, &found.listing.rows, style, &mut act);
                    let narrow = if total > shown {
                        "Add a word to narrow it."
                    } else {
                        ""
                    };
                    let tail = format!("{narrow}{hidden}");
                    if !tail.is_empty() {
                        note(ui, tail.trim_start());
                    }
                }
            }
        });
    act
}

fn rows(
    ui: &mut Ui,
    palette: &Palette,
    rows: &[SessionRow],
    style: RowStyle<'_>,
    act: &mut Option<Act>,
) {
    for row in rows {
        if let Some(pressed) = session_row(ui, palette, row, style) {
            *act = Some(pressed);
        }
    }
}

fn ingest_group(
    ui: &mut Ui,
    palette: &Palette,
    list: &Listing,
    groups: Groups<'_>,
    style: RowStyle<'_>,
    act: &mut Option<Act>,
) {
    let open = groups.ingest_open;
    let count = list.ingest.len();
    if count == 0 {
        return;
    }
    let header = Header {
        label: "Knowledge Graph Ingest",
        count: u64::try_from(count).unwrap_or(u64::MAX),
        open,
        tip: "Throwaway model-extraction sessions from imports + AI learning. Grouped so they don't clutter your chats.",
    };
    let size = vec2(ui.available_width(), HEADER);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            let tip = format!(
                "Clear ingest sessions|Delete all {count} throwaway extraction sessions from disk. Your chats and knowledge graph are untouched."
            );
            let at = ui.allocate_exact_size(Vec2::splat(ACTION), Sense::hover()).0;
            let id = ui.scope_id().with("clear-ingest");
            if action_button(ui, palette, at, id, RowIcon::Trash, "Clear ingest sessions", &tip) {
                *act = Some(Act::ClearIngest);
            }
            if group_header(ui, palette, header) {
                *act = Some(Act::ToggleIngest);
            }
    });
    if open {
        ui.indent("ingest-rows", |ui| {
            rows(ui, palette, &list.ingest, style, act);
        });
    }
}

fn archived_group(
    ui: &mut Ui,
    palette: &Palette,
    count: u64,
    groups: Groups<'_>,
    style: RowStyle<'_>,
    act: &mut Option<Act>,
) {
    let header = Header {
        label: "Archived",
        count,
        open: groups.archived_open,
        tip: "Archived sessions|Moved out of the way so the list and startup stay fast. Nothing is deleted; search finds them and opening one restores it.",
    };
    let size = vec2(ui.available_width(), HEADER);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        let at = ui
            .allocate_exact_size(Vec2::splat(ACTION), Sense::hover())
            .0;
        let id = ui.scope_id().with("archive-rule");
        if action_button(ui, palette, at, id, RowIcon::Rule, "Auto-archive", RULE_TIP) {
            *act = Some(Act::ArchiveRule(at));
        }
        if group_header(ui, palette, header) {
            *act = Some(Act::ToggleArchived);
        }
    });
    if !groups.archived_open {
        return;
    }
    ui.indent("archived-rows", |ui| match groups.archived {
        None => note(ui, ARCHIVED_LOADING),
        Some(Err(Unread)) => note(ui, ARCHIVED_ERROR),
        Some(Ok(list)) if list.rows.is_empty() => note(ui, ARCHIVED_EMPTY),
        Some(Ok(list)) => rows(ui, palette, &list.rows, style, act),
    });
}

/// The fold line of a group.
#[derive(Debug, Clone, Copy)]
struct Header<'a> {
    label: &'a str,
    count: u64,
    open: bool,
    tip: &'a str,
}

/// Chevron, name and count, filling the width. True when pressed.
fn group_header(ui: &mut Ui, palette: &Palette, header: Header<'_>) -> bool {
    let Header {
        label,
        count,
        open,
        tip,
    } = header;
    let size = vec2(ui.available_width(), HEADER);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let name = format!("{label} ({count})");
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, &name));
    let dim = color(palette, "txt-2", ui);
    if response.hovered() {
        let fill = color(palette, "bg-2", ui);
        ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
    }
    if response.has_focus() {
        let stroke = Stroke::new(1.0, color(palette, "accent", ui));
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(7), stroke, StrokeKind::Inside);
    }
    let c = rect.left_center() + vec2(12.0, 0.0);
    let tip_at = if open {
        [vec2(-4.0, -2.0), vec2(0.0, 2.5), vec2(4.0, -2.0)]
    } else {
        [vec2(-2.0, -4.0), vec2(2.5, 0.0), vec2(-2.0, 4.0)]
    };
    ui.painter().add(egui::Shape::line(
        tip_at.map(|d| c + d).to_vec(),
        Stroke::new(1.4, dim),
    ));
    let font = TextStyle::Body.resolve(ui.style());
    let text = ui.painter().layout_no_wrap(label.to_owned(), font, dim);
    let at = rect.left_center() + vec2(24.0, -text.size().y / 2.0);
    ui.painter().with_clip_rect(rect).galley(at, text, dim);
    ui.painter().text(
        rect.right_center() - vec2(8.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        count,
        TextStyle::Small.resolve(ui.style()),
        color(palette, "txt-3", ui),
    );
    let clicked = response.clicked();
    tooltip(response, tip);
    clicked
}

#[derive(Debug, Clone, Copy)]
enum RowIcon {
    Archive,
    Restore,
    Trash,
    Rule,
}

/// A painted icon button at `rect` (the UI fonts have no such glyphs).
fn action_button(
    ui: &mut Ui,
    palette: &Palette,
    rect: Rect,
    id: egui::Id,
    glyph: RowIcon,
    name: &str,
    tip: &str,
) -> bool {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let hot = response.hovered() || response.has_focus();
    let token = match glyph {
        _ if !hot => "txt-3",
        RowIcon::Trash => "red",
        RowIcon::Archive | RowIcon::Restore | RowIcon::Rule => "accent",
    };
    let tint = color(palette, token, ui);
    let painter = ui.painter();
    if hot {
        painter.rect(
            rect,
            CornerRadius::same(7),
            tint.gamma_multiply(0.16),
            if response.has_focus() {
                Stroke::new(1.0, tint)
            } else {
                Stroke::NONE
            },
            StrokeKind::Inside,
        );
    }
    let c = rect.center();
    let stroke = Stroke::new(1.3, tint);
    let line = |points: &[(f32, f32)]| {
        let points = points.iter().map(|&(x, y)| c + vec2(x, y)).collect();
        painter.add(egui::Shape::line(points, stroke));
    };
    match glyph {
        RowIcon::Archive => {
            line(&[
                (-6.0, -5.0),
                (6.0, -5.0),
                (6.0, -2.0),
                (-6.0, -2.0),
                (-6.0, -5.0),
            ]);
            line(&[(-5.0, -2.0), (-5.0, 5.5), (5.0, 5.5), (5.0, -2.0)]);
            line(&[(-2.0, 1.0), (2.0, 1.0)]);
        }
        RowIcon::Restore => {
            line(&[(-5.0, 1.0), (-5.0, 5.5), (5.0, 5.5), (5.0, 1.0)]);
            line(&[(0.0, 2.0), (0.0, -5.5)]);
            line(&[(-3.5, -2.0), (0.0, -5.5), (3.5, -2.0)]);
        }
        // The download glyph: an arrow into a tray.
        RowIcon::Rule => {
            let square = Rect::from_center_size(c, Vec2::splat(13.0));
            glyph::paint(painter, square, Glyph::Sliders, tint);
        }
        RowIcon::Trash => {
            line(&[(-6.0, -3.5), (6.0, -3.5)]);
            line(&[(-2.0, -3.5), (-2.0, -6.0), (2.0, -6.0), (2.0, -3.5)]);
            line(&[(-4.5, -3.5), (-3.5, 6.0), (3.5, 6.0), (4.5, -3.5)]);
        }
    }
    // An archived or restored row leaves, and the next one moves under the pointer.
    let clicked = clicked_once(&response);
    tooltip(response, tip);
    clicked
}

/// A wrapped quiet paragraph (`.side-empty`).
fn note(ui: &mut Ui, text: &str) {
    let ink = look(ui.ctx()).txt_4;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 14))
        .show(ui, |ui| TypeStyle::new(12.0).line(1.6).label(ui, text, ink));
}

/// `.side-head`: the title with the new, history and collapse buttons. Returns what was pressed.
fn side_head(ui: &mut Ui, palette: &Palette) -> Option<Act> {
    let mut act = None;
    ui.horizontal(|ui| {
        let ink = palette.color("txt-3").unwrap_or(Color32::GRAY);
        let head = RichText::new("SESSIONS").size(11.0).color(ink);
        // `.side-head { padding: 13px 14px 8px }`, of which the sidebar has 8.
        ui.add_space(6.0);
        ui.label(head.extra_letter_spacing(1.4));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.add_space(6.0);
            let small = |icon, tip| IconButton::new(icon, tip).kind(IconButtonKind::Small);
            if ui.add(small("expand", "Collapse panel")).clicked() {
                signals::collapse_sidebar(ui.ctx());
            }
            let history = ui.add(small("download", HISTORY_TIP));
            // The tip's title is one word; the button's name says what it does.
            ui.ctx().accesskit_node_builder(history.id, |n| {
                n.set_label("Export or import session history");
            });
            if history.clicked() {
                act = Some(Act::History(history.rect));
            }
            if ui.add(small("plus", "New session")).clicked() {
                act = Some(Act::New);
            }
        });
    });
    act
}

/// The search box (Esc clears it) and the Agents toggle.
fn find_bar(ui: &mut Ui, palette: &Palette, bar: Bar<'_>) -> Option<Act> {
    let Bar {
        text,
        spokes,
        hidden,
    } = bar;
    let mut act = None;
    ui.horizontal(|ui| {
        // `.sess-find`: `gap: 6px; padding: 0 12px`, of which the sidebar has 8.
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(4.0);
        let w = ui.available_width() - TOGGLE - 6.0 - 4.0;
        let field = search_field(ui, text, w);
        // egui drops focus on Escape before this runs.
        if (field.has_focus() || field.lost_focus())
            && !text.is_empty()
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            text.clear();
            field.request_focus();
            act = Some(Act::Typed);
        } else if field.changed() {
            act = Some(Act::Typed);
        }
        if agents_toggle(ui, palette, spokes, hidden).clicked() {
            act = Some(Act::ToggleSpokes);
        }
    });
    act
}

/// `.sess-search`: a 29 px box with a 13 px magnifier; smaller than the kit's `.cfg-search`.
fn search_field(ui: &mut Ui, text: &mut String, width: f32) -> Response {
    let l = look(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, 29.0), Sense::hover());
    let slot = ui.painter().add(egui::Shape::Noop);
    let icon = egui::Rect::from_center_size(
        pos2(rect.left() + 9.0 + 6.5, rect.center().y),
        Vec2::splat(13.0),
    );
    paint_icon(ui.painter(), icon, "search", l.txt_3);
    let style = TypeStyle::new(12.0);
    let hint = style.job(ui.ctx(), "Search sessions", l.txt_4, f32::INFINITY);
    let inner = egui::Rect::from_min_max(
        pos2(icon.right() + 6.0, rect.top()),
        pos2(rect.right() - 9.0, rect.bottom()),
    );
    let edit = egui::TextEdit::singleline(text)
        .id(field_id(ui, SEARCH_NAME))
        .frame(egui::Frame::NONE)
        .font(FontId::proportional(12.0))
        .text_color(l.txt)
        .hint_text(hint)
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(inner.width());
    // A child of its own: `Ui::put` would move the row's cursor back into the box.
    let mut field = ui
        .new_child(egui::UiBuilder::new().max_rect(inner))
        .add_sized(inner.size(), edit);
    clipboard_menu(&mut field, text);
    ui.ctx()
        .accesskit_node_builder(field.id, |n| n.set_label(SEARCH_NAME));
    let focused = field.has_focus();
    let edge = if focused { l.accent_2 } else { l.line };
    let mut shapes = vec![egui::Shape::rect_filled(rect, 8, l.bg_1)];
    if focused {
        let ring = Stroke::new(2.0, l.accent_2.gamma_multiply(0.18));
        shapes.push(egui::Shape::rect_stroke(rect, 8, ring, StrokeKind::Outside));
    }
    let line = Stroke::new(1.0, edge);
    shapes.push(egui::Shape::rect_stroke(rect, 8, line, StrokeKind::Inside));
    ui.painter().set(slot, egui::Shape::Vec(shapes));
    field
}

/// The share glyph, with the count of hidden agent sessions on its corner.
fn agents_toggle(ui: &mut Ui, palette: &Palette, spokes: Lanes, hidden: u64) -> Response {
    let on = spokes == Lanes::WithLanes;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(TOGGLE), Sense::click());
    let badge = (!on && hidden > 0).then(|| hidden.to_string());
    let tint = color(palette, if on { "green" } else { "txt-3" }, ui);
    let line = color(palette, "line", ui);
    let border = if response.has_focus() {
        color(palette, "accent", ui)
    } else if on {
        tint.gamma_multiply(0.4)
    } else {
        line
    };
    let fill = if response.hovered() {
        color(palette, "bg-2", ui)
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let glyph = egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0));
    paint_icon(painter, glyph, "share", tint);
    if let Some(n) = &badge {
        let text = painter.layout_no_wrap(
            n.clone(),
            FontId::proportional(9.5),
            color(palette, "txt-2", ui),
        );
        let size = vec2((text.size().x + 8.0).max(15.0), 15.0);
        let pill = Rect::from_center_size(rect.right_top() + vec2(-4.0, 3.0), size);
        painter.rect(
            pill,
            CornerRadius::same(8),
            color(palette, "bg-3", ui),
            Stroke::new(1.0, line),
            StrokeKind::Inside,
        );
        let at = pill.center() - text.size() / 2.0;
        painter.galley(at, text, tint);
    }
    let action = if on {
        "Hide agent sessions"
    } else {
        "Show agent sessions"
    };
    let name = badge.map_or_else(|| action.to_owned(), |n| format!("{action} ({n} hidden)"));
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &name));
    let tip = if on {
        "Agents shown|Sessions your fleet agents ran are listed. Click to hide them.".to_owned()
    } else {
        let (s, are) = if hidden == 1 {
            ("", "is")
        } else {
            ("s", "are")
        };
        format!(
            "Agents hidden|{hidden} session{s} your fleet agents ran {are} hidden. Click to show them."
        )
    };
    tooltip(response, &tip)
}

/// `text` with the query's terms marked, cut after `rows` lines.
fn marked(
    text: &str,
    query: &str,
    format: &TextFormat,
    mark: &TextFormat,
    rows: usize,
    width: f32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    let mut last = 0;
    for span in mark_spans(text, query) {
        job.append(&text[last..span.start], 0.0, format.clone());
        last = span.end;
        job.append(&text[span], 0.0, mark.clone());
    }
    job.append(&text[last..], 0.0, format.clone());
    job
}

pub(super) fn color(palette: &Palette, token: &str, ui: &Ui) -> Color32 {
    palette
        .color(token)
        .unwrap_or_else(|| ui.visuals().text_color())
}

fn card(fill: Color32, stroke: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(11, 9))
}

fn skeleton(ui: &mut Ui, palette: &Palette) {
    let bar = color(palette, "bg-3", ui);
    for i in 0..SKELETONS {
        let card = card(color(palette, "bg-1", ui), Color32::TRANSPARENT).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            for (share, height) in [(0.7, 13.0), (0.4, 11.0)] {
                let size = vec2(ui.available_width() * share, height);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(4), bar);
            }
        });
        card.response.widget_info(|| {
            WidgetInfo::labeled(Role::Label, true, format!("Loading session {}", i + 1))
        });
    }
}

/// A line that never wraps; the row's tooltip carries the full text.
fn line(ui: &mut Ui, text: impl Into<egui::WidgetText>) {
    ui.add(Label::new(text).truncate().selectable(false));
}

/// What every row of one list shares.
#[derive(Debug, Clone, Copy)]
struct RowStyle<'a> {
    /// The highlighted session.
    active: Option<&'a str>,
    /// The search whose terms the rows mark; empty marks nothing.
    query: &'a str,
    names: &'a HashMap<String, String>,
    now_ms: f64,
}

/// What a row says, shared by its card and its tooltip.
struct RowText<'a> {
    active: bool,
    badge: Option<LiveBadge>,
    model: &'a str,
    details: String,
}

/// The lines of a row's card.
fn row_body(
    ui: &mut Ui,
    palette: &Palette,
    row: &SessionRow,
    query: &str,
    said: &RowText<'_>,
    taken: f32,
) {
    let RowText {
        active,
        ref badge,
        model,
        ref details,
    } = *said;
    let dim = color(palette, "txt-3", ui);
    ui.set_width(ui.available_width());
    ui.spacing_mut().item_spacing = Vec2::new(0.0, 3.0);
    let title_color = color(palette, if active { "txt" } else { "txt-2" }, ui);
    let amber = color(palette, "amber", ui);
    let marked_color = color(palette, "txt", ui);
    let mark = |mut format: TextFormat| {
        format.color = marked_color;
        format.background = amber.gamma_multiply(0.28);
        format
    };
    ui.scope(|ui| {
        // The title ends before the row's buttons.
        let width = ui.available_width() - taken;
        ui.set_max_width(width);
        if query.is_empty() {
            line(ui, RichText::new(&row.title).strong().color(title_color));
        } else {
            let font = TextStyle::Body.resolve(ui.style());
            let title = TextFormat::simple(font, title_color);
            line(
                ui,
                marked(&row.title, query, &title, &mark(title.clone()), 1, width),
            );
        }
    });
    let font = TextStyle::Small.resolve(ui.style());
    let mut meta = LayoutJob::default();
    meta.append(
        model,
        0.0,
        TextFormat::simple(font.clone(), color(palette, "cyan", ui)),
    );
    meta.append(
        &format!(" \u{b7} {details}"),
        0.0,
        TextFormat::simple(font, dim),
    );
    line(ui, meta);
    if let Some(badge) = badge {
        let tone = match badge.tone {
            BadgeTone::Work => "cyan",
            BadgeTone::Ask => "red",
            BadgeTone::Ready => "amber",
            BadgeTone::Done => "green",
            BadgeTone::Dim => "txt-3",
        };
        let tone = color(palette, tone, ui);
        line(ui, RichText::new(&badge.text).small().strong().color(tone));
    } else if let Some(agent) = row.agent_line() {
        line(ui, RichText::new(agent).small().strong().color(dim));
    }
    if row.archived {
        let text = "archived \u{b7} opening it restores it";
        line(ui, RichText::new(text).small().color(dim));
    }
    if row.imported {
        line(
            ui,
            RichText::new("imported \u{b7} untrusted")
                .small()
                .strong()
                .color(amber),
        );
    }
    if let Some(why) = row.why_closed() {
        ui.add(Label::new(RichText::new(why).small().strong().color(amber)).wrap());
    }
    if let Some(snippet) = &row.snippet {
        let font = TextStyle::Small.resolve(ui.style());
        let text = TextFormat::simple(font, dim);
        let width = ui.available_width();
        let job = marked(snippet, query, &text, &mark(text.clone()), 2, width);
        ui.add(Label::new(job).selectable(false));
    }
}

/// The row's buttons, right to left: Delete, then Archive or Restore.
fn row_actions(row: &SessionRow) -> [Option<RowIcon>; 2] {
    // A file that cannot be read may be whole: no button removes or moves it.
    if row.closed == Some(Closed::Unreadable) {
        return [None, None];
    }
    // A live session cannot move.
    let shelve = match (row.badge(), row.archived) {
        (Some(_), _) => None,
        (None, true) => Some(RowIcon::Restore),
        (None, false) => Some(RowIcon::Archive),
    };
    [Some(RowIcon::Trash), shelve]
}

/// A row button's name, tip and what pressing it asks.
type RowButton = (&'static str, &'static str, fn(String) -> Act);

/// `None` for the header glyphs.
fn row_button(glyph: RowIcon) -> Option<RowButton> {
    match glyph {
        RowIcon::Archive => Some((
            "Archive session",
            "Archive|Moves it to the Archived group. Nothing is deleted: search still finds it, and opening it brings it back.",
            Act::Archive,
        )),
        RowIcon::Restore => Some((
            "Restore session",
            "Restore|Back to the sessions list. Opening it does the same.",
            Act::Restore,
        )),
        RowIcon::Trash => Some(("Delete session", "Delete session", Act::Delete)),
        RowIcon::Rule => None,
    }
}

fn session_row(
    ui: &mut Ui,
    palette: &Palette,
    row: &SessionRow,
    style: RowStyle<'_>,
) -> Option<Act> {
    let RowStyle {
        active,
        query,
        names,
        now_ms,
    } = style;
    // A row that cannot be opened is never the chat in hand.
    let active = active == Some(&row.id) && row.why_closed().is_none();
    let accent = color(palette, "accent", ui);
    let (fill, stroke) = if active {
        (color(palette, "bg-2", ui), accent.gamma_multiply(0.6))
    } else {
        (Color32::TRANSPARENT, color(palette, "line-soft", ui))
    };
    let said = RowText {
        active,
        badge: row.badge(),
        model: row.model_label(names),
        details: row.details(now_ms),
    };

    let id = ui.scope_id().with(("session", &row.id));
    let ids = [id.with("delete"), id.with("shelve")];
    // Buttons show on the row the pointer or the keyboard is on.
    let shown = ui
        .ctx()
        .read_response(id)
        .is_some_and(|r| ui.rect_contains_pointer(r.rect))
        || ui.memory(|m| [id, ids[0], ids[1]].into_iter().any(|i| m.has_focus(i)));
    let actions = if shown {
        row_actions(row)
    } else {
        [None, None]
    };
    let taken = actions
        .iter()
        .flatten()
        .fold(0.0, |w, _| w + ACTION + ACTION_GAP);

    let frame = card(fill, stroke).show(ui, |ui| row_body(ui, palette, row, query, &said, taken));

    let rect = frame.response.rect;
    if active {
        let mut bar = rect.shrink2(vec2(0.0, 8.0));
        bar.set_width(2.5);
        ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
    }
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            true,
            active,
            format!("Session: {}", row.title),
        )
    });
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(1.0, accent),
            StrokeKind::Inside,
        );
    }
    let mut act = response.clicked().then(|| Act::Open(row.id.clone()));
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.set_max_width(320.0);
            ui.label(RichText::new(&row.title).strong());
            let live = said
                .badge
                .as_ref()
                .map_or_else(String::new, |b| format!(" \u{b7} {}", b.text));
            ui.label(format!("{} \u{b7} {}{live}", said.model, said.details));
        });
    // After the row, so a press on a button is not a press on the row.
    let mut right = rect.right() - ACTION_INSET;
    for (glyph, id) in actions.into_iter().zip(ids) {
        let Some(glyph) = glyph else { continue };
        let at = Rect::from_min_size(
            egui::pos2(right - ACTION, rect.top() + ACTION_INSET),
            Vec2::splat(ACTION),
        );
        right -= ACTION + ACTION_GAP;
        let Some((name, tip, pressed)) = row_button(glyph) else {
            continue;
        };
        if action_button(ui, palette, at, id, glyph, name, tip) {
            act = Some(pressed(row.id.clone()));
        }
    }
    act
}
