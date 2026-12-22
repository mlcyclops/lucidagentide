// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The card frame (`setCard` in `desktop/renderer/app.ts`): a bordered `.set-sec` whose header
//! button (`.set-coll-h`) shows the title, the muted sub and a chevron, and toggles the body.
//! Every card starts collapsed (user call, 2026-08-01); a deep link opens its target.

use egui::{
    Color32, CornerRadius, Frame, Margin, Rect, Response, Role, Sense, Stroke, TextStyle, Ui,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;

use super::nav::SettingsSection;

/// Collapsed header height (`#settings .set-coll-h { min-height: 44px }`).
pub(super) const HEADER_H: f32 = 44.0;
/// Gap between cards (`--set-gap-card`).
pub(super) const CARD_GAP: f32 = 10.0;
/// Inner padding (`--set-pad`).
const PAD: f32 = 14.0;
/// [`PAD`] as a frame margin.
const PAD_M: i8 = 14;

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

fn tok(p: &Palette, name: &str, fallback: Color32) -> Color32 {
    p.color(name).unwrap_or(fallback)
}

/// Draws one card; returns the header's response (pressed: toggle; scroll and focus target).
pub(super) fn card(
    ui: &mut Ui,
    p: &Palette,
    s: &SettingsSection,
    sub: &str,
    fold: Fold,
    look: Look,
    body: impl FnOnce(&mut Ui),
) -> Response {
    let open = fold != Fold::Collapsed;
    let flash = look == Look::Flash;
    let line = if flash {
        tok(p, "accent-2", ui.visuals().selection.stroke.color)
    } else {
        tok(
            p,
            "line-soft",
            ui.visuals().widgets.noninteractive.bg_stroke.color,
        )
    };
    let inner = Frame::new()
        .fill(tok(p, "bg-1", ui.visuals().faint_bg_color))
        .stroke(Stroke::new(if flash { 2.0 } else { 1.0 }, line))
        .corner_radius(CornerRadius::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let h = header(ui, p, s, sub, fold);
            if open {
                Frame::new()
                    .inner_margin(Margin {
                        left: PAD_M,
                        right: PAD_M,
                        top: 0,
                        bottom: PAD_M,
                    })
                    .show(ui, body);
            }
            h
        });
    let pass = ui.ctx().cumulative_pass_nr();
    let rect = inner.response.rect;
    ui.ctx().data_mut(|d| {
        let reg = d.get_temp_mut_or_default::<Drawn>(drawn_id());
        if reg.pass != pass {
            reg.pass = pass;
            reg.cards.clear();
        }
        reg.cards.push((
            format!("card \"{}\"", s.title),
            rect,
            (fold == Fold::Collapsed).then_some(HEADER_H),
        ));
    });
    inner.inner
}

/// The header button: title and sub on one line, ellipsized together (invariant 11), chevron on
/// the right. Its accessible name is the title; expanded state rides on `selected`.
fn header(ui: &mut Ui, p: &Palette, s: &SettingsSection, sub: &str, fold: Fold) -> Response {
    let open = fold == Fold::Open;
    let fixed = fold == Fold::Fixed;
    let sense = if fixed {
        Sense::hover()
    } else {
        Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), sense);
    let enabled = resp.enabled();
    resp.widget_info(|| {
        if fixed {
            return WidgetInfo::labeled(Role::Label, enabled, s.title);
        }
        let mut info = WidgetInfo::labeled(Role::Button, enabled, s.title);
        info.selected = Some(open);
        info
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let painter = ui.painter_at(rect);
    if resp.hovered() && !fixed {
        painter.rect_filled(
            rect,
            10.0,
            tok(p, "bg-2", ui.visuals().widgets.hovered.bg_fill),
        );
    }
    if resp.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.0),
            10.0,
            Stroke::new(2.0, tok(p, "accent-2", ui.visuals().selection.stroke.color)),
            egui::StrokeKind::Inside,
        );
    }
    let txt = tok(p, "txt", ui.visuals().text_color());
    let weak = tok(p, "txt-4", ui.visuals().weak_text_color());
    let font = TextStyle::Body.resolve(ui.style());
    let chev_w = if fixed { 0.0 } else { 22.0 };
    let max_w = (rect.width() - 2.0 * PAD - chev_w).max(0.0);
    let mut job = egui::text::LayoutJob::default();
    job.append(
        s.title,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::new(font.size, egui::FontFamily::Proportional),
            color: txt,
            ..Default::default()
        },
    );
    if !sub.is_empty() {
        job.append(
            sub,
            8.0,
            egui::TextFormat {
                font_id: egui::FontId::new(font.size - 1.5, egui::FontFamily::Proportional),
                color: weak,
                ..Default::default()
            },
        );
    }
    job.wrap.max_width = max_w;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let y = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(rect.left() + PAD, y), galley, txt);
    if fixed {
        return resp;
    }
    // The chevron (`icon("chevron")`): points down when collapsed, up when open.
    let c = pos2(rect.right() - PAD - chev_w / 2.0, rect.center().y);
    let dy = if open { -2.5 } else { 2.5 };
    painter.line(
        vec![
            pos2(c.x - 5.0, c.y - dy),
            pos2(c.x, c.y + dy),
            pos2(c.x + 5.0, c.y - dy),
        ],
        Stroke::new(1.5, if resp.hovered() { txt } else { weak }),
    );
    resp
}
