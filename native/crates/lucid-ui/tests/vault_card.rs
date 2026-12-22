// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Credential vault card driven through a fake engine that answers with the `/api/vault/*`
//! reply shapes of `desktop/vault_routes.ts` and `desktop/vault_backup_routes.ts`: list, empty,
//! errors, rotate, remove, backup checks, restore; snapshots and a box audit per theme and size.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::vault::VaultArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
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
#[derive(Debug, Default, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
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
}

fn harness(theme: &str, size: Vec2, engine: &FakeEngine) -> Harness<'static, World> {
    let world = World {
        area: VaultArea::new(),
        req: Requests::default(),
        engine: engine.clone(),
        palette: palette(theme).expect("theme"),
        toasts: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, w: &mut World| {
            apply(ui.ctx(), w.palette);
            let actx = AreaCtx::new(w.palette, &w.req, &w.engine);
            w.area.ui(ui, &actx);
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
    // Today's date is in the default; pin it so snapshots do not change daily.
    h.state_mut()
        .area
        .set_backup_path("~/lucid-vault-2026-12-21.lucidvault");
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

fn click_button(h: &mut Harness<'_, World>, label: &str, nth: usize) {
    h.get_all_by_role_and_label(Role::Button, label)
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
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "Rotate").count(),
        4
    );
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
    let (h, _) = opened(
        "lucid-dark",
        WIDE,
        Some(r#"{"ok":true,"data":{"entries":[]}}"#),
    );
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
    h.get_by_label("Remove this secret?");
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
    assert!(h.query_by_label("Remove this secret?").is_none());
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
    type_into(&mut h, "Backup file path", &file.display().to_string());
    type_into(&mut h, "Restore passphrase", RESTORE_PASS);
    click_button(&mut h, "Restore", 0);
    std::fs::remove_file(&file).expect("cleanup");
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
