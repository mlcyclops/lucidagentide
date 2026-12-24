// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Global search (P-SEARCH.1, app.ts `createPalette`): every place, the window's commands and
//! every Settings card. It is also the way to the areas the old rail does not list.

use egui::{Ui, ViewportCommand};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::palette_rank::Rankable;

use super::frame::{Inspector, Tab, ZOOM_STEP};
use super::{Shell, titlebar};
use crate::areas::settings::nav::{SETTINGS_SECTIONS, settings_category};
use crate::areas::{AreaCtx, AreaId, ShellEvent};
use crate::old_window::{self, Offered, Place};

/// What an entry does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    Open(AreaId),
    Setting(&'static str),
    Inspect(Tab),
    Zoom(f32),
    ZoomReset,
    Sidebar,
    Inspector,
    Minimize,
    Maximize,
    Close,
    /// A place of the old window: its title and name.
    Old(&'static str, &'static str),
}

#[derive(Debug)]
struct Entry {
    title: String,
    hint: &'static str,
    keywords: String,
    act: Act,
}

impl Rankable for Entry {
    fn title(&self) -> &str {
        &self.title
    }
    fn hint(&self) -> Option<&str> {
        Some(self.hint)
    }
    fn keywords(&self) -> Option<&str> {
        Some(&self.keywords)
    }
}

const COMMANDS: &[(&str, &str, Act)] = &[
    ("Security", "view", Act::Inspect(Tab::Security)),
    ("Memory & context", "view", Act::Inspect(Tab::Memory)),
    ("Zoom in", "Ctrl++", Act::Zoom(ZOOM_STEP)),
    ("Zoom out", "Ctrl+-", Act::Zoom(-ZOOM_STEP)),
    ("Reset text zoom to 100%", "Ctrl+0", Act::ZoomReset),
    ("Toggle sidebar", "view", Act::Sidebar),
    (
        "Collapse / expand inspector (metrics rail)",
        "view",
        Act::Inspector,
    ),
    ("Minimize window", "window", Act::Minimize),
    ("Maximize / restore window", "window", Act::Maximize),
    ("Close window", "window", Act::Close),
];

fn entries(old: Offered, without: &[AreaId]) -> Vec<Entry> {
    let areas = AreaId::ALL
        .into_iter()
        .filter(|a| a.on_rail() && !without.contains(a))
        .map(|a| Entry {
            title: a.title().to_owned(),
            hint: "view",
            keywords: a.module().replace('_', "/"),
            act: Act::Open(a),
        });
    let commands = COMMANDS.iter().map(|&(title, hint, act)| Entry {
        title: title.to_owned(),
        hint,
        keywords: String::new(),
        act,
    });
    let settings = SETTINGS_SECTIONS
        .iter()
        .filter(|s| !s.unlisted)
        .map(|s| Entry {
            title: format!("Settings: {}", s.title),
            hint: settings_category(s.cat).map_or("", |c| c.label),
            keywords: format!("{}/{}", s.sub, s.keywords.join("/")),
            act: Act::Setting(s.sec),
        });
    let more =
        old_window::MORE
            .iter()
            .filter(|_| old == Offered::Yes)
            .map(|&(title, at, words)| Entry {
                title: title.to_owned(),
                hint: "view",
                keywords: words.to_owned(),
                act: Act::Old(title, at),
            });
    areas.chain(more).chain(commands).chain(settings).collect()
}

impl Shell {
    /// Handles `/` and Ctrl+K, draws the open search and acts on what was picked.
    pub(super) fn search(&mut self, ui: &Ui, p: &'static Palette) {
        // Built only while it can be seen; the shortcuts work on an empty list.
        let list = if self.frame.search.is_open() {
            entries(old_window::offered(ui.ctx()), old_window::without(ui.ctx()))
        } else {
            Vec::new()
        };
        let act = self.frame.search.show(ui.ctx(), &list).map(|e| e.act);
        if self.frame.search.is_open() && list.is_empty() {
            ui.ctx().request_repaint();
        }
        let Some(act) = act else { return };
        match act {
            Act::Open(id) => self.show_area(ui.ctx(), id),
            Act::Setting(sec) => {
                self.show_area(ui.ctx(), AreaId::Settings);
                AreaCtx::new(p, &self.requests, self.engine.as_ref())
                    .raise(ShellEvent::SettingsTarget(sec));
            }
            Act::Inspect(tab) => {
                self.nav = self.nav.to_chat();
                self.frame.inspector = Inspector::Open(tab);
            }
            Act::Zoom(by) => {
                let to = self.frame.zoom() + by;
                self.frame.set_zoom(to, self.prefs.as_ref());
            }
            Act::ZoomReset => self.frame.set_zoom(1.0, self.prefs.as_ref()),
            Act::Sidebar => self.toggle_sidebar(),
            Act::Inspector => {
                self.frame.inspector = match self.frame.inspector {
                    Inspector::Rail(t) => Inspector::Open(t),
                    Inspector::Open(t) => Inspector::Rail(t),
                }
            }
            Act::Minimize => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            Act::Maximize => titlebar::toggle_maximized(ui),
            Act::Old(title, at) => self.open_old(ui.ctx(), Place::new(title, at)),
            Act::Close => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
        }
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use lucid_ui_kit::widgets::palette_rank::rank_palette;

    use super::*;

    #[test]
    fn every_area_and_settings_card_is_found_by_its_name() {
        let all = entries(Offered::Yes, &[]);
        for a in AreaId::ALL.into_iter().filter(|a| a.on_rail()) {
            let first = rank_palette(&all, a.title())[0];
            assert_eq!(first.act, Act::Open(a), "{}", a.title());
        }
        for &(title, at, _) in old_window::MORE {
            assert_eq!(rank_palette(&all, title)[0].act, Act::Old(title, at));
        }
        let vault = rank_palette(&all, "credential vault");
        assert_eq!(vault[0].act, Act::Setting("vault"));
    }
}
