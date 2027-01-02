// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ask Lucid attachments: the pure rules against values the TypeScript produced
//! (`native/fixtures/lucid-ui/ask_lucid/attach_golden.json`, from `attach_gen.ts`), then the panel
//! driven through its widgets against a fake engine: the "+" menu, dropped and pasted images, the
//! file tray on `POST /api/attachments`, the notes under a reply, plus snapshot evidence.

mod double_press;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Color32, ColorImage, DroppedFile, Event, HoveredFile, Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::ask_lucid::AskLucid;
use lucid_ui::areas::ask_lucid::attach::{
    self, MENU_LABEL, OFF_REASON, PLUS_LABEL, POLICY_PATH, REMOVE_IMAGE, REMOVE_PATH, STAGE_PATH,
    STILL_STAGING,
};
use lucid_ui::areas::ask_lucid::image_card::{
    ActionImage, ImageCardState, ImageModelsView, image_card_state, image_for_action,
    path_break_parts, path_file_name, read_saved_image_model,
};
use lucid_ui::areas::ask_lucid::wire::ASK_PATH;
use lucid_ui::areas::chat::composer::attach_menu::PATH_FIELD_FILES;
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineReply, FileDialog, FileDialogResult, Method,
    Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::Value as Json;

const GOLDEN: &str = include_str!("../../../fixtures/lucid-ui/ask_lucid/attach_golden.json");
const PANEL: &str = include_str!("../../../fixtures/lucid-ui/ask_lucid/panel_golden.json");
const WIDE: Vec2 = Vec2::new(900.0, 700.0);
const NARROW: Vec2 = Vec2::new(360.0, 700.0);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const POLICY_ON: &str =
    r#"{"ok":true,"data":{"enabled":true,"files":10,"bytes":26214400,"retentionDays":7}}"#;
const POLICY_OFF: &str =
    r#"{"ok":true,"data":{"enabled":false,"files":10,"bytes":26214400,"retentionDays":7}}"#;

fn golden() -> Json {
    serde_json::from_str(GOLDEN).expect("golden parses")
}

fn g_str(path: &[&str]) -> String {
    let mut v = golden();
    for k in path {
        v = v.get(*k).cloned().unwrap_or_else(|| panic!("{path:?}"));
    }
    v.as_str().expect("a string").to_owned()
}

fn answered_body() -> String {
    serde_json::from_str::<Json>(PANEL).expect("panel golden")["answered"]["body"]
        .as_str()
        .expect("body")
        .to_owned()
}

// ---------------------------------------------------------------- pure rules against the TS

#[test]
fn kinds_refusals_and_sizes_match_the_ts() {
    let g = golden();
    for k in g["kinds"].as_array().expect("kinds") {
        let name = k["name"].as_str().expect("name");
        let (kind, label) = attach::attach_kind_of(name);
        assert_eq!(attach::attach_ext(name), k["ext"], "{name}");
        assert_eq!(kind, k["kind"], "{name}");
        assert_eq!(label, k["label"], "{name}");
        assert_eq!(
            attach::attach_refusal(name),
            k["refusal"].as_str(),
            "{name}"
        );
    }
    for b in g["bytes"].as_array().expect("bytes") {
        let n = b["n"].as_f64().expect("n");
        assert_eq!(attach::format_bytes(n), b["s"], "{n}");
    }
}

#[test]
fn policy_is_clamped_and_fails_closed_as_the_ts() {
    for p in golden()["policies"].as_array().expect("policies") {
        let got = attach::effective_policy(Some(&p["in"]).filter(|v| !v.is_null()));
        let out = &p["out"];
        assert_eq!(got.enabled, out["enabled"], "{p}");
        assert_eq!(got.files, out["files"].as_f64().expect("files"), "{p}");
        assert_eq!(got.bytes, out["bytes"].as_f64().expect("bytes"), "{p}");
        assert_eq!(
            got.retention_days,
            out["retentionDays"].as_f64().expect("days"),
            "{p}"
        );
    }
}

#[test]
fn routing_notes_and_reply_lines_match_the_ts() {
    let g = golden();
    for r in g["routed"].as_array().expect("routed") {
        let (n, m) = (
            r["name"].as_str().expect("n"),
            r["mime"].as_str().expect("m"),
        );
        assert_eq!(attach::is_routed_image(n, m), r["routed"], "{n} {m}");
    }
    for f in g["folders"].as_array().expect("folders") {
        let n = usize::try_from(f["n"].as_u64().expect("n")).expect("small");
        assert_eq!(attach::folder_drop_note(n), f["note"]);
    }
    for s in g["shots"].as_array().expect("shots") {
        assert_eq!(attach::shot_skip_line(s["skip"].as_str()), s["line"]);
    }
    for a in g["attached"].as_array().expect("attached") {
        assert_eq!(attach::attached_line(a["attached"].as_str()), a["line"]);
    }
    assert_eq!(
        attach::non_image_note(1),
        "One file was not attached: Ask Lucid takes images (PNG, JPEG, WebP or GIF) here."
    );
    assert_eq!(
        attach::non_image_note(3),
        "3 files were not attached: Ask Lucid takes images (PNG, JPEG, WebP or GIF) here."
    );
}

#[test]
fn image_checks_match_accept_attachment() {
    let big = format!(
        "data:image/png;base64,{}",
        "A".repeat((12 * 1024 * 1024 + 3_usize).div_ceil(3) * 4)
    );
    for c in golden()["accept"].as_array().expect("accept") {
        let url = match c["url"].as_str().expect("url") {
            "big" => big.clone(),
            u => u.to_owned(),
        };
        let r = attach::accept_attachment(
            usize::try_from(c["count"].as_u64().expect("count")).expect("small"),
            url,
            "al_1".to_owned(),
            c["name"].as_str().expect("name"),
        );
        match r {
            Ok(a) => {
                assert_eq!(c["ok"], true, "{c}");
                assert_eq!(a.mime_type, c["mime"], "{c}");
                assert_eq!(Some(a.bytes), c["bytes"].as_f64(), "{c}");
                assert_eq!(a.name.as_deref(), c["kept"].as_str(), "{c}");
            }
            Err(why) => assert_eq!(why, c["reason"], "{c}"),
        }
    }
}

#[test]
fn empty_questions_name_what_is_attached() {
    assert_eq!(attach::question_text("  hi ", 2, 1), "hi");
    assert_eq!(
        attach::question_text("", 1, 3),
        "Look at the attached image."
    );
    assert_eq!(
        attach::question_text(" ", 2, 0),
        "Look at the attached images."
    );
    assert_eq!(attach::question_text("", 0, 1), "Read the attached file.");
    assert_eq!(attach::question_text("", 0, 2), "Read the attached files.");
    assert_eq!(attach::question_text("", 0, 0), "");
}

#[test]
fn stage_request_and_results_match_the_bridge_and_route() {
    let g = golden();
    let bytes: Vec<u8> = g["stageBytes"]
        .as_array()
        .expect("bytes")
        .iter()
        .map(|b| u8::try_from(b.as_u64().expect("byte")).expect("a byte"))
        .collect();
    assert_eq!(
        attach::stage_request("notes.md", &bytes, "", Some("/home/u/notes.md")),
        g_str(&["stageRequest"])
    );
    let ok = attach::parse_stage_result(Ok(g_str(&["stageOk"])))
        .expect("answered")
        .expect("staged");
    assert_eq!(ok.id, "att-0123456789abcdef01");
    assert_eq!((ok.kind.as_str(), ok.bytes), ("markdown", 29.0));
    assert_eq!(ok.source_path.as_deref(), Some("/home/u/notes.md"));
    assert_eq!(
        attach::parse_stage_result(Ok(g_str(&["stageRefused"]))),
        Some(Err("tool.exe: Programs cannot be attached.".to_owned()))
    );
    assert_eq!(
        attach::parse_stage_result(Ok(g_str(&["stageOff"]))),
        Some(Err(OFF_REASON.to_owned()))
    );
    assert_eq!(attach::parse_stage_result(Ok("not json".to_owned())), None);
}

#[test]
fn a_pasted_image_encodes_as_a_valid_png() {
    let img = ColorImage::new([3, 2], vec![Color32::from_rgb(10, 200, 30); 6]);
    let url = attach::png_data_url(&img);
    let a = attach::accept_attachment(0, url, "p".to_owned(), "").expect("accepted");
    assert_eq!(a.mime_type, "image/png");
    // 8 signature + IHDR 25 + IDAT (12 + 2 + 5 + 2*(1+3*4) + 4) + IEND 12
    assert_eq!(a.bytes, f64::from(8 + 25 + 12 + 2 + 5 + 26 + 4 + 12));
}

#[test]
fn image_card_rules_match_the_ts() {
    let g = golden();
    for c in g["card"].as_array().expect("card") {
        let view =
            (!c["view"].is_null()).then(|| ImageModelsView::from_json(&c["view"]).expect("view"));
        let got = image_card_state(view.as_ref(), c["saved"].as_str());
        let want = &c["state"];
        match got {
            ImageCardState::None { line, settings } => {
                assert_eq!(want["kind"], "none", "{c}");
                assert_eq!(line, want["line"].as_str().expect("line"));
                assert_eq!(settings, want["settings"]);
            }
            ImageCardState::Choice { option, others } => {
                assert_eq!(want["kind"], "choice", "{c}");
                assert_eq!(option.id, want["option"]["id"].as_str().expect("id"));
                assert_eq!(
                    Some(others),
                    want["others"]
                        .as_u64()
                        .and_then(|o| usize::try_from(o).ok())
                );
            }
            ImageCardState::Ask { options } => {
                assert_eq!(want["kind"], "ask", "{c}");
                let ids: Vec<&str> = options.iter().map(|o| o.id.as_str()).collect();
                let want_ids: Vec<&str> = want["options"]
                    .as_array()
                    .expect("options")
                    .iter()
                    .map(|o| o["id"].as_str().expect("id"))
                    .collect();
                assert_eq!(ids, want_ids);
                assert!(options[0].recommended);
            }
            other => panic!("{other:?}"),
        }
    }
    for s in g["saved"].as_array().expect("saved") {
        let v = s["value"].as_str().expect("value");
        assert_eq!(read_saved_image_model(Some(v)), s["read"].as_str(), "{v}");
    }
    assert_eq!(read_saved_image_model(None), None);
    let urls: Vec<std::sync::Arc<str>> = [
        "data:image/png;base64,iVBORw0KGgo=",
        "data:image/jpg;base64,/9j/4AA=",
        "data:text/html;base64,PGI+",
    ]
    .map(std::sync::Arc::from)
    .to_vec();
    for a in g["action"].as_array().expect("action") {
        let n = a["n"].as_f64().expect("n");
        let list = if n > 2.5 { &urls[..] } else { &urls[..2] };
        match image_for_action(Some(list), n) {
            ActionImage::Ok { data, mime_type } => {
                assert_eq!(data, a["r"]["data"].as_str().expect("data"));
                assert_eq!(mime_type, a["r"]["mimeType"].as_str().expect("mime"));
            }
            ActionImage::Err(e) => assert_eq!(e, a["r"]["error"].as_str().expect("error")),
            other => panic!("{other:?}"),
        }
    }
    assert!(matches!(image_for_action(None, 1.0), ActionImage::Err(_)));
    for p in g["paths"].as_array().expect("paths") {
        let path = p["path"].as_str().expect("path");
        let want: Vec<&str> = p["parts"]
            .as_array()
            .expect("parts")
            .iter()
            .map(|s| s.as_str().expect("part"))
            .collect();
        assert_eq!(path_break_parts(path), want, "{path}");
        assert_eq!(path_break_parts(path).concat(), path);
        assert_eq!(path_file_name(path), p["name"].as_str().expect("name"));
    }
}

// ---------------------------------------------------------------- the panel

/// Answers each path with its body (or holds the reply when the body is None) and records calls.
#[derive(Default)]
struct Fake {
    bodies: HashMap<&'static str, Option<String>>,
    calls: Mutex<Vec<EngineCall>>,
    held: Mutex<Vec<(String, EngineReply)>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        self.calls.lock().expect("lock").push(call);
        match self.bodies.get(path.as_str()) {
            Some(Some(b)) => reply(Ok(b.clone())),
            Some(None) => self.held.lock().expect("lock").push((path, reply)),
            None => reply(Ok(r#"{"ok":true,"data":{"removed":true}}"#.to_owned())),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn new(routes: &[(&'static str, Option<&str>)]) -> Self {
        Self {
            bodies: routes
                .iter()
                .map(|(p, b)| (*p, b.map(str::to_owned)))
                .collect(),
            ..Self::default()
        }
    }

    fn release(&self, path: &str, body: &str) {
        let mut held = self.held.lock().expect("lock");
        let (now, later): (Vec<_>, Vec<_>) = held.drain(..).partition(|(p, _)| p == path);
        *held = later;
        drop(held);
        for (_, r) in now {
            r(Ok(body.to_owned()));
        }
    }

    fn calls_to(&self, method: Method, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.method == method && c.path == path)
            .map(|c| c.body.clone().unwrap_or_default())
            .collect()
    }
}

struct App {
    panel: AskLucid,
    engine: Fake,
    requests: Requests,
    palette: &'static Palette,
}

fn harness_with(engine: Fake, palette: &'static Palette, size: Vec2) -> Harness<'static, App> {
    let app = App {
        panel: AskLucid::new(),
        engine,
        requests: Requests::default(),
        palette,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut App| {
            theme::apply(ui.ctx(), app.palette);
            let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine);
            app.panel.show(ui, &ctx);
        },
        app,
    );
    h.run();
    h
}

fn harness(engine: Fake) -> Harness<'static, App> {
    harness_with(engine, theme::lucid_dark(), WIDE)
}

/// The usual engine: attachments on, staging answered, the question answered.
fn engine() -> Fake {
    Fake::new(&[
        (POLICY_PATH, Some(POLICY_ON)),
        (STAGE_PATH, Some(&g_str(&["stageOk"]))),
        (ASK_PATH, Some(&answered_body())),
    ])
}

#[derive(Debug)]
struct File {
    path: PathBuf,
    bytes: Vec<u8>,
}

impl DroppedFile for File {
    fn path(&self) -> &Path {
        &self.path
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Ok(self.bytes.clone())
    }
}

fn drop_files(h: &mut Harness<'_, App>, files: &[(&str, Vec<u8>)]) {
    for (path, bytes) in files {
        h.input_mut().dropped_files.push(Arc::new(File {
            path: PathBuf::from(path),
            bytes: bytes.clone(),
        }));
    }
    h.run();
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

/// Steps until `done`: files are read on threads of their own. egui's clock is held meanwhile, so
/// that how long a read takes does not move the picture a snapshot takes.
fn until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&Harness<'_, App>) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    let now = h.ctx.input(|i| i.time);
    let hold = |h: &mut Harness<'_, App>| {
        h.input_mut().time = Some(now);
        h.step();
    };
    while !done(h) {
        assert!(Instant::now() < end, "{what} never came");
        std::thread::sleep(Duration::from_millis(5));
        hold(h);
    }
    // A note that came in this frame is drawn in the next.
    hold(h);
    // The clock runs on from here: a set time stays set.
    h.input_mut().time = None;
}

/// Steps until `label` is there.
fn shows(h: &mut Harness<'_, App>, label: &str) {
    until(h, label, |h| h.query_by_label(label).is_some());
}

/// Steps until `count` image chips are on the bar.
fn images_until(h: &mut Harness<'_, App>, count: usize) {
    until(h, "the images", |h| {
        h.query_all_by_label(REMOVE_IMAGE).count() == count
    });
}

/// Steps until `count` files were posted to the engine.
fn staged_until(h: &mut Harness<'_, App>, count: usize) {
    until(h, "the upload", |h| {
        h.state().engine.calls_to(Method::Post, STAGE_PATH).len() == count
    });
}

fn ask_button(h: &mut Harness<'_, App>) {
    h.get_by_role_and_label(Role::Button, "Ask").click();
    h.run();
}

fn has_label(h: &Harness<'_, App>, text: &str) -> bool {
    h.query_by_label(text).is_some()
}

#[test]
fn plus_shows_only_when_the_policy_allows_and_its_menu_opens_knowledge() {
    let h = harness(Fake::new(&[(POLICY_PATH, Some(POLICY_OFF))]));
    assert!(h.query_by_label(PLUS_LABEL).is_none(), "policy off hides +");
    // An engine that does not answer reads as off.
    let h = harness(Fake::new(&[(POLICY_PATH, Some("not json"))]));
    assert!(h.query_by_label(PLUS_LABEL).is_none());

    let mut h = harness(engine());
    h.get_by_label(PLUS_LABEL).click();
    h.run();
    assert!(has_label(&h, "Add files or photos"));
    // Escape closes the menu, not the panel.
    h.key_press(Key::Escape);
    h.run();
    assert!(!has_label(&h, "Add files or photos"), "{MENU_LABEL} closed");
    assert!(h.state().panel.is_open());
    h.get_by_label(PLUS_LABEL).click();
    h.run();
    h.get_by_label("Knowledge").click();
    h.run();
    assert_eq!(h.state().requests.take_open(), Some(AreaId::KnowledgeFlat));
}

#[test]
fn a_dropped_image_is_a_chip_and_goes_with_the_next_question_only() {
    let mut h = harness(engine());
    drop_files(&mut h, &[("/home/u/shot.png", PNG.to_vec())]);
    images_until(&mut h, 1);
    ask_button(&mut h);
    let asks = h.state().engine.calls_to(Method::Post, ASK_PATH);
    let body: Json = serde_json::from_str(&asks[0]).expect("json");
    assert_eq!(body["text"], "Look at the attached image.");
    assert_eq!(
        body["images"][0],
        format!("data:image/png;base64,{}", attach::base64(PNG))
    );
    assert!(!has_label(&h, REMOVE_IMAGE), "the chip left the bar");
    assert!(has_label(&h, "Look at the attached image."));
    // The next question goes without it.
    h.state_mut().engine.calls.lock().expect("lock").clear();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("and now?");
    h.run();
    ask_button(&mut h);
    let asks = h.state().engine.calls_to(Method::Post, ASK_PATH);
    assert!(!asks[0].contains("\"images\""));
}

#[test]
fn an_image_chip_is_removed_with_its_button() {
    let mut h = harness(engine());
    drop_files(
        &mut h,
        &[("/a.png", PNG.to_vec()), ("/b.gif", PNG.to_vec())],
    );
    images_until(&mut h, 2);
    h.query_all_by_label(REMOVE_IMAGE)
        .next()
        .expect("x")
        .click();
    h.run();
    assert_eq!(h.query_all_by_label(REMOVE_IMAGE).count(), 1);
}

#[test]
fn an_oversize_image_is_refused_with_the_ts_line() {
    let mut h = harness(engine());
    drop_files(&mut h, &[("/big.png", vec![0; 12 * 1024 * 1024 + 1])]);
    assert!(has_label(
        &h,
        "\"big.png\" was not attached: each image must be under 12 MB."
    ));
    assert!(!has_label(&h, REMOVE_IMAGE));
    // A seventh image is past the per-message count.
    let seven: Vec<(String, Vec<u8>)> = (0..7)
        .map(|i| (format!("/{i}.png"), PNG.to_vec()))
        .collect();
    let refs: Vec<(&str, Vec<u8>)> = seven.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
    drop_files(&mut h, &refs);
    images_until(&mut h, 6);
    assert!(has_label(
        &h,
        "\"6.png\" was not attached: up to 6 images per message."
    ));
}

#[test]
fn a_document_is_staged_sent_by_id_and_leaves_the_bar_once_answered() {
    let mut h = harness(Fake::new(&[
        (POLICY_PATH, Some(POLICY_ON)),
        (STAGE_PATH, None),
        (ASK_PATH, None),
    ]));
    // A full path on this host (`/home/u/..` is not absolute on Windows), of no real file.
    let path = std::env::temp_dir().join("al-absent").join("notes.md");
    let path = path.to_str().expect("utf8");
    drop_files(&mut h, &[(path, b"# Notes".to_vec())]);
    staged_until(&mut h, 1);
    let staged = h.state().engine.calls_to(Method::Post, STAGE_PATH);
    assert_eq!(
        staged,
        [attach::stage_request(
            "notes.md",
            b"# Notes",
            "",
            Some(path)
        )]
    );
    assert!(has_label(&h, "notes.md, Scanning"));
    // Sending while it is still being scanned only says so.
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("Sum it up");
    h.run();
    ask_button(&mut h);
    assert!(has_label(&h, STILL_STAGING));
    assert_eq!(
        h.state().engine.calls_to(Method::Post, ASK_PATH),
        Vec::<String>::new()
    );

    h.state().engine.release(STAGE_PATH, &g_str(&["stageOk"]));
    h.run();
    assert!(has_label(&h, "notes.md, 29 B"));
    ask_button(&mut h);
    let asks = h.state().engine.calls_to(Method::Post, ASK_PATH);
    let body: Json = serde_json::from_str(&asks[0]).expect("json");
    assert_eq!(
        body["text"], "Sum it up",
        "the typed question stayed in the input"
    );
    assert_eq!(body["attachments"][0], "att-0123456789abcdef01");
    assert!(asks[0].ends_with(r#""attachments":["att-0123456789abcdef01"],"stream":true}"#));
    assert!(has_label(&h, "notes.md, Sending"), "held while sending");

    h.state().engine.release(ASK_PATH, &answered_body());
    h.run();
    // The tray chip left; the one in the user bubble stays.
    assert_eq!(h.query_all_by_label("notes.md, 29 B").count(), 1);
    assert!(h.query_by_label("Remove notes.md").is_none());
}

#[test]
fn an_unanswered_question_gives_files_and_images_back() {
    let mut h = harness(Fake::new(&[
        (POLICY_PATH, Some(POLICY_ON)),
        (STAGE_PATH, Some(&g_str(&["stageOk"]))),
        (ASK_PATH, Some("not an answer")),
    ]));
    drop_files(
        &mut h,
        &[
            ("/home/u/notes.md", b"# Notes".to_vec()),
            ("/s.png", PNG.to_vec()),
        ],
    );
    shows(&mut h, "notes.md, 29 B");
    images_until(&mut h, 1);
    ask_button(&mut h);
    assert!(has_label(&h, "Remove notes.md"), "ready again");
    assert!(has_label(&h, REMOVE_IMAGE), "the image came back");
}

#[test]
fn refused_and_disallowed_files_become_blocked_chips() {
    let mut h = harness(Fake::new(&[
        (POLICY_PATH, Some(POLICY_ON)),
        (STAGE_PATH, Some(&g_str(&["stageRefused"]))),
    ]));
    drop_files(
        &mut h,
        &[
            ("/x/tool.txt", b"MZ".to_vec()),
            ("/x/setup.exe", b"MZ".to_vec()),
        ],
    );
    shows(&mut h, "tool.txt, Blocked");
    assert!(has_label(&h, "setup.exe, Blocked"));
    assert_eq!(
        h.state().engine.calls_to(Method::Post, STAGE_PATH).len(),
        1,
        "a refused name is never posted"
    );
    h.get_by_label("Remove setup.exe").click();
    h.run();
    assert!(!has_label(&h, "setup.exe, Blocked"));

    let mut h = harness(Fake::new(&[(POLICY_PATH, Some(POLICY_OFF))]));
    drop_files(&mut h, &[("/x/notes.md", b"x".to_vec())]);
    assert!(has_label(&h, "notes.md, Blocked"));
    assert_eq!(
        h.state().engine.calls_to(Method::Post, STAGE_PATH),
        Vec::<String>::new()
    );
}

#[test]
fn removing_a_ready_file_drops_the_engine_copy() {
    let mut h = harness(engine());
    drop_files(&mut h, &[("/home/u/notes.md", b"# Notes".to_vec())]);
    shows(&mut h, "notes.md, 29 B");
    h.get_by_label("Remove notes.md").click();
    h.run();
    assert_eq!(
        h.state().engine.calls_to(Method::Post, REMOVE_PATH),
        [r#"{"id":"att-0123456789abcdef01"}"#]
    );
}

#[test]
fn a_dropped_folder_is_not_added_and_says_so() {
    let mut h = harness(engine());
    let dir = std::env::temp_dir();
    drop_files(&mut h, &[(dir.to_str().expect("utf8"), Vec::new())]);
    assert!(has_label(
        &h,
        "A folder was not added: drop the files themselves."
    ));
}

#[test]
fn a_pasted_image_into_the_input_is_a_chip() {
    let mut h = harness(engine());
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.event(Event::PasteImage(Arc::new(ColorImage::new(
        [4, 4],
        vec![Color32::RED; 16],
    ))));
    h.run();
    assert!(has_label(&h, REMOVE_IMAGE));
}

#[test]
fn a_pasted_image_counts_against_the_policy_file_limit() {
    let one = r#"{"ok":true,"data":{"enabled":true,"files":1,"bytes":26214400,"retentionDays":7}}"#;
    let mut h = harness(Fake::new(&[
        (POLICY_PATH, Some(one)),
        (STAGE_PATH, Some(&g_str(&["stageOk"]))),
    ]));
    drop_files(&mut h, &[("/home/u/notes.md", b"# Notes".to_vec())]);
    shows(&mut h, "notes.md, 29 B");
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.event(Event::PasteImage(Arc::new(ColorImage::new(
        [4, 4],
        vec![Color32::RED; 16],
    ))));
    h.run();
    assert!(
        !has_label(&h, REMOVE_IMAGE),
        "the limit of one file is used"
    );
}

#[test]
fn pastes_made_before_the_policy_answers_count_against_its_limit() {
    let one = r#"{"ok":true,"data":{"enabled":true,"files":1,"bytes":26214400,"retentionDays":7}}"#;
    let mut h = harness(Fake::new(&[(POLICY_PATH, None)]));
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    for _ in 0..2 {
        h.event(Event::PasteImage(Arc::new(ColorImage::new(
            [4, 4],
            vec![Color32::RED; 16],
        ))));
        h.run();
    }
    h.state().engine.release(POLICY_PATH, one);
    h.run();
    assert_eq!(h.query_all_by_label(REMOVE_IMAGE).count(), 1);
    assert!(has_label(&h, "Pasted file, Blocked"));
}

/// A dropped file read from disk on every call, as the platform's handle is.
#[derive(Debug)]
struct Disk(PathBuf);

impl DroppedFile for Disk {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn a_file_that_grows_after_its_check_is_not_sent() {
    let dir = std::env::temp_dir().join(format!("al-grow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let p = dir.join("notes.md");
    std::fs::write(&p, b"# Notes").expect("write");
    let mut h = harness(Fake::new(&[
        (POLICY_PATH, None),
        (STAGE_PATH, Some(&g_str(&["stageOk"]))),
    ]));
    h.input_mut().dropped_files.push(Arc::new(Disk(p.clone())));
    h.run();
    // Swapped for a 30 MB file after the size was taken, before it is read.
    std::fs::File::create(&p)
        .expect("file")
        .set_len(30 * 1024 * 1024)
        .expect("sparse");
    h.state().engine.release(POLICY_PATH, POLICY_ON);
    h.run();
    shows(&mut h, "notes.md, Blocked");
    assert!(
        h.state()
            .engine
            .calls_to(Method::Post, STAGE_PATH)
            .is_empty(),
        "nothing over the checked size is posted"
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn a_file_removed_while_scanning_is_dropped_even_with_the_panel_closed() {
    let app = App {
        panel: AskLucid::new(),
        engine: Fake::new(&[(POLICY_PATH, Some(POLICY_ON)), (STAGE_PATH, None)]),
        requests: Requests::default(),
        palette: theme::lucid_dark(),
    };
    let mut h = Harness::builder().with_size(WIDE).build_ui_state(
        |ui, app: &mut App| {
            theme::apply(ui.ctx(), app.palette);
            let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine);
            app.panel.ui(ui, &ctx);
        },
        app,
    );
    h.run();
    drop_files(&mut h, &[("/home/u/notes.md", b"# Notes".to_vec())]);
    staged_until(&mut h, 1);
    h.get_by_label("Remove notes.md").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::L);
    h.run();
    assert!(!h.state().panel.is_dock_open());
    h.state().engine.release(STAGE_PATH, &g_str(&["stageOk"]));
    h.run();
    assert_eq!(
        h.state().engine.calls_to(Method::Post, REMOVE_PATH),
        [r#"{"id":"att-0123456789abcdef01"}"#]
    );
}

/// "+" > Add files or photos; the one dialog it asked for.
fn add_files_dialog(h: &mut Harness<'_, App>, result: FileDialogResult) -> FileDialog {
    h.get_by_label(PLUS_LABEL).click();
    h.run();
    h.get_by_label("Add files or photos").click();
    h.run();
    answer(h, result)
}

/// Ends the one dialog that is open with `result`.
fn answer(h: &mut Harness<'_, App>, result: FileDialogResult) -> FileDialog {
    let mut open = h.state().requests.take_dialogs();
    assert_eq!(open.len(), 1, "one dialog: {open:?}");
    let (ticket, dialog) = open.remove(0);
    h.state().requests.deliver_dialog(ticket, result);
    h.run();
    h.run();
    dialog
}

/// Keeps a picture under `LUCID_SHOTS`, when set.
fn shot(h: &mut Harness<'_, App>, name: &str) {
    if let Ok(folder) = std::env::var("LUCID_SHOTS") {
        h.render()
            .expect("render")
            .save(format!("{folder}/{name}.png"))
            .expect("save");
    }
}

fn input_focused(h: &Harness<'_, App>) -> bool {
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .is_focused()
}

#[test]
fn add_files_takes_real_files_from_the_system_dialog() {
    let dir = std::env::temp_dir().join(format!("al-pick-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("notes.md"), b"# Notes").expect("write");
    std::fs::write(dir.join("shot.png"), PNG).expect("write");
    std::fs::File::create(dir.join("huge.png"))
        .and_then(|f| f.set_len(13 * 1024 * 1024))
        .expect("sparse");

    let mut h = harness(engine());
    let asked = add_files_dialog(&mut h, FileDialogResult::Cancelled);
    assert!(
        matches!(&asked, FileDialog::PickFiles { title, .. } if title == "Add files or photos"),
        "{asked:?}"
    );
    assert!(
        h.query_by_label(PATH_FIELD_FILES).is_none(),
        "cancel: nothing"
    );

    let picked = ["notes.md", "shot.png", "gone.txt", "huge.png"]
        .map(|n| dir.join(n))
        .to_vec();
    add_files_dialog(&mut h, FileDialogResult::PickedMany(picked));
    images_until(&mut h, 1);
    shows(&mut h, "notes.md, 29 B");
    shows(&mut h, "gone.txt, Blocked");
    assert!(has_label(
        &h,
        "\"huge.png\" was not attached: each image must be under 12 MB."
    ));
    assert_eq!(
        h.state().engine.calls_to(Method::Post, STAGE_PATH),
        [attach::stage_request(
            "notes.md",
            b"# Notes",
            "",
            Some(&dir.join("notes.md").display().to_string())
        )]
    );
    assert!(input_focused(&h), "back to the input");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{report:?}");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn ctrl_u_opens_add_files_and_a_path_can_be_typed_where_no_dialog_opens() {
    let dir = std::env::temp_dir().join(format!("al-typed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("notes.md"), b"# Notes").expect("write");

    let why = "no file dialog on this system";
    // The narrowest dock: the field and both its buttons fit.
    let tight = Vec2::new(320.0, 600.0);
    let mut h = harness_with(engine(), theme::lucid_light(), tight);
    add_files_dialog(&mut h, FileDialogResult::Failed(why.to_owned()));
    for name in ["Add", "Cancel"] {
        let button = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(button.right() <= tight.x, "{name}: {button:?}");
    }
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{report:?}");
    shot(&mut h, "ask-path-field-320");

    let mut h = harness(engine());
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::U);
    h.run();
    let asked = answer(&mut h, FileDialogResult::Failed(why.to_owned()));
    assert!(matches!(asked, FileDialog::PickFiles { .. }), "{asked:?}");
    assert!(has_label(
        &h,
        "no file dialog on this system: type the path instead."
    ));
    assert!(h.get_by_label(PATH_FIELD_FILES).is_focused());
    // Escape closes the field, not the panel.
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(h.query_by_label(PATH_FIELD_FILES).is_none(), "field closed");
    assert!(h.state().panel.is_open(), "the panel stays");

    add_files_dialog(&mut h, FileDialogResult::Failed(why.to_owned()));
    let field = h.get_by_label(PATH_FIELD_FILES);
    field.type_text(&dir.join("notes.md").display().to_string());
    h.run();
    h.key_press(Key::Enter);
    h.run();
    shows(&mut h, "notes.md, 29 B");
    assert!(h.query_by_label(PATH_FIELD_FILES).is_none(), "added");
    assert!(input_focused(&h), "back to the input");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn add_files_and_ctrl_u_stay_off_when_the_policy_is_off() {
    let mut h = harness(Fake::new(&[(POLICY_PATH, Some(POLICY_OFF))]));
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::U);
    h.run();
    assert!(h.state().requests.take_dialogs().is_empty(), "no dialog");
}

#[test]
fn a_thumbnail_fits_any_graphics_card() {
    let wide = ColorImage::new([20_000, 2], vec![Color32::RED; 40_000]);
    let t = attach::thumbnail(&wide, 256);
    assert_eq!(t.resolution(), [256, 1]);
    let small = ColorImage::new([4, 4], vec![Color32::RED; 16]);
    assert_eq!(attach::thumbnail(&small, 256).resolution(), [4, 4]);
}

#[test]
fn notes_under_a_reply_show_what_the_engine_decided() {
    let mut h = harness(Fake::new(&[
        (POLICY_PATH, Some(POLICY_ON)),
        (ASK_PATH, Some(&g_str(&["notes", "body"]))),
    ]));
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("What is this?");
    h.run();
    ask_button(&mut h);
    for line in golden()["notes"]["lines"].as_array().expect("lines") {
        assert!(has_label(&h, line.as_str().expect("line")), "{line}");
    }
}

#[test]
fn a_lockdown_refusal_is_shown_as_the_engine_wrote_it() {
    let mut h = harness(Fake::new(&[
        (POLICY_PATH, Some(POLICY_ON)),
        (ASK_PATH, Some(&g_str(&["lockdown", "body"]))),
    ]));
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("Hi");
    h.run();
    ask_button(&mut h);
    assert!(has_label(&h, &g_str(&["lockdown", "error"])));
}

// ---------------------------------------------------------------- evidence

fn evidence(
    row: &str,
    theme_id: &str,
    size: Vec2,
    setup: fn(&mut Harness<'_, App>),
) -> SnapshotResults {
    let palette = theme::palette(theme_id).expect("theme");
    let mut h = harness_with(engine(), palette, size);
    setup(&mut h);
    let width = if size.x > 500.0 { "wide" } else { "narrow" };
    let name = format!("{row}-after-{theme_id}-{width}");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
    h.take_snapshot_results()
}

fn hovering(h: &mut Harness<'_, App>) {
    h.input_mut().hovered_files.push(HoveredFile::default());
    // egui repaints for as long as files hover, so this never settles.
    h.run_steps(3);
}

fn chips(h: &mut Harness<'_, App>) {
    drop_files(
        h,
        &[
            ("/home/u/screenshot-of-the-failing-build.png", PNG.to_vec()),
            ("/home/u/notes.md", b"# Notes".to_vec()),
            ("/home/u/setup.exe", b"MZ".to_vec()),
        ],
    );
    images_until(h, 1);
    shows(h, "notes.md, 29 B");
}

fn bubble(h: &mut Harness<'_, App>) {
    chips(h);
    h.get_by_label("Remove setup.exe").click();
    h.run();
    ask_button(h);
}

fn notes(h: &mut Harness<'_, App>) {
    h.state_mut()
        .engine
        .bodies
        .insert(ASK_PATH, Some(g_str(&["notes", "body"])));
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("What is this?");
    h.run();
    ask_button(h);
}

#[test]
fn evidence_snapshots() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in [WIDE, NARROW] {
            results.extend(evidence("ASK-046", theme_id, size, hovering));
            results.extend(evidence("ASK-047", theme_id, size, chips));
            results.extend(evidence("ASK-053", theme_id, size, bubble));
            results.extend(evidence("ASK-072", theme_id, size, notes));
        }
    }
    results.unwrap();
}

/// Reads of [`Unread`] files.
static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A dropped file whose bytes must never be read.
#[derive(Debug)]
struct Unread(PathBuf);

impl DroppedFile for Unread {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(format!("{} was read before its checks", self.0.display()))
    }
}

#[test]
fn refused_and_oversize_files_are_never_read() {
    let dir = std::env::temp_dir().join(format!("al-unread-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let mut paths = Vec::new();
    for name in ["big.zip", "huge.md", "huge.png"] {
        let p = dir.join(name);
        let f = std::fs::File::create(&p).expect("file");
        f.set_len(30 * 1024 * 1024).expect("sparse"); // over 25 MB and 12 MB, no real bytes
        paths.push(p);
    }
    let mut h = harness(engine());
    for p in &paths {
        h.input_mut()
            .dropped_files
            .push(Arc::new(Unread(p.clone())));
    }
    h.run();
    assert!(has_label(&h, "big.zip, Blocked"));
    assert!(has_label(&h, "huge.md, Blocked"));
    assert!(has_label(
        &h,
        "\"huge.png\" was not attached: each image must be under 12 MB."
    ));
    assert_eq!(
        h.state().engine.calls_to(Method::Post, STAGE_PATH),
        Vec::<String>::new()
    );
    assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 0);
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// Image thumbnails and file chips close up when one is taken off.
#[test]
fn a_second_press_takes_no_second_attachment() {
    let mut h = harness(engine());
    drop_files(
        &mut h,
        &[
            ("/a.png", PNG.to_vec()),
            ("/b.png", PNG.to_vec()),
            ("/c.png", PNG.to_vec()),
        ],
    );
    images_until(&mut h, 3);
    double_press::one_each(&mut h, REMOVE_IMAGE, |h| {
        3 - h.query_all_by_label(REMOVE_IMAGE).count()
    });
    let mut h = harness(engine());
    drop_files(
        &mut h,
        &[
            ("/a/n.md", b"# A".to_vec()),
            ("/b/n.md", b"# B".to_vec()),
            ("/c/n.md", b"# C".to_vec()),
        ],
    );
    until(&mut h, "the three copies", |h| {
        h.query_all_by_label("Remove notes.md").count() == 3
    });
    // The fake engine names every copy it stages alike.
    double_press::one_each(&mut h, "Remove notes.md", |h| {
        3 - h.query_all_by_label("Remove notes.md").count()
    });
}
