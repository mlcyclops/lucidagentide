// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The window with its web views: the Preview says what to show, `lucid-webview` puts it over the
//! rect egui reserved (ADR-R002).

use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use lucid_shell::os::opener;
use lucid_ui::areas::preview::{Desktop, place_of};
use lucid_webview::geom::{Rect, visible_bounds};
use lucid_webview::host::{Host, Scale};
use lucid_webview::views::Views;

/// How often GTK gets its turn while a page is open; without one a page stands still.
const GTK_TURN: Duration = Duration::from_millis(16);

/// The eframe app around `draw`.
pub(crate) struct Window<F> {
    draw: F,
    /// None in a build without a system web view.
    host: Option<Host>,
}

impl<F: FnMut(&mut egui::Ui)> Window<F> {
    pub(crate) fn new(ctx: &egui::Context, draw: F) -> Self {
        let views = Views::default();
        let wake = ctx.clone();
        let host = Host::new(views.clone(), Arc::new(move || wake.request_repaint()));
        Desktop {
            views: host.is_some().then_some(views),
            show_in_folder: Arc::new(|path| opener::show_in_folder(path, &opener::SystemOpener)),
            open_file: Arc::new(|path| opener::reveal_path(path, &opener::SystemOpener)),
        }
        .install(ctx);
        Self { draw, host }
    }
}

impl<F: FnMut(&mut egui::Ui)> eframe::App for Window<F> {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        (self.draw)(ui);
        if let Some(host) = &mut self.host {
            host.run(frame);
            if host.needs_frames() {
                ui.ctx().request_repaint_after(GTK_TURN);
            }
        }
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Some(host) = &mut self.host else { return };
        let ppp = ctx.pixels_per_point();
        let native = ctx.native_pixels_per_point().unwrap_or(ppp);
        let rect = |r: egui::Rect| Rect {
            x: r.min.x,
            y: r.min.y,
            w: r.width(),
            h: r.height(),
        };
        let places = &output.platform_output.embedded_views;
        let place = |view| {
            let id = place_of(view);
            let at = places.iter().find(|p| p.id == id)?;
            // A native view lies over all of egui, so it makes room for what egui draws there.
            let over: Vec<Rect> = at.egui_paint_areas.iter().copied().map(rect).collect();
            visible_bounds(rect(at.visible), rect(at.visible), &over, ppp)
        };
        host.place(
            place,
            Scale {
                pixels_per_point: ppp.into(),
                native_pixels_per_point: native.into(),
            },
        );
    }
}
