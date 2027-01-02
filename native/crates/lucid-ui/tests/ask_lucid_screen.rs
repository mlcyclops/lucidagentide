// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What goes with a question besides its words: the screen's text and a picture with every input
//! painted over (WORKSPACE-228 to WORKSPACE-231), driven through the mounted panel, the Mini
//! Lucid card and the shell, with the after stills.

#![expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::missing_assert_message,
    reason = "test pixel arithmetic over small, known sizes"
)]

use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Color32, Key, Rect, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::ask_lucid::AskLucid;
use lucid_ui::areas::ask_lucid::screen::{MASK_COLOR, PICTURE_KEY};
use lucid_ui::areas::ask_lucid::wire::ASK_PATH;
use lucid_ui::areas::settings::SettingsArea;
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineReply, MemPrefs, Method, Requests, UiPrefs,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::{Value as Json, json};

const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const WIDE: Vec2 = Vec2::new(1000.0, 640.0);
const NARROW: Vec2 = Vec2::new(620.0, 640.0);
const TYPED: &str = "hunter2 typed secret";
const NOTE: &str = "Quarterly numbers are below";
const KEY_ON_SCREEN: &str = "sk-abcdefghijklmnopqrstuvwxyz123456";

/// Keeps every posted question and answers it as the engine does when a picture went.
#[derive(Debug, Default, Clone)]
struct Fake(Arc<Mutex<Vec<String>>>);

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.method == Method::Post && call.path == ASK_PATH {
            let body = call.body.expect("a body");
            let picture = if body.contains("\"shot\":") {
                "sent"
            } else {
                "off"
            };
            self.0.lock().expect("lock").push(body);
            let data = json!({"ok": true, "reply": "You are looking at the quarterly numbers.",
                "model": "claude-haiku-4-5", "picture": picture,
                "seen": {"lanes": 0, "tasks": 0, "hits": 0, "screen": 2}, "withheld": []});
            reply(Ok(format!("{}\n", json!({"type": "reply", "data": data}))));
        } else {
            reply(Ok("{}".to_owned()));
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn asked(&self) -> Json {
        let bodies = self.0.lock().expect("lock");
        assert_eq!(bodies.len(), 1, "one question posted");
        serde_json::from_str(&bodies[0]).expect("json")
    }
}

/// A window with a field the user typed into beside Ask Lucid.
struct App {
    ask: AskLucid,
    settings: Option<SettingsArea>,
    typed: String,
    cover: bool,
    /// More rows than the text view holds, with a key in the last one.
    report: bool,
    field: Rect,
    note: Rect,
    engine: Fake,
    prefs: MemPrefs,
    requests: Requests,
    palette: &'static Palette,
}

fn app_ui(ui: &mut egui::Ui, app: &mut App) {
    theme::apply(ui.ctx(), app.palette);
    let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine).with_prefs(&app.prefs);
    app.ask.background(&ctx);
    if let Some(settings) = &mut app.settings {
        settings.ui(ui, &ctx);
        return;
    }
    egui::Panel::left("work")
        .exact_size(ui.available_width() * 0.4)
        .show(ui, |ui| {
            app.note = ui.label(NOTE).rect;
            let label = ui.label("Token").id;
            app.field = ui
                .text_edit_singleline(&mut app.typed)
                .labelled_by(label)
                .rect;
            if app.report {
                for row in 0..24 {
                    let words = "region by region, quarter by quarter, ".repeat(3);
                    ui.add(egui::Label::new(format!("row {row} {words}")).extend());
                }
                ui.add(egui::Label::new(KEY_ON_SCREEN).extend());
            }
        });
    egui::CentralPanel::default().show(ui, |ui| app.ask.show(ui, &ctx));
    if app.cover {
        egui::Window::new("Delete the workspace?")
            .fixed_pos(egui::pos2(0.0, 0.0))
            .fixed_size(egui::vec2(260.0, 160.0))
            .show(ui.ctx(), |ui| ui.label("This cannot be undone."));
    }
}

fn harness(palette: &'static Palette, size: Vec2) -> Harness<'static, App> {
    let app = App {
        ask: AskLucid::new(),
        settings: None,
        typed: TYPED.to_owned(),
        cover: false,
        report: false,
        field: Rect::NOTHING,
        note: Rect::NOTHING,
        engine: Fake::default(),
        prefs: MemPrefs::default(),
        requests: Requests::default(),
        palette,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(app_ui, app);
    h.run();
    h
}

fn ask<S>(h: &mut Harness<'_, S>) {
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("What am I looking at?");
    h.run();
    h.key_press(Key::Enter);
    for _ in 0..6 {
        h.step();
    }
}

/// The picture of the body, decoded.
fn sent_picture(body: &Json) -> egui::ColorImage {
    let shot = &body["shot"];
    assert_eq!(shot["mime"], "image/png");
    let data = base64(shot["data"].as_str().expect("data"));
    let mut reader = png::Decoder::new(std::io::Cursor::new(data))
        .read_info()
        .expect("png");
    let mut rgb = vec![0; reader.output_buffer_size().expect("size")];
    let info = reader.next_frame(&mut rgb).expect("frame");
    let size = [info.width as usize, info.height as usize];
    assert_eq!(shot["width"], size[0]);
    assert_eq!(shot["height"], size[1]);
    egui::ColorImage::from_rgb(size, &rgb)
}

fn base64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let (mut acc, mut bits, mut out) = (0_u32, 0, Vec::new());
    for c in text.bytes().filter(|c| *c != b'=') {
        acc = (acc << 6) | u32::from(value(c));
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// The pixels of `rect` (points of a `window` wide harness) in `image`.
fn pixels(image: &egui::ColorImage, rect: Rect, window: Vec2) -> Vec<Color32> {
    let scale = image.width() as f32 / window.x;
    let r = Rect::from_min_max(
        (rect.min.to_vec2() * scale).to_pos2(),
        (rect.max.to_vec2() * scale).to_pos2(),
    );
    let mut out = Vec::new();
    for y in r.min.y.ceil() as usize..r.max.y.floor() as usize {
        for x in r.min.x.ceil() as usize..r.max.x.floor() as usize {
            out.push(image.pixels()[y * image.width() + x]);
        }
    }
    assert!(!out.is_empty(), "an empty rect {rect:?}");
    out
}

#[test]
fn sent_image_has_input_rects_blanked() {
    let mut h = harness(theme::lucid_dark(), WIDE);
    ask(&mut h);
    let body = h.state().engine.asked();
    let image = sent_picture(&body);
    let field = h.state().field;
    assert!(
        pixels(&image, field, WIDE).iter().all(|p| *p == MASK_COLOR),
        "the typed field is painted over"
    );
    assert!(
        pixels(&image, h.state().note, WIDE)
            .iter()
            .any(|p| *p != MASK_COLOR),
        "the rest is drawn"
    );
    // Ask Lucid's own panel is painted over too.
    let own = Rect::from_min_max(egui::pos2(500.0, 100.0), egui::pos2(900.0, 500.0));
    assert!(pixels(&image, own, WIDE).iter().all(|p| *p == MASK_COLOR));

    let text = body["screen"].to_string();
    assert!(text.contains(NOTE), "{text}");
    assert!(
        !text.contains("hunter2"),
        "typed text is never read: {text}"
    );
    assert!(
        !text.contains("What am I looking at?"),
        "Ask Lucid is not read: {text}"
    );
    assert!(text.contains("The window is 1000 by 640 pixels."));
    assert!(h.query_by_label_contains("with a picture").is_some());
}

#[test]
fn a_dialog_is_read_first_and_hides_what_it_covers() {
    let mut h = harness(theme::lucid_dark(), WIDE);
    h.state_mut().cover = true;
    h.run();
    ask(&mut h);
    let screen = &h.state().engine.asked()["screen"];
    assert_eq!(screen["surfaces"][0]["kind"], "Dialog", "{screen}");
    let text = screen.to_string();
    assert!(text.contains("This cannot be undone."), "{text}");
    assert!(
        !text.contains(NOTE),
        "covered text is not on screen: {text}"
    );
}

#[test]
fn a_key_below_what_the_text_view_holds_is_still_noticed() {
    let mut h = harness(theme::lucid_dark(), WIDE);
    h.state_mut().report = true;
    h.run();
    ask(&mut h);
    let screen = &h.state().engine.asked()["screen"];
    assert!(!screen.to_string().contains(KEY_ON_SCREEN), "{screen}");
    assert_eq!(screen["noPicture"], true, "{screen}");
}

#[test]
fn setting_off_in_the_mini_lucid_card_sends_no_picture() {
    let mut h = harness(theme::lucid_dark(), WIDE);
    let mut settings = SettingsArea::default();
    settings.open_to("miniLucid");
    h.state_mut().settings = Some(settings);
    h.run();
    let switch = |h: &mut Harness<'_, App>| {
        h.get_by_role_and_label(Role::CheckBox, "Lucid may look at a picture of the screen")
            .click();
        h.run();
    };
    h.get_by_role_and_label(Role::CheckBox, "Lucid may look at a picture of the screen")
        .scroll_to_me();
    h.run();
    switch(&mut h);
    assert_eq!(h.state().prefs.get(PICTURE_KEY).as_deref(), Some("0"));
    switch(&mut h);
    assert_eq!(h.state().prefs.get(PICTURE_KEY), None);
    switch(&mut h);
    h.state_mut().settings = None;
    h.run();
    ask(&mut h);
    let body = h.state().engine.asked();
    assert!(body.get("shot").is_none(), "no picture");
    assert!(body["screen"].is_object(), "the text view still goes");
}

#[test]
fn the_shell_names_the_regions_lucid_reads() {
    let engine = Fake::default();
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_nav(shell.nav().open(AreaId::AskLucid));
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    ask(&mut h);
    let body = engine.asked();
    let kinds: Vec<&str> = body["screen"]["surfaces"]
        .as_array()
        .expect("surfaces")
        .iter()
        .filter_map(|s| s["kind"].as_str())
        .collect();
    for kind in ["Navigation rail", "Inspector", "Title bar"] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    assert!(body["shot"].is_object());
}

fn shot<S>(h: &mut Harness<'_, S>, name: &str, results: &mut SnapshotResults) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(EVIDENCE));
    results.extend(h.take_snapshot_results());
}

#[test]
fn evidence_snapshots() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (size, width) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let palette = theme::palette(theme_id).expect("theme");
            let name = |row: &str| format!("{row}-after-{theme_id}-{width}");

            let mut h = harness(palette, size);
            ask(&mut h);
            h.run();
            shot(&mut h, &name("WORKSPACE-228"), &mut results);

            // The picture itself, as posted.
            let image = sent_picture(&h.state().engine.asked());
            let mut texture = None;
            let mut sent = Harness::builder().with_size(size).build_ui(move |ui| {
                let texture = texture.get_or_insert_with(|| {
                    ui.ctx()
                        .load_texture("sent", image.clone(), egui::TextureOptions::NEAREST)
                });
                // One image pixel per screen pixel: scaled text differs between GPU backends.
                let at = Rect::from_min_size(egui::Pos2::ZERO, texture.resolution_vec2());
                ui.painter().with_clip_rect(at).image(
                    texture.id(),
                    at,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            });
            sent.run();
            shot(&mut sent, &name("WORKSPACE-230"), &mut results);

            let mut h = harness(palette, size);
            let mut settings = SettingsArea::default();
            settings.open_to("miniLucid");
            h.state_mut().settings = Some(settings);
            h.run();
            h.get_by_role_and_label(Role::CheckBox, "Lucid may look at a picture of the screen")
                .scroll_to_me();
            h.run();
            shot(&mut h, &name("WORKSPACE-231"), &mut results);
        }
    }
    results.unwrap();
}
