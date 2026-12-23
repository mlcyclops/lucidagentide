// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Trial: one page of the web renderer at a time inside an egui window.
//!
//! The view is built by `open` and dropped by `close`; nothing of it exists before or after. A driver
//! (`measure.ts`) writes JSON lines to stdin and reads `EV {json}` lines from stdout. The first line names the
//! engine and its token, so the token is in no argument, environment, address or log.

mod gate;

use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::BufRead;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use gate::PageGate;
use lucid_webview::geom::{Rect, visible_bounds};
use serde::Deserialize;
use serde_json::{Value, json};
use wry::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

const METER: &str = include_str!("../pages/meter.js");
/// Longest message a page may send to the driver.
const MAX_MESSAGE: usize = 16 * 1024;

#[derive(Deserialize)]
struct Engine {
    engine: String,
    token: String,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum Command {
    /// Build the view. `token`: the page calls the engine; `frames`: addresses its frames may load.
    Open {
        url: String,
        #[serde(default)]
        token: bool,
        #[serde(default)]
        frames: Vec<String>,
        /// Page size in points; the whole panel without it.
        size: Option<(f32, f32)>,
    },
    Close,
    /// Run a script of the driver in the page; a promise it returns is answered with an `answer` event.
    Eval {
        id: u32,
        js: String,
    },
    /// Draw an egui window over the page, or take it away.
    Cover {
        on: bool,
    },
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

/// What the page gets in place of Electron's preload: the engine token (when it calls the engine) and nothing else.
/// Only the page's own document gets it, never a frame.
fn shell_script(engine: &Engine, token: bool) -> String {
    if token {
        format!(
            "if (window.top === window && location.origin === {}) {{ const t = {}; \
             Object.defineProperty(window, 'lucid', {{ value: Object.freeze({{ token: () => t }}) }}); }}",
            json!(engine.engine),
            json!(engine.token)
        )
    } else {
        String::new()
    }
}

struct Page {
    web: WebView,
    /// Goes with every answer to the driver. WebKitGTK gives the message channel to every frame, so a message that
    /// does not carry it is somebody else's and is refused.
    ticket: String,
    size: Option<(f32, f32)>,
    shown: Option<bool>,
}

struct App {
    engine: Engine,
    commands: mpsc::Receiver<Command>,
    page: Option<Page>,
    text: String,
    cover: bool,
}

fn build(
    engine: &Engine,
    url: &str,
    token: bool,
    frames: &[String],
    frame: &eframe::Frame,
) -> Result<(WebView, String), String> {
    let gate = Rc::new(PageGate::new(&engine.engine, url, frames)?);
    let loads = Rc::clone(&gate);
    let random = || RandomState::new().build_hasher().finish();
    let ticket = format!("{:016x}{:016x}", random(), random());
    let expected = ticket.clone();
    let web = WebViewBuilder::new()
        .with_url(url)
        .with_incognito(true)
        .with_devtools(false)
        .with_bounds(wry::Rect {
            position: LogicalPosition::new(0, 0).into(),
            size: LogicalSize::new(10, 10).into(),
        })
        .with_initialization_script_for_main_only(shell_script(engine, token), true)
        .with_initialization_script_for_main_only(METER, false)
        .with_navigation_handler(move |to| {
            let ok = gate.navigate(&to);
            ev("navigate", json!({ "ok": ok }));
            ok
        })
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, wry::PageLoadEvent::Started) {
                loads.committed();
            }
            ev(
                "load",
                json!({ "started": matches!(event, wry::PageLoadEvent::Started) }),
            );
        })
        .with_new_window_req_handler(|_, _| {
            ev("window-refused", json!({}));
            NewWindowResponse::Deny
        })
        .with_download_started_handler(|_, _| {
            ev("download-refused", json!({}));
            false
        })
        .with_ipc_handler(move |req| {
            let body = req.body();
            if let Some(value) = answer(body, &expected) {
                ev("answer", json!({ "value": value }));
            } else {
                ev("answer-refused", json!({ "bytes": body.len() }));
            }
        })
        .build_as_child(frame)
        .map_err(|e| e.to_string())?;
    // The app draws its pages at 1.08 (ZOOM_BASE in app.ts); without it the canvases would be smaller here.
    web.zoom(1.08).map_err(|e| e.to_string())?;
    Ok((web, ticket))
}

/// The driver's answer in a message of the page, or `None` when it is too long, no JSON or carries another ticket.
fn answer(body: &str, ticket: &str) -> Option<Value> {
    if body.len() > MAX_MESSAGE {
        return None;
    }
    let mut value: Value = serde_json::from_str(body).ok()?;
    let given = value.as_object_mut()?.remove("ticket")?;
    (given == ticket).then_some(value)
}

impl App {
    fn run(&mut self, command: Command, ctx: &egui::Context, frame: &eframe::Frame) {
        match command {
            Command::Open {
                url,
                token,
                frames,
                size,
            } => {
                self.page = None;
                let begun = Instant::now();
                match build(&self.engine, &url, token, &frames, frame) {
                    Ok((web, ticket)) => {
                        self.page = Some(Page {
                            web,
                            ticket,
                            size,
                            shown: None,
                        });
                        ev(
                            "opened",
                            json!({ "build_ms": begun.elapsed().as_secs_f64() * 1000.0 }),
                        );
                    }
                    Err(e) => ev("open-failed", json!({ "why": e })),
                }
            }
            Command::Close => {
                if let Some(page) = self.page.take() {
                    let _ = page.web.focus_parent();
                }
                ev("closed", json!({}));
            }
            Command::Eval { id, js } => {
                let script = |ticket: &str| {
                    format!(
                        "Promise.resolve().then(() => ({js})).then((v) => ({{ v: v ?? null }}), (e) => ({{ error: String(e) }}))\
                         .then((a) => window.ipc.postMessage(JSON.stringify({{ id: {id}, ticket: '{ticket}', ...a }})))"
                    )
                };
                match self
                    .page
                    .as_ref()
                    .map(|p| p.web.evaluate_script(&script(&p.ticket)))
                {
                    Some(Ok(())) => {}
                    Some(Err(e)) => ev(
                        "answer",
                        json!({ "value": { "id": id, "error": e.to_string() } }),
                    ),
                    None => ev(
                        "answer",
                        json!({ "value": { "id": id, "error": "no page" } }),
                    ),
                }
            }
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
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(command) = self.commands.try_recv() {
            self.run(command, &ctx, frame);
        }
        egui::Panel::top("bar").exact_size(40.0).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label("Old pages trial");
                if ui.text_edit_singleline(&mut self.text).changed() {
                    ev("egui-text", json!({ "text": self.text }));
                }
            });
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let Some(page) = &self.page else {
                ui.label("No page is open.");
                return;
            };
            let room = ui.available_size();
            let size = page
                .size
                .map_or(room, |(w, h)| egui::vec2(w.min(room.x), h.min(room.y)));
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
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Some(page) = &mut self.page else { return };
        let rect = |r: egui::Rect| Rect {
            x: r.min.x,
            y: r.min.y,
            w: r.width(),
            h: r.height(),
        };
        let bounds = output
            .platform_output
            .embedded_views
            .iter()
            .find(|v| v.id == egui::Id::unique("page"))
            .and_then(|v| {
                let covers: Vec<Rect> = v.egui_paint_areas.iter().copied().map(rect).collect();
                visible_bounds(
                    rect(v.visible),
                    rect(v.visible),
                    &covers,
                    ctx.pixels_per_point(),
                )
            });
        if let Some(b) = bounds {
            let _ = page.web.set_bounds(wry::Rect {
                position: PhysicalPosition::new(b.x, b.y).into(),
                size: PhysicalSize::new(b.w, b.h).into(),
            });
        }
        if page.shown != Some(bounds.is_some()) {
            page.shown = Some(bounds.is_some());
            let _ = page.web.set_visible(bounds.is_some());
            ev("shown", json!({ "on": bounds.is_some() }));
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    gtk::init()?;
    let mut lines = std::io::stdin().lock().lines();
    let engine: Engine = serde_json::from_str(&lines.next().ok_or("no engine line on stdin")??)?;
    drop(lines);
    let (send, commands) = mpsc::channel();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 940.0]),
        ..Default::default()
    };
    run(
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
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
                page: None,
                text: String::new(),
                cover: false,
            }))
        }),
    )
}

const TITLE: &str = "lucid old pages";

#[cfg(not(target_os = "linux"))]
fn run(
    options: eframe::NativeOptions,
    app: eframe::AppCreator<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    Ok(eframe::run_native(TITLE, options, app)?)
}

/// WebKitGTK lives on GTK's loop, the window on winit's. GTK's is the outer one here: it sleeps until GTK has work,
/// winit's own descriptor is ready, or the time winit asked for has come. So a page's frames do not wait for the
/// window's next repaint, and the window is not repainted for them.
#[cfg(target_os = "linux")]
fn run(
    options: eframe::NativeOptions,
    app: eframe::AppCreator<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    use eframe::EframePumpStatus::{Continue, Exit};
    use gtk::glib;
    use std::cell::Cell;
    use std::os::fd::AsRawFd as _;
    use std::time::Duration;
    use winit::event_loop::{ControlFlow, EventLoop};

    let mut events = EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let due = Rc::new(Cell::new(true));
    let mut app = eframe::create_native(TITLE, options, app, &events);
    let ready = Rc::clone(&due);
    glib_unix::unix_fd_add_local(events.as_raw_fd(), glib::IOCondition::IN, move |_, _| {
        ready.set(true);
        glib::ControlFlow::Continue
    });
    let main = glib::MainContext::default();
    let armed: Rc<Cell<Option<Instant>>> = Rc::default();
    loop {
        if due.replace(false) {
            let wake = match app.pump_eframe_app(&mut events, Some(Duration::ZERO)) {
                Exit(0) => return Ok(()),
                Exit(code) => return Err(format!("the window ended with {code}").into()),
                Continue(ControlFlow::Poll) => Some(Instant::now()),
                Continue(ControlFlow::WaitUntil(at)) => Some(at),
                Continue(ControlFlow::Wait) => None,
            };
            // One timer at most, for the earliest wish; a wish that moved later only costs an extra look.
            if let Some(at) = wake
                && armed.get().is_none_or(|a| at < a)
            {
                armed.set(Some(at));
                let (rung, done) = (Rc::clone(&due), Rc::clone(&armed));
                let wait = at.saturating_duration_since(Instant::now());
                glib::timeout_add_local_once(wait, move || {
                    done.set(None);
                    rung.set(true);
                });
            }
        }
        main.iteration(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_message_with_the_ticket_is_an_answer() {
        assert_eq!(
            answer(r#"{"id":1,"v":2,"ticket":"t"}"#, "t"),
            Some(json!({ "id": 1, "v": 2 }))
        );
        for body in [
            r#"{"id":1,"v":"forged"}"#,
            r#"{"ticket":"x"}"#,
            r#""t""#,
            "t",
        ] {
            assert_eq!(answer(body, "t"), None, "{body}");
        }
        let long = format!(r#"{{"ticket":"t","v":"{}"}}"#, "x".repeat(MAX_MESSAGE));
        assert_eq!(answer(&long, "t"), None);
    }

    #[test]
    fn only_a_page_that_calls_the_engine_gets_the_token() {
        let engine = Engine {
            engine: "http://127.0.0.1:1".into(),
            token: "abc".into(),
        };
        assert!(shell_script(&engine, true).contains("abc"));
        assert_eq!(shell_script(&engine, false), "");
    }
}
