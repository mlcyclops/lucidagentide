// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Opens a page in the app's own host and closes it, again and again, on Linux: every page must load, be seen on
//! the screen, and leave no process five seconds after the last one closed.
//!
//! ```sh
//! RUSTFLAGS="--cfg lucid_webkitgtk" cargo run --release -- 50 # on any X server, also Xvfb
//! ```
//! Without that flag it loads `resources/liblucid_webview.so` beside itself, as a packaged app does.

use std::process::exit;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use lucid_webview::geom::Bounds;
use lucid_webview::host::{self, Host, Scale};
use lucid_webview::views::{Event, Layout, Source, View, Views};
use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};

/// The page's ground: a color neither egui nor the space around the page has.
const GROUND: [u8; 3] = [0xcc, 0x33, 0x11];
const PAGE: &[u8] = b"<body style='background:#c31'>";
const AT: Bounds = Bounds {
    x: 20,
    y: 40,
    w: 700,
    h: 500,
};
/// For a page to load and be photographed.
const PATIENCE: Duration = Duration::from_secs(20);
/// For the processes to end.
const REST: Duration = Duration::from_secs(5);

struct App {
    views: Views,
    host: Host,
    view: Option<View>,
    since: Instant,
    left: u32,
    loaded: bool,
}

/// The names of this process's children.
fn children() -> Vec<String> {
    let me = std::process::id().to_string();
    let ps = std::process::Command::new("ps")
        .args(["-o", "pid=,comm=", "--ppid", &me])
        .output()
        .expect("ps runs");
    let own = |l: &&str| !l.is_empty() && !l.ends_with(" ps");
    let text = String::from_utf8_lossy(&ps.stdout).into_owned();
    text.lines()
        .map(str::trim)
        .filter(own)
        .map(str::to_owned)
        .collect()
}

/// The color in the middle of the page's place, as a user sees it.
fn on_screen(frame: &eframe::Frame) -> [u8; 3] {
    let Ok(RawWindowHandle::Xlib(window)) = frame.window_handle().map(|h| h.as_raw()) else {
        fail("no X11 window")
    };
    let window = u32::try_from(window.window).expect("an X11 id");
    let (x, screen) = x11rb::connect(None).expect("an X server");
    let root = x11rb::connection::Connection::setup(&x).roots[screen].root;
    let half = |n: u32| i16::try_from(n / 2).expect("a small window");
    let (px, py) = (20 + half(AT.w), 40 + half(AT.h));
    let at = x
        .translate_coordinates(window, root, px, py)
        .expect("sent")
        .reply()
        .expect("a place");
    let image = x
        .get_image(ImageFormat::Z_PIXMAP, root, at.dst_x, at.dst_y, 1, 1, !0)
        .expect("sent")
        .reply()
        .expect("a picture");
    [image.data[2], image.data[1], image.data[0]]
}

fn fail(why: &str) -> ! {
    eprintln!("FAIL {why}");
    exit(1)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        ui.label("egui");
        if let Some(view) = &mut self.view {
            self.views.keep();
            view.lay_out(Layout {
                width: 700.0,
                height: 500.0,
                zoom: 1.0,
                device: false,
                ground: [0, 0, 200],
            });
            for event in view.events() {
                match event {
                    Event::Loaded => self.loaded = true,
                    Event::Failed(why) => fail(&why),
                    Event::Closed => fail("the host closed a page that is shown"),
                    _ => {}
                }
            }
            let seen = self.loaded && on_screen(frame) == GROUND;
            if seen {
                self.view = None;
                self.left -= 1;
                self.since = Instant::now();
            } else if self.since.elapsed() > PATIENCE {
                fail(&format!("no page to see with {} to go", self.left));
            }
        } else if self.left > 0 {
            self.since = Instant::now();
            self.loaded = false;
            self.views.keep();
            self.view = Some(self.views.open(Source::Document {
                mime: "text/html",
                body: PAGE.to_vec(),
                sandbox: Some("allow-scripts"),
            }));
        } else if self.since.elapsed() > REST {
            let left = children();
            if !left.is_empty() {
                fail(&format!("still there: {left:?}"));
            }
            if self.host.needs_frames() {
                fail("the host still wants frames");
            }
            println!("ok");
            exit(0);
        }
        self.host.run(frame);
        // As the app does; it draws no other frames.
        ui.request_repaint_after(Duration::from_millis(if self.host.needs_frames() {
            16
        } else {
            200
        }));
    }

    fn output_hook(&mut self, ctx: &egui::Context, _output: &mut egui::FullOutput) {
        let ppp = f64::from(ctx.pixels_per_point());
        let scale = Scale {
            pixels_per_point: ppp,
            native_pixels_per_point: ppp,
        };
        self.host.place(|_| Some(AT), scale);
    }
}

fn main() -> eframe::Result {
    host::prepare();
    let left = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(50);
    eframe::run_native(
        "open_close",
        eframe::NativeOptions::default(),
        Box::new(move |cc| {
            let (views, wake) = (Views::default(), cc.egui_ctx.clone());
            let host = Host::new(views.clone(), Arc::new(move || wake.request_repaint()));
            let Some(host) = host else {
                fail("this build has no web view")
            };
            Ok(Box::new(App {
                views,
                host,
                view: None,
                since: Instant::now(),
                left,
                loaded: false,
            }))
        }),
    )
}
