// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Vault destinations (Enterprise) card driven through a fake engine that answers with the
//! reply shapes of `desktop/vault_dest_routes.ts` (`destinationsView`, the connector results of
//! `desktop/vault_destinations.ts`) and `/api/vault/list`: error, not installed, installed empty
//! and with rows, every row action, the form and its toasts; snapshots and a box audit.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, ScrollArea, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::vault::dest_card::DestCard;
use lucid_ui::areas::{AreaCtx, Engine, EngineCall, EngineError, EngineReply, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{Palette, apply, palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::Value;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const TITLE: &str = "Vault destinations (Enterprise)";
const NOTE: &str = "The kms connector is part of the LUCID enterprise add-on (lucidagentIDEaddon/connectors/kms). Install the add-on beside this checkout or set LUCID_ADDON_DIR.";

const ROWS: &str = r#"[
{"id":"dest-1","name":"Fake Team KV","kind":"azure-kv","config":{"vaultName":"fake-team-kv","cloud":"usgov","auth":"azure-cli"},"autoBackup":true,"addedAt":1793491200000,"lastAutoBackup":{"at":1798279620000,"ok":false,"pushed":0,"detail":"403 Fake Secrets Officer role missing"}},
{"id":"dest-2","name":"Fake App Registration KV","kind":"azure-kv","config":{"vaultName":"fake-app-kv","cloud":"public","auth":"client-secret","tenantId":"fake.example","clientId":"00000000-fake","clientSecretRef":"key:fake-client"},"addedAt":1795000000000}
]"#;
const REFS: &str = r#"{"ok":true,"data":{"status":{"state":"ok","entries":2},"entries":[
{"ref":"key:fake-client","label":"Fake client secret","kind":"password","source":"typed","addedAt":1,"updatedAt":1},
{"ref":"key:openai","label":"key:openai","kind":"apikey","source":"typed","addedAt":1,"updatedAt":1}]}}"#;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the addon flag the reply carries"
)]
fn view(installed: bool, rows: &str) -> String {
    let (note, version) = if installed {
        (
            "kms connector installed (/fake/addon/connectors/kms)",
            "\"0.9.0\"",
        )
    } else {
        (NOTE, "null")
    };
    format!(
        r#"{{"ok":true,"data":{{"addon":{{"installed":{installed},"note":"{note}","version":{version}}},"kinds":["azure-kv","aws-sm","gcp-sm","hashicorp-vault"],"destinations":{rows}}}}}"#
    )
}

type Reply = Result<String, EngineError>;

/// Records calls and answers each path from a queue; a path with one reply left keeps giving it.
/// Paths in `hold` keep their replies pending until the test takes and answers them.
#[derive(Default, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<HashMap<String, VecDeque<Reply>>>>,
    hold: Arc<Mutex<Vec<String>>>,
    held: Arc<Mutex<Vec<(EngineReply, Reply)>>>,
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl FakeEngine {
    fn hold(&self, paths: &[&str]) {
        *self.hold.lock().expect("lock") = paths.iter().map(|p| (*p).to_owned()).collect();
    }

    /// Takes the held replies, oldest first, without answering them.
    fn take_held(&self) -> Vec<(EngineReply, Reply)> {
        std::mem::take(&mut *self.held.lock().expect("lock"))
    }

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

    fn posts(&self) -> Vec<(String, Value)> {
        self.calls()
            .into_iter()
            .filter_map(|c| {
                let b = serde_json::from_str(c.body.as_deref()?).expect("json body");
                Some((c.path, b))
            })
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let r = {
            let mut q = self.replies.lock().expect("lock");
            match q.get_mut(&call.path) {
                Some(v) if v.len() > 1 => v.pop_front(),
                Some(v) => v.front().cloned(),
                None => None,
            }
        }
        .unwrap_or(Err(EngineError::NotStarted));
        let hold = self.hold.lock().expect("lock").contains(&call.path);
        self.calls.lock().expect("lock").push(call);
        if hold {
            self.held.lock().expect("lock").push((reply, r));
        } else {
            reply(r);
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct World {
    card: DestCard,
    req: Requests,
    engine: FakeEngine,
    palette: &'static Palette,
    toasts: Vec<ToastOpts>,
}

type H = Harness<'static, World>;

fn harness(theme: &str, size: Vec2, engine: &FakeEngine) -> H {
    let world = World {
        card: DestCard::new(),
        req: Requests::default(),
        engine: engine.clone(),
        palette: palette(theme).expect("theme"),
        toasts: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, w: &mut World| {
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            apply(ui.ctx(), w.palette);
            let actx = AreaCtx::new(w.palette, &w.req, &w.engine);
            ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| w.card.ui(ui, &actx));
            w.toasts.extend(w.req.take_toasts());
        },
        world,
    );
    h.run();
    h
}

/// The card opened over a view reply (`None`: the engine is down).
fn opened(theme: &str, size: Vec2, view_reply: Option<&str>) -> (H, FakeEngine) {
    let engine = FakeEngine::default();
    if let Some(v) = view_reply {
        engine.reply("/api/vault/destinations", v);
    }
    engine.reply("/api/vault/list", REFS);
    let mut h = harness(theme, size, &engine);
    h.get_by_label(TITLE).click();
    h.run();
    (h, engine)
}

fn rows_open() -> (H, FakeEngine) {
    opened("lucid-dark", WIDE, Some(&view(true, ROWS)))
}

fn click(h: &mut H, label: &str, nth: usize) {
    h.get_all_by_role_and_label(Role::Button, label)
        .nth(nth)
        .expect("button")
        .click_accesskit();
    h.run();
}

fn type_into(h: &mut H, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.get_by_label(label).type_text(text);
    h.run();
}

fn last_toast(h: &H) -> ToastOpts {
    h.state().toasts.last().cloned().expect("a toast")
}

fn evidence(name: &str, h: &mut H) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn loads_collapsed_with_view_and_refs_in_parallel() {
    let engine = FakeEngine::default();
    engine.reply("/api/vault/destinations", &view(true, ROWS));
    engine.reply("/api/vault/list", REFS);
    let mut h = harness("lucid-dark", WIDE, &engine);
    let paths: Vec<String> = engine.calls().into_iter().map(|c| c.path).collect();
    assert_eq!(paths, ["/api/vault/destinations", "/api/vault/list"]);
    assert!(h.query_by_label("Fake Team KV").is_none(), "collapsed");
    h.get_by_label(TITLE).click();
    h.run();
    h.get_by_label("Fake Team KV");
}

#[test]
fn error_state() {
    let (h, _) = opened("lucid-dark", WIDE, None);
    h.get_by_label("Couldn't read the vault destinations: the engine could not be reached");
    assert!(h.query_by_label("Save destination").is_none());
}

#[test]
fn not_installed_offers_nothing_but_remove() {
    let (h, _) = opened("lucid-dark", WIDE, Some(&view(false, "[]")));
    h.get_by_label_contains("Enterprise add-on not installed.");
    h.get_by_label(NOTE);
    for l in ["Test", "Push all now", "Save destination", "Edit"] {
        assert!(h.query_by_label(l).is_none(), "{l}");
    }
    let (h, _) = opened("lucid-dark", WIDE, Some(&view(false, ROWS)));
    h.get_by_label_contains("2 destinations were saved while the add-on was installed.");
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "Remove this destination")
            .count(),
        2
    );
    assert!(h.query_by_label("Test").is_none());
    assert!(
        h.query_by_label("Auto-backup new secrets to this destination")
            .is_none()
    );
}

#[test]
fn installed_empty() {
    let (h, _) = opened("lucid-dark", WIDE, Some(&view(true, "[]")));
    h.get_by_label_contains("Enterprise add-on installed (kms connector 0.9.0).");
    h.get_by_label(
        "No destinations yet. Add your Key Vault below, then Test it before the first push.",
    );
    h.get_by_label("Add an Azure Key Vault destination");
}

#[test]
fn rows_show_summary_pill_and_auto_line() {
    let (h, _) = rows_open();
    h.get_by_label("Fake App Registration KV");
    assert_eq!(h.get_all_by_label("Azure Key Vault").count(), 2);
    h.get_by_label("fake-team-kv \u{b7} Azure Government \u{b7} Azure CLI sign-in (az login) \u{b7} added Nov 1, 2026, 12:00 AM");
    h.get_by_label(
        "Last auto-backup Dec 26, 2026, 10:07 AM failed: 403 Fake Secrets Officer role missing",
    );
    assert_eq!(h.get_all_by_role_and_label(Role::Button, "Test").count(), 2);
    assert_eq!(
        h.get_all_by_role_and_label(
            Role::CheckBox,
            "Auto-backup new secrets to this destination"
        )
        .count(),
        2
    );
}

#[test]
fn test_and_contents_show_results_under_the_row() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/destinations/check",
        r#"{"ok":true,"data":{"ok":true,"detail":"signed in; fake-team-kv reachable"}}"#,
    );
    engine.reply(
        "/api/vault/destinations/list",
        r#"{"ok":true,"data":{"ok":true,"items":[{"name":"lucid-key-a","ref":"key:a","kind":"apikey","updatedOn":null,"local":"missing"},{"name":"lucid-key-b","ref":"key:b","kind":null,"updatedOn":null,"local":"older"},{"name":"lucid-key-c","ref":"key:c","kind":null,"updatedOn":null,"local":"current"}],"unmapped":1,"detail":"ok"}}"#,
    );
    click(&mut h, "Test", 0);
    h.get_by_label("signed in; fake-team-kv reachable");
    click(&mut h, "Contents", 1);
    h.get_by_label("3 LUCID entries there: 1 not on this machine, 1 newer there than here. 1 other secret there was not written by LUCID and is left alone.");
    let posts = engine.posts();
    assert_eq!(posts[0].0, "/api/vault/destinations/check");
    assert_eq!(posts[0].1["id"], "dest-1");
    assert_eq!(posts[1].1["id"], "dest-2");
}

#[test]
fn push_confirms_then_pushes() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/push",
        r#"{"ok":true,"data":{"ok":false,"pushed":[{"ref":"key:a","name":"lucid-key-a"}],"skipped":[{"ref":"key:x","reason":"not in the vault"}],"detail":"batch 2 failed: 403"}}"#,
    );
    click(&mut h, "Push all now", 0);
    h.get_by_label_contains("Push every vault entry?");
    h.get_by_label_contains("Sends all 2 entries in this machine's vault to \"Fake Team KV\".");
    assert!(engine.posts().is_empty(), "nothing before the confirm");
    click(&mut h, "Push", 0);
    assert_eq!(engine.posts()[0].0, "/api/vault/push");
    h.get_by_label(
        "Push stopped after 1 entry. Skipped 1: key:x (not in the vault). batch 2 failed: 403",
    );
}

#[test]
fn push_confirm_cancels_and_escape_closes() {
    let (mut h, engine) = rows_open();
    click(&mut h, "Push all now", 0);
    click(&mut h, "Cancel", 0);
    assert!(
        h.query_by_label_contains("Push every vault entry?")
            .is_none()
    );
    click(&mut h, "Push all now", 1);
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.query_by_label_contains("Push every vault entry?")
            .is_none()
    );
    assert_eq!(engine.posts(), []);
}

#[test]
fn pull_shows_counts_and_toasts_a_change() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/pull",
        r#"{"ok":true,"data":{"ok":true,"added":2,"updated":1,"unchanged":3,"skipped":0,"refs":["key:a"],"detail":"pulled 6 secret(s): 2 added, 1 updated, 3 unchanged, 0 skipped (newer here)"}}"#,
    );
    click(&mut h, "Pull to this machine", 0);
    h.get_by_label("Added 2, updated 1, unchanged 3, kept 0 newer here. pulled 6 secret(s): 2 added, 1 updated, 3 unchanged, 0 skipped (newer here)");
    let t = last_toast(&h);
    assert_eq!((t.title.as_str(), t.tone), ("Vault updated", ToastTone::Ok));
    assert_eq!(t.desc, "2 added and 1 updated from \"Fake Team KV\".");
}

#[test]
fn connector_refusal_shows_the_engine_words() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/pull",
        r#"{"ok":false,"error":"Enterprise add-on not installed: gone"}"#,
    );
    click(&mut h, "Pull to this machine", 1);
    h.get_by_label("Enterprise add-on not installed: gone");
    assert_eq!(h.state().toasts, []);
}

#[test]
fn remove_confirms_then_refreshes_and_reports_failure() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/destinations/remove",
        r#"{"ok":false,"error":"forbidden"}"#,
    );
    click(&mut h, "Remove this destination", 1);
    h.get_by_label_contains("Remove \"Fake App Registration KV\"?");
    h.get_by_label_contains(
        "LUCID forgets this destination. Nothing is deleted at the destination itself.",
    );
    click(&mut h, "Remove", 0);
    let posts = engine.posts();
    assert_eq!(posts[0].0, "/api/vault/destinations/remove");
    assert_eq!(posts[0].1["id"], "dest-2");
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Not removed", "forbidden")
    );
    let gets = engine
        .calls()
        .iter()
        .filter(|c| c.path == "/api/vault/destinations")
        .count();
    assert_eq!(gets, 2, "refreshed after the remove");
}

#[test]
fn auto_backup_toggle_saves_at_once() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/destinations/auto-backup",
        r#"{"ok":false,"error":"unknown destination"}"#,
    );
    h.get_all_by_label("Auto-backup new secrets to this destination")
        .nth(1)
        .expect("row 2 checkbox")
        .click();
    h.run();
    let posts = engine.posts();
    assert_eq!(posts[0].0, "/api/vault/destinations/auto-backup");
    assert_eq!(posts[0].1, serde_json::json!({"id":"dest-2","on":true}));
    assert_eq!(last_toast(&h).title, "Auto-backup not changed");
}

#[test]
fn add_sends_trimmed_body_and_toasts() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(&view(true, "[]")));
    engine.reply(
        "/api/vault/destinations/save",
        r#"{"ok":true,"data":{"id":"dest-9","name":"Fake New KV","kind":"azure-kv","config":{"vaultName":"fake-new-kv","cloud":"public","auth":"azure-cli"},"addedAt":1}}"#,
    );
    click(&mut h, "Add an Azure Key Vault destination", 0);
    assert!(
        h.query_by_label("Application (client) id").is_none(),
        "client fields hidden for az login"
    );
    type_into(&mut h, "Name", "  Fake New KV ");
    type_into(
        &mut h,
        "Key Vault name",
        "fake-new-kv-with-a-name-far-too-long",
    );
    click(&mut h, "Save destination", 0);
    let (path, body) = engine.posts().remove(0);
    assert_eq!(path, "/api/vault/destinations/save");
    assert_eq!(
        body,
        serde_json::json!({"name":"Fake New KV","kind":"azure-kv","config":{"vaultName":"fake-new-kv-with-a-name-","cloud":"public","auth":"azure-cli"},"autoBackup":false})
    );
    let t = last_toast(&h);
    assert_eq!(t.title, "Destination added");
    assert_eq!(
        t.desc,
        "Use Test to check sign-in and reach \"Fake New KV\" before the first push."
    );
}

#[test]
fn validation_error_toast() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(&view(true, "[]")));
    let err = "invalid destination: a name of 1-80 characters is required; vaultName must be a Key Vault name (3-24 letters, digits or single hyphens, starting with a letter)";
    engine.reply(
        "/api/vault/destinations/save",
        &format!(r#"{{"ok":false,"error":"{err}"}}"#),
    );
    click(&mut h, "Add an Azure Key Vault destination", 0);
    click(&mut h, "Save destination", 0);
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.tone),
        ("Destination not saved", ToastTone::Danger)
    );
    assert_eq!(t.desc, err);
    h.get_by_label("Save destination");
}

#[test]
fn edit_fills_form_picks_ref_and_cancels() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/destinations/save",
        r#"{"ok":true,"data":{"id":"dest-2","name":"Fake App Registration KV","kind":"azure-kv","config":{},"addedAt":1795000000000}}"#,
    );
    click(&mut h, "Edit", 1);
    h.get_by_label("Edit \"Fake App Registration KV\"");
    h.get_by_role_and_label(Role::TextInput, "Application (client) id");
    // Switch the picked ref through the select.
    h.get_by_role_and_label(Role::ComboBox, "Client secret (vault entry)")
        .click();
    h.run();
    h.get_by_label("Fake client secret (key:fake-client)");
    h.get_by_label("key:openai").click();
    h.run();
    click(&mut h, "Save destination", 0);
    let (_, body) = engine.posts().remove(0);
    assert_eq!(body["id"], "dest-2");
    assert_eq!(body["config"]["clientSecretRef"], "key:openai");
    assert_eq!(body["config"]["clientId"], "00000000-fake");
    assert_eq!(body["config"]["tenantId"], "fake.example");
    assert_eq!(last_toast(&h).title, "Destination updated");
    // The refresh repaints the form back to Add.
    h.get_by_label("Add an Azure Key Vault destination");
    click(&mut h, "Edit", 0);
    click(&mut h, "Cancel edit", 0);
    h.get_by_label("Add an Azure Key Vault destination");
    assert!(h.query_by_label("Cancel edit").is_none());
}

#[test]
fn auth_select_shows_client_fields_and_empty_vault_hint() {
    let engine = FakeEngine::default();
    engine.reply("/api/vault/destinations", &view(true, "[]"));
    engine.reply(
        "/api/vault/list",
        r#"{"ok":true,"data":{"status":{"state":"ok","entries":0},"entries":[]}}"#,
    );
    let mut h = harness("lucid-dark", WIDE, &engine);
    h.get_by_label(TITLE).click();
    h.run();
    click(&mut h, "Add an Azure Key Vault destination", 0);
    h.get_by_role_and_label(Role::ComboBox, "Sign-in").click();
    h.run();
    h.get_by_label("App registration + client secret").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Application (client) id");
    h.get_by_role_and_label(Role::ComboBox, "Client secret (vault entry)")
        .click();
    h.run();
    h.get_by_label("The vault has no entries yet: add the client secret to the vault first");
}

#[test]
fn busy_labels_show_until_the_reply() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/destinations/check",
        r#"{"ok":true,"data":{"ok":true,"detail":"fake reachable"}}"#,
    );
    engine.reply(
        "/api/vault/destinations/list",
        r#"{"ok":true,"data":{"ok":true,"items":[],"unmapped":0,"detail":"ok"}}"#,
    );
    engine.hold(&[
        "/api/vault/destinations/check",
        "/api/vault/destinations/list",
    ]);
    click(&mut h, "Test", 0);
    click(&mut h, "Contents", 1);
    assert!(
        h.get_by_role_and_label(Role::Button, "Testing\u{2026}")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_role_and_label(Role::Button, "Reading\u{2026}")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(h.get_all_by_role_and_label(Role::Button, "Test").count(), 1);
    for (reply, r) in engine.take_held() {
        reply(r);
    }
    h.run();
    assert!(h.query_by_label("Testing\u{2026}").is_none());
    h.get_by_label("fake reachable");
    assert_eq!(h.get_all_by_role_and_label(Role::Button, "Test").count(), 2);
}

#[test]
fn debug_prints_no_names_or_fields() {
    let (mut h, _) = rows_open();
    click(&mut h, "Edit", 1);
    let dbg = format!("{:?}", h.state().card);
    for s in ["Fake", "fake", "key:", "dest-"] {
        assert!(!dbg.contains(s), "{dbg}");
    }
}

#[test]
fn stale_load_pair_is_dropped_after_a_newer_refresh() {
    let (mut h, engine) = rows_open();
    // The older load answers with the rows, the newer one with the add-on gone.
    engine.reply("/api/vault/destinations", &view(false, "[]"));
    engine.reply(
        "/api/vault/destinations/auto-backup",
        r#"{"ok":true,"data":{"id":"dest-1","name":"Fake Team KV","kind":"azure-kv","config":{},"addedAt":1}}"#,
    );
    engine.hold(&["/api/vault/destinations", "/api/vault/list"]);
    // Each toggle lands and asks for a refresh: two load pairs go out.
    for nth in [0, 1] {
        h.get_all_by_label("Auto-backup new secrets to this destination")
            .nth(nth)
            .expect("checkbox")
            .click();
        h.run();
    }
    let mut held = engine.take_held();
    assert_eq!(held.len(), 4, "two view + list pairs pending");
    let older: Vec<_> = held.drain(..2).collect();
    for (reply, r) in held {
        reply(r);
    }
    h.run();
    h.get_by_label_contains("Enterprise add-on not installed.");
    for (reply, r) in older {
        reply(r);
    }
    h.run();
    h.get_by_label_contains("Enterprise add-on not installed.");
    assert!(
        h.query_by_label("Test").is_none(),
        "the stale pair was dropped"
    );
}

#[test]
fn save_shows_saving_and_stays_disabled_until_the_reply() {
    let (mut h, engine) = opened("lucid-dark", WIDE, Some(&view(true, "[]")));
    engine.reply(
        "/api/vault/destinations/save",
        r#"{"ok":false,"error":"invalid destination: a name of 1-80 characters is required"}"#,
    );
    engine.hold(&["/api/vault/destinations/save"]);
    click(&mut h, "Add an Azure Key Vault destination", 0);
    click(&mut h, "Save destination", 0);
    assert!(
        h.get_by_role_and_label(Role::Button, "Saving\u{2026}")
            .accesskit_node()
            .is_disabled()
    );
    assert!(h.query_by_label("Save destination").is_none());
    assert!(h.state().toasts.is_empty(), "no toast before the reply");
    for (reply, r) in engine.take_held() {
        reply(r);
    }
    h.run();
    h.get_by_role_and_label(Role::Button, "Save destination");
    assert_eq!(last_toast(&h).title, "Destination not saved");
}

fn rows_evidence(theme: &str, size: Vec2, name: &str) {
    let (mut h, _) = opened(theme, size, Some(&view(true, ROWS)));
    evidence(name, &mut h);
}

#[test]
fn snapshot_rows_dark_wide() {
    rows_evidence(
        "lucid-dark",
        WIDE,
        "SETTINGS-628-vault-dest-rows-dark-wide-after",
    );
}

#[test]
fn snapshot_rows_dark_narrow() {
    rows_evidence(
        "lucid-dark",
        NARROW,
        "SETTINGS-628-vault-dest-rows-dark-narrow-after",
    );
}

#[test]
fn snapshot_rows_light_wide() {
    rows_evidence(
        "lucid-light",
        WIDE,
        "SETTINGS-628-vault-dest-rows-light-wide-after",
    );
}

#[test]
fn snapshot_rows_light_narrow() {
    rows_evidence(
        "lucid-light",
        NARROW,
        "SETTINGS-628-vault-dest-rows-light-narrow-after",
    );
}

#[test]
fn snapshot_form() {
    let (mut h, _) = rows_open();
    click(&mut h, "Edit", 1);
    evidence("SETTINGS-645-vault-dest-form-dark-wide-after", &mut h);
}

#[test]
fn snapshot_stale() {
    let (mut h, _) = opened("lucid-dark", WIDE, Some(&view(false, ROWS)));
    evidence("SETTINGS-625-vault-dest-stale-dark-wide-after", &mut h);
}

#[test]
fn snapshot_empty() {
    let (mut h, _) = opened("lucid-light", WIDE, Some(&view(true, "[]")));
    evidence("SETTINGS-627-vault-dest-empty-light-wide-after", &mut h);
}

#[test]
fn snapshot_error() {
    let (mut h, _) = opened("lucid-dark", NARROW, None);
    evidence("SETTINGS-623-vault-dest-error-dark-narrow-after", &mut h);
}

#[test]
fn save_stays_disabled_until_the_list_has_reloaded() {
    let (mut h, engine) = rows_open();
    click(&mut h, "Edit", 0);
    engine.reply(
        "/api/vault/destinations/save",
        r#"{"ok":true,"data":{"name":"Fake Team KV"}}"#,
    );
    engine.hold(&["/api/vault/destinations"]);
    click(&mut h, "Save destination", 0);
    assert!(
        h.get_by_label("Saving\u{2026}")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn a_test_result_from_before_an_edit_is_dropped() {
    let (mut h, engine) = rows_open();
    engine.reply(
        "/api/vault/destinations/check",
        r#"{"ok":true,"data":{"ok":true,"detail":"OLD RESULT"}}"#,
    );
    engine.hold(&["/api/vault/destinations/check"]);
    click(&mut h, "Test", 0);
    click(&mut h, "Edit", 0);
    engine.reply(
        "/api/vault/destinations/save",
        r#"{"ok":true,"data":{"name":"Fake Team KV"}}"#,
    );
    click(&mut h, "Save destination", 0);
    for (reply, r) in engine.take_held() {
        reply(r);
    }
    h.run();
    assert!(h.query_by_label_contains("OLD RESULT").is_none());
}

#[test]
fn push_all_recounts_before_it_can_be_confirmed() {
    let (mut h, engine) = rows_open();
    engine.hold(&["/api/vault/list"]);
    click(&mut h, "Push all now", 0);
    assert!(
        h.get_by_role_and_label(Role::Button, "Push")
            .accesskit_node()
            .is_disabled()
    );
    for (reply, r) in engine.take_held() {
        reply(r);
    }
    h.run();
    assert!(
        !h.get_by_role_and_label(Role::Button, "Push")
            .accesskit_node()
            .is_disabled()
    );
}
