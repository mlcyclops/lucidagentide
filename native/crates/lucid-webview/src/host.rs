// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Puts the pages of [`Views`] into the app's window as native child views (ADR-R002).
//!
//! Every view holds one page of ours, `frame.html`, with the content in a sandboxed `iframe` inside
//! it, as the Electron app has it. The browser engine itself then gives the content an origin of its
//! own and keeps it from navigating anything but its frame; [`crate::nav::NavGate`] and the frame's
//! `frame-src` hold that frame to what the app loaded.

use std::sync::Arc;

use raw_window_handle::HasWindowHandle;

use crate::geom::Bounds;
use crate::views::{ViewId, Views};

/// Asks the app for another frame.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// How UI points become the web view's own pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// Physical pixels in one UI point.
    pub pixels_per_point: f64,
    /// Physical pixels in one point of the window system.
    pub native_pixels_per_point: f64,
}

/// Call first in `main`, before any thread or window: a view cannot be placed in a Wayland window, so
/// where `XWayland` is there the whole app uses it.
pub fn prepare() {
    #[cfg(target_os = "linux")]
    let pages = cfg!(web_host) || on_demand();
    #[cfg(target_os = "linux")]
    if pages && std::env::var_os("DISPLAY").is_some() {
        for name in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
            // SAFETY: the caller has started no thread yet, so nothing reads the environment meanwhile.
            unsafe { std::env::remove_var(name) };
        }
    }
}

/// Whether a library beside the app brings the web view ([`crate::library`]).
#[cfg(target_os = "linux")]
fn on_demand() -> bool {
    #[cfg(web_host)]
    return false;
    #[cfg(not(web_host))]
    crate::library::exists()
}

/// Linux: gives GTK its turns until `fd` has something to read or it is `until`, and returns `false` at once when GTK has
/// no work: then the caller waits by itself. GTK has no loop of its own in this process, and a page whose frames wait
/// for the window's next one loses a third of them.
#[cfg(target_os = "linux")]
pub fn wait(fd: std::os::fd::RawFd, until: Option<std::time::Instant>) -> bool {
    #[cfg(web_host)]
    return native::wait(fd, until);
    #[cfg(not(web_host))]
    crate::library::wait(fd, until)
}

/// In the web view library: the wake of its views, and what it left for the app.
#[cfg(all(target_os = "linux", web_host))]
pub(crate) use native::{ask_for_call, call_asked};

/// The native views of one window.
pub struct Host {
    #[cfg(web_host)]
    inner: native::Native,
    #[cfg(all(target_os = "linux", not(web_host)))]
    inner: crate::library::Host,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host").finish_non_exhaustive()
    }
}

#[cfg(web_host)]
impl Host {
    /// A host for `views`, or `None` in a build that has no system web view. Starts nothing.
    #[must_use]
    pub fn new(views: Views, wake: Wake) -> Option<Self> {
        Some(Self {
            inner: native::Native::new(views, wake),
        })
    }

    /// Does what the panels asked for. Call it once a frame with the window.
    pub fn run<W: HasWindowHandle>(&mut self, window: &W) {
        self.inner.run(window);
    }

    /// Moves the views to where `place` has them this frame. One without a place is hidden, and all
    /// are closed when no panel was drawn.
    pub fn place(&mut self, place: impl Fn(ViewId) -> Option<Bounds>, scale: Scale) {
        self.inner.place(place, scale);
    }

    /// Whether GTK has work. A program that does not call `wait` (Linux) has to draw frames for it then.
    pub fn needs_frames(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.inner.turns();
        #[cfg(not(target_os = "linux"))]
        false
    }
}

/// Without `web_host` a Linux app may have the web view as a library that loads with the first page.
#[cfg(all(target_os = "linux", not(web_host)))]
impl Host {
    /// A host for `views`, or `None` in an app without the library. Starts nothing.
    #[must_use]
    pub fn new(views: Views, wake: Wake) -> Option<Self> {
        crate::library::Host::new(views, wake).map(|inner| Self { inner })
    }

    /// Does what the panels asked for. Call it once a frame with the window.
    pub fn run<W: HasWindowHandle>(&mut self, window: &W) {
        self.inner.run(window);
    }

    /// Moves the views to where `place` has them this frame. One without a place is hidden, and all
    /// are closed when no panel was drawn.
    pub fn place(&mut self, place: impl Fn(ViewId) -> Option<Bounds>, scale: Scale) {
        self.inner.place(place, scale);
    }

    /// Whether GTK, which has no loop of its own in this process, needs the app's frames.
    pub fn needs_frames(&self) -> bool {
        self.inner.needs_frames()
    }
}

#[cfg(not(any(web_host, target_os = "linux")))]
impl Host {
    /// A host for `views`, or `None` in a build that has no system web view, as this one.
    #[must_use]
    pub fn new(_views: Views, _wake: Wake) -> Option<Self> {
        None
    }

    /// Does nothing here.
    pub fn run<W: HasWindowHandle>(&mut self, _window: &W) {}

    /// Does nothing here.
    pub fn place(&mut self, _place: impl Fn(ViewId) -> Option<Bounds>, _scale: Scale) {}

    /// Never here.
    pub fn needs_frames(&self) -> bool {
        false
    }
}

#[cfg(web_host)]
#[path = "host/agent.rs"]
mod agent;
#[cfg(all(windows, web_host))]
#[path = "host/frames_windows.rs"]
mod frames_windows;
// Windows gives input at once. The tests run everywhere.
#[cfg(any(test, target_os = "macos", all(target_os = "linux", web_host)))]
#[path = "host/in_turn.rs"]
mod in_turn;
#[cfg(all(target_os = "linux", web_host))]
#[path = "host/keyboard_x11.rs"]
mod keyboard_x11;
#[cfg(web_host)]
#[path = "host/no_menu.rs"]
mod no_menu;
#[cfg(web_host)]
#[cfg_attr(target_os = "linux", path = "host/agent_linux.rs")]
#[cfg_attr(windows, path = "host/agent_windows.rs")]
#[cfg_attr(target_os = "macos", path = "host/agent_macos.rs")]
mod system;

#[cfg(web_host)]
mod native {
    use std::borrow::Cow;
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, PoisonError};

    use raw_window_handle::HasWindowHandle;
    use serde_json::{Value, json};
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::http::{Response, header};
    use wry::{
        NewWindowResponse, PageLoadEvent, PermissionKind, PermissionResponse, WebContext, WebView,
        WebViewBuilder,
    };

    use super::agent::Agent;
    use super::{Scale, Wake};
    use crate::geom::Bounds;
    use crate::message;
    use crate::nav::{NavDecision, NavGate};
    use crate::policy::{self, ORIGIN, SCHEME};
    use crate::views::{Command, Event, Source, ViewId, Views};
    use crate::window::{self, OldWindow, Said, WindowGate};

    /// The largest message a page may send.
    const MESSAGE_MAX: usize = 32 * 1024 * 1024;

    /// Where a view waits for its place. It is not hidden: one that starts hidden stays black in `WebKitGTK`.
    const OUT_OF_SIGHT: wry::Rect = wry::Rect {
        position: wry::dpi::Position::Physical(PhysicalPosition::new(-1, -1)),
        size: wry::dpi::Size::Physical(PhysicalSize::new(1, 1)),
    };

    /// The document the scheme serves now, under its path.
    type Served = Arc<Mutex<Option<(String, &'static str, Vec<u8>)>>>;

    fn lock(served: &Served) -> std::sync::MutexGuard<'_, Option<(String, &'static str, Vec<u8>)>> {
        served.lock().unwrap_or_else(PoisonError::into_inner)
    }

    struct Open {
        /// First, so it goes before the view it speaks of.
        #[cfg(target_os = "linux")]
        keyboard: Option<Rc<super::keyboard_x11::Keyboard>>,
        web: WebView,
        gate: Rc<NavGate>,
        /// The old window this view is, and the text zoom it asked for.
        old: Option<(OldWindow, Rc<Cell<f64>>)>,
        served: Served,
        /// Our own page runs, so calls reach it.
        ready: Rc<Cell<bool>>,
        /// Calls for our own page once it runs, and the address each one makes the frame load.
        waiting: Vec<(Option<String>, String)>,
        /// The calls a restarted view needs again.
        layout: Option<Value>,
        pan: Option<Value>,
        mute: Option<Value>,
        /// The `frame-src` this view was built with.
        allowed: String,
        loads: u64,
        bounds: Option<Bounds>,
        zoom: f64,
    }

    /// On X11 `wry` puts a child view into a GTK window of its own, around an X window it makes. When the view goes,
    /// it destroys the X window and only asks GTK's window to close. A window around a foreign one gets no such
    /// request, so it stays in GTK's list with nothing behind it, and the next question where it is, as the
    /// accessibility bridge asks for a screen reader, is answered with `BadWindow`, which ends the process. So the
    /// GTK window goes here, while the X window is still there.
    ///
    /// `wry` gave that window its surface without registering it, and GTK aborts when it unregisters what it never
    /// registered, so that comes first.
    #[cfg(target_os = "linux")]
    impl Drop for Open {
        fn drop(&mut self) {
            use gtk::prelude::{WidgetExt as _, WidgetExtManual as _};
            use wry::WebViewExtUnix as _;
            // It speaks of the view's window.
            self.keyboard = None;
            if let Some(window) = self.web.webview().toplevel() {
                if let Some(surface) = window.window() {
                    window.register_window(&surface);
                }
                // SAFETY: on GTK's thread. The window is `wry`'s own, around this view only; what `wry` does with
                // it and with the view afterwards is nothing once they are destroyed.
                unsafe { window.destroy() };
            }
        }
    }

    impl Open {
        fn call(&mut self, call: &Value) {
            self.send(None, call);
        }

        fn send(&mut self, loads: Option<String>, call: &Value) {
            let name = if self.old.is_some() {
                "lucidWindow"
            } else {
                "lucidView"
            };
            #[cfg(feature = "trial")]
            if let (Some(id), Some(js)) = (call["eval"]["id"].as_u64(), call["eval"]["js"].as_str())
            {
                let script = format!("lucidWindow({{ ran: [{id}, () => ({js})] }})");
                self.waiting.push((loads, script));
                return self.flush();
            }
            // JSON is a JavaScript expression, so what it holds cannot leave the call.
            self.waiting.push((loads, format!("{name}({call})")));
            self.flush();
        }

        fn flush(&mut self) {
            if self.ready.get() {
                for (loads, script) in self.waiting.drain(..) {
                    // Announced only now: the gate knows one address at a time, and before this it was our own page's.
                    if let Some(src) = loads {
                        self.gate.host_load(&src);
                    }
                    // A script that cannot run any more belongs to a page that is gone.
                    let _ = self.web.evaluate_script(&script);
                }
            }
        }

        /// Shows the view at `want`, or hides it.
        fn put(&mut self, want: Option<Bounds>) {
            if self.bounds == want {
                return;
            }
            if let Some(bounds) = want {
                let _ = self.web.set_bounds(rect(bounds));
            }
            #[cfg(not(target_os = "linux"))]
            if want.is_some() != self.bounds.is_some() {
                let _ = self.web.set_visible(want.is_some());
            }
            // On Linux a view that was unmapped stays black when mapped again (WebKitGTK in another toolkit's
            // window), so it stays mapped and goes outside the window, at its size.
            #[cfg(target_os = "linux")]
            if let (None, Some(was)) = (want, self.bounds) {
                if let Some(keyboard) = &self.keyboard {
                    keyboard.to_window();
                }
                let _ = self.web.set_bounds(rect(out_of_window(was)));
            }
            self.bounds = want;
        }

        /// Gives the keyboard back, and the text the view copied when only this thread could hand it out.
        fn blur(&self) -> Option<String> {
            #[cfg(target_os = "linux")]
            if let Some(keyboard) = &self.keyboard {
                keyboard.to_window();
                return super::keyboard_x11::copied();
            }
            let _ = self.web.focus_parent();
            None
        }

        fn load(&mut self, source: Source) {
            self.loads += 1;
            let (src, sandbox) = match source {
                Source::Document {
                    mime,
                    body,
                    sandbox,
                } => {
                    let path = format!("/{}", self.loads);
                    let src = format!("{ORIGIN}{path}");
                    *lock(&self.served) = Some((path, mime, body));
                    (src, sandbox)
                }
                Source::Remote { url, sandbox } => (url, Some(sandbox)),
                Source::Window(w) => return self.call(&json!({ "open": w.place })),
                // Not a view of this kind (`Native::load`).
                Source::Agent(_) => return,
            };
            let call = json!({ "frame": { "src": src, "sandbox": sandbox } });
            self.send(Some(src), &call);
        }
    }

    /// Tells the panel of one view something.
    #[derive(Clone)]
    pub(super) struct Say {
        views: Views,
        wake: Wake,
        id: ViewId,
    }

    impl Say {
        pub(super) fn event(&self, event: Event) {
            self.tell(event);
            self.wake();
        }

        /// Without waking the app: it hears it when it looks.
        pub(super) fn tell(&self, event: Event) {
            self.views.push(self.id, event);
        }

        pub(super) fn wake(&self) {
            (self.wake)();
        }
    }

    /// What of the old window leaves it: links, downloads, and what it may ask of the system.
    fn leaves_the_window<'a>(
        builder: WebViewBuilder<'a>,
        w: &OldWindow,
        say: Say,
    ) -> WebViewBuilder<'a> {
        let begun = Rc::new(RefCell::new(Vec::<(String, PathBuf)>::new()));
        let running = Rc::clone(&begun);
        let (engine, origin, linked) = (w.engine.clone(), w.engine.clone(), say.clone());
        builder
            .with_new_window_req_handler(move |url, _| {
                if let Some(message) = window::outside(&origin, &url) {
                    linked.event(Event::Message(message));
                }
                NewWindowResponse::Deny
            })
            .with_download_started_handler(move |url, path| {
                let home = std::env::home_dir().map(|h| h.join("Downloads"));
                let to = window::download_to(&engine, &url, path, home, Path::exists);
                let Some(to) = to else { return false };
                // No folder: the download fails, and the app hears it.
                let _ = to.parent().map(std::fs::create_dir_all);
                path.clone_from(&to);
                begun.borrow_mut().push((url, to));
                true
            })
            .with_download_completed_handler(move |url, _, ok| {
                let mut running = running.borrow_mut();
                let Some(at) = running.iter().position(|(u, _)| *u == url) else {
                    return;
                };
                let (_, path) = running.remove(at);
                say.event(Event::Message(window::downloaded(&path, ok)));
            })
            .with_permission_handler(|what| match what {
                PermissionKind::Microphone | PermissionKind::ClipboardRead => {
                    PermissionResponse::Allow
                }
                _ => PermissionResponse::Deny,
            })
    }

    /// How long GTK still gets its turns after the last view closed. The end of a view's processes is work for its
    /// loop, and it is done well before this.
    #[cfg(target_os = "linux")]
    const LAST_TURNS: std::time::Duration = std::time::Duration::from_secs(3);

    /// Until when GTK has work.
    #[cfg(target_os = "linux")]
    #[derive(Clone, Copy)]
    enum Work {
        None,
        Until(std::time::Instant),
        /// A view is open.
        Open,
    }

    #[cfg(target_os = "linux")]
    thread_local! {
        static WORK: Cell<Work> = const { Cell::new(Work::None) };
        /// In the library: a view has something to say, which the app hears only when it calls. It ends [`wait`].
        static CALL_ME: Cell<bool> = const { Cell::new(false) };
    }

    /// In the library: asks for a call of the app's.
    #[cfg(target_os = "linux")]
    pub(crate) fn ask_for_call() {
        CALL_ME.set(true);
    }

    /// In the library: whether a call was asked for since the last time.
    #[cfg(target_os = "linux")]
    pub(crate) fn call_asked() -> bool {
        CALL_ME.take()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn wait(fd: std::os::fd::RawFd, until: Option<std::time::Instant>) -> bool {
        use gtk::glib;
        let end = match WORK.get() {
            Work::Open => None,
            Work::Until(at) if at > std::time::Instant::now() => Some(at),
            Work::Until(_) | Work::None => {
                WORK.set(Work::None);
                return false;
            }
        };
        let (over, read) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let ready = (Rc::clone(&over), Rc::clone(&read));
        let input = glib_unix::unix_fd_add_local(fd, glib::IOCondition::IN, move |_, _| {
            ready.0.set(true);
            ready.1.set(true);
            glib::ControlFlow::Break
        });
        let rung = Rc::new(Cell::new(false));
        let timer = [until, end].into_iter().flatten().min().map(|at| {
            let (over, rung) = (Rc::clone(&over), Rc::clone(&rung));
            let left = at.saturating_duration_since(std::time::Instant::now());
            glib::timeout_add_local_once(left, move || {
                over.set(true);
                rung.set(true);
            })
        });
        let turns = glib::MainContext::default();
        while !over.get() && !CALL_ME.get() {
            turns.iteration(true);
        }
        // A source that fired is gone already.
        if !read.get() {
            input.remove();
        }
        if let Some(timer) = timer.filter(|_| !rung.get()) {
            timer.remove();
        }
        true
    }

    pub(super) struct Native {
        views: Views,
        wake: Wake,
        open: BTreeMap<ViewId, Open>,
        /// The agent's windows. They are no part of LUCID's, so no panel's end closes them.
        agents: BTreeMap<ViewId, Agent>,
        /// GTK gets its turns until then.
        #[cfg(target_os = "linux")]
        turns_until: Option<std::time::Instant>,
    }

    impl Native {
        pub(super) fn new(views: Views, wake: Wake) -> Self {
            Self {
                views,
                wake,
                open: BTreeMap::new(),
                agents: BTreeMap::new(),
                #[cfg(target_os = "linux")]
                turns_until: None,
            }
        }

        /// Whether GTK has work: for the open views, or for the end of the last one.
        #[cfg(target_os = "linux")]
        pub(super) fn turns(&self) -> bool {
            self.any_open() || self.turns_until.is_some()
        }

        #[cfg(target_os = "linux")]
        fn any_open(&self) -> bool {
            !self.open.is_empty() || !self.agents.is_empty()
        }

        #[cfg(target_os = "linux")]
        fn turn(&mut self) {
            if self.any_open() {
                self.turns_until = Some(std::time::Instant::now() + LAST_TURNS);
            } else if self
                .turns_until
                .is_some_and(|t| t <= std::time::Instant::now())
            {
                self.turns_until = None;
            }
            if self.turns() {
                // Bounded, so a busy page cannot hold the app's frame.
                for _ in 0..200 {
                    if !gtk::events_pending() {
                        break;
                    }
                    gtk::main_iteration_do(false);
                }
            }
        }

        pub(super) fn run<W: HasWindowHandle>(&mut self, window: &W) {
            #[cfg(target_os = "linux")]
            self.turn();
            for command in self.views.take_commands() {
                match command {
                    Command::Load(id, source) => self.load(window, id, source),
                    Command::Call(id, call) => {
                        if let Some(open) = self.open.get_mut(&id) {
                            open.call(&call);
                            if call.get("layout").is_some() {
                                open.layout = Some(call);
                            } else if call.get("pan").is_some() {
                                open.pan = Some(call);
                            } else if let Some(on) = call.get("mute").and_then(Value::as_bool) {
                                // The frame tells a page the app serves; the view itself silences
                                // every other page.
                                silence(&open.web, on);
                                open.mute = Some(call);
                            }
                        }
                    }
                    Command::Ask(id, n, what) => {
                        if let Some(agent) = self.agents.get_mut(&id) {
                            agent.ask(n, what);
                        }
                    }
                    Command::Shot(id) => self.shot(id),
                    Command::Blur(id) => {
                        if let Some(text) = self.open.get(&id).and_then(Open::blur) {
                            self.views.push(id, Event::Message(window::copied(&text)));
                            (self.wake)();
                        }
                    }
                    Command::Close(id) => {
                        self.open.remove(&id);
                        self.agents.remove(&id);
                    }
                }
            }
            self.agents.retain(|id, agent| {
                let stays = agent.turn();
                if !stays {
                    self.views.push(*id, Event::Closed);
                    (self.wake)();
                }
                stays
            });
            for open in self.open.values_mut() {
                open.flush();
            }
            #[cfg(target_os = "linux")]
            self.note_work();
        }

        #[cfg(target_os = "linux")]
        fn note_work(&self) {
            WORK.set(match self.turns_until {
                _ if self.any_open() => Work::Open,
                Some(at) => Work::Until(at),
                None => Work::None,
            });
        }

        fn load<W: HasWindowHandle>(&mut self, window: &W, id: ViewId, source: Source) {
            // Also for a view that closes again before the first turn.
            #[cfg(target_os = "linux")]
            {
                self.turns_until = Some(std::time::Instant::now() + LAST_TURNS);
            }
            if let Source::Agent(a) = &source {
                let say = Say {
                    views: self.views.clone(),
                    wake: Arc::clone(&self.wake),
                    id,
                };
                match Agent::open(a, say.clone()) {
                    Ok(agent) => drop(self.agents.insert(id, agent)),
                    Err(why) => say.event(Event::Failed(why)),
                }
                return;
            }
            if let Source::Window(w) = &source {
                let at = self.open.get_mut(&id);
                if let Some(open) =
                    at.filter(|o| o.old.as_ref().is_some_and(|(old, _)| old.same(w)))
                {
                    return open.load(source);
                }
                self.open.remove(&id);
                match self.start_window(window, id, w) {
                    Ok(open) => drop(self.open.insert(id, open)),
                    Err(why) => {
                        self.views.push(id, Event::Failed(why));
                        (self.wake)();
                    }
                }
                return;
            }
            let allowed = policy::frame_src(&source);
            let old = self.open.remove(&id);
            let mut open = match old {
                Some(open) if open.allowed == allowed => open,
                old => {
                    let (layout, pan, mute) = old.map_or((None, None, None), |mut o| {
                        (o.layout.take(), o.pan.take(), o.mute.take())
                    });
                    match self.start(window, id, allowed) {
                        Ok(mut open) => {
                            for call in [&layout, &pan, &mute].into_iter().flatten() {
                                open.call(call);
                            }
                            if let Some(on) = mute.as_ref().and_then(|m| m["mute"].as_bool()) {
                                silence(&open.web, on);
                            }
                            (open.layout, open.pan, open.mute) = (layout, pan, mute);
                            open
                        }
                        Err(why) => {
                            self.views.push(id, Event::Failed(why));
                            (self.wake)();
                            return;
                        }
                    }
                }
            };
            open.load(source);
            self.open.insert(id, open);
        }

        fn start<W: HasWindowHandle>(
            &self,
            window: &W,
            id: ViewId,
            allowed: String,
        ) -> Result<Open, String> {
            #[cfg(target_os = "linux")]
            gtk::init().map_err(|e| format!("GTK could not start: {e}"))?;
            let gate = Rc::new(NavGate::new());
            let served = Served::default();
            let ready = Rc::new(Cell::new(false));
            let own = format!("{ORIGIN}/");
            gate.host_load(&own);
            let ticket = ticket();
            #[cfg(windows)]
            let frames = Rc::clone(&gate);
            let web = {
                let (gate, served, allowed) =
                    (Rc::clone(&gate), Arc::clone(&served), allowed.clone());
                let (asked, expected) = (ticket.clone(), ticket);
                let held_to = allowed.clone();
                let told = Say {
                    views: self.views.clone(),
                    wake: Arc::clone(&self.wake),
                    id,
                };
                let (views, wake) = (self.views.clone(), Arc::clone(&self.wake));
                let (is_ready, loaded) = (Rc::clone(&ready), Rc::clone(&gate));
                super::no_menu::builder(WebViewBuilder::new())
                    .with_url(format!("{SCHEME}://localhost/"))
                    .with_incognito(true)
                    .with_focused(false)
                    .with_hotkeys_zoom(false)
                    .with_back_forward_navigation_gestures(false)
                    .with_bounds(OUT_OF_SIGHT)
                    .with_custom_protocol(SCHEME.to_owned(), move |_, request| {
                        serve(request.uri().path(), &allowed, &served, &asked)
                    })
                    .with_navigation_handler(move |to| {
                        let ok = gate.navigate(&to) == NavDecision::Allow;
                        if !ok && elsewhere(&to, &held_to) {
                            told.views.push(id, Event::Message(refused()));
                            (told.wake)();
                        }
                        ok
                    })
                    .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
                    .with_download_started_handler(|_, _| false)
                    .with_permission_handler(|_| PermissionResponse::Deny)
                    .with_on_page_load_handler(move |event, _| {
                        if matches!(event, PageLoadEvent::Started) {
                            loaded.committed();
                        }
                    })
                    .with_ipc_handler(move |request| {
                        if request.body().len() > MESSAGE_MAX {
                            // Its ticket is not read: the most a forged one does is say this.
                            views.push(id, Event::Message(too_large()));
                            return wake();
                        }
                        let Some(message) = message::ticketed(request.body(), &expected) else {
                            return;
                        };
                        match message.kind.as_str() {
                            "host-ready" => is_ready.set(true),
                            "host-loaded" => views.push(id, Event::Loaded),
                            _ => views.push(id, Event::Message(message)),
                        }
                        wake();
                    })
                    .build_as_child(window)
                    .map_err(|e| format!("the system web view could not start: {e}"))?
            };
            super::no_menu::view(&web);
            // `WebView2` tells of a frame's navigations in an event of their own.
            #[cfg(windows)]
            super::frames_windows::guard(&web, move |to| {
                frames.navigate(to) == NavDecision::Allow
            })?;
            Ok(Open {
                // Without this a click into the page keeps the keyboard there on X11.
                #[cfg(target_os = "linux")]
                keyboard: super::keyboard_x11::Keyboard::new(&web, window),
                web,
                gate,
                old: None,
                served,
                ready,
                waiting: Vec::new(),
                layout: None,
                pan: None,
                mute: None,
                allowed,
                loads: 0,
                bounds: None,
                zoom: 1.0,
            })
        }

        /// The whole old window. Its document is the engine's and may do what it may in Electron: use the microphone
        /// and the clipboard, and keep its settings from one opening to the next.
        fn start_window<W: HasWindowHandle>(
            &self,
            window: &W,
            id: ViewId,
            w: &OldWindow,
        ) -> Result<Open, String> {
            #[cfg(target_os = "linux")]
            gtk::init().map_err(|e| format!("GTK could not start: {e}"))?;
            let address = w.address();
            let gate = Rc::new(WindowGate::new(&w.engine, &address)?);
            let zoom = Rc::new(Cell::new(1.0));
            let ready = Rc::new(Cell::new(false));
            let mut store = WebContext::new(Some(w.store.clone()));
            let web = {
                let (navigations, loads, frames) =
                    (Rc::clone(&gate), Rc::clone(&gate), Rc::clone(&gate));
                let say = Say {
                    views: self.views.clone(),
                    wake: Arc::clone(&self.wake),
                    id,
                };
                let (loaded, said) = (say.clone(), say.clone());
                let (is_ready, ticket, zoomed) =
                    (Rc::clone(&ready), w.ticket.clone(), Rc::clone(&zoom));
                let builder = WebViewBuilder::new_with_web_context(&mut store);
                #[cfg(feature = "trial")]
                let builder = builder.with_initialization_script_for_main_only(
                    window::TRIAL.get().map_or("", |t| t.everywhere),
                    false,
                );
                let builder = super::no_menu::builder(builder)
                    .with_url(&address)
                    .with_devtools(false)
                    .with_clipboard(true)
                    .with_focused(false)
                    .with_hotkeys_zoom(false)
                    .with_back_forward_navigation_gestures(false)
                    .with_bounds(OUT_OF_SIGHT)
                    .with_initialization_script_for_main_only(w.script(), true)
                    .with_navigation_handler(move |to| navigations.navigate(&to))
                    .with_on_page_load_handler(move |event, _| match event {
                        PageLoadEvent::Started => loads.committed(),
                        PageLoadEvent::Finished => {
                            is_ready.set(true);
                            loaded.event(Event::Loaded);
                        }
                    })
                    .with_ipc_handler(move |request| {
                        match window::message(request.body(), &ticket) {
                            // At once: the frame's own request comes right behind this message.
                            Some(Said::Frame(url)) => frames.frame(&url),
                            Some(Said::Download(url)) => frames.download(&url),
                            Some(Said::Zoom(to)) => {
                                zoomed.set(to);
                                (said.wake)();
                            }
                            Some(Said::App(message)) => said.event(Event::Message(message)),
                            None => {}
                        }
                    });
                leaves_the_window(builder, w, say)
                    .build_as_child(window)
                    .map_err(|e| format!("the system web view could not start: {e}"))?
            };
            super::no_menu::view(&web);
            #[cfg(windows)]
            super::frames_windows::guard(&web, move |to| gate.navigate(to))?;
            Ok(Open {
                #[cfg(target_os = "linux")]
                keyboard: super::keyboard_x11::Keyboard::new(&web, window),
                web,
                gate: Rc::new(NavGate::new()),
                old: Some((w.clone(), zoom)),
                served: Served::default(),
                ready,
                waiting: Vec::new(),
                layout: None,
                pan: None,
                mute: None,
                allowed: String::new(),
                loads: 0,
                bounds: None,
                zoom: 1.0,
            })
        }

        pub(super) fn place(&mut self, place: impl Fn(ViewId) -> Option<Bounds>, scale: Scale) {
            if !self.views.take_shown() {
                for id in std::mem::take(&mut self.open).into_keys() {
                    self.views.push(id, Event::Closed);
                }
                #[cfg(target_os = "linux")]
                self.note_work();
                return;
            }
            for (id, open) in &mut self.open {
                let want = place(*id);
                if want.is_some() && (open.bounds != want || open.old.is_some()) {
                    let zoom = open.old.as_ref().map_or_else(
                        || own_zoom(&open.web, scale),
                        |(_, asked)| asked.get() * system_zoom(&open.web, scale),
                    );
                    if (zoom - open.zoom).abs() > 0.001 {
                        open.zoom = zoom;
                        let _ = open.web.zoom(zoom);
                    }
                }
                open.put(want);
            }
        }

        fn shot(&self, id: ViewId) {
            let Some(open) = self.open.get(&id) else {
                return;
            };
            let (views, wake) = (self.views.clone(), Arc::clone(&self.wake));
            photograph(
                &open.web,
                Box::new(move |png| {
                    views.push(id, Event::Shot(png));
                    wake();
                }),
            );
        }
    }

    /// Turns the sound of everything the view plays off or on.
    #[cfg(target_os = "linux")]
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that the caller has as a bool"
    )]
    fn silence(web: &WebView, on: bool) {
        use webkit2gtk::WebViewExt as _;
        use wry::WebViewExtUnix as _;
        web.webview().set_is_muted(on);
    }

    /// Turns the sound of everything the view plays off or on.
    #[cfg(windows)]
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that the caller has as a bool"
    )]
    fn silence(web: &WebView, on: bool) {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
        use windows::core::Interface as _;
        use wry::WebViewExtWindows as _;
        if let Ok(view) = web.webview().cast::<ICoreWebView2_8>() {
            // SAFETY: called on the thread that made the view.
            let _ = unsafe { view.SetIsMuted(on) };
        }
    }

    /// wry has no call for it on this system: only a page the app serves is silenced, by its own
    /// script.
    #[cfg(not(any(windows, target_os = "linux")))]
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that the caller has as a bool"
    )]
    fn silence(_web: &WebView, _on: bool) {}

    /// Unguessable for a page: the standard library seeds its hashers from the system.
    // ponytail: not a key; a random generator of the system when one is a dependency anyway.
    fn ticket() -> String {
        use std::hash::{BuildHasher as _, RandomState};
        let part = || RandomState::new().hash_one(std::time::Instant::now());
        format!("{:016x}{:016x}", part(), part())
    }

    /// A web address outside what the frame is held to (`frame_src`).
    fn elsewhere(to: &str, held_to: &str) -> bool {
        let origin = |s: &str| url::Url::parse(s).ok().map(|u| u.origin());
        (to.starts_with("http://") || to.starts_with("https://")) && origin(to) != origin(held_to)
    }

    /// What the panel hears of an address that was not opened.
    fn refused() -> message::LucidMessage {
        message::LucidMessage {
            kind: "host-refused".to_owned(),
            fields: serde_json::Map::new(),
        }
    }

    /// What the panel hears of a message that was dropped for its size.
    fn too_large() -> message::LucidMessage {
        message::LucidMessage {
            kind: "host-too-large".to_owned(),
            fields: serde_json::Map::new(),
        }
    }

    /// The same size, left of the window.
    #[cfg(target_os = "linux")]
    fn out_of_window(b: Bounds) -> Bounds {
        Bounds {
            x: i32::try_from(b.w).map_or(i32::MIN / 2, |w| -w - 1),
            ..b
        }
    }

    fn rect(b: Bounds) -> wry::Rect {
        wry::Rect {
            position: PhysicalPosition::new(b.x, b.y).into(),
            size: PhysicalSize::new(b.w, b.h).into(),
        }
    }

    /// The zoom at which one pixel of our own page is one UI point.
    #[cfg(target_os = "linux")]
    fn own_zoom(web: &WebView, scale: Scale) -> f64 {
        use gtk::prelude::WidgetExt as _;
        use wry::WebViewExtUnix as _;
        // GTK scales by whole numbers of its own.
        scale.pixels_per_point / f64::from(web.webview().scale_factor().max(1))
    }

    /// The zoom at which one pixel of our own page is one UI point.
    #[cfg(not(target_os = "linux"))]
    fn own_zoom(_web: &WebView, scale: Scale) -> f64 {
        scale.pixels_per_point / scale.native_pixels_per_point.max(0.1)
    }

    /// The zoom at which the old window is as large as in Electron, whose pixels are the system's points.
    #[cfg(target_os = "linux")]
    fn system_zoom(web: &WebView, scale: Scale) -> f64 {
        use gtk::prelude::WidgetExt as _;
        use wry::WebViewExtUnix as _;
        scale.native_pixels_per_point / f64::from(web.webview().scale_factor().max(1))
    }

    /// As the system does it.
    #[cfg(not(target_os = "linux"))]
    fn system_zoom(_web: &WebView, _scale: Scale) -> f64 {
        1.0
    }

    /// Answers the view's own scheme: our page at `/`, else the document shown now.
    fn serve(
        path: &str,
        allowed: &str,
        served: &Served,
        ticket: &str,
    ) -> Response<Cow<'static, [u8]>> {
        let answer = |status, mime, csp: &str, body| {
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, mime)
                .header(header::CONTENT_SECURITY_POLICY, csp)
                .header(header::CACHE_CONTROL, "no-store")
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .body(body)
                .unwrap_or_default()
        };
        if path == "/" {
            let page = Cow::Owned(policy::frame_page(ticket).into_bytes());
            return answer(
                200,
                "text/html; charset=utf-8",
                &policy::own_csp(allowed),
                page,
            );
        }
        match &*lock(served) {
            Some((at, mime, body)) if at == path => answer(
                200,
                mime,
                policy::content_csp(mime),
                Cow::Owned(body.clone()),
            ),
            _ => answer(404, "text/plain", "default-src 'none'", Cow::Borrowed(b"")),
        }
    }

    type Done = Box<dyn FnOnce(Result<Vec<u8>, String>)>;

    #[cfg(target_os = "linux")]
    fn photograph(web: &WebView, done: Done) {
        use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt as _};
        use wry::WebViewExtUnix as _;
        web.webview().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&gtk::gio::Cancellable>,
            move |surface| done(surface.map_err(|e| e.to_string()).and_then(encode)),
        );
    }

    /// A cairo picture as PNG.
    #[cfg(target_os = "linux")]
    pub(super) fn encode(surface: gtk::cairo::Surface) -> Result<Vec<u8>, String> {
        use gtk::cairo::{Format, ImageSurface};
        let mut image = ImageSurface::try_from(surface).map_err(|_| "no picture".to_owned())?;
        if !matches!(image.format(), Format::ARgb32 | Format::Rgb24) {
            return Err("an unknown picture format".to_owned());
        }
        let size = |n: i32| u32::try_from(n).ok().filter(|n| *n > 0);
        let (Some(w), Some(h), Ok(stride)) = (
            size(image.width()),
            size(image.height()),
            usize::try_from(image.stride()),
        ) else {
            return Err("an empty picture".to_owned());
        };
        let data = image.data().map_err(|e| e.to_string())?;
        let mut rgb = Vec::new();
        for row in data.chunks_exact(stride) {
            // Native-endian `0xAARRGGBB`; a page is opaque, so the alpha says nothing.
            for px in row
                .as_chunks::<4>()
                .0
                .iter()
                .take(w.try_into().unwrap_or(0))
            {
                rgb.extend_from_slice(&u32::from_ne_bytes(*px).to_be_bytes()[1..]);
            }
        }
        let mut out = Vec::new();
        let mut png = png::Encoder::new(&mut out, w, h);
        png.set_color(png::ColorType::Rgb);
        png.set_compression(png::Compression::Fast);
        png.write_header()
            .and_then(|mut p| p.write_image_data(&rgb))
            .map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// wry has no call for it on this system, and the panel says so.
    #[cfg(not(target_os = "linux"))]
    fn photograph(_web: &WebView, done: Done) {
        done(Err(
            "this system's web view cannot be photographed yet".to_owned()
        ));
    }
}
