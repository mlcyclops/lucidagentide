// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The saved theme at start (`bootTheme` and the `getSettings` reconcile in app.ts): the window's
//! own mirror paints the first frame, then the engine's `data.theme`, the source of truth, lands.

use egui::Ui;
use serde_json::Value;

use crate::areas::AreaCtx;
use crate::areas::settings::fetch::{Fetch, Load};

/// `THEME_KEY`, app.ts: the mirror of the theme in the UI preferences.
pub(super) const THEME_KEY: &str = "lucid.theme";

/// How long after a failed read the next one asks.
const RETRY_S: f64 = 3.0;

/// The one read of the saved theme, until it is answered or a theme is picked.
#[derive(Debug)]
pub(super) struct SavedTheme {
    read: Option<Fetch>,
    retry_at: Option<f64>,
}

impl Default for SavedTheme {
    fn default() -> Self {
        Self {
            read: Some(Fetch::new("/api/settings")),
            retry_at: None,
        }
    }
}

impl SavedTheme {
    /// A theme picked now is newer than any reply still under way.
    pub(super) fn settle(&mut self) {
        self.read = None;
    }

    /// The theme the engine keeps, once: `""` when none was ever chosen.
    pub(super) fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Option<String> {
        let read = self.read.as_mut()?;
        if !ctx.engine().is_running() {
            return None;
        }
        let now = ui.input(|i| i.time);
        if self.retry_at.is_some_and(|t| now >= t) {
            self.retry_at = None;
            read.reload(ctx);
            ui.ctx().request_repaint();
        }
        let failed = match read.poll(ctx) {
            Load::Ready(v) => {
                let theme = v
                    .get("data")
                    .and_then(|d| d.get("theme"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                self.read = None;
                return theme;
            }
            Load::Failed(_) => true,
            _ => false,
        };
        if failed && !read.pending() && self.retry_at.is_none() {
            self.retry_at = Some(now + RETRY_S);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(RETRY_S));
        }
        None
    }
}
