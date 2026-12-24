// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rows every settings card is built from (`.set-note`, `.voice-row`, `.goal-row`, `.prov-grid`,
//! `.prov`), drawn with the kit's parts. The vault cards use them too.

use std::cell::Cell;
use std::collections::HashMap;
use std::panic::Location;

use egui::{
    Align, Context, Event, Id, Key, Layout, Pos2, Rect, Response, Role, Sense, Ui, UiBuilder,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::form::{Span, check, field_label, link, note_rich, rich, select};
use lucid_ui_kit::parts::thread::{chevron, turned};
use lucid_ui_kit::parts::{
    Button, ButtonKind, NoteTone, Tone, badge, badge_icon, card, card_dashed, dashed, surface, tag,
};
use lucid_ui_kit::type_scale::{CAPTION, INPUT, LABEL, NOTE, ROW, ROW_LARGE, SMALL, TypeStyle};

pub(crate) use super::card::ROW_GAP;

/// Gap between a field and what stands beside it (`.prov-grid { gap: .. 8px }`).
pub(crate) const COL_GAP: f32 = 8.0;
/// `.prov-name`.
const NAME: TypeStyle = ROW_LARGE.weight(600.0).spacing(0.1);
/// `.goal-lbl`.
const GOAL_LABEL: TypeStyle = ROW.weight(600.0);
/// `.voice-lbl { width: 82px }`; a longer label widens it, so it never wraps.
const VOICE_LABEL_W: f32 = 82.0;

/// Splits a card's own text at `**bold**` and `` `code` ``. Only for texts written in the source:
/// what the engine sent goes into [`Span`]s by hand.
pub(crate) fn marks(text: &'static str) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['*', '`']) {
        let (mark, bold) = if rest[at..].starts_with("**") {
            ("**", true)
        } else if rest[at..].starts_with('`') {
            ("`", false)
        } else {
            debug_assert!(false, "a lone * in {text:?}");
            break;
        };
        let after = &rest[at + mark.len()..];
        let Some(end) = after.find(mark) else {
            debug_assert!(false, "an open {mark} in {text:?}");
            break;
        };
        if at > 0 {
            out.push(Span::T(&rest[..at]));
        }
        let inner = &after[..end];
        out.push(if bold { Span::B(inner) } else { Span::C(inner) });
        rest = &after[end + mark.len()..];
    }
    if !rest.is_empty() {
        out.push(Span::T(rest));
    }
    out
}

/// `.set-note` with the `info` glyph; `text` may hold [`marks`].
pub(crate) fn note(ui: &mut Ui, text: &'static str) {
    note_rich(ui, NoteTone::Plain, "info", &marks(text));
}

/// `.set-note` with another glyph.
pub(crate) fn note_icon(ui: &mut Ui, icon: &str, text: &'static str) {
    note_rich(ui, NoteTone::Plain, icon, &marks(text));
}

/// A `.btn-mini` with its glyph.
pub(crate) fn icon_btn(ui: &mut Ui, icon: &str, label: &str, kind: ButtonKind) -> Response {
    let b = Button::new(label).icon(icon).kind(kind);
    ui.add(if kind == ButtonKind::Ok {
        b.ringed()
    } else {
        b
    })
}

/// `.prov-grid`'s trailing column: the widest of `rows`, each a row's buttons as `(glyph, label)`.
pub(crate) fn trail_width(ui: &Ui, rows: &[&[(&str, &str)]]) -> f32 {
    rows.iter().fold(0.0, |w, row| {
        let own: f32 = row
            .iter()
            .map(|(icon, label)| button_width(ui, icon, label))
            .sum();
        let gaps: f32 = row.iter().skip(1).map(|_| COL_GAP).sum();
        w.max(own + gaps)
    })
}

fn button_width(ui: &Ui, icon: &str, label: &str) -> f32 {
    let b = Button::new(label);
    if icon.is_empty() {
        b.measure(ui)
    } else {
        b.icon(icon).measure(ui)
    }
}

/// The field column beside a trailing column `trail` wide.
pub(crate) fn field_width(ui: &Ui, trail: f32) -> f32 {
    let gap = if trail > 0.0 { COL_GAP } else { 0.0 };
    (ui.available_width() - trail - gap).max(60.0)
}

/// `.prov-field`: the label on its own line, then the field at `w` and its trailing controls, which get
/// the rest of the row.
pub(crate) fn field_row<R>(
    ui: &mut Ui,
    label: &str,
    w: f32,
    add: impl FnOnce(&mut Ui) -> Response,
    trail: impl FnOnce(&mut Ui) -> R,
) -> (Response, R) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        field_label(ui, label);
        bare_row(ui, w, add, trail)
    })
    .inner
}

/// A field without a visible label (its placeholder says what it takes) and its trailing controls.
pub(crate) fn bare_row<R>(
    ui: &mut Ui,
    w: f32,
    add: impl FnOnce(&mut Ui) -> Response,
    trail: impl FnOnce(&mut Ui) -> R,
) -> (Response, R) {
    let height = look(ui.ctx()).input.height();
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(height);
        ui.spacing_mut().item_spacing.x = COL_GAP;
        ui.spacing_mut().text_edit_width = w;
        let r = add(ui);
        (r, trail(ui))
    })
    .inner
}

/// A control as wide as the room left in its row, as `.prov-grid` stretches a lone trailing button.
pub(crate) fn fill_btn(ui: &mut Ui, icon: &str, label: &str, kind: ButtonKind) -> Response {
    let mut b = Button::new(label)
        .kind(kind)
        .width(ui.available_width().max(24.0));
    if !icon.is_empty() {
        b = b.icon(icon);
    }
    ui.add(if kind == ButtonKind::Ok {
        b.ringed()
    } else {
        b
    })
}

fn labeled<R>(
    ui: &mut Ui,
    label: &str,
    style: TypeStyle,
    color: egui::Color32,
    min_w: f32,
    gap: f32,
    add: impl FnOnce(&mut Ui, &Response) -> R,
) -> R {
    let height = look(ui.ctx()).input.height();
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(height);
        ui.spacing_mut().item_spacing.x = gap;
        // Never more than half the row, so the control keeps its place in a narrow window.
        let room = ui.available_width() / 2.0;
        let g = style.one_line(ui.ctx(), label, color, room);
        let (rect, resp) =
            ui.allocate_exact_size(vec2(g.size().x.max(min_w), height), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
        let at = pos2(rect.left(), rect.center().y - g.size().y / 2.0);
        ui.painter().galley(at, g, color);
        add(ui, &resp)
    })
    .inner
}

/// `.lp-window-row`: a 12px label in the text color, then the control in the rest of the row.
pub(crate) fn plain_row<R>(
    ui: &mut Ui,
    label: &str,
    add: impl FnOnce(&mut Ui, &Response) -> R,
) -> R {
    let color = look(ui.ctx()).txt;
    labeled(ui, label, SMALL, color, 0.0, 10.0, add)
}

/// A dashed box whose form unfolds under its title (`.lp-add`). `open` flips on a press.
pub(crate) fn fold_form(ui: &mut Ui, title: &str, open: &mut bool, add: impl FnOnce(&mut Ui)) {
    const ICON: f32 = 12.0;
    const CHEVRON: f32 = 14.0;
    let l = look(ui.ctx());
    dashed(ui, &l.local_add, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        let style = SMALL.weight(600.0);
        let size = vec2(ui.available_width(), style.line_px());
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let on = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::selected(Role::Button, on, *open, title));
        let ink = if resp.hovered() { l.txt } else { l.txt_2 };
        let mid = rect.center().y;
        let icon =
            Rect::from_center_size(pos2(rect.left() + ICON / 2.0, mid), egui::Vec2::splat(ICON));
        paint_icon(ui.painter(), icon, "plus", ink);
        let chev = Rect::from_center_size(
            pos2(rect.right() - CHEVRON / 2.0, mid),
            egui::Vec2::splat(CHEVRON),
        );
        let turn = 2.0 * turned(ui.ctx(), resp.id, *open);
        chevron(ui.painter(), chev, turn, ink);
        let left = icon.right() + 6.0;
        let g = style.one_line(ui.ctx(), title, ink, chev.left() - left - 6.0);
        let cut = g.elided;
        ui.painter()
            .galley(pos2(left, mid - g.size().y / 2.0), g, ink);
        if resp.has_focus() {
            let ring = egui::Stroke::new(2.0, l.accent_2);
            let kind = egui::StrokeKind::Outside;
            ui.painter().rect_stroke(rect.expand(2.0), 5.0, ring, kind);
        }
        let mut resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if cut {
            resp = resp.on_hover_text(title);
        }
        if resp.clicked() {
            *open = !*open;
        }
        if *open {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                add(ui);
            });
        }
    });
}

/// `details.wl-auth`: a box that unfolds under its summary; closed at first.
pub(crate) fn details(ui: &mut Ui, salt: &str, title: &str, add: impl FnOnce(&mut Ui)) {
    let l = look(ui.ctx());
    let id = ui.scope_id().with(salt);
    let open = ui.data(|d| d.get_temp(id).unwrap_or(false));
    surface(ui, &l.auth_box, &l.auth_box.rest, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        let size = vec2(ui.available_width(), SMALL.line_px() + 12.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let on = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::selected(Role::Button, on, open, title));
        let ink = if resp.hovered() { l.txt } else { l.txt_2 };
        let mid = rect.center().y;
        let mark = Rect::from_center_size(pos2(rect.left() + 6.0, mid), egui::Vec2::splat(10.0));
        chevron(ui.painter(), mark, turned(ui.ctx(), resp.id, open), l.txt_3);
        let left = mark.right() + 5.0;
        let g = SMALL.one_line(ui.ctx(), title, ink, rect.right() - left);
        ui.painter()
            .galley(pos2(left, mid - g.size().y / 2.0), g, ink);
        if resp.has_focus() {
            let ring = egui::Stroke::new(2.0, l.accent_2);
            let kind = egui::StrokeKind::Inside;
            ui.painter().rect_stroke(rect, 5.0, ring, kind);
        }
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(id, !open));
        }
        if open {
            add(ui);
            ui.add_space(6.0);
        }
    });
}

/// `.lp-row-wrap`: a saved thing in a box.
pub(crate) fn saved_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let l = look(ui.ctx());
    surface(ui, &l.local_row, &l.local_row.rest, |ui| {
        ui.set_width(ui.available_width());
        // `.lp-row { padding: 8px 10px }`.
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                add(ui);
            });
    });
}

/// `.lp-row`: `trail` at the right end (drawn right to left), then `lead` in the rest of a line
/// `height` high.
pub(crate) fn split_row(
    ui: &mut Ui,
    height: f32,
    trail: impl FnOnce(&mut Ui),
    lead: impl FnOnce(&mut Ui),
) {
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(height);
        ui.spacing_mut().item_spacing.x = COL_GAP;
        trail(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), lead);
    });
}

/// [`split_row`] for a row with controls on both sides: the room for `trail`, `width` wide and drawn
/// left to right, is set aside first and `trail` drawn after `lead`, so Tab walks the row as it reads.
pub(crate) fn split_row_in_order(
    ui: &mut Ui,
    height: f32,
    width: f32,
    trail: impl FnOnce(&mut Ui),
    lead: impl FnOnce(&mut Ui),
) {
    let at = Cell::new(Rect::NOTHING);
    split_row(
        ui,
        height,
        |ui| {
            let (room, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            at.set(room);
        },
        |ui| {
            lead(ui);
            let order = Layout::left_to_right(Align::Center);
            ui.scope_builder(UiBuilder::new().max_rect(at.get()).layout(order), |ui| {
                ui.spacing_mut().item_spacing.x = COL_GAP;
                trail(ui);
            });
        },
    );
}

/// The height of [`name_lines`] with `subs` lines under the name.
pub(crate) fn name_lines_height(subs: u8) -> f32 {
    NOTE.line_px() + f32::from(subs) * (LABEL.line_px() + 2.0)
}

/// `.lp-meta`: a name with its tag right after it, and quieter one-line facts under it.
pub(crate) fn name_lines(
    ui: &mut Ui,
    name: &str,
    (text, tone, tip): (&str, Tone, &str),
    subs: &[&str],
) {
    let l = look(ui.ctx());
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(7.0, 2.0);
        let size = vec2(ui.available_width(), NOTE.line_px());
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            let style = NOTE.weight(600.0);
            let own = l.tag.text.one_line(ui.ctx(), text, l.txt, f32::INFINITY);
            let tag_w = (own.size().x + l.tag.margin().sum().x).ceil();
            let room = ui.available_width();
            // The name goes first; the tag gives way once it would leave the name under 40%.
            let name_w = (room - tag_w - 7.0).max(room * 0.4);
            let g = style.one_line(ui.ctx(), name, l.txt, name_w);
            let cut = g.elided;
            let r = ui.add(egui::Label::new(g));
            r.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
            if cut {
                r.on_hover_text(name);
            }
            tag(ui, text, tone).on_hover_text(tip);
        });
        for sub in subs {
            LABEL.line_label(ui, sub, l.txt_2);
        }
    });
}

/// `.voice-row`: a 12px label, then the control in the rest of the row.
pub(crate) fn voice_row<R>(
    ui: &mut Ui,
    label: &str,
    add: impl FnOnce(&mut Ui, &Response) -> R,
) -> R {
    let color = look(ui.ctx()).txt_3;
    labeled(ui, label, SMALL, color, VOICE_LABEL_W, 8.0, add)
}

/// [`voice_row`] with a checkbox (`.voice-check`): `text` wraps beside it, the label stays centered.
/// The checkbox is named by its text.
pub(crate) fn check_row(ui: &mut Ui, label: &str, on: &mut bool, text: &str) -> Response {
    let l = look(ui.ctx());
    // The label column, its gap, the box and its gap.
    let room = ui.available_width() - VOICE_LABEL_W - 8.0 - 24.0;
    let g = SMALL.wrapped(ui.ctx(), text, l.txt_2, room.max(40.0));
    let size = vec2(ui.available_width(), (g.size().y + 4.0).max(20.0));
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(size.y);
        ui.spacing_mut().item_spacing.x = 8.0;
        let name = vec2(VOICE_LABEL_W, size.y);
        let (rect, resp) = ui.allocate_exact_size(name, Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
        let g = SMALL.one_line(ui.ctx(), label, l.txt_3, VOICE_LABEL_W);
        let at = pos2(rect.left(), rect.center().y - g.size().y / 2.0);
        ui.painter().galley(at, g, l.txt_3);
        check(ui, on, text, text)
    })
    .inner
}

/// The margin of a switch that is the first thing in its card (`.set-toggle { margin-top: 10px }`).
pub(crate) fn lead(ui: &mut Ui) {
    ui.add_space(10.0);
}

/// The margin of a note that is the first thing in its card (`.set-note { margin-top: 6px }`).
pub(crate) fn note_lead(ui: &mut Ui) {
    ui.add_space(6.0);
}

/// `.goal-row`: a stronger 13px label, then the control in the rest of the row.
pub(crate) fn goal_row<R>(
    ui: &mut Ui,
    label: &str,
    add: impl FnOnce(&mut Ui, &Response) -> R,
) -> R {
    let color = look(ui.ctx()).txt_2;
    labeled(ui, label, GOAL_LABEL, color, 0.0, 10.0, add)
}

/// A select over `(value, label)`, `width` wide, named by `name`. Returns the value picked when it is
/// another one.
pub(crate) fn pick<'a>(
    ui: &mut Ui,
    name: &str,
    current: &str,
    width: f32,
    options: &[(&'a str, &str)],
) -> (Response, Option<&'a str>) {
    let shown = options
        .iter()
        .find(|(v, _)| *v == current)
        .map_or(current, |(_, t)| *t);
    let mut picked = None;
    let out = select(ui, name, width, shown, |ui| {
        for (v, t) in options {
            if ui.selectable_label(*v == current, *t).clicked() && *v != current {
                picked = Some(*v);
            }
        }
    });
    ui.ctx().accesskit_node_builder(out.response.id, |n| {
        n.set_label(name);
        n.set_value(shown);
    });
    (out.response, picked)
}

/// The width a browser gives a select that is not stretched: its longest choice.
pub(crate) fn select_width<'a>(ui: &Ui, labels: impl IntoIterator<Item = &'a str>) -> f32 {
    let part = &look(ui.ctx()).input;
    let text = labels.into_iter().fold(0.0_f32, |w, t| {
        let g = INPUT.one_line(ui.ctx(), t, egui::Color32::PLACEHOLDER, f32::INFINITY);
        w.max(g.size().x)
    });
    // The arrow and its gap.
    (text + part.margin().sum().x + 24.0).ceil()
}

/// `.prov`: a card inside the card, with rows 10px apart.
pub(crate) fn prov<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(COL_GAP, ROW_GAP);
        add(ui)
    })
    .inner
}

/// [`prov`] with a dashed border: the form that adds one more.
pub(crate) fn prov_new<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_dashed(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(COL_GAP, ROW_GAP);
        prov_head(ui, Some("plus"), title, &[], |_| {});
        add(ui)
    })
    .inner
}

/// The "on" or "off" badge of a saved connection.
pub(crate) fn on_badge(ui: &mut Ui, row: &serde_json::Value) {
    if super::fetch::b(row, "enabled") {
        badge_icon(ui, "check", "on", Tone::Green);
    } else {
        badge(ui, "off", Tone::Neutral);
    }
}

/// Says which entry a button or link is for: a screen reader hears `name`, the label stays as painted.
pub(crate) fn said_as(r: Response, name: String) -> Response {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
    r
}

/// What a press on [`toggle_remove`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowPress {
    Toggle,
    Remove,
}

/// Where [`clicked_once`] is called from: the rows of one list share it.
type Site = &'static Location<'static>;

/// The buttons one [`Site`] has drawn: in this pass so far, and in the whole pass before.
#[derive(Clone, Copy, Debug, Default)]
struct Drawn {
    pass: u64,
    seen: usize,
    last: usize,
}

/// A press on the focused button of a row: the keyboard goes to the row that takes its place.
#[derive(Clone, Copy, Debug)]
struct Handoff {
    from: Site,
    pressed: Id,
    /// Which button of its list was pressed, and how many the list had.
    index: usize,
    rows: usize,
    at: Pos2,
    time: f64,
    /// The [`after_last_row`] button that got the focus: its id, its distance and the pass.
    given: Option<(Id, f32, u64)>,
}

/// Seconds a [`Handoff`] waits for its row to leave.
const HANDOFF_S: f64 = 10.0;

#[derive(Clone, Debug, Default)]
struct Lists {
    drawn: HashMap<Site, Drawn>,
    handoff: Option<Handoff>,
    /// When a key last pressed a [`clicked_once`] button.
    key_press: Option<f64>,
}

/// Runs `f` on the lists of this window with the focused widget, the time and the pass. A handoff ends
/// here once the user went elsewhere: a focus of their own, a pointer press, or ten seconds.
fn lists<R>(ctx: &Context, f: impl FnOnce(&mut Lists, Option<Id>, f64, u64) -> R) -> R {
    let focused = ctx.memory(egui::Memory::focused);
    let (now, pointer) = ctx.input(|i| (i.time, i.pointer.any_pressed()));
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let l = d.get_temp_mut_or_default::<Lists>(Id::NULL);
        l.handoff = l.handoff.filter(|h| {
            let ours = |f| f == h.pressed || h.given.is_some_and(|g| g.0 == f);
            !pointer
                && now - h.time < HANDOFF_S
                && focused.is_none_or(ours)
                && h.given.is_none_or(|g| g.2 == pass)
        });
        f(l, focused, now, pass)
    })
}

/// What Enter and Space did in this pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyPress {
    None,
    /// A press of its own.
    Fresh,
    /// Only repeats: the key is still down from an earlier press.
    Held,
}

fn key_press(ctx: &Context) -> KeyPress {
    ctx.input(|i| {
        let mut repeats = i.events.iter().filter_map(|e| match e {
            Event::Key {
                key: Key::Enter | Key::Space,
                pressed: true,
                repeat,
                ..
            } => Some(*repeat),
            _ => None,
        });
        match repeats.next() {
            None => KeyPress::None,
            Some(first) if first && repeats.all(|r| r) => KeyPress::Held,
            Some(_) => KeyPress::Fresh,
        }
    })
}

/// The press on a button that takes its row out of a list. The list closes up, so nothing may press the
/// button that moves into its place: the second and third click of a double click are not presses, nor
/// are the repeats of a key that is held down, nor a second press of the key within the double-click
/// time. A slower press is a press of its own. The keyboard stays on the list: once the row has left,
/// the focus is on the next row's button, else on the one before, else on [`after_last_row`].
#[track_caller]
pub(crate) fn clicked_once(r: &Response) -> bool {
    clicked_once_at(Location::caller(), r)
}

/// [`clicked_once`] for a list whose rows are drawn by a shared function: `from` is the list.
fn clicked_once_at(from: Site, r: &Response) -> bool {
    let key = key_press(&r.ctx);
    let quick = r.ctx.options(|o| o.input_options.max_double_click_delay);
    let clicked =
        r.clicked() && !r.double_clicked() && !r.triple_clicked() && key != KeyPress::Held;
    let mut pressed = clicked;
    let takes_focus = lists(&r.ctx, |l, focused, now, pass| {
        if clicked && key == KeyPress::Fresh {
            pressed = l.key_press.is_none_or(|at| now - at >= quick);
            if pressed {
                l.key_press = Some(now);
            }
        }
        let d = l.drawn.entry(from).or_default();
        if d.pass != pass {
            d.last = if d.pass + 1 == pass { d.seen } else { 0 };
            d.seen = 0;
            d.pass = pass;
        }
        let (index, last) = (d.seen, d.last);
        d.seen += 1;
        if pressed {
            l.handoff = (focused == Some(r.id)).then(|| Handoff {
                from,
                pressed: r.id,
                index,
                rows: last.max(index + 1),
                at: r.rect.center(),
                time: now,
                given: None,
            });
            return false;
        }
        let Some(h) = l.handoff.filter(|h| h.from == from && last > 0) else {
            return false;
        };
        // The row has left, or the focus was dropped under a button that was disabled meanwhile.
        let takes =
            index == h.index.min(last - 1) && r.enabled() && (focused.is_none() || last < h.rows);
        if takes {
            l.handoff = None;
        }
        takes
    });
    if takes_focus {
        r.request_focus();
    }
    pressed
}

/// The button that adds to a list whose rows leave by [`clicked_once`]: it takes the keyboard when the
/// last row left under it. Of several such buttons, the nearest to where the row was.
pub(crate) fn after_last_row(r: Response) -> Response {
    let takes_focus = lists(&r.ctx, |l, focused, _, pass| {
        let Some(h) = l.handoff.as_mut() else {
            return false;
        };
        let empty = l.drawn.get(h.from).is_some_and(|d| d.pass + 2 == pass);
        let far = r.rect.center().distance(h.at);
        let takes = empty
            && r.enabled()
            && (focused.is_none() || h.given.is_some())
            && h.given.is_none_or(|g| far < g.1);
        if takes {
            h.given = Some((r.id, far, pass));
        }
        takes
    });
    if takes_focus {
        r.request_focus();
    }
    r
}

/// The Disable/Enable and Remove buttons of a saved connection.
#[track_caller]
pub(crate) fn toggle_remove(ui: &mut Ui, row: &serde_json::Value) -> Option<RowPress> {
    let list = Location::caller();
    ui.horizontal(|ui| {
        let on = super::fetch::b(row, "enabled");
        let name = super::fetch::s(row, "name");
        let verb = if on { "Disable" } else { "Enable" };
        let toggle = said_as(ui.add(Button::new(verb)), format!("{verb} {name}")).clicked();
        let away = icon_btn(ui, "close", "Remove", ButtonKind::Danger);
        if clicked_once_at(list, &said_as(away, format!("Remove {name}"))) {
            return Some(RowPress::Remove);
        }
        toggle.then_some(RowPress::Toggle)
    })
    .inner
}

/// `.prov-h`: the name on the left, cut with an ellipsis, and `badges` on the right. `tags` stand right
/// after the name.
pub(crate) fn prov_head(
    ui: &mut Ui,
    icon: Option<&str>,
    name: &str,
    tags: &[(&str, Tone)],
    badges: impl FnOnce(&mut Ui),
) {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), NAME.line_px());
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(size.y);
        ui.spacing_mut().item_spacing.x = 6.0;
        badges(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            if let Some(icon) = icon {
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(13.0), Sense::hover());
                paint_icon(ui.painter(), rect, icon, l.txt);
            }
            let tags_w: f32 = tags
                .iter()
                .map(|(t, tone)| badge_width(ui, t, *tone) + 6.0)
                .sum();
            let room = (ui.available_width() - tags_w).max(24.0);
            let g = NAME.one_line(ui.ctx(), name, l.txt, room);
            let (rect, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
            let cut = g.elided;
            ui.painter().galley(rect.min, g, l.txt);
            if cut {
                resp.on_hover_text(name);
            }
            for (t, tone) in tags {
                badge(ui, t, *tone);
            }
        });
    });
}

fn badge_width(ui: &Ui, text: &str, tone: Tone) -> f32 {
    let l = look(ui.ctx());
    let part = if tone == Tone::Cyan {
        &l.badge_cyan
    } else {
        &l.badge_neutral
    };
    let ink = part.rest.text;
    let g = part.text.one_line(ui.ctx(), text, ink, f32::INFINITY);
    g.size().x + part.margin().sum().x
}

/// `.prov-hint`: small text under a provider's fields with an `info` glyph, then its links. Returns the
/// address of a pressed link.
pub(crate) fn prov_hint<'a>(
    ui: &mut Ui,
    text: &[Span<'_>],
    links: &[(&str, &'a str)],
) -> Option<&'a str> {
    let l = look(ui.ctx());
    let style = CAPTION.line(1.45);
    let left = ui.cursor().left();
    let top = ui.cursor().top();
    let icon = Rect::from_min_size(pos2(left, top + 2.0), egui::Vec2::splat(11.0));
    paint_icon(ui.painter(), icon, "info", l.txt_3.gamma_multiply(0.7));
    let mut pressed = None;
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 16,
            ..egui::Margin::ZERO
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(12.0, 4.0);
            rich(ui, text, style, l.txt_3);
            if !links.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (label, url) in links {
                        if link(ui, style, label).clicked() {
                            pressed = Some(*url);
                        }
                    }
                });
            }
        });
    pressed
}

/// The rule between two groups of a card (`border-bottom: 1px solid var(--line)`).
pub(crate) fn rule(ui: &mut Ui) {
    let line = look(ui.ctx()).line;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    let rect = Rect::from_min_size(rect.min, vec2(rect.width(), 1.0));
    lucid_ui_kit::paint::hairline(ui.painter(), rect, line);
}

#[cfg(test)]
mod tests {
    use lucid_ui_kit::parts::form::Span::{B, C, T};

    use super::marks;

    #[test]
    fn marks_split_bold_and_code() {
        assert_eq!(
            marks("Add `KEY` above, **now**."),
            [T("Add "), C("KEY"), T(" above, "), B("now"), T(".")]
        );
        assert_eq!(marks("plain"), [T("plain")]);
    }
}
