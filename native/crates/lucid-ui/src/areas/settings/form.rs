// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rows every settings card is built from (`.set-note`, `.voice-row`, `.goal-row`, `.prov-grid`,
//! `.prov`), drawn with the kit's parts. The vault cards use them too.

use egui::{Align, Layout, Rect, Response, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::form::{Span, check, field_label, link, note_rich, rich, select};
use lucid_ui_kit::parts::{
    Button, ButtonKind, NoteTone, Tone, badge, badge_icon, card, card_dashed,
};
use lucid_ui_kit::type_scale::{CAPTION, ROW, ROW_LARGE, SMALL, TypeStyle};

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
    ui.ctx()
        .accesskit_node_builder(out.response.id, |n| n.set_label(name));
    (out.response, picked)
}

/// `.prov`: a card inside the card, with rows 10px apart.
pub(crate) fn prov<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(COL_GAP, super::card::ROW_GAP);
        add(ui)
    })
    .inner
}

/// [`prov`] with a dashed border: the form that adds one more.
pub(crate) fn prov_new<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_dashed(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(COL_GAP, super::card::ROW_GAP);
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

/// What a press on [`toggle_remove`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowPress {
    Toggle,
    Remove,
}

/// The Disable/Enable and Remove buttons of a saved connection.
pub(crate) fn toggle_remove(ui: &mut Ui, row: &serde_json::Value) -> Option<RowPress> {
    ui.horizontal(|ui| {
        let on = super::fetch::b(row, "enabled");
        let toggle = Button::new(if on { "Disable" } else { "Enable" });
        let toggle = ui.add(toggle).clicked();
        if icon_btn(ui, "close", "Remove", ButtonKind::Danger).clicked() {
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
