// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The vault cards where Settings has them (Security & secrets), and the Personalization card that
//! opens by itself until a passphrase is set (`maybeOnboardPersonal`, `desktop/renderer/app.ts`).

#[path = "settings_support.rs"]
mod support;

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotResults};
use lucid_ui::areas::Method;
use lucid_ui_kit::theme::{lucid_dark, lucid_light};
use support::{
    FakeEngine, NARROW, St, WIDE, audit_card, evidence, fixture, harness, panel, show_card,
};

const LIST: &str = r#"{"ok":true,"data":{"status":{"state":"ok","custody":"keychain","entries":2},"entries":[
{"ref":"key:openai","label":"OpenAI API key","kind":"apikey","source":"typed","addedAt":1796000000000,"updatedAt":1797000000000,"last4":"WXYZ"},
{"ref":"git_pat_github.com","label":"A very long label for a GitHub personal access token that every repository on this machine uses when it pushes","kind":"pat","source":"agent-request","addedAt":1790000000000,"updatedAt":1798000000000,"last4":"9f3c"}
]}}"#;

fn vault() -> FakeEngine {
    FakeEngine::default().get("/api/vault/list", LIST)
}

fn personal(status: &str) -> Harness<'static, St> {
    let e = FakeEngine::default().get(
        "/api/personal",
        &fixture(&format!("workspace/{status}.json")),
    );
    let mut h = harness(lucid_dark(), WIDE, e, |a| a.show_category("workspace"));
    h.run();
    h
}

#[test]
fn the_vault_card_lists_when_open_and_fits_its_card() {
    let mut h = harness(lucid_dark(), WIDE, vault(), |a| {
        a.show_category("security");
    });
    h.run();
    assert!(h.query_by_label("OpenAI API key").is_none(), "closed");
    h.get_by_role_and_label(Role::Button, "Credential vault")
        .click();
    h.run();
    h.get_by_label("OpenAI API key");
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "Rotate").count(),
        2
    );
    audit_card(&h, "Credential vault", "vault card");
}

#[test]
fn every_vault_card_fits_the_side_panel() {
    for (sec, title) in [
        ("vault", "Credential vault"),
        ("vaultDest", "Vault destinations (Enterprise)"),
        ("vaultEnv", "Import from .env"),
    ] {
        let mut h = harness(lucid_dark(), NARROW, vault(), |a| {
            panel(a);
            show_card(a, "security", sec);
        });
        h.run();
        audit_card(&h, title, sec);
        for n in h.query_all_by_role(Role::Button) {
            let r = n.rect();
            // The row of categories scrolls sideways.
            assert!(r.top() < 100.0 || r.right() <= NARROW.x, "{sec}: {r:?}");
        }
    }
}

#[test]
fn personalization_opens_by_itself_until_a_passphrase_is_set() {
    let mut h = personal("personal_off");
    assert!(h.state().area.is_open("personal"));
    // Once put away it stays so.
    h.get_by_role_and_label(Role::Button, "Personalization")
        .click();
    h.run();
    h.run();
    assert!(!h.state().area.is_open("personal"));

    assert!(!personal("personal_locked").state().area.is_open("personal"));
    assert!(!personal("personal_null").state().area.is_open("personal"));

    let e = FakeEngine::default().fail(Method::Get, "/api/personal", "404");
    let mut h = harness(lucid_dark(), WIDE, e, |a| a.show_category("workspace"));
    h.run();
    assert!(!h.state().area.is_open("personal"), "the read failed");
}

/// Opened and put away before the status is read, the card stays closed.
#[test]
fn a_card_the_user_closed_does_not_open_by_itself() {
    let e = FakeEngine::default()
        .get("/api/personal", &fixture("workspace/personal_off.json"))
        .holding(Method::Get, "/api/personal");
    let mut h = harness(lucid_dark(), WIDE, e, |a| a.show_category("workspace"));
    h.run();
    for _ in 0..2 {
        h.get_by_role_and_label(Role::Button, "Personalization")
            .click();
        h.run();
    }
    assert!(!h.state().area.is_open("personal"));
    h.state().engine.release();
    h.run();
    h.run();
    assert!(!h.state().area.is_open("personal"));
}

#[test]
fn personalization_open_by_itself_stills() {
    let mut stills = SnapshotResults::new();
    for (palette, theme) in [(lucid_dark(), "dark"), (lucid_light(), "light")] {
        for (size, wide) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let e =
                FakeEngine::default().get("/api/personal", &fixture("workspace/personal_off.json"));
            let mut h = harness(palette, size, e, |a| {
                if size == NARROW {
                    panel(a);
                }
                a.show_category("workspace");
            });
            h.run();
            evidence(&mut h, &format!("APPB-410-after-lucid-{theme}-{wide}"));
            stills.extend(h.take_snapshot_results());
        }
    }
}
