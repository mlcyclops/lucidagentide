// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the workspace bar (`renderWorkspaceBar`, `.ws-bar`) and the session list (`sessRow`,
//! `sessSkeleton`, `.sess` in `styles.css`) draw.

use std::collections::HashMap;

use egui::text::LayoutJob;
use egui::{
    Color32, CornerRadius, FontId, Frame, Label, Margin, RichText, Role, Sense, Stroke, StrokeKind,
    TextFormat, TextStyle, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::tooltip;

use super::glyph::{self, Glyph};

use super::sessions::{Listing, SessionRow};
use crate::session_switch::BadgeTone;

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
}

/// What the workspace bar shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Bar {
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
pub(super) fn workspace_bar(ui: &mut Ui, palette: &Palette, bar: &Bar) -> bool {
    if *bar == Bar::Hidden {
        return false;
    }
    let second = matches!(bar, Bar::Ready { repo: Some(_), .. });
    let height = if second { 56.0 } else { 38.0 };
    let size = vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let label = match bar {
        Bar::Ready {
            name,
            repo: Some((left, push)),
        } => format!("Workspace: {name}, {left} \u{2192} {push}"),
        Bar::Ready { name, .. } => format!("Workspace: {name}"),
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
    if let Bar::Ready { name, repo } = bar {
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

pub(super) fn draw(ui: &mut Ui, palette: &Palette, state: State<'_>) {
    ui.heading("Sessions");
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
                    for row in &list.rows {
                        session_row(ui, palette, row, active, names, now_ms);
                    }
                }
            }
        });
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

fn session_row(
    ui: &mut Ui,
    palette: &Palette,
    row: &SessionRow,
    highlighted: Option<&str>,
    names: &HashMap<String, String>,
    now_ms: f64,
) {
    let active = highlighted == Some(&row.id);
    let accent = color(palette, "accent", ui);
    let (fill, stroke) = if active {
        (color(palette, "bg-2", ui), accent.gamma_multiply(0.6))
    } else {
        (Color32::TRANSPARENT, color(palette, "line-soft", ui))
    };
    let dim = color(palette, "txt-3", ui);
    let badge = row.badge();
    let model = row.model_label(names);
    let details = row.details(now_ms);

    let frame = card(fill, stroke).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 3.0);
        let title_color = color(palette, if active { "txt" } else { "txt-2" }, ui);
        line(ui, RichText::new(&row.title).strong().color(title_color));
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
        if let Some(badge) = &badge {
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
        if row.imported {
            let amber = color(palette, "amber", ui);
            line(
                ui,
                RichText::new("imported \u{b7} untrusted")
                    .small()
                    .strong()
                    .color(amber),
            );
        }
    });

    let rect = frame.response.rect;
    if active {
        let mut bar = rect.shrink2(vec2(0.0, 8.0));
        bar.set_width(2.5);
        ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
    }
    let response = ui.interact(
        rect,
        ui.scope_id().with(("session", &row.id)),
        Sense::hover(),
    );
    response.widget_info(|| {
        WidgetInfo::selected(Role::Label, true, active, format!("Session: {}", row.title))
    });
    response.on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        ui.label(RichText::new(&row.title).strong());
        let live = badge
            .as_ref()
            .map_or_else(String::new, |b| format!(" \u{b7} {}", b.text));
        ui.label(format!("{model} \u{b7} {details}{live}"));
    });
}
