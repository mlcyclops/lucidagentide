// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The keyboard in one X11 window of two toolkits: winit has the window, GTK the view inside it.

use std::cell::Cell;
use std::os::fd::AsRawFd as _;
use std::rc::Rc;

use gtk::gdk;
use gtk::glib;
use gtk::glib::object::Cast as _;
use gtk::prelude::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use wry::{WebView, WebViewExtUnix as _};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, InputFocus,
};
use x11rb::rust_connection::RustConnection;

/// The text on the clipboard while GTK in this program owns it. The window's toolkit cannot get it by itself: it waits
/// for the owner's answer on the very thread that would give it.
pub(super) fn copied() -> Option<String> {
    let display = gdk::Display::default()?;
    let clipboard = gdk::SELECTION_CLIPBOARD;
    gdk::selection_owner_get_for_display(&display, &clipboard)?;
    let text = gtk::Clipboard::for_display(&display, &clipboard).wait_for_text()?;
    Some(text.to_string())
}

/// Who gets the keyboard, the window or the view inside it. For the desktop both are one window and the window gets it.
///
/// On an X server of its own the view is given the input focus. A Wayland compositor puts the focus back at once, so
/// there the view grabs the keyboard instead, only while the window is the active one. `XWayland` gets keys only for
/// its own windows, so the grab takes nothing from the desktop.
pub(super) struct Keyboard {
    x: RustConnection,
    /// The window as a whole.
    window: u32,
    root: u32,
    active_window: u32,
    xwayland: bool,
    view: gdk::Window,
    /// The last click went into the view.
    in_view: Cell<bool>,
    /// This view took the keyboard and has not given it back. The window may hold several views:
    /// one without it touches neither the focus nor the grab, which may be another's.
    held: Cell<bool>,
    watch: Cell<Option<glib::SourceId>>,
}

impl Keyboard {
    /// Follow the clicks into `web`, a view inside `window`. `None`: not on X11.
    pub(super) fn new<W: HasWindowHandle>(web: &WebView, window: &W) -> Option<Rc<Self>> {
        let window = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok()?,
            RawWindowHandle::Xcb(h) => h.window.get(),
            _ => return None,
        };
        let (x, screen) = RustConnection::connect(None).ok()?;
        let root = x.setup().roots.get(screen)?.root;
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.change_window_attributes(root, &events).ok()?;
        let name = b"_NET_ACTIVE_WINDOW";
        let active_window = x.intern_atom(false, name).ok()?.reply().ok()?.atom;
        let xwayland = x.query_extension(b"XWAYLAND").ok()?.reply().ok()?.present;
        let this = Rc::new(Self {
            x,
            window,
            root,
            active_window,
            xwayland,
            // Its own window, not the one wry puts around it: GTK knows no widget for keys that arrive at that one.
            view: web.webview().window()?,
            in_view: Cell::new(false),
            held: Cell::new(false),
            watch: Cell::default(),
        });
        let clicked = Rc::downgrade(&this);
        web.webview().connect_button_press_event(move |view, _| {
            view.grab_focus();
            if let Some(this) = clicked.upgrade() {
                this.in_view.set(true);
                this.settle(true);
            }
            glib::Propagation::Proceed
        });
        let changed = Rc::downgrade(&this);
        let fd = this.x.stream().as_raw_fd();
        let watch = glib_unix::unix_fd_add_local(fd, glib::IOCondition::IN, move |_, _| {
            let Some(this) = changed.upgrade() else {
                return glib::ControlFlow::Break;
            };
            while let Ok(Some(_)) = this.x.poll_for_event() {}
            this.settle(this.is_active());
            glib::ControlFlow::Continue
        });
        this.watch.set(Some(watch));
        this.settle(this.is_active());
        Some(this)
    }

    /// A click into egui: the window has the keyboard again.
    pub(super) fn to_window(&self) {
        if self.in_view.replace(false) {
            self.settle(true);
        }
    }

    fn is_active(&self) -> bool {
        let asked =
            self.x
                .get_property(false, self.root, self.active_window, AtomEnum::WINDOW, 0, 1);
        asked
            .ok()
            .and_then(|a| a.reply().ok())
            .and_then(|r| r.value32()?.next())
            == Some(self.window)
    }

    #[expect(clippy::fn_params_excessive_bools, reason = "a plain yes or no")]
    fn settle(&self, active: bool) {
        let to_view = self.in_view.get() && active;
        // X11 gives a key to the window under the mouse when that lies inside the focused one, so the view and the
        // window around it listen only when they are meant.
        let keys = gdk::EventMask::KEY_PRESS_MASK | gdk::EventMask::KEY_RELEASE_MASK;
        for w in [Some(self.view.clone()), self.view.parent()]
            .into_iter()
            .flatten()
        {
            let others = w.events() - keys;
            w.set_events(if to_view { others | keys } else { others });
        }
        if self.xwayland {
            let Some(seat) = self.view.display().default_seat() else {
                return;
            };
            if to_view {
                let keys = gdk::SeatCapabilities::KEYBOARD;
                let _ = seat.grab(&self.view, keys, false, None, None, None);
                self.held.set(true);
            } else if self.held.replace(false) {
                seat.ungrab();
            }
        } else if active && (to_view || self.held.get()) {
            self.held.set(to_view);
            let view = self.view.downcast_ref::<gdkx11::X11Window>();
            let id = view.and_then(|v| u32::try_from(v.xid()).ok());
            let to = id.filter(|_| to_view).unwrap_or(self.window);
            let sent = self
                .x
                .set_input_focus(InputFocus::PARENT, to, x11rb::CURRENT_TIME);
            if let Ok(sent) = sent {
                let _ = sent.check();
            }
        }
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.in_view.set(false);
        self.settle(self.is_active());
        if let Some(watch) = self.watch.take() {
            watch.remove();
        }
    }
}
