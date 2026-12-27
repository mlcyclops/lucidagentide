// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Credential vault card driven through a fake engine that answers with the `/api/vault/*`
//! reply shapes of `desktop/vault_routes.ts` and `desktop/vault_backup_routes.ts`: list, empty,
//! errors, rotate, remove, backup checks, restore; snapshots and a box audit per theme and size.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{By, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::vault::VaultArea;
use lucid_ui::areas::{
    Area, AreaCtx, DialogTicket, Engine, EngineCall, EngineError, EngineReply, FileDialog,
    FileDialogResult, Method, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{Palette, apply, palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const LIST: &str = r#"{"ok":true,"data":{"status":{"state":"ok","custody":"keychain","entries":4,"crypto":{"module":"FAKE-CRYPTO-MODULE","fips":true}},"entries":[
{"ref":"key:openai","label":"OpenAI API key","kind":"apikey","source":"typed","addedAt":1796000000000,"updatedAt":1797000000000,"last4":"WXYZ"},
{"ref":"ws:a1b2:DATABASE_URL","label":"DATABASE_URL","kind":"password","source":"env-import","scope":{"workspace":"/home/dev/projects/fake-shop"},"envName":"DATABASE_URL","addedAt":1795000000000,"updatedAt":1795000000000},
{"ref":"git_pat_github.com","label":"A very long label for a GitHub personal access token that every repository on this machine uses when it pushes","kind":"pat","source":"agent-request","addedAt":1790000000000,"updatedAt":1798000000000,"last4":"9f3c"},
{"ref":"mcp:fake-server","label":"Fake MCP server token","kind":"bearer","source":"restore","addedAt":0,"updatedAt":1798200000000}
]}}"#;
const EMPTY_LIST: &str = r#"{"ok":true,"data":{"status":{"state":"ok","custody":"libsecret","entries":0},"entries":[]}}"#;

/// Typed into fields; must never show up in Debug output.
const ROTATE_VALUE: &str = "fake-rotate-value-0000";
const BACKUP_PASS: &str = "fake backup pass phrase one";
const RESTORE_PASS: &str = "fake-restore-passphrase";

type Reply = Result<String, EngineError>;

/// Records calls and answers each path from a queue (no queued reply: engine not started).
///
/// The Vault destinations card under this one loads `/api/vault/destinations` and then its own
/// `/api/vault/list` (the client-secret refs). Those two calls are answered "not started" and not
/// recorded, so this file sees only the Credential vault card's calls (`tests/vault_dest.rs`
/// covers the other card).
#[derive(Debug, Default, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    after_dest: Arc<Mutex<bool>>,
    replies: Arc<Mutex<HashMap<String, VecDeque<Reply>>>>,
}

impl FakeEngine {
    fn reply(&self, path: &str, body: &str) {
        self.replies
            .lock()
            .expect("lock")
            .entry(path.into())
            .or_default()
            .push_back(Ok(body.into()));
    }

    fn calls(&self) -> Vec<EngineCall> {
        self.calls.lock().expect("lock").clone()
    }

    fn paths(&self) -> Vec<String> {
        self.calls().into_iter().map(|c| c.path).collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let mut after_dest = self.after_dest.lock().expect("lock");
        let dest_refs = *after_dest && call.path == "/api/vault/list";
        // The agent request dialog polls its own routes; tests/vault_intake.rs covers them.
        let request_route = call.path.starts_with("/api/secret/");
        if !request_route {
            *after_dest = call.path.starts_with("/api/vault/destinations");
        }
        if *after_dest || dest_refs || request_route {
            drop(after_dest);
            reply(Err(EngineError::NotStarted));
            return;
        }
        drop(after_dest);
        let r = self
            .replies
            .lock()
            .expect("lock")
            .get_mut(&call.path)
            .and_then(VecDeque::pop_front)
            .unwrap_or(Err(EngineError::NotStarted));
        self.calls.lock().expect("lock").push(call);
        reply(r);
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct World {
    area: VaultArea,
    req: Requests,
    engine: FakeEngine,
    palette: &'static Palette,
    toasts: Vec<ToastOpts>,
    /// The area is not the one shown, so it is not drawn.
    hidden: bool,
}

fn harness(theme: &str, size: Vec2, engine: &FakeEngine) -> Harness<'static, World> {
    let world = World {
        area: VaultArea::new(),
        req: Requests::default(),
        engine: engine.clone(),
        palette: palette(theme).expect("theme"),
        toasts: Vec::new(),
        hidden: false,
    };
    let mut h = Harness::builder()
        .with_size(size)
        // Four cards land their replies on separate frames (the request dialog's poll too).
        .with_max_steps(8)
        .build_ui_state(
            |ui, w: &mut World| {
                if !lucid_ui_kit::look::enabled(ui.ctx()) {
                    lucid_ui_kit::look::enable(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
                apply(ui.ctx(), w.palette);
                let actx = AreaCtx::new(w.palette, &w.req, &w.engine);
                if !w.hidden {
                    w.area.ui(ui, &actx);
                }
                w.toasts.extend(w.req.take_toasts());
            },
            world,
        );
    h.run();
    h
}

/// A harness with the list loaded and the card open.
fn opened(theme: &str, size: Vec2, list: Option<&str>) -> (Harness<'static, World>, FakeEngine) {
    let engine = FakeEngine::default();
    if let Some(l) = list {
        engine.reply("/api/vault/list", l);
    }
    let mut h = harness(theme, size, &engine);
    h.get_by_label("Credential vault").click();
    h.run();
    (h, engine)
}

fn type_into(h: &mut Harness<'_, World>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.get_by_label(label).type_text(text);
    h.run();
}

/// The buttons that say `verb`, alone or before the name of their entry.
fn saying(verb: &'static str) -> By<'static> {
    By::new().role(Role::Button).predicate(move |n| {
        let label = n.label().unwrap_or_default();
        label
            .strip_prefix(verb)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}

fn click_button(h: &mut Harness<'_, World>, label: &'static str, nth: usize) {
    h.get_all(saying(label))
        .nth(nth)
        .expect("button")
        .click_accesskit();
    h.run();
}

fn last_toast(h: &Harness<'_, World>) -> ToastOpts {
    h.state().toasts.last().cloned().expect("a toast")
}

fn evidence(name: &str, h: &mut Harness<'_, World>) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn list_loads_collapsed_and_shows_rows() {
    let engine = FakeEngine::default();
    engine.reply("/api/vault/list", LIST);
    let mut h = harness("lucid-dark", WIDE, &engine);
    assert_eq!(engine.paths(), ["/api/vault/list"]);
    assert!(
        h.query_by_label("OpenAI API key").is_none(),
        "collapsed by default"
    );
    h.get_by_label("Credential vault").click();
    h.run();
    h.get_by_label("OpenAI API key");
    h.get_by_label("Provider key \u{b7} openai");
    h.get_by_label("Workspace fake-shop \u{b7} DATABASE_URL");
    h.get_by_label("\u{2022}\u{2022}\u{2022}\u{2022}WXYZ");
    h.get_by_label_contains("crypto module FAKE-CRYPTO-MODULE (FIPS 140 validated)");
    assert_eq!(h.get_all(saying("Rotate")).count(), 4);
}

#[test]
fn empty_list() {
    let (h, _) = opened("lucid-dark", WIDE, Some(EMPTY_LIST));
    h.get_by_label_contains("No secrets in the vault yet.");
    h.get_by_label_contains("the Linux Secret Service");
}

#[test]
fn engine_down() {
    let (h, _) = opened("lucid-dark", WIDE, None);
    h.get_by_label("The vault could not be loaded: the engine could not be reached");
}

#[test]
fn unreadable_list_and_locked_vault() {
    let engine = FakeEngine::default();
    // Twice: opening a card whose load failed loads it again.
    for _ in 0..2 {
        engine.reply("/api/vault/list", r#"{"ok":true,"data":{"entries":[]}}"#);
    }
    let mut h = harness("lucid-dark", WIDE, &engine);
    h.get_by_label("Credential vault").click();
    h.run();
    h.get_by_label("The engine answered with a vault list this build cannot read.");
    let (h, _) = opened(
        "lucid-dark",
        WIDE,
        Some(r#"{"ok":true,"data":{"status":{"state":"locked","entries":0},"entries":[]}}"#),
    );
    h.get_by_label(
        "The vault is locked on this machine. Nothing is listed or changed until it is readable again.",
    );
}

#[test]
fn rotate_empty_value_toasts() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    click_button(&mut h, "Rotate", 0);
    h.get_by_label("Rotate secret");
    click_button(&mut h, "Rotate", 4);
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Paste a value", "Enter the new secret to rotate.")
    );
    assert_eq!(engine.paths(), ["/api/vault/list"]);
}

#[test]
fn rotate_success_toasts_and_refreshes() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply(
        "/api/vault/rotate",
        r#"{"ok":true,"data":{"ref":"key:openai","last4":"0000"}}"#,
    );
    engine.reply("/api/vault/list", LIST);
    click_button(&mut h, "Rotate", 0);
    type_into(&mut h, "Paste the new value", ROTATE_VALUE);
    h.key_press(egui::Key::Enter);
    h.run();
    let t = last_toast(&h);
    assert_eq!(t.title, "Secret rotated");
    assert_eq!(
        t.desc,
        "New value stored (\u{2022}\u{2022}\u{2022}\u{2022}0000); the reference is unchanged."
    );
    assert_eq!(t.tone, ToastTone::Ok);
    assert_eq!(
        engine.paths(),
        ["/api/vault/list", "/api/vault/rotate", "/api/vault/list"]
    );
    let rot = &engine.calls()[1];
    assert_eq!(rot.method, Method::Post);
    assert!(
        rot.body
            .as_deref()
            .is_some_and(|b| b.contains(r#""ref":"key:openai""#))
    );
    assert!(
        h.query_by_label("Rotate secret").is_none(),
        "popover closed"
    );
}

#[test]
fn rotate_not_found_keeps_popover() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply("/api/vault/rotate", r#"{"ok":false,"error":"not-found"}"#);
    click_button(&mut h, "Rotate", 0);
    type_into(&mut h, "Paste the new value", ROTATE_VALUE);
    click_button(&mut h, "Rotate", 4);
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Rotation failed", "That secret is no longer in the vault.")
    );
    assert_eq!(t.tone, ToastTone::Danger);
    h.get_by_label("Rotate secret");
    assert_eq!(engine.paths(), ["/api/vault/list", "/api/vault/rotate"]);
}

#[test]
fn rotate_popover_closes_on_escape() {
    let (mut h, _) = opened("lucid-dark", WIDE, Some(LIST));
    click_button(&mut h, "Rotate", 0);
    h.get_by_label("Rotate secret");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Rotate secret").is_none());
}

#[test]
fn remove_confirms_then_calls() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply(
        "/api/vault/delete",
        r#"{"ok":true,"data":{"deleted":true}}"#,
    );
    engine.reply("/api/vault/list", LIST);
    click_button(&mut h, "Remove", 0);
    h.get_by_label_contains("Remove this secret?");
    assert_eq!(
        engine.paths(),
        ["/api/vault/list"],
        "nothing removed before the confirm"
    );
    click_button(&mut h, "Remove", 1);
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Secret removed", "key:openai")
    );
    assert_eq!(
        engine.paths(),
        ["/api/vault/list", "/api/vault/delete", "/api/vault/list"]
    );
    assert_eq!(
        engine.calls()[1].body.as_deref(),
        Some(r#"{"ref":"key:openai"}"#)
    );
    assert!(h.query_by_label_contains("Remove this secret?").is_none());
}

#[test]
fn backup_mismatch_and_short() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    type_into(&mut h, "Backup passphrase", "abc");
    type_into(&mut h, "Confirm backup passphrase", "abd");
    h.get_by_label("Too short (10+ characters) \u{b7} the two entries differ");
    click_button(&mut h, "Back up now", 0);
    assert_eq!(last_toast(&h).title, "Passphrases differ");
    assert_eq!(engine.paths(), ["/api/vault/list"]);
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    type_into(&mut h, "Backup passphrase", "short");
    type_into(&mut h, "Confirm backup passphrase", "short");
    click_button(&mut h, "Back up now", 0);
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        (
            "Passphrase too short",
            "Use at least 10 characters; a few unrelated words work well."
        )
    );
    assert_eq!(engine.paths(), ["/api/vault/list"]);
}

#[test]
fn background_refresh_keeps_typed_passphrase() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    type_into(&mut h, "Backup passphrase", "abc");
    engine.reply("/api/vault/list", EMPTY_LIST);
    let ctx = h.ctx.clone();
    let w = h.state();
    w.area.refresh(&ctx, &w.engine);
    h.run();
    h.get_by_label("Too short (10+ characters)");
    h.get_by_label("OpenAI API key");
}

#[test]
fn restore_shows_summary_and_refreshes() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    let file =
        std::env::temp_dir().join(format!("vault-card-test-{}.lucidvault", std::process::id()));
    std::fs::write(&file, r#"{"fake":"ciphertext"}"#).expect("write fixture");
    engine.reply(
        "/api/vault/restore",
        r#"{"ok":true,"data":{"added":2,"updated":1,"skipped":3}}"#,
    );
    engine.reply("/api/vault/list", LIST);
    choose(&mut h, &file);
    type_into(&mut h, "Restore passphrase", RESTORE_PASS);
    click_button(&mut h, "Restore", 0);
    std::fs::remove_file(&file).expect("cleanup");
    h.get_by_label(
        "Newer wins: an entry missing here is added, one the backup holds a newer copy of is \
         updated, anything else is kept as is. A wrong passphrase or an altered file restores \
         nothing.",
    );
    let summary = "2 added \u{b7} 1 updated \u{b7} 3 kept (not newer)";
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Vault restored", summary)
    );
    h.get_by_label(summary);
    assert_eq!(
        engine.paths(),
        ["/api/vault/list", "/api/vault/restore", "/api/vault/list"]
    );
    assert!(
        engine.calls()[1]
            .body
            .as_deref()
            .is_some_and(|b| b.contains(r#"\"fake\":\"ciphertext\""#))
    );
}

#[test]
fn debug_never_shows_typed_values() {
    let (mut h, _) = opened("lucid-dark", WIDE, Some(LIST));
    type_into(&mut h, "Backup passphrase", BACKUP_PASS);
    type_into(&mut h, "Confirm backup passphrase", BACKUP_PASS);
    type_into(&mut h, "Restore passphrase", RESTORE_PASS);
    click_button(&mut h, "Rotate", 0);
    type_into(&mut h, "Paste the new value", ROTATE_VALUE);
    let area: &dyn Area = &h.state().area;
    let dbg = format!("{area:?} {area:#?}");
    for v in [ROTATE_VALUE, BACKUP_PASS, RESTORE_PASS] {
        assert!(!dbg.contains(v), "Debug leaked a typed value: {dbg}");
    }
}

/// A fresh folder under the system temp folder, removed on drop.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let p =
            std::env::temp_dir().join(format!("vault-card-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&p).expect("temp dir");
        Self(p)
    }

    fn file(&self, name: &str) -> String {
        self.0.join(name).display().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn toast_pair(h: &Harness<'_, World>) -> (String, String) {
    let t = last_toast(h);
    (t.title, t.desc)
}

const BACKUP_REPLY: &str = r#"{"ok":true,"data":{"file":"{\"fake\":\"ciphertext\"}","filename":"lucid-vault-x.lucidvault","count":4}}"#;

/// Types a strong passphrase twice, then presses Back up now.
fn back_up(h: &mut Harness<'_, World>) {
    type_into(h, "Backup passphrase", BACKUP_PASS);
    type_into(h, "Confirm backup passphrase", BACKUP_PASS);
    h.get_by_label("Strong");
    click_button(h, "Back up now", 0);
}

/// The one dialog the card asked for.
fn asked(h: &Harness<'_, World>) -> (DialogTicket, FileDialog) {
    let mut d = h.state().req.take_dialogs();
    assert_eq!(d.len(), 1, "one dialog");
    d.remove(0)
}

fn answer(h: &mut Harness<'_, World>, ticket: DialogTicket, r: FileDialogResult) {
    h.state().req.deliver_dialog(ticket, r);
    h.run();
    h.run();
}

/// Presses "Choose file" and picks `file` in the dialog.
fn choose(h: &mut Harness<'_, World>, file: &std::path::Path) {
    click_button(h, "Choose file", 0);
    let (ticket, dialog) = asked(h);
    assert!(matches!(dialog, FileDialog::PickFile { .. }), "{dialog:?}");
    answer(h, ticket, FileDialogResult::Picked(file.to_owned()));
}

#[test]
fn backup_asks_where_to_save_and_clears_fields() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply("/api/vault/backup", BACKUP_REPLY);
    back_up(&mut h);
    let (ticket, dialog) = asked(&h);
    let FileDialog::SaveText {
        title,
        default_name,
        filters,
        text,
        ..
    } = dialog
    else {
        panic!("not a save dialog: {dialog:?}");
    };
    assert_eq!(title, "Save the encrypted vault backup");
    assert_eq!(default_name, "lucid-vault-x.lucidvault");
    assert_eq!(filters[0].name, "LUCID vault backup");
    assert_eq!(text, r#"{"fake":"ciphertext"}"#);
    answer(
        &mut h,
        ticket,
        FileDialogResult::Picked("/x/out.lucidvault".into()),
    );
    assert_eq!(
        toast_pair(&h),
        (
            "Vault backed up".into(),
            "4 secrets encrypted to /x/out.lucidvault.".into()
        )
    );
    assert!(h.query_by_label("Strong").is_none(), "passphrases cleared");
    let body = engine.calls()[1].body.clone().expect("body");
    assert!(body.contains(BACKUP_PASS), "passphrase sent once");
}

#[test]
fn backup_save_cancelled_or_failed() {
    // Cancel stays up as long as the original's, and both keep the passphrases for a second try.
    for (result, desc, tone) in [
        (
            FileDialogResult::Cancelled,
            "The save dialog was canceled.",
            ToastTone::Info,
        ),
        (
            FileDialogResult::Failed("disk full".into()),
            "disk full",
            ToastTone::Danger,
        ),
    ] {
        let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
        engine.reply("/api/vault/backup", BACKUP_REPLY);
        back_up(&mut h);
        let (ticket, _) = asked(&h);
        let ms = if result == FileDialogResult::Cancelled {
            3200.0
        } else {
            5200.0
        };
        answer(&mut h, ticket, result);
        let t = last_toast(&h);
        assert_eq!(
            (t.title.as_str(), t.desc.as_str(), t.tone, t.timeout_ms),
            ("Backup not saved", desc, tone, Some(ms))
        );
        retry_sends_the_same_passphrase(&mut h, &engine);
    }
}

/// Presses "Back up now" again without retyping.
fn retry_sends_the_same_passphrase(h: &mut Harness<'_, World>, engine: &FakeEngine) {
    engine.reply("/api/vault/backup", BACKUP_REPLY);
    click_button(h, "Back up now", 0);
    let calls = engine.calls();
    let body = calls.last().and_then(|c| c.body.as_deref()).expect("body");
    assert!(body.contains(BACKUP_PASS), "{body}");
}

#[test]
fn a_reopened_area_reads_the_list_again() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply("/api/vault/list", EMPTY_LIST);
    h.state_mut().hidden = true;
    h.step();
    h.step();
    h.state_mut().hidden = false;
    h.run();
    h.get_by_label_contains("No secrets in the vault yet.");
}

#[test]
fn backup_not_made() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply(
        "/api/vault/backup",
        r#"{"ok":false,"error":"the vault is locked"}"#,
    );
    back_up(&mut h);
    assert_eq!(
        toast_pair(&h),
        ("Backup not made".into(), "the vault is locked".into())
    );
    retry_sends_the_same_passphrase(&mut h, &engine);
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply("/api/vault/backup", r#"{"ok":true,"data":{"count":1}}"#);
    back_up(&mut h);
    assert_eq!(
        toast_pair(&h),
        (
            "Backup not made".into(),
            "The engine answered without a backup file.".into()
        )
    );
    assert!(h.state().req.take_dialogs().is_empty(), "nothing to save");
}

#[test]
fn restore_checks_before_sending() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    click_button(&mut h, "Restore", 0);
    assert_eq!(
        toast_pair(&h),
        (
            "Choose a backup file".into(),
            "Pick the .lucidvault file to restore.".into()
        )
    );
    let dir = TempDir::new("restore-checks");
    let big = dir.file("big.lucidvault");
    std::fs::File::create(&big)
        .expect("create")
        .set_len(16 * 1024 * 1024 + 1)
        .expect("sparse");
    choose(&mut h, std::path::Path::new(&big));
    click_button(&mut h, "Restore", 0);
    assert_eq!(
        toast_pair(&h),
        (
            "Enter the passphrase".into(),
            "Type the passphrase the backup was made with.".into()
        )
    );
    type_into(&mut h, "Restore passphrase", RESTORE_PASS);
    click_button(&mut h, "Restore", 0);
    assert_eq!(
        toast_pair(&h),
        (
            "Not a vault backup".into(),
            "That file is far larger than any LUCID vault backup.".into()
        )
    );
    assert_eq!(engine.paths(), ["/api/vault/list"]);
}

#[test]
fn restore_failure_shows_line_and_toast() {
    let dir = TempDir::new("restore-fail");
    let file = dir.file("in.lucidvault");
    std::fs::write(&file, r#"{"fake":"ciphertext"}"#).expect("fixture");
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply(
        "/api/vault/restore",
        r#"{"ok":false,"error":"wrong passphrase"}"#,
    );
    choose(&mut h, std::path::Path::new(&file));
    type_into(&mut h, "Restore passphrase", RESTORE_PASS);
    click_button(&mut h, "Restore", 0);
    assert_eq!(
        toast_pair(&h),
        ("Nothing restored".into(), "wrong passphrase".into())
    );
    h.get_by_label("Nothing was restored.");
}

#[test]
fn remove_cancel_sends_nothing() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    click_button(&mut h, "Remove", 0);
    click_button(&mut h, "Cancel", 0);
    assert!(h.query_by_label_contains("Remove this secret?").is_none());
    assert_eq!(engine.paths(), ["/api/vault/list"]);
}

#[test]
fn remove_already_gone_and_not_removed() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply(
        "/api/vault/delete",
        r#"{"ok":true,"data":{"deleted":false}}"#,
    );
    engine.reply("/api/vault/list", LIST);
    click_button(&mut h, "Remove", 0);
    click_button(&mut h, "Remove", 1);
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str(), t.tone),
        ("Already gone", "key:openai", ToastTone::Info)
    );
    engine.reply(
        "/api/vault/delete",
        r#"{"ok":false,"error":"the vault is locked"}"#,
    );
    click_button(&mut h, "Remove", 0);
    click_button(&mut h, "Remove", 1);
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str(), t.tone),
        ("Not removed", "the vault is locked", ToastTone::Danger)
    );
}

#[test]
fn forced_refresh_after_a_change_wipes_typed_passphrase() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    type_into(&mut h, "Backup passphrase", "abc");
    h.get_by_label("Too short (10+ characters)");
    engine.reply(
        "/api/vault/delete",
        r#"{"ok":true,"data":{"deleted":true}}"#,
    );
    engine.reply("/api/vault/list", LIST);
    click_button(&mut h, "Remove", 0);
    click_button(&mut h, "Remove", 1);
    assert!(h.query_by_label("Too short (10+ characters)").is_none());
}

#[test]
fn rotate_failure_returns_focus_to_field() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(LIST));
    engine.reply("/api/vault/rotate", r#"{"ok":false,"error":"not-found"}"#);
    click_button(&mut h, "Rotate", 0);
    type_into(&mut h, "Paste the new value", ROTATE_VALUE);
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(last_toast(&h).title, "Rotation failed");
    assert!(h.get_by_label("Paste the new value").is_focused());
}

fn list_evidence(theme: &str, size: Vec2, name: &str) {
    let (mut h, _) = opened(theme, size, Some(LIST));
    evidence(name, &mut h);
}

#[test]
fn snapshot_list_dark_wide() {
    list_evidence(
        "lucid-dark",
        WIDE,
        "SETTINGS-572-vault-list-dark-wide-after",
    );
}

#[test]
fn snapshot_list_dark_narrow() {
    list_evidence(
        "lucid-dark",
        NARROW,
        "SETTINGS-572-vault-list-dark-narrow-after",
    );
}

#[test]
fn snapshot_list_light_wide() {
    list_evidence(
        "lucid-light",
        WIDE,
        "SETTINGS-572-vault-list-light-wide-after",
    );
}

#[test]
fn snapshot_list_light_narrow() {
    list_evidence(
        "lucid-light",
        NARROW,
        "SETTINGS-572-vault-list-light-narrow-after",
    );
}

#[test]
fn snapshot_empty() {
    let (mut h, _) = opened("lucid-dark", WIDE, Some(EMPTY_LIST));
    evidence("SETTINGS-571-empty-dark-wide-after", &mut h);
}

#[test]
fn snapshot_error() {
    let (mut h, _) = opened("lucid-dark", WIDE, None);
    evidence("SETTINGS-570-error-dark-wide-after", &mut h);
}

#[test]
fn opening_rotate_with_enter_does_not_submit() {
    let (mut h, _) = opened("lucid-dark", WIDE, Some(LIST));
    h.get_all(saying("Rotate")).next().expect("button").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.get_by_label("Rotate secret");
    assert!(h.state().toasts.is_empty(), "nothing submitted");
}

#[test]
fn a_failed_load_is_retried_on_the_next_open() {
    let (mut h, engine) = opened("lucid-dark", WIDE, None);
    engine.reply("/api/vault/list", LIST);
    h.get_by_label("Credential vault").click();
    h.run();
    h.get_by_label("Credential vault").click();
    h.run();
    h.get_by_label("OpenAI API key");
}

#[test]
fn a_last4_that_splits_an_emoji_draws_no_missing_glyph() {
    let list = r#"{"ok":true,"data":{"status":{"state":"ok","custody":"keychain","entries":1},"entries":[
{"ref":"key:emoji","label":"Emoji key","kind":"apikey","source":"typed","addedAt":1796000000000,"updatedAt":1796000000000,"last4":"\ude00xyz"}]}}"#;
    let (h, _) = opened("lucid-dark", WIDE, Some(list));
    h.get_by_label("\u{2022}\u{2022}\u{2022}\u{2022}xyz");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{report:?}");
}
