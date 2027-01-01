// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Editor panel's editing half in the real shell (WORKSPACE-437..455): "Open in editor" on a
//! tool step, Edit, typing, Save through the engine with its conflict, gate, failure and time-out
//! answers, Save As, the close guard and the draft that survives a restart. The engine is a fake
//! that answers as `/api/editor/*` does.

mod chat_fake;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::{
    DialogTicket, Engine, EngineCall, EngineError, EngineReply, EngineStream, FakeDialogs,
    FileDialog, FileDialogResult, FileDialogs, MemPrefs, StreamCall, UiPrefs,
};
use lucid_ui::shell::Shell;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const PATH: &str = "/w/src/greet.ts";
const DISK: &str = "export const a = 1;\n";

#[derive(Default)]
struct State {
    /// The answers to `/api/editor/save`, front first; none left means an error.
    saves: VecDeque<Result<String, EngineError>>,
    /// Every save body.
    saved: Vec<serde_json::Value>,
    /// The answer to a read, `None` for an error.
    disk: Option<String>,
    /// The reply links to the file, and a read of it is refused with this.
    refused: Option<&'static str>,
    /// Hold save replies instead of answering.
    hold: bool,
    /// Hold the answer of the next read.
    hold_read: bool,
    /// The turn announces a DESIGN.md.
    design: bool,
    held: Vec<EngineReply>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("held", &self.held.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default)]
struct Fake(Arc<Mutex<State>>);

impl Fake {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().expect("state")
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "an engine answer, as the script queues it"
)]
fn ok(data: &serde_json::Value) -> Result<String, EngineError> {
    Ok(serde_json::json!({"ok": true, "data": data}).to_string())
}

/// The answer to a read: the text on disk, or a failure.
fn read_ok(disk: Option<&str>) -> Result<String, EngineError> {
    ok(&match disk {
        Some(content) => serde_json::json!({"ok": true, "path": PATH,
            "content": content, "sha256": "sha-1", "mtime": 1.0}),
        None => serde_json::json!({"ok": false, "error": "nope"}),
    })
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        match call.path.as_str() {
            "/api/chat" => {
                let text = match self.state().refused {
                    Some(_) => "See [the file](/w/src/greet.ts).",
                    None => "Done.",
                };
                let step = serde_json::json!({"type": "tool", "id": "t1", "name": "write",
                    "detail": "greet.ts", "input": "{}", "intent": "Writing greet",
                    "code": {"path": PATH, "content": DISK}});
                let mut body = vec![
                    step.to_string(),
                    serde_json::json!({"type": "token", "text": text}).to_string(),
                    serde_json::json!({"type": "done", "text": text, "model": "m"}).to_string(),
                ];
                if self.state().design {
                    body.insert(
                        2,
                        serde_json::json!({"type": "design-available"}).to_string(),
                    );
                }
                reply(Ok(body.join("\n")));
            }
            "/api/editor/file" => {
                let mut s = self.state();
                if std::mem::take(&mut s.hold_read) {
                    s.held.push(reply);
                    return;
                }
                let (disk, refused) = (s.disk.clone(), s.refused);
                drop(s);
                reply(match refused {
                    Some(error) => ok(&serde_json::json!({"ok": false, "error": error})),
                    None => read_ok(disk.as_deref()),
                });
            }
            "/api/editor/save" => {
                let mut s = self.state();
                s.saved.push(
                    serde_json::from_str(call.body.as_deref().unwrap_or_default()).expect("body"),
                );
                if s.hold {
                    s.held.push(reply);
                    return;
                }
                let next = s.saves.pop_front().unwrap_or(Err(EngineError::NotStarted));
                drop(s);
                reply(next);
            }
            "/api/chat/file-link" => reply(ok(&serde_json::json!({"path": PATH}))),
            "/api/design" => reply(ok(&serde_json::json!({"exists": false}))),
            _ => reply(Ok(r#"{"ok":true}"#.to_owned())),
        }
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// Preferences shared between two shells, as the file store outlives a launch.
#[derive(Debug, Clone, Default)]
struct Shared(Arc<Mutex<MemPrefs>>);

impl UiPrefs for Shared {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().expect("prefs").get(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), lucid_ui::areas::PrefsWriteError> {
        self.0.lock().expect("prefs").set(key, value)
    }
    fn remove(&self, key: &str) -> Result<(), lucid_ui::areas::PrefsWriteError> {
        self.0.lock().expect("prefs").remove(key)
    }
}

/// Dialogs shared with the test, so it can read what was asked.
#[derive(Debug, Clone, Default)]
struct Dialogs(Arc<Mutex<FakeDialogs>>);

impl FileDialogs for Dialogs {
    fn open(&mut self, ticket: DialogTicket, dialog: FileDialog) {
        self.0.lock().expect("dialogs").open(ticket, dialog);
    }
    fn poll(&mut self) -> Vec<(DialogTicket, FileDialogResult)> {
        self.0.lock().expect("dialogs").poll()
    }
}

type App = Harness<'static, Shell>;

fn app(fake: &Fake, prefs: &Shared, dialogs: &Dialogs) -> App {
    let mut shell = Shell::new(Box::new(fake.clone()))
        .with_prefs(Box::new(prefs.clone()))
        .with_dialogs(Box::new(dialogs.clone()));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(WIDE)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(2);
    h.ctx
        .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
    h
}

/// Sends a prompt; the answer holds a write step of [`PATH`].
fn ask(h: &mut App) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(2);
    h.get_by_role(Role::MultilineTextInput).type_text("go");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// The panel with the step's file open from disk.
fn open_file(fake: &Fake) -> (App, Shared) {
    fake.state().disk.get_or_insert_with(|| DISK.to_owned());
    let prefs = Shared::default();
    let mut h = app(fake, &prefs, &Dialogs::default());
    ask(&mut h);
    expand(&mut h);
    h.get_by_label("Open in editor").click();
    h.run_steps(5);
    (h, prefs)
}

fn body(h: &App, title: &str) -> String {
    h.get_by_role_and_label(Role::MultilineTextInput, title)
        .value()
        .unwrap_or_default()
}

/// Edit, then type `more` at the end of the document.
fn edit_and_type(h: &mut App, title: &str, more: &str) {
    h.get_by_label("Edit").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::MultilineTextInput, title)
        .focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::MultilineTextInput, title)
        .type_text(more);
    h.run_steps(3);
}

fn ctrl_s(h: &mut App) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(4);
}

/// Opens the finished turn's steps and the write step's own row.
fn expand(h: &mut App) {
    h.get_by_label("1 step \u{b7} 1 file").click();
    h.run_steps(12);
    h.get_by_label_contains("Writing greet").click();
    h.run_steps(4);
}

fn has(h: &App, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn saved_ok(path: &str, sha: &str) -> Result<String, EngineError> {
    ok(&serde_json::json!({"ok": true, "path": path, "sha256": sha, "mtime": 2.0}))
}

#[test]
fn a_step_opens_its_file_read_only_then_saves_the_edit_with_the_read_hash() {
    let fake = Fake::default();
    let (mut h, prefs) = open_file(&fake);
    assert!(has(&h, "Read-only"));
    assert_eq!(body(&h, "greet.ts"), DISK);
    edit_and_type(&mut h, "greet.ts", "//x\n");
    assert!(has(&h, "Modified") && has(&h, "Unsaved changes"));
    fake.state().saves.push_back(saved_ok(PATH, "sha-2"));
    ctrl_s(&mut h);
    assert!(has(&h, "Saved"));
    assert!(!has(&h, "Unsaved changes"));
    let sent = fake.state().saved[0].clone();
    assert_eq!(sent["path"], PATH);
    assert_eq!(sent["baseSha"], "sha-1");
    assert_eq!(sent["content"], format!("{DISK}//x\n"));
    assert_eq!(sent["overwrite"], false);
    assert_eq!(prefs.get("lucid.ide-draft"), None, "nothing left unsaved");
}

#[test]
fn a_conflict_asks_before_overwriting_and_reload_takes_the_disk_text() {
    let fake = Fake::default();
    let (mut h, _) = open_file(&fake);
    edit_and_type(&mut h, "greet.ts", "mine\n");
    let conflict = || {
        ok(&serde_json::json!({"ok": false, "conflict": true,
            "error": "This file changed on disk since you opened it."}))
    };
    fake.state().saves.push_back(conflict());
    h.get_by_label("Save").click();
    h.run_steps(4);
    assert!(has(&h, "This file changed on disk since you opened it."));
    assert!(has(&h, "Conflict"));
    assert_eq!(
        fake.state().saved.len(),
        1,
        "nothing was overwritten unasked"
    );
    fake.state().saves.push_back(saved_ok(PATH, "sha-3"));
    h.get_by_label("Overwrite").click();
    h.run_steps(4);
    assert_eq!(fake.state().saved[1]["overwrite"], true);
    assert!(has(&h, "Saved"));

    h.get_by_role_and_label(Role::MultilineTextInput, "greet.ts")
        .type_text("again");
    h.run_steps(2);
    fake.state().saves.push_back(conflict());
    fake.state().disk = Some("theirs\n".to_owned());
    ctrl_s(&mut h);
    h.get_by_label("Reload from disk").click();
    h.run_steps(5);
    assert_eq!(body(&h, "greet.ts"), "theirs\n");
    assert!(has(&h, "Reloaded"));
}

/// A conflict, then "Reload from disk" whose answer is held back, then typing.
fn type_while_reloading() -> (Fake, App, Shared) {
    let fake = Fake::default();
    let (mut h, prefs) = open_file(&fake);
    edit_and_type(&mut h, "greet.ts", "mine\n");
    fake.state().saves.push_back(ok(
        &serde_json::json!({"ok": false, "conflict": true, "error": "changed"}),
    ));
    ctrl_s(&mut h);
    fake.state().hold_read = true;
    h.get_by_label("Reload from disk").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MultilineTextInput, "greet.ts")
        .focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::MultilineTextInput, "greet.ts")
        .type_text("later");
    h.run_steps(3);
    assert!(body(&h, "greet.ts").contains("later"), "the typing arrived");
    (fake, h, prefs)
}

fn answer_read(fake: &Fake, h: &mut App, disk: &str) {
    let reply = fake.state().held.pop().expect("a read is held");
    reply(read_ok(Some(disk)));
    h.run_steps(4);
}

#[test]
fn text_typed_during_a_reload_is_kept_until_the_user_drops_it() {
    let (fake, mut h, _) = type_while_reloading();
    answer_read(&fake, &mut h, "theirs\n");
    let mine = body(&h, "greet.ts");
    assert!(mine.contains("mine\n") && mine.contains("later"), "{mine}");
    assert!(has(
        &h,
        "You typed while the file was read from disk. Reloading drops what you typed."
    ));
    // Asked for again, with nothing typed since, it takes the disk text.
    fake.state().disk = Some("theirs\n".to_owned());
    h.get_by_label("Reload from disk").click();
    h.run_steps(5);
    assert_eq!(body(&h, "greet.ts"), "theirs\n");
    assert!(has(&h, "Reloaded"));
}

#[test]
fn a_reload_answered_after_a_save_does_not_bring_the_old_text_back() {
    let (fake, mut h, _) = type_while_reloading();
    fake.state().saves.push_back(saved_ok(PATH, "sha-2"));
    ctrl_s(&mut h);
    assert!(has(&h, "Saved"));
    let mine = body(&h, "greet.ts");
    answer_read(&fake, &mut h, "theirs\n");
    assert_eq!(body(&h, "greet.ts"), mine);
    assert!(has(&h, "Saved"));
}

#[test]
fn a_save_as_that_failed_asks_for_a_new_place() {
    for (answer, said) in [
        (
            serde_json::json!({"ok": false, "error": "cannot write there"}),
            "cannot write there",
        ),
        (
            serde_json::json!({"ok": false, "blocked": true, "reason": "a key is in it"}),
            "a key is in it",
        ),
    ] {
        let fake = Fake::default();
        let dialogs = Dialogs::default();
        for dir in ["/w/out", "/w/other"] {
            let mut d = dialogs.0.lock().expect("dialogs");
            d.script.push_back(FileDialogResult::Picked(dir.into()));
        }
        let mut h = app(&fake, &Shared::default(), &dialogs);
        ask(&mut h);
        expand(&mut h);
        h.get_by_label("Open in editor").click();
        h.run_steps(5);
        edit_and_type(&mut h, "greet.ts", "x");
        ctrl_s(&mut h);
        fake.state().saves.push_back(ok(&answer));
        h.get_by_label("OK").click();
        h.run_steps(5);
        assert!(has(&h, said));
        h.get_by_label("OK").click();
        h.run_steps(3);
        ctrl_s(&mut h);
        assert!(has(&h, "Save as"), "{said}");
        fake.state()
            .saves
            .push_back(saved_ok("/w/other/snippet.ts", "sha-2"));
        h.get_by_label("OK").click();
        h.run_steps(5);
        let s = fake.state();
        let to: Vec<_> = s.saved.iter().map(|b| b["path"].clone()).collect();
        assert_eq!(to, ["/w/out/snippet.ts", "/w/other/snippet.ts"]);
    }
}

#[test]
fn the_gate_a_refusal_and_no_answer_never_read_as_saved() {
    let fake = Fake::default();
    let (mut h, prefs) = open_file(&fake);
    edit_and_type(&mut h, "greet.ts", "x");
    for (answer, message, status) in [
        (
            ok(&serde_json::json!({"ok": false, "blocked": true,
                "reason": "The scanner is unavailable, so the save was blocked (fail-closed)."})),
            "The scanner is unavailable, so the save was blocked (fail-closed).",
            "Blocked by gate",
        ),
        (
            ok(&serde_json::json!({"ok": false,
                "error": "Save location must be inside your home folder."})),
            "Save location must be inside your home folder.",
            "Save failed",
        ),
        (
            Err(EngineError::NotStarted),
            "The engine did not answer. Try again in a moment.",
            "Save failed",
        ),
        (
            Ok("not json".to_owned()),
            "The engine did not answer. Try again in a moment.",
            "Save failed",
        ),
    ] {
        fake.state().saves.push_back(answer);
        ctrl_s(&mut h);
        assert!(has(&h, message), "{message}");
        assert!(has(&h, status) && !has(&h, "Saved"), "{status}");
        assert!(has(&h, "Unsaved changes"));
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(has(&h, "Modified"));
    }
    h.run_steps(70);
    assert!(
        prefs
            .get("lucid.ide-draft")
            .is_some_and(|d| d.contains("1;\\nx")),
        "the text is kept"
    );
}

#[test]
fn a_save_nobody_answers_times_out_and_offers_retry() {
    let fake = Fake::default();
    fake.state().hold = true;
    let (mut h, _) = open_file(&fake);
    edit_and_type(&mut h, "greet.ts", "x");
    ctrl_s(&mut h);
    assert!(has(&h, "Saving\u{2026}"));
    ctrl_s(&mut h);
    assert_eq!(fake.state().saved.len(), 1, "no second save while one runs");
    // 20 s of frames at 1/60 s each.
    h.run_steps(1300);
    assert!(has(&h, "Save timed out"));
    h.get_by_label("Retry").click();
    h.run_steps(3);
    assert_eq!(fake.state().saved.len(), 2);
}

#[test]
fn closing_with_unsaved_text_asks_first() {
    let fake = Fake::default();
    let (mut h, prefs) = open_file(&fake);
    edit_and_type(&mut h, "greet.ts", "x");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(has(&h, "You have unsaved changes."));
    h.get_by_label("Keep editing").click();
    h.run_steps(3);
    assert_eq!(body(&h, "greet.ts"), format!("{DISK}x"));
    h.get_by_label("Close (Esc)").click();
    h.run_steps(3);
    h.get_by_label("Discard & close").click();
    h.run_steps(3);
    assert!(!has(&h, "Close (Esc)"));
    h.run_steps(70);
    assert_eq!(prefs.get("lucid.ide-draft"), None);
}

#[test]
fn another_snippet_does_not_replace_unsaved_text_unasked() {
    let fake = Fake::default();
    let (mut h, _) = open_file(&fake);
    edit_and_type(&mut h, "greet.ts", "x");
    h.get_by_label("Open in editor").click();
    h.run_steps(5);
    assert!(has(&h, "You have unsaved changes."));
    assert_eq!(body(&h, "greet.ts"), format!("{DISK}x"));
    h.get_by_label("Discard & open").click();
    h.run_steps(3);
    assert_eq!(body(&h, "greet.ts"), DISK);
}

#[test]
fn unsaved_text_comes_back_after_a_restart_and_still_checks_the_disk() {
    let fake = Fake::default();
    let (mut h, prefs) = open_file(&fake);
    edit_and_type(&mut h, "greet.ts", "kept\n");
    h.run_steps(70);
    drop(h);
    let mut h = app(&fake, &prefs, &Dialogs::default());
    h.run_steps(3);
    assert!(has(
        &h,
        "Unsaved changes from your last session were restored."
    ));
    assert_eq!(body(&h, "greet.ts"), format!("{DISK}kept\n"));
    fake.state().saves.push_back(saved_ok(PATH, "sha-9"));
    ctrl_s(&mut h);
    assert_eq!(fake.state().saved[0]["baseSha"], "sha-1");
    assert_eq!(prefs.get("lucid.ide-draft"), None);
}

#[test]
fn a_file_that_cannot_be_read_opens_what_the_step_wrote() {
    let fake = Fake::default();
    let prefs = Shared::default();
    let mut h = app(&fake, &prefs, &Dialogs::default());
    ask(&mut h);
    expand(&mut h);
    h.get_by_label("Open in editor").click();
    h.run_steps(5);
    assert_eq!(body(&h, "greet.ts"), DISK);
    assert!(has(&h, "Read-only"));
}

#[test]
fn a_snippet_is_saved_as_a_new_file_and_an_existing_one_is_not_replaced_unasked() {
    let fake = Fake::default();
    let dialogs = Dialogs::default();
    dialogs
        .0
        .lock()
        .expect("dialogs")
        .script
        .push_back(FileDialogResult::Picked("/w/out".into()));
    let mut h = app(&fake, &Shared::default(), &dialogs);
    ask(&mut h);
    expand(&mut h);
    // The read fails, so the step's content opens with no file behind it.
    h.get_by_label("Open in editor").click();
    h.run_steps(5);
    edit_and_type(&mut h, "greet.ts", "x");
    ctrl_s(&mut h);
    let asked = dialogs.0.lock().expect("dialogs").asked.clone();
    assert!(
        matches!(&asked[..], [FileDialog::PickFolder { button_label, .. }] if button_label == "Save here"),
        "{asked:?}"
    );
    assert!(has(&h, "Save as"));
    fake.state()
        .saves
        .push_back(ok(&serde_json::json!({"ok": false, "conflict": true,
        "error": "A file already exists there."})));
    h.get_by_label("OK").click();
    h.run_steps(5);
    let sent = fake.state().saved[0].clone();
    assert_eq!(sent["path"], "/w/out/snippet.ts");
    assert_eq!(sent.get("baseSha"), None);
    assert!(has(&h, "A file already exists there."));
    fake.state()
        .saves
        .push_back(saved_ok("/w/out/snippet.ts", "sha-2"));
    h.get_by_label("Overwrite").click();
    h.run_steps(5);
    assert_eq!(fake.state().saved[1]["path"], "/w/out/snippet.ts");
    assert_eq!(fake.state().saved[1]["overwrite"], true);
    assert!(has(&h, "snippet.ts") && has(&h, "Saved"));
    assert_eq!(
        dialogs.0.lock().expect("dialogs").asked.len(),
        1,
        "the folder is not asked twice"
    );
}

#[test]
fn the_design_toast_opens_the_doc_or_says_there_is_none() {
    let fake = Fake::default();
    fake.state().design = true;
    let mut h = app(&fake, &Shared::default(), &Dialogs::default());
    ask(&mut h);
    h.get_by_label("Review in the IDE").click();
    h.run_steps(5);
    assert!(
        h.query_all_by_label_contains("No DESIGN.md yet")
            .next()
            .is_some()
    );
}

#[test]
fn a_file_that_does_not_open_says_why() {
    const WHY: &str =
        "This file is not UTF-8 text, so the editor does not open it: saving it would damage it.";
    for theme in ["lucid-dark", "lucid-light"] {
        for size in [
            WIDE,
            Vec2::new(940.0, 600.0),
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let fake = Fake::default();
            fake.state().refused = Some(WHY);
            let mut h = app(&fake, &Shared::default(), &Dialogs::default());
            h.state_mut().set_theme(theme);
            h.set_size(size);
            h.run_steps(2);
            ask(&mut h);
            h.get_by_role_and_label(Role::Link, "the file").click();
            h.run_steps(8);
            if let Ok(dir) = std::env::var("SHOT_DIR") {
                let picture = h.render().expect("rendered");
                picture
                    .save(format!("{dir}/rust-{theme}-{}.png", size.x))
                    .expect("saved");
            }
            assert!(has(&h, WHY), "{theme} {size:?}");
            assert!(has(&h, "Couldn't open the file"), "{theme} {size:?}");
            let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let said = h.get_by_label(WHY).rect();
            assert!(window.contains_rect(said), "{theme} {size:?} {said:?}");
            // A toast floats over the window, so its own button may touch what is under it.
            let mut report = lucid_ui_kit::audit::audit_harness(&h);
            report
                .violations
                .retain(|v| !v.message.contains("Dismiss notification"));
            assert!(report.violations.is_empty(), "{theme} {size:?}: {report:?}");
        }
    }
}
