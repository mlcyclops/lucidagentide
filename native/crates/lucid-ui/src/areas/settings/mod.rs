// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `settings` area (`#settings` in `desktop/renderer/app.ts`, P-SETUX.1, ADR-0615): a header
//! with the title, the search box and the layout switch; the category nav; one category of cards
//! at a time. See `PORTING.md` in this folder for the rows it covers and the chain of PRs.
//!
//! The shell draws it inside its overlay and owns Esc and the close button. Cards that are not
//! ported yet show an honest one-line note instead of a body.

use lucid_ui_kit::widgets::clipboard_menu;
use lucid_ui_kit::widgets::keep_clear;
use std::collections::{HashMap, HashSet};

use egui::{Align, Rect, ScrollArea, Sense, TextEdit, Ui, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{box_shadows, hairline, paint_icon};
use lucid_ui_kit::parts::form::focus_visible;
use lucid_ui_kit::parts::{Chosen, NoteTone, note, paint_part, set_face};
use lucid_ui_kit::type_scale::{CAPTION, NOTE, PANEL_TITLE, SMALL, SUBTITLE};
use lucid_ui_kit::widgets::tooltip;

use super::{Area, AreaCtx, AreaId, ShellEvent};

mod card;
pub use card::{DrawnCard, drawn_cards};
mod cards;
pub(crate) use cards::{POLICY_DAMAGED, POLICY_IGNORED};
pub(crate) mod fetch;
pub(crate) mod form;
pub mod nav;
pub mod security;

use nav::{
    SETTINGS_CATEGORIES, SettingsLayout, resolve_settings_target, search_settings, sections_of,
    settings_category,
};

/// Width of the nav column in the window layout (`.set-nav { width: 232px }`).
const NAV_W: f32 = 232.0;
/// How long a deep-linked card keeps its accent border (`.set-flash`, 1600 ms).
const FLASH_S: f32 = 1.6;

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(SettingsArea::default())
}

/// The Settings area's state: what the original keeps in `setCat`, `setLayout`, `SET_OPEN` and
/// the search box.
#[derive(Debug)]
pub struct SettingsArea {
    layout: SettingsLayout,
    cat: &'static str,
    query: String,
    open: HashSet<&'static str>,
    /// The cards that said whether they open by themselves; each is asked once per run.
    greeted: HashSet<&'static str>,
    /// A card to scroll to and focus on the next frame (`openSettingsTo`).
    jump: Option<&'static str>,
    /// The card that flashes, and until when (egui time, seconds).
    flash: Option<(&'static str, f64)>,
    /// The pass this area last drew in; a gap means Settings was just opened.
    last_pass: Option<u64>,
    /// Focus the active nav item this frame (Settings was just opened).
    focus_nav: bool,
    /// The search box had focus at the end of the last frame. egui drops focus on Esc when a
    /// pass begins, so this frame's focus cannot tell whether Esc was pressed in the box.
    search_had_focus: bool,
    /// Ported cards, created on first draw.
    cards: HashMap<&'static str, Box<dyn cards::Card>>,
    /// The layout and category the UI preferences hold, once read.
    kept: Option<(SettingsLayout, &'static str)>,
}

impl Default for SettingsArea {
    fn default() -> Self {
        Self {
            layout: SettingsLayout::Window,
            cat: "overview",
            query: String::new(),
            open: HashSet::new(),
            greeted: HashSet::new(),
            jump: None,
            flash: None,
            last_pass: None,
            focus_nav: false,
            search_had_focus: false,
            cards: HashMap::new(),
            kept: None,
        }
    }
}

impl SettingsArea {
    /// The layout in use.
    pub fn layout(&self) -> SettingsLayout {
        self.layout
    }

    /// Switches the layout (`setSettingsLayout`).
    pub fn set_layout(&mut self, layout: SettingsLayout) {
        self.layout = layout;
    }

    /// The category shown.
    pub fn category(&self) -> &'static str {
        self.cat
    }

    /// Shows `cat` (`showSettingsCat`); an unknown id is ignored, as the click handler's
    /// `parseSettingsCat` guard does.
    pub fn show_category(&mut self, cat: &str) {
        if let Some(c) = nav::parse_settings_cat(cat) {
            self.cat = c;
        }
    }

    /// Whether card `sec` is expanded.
    pub fn is_open(&self, sec: &str) -> bool {
        self.open.contains(sec)
    }

    /// Expands or collapses card `sec`, as a press on its header does.
    pub fn toggle(&mut self, sec: &str) {
        if !self.open.remove(sec)
            && let Some(s) = nav::section(sec)
        {
            self.open.insert(s.sec);
        }
    }

    /// The search box text.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The deep link (`openSettingsTo`): a card id shows its category, expands the card, scrolls
    /// to it, flashes it and focuses its header; a category id shows that category; anything
    /// else the Overview.
    pub fn open_to(&mut self, target: &str) {
        let t = resolve_settings_target(target);
        self.cat = t.cat;
        if let Some(sec) = t.sec {
            self.open.insert(sec);
            self.jump = Some(sec);
        }
    }

    /// Takes up the last run's layout and category, once, before anything picks another one.
    fn restore(&mut self, ctx: &AreaCtx<'_>) {
        if self.kept.is_some() {
            return;
        }
        if let Some(v) = ctx.prefs().get(nav::LAYOUT_KEY) {
            self.layout = nav::parse_settings_layout(&v);
        }
        let cat = ctx.prefs().get(nav::CAT_KEY);
        if let Some(c) = cat.and_then(|v| nav::parse_settings_cat(&v)) {
            self.cat = c;
        }
        self.kept = Some((self.layout, self.cat));
    }

    /// Keeps the layout and category when this frame changed them.
    fn remember(&mut self, ctx: &AreaCtx<'_>) {
        let now = (self.layout, self.cat);
        let Some((layout, cat)) = self.kept.replace(now) else {
            return;
        };
        if layout != now.0 {
            cards::keep(ctx, nav::LAYOUT_KEY, now.0.as_str());
        }
        if cat != now.1 {
            cards::keep(ctx, nav::CAT_KEY, now.1);
        }
    }

    /// `.set-head`: the title, the search box and the layout button, with a rule under them. The
    /// shell draws the close button at the right end.
    fn header(&mut self, ui: &mut Ui) -> Rect {
        const BUTTON: f32 = 30.0;
        const GAP: f32 = 10.0;
        let l = look(ui.ctx());
        let part = &l.panel_head;
        let height = part.pad.top + BUTTON + part.pad.bottom + 1.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        keep_clear(ui.ctx(), rect);
        let rule = rect.with_min_y(rect.bottom() - 1.0);
        hairline(ui.painter(), rule, l.line_soft);
        let mid = rect.top() + part.pad.top + BUTTON / 2.0;
        let left = rect.left() + part.pad.left;
        let icon = Rect::from_center_size(pos2(left + 8.0, mid), egui::Vec2::splat(16.0));
        paint_icon(ui.painter(), icon, "sliders", l.accent_2);
        let title = PANEL_TITLE.one_line(ui.ctx(), "Settings", l.txt, 200.0);
        let at = Rect::from_min_size(
            pos2(icon.right() + 9.0, mid - title.size().y / 2.0),
            title.size(),
        );
        ui.painter().galley(at.min, title, l.txt);
        let heading = ui.interact(at, ui.scope_id().with("set-title"), Sense::hover());
        heading.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, "Settings"));

        let (icon, name, tip, next) = match self.layout {
            SettingsLayout::Window => (
                "sidebar",
                "Show settings as a side panel",
                "Side panel|Dock Settings on the right, over the other panels",
                SettingsLayout::Panel,
            ),
            SettingsLayout::Panel => (
                "square",
                "Show settings as a window",
                "Window|Show Settings as a large window with the categories on the left",
                SettingsLayout::Window,
            ),
        };
        let right = rect.right() - part.pad.right - BUTTON - GAP;
        let button =
            Rect::from_center_size(pos2(right - BUTTON / 2.0, mid), egui::Vec2::splat(BUTTON));
        let search_w = (button.left() - GAP - at.right() - GAP).clamp(60.0, 340.0);
        let search = Rect::from_min_max(
            pos2(button.left() - GAP - search_w, mid - 16.0),
            pos2(button.left() - GAP, mid + 16.0),
        );
        let resp = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(search)
                    .layout(egui::Layout::left_to_right(Align::Center)),
                |ui| search_box(ui, &mut self.query),
            )
            .inner;
        self.search_had_focus = resp.has_focus();
        if resp.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && let Some(first) = search_settings(&self.query).first()
        {
            self.query.clear();
            self.open_to(first.sec);
        }
        let b = ui.interact(button, ui.scope_id().with("set-layout"), Sense::click());
        b.widget_info(|| WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
        let on = b.hovered() || b.has_focus();
        if on {
            ui.painter().rect_filled(button, 8.0, l.bg_3);
        }
        if b.has_focus() {
            box_shadows(ui.painter(), button, 8.0, l.ring.iter());
        }
        let glyph = Rect::from_center_size(button.center(), egui::Vec2::splat(15.0));
        paint_icon(ui.painter(), glyph, icon, if on { l.txt } else { l.txt_3 });
        let b = b.on_hover_cursor(egui::CursorIcon::PointingHand);
        if tooltip(b, tip).clicked() {
            self.layout = next;
        }
        rect
    }

    /// The category list, or (while the search box has text) the matching cards.
    fn nav(&mut self, ui: &mut Ui) {
        let row = self.layout == SettingsLayout::Panel;
        let l = look(ui.ctx());
        ui.spacing_mut().item_spacing = if row { vec2(4.0, 2.0) } else { vec2(0.0, 2.0) };
        let q = self.query.trim();
        if !q.is_empty() {
            // The nav is not drawn, so a pending open-focus would fire later, out of context.
            self.focus_nav = false;
            let hits = search_settings(q);
            if hits.is_empty() {
                let text = format!("No setting matches \u{201c}{q}\u{201d}.");
                egui::Frame::new().inner_margin(10).show(ui, |ui| {
                    SMALL.label(ui, &text, l.txt_3);
                });
            }
            let top = ui.cursor().min;
            for s in hits {
                let cat = settings_category(s.cat).map_or("", |c| c.label);
                if nav_hit(ui, s.title, cat).clicked() {
                    self.query.clear();
                    self.open_to(s.sec);
                }
            }
            let hits = egui::Rect::from_min_max(top, ui.min_rect().max);
            lucid_ui_kit::clip::report_tight(ui.ctx(), hits, 2.0);
            return;
        }
        let mut draw = |ui: &mut Ui| {
            for c in SETTINGS_CATEGORIES {
                let on = c.id == self.cat;
                let resp = tooltip(
                    nav_item(ui, c.icon, c.label, on, !row),
                    &format!("{}|{}", c.label, c.blurb),
                );
                if on && self.focus_nav {
                    resp.request_focus();
                    self.focus_nav = false;
                }
                if resp.clicked() {
                    self.cat = c.id;
                    if row {
                        resp.scroll_to_me(None);
                    }
                }
            }
        };
        if row {
            ScrollArea::horizontal()
                .id_salt("set-nav-row")
                .show(ui, |ui| {
                    lucid_ui_kit::clip::report_clip(ui);
                    ui.horizontal(|ui| draw(ui));
                    lucid_ui_kit::clip::report_tight(ui.ctx(), ui.min_rect(), 4.0);
                });
        } else {
            draw(ui);
            lucid_ui_kit::clip::report_tight(ui.ctx(), ui.min_rect(), 2.0);
        }
    }

    #[expect(clippy::too_many_lines, reason = "one column, top to bottom")]
    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        match self.flash {
            Some((_, until)) if now > until => self.flash = None,
            // Keep frames coming until the flash ends, whatever wakes the window meanwhile.
            #[expect(
                clippy::cast_possible_truncation,
                clippy::as_conversions,
                reason = "a delay under 2 s"
            )]
            Some((_, until)) => ui.ctx().request_repaint_after_secs((until - now) as f32),
            None => {}
        }
        let jump = self.jump.take();
        let mut scroll = ScrollArea::vertical()
            .id_salt(("set-body", self.cat))
            .auto_shrink([false, false]);
        let drawn_key = ui.scope_id().with("set-cat-drawn");
        if jump.is_none() && ui.memory(|m| m.data.get_temp::<&str>(drawn_key)) != Some(self.cat) {
            // A new category starts at the top (`body.scrollTop = 0`).
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        ui.memory_mut(|m| m.data.insert_temp(drawn_key, self.cat));
        scroll.show(ui, |ui| {
            lucid_ui_kit::clip::report_clip(ui);
            // `.set-body { padding: 12px 14px 20px }`.
            let pad = egui::Margin {
                left: 14,
                right: 14,
                top: 12,
                bottom: 20,
            };
            egui::Frame::new().inner_margin(pad).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = card::CARD_GAP;
                let l = look(ui.ctx());
                let label = settings_category(self.cat).map_or("", |c| c.label);
                ui.add_space(2.0);
                SUBTITLE.weight(650.0).line_label(ui, label, l.txt);
                let mut req = cards::CardReq::default();
                for s in sections_of(self.cat) {
                    if !self.cards.contains_key(s.sec)
                        && let Some(c) = cards::create(s.sec)
                    {
                        self.cards.insert(s.sec, c);
                    }
                    let mut ported = self.cards.get_mut(s.sec);
                    if let Some(c) = ported.as_mut()
                        && !c.shown(ui, ctx)
                    {
                        continue;
                    }
                    if !self.greeted.contains(s.sec)
                        && let Some(open) = ported.as_ref().and_then(|c| c.starts_open())
                    {
                        self.greeted.insert(s.sec);
                        if open {
                            self.open.insert(s.sec);
                        }
                    }
                    if s.unlisted {
                        // A helper strip (the AskSage quota bar): no header, drawn only once ported.
                        if let Some(c) = ported {
                            c.ui(ui, ctx, &mut req);
                        }
                        continue;
                    }
                    let fold = if ported.as_ref().is_some_and(|c| !c.collapsible()) {
                        card::Fold::Fixed
                    } else if self.open.contains(s.sec) {
                        card::Fold::Open
                    } else {
                        card::Fold::Collapsed
                    };
                    let look = if self.flash.is_some_and(|(f, _)| f == s.sec) {
                        card::Look::Flash
                    } else {
                        card::Look::Plain
                    };
                    let layout = self.layout;
                    let mut picked = None;
                    let sub = ported
                        .as_ref()
                        .and_then(|c| c.sub())
                        .unwrap_or_else(|| cards::header_sub(s.sec));
                    let header = card::card(ui, s, &sub, fold, look, |ui| match ported {
                        Some(c) => c.ui(ui, ctx, &mut req),
                        None if s.sec == "settingsLayout" => {
                            picked = cards::settings_layout(ui, layout);
                        }
                        None => cards::not_ported(ui, ctx, s.title, s.sec),
                    });
                    if let Some(l) = picked {
                        self.layout = l;
                    }
                    if header.clicked() {
                        // From here on the user decides, not `starts_open`.
                        self.greeted.insert(s.sec);
                        self.toggle(s.sec);
                    }
                    if jump == Some(s.sec) {
                        header.scroll_to_me(Some(Align::Min));
                        header.request_focus();
                        self.flash = Some((s.sec, now + f64::from(FLASH_S)));
                        ui.ctx().request_repaint_after_secs(FLASH_S);
                    }
                }
                if let Some(target) = req.jump {
                    self.open_to(target);
                }
                if self.cat == "models" {
                    // `settingsShell`'s footer note under the Models cards (`app.ts:7624`).
                    note(
                        ui,
                        NoteTone::Plain,
                        "shield",
                        "Keys are stored on this machine and passed to omp as env vars - never \
                     sent anywhere else. OAuth uses omp's own secure credential vault.",
                    );
                }
            });
        });
    }
}

/// `.set-search`: the search box of the head.
fn search_box(ui: &mut Ui, query: &mut String) -> egui::Response {
    const ICON: f32 = 13.0;
    let l = look(ui.ctx());
    let part = &l.settings_search;
    let rect = ui.max_rect();
    let style = NOTE.spacing(0.0);
    let height = 6.0 + style.size * 1.21 + 6.0 + 2.0;
    let rect = Rect::from_center_size(rect.center(), vec2(rect.width(), height.round()));
    let slot = ui.painter().add(egui::Shape::Noop);
    let lead = part.margin().leftf() + ICON + part.gap;
    let hint = style.job(ui.ctx(), "Search settings", l.txt_4, f32::INFINITY);
    let edit = TextEdit::singleline(query)
        .frame(egui::Frame::NONE)
        .font(egui::FontId::proportional(style.size))
        .text_color(l.txt)
        .hint_text(hint)
        .id_salt("set-search");
    let inner = Rect::from_min_max(
        pos2(rect.left() + lead, rect.top() + 6.0),
        pos2(rect.right() - part.margin().rightf(), rect.bottom() - 6.0),
    );
    let mut resp = ui.put(inner, edit.desired_width(inner.width()));
    clipboard_menu(&mut resp, query);
    ui.ctx()
        .accesskit_node_builder(resp.id, |n| n.set_label("Search settings"));
    let face = if resp.has_focus() {
        &part.focus
    } else {
        &part.rest
    };
    // A press beside the text also goes to the field.
    let around = ui.interact(rect, resp.id.with("box"), Sense::CLICK);
    if around.clicked() {
        resp.request_focus();
    }
    let p = ui.painter();
    let icon = Rect::from_center_size(
        pos2(
            rect.left() + part.margin().leftf() + ICON / 2.0,
            rect.center().y,
        ),
        egui::Vec2::splat(ICON),
    );
    paint_icon(p, icon, "search", l.txt_4);
    set_face(ui, slot, rect, face);
    resp
}

/// `.set-nav-it`: a category, as wide as its column when `fill`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the chosen one, and which layout"
)]
fn nav_item(ui: &mut Ui, icon: &str, label: &str, on: bool, fill: bool) -> egui::Response {
    const ICON: f32 = 14.0;
    let l = look(ui.ctx());
    let part = &l.nav_item;
    let pad_y = if fill { part.pad.top } else { 5.0 };
    let style = if on {
        part.text.weight(600.0)
    } else {
        part.text
    };
    let lead = part.pad.left + ICON + part.gap;
    let room = if fill {
        ui.available_width()
    } else {
        f32::INFINITY
    };
    let g = style.one_line(
        ui.ctx(),
        label,
        egui::Color32::PLACEHOLDER,
        room - lead - part.pad.right,
    );
    let w = if fill {
        room
    } else {
        (lead + g.size().x + part.pad.right).ceil()
    };
    let (rect, resp) =
        ui.allocate_exact_size(vec2(w, style.line_px() + 2.0 * pad_y), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, label));
    let hovered = resp.hovered();
    let face = match (on, hovered) {
        (true, _) => &part.selected,
        (false, true) => &part.hover,
        (false, false) => &part.rest,
    };
    face.paint(ui.painter(), rect);
    // The browser rings a category it focused itself only when the keyboard opened Settings.
    if resp.has_focus() && focus_visible(ui) {
        let ring = egui::Stroke::new(2.0, l.accent_2);
        let kind = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(rect, 8.0, ring, kind);
    }
    let at = Rect::from_center_size(
        pos2(rect.left() + part.pad.left + ICON / 2.0, rect.center().y),
        egui::Vec2::splat(ICON),
    );
    paint_icon(
        ui.painter(),
        at,
        icon,
        if on { l.accent_2 } else { l.txt_4 },
    );
    let ink = face.text;
    ui.painter().galley_with_override_text_color(
        pos2(rect.left() + lead, rect.center().y - g.size().y / 2.0),
        g,
        ink,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// `.set-nav-hit`: a card found by the search, with its category under it.
fn nav_hit(ui: &mut Ui, title: &str, cat: &str) -> egui::Response {
    let l = look(ui.ctx());
    let part = &l.nav_item;
    let m = part.margin();
    let width = ui.available_width();
    let room = width - m.sum().x;
    let a = part
        .text
        .one_line(ui.ctx(), title, egui::Color32::PLACEHOLDER, room);
    let b = CAPTION.in_control().one_line(ui.ctx(), cat, l.txt_4, room);
    let height = a.size().y + 1.0 + b.size().y + m.sum().y;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let name = format!("{title}  \u{b7}  {cat}");
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name));
    let painted = paint_part(ui, rect, &resp, part, Chosen::No);
    let at = rect.min + m.left_top();
    let below = at + vec2(0.0, a.size().y + 1.0);
    ui.painter()
        .galley_with_override_text_color(at, a, painted.text);
    ui.painter().galley(below, b, l.txt_4);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{title}\n{cat}"))
}

impl Area for SettingsArea {
    fn id(&self) -> AreaId {
        AreaId::Settings
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        for c in self.cards.values_mut() {
            c.background(ctx);
        }
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        self.restore(ctx);
        match event {
            // `adoptWorkspace` renders Settings again: the other cards re-read the new folder. The
            // Workspace card stays (it keeps this session's git token and reloads itself).
            ShellEvent::WorkspaceOpened(_) => self
                .cards
                .retain(|sec, c| *sec == "workspace" || c.reopen()),
            ShellEvent::SettingsTarget(target) => self.open_to(target),
            _ => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.restore(ctx);
        crate::shell::signals::set_settings_panel(ui.ctx(), self.layout == SettingsLayout::Panel);
        let pass = ui.ctx().cumulative_pass_nr();
        // Just opened: focus goes to the active nav item, as `openSettings` does.
        if self.last_pass.is_none_or(|last| pass > last + 1) {
            self.focus_nav = true;
            // Every open re-reads the engine, as `renderSettings` + `hydrateSettings` do: cards
            // are rebuilt, so no tile keeps the state of an earlier visit (a vault custody change).
            self.cards.retain(|_, c| c.reopen());
        }
        self.last_pass = Some(pass);
        // Esc in the focused search box with text in it clears the search first; the shell's
        // overlay sees no Esc this frame and stays open (`app.ts:8220`). Anywhere else Esc closes.
        if self.search_had_focus
            && !self.query.is_empty()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.query.clear();
        }
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let all = ui.available_rect_before_wrap();
        let rest = all.with_min_y(self.header(ui).bottom());
        let l = look(ui.ctx());
        match self.layout {
            SettingsLayout::Window => {
                let nav_rect = rest.with_max_x(rest.left() + NAV_W);
                let body_rect = rest.with_min_x(nav_rect.right());
                let rule = nav_rect.right() - 0.5;
                ui.painter()
                    .vline(rule, rest.y_range(), egui::Stroke::new(1.0, l.line_soft));
                let inner = nav_rect.shrink2(vec2(8.0, 10.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                    ScrollArea::vertical()
                        .id_salt("set-nav")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.nav(ui));
                });
                ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                    self.body(ui, ctx);
                });
            }
            SettingsLayout::Panel => {
                ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if self.query.trim().is_empty() {
                                self.nav(ui);
                            } else {
                                ScrollArea::vertical()
                                    .id_salt("set-nav-hits")
                                    .max_height(rest.height() * 0.4)
                                    .show(ui, |ui| self.nav(ui));
                            }
                        });
                    let y = ui.cursor().top();
                    let rule = Rect::from_x_y_ranges(rest.x_range(), y..=y + 1.0);
                    hairline(ui.painter(), rule, l.line_soft);
                    ui.add_space(1.0);
                    self.body(ui, ctx);
                });
            }
        }
        ui.allocate_rect(rest, Sense::hover());
        self.remember(ctx);
    }
}
