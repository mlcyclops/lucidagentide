// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `liblucid_webview.so`: the Linux web view as a library of its own. The app has no `WebKitGTK` in it, so it starts
//! where that is not installed, and an app that never shows a page never loads it.
//!
//! The library is this crate, built once more as a `cdylib` with `--cfg lucid_webkitgtk` (`cargo xtask package`).
//! [`plugin`] is its outside, [`Host`] the app's side. All calls come from the app's window thread.

use std::ffi::c_void;

/// Where the library reports an event: the context, then a head and a body ([`crate::wire`]) that are valid during the
/// call only.
type Sink = unsafe extern "C" fn(*mut c_void, *const u8, usize, *const u8, usize);

/// `lucid_web_wait`: it has waited, and GTK had its turns.
const WAITED: u8 = 1;
/// `lucid_web_wait`: a view has something to say, or something to do in the app's next call.
const CALL: u8 = 2;

/// Where one view goes. One that is not in the list is hidden.
#[repr(C)]
#[derive(Clone, Copy)]
struct Placed {
    id: u64,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

/// The inside of the library: the usual [`crate::host::Host`] over a queue of its own.
#[cfg(all(target_os = "linux", web_host))]
mod plugin {
    use std::ffi::c_void;
    use std::num::NonZeroU64;
    use std::sync::Arc;

    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
    };

    use super::{Placed, Sink};
    use crate::geom::Bounds;
    use crate::host::{Host, Scale};
    use crate::views::Views;
    use crate::wire;

    struct Side {
        views: Views,
        host: Host,
    }

    struct Window(NonZeroU64);

    impl HasWindowHandle for Window {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Xlib(XlibWindowHandle::new(self.0.get()));
            // SAFETY: the app passes the id of its own window, which is open during the call.
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    /// # Safety
    /// `at` points to `len` readable bytes.
    unsafe fn bytes<'a>(at: *const u8, len: usize) -> &'a [u8] {
        if len == 0 {
            return &[];
        }
        // SAFETY: by this function's own contract.
        unsafe { std::slice::from_raw_parts(at, len) }
    }

    /// # Safety
    /// `sink` accepts `ctx`.
    unsafe fn report(side: &Side, sink: Sink, ctx: *mut c_void) {
        for (id, event) in side.views.take_events() {
            let (head, body) = wire::event_out(id, event);
            // SAFETY: the pointers are valid during the call, and `ctx` belongs to `sink`.
            unsafe { sink(ctx, head.as_ptr(), head.len(), body.as_ptr(), body.len()) };
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn lucid_web_new() -> *mut c_void {
        let views = Views::default();
        // The app hears events after each call. Between two calls it is in `lucid_web_wait`, which tells it to come.
        let Some(host) = Host::new(views.clone(), Arc::new(crate::host::ask_for_call)) else {
            return std::ptr::null_mut();
        };
        Box::into_raw(Box::new(Side { views, host })).cast()
    }

    /// # Safety
    /// `side` is from [`lucid_web_new`] and not freed, the other pointers have their lengths.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn lucid_web_command(
        side: *mut c_void,
        head: *const u8,
        head_len: usize,
        body: *const u8,
        body_len: usize,
    ) -> bool {
        // SAFETY: `side` is live and used by one thread only, by contract.
        let side = unsafe { &mut *side.cast::<Side>() };
        // SAFETY: by contract.
        let head = unsafe { bytes(head, head_len) };
        // SAFETY: by contract.
        let body = unsafe { bytes(body, body_len) };
        wire::command_in(head, body).is_some_and(|command| {
            side.views.forward(command);
            true
        })
    }

    /// # Safety
    /// `side` is from [`lucid_web_new`] and not freed, `window` is the X11 window, `sink` accepts `ctx`.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn lucid_web_run(
        side: *mut c_void,
        window: u64,
        sink: Sink,
        ctx: *mut c_void,
    ) {
        // SAFETY: `side` is live and used by one thread only, by contract.
        let side = unsafe { &mut *side.cast::<Side>() };
        if let Some(window) = NonZeroU64::new(window) {
            side.host.run(&Window(window));
        }
        // SAFETY: by contract.
        unsafe { report(side, sink, ctx) };
    }

    /// # Safety
    /// `side` is from [`lucid_web_new`] and not freed, `at` points to `len` places, `sink` accepts `ctx`.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn lucid_web_place(
        side: *mut c_void,
        shown: bool,
        at: *const Placed,
        len: usize,
        pixels_per_point: f64,
        native_pixels_per_point: f64,
        sink: Sink,
        ctx: *mut c_void,
    ) -> bool {
        // SAFETY: `side` is live and used by one thread only, by contract.
        let side = unsafe { &mut *side.cast::<Side>() };
        let places = if len == 0 {
            &[][..]
        } else {
            // SAFETY: by contract.
            unsafe { std::slice::from_raw_parts(at, len) }
        };
        if shown {
            side.views.keep();
        }
        let scale = Scale {
            pixels_per_point,
            native_pixels_per_point,
        };
        let place = |id: crate::views::ViewId| {
            let p = places.iter().find(|p| p.id == id.number())?;
            Some(Bounds {
                x: p.x,
                y: p.y,
                w: p.w,
                h: p.h,
            })
        };
        side.host.place(place, scale);
        // SAFETY: by contract.
        unsafe { report(side, sink, ctx) };
        side.host.needs_frames()
    }

    /// [`crate::host::wait`]; `ms` below 0 is no limit. A sum of [`super::WAITED`] and [`super::CALL`].
    #[unsafe(no_mangle)]
    extern "C" fn lucid_web_wait(fd: i32, ms: i64) -> u8 {
        let left = u64::try_from(ms).ok().map(std::time::Duration::from_millis);
        let waited = crate::host::wait(fd, left.map(|l| std::time::Instant::now() + l));
        let call = crate::host::call_asked();
        u8::from(waited) * super::WAITED + u8::from(call) * super::CALL
    }

    /// # Safety
    /// `side` is from [`lucid_web_new`] and is not used again.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn lucid_web_free(side: *mut c_void) {
        // SAFETY: made by `Box::into_raw` in `lucid_web_new`, freed once.
        drop(unsafe { Box::from_raw(side.cast::<Side>()) });
    }
}

#[cfg(all(target_os = "linux", not(web_host)))]
pub(crate) use app::{Host, exists, wait};

#[cfg(all(target_os = "linux", not(web_host)))]
mod app {
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::path::PathBuf;

    use libloading::Library;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{Placed, Sink};
    use crate::geom::Bounds;
    use crate::host::{Scale, Wake};
    use crate::views::{Command, Event, ViewId, Views};
    use crate::wire;

    type New = extern "C" fn() -> *mut c_void;
    type Send = unsafe extern "C" fn(*mut c_void, *const u8, usize, *const u8, usize) -> bool;
    type Run = unsafe extern "C" fn(*mut c_void, u64, Sink, *mut c_void);
    type Place = unsafe extern "C" fn(
        *mut c_void,
        bool,
        *const Placed,
        usize,
        f64,
        f64,
        Sink,
        *mut c_void,
    ) -> bool;
    type Free = unsafe extern "C" fn(*mut c_void);
    type Wait = extern "C" fn(i32, i64) -> u8;

    thread_local! {
        /// Of the loaded library.
        static WAIT: std::cell::Cell<Option<Wait>> = const { std::cell::Cell::new(None) };
        /// Of the app.
        static WAKE: std::cell::RefCell<Option<Wake>> = const { std::cell::RefCell::new(None) };
    }

    pub(crate) fn wait(fd: i32, until: Option<std::time::Instant>) -> bool {
        let Some(wait) = WAIT.get() else { return false };
        // Rounded up, or the last part of a millisecond is spent in many short waits.
        let left = |at: std::time::Instant| {
            let left = at.saturating_duration_since(std::time::Instant::now());
            i64::try_from(left.as_micros().div_ceil(1000)).unwrap_or(i64::MAX)
        };
        let ended = wait(fd, until.map_or(-1, left));
        if ended & super::CALL != 0 {
            WAKE.with_borrow(|wake| wake.as_ref().map(|wake| wake()));
        }
        ended & super::WAITED != 0
    }

    /// Beside the installed app's other parts, by full path: the system's folders are not searched.
    fn path() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let lib = exe.parent()?.join("resources/liblucid_webview.so");
        lib.is_file().then_some(lib)
    }

    pub(crate) fn exists() -> bool {
        path().is_some()
    }

    /// The loaded library. It is never unloaded: GTK cannot be.
    struct Web {
        side: *mut c_void,
        send: Send,
        run: Run,
        place: Place,
        free: Free,
    }

    impl Web {
        fn load(path: PathBuf) -> Result<Self, String> {
            // SAFETY: our own library from the app's own folder; loading it runs only the loaders of WebKitGTK and GTK.
            let lib = unsafe { Library::new(path) }.map_err(|e| missing(&e.to_string()))?;
            let lib: &'static Library = Box::leak(Box::new(lib));
            let gone = |e: libloading::Error| format!("the web view library does not fit: {e}");
            // SAFETY: the types are those `plugin` declares; app and library come out of one build.
            let new = unsafe { lib.get::<New>(b"lucid_web_new") }.map_err(gone)?;
            // SAFETY: as above.
            let send = unsafe { lib.get::<Send>(b"lucid_web_command") }.map_err(gone)?;
            // SAFETY: as above.
            let run = unsafe { lib.get::<Run>(b"lucid_web_run") }.map_err(gone)?;
            // SAFETY: as above.
            let place = unsafe { lib.get::<Place>(b"lucid_web_place") }.map_err(gone)?;
            // SAFETY: as above.
            let free = unsafe { lib.get::<Free>(b"lucid_web_free") }.map_err(gone)?;
            // SAFETY: as above.
            let wait = unsafe { lib.get::<Wait>(b"lucid_web_wait") }.map_err(gone)?;
            WAIT.set(Some(*wait));
            let side = new();
            if side.is_null() {
                return Err("the web view library has no web view".to_owned());
            }
            Ok(Self {
                side,
                send: *send,
                run: *run,
                place: *place,
                free: *free,
            })
        }
    }

    impl Drop for Web {
        fn drop(&mut self) {
            // SAFETY: from `lucid_web_new`, and not used after this.
            unsafe { (self.free)(self.side) };
        }
    }

    /// What a user can do about a library that does not load.
    fn missing(why: &str) -> String {
        if !why.contains("cannot open shared object file") {
            return format!("the system's web view could not be loaded: {why}");
        }
        let lib = why.split(':').next().unwrap_or(why);
        format!(
            "Showing web pages needs WebKitGTK 4.1, and {lib} is not installed. Install libwebkit2gtk-4.1-0 (Debian, Ubuntu), webkit2gtk4.1 (Fedora) or webkit2gtk-4.1 (Arch), then open the page again."
        )
    }

    /// The app's side of the web view: the library is loaded for the first page.
    pub(crate) struct Host {
        views: Views,
        wake: Wake,
        path: PathBuf,
        web: Option<Web>,
        open: BTreeSet<ViewId>,
        needs_frames: bool,
    }

    /// Takes an event of the library's.
    ///
    /// # Safety
    /// `ctx` is a live `Vec<(ViewId, Event)>`, the other pointers have their lengths.
    unsafe extern "C" fn take(
        ctx: *mut c_void,
        head: *const u8,
        head_len: usize,
        body: *const u8,
        body_len: usize,
    ) {
        let bytes = |at: *const u8, len: usize| {
            if len == 0 {
                return &[][..];
            }
            // SAFETY: by contract.
            unsafe { std::slice::from_raw_parts(at, len) }
        };
        // SAFETY: by contract; nothing else holds the list during the call.
        let list = unsafe { &mut *ctx.cast::<Vec<(ViewId, Event)>>() };
        list.extend(wire::event_in(bytes(head, head_len), bytes(body, body_len)));
    }

    impl Host {
        pub(crate) fn new(views: Views, wake: Wake) -> Option<Self> {
            Some(Self {
                views,
                wake,
                path: path()?,
                web: None,
                open: BTreeSet::new(),
                needs_frames: false,
            })
        }

        pub(crate) fn run<W: HasWindowHandle>(&mut self, window: &W) {
            let mut events: Vec<(ViewId, Event)> = Vec::new();
            // A closed page ends in the next `run`, also when it was the last one.
            let mut told = false;
            for command in self.views.take_commands() {
                match &command {
                    Command::Load(id, _) => {
                        if self.web.is_none() {
                            match Web::load(self.path.clone()) {
                                Ok(web) => {
                                    self.web = Some(web);
                                    WAKE.set(Some(std::sync::Arc::clone(&self.wake)));
                                }
                                Err(why) => {
                                    events.push((*id, Event::Failed(why)));
                                    continue;
                                }
                            }
                        }
                        self.open.insert(*id);
                    }
                    Command::Close(id) => {
                        self.open.remove(id);
                    }
                    _ => {}
                }
                if let Some(web) = &self.web {
                    told = true;
                    let (head, body) = wire::command_out(command);
                    // SAFETY: `side` is live, and the bytes are valid during the call.
                    unsafe {
                        (web.send)(
                            web.side,
                            head.as_ptr(),
                            head.len(),
                            body.as_ptr(),
                            body.len(),
                        )
                    };
                }
            }
            if let Some(web) = self.web.as_ref().filter(|_| told || self.needs_frames()) {
                match window.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Xlib(x)) => {
                        // SAFETY: `side` is live, the window is open, and `take` gets the list it expects.
                        unsafe {
                            (web.run)(web.side, x.window, take, (&raw mut events).cast());
                        }
                    }
                    _ => events.extend(self.open.iter().map(|id| {
                        let why = "Showing web pages needs an X11 window (on Wayland, XWayland).";
                        (*id, Event::Failed(why.to_owned()))
                    })),
                }
            }
            self.deliver(events);
        }

        pub(crate) fn place(&mut self, place: impl Fn(ViewId) -> Option<Bounds>, scale: Scale) {
            let shown = self.views.take_shown();
            let Some(web) = self.web.as_ref().filter(|_| self.needs_frames()) else {
                return;
            };
            let places: Vec<Placed> = self
                .open
                .iter()
                .filter_map(|id| {
                    let Bounds { x, y, w, h } = place(*id)?;
                    Some(Placed {
                        id: id.number(),
                        x,
                        y,
                        w,
                        h,
                    })
                })
                .collect();
            let mut events: Vec<(ViewId, Event)> = Vec::new();
            // SAFETY: `side` is live, the places are valid during the call, and `take` gets the list it expects.
            self.needs_frames = unsafe {
                (web.place)(
                    web.side,
                    shown,
                    places.as_ptr(),
                    places.len(),
                    scale.pixels_per_point,
                    scale.native_pixels_per_point,
                    take,
                    (&raw mut events).cast(),
                )
            };
            self.deliver(events);
        }

        pub(crate) fn needs_frames(&self) -> bool {
            self.needs_frames || !self.open.is_empty()
        }

        fn deliver(&mut self, events: Vec<(ViewId, Event)>) {
            if events.is_empty() {
                return;
            }
            for (id, event) in events {
                if matches!(event, Event::Closed) {
                    self.open.remove(&id);
                }
                self.views.push(id, event);
            }
            (self.wake)();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_missing_webkitgtk_is_named_with_its_packages() {
            let e =
                "libwebkit2gtk-4.1.so.0: cannot open shared object file: No such file or directory";
            let why = missing(e);
            for part in [
                "WebKitGTK 4.1",
                "libwebkit2gtk-4.1.so.0",
                "Debian",
                "Fedora",
                "Arch",
            ] {
                assert!(why.contains(part), "{why}");
            }
            assert!(missing("undefined symbol: x").contains("undefined symbol: x"));
        }

        #[test]
        fn a_page_that_cannot_open_says_so_and_the_next_one_tries_again() {
            struct Never;
            impl HasWindowHandle for Never {
                fn window_handle(
                    &self,
                ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError>
                {
                    Err(raw_window_handle::HandleError::Unavailable)
                }
            }
            let views = Views::default();
            let mut host = Host {
                views: views.clone(),
                wake: std::sync::Arc::new(|| ()),
                path: "/nowhere/liblucid_webview.so".into(),
                web: None,
                open: BTreeSet::new(),
                needs_frames: false,
            };
            for _ in 0..2 {
                let source = crate::views::Source::Remote {
                    url: "https://x".into(),
                    sandbox: "",
                };
                let view = views.open(source);
                host.run(&Never);
                assert!(matches!(&view.events()[..], [Event::Failed(_)]));
                assert!(!host.needs_frames());
            }
        }
    }
}
