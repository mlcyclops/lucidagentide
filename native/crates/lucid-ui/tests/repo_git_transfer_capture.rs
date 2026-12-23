// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Stills of the history menu and dialogs (WORKSPACE-602..626).

mod repo_git_history;
#[path = "repo_git_history/stills.rs"]
mod stills;

use std::path::PathBuf;

use egui_kittest::kittest::Queryable;
use lucid_ui::areas::FileDialogResult;
use repo_git_history::{Fake, Screen, click, lock, row};
use stills::stills;

const BUTTON: &str = "Export or import session history";
const TRANSFER: &str = "/api/sessions/transfer";
const EXPORT: &str = "/api/sessions/export";
const IMPORT: &str = "/api/sessions/import";
const INFO: &str =
    r#"{"project":"lucid","sessions":3,"lanes":[{"id":"l1","name":"builder","sessions":1}]}"#;
const ONE_BLOCKED: &str = r#"{"ok":true,"stage":"ok","file":"{}\n","filename":"h.json","exported":2,"blocked":1,"report":[{"id":"b","title":"Poisoned","status":"blocked","reason":"hidden or deceptive characters (zero-width)"}]}"#;
const EMPTY: &str = r#"{"ok":false,"stage":"empty","error":"Nothing to export: no session with messages in that scope.","exported":0,"blocked":0,"report":[]}"#;
const IMPORTED: &str = r#"{"ok":true,"stage":"ok","imported":["n"],"skipped":["s1"],"conflicts":["c9"],"blocked":[{"id":"q1","reason":"hidden or deceptive characters (zero-width)"}],"failed":[],"project":"other","marking":"CUI","createdAt":"2026-10-01T10:00:00.000Z"}"#;

fn engine() -> Fake {
    let engine = Fake::default();
    engine.set(TRANSFER, INFO);
    engine.set(EXPORT, ONE_BLOCKED);
    engine.set(IMPORT, IMPORTED);
    engine
}

fn open_export(h: &mut Screen) {
    click(h, BUTTON);
    click(h, "Export history\u{2026}");
}

fn saved(h: &mut Screen) {
    let path = PathBuf::from("/home/lucid/lucid-2026-10-08.lucidhistory.json");
    h.state_mut()
        .dialogs
        .script
        .push_back(FileDialogResult::Picked(path));
    open_export(h);
    click(h, "Export");
}

/// Picks `size` bytes of `{}` (the rest a hole) and imports them.
fn import(h: &mut Screen, size: u64) {
    // The name is drawn in the stills, so only the folder varies between runs.
    let dir = std::env::temp_dir().join(format!("lucid-still-{}-{size}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("history.lucidhistory.json");
    std::fs::write(&path, "{}").expect("write");
    let file = std::fs::File::options()
        .write(true)
        .open(&path)
        .expect("open");
    file.set_len(size).expect("len");
    h.state_mut()
        .dialogs
        .script
        .push_back(FileDialogResult::Picked(path));
    click(h, BUTTON);
    click(h, "Import history\u{2026}");
    h.run_steps(4);
    // Where the menu item was is a session row: off it, so its buttons do not show.
    h.remove_cursor();
    h.run_steps(3);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stills_of_the_button() {
    stills("602", engine, |h| {
        h.get_by_label(BUTTON).hover();
        h.run_steps(20);
    });
}

#[test]
fn stills_of_the_menu() {
    stills("603", engine, |h| click(h, BUTTON));
}

#[test]
fn stills_of_the_export_dialog() {
    stills("606", engine, open_export);
}

#[test]
fn stills_of_the_scan() {
    let held = || {
        let engine = engine();
        lock(&engine.0).hold = Some(EXPORT);
        engine
    };
    stills("611", held, |h| {
        open_export(h);
        click(h, "Export");
    });
}

#[test]
fn stills_of_an_export_error() {
    let empty = || {
        let engine = engine();
        engine.set(EXPORT, EMPTY);
        engine
    };
    stills("616", empty, |h| {
        open_export(h);
        click(h, "Export");
    });
}

#[test]
fn stills_of_no_answer() {
    stills("607", Fake::default, open_export);
}

#[test]
fn stills_of_the_left_out_report() {
    stills("619", engine, saved);
}

#[test]
fn stills_of_the_exported_toast() {
    stills("618", engine, |h| {
        saved(h);
        click(h, "OK");
        h.remove_cursor();
        h.run_steps(3);
    });
}

#[test]
fn stills_of_a_file_over_the_cap() {
    stills("620", engine, |h| import(h, 64 * 1024 * 1024 + 1));
}

#[test]
fn stills_of_the_checking_toast() {
    let held = || {
        let engine = engine();
        lock(&engine.0).hold = Some(IMPORT);
        engine
    };
    stills("621", held, |h| import(h, 2));
}

#[test]
fn stills_of_the_import_result() {
    stills("626", engine, |h| import(h, 2));
}

#[test]
fn stills_of_an_imported_row() {
    let imported = || {
        let engine = engine();
        lock(&engine.0)
            .chats
            .push(row("n", "Carried over", r#","imported":true"#));
        engine
    };
    stills("625", imported, |h| h.run_steps(2));
}
