// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The window chrome (`buildShell` in `desktop/renderer/app.ts`): title bar, left rail, main
//! area with the composer slot, right inspector, status line, and the overlay over the main area.
//!
//! Holds no security policy (ADR-R001 rule 8).

mod mounts;
mod nav;
mod omp_needed;

pub use mounts::Reveal;
pub use nav::Nav;

use egui::accesskit::Role;
use egui::{
    Align, Area as EguiArea, Button, CentralPanel, ComboBox, Frame, Id, Key, KeyboardShortcut,
    Layout, Modal, Modifiers, Order, Panel, Rect, RichText, ScrollArea, Ui, UiBuilder, vec2,
};
use lucid_ui_kit::theme::{self, Palette, Scheme, ThemeDef};
use lucid_ui_kit::widgets::{ToastOpts, ToastStack, ToastTone, button, one_line_label};

use crate::areas::ask_lucid::screen::{self, Surface};
use crate::areas::jobs::about::UpdateState;
use crate::areas::{
    self, Area, AreaCtx, AreaId, Engine, FileDialogs, MemPrefs, NoDialogs, Relaunch,
    RelaunchOutcome, RelaunchTicket, Requests, ShellEvent, UiPrefs,
};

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

/// What a global shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShortcutAction {
    /// Floats the area, or closes its float when it is floated (`askLucid().toggle()`).
    ToggleFloat(AreaId),
}

/// One global shortcut: taken before any area sees the keys, as the original's capture-phase
/// `keydown` listener on `window` (desktop/renderer/app.ts:19838).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Shortcut {
    /// The keys; [`Modifiers::COMMAND`] is Ctrl, or Cmd on macOS.
    pub keys: KeyboardShortcut,
    /// What they do.
    pub action: ShortcutAction,
}

/// Every global shortcut of the window.
pub const SHORTCUTS: &[Shortcut] = &[Shortcut {
    // Ctrl or Cmd+Shift+L, no Alt (P-ASKLUCID.3, ADR-0584).
    keys: KeyboardShortcut::new(
        Modifiers {
            alt: false,
            ctrl: false,
            shift: true,
            mac_cmd: false,
            command: true,
        },
        Key::L,
    ),
    action: ShortcutAction::ToggleFloat(AreaId::AskLucid),
}];

/// The window's own regions as Ask Lucid names them, in the order it reads them. Ask Lucid as
/// the main area is not something it reads.
fn regions(
    main: AreaId,
    [chat, rail, inspector, titlebar, status]: [Rect; 5],
) -> impl Iterator<Item = Surface> {
    let body = [
        (main != AreaId::AskLucid).then(|| surface(main.title(), "", chat)),
        Some(surface("Navigation rail", "", rail)),
        Some(surface("Inspector", "", inspector)),
    ];
    let bars = [("Title bar", titlebar), ("Status bar", status)].map(|(kind, rect)| Surface {
        chrome: true,
        ..surface(kind, "", rect)
    });
    body.into_iter().flatten().chain(bars)
}

/// A region of the window as Ask Lucid names it.
fn surface(kind: &'static str, title: &'static str, rect: Rect) -> Surface {
    Surface {
        kind,
        title,
        rect,
        chrome: false,
    }
}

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
    prefs: Box<dyn UiPrefs>,
    dialogs: Box<dyn FileDialogs>,
    main_rect: Option<Rect>,
    floating: Option<AreaId>,
    /// A dialog an area raised itself ([`Area::wants_float`], e.g. the agent's credential
    /// request): its own slot, drawn above the float, so Ask Lucid can neither hide nor replace it.
    prompt: Option<AreaId>,
    /// Navigation of the last frame, to see which surface opened.
    last_nav: Nav,
    relaunch: Option<(Relaunch, Vec<RelaunchTicket>)>,
    mounts: mounts::Mounts,
    omp_needed: omp_needed::OmpNeeded,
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
            prefs: Box::new(MemPrefs::default()),
            dialogs: Box::new(NoDialogs::default()),
            main_rect: None,
            floating: None,
            prompt: None,
            last_nav: Nav::default(),
            relaunch: None,
            mounts: mounts::Mounts::default(),
            omp_needed: omp_needed::OmpNeeded::default(),
        }
    }

    /// The same shell offering "Show report file" on incident reports, revealed with `reveal`.
    #[must_use]
    pub fn with_file_reveal(mut self, reveal: Reveal) -> Self {
        self.mounts.set_reveal(reveal);
        self
    }

    /// Shows, repaints or (`None`) hides the update card with the updater's state
    /// (`lucid:updateCard`). The native updater is not ported yet, so nothing feeds it.
    pub fn set_update_state(&mut self, state: Option<UpdateState>) {
        self.mounts.set_update_state(state);
    }

    /// The same shell keeping UI preferences in `prefs` (the default keeps them in memory).
    #[must_use]
    pub fn with_prefs(self, prefs: Box<dyn UiPrefs>) -> Self {
        Self { prefs, ..self }
    }

    /// The same shell running file dialogs with `dialogs` (the default fails every request).
    #[must_use]
    pub fn with_dialogs(self, dialogs: Box<dyn FileDialogs>) -> Self {
        Self { dialogs, ..self }
    }

    /// The area floated over the window, if any (see [`Area::floating_rect`]).
    pub fn floating(&self) -> Option<AreaId> {
        self.floating
    }

    /// The dialog an area raised over everything, if any (see [`Area::wants_float`]).
    pub fn prompt(&self) -> Option<AreaId> {
        self.prompt
    }

    /// Takes the relaunch an area asked for, with the tickets it answers. The app acts on it
    /// after the frame and reports how it ended with [`Shell::deliver_relaunch`].
    pub fn take_relaunch(&mut self) -> Option<(Relaunch, Vec<RelaunchTicket>)> {
        self.relaunch.take()
    }

    /// Shows the app's own `text` under `title` as a toast that stays until it is dismissed.
    pub fn show_notice(&mut self, title: &str, text: &str) {
        self.toasts
            .push(ToastOpts::new(title, text).tone(ToastTone::Warn));
    }

    /// Reports how a relaunch ended: every ticket gets `outcome`, and anything but
    /// [`RelaunchOutcome::Healthy`] also shows a toast, so a failure is never silent.
    pub fn deliver_relaunch(&mut self, tickets: &[RelaunchTicket], outcome: &RelaunchOutcome) {
        let why = match outcome {
            RelaunchOutcome::Healthy | RelaunchOutcome::LeftRunning => None,
            RelaunchOutcome::TooManyRestarts => {
                Some("The engine restarted too often; try again in a minute.".to_owned())
            }
            RelaunchOutcome::NotPossible(m) | RelaunchOutcome::Failed(m) => Some(m.clone()),
        };
        if let Some(why) = why {
            self.toasts
                .push(ToastOpts::new("Restart did not complete", why).tone(ToastTone::Danger));
        }
        self.requests.deliver_relaunch(tickets, outcome);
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
        let window = ui.max_rect();
        let time = ui.input(|i| i.time);
        let now_ms = self.mounts.now_ms(time);
        self.frame_start(palette, time);
        for s in SHORTCUTS {
            if ui.ctx().input_mut(|i| i.consume_shortcut(&s.keys)) {
                match s.action {
                    ShortcutAction::ToggleFloat(id) => {
                        self.floating = (self.floating != Some(id)).then_some(id);
                    }
                }
            }
        }

        let [rail, inspector, titlebar, status] = self.chrome_ui(ui, palette, wide);
        let mut avoid = vec![rail];

        let nav = self.nav;
        let Self {
            areas,
            requests,
            engine,
            prefs,
            mounts,
            ..
        } = self;
        let ctx = AreaCtx::new(palette, requests, engine.as_ref())
            .with_prefs(prefs.as_ref())
            .with_time(time);
        for area in areas.iter_mut() {
            area.background(&ctx);
        }
        let main = &mut areas[slot(nav.main())];
        let composer = (nav.main() == AreaId::Chat).then(|| {
            Panel::bottom("lucid-composer")
                .resizable(false)
                .show(ui, |ui| main.composer_ui(ui, &ctx))
                .response
                .rect
        });
        avoid.extend(composer);
        // Recovery notices: the thread tail in the conversation, and visible from every area.
        let recovery = mounts.recovery.has_ui().then(|| {
            Panel::bottom("lucid-recovery")
                .resizable(false)
                .show(ui, |ui| mounts.recovery.draw(ui, &ctx, now_ms))
                .response
                .rect
        });
        let rect = CentralPanel::default()
            .show(ui, |ui| main.ui(ui, &ctx))
            .response
            .rect;
        // An area hosting an `EmbeddedView` (Preview) places it in this rect.
        let covered = nav.main_covered()
            || self.floating.is_some()
            || self.prompt.is_some()
            || self.mounts.about.is_open();
        self.main_rect = (!covered).then_some(rect);

        let mut surfaces: Vec<Surface> = self.overlay_ui(ui, palette, rect).into_iter().collect();
        let chat = composer.into_iter().chain(recovery).fold(rect, Rect::union);
        surfaces.extend(regions(
            nav.main(),
            [chat, rail, inspector, titlebar, status],
        ));

        avoid.extend(self.float_ui(ui, palette, window));
        self.mounts_ui(ui, palette, &avoid, now_ms);
        self.frame_end(ui, palette);
        self.omp_needed.frame(ui, self.engine.as_ref());
        screen::publish(
            ui.ctx(),
            screen::Layout {
                surfaces,
                skip: self.toasts.layer_ids().collect(),
            },
        );
    }

    /// Draws the bars around the main area. Returns rail, inspector, title bar and status bar.
    fn chrome_ui(&mut self, ui: &mut Ui, palette: &'static Palette, wide: usize) -> [Rect; 4] {
        let titlebar = Panel::top("lucid-titlebar")
            .exact_size(TITLEBAR_H)
            .resizable(false)
            .show(ui, |ui| self.titlebar(ui, palette))
            .response
            .rect;
        let status = Panel::bottom("lucid-status")
            .exact_size(STATUS_H)
            .resizable(false)
            .show(ui, |ui| self.status(ui))
            .response
            .rect;
        let rail = Panel::left("lucid-rail")
            .exact_size(RAIL_W[wide])
            .resizable(false)
            .show(ui, |ui| self.rail(ui, palette))
            .response
            .rect;
        let inspector = Panel::right("lucid-inspector")
            .exact_size(INSPECTOR_W[wide])
            .resizable(false)
            .show(ui, |ui| {
                ui.heading("Inspector");
                one_line_label(ui, "Security, memory and metrics are not ported yet.");
                let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
                    .with_prefs(self.prefs.as_ref());
                for a in &mut self.areas {
                    a.metrics_ui(ui, &ctx);
                }
            })
            .response
            .rect;
        [rail, inspector, titlebar, status]
    }

    /// Draws the overlay over the main area at `rect`, when one is open. Returns it as Ask
    /// Lucid reads it.
    fn overlay_ui(&mut self, ui: &Ui, palette: &'static Palette, rect: Rect) -> Option<Surface> {
        // The overlay is an egui `Modal`: Esc (when no popup is open) or a press outside it,
        // the rail included, closes it.
        let top = self.nav.overlay()?;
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
            let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
                .with_prefs(self.prefs.as_ref());
            self.areas[slot(top)].ui(ui, &ctx);
            close
        });
        let shown = surface("Dialog", top.title(), resp.response.rect);
        // Esc or a press outside belongs to a float or dialog drawn above the overlay.
        let on_top = self.floating.is_some() || self.prompt.is_some();
        if resp.inner || (resp.should_close() && !on_top) {
            self.nav = self.nav.back();
        }
        Some(shown)
    }

    /// What the shell mounts itself, over every area: What's new, About, the update card and the
    /// recovery run.
    fn mounts_ui(&mut self, ui: &mut Ui, palette: &'static Palette, avoid: &[Rect], now_ms: i64) {
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref());
        let tour = (self.nav.main() == AreaId::Onboarding).then_some(AreaId::Onboarding);
        self.mounts.whats_new(ui, &ctx, self.prompt.or(tour));
        self.mounts.overlays(ui, &ctx, avoid);
        self.mounts.drive_recovery(ui, &ctx, now_ms);
    }

    /// After every area drew: acts on what they asked for.
    fn frame_end(&mut self, ui: &Ui, palette: &'static Palette) {
        // An event raised off a reply must not wait for the next input.
        if self.requests.needs_frame() {
            ui.ctx().request_repaint();
        }
        if let Some(id) = self.requests.take_open() {
            self.nav = self.nav.open(id);
        }
        // Right-edge surfaces are mutually exclusive (`closeIde` in app.ts).
        if self.nav != self.last_nav {
            self.last_nav = self.nav;
            if shares_the_right_edge(self.nav) {
                let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
                    .with_prefs(self.prefs.as_ref());
                self.areas[slot(AreaId::Ide)].on_event(&ShellEvent::RightSurfaceOpened, &ctx);
                ui.ctx().request_repaint();
            }
        }
        for key in self.requests.take_dismissed() {
            self.toasts.dismiss_key(key);
        }
        for t in self.requests.take_toasts() {
            self.toasts.push(t);
        }
        if let Some(id) = self.requests.take_theme() {
            self.set_theme(&id);
        }
        for (t, d) in self.requests.take_dialogs() {
            self.dialogs.open(t, d);
        }
        if let Some(id) = self.requests.take_float() {
            self.floating = Some(id);
        }
        if let Some((r, mut tickets)) = self.requests.take_relaunch() {
            self.relaunch = Some(match self.relaunch.take() {
                Some((was, mut earlier)) => {
                    earlier.append(&mut tickets);
                    (if was == Relaunch::App { was } else { r }, earlier)
                }
                None => (r, tickets),
            });
        }
        for url in self.requests.take_external() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        self.toasts.show(ui.ctx(), palette);
    }

    /// Before any area draws: dialog results, last frame's events, and floats areas ask for.
    fn frame_start(&mut self, palette: &'static Palette, time: f64) {
        for (t, r) in self.dialogs.poll() {
            self.requests.deliver_dialog(t, r);
        }
        let events = self.requests.take_events();
        // Opening the Editor closes Settings and the knowledge graph (`setIdeExclusivity`).
        if events
            .iter()
            .any(|e| matches!(e, ShellEvent::OpenInIde { .. }))
        {
            self.nav = self.nav.back();
            if matches!(self.nav.main(), AreaId::KnowledgeFlat | AreaId::Kgw) {
                self.nav = self.nav.open(AreaId::Chat);
            }
            self.last_nav = self.nav;
        }
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref())
            .with_time(time);
        for a in &mut self.areas {
            for e in &events {
                a.on_event(e, &ctx);
            }
        }
        for a in &mut self.areas {
            if a.wants_float(&ctx) && self.prompt.is_none() {
                self.prompt = Some(a.id());
            }
        }
    }

    /// Draws the float, the Editor drawer over it, and the dialog above both. An area with no
    /// rect drops its slot. Returns where they were drawn.
    fn float_ui(&mut self, ui: &mut Ui, palette: &'static Palette, window: Rect) -> Vec<Rect> {
        let mut drawn = Vec::new();
        if let Some(id) = self.floating.filter(|f| Some(*f) != self.prompt) {
            match self.draw_floating(ui, palette, window, id, "lucid-float") {
                (true, _) => self.floating = None,
                (false, rect) => drawn.extend(rect),
            }
        }
        if let Some(id) = self.prompt {
            match self.draw_floating(ui, palette, window, id, "lucid-prompt") {
                (true, _) => self.prompt = None,
                (false, rect) => drawn.extend(rect),
            }
        }
        let (closed, rect) = self.draw_floating(ui, palette, window, AreaId::Ide, "lucid-ide");
        if !closed {
            drawn.extend(rect);
            // The Editor drawer is egui too: an embedded web view would cover it.
            self.main_rect = None;
            if self.prompt.is_some() {
                ui.ctx().move_to_top(egui::LayerId::new(
                    Order::Foreground,
                    Id::unique("lucid-prompt"),
                ));
            }
        }
        drawn
    }

    /// Draws area `id` in the rect it asks for, on top of every layer drawn so far. Returns
    /// whether it closed (no rect, or its own close) and where it was drawn.
    fn draw_floating(
        &mut self,
        ui: &mut Ui,
        palette: &'static Palette,
        window: Rect,
        id: AreaId,
        layer: &'static str,
    ) -> (bool, Option<Rect>) {
        let window = Rect::from_min_max(window.min + vec2(0.0, TITLEBAR_H), window.max);
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref());
        let area = &mut self.areas[slot(id)];
        let Some(rect) = area.floating_rect(window, &ctx) else {
            return (true, None);
        };
        let dialog = area.floating_dialog();
        let modal = dialog.as_ref().is_some_and(|d| d.modal);
        let frame = Frame::window(ui.style());
        let size = rect.size() - frame.total_margin().sum();
        let framed = |ui: &mut Ui| {
            frame.show(ui, |ui| {
                if let Some(d) = &dialog {
                    ui.ctx().accesskit_node_builder(ui.unique_id(), |n| {
                        n.set_role(Role::Dialog);
                        n.set_label(d.title.as_str());
                        if d.modal {
                            n.set_modal();
                        }
                    });
                }
                if modal {
                    ui.set_width(size.x);
                }
                ui.scope_builder(
                    UiBuilder::new().max_rect(Rect::from_min_size(ui.cursor().min, size)),
                    |ui| area.floating_ui(ui, &ctx),
                )
                .inner
            })
        };
        // The rect is the frame's: a modal's own also covers the backdrop, the whole window.
        let (shown, layer_id) = if modal {
            let resp = Modal::new(Id::unique(layer))
                .frame(Frame::NONE)
                .show(ui.ctx(), framed);
            (resp.inner, resp.response.layer_id)
        } else {
            let resp = EguiArea::new(Id::unique(layer))
                .order(Order::Foreground)
                .fixed_pos(rect.min)
                .show(ui.ctx(), framed);
            (resp.inner, resp.response.layer_id)
        };
        // Over any overlay too: Ask Lucid opens over any popup (P-ASKLUCID.3).
        ui.ctx().move_to_top(layer_id);
        (shown.inner, Some(shown.response.rect))
    }

    fn titlebar(&mut self, ui: &mut Ui, palette: &'static Palette) {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new("LUCID").strong().size(16.0));
            let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
                .with_prefs(self.prefs.as_ref());
            for a in &mut self.areas {
                a.titlebar_chip_ui(ui, &ctx);
            }
            self.mounts.bell.ui(ui, &ctx);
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

    fn rail(&mut self, ui: &mut Ui, palette: &'static Palette) {
        // About stays at the foot of the rail, outside the scrolled entries.
        Panel::bottom("lucid-rail-foot")
            .resizable(false)
            .show(ui, |ui| {
                let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
                    .with_prefs(self.prefs.as_ref());
                ui.add_space(RAIL_GAP);
                self.mounts.about_button(ui, &ctx);
            });
        ScrollArea::vertical().show(ui, |ui| {
            lucid_ui_kit::clip::report_clip(ui);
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

/// Whether `nav` shows a surface that closes the Editor panel (`closeIde`'s callers).
fn shares_the_right_edge(nav: Nav) -> bool {
    nav.overlay().is_some()
        || matches!(
            nav.main(),
            AreaId::KnowledgeFlat | AreaId::Kgw | AreaId::Preview | AreaId::Remote
        )
}

/// Index of `id` in [`AreaId::ALL`].
fn slot(id: AreaId) -> usize {
    AreaId::ALL
        .iter()
        .position(|a| *a == id)
        .expect("AreaId::ALL lists every area")
}

#[cfg(test)]
mod tests {
    use egui::Key;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;
    use crate::areas::NoEngine;

    /// A test area that floats in a fixed rect; `raise` makes it ask for the dialog slot.
    #[derive(Debug)]
    struct Floater {
        id: AreaId,
        label: &'static str,
        raise: bool,
        at: f32,
    }

    impl Area for Floater {
        fn id(&self) -> AreaId {
            self.id
        }
        fn ui(&mut self, _ui: &mut Ui, _ctx: &AreaCtx<'_>) {}
        fn floating_rect(&mut self, window: Rect, _ctx: &AreaCtx<'_>) -> Option<Rect> {
            Some(Rect::from_min_size(
                window.min + vec2(self.at, 40.0),
                vec2(300.0, 200.0),
            ))
        }
        fn floating_ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) -> bool {
            ui.label(self.label);
            false
        }
        fn wants_float(&mut self, _ctx: &AreaCtx<'_>) -> bool {
            self.raise
        }
    }

    fn shell() -> Harness<'static, Shell> {
        let mut shell = Shell::new(Box::new(NoEngine));
        shell.areas[slot(AreaId::AskLucid)] = Box::new(Floater {
            id: AreaId::AskLucid,
            label: "Ask Lucid panel",
            raise: false,
            at: 20.0,
        });
        shell.areas[slot(AreaId::Vault)] = Box::new(Floater {
            id: AreaId::Vault,
            label: "Credential request",
            raise: true,
            at: 400.0,
        });
        shell.floating = Some(AreaId::AskLucid);
        let mut h = Harness::builder()
            .with_size(vec2(1320.0, 860.0))
            .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
        h.run();
        h
    }

    /// An open Ask Lucid panel neither hides nor replaces the agent's credential request.
    #[test]
    fn a_raised_dialog_shows_over_an_open_float() {
        let mut h = shell();
        h.get_by_label("Credential request");
        h.get_by_label("Ask Lucid panel");
        assert_eq!(h.state().prompt(), Some(AreaId::Vault));
        assert_eq!(h.state().floating(), Some(AreaId::AskLucid));
        // The Ask Lucid shortcut toggles only the float.
        let keys = SHORTCUTS[0].keys;
        h.key_press_modifiers(keys.modifiers, keys.logical_key);
        h.run();
        assert_eq!(h.state().floating(), None);
        assert_eq!(h.state().prompt(), Some(AreaId::Vault));
        h.get_by_label("Credential request");
    }

    /// Esc with a panel above the Settings overlay does not close Settings.
    #[test]
    fn esc_does_not_close_the_overlay_under_a_float() {
        let mut h = shell();
        let nav = h.state().nav().open(AreaId::Settings);
        h.state_mut().set_nav(nav);
        h.run();
        h.key_press(Key::Escape);
        h.run();
        assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings));
    }
}
