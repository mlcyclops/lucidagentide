// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Knowledge graph area, driven through the shell's rail against a fake engine answering the
//! real route shapes: the graph, find, forget, relate, the menus, the KG picker, the packs catalog
//! and the resource guard; then snapshot evidence with a box audit in Lucid Dark and Lucid Light,
//! wide and narrow.

mod double_press;
mod lockdown_off;

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply, Method};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, collect_boxes};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

const STATUS: &str = r#"{"ok":true,"data":{"enabled":true,"aiExtract":false,"configured":true,"unlocked":true,"scope":"personal","counts":{"work":0,"personal":3,"cui":0},"cuiConfigured":false,"cuiUnlocked":false,"legacyCuiInMain":0}}"#;
const GRAPH: &str = r#"{"ok":true,"data":{"nodes":[
{"id":"a","name":"Rust","kind":"preference","trust":"trusted","count":2},
{"id":"b","name":"Postgres","kind":"decision","trust":"trusted","count":1},
{"id":"c","name":"Kubernetes","kind":"behavior","trust":"untrusted","count":1}],
"edges":[{"from":"a","to":"b","relation":"stores with"}],
"facts":[
{"id":"f1","entity_id":"a","statement":"Prefers Rust for services.","scope":"personal","trust":"trusted","confidence":0.9,"session":null,"at":"2026-12-01T00:00:00.000Z"},
{"id":"f2","entity_id":"a","statement":"Uses cargo clippy.","scope":"personal","trust":"trusted","confidence":0.8,"session":null,"at":"2026-12-01T00:00:00.000Z"},
{"id":"f3","entity_id":"b","statement":"Chose Postgres.","scope":"personal","trust":"trusted","confidence":0.7,"session":null,"at":"2026-12-01T00:00:00.000Z"},
{"id":"f4","entity_id":"c","statement":"Deploys with Kubernetes.","scope":"personal","trust":"untrusted","confidence":0.6,"session":null,"at":"2026-12-01T00:00:00.000Z"}]}}"#;
const SYSTEM_OK: &str = r#"{"ok":true,"data":{"snap":{"cpuModel":"Test CPU","cores":16,"speedMHz":3000,"cpuBusyPct":5,"memTotalMB":32000,"memFreeMB":20000},"verdict":{"level":"ok","reasons":[]},"procs":[]}}"#;
const SYSTEM_BLOCKED: &str = r#"{"ok":true,"data":{"snap":{"cpuModel":"Test CPU","cores":4,"speedMHz":2500,"cpuBusyPct":97,"memTotalMB":8000,"memFreeMB":300},"verdict":{"level":"blocked","reasons":["Memory is nearly full"]},"procs":[{"name":"compiler","count":3,"memMB":4096,"cpuSec":120}]}}"#;
const KBS: &str = r#"{"ok":true,"data":{"activeId":"k1","kgs":[
{"kg_id":"k1","name":"Backend Engineer","read_only":true,"source_kind":"pack"},
{"kg_id":"k2","name":"Old chats","read_only":false,"source_kind":"chat"},
{"kg_id":"k3","name":"Vault notes","read_only":false,"source_kind":"obsidian"}],"error":null}}"#;
const CODE: &str = r#"{"ok":true,"data":{"level":"file","ingested":true,"root":"/w","fileCount":2,"symbolCount":0,"edgeCount":1,"updatedAt":1,
"nodes":[{"id":"m","name":"main.rs","kind":"file","trust":"trusted","count":1},{"id":"l","name":"lib.rs","kind":"file","trust":"trusted","count":1}],
"edges":[{"from":"m","to":"l","relation":"imports"}]}}"#;

/// Method, path and body of one call.
type Asked = (Method, String, Option<String>);

#[derive(Debug, Clone)]
struct FakeEngine {
    system: &'static str,
    /// The reply to graph writes.
    write: &'static str,
    graph: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        self.asked
            .lock()
            .expect("lock")
            .push((call.method, call.path.clone(), call.body.clone()));
        let body = match call.path.as_str() {
            "/api/personal" => STATUS,
            "/api/personal/graph" => self.graph.as_str(),
            "/api/system" | "/api/system?fresh=1" => self.system,
            "/api/kb/list" | "/api/kb/activate" => KBS,
            "/api/codegraph?level=file" => CODE,
            "/api/personal/forget" | "/api/personal/relate" | "/api/personal/unrelate" => {
                self.write
            }
            "/api/personal/import/estimate" => {
                r#"{"ok":true,"data":{"ok":true,"vendor":"openai","conversations":12,"userMessages":340,"userChars":9000}}"#
            }
            "/api/personal/import" => r#"{"ok":true,"data":{"ok":true,"jobId":"j1"}}"#,
            "/api/personal/import/status?jobId=j1" => {
                r#"{"ok":true,"data":{"jobId":"j1","state":"done","vendor":"openai","messages":340,"totalMessages":340,"conversations":12,"totalConversations":12,"learned":9,"blocked":0,"startedAt":1,"updatedAt":2}}"#
            }
            "/api/personal/vault" | "/api/personal/cui-archive" => {
                r#"{"ok":true,"data":{"ok":true,"files":4,"facts":3,"dest":"/home/u/vault"}}"#
            }
            // The rail, chat and friends ask for their own routes; they are not under test.
            _ => return reply(Err(EngineError::Failed("offline".into()))),
        };
        reply(Ok(body.to_owned()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn engine() -> FakeEngine {
    FakeEngine {
        system: SYSTEM_OK,
        write: r#"{"ok":true,"data":{"ok":true}}"#,
        graph: GRAPH.to_owned(),
        asked: Arc::default(),
    }
}

fn settle(h: &mut Harness<'_, Shell>) {
    for _ in 0..8 {
        h.step();
    }
}

/// The shell with the Knowledge rail button pressed; motion off so frames settle.
fn open(engine: &FakeEngine, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    open_at(engine, theme, size, 0.25)
}

/// [`open`] with `dt` seconds between frames.
fn open_at(engine: &FakeEngine, theme: &str, size: Vec2, dt: f32) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(dt)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.ctx.all_styles_mut(|s| s.animation_time = 0.0);
    settle(&mut h);
    h.get_by_label("Knowledge graph").click();
    settle(&mut h);
    h
}

fn click(h: &mut Harness<'_, Shell>, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

fn sent(e: &FakeEngine, path: &str) -> Vec<serde_json::Value> {
    e.asked
        .lock()
        .expect("lock")
        .iter()
        .filter(|(_, p, _)| p == path)
        .map(|(_, _, b)| serde_json::from_str(b.as_deref().unwrap_or("null")).expect("json"))
        .collect()
}

fn has(h: &Harness<'_, Shell>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn is_on(h: &Harness<'_, Shell>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn drag(h: &mut Harness<'_, Shell>, from: &str, to: &str) {
    let a = h.get_by_label(from).rect().center();
    let b = h.get_by_label(to).rect().center();
    h.drag_at(a);
    h.step();
    h.hover_at(a + (b - a) * 0.5);
    h.step();
    h.hover_at(b);
    h.step();
    h.drop_at(b);
    settle(h);
}

#[test]
fn rail_opens_the_graph_with_its_scope() {
    let e = engine();
    let h = open(&e, "lucid-dark", WIDE);
    for name in ["Rust", "Postgres", "Kubernetes"] {
        h.get_by_label(name);
    }
    assert!(has(&h, "\u{b7} personal"));
    assert!(!has(&h, "Nothing here is wired"));
}

#[test]
fn node_panel_forgets_a_fact_and_drops_an_emptied_node() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Kubernetes");
    assert!(has(&h, "Deploys with Kubernetes."));
    click(&mut h, "forget");
    assert_eq!(
        sent(&e, "/api/personal/forget"),
        [serde_json::json!({ "factId": "f4" })]
    );
    assert!(h.query_by_label("Kubernetes").is_none(), "last fact gone");
}

#[test]
fn a_refused_forget_rolls_back_and_says_why() {
    let e = FakeEngine {
        write: r#"{"ok":true,"data":{"ok":false,"error":"Store is locked."}}"#,
        ..engine()
    };
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Kubernetes");
    click(&mut h, "forget");
    h.get_by_label("Kubernetes");
    assert!(has(&h, "Couldn't forget that"));
}

#[test]
fn node_panel_removes_a_relationship() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Rust");
    assert!(has(&h, "(stores with)"));
    click(&mut h, "Remove");
    assert_eq!(
        sent(&e, "/api/personal/unrelate"),
        [serde_json::json!({ "from": "a", "to": "b", "relation": "stores with" })]
    );
    assert!(!has(&h, "(stores with)"));
}

#[test]
fn a_fact_and_a_relationship_keep_their_buttons_when_the_one_above_goes() {
    let ids = |graph: String, label: &str| {
        let e = FakeEngine { graph, ..engine() };
        let mut h = open(&e, "lucid-dark", WIDE);
        click(&mut h, "Rust");
        let ids: Vec<_> = h
            .get_all_by_label(label)
            .map(|n| n.accesskit_node().id())
            .collect();
        ids
    };
    let stores = r#"{"from":"a","to":"b","relation":"stores with"}"#;
    let runs = r#"{"from":"a","to":"c","relation":"runs on"}"#;
    assert!(GRAPH.contains(stores));
    let two = GRAPH.replacen(stores, &format!("{stores},{runs}"), 1);
    let first_fact = GRAPH.lines().find(|l| l.contains(r#""id":"f1""#));
    let one = GRAPH
        .replacen(stores, runs, 1)
        .replacen(first_fact.expect("f1"), "", 1);
    // A press that began on a button is taken by the button with its id on release.
    for label in ["Remove", "forget"] {
        let all = ids(two.clone(), label);
        assert_eq!(all.len(), 2, "{label}");
        assert_eq!(ids(one.clone(), label), all[1..], "{label}");
    }
}

fn relate_mode(h: &mut Harness<'_, Shell>) {
    click(h, "Graph views and tools");
    h.get_by_label_contains("Relate nodes").click();
    settle(h);
}

#[test]
fn relate_mode_drags_one_node_onto_another() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    relate_mode(&mut h);
    drag(&mut h, "Kubernetes", "Postgres");
    assert_eq!(
        sent(&e, "/api/personal/relate"),
        [serde_json::json!({ "from": "c", "to": "b", "relation": "related" })]
    );
    assert!(has(&h, "Related"));
}

#[test]
fn relate_chains_the_picked_nodes_in_order() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    relate_mode(&mut h);
    for name in ["Rust", "Postgres", "Kubernetes"] {
        click(&mut h, name);
    }
    assert!(has(&h, "3 selected"));
    click(&mut h, "Relate");
    let pairs: Vec<(String, String)> = sent(&e, "/api/personal/relate")
        .iter()
        .map(|b| {
            (
                b["from"].as_str().unwrap_or("").to_owned(),
                b["to"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    assert_eq!(pairs, [("a".into(), "b".into()), ("b".into(), "c".into())]);
    assert!(has(&h, "2 relationships added"));
}

#[test]
fn find_centers_the_matching_node() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    let before = h.get_by_label("Kubernetes").rect().center();
    h.get_by_label("Find a node").focus();
    h.step();
    h.get_by_label("Find a node").type_text("kube");
    settle(&mut h);
    let after = h.get_by_label("Kubernetes").rect().center();
    assert!(before.distance(after) > 1.0, "{before} {after}");
}

#[test]
fn views_menu_opens_the_code_graph() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Graph views and tools");
    h.get_by_label_contains("Code graph").click();
    settle(&mut h);
    h.get_by_label("main.rs");
    click(&mut h, "Graph views and tools");
    assert!(is_on(&h, "Code graph"));
    click(&mut h, "Graph views and tools");
    assert!(
        h.query_by_label("Code graph").is_none(),
        "a second press closes"
    );
}

fn picker(h: &mut Harness<'_, Shell>) {
    click(h, "Graph views and tools");
    h.get_by_label_contains("Compiled KB").click();
    settle(h);
}

#[test]
fn kg_picker_marks_filters_and_activates() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    picker(&mut h);
    assert!(is_on(&h, "Backend Engineer"));
    assert!(!is_on(&h, "Old chats"));
    h.get_by_label("Pack");
    h.get_by_label("Chat");
    h.get_by_label("Obsidian");
    h.get_by_label("Read-only");
    h.get_by_label("Filter graphs").focus();
    h.step();
    h.get_by_label("Filter graphs").type_text("vault");
    settle(&mut h);
    assert!(h.query_by_label("Old chats").is_none());
    h.get_by_label("Filter graphs").type_text("zzz");
    settle(&mut h);
    h.get_by_label("No knowledge graph matches \"vaultzzz\"");
    click(&mut h, "Graph views and tools");
    picker(&mut h);
    click(&mut h, "Old chats");
    assert_eq!(
        sent(&e, "/api/kb/activate"),
        [serde_json::json!({ "kgId": "k2" })]
    );
    assert!(has(&h, "KG not activated"), "the engine kept k1 active");
}

#[test]
fn data_menu_exports_the_vault_and_confirms_the_cui_archive() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Data");
    h.get_by_label("Import chat history");
    h.get_by_label("AI extraction on import");
    click(&mut h, "Export Obsidian vault");
    assert_eq!(sent(&e, "/api/personal/vault").len(), 1);
    assert!(has(&h, "Vault exported"));
    click(&mut h, "Data");
    click(&mut h, "CUI archive");
    assert!(
        sent(&e, "/api/personal/cui-archive").is_empty(),
        "asks first"
    );
    click(&mut h, "Export CUI archive");
    assert_eq!(sent(&e, "/api/personal/cui-archive").len(), 1);
}

#[test]
fn packs_catalog_searches_every_field() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Packs");
    h.get_by_label("Senior Proposal Manager");
    h.get_by_label("Get pack: Senior Proposal Manager");
    h.get_by_label("Search role packs").focus();
    h.step();
    h.get_by_label("Search role packs").type_text("stig");
    settle(&mut h);
    h.get_by_label("Cleared Software Engineer");
    assert!(h.query_by_label("Senior Proposal Manager").is_none());
    h.get_by_label("Search role packs").type_text("qqq");
    settle(&mut h);
    h.get_by_label("No KG pack matches \"stigqqq\"");
    click(&mut h, "Close");
    assert!(h.query_by_label("Role KG Packs").is_none());
}

#[test]
fn a_blocked_machine_pauses_the_graph_before_reading_it() {
    let e = FakeEngine {
        system: SYSTEM_BLOCKED,
        ..engine()
    };
    let mut h = open(&e, "lucid-dark", WIDE);
    assert!(has(&h, "The knowledge graph is paused"));
    assert!(
        e.asked
            .lock()
            .expect("lock")
            .iter()
            .all(|(_, p, _)| p != "/api/personal/graph"),
        "no decrypt while paused"
    );
    click(&mut h, "Show what's using resources");
    h.get_by_label("Top processes by memory");
    click(&mut h, "Close");
    click(&mut h, "Re-check");
    assert_eq!(sent(&e, "/api/system?fresh=1").len(), 1);
}

/// The Knowledge view over 500 nodes on the reduced tier, which draws the 400 busiest.
fn capped(theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let nodes: Vec<String> = (0..500)
        .map(|i| {
            format!(
                r#"{{"id":"n{i}","name":"n{i}","kind":"interest","trust":"trusted","count":1}}"#
            )
        })
        .collect();
    let e = FakeEngine {
        graph: format!(
            r#"{{"ok":true,"data":{{"nodes":[{}],"edges":[],"facts":[]}}}}"#,
            nodes.join(",")
        ),
        ..engine()
    };
    let prefs = lucid_ui::areas::MemPrefs::from_entries(
        [("lucid.perfMode".to_owned(), "reduced".to_owned())].into(),
    );
    let mut shell = Shell::new(Box::new(e)).with_prefs(Box::new(prefs));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.ctx.all_styles_mut(|s| s.animation_time = 0.0);
    settle(&mut h);
    click(&mut h, "Knowledge graph");
    h
}

#[test]
fn a_capped_graph_says_how_many_it_draws() {
    assert!(has(&capped("lucid-dark", WIDE), "top 400 of 500 nodes"));
}

fn snap(
    results: &mut SnapshotResults,
    h: &mut Harness<'_, Shell>,
    row: &str,
    theme: &str,
    tag: &str,
) {
    let name = format!("KNOWLEDGE-{row}-after-{theme}-{tag}");
    // A toast floats at the top right for a moment, over the panel's head, as in the original.
    let mut boxes = collect_boxes(h);
    boxes.retain(|b| !b.name.contains("Dismiss notification"));
    if boxes
        .iter()
        .any(|b| b.name.contains("Filter graphs") || b.name.contains("Relate nodes"))
    {
        // An open menu lies over or just under the second row of the head.
        boxes.retain(|b| !["\"Data\"", "\"Packs\""].iter().any(|n| b.name.contains(n)));
    }
    let report = audit_boxes(&boxes, MIN_GAP);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name.as_str(), &SnapshotOptions::new().output_path(out));
    results.extend_harness(h);
}

/// One still per state, named after the first row it shows.
fn evidence(theme: &str, tag: &str) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let e = engine();
    let mut results = SnapshotResults::new();
    // The graph, a node's panel, and a search.
    let mut h = open(&e, theme, size);
    click(&mut h, "Rust");
    snap(&mut results, &mut h, "051", theme, tag);
    let mut h = open(&e, theme, size);
    h.get_by_label("Find a node").focus();
    h.step();
    h.get_by_label("Find a node").type_text("kube");
    settle(&mut h);
    snap(&mut results, &mut h, "005", theme, tag);
    // Relate mode with two picks.
    let mut h = open(&e, theme, size);
    relate_mode(&mut h);
    click(&mut h, "Rust");
    click(&mut h, "Kubernetes");
    snap(&mut results, &mut h, "056", theme, tag);
    let mut h = open(&e, theme, size);
    click(&mut h, "Graph views and tools");
    snap(&mut results, &mut h, "022", theme, tag);
    let mut h = open(&e, theme, size);
    picker(&mut h);
    snap(&mut results, &mut h, "078", theme, tag);
    let mut h = open(&e, theme, size);
    click(&mut h, "Data");
    snap(&mut results, &mut h, "026", theme, tag);
    let mut h = open(&e, theme, size);
    click(&mut h, "Packs");
    snap(&mut results, &mut h, "099", theme, tag);
    let mut h = open(&e, theme, size);
    click(&mut h, "Graph views and tools");
    h.get_by_label_contains("Code graph").click();
    settle(&mut h);
    snap(&mut results, &mut h, "023", theme, tag);
    let mut h = open(&e, theme, size);
    relate_mode(&mut h);
    click(&mut h, "Rust");
    click(&mut h, "Kubernetes");
    click(&mut h, "Relate");
    snap(&mut results, &mut h, "059", theme, tag);
    let mut h = open(&e, theme, size);
    picker(&mut h);
    h.get_by_label("Filter graphs").focus();
    h.step();
    h.get_by_label("Filter graphs").type_text("zzz");
    settle(&mut h);
    snap(&mut results, &mut h, "079", theme, tag);
    let mut h = open(&e, theme, size);
    click(&mut h, "Packs");
    h.get_by_label("Search role packs").focus();
    h.step();
    h.get_by_label("Search role packs").type_text("zzz");
    settle(&mut h);
    snap(&mut results, &mut h, "102", theme, tag);
    // 500 nodes settle against a wall-clock deadline, so their places differ by machine: the still
    // is written on request and never compared.
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        let mut h = capped(theme, size);
        snap(&mut results, &mut h, "047", theme, tag);
    }
    let blocked = FakeEngine {
        system: SYSTEM_BLOCKED,
        ..engine()
    };
    let mut h = open(&blocked, theme, size);
    snap(&mut results, &mut h, "020", theme, tag);
}

#[test]
fn evidence_dark_wide() {
    evidence("lucid-dark", "wide");
}

#[test]
fn evidence_dark_narrow() {
    evidence("lucid-dark", "narrow");
}

#[test]
fn evidence_light_wide() {
    evidence("lucid-light", "wide");
}

#[test]
fn evidence_light_narrow() {
    evidence("lucid-light", "narrow");
}

#[test]
fn a_chat_export_is_estimated_then_imported_the_chosen_way() {
    let e = engine();
    let mut dialogs = lucid_ui::areas::FakeDialogs::default();
    dialogs
        .script
        .push_back(lucid_ui::areas::FileDialogResult::Picked(
            "/home/u/export".into(),
        ));
    let mut shell = Shell::new(Box::new(e.clone())).with_dialogs(Box::new(dialogs));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(WIDE)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.ctx.all_styles_mut(|s| s.animation_time = 0.0);
    settle(&mut h);
    click(&mut h, "Knowledge graph");
    click(&mut h, "Data");
    click(&mut h, "Import chat history");
    assert!(has(&h, "Import 12 conversations?"));
    assert!(sent(&e, "/api/personal/import").is_empty(), "asks first");
    click(&mut h, "Quick (free)");
    assert_eq!(
        sent(&e, "/api/personal/import"),
        [serde_json::json!({ "path": "/home/u/export", "model": false })]
    );
    assert!(has(&h, "Import finished"));
}

#[test]
fn double_click_on_empty_canvas_fits_the_graph_again() {
    let e = engine();
    // Fast frames, so two presses land inside the double-click time.
    let mut h = open_at(&e, "lucid-dark", WIDE, 1.0 / 60.0);
    let fitted = h.get_by_label("Rust").rect().center();
    let empty = h.get_by_label("Kubernetes").rect().center() + egui::vec2(120.0, 0.0);
    h.drag_at(empty);
    h.step();
    h.hover_at(empty + egui::vec2(80.0, 60.0));
    h.step();
    h.drop_at(empty + egui::vec2(80.0, 60.0));
    settle(&mut h);
    let panned = h.get_by_label("Rust").rect().center();
    assert!(fitted.distance(panned) > 50.0, "{fitted} {panned}");
    for _ in 0..2 {
        h.drag_at(empty);
        h.drop_at(empty);
        h.step();
    }
    settle(&mut h);
    let again = h.get_by_label("Rust").rect().center();
    assert!(fitted.distance(again) < 1.0, "{fitted} {again}");
}

/// A node's relationships close up when one is removed.
#[test]
fn a_second_press_takes_no_second_relationship() {
    let mut e = engine();
    let one = r#"{"from":"a","to":"b","relation":"stores with"}"#;
    let more =
        r#",{"from":"a","to":"c","relation":"runs on"},{"from":"c","to":"a","relation":"hosts"}"#;
    e.graph = e.graph.replace(one, &format!("{one}{more}"));
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Rust");
    double_press::one_each(&mut h, "Remove", |_| {
        sent(&e, "/api/personal/unrelate").len()
    });
}

/// A node's facts close up when one is forgotten.
#[test]
fn a_second_press_forgets_no_second_fact() {
    let e = engine();
    let mut h = open(&e, "lucid-dark", WIDE);
    click(&mut h, "Rust");
    double_press::one_each(&mut h, "forget", |_| sent(&e, "/api/personal/forget").len());
}
