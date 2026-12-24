// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session history export and import (`desktop/renderer/session_transfer_ui.ts`), driven through
//! the sessions screen against a fake engine and fake file dialogs (WORKSPACE-602..626).

mod repo_git_history;

use std::path::PathBuf;

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::{FileDialog, FileDialogResult};
use lucid_ui_kit::audit::audit_harness;
use repo_git_history::{Fake, Screen, click, harness, has};

const BUTTON: &str = "Export or import session history";
const TRANSFER: &str = "/api/sessions/transfer";
const EXPORT: &str = "/api/sessions/export";
const IMPORT: &str = "/api/sessions/import";
const INFO: &str =
    r#"{"project":"lucid","sessions":3,"lanes":[{"id":"l1","name":"builder","sessions":1}]}"#;
const BUILT: &str = r#"{"ok":true,"stage":"ok","file":"{}\n","filename":"lucid-2026-10-08.lucidhistory.json","exported":2,"blocked":0,"report":[]}"#;
const ONE_BLOCKED: &str = r#"{"ok":true,"stage":"ok","file":"{}\n","filename":"h.json","exported":1,"blocked":1,"report":[{"id":"a","title":"Fine","status":"exported"},{"id":"b","title":"Poisoned","status":"blocked","reason":"hidden or deceptive characters (zero-width)"}]}"#;
const ALL_BLOCKED: &str = r#"{"ok":false,"stage":"empty","error":"Nothing was exported: every session was blocked by the scanner.","exported":0,"blocked":1,"report":[{"id":"b","title":"","status":"blocked","reason":"bidi"}]}"#;

fn engine() -> Fake {
    let engine = Fake::default();
    engine.set(TRANSFER, INFO);
    engine.set(EXPORT, BUILT);
    engine
}

fn export_dialog(engine: Fake) -> Screen {
    let mut h = harness(engine);
    click(&mut h, BUTTON);
    click(&mut h, "Export history\u{2026}");
    assert!(has(&h, "Export session history"), "the dialog did not open");
    h
}

fn marking(h: &mut Screen, text: &str) {
    const NAME: &str = "Classification marking (optional)";
    h.get_by_role_and_label(Role::TextInput, NAME).focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, NAME)
        .type_text(text);
    h.run_steps(3);
}

fn save_to(h: &mut Screen, result: FileDialogResult) {
    h.state_mut().dialogs.script.push_back(result);
}

#[test]
fn the_history_menu_opens_the_export_dialog_or_the_import_picker() {
    let mut h = harness(engine());
    assert!(!has(&h, "Export history"));
    click(&mut h, BUTTON);
    assert!(has(&h, "Export history\u{2026}") && has(&h, "Import history\u{2026}"));
    // Escape closes the menu.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!has(&h, "Export history"));
    // The keyboard picks an item.
    click(&mut h, BUTTON);
    h.get_by_label("Import history\u{2026}").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!has(&h, "Import history"));
    let asked = &h.state().dialogs.asked;
    assert!(
        matches!(&asked[..], [FileDialog::PickFile { filters, .. }] if filters[0].extensions == ["json"]),
        "{asked:?}"
    );
    // A cancelled pick does nothing.
    assert_eq!(h.state().engine.sent(IMPORT).len(), 0);
    assert!(!has(&h, "Nothing imported"));
}

#[test]
fn no_transfer_info_toasts_and_opens_nothing() {
    let mut h = harness(Fake::default());
    click(&mut h, BUTTON);
    click(&mut h, "Export history\u{2026}");
    assert!(has(&h, "Export history") && has(&h, "The engine did not answer."));
    assert!(!has(&h, "Export session history"));
}

#[test]
fn the_scope_picker_lists_the_project_and_each_agent() {
    let mut h = export_dialog(engine());
    let report = audit_harness(&h);
    assert!(report.violations.is_empty(), "{report:?}");
    click(&mut h, "Which sessions to export");
    assert!(has(&h, "This project: lucid (3 sessions)"));
    click(&mut h, "Agent: builder (1 session)");
    click(&mut h, "Export");
    assert_eq!(
        h.state().engine.sent(EXPORT),
        [r#"{"scope":{"kind":"lane","laneId":"l1"},"marking":"","includeImages":false}"#]
    );
}

#[test]
fn a_bad_marking_is_refused_before_the_engine_is_asked() {
    let mut h = export_dialog(engine());
    marking(&mut h, "CUI \u{e9}");
    click(&mut h, "Export");
    assert!(has(
        &h,
        "The marking must be plain ASCII on one line, at most 200 characters."
    ));
    assert_eq!(h.state().engine.sent(EXPORT).len(), 0);
}

#[test]
fn a_marking_stops_at_200_characters_and_is_sent_trimmed_with_the_images_choice() {
    let mut h = export_dialog(engine());
    marking(&mut h, &format!(" {}", "M".repeat(250)));
    click(
        &mut h,
        "Include images (keep off for a cross domain transfer)",
    );
    click(&mut h, "Export");
    let sent = h.state().engine.sent(EXPORT);
    let body: serde_json::Value = serde_json::from_str(&sent[0]).expect("json");
    assert_eq!(body["marking"], "M".repeat(199));
    assert_eq!(body["includeImages"], true);
    assert_eq!(body["scope"]["kind"], "project");
}

#[test]
fn an_export_scans_saves_and_reports_where() {
    let engine = engine();
    lock_hold(&engine, EXPORT);
    let mut h = export_dialog(engine);
    click(&mut h, "Export");
    assert!(has(&h, "Scanning\u{2026}"));
    // Disabled while the engine works: a second press sends nothing.
    click(&mut h, "Scanning\u{2026}");
    assert_eq!(h.state().engine.sent(EXPORT).len(), 1);
    save_to(
        &mut h,
        FileDialogResult::Picked(PathBuf::from("/tmp/h.json")),
    );
    h.state().engine.release(BUILT);
    h.run_steps(8);
    let asked = &h.state().dialogs.asked;
    let [
        FileDialog::SaveText {
            title,
            default_name,
            text,
            ..
        },
    ] = &asked[..]
    else {
        panic!("{asked:?}");
    };
    assert_eq!(title, "Save the session history");
    assert_eq!(default_name, "lucid-2026-10-08.lucidhistory.json");
    assert_eq!(text, "{}\n");
    assert!(has(&h, "Exported 2 sessions") && has(&h, "Saved to /tmp/h.json."));
    assert!(!has(&h, "Export session history"));
    assert!(!has(&h, "Sessions left out"));
}

fn lock_hold(engine: &Fake, path: &'static str) {
    repo_git_history::lock(&engine.0).hold = Some(path);
}

#[test]
fn cancel_while_scanning_drops_the_late_file() {
    let engine = engine();
    lock_hold(&engine, EXPORT);
    let mut h = export_dialog(engine);
    click(&mut h, "Export");
    click(&mut h, "Cancel");
    assert!(!has(&h, "Export session history"));
    h.state().engine.release(BUILT);
    h.run_steps(6);
    assert_eq!(h.state().dialogs.asked.len(), 0);
}

#[test]
fn a_cancelled_save_keeps_the_dialog_and_a_failed_one_says_why() {
    let mut h = export_dialog(engine());
    // The fake answers Cancelled when its script is empty.
    click(&mut h, "Export");
    assert!(has(&h, "Export session history") && !has(&h, "Exported"));
    save_to(&mut h, FileDialogResult::Failed("disk full".into()));
    click(&mut h, "Export");
    assert!(has(&h, "Not saved: disk full"));
    assert_eq!(h.state().dialogs.asked.len(), 2);
}

#[test]
fn blocked_sessions_are_named_after_the_export() {
    let engine = engine();
    engine.set(EXPORT, ONE_BLOCKED);
    let mut h = export_dialog(engine);
    save_to(
        &mut h,
        FileDialogResult::Picked(PathBuf::from("/tmp/h.json")),
    );
    click(&mut h, "Export");
    assert!(has(&h, "Exported 1 session"));
    assert!(has(&h, "Saved to /tmp/h.json. 1 blocked by the scanner."));
    assert!(has(&h, "Sessions left out") && has(&h, "Poisoned"));
    assert!(has(&h, "hidden or deceptive characters (zero-width)"));
    assert!(!has(&h, "Fine"));
    click(&mut h, "OK");
    assert!(!has(&h, "Sessions left out"));
}

#[test]
fn a_refused_export_says_why_inline_and_lists_what_was_left_out() {
    let engine = engine();
    engine.set(EXPORT, ALL_BLOCKED);
    let mut h = export_dialog(engine);
    click(&mut h, "Export");
    assert!(has(&h, "every session was blocked by the scanner"));
    // A session without a title is named by its id.
    assert!(has(&h, "Sessions left out") && has(&h, "bidi"));
    assert_eq!(h.state().dialogs.asked.len(), 0);
    // Escape closes the report first, then the dialog.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!has(&h, "Sessions left out") && has(&h, "Export session history"));
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!has(&h, "Export session history"));
}

#[test]
fn an_export_the_engine_never_answers_says_so() {
    let engine = Fake::default();
    engine.set(TRANSFER, INFO);
    let mut h = export_dialog(engine);
    click(&mut h, "Export");
    assert!(has(&h, "The engine did not answer."));
}

/// A file of this test's own, removed when dropped.
struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        let file = format!("lucid-history-{}-{name}", std::process::id());
        Self(std::env::temp_dir().join(file))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn import(h: &mut Screen, file: &TempFile) {
    save_to(h, FileDialogResult::Picked(file.0.clone()));
    click(h, BUTTON);
    click(h, "Import history\u{2026}");
    repo_git_history::settle(h, repo_git_history::import_landed);
}

#[test]
fn a_file_over_the_cap_is_refused_before_it_is_read() {
    let file = TempFile::new("big.json");
    // Sparse: the length is over the cap, nothing is written.
    let handle = std::fs::File::create(&file.0).expect("create");
    handle.set_len(64 * 1024 * 1024 + 1).expect("len");
    let mut h = harness(engine());
    import(&mut h, &file);
    assert!(has(&h, "Nothing imported"));
    assert!(has(&h, "That file is larger than any LUCID history file."));
    assert!(!has(&h, "Importing history"));
    assert_eq!(h.state().engine.sent(IMPORT).len(), 0);
}

#[test]
fn an_unreadable_file_is_refused_here() {
    let mut h = harness(engine());
    import(&mut h, &TempFile::new("missing.json"));
    assert!(has(&h, "That file could not be read."));
    assert_eq!(h.state().engine.sent(IMPORT).len(), 0);
}

#[test]
fn an_import_reports_every_session_and_reloads_the_list() {
    let file = TempFile::new("in.json");
    std::fs::write(&file.0, "\u{feff}{\"format\":1}\n").expect("write");
    let engine = engine();
    lock_hold(&engine, IMPORT);
    let mut h = harness(engine);
    import(&mut h, &file);
    assert!(has(&h, "Importing history"));
    assert!(has(&h, "format, hashes, then the scanner."));
    // The BOM is dropped, as the browser's `File.text()` does.
    assert_eq!(
        h.state().engine.sent(IMPORT),
        [r#"{"file":"{\"format\":1}\n"}"#]
    );
    let lists = h.state().engine.sent("/api/sessions").len();
    repo_git_history::lock(&h.state().engine.0)
        .chats
        .push(repo_git_history::row(
            "n",
            "Carried over",
            r#","imported":true"#,
        ));
    h.state().engine.release(r#"{"ok":true,"stage":"ok","imported":["n"],"skipped":["s1","s2"],"conflicts":["c9"],"blocked":[{"id":"q1","reason":"zero-width"}],"failed":[{"id":"f1","reason":"disk full"}],"project":"other","marking":"CUI","createdAt":"2026-10-01T10:00:00.000Z"}"#);
    h.run_steps(8);
    assert!(has(&h, "History imported"));
    assert!(has(
        &h,
        "From other (CUI), exported 2026-10-01. Imported sessions are marked imported and untrusted"
    ));
    assert!(has(
        &h,
        "1 imported \u{b7} 2 already here \u{b7} 1 id conflict \u{b7} 1 quarantined"
    ));
    assert!(has(&h, "quarantined: zero-width"));
    assert!(has(
        &h,
        "a different session with this id is here; yours was kept"
    ));
    assert!(has(&h, "not written: disk full"));
    assert!(h.state().engine.sent("/api/sessions").len() > lists);
    click(&mut h, "OK");
    assert!(!has(&h, "History imported"));
    assert!(has(&h, "Session: Carried over") && has(&h, "imported \u{b7} untrusted"));
}

#[test]
fn a_refused_import_says_why_and_reloads_nothing() {
    let file = TempFile::new("bad.json");
    std::fs::write(&file.0, "{}").expect("write");
    let engine = engine();
    engine.set(IMPORT, r#"{"ok":false,"stage":"integrity","error":"The sessions do not match the payload hash.","imported":[],"skipped":[],"conflicts":[],"blocked":[],"failed":[]}"#);
    let mut h = harness(engine);
    let lists = h.state().engine.sent("/api/sessions").len();
    import(&mut h, &file);
    assert!(has(&h, "Nothing imported"));
    assert!(has(&h, "The sessions do not match the payload hash."));
    assert_eq!(h.state().engine.sent("/api/sessions").len(), lists);

    let mut h = harness(Fake::default());
    import(&mut h, &file);
    assert!(has(&h, "Nothing imported") && has(&h, "The engine did not answer."));
}

#[test]
fn an_import_result_shows_after_leaving_the_screen() {
    let file = TempFile::new("away.json");
    std::fs::write(&file.0, "{}").expect("write");
    let engine = engine();
    lock_hold(&engine, IMPORT);
    let mut h = harness(engine);
    import(&mut h, &file);
    h.state_mut().hidden = true;
    h.run_steps(4);
    assert!(!h.state().floated);
    h.state().engine.release(r#"{"ok":false,"stage":"scanner","error":"Every session was quarantined.","imported":[],"skipped":[],"conflicts":[],"blocked":[],"failed":[]}"#);
    h.run_steps(8);
    assert!(h.state().floated);
    assert!(has(&h, "Nothing imported") && has(&h, "Every session was quarantined."));
    click(&mut h, "OK");
    assert!(!h.state().floated && !has(&h, "Nothing imported"));
}

/// One dialog slot for both: the offer comes back when the import result is closed.
#[test]
fn the_setup_offer_waits_for_the_import_result() {
    let file = TempFile::new("offer.json");
    std::fs::write(&file.0, "{}").expect("write");
    let engine = engine();
    engine.set(IMPORT, r#"{"ok":false,"stage":"integrity","error":"The sessions do not match the payload hash.","imported":[],"skipped":[],"conflicts":[],"blocked":[],"failed":[]}"#);
    engine.set("/api/workspace/setup-profile", r#"{"path":"/work/app","isGit":false,"isEmpty":true,"hasCode":false,"stack":[],"hasAgentsFramework":false,"fileCount":0,"asked":false}"#);
    let mut h = harness(engine);
    h.state_mut().folder_opened("/work/app");
    h.run_steps(8);
    let offer = h.state_mut().dialog_name().expect("no setup offer");
    assert!(offer.1 && has(&h, &offer.0), "{offer:?}");
    import(&mut h, &file);
    assert!(has(&h, "Nothing imported") && !has(&h, &offer.0));
    assert_eq!(
        h.state_mut().dialog_name(),
        Some(("Nothing imported".to_owned(), false))
    );
    click(&mut h, "OK");
    assert!(has(&h, &offer.0) && !has(&h, "Nothing imported"));
    assert_eq!(h.state_mut().dialog_name(), Some(offer));
}

#[test]
fn a_long_import_report_lays_out_only_the_rows_on_screen() {
    let file = TempFile::new("long.json");
    std::fs::write(&file.0, "{}").expect("write");
    let ids: Vec<String> = (0..500).map(|i| format!(r#""conflict-{i}""#)).collect();
    let engine = engine();
    engine.set(IMPORT, &format!(r#"{{"ok":true,"stage":"ok","imported":[],"skipped":[],"conflicts":[{}],"blocked":[],"failed":[]}}"#, ids.join(",")));
    let mut h = harness(engine);
    import(&mut h, &file);
    assert!(has(&h, "conflict-0"));
    assert!(!has(&h, "conflict-499"));
}
