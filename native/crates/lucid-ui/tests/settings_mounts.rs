// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cards that other areas draw, mounted in Settings: Local Providers (Models & providers),
//! Credential vault, Vault destinations and Import from .env (Security & secrets). Their behavior
//! is covered by `providers_local.rs` and `vault_*.rs`; here each is driven through Settings and
//! stilled in both themes and layouts.

#[path = "settings_support.rs"]
mod support;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotResults};
use lucid_ui::areas::{FileDialog, FileDialogResult, Method};
use lucid_ui_kit::theme::{lucid_dark, lucid_light};
use serde_json::{Value, json};
use support::{FakeEngine, NARROW, St, WIDE, audit, evidence, harness, panel, show_card};

const LOCAL: &str = include_str!("../../../fixtures/lucid-ui/providers/local/local.json");

const VAULT_LIST: &str = r#"{"ok":true,"data":{"status":{"state":"ok","custody":"keychain","entries":2,"crypto":{"module":"FAKE-CRYPTO-MODULE","fips":true}},"entries":[
{"ref":"key:fake-client","label":"Fake client secret","kind":"password","source":"typed","addedAt":1795000000000,"updatedAt":1795000000000,"last4":"WXYZ"},
{"ref":"key:openai","label":"OpenAI API key","kind":"apikey","source":"typed","addedAt":1796000000000,"updatedAt":1797000000000,"last4":"9f3c"}]}}"#;

const DESTINATIONS: &str = r#"{"ok":true,"data":{"addon":{"installed":true,"note":"kms connector installed","version":"0.9.0"},"kinds":["azure-kv"],"destinations":[
{"id":"dest-1","name":"Fake Team Key Vault","kind":"azure-kv","config":{"vaultName":"fake-team-kv","cloud":"public","auth":"cli"},"addedAt":1795000000000}]}}"#;

const SCAN: &str = r#"{"ok":true,"data":{"workspace":"/home/dev/projects/fake-shop","file":".env","exists":true,"isGit":true,"ignored":false,"committed":false,"tracked":false,"problems":[],
"rows":[{"name":"FAKE_STRIPE_KEY","line":1,"slot":"workspace","ref":"ws:0123456789abcdef:FAKE_STRIPE_KEY","envName":"FAKE_STRIPE_KEY","kind":"apikey","last4":"0005","status":"new"}]}}"#;

fn local_engine() -> FakeEngine {
    let f: Value = serde_json::from_str(LOCAL).expect("fixture");
    let providers: Vec<Value> = f["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .map(|c| c["input"].clone())
        .collect();
    let ok = |d: Value| json!({ "ok": true, "data": d }).to_string();
    FakeEngine::default()
        .get(
            "/api/local-providers",
            &ok(json!({ "providers": providers, "saved": true })),
        )
        .get("/api/vault/list", &ok(json!({ "entries": [] })))
        .get("/api/result-window", &ok(f["windows"][0]["input"].clone()))
        .get(
            "/api/model-endpoints",
            &ok(f["endpoints"]["listing"].clone()),
        )
}

fn vault_engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/vault/list", VAULT_LIST)
        .get("/api/vault/destinations", DESTINATIONS)
        .post("/api/vault/env/scan", SCAN)
}

/// The four stills: theme and layout.
const LOOKS: [(&str, bool); 4] = [
    ("dark-wide", false),
    ("dark-narrow", true),
    ("light-wide", false),
    ("light-narrow", true),
];

fn open(
    look: (&str, bool),
    cat: &'static str,
    sec: &'static str,
    engine: FakeEngine,
) -> Harness<'static, St> {
    let (name, narrow) = look;
    let theme = if name.starts_with("dark") {
        lucid_dark()
    } else {
        lucid_light()
    };
    let size = if narrow { NARROW } else { WIDE };
    let mut h = harness(theme, size, engine, |a| {
        if narrow {
            panel(a);
        }
        show_card(a, cat, sec);
    });
    h.run();
    h.run();
    h
}

fn press(h: &mut Harness<'_, St>, label: &str) {
    h.get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    h.run();
    h.run();
}

#[test]
fn local_providers_card_holds_the_whole_screen() {
    let mut stills = SnapshotResults::new();
    for look in LOOKS {
        let mut h = open(look, "models", "localProviders", local_engine());
        assert_eq!(h.state().engine.calls_to("/api/local-providers").len(), 1);
        assert!(h.query_by_label("Open Providers").is_none());
        evidence(&mut h, &format!("SETTINGS-481-after-{}", look.0));
        stills.extend(h.take_snapshot_results());
    }
}

#[test]
fn credential_vault_card_lists_and_asks_for_a_backup_file() {
    let mut stills = SnapshotResults::new();
    for look in LOOKS {
        let mut h = open(look, "security", "vault", vault_engine());
        h.get_by_label("OpenAI API key");
        evidence(&mut h, &format!("SETTINGS-597-after-{}", look.0));
        stills.extend(h.take_snapshot_results());
    }
    let mut h = open(LOOKS[0], "security", "vault", vault_engine());
    press(&mut h, "Choose file");
    let asked = h.state().requests.take_dialogs();
    assert!(
        matches!(asked.as_slice(), [(_, FileDialog::PickFile { .. })]),
        "{asked:?}"
    );
}

#[test]
fn vault_destinations_card_shows_saved_destinations() {
    let mut stills = SnapshotResults::new();
    for look in LOOKS {
        let mut h = open(look, "security", "vaultDest", vault_engine());
        h.get_by_label("Fake Team Key Vault");
        evidence(&mut h, &format!("SETTINGS-628-after-{}", look.0));
        stills.extend(h.take_snapshot_results());
    }
}

#[test]
fn env_import_card_scans_from_settings() {
    let mut stills = SnapshotResults::new();
    for look in LOOKS {
        let mut h = open(look, "security", "vaultEnv", vault_engine());
        press(&mut h, "Scan .env");
        h.get_by_label("FAKE_STRIPE_KEY");
        assert_eq!(
            h.state()
                .engine
                .calls_to("/api/vault/env/scan")
                .iter()
                .filter(|c| c.method == Method::Post)
                .count(),
            1
        );
        evidence(&mut h, &format!("SETTINGS-668-after-{}", look.0));
        stills.extend(h.take_snapshot_results());
    }
}

#[test]
fn security_cards_start_collapsed_and_read_nothing() {
    let mut h = harness(lucid_dark(), WIDE, vault_engine(), |a| {
        a.show_category("security");
    });
    h.run();
    for path in ["/api/vault/list", "/api/vault/destinations"] {
        assert!(h.state().engine.calls_to(path).is_empty(), "{path}");
    }
    audit(&h, "security collapsed");
}

/// What happens to the card between a call and its reply.
#[derive(Debug, Clone, Copy)]
enum Away {
    /// Its header is pressed shut.
    Collapsed,
    /// Settings is closed, and the reply lands while it is.
    Closed,
    /// Settings is closed and opened again before the reply lands.
    Reopened,
}

const AWAY: [Away; 3] = [Away::Collapsed, Away::Closed, Away::Reopened];

/// Puts the card away, answers the held calls and returns the toast titles raised. Settings is
/// left closed, or the card collapsed.
fn land_away(h: &mut Harness<'_, St>, away: Away, sec: &'static str) -> Vec<String> {
    h.state().requests.take_toasts();
    match away {
        Away::Collapsed => h.state_mut().area.toggle(sec),
        Away::Closed | Away::Reopened => h.state_mut().closed = true,
    }
    h.step();
    h.step();
    if matches!(away, Away::Reopened) {
        h.state_mut().closed = false;
        h.step();
        h.step();
    }
    h.state().engine.release();
    h.run();
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect()
}

fn type_into(h: &mut Harness<'_, St>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.get_by_label(label).type_text(text);
    h.run();
}

fn held(
    engine: FakeEngine,
    cat: &'static str,
    sec: &'static str,
    path: &str,
) -> Harness<'static, St> {
    let mut h = open(LOOKS[0], cat, sec, engine);
    h.state_mut().engine.hold(Method::Post, path);
    h
}

#[test]
fn a_backup_reply_opens_the_save_dialog_while_the_card_is_away() {
    for away in AWAY {
        let engine = vault_engine().post(
            "/api/vault/backup",
            r#"{"ok":true,"data":{"file":"{}","filename":"x.lucidvault","count":2}}"#,
        );
        let mut h = held(engine, "security", "vault", "/api/vault/backup");
        type_into(&mut h, "Backup passphrase", "fake pass phrase one");
        type_into(&mut h, "Confirm backup passphrase", "fake pass phrase one");
        press(&mut h, "Back up now");
        assert!(land_away(&mut h, away, "vault").is_empty(), "{away:?}");
        let asked = h.state().requests.take_dialogs();
        assert!(
            matches!(asked.as_slice(), [(_, FileDialog::SaveText { .. })]),
            "{away:?}: {asked:?}"
        );
        let ticket = asked[0].0;
        h.state()
            .requests
            .deliver_dialog(ticket, FileDialogResult::Cancelled);
        h.run();
        let toasts = h.state().requests.take_toasts();
        assert_eq!(toasts[0].title, "Backup not saved", "{away:?}");
    }
}

#[test]
fn a_chosen_file_dialog_survives_a_reopen() {
    let mut h = open(LOOKS[0], "security", "vault", vault_engine());
    press(&mut h, "Choose file");
    let ticket = h.state().requests.take_dialogs()[0].0;
    h.state_mut().closed = true;
    h.step();
    h.step();
    h.state_mut().closed = false;
    h.step();
    h.state().requests.deliver_dialog(
        ticket,
        FileDialogResult::Picked("/x/kept.lucidvault".into()),
    );
    h.run();
    h.get_by_label("kept.lucidvault");
}

#[test]
fn a_failed_rotation_is_told_while_the_card_is_away() {
    for away in AWAY {
        let engine = vault_engine().post("/api/vault/rotate", r#"{"ok":false,"error":"locked"}"#);
        let mut h = held(engine, "security", "vault", "/api/vault/rotate");
        h.get_all_by_role_and_label(Role::Button, "Rotate")
            .next()
            .expect("row button")
            .click_accesskit();
        h.run();
        type_into(&mut h, "Paste the new value", "fake-value");
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(
            land_away(&mut h, away, "vault"),
            ["Rotation failed"],
            "{away:?}"
        );
    }
}

#[test]
fn a_destination_refusal_is_told_while_the_card_is_away() {
    for away in AWAY {
        let engine = vault_engine().post(
            "/api/vault/destinations/remove",
            r#"{"ok":false,"error":"no"}"#,
        );
        let mut h = held(
            engine,
            "security",
            "vaultDest",
            "/api/vault/destinations/remove",
        );
        press(&mut h, "Remove this destination");
        press(&mut h, "Remove");
        assert_eq!(
            land_away(&mut h, away, "vaultDest"),
            ["Not removed"],
            "{away:?}"
        );
    }
}

#[test]
fn an_import_refusal_is_told_while_the_card_is_away() {
    for away in AWAY {
        let engine = vault_engine().post(
            "/api/vault/env/import",
            r#"{"ok":false,"error":"the vault is locked"}"#,
        );
        let mut h = held(engine, "security", "vaultEnv", "/api/vault/env/import");
        press(&mut h, "Scan .env");
        press(&mut h, "Import selected");
        assert_eq!(
            land_away(&mut h, away, "vaultEnv"),
            ["Import refused"],
            "{away:?}"
        );
    }
}

#[test]
fn expanding_the_vault_card_again_retries_a_failed_load() {
    let engine = FakeEngine::default().fail(Method::Get, "/api/vault/list", "starting");
    let mut h = open(LOOKS[0], "security", "vault", engine);
    h.state_mut().engine.routes.push((
        Method::Get,
        "/api/vault/list".into(),
        Ok(VAULT_LIST.into()),
    ));
    h.state_mut().area.toggle("vault");
    h.run();
    h.step();
    h.state_mut().area.toggle("vault");
    h.run();
    h.get_by_label("OpenAI API key");
}

/// The states of the Electron pictures (`*-before.png`, a 1440 by 900 window), for the pull
/// request's side by side.
#[test]
fn same_state_as_the_electron_pictures() {
    let size = Vec2::new(1440.0, 900.0);
    let shot = |engine: FakeEngine, cat: &'static str, sec: &'static str| {
        let mut h = harness(lucid_dark(), size, engine, |a| show_card(a, cat, sec));
        h.run();
        h.run();
        h
    };
    let ok = |d: Value| json!({ "ok": true, "data": d }).to_string();
    let f: Value = serde_json::from_str(LOCAL).expect("fixture");
    let empty = FakeEngine::default()
        .get(
            "/api/local-providers",
            &ok(json!({ "providers": [], "saved": true })),
        )
        .get("/api/vault/list", &ok(json!({ "entries": [] })))
        .get("/api/result-window", &ok(f["windows"][0]["input"].clone()))
        .get(
            "/api/model-endpoints",
            &ok(json!({ "endpoints": [], "rejects": [], "overflow": 0, "reviews": [] })),
        );
    let mut stills = SnapshotResults::new();
    let mut h = shot(empty, "models", "localProviders");
    evidence(&mut h, "SETTINGS-481-after-compare");
    stills.extend(h.take_snapshot_results());

    let rows: Vec<Value> = [
        ("GITHUB_TOKEN", "git-host", Some("github.com"), "gh01"),
        ("GITLAB_TOKEN", "git-host", Some("gitlab.com"), "gl02"),
        (
            "AZURE_DEVOPS_EXT_PAT",
            "git-host",
            Some("dev.azure.com"),
            "az03",
        ),
        ("APP_DEBUG_FLAG", "workspace", None, "0004"),
    ]
    .iter()
    .enumerate()
    .map(|(i, (name, slot, host, last4))| {
        json!({ "name": name, "line": i + 1, "slot": slot, "ref": name, "envName": name,
            "kind": "pat", "host": host, "last4": last4, "status": "new" })
    })
    .collect();
    let scan = ok(
        json!({ "workspace": "/home/dev/synced-app", "file": ".env", "exists": true,
        "isGit": true, "ignored": false, "committed": false, "tracked": false,
        "problems": [], "rows": rows }),
    );
    let engine = FakeEngine::default().post("/api/vault/env/scan", &scan);
    let mut h = shot(engine, "security", "vaultEnv");
    press(&mut h, "Scan .env");
    h.get_by_label("GITLAB_TOKEN");
    evidence(&mut h, "SETTINGS-668-after-compare");
    stills.extend(h.take_snapshot_results());
}
