// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The window with its web views: the old window and the Preview say what to show, `lucid-webview` puts it over
//! the rect egui reserved (ADR-R002).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use lucid_shell::engine::launch_keys::Nonce;
use lucid_shell::os::opener;
use lucid_ui::areas::AreaId;
use lucid_ui::areas::preview::Desktop;
use lucid_ui::old_window::{OldWindows, place_of};
use lucid_webview::geom::{Rect, visible_bounds};
#[cfg(target_os = "linux")]
use lucid_webview::host::wait;
use lucid_webview::host::{Host, Scale};
use lucid_webview::views::{Source, Views};
use lucid_webview::window::OldWindow;
#[cfg(target_os = "linux")]
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};

use crate::{agent_browser, calls};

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

/// The eframe app around `inner`.
pub(crate) struct Window<A> {
    inner: A,
    /// None in a build without a system web view.
    host: Option<Host>,
}

impl<A: eframe::App> Window<A> {
    /// `old`: the engine of the old window, when that is switched on.
    pub(crate) fn new(
        ctx: &egui::Context,
        old: Option<(Engine, &'static [AreaId])>,
        agent: &agent_browser::Seat,
        inner: A,
    ) -> Self {
        let views = Views::default();
        let wake = ctx.clone();
        let host = Host::new(views.clone(), Arc::new(move || wake.request_repaint()));
        Desktop {
            views: host.is_some().then(|| views.clone()),
            show_in_folder: Arc::new(|path| opener::show_in_folder(path, &opener::SystemOpener)),
            open_file: Arc::new(|path| opener::reveal_path(path, &opener::SystemOpener)),
        }
        .install(ctx);
        let _ = agent.set((ctx.clone(), host.is_some().then(|| views.clone())));
        if let (Some((engine, without)), true) = (old, host.is_some()) {
            OldWindows {
                views,
                open: Arc::new(move |place| old_window(&engine, place)),
                answer: Arc::new(calls::answer),
                without,
            }
            .install(ctx);
        }
        Self { inner, host }
    }
}

impl<A: eframe::App> eframe::App for Window<A> {
    /// Runs also when nothing is drawn (minimized, covered): without it a close then goes through.
    /// While LUCID's own window is hidden no `ui` runs, and the agent's window goes on here.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.inner.logic(ctx, frame);
        let hidden = ctx.input(|i| i.viewport().visible() == Some(false));
        if let Some(host) = self.host.as_mut().filter(|_| hidden) {
            host.run(frame);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.inner.ui(ui, frame);
        if let Some(host) = &mut self.host {
            host.run(frame);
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

/// Opens the window and runs it to its end.
#[cfg(not(target_os = "linux"))]
pub(crate) fn run(
    title: &str,
    options: eframe::NativeOptions,
    app: eframe::AppCreator<'_>,
) -> eframe::Result {
    eframe::run_native(title, options, app)
}

/// Opens the window and runs it to its end. While a page is open the loop sleeps in GTK, which wakes for the page's work
/// and for the window's own events ([`wait`]), so neither waits for the other; without a page it sleeps in winit.
#[cfg(target_os = "linux")]
pub(crate) fn run(
    title: &str,
    options: eframe::NativeOptions,
    app: eframe::AppCreator<'_>,
) -> eframe::Result {
    use std::os::fd::AsRawFd as _;
    use std::time::{Duration, Instant};

    use eframe::EframePumpStatus::{Continue, Exit};
    use winit::event_loop::{ControlFlow, EventLoop};

    let mut events = EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let mut app = eframe::create_native(title, options, app, &events);
    let mut limit = Some(Duration::ZERO);
    loop {
        let until = match app.pump_eframe_app(&mut events, limit) {
            Exit(_) => return Ok(()),
            Continue(ControlFlow::Poll) => Some(Instant::now()),
            Continue(ControlFlow::WaitUntil(at)) => Some(at),
            Continue(ControlFlow::Wait) => None,
        };
        // Waited here: the next pump only collects. Else winit waits itself, for as long as it told.
        limit = wait(events.as_raw_fd(), until).then_some(Duration::ZERO);
    }
}
