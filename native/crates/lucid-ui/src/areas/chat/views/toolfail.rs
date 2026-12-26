// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The failed-tool badge (`toolfailGroupHtml`): a red toolbox badge with the count; a click opens
//! the "Tool Call Actions" list (tool, reason, the attempted command, the full error). Never styled
//! as a security block.

use egui::{CursorIcon, Id, Rect, Role, ScrollArea, Sense, Shape, Ui, Vec2, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::thread::{Open, boxed};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, MICRO, NOTE, TypeStyle};
use lucid_ui_kit::widgets::tooltip;

use super::super::toolfail::{GroupState, TOOL_CALL_ACTIONS, ToolFailEntry, group_tooltip};
use super::common::{caps, flip, is_open, named, text_width};

/// `.tf-count`: 10.5px bold mono, one line high.
const COUNT: TypeStyle = MICRO.weight(700.0).line(1.0).spacing(0.0).mono();
/// `.tf-title`.
const TITLE: TypeStyle = MICRO.weight(600.0).spacing(0.5).upper();

/// Draws the badge and, when open, the list. `id` must be unique to the group.
#[expect(
    clippy::many_single_char_names,
    reason = "one box drawn top to bottom; x, w, p, g and l are its own names"
)]
pub fn toolfail_ui(ui: &mut Ui, id: Id, entries: &[ToolFailEntry]) {
    const ICON: f32 = 15.0;
    let l = look(ui.ctx());
    let open = is_open(ui, id, Open::No);
    let state = if open == Open::Yes {
        GroupState::Open
    } else {
        GroupState::Collapsed
    };
    let n = entries.len();
    let part = &l.fail_badge;
    let m = part.margin();
    let count = COUNT.one_line(ui.ctx(), &n.to_string(), l.red_txt_2, 80.0);
    let pill = count.size() + vec2(12.0, 4.0);
    let size = vec2(
        m.leftf() + ICON + part.gap + pill.x + m.rightf(),
        part.outer_height(pill.y.max(ICON)),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let r = ui.interact(rect, id, Sense::click());
    named(&r, Role::Button, TOOL_CALL_ACTIONS);
    ui.ctx()
        .accesskit_node_builder(id, |b| b.set_expanded(open == Open::Yes));
    let face = if r.has_focus() {
        &part.focus
    } else if r.hovered() {
        &part.hover
    } else {
        &part.rest
    };
    let p = ui.painter();
    face.paint(p, rect);
    let mid = rect.center().y;
    let x = rect.left() + m.leftf();
    let at = Rect::from_center_size(pos2(x + ICON / 2.0, mid), Vec2::splat(ICON));
    paint_icon(p, at, "toolbox", l.red);
    let at = Rect::from_min_size(pos2(x + ICON + part.gap, mid - pill.y / 2.0), pill);
    p.rect_filled(at, 8.0, l.red_dim);
    p.galley(at.min + vec2(6.0, 2.0), count, l.red_txt_2);
    let r = tooltip(
        r.on_hover_cursor(CursorIcon::PointingHand),
        &format!("{TOOL_CALL_ACTIONS}|{}", group_tooltip(n, state)),
    );
    if r.clicked() {
        flip(ui, id, open);
    }
    if open == Open::No {
        return;
    }
    ui.add_space(6.0);
    let room = ui.available_width().min(680.0);
    ui.scope(|ui| {
        ui.set_max_width(room);
        let mut frame = l.ask_dock.clone();
        frame.rest.radius = 9.0;
        frame.pad = lucid_ui_kit::look::MarginPx {
            top: 8.0,
            right: 11.0,
            bottom: 8.0,
            left: 11.0,
        };
        boxed(ui, &frame, Some(l.red), |ui| {
            list_ui(ui, id, TOOL_CALL_ACTIONS, entries);
        });
    });
}

/// The failed calls under `title`, a hairline between them. `id` must be unique to the list.
pub(super) fn list_ui(ui: &mut Ui, id: Id, title: &str, entries: &[ToolFailEntry]) {
    let l = look(ui.ctx());
    caps(ui, TITLE, title, l.txt_3);
    ui.add_space(2.0);
    for (i, e) in entries.iter().enumerate() {
        let rule = ui.painter().add(Shape::Noop);
        let top = ui.cursor().min;
        if i > 0 {
            ui.add_space(1.0);
        }
        row(ui, id.with(i), e);
        if i > 0 {
            let line = Rect::from_min_size(top, vec2(ui.min_rect().width(), 1.0));
            ui.painter()
                .set(rule, Shape::rect_filled(line, 0.0, l.line_soft));
        }
    }
}

/// The width [`list_ui`] wants for the reasons and commands of `entries`; a long error wraps.
pub(super) fn list_width(ui: &Ui, entries: &[ToolFailEntry]) -> f32 {
    entries
        .iter()
        .map(|e| {
            let tool = text_width(ui, NOTE.weight(700.0), &e.tool);
            let head = 12.0 + 7.0 + tool + 7.0 + text_width(ui, NOTE, &e.reason);
            e.command_line()
                .map_or(head, |cmd| head.max(text_width(ui, LABEL.mono(), &cmd)))
        })
        .fold(0.0, f32::max)
        .ceil()
}

/// `.tf-row`: the tool and why, the command, the error in full.
fn row(ui: &mut Ui, id: Id, e: &ToolFailEntry) {
    const ICON: f32 = 12.0;
    let l = look(ui.ctx());
    ui.add_space(7.0);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = (ui.available_width() - ICON - 7.0).max(40.0);
    job.append(&e.tool, 0.0, NOTE.weight(700.0).format(ui.ctx(), l.txt_2));
    job.append(&e.reason, 7.0, NOTE.format(ui.ctx(), l.txt_3));
    let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    let size = vec2(ICON + 7.0 + g.size().x, g.size().y);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    named(&r, Role::Label, &format!("{} \u{b7} {}", e.tool, e.reason));
    let at = Rect::from_center_size(
        rect.min + vec2(ICON / 2.0, NOTE.line_px() / 2.0),
        Vec2::splat(ICON),
    );
    paint_icon(ui.painter(), at, "close", l.red);
    ui.painter()
        .galley(rect.min + vec2(ICON + 7.0, 0.0), g, l.txt_3);
    if let Some(cmd) = e.command_line() {
        ui.add_space(5.0);
        LABEL.mono().label(ui, &cmd, l.cyan);
    }
    if let Some(detail) = e.shown_detail() {
        ui.add_space(5.0);
        ScrollArea::vertical()
            .id_salt(id)
            .max_height(180.0)
            .min_scrolled_height(0.0)
            .show(ui, |ui| {
                CAPTION.line(1.5).mono().label(ui, detail, l.txt_3);
            });
    }
    ui.add_space(7.0);
}
