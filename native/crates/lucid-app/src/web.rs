// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The window with its web views: the Preview says what to show, `lucid-webview` puts it over the
//! rect egui reserved (ADR-R002).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eframe::egui;
use lucid_shell::engine::launch_keys::Nonce;
use lucid_shell::os::opener;
use lucid_ui::areas::AreaId;
use lucid_ui::areas::preview::{Desktop, place_of};
use lucid_ui::old_window::OldWindows;
use lucid_webview::geom::{Rect, visible_bounds};
use lucid_webview::host::{Host, Scale};
use lucid_webview::views::{Source, Views};
use lucid_webview::window::OldWindow;
#[cfg(target_os = "linux")]
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};

use crate::calls;

/// How often GTK gets its turn while a page is open; without one a page stands still.
const GTK_TURN: Duration = Duration::from_millis(16);

/// The engine the old window talks to; `None` while there is none.
pub(crate) type Engine = Arc<Mutex<Option<OldEngine>>>;

/// What only the Creator build has.
pub(crate) const CREATOR: &[AreaId] = &[AreaId::Creator, AreaId::Design];

/// What the old window needs of the engine.
pub(crate) struct OldEngine {
    /// Its origin.
    pub(crate) origin: String,
    /// The user interface's token.
    pub(crate) token: String,
    /// The folder for the window's own settings.
    pub(crate) store: PathBuf,
}

/// Without the token.
impl std::fmt::Debug for OldEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OldEngine")
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

/// The old window at `place`.
fn old_window(engine: &Engine, place: &str) -> Option<Source> {
    let engine = engine.lock().unwrap_or_else(PoisonError::into_inner);
    let engine = engine.as_ref()?;
    Some(Source::Window(Box::new(OldWindow {
        engine: engine.origin.clone(),
        token: engine.token.clone(),
        ticket: Nonce::generate().ok()?.expose().to_owned(),
        place: place.to_owned(),
        calls: calls::NAMES.map(str::to_owned).to_vec(),
        store: engine.store.clone(),
    })))
}

#[cfg(target_os = "linux")]
/// Xlib has one error handler per program and winit's is the last one set. It keeps any error for the next call it
/// checks and panics there, also one of GTK's connection (seen: `GLXBadWindow`). GTK expects such errors and goes on, so
/// only errors of winit's own connection may reach winit. `false`: the window is not on X11.
pub(crate) fn keep_errors_apart(window: &impl HasDisplayHandle) -> bool {
    let Ok(RawDisplayHandle::Xlib(own)) = window.display_handle().map(|h| h.as_raw()) else {
        return false;
    };
    let own = own.display.map_or(0, |d| d.as_ptr().addr());
    winit::platform::x11::register_xlib_error_hook(Box::new(move |display, _| {
        display.addr() != own
    }));
    true
}

/// The eframe app around `draw`.
pub(crate) struct Window<F> {
    draw: F,
    /// None in a build without a system web view.
    host: Option<Host>,
}

impl<F: FnMut(&mut egui::Ui)> Window<F> {
    /// `old`: the engine of the old window, when that is switched on.
    pub(crate) fn new(
        ctx: &egui::Context,
        old: Option<(Engine, &'static [AreaId])>,
        draw: F,
    ) -> Self {
        let views = Views::default();
        let wake = ctx.clone();
        let host = Host::new(views.clone(), Arc::new(move || wake.request_repaint()));
        if let (Some((engine, without)), true) = (old, host.is_some()) {
            OldWindows {
                views: views.clone(),
                open: Arc::new(move |place| old_window(&engine, place)),
                answer: Arc::new(calls::answer),
                without,
            }
            .install(ctx);
        }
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
        if host.needs_frames() {
            ctx.request_repaint_after(GTK_TURN);
        }
    }
}
