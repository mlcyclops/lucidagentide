// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How much of the window the user can see, which decides how often it asks the engine.

use std::time::Duration;

use egui::Ui;

/// How much slower a window reads that is not in front (`adaptivePoll`, app.ts).
const BEHIND: f64 = 4.0;

/// Where the window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Seen {
    /// The user works in it, or the system does not say.
    #[default]
    Front,
    /// Another window has the keyboard; this one may show beside it.
    Behind,
    /// Minimized or covered: nothing it reads can be seen.
    Hidden,
}

impl Seen {
    pub(crate) fn of(ui: &Ui) -> Self {
        ui.input(|i| {
            let v = i.viewport();
            if v.minimized == Some(true) || v.visible() == Some(false) {
                Self::Hidden
            } else if v.focused == Some(false) {
                Self::Behind
            } else {
                Self::Front
            }
        })
    }

    /// The seconds between two reads that are `every` apart in front; `None` reads nothing.
    pub(crate) fn every(self, every: f64) -> Option<f64> {
        match self {
            Self::Front => Some(every),
            Self::Behind => Some(every * BEHIND),
            Self::Hidden => None,
        }
    }

    /// Whether a read is due that last went out at `last` and is `every` apart in front. If not, asks
    /// for the frame it is due in; a hidden window asks for none.
    pub(crate) fn due(self, ui: &Ui, last: Option<f64>, every: f64) -> bool {
        let Some(every) = self.every(every) else {
            return false;
        };
        let now = ui.input(|i| i.time);
        let left = last.map_or(0.0, |at| at + every - now);
        let due = left <= 0.0;
        let next = if due { every } else { left };
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(next));
        due
    }
}
