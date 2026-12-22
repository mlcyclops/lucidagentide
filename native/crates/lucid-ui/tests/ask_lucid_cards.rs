// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ask Lucid action cards against a fake engine: reply bodies from the real route and the pure
//! labels, detail rows and image card states from `native/fixtures/lucid-ui/ask_lucid/cards_golden.json`.
//! Each confirmed kind must make the renderer's call; nothing is called before Confirm.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::ask_lucid::AskLucid;
use lucid_ui::areas::ask_lucid::cards::{
    self, Action, Cards, ImageState, Kind, NO_IMAGE_MODEL_LINE, Risk, details, dropped_line,
    image_for_action, image_state,
};
use lucid_ui::areas::ask_lucid::wire::{Reply, parse_answer};
use lucid_ui::areas::{
    AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::{Value as Json, json};

const GOLDEN: &str = include_str!("../../../fixtures/lucid-ui/ask_lucid/cards_golden.json");
const WIDE: Vec2 = Vec2::new(900.0, 700.0);
const NARROW: Vec2 = Vec2::new(360.0, 700.0);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const SAVED: &str = "/home/a/.omp/ask-lucid/images/edit-1.png";

fn golden() -> Json {
    serde_json::from_str(GOLDEN).expect("golden parses")
}

fn body(case: &str) -> String {
    golden()[case]["body"].as_str().expect("body").to_owned()
}

/// Answers each path with its body (`{ok, data}` wrapped); an unknown path fails.
#[derive(Default)]
struct Fake {
    routes: HashMap<String, String>,
    calls: Mutex<Vec<EngineCall>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let r = self
            .routes
            .get(&call.path)
            .cloned()
            .ok_or_else(|| EngineError::Failed("down".to_owned()));
        self.calls.lock().expect("lock").push(call);
        reply(r);
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn new(ask: &str) -> Self {
        Self::default().route("/api/ask-lucid", body(ask))
    }

    fn route(mut self, path: &str, body: impl Into<String>) -> Self {
        self.routes.insert(path.to_owned(), body.into());
        self
    }

    fn data(self, path: &str, data: &Json) -> Self {
        self.route(path, json!({"ok": true, "data": data}).to_string())
    }

    /// The calls after the question, as (method, path, body JSON).
    fn after_ask(&self) -> Vec<(Method, String, Json)> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            // The question, the attachment policy and the suggestion reads are not the cards'.
            .filter(|c| {
                !matches!(
                    c.path.as_str(),
                    "/api/ask-lucid"
                        | "/api/ask-lucid/warm"
                        | "/api/attachments/policy"
                        | "/api/fleet/status"
                        | "/api/fleet/goal"
                        | "/api/kb/list"
                        | "/api/sessions"
                        | "/api/session/busy"
                )
            })
            .map(|c| {
                let b = c
                    .body
                    .as_deref()
                    .map_or(Json::Null, |b| serde_json::from_str(b).expect("json body"));
                (c.method, c.path.clone(), b)
            })
            .collect()
    }
}

struct App {
    panel: AskLucid,
    engine: Fake,
    requests: Requests,
    palette: &'static Palette,
}

fn panel(engine: Fake, palette: &'static Palette, size: Vec2) -> Harness<'static, App> {
    let app = App {
        panel: AskLucid::new(),
        engine,
        requests: Requests::default(),
        palette,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut App| {
            theme::apply(ui.ctx(), app.palette);
            let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine);
            app.panel.show(ui, &ctx);
        },
        app,
    );
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("Set things up");
    h.run();
    h.get_by_role_and_label(Role::Button, "Ask").click();
    h.run();
    h.run();
    h
}

fn has<S>(h: &Harness<'_, S>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn count<S>(h: &Harness<'_, S>, label: &str) -> usize {
    h.query_all_by_role_and_label(Role::Button, label).count()
}

fn click_nth<S>(h: &mut Harness<'_, S>, label: &str, n: usize) {
    h.query_all_by_role_and_label(Role::Button, label)
        .nth(n)
        .expect(label)
        .click();
    h.run();
    h.run();
}

fn disabled<S>(h: &Harness<'_, S>, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

#[test]
fn labels_details_and_notes_match_ts() {
    let g = golden();
    for c in g["details"].as_array().expect("details") {
        let a = Action::from_json(&c["action"]).expect("action");
        let want: Vec<(String, String)> = c["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| {
                (
                    r["label"].as_str().expect("l").to_owned(),
                    r["value"].as_str().expect("v").to_owned(),
                )
            })
            .collect();
        let got: Vec<(String, String)> = details(&a)
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        assert_eq!(got, want);
        assert_eq!(a.label, c["action"]["label"].as_str().expect("label"));
    }
    let kinds = [
        ("spawn_lane", Kind::SpawnLane),
        ("prompt_lane", Kind::PromptLane),
        ("add_orbit_task", Kind::AddOrbitTask),
        ("open_view", Kind::OpenView),
        ("set_setting", Kind::SetSetting),
        ("edit_image", Kind::EditImage),
    ];
    for (k, kind) in kinds {
        assert_eq!(kind.label(), g["kind_labels"][k]);
    }
    let risks = [
        ("low", Risk::Low),
        ("setting", Risk::Setting),
        ("write", Risk::Write),
        ("command", Risk::Command),
        ("external", Risk::External),
    ];
    for (k, risk) in risks {
        assert_eq!(risk.label(), g["risk_labels"][k]);
    }
    for c in g["dropped"].as_array().expect("dropped") {
        assert_eq!(dropped_line(c["n"].as_f64().expect("n")), c["line"]);
    }
    assert_eq!(NO_IMAGE_MODEL_LINE, g["no_model_line"]);
    assert_eq!(cards::IMAGE_MODELS_UNREAD_LINE, g["unread_line"]);
}

#[test]
fn image_card_states_match_ts() {
    let g = golden();
    for c in g["image_states"].as_array().expect("states") {
        let got = image_state(
            c["view"].as_object().map(|_| &c["view"]),
            c["saved"].as_str(),
        );
        let want = &c["state"];
        match got {
            ImageState::None { line, settings } => {
                assert_eq!(
                    (want["kind"].as_str(), line.as_str(), settings),
                    (
                        Some("none"),
                        want["line"].as_str().expect("line"),
                        want["settings"] == true
                    )
                );
            }
            ImageState::Choice { option, others } => {
                assert_eq!(want["kind"], "choice");
                assert_eq!(option.id, want["option"]["id"].as_str().expect("id"));
                assert_eq!(u64::try_from(others).ok(), want["others"].as_u64());
            }
            ImageState::Ask(o) => {
                assert_eq!(want["kind"], "ask");
                let ids: Vec<&str> = o.iter().map(|o| o.id.as_str()).collect();
                let want_ids: Vec<&str> = want["options"]
                    .as_array()
                    .expect("o")
                    .iter()
                    .filter_map(|o| o["id"].as_str())
                    .collect();
                assert_eq!(ids, want_ids);
            }
            _ => unreachable!(),
        }
    }
    for c in g["image_for_action"].as_array().expect("ifa") {
        let urls: Vec<String> = c["urls"]
            .as_array()
            .expect("urls")
            .iter()
            .filter_map(|u| u.as_str().map(str::to_owned))
            .collect();
        let got = image_for_action(&urls, c["n"].as_f64().expect("n"));
        let o = &c["out"];
        match got {
            Ok((data, mime)) => assert_eq!(
                (data.as_str(), mime.as_str()),
                (
                    o["data"].as_str().expect("d"),
                    o["mimeType"].as_str().expect("m")
                )
            ),
            Err(e) => assert_eq!(e, o["error"]),
        }
    }
}

#[test]
fn cards_show_and_nothing_runs_until_confirm() {
    let h = panel(Fake::new("with_actions"), theme::lucid_dark(), WIDE);
    assert!(has(&h, "I can start an agent and add a task."));
    for t in [
        "Start a fleet agent",
        "Add a Fleet Orbit task",
        "Open a view",
        "Starts agent work and runs a command",
        "Only changes what you see",
        "Start a docs agent",
        "Nobody is on the docs.",
        "command: cargo test",
        "Must deliver",
    ] {
        assert!(has(&h, t), "{t}");
    }
    assert_eq!(count(&h, "Confirm"), 3);
    assert_eq!(count(&h, "Dismiss"), 3);
    assert!(has(
        &h,
        "One proposed action was not shown: it was not valid, named something Lucid was not shown, or did not pass the security scan."
    ));
    assert_eq!(
        h.state().engine.after_ask().len(),
        0,
        "nothing runs without Confirm"
    );
}

#[test]
fn dismiss_removes_the_card() {
    let mut h = panel(Fake::new("with_actions"), theme::lucid_dark(), WIDE);
    click_nth(&mut h, "Dismiss", 0);
    assert_eq!(count(&h, "Confirm"), 2);
    assert!(!has(&h, "Start a docs agent"));
    assert_eq!(h.state().engine.after_ask().len(), 0);
}

#[test]
fn spawn_confirm_stages_the_first_prompt_and_opens_fleet() {
    let fake = Fake::new("with_actions")
        .data("/api/workspace", &json!({"current": "/w"}))
        .data(
            "/api/fleet/spawn",
            &json!({"ok": true, "lane": {"id": "l9", "name": "docs"}}),
        )
        .data("/api/fleet/queue", &json!({"ok": true, "queued": 1}));
    let mut h = panel(fake, theme::lucid_dark(), WIDE);
    click_nth(&mut h, "Confirm", 0);
    let calls = h.state().engine.after_ask();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        (calls[0].0, calls[0].1.as_str()),
        (Method::Get, "/api/workspace")
    );
    assert_eq!(calls[1].2, json!({"cwd": "/w", "name": "docs"}));
    assert_eq!(
        (calls[2].2["laneId"].as_str(), calls[2].2["text"].as_str()),
        (Some("l9"), Some("Write the README.\nKeep it short."))
    );
    assert_eq!(calls[2].2["stageId"].as_str().map(str::len), Some(32));
    assert!(has(
        &h,
        "Started agent \"docs\" and staged its first prompt. The Fleet view is open: the prompt runs there."
    ));
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Fleet));
    assert_eq!(
        count(&h, "Confirm"),
        2,
        "a confirmed card loses its buttons"
    );
}

#[test]
fn spawn_without_workspace_and_task_without_engine_fail() {
    let fake = Fake::new("with_actions").data("/api/workspace", &json!({"current": ""}));
    let mut h = panel(fake, theme::lucid_dark(), WIDE);
    click_nth(&mut h, "Confirm", 0);
    assert!(has(
        &h,
        "There is no workspace folder open to start an agent in."
    ));
    click_nth(&mut h, "Confirm", 0);
    assert!(has(
        &h,
        "The task could not be added: the engine did not answer."
    ));
    let calls = h.state().engine.after_ask();
    assert_eq!(
        calls.last().map(|c| c.1.as_str()),
        Some("/api/fleet/goal/task")
    );
    assert_eq!(
        calls.last().map(|c| c.2["checks"].clone()),
        Some(json!(["tests pass", "$ cargo test"]))
    );
}

#[test]
fn open_view_opens_the_area() {
    let mut h = panel(Fake::new("with_actions"), theme::lucid_dark(), WIDE);
    click_nth(&mut h, "Confirm", 2);
    assert!(has(&h, "Opened the fleet view."));
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Fleet));
}

#[test]
fn actions_only_reply_prompt_and_settings() {
    let fake = Fake::new("actions_only")
        .data(
            "/api/fleet/queue",
            &json!({"ok": false, "reason": "unknown agent"}),
        )
        .data(
            "/api/sessions/archive-policy",
            &json!({"policy": {"auto": false, "days": 30}}),
        )
        .data("/api/result-window", &json!({"setting": 8}));
    let mut h = panel(fake, theme::lucid_dark(), WIDE);
    assert!(has(
        &h,
        "Here is what I can set up. Nothing runs until you confirm it."
    ));
    click_nth(&mut h, "Confirm", 0);
    assert!(has(&h, "The prompt could not be staged: unknown agent."));
    click_nth(&mut h, "Confirm", 0);
    assert!(has(
        &h,
        "Auto-archive old sessions is now on. You can change it back in Settings."
    ));
    click_nth(&mut h, "Confirm", 0);
    assert!(has(
        &h,
        "Tool output window is now 8. You can change it back in Settings."
    ));
    let calls = h.state().engine.after_ask();
    let paths: Vec<_> = calls.iter().map(|c| (c.0, c.1.as_str())).collect();
    assert_eq!(
        paths,
        [
            (Method::Post, "/api/fleet/queue"),
            (Method::Get, "/api/sessions/archive-policy"),
            (Method::Post, "/api/sessions/archive-policy"),
            (Method::Post, "/api/result-window")
        ]
    );
    assert_eq!(calls[2].2, json!({"auto": true, "days": 30}));
    assert_eq!(calls[3].2, json!({"setting": 8.0}));
}

#[test]
fn edit_card_without_models_points_to_settings() {
    let fake = Fake::new("edit_image").data("/api/image/models", &json!({"options": []}));
    let mut h = panel(fake, theme::lucid_dark(), WIDE);
    assert!(has(&h, NO_IMAGE_MODEL_LINE));
    assert!(has(&h, "Sends your image to an outside model"));
    assert!(disabled(&h, "Confirm"));
    click_nth(&mut h, "Open Settings", 0);
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Settings));
}

/// The cards of one reply drawn alone, with the image of their question.
struct Alone {
    cards: Cards,
    engine: Fake,
    requests: Requests,
    palette: &'static Palette,
    notes: Vec<String>,
}

fn alone(engine: Fake, palette: &'static Palette, size: Vec2) -> Harness<'static, Alone> {
    alone_with(
        &parse_answer(&body("edit_image")).reply.expect("reply"),
        engine,
        palette,
        size,
    )
}

fn alone_with(
    reply: &Reply,
    engine: Fake,
    palette: &'static Palette,
    size: Vec2,
) -> Harness<'static, Alone> {
    let app = Alone {
        cards: Cards::new(reply, vec![PNG.to_owned()]).expect("cards"),
        engine,
        requests: Requests::default(),
        palette,
        notes: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut Alone| {
            theme::apply(ui.ctx(), app.palette);
            let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine);
            let now = ui.input(|i| i.time);
            if let Some(n) = app.cards.ui(ui, &ctx, now) {
                app.notes.push(n);
            }
        },
        app,
    );
    h.run();
    h.run();
    h
}

fn two_models() -> Fake {
    let opt = |id: &str, rec: bool| json!({"id": id, "label": format!("Model {id}"), "provider": "openai", "why": format!("Why {id}"), "recommended": rec});
    Fake::default()
        .data("/api/image/models", &json!({"options": [opt("a", true), opt("b", false)]}))
        .data("/api/image/edit", &json!({"ok": true, "path": SAVED, "mimeType": "image/png", "model": "gpt-image-1", "provider": "openai"}))
}

#[test]
fn edit_card_picks_a_model_and_shows_the_saved_file() {
    let mut h = alone(two_models(), theme::lucid_dark(), WIDE);
    assert!(has(
        &h,
        "Pick the image model for this edit. LUCID remembers your pick."
    ));
    assert!(has(&h, "Recommended"));
    h.get_by_role_and_label(Role::RadioButton, "Model b")
        .click();
    h.run();
    click_nth(&mut h, "Confirm", 0);
    let calls = h.state().engine.after_ask();
    let edit = calls.last().expect("edit");
    assert_eq!(edit.1, "/api/image/edit");
    assert_eq!(edit.2["modelId"], "b");
    assert_eq!(edit.2["prompt"], "Make the sky blue");
    assert_eq!(edit.2["image"]["mimeType"], "image/png");
    assert!(has(&h, "Edited with OpenAI (gpt-image-1). Saved to:"));
    assert!(has(&h, SAVED));
    assert_eq!(h.state().notes, [cards::saved_note(SAVED)]);
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Preview));
    click_nth(&mut h, "Copy path", 0);
    assert!(has(&h, "Copied"));
}

#[test]
fn edit_card_remembers_the_pick() {
    let mut h = alone(two_models(), theme::lucid_dark(), WIDE);
    h.get_by_role_and_label(Role::RadioButton, "Model b")
        .click();
    h.run();
    click_nth(&mut h, "Confirm", 0);
    // A second card of the same reply in the same window reads the remembered model.
    let reply = parse_answer(&body("edit_image")).reply.expect("reply");
    h.state_mut().cards = Cards::new(&reply, vec![PNG.to_owned()]).expect("cards");
    h.run();
    h.run();
    assert!(has(&h, "Uses Model b"));
    assert_eq!(count(&h, "Change"), 1);
}

fn evidence_panel(row: &str, case: &str, theme_id: &str, size: Vec2) -> SnapshotResults {
    let palette = theme::palette(theme_id).expect("theme");
    let fake = Fake::new(case).data("/api/image/models", &json!({"options": []}));
    let mut h = panel(fake, palette, size);
    snap(&mut h, row, theme_id, size)
}

fn snap<S>(h: &mut Harness<'_, S>, row: &str, theme_id: &str, size: Vec2) -> SnapshotResults {
    let width = if size.x > 500.0 { "wide" } else { "narrow" };
    let name = format!("{row}-after-{theme_id}-{width}");
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
    h.take_snapshot_results()
}

#[test]
fn evidence_snapshots() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in [WIDE, NARROW] {
            results.extend(evidence_panel("ASK-079", "with_actions", theme_id, size));
            results.extend(evidence_panel("ASK-089", "edit_image", theme_id, size));
            let palette = theme::palette(theme_id).expect("theme");
            let mut h = alone(two_models(), palette, size);
            click_nth(&mut h, "Confirm", 0);
            results.extend(snap(&mut h, "ASK-090", theme_id, size));
        }
    }
    results.unwrap();
}

#[test]
fn ui_pref_settings_post_engine_prefs() {
    let set = |key: &str, value: &str| json!({"id": "a1", "kind": "set_setting", "label": "Set", "why": "", "risk": "setting", "params": {"key": key, "value": value}});
    let reply = Reply {
        actions: vec![
            set("season.follow", "off"),
            set("season.theme", "halloween"),
            set("suggest.enabled", "off"),
            set("theme", "dark"),
        ],
        ..Reply::default()
    };
    let fake = Fake::default().data("/api/ui/prefs", &json!({"prefs": {}}));
    let mut h = alone_with(&reply, fake, theme::lucid_dark(), WIDE);
    for _ in 0..4 {
        click_nth(&mut h, "Confirm", 0);
    }
    let bodies: Vec<Json> = h
        .state()
        .engine
        .after_ask()
        .into_iter()
        .map(|c| c.2)
        .collect();
    assert_eq!(
        bodies,
        [
            json!({"key": "lucid.season.auto", "value": null}),
            json!({"key": "lucid.season.pick", "value": "halloween"}),
            json!({"key": "lucid.suggest.enabled", "value": "0"})
        ]
    );
    assert!(has(
        &h,
        "Holiday theme is now halloween. You can change it back in Settings."
    ));
    assert!(has(
        &h,
        "Color theme cannot be changed from here yet. Change it in Settings."
    ));
}
