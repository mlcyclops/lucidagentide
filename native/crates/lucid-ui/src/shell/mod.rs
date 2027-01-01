// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The window chrome (`buildShell` in `desktop/renderer/app.ts`): title bar, left rail, main
//! area with the composer slot, inspector, status bar, and the places areas open in
//! (`docs/parity/visual/places.md`).
//!
//! Holds no security policy (ADR-R001 rule 8).

mod close_guard;
mod frame;
mod inspector;
mod memory;
mod mounts;
mod nav;
mod omp_needed;
mod paint;
pub(crate) mod places;
pub(crate) mod rail;
mod saved_theme;
mod search;
mod security;
mod sidebar;
pub(crate) mod signals;
mod statusbar;
mod titlebar;
pub(crate) mod windows;

pub use close_guard::AtRisk;
pub use mounts::Reveal;
pub use nav::Nav;

use egui::accesskit::Role;
use egui::{
    Area as EguiArea, CentralPanel, Frame, Id, Key, KeyboardShortcut, LayerId, Modal, Modifiers,
    Order, Panel, Rect, Ui, UiBuilder, vec2,
};
use lucid_ui_kit::parts;
use lucid_ui_kit::theme::{self, Palette, Scheme, ThemeDef};
use lucid_ui_kit::widgets::{ToastOpts, ToastStack, ToastTone, raise_panel};

use self::frame::{FOLD_BELOW, ZOOM_STEP};
use self::paint::color;
use self::places::{Form, form};
use self::saved_theme::{SavedTheme, THEME_KEY};
use crate::areas::ask_lucid::screen::{self, Surface};
use crate::areas::jobs::about::UpdateState;
use crate::areas::providers::ModelsRefreshed;
use crate::areas::{
    self, Area, AreaCtx, AreaId, Engine, FileDialogs, MemPrefs, NoDialogs, PressArea, Relaunch,
    RelaunchOutcome, RelaunchTicket, Requests, ShellEvent, UiPrefs,
};
use crate::old_window::{self, OldPage, Place};

/// The window title, `BUILD.displayName` of the Lucid Agent flavor (`desktop/build_flavor.ts`).
pub const WINDOW_TITLE: &str = "Lucid Agent";
/// Smallest window, `minWidth` and `minHeight` in `desktop/main.ts`.
pub const MIN_SIZE: [f32; 2] = [940.0, 600.0];
/// First window size, `width` and `height` in `desktop/main.ts`.
pub const START_SIZE: [f32; 2] = [1320.0, 860.0];

/// What a global shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShortcutAction {
    /// Floats the area, or closes its float when it is floated (`askLucid().toggle()`).
    ToggleFloat(AreaId),
    /// Text zoom one step up (`nudgeZoom(0.1)`).
    ZoomIn,
    /// Text zoom one step down.
    ZoomOut,
    /// Text zoom back to 100%.
    ZoomReset,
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

/// Ctrl, or Cmd on macOS, and `key`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
const fn command(key: Key, shift: bool, action: ShortcutAction) -> Shortcut {
    Shortcut {
        keys: KeyboardShortcut::new(
            Modifiers {
                alt: false,
                ctrl: false,
                shift,
                mac_cmd: false,
                command: true,
            },
            key,
        ),
        action,
    }
}

/// Every global shortcut of the window. Search's own (`/`, Ctrl+K) are the palette's.
pub const SHORTCUTS: &[Shortcut] = &[
    // Ctrl or Cmd+Shift+L, no Alt (P-ASKLUCID.3, ADR-0584).
    command(Key::L, true, ShortcutAction::ToggleFloat(AreaId::AskLucid)),
    command(Key::Plus, false, ShortcutAction::ZoomIn),
    command(Key::Equals, false, ShortcutAction::ZoomIn),
    command(Key::Minus, false, ShortcutAction::ZoomOut),
    command(Key::Num0, false, ShortcutAction::ZoomReset),
];

/// Where the parts of the window are this frame.
#[derive(Debug)]
struct Regions {
    /// The area that is open: the side panel's content, or the center.
    main: Rect,
    /// The conversation with its message box, or the area in its place.
    center: Rect,
    rail: Rect,
    sidebar: Option<Rect>,
    inspector: Option<Rect>,
    side: Option<Rect>,
    status: Rect,
}

/// The window's own regions as Ask Lucid names them, in the order it reads them. Ask Lucid as
/// the main area is not something it reads.
fn regions(main: AreaId, r: &Regions, titlebar: Rect) -> impl Iterator<Item = Surface> {
    let center = match form(main) {
        Form::Center => main,
        _ => AreaId::Chat,
    };
    let body = [
        r.side.map(|rect| surface(main.title(), "", rect)),
        (center != AreaId::AskLucid).then(|| surface(center.title(), "", r.center)),
        r.sidebar.map(|rect| surface("Sessions", "", rect)),
        Some(surface("Navigation rail", "", r.rail)),
        r.inspector.map(|rect| surface("Inspector", "", rect)),
    ];
    let bars = [("Title bar", titlebar), ("Status bar", r.status)].map(|(kind, rect)| Surface {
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

/// Under this window width, Ask Lucid docked right and the sessions panel leave the chat no room.
const NARROW_WITH_ASK: f32 = 1100.0;

/// The whole window: navigation, the areas, the theme and the toasts.
#[derive(Debug)]
pub struct Shell {
    nav: Nav,
    /// One per [`AreaId::ALL`] entry, same order.
    areas: Vec<Box<dyn Area>>,
    theme: &'static ThemeDef,
    applied: Option<&'static str>,
    saved_theme: SavedTheme,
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
    /// What had the focus when the overlay opened; it gets it back.
    /// Whether Ask Lucid is docked at the right in this frame.
    ask_right: bool,
    opener: Option<Id>,
    /// Typed before the message box could take it, oldest first.
    ahead: Vec<egui::Event>,
    /// When the user last typed.
    typed_at: Option<f64>,
    /// A text field of an area had the focus and the user has not left it ([`Shell::field_keeps_typing`]).
    in_field: bool,
    relaunch: Option<(Relaunch, Vec<RelaunchTicket>)>,
    mounts: mounts::Mounts,
    omp_needed: omp_needed::OmpNeeded,
    frame: frame::Frame,
    /// What global search lists.
    sources: crate::areas::palette::Sources,
    docks: windows::Docks,
    /// Width of the title bar's right group last frame.
    bar_end_w: f32,
    /// The zoom controls hang under the magnifier.
    zoom_shown: bool,
    /// Where the model chip is, for what hangs from it.
    model_chip: Option<Rect>,
    /// The old window, while a place that is not ported is open.
    old: Option<OldPage>,
    /// The layer that had the keyboard focus last frame: egui drops the focus on Escape before
    /// anything is drawn.
    focus_layer: Option<LayerId>,
    /// The question before a close that would lose work.
    close: close_guard::CloseGuard,
    /// Fleet agents at work, as the app last read them from the engine.
    working_agents: usize,
    /// The dialog that was up at the end of the last frame.
    dialog: Option<LayerId>,
}

/// How long after a key the user still counts as typing.
const TYPING_S: f64 = 3.0;

/// Text, a paste, or a key without Ctrl, Alt or Cmd that is not for the window.
fn is_typing(e: &egui::Event) -> bool {
    match e {
        egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Ime(_) => true,
        egui::Event::Key { key, modifiers, .. } => {
            let combined = modifiers.ctrl || modifiers.alt || modifiers.command;
            !combined && !matches!(key, egui::Key::Escape | egui::Key::Tab)
        }
        _ => false,
    }
}

/// Whether `typed` wrote anything: a key alone, or blanks, leave no prompt.
fn writes(typed: &[egui::Event]) -> bool {
    typed.iter().any(|e| match e {
        egui::Event::Text(t)
        | egui::Event::Paste(t)
        | egui::Event::Ime(egui::ImeEvent::Commit(t)) => !t.trim().is_empty(),
        _ => false,
    })
}

/// Enter, with or without Shift, down or up.
fn is_enter(e: &egui::Event) -> bool {
    matches!(
        e,
        egui::Event::Key {
            key: egui::Key::Enter,
            ..
        }
    )
}

/// A text field other than the message box has the focus.
fn other_field(ui: &Ui) -> bool {
    ui.ctx().text_edit_focused()
        && ui.memory(egui::Memory::focused) != Some(areas::chat::message_box())
}

/// Takes the Escape presses out of this frame's input.
fn take_escape(i: &mut egui::InputState) -> Vec<egui::Event> {
    let is = |e: &mut egui::Event| {
        matches!(
            e,
            egui::Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            }
        )
    };
    i.events.extract_if(.., is).collect()
}

/// The layer of the widget that has the focus. Not `read_response`: that takes the focus from a widget
/// another layer was pressed over.
fn focus_layer(ui: &Ui) -> Option<LayerId> {
    let id = ui.memory(egui::Memory::focused)?;
    ui.ctx().viewport(|v| {
        let w = v.this_pass.widgets.get(id);
        w.or_else(|| v.prev_pass.widgets.get(id))
            .map(|w| w.layer_id)
    })
}

impl Shell {
    /// A shell on the default theme, showing the conversation, calling `engine`.
    pub fn new(engine: Box<dyn Engine>) -> Self {
        Self {
            nav: Nav::default(),
            areas: AreaId::ALL.into_iter().map(areas::create).collect(),
            theme: theme::resolve_theme(None, Scheme::Dark),
            applied: None,
            saved_theme: SavedTheme::default(),
            toasts: ToastStack::default(),
            requests: Requests::default(),
            engine,
            prefs: Box::new(MemPrefs::default()),
            dialogs: Box::new(NoDialogs::default()),
            main_rect: None,
            floating: None,
            prompt: None,
            last_nav: Nav::default(),
            opener: None,
            ask_right: false,
            ahead: Vec::new(),
            typed_at: None,
            in_field: false,
            relaunch: None,
            mounts: mounts::Mounts::default(),
            omp_needed: omp_needed::OmpNeeded::default(),
            frame: frame::Frame::default(),
            sources: crate::areas::palette::Sources::default(),
            docks: windows::Docks::default(),
            bar_end_w: 260.0,
            zoom_shown: false,
            model_chip: None,
            old: None,
            focus_layer: None,
            close: close_guard::CloseGuard::default(),
            working_agents: 0,
            dialog: None,
        }
    }

    /// The scale the window wants to be drawn at: the user's text zoom times the app's own 1.08
    /// (`applyZoom`, app.ts). The app hands it to `egui::Context::set_zoom_factor`; tests that
    /// do not are drawn in plain CSS pixels.
    pub fn scale(&mut self) -> f32 {
        self.frame.load(self.prefs.as_ref());
        self.frame.scale()
    }

    /// The same shell offering "Show report file" on incident reports, revealed with `reveal`.
    #[must_use]
    pub fn with_file_reveal(mut self, reveal: Reveal) -> Self {
        self.mounts.set_reveal(reveal);
        self
    }

    /// Shows, repaints or (`None`) hides the update card with the updater's state
    /// (`lucid:updateCard`).
    pub fn set_update_state(&mut self, state: Option<UpdateState>) {
        self.mounts.set_update_state(state);
    }

    /// The version of the update card a button was pressed on, and the button's index.
    pub fn take_update_choice(&mut self) -> Option<(String, usize)> {
        self.mounts.card.take_choice()
    }

    /// This install checks for updates: About offers "Check for updates".
    pub fn allow_update_checks(&mut self) {
        self.mounts.about.allow_update_checks();
    }

    /// Takes a press on About's "Check for updates".
    pub fn take_update_check(&mut self) -> bool {
        self.mounts.about.take_check_for_updates()
    }

    /// The answer to a check that offers nothing: a toast that goes by itself.
    pub fn update_notice(&mut self, text: &str) {
        self.toasts
            .push(crate::areas::jobs::about::update_notice(text));
    }

    /// Whether the user answered the close question with "Stay" since this was last asked.
    pub fn take_stayed(&mut self) -> bool {
        self.close.take_stayed()
    }

    /// The same shell keeping UI preferences in `prefs` (the default keeps them in memory).
    #[must_use]
    pub fn with_prefs(mut self, prefs: Box<dyn UiPrefs>) -> Self {
        if let Some(id) = prefs.get(THEME_KEY) {
            self.set_theme(&id);
        }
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

    /// The next close goes through without a question: the app closes itself (a restart, the end
    /// of the session).
    pub fn allow_close(&mut self) {
        self.close.allow();
    }

    /// How many Fleet agents work right now: closing would cut them off.
    pub fn set_working_agents(&mut self, count: usize) {
        self.working_agents = count;
    }

    /// Opens the agent of `lane` as a press on its "Needs you" row does, over any open dialog.
    pub fn open_agent(&mut self, lane: &str) {
        if self.nav.overlay().is_some() {
            self.nav = self.nav.back();
        }
        self.mounts.bell.open_lane(lane);
    }

    /// What has to happen in every pass, also one that draws nothing because the window is
    /// minimized or covered: a close that would lose work is held back.
    pub fn logic(&mut self, ctx: &egui::Context) {
        let (areas, agents) = (&self.areas, self.working_agents);
        let ahead = writes(&self.ahead);
        let engine = self.engine.as_ref();
        self.close.hold(ctx, || {
            let agent = (agents > 0).then_some(AtRisk::Agent);
            // Typed under the splash: the message box gets it only later.
            let waits = ahead.then_some(AtRisk::Composer);
            let found = areas.iter().flat_map(|a| a.at_risk()).chain(agent);
            let found = found.chain(waits);
            // With the engine gone nothing runs any more; only unsent text is left to lose.
            let runs = engine.is_running();
            found
                .filter(|r| runs || !matches!(r, AtRisk::Turn | AtRisk::Agent))
                .collect()
        });
    }

    /// The question before a close, for a screen that does not draw the shell (the splash, the
    /// engine's failure): what was typed is still held here.
    pub fn close_question(&mut self, ui: &mut Ui) {
        self.close.escape(ui);
        self.close.ui(ui);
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

    /// Says that a `lucid://auth` link signed the user in (`handleAuthCallback` in `desktop/renderer/app.ts`).
    pub fn show_signed_in(&mut self) {
        self.toasts.push(ToastOpts::new(
            "Signed in",
            "You're signed in - click a pack to install it.",
        ));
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

    /// [`Shell::set_theme`], kept for the next launch's first frame; `""` drops the copy.
    fn keep_theme(&mut self, id: &str) {
        self.set_theme(id);
        // Best effort: without the copy the engine's answer still paints it.
        let _ = if id.is_empty() {
            self.prefs.remove(THEME_KEY)
        } else {
            self.prefs.set(THEME_KEY, id)
        };
    }

    /// Where an embedded web view may sit this frame: the main area's rect, or `None` while egui
    /// draws over it (an overlay is open) and the view must hide (ADR-R002).
    pub fn main_rect(&self) -> Option<Rect> {
        self.main_rect
    }

    fn palette(&self) -> &'static Palette {
        theme::palette(self.theme.id).unwrap_or_else(theme::lucid_dark)
    }

    /// Opens the old window for an area that is not ported. `false`: the area opens here.
    fn instead(&self, id: AreaId) -> bool {
        let place = old_window::of_area(id).filter(|_| self.requests.has_old_window());
        let opens = place.is_some();
        if let Some(place) = place {
            self.requests.raise(ShellEvent::of(place));
        }
        opens
    }

    /// Shows `place` in the old window, over everything under the title bar.
    fn open_old(&mut self, ctx: &egui::Context, place: Place) {
        // A dialog would lie over the page, and hide it.
        self.nav = self.nav.back();
        if let Some(old) = &mut self.old {
            old.go(place);
        } else {
            self.old = OldPage::open(ctx, place);
            if self.old.is_none() {
                self.toasts.push(ToastOpts::new(
                    "The engine is not ready",
                    "Try again in a moment.",
                ));
            }
        }
        ctx.request_repaint();
    }

    /// Shows `id` in its place, or closes it when it already shows: a press on its button.
    fn open_area(&mut self, ctx: &egui::Context, id: AreaId) {
        if self.instead(id) {
            return;
        }
        match id {
            // Ask Lucid docks or floats over whatever is open; it never replaces it.
            AreaId::AskLucid => self.floating = (self.floating != Some(id)).then_some(id),
            _ if form(id) == Form::Sidebar => self.toggle_sidebar(),
            // The pill is not the dock: a press brings the dock back (`fleet_button_action`).
            _ if form(id) == Form::Dock && signals::is_dock_pill(ctx) => self.show_area(id),
            _ => self.nav = self.nav.press(id),
        }
    }

    /// Shows `id` in its place.
    fn show_area(&mut self, id: AreaId) {
        if self.instead(id) {
            return;
        }
        match id {
            AreaId::AskLucid => self.floating = Some(id),
            _ if form(id) == Form::Sidebar => {
                self.frame.show_sidebar(true, self.prefs.as_ref());
            }
            _ => {
                if form(id) == Form::Dock {
                    AreaCtx::new(self.palette(), &self.requests, self.engine.as_ref())
                        .raise(ShellEvent::of(areas::fleet::ShowDock));
                }
                self.nav = self.nav.open(id);
            }
        }
    }

    /// The float one of them opened or closed.
    fn shortcuts(&mut self, ui: &Ui) -> Option<AreaId> {
        let mut floated = None;
        for s in SHORTCUTS {
            if !ui.ctx().input_mut(|i| i.consume_shortcut(&s.keys)) {
                continue;
            }
            let zoom = match s.action {
                ShortcutAction::ToggleFloat(id) => {
                    // Nothing opens over a question that must be answered. Closing is no harm.
                    let asked = parts::question_up(ui.ctx())
                        || areas::vault::intake::request_open(ui.ctx());
                    if asked && self.floating != Some(id) {
                        continue;
                    }
                    self.floating = (self.floating != Some(id)).then_some(id);
                    floated = Some(id);
                    continue;
                }
                ShortcutAction::ZoomIn => self.frame.zoom() + ZOOM_STEP,
                ShortcutAction::ZoomOut => self.frame.zoom() - ZOOM_STEP,
                ShortcutAction::ZoomReset => 1.0,
            };
            self.frame.set_zoom(zoom, self.prefs.as_ref());
        }
        floated
    }

    /// Hands over what was typed before the window showed ([`Shell::typed`]): the message box gets
    /// it once the window knows what it shows first. An Enter among it sends nothing, since nobody
    /// had a message box to look at.
    pub fn type_ahead(&mut self, typed: Vec<egui::Event>) {
        self.ahead
            .extend(typed.into_iter().filter(|e| !is_enter(e)));
    }

    /// Takes back what [`Shell::type_ahead`] brought and no message box has yet, for the shell that comes next.
    pub fn take_typed_ahead(&mut self) -> Vec<egui::Event> {
        std::mem::take(&mut self.ahead)
    }

    /// The typing in this frame's input: text, pastes, and keys without Ctrl, Alt or Cmd.
    pub fn typed(ui: &Ui) -> Vec<egui::Event> {
        ui.input(|i| i.events.iter().filter(|e| is_typing(e)).cloned().collect())
    }

    /// Whether the typing of this frame still belongs to a text field of an area. egui also drops the
    /// focus of a field that is disabled or no longer drawn, and that is not the user leaving it: he
    /// does that with the press or release of a button, Escape, Tab, Enter, a screen reader's action or
    /// the shortcut of a float (`floated`). The frame with that still counts.
    fn field_keeps_typing(&mut self, ui: &Ui, floated: Option<AreaId>) -> bool {
        let keeps = self.in_field || other_field(ui);
        let leaves = floated.is_some()
            || ui.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        // egui keeps the focus from the press to the release.
                        egui::Event::PointerButton { .. }
                            | egui::Event::AccessKitActionRequest(_)
                            | egui::Event::Key {
                                key: egui::Key::Escape | egui::Key::Tab | egui::Key::Enter,
                                pressed: true,
                                ..
                            }
                    )
                })
            });
        self.in_field = keeps && !leaves;
        keeps
    }

    /// Text typed while no control has the focus goes to the message box: at the start nobody has
    /// clicked into it yet, and a dialog that closed leaves nothing focused.
    fn typing(&mut self, ui: &Ui, floated: Option<AreaId>) {
        let typed = ui.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Text(t) | egui::Event::Paste(t) if !t.is_empty())
                    || matches!(e, egui::Event::Ime(egui::ImeEvent::Commit(_)))
            })
        });
        if typed {
            self.typed_at = Some(ui.input(|i| i.time));
        }
        // The message box takes the keys whenever it has the focus. Else a field that had the focus keeps
        // them, and nothing else gets them until the user left it.
        if ui.memory(egui::Memory::focused) == Some(areas::chat::message_box()) {
            self.in_field = false;
        } else if self.field_keeps_typing(ui, floated) {
            return;
        }
        // All of it, so that Backspace takes away what it was typed after. Enter never waits: it
        // stays with what is on the screen.
        let kept = |e: &mut egui::Event| is_typing(e) && !is_enter(e);
        if self.mounts.about.is_open() {
            // What's new opened by itself and has no text field: the box gets the typing once it closes.
            // A request dialog above the popup keeps what is typed for it.
            if !areas::vault::intake::request_open(ui.ctx()) {
                ui.input_mut(|i| self.ahead.extend(i.events.extract_if(.., kept)));
            }
            return;
        }
        if !typed && self.ahead.is_empty() {
            return;
        }
        let covered = self.nav.overlay().is_some()
            || self.floating.is_some()
            || self.old.is_some()
            || self.prompt.is_some()
            || self.frame.search.is_open()
            || form(self.nav.main()) == Form::Full
            || (form(self.nav.main()) == Form::Center && self.nav.main() != AreaId::Chat)
            || ui.memory(egui::Memory::top_modal_layer).is_some();
        if covered {
            return;
        }
        let field = areas::chat::message_box();
        if self.ahead.is_empty() {
            if ui.memory(egui::Memory::focused).is_none() {
                ui.memory_mut(|m| m.request_focus(field));
            }
            return;
        }
        // A click into the box shows that the user sees it.
        let seen = ui.memory(egui::Memory::focused) == Some(field);
        if !self.mounts.knows_first() && !seen {
            // A first-start question or a sign-in may still come up over the box. What is typed
            // now comes after what waits.
            ui.input_mut(|i| self.ahead.extend(i.events.extract_if(.., kept)));
            return;
        }
        let mut events = std::mem::take(&mut self.ahead);
        ui.memory_mut(|m| m.request_focus(field));
        ui.input_mut(|i| {
            // The text arrives in this frame: an Enter of the same frame was not typed under it.
            i.events.retain(|e| !is_enter(e));
            events.append(&mut i.events);
            i.events = events;
        });
        ui.ctx().request_repaint();
    }

    /// The bar of a window that shows no shell yet (the splash, a failed start), in the saved
    /// theme, which then also paints what the app draws under it.
    pub fn bare_titlebar(&mut self, ui: &mut Ui) {
        self.apply_theme(ui);
        titlebar::bare_titlebar(ui, self.theme.id);
    }

    /// The theme, once it changed, and the frame's saved state.
    fn apply_theme(&mut self, ui: &Ui) {
        if self.applied != Some(self.theme.id) {
            theme::apply(ui.ctx(), self.palette());
            // The window has its own zoom keys, with the renderer's steps and range.
            ui.ctx().options_mut(|o| o.zoom_with_keyboard = false);
            self.applied = Some(self.theme.id);
        }
        self.requests.set_old_window(old_window::offered(ui.ctx()));
        self.frame.load(self.prefs.as_ref());
    }

    /// What the frame and every area do each frame, shown or not: the reads of the chips, and each
    /// area's own.
    fn run_background(&mut self, ui: &Ui, palette: &'static Palette, time: f64) {
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref())
            .with_time(time);
        if std::mem::take(&mut self.mounts.settings_landed) {
            self.frame.settings_ready(time);
        }
        self.frame.poll(ui, &ctx);
        let saved = self.saved_theme.poll(ui, &ctx);
        for area in &mut self.areas {
            area.background(&ctx);
        }
        if let Some(id) = saved
            && id != self.prefs.get(THEME_KEY).unwrap_or_default()
        {
            self.keep_theme(&id);
            ui.ctx().request_repaint();
        }
        // Also with another area in front: a turn that starts or ends there changes what is read how often.
        if let Some(runs) = self.requests.turn() {
            signals::set_turn(ui.ctx(), runs);
        }
    }

    /// Draws one frame of the window into the root `ui`.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.close.escape(ui);
        self.logic(ui.ctx());
        let palette = self.palette();
        self.apply_theme(ui);
        let mut window = ui.max_rect();
        // Before a dialog that opens in this frame takes it.
        let focused = ui.memory(egui::Memory::focused);
        let time = ui.input(|i| i.time);
        let now_ms = self.mounts.now_ms(time);
        self.frame_start(ui.ctx(), palette, time);
        let floated = self.shortcuts(ui);
        self.typing(ui, floated);
        self.run_background(ui, palette, time);

        // A tooltip of the bar would lie over the old window, and hide it.
        if self.old.is_some() {
            ui.style_mut().interaction.tooltip_delay = f32::INFINITY;
        }
        // Under a dialog the bar is drawn last instead: the window has no other frame to move,
        // minimize or close it by.
        let bar_on_top = self.nav.overlay();
        let titlebar = Panel::top("lucid-titlebar")
            .frame(Frame::NONE)
            .exact_size(titlebar::HEIGHT)
            .resizable(false)
            .show(ui, |ui| {
                if bar_on_top.is_none() {
                    self.titlebar(ui, palette);
                }
            })
            .response
            .rect;
        let whole = window;
        let mut escapes = self.escape_in_front(ui);
        self.reserve_ask_lucid(ui, palette, &mut window);
        let mut surfaces = Vec::new();
        // First, so that Esc in a dock does not reach what lies under it.
        let docks = self.docks(ui, palette, window, time);
        let mut avoid = docks.clone();
        let rect = self.center(ui, palette, now_ms, titlebar, &mut avoid, &mut surfaces);
        if surfaces.is_empty() {
            surfaces.push(surface(self.nav.main().title(), "", rect));
        }
        // An area hosting an `EmbeddedView` (Preview) places it in this rect.
        let covered = self.nav.main_covered()
            || self.floating.is_some()
            || self.prompt.is_some()
            || self.frame.search.is_open()
            || self.mounts.about.is_open()
            || self.close.is_asking()
            || crate::areas::vault::intake::request_open(ui.ctx());
        self.main_rect = (!covered).then_some(rect);

        if self.focus_behind_the_dock() {
            escapes.extend(ui.input_mut(take_escape));
        }
        // In front first, as Ask Lucid reads them: a side panel lies over the dock.
        let under = usize::from(form(self.nav.main()) == Form::Side);
        let mut front = Vec::new();
        if let Some(dock) = self.dock_ui(ui, palette, window) {
            front.push(dock);
            avoid.push(dock);
            surfaces.insert(under, surface(AreaId::Fleet.title(), "", dock));
        }
        for dock in docks {
            surfaces.insert(0, surface("Session Share", "", dock));
        }
        ui.input_mut(|i| i.events.append(&mut escapes));
        // A secret request is drawn with the bar, so here after Settings, but it stands above it:
        // Escape is its own (`secret_intake.ts`).
        let held = (bar_on_top.is_some() && crate::areas::vault::intake::request_open(ui.ctx()))
            .then(|| ui.input_mut(take_escape));
        if let Some((id, rect)) = self.overlay_ui(ui, palette, window) {
            front.push(rect);
            surfaces.insert(0, surface("Dialog", id.title(), rect));
        }
        if let Some(held) = held {
            ui.input_mut(|i| i.events.extend(held));
        }
        if let Some(over) = bar_on_top {
            self.titlebar_over(ui, palette, whole, over);
        }
        let floats = self.float_ui(ui, palette, whole);
        front.extend(&floats);
        avoid.extend(floats);
        self.mounts_ui(ui, palette, &avoid, now_ms);
        self.search(ui, palette);
        self.close.ui(ui);
        // A picture sent to a phone holds the preview only (`phone`).
        let all = self.frame.search.is_open()
            || self.mounts.about.is_open()
            || crate::areas::vault::intake::request_open(ui.ctx())
            || ui.memory(|m| m.top_modal_layer().is_some());
        areas::remote::phone::in_front(ui.ctx(), &front, all);
        let covered_bar = bar_on_top.is_none() && ui.memory(|m| m.top_modal_layer().is_some());
        if covered_bar || Self::dialog_up(ui).is_some() {
            titlebar::window_grip(ui, titlebar);
        }
        self.raise_new_dialog(ui);
        self.frame_end(ui, palette, focused);
        if bar_on_top.is_some() && self.nav.overlay().is_none() {
            // egui keeps the next press from what a dialog covered in the pass before: draw it away now.
            ui.ctx().request_discard("a dialog closed");
        }
        self.focus_layer = focus_layer(ui);
        self.omp_needed.frame(ui, self.engine.as_ref());
        screen::publish(
            ui.ctx(),
            screen::Layout {
                surfaces,
                skip: self.toasts.layer_ids().collect(),
            },
        );
    }

    /// The docks of every area ([`Area::docks_ui`]).
    fn docks(
        &mut self,
        ui: &mut Ui,
        palette: &'static Palette,
        window: Rect,
        time: f64,
    ) -> Vec<Rect> {
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref())
            .with_time(time);
        self.areas
            .iter_mut()
            .flat_map(|a| a.docks_ui(ui, window, &ctx))
            .collect()
    }

    /// Under the title bar: the old window, a full view, or the conversation with what is around it.
    fn center(
        &mut self,
        ui: &mut Ui,
        palette: &'static Palette,
        now_ms: i64,
        titlebar: Rect,
        avoid: &mut Vec<Rect>,
        surfaces: &mut Vec<Surface>,
    ) -> Rect {
        if self.old.is_some() {
            CentralPanel::default()
                .frame(Frame::NONE.fill(color(palette, "bg-0")))
                .show(ui, |ui| self.old_page(ui, palette))
                .inner
        } else if form(self.nav.main()) == Form::Full {
            CentralPanel::default()
                .frame(Frame::NONE.fill(color(palette, "bg-0")))
                .show(ui, |ui| self.full_view(ui, palette))
                .inner
        } else {
            let r = self.body(ui, palette, now_ms, avoid);
            surfaces.extend(regions(self.nav.main(), &r, titlebar));
            r.main
        }
    }

    /// `liveDockEscapes`: Escape in the page or in the side panel is not the dock's.
    fn focus_behind_the_dock(&self) -> bool {
        self.focus_layer
            .is_some_and(|l| l == LayerId::background() || l == windows::side_layer())
    }

    /// One Escape closes one thing: what is in front is drawn last, so the key waits for it.
    fn escape_in_front(&self, ui: &mut Ui) -> Vec<egui::Event> {
        let in_float = self
            .focus_layer
            .is_some_and(|l| l.id == Id::unique("lucid-float"));
        let front = self.nav.overlay().is_some()
            || self.prompt.is_some()
            || self.frame.search.is_open()
            || self.mounts.about.is_open()
            || in_float;
        if front {
            ui.input_mut(take_escape)
        } else {
            Vec::new()
        }
    }

    /// The title bar over the dialog or drawer `over`, so it stays in reach. Not over a dialog on
    /// top of that: its controls would take the keyboard from the dialog, and open panels over it.
    fn titlebar_over(&mut self, ui: &mut Ui, palette: &'static Palette, whole: Rect, over: AreaId) {
        let bar = EguiArea::new(Id::unique("lucid-titlebar-top"))
            .order(Order::Foreground)
            .fixed_pos(whole.min)
            .show(ui.ctx(), |ui| {
                let bar = vec2(whole.width(), titlebar::HEIGHT);
                ui.set_min_size(bar);
                let bar = Rect::from_min_size(whole.min, bar);
                ui.scope_builder(UiBuilder::new().max_rect(bar), |ui| {
                    self.titlebar(ui, palette);
                });
                // The scrim of a `.modal` covers the bar too; Settings' starts under it.
                if form(over) == Form::Dialog && over != AreaId::Settings {
                    let scrim = windows::modal_scrim(palette);
                    ui.painter().rect_filled(bar, 0, scrim);
                }
            });
        if Self::dialog_up(ui).is_none() {
            raise_panel(ui.ctx(), bar.response.layer_id);
        }
    }

    /// Everything between the title bar and the bottom edge: the status bar, the rail, the
    /// sidebar, the side panel or the inspector, and the center.
    fn body(
        &mut self,
        ui: &mut Ui,
        palette: &'static Palette,
        now_ms: i64,
        avoid: &mut Vec<Rect>,
    ) -> Regions {
        let status = Panel::bottom("lucid-status")
            .frame(Frame::NONE)
            .exact_size(statusbar::HEIGHT)
            .resizable(false)
            .show(ui, |ui| self.status(ui, palette, now_ms))
            .response
            .rect;
        let rail = Panel::left("lucid-rail")
            .frame(Frame::NONE)
            .exact_size(rail::WIDTH)
            .resizable(false)
            .show(ui, |ui| self.rail(ui, palette))
            .response
            .rect;
        avoid.push(rail);
        // In a narrow window the chat also gets the sessions' room while Ask Lucid is at the right.
        let width = ui.ctx().content_rect().width();
        let beside_ask = self.ask_right && width < NARROW_WITH_ASK;
        self.frame.fit(width < FOLD_BELOW || beside_ask);
        let sidebar = self.sidebar(ui, palette);
        let main = self.nav.main();
        let (side, inspector) = if form(main) == Form::Side {
            (Some(self.side_panel(ui, palette, main)), None)
        } else {
            (None, Some(self.inspector(ui, palette)))
        };
        // Toasts stand left of the side panel, clear of its head and tools.
        let right = ui.ctx().content_rect().right();
        self.toasts
            .set_right_inset(side.map_or(0.0, |(all, _)| right - all.left()));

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
            .with_time(ui.input(|i| i.time));
        let center = if form(main) == Form::Center {
            main
        } else {
            AreaId::Chat
        };
        let area = &mut areas[slot(center)];
        let ground = Frame::new().fill(color(palette, "bg-0"));
        if center == AreaId::Chat {
            areas::onboarding::cui::banner(ui, palette);
        }
        let window_w = ui.ctx().content_rect().width();
        // The panel only knows its height of the last frame; what may grow in it needs the room there is.
        let room = ui.available_height() - 28.0;
        let composer = (center == AreaId::Chat).then(|| {
            // `.composer-wrap`: `padding: 10px 26px 18px`.
            Panel::bottom("lucid-composer")
                .frame(ground.inner_margin(egui::Margin {
                    left: 26,
                    right: 26,
                    top: 10,
                    bottom: 18,
                }))
                .show_separator_line(false)
                .resizable(false)
                .show(ui, |ui| {
                    // `.composer-row`: `max-width: min(1080px, 94vw); margin: 0 auto`.
                    let all = ui.available_rect_before_wrap();
                    let w = all.width().min(1080.0).min(window_w * 0.94);
                    let left = (all.center().x - w / 2.0).round();
                    let column =
                        Rect::from_x_y_ranges(left..=left + w, all.top()..=all.top() + room);
                    ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        area.composer_ui(ui, &ctx);
                    });
                })
                .response
                .rect
        });
        avoid.extend(composer);
        // Recovery notices: the thread tail in the conversation, and visible from every area.
        let recovery = mounts.recovery.has_ui().then(|| {
            Panel::bottom("lucid-recovery")
                .frame(ground.inner_margin(egui::Margin::symmetric(26, 6)))
                .show_separator_line(false)
                .resizable(false)
                .show(ui, |ui| mounts.recovery.draw(ui, &ctx, now_ms))
                .response
                .rect
        });
        let rect = CentralPanel::default()
            .frame(ground.inner_margin(egui::Margin::symmetric(26, 8)))
            .show(ui, |ui| area.ui(ui, &ctx))
            .response
            .rect;
        Regions {
            main: side.map_or(rect, |(_, content)| content),
            center: composer.into_iter().chain(recovery).fold(rect, Rect::union),
            rail,
            sidebar,
            inspector,
            side: side.map(|(panel, _)| panel),
            status,
        }
    }

    /// What the shell mounts itself, over every area: What's new, About, the update card and the
    /// recovery run.
    fn mounts_ui(&mut self, ui: &mut Ui, palette: &'static Palette, avoid: &[Rect], now_ms: i64) {
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref());
        let tour = (self.nav.main() == AreaId::Onboarding).then_some(AreaId::Onboarding);
        // Nor while the user types, in the message box or in a field of an area: the popup would
        // take the keys.
        let typing = self
            .typed_at
            .is_some_and(|at| ui.input(|i| i.time) - at < TYPING_S)
            || other_field(ui);
        self.mounts
            .whats_new(ui, &ctx, typing || self.prompt.or(tour).is_some());
        self.mounts.overlays(ui, &ctx, avoid);
        self.mounts.drive_recovery(ui, &ctx, now_ms);
    }

    /// After every area drew: acts on what they asked for. `focused` had the focus before.
    fn frame_end(&mut self, ui: &Ui, palette: &'static Palette, focused: Option<Id>) {
        // An event raised off a reply must not wait for the next input.
        if self.requests.needs_frame() {
            ui.ctx().request_repaint();
        }
        if signals::take_collapse_sidebar(ui.ctx()) {
            self.toggle_sidebar();
        }
        if let Some(id) = self.requests.take_open() {
            self.show_area(id);
        }
        // Right-edge surfaces are mutually exclusive (`closeIde` in app.ts).
        if self.nav != self.last_nav {
            if self.last_nav.overlay().is_none() && self.nav.overlay().is_some() {
                self.opener = focused.or(self.opener);
            }
            // A side panel gives the chat the sidebar's room (`toggleSidebar(true)`).
            if self.nav.main() != self.last_nav.main() && form(self.nav.main()) == Form::Side {
                self.frame.show_sidebar(false, self.prefs.as_ref());
            }
            self.last_nav = self.nav;
            if self.nav.overlay().is_some() || form(self.nav.main()) == Form::Side {
                let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
                    .with_prefs(self.prefs.as_ref());
                self.areas[slot(AreaId::Ide)].on_event(&ShellEvent::RightSurfaceOpened, &ctx);
                ui.ctx().request_repaint();
            }
        }
        // egui lets nothing under a dialog keep the focus until the frame after it closed.
        if self.nav.overlay().is_none()
            && ui.memory(egui::Memory::top_modal_layer).is_none()
            && let Some(id) = self.opener.take()
        {
            // Not while the typing still belongs to a field: the box would take the rest of it.
            if !self.in_field {
                ui.memory_mut(|m| m.request_focus(id));
            }
        } else if self.opener.is_some() && self.nav.overlay().is_none() {
            ui.ctx().request_repaint();
        }
        for key in self.requests.take_dismissed() {
            self.toasts.dismiss_key(key);
        }
        for t in self.requests.take_toasts() {
            self.toasts.push(t);
        }
        for note in self.engine.take_notes() {
            const KEY: &str = "saved-note";
            self.toasts.dismiss_key(KEY);
            let toast = ToastOpts::new("Saved, but not in use yet", note);
            let toast = toast.key(KEY).tone(ToastTone::Warn).timeout(9000.0);
            self.toasts.push(toast);
        }
        if let Some(id) = self.requests.take_theme() {
            self.saved_theme.settle();
            self.keep_theme(&id);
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
        // Over the old window a toast would hide the page. It waits for the way back; the page has its own.
        // Nor must a toast end up in a picture sent to a phone (`.lucid-capturing`).
        if self.old.is_none() && !areas::remote::phone::capturing(ui.ctx()) {
            self.toasts.show(ui.ctx(), palette);
        }
    }

    /// Before any area draws: dialog results, last frame's events, and floats areas ask for.
    fn frame_start(&mut self, egui: &egui::Context, palette: &'static Palette, time: f64) {
        for (t, r) in self.dialogs.poll() {
            self.requests.deliver_dialog(t, r);
        }
        let events = self.requests.take_events();
        for PressArea(id) in events.iter().filter_map(ShellEvent::get) {
            self.open_area(egui, *id);
        }
        // Opening the Editor closes Settings, the knowledge graph and the Agent Builder
        // (`setIdeExclusivity`).
        if events
            .iter()
            .any(|e| matches!(e, ShellEvent::OpenInIde { .. }))
        {
            self.nav = self.nav.back();
            if matches!(
                self.nav.main(),
                AreaId::KnowledgeFlat | AreaId::Kgw | AreaId::AgentBuilder
            ) {
                self.nav = self.nav.open(AreaId::Chat);
            }
            self.last_nav = self.nav;
        }
        if let Some(place) = events.iter().rev().find_map(|e| e.get::<Place>()) {
            self.open_old(egui, place.clone());
        }
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref())
            .with_time(time);
        for e in &events {
            self.frame.on_event(e);
        }
        if events.iter().any(|e| e.get::<ModelsRefreshed>().is_some()) {
            self.frame.reload_model(&ctx);
        }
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

    /// A dialog is up: a modal layer that is not one of the shell's own panels, which already
    /// make room for Ask Lucid.
    fn dialog_up(ui: &Ui) -> Option<LayerId> {
        let overlay = Id::unique("lucid-overlay");
        ui.memory(egui::Memory::top_modal_layer)
            .filter(|l| l.id != overlay)
    }

    /// Brings a dialog that just opened above Ask Lucid. egui gives the last pass's dialog, so
    /// in the pass that drew it first he may still have asked for the top.
    fn raise_new_dialog(&mut self, ui: &Ui) {
        let up = Self::dialog_up(ui);
        if std::mem::replace(&mut self.dialog, up) != up
            && let Some(layer) = up
        {
            ui.ctx().move_to_top(layer);
            ui.ctx().request_repaint();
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
            if self.prompt.is_some() && !self.close.is_asking() {
                let prompt = LayerId::new(Order::Foreground, Id::unique("lucid-prompt"));
                raise_panel(ui.ctx(), prompt);
            }
        }
        drawn
    }

    /// Ask Lucid docked at the right or the bottom takes its room from the window, so nothing lies
    /// under him (`--ask-r`, `--ask-b`). Cuts it off `ui` and `window`.
    fn reserve_ask_lucid(&mut self, ui: &mut Ui, palette: &'static Palette, window: &mut Rect) {
        self.ask_right = self.ask_lucid_room(ui, palette, window);
    }

    /// Cuts his room off; true when it is at the right.
    fn ask_lucid_room(
        &mut self,
        ui: &mut Ui,
        palette: &'static Palette,
        window: &mut Rect,
    ) -> bool {
        if self.floating != Some(AreaId::AskLucid) {
            return false;
        }
        let under_bar = window.with_min_y(window.top() + titlebar::HEIGHT);
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref());
        let Some(dock) = self.areas[slot(AreaId::AskLucid)].floating_rect(under_bar, &ctx) else {
            return false;
        };
        if dock.bottom() < under_bar.bottom() || dock.right() < under_bar.right() {
            return false;
        }
        // The rect includes the half of the edge handle that sticks out. The window ends before it:
        // whatever he paints over a web page hides the page.
        if dock.left() <= under_bar.left() {
            let h = (window.bottom() - dock.top()).max(0.0);
            Panel::bottom("lucid-ask-room")
                .frame(Frame::NONE)
                .exact_size(h)
                .show(ui, |_| {});
            window.max.y -= h;
        } else if dock.top() <= under_bar.top() {
            let w = (window.right() - dock.left()).max(0.0);
            Panel::right("lucid-ask-room")
                .frame(Frame::NONE)
                .exact_size(w)
                .show(ui, |_| {});
            window.max.x -= w;
            return true;
        }
        false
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
        let window = Rect::from_min_max(window.min + vec2(0.0, titlebar::HEIGHT), window.max);
        let ctx = AreaCtx::new(palette, &self.requests, self.engine.as_ref())
            .with_prefs(self.prefs.as_ref());
        let area = &mut self.areas[slot(id)];
        let Some(rect) = area.floating_rect(window, &ctx) else {
            return (true, None);
        };
        let dialog = area.floating_dialog();
        let modal = dialog.as_ref().is_some_and(|d| d.modal);
        // Ask Lucid draws its own frame.
        let frame = match id {
            AreaId::AskLucid => Frame::NONE,
            _ => Frame::window(ui.style()),
        };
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
                // Ask Lucid places itself. Held inside the window, its area crept left over the
                // whole app and took every press meant for what is beside the dock.
                .constrain(id != AreaId::AskLucid)
                .show(ui.ctx(), framed);
            (resp.inner, resp.response.layer_id)
        };
        // Over any overlay too: Ask Lucid opens over any popup (P-ASKLUCID.3). A dialog that opens
        // over him or over the Editor stays over them: their panels would cover its buttons.
        // Opened over a dialog, they are above it, as every newly shown layer is. An area's own
        // dialog goes on asking, to stay above the Editor. Nothing asks over the close question.
        let under_a_dialog = layer != "lucid-prompt" && Self::dialog_up(ui).is_some();
        if !self.close.is_asking() && !under_a_dialog {
            raise_panel(ui.ctx(), layer_id);
        }
        (shown.inner, Some(shown.response.rect))
    }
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

    fn sized(size: [f32; 2]) -> Harness<'static, Shell> {
        let mut h = Harness::builder()
            .with_size(egui::Vec2::from(size))
            .build_ui_state(|ui, s: &mut Shell| s.ui(ui), Shell::new(Box::new(NoEngine)));
        h.run_steps(4);
        h
    }

    /// A toast that stays lies over no header: the dialog's close button and search, the side
    /// panel's close button and address box all take a real press.
    #[test]
    fn a_toast_lies_over_no_header() {
        for size in [MIN_SIZE, START_SIZE] {
            let cases: [(AreaId, &[&str]); 3] = [
                (AreaId::Settings, &["Close Settings", "Search settings"]),
                (AreaId::Preview, &["Close Preview", "Open a local file"]),
                (AreaId::Vault, &["Close Vault"]),
            ];
            for (area, controls) in cases {
                let mut h = sized(size);
                h.state_mut().toasts.push(ToastOpts::new(
                    "Not used in LUCID",
                    "Four files made for omp.",
                ));
                let nav = h.state().nav().open(area);
                h.state_mut().set_nav(nav);
                h.run_steps(8);
                let toast = h.get_by_label("Dismiss notification").rect().center();
                for name in controls {
                    let at = h.get_by_label(name).rect().center();
                    let top = h.ctx.layer_id_at(at).expect("something is there");
                    assert_ne!(top.order, Order::Tooltip, "{name} at {size:?}");
                }
                assert!(h.ctx.content_rect().contains(toast), "{area:?} {size:?}");
            }
        }
    }

    /// Settings and Session Share give the keys back to their rail button, however they were
    /// opened, and Session Share takes them when it opens.
    #[test]
    fn a_closed_dialog_and_dock_give_the_keys_back() {
        let cases = [
            ("Settings", "Close Settings"),
            ("Share session (live)", "Close Session Share"),
        ];
        for (button, close) in cases {
            for by_esc in [false, true] {
                let mut h = sized(START_SIZE);
                h.get_by_label(button).click();
                h.run_steps(6);
                if close == "Close Session Share" {
                    assert!(
                        h.get_by_label(close).is_focused(),
                        "the dock takes the keys"
                    );
                }
                if by_esc {
                    h.key_press(Key::Escape);
                } else {
                    h.get_by_label(close).click();
                }
                h.run_steps(6);
                assert!(h.query_by_label(close).is_none(), "{button} closed");
                assert!(h.get_by_label(button).is_focused(), "{button} esc={by_esc}");
            }
        }
    }
}
