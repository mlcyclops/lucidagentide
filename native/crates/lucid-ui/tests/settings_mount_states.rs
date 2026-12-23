// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The states of the mounted Local Providers, vault, destinations and .env cards, each reached
//! through Settings and stilled for the parity rows that name it. Cards are drawn in a window tall
//! enough to hold them whole; toasts are the ones the flows raised, drawn by the shell's stack.

#[path = "settings_support.rs"]
mod support;

use egui::accesskit::Role;
use egui::{Vec2, pos2};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{FileDialog, FileDialogResult, Method};
use lucid_ui_kit::theme::{apply, lucid_dark};
use lucid_ui_kit::widgets::{ToastOpts, ToastStack};
use serde_json::{Value, json};
use support::{FakeEngine, St, evidence_card, harness, show_card};

const LOCAL: &str = include_str!("../../../fixtures/lucid-ui/providers/local/local.json");

#[expect(
    clippy::needless_pass_by_value,
    reason = "every caller hands over a `json!` literal"
)]
fn ok(d: Value) -> String {
    json!({ "ok": true, "data": d }).to_string()
}

fn no(why: &str) -> String {
    json!({ "ok": false, "error": why }).to_string()
}

fn route(h: &mut Harness<'_, St>, method: Method, path: &str, body: String) {
    h.state_mut()
        .engine
        .routes
        .push((method, path.to_owned(), Ok(body)));
}

fn post(h: &mut Harness<'_, St>, path: &str, body: String) {
    route(h, Method::Post, path, body);
}

fn open(engine: FakeEngine, cat: &'static str, sec: &'static str) -> Harness<'static, St> {
    let mut h = harness(lucid_dark(), support::WIDE, engine, |a| {
        show_card(a, cat, sec);
    });
    h.run();
    h.run();
    h
}

fn settle(h: &mut Harness<'_, St>) {
    h.run();
    h.run();
}

fn press(h: &mut Harness<'_, St>, label: &str) {
    h.get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    settle(h);
}

fn press_nth(h: &mut Harness<'_, St>, label: &str, nth: usize) {
    h.get_all_by_role_and_label(Role::Button, label)
        .nth(nth)
        .expect("button")
        .click_accesskit();
    settle(h);
}

fn click(h: &mut Harness<'_, St>, label: &str) {
    h.get_by_label(label).click_accesskit();
    settle(h);
}

fn check(h: &mut Harness<'_, St>, label: &str) {
    h.get_by_role_and_label(Role::CheckBox, label)
        .click_accesskit();
    settle(h);
}

/// Replaces what the field holds.
fn fill(h: &mut Harness<'_, St>, field: &str, text: &str) {
    h.get_by_label(field).focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.run();
    h.get_by_label(field).type_text(text);
    h.run();
}

fn toasts(h: &Harness<'_, St>) -> Vec<ToastOpts> {
    h.state().requests.take_toasts()
}

/// The newest toast, dropping the progress ones before it.
fn toast(h: &Harness<'_, St>, title: &str) -> ToastOpts {
    let t = toasts(h)
        .pop()
        .unwrap_or_else(|| panic!("no toast: {title}"));
    assert_eq!(t.title, title, "{}", t.desc);
    t
}

/// Scrolls the widget named `label` into view; the overlay is shorter than most of these cards.
fn show(h: &mut Harness<'_, St>, label: &str) {
    h.get_by_label_contains(label).scroll_to_me();
    settle(h);
}

const LOCAL_CARD: &str = "Local Providers";
const VAULT_CARD: &str = "Credential vault";
const DEST_CARD: &str = "Vault destinations (Enterprise)";
const ENV_CARD: &str = "Import from .env";

fn still(stills: &mut SnapshotResults, h: &mut Harness<'_, St>, card: &str, name: &str) {
    h.remove_cursor();
    settle(h);
    evidence_card(h, card, name);
    stills.extend(h.take_snapshot_results());
}

/// A still with a select's list open over the card: a popup, so the card's box audit does not
/// apply.
fn still_open_list(stills: &mut SnapshotResults, h: &mut Harness<'_, St>, name: &str) {
    h.remove_cursor();
    settle(h);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
    stills.extend(h.take_snapshot_results());
}

/// `list` drawn by the app's toast stack, held open so each one shows. At most five.
fn sheet(stills: &mut SnapshotResults, name: &str, list: Vec<ToastOpts>) {
    assert!(list.len() <= 5, "{name}: the stack keeps five");
    let mut stack = ToastStack::default();
    for mut t in list {
        // Held for the picture: a short one would be gone before the stack opens.
        t.timeout_ms = None;
        stack.push(t);
    }
    let mut h = Harness::builder()
        .with_size(Vec2::new(392.0, 620.0))
        .build_ui_state(
            |ui, s: &mut ToastStack| {
                apply(ui.ctx(), lucid_dark());
                s.show(ui.ctx(), lucid_dark());
            },
            stack,
        );
    h.step();
    h.hover_at(pos2(200.0, 40.0));
    for _ in 0..4 {
        h.step();
    }
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
    stills.extend(h.take_snapshot_results());
}

// ---- Local Providers ----

fn local() -> Value {
    serde_json::from_str(LOCAL).expect("fixture")
}

/// One saved provider, the fixture's endpoint files (one public and keyed, more files than a scan
/// reads) and no vault entries.
fn local_engine() -> FakeEngine {
    let f = local();
    let mut listing = f["endpoints"]["listing"].clone();
    listing["overflow"] = json!(2);
    FakeEngine::default()
        .get(
            "/api/local-providers",
            &ok(json!({ "providers": [f["providers"][0]["input"]], "saved": true })),
        )
        .get("/api/vault/list", &ok(json!({ "entries": [] })))
        .get("/api/result-window", &ok(f["windows"][0]["input"].clone()))
        .get("/api/model-endpoints", &ok(listing))
}

const URL: &str = "Base URL (e.g. http://localhost:11434/v1)";
const NAME: &str = "Name (e.g. Hybrid/Private Cloud LLM)";
const MODELS: &str = "Model ids, comma-separated (e.g. llama3.1:8b, gemma3:12b)";
const KEY: &str = "API key / token (stored in the vault)";

fn local_form() -> Harness<'static, St> {
    let mut h = open(local_engine(), "models", "localProviders");
    click(&mut h, "Add a local provider");
    h
}

#[test]
fn local_add_form_endpoints_and_confirm() {
    let mut stills = SnapshotResults::new();
    let mut h = open(local_engine(), "models", "localProviders");
    still(
        &mut stills,
        &mut h,
        LOCAL_CARD,
        "SETTINGS-489-after-endpoints",
    );

    let mut h = local_form();
    show(&mut h, "Add provider");
    still(
        &mut stills,
        &mut h,
        LOCAL_CARD,
        "SETTINGS-468-after-add-form",
    );

    let mut h = local_form();
    h.get_by_label_contains("Amazon Ergo").click_accesskit();
    settle(&mut h);
    toasts(&h);
    show(&mut h, "Add provider");
    still(
        &mut stills,
        &mut h,
        LOCAL_CARD,
        "SETTINGS-468-after-preset-picked",
    );
    h.get_by_label_contains("Amazon Ergo").hover();
    // The note is the chip's tooltip, a popup over the card.
    settle(&mut h);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(
        "SETTINGS-467-after-preset-note",
        &SnapshotOptions::new().output_path(out),
    );
    stills.extend(h.take_snapshot_results());

    let mut h = open(local_engine(), "models", "localProviders");
    press_nth(&mut h, "Add", 0);
    show(&mut h, "Confirm only if you know this host");
    still(
        &mut stills,
        &mut h,
        LOCAL_CARD,
        "SETTINGS-495-after-host-confirm",
    );
}

#[test]
fn local_form_toasts() {
    let mut stills = SnapshotResults::new();
    let mut h = local_form();
    // Discover, in the order a user meets the refusals.
    press(&mut h, "Discover models");
    let no_url = toast(&h, "Enter a base URL first");
    fill(&mut h, URL, "http://down.lan/v1");
    post(
        &mut h,
        "/api/local-providers/discover",
        ok(json!({ "reachable": false })),
    );
    press(&mut h, "Discover models");
    let mut asked = toasts(&h);
    let down = asked.pop().expect("answer");
    let asking = asked.pop().expect("progress");
    post(
        &mut h,
        "/api/local-providers/discover",
        ok(json!({ "reachable": true, "status": 401, "authRequired": true })),
    );
    press(&mut h, "Discover models");
    let auth = toast(&h, "This endpoint needs a key");
    sheet(
        &mut stills,
        "SETTINGS-479-after-discover-refusals",
        vec![no_url, asking, down, auth],
    );
    post(
        &mut h,
        "/api/local-providers/discover",
        ok(json!({ "reachable": true, "status": 200, "models": [] })),
    );
    press(&mut h, "Discover models");
    let none = toast(&h, "No models reported");
    post(
        &mut h,
        "/api/local-providers/discover",
        ok(
            json!({ "reachable": true, "status": 200, "dropped": 1, "models": [
            { "id": "m-a", "contextWindow": 32768 }, { "id": "m-b", "contextWindow": 16384 }, { "id": "m-c" }
        ] }),
        ),
    );
    press(&mut h, "Discover models");
    let found = toast(&h, "Found 3 models");
    sheet(
        &mut stills,
        "SETTINGS-479-after-discover-results",
        vec![none, found],
    );
    show(&mut h, "Add provider");
    still(
        &mut stills,
        &mut h,
        LOCAL_CARD,
        "SETTINGS-478-after-discovered",
    );
}

#[test]
fn local_add_toasts() {
    let mut stills = SnapshotResults::new();
    let refused = |name: &str, url: &str, models: &str| {
        let mut h = local_form();
        fill(&mut h, NAME, name);
        fill(&mut h, URL, url);
        fill(&mut h, MODELS, models);
        h
    };
    let add = |mut h: Harness<'static, St>| {
        press(&mut h, "Add provider");
        toast(&h, "Check the provider details")
    };
    let empty = add(local_form());
    let reserved = add(refused("OpenAI", "http://x.lan/v1", "m"));
    let asksage = add(refused("asksage gov", "http://x.lan/v1", "m"));
    let mut h = refused("Box", "http://x.lan/v1", "m");
    check(
        &mut h,
        "This endpoint is on the public internet (external). Leave off for a LAN / VPN / localhost box.",
    );
    // The saved provider's row carries the same name; the form's box comes last.
    h.get_all_by_role_and_label(Role::CheckBox, "DGX enclave host, CUI-authorized")
        .last()
        .expect("form checkbox")
        .click_accesskit();
    settle(&mut h);
    let enclave = add(h);
    let pasted = add(refused("Box", "http://x.lan/v1", "sk-abcdefghijklmnop1234"));
    sheet(
        &mut stills,
        "SETTINGS-482-after-validation-1",
        vec![empty, reserved, asksage, enclave, pasted],
    );
    let url = add(refused("Box", "x.lan", "m"));
    let none = add(refused("Box", "http://x.lan/v1", ""));
    let twice = add(refused("Box", "http://x.lan/v1", "m, m"));
    let mut h = refused("Box", "http://x.lan/v1", "m");
    fill(
        &mut h,
        "Context window in tokens, for every model above (default 8192; Discover fills it)",
        "12",
    );
    let window = add(h);
    sheet(
        &mut stills,
        "SETTINGS-486-after-validation-2",
        vec![url, none, twice, window],
    );

    let mut h = refused("Box", "http://new.lan/v1", "m");
    post(
        &mut h,
        "/api/local-providers",
        no("confirm http://new.lan first: new host for vault entry DGX_KEY"),
    );
    press(&mut h, "Add provider");
    let confirm = toast(&h, "Couldn't save the provider");
    click(&mut h, "No auth (open, e.g. local Ollama)");
    click(&mut h, "Bearer token");
    press(&mut h, "Add provider");
    let paste = toast(&h, "Paste the API key");
    fill(&mut h, KEY, "tok");
    post(&mut h, "/api/vault/put", no("vault locked"));
    press(&mut h, "Add provider");
    let store = toast(&h, "Couldn't store the key");
    fill(&mut h, KEY, "tok");
    post(&mut h, "/api/vault/put", ok(json!({})));
    post(&mut h, "/api/local-providers", ok(json!({ "saved": true })));
    press(&mut h, "Add provider");
    let added = toast(&h, "Local provider added");
    sheet(
        &mut stills,
        "SETTINGS-481-after-add-toasts",
        vec![confirm, paste, store, added],
    );
}

#[test]
fn local_endpoint_toasts() {
    let mut stills = SnapshotResults::new();
    let review = local()["endpoints"]["listing"]["reviews"][1].clone();
    let mut h = open(local_engine(), "models", "localProviders");
    let add = |h: &mut Harness<'static, St>, reply: String, title: &str| {
        post(h, "/api/model-endpoints/add", reply);
        press_nth(h, "Add", 1);
        toast(h, title)
    };
    let failed = add(&mut h, no("save error"), "Couldn't add the endpoint");
    let already = add(&mut h, ok(json!({ "status": "added" })), "Already added");
    let saved = add(
        &mut h,
        ok(json!({ "status": "saved", "review": review,
            "provider": { "id": "lp_b", "name": "Endpoint b", "vaultRef": "DGX_KEY" } })),
        "Local provider added",
    );
    let first = add(
        &mut h,
        ok(json!({ "status": "confirm", "review": { "confirm": ["the host changed"] } })),
        "Confirm the host first",
    );
    sheet(
        &mut stills,
        "SETTINGS-496-after-endpoint-toasts",
        vec![failed, already, saved, first],
    );
}

// ---- Credential vault ----

const ENTRIES: &str = r#"[
{"ref":"key:openai","label":"OpenAI API key","kind":"apikey","source":"typed","addedAt":1796000000000,"updatedAt":1797000000000,"last4":"WXYZ"},
{"ref":"ws:a1b2:DATABASE_URL","label":"DATABASE_URL","kind":"password","source":"env-import","scope":{"workspace":"/home/dev/projects/fake-shop"},"envName":"DATABASE_URL","addedAt":1795000000000,"updatedAt":1795000000000},
{"ref":"git_pat_github.com","label":"GitHub token","kind":"pat","source":"agent-request","addedAt":1790000000000,"updatedAt":1798000000000,"last4":"9f3c"},
{"ref":"mcp:fake-server","label":"Fake MCP server token","kind":"bearer","source":"restore","addedAt":0,"updatedAt":1798200000000}
]"#;

fn list(state: &str, entries: &str) -> String {
    format!(
        r#"{{"ok":true,"data":{{"status":{{"state":"{state}","custody":"keychain","entries":4,"crypto":{{"module":"FAKE-CRYPTO-MODULE","fips":true}}}},"entries":{entries}}}}}"#
    )
}

fn vault_with(reply: &str) -> Harness<'static, St> {
    open(
        FakeEngine::default().get("/api/vault/list", reply),
        "security",
        "vault",
    )
}

fn vault() -> Harness<'static, St> {
    vault_with(&list("ok", ENTRIES))
}

const PASS: &str = "fake backup pass phrase one";

fn type_passphrases(h: &mut Harness<'_, St>, second: &str) {
    fill(h, "Backup passphrase", PASS);
    fill(h, "Confirm backup passphrase", second);
}

/// A file named `vault-backup.lucidvault` holding `bytes` zero bytes past a small header.
fn backup_file(dir: &str, bytes: u64) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-states-{}-{dir}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("vault-backup.lucidvault");
    std::fs::write(&path, b"{}").expect("write");
    if bytes > 0 {
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_len(bytes))
            .expect("grow");
    }
    path
}

fn choose(h: &mut Harness<'_, St>, path: &std::path::Path) {
    press(h, "Choose file");
    let asked = h.state().requests.take_dialogs();
    assert!(
        matches!(asked[0].1, FileDialog::PickFile { .. }),
        "{asked:?}"
    );
    h.state()
        .requests
        .deliver_dialog(asked[0].0, FileDialogResult::Picked(path.to_owned()));
    settle(h);
}

#[test]
fn vault_card_states() {
    let mut stills = SnapshotResults::new();
    let mut h = vault();
    still(&mut stills, &mut h, VAULT_CARD, "SETTINGS-577-after-list");
    type_passphrases(&mut h, "fake backup pass phrase two");
    choose(&mut h, &backup_file("full", 0));
    show(&mut h, "Newer wins");
    still(
        &mut stills,
        &mut h,
        VAULT_CARD,
        "SETTINGS-591-after-backup-restore",
    );

    let mut h = vault();
    press_nth(&mut h, "Rotate", 0);
    still(&mut stills, &mut h, VAULT_CARD, "SETTINGS-580-after-rotate");

    let mut h = vault();
    press_nth(&mut h, "Remove", 0);
    still(
        &mut stills,
        &mut h,
        VAULT_CARD,
        "SETTINGS-586-after-remove-confirm",
    );

    for (reply, name) in [
        (list("locked", "[]"), "SETTINGS-569-after-unreadable"),
        (
            no("the engine could not be reached"),
            "SETTINGS-570-after-load-error",
        ),
        (list("ok", "[]"), "SETTINGS-571-after-empty"),
    ] {
        still(&mut stills, &mut vault_with(&reply), VAULT_CARD, name);
    }
}

#[test]
fn vault_row_toasts() {
    let mut stills = SnapshotResults::new();
    let mut h = vault();
    press_nth(&mut h, "Rotate", 0);
    // The popover's own button comes after the four rows'.
    press_nth(&mut h, "Rotate", 4);
    let paste = toast(&h, "Paste a value");
    post(
        &mut h,
        "/api/vault/rotate",
        no("no such entry in the vault"),
    );
    fill(&mut h, "Paste the new value", "fake-value");
    press_nth(&mut h, "Rotate", 4);
    let failed = toast(&h, "Rotation failed");
    post(
        &mut h,
        "/api/vault/rotate",
        ok(json!({ "ref": "key:openai", "last4": "0000" })),
    );
    fill(&mut h, "Paste the new value", "fake-value");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    let rotated = toast(&h, "Secret rotated");
    let remove = |h: &mut Harness<'static, St>, reply: String, title: &str| {
        post(h, "/api/vault/delete", reply);
        press_nth(h, "Remove", 0);
        press_nth(h, "Remove", 1);
        toast(h, title)
    };
    let removed = remove(&mut h, ok(json!({ "deleted": true })), "Secret removed");
    let gone = remove(&mut h, ok(json!({ "deleted": false })), "Already gone");
    sheet(
        &mut stills,
        "SETTINGS-582-after-rotate-remove-toasts",
        vec![paste, failed, rotated, removed, gone],
    );
    let kept = remove(&mut h, no("the vault is locked"), "Not removed");
    sheet(&mut stills, "SETTINGS-587-after-not-removed", vec![kept]);
}

#[test]
fn vault_backup_toasts() {
    let mut stills = SnapshotResults::new();
    let mut h = vault();
    type_passphrases(&mut h, "another");
    press(&mut h, "Back up now");
    let differ = toast(&h, "Passphrases differ");
    fill(&mut h, "Backup passphrase", "short");
    fill(&mut h, "Confirm backup passphrase", "short");
    press(&mut h, "Back up now");
    let short = toast(&h, "Passphrase too short");
    type_passphrases(&mut h, PASS);
    post(&mut h, "/api/vault/backup", no("the vault is locked"));
    press(&mut h, "Back up now");
    let not_made = toast(&h, "Backup not made");
    post(
        &mut h,
        "/api/vault/backup",
        ok(json!({ "file": "{}", "filename": "lucid-vault-x.lucidvault", "count": 4 })),
    );
    let save = |h: &mut Harness<'static, St>, result: FileDialogResult, title: &str| {
        press(h, "Back up now");
        let asked = h.state().requests.take_dialogs();
        h.state().requests.deliver_dialog(asked[0].0, result);
        settle(h);
        toast(h, title)
    };
    let cancelled = save(&mut h, FileDialogResult::Cancelled, "Backup not saved");
    let failed = save(
        &mut h,
        FileDialogResult::Failed("no file dialog on this system".into()),
        "Backup not saved",
    );
    sheet(
        &mut stills,
        "SETTINGS-594-after-backup-toasts",
        vec![differ, short, not_made, cancelled, failed],
    );
    let done = save(
        &mut h,
        FileDialogResult::Picked("/home/dev/lucid-vault-x.lucidvault".into()),
        "Vault backed up",
    );
    sheet(&mut stills, "SETTINGS-600-after-backed-up", vec![done]);
}

#[test]
fn vault_restore_states() {
    let mut stills = SnapshotResults::new();
    let mut h = vault();
    press(&mut h, "Restore");
    let pick = toast(&h, "Choose a backup file");
    choose(&mut h, &backup_file("big", 16 * 1024 * 1024 + 1));
    press(&mut h, "Restore");
    let phrase = toast(&h, "Enter the passphrase");
    fill(&mut h, "Restore passphrase", "fake-restore-passphrase");
    press(&mut h, "Restore");
    let big = toast(&h, "Not a vault backup");
    choose(&mut h, &backup_file("small", 0));
    post(
        &mut h,
        "/api/vault/restore",
        no("the passphrase is wrong or the backup file was altered"),
    );
    fill(&mut h, "Restore passphrase", "fake-restore-passphrase");
    press(&mut h, "Restore");
    let failed = toast(&h, "Nothing restored");
    h.get_by_label("Nothing was restored.");
    show(&mut h, "Newer wins");
    still(
        &mut stills,
        &mut h,
        VAULT_CARD,
        "SETTINGS-611-after-restore-failed",
    );

    let mut h = vault();
    choose(&mut h, &backup_file("ok", 0));
    post(
        &mut h,
        "/api/vault/restore",
        ok(json!({ "added": 2, "updated": 1, "skipped": 3 })),
    );
    fill(&mut h, "Restore passphrase", "fake-restore-passphrase");
    press(&mut h, "Restore");
    let restored = toast(&h, "Vault restored");
    show(&mut h, "Newer wins");
    still(
        &mut stills,
        &mut h,
        VAULT_CARD,
        "SETTINGS-612-after-restored",
    );
    sheet(
        &mut stills,
        "SETTINGS-608-after-restore-toasts",
        vec![pick, phrase, big, failed, restored],
    );
}

// ---- Vault destinations ----

const NOTE: &str = "The kms connector is part of the LUCID enterprise add-on. Install the add-on beside this checkout or set LUCID_ADDON_DIR.";

const ROWS: &str = r#"[
{"id":"dest-1","name":"Fake Team KV","kind":"azure-kv","config":{"vaultName":"fake-team-kv","cloud":"usgov","auth":"azure-cli"},"autoBackup":true,"addedAt":1793491200000,"lastAutoBackup":{"at":1798279620000,"ok":false,"pushed":0,"detail":"403 Fake Secrets Officer role missing"}},
{"id":"dest-2","name":"Fake App Registration KV","kind":"azure-kv","config":{"vaultName":"fake-app-kv","cloud":"public","auth":"client-secret","tenantId":"fake.example","clientId":"00000000-fake","clientSecretRef":"key:fake-client"},"autoBackup":true,"addedAt":1795000000000,"lastAutoBackup":{"at":1798279620000,"ok":true,"pushed":3,"detail":""}},
{"id":"dest-3","name":"Fake New KV","kind":"azure-kv","config":{"vaultName":"fake-new-kv","cloud":"public","auth":"managed-identity"},"autoBackup":true,"addedAt":1795000000000}
]"#;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the add-on flag the reply carries"
)]
fn view(installed: bool, rows: &str) -> String {
    let rows: Value = serde_json::from_str(rows).expect("rows");
    let (note, version) = if installed {
        ("kms connector installed", json!("0.9.0"))
    } else {
        (NOTE, Value::Null)
    };
    ok(
        json!({ "addon": { "installed": installed, "note": note, "version": version },
        "kinds": ["azure-kv"], "destinations": rows }),
    )
}

fn dest_with(view: &str, refs: &str) -> Harness<'static, St> {
    let engine = FakeEngine::default()
        .get("/api/vault/destinations", view)
        .get("/api/vault/list", &list("ok", refs));
    open(engine, "security", "vaultDest")
}

fn dest() -> Harness<'static, St> {
    dest_with(&view(true, ROWS), ENTRIES)
}

const FORM: &str = "Add an Azure Key Vault destination";

fn client_secret_form(refs: &str) -> Harness<'static, St> {
    let mut h = dest_with(&view(true, "[]"), refs);
    press(&mut h, FORM);
    h.get_by_role_and_label(Role::ComboBox, "Sign-in").click();
    settle(&mut h);
    click(&mut h, "App registration + client secret");
    h.get_by_role_and_label(Role::ComboBox, "Client secret (vault entry)")
        .click();
    settle(&mut h);
    h
}

#[test]
fn destination_states() {
    let mut stills = SnapshotResults::new();
    still(
        &mut stills,
        &mut dest(),
        DEST_CARD,
        "SETTINGS-643-after-rows",
    );

    let mut h = client_secret_form(ENTRIES);
    still_open_list(&mut stills, &mut h, "SETTINGS-652-after-entry-list");
    h.get_by_label("OpenAI API key (key:openai)").click();
    settle(&mut h);
    show(&mut h, "Save destination");
    still(&mut stills, &mut h, DEST_CARD, "SETTINGS-649-after-form");
    still_open_list(
        &mut stills,
        &mut client_secret_form("[]"),
        "SETTINGS-652-after-entry-list-empty",
    );
    let mut h = dest();
    press_nth(&mut h, "Edit", 1);
    show(&mut h, "Cancel edit");
    still(&mut stills, &mut h, DEST_CARD, "SETTINGS-641-after-edit");
    for (reply, name) in [
        (no("the engine did not answer"), "SETTINGS-623-after-error"),
        (view(false, ROWS), "SETTINGS-624-after-not-installed"),
        (view(true, "[]"), "SETTINGS-627-after-empty"),
    ] {
        still(
            &mut stills,
            &mut dest_with(&reply, ENTRIES),
            DEST_CARD,
            name,
        );
    }

    let mut h = dest();
    press_nth(&mut h, "Push all now", 0);
    still(
        &mut stills,
        &mut h,
        DEST_CARD,
        "SETTINGS-635-after-push-confirm",
    );
    let mut h = dest();
    press_nth(&mut h, "Remove this destination", 0);
    still(
        &mut stills,
        &mut h,
        DEST_CARD,
        "SETTINGS-631-after-remove-confirm",
    );

    let mut h = dest();
    post(
        &mut h,
        "/api/vault/destinations/check",
        ok(json!({ "ok": true, "detail": "signed in; fake-team-kv reachable" })),
    );
    post(
        &mut h,
        "/api/vault/destinations/list",
        ok(
            json!({ "ok": true, "unmapped": 1, "detail": "ok", "items": [
            { "name": "lucid-key-a", "ref": "key:a", "kind": "apikey", "updatedOn": null, "local": "missing" },
            { "name": "lucid-key-b", "ref": "key:b", "kind": null, "updatedOn": null, "local": "older" }
        ] }),
        ),
    );
    press_nth(&mut h, "Test", 0);
    press_nth(&mut h, "Contents", 1);
    still(
        &mut stills,
        &mut h,
        DEST_CARD,
        "SETTINGS-632-after-test-contents",
    );

    // On the first destination, so the line under it is in view.
    let mut h = dest();
    post(
        &mut h,
        "/api/vault/push",
        ok(
            json!({ "ok": false, "pushed": [{ "ref": "key:a", "name": "lucid-key-a" }],
            "skipped": [{ "ref": "key:x", "reason": "not in the vault" }], "detail": "batch 2 failed: 403" }),
        ),
    );
    press_nth(&mut h, "Push all now", 0);
    press(&mut h, "Push");
    h.get_by_label_contains("Push stopped after");
    still(
        &mut stills,
        &mut h,
        DEST_CARD,
        "SETTINGS-636-after-push-result",
    );
}

#[test]
fn destination_toasts() {
    let mut stills = SnapshotResults::new();
    let mut h = dest();
    post(
        &mut h,
        "/api/vault/pull",
        ok(
            json!({ "ok": true, "added": 2, "updated": 1, "unchanged": 3, "skipped": 0,
            "refs": ["key:a"], "detail": "pulled 6 secret(s)" }),
        ),
    );
    press_nth(&mut h, "Pull to this machine", 0);
    let pulled = toast(&h, "Vault updated");
    still(&mut stills, &mut h, DEST_CARD, "SETTINGS-639-after-pulled");

    let mut h = dest();
    post(&mut h, "/api/vault/destinations/remove", no("forbidden"));
    press_nth(&mut h, "Remove this destination", 0);
    press(&mut h, "Remove");
    let kept = toast(&h, "Not removed");
    post(
        &mut h,
        "/api/vault/destinations/auto-backup",
        no("unknown destination"),
    );
    h.get_all_by_label("Auto-backup new secrets to this destination")
        .next()
        .expect("row checkbox")
        .click_accesskit();
    settle(&mut h);
    let auto = toast(&h, "Auto-backup not changed");

    let mut h = dest_with(&view(true, "[]"), ENTRIES);
    press(&mut h, FORM);
    post(
        &mut h,
        "/api/vault/destinations/save",
        no(
            "invalid destination: a name of 1-80 characters is required; vaultName must be a Key Vault name",
        ),
    );
    press(&mut h, "Save destination");
    let invalid = toast(&h, "Destination not saved");
    post(
        &mut h,
        "/api/vault/destinations/save",
        ok(json!({ "id": "dest-9", "name": "Fake New KV" })),
    );
    press(&mut h, "Save destination");
    let added = toast(&h, "Destination added");

    let mut h = dest();
    press_nth(&mut h, "Edit", 0);
    post(
        &mut h,
        "/api/vault/destinations/save",
        ok(json!({ "id": "dest-1", "name": "Fake Team KV" })),
    );
    press(&mut h, "Save destination");
    let updated = toast(&h, "Destination updated");
    sheet(
        &mut stills,
        "SETTINGS-640-after-destination-toasts-1",
        vec![pulled, kept, auto],
    );
    sheet(
        &mut stills,
        "SETTINGS-658-after-destination-toasts-2",
        vec![invalid, added, updated],
    );
}

// ---- Import from .env ----

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the flags the scan reply carries"
)]
fn scan_reply(committed: bool, ignored: bool, problems: &[u32]) -> String {
    ok(
        json!({ "workspace": "/home/dev/projects/fake-shop", "file": ".env", "exists": true,
        "isGit": true, "ignored": ignored, "committed": committed, "tracked": committed,
        "problems": problems.iter().map(|l| json!({ "line": l, "reason": "no = sign" })).collect::<Vec<_>>(),
        "rows": [
            { "name": "FAKE_STRIPE_KEY", "line": 1, "slot": "workspace", "ref": "ws:0123:FAKE_STRIPE_KEY", "envName": "FAKE_STRIPE_KEY", "kind": "apikey", "last4": "0005", "status": "new" },
            { "name": "GITHUB_TOKEN", "line": 2, "slot": "git-host", "ref": "git_pat_github.com", "envName": "LUCID_GIT_PAT_GITHUB_COM", "kind": "pat", "host": "github.com", "last4": "001A", "status": "same" },
            { "name": "GH_TOKEN", "line": 3, "slot": "git-host", "ref": "git_pat_github.com", "envName": "LUCID_GIT_PAT_GITHUB_COM", "kind": "pat", "host": "github.com", "last4": "001B", "status": "new", "blocked": "same slot as GITHUB_TOKEN" },
            { "name": "OPENAI_API_KEY", "line": 4, "slot": "provider-key", "ref": "key:openai", "envName": "OPENAI_API_KEY", "kind": "apikey", "last4": "FAKE", "status": "replaces" }
        ] }),
    )
}

const SCAN: &str = "/api/vault/env/scan";
const IMPORT: &str = "/api/vault/env/import";

fn scanned(scan: &str) -> Harness<'static, St> {
    let mut h = open(
        FakeEngine::default().post(SCAN, scan),
        "security",
        "vaultEnv",
    );
    press(&mut h, "Scan .env");
    h
}

const WRITE: &str = "Write .env temporarily (for a tool that only reads the file)";

#[test]
fn env_states() {
    let mut stills = SnapshotResults::new();
    let mut h = scanned(&scan_reply(false, false, &[9, 12]));
    still(&mut stills, &mut h, ENV_CARD, "SETTINGS-671-after-scan");
    click(&mut h, WRITE);
    show(&mut h, "Blank now");
    still(
        &mut stills,
        &mut h,
        ENV_CARD,
        "SETTINGS-683-after-write-block",
    );

    let empty = |exists: bool| {
        ok(
            json!({ "workspace": "/w", "file": ".env", "exists": exists, "rows": [],
            "problems": [], "isGit": false, "ignored": false, "committed": null, "tracked": false }),
        )
    };
    for (reply, name) in [
        (scan_reply(true, true, &[]), "SETTINGS-673-after-committed"),
        (
            no(".env is not a regular file (a link, folder or device); it was not read"),
            "SETTINGS-665-after-error",
        ),
        (empty(false), "SETTINGS-666-after-no-file"),
        (empty(true), "SETTINGS-666-after-no-entries"),
    ] {
        still(&mut stills, &mut scanned(&reply), ENV_CARD, name);
    }

    let mut h = open(FakeEngine::default(), "security", "vaultEnv");
    h.state_mut().engine.hold(Method::Post, SCAN);
    press(&mut h, "Scan .env");
    assert!(
        h.get_by_role_and_label(Role::Button, "Scan .env")
            .accesskit_node()
            .is_disabled()
    );
    still(&mut stills, &mut h, ENV_CARD, "SETTINGS-664-after-scanning");
}

#[test]
fn env_toasts() {
    let mut stills = SnapshotResults::new();
    let mut h = scanned(&scan_reply(false, false, &[]));
    check(&mut h, "FAKE_STRIPE_KEY");
    press(&mut h, "Import selected");
    let nothing = toast(&h, "Nothing selected");
    check(&mut h, "FAKE_STRIPE_KEY");
    post(&mut h, IMPORT, no("the vault is locked"));
    press(&mut h, "Import selected");
    let refused = toast(&h, "Import refused");
    let item =
        |name: &str| json!({ "name": name, "ref": name, "slot": "workspace", "envName": name });
    let import = |h: &mut Harness<'static, St>, reply: Value, title: &str| {
        post(h, IMPORT, ok(reply));
        press(h, "Import selected");
        let all = toasts(h);
        assert_eq!(all[0].title, title, "{}", all[0].desc);
        all
    };
    let none = import(
        &mut h,
        json!({ "imported": [], "skipped": [{ "name": "OPENAI_API_KEY", "reason": "would replace your saved key; confirm the replacement to import it" }],
            "blanked": false, "gitignored": false, "committed": false }),
        "Nothing imported",
    );
    let kept = import(
        &mut h,
        json!({ "imported": [item("FAKE_STRIPE_KEY")], "skipped": [], "blanked": false, "gitignored": false,
            "committed": false, "fileProblem": "the file could not be written" }),
        "Imported from .env, file not updated",
    );
    let mut done = import(
        &mut h,
        json!({ "imported": [item("FAKE_STRIPE_KEY")], "skipped": [], "blanked": true, "gitignored": true, "committed": true }),
        "Imported from .env",
    );
    assert_eq!(done.len(), 2);
    let rotate = done.pop().expect("rotate");
    sheet(
        &mut stills,
        "SETTINGS-678-after-import-toasts-1",
        [vec![nothing, refused], none, kept].concat(),
    );
    sheet(
        &mut stills,
        "SETTINGS-680-after-import-toasts-2",
        done.into_iter().chain([rotate]).collect(),
    );

    click(&mut h, WRITE);
    post(
        &mut h,
        "/api/vault/env/materialize",
        ok(
            json!({ "path": ".env", "names": ["FAKE_A", "FAKE_B"], "until": 1_798_200_000_000_u64 }),
        ),
    );
    press(&mut h, "Write now");
    let written = toast(&h, "Secrets written to the file");
    post(
        &mut h,
        "/api/vault/env/materialize",
        no(".env is not git-ignored; add it to .gitignore first"),
    );
    press(&mut h, "Write now");
    let not_written = toast(&h, "Not written");
    let blank = |h: &mut Harness<'static, St>, reply: String, title: &str| {
        post(h, "/api/vault/env/unmaterialize", reply);
        press(h, "Blank now");
        toast(h, title)
    };
    let blanked = blank(&mut h, ok(json!({ "blanked": true })), "File blanked");
    let empty = blank(&mut h, ok(json!({ "blanked": false })), "Nothing to blank");
    let failed = blank(&mut h, no("the file is gone"), "Not blanked");
    sheet(
        &mut stills,
        "SETTINGS-685-after-write-toasts",
        vec![written, not_written, blanked, empty, failed],
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one card walked through its row toasts in order"
)]
fn local_row_toasts_and_key_field() {
    let mut stills = SnapshotResults::new();
    let f = local();
    let providers = |enclave: bool| {
        let mut list: Vec<Value> = f["providers"]
            .as_array()
            .expect("providers")
            .iter()
            .map(|c| c["input"].clone())
            .collect();
        list[0]["enclave"] = json!(enclave);
        ok(json!({ "providers": list, "saved": true }))
    };
    let engine = FakeEngine::default()
        .get("/api/local-providers", &providers(false))
        .get(
            "/api/vault/list",
            &ok(json!({ "entries": [{ "ref": "lpkey_lp_dgx_2" }] })),
        )
        .get("/api/result-window", &ok(f["windows"][0]["input"].clone()));
    let mut h = open(engine, "models", "localProviders");
    let tick = |h: &mut Harness<'static, St>, reply: String, title: &str| {
        post(h, "/api/local-providers", reply);
        h.get_all_by_role_and_label(Role::CheckBox, "DGX enclave host, CUI-authorized")
            .next()
            .expect("row tick")
            .click_accesskit();
        settle(h);
        toast(h, title)
    };
    route(&mut h, Method::Get, "/api/local-providers", providers(true));
    let marked = tick(
        &mut h,
        ok(json!({ "saved": true })),
        "Marked as a DGX enclave host",
    );
    route(
        &mut h,
        Method::Get,
        "/api/local-providers",
        providers(false),
    );
    let unmarked = tick(
        &mut h,
        ok(json!({ "saved": true })),
        "Enclave attestation removed",
    );
    let unsaved = tick(&mut h, no("save error"), "Couldn't save the attestation");
    sheet(
        &mut stills,
        "SETTINGS-442-after-enclave-toasts",
        vec![marked, unmarked, unsaved],
    );

    post(
        &mut h,
        "/api/local-providers/test",
        ok(json!({ "reachable": true, "status": 401, "authed": true })),
    );
    press_nth(&mut h, "Test", 0);
    let mut reached = toasts(&h);
    post(
        &mut h,
        "/api/local-providers/test",
        ok(json!({ "reachable": false, "error": "connect refused." })),
    );
    press_nth(&mut h, "Test", 0);
    reached.extend(toasts(&h).pop());
    assert_eq!(reached.len(), 3);
    sheet(&mut stills, "SETTINGS-444-after-test-toasts", reached);

    post(
        &mut h,
        "/api/local-providers/discover",
        ok(json!({ "reachable": false })),
    );
    press_nth(&mut h, "Discover", 0);
    let mut found = toasts(&h);
    post(
        &mut h,
        "/api/local-providers/discover",
        ok(json!({ "reachable": true, "status": 401, "authRequired": true })),
    );
    press_nth(&mut h, "Discover", 0);
    found.extend(toasts(&h).pop());
    post(
        &mut h,
        "/api/local-providers/discover",
        ok(json!({ "reachable": true, "status": 200, "models": [] })),
    );
    press_nth(&mut h, "Discover", 0);
    found.extend(toasts(&h).pop());
    post(
        &mut h,
        "/api/local-providers/discover",
        ok(json!({ "reachable": true, "status": 200, "models": [{ "id": "m-a" }] })),
    );
    post(&mut h, "/api/local-providers", ok(json!({ "saved": true })));
    press_nth(&mut h, "Discover", 0);
    found.extend(toasts(&h).pop());
    assert_eq!(found.len(), 5);
    sheet(&mut stills, "SETTINGS-446-after-discover-toasts", found);

    let key_field = "Paste the key/token -> OS-encrypted vault";
    let last_key = |h: &mut Harness<'static, St>| {
        let n = h.get_all_by_role_and_label(Role::Button, "Key").count();
        press_nth(h, "Key", n - 1);
    };
    last_key(&mut h);
    show(&mut h, "Save key");
    still(
        &mut stills,
        &mut h,
        LOCAL_CARD,
        "SETTINGS-448-after-key-field",
    );
    fill(&mut h, key_field, "fake-token");
    post(&mut h, "/api/vault/put", no("vault locked"));
    press(&mut h, "Save key");
    let unstored = toast(&h, "Couldn't store the key");
    fill(&mut h, key_field, "fake-token");
    post(&mut h, "/api/vault/put", ok(json!({})));
    press(&mut h, "Save key");
    let stored = toast(&h, "Key stored in the vault");
    let window = |h: &mut Harness<'static, St>, pick: &str, reply: String, title: &str| {
        post(h, "/api/result-window", reply);
        h.get_by_role_and_label(Role::ComboBox, "Automatic (sized to the model)")
            .scroll_to_me();
        settle(h);
        h.get_by_role_and_label(Role::ComboBox, "Automatic (sized to the model)")
            .click();
        settle(h);
        h.get_by_label(pick).click();
        settle(h);
        toast(h, title)
    };
    let saved = window(
        &mut h,
        "8 KB (about 2,048 tokens)",
        ok(json!({ "saved": true })),
        "Tool output window saved",
    );
    let refused = window(
        &mut h,
        "4 KB (about 1,024 tokens)",
        no("save error"),
        "Couldn't save",
    );
    sheet(
        &mut stills,
        "SETTINGS-454-after-key-and-window-toasts",
        vec![unstored, stored, saved, refused],
    );
}
