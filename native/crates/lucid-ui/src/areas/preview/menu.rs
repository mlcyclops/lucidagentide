// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The header's overflow menu (`#prevMoreBtn`, `wirePreviewMore`): it closes on a press outside,
//! on any item and on Escape, which gives the focus back to the button.

use egui::{Key, Rect, Ui};
use lucid_ui_kit::widgets::Popover;

use super::markup::{Markup, Tool};
use super::tool::{self, Glyph};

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
}

/// The button and, while one of them is the open popup, its menu or the markup tools. `wheel` is
/// whether the plain wheel zooms the shown tab.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn show(
    ui: &mut Ui,
    menu: &mut Option<Menu>,
    markup: &mut Markup,
    wheel: bool,
) -> Option<MenuPress> {
    let mut open = *menu == Some(Menu::More);
    let armed = markup.tool != Tool::Off;
    let anchor = tool::Tool {
        bare: true,
        on: open || armed,
        ..tool::Tool::new(
            Glyph::Icon("more"),
            "More preview actions",
            "More|Browse, markup, send to phone and wheel zoom.",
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
        if tool::row(ui, icon("phone"), "Send to phone", "", false).clicked() {
            press = Some(MenuPress::ToPhone);
        }
        let state = if wheel { "on" } else { "off" };
        if tool::row(ui, icon("search"), "Wheel zoom", state, wheel).clicked() {
            press = Some(MenuPress::WheelZoom);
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
