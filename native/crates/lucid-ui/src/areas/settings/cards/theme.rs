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
    Align, Color32, CornerRadius, CursorIcon, Id, Key, Layout, Painter, Pos2, Rect, Response, Role,
    ScrollArea, Sense, Stroke, StrokeKind, Theme, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::mix;
use lucid_ui_kit::parts::form::{Span, group_label, rich, toggle};
use lucid_ui_kit::parts::thread::{Open, chevron, turned};
use lucid_ui_kit::parts::{paint_part, surface};
use lucid_ui_kit::theme::THEMES;
use lucid_ui_kit::theme::{
    SYSTEM_THEME_ID, Scheme, ThemeDef, parse_color, resolve_theme, theme_groups,
};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, NOTE, SMALL, TypeStyle};
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::{Value, json};

use super::super::form::{note, pick, rule};
use super::notifications::ui_pref;
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, not_done, ready, refusal, s};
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
    let l = look(ui.ctx());
    let part = &l.theme_tile;
    let painted = paint_part(ui, rect, &resp, part, on.into());
    let p = &painted.painter;
    let inner = rect - part.margin();
    // One line high: the swatch and the name, then the words under both.
    let line = NAME.line_px();
    let mid = inner.top() + line / 2.0;
    let edge = if on {
        mix(l.accent_2, 0.45, l.line_strong)
    } else {
        l.line_strong
    };
    swatch(p, pos2(inner.left(), mid), t.swatch, edge);
    let left = inner.left() + SWATCH.x + 9.0;
    let name = NAME.one_line(ui.ctx(), t.label, l.txt, inner.right() - left);
    p.galley(pos2(left, mid - name.size().y / 2.0), name, l.txt);
    let ink = if on { l.txt_2 } else { l.txt_3 };
    let blurb = BLURB.wrapped(ui.ctx(), t.blurb, ink, inner.width());
    p.galley(pos2(inner.left(), inner.top() + line + 4.0), blurb, ink);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// `.theme-nm`.
const NAME: TypeStyle = NOTE.weight(650.0);
/// `.theme-bl`.
const BLURB: TypeStyle = CAPTION.line(1.5);
/// `.theme-sw`: three chips of 11 by 17 in one rounded border.
const SWATCH: Vec2 = vec2(35.0, 19.0);

/// `.theme-sw` with its left edge's middle at `at`. Colors that do not parse leave it hatched, as
/// `.season-sw-none`.
fn swatch(p: &Painter, at: Pos2, colors: [&str; 3], edge: Color32) {
    let rect = Rect::from_min_size(pos2(at.x, at.y - SWATCH.y / 2.0), SWATCH);
    let round = CornerRadius::same(9);
    let chips = colors.map(parse_color);
    if let [Some(a), Some(b), Some(c)] = chips {
        // The halves first, so each end keeps its round corners, then the middle over them.
        let third = SWATCH.x / 3.0;
        let inner = rect.shrink(0.5);
        let mid = rect.center().x;
        let (west, east) = (
            CornerRadius {
                ne: 0,
                se: 0,
                ..round
            },
            CornerRadius {
                nw: 0,
                sw: 0,
                ..round
            },
        );
        p.rect_filled(inner.with_max_x(mid), west, a);
        p.rect_filled(inner.with_min_x(mid), east, c);
        p.rect_filled(rect.shrink2(vec2(third, 0.5)), 0.0, b);
    } else {
        let l = look(p.ctx());
        p.rect_filled(rect, round, l.bg_2);
        let hatch = p.with_clip_rect(rect.shrink2(vec2(3.0, 1.0)));
        let mut x = rect.left() - SWATCH.y;
        while x < rect.right() {
            let line = [pos2(x, rect.bottom()), pos2(x + SWATCH.y, rect.top())];
            hatch.line_segment(line, Stroke::new(3.0, l.bg_4));
            x += 8.5;
        }
    }
    p.rect_stroke(rect, round, Stroke::new(1.0, edge), StrokeKind::Inside);
}

/// `.theme-grid`: `auto-fill` columns at least [`TILE_MIN_W`] wide; a row is as high as its tallest
/// tile. Returns the picked id.
fn grid<'a>(ui: &mut Ui, tiles: &[Tile<'a>], pref: &str) -> Option<&'a str> {
    let w = ui.available_width();
    let mut cols: u16 = 1;
    while f32::from(cols + 1) * (TILE_MIN_W + GAP) <= w + GAP {
        cols += 1;
    }
    let tile_w = (w - GAP * f32::from(cols - 1)) / f32::from(cols);
    let mut picked = None;
    let margin = look(ui.ctx()).theme_tile.margin();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = GAP;
        for row in tiles.chunks(usize::from(cols)) {
            let words = row.iter().map(|t| {
                let width = tile_w - margin.sum().x;
                let g = BLURB.wrapped(ui.ctx(), t.blurb, Color32::PLACEHOLDER, width);
                g.size().y
            });
            let words = words.fold(0.0, f32::max);
            let height = (margin.sum().y + NAME.line_px() + 4.0 + words).ceil();
            let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
            for (i, t) in (0_u8..).zip(row) {
                let left = rect.left() + f32::from(i) * (tile_w + GAP);
                let at = Rect::from_min_size(pos2(left, rect.top()), vec2(tile_w, height));
                if tile(ui, at, t, pref).clicked() {
                    picked = Some(t.id);
                }
            }
        }
    });
    picked
}

/// The swatch of the palette a season names (`seasonSwatch`).
fn season_swatch(s: &seasons::Season) -> [&'static str; 3] {
    THEMES
        .iter()
        .find(|t| t.id == s.palette)
        .map_or(["", "", ""], |t| t.swatch)
}

/// One `.season-opt` row: swatch, name, kind, dates, blurb.
struct Row<'a> {
    id: Id,
    on: bool,
    name: &'a str,
    kind: &'a str,
    when: &'a str,
    blurb: &'a str,
    swatch: [&'a str; 3],
}

fn season_row(ui: &mut Ui, r: &Row<'_>) -> Response {
    let l = look(ui.ctx());
    let part = &l.season_row;
    let line = NAME.line_px();
    let height = part.margin().sum().y + line + 2.0 + BLURB.line_px();
    let size = vec2(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui.interact(rect, r.id, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, r.on, r.name));
    let painted = paint_part(ui, rect, &resp, part, r.on.into());
    let p = &painted.painter;
    let inner = rect - part.margin();
    let mid = inner.top() + line / 2.0;
    swatch(p, pos2(inner.left(), mid), r.swatch, l.line_strong);
    // `grid-template-columns: auto minmax(0,1fr) auto minmax(108px,auto)`.
    let when = LABEL
        .tabular()
        .one_line(ui.ctx(), r.when, l.txt_3, inner.width() * 0.45);
    let when_w = when.size().x.max(108.0);
    let at = pos2(inner.right() - when.size().x, mid - when.size().y / 2.0);
    p.galley(at, when, l.txt_3);
    let mut right = inner.right() - when_w - 10.0;
    if !r.kind.is_empty() {
        let kind = &l.season_kind;
        let ink = kind.rest.text;
        let g = kind.text.one_line(ui.ctx(), r.kind, ink, f32::INFINITY);
        let size = vec2(g.size().x + kind.margin().sum().x, kind.height());
        let at = Rect::from_min_size(pos2(right - size.x, mid - size.y / 2.0), size);
        kind.rest.paint(p, at);
        p.galley(at.center() - g.size() / 2.0, g, ink);
        right = at.left() - 10.0;
    }
    let left = inner.left() + SWATCH.x + 10.0;
    let name = NAME.one_line(ui.ctx(), r.name, l.txt, (right - left).max(20.0));
    p.galley(pos2(left, mid - name.size().y / 2.0), name, l.txt);
    let ink = if r.on { l.txt_2 } else { l.txt_3 };
    let blurb = BLURB.one_line(ui.ctx(), r.blurb, ink, inner.right() - left);
    p.galley(pos2(left, inner.top() + line + 2.0), blurb, ink);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// `.season-trigger`: the pick, how it was made, and a chevron that points up while the list is open.
fn season_trigger(ui: &mut Ui, open: Open, name: &str, when: &str, colors: [&str; 3]) -> Response {
    const CHEVRON: f32 = 14.0;
    let l = look(ui.ctx());
    let part = &l.season_trigger;
    let height = part.margin().sum().y + NAME.line_px();
    let size = vec2(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui.interact(rect, Id::unique("season-trigger"), Sense::click());
    let on = open == Open::Yes;
    // Named for what it does; the pick it shows is drawn.
    resp.widget_info(|| WidgetInfo::selected(Role::ComboBox, true, on, "Choose a special theme"));
    if resp.hovered() {
        ui.painter().rect_filled(rect.shrink(1.0), 10.0, l.bg_3);
    }
    if resp.has_focus() {
        let ring = Stroke::new(2.0, l.accent_2);
        ui.painter()
            .rect_stroke(rect, 11.0, ring, StrokeKind::Inside);
    }
    let inner = rect - part.margin();
    let mid = inner.center().y;
    swatch(ui.painter(), pos2(inner.left(), mid), colors, l.line_strong);
    let chev = pos2(inner.right() - CHEVRON / 2.0, mid);
    let chev = Rect::from_center_size(chev, Vec2::splat(CHEVRON));
    let turn = 1.0 + 2.0 * turned(ui.ctx(), resp.id, on);
    chevron(ui.painter(), chev, turn, if on { l.txt_2 } else { l.txt_4 });
    let when = LABEL.one_line(ui.ctx(), when, l.txt_3, inner.width() * 0.4);
    let at = pos2(
        chev.left() - 10.0 - when.size().x,
        mid - when.size().y / 2.0,
    );
    let left = inner.left() + SWATCH.x + 10.0;
    let name = NAME.one_line(ui.ctx(), name, l.txt, (at.x - 10.0 - left).max(20.0));
    ui.painter().galley(at, when, l.txt_3);
    ui.painter()
        .galley(pos2(left, mid - name.size().y / 2.0), name, l.txt);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// `.season-field`: a small label over its select. Returns another value when one was picked.
fn field(
    ui: &mut Ui,
    width: f32,
    label: &str,
    now: &str,
    options: &[(&'static str, &str)],
) -> Option<&'static str> {
    let size = vec2(
        width,
        CAPTION.line_px() + 4.0 + look(ui.ctx()).input.height(),
    );
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 4.0;
        group_label(ui, label);
        pick(ui, label, now, width, options).1
    })
    .inner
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
            if let Some(why) = c.poll().as_ref().and_then(refusal) {
                not_done(ctx, "Special themes not saved", why);
            }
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
        group_label(ui, "Special themes");
        if !self.load_season(ui, ctx) {
            return;
        }
        let day = self.day;
        let about = [Span::T(
            "switches to the special theme for today's holiday or event month, then back to your \
             theme when it ends.",
        )];
        let title = "Change with U.S. holidays and events";
        if toggle(ui, &mut self.season.auto, title, &about).changed() {
            self.put(ctx, 0, if self.season.auto { "1" } else { "" });
        }
        let quiet = look(ui.ctx()).txt_3;
        if let Some(live) = seasons::active(day) {
            let tail = if self.season.auto {
                ""
            } else {
                ". Turn this on to switch to it."
            };
            let rest = format!(" ({}){tail}", seasons::when(live, day));
            let line = [Span::T("Today: "), Span::B(live.label), Span::T(&rest)];
            rich(ui, &line, SMALL, quiet);
        } else if let Some((s, w)) = seasons::next_up(day) {
            let rest = format!(", {}.", seasons::range_label(w));
            let line = [Span::T("Next up: "), Span::B(s.label), Span::T(&rest)];
            rich(ui, &line, SMALL, quiet);
        }
        let auto = self.season.auto;
        let none_name = if auto { "Follow the calendar" } else { "None" };
        let none_when = if auto { "Automatic" } else { "Your theme" };
        let part = &look(ui.ctx()).season_box;
        let face = if self.menu_open {
            &part.selected
        } else {
            &part.rest
        };
        surface(ui, part, face, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            self.season_list(ui, ctx, none_name, none_when);
        });
        self.backdrop_ui(ui, ctx);
    }

    /// `.season-dd`: the trigger and, while open, the list under it.
    fn season_list(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, none_name: &str, none_when: &str) {
        let day = self.day;
        let pinned = seasons::by_id(&self.season.pick);
        let (name, when, colors) = pinned.map_or((none_name, none_when, ["", "", ""]), |s| {
            (s.label, "Pinned", season_swatch(s))
        });
        let t = season_trigger(ui, self.menu_open.into(), name, when, colors);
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
    }

    /// The Backdrop and Show it selects.
    fn backdrop_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let mut scenes: Vec<(&'static str, &'static str)> = vec![("", "Match the theme")];
        scenes.extend_from_slice(seasons::SCENES);
        scenes.push(("none", "No backdrop"));
        let places = [
            ("stage", "On the LUCID Agent stage"),
            ("everywhere", "Behind every chat"),
        ];
        let (mut scene, mut place) = (None, None);
        // `.season-fields`: two columns of at least 220px.
        let w = ui.available_width();
        let half = if w >= 448.0 { (w - 8.0) / 2.0 } else { w };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            scene = field(ui, half, "Backdrop", self.scene, &scenes);
            place = field(ui, half, "Show it", self.place, &places);
        });
        if let Some(v) = scene {
            self.scene = v;
            self.put(ctx, 2, v);
        }
        if let Some(v) = place {
            self.place = v;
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
        rule(ui);
        egui::Frame::new().inner_margin(4).show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("season-menu")
                .max_height(352.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (i, (r, id)) in rows.iter().zip(&ids).enumerate() {
                        let resp = season_row(ui, r);
                        if want == Some(i) {
                            resp.request_focus();
                            resp.scroll_to_me(None);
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
        if let Some(why) = self.save.poll().as_ref().and_then(refusal) {
            let why = format!("It is on until you close the app. {why}");
            not_done(ctx, "Theme not saved", why);
        }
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
        // `.theme-grid { margin-top: 8px }`.
        ui.add_space(8.0);
        let mut picked = grid(ui, &[sys], &pref).map(str::to_owned);
        for (sch, themes) in theme_groups() {
            let scheme = if sch == Scheme::Light {
                "Light"
            } else {
                "Dark"
            };
            group_label(ui, scheme);
            let tiles: Vec<Tile<'_>> = themes.into_iter().map(Tile::from).collect();
            if let Some(id) = grid(ui, &tiles, &pref) {
                picked = Some(id.to_owned());
            }
        }
        if let Some(id) = picked {
            self.pick(ctx, &id);
        }
        note(
            ui,
            "Applies instantly across the app, the code editor, and the trainer. LUCID defaults to **Lucid Dark**. **Match system** follows your OS light/dark setting; picking a theme explicitly pins it, so a change to your OS setting will no longer move it.",
        );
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
