// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's window on Linux: a GTK window with a `WebKitGTK` view. Input is given to GTK as events, so the page sees
//! what it would see of the user's own.

use std::rc::Rc;
use std::time::Instant;

use gtk::glib::translate::{ToGlibPtr as _, ToGlibPtrMut as _, from_glib_full};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use javascriptcore::ValueExt as _;
use serde_json::{Value, json};
use webkit2gtk::{
    CookieManagerExt as _, CookiePersistentStorage, DownloadExt as _, FileChooserRequestExt as _,
    ResponsePolicyDecision, ResponsePolicyDecisionExt as _, SettingsExt as _, URIResponseExt as _,
    UserContentInjectedFrames, UserContentManagerExt as _, UserScript, UserScriptInjectionTime,
    WebContext, WebContextExt as _, WebViewExt as _, WebsiteDataManager,
    WebsiteDataManagerExt as _, ffi,
};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix as _, WebViewExtUnix as _};

use super::agent::{Answer, Told};
use super::in_turn::Turns;
use crate::agent::{AgentWindow, Modifier, Mouse, WINDOW_SIZE, WINDOW_TITLE, port_rule};

/// The script world the page cannot reach (`BROWSER_POLICY_WORLD` in the old app).
const WORLD: &str = "lucid-agent";
/// `WEBKIT_NETWORK_ERROR_CANCELLED`: the page went on to another address.
const CANCELLED: i32 = 302;
/// `WEBKIT_POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE`: stopped by us, or it turned out to be a download.
const INTERRUPTED: i32 = 102;

/// The longest text that is typed key by key.
const KEYS_MOST: usize = 32;

#[expect(clippy::struct_field_names, reason = "it is the window of the view")]
pub(super) struct Window {
    /// First, so the view goes before the window it is in.
    web: WebView,
    window: gtk::Window,
    /// Input waits here until the page has had what came before it.
    turns: Rc<Turns>,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.turns.forget();
        // SAFETY: the window is ours, and nothing uses it after this.
        unsafe { self.window.destroy() };
    }
}

impl Window {
    pub(super) fn open(
        a: &AgentWindow,
        rules: WebViewBuilder<'_>,
        told: &Rc<Told>,
    ) -> Result<Self, String> {
        let context = context(&a.store)?;
        // wry has no call for a context of ours, but takes a view to stand beside: it then uses that one's.
        let beside = webkit2gtk::WebView::builder().web_context(&context).build();
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title(WINDOW_TITLE);
        window.set_icon_name(Some("web-browser"));
        window.set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1);
        let web = rules
            .with_incognito(true)
            .with_related_view(beside)
            .build_gtk(&window)
            .map_err(|e| format!("the system web view could not start: {e}"))?;
        super::no_menu::view(&web);
        let view = web.webview();
        if view.context().as_ref() != Some(&context) {
            return Err("the web view did not take its sandbox".to_owned());
        }
        // `WebKit` forgets a named script world with the last thing that is in it, and our scripts keep what they know of
        // the page there between two calls. An empty script stays in it as long as the view.
        if let Some(manager) = view.user_content_manager() {
            manager.add_script(&UserScript::for_world(
                "0",
                UserContentInjectedFrames::TopFrame,
                UserScriptInjectionTime::Start,
                WORLD,
                &[],
                &[],
            ));
        }
        if let Some(settings) = webkit2gtk::WebViewExt::settings(&view) {
            // A page over the whole screen could look like anything.
            settings.set_enable_fullscreen(false);
        }
        let closing = Rc::clone(told);
        window.connect_delete_event(move |window, _| {
            // Gone at once; the web view goes with the next turn.
            window.hide();
            closing.closed();
            glib::Propagation::Stop
        });
        // The page's `window.close()`. wry destroys the view then, before any `close` handler of ours is asked.
        let closing = Rc::clone(told);
        view.connect_destroy(move |_| closing.closed());
        // The system's own menu, which no picture shows. The page's own still opens.
        view.connect_context_menu(|_, _, _, _| true);
        // The system's own dialogs are outside the page: no picture shows them, and keys meant for the page would go
        // there.
        let chooses = Rc::clone(told);
        view.connect_run_file_chooser(move |_, request| {
            request.cancel();
            chooses.not_opened("a file chooser".to_owned());
            true
        });
        let prints = Rc::clone(told);
        view.connect_print(move |_, _| {
            prints.not_opened("the print dialog".to_owned());
            true
        });
        view.connect_authenticate(|_, request| {
            // On without a name and password: the server's own page for that comes. `cancel` would end the load.
            // SAFETY: the request is alive for the call, and null is no credential.
            unsafe {
                ffi::webkit_authentication_request_authenticate(
                    request.to_glib_none().0,
                    std::ptr::null_mut(),
                );
            }
            true
        });
        let starting = Rc::clone(told);
        view.connect_load_changed(move |_, event| {
            if event == webkit2gtk::LoadEvent::Started {
                starting.started();
            }
        });
        let answering = Rc::clone(told);
        view.connect_decide_policy(move |_, decision, _| {
            if let Some(response) = decision.dynamic_cast_ref::<ResponsePolicyDecision>()
                && (!response.is_mime_type_supported()
                    || response
                        .response()
                        .is_some_and(|r| r.suggested_filename().is_some()))
            {
                answering.downloads();
            }
            false
        });
        let failing = Rc::clone(told);
        view.connect_load_failed(move |_, _, _, error| {
            let kind = error.domain().as_str();
            let interrupted = error.code() == INTERRUPTED && kind == "WebKitPolicyError";
            if error.code() == CANCELLED && kind == "WebKitNetworkError"
                || interrupted && failing.may_be_replaced()
            {
                failing.went_on();
            } else if interrupted {
                failing.failed("it is a download, and the agent browser saves no files");
            } else {
                failing.failed(error.message());
            }
            false
        });
        let ended = Rc::clone(told);
        view.connect_web_process_terminated(move |_, _| ended.crashed());
        window.show_all();
        window.present();
        view.grab_focus();
        let turns = Rc::default();
        Ok(Self { web, window, turns })
    }

    /// Keeps every request of the pages from the engine's port.
    pub(super) fn keep_from(&self, a: &AgentWindow, done: Answer) {
        let folder = a.store.join("filters");
        let Some(manager) = self.web.webview().user_content_manager() else {
            return done(Err("the view has no content rules".to_owned()));
        };
        let rule = glib::Bytes::from_owned(port_rule(a.engine_port).into_bytes());
        let ctx = Box::into_raw(Box::new((manager, done)));
        // SAFETY: the string lives during the call.
        let store = unsafe {
            ffi::webkit_user_content_filter_store_new(
                folder.to_string_lossy().as_ref().to_glib_none().0,
            )
        };
        // SAFETY: the store is ours, the strings live during the call, and `ruled` takes `ctx` back once.
        unsafe {
            ffi::webkit_user_content_filter_store_save(
                store,
                c"lucid-engine".as_ptr(),
                rule.to_glib_none().0,
                std::ptr::null_mut(),
                Some(ruled),
                ctx.cast(),
            );
        }
        // SAFETY: our own reference; the call holds one until it is over.
        unsafe { glib::gobject_ffi::g_object_unref(store.cast()) };
    }

    pub(super) fn turn(&self, _: &Told) {
        self.turns.look(Instant::now());
    }

    pub(super) fn set_title(&self, title: &str) {
        if self.window.title().is_none_or(|t| t != title) {
            self.window.set_title(title);
        }
    }

    pub(super) fn load(&self, url: &str) {
        self.web.webview().load_uri(url);
    }

    /// The address of the page that is there. During a load the view already has the next one's.
    pub(super) fn address(&self) -> Option<String> {
        let view = self.web.webview();
        view.uri().filter(|_| !view.is_loading()).map(Into::into)
    }

    pub(super) fn size(&self) -> (f64, f64) {
        let view = self.web.webview();
        (
            view.allocated_width().into(),
            view.allocated_height().into(),
        )
    }

    pub(super) fn mouse(&self, mouse: Mouse, x: f64, y: f64, done: Answer) {
        self.input(done, move |view| {
            point(view, mouse, x, y).map(|()| (1, Value::Null))
        });
    }

    /// Does `input` after all input before it, and answers when the page has had it. `input` gives the number of events
    /// it gave the view, and the answer.
    ///
    /// `WebKit` keeps the mouse's events in one line and the keys' in another, each sent on as the page answers the one
    /// before. Keys that follow a click at once reach the page before it, and go to what had the focus until then.
    fn input(
        &self,
        done: Answer,
        input: impl FnOnce(&webkit2gtk::WebView) -> Result<(usize, Value), String> + 'static,
    ) {
        let view = self.web.webview();
        let turns = Rc::clone(&self.turns);
        self.turns
            .in_turn(move |go| match go.and_then(|()| input(&view)) {
                Ok((events, answer)) => {
                    // A page that gives no answer has had its time: the input is given all the same.
                    let then = turns.ask(move |_| done(Ok(answer)));
                    settle(&view, events, then);
                }
                Err(why) => done(Err(why)),
            });
    }

    pub(super) fn key(&self, key: &str, held: &[Modifier], done: Answer) {
        let value = key_value(key).ok_or_else(|| format!("no key {key}"));
        let held = held.to_vec();
        self.input(done, move |view| {
            press(view, value?, &held).map(|()| (2, Value::Null))
        });
    }

    pub(super) fn text(&self, text: &str, done: Answer) {
        let text = text.to_owned();
        self.input(done, move |view| {
            // `WebKit` takes the next key only when the page has answered the last one, and between two of LUCID's
            // frames there is time for one or two. A long text goes in as one; the lines at its end stay Enter, which
            // sends a form.
            let body = text.trim_end_matches(['\n', '\r']);
            let long = body.chars().count() > if body.contains('\n') { 200 } else { KEYS_MOST };
            let keys = if long {
                view.execute_editing_command_with_argument("InsertText", body);
                text.strip_prefix(body).unwrap_or_default()
            } else {
                &text
            };
            // SAFETY: a plain lookup.
            let value = |c: char| unsafe { gdk::ffi::gdk_unicode_to_keyval(c.into()) };
            keys.chars().try_for_each(|c| {
                let value = if matches!(c, '\n' | '\r') {
                    key_value("Return").unwrap_or_default()
                } else {
                    value(c)
                };
                press(view, value, &[])
            })?;
            let typed = keys.chars().count();
            Ok((2 * typed + usize::from(long), typed.into()))
        });
    }

    pub(super) fn fill(&self, text: &str, done: Answer) {
        let text = text.to_owned();
        self.input(done, move |view| {
            view.execute_editing_command("SelectAll");
            view.execute_editing_command_with_argument("InsertText", &text);
            Ok((1, Value::Null))
        });
    }

    pub(super) fn script(&self, js: &str, done: Answer) {
        let body = format!("return JSON.stringify(await ({js})) ?? null;");
        self.web.webview().call_async_javascript_function(
            &body,
            None,
            Some(WORLD),
            None,
            None::<&gio::Cancellable>,
            move |result| {
                done(match result {
                    Ok(v) if v.is_string() => {
                        lucid_base::json::parse(v.to_str().as_str()).map_err(|e| e.to_string())
                    }
                    Ok(_) => Ok(Value::Null),
                    Err(e) => Err(e.message().to_owned()),
                });
            },
        );
    }

    pub(super) fn shot(&self, widest: u32, done: Answer) {
        use webkit2gtk::{SnapshotOptions, SnapshotRegion};
        self.web.webview().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&gio::Cancellable>,
            move |surface| {
                let shot = surface
                    .map_err(|e| e.message().to_owned())
                    .and_then(|s| shrink(s, widest))
                    .and_then(|(s, width)| {
                        let png = super::native::encode(s)?;
                        Ok(json!({ "png": glib::base64_encode(&png).as_str(), "width": width }))
                    });
                done(shot);
            },
        );
    }
}

fn point(view: &webkit2gtk::WebView, mouse: Mouse, x: f64, y: f64) -> Result<(), String> {
    let Some(at) = view.window() else {
        return Err("the window is not shown".to_owned());
    };
    view.grab_focus();
    let (_, left, top) = at.origin();
    let (kind, button, held) = match mouse {
        Mouse::Move => (gdk::EventType::MotionNotify, 0, false),
        Mouse::Drag => (gdk::EventType::MotionNotify, 0, true),
        Mouse::LeftDown => (gdk::EventType::ButtonPress, 1, false),
        Mouse::LeftUp => (gdk::EventType::ButtonRelease, 1, true),
        Mouse::RightDown => (gdk::EventType::ButtonPress, 3, false),
        Mouse::RightUp => (gdk::EventType::ButtonRelease, 3, false),
    };
    let state = match (held, mouse) {
        (true, _) => gdk::ffi::GDK_BUTTON1_MASK,
        (_, Mouse::RightUp) => gdk::ffi::GDK_BUTTON3_MASK,
        _ => 0,
    };
    let mut event = gdk::Event::new(kind);
    let raw: *mut gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
    let root = (x + f64::from(left), y + f64::from(top));
    // The event gives its reference to the window back when it is freed.
    let window: *mut gdk::ffi::GdkWindow = at.to_glib_full();
    if kind == gdk::EventType::MotionNotify {
        // SAFETY: a motion event was made, and it has the layout of one.
        let e = unsafe { &mut *raw.cast::<gdk::ffi::GdkEventMotion>() };
        (e.window, e.time, e.state) = (window, now(), state);
        (e.x, e.y, (e.x_root, e.y_root)) = (x, y, root);
    } else {
        // SAFETY: a button event was made, and it has the layout of one.
        let e = unsafe { &mut *raw.cast::<gdk::ffi::GdkEventButton>() };
        (e.window, e.time, e.state) = (window, now(), state);
        (e.button, e.x, e.y, (e.x_root, e.y_root)) = (button, x, y, root);
    }
    send(view, event, Seat::Pointer);
    Ok(())
}

fn press(view: &webkit2gtk::WebView, value: u32, held: &[Modifier]) -> Result<(), String> {
    let Some(at) = view.window() else {
        return Err("the window is not shown".to_owned());
    };
    view.grab_focus();
    let mut state = held.iter().fold(0, |s, m| {
        s | match m {
            Modifier::Control => gdk::ffi::GDK_CONTROL_MASK,
            Modifier::Alt => gdk::ffi::GDK_MOD1_MASK,
            Modifier::Shift => gdk::ffi::GDK_SHIFT_MASK,
            Modifier::Meta => gdk::ffi::GDK_META_MASK | gdk::ffi::GDK_SUPER_MASK,
        }
    });
    // The key that has this character. One that no key has (an emoji) is typed all the same.
    let on = gdk::Keymap::for_display(&view.display())
        .and_then(|map| map.entries_for_keyval(value).into_iter().next());
    if on.as_ref().is_some_and(|k| k.level() == 1) {
        state |= gdk::ffi::GDK_SHIFT_MASK;
    }
    for kind in [gdk::EventType::KeyPress, gdk::EventType::KeyRelease] {
        let mut event = gdk::Event::new(kind);
        let raw: *mut gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
        // SAFETY: a key event was made, and it has the layout of one.
        let e = unsafe { &mut *raw.cast::<gdk::ffi::GdkEventKey>() };
        // As in `mouse`.
        (e.window, e.time, e.state) = (at.to_glib_full(), now(), state);
        e.keyval = value;
        if let Some(k) = &on {
            e.hardware_keycode = u16::try_from(k.keycode()).unwrap_or(0);
            e.group = u8::try_from(k.group()).unwrap_or(0);
        }
        send(view, event, Seat::Keyboard);
    }
    Ok(())
}

/// Calls `then` when the page has had `events` events. Each answer of a script of ours comes after what `WebKit` had sent
/// to the page before it, so each round trip takes a line of events one further.
fn settle(view: &webkit2gtk::WebView, events: usize, then: Answer) {
    if events == 0 {
        return then(Ok(Value::Null));
    }
    let view = view.clone();
    // An idle, so that GTK has given the view its events.
    glib::idle_add_local_once(move || {
        let next = view.clone();
        view.call_async_javascript_function(
            "return null;",
            None,
            Some(WORLD),
            None,
            None::<&gio::Cancellable>,
            move |_| settle(&next, events - 1, then),
        );
    });
}

/// The picture at most `widest` pixels wide, and its width.
fn shrink(surface: gtk::cairo::Surface, widest: u32) -> Result<(gtk::cairo::Surface, u32), String> {
    use gtk::cairo::{Context, Filter, Format, ImageSurface, SurfacePattern};
    let image = ImageSurface::try_from(surface).map_err(|_| "no picture".to_owned())?;
    let (w, h) = (image.width(), image.height());
    let wide = u32::try_from(w).map_err(|e| e.to_string())?;
    if wide == 0 || h <= 0 {
        return Err("an empty picture".to_owned());
    }
    if wide <= widest {
        return Ok((image.as_ref().clone(), wide));
    }
    let to_w = i32::try_from(widest).map_err(|e| e.to_string())?;
    let to_h = i32::try_from(i64::from(h) * i64::from(to_w) / i64::from(w)).unwrap_or(1);
    let small =
        ImageSurface::create(Format::Rgb24, to_w, to_h.max(1)).map_err(|e| e.to_string())?;
    // The scale of the screen is in the picture's own units; here a pixel is a pixel.
    image.set_device_scale(1.0, 1.0);
    let draw = || -> Result<(), gtk::cairo::Error> {
        let cx = Context::new(&small)?;
        let by = f64::from(to_w) / f64::from(w);
        cx.scale(by, by);
        let from = SurfacePattern::create(&image);
        from.set_filter(Filter::Good);
        cx.set_source(&from)?;
        cx.paint()
    };
    draw().map_err(|e| e.to_string())?;
    Ok((small.as_ref().clone(), widest))
}

/// Whether bubblewrap starts here with what `WebKit` asks of it. Asked first, because `WebKit` ends the whole app when it
/// does not.
fn sandbox_starts() -> bool {
    let system = ["block", "bus", "class", "dev", "devices"].map(|d| format!("/sys/{d}"));
    let mut bwrap = std::process::Command::new("/usr/bin/bwrap");
    bwrap.args([
        "--unshare-pid",
        "--unshare-uts",
        "--ro-bind",
        "/usr",
        "/usr",
    ]);
    bwrap.args(["--proc", "/proc", "--dev", "/dev"]);
    for lib in ["/lib", "/lib64"] {
        bwrap.args(["--ro-bind-try", lib, lib]);
    }
    for folder in &system {
        bwrap.args(["--ro-bind", folder, folder]);
    }
    let started = bwrap
        .arg("/usr/bin/true")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    started.is_ok_and(|s| s.success()) && std::path::Path::new("/usr/bin/xdg-dbus-proxy").exists()
}

/// The storage of the window, and `WebKit`'s sandbox around its page processes, which is off unless asked for before the
/// first of them. No page loads without it.
fn context(store: &std::path::Path) -> Result<WebContext, String> {
    if !sandbox_starts() {
        return Err("the page's sandbox does not start on this computer. It needs bubblewrap and xdg-dbus-proxy, and user namespaces that bubblewrap may make".to_owned());
    }
    let folder = store.to_string_lossy();
    let data = WebsiteDataManager::builder()
        .base_cache_directory(&*folder)
        .base_data_directory(&*folder)
        .build();
    if let Some(cookies) = data.cookie_manager() {
        let file = store.join("cookies");
        cookies.set_persistent_storage(&file.to_string_lossy(), CookiePersistentStorage::Text);
    }
    let context = WebContext::builder().website_data_manager(&data).build();
    context.set_sandbox_enabled(true);
    context.connect_download_started(|_, download| download.cancel());
    Ok(context)
}

/// Ends [`Window::keep_from`].
///
/// # Safety
/// `GLib` calls it once, with the store, its result and the pair that `keep_from` made.
unsafe extern "C" fn ruled(
    store: *mut glib::gobject_ffi::GObject,
    result: *mut gio::ffi::GAsyncResult,
    ctx: glib::ffi::gpointer,
) {
    let mut error = std::ptr::null_mut();
    // SAFETY: by contract.
    let (manager, done) =
        *unsafe { Box::from_raw(ctx.cast::<(webkit2gtk::UserContentManager, Answer)>()) };
    // SAFETY: by contract.
    let filter = unsafe {
        ffi::webkit_user_content_filter_store_save_finish(store.cast(), result, &raw mut error)
    };
    if filter.is_null() {
        // SAFETY: without a filter there is an error, and it is ours.
        let error: glib::Error = unsafe { from_glib_full(error) };
        return done(Err(error.message().to_owned()));
    }
    // SAFETY: both are live; the manager takes a reference of its own.
    unsafe { ffi::webkit_user_content_manager_add_filter(manager.to_glib_none().0, filter) };
    // SAFETY: our own reference.
    unsafe { ffi::webkit_user_content_filter_unref(filter) };
    done(Ok(Value::Null));
}

/// Milliseconds, as X11 counts them.
fn now() -> u32 {
    u32::try_from(glib::monotonic_time() / 1000 % i64::from(u32::MAX)).unwrap_or(0)
}

/// Whose event it is.
#[derive(Clone, Copy)]
enum Seat {
    Pointer,
    Keyboard,
}

fn send(view: &webkit2gtk::WebView, mut event: gdk::Event, whose: Seat) {
    let seat = view.display().default_seat();
    let device = seat.and_then(|s| match whose {
        Seat::Pointer => s.pointer(),
        Seat::Keyboard => s.keyboard(),
    });
    event.set_device(device.as_ref());
    // Not `gtk::main_do_event`: a running drag is GDK's, which takes its events from the queue.
    event.put();
}

/// The X11 key of an Electron key name or a character.
fn key_value(key: &str) -> Option<u32> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        // SAFETY: a plain lookup.
        return Some(unsafe { gdk::ffi::gdk_unicode_to_keyval(c.into()) });
    }
    let name = match key {
        "Backspace" => "BackSpace",
        "PageUp" => "Page_Up",
        "PageDown" => "Page_Down",
        "Space" => "space",
        // Tab, Escape, Return, Delete, Insert, Home, End, the arrows and F1 to F24 are named alike.
        same => same,
    };
    // SAFETY: the string lives during the call.
    let value = unsafe { gdk::ffi::gdk_keyval_from_name(name.to_glib_none().0) };
    (i32::try_from(value) != Ok(gdk::ffi::GDK_KEY_VoidSymbol) && value != 0).then_some(value)
}
