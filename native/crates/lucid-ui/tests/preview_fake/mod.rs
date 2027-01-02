// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fake engine and harness the `preview_*` tests share.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test target uses its own part of the harness"
)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use egui::{Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::preview::{Desktop, Offer, PathCall, PreviewArea};
use lucid_ui::areas::{Area, AreaCtx, AreaId, Engine, EngineCall, EngineReply, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastStack};
use lucid_webview::views::Views;
use serde_json::json;

pub const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
pub const NARROW: Vec2 = Vec2::new(520.0, 640.0);

/// A two-colour picture, 360 by 220.
fn png() -> String {
    let picture = image::RgbaImage::from_fn(360, 220, |x, y| {
        let band = [[79, 140, 255], [52, 199, 140], [245, 180, 60]]
            [usize::try_from(x / 120).unwrap_or_default()];
        let dim = if (y / 44) % 2 == 0 { 0 } else { 30 };
        image::Rgba([band[0] - dim, band[1] - dim, band[2] - dim, 255])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("png");
    base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
}

/// Answers `/api/preview/file` and `/api/preview/probe` by the file name asked for, and records
/// every path. `late.md` is missing for its first two probes.
#[derive(Debug, Clone, Default)]
pub struct Fake {
    pub calls: Arc<Mutex<Vec<String>>>,
    /// The bodies posted, with their paths.
    pub posts: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
    /// The agent's commands the relay hands out, first one first.
    pub commands: Arc<Mutex<VecDeque<serde_json::Value>>>,
    /// Calls to this path get no answer.
    pub silent: &'static str,
    /// Replies that go before the usual ones: a path's start and the body.
    pub says: Arc<Mutex<Vec<(&'static str, String)>>>,
}

impl Fake {
    fn file(name: &str) -> serde_json::Value {
        let ok = |kind: &str, html: &str| json!({"ok": true, "data": {"kind": kind, "label": name, "html": html, "mime": "x"}});
        match name {
            "late.md" => ok("markdown", "# Late\n\nIt landed after all.\n"),
            "mine.md" => ok("markdown", "# My notes\n\nKept on the Yours tab.\n"),
            "agent.md" => ok("markdown", "# Agent report\n\nWritten by the agent.\n"),
            "wide.md" => ok(
                "markdown",
                &format!("# Wide\n\n{}\n", "A long line of prose. ".repeat(400)),
            ),
            "chart.png" => {
                json!({"ok": true, "data": {"kind": "image", "label": name, "html": "", "mime": "image/png", "bytes": png()}})
            }
            "report.pdf" => {
                json!({"ok": true, "data": {"kind": "pdf", "label": name, "html": "", "mime": "application/pdf", "bytes": "JVBERi0xLjQ="}})
            }
            _ => json!({"ok": false, "error": "file not found or unreadable"}),
        }
    }
}

impl Fake {
    fn probe(&self, name: &str) -> serde_json::Value {
        let found =
            |kind: &str, bytes: u64| json!({"resolves": true, "kind": kind, "bytes": bytes});
        let missing = |why: &str| json!({"resolves": false, "error": why});
        let probes = self
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|path| path.contains("/probe?") && path.ends_with(name))
            .count();
        let data = match name {
            "mine.md" | "agent.md" | "wide.md" => found("markdown", 40),
            "chart.png" => found("image", 900),
            "blank.md" => found("markdown", 0),
            "page.html" | "wide.html" | "window.html" => found("html", 120),
            "empty.html" => found("html", 0),
            "logo.svg" => found("svg", 120),
            "report.pdf" => found("pdf", 120),
            "late.md" if probes > 2 => found("markdown", 40),
            "tool.ts" => missing("not a previewable file type"),
            _ => missing("file not found or unreadable"),
        };
        json!({"ok": true, "data": data})
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call.path.clone());
        if let Some(body) = &call.body {
            let body = serde_json::from_str(body).expect("a JSON body");
            let mut posts = self.posts.lock().unwrap_or_else(PoisonError::into_inner);
            posts.push((call.path.clone(), body));
        }
        if !self.silent.is_empty() && call.path.starts_with(self.silent) {
            return;
        }
        let told = self.says.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, body)) = told.iter().find(|(start, _)| call.path.starts_with(start)) {
            let body = body.clone();
            drop(told);
            return reply(Ok(body));
        }
        drop(told);
        let name = call.path.rsplit("%2F").next().unwrap_or_default();
        let data = |data: serde_json::Value| Ok(json!({"ok": true, "data": data}).to_string());
        if call.path == "/api/preview/inspect/next" {
            let next = self.commands.lock().expect("commands").pop_front();
            return reply(data(next.unwrap_or_else(|| json!({"none": true}))));
        }
        if call.path.starts_with("/api/preview/serve?") {
            return reply(Ok(format!("<h1>{name}</h1>")));
        }
        if call.path.starts_with("/api/preview/egress-check?") {
            return reply(data(json!({"allow": name.ends_with("approved")})));
        }
        if call.path.starts_with("/api/preview/electron-detect?") {
            let electron = name == "window.html";
            return reply(data(
                json!({"electron": electron, "reasons": [], "appDir": "/home/n/app", "launchable": electron, "via": null}),
            ));
        }
        if call.path == "/api/preview/electron-launch" {
            return reply(data(
                json!({"launched": false, "via": null, "appDir": null, "reason": "no display"}),
            ));
        }
        let body = if call.path.starts_with("/api/preview/probe?") {
            self.probe(name)
        } else {
            Self::file(name)
        };
        reply(Ok(body.to_string()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

pub struct State {
    pub area: PreviewArea,
    pub requests: Requests,
    pub engine: Fake,
    pub palette: &'static Palette,
    /// Toasts raised so far, oldest first.
    pub toasts: Vec<ToastOpts>,
    stack: ToastStack,
    /// False while the shell shows another area.
    pub drawn: bool,
    /// The web views, in a build that has them; the test plays their host.
    pub views: Option<Views>,
    /// Paths handed to the file manager and to the system's browser.
    pub outside: Arc<Mutex<Vec<String>>>,
    /// What those two answer.
    pub outside_works: Arc<AtomicBool>,
}

/// The panel as the shell draws it: the head's buttons, then the rest.
pub fn panel(ui: &mut egui::Ui, area: &mut dyn Area, ctx: &AreaCtx<'_>) {
    let ground = egui::Frame::new().fill(ctx.palette().color("bg-1").expect("bg-1"));
    egui::CentralPanel::default().frame(ground).show(ui, |ui| {
        let width = ui.available_width();
        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(vec2(width, 39.0), right, |ui| area.head_ui(ui, ctx));
        area.ui(ui, ctx);
    });
}

pub fn harness_at(theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let state = State {
        area: PreviewArea::default(),
        requests: Requests::default(),
        engine: Fake::default(),
        palette: theme::palette(theme_id).expect("theme"),
        toasts: Vec::new(),
        stack: ToastStack::default(),
        drawn: true,
        views: None,
        outside: Arc::default(),
        outside_works: Arc::new(AtomicBool::new(true)),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            theme::apply(ui.ctx(), s.palette);
            let time = ui.input(|i| i.time);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine).with_time(time);
            s.area.background(&ctx);
            if let Some(views) = &s.views {
                desktop(views, s).install(ui.ctx());
            }
            s.area.titlebar_chip_ui(ui, &ctx);
            if s.drawn {
                panel(ui, &mut s.area, &ctx);
            }
            for toast in s.requests.take_toasts() {
                s.stack.push(toast.clone());
                s.toasts.push(toast);
            }
            s.stack.show(ui.ctx(), s.palette);
        },
        state,
    );
    h.run_steps(3);
    h
}

fn desktop(views: &Views, s: &State) -> Desktop {
    let call = |tag: &'static str| -> PathCall {
        let (log, works) = (Arc::clone(&s.outside), Arc::clone(&s.outside_works));
        Arc::new(move |path| {
            log.lock().expect("log").push(format!("{tag} {path}"));
            works.load(Ordering::SeqCst)
        })
    };
    Desktop {
        views: Some(views.clone()),
        show_in_folder: call("folder"),
        open_file: call("open"),
    }
}

/// The panel in the desktop app, with web views the test answers for.
pub fn with_web(theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let mut h = harness_at(theme_id, size);
    h.state_mut().views = Some(Views::default());
    h.run_steps(2);
    h
}

pub fn harness() -> Harness<'static, State> {
    harness_at("lucid-dark", WIDE)
}

/// Hands the panel what another area would.
pub fn offer(h: &mut Harness<'static, State>, offer: Offer) {
    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    s.area.offer(offer, &ctx);
    h.run_steps(3);
}

pub fn agent(h: &mut Harness<'static, State>, path: &str) {
    offer(
        h,
        Offer::Agent {
            path: path.to_owned(),
            requested: false,
        },
    );
}

/// Types `path` in the path field and presses Open.
pub fn open(h: &mut Harness<'static, State>, path: &str) {
    let field = h.get_by_label("Open a local file");
    field.focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Open a local file").type_text(path);
    h.run_steps(2);
    h.get_by_label("Open").click();
    h.run_steps(3);
}

pub fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

pub fn has(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

pub fn path_field(h: &Harness<'static, State>) -> String {
    h.get_by_label("Open a local file")
        .value()
        .unwrap_or_default()
}

pub fn opened_area(h: &Harness<'static, State>) -> Option<AreaId> {
    h.state().requests.take_open()
}

/// Writes the four stills of the scene `set_up` builds, each passing the layout audit.
pub fn stills(row: &str, set_up: impl Fn(&mut Harness<'static, State>)) {
    stills_over(row, set_up, |_| {});
}

/// [`stills`] with a popup `over` opened after the audit: a popup covers what is beneath it by
/// design, which the audit would read as boxes touching.
pub fn stills_over(
    row: &str,
    set_up: impl Fn(&mut Harness<'static, State>),
    over: impl Fn(&mut Harness<'static, State>),
) {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (size, tag) in [(WIDE, "wide"), (vec2(NARROW.x, NARROW.y), "narrow")] {
            let mut h = harness_at(theme_id, size);
            set_up(&mut h);
            h.run_steps(5);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
            over(&mut h);
            h.run_steps(5);
            let name = format!("{row}-after-{theme_id}-{tag}");
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            let to = egui_kittest::SnapshotOptions::new().output_path(out);
            h.snapshot_options(&name, &to);
            results.extend(h.take_snapshot_results());
        }
    }
}
