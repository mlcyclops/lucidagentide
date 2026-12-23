// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The header's overflow menu (`#prevMoreBtn`, `wirePreviewMore`): it closes on a press outside,
//! on any item and on Escape, which gives the focus back to the button.

use egui::{Button, Key, Rect, Ui, vec2};
use lucid_ui_kit::widgets::{Popover, icon_button};

use super::markup::{Markup, Tool};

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
}

/// The button and, while one of them is the open popup, its menu or the markup tools.
pub(super) fn show(ui: &mut Ui, menu: &mut Option<Menu>, markup: &mut Markup) -> Option<MenuPress> {
    let mut open = *menu == Some(Menu::More);
    let anchor = icon_button(
        ui,
        "\u{2026}",
        "More preview actions|Browse for a file to preview, or draw on it.",
    );
    if anchor.clicked() {
        // The button also closes the markup tools it opened.
        open = !open && *menu != Some(Menu::Markup);
        Menu::Markup.close(menu);
    }
    let escaped = open && ui.input(|i| i.key_pressed(Key::Escape));
    let mut press = None;
    let mut tools = false;
    Popover::new("lucid-preview-more").show(ui.ctx(), anchor.rect, &mut open, |ui| {
        ui.set_min_width(230.0);
        let row = vec2(ui.available_width(), 28.0);
        if ui
            .add_sized(row, Button::new("Browse workspace\u{2026}"))
            .clicked()
        {
            press = Some(MenuPress::Browse);
        }
        let armed = markup.tool != Tool::Off;
        if ui
            .add_sized(row, Button::new("Markup tools").selected(armed))
            .clicked()
        {
            tools = true;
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
    let done = Popover::new("lucid-preview-markup-tools").show(ui.ctx(), anchor, &mut open, |ui| {
        ui.set_min_width(190.0);
        markup.menu(ui)
    });
    if done == Some(true) || !open {
        Menu::Markup.close(menu);
    }
}
