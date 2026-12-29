// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Trial: the old window (`desktop/renderer`) through the app's own host (`lucid_webview::host`), in a small egui
//! window with nothing else in it, so that the drivers beside this file can open, use, measure and close it.
//!
//! A driver (`measure.ts`) writes JSON lines to stdin and reads `EV {json}` lines from stdout. The first line names the
//! engine and its token, so the token is in no argument, environment, address or log.

use std::cell::Cell;
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use lucid_base::url_policy::external_http_url;
use lucid_webview::geom::{Rect, visible_bounds};
use lucid_webview::host::{self, Host, Scale};
use lucid_webview::message::LucidMessage;
use lucid_webview::views::{Event, Source, View, Views};
use lucid_webview::window::{OldWindow, TRIAL, Trial, answer};
use serde::Deserialize;
use serde_json::{Map, Value, json};

const METER: &str = include_str!("../pages/meter.js");
/// Runs a script of the driver in the page and sends back what it returns; a promise is waited for.
const EVAL: &str = "heard.ran = ([id, run]) => { Promise.resolve().then(run).then((v) => ({ v: v ?? null }), (e) => ({ error: String(e) })).then((a) => post({ call: 0, name: \"answer\", arg: { id, ...a } })); };";
/// How long a closing window has to say what the user typed.
const LAST_WORDS: Duration = Duration::from_millis(700);
/// The buttons of the trial's bar: label and place (`desktop/renderer/companion.ts`).
const BUTTONS: [(&str, &str); 5] = [
    ("Reports", "reports"),
    ("Creator", "creator"),
    ("Knowledge World", "world"),
    ("Visualize", "viz"),
    ("Trainer", "trainer"),
];

#[derive(Deserialize)]
struct Engine {
    engine: String,
    token: String,
    /// Folder of the old window's own settings (its local storage). They stay from one opening to the next.
    store: PathBuf,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum Command {
    /// Open the old window at `place`.
    Open {
        place: String,
    },
    /// Ask the window for an unsent draft and to end its requests, then drop it.
    Close,
    /// Run a script of the driver in the page; an `answer` event has what it returned.
    Eval {
        id: u32,
        js: String,
    },
    /// Draw an egui window over the page, or take it away.
    Cover {
        on: bool,
    },
    /// Size of the whole window in points.
    Resize {
        w: f32,
        h: f32,
    },
    Quit,
}

fn ev(what: &str, mut fields: Value) {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    fields["ev"] = what.into();
    fields["at"] = ms.into();
    println!("EV {fields}");
}

struct App {
    engine: Engine,
    commands: mpsc::Receiver<Command>,
    views: Views,
    host: Host,
    page: Option<View>,
    /// Set while the window hands over its draft.
    until: Option<Instant>,
    shown: Cell<Option<bool>>,
    text: String,
    /// For the clipboard.
    copied: Option<String>,
    cover: bool,
}

fn tell(what: &str, value: Value) -> Map<String, Value> {
    Map::from_iter([(what.to_owned(), value)])
}

impl App {
    fn open(&mut self, place: &str) {
        let word = || RandomState::new().build_hasher().finish();
        self.close(None);
        self.page = Some(self.views.open(Source::Window(Box::new(OldWindow {
            engine: self.engine.engine.clone(),
            token: self.engine.token.clone(),
            ticket: format!("{:016x}{:016x}", word(), word()),
            place: place.to_owned(),
            calls: vec!["openExternal".to_owned()],
            store: self.engine.store.clone(),
        }))));
        self.shown.set(None);
        ev("opened", json!({}));
    }

    fn close(&mut self, draft: Option<&str>) {
        self.until = None;
        if self.page.take().is_some() {
            let chars = draft.map_or(0, |d| d.chars().count());
            ev("closed", json!({ "draft_chars": chars }));
        }
    }

    fn leave(&mut self) {
        if let Some(page) = &self.page {
            page.tell(tell("leave", true.into()));
            self.until = Some(Instant::now() + LAST_WORDS);
        }
    }

    fn run(&mut self, command: Command, ctx: &egui::Context) {
        match command {
            Command::Open { place } => self.open(&place),
            Command::Close => self.leave(),
            Command::Eval { id, js } => match &self.page {
                Some(page) => page.tell(tell("eval", json!({ "id": id, "js": js }))),
                None => ev(
                    "answer",
                    json!({ "value": { "id": id, "error": "no page" } }),
                ),
            },
            Command::Cover { on } => self.cover = on,
            Command::Resize { w, h } => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            }
            Command::Quit => {
                self.page = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn message(&mut self, mut m: LucidMessage) {
        match m.kind.as_str() {
            "window" if m.fields["window"] == "close" => self.leave(),
            "copied" => self.copied = m.fields["text"].as_str().map(str::to_owned),
            "outside" => ev("outside", json!({ "url": m.fields["url"] })),
            "downloaded" => ev(
                "downloaded",
                json!({ "path": m.fields["path"], "ok": m.fields["ok"] }),
            ),
            "leave" => self.close(m.fields["leave"]["draft"].as_str()),
            "call" => {
                let arg = m.fields.remove("arg").unwrap_or_default();
                if m.fields["name"] == "answer" {
                    return ev("answer", json!({ "value": arg }));
                }
                // The trial opens nothing: it answers as the app would and notes the call.
                let ok = arg.as_str().and_then(external_http_url).is_some();
                ev("open-external", json!({ "ok": ok }));
                if let (Some(page), Some(call)) = (&self.page, m.fields["call"].as_u64()) {
                    page.tell(answer(call, &ok.into()));
                }
            }
            _ => {}
        }
    }

    fn events(&mut self) {
        for event in self.page.as_ref().map(View::events).unwrap_or_default() {
            match event {
                Event::Loaded => ev("load", json!({})),
                Event::Failed(why) => ev("open-failed", json!({ "why": why })),
                Event::Closed => ev("closed-by-host", json!({})),
                Event::Message(m) => self.message(m),
                _ => {}
            }
        }
    }

    fn bar(&mut self, ui: &mut egui::Ui) {
        ui.label("LUCID");
        for (label, place) in BUTTONS {
            if ui.button(label).clicked() {
                self.open(place);
            }
        }
        if self.page.is_some() && ui.button("Close").clicked() {
            self.leave();
        }
        if ui.text_edit_singleline(&mut self.text).changed() {
            ev("egui-text", json!({ "text": self.text }));
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(page) = &self.page
            && ctx.input(|i| i.pointer.any_pressed())
        {
            page.blur();
        }
        egui::Panel::top("bar")
            .exact_size(40.0)
            .show(ui, |ui| ui.horizontal_centered(|ui| self.bar(ui)));
        self.events();
        if let Some(text) = self.copied.take() {
            ctx.copy_text(text);
        }
        while let Ok(command) = self.commands.try_recv() {
            self.run(command, &ctx);
        }
        if self.until.is_some_and(|t| t <= Instant::now()) {
            self.close(None);
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.page.is_none() {
                ui.label("The old window is closed.");
                return;
            }
            self.views.keep();
            let size = ui.available_size();
            ui.add(
                egui::EmbeddedView::new(egui::Id::unique("page"))
                    .above()
                    .size(size),
            );
        });
        if self.cover {
            egui::Window::new("An egui window over the page")
                .fixed_pos(egui::pos2(300.0, 200.0))
                .show(&ctx, |ui| {
                    ui.label("If you can read this, the page made room.")
                });
        }
        self.host.run(frame);
        if let Some(until) = self.until {
            ctx.request_repaint_after(until.saturating_duration_since(Instant::now()));
        }
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let rect = |r: egui::Rect| Rect {
            x: r.min.x,
            y: r.min.y,
            w: r.width(),
            h: r.height(),
        };
        let ppp = ctx.pixels_per_point();
        let views = &output.platform_output.embedded_views;
        let at = views.iter().find(|v| v.id == egui::Id::unique("page"));
        let bounds = at.and_then(|v| {
            let covers: Vec<Rect> = v.egui_paint_areas.iter().copied().map(rect).collect();
            visible_bounds(rect(v.visible), rect(v.visible), &covers, ppp)
        });
        let native = ctx.native_pixels_per_point().unwrap_or(ppp);
        self.host.place(
            |_| bounds,
            Scale {
                pixels_per_point: ppp.into(),
                native_pixels_per_point: native.into(),
            },
        );
        if self.page.is_some()
            && self.shown.replace(Some(bounds.is_some())) != Some(bounds.is_some())
        {
            ev("shown", json!({ "on": bounds.is_some() }));
        }
    }
}

/// As `lucid-app/src/web.rs` does: only errors of winit's own X connection may reach winit.
#[cfg(target_os = "linux")]
fn keep_errors_apart(window: &impl winit::raw_window_handle::HasDisplayHandle) {
    use winit::raw_window_handle::RawDisplayHandle;
    if let Ok(RawDisplayHandle::Xlib(own)) = window.display_handle().map(|h| h.as_raw()) {
        let own = own.display.map_or(0, |d| d.as_ptr().addr());
        winit::platform::x11::register_xlib_error_hook(Box::new(move |display, _| {
            display.addr() != own
        }));
    }
}

/// Opens the window and runs it to its end.
#[cfg(not(target_os = "linux"))]
fn run(title: &str, options: eframe::NativeOptions, app: eframe::AppCreator<'_>) -> eframe::Result {
    eframe::run_native(title, options, app)
}

/// As `lucid-app/src/web.rs` does. While a page is open the loop sleeps in GTK, which wakes for the page's work
/// and for the window's own events ([`host::wait`]), so neither waits for the other; without a page it sleeps in winit.
#[cfg(target_os = "linux")]
fn run(title: &str, options: eframe::NativeOptions, app: eframe::AppCreator<'_>) -> eframe::Result {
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
        limit = host::wait(events.as_raw_fd(), until).then_some(Duration::ZERO);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    host::prepare();
    let mut lines = std::io::stdin().lock().lines();
    let engine: Engine = serde_json::from_str(&lines.next().ok_or("no engine line on stdin")??)?;
    drop(lines);
    let _ = TRIAL.set(Trial {
        shell: EVAL,
        everywhere: METER,
        query: "?kgwDemo=1&vizDemo=1",
    });
    let (send, commands) = mpsc::channel();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 940.0]),
        // GitHub's Windows machine has no OpenGL; there the window is drawn through Direct3D's software device.
        #[cfg(feature = "wgpu")]
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    run(
        "lucid old pages",
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "linux")]
            keep_errors_apart(cc);
            let ctx = cc.egui_ctx.clone();
            let (views, wake) = (Views::default(), ctx.clone());
            let host = Host::new(views.clone(), Arc::new(move || wake.request_repaint()));
            // One thread that sleeps in read(): the driver's commands wake the window, nothing polls.
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    match serde_json::from_str(&line) {
                        Ok(command) => {
                            if send.send(command).is_err() {
                                return;
                            }
                        }
                        Err(e) => ev("bad-command", json!({ "why": e.to_string() })),
                    }
                    ctx.request_repaint();
                }
                let _ = send.send(Command::Quit);
                ctx.request_repaint();
            });
            ev("window", json!({ "pid": std::process::id() }));
            Ok(Box::new(App {
                engine,
                commands,
                views,
                host: host.ok_or("this build has no web view")?,
                page: None,
                until: None,
                shown: Cell::new(None),
                text: String::new(),
                copied: None,
                cover: false,
            }))
        }),
    )?;
    Ok(())
}
