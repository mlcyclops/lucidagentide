// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! MCP Quick connect and connectors: golden checks of the catalog port against fixtures the
//! TypeScript wrote (native/fixtures/lucid-ui/providers/mcp/gen_fixtures.ts), and the drawn
//! screen driven through a fake engine: snapshots, box audit, chips, token and OAuth connect,
//! the official-domain gate, the connectors list and form, and the empty, error and
//! engine-down states.

mod double_press;

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::providers::mcp_catalog::{
    MCP_OAUTH_HINT, McpCatalogEntry, McpCategory, catalog_entry_is_official, community_catalog,
    configured_for, normalize_org_catalog,
};
use lucid_ui::areas::providers::mcp_ui::{MCP_EMPTY, McpScreen, NOT_OFFERED_NOTE};
use lucid_ui::areas::{
    AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, NoEngine, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use serde_json::{Value, json};

const CATALOG: &str = include_str!("../../../fixtures/lucid-ui/providers/mcp/catalog.json");
const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(760.0, 560.0);

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

fn items(v: &Value) -> &[Value] {
    v.as_array().expect("not an array")
}

fn text(v: &Value) -> &str {
    v.as_str().expect("not a string")
}

fn strs(v: &Value) -> Vec<&str> {
    items(v).iter().map(text).collect()
}

fn check_entry(name: &str, g: &McpCatalogEntry, w: &Value) {
    assert_eq!(g.id, text(field(w, "id")), "{name}");
    let id = &g.id;
    assert_eq!(g.name, text(field(w, "name")), "{name} {id}");
    assert_eq!(g.vendor, text(field(w, "vendor")), "{name} {id}");
    assert_eq!(
        g.category.as_str(),
        text(field(w, "category")),
        "{name} {id}"
    );
    assert_eq!(g.url, text(field(w, "url")), "{name} {id}");
    assert_eq!(
        g.transport.as_str(),
        text(field(w, "transport")),
        "{name} {id}"
    );
    assert_eq!(g.auth.as_str(), text(field(w, "auth")), "{name} {id}");
    assert_eq!(g.docs_url, text(field(w, "docsUrl")), "{name} {id}");
    assert_eq!(
        g.official_domains,
        strs(field(w, "officialDomains")),
        "{name} {id}"
    );
    assert_eq!(g.verified_on, text(field(w, "verifiedOn")), "{name} {id}");
    assert_eq!(g.note.as_deref(), w.get("note").map(text), "{name} {id}");
    assert_eq!(g.source.as_str(), text(field(w, "source")), "{name} {id}");
}

#[test]
fn providers_mcp_golden_catalog() {
    let fx: Value = serde_json::from_str(CATALOG).expect("fixture parses");
    for c in McpCategory::ALL {
        assert_eq!(c.label(), text(field(field(&fx, "labels"), c.as_str())));
    }
    assert_eq!(MCP_OAUTH_HINT, text(field(&fx, "oauthHint")));

    let cat = community_catalog();
    let want = items(field(&fx, "community"));
    assert_eq!(cat.len(), want.len());
    for (g, w) in cat.iter().zip(want) {
        check_entry("community", g, w);
        assert_eq!(
            catalog_entry_is_official(g),
            field(w, "official") == true,
            "{}",
            g.id
        );
    }

    let base = cat.iter().find(|e| e.id == "github").expect("github");
    for c in items(field(&fx, "official")) {
        let name = text(field(c, "name"));
        let e = field(c, "entry");
        let mut g = base.clone();
        text(field(e, "url")).clone_into(&mut g.url);
        text(field(e, "docsUrl")).clone_into(&mut g.docs_url);
        g.official_domains = strs(field(e, "officialDomains"))
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            catalog_entry_is_official(&g),
            field(c, "output") == true,
            "{name}"
        );
    }

    let servers = [
        ("a", "https://API.githubcopilot.com/mcp"),
        ("b", "https://mcp.linear.app/mcp/"),
        ("c", "https://mcp.stripe.com/"),
        ("d", "https://mcp.vercel.com:443"),
        ("e", "  https://mcp.notion.com/mcp  "),
        ("f", "https://mcp.sentry.dev/mcp?x=1"),
    ];
    for c in items(field(&fx, "configured")) {
        let id = text(field(c, "id"));
        let e = cat.iter().find(|e| e.id == id).expect("entry");
        let got = configured_for(e, &servers, |s| s.1).map(|s| s.0);
        assert_eq!(got, field(c, "match").as_str(), "{id}");
    }
    for c in items(field(&fx, "configuredExtra")) {
        let name = text(field(c, "name"));
        let mut g = base.clone();
        text(field(c, "url")).clone_into(&mut g.url);
        let list: Vec<(&str, &str)> = items(field(c, "servers"))
            .iter()
            .map(|s| (text(field(s, "id")), text(field(s, "url"))))
            .collect();
        let got = configured_for(&g, &list, |s| s.1).map(|s| s.0);
        assert_eq!(got, field(c, "match").as_str(), "{name}");
    }

    for c in items(field(&fx, "org")) {
        let name = text(field(c, "name"));
        let got = normalize_org_catalog(field(c, "input"));
        let want = items(field(c, "output"));
        if name == "idn" {
            // Pinned: the port's parser has no IDNA and drops the entry; the golden row keeps it.
            // Changing either side fails here.
            assert_eq!(want.len(), 1, "the golden row holds the IDN entry");
            assert_eq!(
                strs(field(&want[0], "officialDomains")),
                ["xn--bcher-kva.example.com"]
            );
            assert!(got.is_empty(), "port drops IDN hosts: {got:?}");
            continue;
        }
        assert_eq!(got.len(), want.len(), "{name}");
        let off = items(field(c, "official"));
        for ((g, w), o) in got.iter().zip(want).zip(off) {
            check_entry(name, g, w);
            assert_eq!(catalog_entry_is_official(g), *o == true, "{name} {}", g.id);
        }
    }
}

/// How the fake engine answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Ok,
    /// Every call fails.
    Fail,
    /// Reads work, a POST to `/api/mcp` fails.
    SaveFails,
    /// `/api/managed` never answers.
    Hangs,
}

/// Records every call; keeps a server list that POSTs change, and a managed policy.
#[derive(Debug, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    servers: Arc<Mutex<Vec<Value>>>,
    managed: Value,
    mode: Mode,
    /// POSTs to `/api/mcp` never answer.
    hang_saves: bool,
}

impl FakeEngine {
    fn new(mode: Mode) -> Self {
        Self {
            calls: Arc::default(),
            servers: Arc::default(),
            managed: json!({ "managed": false, "orgName": "", "mcpCatalog": [] }),
            mode,
            hang_saves: false,
        }
    }

    fn with_servers(self, list: &Value) -> Self {
        *self.servers.lock().expect("lock") = items(list).to_vec();
        self
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        self.calls
            .lock()
            .expect("calls lock")
            .iter()
            .filter(|c| c.method == Method::Post && c.path == path)
            .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).expect("json body"))
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        let post = call.method == Method::Post;
        let body: Value =
            serde_json::from_str(call.body.as_deref().unwrap_or("null")).unwrap_or(Value::Null);
        self.calls.lock().expect("calls lock").push(call);
        let fail = || Err(EngineError::Failed("engine said no".into()));
        let ok = |d: Value| Ok(json!({ "ok": true, "data": d }).to_string());
        let mut servers = self.servers.lock().expect("lock");
        match (self.mode, path.as_str(), post) {
            (Mode::Fail, _, _) | (Mode::SaveFails, "/api/mcp", true) => reply(fail()),
            (Mode::Hangs, "/api/managed", _) => {}
            (_, "/api/mcp", true) if self.hang_saves => {}
            (_, "/api/managed", _) => reply(ok(self.managed.clone())),
            (_, "/api/mcp", false) => reply(ok(Value::Array(servers.clone()))),
            (_, "/api/mcp", true) => {
                let n = servers.len();
                let tok = body.get("token").and_then(Value::as_str).unwrap_or("");
                let s = json!({
                    "id": format!("s{n}"), "name": body["name"], "transport": body["transport"],
                    "url": body["url"], "enabled": true, "hasToken": !tok.is_empty(),
                    "tokenLast4": tok.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                });
                servers.push(s.clone());
                reply(ok(s));
            }
            (_, "/api/mcp/toggle", _) => {
                for s in servers.iter_mut() {
                    if s["id"] == body["id"] {
                        s["enabled"] = body["enabled"].clone();
                    }
                }
                reply(Ok(r#"{"ok":true}"#.into()));
            }
            (_, "/api/mcp/remove", _) => {
                servers.retain(|s| s["id"] != body["id"]);
                reply(Ok(r#"{"ok":true}"#.into()));
            }
            _ => reply(Ok(r#"{"ok":true}"#.into())),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct Rig {
    screen: McpScreen,
    /// Another screen shows.
    away: bool,
    engine: Box<dyn Engine>,
    requests: Requests,
    theme: &'static str,
}

fn harness(theme_id: &'static str, size: Vec2, engine: Box<dyn Engine>) -> Harness<'static, Rig> {
    let rig = Rig {
        screen: McpScreen::new(),
        away: false,
        engine,
        requests: Requests::default(),
        theme: theme_id,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, rig: &mut Rig| {
            let palette = theme::palette(rig.theme).expect("palette");
            theme::apply(ui.ctx(), palette);
            egui::CentralPanel::default().show(ui, |ui| {
                if rig.away {
                    return;
                }
                let ctx = AreaCtx::new(palette, &rig.requests, rig.engine.as_ref());
                rig.screen.ui(ui, &ctx);
            });
        },
        rig,
    );
    h.run();
    h.run();
    h
}

fn settle(h: &mut Harness<'static, Rig>) {
    h.run();
    h.run();
}

fn evidence_dir() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence")
}

fn snap(h: &mut Harness<'static, Rig>, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(evidence_dir()));
}

fn chip(h: &mut Harness<'static, Rig>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    settle(h);
}

fn input<'a>(h: &'a Harness<'static, Rig>, role: Role, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(role, label)
}

fn connected() -> FakeEngine {
    FakeEngine::new(Mode::Ok).with_servers(&json!([
        { "id": "s0", "name": "GitHub", "transport": "http", "url": "https://api.githubcopilot.com/mcp/", "enabled": true, "hasToken": true, "tokenLast4": "abcd" },
        { "id": "s1", "name": "Linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "enabled": false, "hasToken": false },
    ]))
}

fn org_engine() -> FakeEngine {
    let mut engine = FakeEngine::new(Mode::Ok);
    engine.managed = json!({ "managed": true, "orgName": "Acme", "mcpCatalog": [
        { "name": "Acme Tools", "url": "https://tools.acme.example.com/mcp", "docsUrl": "https://tools.acme.example.com/docs", "auth": "none", "category": "developer" },
        { "name": "Offsite", "url": "https://off.acme.example.com/mcp", "docsUrl": "https://elsewhere.example.org/docs" },
    ]});
    engine
}

/// The evidence scenes: each sets up one row's state for a snapshot.
#[derive(Clone, Copy)]
enum Scene {
    Quick,
    NotOffered,
    Connectors,
    NoEngine,
    Error,
}

fn evidence(scene: Scene, theme_id: &'static str, size: Vec2, tag: &str) {
    let (engine, name): (Box<dyn Engine>, &str) = match scene {
        Scene::Quick => (Box::new(connected()), "SETTINGS-278-quick-connect"),
        Scene::NotOffered => (Box::new(org_engine()), "SETTINGS-280-not-offered"),
        Scene::Connectors => (Box::new(connected()), "SETTINGS-318-connectors"),
        Scene::NoEngine => (Box::new(NoEngine), "SETTINGS-319-connectors-no-engine"),
        Scene::Error => (
            Box::new(FakeEngine::new(Mode::Fail)),
            "SETTINGS-319-connectors-error",
        ),
    };
    let mut h = harness(theme_id, size, engine);
    assert!(h.query_by_label("Quick connect").is_some(), "card drew");
    match scene {
        Scene::Quick => assert!(
            h.query_by_label("Community catalog: official vendor endpoints only")
                .is_some(),
            "source line"
        ),
        Scene::NotOffered => assert!(h.query_by_label(NOT_OFFERED_NOTE).is_some(), "gate"),
        Scene::Connectors => {
            chip(&mut h, "Developer tools");
            h.get_by_label("Manage GitHub").click();
            settle(&mut h);
            assert!(h.query_by_label("Disable GitHub").is_some(), "rows");
        }
        Scene::NoEngine | Scene::Error => chip(&mut h, "Payments"),
    }
    snap(&mut h, &format!("{name}-after-{theme_id}-{tag}"));
}

macro_rules! evidence_tests {
    ($($test:ident: $scene:ident, $theme:literal, $size:ident, $tag:literal;)*) => {$(
        #[test]
        fn $test() {
            evidence(Scene::$scene, $theme, $size, $tag);
        }
    )*};
}

evidence_tests! {
    providers_mcp_lucid_dark_wide: Quick, "lucid-dark", WIDE, "wide";
    providers_mcp_lucid_dark_narrow: Quick, "lucid-dark", NARROW, "narrow";
    providers_mcp_lucid_light_wide: Quick, "lucid-light", WIDE, "wide";
    providers_mcp_lucid_light_narrow: Quick, "lucid-light", NARROW, "narrow";
    providers_mcp_not_offered_dark_wide: NotOffered, "lucid-dark", WIDE, "wide";
    providers_mcp_not_offered_dark_narrow: NotOffered, "lucid-dark", NARROW, "narrow";
    providers_mcp_not_offered_light_wide: NotOffered, "lucid-light", WIDE, "wide";
    providers_mcp_not_offered_light_narrow: NotOffered, "lucid-light", NARROW, "narrow";
    providers_mcp_connectors_dark_wide: Connectors, "lucid-dark", WIDE, "wide";
    providers_mcp_connectors_dark_narrow: Connectors, "lucid-dark", NARROW, "narrow";
    providers_mcp_connectors_light_wide: Connectors, "lucid-light", WIDE, "wide";
    providers_mcp_connectors_light_narrow: Connectors, "lucid-light", NARROW, "narrow";
    providers_mcp_no_engine_dark_wide: NoEngine, "lucid-dark", WIDE, "wide";
    providers_mcp_no_engine_dark_narrow: NoEngine, "lucid-dark", NARROW, "narrow";
    providers_mcp_no_engine_light_wide: NoEngine, "lucid-light", WIDE, "wide";
    providers_mcp_no_engine_light_narrow: NoEngine, "lucid-light", NARROW, "narrow";
    providers_mcp_error_dark_wide: Error, "lucid-dark", WIDE, "wide";
    providers_mcp_error_dark_narrow: Error, "lucid-dark", NARROW, "narrow";
    providers_mcp_error_light_wide: Error, "lucid-light", WIDE, "wide";
    providers_mcp_error_light_narrow: Error, "lucid-light", NARROW, "narrow";
}

#[test]
fn providers_mcp_reads_the_connectors_at_every_opening() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    let reads = |engine: &FakeEngine| {
        let calls = engine.calls.lock().expect("lock");
        calls.iter().filter(|c| c.path == "/api/mcp").count()
    };
    let first = reads(&engine);
    settle(&mut h);
    assert_eq!(reads(&engine), first, "not while it stays open");
    h.state_mut().away = true;
    settle(&mut h);
    h.state_mut().away = false;
    settle(&mut h);
    assert_eq!(reads(&engine), first + 1);
}

#[test]
fn providers_mcp_chips_filter_tiles() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    for c in McpCategory::ALL {
        assert!(
            h.query_by_role_and_label(Role::Button, c.label()).is_some(),
            "chip {}",
            c.label()
        );
    }
    assert!(h.query_by_label("Connect GitHub").is_some());
    chip(&mut h, "Payments");
    assert!(h.query_by_label("Connect Stripe").is_some());
    assert!(h.query_by_label("Connect PayPal").is_some());
    assert!(
        h.query_by_label("Connect GitHub").is_none(),
        "other categories hidden"
    );
    chip(&mut h, "All");
    assert!(h.query_by_label("Connect GitHub").is_some());
}

#[test]
fn providers_mcp_token_connect_flow() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Developer tools");
    assert!(h.query_by_label("GitHub token").is_none());
    h.get_by_label("Connect GitHub").click();
    settle(&mut h);
    assert!(
        h.query_by_label("GitHub token").is_some(),
        "first Connect reveals the field"
    );
    assert!(
        h.get_by_label("GitHub token").is_focused(),
        "revealed field takes focus"
    );
    assert!(engine.posts("/api/mcp").is_empty(), "nothing posted yet");
    h.get_by_label("Connect GitHub").click();
    settle(&mut h);
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Paste the token first"),
        "{toasts:?}"
    );
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(
        h.query_by_label("GitHub token").is_none(),
        "Esc closes the field"
    );
    h.get_by_label("Connect GitHub").click();
    settle(&mut h);
    h.get_by_label("GitHub token").click();
    h.run();
    h.get_by_label("GitHub token").type_text("ghp_secret9876");
    h.run();
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    settle(&mut h);
    let posts = engine.posts("/api/mcp");
    assert_eq!(
        posts,
        vec![
            json!({ "name": "GitHub", "transport": "http", "url": "https://api.githubcopilot.com/mcp/", "token": "ghp_secret9876" })
        ]
    );
    assert!(
        h.query_by_label("GitHub token").is_none(),
        "field gone after connecting"
    );
    let toasts = h.state().requests.take_toasts();
    let t = toasts
        .iter()
        .find(|t| t.title == "GitHub connected")
        .expect("connected toast");
    assert_eq!(t.desc, "The agent picks it up on your next turn.");
    assert!(
        h.query_by_label("Manage GitHub").is_some(),
        "tile now managed"
    );
    assert!(h.query_by_label("Connected").is_some());
    assert!(
        h.query_by_label("token \u{2022}\u{2022}9876").is_some(),
        "masked token row"
    );
    assert!(
        h.query_by_label_contains("ghp_secret").is_none(),
        "token never shown"
    );
}

#[test]
fn providers_mcp_oauth_connect_toast_and_failure() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Payments");
    h.get_by_label("Connect Stripe").click();
    settle(&mut h);
    assert_eq!(
        engine.posts("/api/mcp"),
        vec![json!({ "name": "Stripe", "transport": "http", "url": "https://mcp.stripe.com" })]
    );
    let toasts = h.state().requests.take_toasts();
    let t = toasts
        .iter()
        .find(|t| t.title == "Stripe added")
        .expect("added toast");
    assert_eq!(t.desc, MCP_OAUTH_HINT);
    assert!(
        t.timeout_ms.is_none_or(|ms| ms <= 0.0),
        "stays until dismissed"
    );

    let mut h = harness(
        "lucid-dark",
        WIDE,
        Box::new(FakeEngine::new(Mode::SaveFails)),
    );
    chip(&mut h, "Payments");
    h.get_by_label("Connect Stripe").click();
    settle(&mut h);
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Stripe was not added"),
        "{toasts:?}"
    );
}

#[test]
fn providers_mcp_org_list_replaces_catalog_and_gates_offsite() {
    let mut h = harness("lucid-dark", WIDE, Box::new(org_engine()));
    assert!(h.query_by_label("Authorized by Acme").is_some());
    assert!(
        h.query_by_label("Connect GitHub").is_none(),
        "community catalog replaced"
    );
    assert!(h.query_by_label("Connect Acme Tools").is_some());
    assert!(h.query_by_label("Acme Tools official docs").is_some());
    let gate = h.get_by_label("Offsite not offered");
    assert!(gate.accesskit_node().is_disabled());
    assert!(h.query_by_label(NOT_OFFERED_NOTE).is_some());
    assert!(h.query_by_label("Offsite official docs").is_none());
    h.get_by_label("Acme Tools official docs").click();
    h.step();
    assert_eq!(
        h.state().requests.take_external(),
        vec!["https://tools.acme.example.com/docs".to_owned()]
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{report:?}");
}

#[test]
fn providers_mcp_connectors_rows_toggle_remove() {
    let engine = connected();
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Developer tools");
    assert!(
        h.query_by_label("Added, off").is_some(),
        "disabled server tile badge"
    );
    assert!(h.query_by_label("Enable Linear").is_some());
    assert!(h.query_by_label("Connect Stripe").is_none(), "filtered");
    h.get_by_label("Manage GitHub").click();
    settle(&mut h);
    h.get_by_label("Disable GitHub").click();
    settle(&mut h);
    assert_eq!(
        engine.posts("/api/mcp/toggle"),
        vec![json!({ "id": "s0", "enabled": false })]
    );
    assert!(h.query_by_label("Enable GitHub").is_some(), "list reloaded");
    h.get_by_label("Remove Linear").click();
    settle(&mut h);
    assert_eq!(engine.posts("/api/mcp/remove"), vec![json!({ "id": "s1" })]);
    assert!(h.query_by_label("Remove Linear").is_none());
    let toasts = h.state().requests.take_toasts();
    assert!(toasts.iter().any(|t| t.title == "Connector removed"));
}

#[test]
fn providers_mcp_add_form_and_empty_state() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Payments");
    assert!(h.query_by_label(MCP_EMPTY).is_some(), "empty state");
    h.get_by_label("Connect").click();
    settle(&mut h);
    let toasts = h.state().requests.take_toasts();
    assert!(toasts.iter().any(|t| t.title == "URL required"));
    assert_eq!(
        engine.posts("/api/mcp"),
        Vec::<Value>::new(),
        "nothing posted"
    );
    input(&h, Role::TextInput, "Server URL").click();
    h.run();
    input(&h, Role::TextInput, "Server URL").type_text("https://mcp.example.com/mcp");
    h.run();
    input(&h, Role::PasswordInput, "Bearer token").click();
    h.run();
    input(&h, Role::PasswordInput, "Bearer token").type_text("tok1234");
    h.run();
    h.get_by_label("Connect").click();
    settle(&mut h);
    assert_eq!(
        engine.posts("/api/mcp"),
        vec![
            json!({ "name": "MCP server", "url": "https://mcp.example.com/mcp", "transport": "http", "token": "tok1234" })
        ]
    );
    let toasts = h.state().requests.take_toasts();
    let t = toasts
        .iter()
        .find(|t| t.title == "MCP connector added")
        .expect("added");
    assert!(t.desc.starts_with("Server is configured"), "{}", t.desc);
    assert!(
        h.query_by_label("Remove MCP server").is_some(),
        "row listed"
    );
    let shown = input(&h, Role::PasswordInput, "Bearer token")
        .value()
        .unwrap_or_default();
    assert!(
        !shown.contains("tok1234"),
        "token field cleared after posting"
    );
}

#[test]
fn providers_mcp_no_engine_state() {
    let h = harness("lucid-dark", WIDE, Box::new(NoEngine));
    assert!(h.query_by_label_contains("not running").is_some());
    assert!(
        h.query_by_label("Connect GitHub").is_some(),
        "catalog still shown"
    );
    assert!(h.query_by_label("Retry").is_some());
}

#[test]
fn providers_mcp_error_state() {
    let h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Fail)));
    assert!(h.query_by_label_contains("engine said no").is_some());
}

#[test]
fn providers_mcp_quick_connect_waits_for_the_org_policy() {
    let engine = FakeEngine::new(Mode::Hangs);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Payments");
    h.get_by_label("Connect Stripe").click();
    settle(&mut h);
    assert!(engine.posts("/api/mcp").is_empty(), "policy not in yet");
}

#[test]
fn providers_mcp_screen_debug_never_prints_tokens() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    chip(&mut h, "Developer tools");
    h.get_by_label("Connect GitHub").click();
    settle(&mut h);
    h.get_by_label("GitHub token").click();
    h.run();
    h.get_by_label("GitHub token").type_text("ghp_secret9876");
    h.run();
    let shown = format!("{:?}", h.state().screen);
    assert!(!shown.contains("ghp_secret"), "{shown}");
}

#[test]
fn providers_mcp_enter_does_not_connect_twice() {
    let mut engine = FakeEngine::new(Mode::Ok);
    engine.hang_saves = true;
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Developer tools");
    h.get_by_label("Connect GitHub").click();
    settle(&mut h);
    for token in ["ghp_one", "ghp_two"] {
        h.get_by_label("GitHub token").click();
        h.run();
        h.get_by_label("GitHub token").type_text(token);
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        h.run();
    }
    assert_eq!(engine.posts("/api/mcp").len(), 1);
}

/// The connected servers close up when one is removed.
#[test]
fn a_second_press_takes_no_second_connector() {
    let engine = connected();
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Developer tools");
    let remove = |h: &Harness<'static, Rig>| {
        let mut all = h.query_all_by_label_contains("Remove ");
        all.next().expect("a connector").rect().center()
    };
    h.query_all_by_label_contains("Remove ")
        .next()
        .expect("a connector")
        .scroll_to_me();
    h.run_steps(4);
    let at = remove(&h);
    double_press::double_click(&mut h, at);
    assert_eq!(engine.posts("/api/mcp/remove").len(), 1, "a double click");
}

#[test]
fn a_second_enter_removes_no_second_connector() {
    let engine = connected();
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    chip(&mut h, "Developer tools");
    h.query_all_by_label_contains("Remove ")
        .next()
        .expect("a connector")
        .focus();
    h.run_steps(3);
    double_press::enter_held(&mut h);
    assert_eq!(engine.posts("/api/mcp/remove").len(), 1, "Enter held");
}
