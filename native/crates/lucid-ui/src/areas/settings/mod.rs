// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `settings` area (`#settings` in `desktop/renderer/app.ts`, P-SETUX.1, ADR-0615): a header
//! with the title, the search box and the layout switch; the category nav; one category of cards
//! at a time. See `PORTING.md` in this folder for the rows it covers and the chain of PRs.
//!
//! The shell draws it inside its overlay and owns Esc and the close button. Cards that are not
//! ported yet show an honest one-line note instead of a body.

use std::collections::{HashMap, HashSet};

use egui::{
    Align, CornerRadius, Frame, Margin, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, vec2,
};
use lucid_ui_kit::widgets::{button, one_line_label, tooltip};

use super::{Area, AreaCtx, AreaId, ShellEvent};

mod card;
pub use card::{DrawnCard, drawn_cards};
mod cards;
pub(crate) mod fetch;
pub mod nav;
pub mod security;

use nav::{
    SETTINGS_CATEGORIES, SettingsLayout, resolve_settings_target, search_settings, sections_of,
    settings_category,
};

/// Width of the nav column in the window layout (`.set-nav { width: 232px }`).
const NAV_W: f32 = 232.0;
/// Nav item height.
const NAV_ITEM_H: f32 = 32.0;
/// Gap between nav items: the box audit wants at least 6 points between buttons.
const NAV_GAP: f32 = 6.0;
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
}

impl Default for SettingsArea {
    fn default() -> Self {
        Self {
            layout: SettingsLayout::Window,
            cat: "overview",
            query: String::new(),
            open: HashSet::new(),
            jump: None,
            flash: None,
            last_pass: None,
            focus_nav: false,
            search_had_focus: false,
            cards: HashMap::new(),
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

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(RichText::new("Settings").strong().size(17.0));
            // The original's button is icon-only (`sidebar` or `square`) with these aria-labels;
            // the kit has no icon renderer yet, so it shows a short text and keeps the name.
            let (label, name, tip, next) = match self.layout {
                SettingsLayout::Window => (
                    "Side panel",
                    "Show settings as a side panel",
                    "Side panel|Dock Settings on the right, over the other panels",
                    SettingsLayout::Panel,
                ),
                SettingsLayout::Panel => (
                    "Window",
                    "Show settings as a window",
                    "Window|Show Settings as a large window with the categories on the left",
                    SettingsLayout::Window,
                ),
            };
            // Left to right, leaving the row's right end to the shell's overlay Close button
            // (`#setClose` in the original).
            let w = (ui.available_width() - 260.0).clamp(120.0, 320.0);
            let resp = ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("Search settings")
                    .desired_width(w)
                    .id_salt("set-search"),
            );
            ui.ctx()
                .accesskit_node_builder(resp.id, |n| n.set_label("Search settings"));
            self.search_had_focus = resp.has_focus();
            if resp.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && let Some(first) = search_settings(&self.query).first()
            {
                self.query.clear();
                self.open_to(first.sec);
            }
            let b = button(ui, label);
            ui.ctx().accesskit_node_builder(b.id, |n| n.set_label(name));
            if tooltip(b, tip).clicked() {
                self.layout = next;
            }
        });
    }

    /// The category list, or (while the search box has text) the matching cards.
    fn nav(&mut self, ui: &mut Ui) {
        let row = self.layout == SettingsLayout::Panel;
        ui.spacing_mut().item_spacing = vec2(NAV_GAP, NAV_GAP);
        let q = self.query.trim();
        if !q.is_empty() {
            // The nav is not drawn, so a pending open-focus would fire later, out of context.
            self.focus_nav = false;
            let hits = search_settings(q);
            if hits.is_empty() {
                one_line_label(ui, &format!("No setting matches \u{201c}{q}\u{201d}."));
            }
            for s in hits {
                let cat = settings_category(s.cat).map_or("", |c| c.label);
                let w = ui.available_width();
                let resp = ui
                    .add(
                        egui::Button::new(format!("{}  \u{b7}  {cat}", s.title))
                            .truncate()
                            .min_size(vec2(w, NAV_ITEM_H)),
                    )
                    .on_hover_text(format!("{}\n{cat}", s.title));
                if resp.clicked() {
                    self.query.clear();
                    self.open_to(s.sec);
                }
            }
            return;
        }
        let mut draw = |ui: &mut Ui| {
            for c in SETTINGS_CATEGORIES {
                let on = c.id == self.cat;
                let size = if row {
                    vec2(0.0, NAV_ITEM_H - 4.0)
                } else {
                    vec2(ui.available_width(), NAV_ITEM_H)
                };
                let b = egui::Button::selectable(on, c.label)
                    .truncate()
                    .min_size(size);
                let resp = tooltip(ui.add(b), &format!("{}|{}", c.label, c.blurb));
                if on && self.focus_nav {
                    resp.request_focus();
                    self.focus_nav = false;
                }
                if resp.clicked() {
                    self.cat = c.id;
                }
            }
        };
        if row {
            ScrollArea::horizontal()
                .id_salt("set-nav-row")
                .show(ui, |ui| ui.horizontal(|ui| draw(ui)));
        } else {
            draw(ui);
        }
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let p = ctx.palette();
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
            ui.spacing_mut().item_spacing.y = card::CARD_GAP;
            let label = settings_category(self.cat).map_or("", |c| c.label);
            ui.add(egui::Label::new(RichText::new(label).strong().size(16.0)).truncate());
            let mut req = cards::CardReq::default();
            for s in sections_of(self.cat) {
                if !self.cards.contains_key(s.sec)
                    && let Some(c) = cards::create(s.sec)
                {
                    self.cards.insert(s.sec, c);
                }
                let mut ported = self.cards.get_mut(s.sec);
                if let Some(c) = ported.as_mut()
                    && !c.shown(ctx)
                {
                    continue;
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
                let header = card::card(ui, p, s, &sub, fold, look, |ui| match ported {
                    Some(c) => c.ui(ui, ctx, &mut req),
                    None if s.sec == "settingsLayout" => {
                        picked = cards::settings_layout(ui, layout);
                    }
                    None => cards::not_ported(ui),
                });
                if let Some(l) = picked {
                    self.layout = l;
                }
                if header.clicked() {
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
                ui.label(
                    RichText::new(
                        "Keys are stored on this machine and passed to omp as env vars - never \
                         sent anywhere else. OAuth uses omp's own secure credential vault.",
                    )
                    .weak(),
                );
            }
        });
    }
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

    fn on_event(&mut self, event: &ShellEvent, _ctx: &AreaCtx<'_>) {
        match event {
            // `adoptWorkspace` renders Settings again: the other cards re-read the new folder. The
            // Workspace card stays (it keeps this session's git token and reloads itself).
            ShellEvent::WorkspaceOpened(_) => self
                .cards
                .retain(|sec, c| *sec == "workspace" || c.reopen()),
            ShellEvent::SettingsTarget(target) => self.open_to(target),
            ShellEvent::OpenInIde { .. }
            | ShellEvent::SendToChat(_)
            | ShellEvent::RightSurfaceOpened
            | ShellEvent::TurnEnded
            | ShellEvent::Recovery(_)
            | ShellEvent::SessionSwitching
            | ShellEvent::SessionOpened { .. }
            | ShellEvent::SessionReset
            | ShellEvent::SessionKept => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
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
        // `height: min(760px, calc(100vh - 64px))`, less the overlay's own close row. From the
        // screen, not `available_height`: the overlay sizes to its content, so that would never
        // grow past the first frame.
        let room = ui.ctx().content_rect().height() - 100.0;
        ui.set_height(room.clamp(300.0, 760.0));
        self.header(ui);
        ui.add_space(8.0);
        let line = ctx
            .palette()
            .color("line-soft")
            .unwrap_or(ui.visuals().widgets.noninteractive.bg_stroke.color);
        let rest = ui.available_rect_before_wrap();
        match self.layout {
            SettingsLayout::Window => {
                let nav_rect = Rect::from_min_size(rest.min, vec2(NAV_W, rest.height()));
                let body_rect =
                    Rect::from_min_max(rest.min + vec2(NAV_W + 1.0 + 16.0, 0.0), rest.max);
                ui.painter().vline(
                    nav_rect.right() + 0.5,
                    rest.y_range(),
                    egui::Stroke::new(1.0, line),
                );
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(nav_rect.shrink2(vec2(8.0, 0.0))),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("set-nav")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.nav(ui));
                    },
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                    self.body(ui, ctx);
                });
            }
            SettingsLayout::Panel => {
                ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| {
                    Frame::new()
                        .inner_margin(Margin::symmetric(0, 4))
                        .corner_radius(CornerRadius::ZERO)
                        .show(ui, |ui| {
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
                    ui.painter()
                        .hline(rest.x_range(), y, egui::Stroke::new(1.0, line));
                    ui.add_space(10.0);
                    self.body(ui, ctx);
                });
            }
        }
        ui.allocate_rect(rest, Sense::hover());
    }
}
