// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The header's overflow menu (`#prevMoreBtn`, `wirePreviewMore`): it closes on a press outside,
//! on any item and on Escape, which gives the focus back to the button.

use egui::{Key, Rect, Ui};
use lucid_ui_kit::widgets::{Popover, tooltip};

use super::markup::{Markup, Tool};
use super::tool::{self, Glyph};
use super::view::Zoom;
use crate::preview_zoom::{PREVIEW_ZOOM_MAX, PREVIEW_ZOOM_MIN};

/// Which popup is open; only one is at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Device,
    More,
    Markup,
}

impl Menu {
    /// Closes this popup if it is the open one in `current`.
    pub(super) fn close(self, current: &mut Option<Self>) {
        if *current == Some(self) {
            *current = None;
        }
    }
}

/// An item of the menu.
#[derive(Clone, Copy, Debug)]
pub(super) enum MenuPress {
    Browse,
    /// Send a picture of the preview to the guests of the live share.
    ToPhone,
    /// Turn "Wheel zoom" on or off.
    WheelZoom,
    /// Step an animated scene through fixed times and judge the frames.
    Capture,
    /// The zoom steps, where the panel is too narrow for their buttons.
    Zoom(Zoom),
    /// Buttons the header has no room for.
    Plugins,
    Browser,
}

/// The header's buttons that are in the menu because the header is too narrow for them.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Moved {
    pub(super) plugins: bool,
    /// "Browser", and whether it can be pressed.
    pub(super) browser: Option<bool>,
}

/// The button and, while one of them is the open popup, its menu or the markup tools. `wheel` is
/// whether the plain wheel zooms the shown tab, `capturing` whether frames are being captured, and
/// `zoom` the shown zoom where the tab row has no room for "+" and "-".
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn show(
    ui: &mut Ui,
    menu: &mut Option<Menu>,
    markup: &mut Markup,
    wheel: bool,
    capturing: bool,
    zoom: Option<f64>,
    moved: Moved,
) -> Option<MenuPress> {
    let mut open = *menu == Some(Menu::More);
    let armed = markup.tool != Tool::Off;
    let anchor = tool::Tool {
        bare: true,
        on: open || armed,
        ..tool::Tool::new(
            Glyph::Icon("more"),
            "More preview actions",
            "More|Browse, markup, capture frames, send to phone and wheel zoom.",
        )
    }
    .show(ui);
    if anchor.clicked() {
        // The button also closes the markup tools it opened.
        open = !open && *menu != Some(Menu::Markup);
        Menu::Markup.close(menu);
    }
    let escaped = open && ui.input(|i| i.key_pressed(Key::Escape));
    let mut press = None;
    let mut tools = false;
    let pop = Popover::new("lucid-preview-more").width(254.0);
    pop.show(ui.ctx(), anchor.rect, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let icon = |name| Some(Glyph::Icon(name));
        if tool::row(ui, icon("folder"), "Browse workspace\u{2026}", "", false).clicked() {
            press = Some(MenuPress::Browse);
        }
        if tool::row(ui, icon("markup"), "Markup tools", "", armed).clicked() {
            tools = true;
        }
        let state = if capturing { "running" } else { "" };
        let row = tool::row(ui, icon("play"), "Capture frames", state, capturing);
        let tip = "Capture frames|Step an animated scene through a FIXED timestep and audit it: the \
                   same times must paint the same pixels. Needs the scene to define \
                   window.lucidRenderAt(tMs); without it LUCID can only sample the page's own \
                   clock and says so.";
        if tooltip(row, tip).clicked() && !capturing {
            press = Some(MenuPress::Capture);
        }
        if tool::row(ui, icon("phone"), "Send to phone", "", false).clicked() {
            press = Some(MenuPress::ToPhone);
        }
        if let Some(local) = moved.browser {
            let row = ui.add_enabled_ui(local, |ui| {
                tool::row(ui, icon("link"), "Open in your browser", "", false)
            });
            if row.inner.clicked() {
                press = Some(MenuPress::Browser);
            }
        }
        if moved.plugins && tool::row(ui, icon("plugins"), "Plugins", "", false).clicked() {
            press = Some(MenuPress::Plugins);
        }
        let state = if wheel { "on" } else { "off" };
        if tool::row(ui, icon("search"), "Wheel zoom", state, wheel).clicked() {
            press = Some(MenuPress::WheelZoom);
        }
        if let Some(zoom) = zoom {
            let percent = format!("{:.0}%", zoom * 100.0);
            for (label, state, step, room) in [
                ("Zoom in", percent.as_str(), Zoom::In, zoom < PREVIEW_ZOOM_MAX),
                ("Zoom out", "", Zoom::Out, zoom > PREVIEW_ZOOM_MIN),
            ] {
                let row = ui.add_enabled_ui(room, |ui| {
                    tool::row(ui, icon("search"), label, state, false)
                });
                if row.inner.clicked() {
                    press = Some(MenuPress::Zoom(step));
                }
            }
        }
    });
    open &= press.is_none() && !tools;
    if tools {
        *menu = Some(Menu::Markup);
    } else if open {
        *menu = Some(Menu::More);
    } else {
        Menu::More.close(menu);
    }
    markup_tools(ui, anchor.rect, menu, markup);
    if escaped && !open {
        anchor.request_focus();
    }
    press
}

/// The markup tools, under the same button (`openMarkupMenu`).
fn markup_tools(ui: &Ui, anchor: Rect, menu: &mut Option<Menu>, markup: &mut Markup) {
    let mut open = *menu == Some(Menu::Markup);
    let pop = Popover::new("lucid-preview-markup-tools").width(214.0);
    let done = pop.show(ui.ctx(), anchor, &mut open, |ui| markup.menu(ui));
    if done == Some(true) || !open {
        Menu::Markup.close(menu);
    }
}
