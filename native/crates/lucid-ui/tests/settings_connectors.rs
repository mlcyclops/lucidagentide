// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Settings > Connectors: Quick connect (`mcpQuick`), MCP connectors (`mcp`) and Remote agents
//! (`agents`), driven with real input against fixture replies written from the route handlers:
//! `/api/mcp` (+ `/remove`, `/toggle`) at `desktop/dev.ts:3397-3407`, `/api/agents` (+ `/remove`,
//! `/toggle`) at `desktop/dev.ts:3411-3423`, `/api/managed` at `desktop/dev.ts:6077-6085`. The
//! catalog golden values come from `native/fixtures/lucid-ui/settings/connectors/gen.ts`.

#[path = "settings_support.rs"]
mod support;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::Method;
use lucid_ui::areas::settings::SettingsArea;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::Value;
use support::{
    FakeEngine, NARROW, St, WIDE, evidence, evidence_card, fixture, harness, panel, show_card,
};

fn connectors(f: &str) -> String {
    fixture(&format!("connectors/{f}"))
}

/// The engine every test starts from: an org list (short), two servers, two agents.
fn engine(managed: &str, mcp: &str, agents: &str) -> FakeEngine {
    FakeEngine::default()
        .get("/api/managed", &connectors(managed))
        .get("/api/mcp", &connectors(mcp))
        .get("/api/agents", &connectors(agents))
        .post("/api/mcp", &connectors("mcp-add.json"))
        .post("/api/mcp/toggle", &connectors("ok.json"))
        .post("/api/mcp/remove", &connectors("ok.json"))
        .post("/api/agents", &connectors("agents-add.json"))
        .post("/api/agents/toggle", &connectors("ok.json"))
        .post("/api/agents/remove", &connectors("ok.json"))
}

fn open(sec: &'static str) -> impl FnOnce(&mut SettingsArea) {
    move |a| show_card(a, "connectors", sec)
}

fn run(h: &mut Harness<'_, St>) {
    for _ in 0..3 {
        h.run();
    }
}

fn toasts(h: &Harness<'_, St>) -> Vec<ToastOpts> {
    h.state().requests.take_toasts()
}

fn body(h: &Harness<'_, St>, path: &str) -> Vec<Value> {
    h.state()
        .engine
        .calls_to(path)
        .iter()
        .filter(|c| c.method == Method::Post)
        .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).unwrap_or_default())
        .collect()
}

fn shows(h: &Harness<'_, St>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

// Quick connect

#[test]
fn quick_connect_shows_the_community_catalog_and_filters_by_chip() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-none.json", "empty.json", "empty.json"),
        open("mcpQuick"),
    );
    run(&mut h);
    assert!(shows(
        &h,
        "Community catalog: official vendor endpoints only"
    ));
    assert!(shows(&h, "AWS Knowledge"));
    assert!(shows(&h, "Official docs"));
    assert!(shows(
        &h,
        "Connecting adds the server to MCP connectors below"
    ));
    h.get_by_role_and_label(Role::Button, "Payments").click();
    run(&mut h);
    assert!(!shows(&h, "AWS Knowledge"), "other categories hide");
    assert_eq!(
        h.query_all_by_label("Payments").count(),
        4,
        "chip plus three tiles"
    );
}

#[test]
fn quick_connect_without_the_org_list_says_why_connect_is_off() {
    let e = engine("managed-org.json", "empty.json", "empty.json").fail(
        Method::Get,
        "/api/managed",
        "offline",
    );
    let mut h = harness(lucid_dark(), WIDE, e, open("mcpQuick"));
    run(&mut h);
    assert!(shows(
        &h,
        "Couldn't load your organization's server list, so Connect is off."
    ));
}

#[test]
fn quick_connect_oauth_tile_posts_the_catalog_entry_and_marks_it_connected() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-org.json", "empty.json", "empty.json"),
        open("mcpQuick"),
    );
    run(&mut h);
    assert!(shows(&h, "Authorized by Acme Corp"));
    assert!(shows(&h, "Your organization's policy lists these servers."));
    assert!(
        !shows(&h, "AWS Knowledge"),
        "the org list replaces the community catalog"
    );
    // Acme Wiki has no docs page: not offered, no Connect.
    assert!(shows(&h, "Not offered: its endpoint or docs page"));
    assert_eq!(h.query_all_by_label("Connected").count(), 0);
    // The list the engine returns once the POST saved the server (the fake answers synchronously).
    h.state_mut().engine.routes.push((
        Method::Get,
        "/api/mcp".to_owned(),
        Ok(r#"{"ok":true,"data":[{"id":"mcp-9","name":"Acme Docs","transport":"http","url":"https://docs.acme.example/mcp","enabled":true,"hasToken":false}]}"#.to_owned()),
    ));
    let connect: Vec<_> = h
        .query_all_by_role_and_label(Role::Button, "Connect")
        .collect();
    assert_eq!(connect.len(), 2);
    connect[0].click();
    run(&mut h);
    let sent = body(&h, "/api/mcp");
    assert_eq!(
        sent,
        vec![
            serde_json::json!({ "name": "Acme Docs", "transport": "http", "url": "https://docs.acme.example/mcp" })
        ]
    );
    let t = toasts(&h);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].title, "Acme Docs added");
    assert!(t[0].desc.contains("/mcp reauth"));
    assert_eq!(h.query_all_by_label("Connected").count(), 1);
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Manage")
            .count(),
        1
    );
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Connect")
            .count(),
        1
    );
}

#[test]
fn quick_connect_token_tile_asks_for_the_token_then_connects_on_enter() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-org.json", "empty.json", "empty.json"),
        open("mcpQuick"),
    );
    run(&mut h);
    h.query_all_by_role_and_label(Role::Button, "Connect")
        .nth(1)
        .expect("button")
        .click();
    run(&mut h);
    assert!(
        h.query_by_label("Acme Tickets token").is_some(),
        "first Connect reveals the field"
    );
    assert_eq!(body(&h, "/api/mcp"), Vec::<Value>::new());
    h.query_all_by_role_and_label(Role::Button, "Connect")
        .nth(1)
        .expect("button")
        .click();
    run(&mut h);
    let t = toasts(&h);
    assert_eq!(
        t.last().map(|t| t.title.as_str()),
        Some("Paste the token first")
    );
    assert_eq!(body(&h, "/api/mcp"), Vec::<Value>::new());
    h.get_by_label("Acme Tickets token").click();
    h.get_by_label("Acme Tickets token").type_text("tok-1234");
    h.key_press(egui::Key::Enter);
    run(&mut h);
    let sent = body(&h, "/api/mcp");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["token"], "tok-1234");
    assert_eq!(sent[0]["name"], "Acme Tickets");
    assert_eq!(
        toasts(&h).last().map(|t| t.title.clone()).as_deref(),
        Some("Acme Tickets connected")
    );
}

#[test]
fn quick_connect_configured_tile_shows_its_state_and_manage_jumps() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-none.json", "mcp.json", "empty.json"),
        open("mcpQuick"),
    );
    run(&mut h);
    // mcp.json saves Linear (on) and GitHub Copilot's endpoint (trailing slash, off).
    assert!(shows(&h, "Added, off"));
    assert!(shows(&h, "Connected"));
    h.query_all_by_role_and_label(Role::Button, "Manage")
        .next()
        .expect("Manage")
        .click();
    run(&mut h);
    assert!(h.state().area.is_open("mcp"));
}

#[test]
fn quick_connect_failed_save_says_so() {
    let e = engine("managed-org.json", "empty.json", "empty.json").fail(
        Method::Post,
        "/api/mcp",
        "down",
    );
    let mut h = harness(lucid_dark(), WIDE, e, open("mcpQuick"));
    run(&mut h);
    h.query_all_by_role_and_label(Role::Button, "Connect")
        .next()
        .expect("button")
        .click();
    run(&mut h);
    assert_eq!(
        toasts(&h).last().map(|t| t.title.clone()).as_deref(),
        Some("Acme Docs was not added")
    );
}

// MCP connectors

#[test]
fn mcp_rows_show_badges_and_toggle_and_remove() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-org.json", "mcp.json", "empty.json"),
        open("mcp"),
    );
    run(&mut h);
    assert!(shows(&h, "Linear"));
    assert!(shows(&h, "token ••9f3e"));
    assert_eq!(h.query_all_by_label("http").count(), 1, "transport badge");
    assert_eq!(h.query_all_by_label("sse").count(), 1, "transport badge");
    assert_eq!(h.query_all_by_label("on").count(), 1, "Linear is on");
    assert_eq!(h.query_all_by_label("off").count(), 1, "Copilot is off");
    assert!(shows(&h, "https://mcp.linear.app/mcp"));
    assert!(shows(
        &h,
        "Auth + config only - omp owns the MCP connection"
    ));
    h.get_by_role_and_label(Role::Button, "Disable").click();
    run(&mut h);
    assert_eq!(
        body(&h, "/api/mcp/toggle"),
        vec![serde_json::json!({ "id": "mcp-1a2b3c4d", "enabled": false })]
    );
    h.query_all_by_role_and_label(Role::Button, "Remove")
        .nth(1)
        .expect("button")
        .click();
    run(&mut h);
    assert_eq!(
        body(&h, "/api/mcp/remove"),
        vec![serde_json::json!({ "id": "mcp-5e6f7a8b" })]
    );
    assert_eq!(
        toasts(&h).last().map(|t| t.title.clone()).as_deref(),
        Some("Connector removed")
    );
}

#[test]
fn mcp_empty_state_and_add_form() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-org.json", "empty.json", "empty.json"),
        open("mcp"),
    );
    run(&mut h);
    assert!(shows(&h, "No MCP servers yet. Add one below"));
    last_connect(&h).click();
    run(&mut h);
    assert_eq!(
        toasts(&h).last().map(|t| t.title.clone()).as_deref(),
        Some("URL required")
    );
    assert_eq!(body(&h, "/api/mcp"), Vec::<Value>::new());
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.get_by_role_and_label(Role::TextInput, "Name")
        .type_text("Internal");
    h.get_by_role_and_label(Role::TextInput, "Server URL")
        .click();
    h.get_by_role_and_label(Role::TextInput, "Server URL")
        .type_text(" https://mcp.example.com/sse ");
    h.query_all_by_label("Bearer token")
        .last()
        .expect("token field")
        .click();
    h.query_all_by_label("Bearer token")
        .last()
        .expect("token field")
        .type_text("abc");
    h.get_by_label("Transport").click();
    run(&mut h);
    h.get_by_label("SSE").click();
    run(&mut h);
    last_connect(&h).click();
    run(&mut h);
    assert_eq!(
        body(&h, "/api/mcp"),
        vec![
            serde_json::json!({ "name": "Internal", "url": "https://mcp.example.com/sse", "transport": "sse", "token": "abc" })
        ]
    );
    let t = toasts(&h);
    assert_eq!(
        t.last().map(|t| t.title.clone()).as_deref(),
        Some("MCP connector added")
    );
    assert!(
        t.last()
            .is_some_and(|t| t.desc.starts_with("Internal is configured"))
    );
}

// Remote agents

#[test]
fn agent_rows_show_policy_and_command_and_toggle_and_remove() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-org.json", "empty.json", "agents.json"),
        open("agents"),
    );
    run(&mut h);
    assert!(shows(&h, "Hermes prod"));
    assert!(shows(&h, "perm: deny"));
    assert!(shows(&h, "perm: allow"));
    assert!(shows(&h, "hermes acp --url wss://hermes.example.com:18789"));
    assert!(shows(&h, "UNTRUSTED_CONTENT"));
    h.get_by_role_and_label(Role::Button, "Enable").click();
    run(&mut h);
    assert_eq!(
        body(&h, "/api/agents/toggle"),
        vec![serde_json::json!({ "id": "ra-2", "enabled": true })]
    );
    h.query_all_by_role_and_label(Role::Button, "Remove")
        .next()
        .expect("button")
        .click();
    run(&mut h);
    assert_eq!(
        body(&h, "/api/agents/remove"),
        vec![serde_json::json!({ "id": "ra-1" })]
    );
    assert_eq!(
        toasts(&h).last().map(|t| t.title.clone()).as_deref(),
        Some("Connection removed")
    );
}

#[test]
fn agents_empty_state_and_add_form() {
    let mut h = harness(
        lucid_dark(),
        WIDE,
        engine("managed-org.json", "empty.json", "empty.json"),
        open("agents"),
    );
    run(&mut h);
    assert!(shows(&h, "No remote agents yet."));
    last_connect(&h).click();
    run(&mut h);
    assert_eq!(
        toasts(&h).last().map(|t| t.title.clone()).as_deref(),
        Some("Command required")
    );
    h.get_by_role_and_label(Role::TextInput, "Command").click();
    h.get_by_role_and_label(Role::TextInput, "Command")
        .type_text("uvx");
    h.get_by_role_and_label(Role::TextInput, "Args").click();
    h.get_by_role_and_label(Role::TextInput, "Args")
        .type_text("my-agent acp");
    h.get_by_label("Agent kind").click();
    run(&mut h);
    h.get_by_label("acp").click();
    run(&mut h);
    h.get_by_label("Permissions").click();
    run(&mut h);
    h.get_by_label("permissions: allow").click();
    run(&mut h);
    last_connect(&h).click();
    run(&mut h);
    assert_eq!(
        body(&h, "/api/agents"),
        vec![
            serde_json::json!({ "name": "Remote agent", "kind": "acp", "command": "uvx", "args": "my-agent acp", "permissionPolicy": "allow" })
        ]
    );
    let t = toasts(&h);
    assert_eq!(
        t.last().map(|t| t.title.clone()).as_deref(),
        Some("Remote agent added")
    );
    assert!(
        t.last()
            .is_some_and(|t| t.desc.starts_with("Agent is proxied"))
    );
}

#[test]
fn engine_failure_shows_an_error_not_an_empty_list() {
    let e = engine("managed-org.json", "empty.json", "empty.json").fail(
        Method::Get,
        "/api/agents",
        "down",
    );
    let mut h = harness(lucid_dark(), WIDE, e, open("agents"));
    run(&mut h);
    assert!(shows(&h, "Could not load this card."));
    assert!(!shows(&h, "No remote agents yet."));
}

// Evidence

fn shot(name: &str, palette: &'static Palette, size: Vec2, e: FakeEngine, sec: &'static str) {
    let narrow = size == NARROW;
    let mut h = harness(palette, size, e, move |a| {
        if narrow {
            panel(a);
        }
        if sec == "mcpQuick" {
            show_card(a, "connectors", sec);
        } else {
            a.open_to(sec);
        }
    });
    run(&mut h);
    match sec {
        "mcp" => evidence_card(&mut h, "MCP connectors", name),
        "agents" => evidence_card(&mut h, "Remote agents", name),
        _ => evidence(&mut h, name),
    }
}

macro_rules! shots {
    ($($test:ident, $name:literal, $pal:ident, $size:ident, $managed:literal, $sec:literal;)*) => {$(
        #[test]
        fn $test() {
            shot($name, $pal(), $size, engine($managed, "mcp.json", "agents.json"), $sec);
        }
    )*};
}

shots! {
    quick_dark_wide, "SETTINGS-274-mcp-quick-lucid-dark-wide-after", lucid_dark, WIDE, "managed-none.json", "mcpQuick";
    quick_light_wide, "SETTINGS-274-mcp-quick-lucid-light-wide-after", lucid_light, WIDE, "managed-none.json", "mcpQuick";
    quick_dark_narrow, "SETTINGS-274-mcp-quick-lucid-dark-narrow-after", lucid_dark, NARROW, "managed-org.json", "mcpQuick";
    quick_light_narrow, "SETTINGS-274-mcp-quick-lucid-light-narrow-after", lucid_light, NARROW, "managed-org.json", "mcpQuick";
    mcp_dark_wide, "SETTINGS-318-mcp-lucid-dark-wide-after", lucid_dark, WIDE, "managed-org.json", "mcp";
    mcp_light_wide, "SETTINGS-318-mcp-lucid-light-wide-after", lucid_light, WIDE, "managed-org.json", "mcp";
    mcp_dark_narrow, "SETTINGS-318-mcp-lucid-dark-narrow-after", lucid_dark, NARROW, "managed-org.json", "mcp";
    mcp_light_narrow, "SETTINGS-318-mcp-lucid-light-narrow-after", lucid_light, NARROW, "managed-org.json", "mcp";
    agents_dark_wide, "SETTINGS-323-agents-lucid-dark-wide-after", lucid_dark, WIDE, "managed-org.json", "agents";
    agents_light_wide, "SETTINGS-323-agents-lucid-light-wide-after", lucid_light, WIDE, "managed-org.json", "agents";
    agents_dark_narrow, "SETTINGS-323-agents-lucid-dark-narrow-after", lucid_dark, NARROW, "managed-org.json", "agents";
    agents_light_narrow, "SETTINGS-323-agents-lucid-light-narrow-after", lucid_light, NARROW, "managed-org.json", "agents";
}

/// The add form's Connect: drawn after the Quick connect tiles' own Connect buttons.
fn last_connect<'a>(h: &'a Harness<'_, St>) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(Role::Button, "Connect")
        .last()
        .expect("a Connect button")
}

#[test]
fn quick_connect_offers_nothing_until_the_organizations_list_is_known() {
    let e = engine("managed-none.json", "mcp.json", "agents.json").fail(
        Method::Get,
        "/api/managed",
        "boom",
    );
    let mut h = harness(lucid_dark(), WIDE, e, open("mcpQuick"));
    run(&mut h);
    let mut buttons = h.query_all_by_label("Connect").peekable();
    assert!(buttons.peek().is_some());
    assert!(buttons.all(|b| b.accesskit_node().is_disabled()));
}
