// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Review changes dialog (`.dnr-*` in `desktop/renderer/styles.css`): head, base
//! line, the diff with its gutter, the notes side and the footer. Input is gathered into
//! [`Act`]s and applied after the frame's drawing.

use egui::{
    Align, Button, Color32, FontId, Frame, Id, Key, KeyboardShortcut, Label, Layout, Margin, Modal,
    Modifiers, Rect, RichText, Role, ScrollArea, Sense, Stroke, TextEdit, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{icon_button, one_line_label, tooltip};

use super::model::{File, NOTE_MAX_ROWS, Row, RowKind, note_location, range_label, select_in_hunk};
use super::store::Note;
use super::{NoteBox, Open, Review, Sel, commit, plural};
use crate::areas::AreaCtx;

/// `.dnr-side` width.
const SIDE_W: f32 = 290.0;
/// One diff row.
const ROW_H: f32 = 18.0;
/// The gutter "+".
const PLUS_W: f32 = 18.0;
/// Each line-number column.
const NO_W: f32 = 38.0;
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

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

fn mono(text: &str, size: f32, color: Color32) -> RichText {
    RichText::new(text)
        .font(FontId::monospace(size))
        .color(color)
}

/// Draws the dialog and applies what the user did.
pub(super) fn dialog(ui: &mut Ui, ctx: &AreaCtx<'_>, rv: &mut Review) {
    let p = ctx.palette();
    let screen = ui.ctx().content_rect();
    let w = (screen.width() - 48.0).min(1180.0);
    let h = (screen.height() * 0.88).min(820.0);
    let mut acts = Vec::new();
    keys(ui, rv, &mut acts);
    let Some(o) = rv.open.as_ref() else { return };
    let notes = rv.notes_of(&o.lane).to_vec();
    let mut opener = None;
    let modal = Modal::new(Id::unique("fleet-review")).show(ui.ctx(), |ui| {
        ui.set_width(w);
        ui.set_height(h);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let Some(o) = rv.open.as_mut() else { return };
        head(ui, o, &mut acts);
        let base = Label::new(RichText::new(&o.base).size(12.0).color(c(p, "txt-3"))).truncate();
        ui.add(base);
        let body_h = (ui.available_height() - 40.0).max(120.0);
        ui.horizontal_top(|ui| {
            let diff_w = (ui.available_width() - SIDE_W - 12.0).max(200.0);
            ui.allocate_ui_with_layout(vec2(diff_w, body_h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(diff_w);
                ui.set_height(body_h);
                diff(ui, p, o, &notes, &mut acts);
            });
            ui.allocate_ui_with_layout(vec2(SIDE_W, body_h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(SIDE_W);
                ui.set_height(body_h);
                side(ui, p, o, &notes, &mut acts);
            });
        });
        opener = Some(foot(ui, p, o, &notes, &mut acts));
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

fn head(ui: &mut Ui, o: &Open, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        ui.add(Label::new(RichText::new("Review changes").strong().size(14.0)).selectable(false));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(
                ui,
                "\u{d7}",
                "Close the review|Your notes stay until you send them.",
            )
            .clicked()
            {
                acts.push(Act::Close);
            }
            let reload = ui.add(Button::new("Reload").min_size(vec2(0.0, 24.0)));
            if tooltip(
                reload,
                "Reload|Read the agent's changes again. Your notes stay.",
            )
            .clicked()
            {
                acts.push(Act::Reload);
            }
            ui.add(Label::new(RichText::new(&o.name).size(12.5)).truncate());
        });
    });
}

fn counts(f: &File) -> String {
    let rows = f.hunks.iter().flat_map(|h| &h.rows);
    let add = rows.clone().filter(|r| r.kind == RowKind::Add).count();
    let del = rows.filter(|r| r.kind == RowKind::Del).count();
    format!("+{add} -{del}")
}

fn diff(ui: &mut Ui, p: &Palette, o: &mut Open, notes: &[Note], acts: &mut Vec<Act>) {
    // Taken out for the frame, so rows can update the selection while the files are read.
    let Some(review) = o.review.take() else {
        return;
    };
    if review.files.is_empty() {
        o.review = Some(review);
        ui.label(RichText::new("This agent has not changed anything yet.").color(c(p, "txt-3")));
        return;
    }
    // Row rects of the selection's hunk, for a drag that runs over them.
    let mut sel_rows: Vec<Rect> = Vec::new();
    ScrollArea::both()
        .id_salt("dnr-diff")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (fi, f) in review.files.iter().enumerate() {
                ui.push_id(("dnr-file", fi), |ui| {
                    file_head(ui, p, f);
                    for (hi, hunk) in f.hunks.iter().enumerate() {
                        ui.add_space(4.0);
                        ui.add(Label::new(mono(&hunk.header, 11.0, c(p, "txt-4"))).truncate());
                        for (ri, row) in hunk.rows.iter().enumerate() {
                            let rect = diff_row(ui, p, o, notes, (fi, hi, ri), row, acts);
                            if o.sel.is_some_and(|s| s.at.file == fi && s.at.hunk == hi) {
                                sel_rows.push(rect);
                            }
                            if let Some(NoteBox::New(at)) = o.note_box
                                && (at.file, at.hunk, at.to) == (fi, hi, ri)
                            {
                                let loc = note_location(&f.path, &hunk.rows[at.from..=at.to]);
                                note_box(ui, p, o, &loc, acts);
                            }
                        }
                    }
                    ui.add_space(10.0);
                });
            }
        });
    o.review = Some(review);
    drag(ui, o, &sel_rows);
}

fn file_head(ui: &mut Ui, p: &Palette, f: &File) {
    ui.add_space(4.0);
    Frame::new()
        .fill(c(p, "bg-2"))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let right = 150.0;
                let path_w = (ui.available_width() - right).max(60.0);
                ui.allocate_ui_with_layout(
                    vec2(path_w, 16.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(path_w);
                        ui.add(Label::new(mono(&f.path, 11.5, c(p, "txt"))).truncate());
                    },
                );
                ui.label(RichText::new(&f.status).size(11.0).color(c(p, "txt-3")));
                ui.label(mono(&counts(f), 11.0, c(p, "txt-2")));
            });
        });
    if let Some(note) = &f.note {
        ui.add(Label::new(RichText::new(note).size(11.5).color(c(p, "amber"))).truncate());
    }
}

fn mark_of(kind: RowKind) -> &'static str {
    match kind {
        RowKind::Add => "+",
        RowKind::Del => "-",
        RowKind::Ctx => " ",
    }
}

/// One row: the gutter "+", both line numbers and the code, painted one line.
fn diff_row(
    ui: &mut Ui,
    p: &Palette,
    op: &mut Open,
    notes: &[Note],
    at: (usize, usize, usize),
    row: &Row,
    acts: &mut Vec<Act>,
) -> Rect {
    let (fi, hi, ri) = at;
    // The row is as wide as its code, so a long line scrolls sideways instead of being cut.
    let code = ui.painter().layout_no_wrap(
        format!("{}{}", mark_of(row.kind), row.text),
        FontId::monospace(11.5),
        c(p, "txt"),
    );
    let need = PLUS_W + 4.0 + NO_W * 2.0 + 4.0 + code.size().x + 8.0;
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(need), ROW_H), Sense::hover());
    let in_range =
        |a: &super::Anchor| a.file == fi && a.hunk == hi && (a.from..=a.to).contains(&ri);
    let sel = op.sel.is_some_and(|s| in_range(&s.at));
    let marked = notes.iter().any(|n| n.at.as_ref().is_some_and(in_range));
    let tint = match row.kind {
        RowKind::Add => c(p, "green").gamma_multiply(0.12),
        RowKind::Del => c(p, "red").gamma_multiply(0.12),
        RowKind::Ctx => Color32::TRANSPARENT,
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0, tint);
    if marked {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(3.0, ROW_H)),
            0,
            c(p, "amber"),
        );
    }
    if sel {
        painter.rect_filled(rect, 0, c(p, "accent").gamma_multiply(0.22));
    }
    let body = Rect::from_min_max(rect.min + vec2(PLUS_W + 4.0, 0.0), rect.max);
    let row_id = ui.scope_id().with(("dnr-row", op.shown, hi, ri));
    let resp = ui.interact(body, row_id, Sense::CLICK | Sense::DRAG);
    let font = FontId::monospace(11.5);
    let y = rect.center().y;
    let mut x = body.left();
    for n in [row.old, row.new] {
        let t = n.map_or_else(String::new, |n| n.to_string());
        painter.text(
            egui::pos2(x + NO_W - 6.0, y),
            egui::Align2::RIGHT_CENTER,
            t,
            font.clone(),
            c(p, "txt-4"),
        );
        x += NO_W;
    }
    painter.galley(
        egui::pos2(x + 4.0, y - code.size().y / 2.0),
        code,
        c(p, "txt"),
    );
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
    gutter(ui, p, op, at, rect, shift, acts);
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
    p: &Palette,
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
        let plus_rect = Rect::from_min_size(rect.min, vec2(PLUS_W, ROW_H));
        let id = plus_id(op.shown, at);
        let plus = ui.interact(plus_rect, id, Sense::click_and_drag());
        plus.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add a note on this line"));
        let on = plus.hovered() || plus.has_focus();
        painter.rect_filled(
            plus_rect.shrink(1.0),
            3,
            if on { c(p, "accent") } else { c(p, "bg-2") },
        );
        painter.text(
            plus_rect.center(),
            egui::Align2::CENTER_CENTER,
            "+",
            FontId::monospace(12.0),
            if on { c(p, "bg-0") } else { c(p, "txt-3") },
        );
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

fn note_box(ui: &mut Ui, p: &Palette, o: &mut Open, loc: &str, acts: &mut Vec<Act>) {
    Frame::new()
        .fill(c(p, "bg-2"))
        .stroke(Stroke::new(1.0, c(p, "line")))
        .corner_radius(6)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.set_width(ui.available_width().min(560.0));
            ui.add(Label::new(mono(loc, 11.0, c(p, "txt-2"))).truncate());
            draft_field(
                ui,
                o,
                "Note for the agent",
                Some("Note for the agent. Enter saves, Shift+Enter adds a line, Esc cancels."),
                acts,
            );
            ui.horizontal(|ui| {
                if ui
                    .add(Button::new("Cancel").min_size(vec2(0.0, 24.0)))
                    .clicked()
                {
                    acts.push(Act::CancelBox);
                }
                if ui
                    .add(Button::new("Save note").min_size(vec2(0.0, 24.0)))
                    .clicked()
                {
                    acts.push(Act::SaveBox);
                }
            });
        });
}

/// The note field: Enter saves, Shift+Enter adds a line; it grows up to 220 px.
fn draft_field(ui: &mut Ui, o: &mut Open, label: &str, hint: Option<&str>, acts: &mut Vec<Act>) {
    let id = ui.scope_id().with("dnr-input");
    if ui.memory(|m| m.has_focus(id))
        // `consume_key` with no modifiers also matches Shift held: Shift+Enter is a new line.
        && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter))
    {
        acts.push(Act::SaveBox);
    }
    ScrollArea::vertical()
        .id_salt("dnr-input-scroll")
        .max_height(220.0)
        .show(ui, |ui| {
            let mut te = TextEdit::multiline(&mut o.draft)
                .id(id)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter));
            if let Some(h) = hint {
                te = te.hint_text(h);
            }
            let r = ui.add(te);
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_label(label));
            if std::mem::take(&mut o.focus_box) {
                r.request_focus();
            }
        });
}

fn side(ui: &mut Ui, p: &Palette, o: &mut Open, notes: &[Note], acts: &mut Vec<Act>) {
    ui.add(Label::new(RichText::new("Notes").strong()).selectable(false));
    tooltip(one_line_label(ui, HINT), HINT);
    ScrollArea::vertical()
        .id_salt("dnr-notes")
        .auto_shrink(false)
        .show(ui, |ui| {
            if notes.is_empty() {
                ui.label(RichText::new("No notes yet.").color(c(p, "txt-3")));
                return;
            }
            for n in notes {
                ui.push_id(("dnr-note", n.id), |ui| note_item(ui, p, o, n, acts));
            }
        });
}

fn note_item(ui: &mut Ui, p: &Palette, o: &mut Open, n: &Note, acts: &mut Vec<Act>) {
    Frame::new()
        .stroke(Stroke::new(1.0, c(p, "line")))
        .corner_radius(6)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let loc = note_location(&n.path, &n.rows);
            let tip = format!("{}, {}", n.path, range_label(&n.rows));
            let goto = ui.add(
                Button::new(mono(&loc, 11.0, c(p, "accent-2")))
                    .frame(false)
                    .truncate(),
            );
            if goto.on_hover_text(tip).clicked() {
                acts.push(Act::Goto(n.id));
            }
            if n.at.is_none() && o.review.is_some() {
                let stale = "These lines changed since. The note quotes them as you saw them.";
                tooltip(
                    ui.add(
                        Label::new(RichText::new(stale).size(11.0).color(c(p, "amber"))).truncate(),
                    ),
                    stale,
                );
            }
            let editing = o.note_box == Some(NoteBox::Edit(n.id));
            if editing {
                draft_field(ui, o, "Edit the note", None, acts);
            } else {
                let first = n.text.lines().next().unwrap_or_default();
                let l = ui.add(
                    Label::new(RichText::new(first).size(12.0))
                        .truncate()
                        .show_tooltip_when_elided(false),
                );
                l.on_hover_text(&n.text);
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!o.sending, |ui| {
                    if ui
                        .add(
                            Button::new(if editing { "Save" } else { "Edit" })
                                .min_size(vec2(0.0, 22.0)),
                        )
                        .clicked()
                    {
                        acts.push(Act::Edit(n.id));
                    }
                    if ui
                        .add(Button::new("Delete").min_size(vec2(0.0, 22.0)))
                        .clicked()
                    {
                        acts.push(Act::Delete(n.id));
                    }
                });
            });
        });
    ui.add_space(2.0);
}

/// The footer. Returns where the Commit button is, the commit panel's anchor.
fn foot(ui: &mut Ui, p: &Palette, o: &Open, notes: &[Note], acts: &mut Vec<Act>) -> (Rect, Id) {
    let row = ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if o.sending {
                "Sending...".to_owned()
            } else {
                format!("Send {} to agent", plural(notes.len(), "note"))
            };
            let can = !o.sending && !notes.is_empty() && o.note_box.is_none();
            if ui
                .add_enabled(can, Button::new(label).min_size(vec2(0.0, 26.0)))
                .clicked()
            {
                acts.push(Act::Send);
            }
            let commit = ui.add(
                Button::new("Commit")
                    .selected(o.commit.is_some())
                    .min_size(vec2(0.0, 26.0)),
            );
            let commit = tooltip(
                commit,
                "Commit|Opens the commit panel: commit this agent's staged files, or draft the message with AI",
            );
            if commit.clicked() {
                acts.push(Act::Commit);
            }
            let opener = (commit.rect, commit.id);
            let tone = if o.tone == super::Tone::Warn {
                c(p, "amber")
            } else {
                c(p, "txt-3")
            };
            ui.add(Label::new(RichText::new(&o.msg).size(11.5).color(tone)).truncate());
            opener
        })
        .inner
    });
    row.inner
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
