// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `theme` card (`secTheme`, P-THEME.1/.2): a tile grid of every base theme from
//! [`lucid_ui_kit::theme::THEMES`] plus the "Match system" tile. The stored choice comes from
//! `GET /api/settings` (`data.theme`) and a pick is saved with `POST /api/settings {theme}`
//! (`bridge.setTheme`). Painting the app in the picked theme is the shell's job: the card records
//! the pick and the shell needs a hook to apply it (see the lead's report).
//!
//! Special themes (`secSeason`, P-SEASON.1): the calendar checkbox, the "Today:"/"Next up:" line,
//! the season listbox and the backdrop selects. Their prefs (`lucid.season.auto/pick/scene/where`)
//! are engine-kept UI preferences: read from `GET /api/ui/prefs` and saved with
//! `POST /api/ui/prefs {key, value}` (`null` removes, as `setSeasonPref` does). Painting the season
//! and its backdrop is the shell's job (see the lead's report). The animated preview tile needs the
//! shell's backdrop renderer and is not drawn.

use egui::{
    Color32, CornerRadius, Id, Key, Rect, Response, Role, Sense, Stroke, StrokeKind, TextStyle,
    TextWrapMode, Theme, Ui, WidgetInfo, WidgetText, vec2,
};
use lucid_ui_kit::theme::THEMES;
use lucid_ui_kit::theme::{
    SYSTEM_THEME_ID, Scheme, ThemeDef, parse_color, resolve_theme, theme_groups,
};
use lucid_ui_kit::widgets::{ToastOpts, one_line_label};
use serde_json::{Value, json};

use super::super::form::note;
use super::chat_scroll::select_row;
use super::notifications::ui_pref;
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, ready, s};
use crate::areas::{AreaCtx, EngineCall};

const PATH: &str = "/api/settings";
const UI_PREFS: &str = "/api/ui/prefs";
/// `SEASON_AUTO_KEY`, `SEASON_PICK_KEY`, `SEASON_SCENE_KEY`, `SEASON_WHERE_KEY`.
const SEASON_KEYS: [&str; 4] = [
    "lucid.season.auto",
    "lucid.season.pick",
    "lucid.season.scene",
    "lucid.season.where",
];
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
        ui_prefs: Fetch::new(UI_PREFS),
        season_saves: Default::default(),
        season_loaded: false,
        save: Call::default(),
        pref: None,
        season: seasons::Prefs::default(),
        scene: "",
        place: "stage",
        menu_open: false,
        focus_to: None,
        day: 0,
    })
}

/// egui temp-data key holding the day number (days since 1970-01-01) the card treats as today.
/// Unset, today is the UTC calendar day. ponytail: UTC, not local (no local-time source in lucid-ui
/// yet); near midnight the day can differ from the Electron app's local `dayOf`.
pub(in crate::areas::settings) const TODAY_KEY: &str = "lucid.settings.today";

fn today(ui: &Ui) -> i64 {
    ui.ctx()
        .data(|d| d.get_temp::<i64>(Id::unique(TODAY_KEY)))
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs() / 86_400).unwrap_or(0))
        })
}

#[derive(Debug)]
struct ThemeCard {
    load: Fetch,
    ui_prefs: Fetch,
    /// One save per key in [`SEASON_KEYS`], so a second action never drops the first's reply.
    season_saves: [Call; 4],
    /// Whether the season prefs were taken from the engine yet.
    season_loaded: bool,
    save: Call,
    /// The stored choice (`themePref()`); "" when never chosen. Set from the GET, then by picks.
    pref: Option<String>,
    /// `seasonPrefs()` (calendar switch and pinned season).
    season: seasons::Prefs,
    /// Backdrop pref: "" (match the theme), a scene id, or "none".
    scene: &'static str,
    /// `stage` or `everywhere`.
    place: &'static str,
    menu_open: bool,
    /// The listbox row (0 = None) to focus when it is next drawn, or `usize::MAX` for the trigger.
    focus_to: Option<usize>,
    /// Today's day number, refreshed each frame.
    day: i64,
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
            Stroke::new(1.0, vis.weak_text_color().gamma_multiply(0.6)),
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

/// The swatch of the palette a season names (`seasonSwatch`).
fn season_swatch(s: &seasons::Season) -> [&'static str; 3] {
    THEMES
        .iter()
        .find(|t| t.id == s.palette)
        .map_or(["", "", ""], |t| t.swatch)
}

/// One `.season-opt` row (or the trigger): chips, name, kind, dates, blurb.
struct Row<'a> {
    id: Id,
    /// Accessible name when it differs from the painted name (the trigger).
    a11y: &'a str,
    on: bool,
    name: &'a str,
    kind: &'a str,
    when: &'a str,
    blurb: &'a str,
    swatch: [&'a str; 3],
}

const ROW_H: f32 = 44.0;

fn season_row(ui: &mut Ui, r: &Row<'_>, role: Role) -> Response {
    let on = r.on;
    let name = if r.a11y.is_empty() { r.name } else { r.a11y };
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
    let resp = ui.interact(rect, r.id, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(role, true, on, name));
    let vis = ui.visuals();
    let stroke = if resp.has_focus() || on {
        Stroke::new(1.5, vis.selection.stroke.color)
    } else if resp.hovered() {
        vis.widgets.hovered.bg_stroke
    } else {
        Stroke::new(1.0, vis.widgets.noninteractive.bg_stroke.color)
    };
    let p = ui.painter_at(rect);
    p.rect(
        rect,
        CornerRadius::same(6),
        vis.widgets.inactive.weak_bg_fill,
        stroke,
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(10.0, 6.0));
    let chip = 12.0;
    for (i, c) in (0u8..).zip(r.swatch) {
        let x = inner.left() + f32::from(i) * (chip + 3.0);
        let cr = Rect::from_min_size(egui::pos2(x, inner.top() + 1.0), vec2(chip, chip));
        if let Some(col) = parse_color(c) {
            p.rect(
                cr,
                CornerRadius::same(3),
                col,
                Stroke::new(1.0, vis.weak_text_color().gamma_multiply(0.6)),
                StrokeKind::Inside,
            );
        } else {
            p.rect_stroke(
                cr,
                CornerRadius::same(3),
                Stroke::new(1.0, vis.weak_text_color()),
                StrokeKind::Inside,
            );
        }
    }
    let x0 = inner.left() + 3.0 * (chip + 3.0) + 4.0;
    let right = format!(
        "{}{}{}",
        r.kind,
        if r.kind.is_empty() { "" } else { "  " },
        r.when
    );
    let rg = WidgetText::from(right).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (inner.width() * 0.45).max(40.0),
        TextStyle::Small,
    );
    let rw = rg.size().x;
    p.galley(
        egui::pos2(inner.right() - rw, inner.top()),
        rg,
        vis.weak_text_color(),
    );
    let ng = WidgetText::from(egui::RichText::new(r.name).strong()).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (inner.right() - rw - 8.0 - x0).max(20.0),
        TextStyle::Body,
    );
    p.galley(
        egui::pos2(x0, inner.top() - 2.0),
        ng,
        vis.strong_text_color(),
    );
    let bg = WidgetText::from(r.blurb).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        inner.width(),
        TextStyle::Small,
    );
    let by = inner.bottom() - bg.size().y;
    p.galley(egui::pos2(inner.left(), by), bg, vis.weak_text_color());
    resp
}

impl ThemeCard {
    /// `uiPrefs.setItem`/`removeItem` for season key `i` (an empty value removes it).
    fn put(&mut self, ctx: &AreaCtx<'_>, i: usize, value: &str) {
        let v = if value.is_empty() {
            Value::Null
        } else {
            json!(value)
        };
        let body = json!({ "key": SEASON_KEYS[i], "value": v }).to_string();
        self.season_saves[i].send(ctx, EngineCall::post(UI_PREFS, body));
    }

    /// Takes the season prefs from the engine reply, once.
    fn load_season(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        for c in &mut self.season_saves {
            let _ = c.poll();
        }
        if self.season_loaded {
            return true;
        }
        let load = self.ui_prefs.poll(ctx);
        let Some(v) = ready(ui, load) else {
            return false;
        };
        let get = |i: usize| ui_pref(v, SEASON_KEYS[i]).unwrap_or("");
        self.season = seasons::Prefs {
            auto: get(0) == "1",
            pick: get(1).to_owned(),
        };
        let scene = get(2);
        self.scene = std::iter::once("none")
            .chain(seasons::SCENES.iter().map(|(id, _)| *id))
            .find(|s| *s == scene)
            .unwrap_or("");
        self.place = if get(3) == "everywhere" {
            "everywhere"
        } else {
            "stage"
        };
        self.season_loaded = true;
        true
    }

    /// `secSeason`: the Special themes block under the tiles.
    fn season_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        one_line_label(ui, "Special themes");
        ui.add_space(4.0);
        if !self.load_season(ui, ctx) {
            return;
        }
        let day = self.day;
        if ui
            .add(egui::Checkbox::new(
                &mut self.season.auto,
                egui::RichText::new("Change with U.S. holidays and events").strong(),
            ))
            .changed()
        {
            self.put(ctx, 0, if self.season.auto { "1" } else { "" });
        }
        ui.label(
            egui::RichText::new(
                "Switches to the special theme for today's holiday or event month, then back to \
                 your theme when it ends.",
            )
            .weak(),
        );
        let status = if let Some(live) = seasons::active(day) {
            let tail = if self.season.auto {
                ""
            } else {
                ". Turn this on to switch to it."
            };
            format!("Today: {} ({}){tail}", live.label, seasons::when(live, day))
        } else if let Some((s, w)) = seasons::next_up(day) {
            format!("Next up: {}, {}.", s.label, seasons::range_label(w))
        } else {
            String::new()
        };
        if !status.is_empty() {
            ui.add_space(4.0);
            one_line_label(ui, &status);
        }
        ui.add_space(6.0);
        let auto = self.season.auto;
        let none_name = if auto { "Follow the calendar" } else { "None" };
        let none_when = if auto { "Automatic" } else { "Your theme" };
        let pinned = seasons::by_id(&self.season.pick);
        let trig = match pinned {
            Some(s) => Row {
                id: Id::unique("season-trigger"),
                a11y: "Choose a special theme",
                on: self.menu_open,
                name: s.label,
                kind: "",
                when: "Pinned",
                blurb: s.blurb,
                swatch: season_swatch(s),
            },
            None => Row {
                id: Id::unique("season-trigger"),
                a11y: "Choose a special theme",
                on: self.menu_open,
                name: none_name,
                kind: "",
                when: none_when,
                blurb: if auto {
                    "Today's holiday or event month, then your own theme."
                } else {
                    "Keep your own theme."
                },
                swatch: ["", "", ""],
            },
        };
        // The trigger is named for what it does; the pick it shows is drawn.
        let t = season_row(ui, &trig, Role::ComboBox);
        if self.focus_to == Some(usize::MAX) {
            t.request_focus();
            self.focus_to = None;
        }
        if t.clicked() {
            self.menu_open = !self.menu_open;
            if self.menu_open {
                let at = pinned.map_or(0, |p| {
                    seasons::SEASONS
                        .iter()
                        .position(|s| s.id == p.id)
                        .map_or(0, |i| i + 1)
                });
                self.focus_to = Some(at);
            }
        }
        if self.menu_open && self.menu(ui, day, none_name, none_when) {
            let pick = self.season.pick.clone();
            self.put(ctx, 1, &pick);
        }
        ui.add_space(8.0);
        self.backdrop_ui(ui, ctx);
    }

    /// The Backdrop and Show it selects.
    fn backdrop_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let mut scenes: Vec<(&'static str, &'static str)> = vec![("", "Match the theme")];
        scenes.extend_from_slice(seasons::SCENES);
        scenes.push(("none", "No backdrop"));
        if select_row(ui, "Backdrop", &mut self.scene, &scenes) {
            self.put(ctx, 2, self.scene);
        }
        ui.add_space(6.0);
        if select_row(
            ui,
            "Show it",
            &mut self.place,
            &[
                ("stage", "On the LUCID Agent stage"),
                ("everywhere", "Behind every chat"),
            ],
        ) {
            // `stage` is the default and is stored as a removal.
            let v = if self.place == "everywhere" {
                "everywhere"
            } else {
                ""
            };
            self.put(ctx, 3, v);
        }
    }

    /// The `#seasonMenu` listbox: arrow keys move, Escape folds it back to the trigger. Returns
    /// true when a row was picked (the pin changed hands).
    fn menu(&mut self, ui: &mut Ui, day: i64, none_name: &str, none_when: &str) -> bool {
        let auto = self.season.auto;
        let whens: Vec<String> = seasons::SEASONS
            .iter()
            .map(|s| seasons::when(s, day))
            .collect();
        let mut rows = vec![Row {
            id: Id::unique(("season-opt", 0usize)),
            a11y: "",
            on: self.season.pick.is_empty(),
            name: none_name,
            kind: "",
            when: none_when,
            blurb: if auto {
                "Today's holiday or event month, then your own theme."
            } else {
                "Keep your own theme."
            },
            swatch: ["", "", ""],
        }];
        for (i, (s, w)) in seasons::SEASONS.iter().zip(&whens).enumerate() {
            rows.push(Row {
                id: Id::unique(("season-opt", i + 1)),
                a11y: "",
                on: self.season.pick == s.id,
                name: s.label,
                kind: if s.kind == seasons::Kind::Holiday {
                    "Holiday"
                } else {
                    "Event"
                },
                when: w,
                blurb: s.blurb,
                swatch: season_swatch(s),
            });
        }
        let ids: Vec<&str> = std::iter::once("")
            .chain(seasons::SEASONS.iter().map(|s| s.id))
            .collect();
        let mut picked = None;
        let mut focused = None;
        let want = self.focus_to;
        let mut consumed = false;
        ui.indent("season-menu", |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for (i, (r, id)) in rows.iter().zip(&ids).enumerate() {
                let resp = season_row(ui, r, Role::ListBoxOption);
                if want == Some(i) {
                    resp.request_focus();
                    consumed = true;
                }
                if resp.has_focus() {
                    focused = Some(i);
                }
                if resp.clicked() {
                    picked = Some(*id);
                }
            }
        });
        if consumed {
            self.focus_to = None;
        }
        if let Some(i) = focused {
            let (down, up) = ui.input_mut(|inp| {
                (
                    inp.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                    inp.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                )
            });
            let to = if down {
                Some((i + 1).min(rows.len() - 1))
            } else if up {
                Some(i.saturating_sub(1))
            } else {
                None
            };
            if let Some(to) = to {
                self.focus_to = Some(to);
            }
        }
        // Escape folds the listbox back to the trigger (egui drops focus on Escape first, so this
        // does not wait for a focused row).
        if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.menu_open = false;
            self.focus_to = Some(usize::MAX);
        }
        let Some(id) = picked else { return false };
        self.menu_open = false;
        id.clone_into(&mut self.season.pick);
        self.focus_to = Some(usize::MAX);
        true
    }

    fn pick(&mut self, ctx: &AreaCtx<'_>, id: &str) {
        // `pickTheme`: optimistic, the tile is on at once; the save is best effort (a cosmetic
        // setting never blocks on the network, and the original ignores a failed write).
        self.pref = Some(id.to_owned());
        ctx.set_theme(id);
        let (after, off) = seasons::after_theme_pick(&self.season, self.day);
        if off.is_some() {
            // `pickTheme` removes the pin, and the calendar key whenever the result has it off.
            if !after.auto {
                self.put(ctx, 0, "");
            }
            self.put(ctx, 1, "");
        }
        self.season = after;
        if let Some(s) = off {
            ctx.toast(
                ToastOpts::new(
                    format!("{} theme turned off", s.label),
                    "Your theme pick replaces the special theme. Turn it back on under Special themes.",
                )
                .timeout(5000.0),
            );
        }
        self.save.send(
            ctx,
            EngineCall::post(PATH, json!({ "theme": id }).to_string()),
        );
    }
}

impl Card for ThemeCard {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let _ = self.save.poll();
        self.day = today(ui);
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
        ui.add_space(10.0);
        self.season_ui(ui, ctx);
    }
}

/// The season calendar, a port of the pure `desktop/renderer/seasons.ts` (P-SEASON.1, ADR-0525).
/// Kept private to this card until the kit takes it (the shell needs it too, to paint seasons).
/// Pinned by the goldens from `native/fixtures/lucid-ui/settings/appear1/gen.ts`.
mod seasons {
    /// `SeasonKind`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Kind {
        Holiday,
        Event,
    }

    /// `DayRange`: inclusive local calendar days as day numbers; `peak` is the day itself.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct DayRange {
        pub(super) start: i64,
        pub(super) end: i64,
        pub(super) peak: Option<i64>,
    }

    /// `SeasonDef`.
    #[derive(Debug)]
    pub(super) struct Season {
        pub(super) id: &'static str,
        pub(super) label: &'static str,
        pub(super) kind: Kind,
        pub(super) palette: &'static str,
        pub(super) blurb: &'static str,
        pub(super) when: &'static str,
        windows: fn(i32) -> Vec<DayRange>,
    }

    /// `dayNum`: days since 1970-01-01 of a proleptic Gregorian date (Hinnant's `days_from_civil`).
    pub(super) fn day_num(y: i32, m: u32, d: u32) -> i64 {
        let (y, m) = if m > 12 { (y + 1, m - 12) } else { (y, m) };
        let y = i64::from(if m <= 2 { y - 1 } else { y });
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (i64::from(m) + 9) % 12;
        let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// `dateOf`: the (y, m, d) of a day number.
    pub(super) fn date_of(day: i64) -> (i64, usize, i64) {
        let z = day + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        (y, usize::try_from(m).unwrap_or(1), d)
    }

    /// Day of week, 0 = Sunday (1970-01-01 was a Thursday).
    fn dow(day: i64) -> i64 {
        (day + 4).rem_euclid(7)
    }

    const SUN: i64 = 0;
    const MON: i64 = 1;
    const THU: i64 = 4;

    /// `nthWeekday`: the nth (1-based) `dow` of a month; n = -1 is the last one.
    pub(super) fn nth_weekday(y: i32, m: u32, want: i64, n: i64) -> i64 {
        if n > 0 {
            let first = day_num(y, m, 1);
            return first + (want - dow(first) + 7) % 7 + (n - 1) * 7;
        }
        let last = day_num(y, m + 1, 1) - 1;
        last - (dow(last) - want + 7) % 7
    }

    /// `easter`: the anonymous Gregorian computus.
    pub(super) fn easter(year: i32) -> i64 {
        let golden = year % 19;
        let cent = year / 100;
        let yic = year % 100;
        let cent_q = cent / 4;
        let cent_r = cent % 4;
        let corr_f = (cent + 8) / 25;
        let corr_g = (cent - corr_f + 1) / 3;
        let epact = (19 * golden + cent - cent_q - corr_g + 15) % 30;
        let yic_q = yic / 4;
        let yic_r = yic % 4;
        let wday = (32 + 2 * cent_r + 2 * yic_q - epact - yic_r) % 7;
        let shift = (golden + 11 * epact + 22 * wday) / 451;
        let month = (epact + wday - 7 * shift + 114) / 31;
        let day = (epact + wday - 7 * shift + 114) % 31 + 1;
        day_num(
            year,
            u32::try_from(month).unwrap_or(4),
            u32::try_from(day).unwrap_or(1),
        )
    }

    fn election_day(y: i32) -> i64 {
        nth_weekday(y, 11, MON, 1) + 1
    }

    fn super_bowl(y: i32) -> i64 {
        nth_weekday(y, 2, SUN, 2)
    }

    fn fixed(
        y: i32,
        (m1, d1): (u32, u32),
        (m2, d2): (u32, u32),
        peak: Option<u32>,
    ) -> Vec<DayRange> {
        vec![DayRange {
            start: day_num(y, m1, d1),
            end: day_num(y, m2, d2),
            peak: peak.map(|p| day_num(y, m2, p)),
        }]
    }

    fn long_weekend(monday: i64) -> Vec<DayRange> {
        vec![DayRange {
            start: monday - 3,
            end: monday,
            peak: Some(monday),
        }]
    }

    fn lead_in(start: i64, day: i64) -> Vec<DayRange> {
        vec![DayRange {
            start,
            end: day,
            peak: Some(day),
        }]
    }

    /// `SEASONS`, in calendar order.
    pub(super) static SEASONS: &[Season] = &[
        Season {
            id: "new-year",
            label: "New Year's",
            kind: Kind::Holiday,
            palette: "gilded",

            blurb: "LUCID pops a confetti cannon under midnight fireworks.",
            when: "Dec 31 to Jan 2",
            windows: |y| {
                vec![DayRange {
                    start: day_num(y, 12, 31),
                    end: day_num(y + 1, 1, 2),
                    peak: Some(day_num(y + 1, 1, 1)),
                }]
            },
        },
        Season {
            id: "mlk-day",
            label: "MLK Jr. Day",
            kind: Kind::Holiday,
            palette: "dawn",

            blurb: "LUCID releases a white dove into the sunrise.",
            when: "3rd Monday of January",
            windows: |y| long_weekend(nth_weekday(y, 1, MON, 3)),
        },
        Season {
            id: "super-bowl",
            label: "Super Bowl",
            kind: Kind::Event,
            palette: "gridiron",

            blurb: "A football spirals in and LUCID slices it clean in half.",
            when: "The four weeks to the big game",
            windows: |y| {
                let g = super_bowl(y);
                lead_in(g - 27, g)
            },
        },
        Season {
            id: "valentines",
            label: "Valentine's Day",
            kind: Kind::Holiday,
            palette: "rosewood",

            blurb: "LUCID throws a heart-shaped shuriken.",
            when: "Feb 10 to 14",
            windows: |y| fixed(y, (2, 10), (2, 14), Some(14)),
        },
        Season {
            id: "presidents-day",
            label: "Presidents' Day",
            kind: Kind::Holiday,
            palette: "liberty",

            blurb: "LUCID tips a tall stovepipe hat.",
            when: "3rd Monday of February",
            windows: |y| long_weekend(nth_weekday(y, 2, MON, 3)),
        },
        Season {
            id: "st-patricks",
            label: "St. Patrick's Day",
            kind: Kind::Holiday,
            palette: "shamrock",

            blurb: "LUCID finds a pot of gold at the end of the rainbow.",
            when: "Mar 14 to 17",
            windows: |y| fixed(y, (3, 14), (3, 17), Some(17)),
        },
        Season {
            id: "easter",
            label: "Easter",
            kind: Kind::Holiday,
            palette: "pastel",

            blurb: "LUCID hunts for a painted egg in the spring grass.",
            when: "Palm Sunday to Easter Monday",
            windows: |y| {
                let e = easter(y);
                vec![DayRange {
                    start: e - 7,
                    end: e + 1,
                    peak: Some(e),
                }]
            },
        },
        Season {
            id: "mothers-day",
            label: "Mother's Day",
            kind: Kind::Event,
            palette: "blossom",

            blurb: "LUCID presents a bouquet under drifting petals.",
            when: "May 1 to Mother's Day",
            windows: |y| lead_in(day_num(y, 5, 1), nth_weekday(y, 5, SUN, 2)),
        },
        Season {
            id: "memorial-day",
            label: "Memorial Day",
            kind: Kind::Holiday,
            palette: "honor",

            blurb: "LUCID stands and salutes as eagles circle the valley.",
            when: "Last Monday of May",
            windows: |y| long_weekend(nth_weekday(y, 5, MON, -1)),
        },
        Season {
            id: "fathers-day",
            label: "Father's Day",
            kind: Kind::Event,
            palette: "harbor",

            blurb: "LUCID casts a line off the beach and reels one in.",
            when: "June 1 to Father's Day",
            windows: |y| lead_in(day_num(y, 6, 1), nth_weekday(y, 6, SUN, 3)),
        },
        Season {
            id: "juneteenth",
            label: "Juneteenth",
            kind: Kind::Holiday,
            palette: "jubilee",

            blurb: "LUCID lights a sparkler to celebrate freedom.",
            when: "Jun 17 to 19",
            windows: |y| fixed(y, (6, 17), (6, 19), Some(19)),
        },
        Season {
            id: "world-cup",
            label: "World Cup",
            kind: Kind::Event,
            palette: "pitch",

            blurb: "LUCID juggles a soccer ball, then volleys it away.",
            when: "Mid-June to mid-July, cup years",
            windows: |y| match y.rem_euclid(4) {
                2 => fixed(y, (6, 11), (7, 19), None),
                3 => fixed(y, (6, 20), (7, 20), None),
                _ => Vec::new(),
            },
        },
        Season {
            id: "independence-day",
            label: "Independence Day",
            kind: Kind::Holiday,
            palette: "liberty",

            blurb: "LUCID waves a sparkler under the fireworks.",
            when: "Jul 1 to 5",
            windows: |y| fixed(y, (7, 1), (7, 5), Some(4)),
        },
        Season {
            id: "olympics",
            label: "Olympic Games",
            kind: Kind::Event,
            palette: "podium",

            blurb: "LUCID runs the torch, then takes the top step.",
            when: "Summer or winter Games",
            windows: |y| match y.rem_euclid(4) {
                0 => fixed(y, (7, 15), (8, 15), None),
                2 => fixed(y, (2, 5), (2, 22), None),
                _ => Vec::new(),
            },
        },
        Season {
            id: "labor-day",
            label: "Labor Day",
            kind: Kind::Holiday,
            palette: "harbor",

            blurb: "LUCID puts on a hard hat and drives a nail home.",
            when: "1st Monday of September",
            windows: |y| long_weekend(nth_weekday(y, 9, MON, 1)),
        },
        Season {
            id: "indigenous-peoples",
            label: "Indigenous Peoples'",
            kind: Kind::Holiday,
            palette: "heritage",

            blurb: "LUCID plants a seedling that sprouts in the mesa light.",
            when: "2nd Monday of October",
            windows: |y| long_weekend(nth_weekday(y, 10, MON, 2)),
        },
        Season {
            id: "elections",
            label: "Election Season",
            kind: Kind::Event,
            palette: "liberty",

            blurb: "LUCID drops his ballot in the box and earns a sticker.",
            when: "The month to Election Day",
            windows: |y| {
                if y.rem_euclid(2) == 0 {
                    let e = election_day(y);
                    lead_in(e - 29, e)
                } else {
                    Vec::new()
                }
            },
        },
        Season {
            id: "halloween",
            label: "Halloween",
            kind: Kind::Holiday,
            palette: "nightshade",

            blurb: "LUCID slices a jack-o'-lantern under the full moon.",
            when: "Oct 24 to 31",
            windows: |y| fixed(y, (10, 24), (10, 31), Some(31)),
        },
        Season {
            id: "veterans-day",
            label: "Veterans Day",
            kind: Kind::Holiday,
            palette: "honor",

            blurb: "LUCID raises the flag and salutes as bald eagles soar.",
            when: "Nov 8 to 11",
            windows: |y| fixed(y, (11, 8), (11, 11), Some(11)),
        },
        Season {
            id: "thanksgiving",
            label: "Thanksgiving",
            kind: Kind::Holiday,
            palette: "ember",

            blurb: "LUCID catches falling leaves and serves a pie.",
            when: "Thanksgiving week",
            windows: |y| {
                let t = nth_weekday(y, 11, THU, 4);
                vec![DayRange {
                    start: t - 6,
                    end: t + 3,
                    peak: Some(t),
                }]
            },
        },
        Season {
            id: "christmas",
            label: "Christmas",
            kind: Kind::Holiday,
            palette: "evergreen",

            blurb: "LUCID unwraps a gift in the falling snow.",
            when: "Dec 1 to 26",
            windows: |y| fixed(y, (12, 1), (12, 26), Some(25)),
        },
    ];

    /// `SCENE_ORDER` with each scene's label (`desktop/renderer/scenes/*.ts`).
    pub(super) static SCENES: &[(&str, &str)] = &[
        ("fireworks", "Fireworks over the lake"),
        ("sunrise", "Sunrise over the hills"),
        ("stadium", "Night stadium"),
        ("hearts", "Floating hearts"),
        ("monument", "Monuments at dusk"),
        ("clover", "Clover hills"),
        ("meadow", "Spring meadow"),
        ("blossoms", "Cherry blossoms"),
        ("yosemite", "Granite valley"),
        ("beach", "Golden beach"),
        ("pitch", "Floodlit pitch"),
        ("torch", "Cauldron night"),
        ("canyon", "Mesa sunset"),
        ("haunt", "Haunted hill"),
        ("leaves", "Autumn woods"),
        ("snow", "Snowy night"),
    ];

    /// `seasonById`.
    pub(super) fn by_id(id: &str) -> Option<&'static Season> {
        SEASONS.iter().find(|s| s.id == id)
    }

    /// The calendar year of a day number.
    fn year_of(day: i64) -> i32 {
        i32::try_from(date_of(day).0).unwrap_or(1970)
    }

    fn covering(s: &Season, day: i64) -> Option<DayRange> {
        let year = year_of(day);
        [year - 1, year]
            .into_iter()
            .flat_map(|y| (s.windows)(y))
            .find(|w| day >= w.start && day <= w.end)
    }

    /// `activeSeason`: on-the-day beats lead-in, holiday beats event, shorter wins, then registry order.
    pub(super) fn active(day: i64) -> Option<&'static Season> {
        let mut best: Option<(&Season, i64, u8)> = None;
        for s in SEASONS {
            let Some(w) = covering(s, day) else { continue };
            let rank = if w.peak == Some(day) { 2 } else { 0 } + u8::from(s.kind == Kind::Holiday);
            let len = w.end - w.start;
            if best.is_none_or(|(_, bl, br)| rank > br || (rank == br && len < bl)) {
                best = Some((s, len, rank));
            }
        }
        best.map(|(s, _, _)| s)
    }

    /// `nextWindow`: the next window of `s` that has not ended (the live one if any).
    pub(super) fn next_window(s: &Season, day: i64) -> Option<DayRange> {
        let year = year_of(day);
        (year - 1..=year + 4).find_map(|y| {
            (s.windows)(y)
                .into_iter()
                .filter(|w| w.end >= day)
                .min_by_key(|w| w.start)
        })
    }

    /// `SeasonPrefs`.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub(super) struct Prefs {
        /// Follow the calendar.
        pub(super) auto: bool,
        /// A pinned season id ("" = none).
        pub(super) pick: String,
    }

    /// `resolveSeason`: a known pin wins, else the calendar when `auto`.
    pub(super) fn resolve(p: &Prefs, day: i64) -> Option<&'static Season> {
        by_id(&p.pick).or_else(|| if p.auto { active(day) } else { None })
    }

    /// `seasonPrefsAfterThemePick`.
    pub(super) fn after_theme_pick(p: &Prefs, day: i64) -> (Prefs, Option<&'static Season>) {
        let Some(shown) = resolve(p, day) else {
            return (p.clone(), None);
        };
        let next = Prefs {
            auto: p.auto && active(day).is_none(),
            pick: String::new(),
        };
        (next, Some(shown))
    }

    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];

    /// `rangeLabel`: "Nov 8 - 11" or "Dec 31 - Jan 2".
    pub(super) fn range_label(w: DayRange) -> String {
        let (_, am, ad) = date_of(w.start);
        let (_, bm, bd) = date_of(w.end);
        let (an, bn) = (MONTHS[am - 1], MONTHS[bm - 1]);
        if am == bm {
            if ad == bd {
                format!("{an} {ad}")
            } else {
                format!("{an} {ad} - {bd}")
            }
        } else {
            format!("{an} {ad} - {bn} {bd}")
        }
    }

    /// `seasonWhen`: the next window's dates, else the human description.
    pub(super) fn when(s: &Season, day: i64) -> String {
        next_window(s, day).map_or_else(|| s.when.to_owned(), range_label)
    }

    /// The season starting soonest (`nextUp` in `secSeason`).
    pub(super) fn next_up(day: i64) -> Option<(&'static Season, DayRange)> {
        SEASONS
            .iter()
            .filter_map(|s| next_window(s, day).map(|w| (s, w)))
            .min_by_key(|(_, w)| w.start)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        include!("../../../../../../fixtures/lucid-ui/settings/appear1/golden.rs");

        fn d((y, m, dd): (i32, u32, u32)) -> i64 {
            day_num(y, m, dd)
        }

        #[test]
        fn active_matches_ts() {
            for &(date, day, id) in ACTIVE {
                assert_eq!(d(date), day, "{date:?}");
                assert_eq!(active(day).map(|s| s.id), id, "{date:?}");
            }
        }

        #[test]
        fn next_window_matches_ts() {
            for &(date, id, want) in NEXT {
                let s = by_id(id).expect("season");
                let got = next_window(s, d(date)).map(|w| (w.start, w.end, range_label(w)));
                assert_eq!(
                    got.as_ref().map(|(a, b, l)| (*a, *b, l.as_str())),
                    want,
                    "{date:?} {id}"
                );
            }
        }

        #[test]
        fn after_pick_matches_ts() {
            for &(date, auto, pick, shown, a2, p2, off) in AFTER_PICK {
                let p = Prefs {
                    auto,
                    pick: pick.to_owned(),
                };
                assert_eq!(resolve(&p, d(date)).map(|s| s.id), shown, "{date:?} {pick}");
                let (n, t) = after_theme_pick(&p, d(date));
                assert_eq!(
                    (n.auto, n.pick.as_str(), t.map(|s| s.id)),
                    (a2, p2, off),
                    "{date:?} {pick}"
                );
            }
        }

        #[test]
        fn date_round_trips() {
            for day in -800_000..800_000_i64 {
                let (y, m, dd) = date_of(day);
                let back = day_num(
                    i32::try_from(y).expect("y"),
                    u32::try_from(m).expect("m"),
                    u32::try_from(dd).expect("d"),
                );
                assert_eq!(back, day);
            }
        }
    }
}
