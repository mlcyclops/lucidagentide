// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `providers` area: Provider Hub (`app.ts` `openProviderHub`, P-PROV.2), model picker (`app.ts` `openConfigPopover`), Local Providers card (`local_providers_ui.ts`), MCP quick connect and connectors (`mcp_catalog.ts`, `app.ts` `secMcp`), one screen each behind a tab row, with the pure logic behind
//! them ported from `desktop/renderer/`.

use egui::{Rect, Ui};

use self::hub_signin::POLL_EVERY_S;
use super::{Area, AreaCtx, AreaId, ModeMark, ShellEvent};

pub mod auth;
pub mod budgets;
pub(crate) mod full_auto;
pub mod hub;
pub mod hub_accounts;
pub mod hub_signin;
pub mod hub_ui;
pub mod local_model;
pub mod local_presets;
pub mod local_ui;
pub mod mcp_catalog;
pub mod mcp_ui;
mod mode;
pub mod model_info;
pub mod picker;
pub mod picker_families;
pub mod relogin;
mod relogin_notice;
mod restore;
pub mod role_icons;

/// A prompt is on its way: the mode is read again, so that the badge says what the turn runs in.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PromptSent;

/// The mode the engine last confirmed as the chat's changed: whether it is full auto, `None` once the
/// engine that said so is gone.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ChatMode(pub(crate) Option<bool>);

/// The title bar model badge was pressed: show the model picker.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ShowModels;

/// The engine answered a model re-read, or runs another model: whoever shows a model reads the config again.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ModelsRefreshed;

/// A key was saved or a sign-in finished, here or in Settings: the model list is out of date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProvidersChanged {
    /// The engine restarted the agent for it already: reading the list again is enough.
    Known,
    /// The first sign-in of a provider, which the engine may not have noticed: the agent has to start
    /// again to list its models.
    FirstSignIn,
}

/// Which screen of the area shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Screen {
    /// Provider Hub (`app.ts` `openProviderHub`, P-PROV.2).
    #[default]
    Hub,
    /// Model picker (`app.ts` `openConfigPopover`).
    Models,
    /// Local Providers card (`local_providers_ui.ts`).
    Local,
    /// MCP quick connect and connectors (`mcp_catalog.ts`, `app.ts` `secMcp`).
    Mcp,
}

/// Tab order and labels.
const TABS: &[(Screen, &str)] = &[
    (Screen::Hub, "Providers"),
    (Screen::Models, "Models"),
    (Screen::Local, "Local providers"),
    (Screen::Mcp, "MCP"),
];

/// The providers area.
#[derive(Debug, Default)]
pub struct ProvidersArea {
    screen: Screen,
    /// The pass the area's window was last drawn in.
    drawn: Option<u64>,
    hub: hub_ui::HubUi,
    picker: picker::PickerScreen,
    notice: relogin_notice::ReloginNotice,
    local: local_ui::LocalScreen,
    mcp: mcp_ui::McpScreen,
}

impl ProvidersArea {
    /// A fresh area on the Provider Hub; each screen loads on its first frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// The screen that shows.
    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// One Login press, from the notice or the picker (`app.ts` `loginWithProvider`).
    fn log_in(&mut self, press: picker::LoginPress, ctx: &AreaCtx<'_>) {
        match press {
            picker::LoginPress::Direct(oauth_id) => {
                self.notice.under_way(ctx, &oauth_id);
                self.hub.sign_in(ctx, &oauth_id);
            }
            picker::LoginPress::Card { oauth_id, provider } => {
                self.notice.under_way(ctx, &oauth_id);
                self.hub.open_card(provider);
                self.screen = Screen::Hub;
                ctx.open(AreaId::Providers);
            }
        }
    }
}

impl Area for ProvidersArea {
    fn id(&self) -> AreaId {
        AreaId::Providers
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.local.background(ctx);
        // A key save or a sign-in finishes wherever the user has gone meanwhile.
        self.hub.background(ctx);
        self.picker.background(ctx);
        self.notice.land(ctx);
    }

    fn mode_mark(&self) -> ModeMark {
        self.picker.mode_mark()
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if event.get::<ShowModels>().is_some() {
            self.screen = Screen::Models;
        }
        if event.get::<ModelsRefreshed>().is_some() {
            self.notice.refresh(ctx);
        }
        if let Some(&change) = event.get::<ProvidersChanged>() {
            match change {
                ProvidersChanged::Known => self.picker.reread(ctx),
                ProvidersChanged::FirstSignIn => self.picker.first_sign_in(ctx),
            }
            self.notice.read(ctx);
        }
        self.picker.follow_mode(event, ctx);
        if *event == ShellEvent::TurnEnded {
            self.picker.turn_ended(ctx);
        }
        if let Some(&crate::areas::palette::ShowProviders(screen)) = event.get() {
            self.screen = screen;
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drawn = Some(ui.ctx().cumulative_pass_nr());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for &(s, label) in TABS {
                if ui.selectable_label(self.screen == s, label).clicked() {
                    self.screen = s;
                }
            }
        });
        ui.add_space(8.0);
        if self.picker.refreshing() && self.screen != Screen::Models {
            ui.horizontal(|ui| {
                ui.spinner();
                lucid_ui_kit::widgets::one_line_label(ui, "Updating models\u{2026}");
            });
        }
        match self.screen {
            Screen::Hub => self.hub.ui(ui, ctx),
            // Several sign-in buttons and Agent's two kinds can be more than a low dialog holds:
            // the page scrolls, and nothing is drawn past the dialog.
            Screen::Models => {
                egui::ScrollArea::vertical()
                    .id_salt("lucid-models-page")
                    .auto_shrink([false, true])
                    .show(ui, |ui| self.picker.ui(ui, ctx));
            }
            Screen::Local => self.local.ui(ui, ctx),
            Screen::Mcp => self.mcp.ui(ui, ctx),
        }
        if self.picker.take_manage() {
            self.screen = Screen::Hub;
        }
        if let Some(press) = self.picker.take_login() {
            self.log_in(press, ctx);
        }
    }

    fn docks_ui(&mut self, ui: &mut Ui, window: Rect, ctx: &AreaCtx<'_>) -> Vec<Rect> {
        if self.notice.tick(ui, ctx) == relogin_notice::Window::Returned {
            // `visibilitychange`: the sign-in page is behind the user now.
            self.hub.check_now();
        }
        if self.hub.polling() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(POLL_EVERY_S));
        }
        // The providers window says it itself, and its picker leads with the same Login: the notice steps
        // aside, not half under the window.
        let pass = ui.ctx().cumulative_pass_nr();
        let shown = self.drawn.is_some_and(|p| pass <= p + 1);
        let press = if shown || self.picker.on_screen(pass) {
            self.notice.hidden();
            None
        } else {
            self.notice.show(ui, window, ctx)
        };
        if let Some(press) = press {
            self.log_in(press, ctx);
        }
        // Not a dock of Session Share, which is what the shell names these.
        Vec::new()
    }
}

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(ProvidersArea::new())
}
