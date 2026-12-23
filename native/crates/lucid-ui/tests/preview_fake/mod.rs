// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fake engine and harness the `preview_*` tests share.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test target uses its own part of the harness"
)]

use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use egui::{Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::preview::{Offer, PreviewArea};
use lucid_ui::areas::{Area, AreaCtx, AreaId, Engine, EngineCall, EngineReply, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastStack};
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
            "page.html" => found("html", 120),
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
        let name = call.path.rsplit("%2F").next().unwrap_or_default();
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
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            theme::apply(ui.ctx(), s.palette);
            let time = ui.input(|i| i.time);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine).with_time(time);
            s.area.background(&ctx);
            egui::CentralPanel::default().show(ui, |ui| {
                s.area.titlebar_chip_ui(ui, &ctx);
                if s.drawn {
                    s.area.ui(ui, &ctx);
                }
            });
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
