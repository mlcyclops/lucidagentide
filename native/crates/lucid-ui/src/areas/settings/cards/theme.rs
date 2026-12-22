// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `theme` card (`secTheme`, P-THEME.1/.2): a tile grid of every base theme from
//! [`lucid_ui_kit::theme::THEMES`] plus the "Match system" tile. The stored choice comes from
//! `GET /api/settings` (`data.theme`) and a pick is saved with `POST /api/settings {theme}`
//! (`bridge.setTheme`). Painting the app in the picked theme is the shell's job: the card records
//! the pick and the shell needs a hook to apply it (see the lead's report).
//!
//! Special themes (the season calendar, its dropdown, backdrop selects and preview) are not drawn
//! here yet: they need `seasons.ts` ported to the kit first.

use egui::{
    Color32, CornerRadius, Rect, Response, Role, Sense, Stroke, StrokeKind, TextStyle,
    TextWrapMode, Theme, Ui, WidgetInfo, WidgetText, vec2,
};
use lucid_ui_kit::theme::{
    SYSTEM_THEME_ID, Scheme, ThemeDef, parse_color, resolve_theme, theme_groups,
};
use lucid_ui_kit::widgets::one_line_label;
use serde_json::{Value, json};

use super::chat_scroll::note;
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, ready, s};
use crate::areas::{AreaCtx, EngineCall};

const PATH: &str = "/api/settings";
/// `.theme-grid { grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)) }`.
const TILE_MIN_W: f32 = 220.0;
const TILE_H: f32 = 64.0;
const GAP: f32 = 8.0;
/// The "Match system" swatch: one chip from each side, so it reads as "either".
const SYSTEM_SWATCH: [&str; 3] = ["#0a0b0f", "#c64bd6", "#edeff6"];

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(ThemeCard {
        load: Fetch::new(PATH),
        save: Call::default(),
        pref: None,
    })
}

#[derive(Debug)]
struct ThemeCard {
    load: Fetch,
    save: Call,
    /// The stored choice (`themePref()`); "" when never chosen. Set from the GET, then by picks.
    pref: Option<String>,
}

/// One tile as `themeTile` draws it.
struct Tile<'a> {
    id: &'a str,
    label: &'a str,
    blurb: &'a str,
    swatch: [&'a str; 3],
}

impl<'a> From<&'a ThemeDef> for Tile<'a> {
    fn from(t: &'a ThemeDef) -> Self {
        Self {
            id: t.id,
            label: t.label,
            blurb: t.blurb,
            swatch: t.swatch,
        }
    }
}

/// Paints one tile into `rect`; the click and its accessible name (label, pressed state) ride on
/// the returned response.
fn tile(ui: &mut Ui, rect: Rect, t: &Tile<'_>, pref: &str) -> Response {
    let on = pref == t.id;
    let resp = ui.interact(rect, ui.scope_id().with(t.id), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, t.label));
    let vis = ui.visuals();
    let accent = vis.selection.stroke.color;
    let stroke = if on {
        Stroke::new(2.0, accent)
    } else if resp.hovered() {
        vis.widgets.hovered.bg_stroke
    } else {
        Stroke::new(1.0, vis.widgets.noninteractive.bg_stroke.color)
    };
    let fill = if on {
        vis.selection.bg_fill.gamma_multiply(0.35)
    } else {
        vis.widgets.inactive.weak_bg_fill
    };
    let p = ui.painter_at(rect);
    p.rect(
        rect,
        CornerRadius::same(8),
        fill,
        stroke,
        StrokeKind::Inside,
    );
    let inner = rect.shrink(10.0);
    // `.theme-sw`: three chips in a row.
    let chip = 14.0;
    for (i, c) in (0u8..).zip(t.swatch) {
        let x = inner.left() + f32::from(i) * (chip + 4.0);
        let r = Rect::from_min_size(egui::pos2(x, inner.top()), vec2(chip, chip));
        let col = parse_color(c).unwrap_or(Color32::GRAY);
        p.rect(
            r,
            CornerRadius::same(4),
            col,
            Stroke::new(1.0, vis.widgets.noninteractive.bg_stroke.color),
            StrokeKind::Inside,
        );
    }
    let text_w = inner.width();
    let name = WidgetText::from(egui::RichText::new(t.label).strong()).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        text_w - 3.0 * (chip + 4.0),
        TextStyle::Body,
    );
    let name_pos = egui::pos2(inner.left() + 3.0 * (chip + 4.0) + 2.0, inner.top() - 1.0);
    p.galley(name_pos, name, vis.strong_text_color());
    let blurb = WidgetText::from(t.blurb).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        text_w,
        TextStyle::Small,
    );
    let blurb_pos = egui::pos2(inner.left(), inner.bottom() - blurb.size().y);
    p.galley(blurb_pos, blurb, vis.weak_text_color());
    resp.on_hover_text(t.blurb)
}

/// `.theme-grid`: `auto-fill` columns at least [`TILE_MIN_W`] wide. Returns the picked id.
fn grid<'a>(ui: &mut Ui, tiles: &[Tile<'a>], pref: &str) -> Option<&'a str> {
    let w = ui.available_width();
    let cols = (((w + GAP) / (TILE_MIN_W + GAP)).floor()).max(1.0);
    let tile_w = (w - GAP * (cols - 1.0)) / cols;
    let mut picked = None;
    let mut col = 0.0;
    let mut row_top = ui.cursor().top();
    let left = ui.cursor().left();
    for t in tiles {
        if col >= cols {
            col = 0.0;
            row_top += TILE_H + GAP;
        }
        let rect = Rect::from_min_size(
            egui::pos2(left + col * (tile_w + GAP), row_top),
            vec2(tile_w, TILE_H),
        );
        if tile(ui, rect, t, pref).clicked() {
            picked = Some(t.id);
        }
        col += 1.0;
    }
    let rows_h = if tiles.is_empty() {
        0.0
    } else {
        row_top - ui.cursor().top() + TILE_H
    };
    ui.allocate_space(vec2(w, rows_h));
    picked
}

impl ThemeCard {
    fn pick(&mut self, ctx: &AreaCtx<'_>, id: &str) {
        // `pickTheme`: optimistic, the tile is on at once; the save is best effort (a cosmetic
        // setting never blocks on the network, and the original ignores a failed write).
        self.pref = Some(id.to_owned());
        self.save.send(
            ctx,
            EngineCall::post(PATH, json!({ "theme": id }).to_string()),
        );
    }
}

impl Card for ThemeCard {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let _ = self.save.poll();
        if self.pref.is_none() {
            let load = self.load.poll(ctx);
            let Some(v) = ready(ui, load) else { return };
            let data = v.get("data").unwrap_or(&Value::Null);
            self.pref = Some(s(data, "theme").to_owned());
        }
        let pref = self.pref.clone().unwrap_or_default();
        let os = if ui.ctx().system_theme() == Some(Theme::Light) {
            Scheme::Light
        } else {
            Scheme::Dark
        };
        let active = resolve_theme(Some(&pref), os);
        let scheme = if active.scheme == Scheme::Light {
            "light"
        } else {
            "dark"
        };
        let sys_blurb = format!("Follows your OS. Currently {scheme}.");
        let sys = Tile {
            id: SYSTEM_THEME_ID,
            label: "Match system",
            blurb: &sys_blurb,
            swatch: SYSTEM_SWATCH,
        };
        let mut picked = grid(ui, &[sys], &pref).map(str::to_owned);
        for (sch, themes) in theme_groups() {
            ui.add_space(10.0);
            one_line_label(
                ui,
                if sch == Scheme::Light {
                    "Light"
                } else {
                    "Dark"
                },
            );
            ui.add_space(4.0);
            let tiles: Vec<Tile<'_>> = themes.into_iter().map(Tile::from).collect();
            if let Some(id) = grid(ui, &tiles, &pref) {
                picked = Some(id.to_owned());
            }
        }
        if let Some(id) = picked {
            self.pick(ctx, &id);
        }
        ui.add_space(10.0);
        note(
            ui,
            "Applies instantly across the app, the code editor, and the trainer. LUCID defaults to \
             Lucid Dark. Match system follows your OS light/dark setting; picking a theme explicitly \
             pins it, so a change to your OS setting will no longer move it.",
        );
    }
}
