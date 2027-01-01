// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview panel drawn through the UI against a fake engine.

mod preview_fake;

use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use egui::accesskit::Role;
use egui::{Event, Modifiers, MouseWheelUnit, TouchPhase, Vec2, vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{
    self, Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::json;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(520.0, 640.0);
const MD: &str = "# Release report\n\nThe run finished with **no failures** and\none warning.\n\n## Results\n\n| Suite | Tests | Time |\n|---|---:|---:|\n| unit | 412 | 8s |\n| ui | 96 | 41s |\n\n- [x] build\n- [ ] publish\n\n```sh\ncargo test --workspace\n```\n\n<script>alert(1)</script>\n\n[bad](javascript:alert(2)) and [good](https://example.com)\n";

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

/// Answers `/api/preview/file` by the requested name.
#[derive(Debug, Clone, Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
    edited: bool,
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call.path.clone());
        let file = |kind: &str, label: &str, html: &str| json!({"ok": true, "data": {"kind": kind, "label": label, "html": html, "mime": "x"}});
        let refused = |why: &str| json!({"ok": false, "error": why});
        let path = call.path.as_str();
        let body = if path.ends_with("report.md") {
            let extra = if self.calls.lock().map_or(0, |c| c.len()) > 1 && self.edited {
                "\nEdited since.\n"
            } else {
                ""
            };
            file("markdown", "report.md", &format!("{MD}{extra}"))
        } else if path.ends_with("data.json") {
            file(
                "text",
                "data.json",
                "{\n  \"passed\": 508,\n  \"failed\": 0\n}",
            )
        } else if path.ends_with("chart.png") {
            json!({"ok": true, "data": {"kind": "image", "label": "chart.png", "html": "", "mime": "image/png", "bytes": png()}})
        } else if path.ends_with("big.log") {
            file(
                "text",
                "big.log",
                &"0123456789 request served\n".repeat(60_000),
            )
        } else if path.ends_with("app.html") {
            file("html", "app.html", "<h1>x</h1>")
        } else if path.ends_with("huge.log") {
            refused("file too large to preview (over 5 MB)")
        } else if path.ends_with("down.md") {
            reply(Err(EngineError::Failed("HTTP 500".into())));
            return;
        } else if path.ends_with("slow.md") {
            return;
        } else {
            refused("file not found or unreadable")
        };
        reply(Ok(body.to_string()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    area: Box<dyn Area>,
    requests: Requests,
    engine: Fake,
    palette: &'static Palette,
}

fn harness_full(engine: Fake, theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let state = State {
        area: areas::create(AreaId::Preview),
        requests: Requests::default(),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
            preview_fake::panel(ui, s.area.as_mut(), &ctx);
        },
        state,
    );
    h.run();
    h
}

fn harness() -> Harness<'static, State> {
    harness_full(Fake::default(), "lucid-dark", WIDE)
}

fn open(h: &mut Harness<'static, State>, path: &str) {
    let field = h.get_by_role(Role::TextInput);
    field.focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.get_by_role(Role::TextInput).type_text(path);
    h.run();
    h.get_by_label("Open").click();
    h.run();
}

fn has(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn calls(h: &Harness<'static, State>) -> Vec<String> {
    h.state()
        .engine
        .calls
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

#[test]
fn the_empty_panel_says_what_to_do_and_asks_nothing() {
    let h = harness();
    assert!(has(&h, "Open a local file to preview it here"));
    assert_eq!(calls(&h), Vec::<String>::new());
}

#[test]
fn markdown_renders_headings_table_tasks_and_code() {
    let mut h = harness();
    open(&mut h, "/tmp/my docs/report.md");
    assert_eq!(
        calls(&h),
        ["/api/preview/file?path=%2Ftmp%2Fmy%20docs%2Freport.md"]
    );
    for text in [
        "Release report",
        "Results",
        "Suite",
        "412",
        "cargo test --workspace",
        "report.md",
    ] {
        assert!(has(&h, text), "{text}");
    }
    assert!(!has(&h, "# Release"), "rendered, not source");
    // Raw HTML stays visible text, an unsafe link is plain text.
    assert!(has(&h, "<script>alert(1)</script>"));
    assert!(h.query_by_role_and_label(Role::Link, "bad").is_none());
    assert!(h.query_by_role_and_label(Role::Link, "good").is_some());
    assert_eq!(h.query_all_by_role(Role::CheckBox).count(), 2);
}

#[test]
fn enter_in_the_path_field_opens_it() {
    let mut h = harness();
    let field = h.get_by_role(Role::TextInput);
    field.focus();
    h.run();
    h.get_by_role(Role::TextInput).type_text("/tmp/data.json");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(has(&h, "\"passed\": 508"));
}

#[test]
fn text_is_shown_as_source_and_a_quoted_path_is_unquoted() {
    let mut h = harness();
    open(&mut h, "  \"/tmp/data.json\"  ");
    assert_eq!(calls(&h), ["/api/preview/file?path=%2Ftmp%2Fdata.json"]);
    assert!(has(&h, "\"passed\": 508"));
}

#[test]
fn an_image_is_drawn_at_its_size_and_zooms() {
    let mut h = harness();
    open(&mut h, "file:///tmp/chart.png");
    let width = |h: &Harness<'static, State>| h.get_by_role(Role::Image).rect().width();
    let top = h.get_by_role(Role::Image).rect().top();
    assert!(top < 140.0, "right under the path row: {top}");
    assert!((width(&h) - 360.0).abs() < 1.0, "{}", width(&h));
    // No white slab under the picture.
    let picture = h.get_by_role(Role::Image).rect();
    let shot = h.render().expect("renders");
    let at = picture.center_bottom() + vec2(0.0, 40.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a point on the screen is a small positive number"
    )]
    let below = shot.get_pixel(at.x as u32, at.y as u32);
    assert_ne!(below.0, [255, 255, 255, 255], "white below the picture");
    h.get_by_label("+").click();
    h.run();
    assert!(has(&h, "110%"));
    assert!((width(&h) - 396.0).abs() < 1.0, "{}", width(&h));
    h.get_by_label("-").click();
    h.run();
    h.get_by_label("-").click();
    h.run();
    assert!(has(&h, "90%"));
    h.get_by_label("90%").click();
    h.run();
    assert!(has(&h, "100%"));
    h.get_by_label("+").click();
    h.run();
    h.get_by_label("Fit").click();
    h.run();
    assert!(has(&h, "100%"));
    assert!((width(&h) - 360.0).abs() < 1.0);
}

fn wheel(h: &mut Harness<'static, State>, unit: MouseWheelUnit, y: f32, modifiers: Modifiers) {
    h.input_mut().events.push(Event::MouseWheel {
        unit,
        delta: vec2(0.0, y),
        phase: TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers,
    });
    // Steps, not `run`: a tooltip under the pointer keeps repainting while it fades in.
    h.run_steps(3);
}

#[test]
fn ctrl_wheel_steps_once_per_notch_and_trackpad_travel_adds_up() {
    let mut h = harness();
    open(&mut h, "/tmp/data.json");
    h.hover_at(egui::pos2(400.0, 400.0));
    h.run();
    wheel(&mut h, MouseWheelUnit::Line, 1.0, Modifiers::NONE);
    assert!(has(&h, "100%"), "a plain wheel scrolls");
    wheel(&mut h, MouseWheelUnit::Line, 1.0, Modifiers::COMMAND);
    assert!(has(&h, "110%"));
    for _ in 0..3 {
        wheel(&mut h, MouseWheelUnit::Point, -30.0, Modifiers::COMMAND);
    }
    assert!(has(&h, "110%"), "90 px is under a step");
    wheel(&mut h, MouseWheelUnit::Point, -30.0, Modifiers::COMMAND);
    assert!(has(&h, "100%"));
    let group = h.get_by_label("Fit").rect().center();
    h.hover_at(group);
    h.run();
    wheel(&mut h, MouseWheelUnit::Line, 1.0, Modifiers::NONE);
    assert!(has(&h, "110%"), "over the zoom group no modifier is needed");
}

#[test]
fn a_large_log_is_cut_with_a_note() {
    let mut h = harness();
    open(&mut h, "/tmp/big.log");
    h.hover_at(egui::pos2(600.0, 400.0));
    h.run();
    wheel(&mut h, MouseWheelUnit::Point, -1.0e7, Modifiers::NONE);
    h.run_steps(20);
    assert!(has(&h, "[truncated at 1024 KB of 1523 KB]"));
}

#[test]
fn failures_say_why() {
    let mut h = harness();
    for (path, text) in [
        (
            "/tmp/huge.log",
            "Can't preview this file - file too large to preview (over 5 MB).",
        ),
        (
            "/tmp/gone.md",
            "Can't preview this file - file not found or unreadable.",
        ),
        ("/tmp/down.md", "HTTP 500"),
        (
            "notes.md",
            "Can't preview that - not a local file or http(s) URL.",
        ),
        ("https://example.com/x", "Remote pages need the web view"),
        (
            "/tmp/app.html",
            "app.html is a web page. It needs the web view",
        ),
        ("/tmp/slow.md", "Loading slow.md\u{2026}"),
    ] {
        open(&mut h, path);
        assert!(has(&h, text), "{path}: {text}");
    }
}

#[test]
fn opening_the_same_file_again_reads_it_again() {
    let engine = Fake {
        edited: true,
        ..Fake::default()
    };
    let mut h = harness_full(engine, "lucid-dark", WIDE);
    open(&mut h, "/tmp/report.md");
    assert!(!has(&h, "Edited since."));
    open(&mut h, "/tmp/report.md");
    assert!(has(&h, "Edited since."));
    assert_eq!(calls(&h).len(), 2);
}

/// Writes the four stills of one opened path, each passing the layout audit.
fn stills(row: &str, path: &str) {
    stills_scrolled(row, path, 0.0);
}

/// [`stills`] after scrolling the document `down` points.
fn stills_scrolled(row: &str, path: &str, down: f32) {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (size, tag) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let mut h = harness_full(Fake::default(), theme_id, size);
            if !path.is_empty() {
                open(&mut h, path);
            }
            if down > 0.0 {
                h.hover_at(egui::pos2(size.x / 2.0, size.y / 2.0));
                wheel(&mut h, MouseWheelUnit::Point, -down, Modifiers::NONE);
                h.run_steps(20);
            }
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme_id} {tag}: {report:?}");
            let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
            results.extend(h.take_snapshot_results());
        }
    }
}

#[test]
fn stills_of_markdown() {
    stills("094", "/home/n/project/report.md");
}

#[test]
fn stills_of_an_image() {
    stills("090", "/home/n/project/chart.png");
}

#[test]
fn stills_of_text() {
    stills("096", "/home/n/project/data.json");
}

#[test]
fn stills_of_the_truncation_note() {
    stills_scrolled("097", "/home/n/project/big.log", 1.0e7);
}

#[test]
fn stills_of_the_empty_panel() {
    stills("134", "");
}

#[test]
fn stills_of_too_large() {
    stills("098", "/home/n/project/huge.log");
}

#[test]
fn stills_of_not_a_file() {
    stills("133", "notes.md");
}
