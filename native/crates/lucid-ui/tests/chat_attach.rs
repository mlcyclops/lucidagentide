// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The composer's "+" menu, file tray and image strip (P-ATTACH.1, P-VISION.1), driven through
//! real clicks, keys and drops against a fake engine that answers each route the way
//! `desktop/dev.ts` does. Snapshot evidence for CHAT-014 (the tray) and APPA-098 (the menu).

mod chat_fake;
mod lockdown_off;

mod double_press;

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chat_fake::stream_over;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::composer::attach_menu::{
    PATH_FIELD_FILES, PATH_FIELD_FOLDER, PLUS_BUTTON_NAME, PlusItemId, PlusMenuConfig,
    READING_FOLDER, item_text, plus_button_tip,
};
use lucid_ui::areas::chat::composer::kinds::StagedAttachment;
#[cfg(unix)]
use lucid_ui::areas::chat::composer::tray::folder_files;
use lucid_ui::areas::chat::composer::tray::{AddFrom, ChipState, PickedFile, Tray};
use lucid_ui::areas::chat::composer::{Composer, ComposerAction, ComposerOpts, DROP_LABEL};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, DialogTicket, Engine, EngineCall, EngineError, EngineReply,
    EngineStream, FakeDialogs, FileDialog, FileDialogResult, FileDialogs, Requests, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::Value as Json;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const STREAM: &str = include_str!("../../../fixtures/lucid-ui/chat/stream_basic.ndjson");
const POLICY_ON: &str =
    r#"{"ok":true,"data":{"enabled":true,"files":10,"bytes":26214400,"retentionDays":7}}"#;
const POLICY_OFF: &str =
    r#"{"ok":true,"data":{"enabled":false,"files":10,"bytes":26214400,"retentionDays":7}}"#;

/// Answers each route as dev.ts would. Paths in `hold` keep their reply until released; paths in
/// `fail` answer with an engine error.
#[derive(Clone)]
struct Eng {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    policy: Arc<Mutex<String>>,
    hold: Arc<Mutex<HashSet<&'static str>>>,
    fail: Arc<Mutex<HashSet<&'static str>>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
}

impl fmt::Debug for Eng {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Eng").finish_non_exhaustive()
    }
}

impl Eng {
    fn new(policy: &str) -> Self {
        Self {
            calls: Arc::default(),
            policy: Arc::new(Mutex::new(policy.to_owned())),
            hold: Arc::default(),
            fail: Arc::default(),
            held: Arc::default(),
        }
    }

    fn hold(&self, path: &'static str) {
        self.hold.lock().expect("hold").insert(path);
    }

    fn fail(&self, path: &'static str) {
        self.fail.lock().expect("fail").insert(path);
    }

    fn release(&self) {
        self.hold.lock().expect("hold").clear();
        let held = std::mem::take(&mut *self.held.lock().expect("held"));
        for (body, reply) in held {
            reply(Ok(body));
        }
    }

    fn calls_to(&self, path: &str) -> Vec<Json> {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|c| c.path == path)
            .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).expect("json"))
            .collect()
    }
}

fn stage_answer(body: &str) -> String {
    let b: Json = serde_json::from_str(body).expect("stage body");
    let name = b["name"].as_str().expect("name");
    if name.contains("refuse") {
        let e = "A secret was found in this file.";
        return serde_json::json!({ "ok": false, "error": e, "data": { "ok": false, "error": e } })
            .to_string();
    }
    let ext = name.rsplit('.').next().unwrap_or_default();
    let b64 = b["dataBase64"].as_str().expect("b64");
    let bytes = b64.len() / 4 * 3 - b64.matches('=').count();
    serde_json::json!({ "ok": true, "data": { "ok": true, "attachment": {
        "id": format!("stg-{name}"), "name": name, "ext": ext, "kind": "text", "label": "Plain text",
        "bytes": bytes, "sourcePath": b["sourcePath"], "stagedPath": format!("/staged/{name}"),
        "chars": 42, "truncated": false
    }}})
    .to_string()
}

impl Engine for Eng {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        self.calls.lock().expect("calls").push(call.clone());
        let path = call.path.as_str();
        if self.fail.lock().expect("fail").contains(path) {
            return reply(Err(EngineError::Failed("down".to_owned())));
        }
        let body = match path {
            "/api/attachments/policy" => self.policy.lock().expect("policy").clone(),
            "/api/attachments" => stage_answer(call.body.as_deref().unwrap_or_default()),
            "/api/chat" => STREAM.to_owned(),
            // The shell's bell: nothing open.
            "/api/attention?names=app" => r#"{"ok":true,"data":{"items":[]}}"#.to_owned(),
            _ => r#"{"ok":true,"data":{}}"#.to_owned(),
        };
        if self.hold.lock().expect("hold").contains(path) {
            self.held.lock().expect("held").push((body, reply));
        } else {
            reply(Ok(body));
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

/// The chat area alone, with its own request queue.
struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: Eng,
}

fn direct(engine: &Eng) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: engine.clone(),
    };
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_max_steps(64)
        .build_ui_state(
            |ui, s: &mut Direct| {
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
                s.area.composer_ui(ui, &ctx);
                s.area.ui(ui, &ctx);
            },
            state,
        );
    h.run();
    h
}

/// A fresh folder for one test's files.
fn tmp(test: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lucid-attach-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn file(dir: &Path, name: &str, body: &[u8]) -> PathBuf {
    let p = dir.join(name);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(&p, body).expect("write");
    p
}

/// Steps until `done`: folders and images are read on threads of their own. egui's clock is held
/// meanwhile, so that how long a read takes does not move the picture a snapshot takes.
fn until<S>(
    h: &mut Harness<'static, S>,
    what: &str,
    mut done: impl FnMut(&Harness<'static, S>) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(60);
    let now = h.ctx.input(|i| i.time);
    while !done(h) {
        assert!(Instant::now() < end, "{what} never came");
        std::thread::sleep(Duration::from_millis(5));
        h.input_mut().time = Some(now);
        h.step();
    }
    // The clock runs on from here: a set time stays set.
    h.input_mut().time = None;
    h.run();
}

/// Steps until `count` images are on the strip.
fn images_until<S>(h: &mut Harness<'static, S>, count: usize) {
    until(h, "the images", |h| {
        h.query_all_by_label("Remove image").count() == count
    });
}

/// Steps until a toast titled `title` came; the toasts taken up to then.
fn toasts_until(h: &mut Harness<'static, Direct>, title: &str) -> Vec<(String, String)> {
    let mut all = toasts(h);
    let end = Instant::now() + Duration::from_secs(60);
    while !all.iter().any(|t| t.0 == title) {
        assert!(Instant::now() < end, "no '{title}' toast: {all:?}");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
        all.extend(toasts(h));
    }
    h.run();
    all.extend(toasts(h));
    all
}

/// "+" > Add files or photos, then `path` picked in the system dialog.
fn pick(h: &mut Harness<'static, Direct>, path: &Path) {
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    h.get_by_label("Add files or photos").click();
    h.run();
    answer(h, FileDialogResult::PickedMany(vec![path.to_owned()]));
}

/// Ends the one dialog the bar has open with `result`.
fn answer(h: &mut Harness<'static, Direct>, result: FileDialogResult) -> FileDialog {
    let mut open = h.state().requests.take_dialogs();
    assert_eq!(open.len(), 1, "one dialog: {open:?}");
    let (ticket, dialog) = open.remove(0);
    h.state().requests.deliver_dialog(ticket, result);
    h.run();
    h.run();
    dialog
}

fn add_path<S>(h: &mut Harness<'static, S>, field: &str, path: &Path) {
    let f = h.get_by_label(field);
    f.focus();
    f.type_text(&path.display().to_string());
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn toasts(h: &Harness<'static, Direct>) -> Vec<(String, String)> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| (t.title, t.desc))
        .collect()
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn drop_paths<S>(h: &mut Harness<'static, S>, paths: &[PathBuf]) {
    for p in paths {
        h.input_mut()
            .dropped_files
            .push(Arc::new(Dropped(p.clone())));
    }
    h.run();
    h.run();
}

#[test]
fn plus_menu_rows_and_toggle() {
    // CHAT-001, CHAT-003..007, CHAT-223, CHAT-225
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    assert_eq!(
        plus_button_tip(&PlusMenuConfig::full()),
        format!(
            "Add \u{b7} {}|Files, photos or a folder, and quick access to Knowledge, Skills and Connectors.",
            if cfg!(target_os = "macos") {
                "Cmd+U"
            } else {
                "Ctrl+U"
            }
        )
    );
    assert_eq!(
        item_text(PlusItemId::Files).1,
        "Add files or photos|Documents, code, data or images. Each file is copied into LUCID's own folder (kept 7 days) and scanned before it can go with your prompt."
    );
    assert_eq!(
        item_text(PlusItemId::Folder).1,
        "Add folder|Adds up to 25 files from a folder. Hidden files, programs and archives are left out."
    );
    assert_eq!(
        item_text(PlusItemId::Knowledge).1,
        "Knowledge|Ground answers on your own notes and documents."
    );
    assert_eq!(
        item_text(PlusItemId::Skills).1,
        "Skills|Built-in skills, /task delegation, and project skills."
    );
    assert_eq!(
        item_text(PlusItemId::Connectors).1,
        "Connectors (MCP)|MCP servers that give the agent more tools."
    );
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    for row in [
        "Add files or photos",
        "Add folder",
        "Knowledge",
        "Skills",
        "Connectors (MCP)",
    ] {
        assert!(h.query_by_label(row).is_some(), "{row} row");
    }
    // Clicking "+" again closes the menu.
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    assert!(h.query_by_label("Skills").is_none(), "closed");
    for (row, area) in [
        ("Knowledge", AreaId::KnowledgeFlat),
        ("Skills", AreaId::SkillsPlugins),
        ("Connectors (MCP)", AreaId::Providers),
    ] {
        h.get_by_label(PLUS_BUTTON_NAME).click();
        h.run();
        h.get_by_label(row).click();
        h.run();
        assert_eq!(h.state().requests.take_open(), Some(area), "{row}");
        assert!(h.query_by_label(row).is_none(), "menu closed after {row}");
    }
}

#[test]
fn plus_menu_keyboard() {
    // CHAT-008, CHAT-224
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    h.get_by_label(PLUS_BUTTON_NAME).focus();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    assert!(
        h.get_by_label("Add files or photos").is_focused(),
        "opens on the first row"
    );
    h.key_press(Key::End);
    h.run();
    assert!(h.get_by_label("Connectors (MCP)").is_focused(), "End");
    h.key_press(Key::Home);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    let focused: Vec<_> = [
        "Add files or photos",
        "Add folder",
        "Knowledge",
        "Skills",
        "Connectors (MCP)",
    ]
    .into_iter()
    .filter(|l| h.get_by_label(l).is_focused())
    .collect();
    assert_eq!(focused, ["Knowledge"], "arrows move");
    h.key_press(Key::ArrowUp);
    h.run();
    assert!(h.get_by_label("Add folder").is_focused(), "ArrowUp");
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(h.query_by_label("Add folder").is_none(), "Esc closes");
    assert!(
        h.get_by_label(PLUS_BUTTON_NAME).is_focused(),
        "focus returns to +"
    );
    // Tab closes; Space picks.
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert!(h.query_by_label("Add folder").is_none(), "Tab closes");
    h.get_by_label(PLUS_BUTTON_NAME).focus();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::End);
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Providers));
}

#[test]
fn policy_off_hides_plus_and_blocks_dropped_files() {
    // CHAT-002, CHAT-018
    let eng = Eng::new(POLICY_OFF);
    let mut h = direct(&eng);
    assert!(h.query_by_label(PLUS_BUTTON_NAME).is_none(), "+ hidden");
    let d = tmp("off");
    drop_paths(&mut h, &[file(&d, "notes.txt", b"hello")]);
    assert!(
        h.query_by_label("notes.txt, Blocked").is_some(),
        "blocked chip"
    );
    assert!(
        eng.calls_to("/api/attachments").is_empty(),
        "nothing staged"
    );
}

#[test]
fn policy_unreachable_reads_off_then_asks_again_on_focus() {
    // CHAT-002: an engine that does not answer hides "+"; focusing the field asks again.
    let eng = Eng::new(POLICY_ON);
    eng.fail("/api/attachments/policy");
    let mut h = direct(&eng);
    assert!(h.query_by_label(PLUS_BUTTON_NAME).is_none());
    eng.fail.lock().expect("fail").clear();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    h.run();
    h.run();
    assert!(
        h.query_by_label(PLUS_BUTTON_NAME).is_some(),
        "+ after the policy answers"
    );
    assert_eq!(
        eng.calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|c| c.path == "/api/attachments/policy")
            .count(),
        2
    );
}

#[test]
fn pick_stage_send_and_settle() {
    // CHAT-003, CHAT-014, CHAT-220, CHAT-219 (accepted), APPA-213
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("send");
    let p = file(&d, "notes.txt", b"hello");
    pick(&mut h, &p);
    assert!(
        h.query_by_label("notes.txt, 5 B").is_some(),
        "ready chip with size"
    );
    let staged = eng.calls_to("/api/attachments");
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0]["name"], "notes.txt");
    assert_eq!(staged[0]["dataBase64"], "aGVsbG8=");
    assert_eq!(staged[0]["sourcePath"], p.display().to_string());
    h.get_by_label("Send").click();
    h.run();
    h.run();
    let chat = eng.calls_to("/api/chat");
    assert_eq!(chat.len(), 1, "a send with only a file goes");
    assert_eq!(chat[0]["attachments"], serde_json::json!(["stg-notes.txt"]));
    assert!(chat[0].get("images").is_none());
    assert!(
        h.query_by_label_contains("notes.txt,").is_none(),
        "accepted: off the bar"
    );
}

#[test]
fn send_not_accepted_puts_files_back_and_sending_has_no_x() {
    // CHAT-219
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("refused-send");
    pick(&mut h, &file(&d, "a.md", b"# a"));
    eng.hold("/api/chat");
    h.get_by_label("Send").click();
    h.run();
    assert!(h.query_by_label("a.md, Sending").is_some(), "sending");
    assert!(
        h.query_by_label("Remove a.md").is_none(),
        "no x while sending"
    );
    // The held chat reply fails.
    let held = std::mem::take(&mut *eng.held.lock().expect("held"));
    for (_, reply) in held {
        reply(Err(EngineError::Failed("down".to_owned())));
    }
    h.run();
    h.run();
    assert!(h.query_by_label("a.md, 3 B").is_some(), "ready again");
}

#[test]
fn scanning_chip_can_be_removed_and_late_copy_is_dropped() {
    // CHAT-216 (scanning state), CHAT-218, CHAT-017
    let eng = Eng::new(POLICY_ON);
    eng.hold("/api/attachments");
    let mut h = direct(&eng);
    let d = tmp("cancel");
    pick(&mut h, &file(&d, "big.txt", b"0123456789"));
    assert!(h.query_by_label("big.txt, Scanning").is_some());
    h.get_by_label("Remove big.txt").click();
    h.run();
    assert!(
        h.query_by_label_contains("big.txt,").is_none(),
        "gone at once"
    );
    eng.release();
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("big.txt,").is_none(),
        "late result thrown away"
    );
    let removed = eng.calls_to("/api/attachments/remove");
    assert_eq!(
        removed,
        [serde_json::json!({ "id": "stg-big.txt" })],
        "copy deleted"
    );
    // A ready chip's x deletes its copy too.
    pick(&mut h, &file(&d, "r.txt", b"r"));
    h.get_by_label("Remove r.txt").click();
    h.run();
    assert_eq!(eng.calls_to("/api/attachments/remove").len(), 2);
}

#[test]
fn blocked_reasons() {
    // CHAT-019, CHAT-020, CHAT-022, CHAT-211, CHAT-212, CHAT-221
    let eng =
        Eng::new(r#"{"ok":true,"data":{"enabled":true,"files":3,"bytes":4,"retentionDays":7}}"#);
    let mut h = direct(&eng);
    let d = tmp("blocked");
    let mut tray = Tray::new();
    let reqs = Requests::default();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &reqs, &eng);
    tray.ensure_policy(ctx.engine());
    tray.drain(ctx.engine());
    let f = |name: &str, body: &[u8]| PickedFile::from_path(&file(&d, name, body)).expect("f");
    tray.add(
        vec![
            f("setup.exe", b"MZ"),
            f("big.txt", b"12345"),
            f("refuse.txt", b"x"),
            f("icon.svg", b"<s"),
            f("ok.txt", b"1"),
            f("more.txt", b"2"),
        ],
        AddFrom::Files,
        ctx.engine(),
    );
    while tray.drain(ctx.engine()) {}
    let reason = |name: &str| {
        tray.items()
            .iter()
            .find(|i| i.view.name == name)
            .and_then(|i| i.view.reason.clone())
    };
    assert_eq!(
        reason("setup.exe").as_deref(),
        Some("Programs cannot be attached.")
    );
    assert_eq!(
        reason("big.txt").as_deref(),
        Some("It is larger than the 4 B limit per file.")
    );
    assert_eq!(
        reason("refuse.txt").as_deref(),
        Some("A secret was found in this file.")
    );
    let svg = tray
        .items()
        .iter()
        .find(|i| i.view.name == "icon.svg")
        .expect("svg");
    assert_eq!(
        svg.view.state,
        ChipState::Ready,
        "an SVG is a file chip, not an image"
    );
    assert_eq!(
        reason("more.txt").as_deref(),
        Some("Up to 3 files per message, images included.")
    );
    // An engine that does not answer.
    eng.fail("/api/attachments");
    tray.add(vec![f("late.txt", b"1")], AddFrom::Files, ctx.engine());
    let _ = tray.drain(ctx.engine());
    let late = tray
        .items()
        .iter()
        .find(|i| i.view.name == "late.txt")
        .expect("late");
    assert_eq!(
        late.view.reason.as_deref(),
        Some("LUCID's engine did not answer. Remove the file and add it again.")
    );
    // The same chips through the UI: a blocked chip's x is "Dismiss" and named for the file.
    drop_paths(&mut h, &[file(&d, "x.zip", b"PK")]);
    assert!(h.query_by_label("x.zip, Blocked").is_some());
    h.get_by_label("Remove x.zip").click();
    h.run();
    assert!(h.query_by_label("x.zip, Blocked").is_none(), "dismissed");
}

#[test]
fn drop_outside_the_chat_or_under_an_overlay_is_not_taken() {
    let eng = Eng::new(POLICY_ON);
    let mut h = shell(eng.clone(), "lucid-dark", WIDE);
    let d = tmp("drop-elsewhere");
    // Over the inspector on the right.
    h.input_mut()
        .events
        .push(egui::Event::PointerMoved(egui::pos2(WIDE.x - 20.0, 300.0)));
    h.run();
    drop_paths(&mut h, &[file(&d, "side.txt", b"x")]);
    assert!(
        h.query_all_by_label_contains("side.txt").next().is_none(),
        "not taken"
    );
    // Settings open over the chat.
    h.get_by_label("Settings").click();
    h.run();
    h.input_mut()
        .events
        .push(egui::Event::PointerMoved(egui::pos2(WIDE.x / 2.0, 300.0)));
    h.run();
    drop_paths(&mut h, &[file(&d, "under.txt", b"x")]);
    assert!(
        h.query_all_by_label_contains("under.txt").next().is_none(),
        "not taken"
    );
    assert!(
        eng.calls_to("/api/attachments").is_empty(),
        "nothing staged"
    );
    // Closed again, a drop over the chat lands.
    h.key_press(Key::Escape);
    h.run();
    drop_paths(&mut h, &[file(&d, "chat.txt", b"x")]);
    assert!(h.query_by_label("chat.txt, 1 B").is_some(), "taken");
}

#[test]
fn unreadable_file_is_blocked() {
    // CHAT-021: the file is gone by the time it is read.
    let eng = Eng::new(POLICY_ON);
    eng.hold("/api/attachments/policy");
    let reqs = Requests::default();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &reqs, &eng);
    let d = tmp("unreadable");
    let p = file(&d, "gone.txt", b"x");
    let picked = PickedFile::from_path(&p).expect("picked");
    let mut tray = Tray::new();
    tray.add(vec![picked], AddFrom::Files, ctx.engine());
    std::fs::remove_file(&p).expect("rm");
    eng.release();
    tray.drain(ctx.engine());
    assert_eq!(
        tray.items()[0].view.reason.as_deref(),
        Some("The file could not be read.")
    );
}

#[test]
fn file_grown_past_the_limit_is_blocked_not_read_whole() {
    // CHAT-021: sized under the limit when added, over it when read.
    let eng =
        Eng::new(r#"{"ok":true,"data":{"enabled":true,"files":10,"bytes":4,"retentionDays":7}}"#);
    eng.hold("/api/attachments/policy");
    let reqs = Requests::default();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &reqs, &eng);
    let d = tmp("grown");
    let p = file(&d, "grow.txt", b"abc");
    let picked = PickedFile::from_path(&p).expect("picked");
    let mut tray = Tray::new();
    tray.add(vec![picked], AddFrom::Files, ctx.engine());
    std::fs::write(&p, b"0123456789").expect("grow");
    eng.release();
    tray.drain(ctx.engine());
    assert_eq!(
        tray.items()[0].view.reason.as_deref(),
        Some("It is larger than the 4 B limit per file.")
    );
    assert!(eng.calls_to("/api/attachments").is_empty(), "nothing sent");
}

#[test]
fn a_large_file_is_staged_from_its_own_thread() {
    let eng = Eng::new(POLICY_ON);
    let reqs = Requests::default();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &reqs, &eng);
    let p = file(&tmp("large"), "big.txt", &vec![b'a'; 2 << 20]);
    let picked = PickedFile::from_path(&p).expect("picked");
    let mut tray = Tray::new();
    tray.add(vec![picked], AddFrom::Files, ctx.engine());
    for _ in 0..500 {
        tray.drain(ctx.engine());
        if tray.pending() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(tray.items()[0].view.state, ChipState::Ready);
    assert_eq!(eng.calls_to("/api/attachments").len(), 1);
}

#[cfg(unix)]
#[test]
fn folder_walk_skips_symlinks() {
    let d = tmp("symlinks");
    let outside = d.join("outside");
    file(&outside, "secret.txt", b"s");
    let root = d.join("proj");
    file(&root, "a.txt", b"a");
    std::os::unix::fs::symlink(&outside, root.join("linked_dir")).expect("dir link");
    std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("linked.txt"))
        .expect("file link");
    std::os::unix::fs::symlink(&root, root.join("loop")).expect("loop link");
    let rels: Vec<_> = folder_files(&root, 100)
        .into_iter()
        .filter_map(|f| f.rel)
        .collect();
    assert_eq!(rels, ["proj/a.txt"]);
}

#[test]
fn turn_end_never_sweeps_images_or_files_into_the_staged_send() {
    // P-QUEUE-IMG.1 (app.ts releaseHeldPrompt): a composer holding images or files is a draft.
    let eng = Eng::new(POLICY_ON);
    eng.hold("/api/chat");
    let mut h = direct(&eng);
    for prompt in ["first", "A"] {
        let f = h.get_by_role(egui::accesskit::Role::MultilineTextInput);
        f.focus();
        h.run();
        h.get_by_role(egui::accesskit::Role::MultilineTextInput)
            .type_text(prompt);
        h.run();
        h.key_press(Key::Enter);
        h.run();
    }
    h.get_by_label("Queue for next turn").click();
    h.run();
    assert!(h.query_by_label("next turn").is_some(), "A is staged");
    let d = tmp("sweep");
    drop_paths(&mut h, &[file(&d, "shot.png", b"\x89PNG\r\n\x1a\nabc")]);
    images_until(&mut h, 1);
    pick(&mut h, &file(&d, "notes.txt", b"hello"));
    assert!(h.query_by_label("notes.txt, 5 B").is_some());
    eng.release();
    for _ in 0..4 {
        h.run();
    }
    let chat = eng.calls_to("/api/chat");
    assert_eq!(chat.len(), 1, "the staged item did not run: {chat:?}");
    assert!(chat[0].get("images").is_none());
    assert!(chat[0].get("attachments").is_none());
    assert!(h.query_by_label("next turn").is_some(), "A stays staged");
}

#[test]
fn folder_add_cuts_to_the_limit_with_a_note() {
    // CHAT-004, CHAT-013
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("folder");
    let root = d.join("proj");
    for i in 0..27 {
        file(&root, &format!("f{i:02}.txt"), b"x");
    }
    file(&root, ".env", b"S=1");
    file(&root, "a.zip", b"PK");
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    h.get_by_label("Add folder").click();
    h.run();
    let asked = answer(&mut h, FileDialogResult::Picked(root));
    assert!(matches!(asked, FileDialog::PickFolder { .. }), "{asked:?}");
    until(&mut h, "the folder", |h| {
        h.query_by_label("f00.txt, 1 B").is_some()
    });
    assert!(h.query_by_label(READING_FOLDER).is_none(), "read");
    assert_eq!(
        toasts(&h),
        [(
            "Folder added".to_owned(),
            "Added 10 files of 29 from the folder. The limit is 10 files per message, images included. 2 hidden files, programs or archives were left out.".to_owned()
        )]
    );
    assert_eq!(
        eng.calls_to("/api/attachments").len(),
        10,
        "staged one by one"
    );
    assert!(h.query_by_label("f00.txt, 1 B").is_some());
    assert!(h.query_by_label_contains(".env").is_none());
}

#[test]
fn dropped_folder_note_and_ctrl_u() {
    // CHAT-011, CHAT-012, CHAT-009, CHAT-226
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("drop");
    let sub = d.join("sub");
    std::fs::create_dir_all(&sub).expect("sub");
    file(&d, "sub2/c.txt", b"c");
    drop_paths(&mut h, &[sub, file(&d, "a.txt", b"a")]);
    assert_eq!(
        toasts(&h),
        [(
            "Folder not added".to_owned(),
            "A folder was not added: use + then Add folder to add the files inside.".to_owned()
        )]
    );
    assert!(
        h.query_by_label("a.txt, 1 B").is_some(),
        "the file beside it is added"
    );
    // Ctrl+U on the focused field opens Add files.
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::U);
    h.run();
    let why = "no file dialog on this system";
    let asked = answer(&mut h, FileDialogResult::Failed(why.to_owned()));
    assert!(matches!(asked, FileDialog::PickFiles { .. }), "{asked:?}");
    assert!(
        h.query_by_label(PATH_FIELD_FILES).is_some(),
        "path field open"
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.query_by_label(PATH_FIELD_FILES).is_none(),
        "Esc closes it"
    );
    // Where no dialog opens, a typed path is added as a picked one is.
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    h.get_by_label("Add folder").click();
    h.run();
    answer(
        &mut h,
        FileDialogResult::Failed("no folder dialog on this system".to_owned()),
    );
    add_path(&mut h, PATH_FIELD_FOLDER, &d.join("gone"));
    assert!(h.query_by_label("No folder at that path.").is_some());
    h.get_by_label(PATH_FIELD_FOLDER).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    add_path(&mut h, PATH_FIELD_FOLDER, &d.join("sub2"));
    assert!(h.query_by_label(PATH_FIELD_FOLDER).is_none(), "added");
    until(&mut h, "the folder", |h| {
        h.query_by_label("c.txt, 1 B").is_some()
    });
    // The drop highlight.
    h.input_mut()
        .hovered_files
        .push(egui::HoveredFile::default());
    h.step();
    assert!(
        h.query_by_label(DROP_LABEL).is_none(),
        "painted, not a widget"
    );
    h.input_mut().hovered_files.clear();
    h.run();
}

#[test]
fn images_go_to_the_strip() {
    // CHAT-035, CHAT-036, CHAT-037, APPA-214, APPA-215, APPA-216, APPA-217, APPA-218
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("images");
    let png = b"\x89PNG\r\n\x1a\nabc";
    drop_paths(&mut h, &[file(&d, "shot.png", png)]);
    assert_eq!(
        toasts_until(&mut h, "Image attached"),
        [(
            "Image attached".to_owned(),
            "Add instructions, then press Enter to send.".to_owned()
        )]
    );
    assert!(
        h.query_by_label("Remove image").is_some(),
        "thumb with its x"
    );
    assert!(
        eng.calls_to("/api/attachments").is_empty(),
        "images are not staged"
    );
    let big = d.join("huge.png");
    std::fs::File::create(&big)
        .and_then(|f| f.set_len(13 * 1024 * 1024))
        .expect("sparse");
    drop_paths(&mut h, &[big]);
    assert_eq!(
        toasts(&h),
        [(
            "Image too large".to_owned(),
            "huge.png exceeds the limit.".to_owned()
        )]
    );
    let more: Vec<_> = (0..6)
        .map(|i| file(&d, &format!("s{i}.png"), png))
        .collect();
    drop_paths(&mut h, &more);
    let t = toasts_until(&mut h, "Couldn't attach image");
    assert_eq!(
        t.last(),
        Some(&(
            "Couldn't attach image".to_owned(),
            "up to 6 images per message".to_owned()
        ))
    );
    h.get_by_label("Send").click();
    h.run();
    let chat = eng.calls_to("/api/chat");
    let images = chat[0]["images"].as_array().expect("images");
    assert_eq!(images.len(), 6);
    assert_eq!(images[0]["mimeType"], "image/png");
    assert!(h.query_by_label("Remove image").is_none(), "strip cleared");
}

#[test]
fn remove_image_thumb() {
    // CHAT-037
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("thumb");
    drop_paths(&mut h, &[file(&d, "a.gif", b"GIF89a")]);
    images_until(&mut h, 1);
    h.get_by_label("Remove image").click();
    h.run();
    assert!(h.query_by_label("Remove image").is_none());
}

/// A bare Ask Lucid bar.
struct Ask {
    c: Composer,
    requests: Requests,
    engine: Eng,
}

#[test]
fn ask_lucid_menu_is_reduced() {
    // CHAT-222
    assert_eq!(
        plus_button_tip(&PlusMenuConfig::ask_lucid()),
        format!(
            "Add \u{b7} {}|Files or photos, and quick access to Knowledge.",
            if cfg!(target_os = "macos") {
                "Cmd+U"
            } else {
                "Ctrl+U"
            }
        )
    );
    let state = Ask {
        c: Composer::new(
            ComposerOpts::with_placeholder("Ask Lucid")
                .with_attachments(PlusMenuConfig::ask_lucid()),
        ),
        requests: Requests::default(),
        engine: Eng::new(POLICY_ON),
    };
    let mut h = Harness::builder().with_size(WIDE).build_ui_state(
        |ui, s: &mut Ask| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
            let _: Option<ComposerAction> = s.c.ui_with(ui, false, &ctx);
            s.c.plus_ui(ui, &ctx);
        },
        state,
    );
    h.run();
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    assert!(h.query_by_label("Add files or photos").is_some());
    assert!(h.query_by_label("Knowledge").is_some());
    for gone in ["Add folder", "Skills", "Connectors (MCP)"] {
        assert!(h.query_by_label(gone).is_none(), "{gone}");
    }
}

fn staged(id: &str, bytes: u64) -> StagedAttachment {
    StagedAttachment::from_json(&serde_json::json!({
        "id": id, "name": format!("{id}.txt"), "ext": "txt", "kind": "text", "label": "Plain text",
        "bytes": bytes, "stagedPath": "/s", "chars": 1, "truncated": false
    }))
    .expect("staged")
}

#[test]
fn queued_files_come_back() {
    // CHAT-034, CHAT-227, CHAT-228, APPA-213 (take/restore)
    let eng = Eng::new(POLICY_ON);
    let reqs = Requests::default();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &reqs, &eng);
    let mut tray = Tray::new();
    tray.ensure_policy(ctx.engine());
    tray.drain(ctx.engine());
    tray.restore(&[staged("a", 1)]);
    let taken = tray.take();
    assert_eq!(taken.len(), 1);
    assert!(tray.items().is_empty());
    tray.restore(&taken);
    assert_eq!(tray.ids(), ["a"]);
    // describe: one found, one missing.
    *eng.policy.lock().expect("p") = String::new();
    let (b, c) = (staged("b", 2), staged("c", 30 * 1024 * 1024));
    let answer = serde_json::json!({ "ok": true, "data": { "ok": true, "attachments": [
        { "id": "b", "name": "b.txt", "ext": "txt", "kind": "text", "label": "Plain text", "bytes": 2, "stagedPath": "/s", "chars": 1, "truncated": false },
        { "id": "c", "name": "c.txt", "ext": "txt", "kind": "text", "label": "Plain text", "bytes": c.bytes, "stagedPath": "/s", "chars": 1, "truncated": false },
        { "id": "zzz", "name": "z.txt", "stagedPath": "/s" }
    ], "missing": ["d"] } });
    eng.hold("/api/attachments/describe");
    tray.adopt_ids(vec!["b".into(), "c".into(), "d".into()], ctx.engine());
    let held = std::mem::take(&mut *eng.held.lock().expect("held"));
    for (_, reply) in held {
        reply(Ok(answer.to_string()));
    }
    tray.drain(ctx.engine());
    assert_eq!(
        tray.take_restore_notes(),
        ["1 attached file is no longer available; add it again."]
    );
    assert_eq!(tray.ids(), ["a", b.id.as_str()]);
    let c_item = tray
        .items()
        .iter()
        .find(|i| i.view.name == "c.txt")
        .expect("c");
    assert_eq!(c_item.view.state, ChipState::Blocked, "over the size limit");
    assert_eq!(
        c_item.view.reason.as_deref(),
        Some("It is larger than the 25.0 MB limit per file.")
    );
    // An engine that cannot describe brings nothing back.
    eng.fail("/api/attachments/describe");
    tray.adopt_ids(vec!["x".into(), "y".into()], ctx.engine());
    tray.drain(ctx.engine());
    assert_eq!(
        tray.take_restore_notes(),
        ["LUCID's engine did not answer. 2 attached files were not brought back; add them again."]
    );
}

fn shell(engine: Eng, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

fn snap(h: &mut Harness<'static, Shell>, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

/// The tray with a ready, a scanning and a blocked chip, and an image in the strip.
fn tray_evidence(theme: &str, size: Vec2, tag: &str) {
    let eng = Eng::new(POLICY_ON);
    let mut h = shell(eng.clone(), theme, size);
    let d = tmp(&format!("ev-{tag}"));
    drop_paths(
        &mut h,
        &[
            file(&d, "quarterly report.pdf", &[b'x'; 14_540]),
            file(&d, "setup.exe", b"MZ"),
            file(&d, "screenshot.png", b"\x89PNG\r\n\x1a\nabc"),
        ],
    );
    images_until(&mut h, 1);
    eng.hold("/api/attachments");
    drop_paths(&mut h, &[file(&d, "notes.md", b"# notes")]);
    // The bar under a file being scanned goes round every 1.25 s: the picture is taken at a fixed time, however
    // many frames it took to get here.
    let at = 20.25;
    assert!(h.ctx.input(|i| i.time) < at, "the still comes later now");
    while h.ctx.input(|i| i.time) < at {
        h.step();
    }
    snap(&mut h, &format!("CHAT-014-after-{tag}"));
}

/// The "+" menu open above the bar.
fn menu_evidence(theme: &str, size: Vec2, tag: &str) {
    let mut h = shell(Eng::new(POLICY_ON), theme, size);
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    snap(&mut h, &format!("APPA-098-after-{tag}"));
}

#[test]
fn chat_014_lucid_dark_wide() {
    tray_evidence("lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn appa_098_lucid_dark_wide() {
    menu_evidence("lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn chat_014_lucid_dark_narrow() {
    tray_evidence("lucid-dark", NARROW, "lucid-dark-narrow");
}

#[test]
fn appa_098_lucid_dark_narrow() {
    menu_evidence("lucid-dark", NARROW, "lucid-dark-narrow");
}

#[test]
fn chat_014_lucid_light_wide() {
    tray_evidence("lucid-light", WIDE, "lucid-light-wide");
}

#[test]
fn appa_098_lucid_light_wide() {
    menu_evidence("lucid-light", WIDE, "lucid-light-wide");
}

#[test]
fn chat_014_lucid_light_narrow() {
    tray_evidence("lucid-light", NARROW, "lucid-light-narrow");
}

#[test]
fn appa_098_lucid_light_narrow() {
    menu_evidence("lucid-light", NARROW, "lucid-light-narrow");
}

/// APPA-487, APPA-490, CHAT-118: a file sent mid-turn waits for the chooser, refuses a push and
/// runs with its own prompt.
#[test]
fn a_queued_prompt_takes_its_file_with_it() {
    let eng = Eng::new(POLICY_ON);
    eng.hold("/api/chat");
    let mut h = direct(&eng);
    let send = |h: &mut _, text: &str| {
        let h: &mut Harness<'static, Direct> = h;
        h.get_by_role(egui::accesskit::Role::MultilineTextInput)
            .focus();
        h.run();
        h.get_by_role(egui::accesskit::Role::MultilineTextInput)
            .type_text(text);
        h.run();
        h.key_press(Key::Enter);
        h.run();
    };
    send(&mut h, "first");
    let d = tmp("queued");
    pick(&mut h, &file(&d, "notes.txt", b"hello"));
    send(&mut h, "with file");
    h.get_by_label("Push mid-turn").click();
    h.run();
    assert!(
        eng.calls_to("/api/interject").is_empty(),
        "a push is text only"
    );
    h.get_by_label("Queue for next turn").click();
    h.run();
    assert!(h.query_by_label("notes.txt, 5 B").is_none(), "off the bar");
    assert!(h.query_by_label("1 file").is_some(), "on the pill");
    eng.release();
    for _ in 0..4 {
        h.run();
    }
    let chat = eng.calls_to("/api/chat");
    assert_eq!(chat.len(), 2, "{chat:?}");
    assert_eq!(chat[1]["text"], "with file");
    assert_eq!(chat[1]["attachments"].as_array().map(Vec::len), Some(1));
}

/// CHAT-010: an image pasted into the focused field joins the strip and goes with the prompt.
#[test]
fn a_pasted_image_goes_with_the_prompt() {
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    h.run();
    let image = egui::ColorImage::filled([2, 2], egui::Color32::RED);
    h.event(egui::Event::PasteImage(Arc::new(image)));
    h.run();
    assert_eq!(h.state().requests.take_toasts()[0].title, "Image attached");
    h.key_press(Key::Enter);
    h.run();
    let chat = eng.calls_to("/api/chat");
    let sent = &chat[0]["images"][0];
    assert_eq!(sent["mimeType"], "image/png");
    assert!(sent["data"].as_str().expect("data").starts_with("iVBOR"));
}

/// Image thumbnails and file chips close up when one is taken off.
#[test]
fn a_second_press_takes_no_second_attachment() {
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("twice");
    drop_paths(
        &mut h,
        &[
            file(&d, "a.gif", b"GIF89a"),
            file(&d, "b.gif", b"GIF89a"),
            file(&d, "c.gif", b"GIF89a"),
        ],
    );
    images_until(&mut h, 3);
    double_press::one_each(&mut h, "Remove image", |h| {
        3 - h.query_all_by_label("Remove image").count()
    });
    let mut h = direct(&eng);
    for dir in ["a", "b", "c"] {
        drop_paths(&mut h, &[file(&d, &format!("{dir}/n.txt"), dir.as_bytes())]);
    }
    double_press::one_each(&mut h, "Remove n.txt", |h| {
        3 - h.query_all_by_label("Remove n.txt").count()
    });
}

/// A picked element from the Preview goes on the main composer: the document is staged and scanned
/// like any file, the picture goes to the image strip.
#[test]
fn a_picked_element_is_staged_under_lucids_own_name() {
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3]))
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    let picked = lucid_ui::areas::preview::PickedElement {
        file_name: "picked-element-1.md".to_owned(),
        selector: "#go > b".to_owned(),
        document: Arc::from(&b"# Element picked"[..]),
        shot: Some(("picked-element-1.png".to_owned(), png.into_inner().into())),
    };
    let s = h.state_mut();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
    s.area
        .on_event(&lucid_ui::areas::ShellEvent::of(picked), &ctx);
    h.run();
    h.run();
    let staged = eng.calls_to("/api/attachments");
    assert_eq!(staged.len(), 1, "{staged:?}");
    assert_eq!(staged[0]["name"], "picked-element-1.md");
    assert_eq!(staged[0]["dataBase64"], "IyBFbGVtZW50IHBpY2tlZA==");
    assert!(staged[0]["sourcePath"].is_null(), "{staged:?}");
    assert!(
        h.query_all_by_label_contains("#go > b").next().is_some(),
        "the chip names the element"
    );
    assert!(
        h.query_all_by_label_contains("picked-element-1.png")
            .next()
            .is_some(),
        "the picture"
    );
}

/// [`FakeDialogs`] the test keeps a hand on while the shell runs it.
#[derive(Debug, Clone, Default)]
struct Picker(Arc<Mutex<FakeDialogs>>);

impl FileDialogs for Picker {
    fn open(&mut self, ticket: DialogTicket, dialog: FileDialog) {
        self.0.lock().expect("picker").open(ticket, dialog);
    }

    fn poll(&mut self) -> Vec<(DialogTicket, FileDialogResult)> {
        self.0.lock().expect("picker").poll()
    }
}

/// A press and release of the pointer at the middle of `label`: whatever lies on top there
/// gets it.
fn press(h: &mut Harness<'static, Shell>, label: &str) {
    let at = h.get_by_label(label).rect().center();
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    h.drop_at(at);
    h.run();
}

fn dialog_shell(engine: &Eng, picker: &Picker, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone())).with_dialogs(Box::new(picker.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

#[test]
fn add_files_and_folder_use_the_system_dialog_at_every_size() {
    // CHAT-003, CHAT-004
    let d = tmp("dialog");
    let one = file(&d, "a.txt", b"a");
    file(&d, "proj/b.txt", b"bb");
    for theme in ["lucid-dark", "lucid-light"] {
        for size in [
            NARROW,
            WIDE,
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let at = format!("{theme} {size}");
            let eng = Eng::new(POLICY_ON);
            let picker = Picker::default();
            picker.0.lock().expect("picker").script.extend([
                FileDialogResult::Cancelled,
                FileDialogResult::PickedMany(vec![one.clone()]),
                FileDialogResult::Picked(d.join("proj")),
                FileDialogResult::Failed("no file dialog on this system".to_owned()),
            ]);
            let mut h = dialog_shell(&eng, &picker, theme, size);
            let choose = |h: &mut Harness<'static, Shell>, row: &str| {
                press(h, PLUS_BUTTON_NAME);
                press(h, row);
                h.step();
                h.run();
            };
            choose(&mut h, "Add files or photos");
            assert!(eng.calls_to("/api/attachments").is_empty(), "{at}: cancel");
            assert!(h.query_by_label(PATH_FIELD_FILES).is_none(), "{at}");
            assert!(h.get_by_label(PLUS_BUTTON_NAME).is_focused(), "{at}");
            choose(&mut h, "Add files or photos");
            choose(&mut h, "Add folder");
            until(&mut h, "the folder", |_| {
                eng.calls_to("/api/attachments").len() == 2
            });
            let staged: Vec<_> = eng
                .calls_to("/api/attachments")
                .iter()
                .map(|b| b["name"].as_str().expect("name").to_owned())
                .collect();
            assert_eq!(staged, ["a.txt", "b.txt"], "{at}");
            choose(&mut h, "Add files or photos");
            assert!(h.get_by_label(PATH_FIELD_FILES).is_focused(), "{at}");
            assert!(
                h.query_by_label("no file dialog on this system: type the path instead.")
                    .is_some(),
                "{at}"
            );
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{at}: {report:?}");
            h.key_press(Key::Escape);
            h.run();
            h.run();
            assert!(h.query_by_label(PATH_FIELD_FILES).is_none(), "{at}: Esc");
            assert!(h.get_by_label(PLUS_BUTTON_NAME).is_focused(), "{at}");
            let asked = &picker.0.lock().expect("picker").asked;
            assert!(
                matches!(
                    asked.as_slice(),
                    [
                        FileDialog::PickFiles { title: files, .. },
                        FileDialog::PickFiles { .. },
                        FileDialog::PickFolder { title: folder, .. },
                        FileDialog::PickFiles { .. },
                    ] if files == "Add files or photos" && folder == "Add folder"
                ),
                "{at}: {asked:?}"
            );
        }
    }
}

#[test]
fn a_second_pick_waits_for_the_open_dialog() {
    // A dialog that has not answered yet must not get a sibling.
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    for row in ["Add files or photos", "Add folder"] {
        h.get_by_label(PLUS_BUTTON_NAME).click();
        h.run();
        h.get_by_label(row).click();
        h.run();
    }
    let asked = answer(&mut h, FileDialogResult::Cancelled);
    assert!(matches!(asked, FileDialog::PickFiles { .. }), "{asked:?}");
}

/// A bar of its own, with what it asked to send.
#[cfg(unix)]
struct Bar {
    c: Composer,
    requests: Requests,
    engine: Eng,
    sent: Vec<ComposerAction>,
}

/// An image read that does not end until the test writes to the pipe: what only an image read off
/// the UI thread survives.
#[cfg(unix)]
fn pipe(dir: &Path, name: &str) -> PickedFile {
    let path = dir.join(name);
    let made = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "{made}");
    let mut file = PickedFile::named(name.to_owned(), 8);
    file.path = Some(path);
    file
}

#[cfg(unix)]
#[test]
fn an_image_still_being_read_holds_send_and_keeps_its_place() {
    let eng = Eng::new(POLICY_ON);
    let state = Bar {
        c: Composer::new(ComposerOpts::default().with_attachments(PlusMenuConfig::full())),
        requests: Requests::default(),
        engine: eng,
        sent: Vec::new(),
    };
    let mut h = Harness::builder().with_size(WIDE).build_ui_state(
        |ui, s: &mut Bar| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
            s.sent.extend(s.c.ui_with(ui, false, &ctx));
        },
        state,
    );
    h.run();
    let d = tmp("pipe");
    let slow = pipe(&d, "slow.png");
    let pipe_path = slow.path.clone().expect("a path");
    // Two picks: the second is read while the first still waits.
    let fast = PickedFile::from_path(&file(&d, "fast.png", b"\x89PNG\r\n\x1a\n")).expect("fast");
    for picked in [slow, fast] {
        let s = h.state_mut();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
        s.c.add_files(vec![picked], AddFrom::Files, &ctx);
    }
    h.run_steps(3);
    assert_eq!(
        h.state().c.draft_atts(),
        2,
        "both count while they are read"
    );
    assert!(
        h.query_by_label("Remove image").is_none(),
        "none is shown yet"
    );

    let field = h.get_by_role(egui::accesskit::Role::MultilineTextInput);
    field.focus();
    h.run_steps(2);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .type_text("look");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert!(h.state().sent.is_empty(), "held");
    assert_eq!(h.state().c.text(), "look", "the prompt stays");
    let titles: Vec<_> = h
        .state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert!(
        titles.iter().any(|t| t == "Files are still being scanned"),
        "{titles:?}"
    );

    let writer = std::thread::spawn(move || std::fs::write(pipe_path, b"\x89PNG\r\n\x1a\n"));
    images_until(&mut h, 2);
    writer.join().expect("writer").expect("written");
    let names: Vec<_> = h
        .state()
        .c
        .images()
        .iter()
        .filter_map(|a| a.name.as_deref())
        .collect();
    assert_eq!(
        names,
        ["slow.png", "fast.png"],
        "the order they were picked in"
    );
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().sent, [ComposerAction::Send("look".to_owned())]);
}

/// The pointer rests on the chip and its tooltip gives `line`.
fn chip_says(h: &mut Harness<'static, Direct>, chip: &str, line: &str) {
    let at = h.get_by_label(chip).rect().center();
    h.hover_at(at);
    for _ in 0..40 {
        h.step();
    }
    assert!(h.query_by_label_contains(line).is_some(), "{chip}: {line}");
}

fn pick_many(h: &mut Harness<'static, Direct>, paths: Vec<PathBuf>) {
    h.get_by_label(PLUS_BUTTON_NAME).click();
    h.run();
    h.get_by_label("Add files or photos").click();
    h.run();
    answer(h, FileDialogResult::PickedMany(paths));
}

#[test]
fn several_picked_files_stage_and_a_bad_one_is_blocked() {
    // CHAT-003
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("many");
    pick_many(
        &mut h,
        vec![
            file(&d, "a.txt", b"a"),
            d.join("gone.txt"),
            file(&d, "b.txt", b"bb"),
        ],
    );
    assert!(h.query_by_label("a.txt, 1 B").is_some());
    assert!(h.query_by_label("b.txt, 2 B").is_some());
    chip_says(
        &mut h,
        "gone.txt, Blocked",
        "Blocked: The file could not be read.",
    );
    assert_eq!(eng.calls_to("/api/attachments").len(), 2);
}

#[test]
fn picked_files_over_the_limit_say_so() {
    // CHAT-003
    let eng = Eng::new(POLICY_ON);
    let mut h = direct(&eng);
    let d = tmp("many-over");
    let paths = (0..11)
        .map(|i| file(&d, &format!("f{i:02}.txt"), b"x"))
        .collect();
    pick_many(&mut h, paths);
    for _ in 0..12 {
        h.run();
    }
    assert_eq!(eng.calls_to("/api/attachments").len(), 10);
    chip_says(
        &mut h,
        "f10.txt, Blocked",
        "Blocked: Up to 10 files per message, images included.",
    );
}
