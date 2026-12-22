// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The window chrome (`buildShell` in `desktop/renderer/app.ts`): title bar, left rail, main
//! area with the composer slot, right inspector, status line, and the overlay over the main area.
//!
//! Holds no security policy (ADR-R001 rule 8).

mod nav;

pub use nav::Nav;

use egui::{
    Align, Button, CentralPanel, ComboBox, Id, Layout, Modal, Panel, Rect, RichText, ScrollArea,
    Ui, vec2,
};
use lucid_ui_kit::theme::{self, Palette, Scheme, ThemeDef};
use lucid_ui_kit::widgets::{ToastStack, button, one_line_label};

use crate::areas::{self, Area, AreaCtx, AreaId, Engine, Requests};

/// The window title, `BUILD.displayName` of the Lucid Agent flavor (`desktop/build_flavor.ts`).
pub const WINDOW_TITLE: &str = "Lucid Agent";
/// Smallest window, `minWidth` and `minHeight` in `desktop/main.ts`.
pub const MIN_SIZE: [f32; 2] = [940.0, 600.0];
/// First window size, `width` and `height` in `desktop/main.ts`.
pub const START_SIZE: [f32; 2] = [1320.0, 860.0];

/// `.titlebar` height in styles.css.
const TITLEBAR_H: f32 = 40.0;
/// `.statusbar` height in styles.css.
const STATUS_H: f32 = 30.0;
/// Below this window width the rail and inspector take their narrow widths.
const WIDE_FROM: f32 = 1200.0;
/// Rail width. Wider than the original's 54 px icon rail: the rail shows one-line labels.
const RAIL_W: [f32; 2] = [168.0, 200.0];
/// Inspector width; the original defaults to 440 px and resizes.
const INSPECTOR_W: [f32; 2] = [240.0, 320.0];
/// Height of a rail entry.
const RAIL_ITEM_H: f32 = 28.0;
/// Vertical gap between rail entries (the kit audit wants at least 6).
const RAIL_GAP: f32 = 6.0;

/// The whole window: navigation, the areas, the theme and the toasts.
#[derive(Debug)]
pub struct Shell {
    nav: Nav,
    /// One per [`AreaId::ALL`] entry, same order.
    areas: Vec<Box<dyn Area>>,
    theme: &'static ThemeDef,
    applied: Option<&'static str>,
    toasts: ToastStack,
    requests: Requests,
    engine: Box<dyn Engine>,
    main_rect: Option<Rect>,
}

impl Shell {
    /// A shell on the default theme, showing the conversation, calling `engine`.
    pub fn new(engine: Box<dyn Engine>) -> Self {
        Self {
            nav: Nav::default(),
            areas: AreaId::ALL.into_iter().map(areas::create).collect(),
            theme: theme::resolve_theme(None, Scheme::Dark),
            applied: None,
            toasts: ToastStack::default(),
            requests: Requests::default(),
            engine,
            main_rect: None,
        }
    }

    /// Current navigation.
    pub fn nav(&self) -> Nav {
        self.nav
    }

    /// Navigates to `nav`.
    pub fn set_nav(&mut self, nav: Nav) {
        self.nav = nav;
    }

    /// The selected theme id (theme.ts `THEMES`).
    pub fn theme_id(&self) -> &'static str {
        self.theme.id
    }

    /// Selects the theme `id`; an unknown id falls back to the default, as `resolveTheme` does.
    /// `system` resolves to Lucid Dark: the OS scheme is not read yet (the settings unit owns it),
    /// matching the kept `themeAttr` quirk.
    pub fn set_theme(&mut self, id: &str) {
        self.theme = theme::resolve_theme(Some(id), Scheme::Dark);
    }

    /// Where an embedded web view may sit this frame: the main area's rect, or `None` while egui
    /// draws over it (an overlay is open) and the view must hide (ADR-R002).
    pub fn main_rect(&self) -> Option<Rect> {
        self.main_rect
    }

    fn palette(&self) -> &'static Palette {
        theme::palette(self.theme.id).unwrap_or_else(theme::lucid_dark)
    }

    /// Draws one frame of the window into the root `ui`.
    pub fn ui(&mut self, ui: &mut Ui) {
        let palette = self.palette();
        if self.applied != Some(self.theme.id) {
            theme::apply(ui.ctx(), palette);
            self.applied = Some(self.theme.id);
        }
        let wide = usize::from(ui.available_width() >= WIDE_FROM);

        Panel::top("lucid-titlebar")
            .exact_size(TITLEBAR_H)
            .resizable(false)
            .show(ui, |ui| self.titlebar(ui));
        Panel::bottom("lucid-status")
            .exact_size(STATUS_H)
            .resizable(false)
            .show(ui, |ui| self.status(ui));
        Panel::left("lucid-rail")
            .exact_size(RAIL_W[wide])
            .resizable(false)
            .show(ui, |ui| self.rail(ui));
        Panel::right("lucid-inspector")
            .exact_size(INSPECTOR_W[wide])
            .resizable(false)
            .show(ui, |ui| {
                ui.heading("Inspector");
                one_line_label(ui, "Security, memory and metrics are not ported yet.");
            });

        let nav = self.nav;
        let Self {
            areas,
            requests,
            engine,
            ..
        } = self;
        let ctx = AreaCtx::new(palette, requests, engine.as_ref());
        let drawn = [Some(nav.main()), nav.overlay()].map(|id| id.map(slot));
        for (i, area) in areas.iter_mut().enumerate() {
            if !drawn.contains(&Some(i)) {
                area.background(ui.ctx(), &ctx);
            }
        }
        let main = &mut areas[slot(nav.main())];
        if nav.main() == AreaId::Chat {
            Panel::bottom("lucid-composer")
                .resizable(false)
                .show(ui, |ui| main.composer_ui(ui, &ctx));
        }
        let rect = CentralPanel::default()
            .show(ui, |ui| main.ui(ui, &ctx))
            .response
            .rect;
        // An area hosting an `EmbeddedView` (Preview) places it in this rect.
        self.main_rect = (!nav.main_covered()).then_some(rect);

        // The overlay is an egui `Modal`: Esc (when no popup is open) or a press outside it,
        // the rail included, closes it.
        if let Some(top) = nav.overlay() {
            let width = (rect.width() * 0.8).max(MIN_SIZE[0] * 0.5);
            let resp = Modal::new(Id::unique("lucid-overlay")).show(ui.ctx(), |ui| {
                ui.set_width(width);
                // The area draws its own heading; the overlay adds only the way out.
                let close = ui
                    .horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            button(ui, "Close").on_hover_text("Close (Esc)").clicked()
                        })
                        .inner
                    })
                    .inner;
                let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref());
                self.areas[slot(top)].ui(ui, &ctx);
                close
            });
            if resp.inner || resp.should_close() {
                self.nav = self.nav.back();
            }
        }

        if let Some(id) = self.requests.take_open() {
            self.nav = self.nav.open(id);
        }
        for key in self.requests.take_dismissed() {
            self.toasts.dismiss_key(key);
        }
        for t in self.requests.take_toasts() {
            self.toasts.push(t);
        }
        for url in self.requests.take_external() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        self.toasts.show(ui.ctx(), palette);
    }

    fn titlebar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new("LUCID").strong().size(16.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let current = self.theme;
                ComboBox::from_label("Theme")
                    .width(200.0)
                    .truncate()
                    .selected_text(current.label)
                    .show_ui(ui, |ui| {
                        for (i, (_, defs)) in theme::theme_groups().into_iter().enumerate() {
                            if i > 0 {
                                ui.separator();
                            }
                            for d in defs {
                                if ui.selectable_label(d.id == current.id, d.label).clicked() {
                                    self.theme = d;
                                }
                            }
                        }
                    })
                    .response
                    .on_hover_text("Theme");
            });
        });
    }

    fn status(&self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            one_line_label(ui, &format!("{WINDOW_TITLE} {}", env!("CARGO_PKG_VERSION")));
            ui.separator();
            one_line_label(
                ui,
                if self.engine.is_running() {
                    "Engine running"
                } else {
                    "Engine not started"
                },
            );
            ui.separator();
            one_line_label(ui, self.nav.overlay().unwrap_or(self.nav.main()).title());
            ui.separator();
            one_line_label(ui, self.theme.label);
        });
    }

    fn rail(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = RAIL_GAP;
            let w = ui.available_width();
            for id in AreaId::ALL.into_iter().filter(|a| a.on_rail()) {
                let selected = self.nav.main() == id || self.nav.overlay() == Some(id);
                let resp = ui
                    .add(
                        Button::selectable(selected, id.title())
                            .truncate()
                            .min_size(vec2(w, RAIL_ITEM_H)),
                    )
                    .on_hover_text(id.title());
                if resp.clicked() {
                    self.nav = self.nav.open(id);
                }
            }
        });
    }
}

/// Index of `id` in [`AreaId::ALL`].
fn slot(id: AreaId) -> usize {
    AreaId::ALL
        .iter()
        .position(|a| *a == id)
        .expect("AreaId::ALL lists every area")
}
