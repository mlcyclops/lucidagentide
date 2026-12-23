// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The card frame (`setCard` in `desktop/renderer/app.ts`): a bordered `.set-sec` whose header
//! button (`.set-coll-h`) shows the title, the muted sub and a chevron, and toggles the body.
//! Every card starts collapsed (user call, 2026-08-01); a deep link opens its target.

use egui::{Rect, Response, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{Fill, Gradient, fill_rect};
use lucid_ui_kit::parts::form::focus_visible;
use lucid_ui_kit::parts::surface;
use lucid_ui_kit::parts::thread::{chevron, turned};
use lucid_ui_kit::type_scale::{CAPTION, TypeStyle};

use super::nav::SettingsSection;

/// Collapsed header height (`#settings .set-coll-h { min-height: 44px }`).
pub(super) const HEADER_H: f32 = 44.0;
/// Gap between cards (`--set-gap-card`).
pub(super) const CARD_GAP: f32 = 12.0;
/// Inner padding (`--set-pad`).
const PAD: f32 = 14.0;
/// [`PAD`] as a frame margin.
const PAD_M: i8 = 14;
/// Gap between the blocks of a card (`--set-gap-row`).
pub(crate) const ROW_GAP: f32 = 10.0;
/// `.set-lbl`.
const TITLE: TypeStyle = CAPTION.spacing(1.3).upper();
/// `.set-sub` beside it.
const SUB: TypeStyle = CAPTION.weight(600.0).spacing(0.0);

/// Whether a card's body shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fold {
    /// Header only (every card starts so).
    Collapsed,
    /// Header and body.
    Open,
    /// Not collapsible (`setCard(..., false)`): a plain title and the body, always.
    Fixed,
}

/// How a card's border is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// The normal soft border.
    Plain,
    /// The accent border a deep link lands with (`.set-flash`).
    Flash,
}

/// A card drawn in a pass: `(name, rect, collapsed header height)`. Tests hand these to the kit's
/// box audit (`lucid_ui_kit::audit::report_card`, which this crate only sees with `kittest`).
pub type DrawnCard = (String, Rect, Option<f32>);

#[derive(Clone, Default)]
struct Drawn {
    pass: u64,
    cards: Vec<DrawnCard>,
}

fn drawn_id() -> egui::Id {
    egui::Id::unique("lucid-settings-cards")
}

/// The cards drawn in the context's last pass, in draw order. Read between passes the counter
/// has already moved on, so the last pass is the current number or the one before it.
pub fn drawn_cards(ctx: &egui::Context) -> Vec<DrawnCard> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<Drawn>(drawn_id()))
        .filter(|d| d.pass + 1 >= pass)
        .map(|d| d.cards)
        .unwrap_or_default()
}

/// Draws one card; returns the header's response (pressed: toggle; scroll and focus target).
pub(super) fn card(
    ui: &mut Ui,
    s: &SettingsSection,
    sub: &str,
    fold: Fold,
    look_: Look,
    body: impl FnOnce(&mut Ui),
) -> Response {
    let l = look(ui.ctx());
    if fold == Fold::Fixed {
        // `.set-sec`: no box, a title with its accent tick, then the body.
        let top = ui.cursor().top();
        let h = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                let h = plain_title(ui, s, sub);
                ui.scope(body);
                h
            })
            .inner;
        let rect = Rect::from_min_max(pos2(h.rect.left(), top), ui.min_rect().max);
        report(ui, s, rect, None);
        return h;
    }
    let open = fold == Fold::Open;
    let part = if s.sec == "personal" {
        &l.settings_personal
    } else {
        &l.settings_card
    };
    let face = if open { &part.selected } else { &part.rest };
    let out = surface(ui, part, face, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let h = header(ui, s, sub, fold, look_);
        if open {
            let pad = egui::Margin {
                left: PAD_M,
                right: PAD_M,
                top: 0,
                bottom: PAD_M,
            };
            egui::Frame::new().inner_margin(pad).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, ROW_GAP);
                body(ui);
            });
        }
        h
    });
    report(ui, s, out.response.rect, (!open).then_some(HEADER_H));
    out.inner
}

fn report(ui: &Ui, s: &SettingsSection, rect: Rect, collapsed: Option<f32>) {
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|d| {
        let reg = d.get_temp_mut_or_default::<Drawn>(drawn_id());
        if reg.pass != pass {
            reg.pass = pass;
            reg.cards.clear();
        }
        reg.cards
            .push((format!("card \"{}\"", s.title), rect, collapsed));
    });
}

/// `.set-lbl` of a card that does not fold.
fn plain_title(ui: &mut Ui, s: &SettingsSection, sub: &str) -> Response {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), TITLE.line_px());
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, s.title));
    let bar = Rect::from_center_size(pos2(rect.left() + 1.0, rect.center().y), vec2(2.0, 11.0));
    let fade = Gradient::linear(
        180.0,
        l.accent_2.gamma_multiply(0.55),
        l.accent.gamma_multiply(0.55),
    );
    fill_rect(ui.painter(), bar, 1.0, &Fill::Gradient(fade));
    title(ui, rect.with_min_x(rect.left() + 10.0), s, sub);
    resp
}

/// Title and sub on one line, cut together (AGENTS.md invariant 11).
fn title(ui: &Ui, rect: Rect, s: &SettingsSection, sub: &str) {
    let l = look(ui.ctx());
    let mut job = TITLE.job(ui.ctx(), s.title, l.txt_3, f32::INFINITY);
    if !sub.is_empty() {
        job.append(sub, 8.0, SUB.format(ui.ctx(), l.txt_4));
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let g = ui.painter().layout_job(job);
    let at = pos2(rect.left(), rect.center().y - g.size().y / 2.0);
    ui.painter().galley(at, g, l.txt_3);
}

/// The header button (`.set-coll-h`). Its accessible name is the title; expanded state rides on
/// `selected`.
fn header(ui: &mut Ui, s: &SettingsSection, sub: &str, fold: Fold, look_: Look) -> Response {
    const CHEVRON: f32 = 15.0;
    let l = look(ui.ctx());
    let open = fold == Fold::Open;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), Sense::click());
    lucid_ui_kit::clip::report_padded(ui.ctx(), rect);
    let enabled = resp.enabled();
    resp.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Button, enabled, s.title);
        info.selected = Some(open);
        info
    });
    // Before the visibility check: the turn goes on while the header is scrolled away.
    let turn = 2.0 * turned(ui.ctx(), resp.id, open);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let part = &l.settings_head;
    let hovered = resp.hovered();
    if resp.is_pointer_button_down_on() {
        part.pressed.paint(ui.painter(), rect);
    } else if hovered {
        part.hover.paint(ui.painter(), rect);
    }
    if look_ == Look::Flash || (resp.has_focus() && focus_visible(ui)) {
        let ring = egui::Stroke::new(2.0, l.accent_2);
        let kind = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(rect, 10.0, ring, kind);
    }
    let at = Rect::from_center_size(
        pos2(rect.right() - PAD - CHEVRON / 2.0, rect.center().y),
        egui::Vec2::splat(CHEVRON),
    );
    let color = lucid_ui_kit::paint::mix(l.txt_2, f32::from(u8::from(hovered)), l.txt_4);
    chevron(ui.painter(), at, turn, color);
    let room = Rect::from_min_max(
        pos2(rect.left() + PAD, rect.top()),
        pos2(at.left() - 10.0, rect.bottom()),
    );
    title(ui, room, s, sub);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
