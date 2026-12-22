// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `providers` area: the Provider Hub (`app.ts` `openProviderHub`, P-PROV.2) and the pure
//! grouping and re-login logic behind it.

use egui::Ui;

use super::{Area, AreaCtx, AreaId};

pub mod auth;
pub mod hub;
pub mod hub_accounts;
pub mod hub_signin;
pub mod hub_ui;
pub mod picker;
pub mod picker_families;
pub mod relogin;

/// The providers area: draws the Provider Hub.
#[derive(Debug, Default)]
pub struct ProvidersArea {
    hub: hub_ui::HubUi,
}

impl ProvidersArea {
    /// A fresh area; it loads `/api/auth` on its first frame.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Area for ProvidersArea {
    fn id(&self) -> AreaId {
        AreaId::Providers
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.hub.ui(ui, ctx);
    }
}

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(ProvidersArea::new())
}
