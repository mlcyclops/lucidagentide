// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The header's overflow menu (`#prevMoreBtn`, `wirePreviewMore`): it closes on a press outside,
//! on any item and on Escape, which gives the focus back to the button.

use egui::{Button, Key, Ui, vec2};
use lucid_ui_kit::widgets::{Popover, icon_button};

/// Which popup is open; only one is at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Device,
    More,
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

/// The button and, while it is the open popup, its menu.
pub(super) fn show(ui: &mut Ui, menu: &mut Option<Menu>) -> Option<MenuPress> {
    let mut open = *menu == Some(Menu::More);
    let anchor = icon_button(
        ui,
        "\u{2026}",
        "More preview actions|Browse for a file to preview.",
    );
    if anchor.clicked() {
        open = !open;
    }
    let escaped = open && ui.input(|i| i.key_pressed(Key::Escape));
    let mut press = None;
    Popover::new("lucid-preview-more").show(ui.ctx(), anchor.rect, &mut open, |ui| {
        ui.set_min_width(230.0);
        let row = vec2(ui.available_width(), 28.0);
        if ui
            .add_sized(row, Button::new("Browse workspace\u{2026}"))
            .clicked()
        {
            press = Some(MenuPress::Browse);
        }
    });
    open &= press.is_none();
    if open {
        *menu = Some(Menu::More);
    } else {
        Menu::More.close(menu);
    }
    if escaped && !open {
        anchor.request_focus();
    }
    press
}
