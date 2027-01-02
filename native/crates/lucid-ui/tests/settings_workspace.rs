// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Workspace & profile category: the Workspace, Profile and Personalization cards, driven with
//! real input against fixture replies, plus evidence snapshots.
//!
//! Reply shapes (all wrapped `{ ok, data }`): `/api/workspace` and `/api/workspace/clone`
//! `desktop/dev.ts:5970`, `:6018` (`workspaceInfo()`); `/api/workspace/recent-remove` `:6014`;
//! `/api/settings` `:6049` (`settingsData()`, `:252`); `/api/personal*` `:7135-7152`
//! (`personalStatus()`, `desktop/personal.ts:57`); `/api/kb/list` `:6628`; `/api/kb/counts` `:6636`.
//! Goldens: `native/fixtures/lucid-ui/settings/workspace/gen.ts` (`isValidEmail`,
//! `personalStatTiles`).

#[path = "settings_support.rs"]
mod support;

mod double_press;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::chat::transcript::EMPTY_TITLE;
use lucid_ui::areas::settings::SettingsArea;
use lucid_ui::areas::{Method, ShellEvent};
use lucid_ui::shell::Shell;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use serde_json::Value;
use support::{FakeEngine, NARROW, St, WIDE, fixture, harness, panel, show_card};

fn fx(name: &str) -> String {
    fixture(&format!("workspace/{name}"))
}

/// Every route the three cards read, answered from fixtures.
fn engine() -> FakeEngine {
    FakeEngine::default()
        .get("/api/workspace", &fx("workspace.json"))
        .post("/api/workspace", &fx("workspace.json"))
        .post("/api/workspace/recent-remove", &fx("workspace.json"))
        .post("/api/workspace/clone", &fx("clone_ok.json"))
        .get("/api/vault/list", &fx("vault_list.json"))
        .post("/api/vault/put", &fx("vault_put.json"))
        .post("/api/vault/delete", &fx("vault_delete.json"))
        .get("/api/settings", &fx("settings.json"))
        .post("/api/settings", &fx("settings.json"))
        .get("/api/personal", &fx("personal_unlocked.json"))
        .get("/api/kb/list", &fx("kb_list.json"))
        .get("/api/kb/counts", &fx("kb_counts.json"))
        .post("/api/personal/enable", &fx("personal_locked.json"))
        .post("/api/personal/unlock", &fx("ok.json"))
        .post("/api/personal/scope", &fx("personal_cui.json"))
        .post("/api/personal/passphrase", &fx("ok.json"))
        .post("/api/personal/cui/destroy", &fx("ok.json"))
}

fn open(sec: &str, e: FakeEngine) -> Harness<'static, St> {
    let mut h = harness(lucid_dark(), WIDE, e, |a| show_card(a, "workspace", sec));
    h.run();
    h
}

fn toasts(h: &Harness<'_, St>) -> Vec<(String, String)> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| (t.title, t.desc))
        .collect()
}

fn body(h: &Harness<'_, St>, path: &str) -> Value {
    let c = h.state().engine.calls_to(path);
    let last = c
        .iter()
        .rev()
        .find(|c| c.method == Method::Post)
        .unwrap_or_else(|| panic!("no POST to {path}"));
    serde_json::from_str(last.body.as_deref().unwrap_or("null")).expect("json body")
}

fn field<'h>(h: &'h Harness<'_, St>, name: &'h str) -> egui_kittest::Node<'h> {
    h.query_by_role_and_label(Role::TextInput, name)
        .unwrap_or_else(|| h.get_by_role_and_label(Role::PasswordInput, name))
}

fn click(h: &mut Harness<'_, St>, label: &str) {
    fn last<'h>(h: &'h Harness<'_, St>, label: &'h str) -> egui_kittest::Node<'h> {
        h.get_all_by_role_and_label(Role::Button, label)
            .last()
            .unwrap_or_else(|| panic!("no button {label}"))
    }
    last(h, label).scroll_to_me();
    h.run();
    last(h, label).click();
    h.run();
}

/// Focuses a field and types into it.
fn typ(h: &mut Harness<'_, St>, name: &str, text: &str) {
    field(h, name).focus();
    h.run();
    field(h, name).type_text(text);
    h.run();
}

fn tree(h: &Harness<'_, St>) -> String {
    format!("{:?}", h.root())
}

fn golden() -> Value {
    serde_json::from_str(&fx("golden.json")).expect("golden")
}

// ---------------------------------------------------------------- Workspace

#[test]
fn workspace_shows_current_folder_and_opens_a_typed_path() {
    let site = r#"{"ok":true,"data":{"current":"/home/ada/projects/site","name":"site","isGit":true,"recent":[]}}"#;
    let mut h = open("workspace", engine().post("/api/workspace", site));
    assert!(h.query_all_by_label("lucid-app").count() >= 2);
    h.get_by_label("/home/ada/projects/lucid-app");
    typ(&mut h, "Folder path", "  /home/ada/projects/site ");
    h.run();
    click(&mut h, "Open");
    assert_eq!(
        body(&h, "/api/workspace")["path"],
        "/home/ada/projects/site"
    );
    let t = toasts(&h);
    assert_eq!(t[0].0, "Switching workspace…");
    assert_eq!(
        t[1],
        ("Workspace set".into(), "Agent now works in site.".into())
    );
}

#[test]
fn workspace_open_of_a_missing_folder_says_so() {
    // The engine answers ok with the folder it kept (workspace.json: lucid-app).
    let mut h = open("workspace", engine());
    typ(&mut h, "Folder path", "/home/ada/nope");
    h.run();
    click(&mut h, "Open");
    let t = toasts(&h);
    assert_eq!(
        t[1],
        (
            "Folder not found".into(),
            "/home/ada/nope does not exist. The workspace is unchanged.".into()
        )
    );
}

#[test]
fn workspace_open_with_an_empty_path_does_nothing() {
    let mut h = open("workspace", engine());
    click(&mut h, "Open");
    assert!(
        h.state()
            .engine
            .calls_to("/api/workspace")
            .iter()
            .all(|c| c.method == Method::Get)
    );
}

#[test]
fn workspace_clone_sends_the_inline_token_and_never_shows_it() {
    let mut h = open("workspace", engine());
    typ(&mut h, "Clone a git repo", "https://github.com/acme/demo");
    typ(&mut h, "Git access token", "ghp_TOPSECRET123");
    h.run();
    assert!(
        !tree(&h).contains("ghp_TOPSECRET123"),
        "the token is echoed"
    );
    click(&mut h, "Clone");
    let b = body(&h, "/api/workspace/clone");
    assert_eq!(b["url"], "https://github.com/acme/demo");
    assert_eq!(b["pat"], "ghp_TOPSECRET123");
    assert_eq!(b["patSaved"], true);
    let t = toasts(&h);
    assert_eq!(t[0].0, "Cloning…");
    assert_eq!(
        t[1],
        ("Cloned & opened".into(), "Agent now works in demo.".into())
    );
}

#[test]
fn workspace_clone_success_clears_the_typed_token() {
    let mut h = open("workspace", engine());
    typ(&mut h, "Clone a git repo", "https://github.com/acme/demo");
    typ(&mut h, "Git access token", "ghp_FIRST");
    click(&mut h, "Clone");
    // The next clone, to another host, goes without the first token.
    typ(&mut h, "Clone a git repo", "https://gitlab.com/acme/other");
    click(&mut h, "Clone");
    let calls = h.state().engine.calls_to("/api/workspace/clone");
    assert_eq!(calls.len(), 2);
    let second: Value = serde_json::from_str(calls[1].body.as_deref().unwrap_or("{}")).unwrap();
    assert_eq!(second["url"], "https://gitlab.com/acme/other");
    assert!(second.get("pat").is_none(), "{second}");
}

#[test]
fn workspace_clone_without_a_token_omits_it_and_shows_the_failure() {
    let e = engine().post("/api/workspace/clone", &fx("clone_fail.json"));
    let mut h = open("workspace", e);
    typ(&mut h, "Clone a git repo", "gitlab.com/acme/nope");
    h.run();
    click(&mut h, "Clone");
    assert!(body(&h, "/api/workspace/clone").get("pat").is_none());
    assert_eq!(
        toasts(&h)[1],
        ("Clone failed".into(), "fatal: repository not found".into())
    );
}

#[test]
fn workspace_recent_chip_opens_and_x_removes() {
    let mut h = open("workspace", engine());
    click(&mut h, "notes");
    assert_eq!(body(&h, "/api/workspace")["path"], "/home/ada/notes");
    click(&mut h, "Remove site from recents");
    assert_eq!(
        body(&h, "/api/workspace/recent-remove")["path"],
        "/home/ada/projects/site"
    );
}

// Vault routes: `desktop/vault_routes.ts:113` (list), `:117` (put), `:157` (delete).
#[test]
fn workspace_token_saves_to_the_vault_and_clones_with_it() {
    let mut h = open("workspace", engine());
    assert!(h.query_by_role_and_label(Role::Button, "Remove").is_none());
    click(&mut h, "Save");
    assert_eq!(toasts(&h)[0].0, "Enter a token");
    assert_eq!(h.state().engine.calls_to("/api/vault/put").len(), 0);
    typ(&mut h, "Git access token", "ghp_SAVED");
    click(&mut h, "Save");
    let b = body(&h, "/api/vault/put");
    assert_eq!(
        (b["ref"].as_str(), b["kind"].as_str(), b["value"].as_str()),
        (Some("git_pat"), Some("apikey"), Some("ghp_SAVED"))
    );
    assert_eq!(toasts(&h)[0].0, "Git token saved");
    assert_eq!(
        field(&h, "Git access token")
            .value()
            .unwrap_or_default()
            .len(),
        0
    );
    typ(&mut h, "Clone a git repo", "github.com/acme/private");
    click(&mut h, "Clone");
    assert_eq!(body(&h, "/api/workspace/clone")["pat"], "ghp_SAVED");
}

#[test]
fn workspace_token_save_failure_and_remove() {
    let e = engine()
        .get("/api/vault/list", &fx("vault_list_saved.json"))
        .fail(Method::Post, "/api/vault/put", "the secret was not stored");
    let mut h = open("workspace", e);
    h.get_by_label_contains("A token is saved in the OS-encrypted vault");
    typ(&mut h, "Git access token", "ghp_X");
    click(&mut h, "Save");
    assert_eq!(toasts(&h)[0].0, "Couldn't save token");
    click(&mut h, "Remove");
    assert_eq!(body(&h, "/api/vault/delete")["ref"], "git_pat");
    assert_eq!(toasts(&h)[0].0, "Git token removed");
}

// ---------------------------------------------------------------- Profile

#[test]
fn profile_email_check_matches_is_valid_email() {
    for case in golden()["emails"].as_array().expect("emails") {
        let (email, ok) = (case[0].as_str().expect("s"), case[1].as_bool().expect("b"));
        let e = engine().get("/api/settings", &fx("settings_ws.json"));
        let mut h = open("profile", e);
        typ(&mut h, "Email", email);
        h.run();
        click(&mut h, "Save");
        let t = toasts(&h);
        if ok {
            assert_eq!(
                body(&h, "/api/settings")["email"],
                email.trim(),
                "{email:?}"
            );
            assert_eq!(t[0].0, "Saved", "{email:?}");
        } else {
            assert!(
                h.state()
                    .engine
                    .calls_to("/api/settings")
                    .iter()
                    .all(|c| c.method == Method::Get),
                "{email:?}"
            );
            assert_eq!(t[0].0, "Check the email", "{email:?}");
        }
    }
}

#[test]
fn profile_save_refused_by_the_engine_says_not_saved() {
    let refused = r#"{"ok":false,"error":"Use your corporate email (@acme.com).","data":{"username":"Ada","email":"ada@acme.com"}}"#;
    let mut h = open("profile", engine().post("/api/settings", refused));
    click(&mut h, "Save");
    assert_eq!(
        toasts(&h)[0],
        (
            "Not saved".into(),
            "Use your corporate email (@acme.com).".into()
        )
    );
}

#[test]
fn profile_save_greets_with_the_attribution() {
    let mut h = open("profile", engine());
    assert_eq!(field(&h, "Name").value().as_deref(), Some("Ada"));
    click(&mut h, "Save");
    let b = body(&h, "/api/settings");
    assert_eq!(
        (b["username"].as_str(), b["email"].as_str()),
        (Some("Ada"), Some("ada@acme.com"))
    );
    assert_eq!(
        toasts(&h)[0],
        (
            "Saved".into(),
            "Hi, Ada. Attributed to ada@acme.com.".into()
        )
    );
}

#[test]
fn profile_shows_managed_policy_and_attribution() {
    let h = open("profile", engine());
    h.get_by_label("Managed by Acme - a corporate email is required (@acme.com).");
    h.get_by_label("Code activity is attributed to ada@acme.com.");
    let h = open(
        "profile",
        engine().get("/api/settings", &fx("settings_ws.json")),
    );
    assert!(h.query_by_label_contains("Managed by").is_none());
    h.get_by_label("Code activity is attributed to ada-mbp (this workstation - add an email above to attribute to you).");
}

#[test]
fn profile_role_pick_saves_and_toasts() {
    let mut h = open("profile", engine());
    click(&mut h, "Developer");
    assert!(
        h.state()
            .engine
            .calls_to("/api/settings")
            .iter()
            .all(|c| c.method == Method::Get),
        "same role saved"
    );
    click(&mut h, "Security engineer");
    assert_eq!(body(&h, "/api/settings")["role"], "security");
    assert_eq!(
        toasts(&h)[0],
        (
            "Security engineer view".into(),
            "Quarantine, findings, approvals, and the audit sink - always up front.".into()
        )
    );
}

// ---------------------------------------------------------------- Personalization

#[test]
fn personal_unavailable_when_the_engine_has_no_status() {
    let h = open(
        "personal",
        engine().get("/api/personal", &fx("personal_null.json")),
    );
    h.get_by_label("Personalization is unavailable - update the GUI server.");
    let h = open(
        "personal",
        engine().fail(Method::Get, "/api/personal", "404"),
    );
    h.get_by_label("Personalization is unavailable - update the GUI server.");
}

#[test]
fn personal_toggle_on_saves_and_toasts() {
    let mut h = open(
        "personal",
        engine().get("/api/personal", &fx("personal_off.json")),
    );
    h.get_by_label_contains("Nothing is learned, stored, or recalled");
    h.get_by_role_and_label(Role::CheckBox, "Learn about me to tailor responses")
        .click();
    h.run();
    assert_eq!(body(&h, "/api/personal/enable")["enabled"], true);
    assert_eq!(toasts(&h)[0].0, "Personalization on");
}

#[test]
fn personal_unlock_on_enter_clears_the_passphrase() {
    let e = engine()
        .get("/api/personal", &fx("personal_locked.json"))
        .post("/api/personal/unlock", &fx("bad_pass.json"));
    let mut h = open("personal", e);
    typ(&mut h, "Passphrase", "hunter22hunter");
    assert!(
        !tree(&h).contains("hunter22hunter"),
        "the passphrase is echoed"
    );
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(
        body(&h, "/api/personal/unlock")["passphrase"],
        "hunter22hunter"
    );
    assert_eq!(
        toasts(&h)[0],
        ("Couldn't unlock".into(), "Wrong passphrase.".into())
    );
    assert_eq!(
        field(&h, "Passphrase")
            .value()
            .as_deref()
            .unwrap_or("")
            .len(),
        0
    );
}

#[test]
fn personal_tiles_match_personal_stat_tiles() {
    for (status, key) in [
        ("personal_unlocked.json", "tiles_unlocked"),
        ("personal_cui.json", "tiles_cui"),
    ] {
        let h = open("personal", engine().get("/api/personal", &fx(status)));
        for t in golden()[key].as_array().expect("tiles") {
            for part in [&t[0], &t[1], &t[2]].into_iter().filter_map(Value::as_str) {
                assert!(h.query_all_by_label(part).next().is_some(), "{key}: {part}");
            }
        }
        h.get_by_label("Security pack   3 graphs · select · edit · upload");
    }
}

#[test]
fn personal_scope_switch_asks_first() {
    let mut h = open("personal", engine());
    click(&mut h, "Work");
    assert_eq!(h.state().engine.calls_to("/api/personal/scope").len(), 0);
    h.get_by_label_contains("Switch to Work?");
    click(&mut h, "Cancel");
    assert!(h.query_by_label_contains("Switch to Work?").is_none());
    click(&mut h, "CUI");
    click(&mut h, "Switch to CUI");
    assert_eq!(body(&h, "/api/personal/scope")["scope"], "cui");
}

#[test]
fn personal_typed_cui_passphrase_is_cleared_by_a_compartment_switch() {
    let cui_locked =
        fx("personal_cui.json").replace(r#""cuiUnlocked":true"#, r#""cuiUnlocked":false"#);
    assert!(cui_locked.contains(r#""cuiUnlocked":false"#));
    let e = engine()
        .get("/api/personal", &cui_locked)
        .post("/api/personal/scope", &cui_locked);
    let mut h = open("personal", e);
    typ(&mut h, "CUI passphrase", "cui-secret-1");
    click(&mut h, "Work");
    click(&mut h, "Switch");
    assert_eq!(body(&h, "/api/personal/scope")["scope"], "work");
    // Back on CUI (the fixture still answers cui): the field asks again.
    assert_eq!(
        field(&h, "CUI passphrase")
            .value()
            .as_deref()
            .unwrap_or("")
            .len(),
        0
    );
}

#[test]
fn personal_passphrase_change_checks_the_confirmation() {
    let mut h = open("personal", engine());
    h.get_by_label("Change passphrase").click();
    h.run();
    typ(&mut h, "Current passphrase", "old-pass-1");
    typ(&mut h, "New passphrase", "new-pass-1");
    typ(&mut h, "Confirm new passphrase", "new-pass-2");
    h.run();
    click(&mut h, "Change");
    assert_eq!(
        h.state().engine.calls_to("/api/personal/passphrase").len(),
        0
    );
    assert_eq!(toasts(&h)[0].0, "The new passphrases don't match");
}

#[test]
fn personal_passphrase_change_sends_when_matching() {
    let mut h = open("personal", engine());
    h.get_by_label("Change passphrase").click();
    h.run();
    typ(&mut h, "Current passphrase", "old-pass-1");
    typ(&mut h, "New passphrase", "new-pass-1");
    typ(&mut h, "Confirm new passphrase", "new-pass-1");
    h.run();
    click(&mut h, "Change");
    let b = body(&h, "/api/personal/passphrase");
    assert_eq!(
        (
            b["which"].as_str(),
            b["current"].as_str(),
            b["next"].as_str()
        ),
        (Some("main"), Some("old-pass-1"), Some("new-pass-1"))
    );
    assert_eq!(toasts(&h)[0].0, "Passphrase changed");
}

#[test]
fn personal_cui_destroy_asks_then_destroys() {
    let mut h = open(
        "personal",
        engine().get("/api/personal", &fx("personal_cui.json")),
    );
    click(&mut h, "Destroy CUI records");
    assert_eq!(
        h.state().engine.calls_to("/api/personal/cui/destroy").len(),
        0
    );
    h.get_by_label_contains("Destroy CUI records?");
    let yes = h
        .get_all_by_role_and_label(Role::Button, "Destroy CUI records")
        .last()
        .expect("confirm");
    yes.click();
    h.run();
    assert_eq!(
        h.state().engine.calls_to("/api/personal/cui/destroy").len(),
        1
    );
    assert_eq!(toasts(&h)[0].0, "Nothing to destroy");
}

// ---------------------------------------------------------------- Evidence

fn ev(sec: &str, title: &str, p: &'static Palette, size: Vec2, name: &str) {
    let narrow = size == NARROW;
    let setup = |a: &mut SettingsArea| {
        if narrow {
            panel(a);
        }
        a.open_to(sec);
    };
    let mut h = harness(p, size, engine(), setup);
    for _ in 0..4 {
        h.run();
    }
    support::evidence_card(&mut h, title, name);
}

macro_rules! evidence {
    ($($f:ident: $sec:literal, $title:literal, $p:ident, $size:ident, $name:literal;)*) => {$(
        #[test]
        fn $f() {
            ev($sec, $title, $p(), $size, $name);
        }
    )*};
}

evidence! {
    ev_workspace_dark_wide: "workspace", "Workspace", lucid_dark, WIDE, "SETTINGS-242-workspace-lucid-dark-wide-after";
    ev_workspace_light_wide: "workspace", "Workspace", lucid_light, WIDE, "SETTINGS-242-workspace-lucid-light-wide-after";
    ev_workspace_dark_narrow: "workspace", "Workspace", lucid_dark, NARROW, "SETTINGS-242-workspace-lucid-dark-narrow-after";
    ev_workspace_light_narrow: "workspace", "Workspace", lucid_light, NARROW, "SETTINGS-242-workspace-lucid-light-narrow-after";
    ev_profile_dark_wide: "profile", "Profile", lucid_dark, WIDE, "SETTINGS-247-profile-lucid-dark-wide-after";
    ev_profile_light_wide: "profile", "Profile", lucid_light, WIDE, "SETTINGS-247-profile-lucid-light-wide-after";
    ev_profile_dark_narrow: "profile", "Profile", lucid_dark, NARROW, "SETTINGS-247-profile-lucid-dark-narrow-after";
    ev_profile_light_narrow: "profile", "Profile", lucid_light, NARROW, "SETTINGS-247-profile-lucid-light-narrow-after";
    ev_personal_dark_wide: "personal", "Personalization", lucid_dark, WIDE, "SETTINGS-253-personal-lucid-dark-wide-after";
    ev_personal_light_wide: "personal", "Personalization", lucid_light, WIDE, "SETTINGS-253-personal-lucid-light-wide-after";
    ev_personal_dark_narrow: "personal", "Personalization", lucid_dark, NARROW, "SETTINGS-253-personal-lucid-dark-narrow-after";
    ev_personal_light_narrow: "personal", "Personalization", lucid_light, NARROW, "SETTINGS-253-personal-lucid-light-narrow-after";
}

// ---------------------------------------------------------------- Review follow-ups

#[test]
fn workspace_remove_with_nothing_deleted_still_clears() {
    // `vault_routes.ts:162`: `{ ok, data: { deleted: false } }` is a success with nothing there.
    let e = engine()
        .get("/api/vault/list", &fx("vault_list_saved.json"))
        .post("/api/vault/delete", &fx("vault_delete_none.json"));
    let mut h = open("workspace", e);
    click(&mut h, "Remove");
    assert_eq!(toasts(&h)[0].0, "Git token removed");
}

#[test]
fn workspace_debug_never_prints_the_token() {
    let mut h = open("workspace", engine());
    typ(&mut h, "Git access token", "ghp_DEBUGLEAK");
    assert!(!format!("{:?}", h.state().area).contains("ghp_DEBUGLEAK"));
}

#[test]
fn personal_debug_never_prints_a_passphrase() {
    let mut h = open(
        "personal",
        engine().get("/api/personal", &fx("personal_locked.json")),
    );
    typ(&mut h, "Passphrase", "pp_DEBUGLEAK");
    assert!(!format!("{:?}", h.state().area).contains("pp_DEBUGLEAK"));
}

#[test]
fn workspace_recent_chip_tip_is_its_path() {
    let mut h = open("workspace", engine());
    h.get_by_role_and_label(Role::Button, "notes").hover();
    for _ in 0..3 {
        h.run();
    }
    assert!(h.query_by_label("/home/ada/notes").is_some());
}

#[test]
fn personal_tiles_show_dashes_until_page_counts_land() {
    let e = engine().fail(Method::Get, "/api/kb/counts", "down");
    let h = open("personal", e);
    h.get_by_label("Security pack");
    assert!(h.query_by_label("340").is_none());
    assert!(h.query_by_label("12").is_none());
    assert!(h.query_all_by_label("-").count() >= 3);
}

#[test]
fn personal_cui_passphrase_change_sends_cui() {
    let mut h = open(
        "personal",
        engine().get("/api/personal", &fx("personal_cui.json")),
    );
    h.get_by_label("Change CUI passphrase").scroll_to_me();
    h.run();
    h.get_by_label("Change CUI passphrase").click();
    h.run();
    typ(&mut h, "Current CUI passphrase", "old-cui-1");
    typ(&mut h, "New CUI passphrase", "new-cui-1");
    typ(&mut h, "Confirm new CUI passphrase", "new-cui-1");
    h.get_all_by_role_and_label(Role::Button, "Change")
        .last()
        .expect("cui change")
        .scroll_to_me();
    h.run();
    h.get_all_by_role_and_label(Role::Button, "Change")
        .last()
        .expect("cui change")
        .click();
    h.run();
    let b = body(&h, "/api/personal/passphrase");
    assert_eq!(
        (b["which"].as_str(), b["next"].as_str()),
        (Some("cui"), Some("new-cui-1"))
    );
    assert_eq!(toasts(&h)[0].0, "CUI passphrase changed");
}

#[test]
fn personal_transport_error_names_the_action_and_skips_refresh() {
    let e = engine().fail(Method::Post, "/api/personal/passphrase", "engine down");
    let mut h = open("personal", e);
    h.get_by_label("Change passphrase").click();
    h.run();
    typ(&mut h, "Current passphrase", "old-pass-1");
    typ(&mut h, "New passphrase", "new-pass-1");
    typ(&mut h, "Confirm new passphrase", "new-pass-1");
    let gets = h.state().engine.calls_to("/api/personal").len();
    click(&mut h, "Change");
    assert_eq!(
        toasts(&h)[0],
        ("Couldn't change the passphrase".into(), "Try again.".into())
    );
    assert_eq!(h.state().engine.calls_to("/api/personal").len(), gets);
}

#[test]
fn profile_says_when_the_engine_refuses_the_save() {
    let e = engine().post(
        "/api/settings",
        r#"{"ok":false,"error":"Use your corporate email (@acme.com).","data":{}}"#,
    );
    let mut h = open("profile", e);
    click(&mut h, "Save");
    assert_eq!(
        toasts(&h),
        [(
            "Not saved".to_owned(),
            "Use your corporate email (@acme.com).".to_owned()
        )]
    );
}

// ---------------------------------------------------------------- Placeholders and passphrase forms

fn hint(h: &Harness<'_, St>, name: &str) -> String {
    field(h, name)
        .accesskit_node()
        .placeholder()
        .unwrap_or_default()
        .to_owned()
}

/// `app.ts:13788`, `:13793`, `:13798`.
#[test]
fn workspace_fields_show_their_placeholders() {
    let h = open("workspace", engine());
    assert_eq!(hint(&h, "Folder path"), "e.g. ~/projects/my-app");
    assert_eq!(
        hint(&h, "Clone a git repo"),
        "e.g. https://github.com/… or gitlab.com/…"
    );
    assert_eq!(hint(&h, "Git access token"), "For private repo clones");
}

/// Opens a collapsed header (not a button to accessibility).
fn expand(h: &mut Harness<'_, St>, title: &str) {
    h.get_by_label(title).scroll_to_me();
    h.run();
    h.get_by_label(title).click();
    h.run();
}

/// Enabled, no store yet.
fn unconfigured() -> FakeEngine {
    let st = fx("personal_off.json").replace(r#""enabled":false"#, r#""enabled":true"#);
    assert!(
        st.contains(r#""enabled":true"#),
        "personal_off.json changed shape"
    );
    engine()
        .get("/api/personal", &st)
        .post("/api/personal/setup", &fx("ok.json"))
}

/// `app.ts:7983-7986`, `:20828-20836`, `enter_submit.ts:24-27`.
#[test]
fn personal_create_store_hints_the_minimum_and_submits_by_button_or_enter() {
    for enter in [false, true] {
        let mut h = open("personal", unconfigured());
        h.get_by_label_contains("cannot be recovered if lost");
        assert_eq!(hint(&h, "New passphrase"), "New passphrase (min 8 chars)");
        typ(&mut h, "New passphrase", "first-pass-1");
        assert!(
            !tree(&h).contains("first-pass-1"),
            "the passphrase is echoed"
        );
        if enter {
            h.key_press(egui::Key::Enter);
            h.run();
        } else {
            click(&mut h, "Create");
        }
        assert_eq!(
            body(&h, "/api/personal/setup")["passphrase"],
            "first-pass-1"
        );
        assert_eq!(toasts(&h)[0].0, "Store created");
    }
}

/// `app.ts:7989`, `:8018-8021`.
#[test]
fn personal_unlock_and_change_fields_show_their_hints() {
    let locked = open(
        "personal",
        engine().get("/api/personal", &fx("personal_locked.json")),
    );
    assert_eq!(hint(&locked, "Passphrase"), "Passphrase");

    let mut h = open("personal", engine());
    expand(&mut h, "Change passphrase");
    assert_eq!(hint(&h, "Current passphrase"), "Current passphrase");
    assert_eq!(hint(&h, "New passphrase"), "New passphrase (min 8 chars)");
    assert_eq!(hint(&h, "Confirm new passphrase"), "Confirm new passphrase");

    let mut h = open(
        "personal",
        engine().get("/api/personal", &fx("personal_cui.json")),
    );
    expand(&mut h, "Change CUI passphrase");
    assert_eq!(hint(&h, "Current CUI passphrase"), "Current CUI passphrase");
    assert_eq!(
        hint(&h, "New CUI passphrase"),
        "New CUI passphrase (min 8 chars)"
    );
    assert_eq!(
        hint(&h, "Confirm new CUI passphrase"),
        "Confirm new CUI passphrase"
    );
}

/// `app.ts:20844-20856`: only a change that worked rebuilds the form.
#[test]
fn personal_passphrase_change_keeps_the_entries_until_it_works() {
    for (reply, kept) in [("bad_pass.json", true), ("ok.json", false)] {
        let e = engine().post("/api/personal/passphrase", &fx(reply));
        let mut h = open("personal", e);
        expand(&mut h, "Change passphrase");
        typ(&mut h, "Current passphrase", "old-pass-1");
        typ(&mut h, "New passphrase", "new-pass-1");
        typ(&mut h, "Confirm new passphrase", "new-pass-1");
        click(&mut h, "Change");
        assert_eq!(body(&h, "/api/personal/passphrase")["next"], "new-pass-1");
        for name in [
            "Current passphrase",
            "New passphrase",
            "Confirm new passphrase",
        ] {
            let typed = field(&h, name).value().unwrap_or_default();
            assert_eq!(!typed.is_empty(), kept, "{reply}: {name}");
        }
    }
}

/// `secCui` (`app.ts:8049-8071`): create, unlock and lock of the isolated store.
#[test]
fn personal_cui_store_creates_unlocks_and_locks() {
    let on_cui = fx("personal_cui.json");
    let locked = on_cui.replace(r#""cuiUnlocked":true"#, r#""cuiUnlocked":false"#);
    let none = locked.replace(r#""cuiConfigured":true"#, r#""cuiConfigured":false"#);
    assert!(none.contains(r#""cuiConfigured":false,"cuiUnlocked":false"#));
    for (status, field_name, placeholder, button, path, pass, toast) in [
        (
            &none,
            "New CUI passphrase",
            "New CUI passphrase (min 8)",
            "Create CUI store",
            "/api/personal/cui/setup",
            "cui-new-pass",
            "CUI store created",
        ),
        (
            &locked,
            "CUI passphrase",
            "CUI passphrase",
            "Unlock CUI",
            "/api/personal/cui/unlock",
            "cui-old-pass",
            "CUI unlocked",
        ),
    ] {
        let e = engine()
            .get("/api/personal", status)
            .post(path, &fx("ok.json"));
        let mut h = open("personal", e);
        assert_eq!(hint(&h, field_name), placeholder);
        typ(&mut h, field_name, pass);
        click(&mut h, button);
        assert_eq!(body(&h, path)["passphrase"], pass);
        assert_eq!(toasts(&h)[0].0, toast);
    }

    let e = engine()
        .get("/api/personal", &on_cui)
        .post("/api/personal/cui/lock", &fx("ok.json"));
    let mut h = open("personal", e);
    click(&mut h, "Lock CUI");
    assert_eq!(h.state().engine.calls_to("/api/personal/cui/lock").len(), 1);
    assert_eq!(toasts(&h)[0].0, "CUI locked");
}

/// One still per theme and width of a card holding empty form fields. `open_header` expands a
/// collapsed form; `bottom` is the lowest field of a tall card, scrolled into view after the card
/// is audited (scrolled-off controls keep accessibility boxes the audit would count).
fn form_stills(
    shot: &str,
    sec: &str,
    title: &str,
    engine: &dyn Fn() -> FakeEngine,
    open_header: Option<&str>,
    bottom: Option<&str>,
) {
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    let mut results = SnapshotResults::new();
    for (theme, p) in [("lucid-dark", lucid_dark()), ("lucid-light", lucid_light())] {
        for (tag, size) in [("wide", WIDE), ("narrow", NARROW)] {
            let mut h = harness(p, size, engine(), |a| {
                if tag == "narrow" {
                    panel(a);
                }
                a.open_to(sec);
            });
            for _ in 0..4 {
                h.run();
            }
            if let Some(header) = open_header {
                // Not a pointer click: that needs the header on screen, and leaves a cursor.
                h.get_by_label(header).click_accesskit();
                for _ in 0..4 {
                    h.run();
                }
            }
            let name = format!("{shot}-after-{theme}-{tag}");
            support::audit_card(&h, title, &name);
            if let Some(field_name) = bottom {
                field(&h, field_name).scroll_to_me();
                for _ in 0..4 {
                    h.run();
                }
            }
            h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
            results.extend_harness(&mut h);
        }
    }
}

#[test]
fn ev_workspace_placeholders() {
    form_stills(
        "WORKSPACE-372",
        "workspace",
        "Workspace",
        &engine,
        None,
        None,
    );
}

#[test]
fn ev_personal_create() {
    form_stills(
        "KNOWLEDGE-132",
        "personal",
        "Personalization",
        &unconfigured,
        None,
        None,
    );
}

#[test]
fn ev_personal_unlock() {
    let locked = || engine().get("/api/personal", &fx("personal_locked.json"));
    form_stills(
        "KNOWLEDGE-132-unlock",
        "personal",
        "Personalization",
        &locked,
        None,
        None,
    );
}

#[test]
fn ev_personal_change() {
    form_stills(
        "KNOWLEDGE-147",
        "personal",
        "Personalization",
        &engine,
        Some("Change passphrase"),
        Some("Confirm new passphrase"),
    );
}

#[test]
fn ev_cui_create() {
    let none = || {
        let st = fx("personal_cui.json")
            .replace(r#""cuiUnlocked":true"#, r#""cuiUnlocked":false"#)
            .replace(r#""cuiConfigured":true"#, r#""cuiConfigured":false"#);
        engine().get("/api/personal", &st)
    };
    form_stills(
        "KNOWLEDGE-151",
        "personal",
        "Personalization",
        &none,
        None,
        Some("New CUI passphrase"),
    );
}

#[test]
fn ev_cui_unlock() {
    let locked = || {
        let st = fx("personal_cui.json").replace(r#""cuiUnlocked":true"#, r#""cuiUnlocked":false"#);
        engine().get("/api/personal", &st)
    };
    form_stills(
        "KNOWLEDGE-152",
        "personal",
        "Personalization",
        &locked,
        None,
        Some("CUI passphrase"),
    );
}

#[test]
fn ev_cui_change() {
    let unlocked = || engine().get("/api/personal", &fx("personal_cui.json"));
    form_stills(
        "KNOWLEDGE-152-change",
        "personal",
        "Personalization",
        &unlocked,
        Some("Change CUI passphrase"),
        Some("Confirm new CUI passphrase"),
    );
}

// ---------------------------------------------------------------- Workspace switching

#[test]
fn workspace_switch_shows_a_spinner_until_the_engine_answers() {
    let mut h = open("workspace", engine().silent(Method::Post, "/api/workspace"));
    assert!(h.query_by_label("switching…").is_none());
    h.get_by_role_and_label(Role::Button, "notes").click();
    // The spinner repaints for as long as it shows, so single steps.
    h.step();
    h.step();
    h.get_by_label("switching…");
    assert_eq!(h.state().requests.take_events(), Vec::<ShellEvent>::new());
}

#[test]
fn workspace_switch_and_clone_tell_every_area() {
    let site = r#"{"ok":true,"data":{"current":"/home/ada/projects/site","name":"site","isGit":true,"recent":[]}}"#;
    let mut h = open("workspace", engine().post("/api/workspace", site));
    click(&mut h, "site");
    assert_eq!(
        h.state().requests.take_events(),
        [ShellEvent::WorkspaceOpened(
            "/home/ada/projects/site".into()
        )]
    );
    typ(&mut h, "Clone a git repo", "https://github.com/acme/demo");
    click(&mut h, "Clone");
    assert_eq!(h.state().requests.take_events().len(), 1);
}

#[test]
fn workspace_fields_say_what_to_type() {
    let h = open("workspace", engine());
    for (name, hint) in [
        ("Folder path", "e.g. ~/projects/my-app"),
        (
            "Clone a git repo",
            "e.g. https://github.com/… or gitlab.com/…",
        ),
        ("Git access token", "For private repo clones"),
    ] {
        assert_eq!(field(&h, name).accesskit_node().placeholder(), Some(hint));
    }
}

#[test]
fn workspace_clone_failure_shows_the_engines_hint() {
    let fail = r#"{"ok":false,"data":{"cloned":false,"error":"Authentication failed. This looks like a private repo. Paste a personal access token in the form (GitHub: repo · GitLab: read_repository · Azure DevOps: Code read), or clone via the agent (which uses your saved git credentials). fatal: could not read Username"}}"#;
    let mut h = open("workspace", engine().post("/api/workspace/clone", fail));
    typ(
        &mut h,
        "Clone a git repo",
        "https://github.com/acme/private",
    );
    click(&mut h, "Clone");
    let (title, desc) = toasts(&h).remove(1);
    assert_eq!(title, "Clone failed");
    assert!(
        desc.contains("GitHub: repo · GitLab: read_repository · Azure DevOps: Code read"),
        "{desc}"
    );
    assert_eq!(h.state().requests.take_events(), Vec::<ShellEvent>::new());
}

/// The whole app: a message in the thread, then a switch from Settings. The thread starts over.
#[test]
fn switching_the_workspace_reseeds_the_chat() {
    let site = r#"{"ok":true,"data":{"current":"/home/ada/projects/site","name":"site","isGit":true,"recent":[]}}"#;
    let shell = Shell::new(Box::new(engine().post("/api/workspace", site)));
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    let prompt = h.get_by_role(Role::MultilineTextInput);
    prompt.focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput)
        .type_text("remember the old folder");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.query_by_label(EMPTY_TITLE).is_none(), "no turn was sent");

    // Toasts animate, so fixed steps from here.
    for label in [
        "Settings",
        "Workspace & profile",
        "Workspace",
        "site",
        "Close Settings",
    ] {
        let node = h.get_all_by_role_and_label(Role::Button, label).last();
        node.unwrap_or_else(|| panic!("no button {label}")).click();
        h.run_steps(8);
    }
    h.get_by_label(EMPTY_TITLE);
}

/// The card with a saved token, recent folders and their icons.
#[test]
fn workspace_card_stills() {
    let mut results = egui_kittest::SnapshotResults::new();
    for (p, theme) in [(lucid_dark(), "lucid-dark"), (lucid_light(), "lucid-light")] {
        for (size, width) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let e = engine().get("/api/vault/list", &fx("vault_list_saved.json"));
            let mut h = harness(p, size, e, |a| {
                if width == "narrow" {
                    panel(a);
                }
                a.open_to("workspace");
            });
            h.run();
            support::evidence_card(
                &mut h,
                "Workspace",
                &format!("WORKSPACE-371-after-{theme}-{width}"),
            );
            results.extend(h.take_snapshot_results());
        }
    }
}

/// The recent folders close up when one is removed.
#[test]
fn a_second_press_takes_no_second_recent_folder() {
    let mut h = open("workspace", engine());
    double_press::one_each(&mut h, "Remove site from recents", |h| {
        h.state()
            .engine
            .calls_to("/api/workspace/recent-remove")
            .len()
    });
}

#[test]
fn profile_keeps_the_damaged_note_and_drops_managed_by() {
    let managed =
        r#"{"ok":true,"data":{"damaged":"/etc/lucid/managed.json","reason":"it is over 1 MB"}}"#;
    let settings = r#"{"ok":true,"data":{"username":"Ada","email":"","attribution":{"managed":true,"orgName":"Acme","identity":"box","source":"workstation"}}}"#;
    let h = open("profile", engine().get("/api/settings", settings));
    h.get_by_label_contains("Managed by");
    let e = engine()
        .get("/api/settings", settings)
        .get("/api/managed", managed);
    let h = open("profile", e);
    h.get_by_label_contains("(it is over 1 MB). Until it is repaired");
    assert!(h.query_by_label_contains("Managed by").is_none());
}
