// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The context menu (`.ctx-menu`) and the tooltip (`#tip`).

use egui::containers::menu::MenuConfig;
use egui::{
    Color32, Frame, Id, Popup, PopupCloseBehavior, Rect, RectAlign, Response, Role, Sense, Shape,
    Tooltip, Ui, WidgetInfo, pos2, vec2,
};

use super::{Chosen, paint_part, surface};
use crate::look::look;
use crate::type_scale::SMALL;
use crate::widgets::tip_text::{Tip, parse_tip};

/// `.ctx-menu` content width: `min-width:172px` less its padding and border.
const MENU_MIN: f32 = 162.0;

fn natural_id(ui: &Ui) -> Id {
    ui.unique_id().with("lucid-menu-natural")
}

/// The menu's box around `add`, which draws [`menu_item`]s. Every row gets the width of the widest.
pub fn menu_surface<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let part = &look(ui.ctx()).menu;
    surface(ui, part, &part.rest, |ui| {
        let id = natural_id(ui);
        let width: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(MENU_MIN);
        ui.data_mut(|d| d.insert_temp(id, MENU_MIN));
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(width);
        let out = add(ui);
        let natural: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(MENU_MIN);
        if (natural - width).abs() > 0.5 {
            ui.ctx().request_discard("menu width");
        }
        out
    })
    .inner
}

/// `.ctx-it`: one entry, with its shortcut `kbd` at the right (empty for none). Call it straight inside
/// [`menu_surface`] or [`context_menu`].
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "reads as egui's own `add_enabled`"
)]
pub fn menu_item(ui: &mut Ui, enabled: bool, label: &str, kbd: &str) -> Response {
    let l = look(ui.ctx());
    let (part, key) = (&l.menu_item, &l.menu_kbd);
    let m = part.margin();
    let ctx = ui.ctx().clone();
    let label_g = part.text.one_line(&ctx, label, Color32::PLACEHOLDER, 420.0);
    let kbd_g = key.text.one_line(&ctx, kbd, key.rest.text, 160.0);
    let gap = if kbd.is_empty() { 0.0 } else { part.gap };
    let natural = (label_g.size().x + gap + kbd_g.size().x + m.sum().x).ceil();
    let id = natural_id(ui);
    ui.data_mut(|d| {
        let widest = d.get_temp_mut_or_insert_with(id, || MENU_MIN);
        *widest = widest.max(natural);
    });
    let size = vec2(ui.available_width(), part.height());
    let entry = ui.add_enabled_ui(enabled, |ui| {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| {
            WidgetInfo::labeled(Role::MenuItem, enabled, format!("{label} {kbd}").trim_end())
        });
        let painted = paint_part(ui, rect, &resp, part, Chosen::No);
        let inner = rect - m;
        let at = pos2(inner.left(), inner.center().y - label_g.size().y / 2.0);
        painted
            .painter
            .galley_with_override_text_color(at, label_g, painted.text);
        let at = pos2(
            inner.right() - kbd_g.size().x,
            inner.center().y - kbd_g.size().y / 2.0,
        );
        painted.painter.galley(at, kbd_g, key.rest.text);
        resp
    });
    entry.inner
}

/// The kit's context menu on a secondary click on `resp`; `add` draws its [`menu_item`]s and calls
/// `ui.close()` when one was picked.
pub fn context_menu(resp: &Response, add: impl FnOnce(&mut Ui)) {
    popup_menu(Popup::context_menu(resp), add);
}

/// [`context_menu`] on a `popup` the caller anchored and opens itself.
pub(crate) fn popup_menu(popup: Popup<'_>, add: impl FnOnce(&mut Ui)) {
    popup
        .frame(Frame::NONE)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .info(egui::UiStackInfo::new(egui::UiKind::Menu).with_tag_value(
            MenuConfig::MENU_CONFIG_TAG,
            MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside),
        ))
        .show(|ui| menu_surface(ui, add));
}

/// Widest the tip's text gets: `max-width:248px` less its padding and border.
const TIP_TEXT: f32 = 224.0;

/// `#tip`: shows `text` (`Title|Description`) when `resp` is hovered, above it with an arrow; below when there
/// is no room, and to the right of a narrow target at the window's left edge (the rail).
pub fn tip(resp: Response, text: &str) -> Response {
    let Tip { title, desc } = parse_tip(text);
    if title.is_empty() && desc.is_empty() {
        return resp;
    }
    let anchor = resp.rect;
    let mut t = Tooltip::for_enabled(&resp);
    let rail = anchor.left() < 130.0 && anchor.width() < 60.0;
    let align = if rail {
        RectAlign::RIGHT
    } else {
        RectAlign::TOP
    };
    t.popup = t
        .popup
        .frame(Frame::NONE)
        .gap(9.0)
        .align(align)
        .align_alternatives(&[
            RectAlign::BOTTOM,
            RectAlign::BOTTOM_START,
            RectAlign::BOTTOM_END,
        ]);
    t.show(|ui| tip_card(ui, &title, &desc, anchor));
    resp
}

/// The tip's card and its arrow towards `anchor`.
fn tip_card(ui: &mut Ui, title: &str, desc: &str, anchor: Rect) {
    let l = look(ui.ctx());
    let part = &l.tip;
    let style = SMALL.line(1.45);
    let ctx = ui.ctx().clone();
    let head = style.weight(600.0).wrapped(&ctx, title, l.txt, TIP_TEXT);
    let body = style.wrapped(&ctx, desc, l.txt_2, TIP_TEXT);
    let (mut size, mut body_y) = (vec2(0.0, 0.0), 0.0);
    if !title.is_empty() {
        size = head.size();
        body_y = size.y + 3.0;
    }
    if !desc.is_empty() {
        size = vec2(size.x.max(body.size().x), body_y + body.size().y);
    }
    let out = surface(ui, part, &part.rest, |ui| {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        resp.widget_info(|| {
            let text = if title.is_empty() {
                desc.to_owned()
            } else {
                format!("{title}. {desc}")
            };
            WidgetInfo::labeled(Role::Label, true, text)
        });
        if !title.is_empty() {
            ui.painter().galley(rect.min, head, l.txt);
        }
        if !desc.is_empty() {
            ui.painter()
                .galley(rect.min + vec2(0.0, body_y), body, l.txt_2);
        }
    });
    let card = out.response.rect;
    if let Some([a, tip, b]) = arrow_points(card, anchor) {
        let border = part.rest.border;
        ui.painter().add(Shape::convex_polygon(
            vec![a, tip, b],
            l.bg_4,
            egui::Stroke::NONE,
        ));
        ui.painter().line_segment([a, tip], border);
        ui.painter().line_segment([tip, b], border);
    }
}

/// The three points of the 9px square, turned 45 degrees, that peeks out of `card` towards `anchor`.
fn arrow_points(card: Rect, anchor: Rect) -> Option<[egui::Pos2; 3]> {
    const HALF: f32 = 6.0;
    let room = card.shrink(16.0);
    let x = anchor.center().x.clamp(
        room.left().min(card.center().x),
        room.right().max(card.center().x),
    );
    let y = card.center().y;
    Some(if card.bottom() <= anchor.top() {
        let base = card.bottom() - 1.0;
        [
            pos2(x - HALF, base),
            pos2(x, base + HALF),
            pos2(x + HALF, base),
        ]
    } else if card.top() >= anchor.bottom() {
        let base = card.top() + 1.0;
        [
            pos2(x - HALF, base),
            pos2(x, base - HALF),
            pos2(x + HALF, base),
        ]
    } else if card.left() >= anchor.right() {
        let base = card.left() + 1.0;
        [
            pos2(base, y - HALF),
            pos2(base - HALF, y),
            pos2(base, y + HALF),
        ]
    } else {
        return None;
    })
}
