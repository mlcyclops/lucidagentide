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
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{button, text_field_hint, tooltip};

use super::glyph::{self, Glyph};

use super::search::{Found, mark_spans};
use super::sessions::{Listing, SessionRow};
use crate::session_switch::{BadgeTone, LiveBadge};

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
    let height = if second { 56.0 } else { 38.0 };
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
    let top = inner.top() + 10.0;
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
            dim,
        );
        let room = inner.right() - 20.0 - text_x;
        let galley = glyph::one_line(ui, name, font, txt, room);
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
        let spin = square(inner.left(), top, 12.0);
        egui::Spinner::new().color(dim).paint_at(ui, spin);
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
}

const SEARCH_NAME: &str = "Search sessions by title or by what was said";
const SEARCH_ERROR: &str =
    "Search did not answer. The engine may be restarting; try again in a moment.";
/// Side of the search glyph and of the Agents button.
const GLYPH: f32 = 14.0;
const TOGGLE: f32 = 28.0;

pub(super) fn draw(ui: &mut Ui, palette: &Palette, bar: Bar<'_>, state: State<'_>) -> Option<Act> {
    let mut act = None;
    ui.horizontal(|ui| {
        ui.heading("Sessions");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, "New session").clicked() {
                act = Some(Act::New);
            }
        });
    });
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
                State::Ready { list, .. } if list.rows.is_empty() => {
                    ui.add(Label::new(RichText::new(EMPTY).weak()).wrap());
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
                    for row in &list.rows {
                        if session_row(ui, palette, row, style) {
                            act = Some(Act::Open(row.id.clone()));
                        }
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
                    for row in &found.listing.rows {
                        if session_row(ui, palette, row, style) {
                            act = Some(Act::Open(row.id.clone()));
                        }
                    }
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

/// A wrapped quiet paragraph (`.side-empty`).
fn note(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).weak()).wrap());
}

/// The search box (Esc clears it) and the Agents toggle.
fn find_bar(ui: &mut Ui, palette: &Palette, bar: Bar<'_>) -> Option<Act> {
    let Bar {
        text,
        spokes,
        hidden,
    } = bar;
    let mut act = None;
    let dim = color(palette, "txt-3", ui);
    ui.horizontal(|ui| {
        let (glyph, _) = ui.allocate_exact_size(vec2(GLYPH, TOGGLE), Sense::hover());
        let lens = glyph.center() - vec2(1.5, 1.5);
        let stroke = Stroke::new(1.4, dim);
        ui.painter().circle_stroke(lens, 4.5, stroke);
        ui.painter()
            .line_segment([lens + vec2(3.3, 3.3), lens + vec2(6.5, 6.5)], stroke);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if agents_toggle(ui, palette, spokes, hidden).clicked() {
                act = Some(Act::ToggleSpokes);
            }
            ui.spacing_mut().text_edit_width = ui.available_width();
            let field = text_field_hint(ui, text, SEARCH_NAME, "Search sessions");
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
        });
    });
    act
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
        CornerRadius::same(7),
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let stroke = Stroke::new(1.4, tint);
    let c = rect.center();
    let [left, top, bottom] = [vec2(-4.5, 0.0), vec2(4.0, -5.0), vec2(4.0, 5.0)].map(|d| c + d);
    for node in [left, top, bottom] {
        painter.circle_stroke(node, 2.2, stroke);
    }
    for end in [top, bottom] {
        let along = (end - left).normalized() * 2.2;
        painter.line_segment([left + along, end - along], stroke);
    }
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
fn row_body(ui: &mut Ui, palette: &Palette, row: &SessionRow, query: &str, said: &RowText<'_>) {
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
    if query.is_empty() {
        line(ui, RichText::new(&row.title).strong().color(title_color));
    } else {
        let font = TextStyle::Body.resolve(ui.style());
        let title = TextFormat::simple(font, title_color);
        let width = ui.available_width();
        line(
            ui,
            marked(&row.title, query, &title, &mark(title.clone()), 1, width),
        );
    }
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
        let token = match badge.tone {
            BadgeTone::Work => "cyan",
            BadgeTone::Ask => "red",
            BadgeTone::Ready => "amber",
            BadgeTone::Done => "green",
            BadgeTone::Dim => "txt-3",
        };
        let tone = color(palette, token, ui);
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
    if let Some(snippet) = &row.snippet {
        let font = TextStyle::Small.resolve(ui.style());
        let text = TextFormat::simple(font, dim);
        let width = ui.available_width();
        let job = marked(snippet, query, &text, &mark(text.clone()), 2, width);
        ui.add(Label::new(job).selectable(false));
    }
}

fn session_row(ui: &mut Ui, palette: &Palette, row: &SessionRow, style: RowStyle<'_>) -> bool {
    let RowStyle {
        active,
        query,
        names,
        now_ms,
    } = style;
    let active = active == Some(&row.id);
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

    let frame = card(fill, stroke).show(ui, |ui| row_body(ui, palette, row, query, &said));

    let rect = frame.response.rect;
    if active {
        let mut bar = rect.shrink2(vec2(0.0, 8.0));
        bar.set_width(2.5);
        ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
    }
    let response = ui.interact(
        rect,
        ui.scope_id().with(("session", &row.id)),
        Sense::click(),
    );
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
    let clicked = response.clicked();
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
    clicked
}
