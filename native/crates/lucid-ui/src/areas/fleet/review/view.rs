// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Review changes dialog (`.dnr-*` in `desktop/renderer/styles.css`): head, base
//! line, the diff with its gutter, the notes side and the footer. Input is gathered into
//! [`Act`]s and applied after the frame's drawing.

use crate::areas::settings::form::clicked_once;
use egui::{
    Align, Color32, Frame, Id, Key, KeyboardShortcut, Label, Margin, Modal, Modifiers, Rect, Role,
    ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, pos2,
    vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{alpha, hairline};
use lucid_ui_kit::parts::form::Chip;
use lucid_ui_kit::parts::{Button, ButtonKind, set_face, surface};
use lucid_ui_kit::type_scale::{CAPTION, NOTE, SMALL, TypeStyle};
use lucid_ui_kit::widgets::clipboard_menu;
use lucid_ui_kit::widgets::tooltip;

use super::super::skin::{IconBtn, at, line, line_in, text_width};
use super::model::{File, NOTE_MAX_ROWS, Row, RowKind, note_location, range_label, select_in_hunk};
use super::store::Note;
use super::{NoteBox, Open, Review, Sel, commit, plural};
use crate::areas::AreaCtx;

/// `.dnr-body`: the notes beside the diff; in a window up to [`STACKED`] wide, under it.
const SIDE_W: f32 = 300.0;
const STACKED: f32 = 980.0;
/// `.dnr-row`: a line of code, its gutter and its two number columns.
const CODE: TypeStyle = TypeStyle::new(12.0).line(20.0 / 12.0).mono();
const PLUS_W: f32 = 24.0;
const NO_W: f32 = 42.0;
/// `.dnr-head` and the rule under `.dnr-base`, `.dnr-foot`.
const HEAD_H: f32 = 42.0;
const BASE_H: f32 = 30.0;
/// `.dnr-hint`, `.dnr-note-text`, `.dnr-note-loc`, `.dnr-box-h`.
const HINT_TEXT: TypeStyle = TypeStyle::new(11.5).line(1.5);
const NOTE_TEXT: TypeStyle = NOTE.line(1.45);
const PLACE: TypeStyle = TypeStyle::new(11.5).line(1.5).mono();
const NOTE_LINES: usize = 5;
const HINT: &str = "Hover a line and press + for a note, or drag from + over more lines. Shift-drag selects lines; press C to write a note on them.";

/// What the user did this frame.
#[derive(Debug, Clone, Copy)]
enum Act {
    Close,
    Reload,
    Send,
    /// The footer's Commit button: opens or closes the commit panel.
    Commit,
    SaveBox,
    CancelBox,
    /// A press on a diff row.
    Press(Press),
    /// Up (-1) or Down (1) from the gutter "+" of a row.
    Step((usize, usize, usize), i8),
    Delete(u64),
    Edit(u64),
    Goto(u64),
}

/// A press on row `at` (file, hunk, row): `shift` extends the selection, `plus` began on the
/// gutter "+", `drag` starts a drag.
#[derive(Debug, Clone, Copy)]
struct Press {
    /// The diff the press was on (`Open::shown`).
    shown: u64,
    at: (usize, usize, usize),
    shift: bool,
    plus: bool,
    drag: bool,
}

/// Draws the dialog and applies what the user did.
pub(super) fn dialog(ui: &mut Ui, ctx: &AreaCtx<'_>, rv: &mut Review) {
    let screen = ui.ctx().content_rect();
    let wide = (screen.width() * 0.96).min(1180.0);
    let tall = (screen.height() * 0.92).min(860.0);
    let mut acts = Vec::new();
    keys(ui, rv, &mut acts);
    let Some(o) = rv.open.as_ref() else { return };
    let notes = rv.notes_of(&o.lane).to_vec();
    let mut opener = None;
    let area = Modal::default_area(Id::unique("fleet-review"))
        .role(egui::accesskit::Role::Dialog)
        .accessible_name("Review changes");
    let l = look(ui.ctx());
    let modal = Modal::new(Id::unique("fleet-review"))
        .area(area)
        .frame(Frame::NONE)
        .backdrop_color(lucid_ui_kit::parts::Scrim::Dialog.color(l))
        .show(ui.ctx(), |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(wide, tall), Sense::hover());
            l.review_panel.rest.paint(ui.painter(), rect);
            let Some(o) = rv.open.as_mut() else { return };
            let room = rect.shrink(1.0);
            let band = |top: f32, h: f32| {
                Rect::from_min_size(pos2(room.left(), top), vec2(room.width(), h))
            };
            head(ui, band(room.top(), HEAD_H), o, &mut acts);
            let base = band(room.top() + HEAD_H, BASE_H);
            let words = base
                .shrink2(vec2(14.0, 0.0))
                .with_max_y(base.bottom() - 11.0);
            line_in(ui, words, SMALL, &o.base, l.txt_3).on_hover_text(&o.base);
            rule(ui, base.with_min_y(base.bottom() - 1.0));
            let foot_h = l.review_send.height() + 21.0;
            let last = band(room.bottom() - foot_h, foot_h);
            let body = Rect::from_min_max(base.left_bottom(), last.right_top());
            let (left, right) = if screen.width() > STACKED {
                let x = body.right() - SIDE_W;
                rule(
                    ui,
                    Rect::from_min_max(pos2(x, body.top()), pos2(x + 1.0, body.bottom())),
                );
                (body.with_max_x(x), body.with_min_x(x + 1.0))
            } else {
                let y = body.bottom() - (body.height() * 0.36).max(150.0);
                rule(
                    ui,
                    Rect::from_min_max(pos2(body.left(), y), pos2(body.right(), y + 1.0)),
                );
                (body.with_max_y(y), body.with_min_y(y + 1.0))
            };
            region(ui, left, "diff", |ui| diff(ui, o, &notes, &mut acts));
            region(ui, right, "side", |ui| side(ui, o, &notes, &mut acts));
            opener = Some(foot(ui, last, o, &notes, &mut acts));
        });
    if modal.backdrop_response.clicked() {
        acts.push(Act::Close);
    }
    // Drawn after the dialog, so it sits one layer above it (`popoverLayer`, ADR-0632).
    if let Some((rect, id)) = opener
        && let Some(o) = rv.open.as_mut()
        && let Some(panel) = &mut o.commit
        && !panel.show(ui.ctx(), ctx, rect, id)
    {
        o.commit = None;
    }
    for a in acts {
        apply(ui, ctx, rv, a);
    }
}

/// A line between two regions of the dialog.
fn rule(ui: &Ui, rect: Rect) {
    hairline(ui.painter(), rect, look(ui.ctx()).line);
}

/// A region of the dialog that scrolls: 12 px around what it holds.
fn region(ui: &mut Ui, rect: Rect, salt: &str, add: impl FnOnce(&mut Ui)) {
    let b = UiBuilder::new().id_salt(salt).max_rect(rect);
    let mut child = ui.new_child(b.layout(egui::Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(false)
        .show(&mut child, |ui| {
            lucid_ui_kit::clip::report_clip(ui);
            Frame::new().inner_margin(12).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                add(ui);
            });
        });
}

/// Esc, C and the gutter's Up and Down (`onKey`).
fn keys(ui: &Ui, rv: &mut Review, acts: &mut Vec<Act>) {
    let Some(o) = rv.open.as_mut() else { return };
    // The commit panel takes Esc itself, and typing in it is no shortcut here.
    if o.commit.is_some() {
        return;
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        if o.note_box.is_some() {
            acts.push(Act::CancelBox);
        } else if o.sel.take().is_none() {
            acts.push(Act::Close);
        }
        return;
    }
    let typing = ui.ctx().text_edit_focused();
    if !typing && o.sel.is_some() && o.note_box.is_none() {
        let c = ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::C) | i.consume_key(Modifiers::SHIFT, Key::C)
        });
        if c {
            rv.open_box();
        }
    }
}

/// `.dnr-head`: the title, the lane, Reload and Close.
fn head(ui: &mut Ui, rect: Rect, o: &Open, acts: &mut Vec<Act>) {
    const TITLE: TypeStyle = TypeStyle::new(15.0).weight(650.0);
    let l = look(ui.ctx());
    let row = Rect::from_min_max(rect.min + vec2(14.0, 12.0), rect.max - vec2(14.0, 4.0));
    // The dialog is named by it already.
    let title_g = TITLE.one_line(ui.ctx(), "Review changes", l.txt, row.width());
    let w = title_g.size().x;
    let from = pos2(row.left(), row.center().y - title_g.size().y / 2.0);
    ui.painter().galley(from, title_g, l.txt);
    let mut x = row.right();
    for (icon, name, tip, act) in [
        (
            "close",
            "Close the review",
            "Close|Your notes stay until you send them.",
            Act::Close,
        ),
        (
            "refresh",
            "Reload",
            "Reload|Read the agent's changes again. Your notes stay.",
            Act::Reload,
        ),
    ] {
        x -= 26.0;
        let btn = IconBtn {
            part: &l.review_icon,
            icon: (icon, 13.0),
            name,
            tip,
            ink: None,
        };
        let spot = Rect::from_min_size(pos2(x, row.top()), Vec2::splat(26.0));
        if at(ui, spot, icon, |ui| btn.show(ui)).clicked() {
            acts.push(act);
        }
        x -= 10.0;
    }
    let lane = Rect::from_min_max(
        pos2(row.left() + w + 10.0, row.top()),
        pos2(x, row.bottom()),
    );
    line_in(ui, lane, NOTE, &o.name, l.txt_3).on_hover_text(&o.name);
}

fn counts(f: &File) -> String {
    let rows = f.hunks.iter().flat_map(|h| &h.rows);
    let add = rows.clone().filter(|r| r.kind == RowKind::Add).count();
    let del = rows.filter(|r| r.kind == RowKind::Del).count();
    format!("+{add} -{del}")
}

fn diff(ui: &mut Ui, o: &mut Open, notes: &[Note], acts: &mut Vec<Act>) {
    // Taken out for the frame, so rows can update the selection while the files are read.
    let Some(review) = o.review.take() else {
        return;
    };
    let l = look(ui.ctx());
    if review.files.is_empty() {
        ui.add_space(12.0);
        let text = "This agent has not changed anything yet.";
        TypeStyle::new(13.0).label(ui, text, l.txt_3);
    }
    // Row rects of the selection's hunk, for a drag that runs over them.
    let mut sel_rows: Vec<Rect> = Vec::new();
    for (fi, f) in review.files.iter().enumerate() {
        ui.push_id(("dnr-file", fi), |ui| {
            surface(ui, &l.review_file, &l.review_file.rest, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                file_head(ui, f);
                for (hi, hunk) in f.hunks.iter().enumerate() {
                    ui.add_space(8.0);
                    let slot = ui.painter().add(Shape::Noop);
                    let out = Frame::new()
                        .outer_margin(Margin::symmetric(8, 0))
                        .inner_margin(1)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            hunk_head(ui, &hunk.header);
                            for (ri, row) in hunk.rows.iter().enumerate() {
                                let rect = diff_row(ui, o, notes, (fi, hi, ri), row, acts);
                                if o.sel.is_some_and(|s| s.at.file == fi && s.at.hunk == hi) {
                                    sel_rows.push(rect);
                                }
                                if let Some(NoteBox::New(at)) = o.note_box
                                    && (at.file, at.hunk, at.to) == (fi, hi, ri)
                                {
                                    let loc = note_location(&f.path, &hunk.rows[at.from..=at.to]);
                                    note_box(ui, o, &loc, acts);
                                }
                            }
                        });
                    let rect = out.response.rect.shrink2(vec2(8.0, 0.0));
                    set_face(ui, slot, rect, &l.review_hunk.rest);
                }
                ui.add_space(8.0);
            });
        });
        ui.add_space(12.0);
    }
    o.review = Some(review);
    drag(ui, o, &sel_rows);
}

/// `.dnr-file-h` and the engine's remark on the file.
fn file_head(ui: &mut Ui, f: &File) {
    const PATH: TypeStyle = SMALL.line(1.4).mono();
    const COUNT: TypeStyle = CAPTION.line(1.4).mono();
    let l = look(ui.ctx());
    let state = &l.review_state;
    let size = vec2(ui.available_width(), state.height() + 13.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    rule(ui, rect.with_min_y(rect.bottom() - 1.0));
    let row = Rect::from_min_max(rect.min + vec2(10.0, 6.0), rect.max - vec2(10.0, 7.0));
    let count = counts(f);
    let mut x = row.right() - text_width(ui, COUNT, &count);
    line_in(ui, row.with_min_x(x), COUNT, &count, l.txt_3);
    let w = text_width(ui, state.text, &f.status) + state.margin().sum().x;
    x -= 8.0 + w;
    let pill = Rect::from_min_size(pos2(x, row.top()), vec2(w, row.height()));
    state.rest.paint(ui.painter(), pill);
    let ink = match f.status.as_str() {
        "added" | "untracked" => l.green_txt,
        "deleted" => l.red_txt,
        _ => state.rest.text,
    };
    let words = pill.with_min_x(pill.left() + state.margin().leftf());
    line_in(ui, words, state.text, &f.status, ink);
    line_in(ui, row.with_max_x(x - 8.0), PATH, &f.path, l.txt).on_hover_text(&f.path);
    if let Some(note) = &f.note {
        Frame::new()
            .inner_margin(Margin {
                left: 10,
                right: 10,
                top: 8,
                bottom: 0,
            })
            .show(ui, |ui| SMALL.label(ui, note, l.txt_3));
    }
}

/// `.dnr-hh`.
fn hunk_head(ui: &mut Ui, text: &str) {
    const HEAD: TypeStyle = CAPTION.line(1.5).mono();
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), HEAD.line_px() + 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 0.0, alpha(tint(l), 0.04));
    line_in(ui, rect.shrink2(vec2(10.0, 3.0)), HEAD, text, l.txt_3);
}

/// `--tint-rgb`: white over a dark theme, black over a light one.
fn tint(l: &lucid_ui_kit::look::Look) -> Color32 {
    if l.dark {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn mark_of(kind: RowKind) -> &'static str {
    match kind {
        RowKind::Add => "+",
        RowKind::Del => "-",
        RowKind::Ctx => " ",
    }
}

/// One row: the gutter "+", both line numbers and the code, wrapped inside its column.
fn diff_row(
    ui: &mut Ui,
    op: &mut Open,
    notes: &[Note],
    at: (usize, usize, usize),
    row: &Row,
    acts: &mut Vec<Act>,
) -> Rect {
    let l = look(ui.ctx());
    let (fi, hi, ri) = at;
    let width = ui.available_width();
    let left = PLUS_W + NO_W * 2.0;
    let text = format!("{}{}", mark_of(row.kind), row.text);
    let code = CODE.wrapped(ui.ctx(), &text, l.txt_2, (width - left - 10.0).max(40.0));
    let size = vec2(width, code.size().y.max(CODE.line_px()));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let in_range =
        |a: &super::Anchor| a.file == fi && a.hunk == hi && (a.from..=a.to).contains(&ri);
    let sel = op.sel.is_some_and(|s| in_range(&s.at));
    let marked = notes.iter().any(|n| n.at.as_ref().is_some_and(in_range));
    let ground = match row.kind {
        _ if sel => alpha(l.accent, 0.24),
        RowKind::Add => alpha(l.green, 0.10),
        RowKind::Del => alpha(l.red, 0.10),
        RowKind::Ctx => Color32::TRANSPARENT,
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0, ground);
    if marked {
        painter.rect_filled(rect.with_max_x(rect.left() + 3.0), 0, l.amber);
    }
    let body = rect.with_min_x(rect.left() + PLUS_W);
    let row_id = ui.scope_id().with(("dnr-row", op.shown, hi, ri));
    let resp = ui.interact(body, row_id, Sense::CLICK | Sense::DRAG);
    let mut x = body.left();
    for n in [row.old, row.new] {
        x += NO_W;
        if let Some(n) = n {
            let g = CODE.one_line(ui.ctx(), &n.to_string(), l.txt_4, NO_W);
            painter.galley(pos2(x - 8.0 - g.size().x, rect.top()), g, l.txt_4);
        }
    }
    painter.galley(pos2(x, rect.top()), code, l.txt_2);
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.drag_started() && shift {
        acts.push(Act::Press(Press {
            shown: op.shown,
            at,
            shift,
            plus: false,
            drag: true,
        }));
    } else if resp.clicked() {
        acts.push(Act::Press(Press {
            shown: op.shown,
            at,
            shift,
            plus: false,
            drag: false,
        }));
    }
    gutter(ui, op, at, rect, shift, acts);
    if op
        .scroll_to
        .is_some_and(|a| a.file == fi && a.hunk == hi && a.from == ri)
    {
        op.scroll_to = None;
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    rect
}

/// The gutter "+" of row `at`: on the hovered row, the arrow-key row and each hunk's first row
/// (its Tab stop). Up and Down move it between rows; Enter notes the row, Shift+Enter extends.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the pointer's shift state, read once"
)]
fn gutter(
    ui: &mut Ui,
    op: &mut Open,
    at: (usize, usize, usize),
    rect: Rect,
    shift: bool,
    acts: &mut Vec<Act>,
) {
    let painter = ui.painter_at(rect);
    let (fi, hi, ri) = at;
    let hovered = ui.rect_contains_pointer(rect);
    let key_here = op.key_row == Some((fi, hi, ri));
    if hovered || key_here || ri == 0 {
        let l = look(ui.ctx());
        let mark = Rect::from_min_size(rect.min + vec2(4.0, 2.0), Vec2::splat(16.0));
        let id = plus_id(op.shown, at);
        let plus = ui.interact(mark, id, Sense::click_and_drag());
        plus.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add a note on this line"));
        // `.dnr-plus`: seen on the row under the pointer, and where the keyboard is.
        if hovered || plus.has_focus() {
            painter.rect_filled(mark, 5.0, l.accent);
            let g = CODE.weight(700.0).one_line(ui.ctx(), "+", l.on_fill, 16.0);
            painter.galley(mark.center() - g.size() / 2.0, g, l.on_fill);
        }
        if plus.has_focus() {
            let ring = Stroke::new(2.0, l.accent_2);
            painter.rect_stroke(mark.expand(1.0), 6.0, ring, StrokeKind::Outside);
        }
        if plus.has_focus() {
            let dir = ui.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    1
                } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    -1
                } else {
                    0
                }
            });
            if dir != 0 {
                acts.push(Act::Step(at, dir));
            }
        }
        if plus.drag_started() {
            acts.push(Act::Press(Press {
                shown: op.shown,
                at,
                shift,
                plus: true,
                drag: true,
            }));
        } else if plus.clicked() {
            acts.push(Act::Press(Press {
                shown: op.shown,
                at,
                shift,
                plus: true,
                drag: false,
            }));
        }
    }
}

/// The id of row `at`'s gutter "+", the same in every scope.
fn plus_id(shown: u64, at: (usize, usize, usize)) -> Id {
    Id::unique(("dnr-plus", shown, at))
}

/// The next or previous row's "+" across hunks and files, as Up and Down walk every "+".
fn step_row(o: &Open, at: (usize, usize, usize), dir: i8) -> Option<(usize, usize, usize)> {
    let review = o.review.as_ref()?;
    let all: Vec<(usize, usize, usize)> = review
        .files
        .iter()
        .enumerate()
        .flat_map(|(f, file)| {
            file.hunks
                .iter()
                .enumerate()
                .flat_map(move |(h, hunk)| (0..hunk.rows.len()).map(move |r| (f, h, r)))
        })
        .collect();
    let pos = all.iter().position(|x| *x == at)?;
    let next = if dir > 0 {
        all.get(pos + 1)
    } else {
        pos.checked_sub(1).and_then(|i| all.get(i))
    };
    next.copied()
}

/// A drag over the selection's hunk (`onPointerMove`, `onPointerUp`).
fn drag(ui: &Ui, o: &mut Open, rows: &[Rect]) {
    let (Some(plus), Some(s)) = (o.drag, o.sel) else {
        return;
    };
    let (pos, released) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.any_released()));
    if let (Some(pos), Some(first), Some(last)) = (pos, rows.first(), rows.last()) {
        let (focus, beyond) = if pos.y < first.top() {
            (0, -1)
        } else if pos.y > last.bottom() {
            (0, 1)
        } else {
            (
                rows.iter()
                    .position(|r| r.y_range().contains(pos.y))
                    .unwrap_or(s.anchor),
                0,
            )
        };
        if let Some((from, to)) = select_in_hunk(rows.len(), s.anchor, focus, beyond, NOTE_MAX_ROWS)
        {
            o.sel = Some(Sel {
                at: super::Anchor { from, to, ..s.at },
                anchor: s.anchor,
            });
        }
    }
    if released {
        o.drag = None;
        if plus && o.note_box.is_none() {
            o.note_box = o.sel.map(|x| NoteBox::New(x.at));
            o.focus_box = true;
            o.draft.clear();
        }
    }
}

/// `.dnr-box`: a new note under its rows.
fn note_box(ui: &mut Ui, o: &mut Open, loc: &str, acts: &mut Vec<Act>) {
    let l = look(ui.ctx());
    let outer = Margin {
        left: 32,
        right: 10,
        top: 8,
        bottom: 10,
    };
    Frame::new().inner_margin(outer).show(ui, |ui| {
        surface(ui, &l.review_box, &l.review_box.rest, |ui| {
            ui.set_width(ui.available_width());
            line(ui, PLACE, loc, l.txt_2, loc);
            ui.add_space(6.0);
            draft_field(
                ui,
                o,
                "Note for the agent",
                Some("Note for the agent. Enter saves, Shift+Enter adds a line, Esc cancels."),
                acts,
            );
            ui.add_space(8.0);
            let save = Button::new("Save note").kind(ButtonKind::Ok);
            let cancel = Button::new("Cancel");
            let (left, right) = pair(ui, cancel, save);
            if left {
                acts.push(Act::CancelBox);
            }
            if right {
                acts.push(Act::SaveBox);
            }
        });
    });
}

/// Two buttons at the right end of their row; which of them was pressed.
fn pair(ui: &mut Ui, left: Button<'_>, right: Button<'_>) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let used = left.measure(ui) + right.measure(ui) + 8.0;
        ui.add_space((ui.available_width() - used).max(0.0));
        let left = ui.add(left).clicked();
        ui.add_space(8.0);
        (left, clicked_once(&ui.add(right)))
    })
    .inner
}

/// The note field: Enter saves, Shift+Enter adds a line; it grows up to 220 px.
fn draft_field(ui: &mut Ui, o: &mut Open, label: &str, hint: Option<&str>, acts: &mut Vec<Act>) {
    let l = look(ui.ctx());
    let part = &l.review_input;
    let id = ui.scope_id().with("dnr-input");
    if ui.memory(|m| m.has_focus(id))
        // `consume_key` with no modifiers also matches Shift held: Shift+Enter is a new line.
        && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter))
    {
        acts.push(Act::SaveBox);
    }
    let slot = ui.painter().add(Shape::Noop);
    let out = Frame::new().inner_margin(part.margin()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical()
            .id_salt("dnr-input-scroll")
            .max_height(220.0)
            .show(ui, |ui| {
                let mut te = TextEdit::multiline(&mut o.draft)
                    .id(id)
                    .frame(Frame::NONE)
                    .font(egui::FontId::proportional(part.text.size))
                    .text_color(l.txt)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter));
                if let Some(h) = hint {
                    te = te.hint_text(h);
                }
                let mut r = ui.add(te);
                clipboard_menu(&mut r, &mut o.draft);
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_label(label));
                if std::mem::take(&mut o.focus_box) {
                    r.request_focus();
                }
                r.has_focus()
            })
            .inner
    });
    let face = if out.inner { &part.focus } else { &part.rest };
    set_face(ui, slot, out.response.rect, face);
}

/// `.dnr-side`: how to write a note, then the notes.
fn side(ui: &mut Ui, o: &mut Open, notes: &[Note], acts: &mut Vec<Act>) {
    let l = look(ui.ctx());
    line(ui, NOTE.weight(650.0), "Notes", l.txt, "");
    ui.add_space(4.0);
    HINT_TEXT.label(ui, HINT, l.txt_3);
    ui.add_space(10.0);
    if notes.is_empty() {
        line(ui, SMALL, "No notes yet.", l.txt_4, "");
        return;
    }
    for n in notes {
        ui.push_id(("dnr-note", n.id), |ui| {
            surface(ui, &l.review_note, &l.review_note.rest, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                note_item(ui, o, n, acts);
            });
        });
        ui.add_space(10.0);
    }
}

fn note_item(ui: &mut Ui, o: &mut Open, n: &Note, acts: &mut Vec<Act>) {
    let l = look(ui.ctx());
    let loc = note_location(&n.path, &n.rows);
    let size = vec2(ui.available_width(), PLACE.line_px());
    let (rect, goto) = ui.allocate_exact_size(size, Sense::click());
    goto.widget_info(|| WidgetInfo::labeled(Role::Link, true, &loc));
    let place_g = PLACE.one_line(ui.ctx(), &loc, l.accent_2, rect.width());
    if goto.hovered() || goto.has_focus() {
        let under = Rect::from_min_size(
            pos2(rect.left(), rect.center().y + 6.0),
            vec2(place_g.size().x, 1.0),
        );
        hairline(ui.painter(), under, l.accent_2);
    }
    ui.painter().galley(rect.min, place_g, l.accent_2);
    let tip = format!("{}, {}", n.path, range_label(&n.rows));
    if goto
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
    {
        acts.push(Act::Goto(n.id));
    }
    if n.at.is_none() && o.review.is_some() {
        ui.add_space(4.0);
        let stale = "These lines changed since. The note quotes them as you saw them.";
        CAPTION.label(ui, stale, l.amber);
    }
    let editing = o.note_box == Some(NoteBox::Edit(n.id));
    if editing {
        ui.add_space(6.0);
        draft_field(ui, o, "Edit the note", None, acts);
    } else {
        ui.add_space(4.0);
        let mut job = NOTE_TEXT.job(ui.ctx(), &n.text, l.txt_2, ui.available_width());
        job.wrap.max_rows = NOTE_LINES;
        let place_g = ui.painter().layout_job(job);
        let cut = place_g.elided;
        let r = ui.add(Label::new(place_g));
        if cut {
            r.on_hover_text(&n.text);
        }
    }
    ui.add_space(8.0);
    ui.add_enabled_ui(!o.sending, |ui| {
        let edit = Button::new(if editing { "Save" } else { "Edit" });
        let (edit, delete) = pair(ui, edit, Button::new("Delete"));
        if edit {
            acts.push(Act::Edit(n.id));
        }
        if delete {
            acts.push(Act::Delete(n.id));
        }
    });
}

/// `.dnr-foot`: what happened, Commit and Send. Returns where the Commit button is, the commit
/// panel's anchor.
fn foot(ui: &mut Ui, rect: Rect, o: &Open, notes: &[Note], acts: &mut Vec<Act>) -> (Rect, Id) {
    let l = look(ui.ctx());
    rule(ui, rect.with_max_y(rect.top() + 1.0));
    let row = Rect::from_min_max(rect.min + vec2(14.0, 11.0), rect.max - vec2(14.0, 10.0));
    let label = if o.sending {
        "Sending...".to_owned()
    } else {
        format!("Send {} to agent", plural(notes.len(), "note"))
    };
    let part = &l.review_send;
    let pad = part.margin().sum().x;
    let w = (text_width(ui, part.text, &label) + pad).ceil();
    let spot = row.with_min_x(row.right() - w);
    let can = !o.sending && !notes.is_empty() && o.note_box.is_none();
    let send = at(ui, spot, "send", |ui| {
        ui.add_enabled(can, Chip::new(part, &label))
    });
    if send.clicked() {
        acts.push(Act::Send);
    }
    let w = (text_width(ui, part.text, "Commit") + pad + 17.0).ceil();
    let right = spot.left() - 12.0;
    let spot = Rect::from_min_max(pos2(right - w, row.top()), pos2(right, row.bottom()));
    let commit = at(ui, spot, "commit", |ui| {
        ui.add(
            Chip::new(part, "Commit")
                .icon("git", 11.0)
                .selected(o.commit.is_some()),
        )
    });
    let commit = tooltip(
        commit,
        "Commit|Opens the commit panel: commit this agent's staged files, or draft the message with AI",
    );
    if commit.clicked() {
        acts.push(Act::Commit);
    }
    let ink = if o.tone == super::Tone::Warn {
        l.amber
    } else {
        l.txt_3
    };
    let words = row.with_max_x(spot.left() - 12.0);
    line_in(ui, words, SMALL, &o.msg, ink).on_hover_text(&o.msg);
    (commit.rect, commit.id)
}

fn apply(ui: &Ui, ctx: &AreaCtx<'_>, rv: &mut Review, a: Act) {
    match a {
        Act::Close => rv.close(ui),
        Act::Reload => rv.load(ctx),
        Act::Send => rv.send(ctx),
        Act::Commit => {
            if let Some(o) = &mut rv.open {
                o.commit = match o.commit {
                    Some(_) => None,
                    None => Some(commit::Panel::open(o.lane.clone(), ctx)),
                };
            }
        }
        Act::SaveBox => rv.save_box(ctx),
        Act::CancelBox => {
            if let Some(o) = &mut rv.open {
                o.note_box = None;
                o.draft.clear();
            }
        }
        Act::Step(at, dir) => {
            let Some(o) = &mut rv.open else { return };
            if let Some(next) = step_row(o, at, dir) {
                o.key_row = Some(next);
                ui.memory_mut(|m| m.request_focus(plus_id(o.shown, next)));
            }
        }
        Act::Delete(id) => {
            if rv.open.as_ref().is_some_and(|o| !o.sending) {
                rv.delete(id, ctx);
            }
        }
        Act::Edit(id) => {
            let Some(o) = &rv.open else { return };
            let (open_box, lane) = (o.note_box, o.lane.clone());
            match open_box {
                Some(NoteBox::Edit(e)) if e == id => rv.save_box(ctx),
                Some(_) => rv.set_msg("Save or cancel the open note first.", super::Tone::Warn),
                None => {
                    let text = rv
                        .notes_of(&lane)
                        .iter()
                        .find(|n| n.id == id)
                        .map(|n| n.text.clone());
                    if let (Some(o), Some(t)) = (rv.open.as_mut(), text) {
                        o.note_box = Some(NoteBox::Edit(id));
                        o.draft = t;
                        o.focus_box = true;
                    }
                }
            }
        }
        Act::Goto(id) => {
            let Some(o) = &rv.open else { return };
            let at = rv
                .notes_of(&o.lane)
                .iter()
                .find(|n| n.id == id)
                .and_then(|n| n.at);
            let Some(at) = at else {
                rv.set_msg(
                    "Those lines are no longer in the diff. The note keeps the quote you saw.",
                    super::Tone::Warn,
                );
                return;
            };
            if let Some(o) = &mut rv.open {
                o.scroll_to = Some(at);
                if o.note_box.is_none() {
                    o.sel = Some(Sel {
                        at,
                        anchor: at.from,
                    });
                }
            }
        }
        Act::Press(press) => on_press(rv, press),
    }
}

/// A press on a row picks it, Shift extends; a "+" press opens the box, a drag starts one.
fn on_press(rv: &mut Review, press: Press) {
    let Press {
        shown,
        at: (f, h, r),
        shift,
        plus,
        drag,
    } = press;
    let Some(o) = &mut rv.open else { return };
    if o.shown != shown || matches!(o.note_box, Some(NoteBox::New(_))) {
        return;
    }
    let Some(len) = o
        .review
        .as_ref()
        .and_then(|v| v.files.get(f))
        .and_then(|x| x.hunks.get(h))
        .map(|x| x.rows.len())
    else {
        return;
    };
    let keep = o.sel.filter(|s| shift && s.at.file == f && s.at.hunk == h);
    let anchor = keep.map_or(r, |s| s.anchor);
    let Some((from, to)) = select_in_hunk(len, anchor, r, 0, NOTE_MAX_ROWS) else {
        return;
    };
    o.sel = Some(Sel {
        at: super::Anchor {
            file: f,
            hunk: h,
            from,
            to,
        },
        anchor,
    });
    o.key_row = None;
    if drag {
        o.drag = Some(plus);
    } else if plus && !shift {
        rv.open_box();
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::{File, Hunk, ReviewView, Row, RowKind};
    use super::*;

    #[test]
    fn a_press_on_a_diff_that_was_reloaded_since_is_dropped() {
        let row = Row {
            kind: RowKind::Add,
            old: None,
            new: Some(1),
            text: "x".into(),
        };
        let review = ReviewView {
            base_label: String::new(),
            truncated: false,
            files: vec![File {
                path: "a".into(),
                status: "modified".into(),
                note: None,
                hunks: vec![Hunk {
                    header: "@@".into(),
                    rows: vec![row.clone(), row],
                }],
            }],
        };
        let mut rv = Review {
            open: Some(Open {
                shown: 2,
                review: Some(review),
                ..Open::default()
            }),
            ..Review::default()
        };
        let press = |shown| Press {
            shown,
            at: (0, 0, 1),
            shift: false,
            plus: true,
            drag: false,
        };
        on_press(&mut rv, press(1));
        assert!(
            rv.open
                .as_ref()
                .is_some_and(|o| o.sel.is_none() && o.note_box.is_none())
        );
        on_press(&mut rv, press(2));
        assert!(rv.open.as_ref().is_some_and(|o| o.note_box.is_some()));
    }
}
