// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `remote` area: collaboration. Ported so far: hosting a view-only Session Share over a
//! relay, which may run on this device (`app.ts` `openSharePanel`). Remote agents and meetings are not ported. See PORTING.md.

mod host;
mod links;
mod share;
mod view;

use egui::Ui;

use self::host::Host;
use self::share::Share;
use super::{Area, AreaCtx, AreaId};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(RemoteArea::default())
}

/// Collaboration with other machines and people.
#[derive(Debug, Default)]
pub struct RemoteArea {
    share: Share,
    host: Host,
}

impl RemoteArea {
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(hosting_started) = self.host.land(ctx) {
            self.share.refresh();
            if hosting_started {
                self.share.close_form();
            }
        }
        self.share.land(ctx);
    }
}

impl RemoteArea {
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        self.share.land(ctx);
        if !ctx.engine().is_running() {
            self.share.forget();
            self.host.forget();
        }
    }
}

impl Area for RemoteArea {
    fn id(&self) -> AreaId {
        AreaId::Remote
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.land(ctx);
        if ctx.engine().is_running() {
            let now = ui.input(|i| i.time);
            self.share.poll(ctx, now);
            if !self.share.live() {
                self.host.poll(ctx, now);
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(share::POLL_EVERY));
        }
        view::draw(ui, ctx, &mut self.share, &mut self.host);
    }

    /// A start, stop or relay toggle is reported even after the user has moved on.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }
}
