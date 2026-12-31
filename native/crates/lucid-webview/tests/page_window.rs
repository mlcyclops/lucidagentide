// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Page views opened and closed in a window of the test's own, on Linux with `WebKitGTK` and X11.
//!
//! ```text
//! RUSTFLAGS="--cfg lucid_webkitgtk" xvfb-run cargo test -p lucid-webview --test page_window -- --ignored
//! ```
//!
//! After each view is closed, every GTK window is asked where it is, as the accessibility bridge asks when a screen
//! reader walks the app. A window of GTK's left behind by a view names an X window that is gone, and the X server's
//! answer to that ends the process. It is a program of its own (`harness = false`), because GTK stays on one thread.
#![expect(clippy::print_stdout, reason = "a test program talks to its caller")]

fn main() {
    let run = std::env::args().any(|a| a == "--ignored" || a == "--include-ignored");
    let list = std::env::args().any(|a| a == "--list");
    if list {
        println!("page_views_close_cleanly: test");
        return;
    }
    if !run {
        println!("test page_views_close_cleanly ... ignored, needs WebKitGTK and an X display");
        return;
    }
    #[cfg(all(target_os = "linux", lucid_webkitgtk))]
    x11::page_views_close_cleanly();
}

#[cfg(all(target_os = "linux", lucid_webkitgtk))]
mod x11 {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gtk::prelude::*;
    use lucid_webview::host::{self, Host};
    use lucid_webview::views::{Source, Views};
    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
    };
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, WindowClass};

    /// The window the views are children of, as LUCID's own window is.
    struct Parent(std::ffi::c_ulong);

    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Xlib(XlibWindowHandle::new(self.0));
            // SAFETY: the window lives as long as the connection that made it, which outlives every borrow.
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    /// Runs the host for `time`, as the app's frames do.
    fn frames(host: &mut Host, views: &Views, parent: &Parent, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            views.keep();
            host.run(parent);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub(super) fn page_views_close_cleanly() {
        host::prepare();
        let (x, screen) = x11rb::connect(None).expect("an X display");
        let screen = &x.setup().roots[screen];
        let window = x.generate_id().expect("an id");
        x.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            screen.root,
            0,
            0,
            400,
            300,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new(),
        )
        .expect("asked");
        x.map_window(window).expect("asked");
        x.flush().expect("sent");
        let parent = Parent(window.into());

        let views = Views::default();
        let mut host = Host::new(views.clone(), Arc::new(|| {})).expect("a web view");
        for turn in 1..=10 {
            let view = views.open(Source::Document {
                mime: "text/html",
                body: b"<!doctype html><p>one page".to_vec(),
                sandbox: Some(""),
            });
            frames(&mut host, &views, &parent, Duration::from_millis(400));
            drop(view);
            frames(&mut host, &views, &parent, Duration::from_millis(200));
            let windows = gtk::Window::list_toplevels();
            for top in &windows {
                if let Some(surface) = top.window() {
                    let _ = surface.origin();
                }
            }
            // The answer to a request about a window that is gone arrives with a later one.
            frames(&mut host, &views, &parent, Duration::from_millis(100));
            println!("turn {turn}: {} GTK windows left", windows.len());
            assert!(windows.is_empty(), "turn {turn}: a view left a GTK window");
        }
        println!("test page_views_close_cleanly ... ok");
    }
}
