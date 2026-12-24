// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Trial: the old window (`desktop/renderer`) inside an egui window, on demand.
//!
//! The view is built by `open`, at one place of the old window, and dropped by `close`; nothing of it exists before
//! or after. A driver (`measure.ts`) writes JSON lines to stdin and reads `EV {json}` lines from stdout. The first
//! line names the engine and its token, so the token is in no argument, environment, address or log.

#[cfg(windows)]
mod frames_windows;
mod gate;
#[cfg(target_os = "linux")]
mod two_toolkits_x11;

use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::BufRead;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use gate::WindowGate;
use lucid_base::url_policy::external_http_url;
use lucid_webview::geom::{Rect, visible_bounds};
use serde::Deserialize;
use serde_json::{Value, json};
use wry::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

const SHELL: &str = include_str!("../pages/shell.js");
const METER: &str = include_str!("../pages/meter.js");
/// Longest message the window may send.
const MAX_MESSAGE: usize = 64 * 1024;
/// How long a closing window has to hand over what the user typed.
const LAST_WORDS: Duration = Duration::from_millis(500);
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
    /// Build the view and open the old window at `place`; `query` goes behind its address (`?kgwDemo=1`).
    Open {
        place: String,
        #[serde(default)]
        query: String,
    },
    /// Ask the window for an unsent draft and to end its requests, then drop it. On macOS the requests of a dropped
    /// view stay in WebKit's network process for seconds, and the next opening waits for a free connection.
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
    /// Size of the whole window in points.
    Resize {
        w: f32,
        h: f32,
    },
    Quit,
    /// The window's draft came, or it had its time.
    #[serde(skip)]
    Drop {
        draft: Option<String>,
    },
    #[serde(skip)]
    Zoom(f64),
    /// Answer a call of the window's shell.
    #[serde(skip)]
    Answer {
        call: u64,
        value: Value,
    },
}

pub(crate) fn ev(what: &str, mut fields: Value) {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    fields["ev"] = what.into();
    fields["at"] = ms.into();
    println!("EV {fields}");
}

/// The window's shell with its settings, for the engine's own document at the top only.
fn shell_script(engine: &Engine, ticket: &str, place: &str) -> String {
    let settings = json!({ "token": engine.token, "ticket": ticket, "openAt": place });
    format!(
        "if (window.top === window && location.origin === {}) {{ const SETTINGS = {settings};\n{SHELL}\n}}",
        json!(engine.engine)
    )
}

/// A message of the window's own document, or `None` when it is too long, no JSON or carries another ticket.
fn message(body: &str, ticket: &str) -> Option<Value> {
    if body.len() > MAX_MESSAGE {
        return None;
    }
    let mut value: Value = serde_json::from_str(body).ok()?;
    let given = value.as_object_mut()?.remove("ticket")?;
    (given == ticket).then_some(value)
}

/// An address for the log: no query, because a query may carry a ticket or a path of the user.
pub(crate) fn shown_address(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or_default()
}

/// A call of the window's shell. The trial opens nothing: it answers as the app would and notes the call.
fn host_call(m: &Value) -> Value {
    if m["name"] == "openExternal" {
        let ok = m["arg"].as_str().and_then(external_http_url).is_some();
        ev("open-external", json!({ "ok": ok }));
        return ok.into();
    }
    Value::Null
}

/// What a message that is not a frame's address asks for; `None`: it is the driver's answer.
fn request(m: &Value) -> Option<Command> {
    if let Some(factor) = m["zoom"].as_f64() {
        return Some(Command::Zoom(factor));
    }
    if m["window"] == "close" {
        return Some(Command::Close);
    }
    if let Some(call) = m["call"].as_u64() {
        let value = host_call(m);
        return Some(Command::Answer { call, value });
    }
    m.get("draft").map(|d| Command::Drop {
        draft: d.as_str().map(str::to_owned),
    })
}

struct Page {
    /// First, so it goes before the view it speaks of.
    #[cfg(target_os = "linux")]
    keyboard: Option<Rc<two_toolkits_x11::Keyboard>>,
    web: WebView,
    /// Goes with every message of the window's own document; a message without it is refused.
    ticket: String,
    /// Set while the window hands over its draft.
    until: Option<Instant>,
    shown: Option<bool>,
}

struct App {
    engine: Engine,
    commands: mpsc::Receiver<Command>,
    sender: mpsc::Sender<Command>,
    page: Option<Page>,
    text: String,
    cover: bool,
}

impl App {
    fn build(
        &self,
        place: &str,
        query: &str,
        ctx: &egui::Context,
        frame: &eframe::Frame,
    ) -> Result<Page, String> {
        let url = format!("{}/{query}", self.engine.engine);
        let gate = Rc::new(WindowGate::new(&self.engine.engine, &url)?);
        let word = || RandomState::new().build_hasher().finish();
        let ticket = format!("{:016x}{:016x}", word(), word());
        let (navigations, loads, frames) = (Rc::clone(&gate), Rc::clone(&gate), Rc::clone(&gate));
        let (expected, sender, wake) = (ticket.clone(), self.sender.clone(), ctx.clone());
        let mut store = wry::WebContext::new(Some(self.engine.store.clone()));
        let web = WebViewBuilder::new_with_web_context(&mut store)
            .with_url(&url)
            .with_devtools(false)
            .with_bounds(wry::Rect {
                position: LogicalPosition::new(0, 0).into(),
                size: LogicalSize::new(10, 10).into(),
            })
            .with_initialization_script_for_main_only(
                shell_script(&self.engine, &ticket, place),
                true,
            )
            .with_initialization_script_for_main_only(METER, false)
            .with_navigation_handler(move |to| {
                let ok = navigations.navigate(&to);
                ev("navigate", json!({ "ok": ok, "to": shown_address(&to) }));
                ok
            })
            .with_on_page_load_handler(move |event, _| {
                let started = matches!(event, wry::PageLoadEvent::Started);
                if started {
                    loads.committed();
                }
                ev("load", json!({ "started": started }));
            })
            .with_new_window_req_handler(|to, _| {
                // The app hands a web address to the browser here (`openOutsideApp`); the trial only notes it.
                let outside = external_http_url(&to).is_some();
                ev("window-refused", json!({ "outside": outside }));
                NewWindowResponse::Deny
            })
            .with_download_started_handler(|_, _| {
                ev("download-refused", json!({}));
                false
            })
            .with_ipc_handler(move |req| {
                let Some(m) = message(req.body(), &expected) else {
                    ev("message-refused", json!({ "bytes": req.body().len() }));
                    return;
                };
                if let Some(url) = m["frame"].as_str() {
                    frames.frame(url); // at once: the frame's own request comes right behind this message
                } else if let Some(command) = request(&m) {
                    let _ = sender.send(command);
                    wake.request_repaint();
                } else {
                    ev("answer", json!({ "value": m }));
                }
            })
            .build_as_child(frame)
            .map_err(|e| e.to_string())?;
        #[cfg(target_os = "linux")]
        let keyboard = two_toolkits_x11::Keyboard::new(&web, frame);
        #[cfg(windows)]
        frames_windows::guard(&web, gate)?;
        Ok(Page {
            web,
            ticket,
            until: None,
            shown: None,
            #[cfg(target_os = "linux")]
            keyboard,
        })
    }

    fn run(&mut self, command: Command, ctx: &egui::Context, frame: &eframe::Frame) {
        match command {
            Command::Open { place, query } => {
                self.page = None;
                let begun = Instant::now();
                match self.build(&place, &query, ctx, frame) {
                    Ok(page) => {
                        self.page = Some(page);
                        let ms = begun.elapsed().as_secs_f64() * 1000.0;
                        ev("opened", json!({ "build_ms": ms }));
                    }
                    Err(e) => ev("open-failed", json!({ "why": e })),
                }
            }
            Command::Close => {
                // The composer keeps an unsent text only while its window lives, so the app takes it over.
                if let Some(page) = &mut self.page {
                    let ask = format!(
                        "window.ipc.postMessage(JSON.stringify({{ ticket: '{}', draft: document.querySelector('#input')?.value ?? null }})); window.stop()",
                        page.ticket
                    );
                    let _ = page.web.evaluate_script(&ask);
                    page.until = Some(Instant::now() + LAST_WORDS);
                    ctx.request_repaint_after(LAST_WORDS);
                }
            }
            Command::Drop { draft } => {
                if let Some(page) = self.page.take() {
                    let _ = page.web.focus_parent();
                    let chars = draft.map_or(0, |d| d.chars().count());
                    ev("closed", json!({ "draft_chars": chars }));
                }
            }
            Command::Zoom(factor) => {
                if let Some(page) = &self.page {
                    let _ = page.web.zoom(factor.clamp(0.5, 2.0));
                }
            }
            Command::Answer { call, value } => {
                if let Some(page) = &self.page {
                    let answer = format!("window.__lucidAnswer({call}, {value})");
                    let _ = page.web.evaluate_script(&answer);
                }
            }
            Command::Eval { id, js } => {
                let failed = |why: &str| {
                    ev("answer", json!({ "value": { "id": id, "error": why } }));
                };
                let Some(page) = &self.page else {
                    return failed("no page");
                };
                let script = format!(
                    "Promise.resolve().then(() => ({js})).then((v) => ({{ v: v ?? null }}), (e) => ({{ error: String(e) }}))\
                     .then((a) => window.ipc.postMessage(JSON.stringify({{ id: {id}, ticket: '{}', ...a }})))",
                    page.ticket
                );
                if let Err(e) = page.web.evaluate_script(&script) {
                    failed(&e.to_string());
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

    fn bar(&mut self, ui: &mut egui::Ui) {
        ui.label("LUCID");
        for (label, place) in BUTTONS {
            if ui.button(label).clicked() {
                let _ = self.sender.send(Command::Open {
                    place: place.to_owned(),
                    query: String::new(),
                });
            }
        }
        if self.page.is_some() && ui.button("Close").clicked() {
            let _ = self.sender.send(Command::Close);
        }
        if ui.text_edit_singleline(&mut self.text).changed() {
            ev("egui-text", json!({ "text": self.text }));
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(target_os = "linux")]
        if let Some(keyboard) = self.page.as_ref().and_then(|p| p.keyboard.as_ref())
            && ctx.input(|i| i.pointer.any_pressed())
        {
            keyboard.to_window();
        }
        egui::Panel::top("bar")
            .exact_size(40.0)
            .show(ui, |ui| ui.horizontal_centered(|ui| self.bar(ui)));
        while let Ok(command) = self.commands.try_recv() {
            self.run(command, &ctx, frame);
        }
        if self
            .page
            .as_ref()
            .and_then(|p| p.until)
            .is_some_and(|t| t <= Instant::now())
        {
            self.run(Command::Drop { draft: None }, &ctx, frame);
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.page.is_none() {
                ui.label("The old window is closed.");
                return;
            }
            let size = ui.available_size();
            let id = egui::Id::unique("page");
            ui.add(egui::EmbeddedView::new(id).above().size(size));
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
        // GitHub's Windows machine has no OpenGL; there the window is drawn through Direct3D's software device.
        #[cfg(feature = "wgpu")]
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    run(
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "linux")]
            two_toolkits_x11::keep_errors_apart(cc);
            let ctx = cc.egui_ctx.clone();
            let sender = send.clone();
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
                sender,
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
    fn only_a_message_with_the_ticket_is_taken() {
        assert_eq!(
            message(r#"{"id":1,"v":2,"ticket":"t"}"#, "t"),
            Some(json!({ "id": 1, "v": 2 }))
        );
        for body in [
            r#"{"id":1,"v":"forged"}"#,
            r#"{"ticket":"x"}"#,
            r#""t""#,
            "t",
        ] {
            assert_eq!(message(body, "t"), None, "{body}");
        }
        let long = format!(r#"{{"ticket":"t","v":"{}"}}"#, "x".repeat(MAX_MESSAGE));
        assert_eq!(message(&long, "t"), None);
    }

    #[test]
    fn the_shell_carries_its_settings_as_data() {
        let engine = Engine {
            engine: "http://127.0.0.1:1".into(),
            token: "a\"b".into(),
            store: PathBuf::new(),
        };
        let text = shell_script(&engine, "t", "world'); x('");
        assert!(text.starts_with(
            r#"if (window.top === window && location.origin === "http://127.0.0.1:1")"#
        ));
        let settings = text.split("const SETTINGS = ").nth(1).unwrap();
        let settings: Value = serde_json::from_str(settings.split(";\n").next().unwrap()).unwrap();
        assert_eq!(
            settings,
            json!({ "token": "a\"b", "ticket": "t", "openAt": "world'); x('" })
        );
    }

    #[test]
    fn the_log_shows_no_query() {
        assert_eq!(shown_address("http://h/a?k=1&path=x#y"), "http://h/a");
    }

    #[test]
    fn the_browser_is_offered_web_addresses_only() {
        for (url, ok) in [
            ("https://example.com/", true),
            ("file:///etc/hostname", false),
        ] {
            let m = json!({ "call": 1, "name": "openExternal", "arg": url });
            assert_eq!(host_call(&m), json!(ok), "{url}");
        }
        assert_eq!(host_call(&json!({ "name": "relaunch" })), Value::Null);
    }
}
