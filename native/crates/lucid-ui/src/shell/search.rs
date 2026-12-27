// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Global search (P-SEARCH.1, app.ts `createPalette`): runs what was picked. The entries are
//! `areas/palette`; it is also the way to the areas the old rail does not list.

use egui::{Ui, ViewportCommand};
use lucid_ui_kit::theme::Palette;

use super::frame::{Inspector, Tab, ZOOM_STEP};
use super::{Shell, titlebar};
use crate::areas::palette::{Act, Compose, NewSession, OpenJobsSheet, ShowProviders};
use crate::areas::{AreaCtx, AreaId, ShellEvent};

/// The documentation site (`docsUrl()`).
const DOCS_URL: &str = "https://docs.lucid-agents.com/";

impl Shell {
    /// Handles `/` and Ctrl+K, draws the open search and acts on what was picked.
    pub(super) fn search(&mut self, ui: &Ui, p: &'static Palette) {
        let open = self.frame.search.is_open();
        let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref());
        let list = self.sources.list(&ctx, open);
        let act = self
            .frame
            .search
            .show(ui.ctx(), p, list)
            .map(|e| e.act.clone());
        // Opened by this frame's keys: the list is built for the next one.
        if !open && self.frame.search.is_open() {
            ui.ctx().request_repaint();
        }
        let Some(act) = act else { return };
        match act {
            // No button of the old window: search shows the sessions, "Sessions panel" toggles them.
            Act::Open(AreaId::RepoGit) => self.show_area(AreaId::RepoGit),
            // A press on the place's own button, so a second one closes it.
            Act::Open(id) => self.open_area(ui.ctx(), id),
            Act::Setting(sec) => {
                self.show_area(AreaId::Settings);
                ctx_raise(self, p, ShellEvent::SettingsTarget(sec));
            }
            Act::Security => self.show_tab(Tab::Security),
            Act::Memory => self.show_tab(Tab::Memory),
            Act::Zoom(steps) => {
                let to = self.frame.zoom() + steps * ZOOM_STEP;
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
            Act::Old(place) => self.requests.raise(ShellEvent::of(place)),
            Act::Close => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
            Act::Docs => {
                // Our own constant; a refusal opens nothing.
                let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref());
                let _ = ctx.open_external(DOCS_URL);
            }
            Act::Providers(screen) => {
                self.show_area(AreaId::Providers);
                ctx_raise(self, p, ShellEvent::of(ShowProviders(screen)));
            }
            Act::Jobs => {
                self.show_area(AreaId::Jobs);
                ctx_raise(self, p, ShellEvent::of(OpenJobsSheet));
            }
            Act::NewSession => {
                self.nav = self.nav.to_chat();
                ctx_raise(self, p, ShellEvent::of(NewSession));
            }
            Act::Refresh => self.frame.refresh_now(),
            Act::Model(value) => {
                let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref());
                self.sources.choose_model(&ctx, value);
            }
            Act::Command {
                name,
                description,
                hint,
            } => {
                self.nav = self.nav.to_chat();
                let compose = Compose::Command {
                    name,
                    description,
                    hint,
                };
                ctx_raise(self, p, ShellEvent::of(compose));
            }
            Act::Task => {
                self.nav = self.nav.to_chat();
                ctx_raise(self, p, ShellEvent::of(Compose::Task));
            }
        }
        ui.ctx().request_repaint();
    }

    fn show_tab(&mut self, tab: Tab) {
        self.nav = self.nav.to_chat();
        self.frame.inspector = Inspector::Open(tab);
    }
}

fn ctx_raise(shell: &Shell, p: &'static Palette, event: ShellEvent) {
    AreaCtx::new(p, &shell.requests, shell.engine.as_ref()).raise(event);
}
