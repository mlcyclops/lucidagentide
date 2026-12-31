// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the desktop app gives the panel: the queue to its web views and two calls to the system.
//! The app installs it once; without it the panel offers neither.

use std::fmt;
use std::sync::Arc;

use egui::{Context, Id};
use lucid_webview::views::{ViewId, Views};

/// A call that takes a path and says whether it worked.
pub type PathCall = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// See the module.
#[derive(Clone)]
pub struct Desktop {
    /// The web views, in a build that has them.
    pub views: Option<Views>,
    /// Shows a file in the file manager (`lucid:showInFolder`).
    pub show_in_folder: PathCall,
    /// Opens a file in the program the system has for it (`lucid:revealPath`).
    pub open_file: PathCall,
}

impl fmt::Debug for Desktop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Desktop")
            .field("views", &self.views.is_some())
            .finish_non_exhaustive()
    }
}

fn id() -> Id {
    Id::unique("lucid-preview-desktop")
}

impl Desktop {
    /// Gives it to the panel of the window behind `ctx`.
    pub fn install(self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(id(), self));
    }

    pub(in crate::areas) fn of(ctx: &Context) -> Option<Self> {
        ctx.data(|d| d.get_temp(id()))
    }
}

/// The name of the place the panel reserves for `view` ([`egui::EmbeddedView`]).
pub fn place_of(view: ViewId) -> Id {
    Id::unique(("lucid-web-view", view))
}
