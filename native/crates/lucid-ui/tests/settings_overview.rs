// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Overview card, "What's connected" (`secOverview`, `desktop/renderer/app.ts:7486-7560`).
//! Fixture replies follow the route handlers' `{ ok, data }` envelopes: `/api/workspace`
//! `desktop/dev.ts:5970`, `/api/auth` `desktop/dev.ts:6210`, `/api/asksage` `desktop/dev.ts:6365`,
//! `/api/local-providers` `desktop/dev.ts:3737`, `/api/mcp` `desktop/dev.ts:3397`, `/api/agents`
//! `desktop/dev.ts:3411`, `/api/voice-settings` `desktop/dev.ts:4221`, `/api/embeddings-config`
//! `desktop/dev.ts:6117`.

#[path = "settings_support.rs"]
mod support;

use egui::pos2;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::Method;
use lucid_ui_kit::theme::{lucid_dark, lucid_light};
use support::{
    FakeEngine, NARROW, SIZES, WIDE, audit, esc_returns_to_the_rail, evidence, fixture, harness,
    panel, real_click, scroll_and_click, shell_settings, shot, show_card, uncovered,
};

fn f(name: &str) -> String {
    fixture(&format!("overview/{name}"))
}

/// Every route answered with the "everything connected" fixtures.
fn full() -> FakeEngine {
    FakeEngine::default()
        .get("/api/workspace", &f("workspace.json"))
        .get("/api/auth", &f("auth-full.json"))
        .get("/api/asksage", &f("asksage.json"))
        .get("/api/local-providers", &f("local.json"))
        .get("/api/mcp", &f("mcp.json"))
        .get("/api/agents", &f("agents.json"))
        .get("/api/voice-settings", &f("voice.json"))
        .get("/api/embeddings-config", &f("embeddings.json"))
}

fn has(h: &egui_kittest::Harness<'_, support::St>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

#[test]
fn tiles_read_each_route_like_the_original() {
    let mut h = harness(lucid_dark(), WIDE, full(), |_| {});
    h.run();
    for l in [
        "Workspace: Open. Open its settings",
        "Providers: 3 connected. Open its settings",
        "AskSage gateway: Connected. Open its settings",
        "Local providers: 2 added. Open its settings",
        "MCP servers: 1/2 on. Open its settings",
        "Remote agents: 0/1 on. Open its settings",
        "Voice: Auto-speak on. Open its settings",
        "Credential vault: Protected. Open its settings",
        "Semantic search: On. Open its settings",
    ] {
        assert!(has(&h, l), "{l}");
    }
    for p in [
        "/api/workspace",
        "/api/auth",
        "/api/asksage",
        "/api/local-providers",
        "/api/mcp",
        "/api/agents",
        "/api/voice-settings",
        "/api/embeddings-config",
    ] {
        assert_eq!(h.state().engine.calls_to(p).len(), 1, "{p} fetched once");
    }
}

#[test]
fn empty_and_failed_routes() {
    // A failed call is `null` to the original's getData: auth and AskSage stay "Checking",
    // the workspace reads "No folder", local providers, MCP and agents read empty, embeddings Off.
    let e = FakeEngine::default()
        .fail(Method::Get, "/api/workspace", "down")
        .fail(Method::Get, "/api/auth", "down")
        .fail(Method::Get, "/api/asksage", "down")
        .fail(Method::Get, "/api/local-providers", "down")
        .get("/api/mcp", &f("empty-list.json"))
        .get("/api/agents", &f("empty-list.json"))
        .fail(Method::Get, "/api/voice-settings", "down")
        .fail(Method::Get, "/api/embeddings-config", "down");
    let mut h = harness(lucid_dark(), WIDE, e, |_| {});
    h.run();
    for l in [
        "Workspace: No folder. Open its settings",
        "Providers: Checking. Open its settings",
        "AskSage gateway: Checking. Open its settings",
        "Local providers: None. Open its settings",
        "MCP servers: None. Open its settings",
        "Remote agents: None. Open its settings",
        "Voice: Checking. Open its settings",
        "Credential vault: Checking. Open its settings",
        "Semantic search: Off. Open its settings",
    ] {
        assert!(has(&h, l), "{l}");
    }
}

#[test]
fn providers_vault_and_embeddings_variants() {
    let e = full()
        .get("/api/auth", &f("auth-empty.json"))
        .get("/api/embeddings-config", &f("embeddings-saved.json"));
    let mut h = harness(lucid_dark(), WIDE, e, |_| {});
    h.run();
    // ElevenLabs is excluded from the hub even with a key.
    assert!(has(&h, "Providers: Not connected. Open its settings"));
    assert!(has(&h, "Credential vault: Not reported. Open its settings"));
    assert!(has(
        &h,
        "Semantic search: Needs attention. Open its settings"
    ));

    let mut h = harness(
        lucid_dark(),
        WIDE,
        full().get("/api/auth", &f("auth-plain.json")),
        |_| {},
    );
    h.run();
    assert!(has(&h, "Credential vault: Plain file. Open its settings"));

    let mut h = harness(
        lucid_dark(),
        WIDE,
        full().get("/api/auth", &f("auth-unreadable.json")),
        |_| {},
    );
    h.run();
    assert!(has(&h, "Credential vault: Unavailable. Open its settings"));
}

#[test]
fn clicking_a_tile_opens_its_card() {
    let mut h = harness(lucid_dark(), WIDE, full(), |_| {});
    h.run();
    h.get_by_label("MCP servers: 1/2 on. Open its settings")
        .click();
    h.run();
    h.run();
    assert_eq!(h.state().area.category(), "connectors");
    assert!(h.state().area.is_open("mcp"));

    let mut h = harness(lucid_dark(), WIDE, full(), |_| {});
    h.run();
    h.get_by_label("Credential vault: Protected. Open its settings")
        .click();
    h.run();
    assert!(h.state().area.is_open("vault"));
}

fn snap(pal: &'static lucid_ui_kit::theme::Palette, theme: &str, w: &str) {
    let (size, setup): (_, fn(&mut lucid_ui::areas::settings::SettingsArea)) = if w == "narrow" {
        (NARROW, panel)
    } else {
        (WIDE, |_| {})
    };
    let mut h = harness(pal, size, full(), setup);
    h.run();
    evidence(
        &mut h,
        &format!("SETTINGS-229-overview-lucid-{theme}-{w}-after"),
    );
}

#[test]
fn evidence_dark_wide() {
    snap(lucid_dark(), "dark", "wide");
}

#[test]
fn evidence_dark_narrow() {
    snap(lucid_dark(), "dark", "narrow");
}

#[test]
fn evidence_light_wide() {
    snap(lucid_light(), "light", "wide");
}

#[test]
fn evidence_light_narrow() {
    snap(lucid_light(), "light", "narrow");
}

const DAMAGED: &str = r#"{"ok":true,"data":{"managed":true,"damaged":"/etc/lucid/managed.json","reason":"it is not valid JSON","ignoredVariablePath":"/tmp/mine.json"}}"#;

#[test]
fn policy_notes_say_damaged_ignored_and_unread() {
    let open = |palette, size, e: FakeEngine| {
        let mut h = harness(palette, size, e, |a| {
            if size == NARROW {
                panel(a);
            }
        });
        h.run();
        h
    };
    let mut h = open(lucid_dark(), NARROW, full().get("/api/managed", DAMAGED));
    for part in [
        "The company policy cannot be read:",
        "(it is not valid JSON). Until it is repaired",
        "(LUCID_MANAGED_CONFIG) is not used",
    ] {
        assert!(h.query_by_label_contains(part).is_some(), "{part}");
    }
    shot(&mut h, "policy-overview-dark-after");
    shot(
        &mut open(lucid_light(), NARROW, full().get("/api/managed", DAMAGED)),
        "policy-overview-light-after",
    );
    shot(
        &mut open(lucid_dark(), NARROW, full()),
        "policy-overview-dark-before",
    );
    shot(
        &mut open(lucid_light(), NARROW, full()),
        "policy-overview-light-before",
    );

    let h = open(lucid_dark(), WIDE, full());
    assert!(h.query_by_label_contains("policy").is_none());
    for e in [
        full().fail(Method::Get, "/api/managed", "down"),
        full().get("/api/managed", r#"{"ok":true,"data":null}"#),
    ] {
        let h = open(lucid_dark(), WIDE, e);
        h.get_by_label_contains("Whether a company policy applies could not be read.");
    }
}

/// The settings route: nothing of the first start is left to ask.
const ASKED_ALL: &str = r#"{"ok":true,"data":{"username":"Ada","email":"ada@example.test","role":"developer","govconCui":false,"attribution":{"decided":true,"managed":true,"orgName":"Acme","identity":"ada@example.test","source":"email"}}}"#;

fn policed() -> FakeEngine {
    full()
        // Without lockdown, so no consent dialog stands in front.
        .get(
            "/api/asksage",
            r#"{"ok":true,"data":{"configured":true,"only":false}}"#,
        )
        .get("/api/managed", DAMAGED)
        .get("/api/settings", ASKED_ALL)
        .post("/api/settings", ASKED_ALL)
}

/// The notes on Overview and Profile in the real window: visible, uncovered, the controls under
/// them take a real press, and Esc closes Settings back to its opener, window and side panel.
#[test]
fn ux_policy_notes_take_real_input_and_esc_returns() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            for side in [false, true] {
                let at = format!("{theme} {size:?} side panel {side}");
                let mut h = shell_settings(policed(), theme, size);
                if side {
                    let to_side = h.get_by_label("Show settings as a side panel").rect();
                    real_click(&mut h, to_side.center());
                    h.get_by_label("Show settings as a window");
                }
                uncovered(&h, "The company policy cannot be read:");
                uncovered(&h, "(LUCID_MANAGED_CONFIG) is not used");
                // A press under the notes reaches its tile.
                let over = h
                    .get_by_label_contains("The company policy cannot be read:")
                    .rect()
                    .center();
                let tile = "Semantic search: On. Open its settings";
                scroll_and_click(&mut h, over, tile);
                assert!(h.query_by_label(tile).is_none(), "{at}: the tile jumped");
                scroll_and_click(&mut h, over, "Workspace & profile");
                let below = pos2(over.x, over.y + 120.0);
                scroll_and_click(&mut h, below, "Profile");
                h.run_steps(8);
                scroll_and_click(&mut h, below, "Manager");
                h.get_by_label_contains("Until it is repaired");
                assert!(h.query_by_label_contains("Managed by").is_none(), "{at}");
                esc_returns_to_the_rail(&mut h);
            }
        }
    }
}

/// The layout audit of both cards with every note showing, at the four sizes and both layouts.
#[test]
fn ux_policy_notes_pass_the_layout_audit() {
    for (theme, palette) in [("dark", lucid_dark()), ("light", lucid_light())] {
        for size in SIZES.into_iter().chain([NARROW]) {
            for side in [false, true] {
                for (cat, sec) in [("overview", "overview"), ("workspace", "profile")] {
                    let mut h = harness(palette, size, policed(), |a| {
                        if side {
                            panel(a);
                        }
                        if sec == "profile" {
                            show_card(a, cat, sec);
                        }
                    });
                    h.run();
                    h.get_by_label_contains("The company policy cannot be read:");
                    audit(&h, &format!("{sec} {theme} {size:?} side panel {side}"));
                }
            }
        }
    }
}

/// Slow and failing engines: nothing is claimed while the answer is out, a failure is said.
#[test]
fn ux_policy_note_is_quiet_while_loading_and_says_a_failure() {
    let slow = full().silent(Method::Get, "/api/managed");
    let mut h = harness(lucid_dark(), WIDE, slow, |_| {});
    h.run_steps(8);
    assert!(h.query_by_label_contains("policy").is_none());
    h.get_by_label("MCP servers: 1/2 on. Open its settings");

    let failed = full().fail(Method::Get, "/api/managed", "HTTP 500");
    let mut h = harness(lucid_dark(), WIDE, failed, |_| {});
    h.run();
    h.get_by_label_contains("Whether a company policy applies could not be read.");
    h.get_by_label_contains("HTTP 500");
}
