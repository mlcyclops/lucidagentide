// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing: the header, the list pane over the detail pane (`#meetings`, styles.css).
//! Meeting text is room audio: it is painted as plain text only.

use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Key, Layout, Rect, Response, Role, ScrollArea,
    Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{
    Button, ButtonKind, IconButton, IconButtonKind, NoteTone, TextInput, note,
};
use lucid_ui_kit::type_scale::{self as ts, TypeStyle};
use lucid_ui_kit::widgets::tooltip;

use super::{DEBOUNCE, List, Meetings, NO_ANSWER, resize};
use crate::areas::{AreaCtx, AreaId};
use crate::meetings::{
    DETAIL_LOCKED_NOTE, DETAIL_UNKNOWN_NOTE, DetailPane, DetailTodo, INSTALL_NOTE, ListPane,
    MeetingContent, NO_NOTES_NOTE, PAIR_NOTE, PICK_NOTE, PairedList, RowCard, TodoStatus,
    UpcomingCard,
};

/// `.meet-body` takes at most this share of the panel.
const LIST_SHARE: f32 = 0.52;
const TITLE_TIP: &str = "Meetings|Notes, decisions and open action items from your Lucid Meeting Hub. Nothing is stored in the IDE: the Hub's encrypted vault stays the single source of truth, and marking an action item done updates the Hub itself.";

/// What a press in the panes asked for.
enum Asked {
    Select(String),
    Mark(String),
    Pair,
}

fn color(ctx: &AreaCtx<'_>, token: &str) -> Color32 {
    ctx.palette().color(token).unwrap_or(Color32::GRAY)
}

pub(super) fn panel(ui: &mut Ui, ctx: &AreaCtx<'_>, m: &mut Meetings, now: f64) {
    let all = ui.max_rect();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    head(ui, ctx, m, now);
    let line = Stroke::new(1.0, color(ctx, "line-soft"));
    let mut asked = None;
    if ctx.engine().is_running() {
        let top = ui.cursor().top();
        let room = (all.bottom() - top) * LIST_SHARE;
        ScrollArea::vertical()
            .id_salt("meet-list")
            .max_height(room.max(80.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                padded(ui, |ui| list(ui, ctx, m, &mut asked));
            });
        let y = ui.cursor().top();
        ui.painter().hline(all.x_range(), y + 0.5, line);
        ui.add_space(1.0);
        ScrollArea::vertical()
            .id_salt("meet-detail")
            .auto_shrink(false)
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                padded(ui, |ui| detail(ui, ctx, m, &mut asked));
            });
    } else {
        padded(ui, |ui| {
            note(ui, NoteTone::Plain, "info", "The engine is not running.");
        });
    }
    resize::handle(ui, ctx.prefs(), AreaId::Meetings, all);
    let egui = ui.ctx().clone();
    match asked {
        Some(Asked::Select(file)) => m.select(&egui, ctx, file, now),
        Some(Asked::Mark(id)) => m.mark(&egui, ctx, &id, now),
        Some(Asked::Pair) => m.pair(&egui, ctx, now),
        None => {}
    }
}

/// `padding: 10px 12px`.
fn padded(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// `.set-head`: the title and scope label, then search, Refresh and Close.
fn head(ui: &mut Ui, ctx: &AreaCtx<'_>, m: &mut Meetings, now: f64) {
    const HIGH: f32 = 43.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HIGH), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, color(ctx, "line-soft")),
    );
    let y = rect.center().y;
    paint_icon(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 24.5, y), vec2(17.0, 17.0)),
        "calendar",
        color(ctx, "accent-2"),
    );
    let egui = ui.ctx().clone();
    let title = ts::PANEL_TITLE.one_line(&egui, "Meetings", color(ctx, "txt"), 200.0);
    let title_at = pos2(rect.left() + 42.0, y - title.size().y / 2.0);
    let mut used = title_at.x + title.size().x;
    let title_rect = Rect::from_min_size(title_at, title.size());
    ui.painter().galley(title_at, title, color(ctx, "txt"));
    let title_resp = ui.interact(title_rect, ui.scope_id().with("title"), Sense::hover());
    title_resp.widget_info(|| WidgetInfo::labeled(Role::Heading, true, "Meetings"));
    tooltip(title_resp, TITLE_TIP);

    // The tools keep their room; the scope label ellipsizes before the search gets under 76px.
    let tools = 30.0 + 30.0 + 76.0 + 3.0 * 6.0 + 16.0;
    let scope = m.scope();
    if !scope.is_empty() {
        let max = (rect.right() - tools - used - 9.0).max(0.0);
        let style = ts::CAPTION.weight(600.0).spacing(0.44).upper();
        let galley = style.one_line(&egui, &scope, color(ctx, "txt-3"), max);
        let at = pos2(used + 9.0, y - galley.size().y / 2.0);
        used = at.x + galley.size().x;
        let area = Rect::from_min_size(at, galley.size());
        ui.painter().galley(at, galley, color(ctx, "txt-3"));
        let r = ui.interact(area, ui.scope_id().with("scope"), Sense::hover());
        r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &scope));
        tooltip(r, &scope);
    }

    let tools_rect = Rect::from_min_max(
        pos2(used + 8.0, rect.top()),
        pos2(rect.right() - 16.0, rect.bottom() - 1.0),
    );
    let builder = UiBuilder::new()
        .max_rect(tools_rect)
        .layout(Layout::right_to_left(Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if ui.add(IconButton::new("close", "Close Meetings")).clicked() {
            ctx.open(AreaId::Chat);
        }
        let refresh = IconButton::new(
            "refresh",
            "Refresh|Re-read the Hub. The panel never polls on a timer.",
        )
        .kind(IconButtonKind::Boxed);
        if ui.add(refresh).clicked() && ctx.engine().is_running() {
            let egui = ui.ctx().clone();
            m.read_list(&egui, ctx, now);
            m.read_detail(&egui, ctx, now);
        }
        let width = ui.available_width().min(210.0);
        let search = ui.add(
            TextInput::new(&mut m.query, "Search meetings")
                .hint("Search")
                .width(width),
        );
        if search.changed() {
            m.search_due = Some(now + DEBOUNCE);
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(DEBOUNCE));
        }
    });
}

fn list(ui: &mut Ui, ctx: &AreaCtx<'_>, m: &mut Meetings, asked: &mut Option<Asked>) {
    if let List::Failed(why) = &m.list {
        note(ui, NoteTone::Warn, "info", why);
        return;
    }
    let Some(pane) = &m.pane else {
        empty(ui, ctx, "Reading your meetings\u{2026}");
        return;
    };
    let url = match &m.list {
        List::Read(v) => v.dashboard_url.as_deref(),
        _ => None,
    };
    match pane {
        ListPane::Refused(why) => {
            note(ui, NoteTone::Plain, "info", why);
        }
        ListPane::NotInstalled => {
            note(ui, NoteTone::Plain, "info", INSTALL_NOTE);
        }
        ListPane::Unpaired => {
            note(ui, NoteTone::Plain, "info", PAIR_NOTE);
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let field = ui.add(
                    TextInput::new(&mut m.code, "Six-digit pairing code")
                        .hint("000000")
                        .mono()
                        .width(104.0),
                );
                if field.changed() {
                    m.code.retain(|c| c.is_ascii_digit());
                    m.code.truncate(6);
                }
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let waiting = m.pair_call.since.is_some() || m.store_call.since.is_some();
                let pair = ui.add_enabled(!waiting, Button::new("Pair").kind(ButtonKind::Ok));
                if pair.clicked() || entered {
                    *asked = Some(Asked::Pair);
                }
                if let Some(url) = url {
                    hub_link(
                        ui,
                        ctx,
                        url,
                        "Open the Hub",
                        "Open the Meeting Hub dashboard to mint a pairing code",
                    );
                }
            });
        }
        ListPane::Paired(list) => paired(ui, ctx, list, url, asked),
    }
}

fn hub_link(ui: &mut Ui, ctx: &AreaCtx<'_>, url: &str, label: &str, tip: &str) {
    if ui.add(Button::new(label).tip(tip)).clicked() && ctx.open_external(url).is_err() {
        ctx.toast(lucid_ui_kit::widgets::ToastOpts::new(
            "The link did not open",
            "The Hub's address is not one the app opens.",
        ));
    }
}

fn paired(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    list: &PairedList,
    url: Option<&str>,
    asked: &mut Option<Asked>,
) {
    for text in &list.notices {
        note(ui, NoteTone::Plain, "info", text);
        ui.add_space(6.0);
    }
    if let Some(event) = &list.upcoming {
        ui.add_space(2.0);
        upcoming(ui, ctx, event, url);
    }
    ui.add_space(8.0);
    for card in &list.rows {
        if row(ui, ctx, card).clicked() {
            *asked = Some(Asked::Select(card.filename.clone()));
        }
        ui.add_space(2.0);
    }
    if let Some(text) = &list.empty {
        empty(ui, ctx, text);
    }
    if let Some(text) = &list.more {
        ui.add_space(8.0);
        ts::CAPTION.label(ui, text, color(ctx, "txt-3"));
    }
}

/// `.meet-empty`.
fn empty(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    ui.add_space(10.0);
    ts::SMALL.label(ui, text, color(ctx, "txt-3"));
    ui.add_space(10.0);
}

fn upcoming(ui: &mut Ui, ctx: &AreaCtx<'_>, event: &UpcomingCard, url: Option<&str>) {
    Frame::new()
        .fill(color(ctx, "bg-2"))
        .stroke(Stroke::new(1.0, color(ctx, "line-soft")))
        .corner_radius(9)
        .inner_margin(egui::Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 5.0;
            let dim = color(ctx, "txt-3");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (at, _) = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                paint_icon(ui.painter(), at, "clock", dim);
                ts::MICRO
                    .spacing(0.6)
                    .upper()
                    .line_label(ui, "Coming up", dim);
            });
            ts::NOTE
                .weight(600.0)
                .line_label(ui, &event.subject, color(ctx, "txt"));
            if let Some(when) = &event.when {
                chips(ui, ctx, &[(None, when)]);
            }
            if let Some(url) = url {
                hub_link(
                    ui,
                    ctx,
                    url,
                    "Brief me in the Hub",
                    "Open the Meeting Hub window for the full pre-meeting brief",
                );
            }
        });
}

/// `.meet-chip`s on a line that wraps between chips; each stays whole.
fn chips(ui: &mut Ui, ctx: &AreaCtx<'_>, items: &[(Option<&str>, &str)]) {
    let room = ui.available_width();
    let (places, height) = chip_layout(ui, ctx, items, room);
    let (rect, _) = ui.allocate_exact_size(vec2(room, height), Sense::hover());
    paint_chips(ui, ctx, rect.min, places);
}

struct Chip<'a> {
    at: egui::Vec2,
    size: egui::Vec2,
    icon: Option<&'a str>,
    text: std::sync::Arc<egui::Galley>,
}

fn chip_layout<'a>(
    ui: &Ui,
    ctx: &AreaCtx<'_>,
    items: &[(Option<&'a str>, &str)],
    room: f32,
) -> (Vec<Chip<'a>>, f32) {
    let ink = color(ctx, "txt-3");
    let (mut x, mut y, mut high) = (0.0_f32, 0.0_f32, 0.0_f32);
    let mut out = Vec::with_capacity(items.len());
    for &(icon, label) in items {
        let lead = icon.map_or(0.0, |_| 13.0);
        let text = ts::MICRO.one_line(ui.ctx(), label, ink, (room - 10.0 - lead).max(0.0));
        let size = vec2(text.size().x + 10.0 + lead, text.size().y + 2.0);
        if x > 0.0 && x + size.x > room {
            x = 0.0;
            y += high + 5.0;
        }
        high = high.max(size.y);
        out.push(Chip {
            at: vec2(x, y),
            size,
            icon,
            text,
        });
        x += size.x + 5.0;
    }
    (out, y + high)
}

fn paint_chips(ui: &Ui, ctx: &AreaCtx<'_>, origin: egui::Pos2, chips: Vec<Chip<'_>>) {
    let ink = color(ctx, "txt-3");
    for chip in chips {
        let rect = Rect::from_min_size(origin + chip.at, chip.size);
        ui.painter().rect_filled(rect, 5, color(ctx, "bg-3"));
        let mut x = rect.left() + 5.0;
        if let Some(name) = chip.icon {
            let at = Rect::from_center_size(pos2(x + 5.0, rect.center().y), vec2(10.0, 10.0));
            paint_icon(ui.painter(), at, name, ink);
            x += 13.0;
        }
        ui.painter().galley(
            pos2(x, rect.center().y - chip.text.size().y / 2.0),
            chip.text,
            ink,
        );
    }
}

/// `.meet-row`: the title on its own line, then the chips.
fn row(ui: &mut Ui, ctx: &AreaCtx<'_>, card: &RowCard) -> Response {
    let width = ui.available_width();
    let room = width - 20.0;
    let title = ts::NOTE
        .weight(500.0)
        .one_line(ui.ctx(), &card.title, color(ctx, "txt"), room);
    let mut items: Vec<(Option<&str>, &str)> = vec![(None, &card.date), (None, &card.app)];
    items.extend(card.duration.as_deref().map(|d| (None, d)));
    items.extend(card.actions.as_deref().map(|a| (None, a)));
    if card.video {
        items.push((Some("eye"), "video"));
    }
    let (placed, chips_h) = chip_layout(ui, ctx, &items, room);
    let height = 8.0 + title.size().y + 3.0 + chips_h + 8.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, card.selected, &card.title));
    let painter = ui.painter();
    if card.selected || resp.hovered() || resp.has_focus() {
        let edge = if card.selected || resp.has_focus() {
            color(ctx, "accent")
        } else {
            color(ctx, "line-soft")
        };
        painter.rect(
            rect,
            9,
            color(ctx, "bg-2"),
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
    }
    let at = rect.min + vec2(10.0, 8.0);
    let below = at.y + title.size().y + 3.0;
    painter.galley(at, title, color(ctx, "txt"));
    paint_chips(ui, ctx, pos2(at.x, below), placed);
    tooltip(resp.on_hover_cursor(CursorIcon::PointingHand), &card.title)
}

fn detail(ui: &mut Ui, ctx: &AreaCtx<'_>, m: &Meetings, asked: &mut Option<Asked>) {
    // An unpaired Hub or a failed list read leaves nothing to pick from.
    let dim = |ui: &mut Ui, text: &str| empty(ui, ctx, text);
    match &m.shown {
        None => dim(ui, "Reading the meeting\u{2026}"),
        Some(DetailPane::Pick) => dim(ui, PICK_NOTE),
        Some(DetailPane::Error(why)) => {
            let tone = if why == NO_ANSWER {
                NoteTone::Warn
            } else {
                NoteTone::Plain
            };
            note(ui, tone, "info", why);
        }
        Some(DetailPane::Locked) => {
            note(ui, NoteTone::Plain, "info", DETAIL_LOCKED_NOTE);
        }
        Some(DetailPane::Meeting(content)) => {
            meeting(ui, ctx, content, m.mark_call.since.is_some(), asked);
        }
    }
}

fn section(ui: &mut Ui, ctx: &AreaCtx<'_>, title: &str) {
    ui.add_space(12.0);
    ts::MICRO
        .spacing(0.6)
        .upper()
        .line_label(ui, title, color(ctx, "txt-3"));
    ui.add_space(5.0);
}

fn prose() -> TypeStyle {
    ts::SMALL.line(1.6)
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off the caller has as a bool"
)]
fn meeting(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    m: &MeetingContent,
    writing: bool,
    asked: &mut Option<Asked>,
) {
    let ink = color(ctx, "txt-2");
    ts::ROW_LARGE
        .weight(600.0)
        .line_label(ui, &m.title, color(ctx, "txt"));
    ui.add_space(5.0);
    chips(ui, ctx, &[(None, &m.start), (None, &m.app)]);
    ui.add_space(9.0);
    let y = ui.cursor().top();
    ui.painter().hline(
        ui.max_rect().x_range(),
        y,
        Stroke::new(1.0, color(ctx, "line-soft")),
    );
    if let Some(summary) = &m.summary {
        section(ui, ctx, "Summary");
        prose().label(ui, summary, ink);
    }
    if !m.decisions.is_empty() {
        section(ui, ctx, "Decisions");
        for text in &m.decisions {
            let galley = prose().wrapped(ui.ctx(), text, ink, ui.available_width() - 17.0);
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
            let dot = pos2(rect.left() + 7.0, rect.top() + prose().line_px() / 2.0);
            ui.painter().circle_filled(dot, 2.0, ink);
            ui.painter().galley(rect.min + vec2(17.0, 0.0), galley, ink);
        }
    }
    if !m.todos.is_empty() {
        section(ui, ctx, "Action items");
        if m.todos_unknown {
            note(ui, NoteTone::Plain, "info", DETAIL_UNKNOWN_NOTE);
            ui.add_space(4.0);
        }
        for t in &m.todos {
            if todo(ui, ctx, t, writing).clicked()
                && let Some(id) = &t.id
            {
                *asked = Some(Asked::Mark(id.clone()));
            }
        }
    }
    if m.summary.is_none() && m.decisions.is_empty() && m.todos.is_empty() {
        empty(ui, ctx, NO_NOTES_NOTE);
    }
}

/// `.meet-todo`: only an open item with an id can be pressed.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off the caller has as a bool"
)]
fn todo(ui: &mut Ui, ctx: &AreaCtx<'_>, t: &DetailTodo, writing: bool) -> Response {
    let open = t.status == TodoStatus::Open && t.id.is_some();
    let done = !open && t.status != TodoStatus::Unknown;
    let width = ui.available_width();
    let ink = color(ctx, if done { "txt-3" } else { "txt-2" });
    let mut job = ts::SMALL
        .line(1.5)
        .job(ui.ctx(), &t.text, ink, width - 34.0);
    if done {
        for s in &mut job.sections {
            s.format.strikethrough = Stroke::new(1.0, ink);
        }
    }
    let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
    let sense = if open && !writing {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, galley.size().y + 10.0), sense);
    let status = match t.status {
        _ if open => "open",
        TodoStatus::Unknown => "status unknown",
        _ => "done",
    };
    let name = format!("{} ({status})", t.text);
    resp.widget_info(|| {
        let role = if open { Role::Button } else { Role::Label };
        WidgetInfo::labeled(role, !writing || !open, &name)
    });
    let painter = ui.painter();
    if open && !writing && (resp.hovered() || resp.has_focus()) {
        painter.rect(
            rect,
            CornerRadius::same(7),
            color(ctx, "bg-2"),
            Stroke::new(1.0, color(ctx, "line-soft")),
            StrokeKind::Inside,
        );
    }
    let mark = Rect::from_min_size(rect.min + vec2(0.0, 7.0), vec2(13.0, 13.0));
    let edge = Stroke::new(1.0, look(ui.ctx()).txt_4);
    match t.status {
        TodoStatus::Unknown => {
            let corners = [
                mark.left_top(),
                mark.right_top(),
                mark.right_bottom(),
                mark.left_bottom(),
                mark.left_top(),
            ];
            painter.extend(Shape::dashed_line(&corners, edge, 2.5, 2.0));
            let q = ts::TINY.one_line(ui.ctx(), "?", color(ctx, "txt-3"), 13.0);
            painter.galley(mark.center() - q.size() / 2.0, q, color(ctx, "txt-3"));
        }
        _ if open => {
            painter.rect_stroke(mark, 4, edge, StrokeKind::Inside);
        }
        _ => paint_icon(painter, mark.shrink(0.5), "check", color(ctx, "green")),
    }
    painter.galley(rect.min + vec2(20.0, 5.0), galley, ink);
    match t.status {
        _ if open => tooltip(
            resp.on_hover_cursor(CursorIcon::PointingHand),
            "Mark done in the Meeting Hub",
        ),
        TodoStatus::Unknown => tooltip(
            resp,
            "Status unknown|The Hub's open action items could not be read",
        ),
        _ => resp,
    }
}
