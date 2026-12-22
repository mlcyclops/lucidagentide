// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet grid's New agent form against a fake engine: snapshot evidence and a box audit in
//! Lucid Dark and Lucid Light, wide and narrow, plus the `submitSpawn` behaviors.

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_empty.json");
const BOARDS_NONE: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");
const CONFIG: &str = include_str!("../../../fixtures/lucid-ui/fleet/spawn/config.json");
const WORKSPACE: &str = r#"{"ok":true,"data":{"current":"/home/me/projects/lucidagentide","name":"lucidagentide","isGit":true,"recent":[]}}"#;
const NO_WORKSPACE: &str =
    r#"{"ok":true,"data":{"current":"","name":"","isGit":false,"recent":[]}}"#;
const HELD: &str = "system CPU has been at 93% for 34s (held 90%+ for 30s is not a burst) - let the current work drain before adding an agent";
const OK: &str = r#"{"ok":true,"data":{"ok":true,"lane":{"id":"l9"}}}"#;
const URL: &str = "https://github.com/acme/widgets.git";
const PAT: &str = "ghp_test_not_real";
const VAULT_LIST: &str =
    r#"{"ok":true,"data":{"status":{"custody":"os","state":"ok"},"entries":[]}}"#;
const PUT_OK: &str = r#"{"ok":true,"data":{"ref":"git_pat_github_com"}}"#;
const PUT_FAIL: &str = r#"{"ok":false,"error":"the secret was not stored: disk full"}"#;

fn refused(reason: &str) -> String {
    json!({"ok": true, "data": {"ok": false, "reason": reason}}).to_string()
}

/// One recorded call: path and body.
type Asked = (String, Option<String>);

/// Answers from a fixed table and records every call. A `None` spawn reply is held unanswered.
#[derive(Debug)]
struct FakeEngine {
    workspace: &'static str,
    put: &'static str,
    spawn: Option<String>,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.asked
            .lock()
            .expect("lock")
            .push((call.path.clone(), call.body.clone()));
        let body = match (call.method, call.path.as_str()) {
            (Method::Get, "/api/fleet/status") => EMPTY.to_owned(),
            (Method::Get, "/api/fleet/boards") => BOARDS_NONE.to_owned(),
            (Method::Get, "/api/workspace") => self.workspace.to_owned(),
            (Method::Get, "/api/vault/list") => VAULT_LIST.to_owned(),
            (Method::Post, "/api/vault/put") => self.put.to_owned(),
            (Method::Get, "/api/config") => CONFIG.to_owned(),
            (Method::Post, "/api/fleet/spawn") => match &self.spawn {
                Some(b) => b.clone(),
                None => return,
            },
            other => panic!("unexpected call {other:?}"),
        };
        reply(Ok::<_, EngineError>(body));
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    area: Box<dyn Area>,
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
}

fn harness(
    theme_id: &str,
    size: Vec2,
    workspace: &'static str,
    spawn: Option<String>,
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area(),
        engine: FakeEngine {
            workspace,
            put: PUT_OK,
            spawn,
            asked: Arc::default(),
        },
        palette,
        applied: false,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            let requests = Requests::default();
            if !s.applied {
                theme::apply(ui.ctx(), s.palette);
                s.applied = true;
            }
            let ctx = AreaCtx::new(s.palette, &requests, &s.engine);
            egui::Frame::new()
                .fill(s.palette.color("bg-1").unwrap_or_default())
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    s.area.ui(ui, &ctx);
                });
        },
        state,
    );
    h.run();
    h.get_by_label("+ Agent").click();
    h.run();
    h
}

/// Focuses the field named `label` and types `text`.
fn type_into(h: &mut Harness<'_, State>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.get_by_label(label).type_text(text);
    h.run();
}

/// Expands "Clone from a URL" and types `url` into it.
fn type_url(h: &mut Harness<'_, State>, url: &str) {
    h.get_by_label("Clone from a URL").click();
    h.run();
    type_into(
        h,
        "A GitHub, GitLab or Azure DevOps repository URL to clone",
        url,
    );
    h.run();
}

fn spawn_bodies(h: &Harness<'_, State>) -> Vec<Value> {
    h.state()
        .engine
        .asked
        .lock()
        .expect("lock")
        .iter()
        .filter(|(p, _)| p == "/api/fleet/spawn")
        .map(|(_, b)| serde_json::from_str(b.as_deref().unwrap_or("")).expect("json body"))
        .collect()
}

fn click_spawn(h: &mut Harness<'_, State>) {
    h.get_by_label("Spawn").click();
    h.run();
}

fn evidence(row: &str, theme_id: &str, tag: &str) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let mut h = harness(theme_id, size, WORKSPACE, Some(refused(HELD)));
    if row == "111" {
        type_url(&mut h, URL);
        type_into(
            &mut h,
            "Personal access token for this repository host",
            PAT,
        );
        h.run();
        click_spawn(&mut h);
    }
    // Park the pointer on the title so no hover or cursor covers the form.
    h.get_by_label("LUCID Fleet").hover();
    h.run();
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

#[test]
fn spawn_form_lucid_dark_wide() {
    evidence("105", "lucid-dark", "wide");
}

#[test]
fn spawn_form_lucid_dark_narrow() {
    evidence("105", "lucid-dark", "narrow");
}

#[test]
fn spawn_form_lucid_light_wide() {
    evidence("105", "lucid-light", "wide");
}

#[test]
fn spawn_form_lucid_light_narrow() {
    evidence("105", "lucid-light", "narrow");
}

#[test]
fn spawn_refused_lucid_dark_wide() {
    evidence("111", "lucid-dark", "wide");
}

#[test]
fn spawn_refused_lucid_dark_narrow() {
    evidence("111", "lucid-dark", "narrow");
}

#[test]
fn spawn_refused_lucid_light_wide() {
    evidence("111", "lucid-light", "wide");
}

#[test]
fn spawn_refused_lucid_light_narrow() {
    evidence("111", "lucid-light", "narrow");
}

#[test]
fn spawn_prefills_folder_and_model_from_the_engine() {
    let h = harness("lucid-dark", WIDE, WORKSPACE, None);
    let folder = h.get_by_label("The folder this agent works in");
    assert_eq!(
        folder.value().as_deref(),
        Some("/home/me/projects/lucidagentide")
    );
    assert!(folder.is_focused(), "focus moves into the form");
    h.get_by_label("The model this agent runs");
}

#[test]
fn spawn_posts_the_bridge_body_and_clears_the_token() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(refused(HELD)));
    type_url(&mut h, URL);
    type_into(
        &mut h,
        "Personal access token for this repository host",
        PAT,
    );
    type_into(&mut h, "A name for this agent", "scout");
    h.get_by_label("Own worktree").click();
    h.run();
    click_spawn(&mut h);
    assert_eq!(
        spawn_bodies(&h),
        [
            json!({"cwd": "/home/me/projects/lucidagentide", "model": "anthropic/claude-opus-5-5", "name": "scout", "repoUrl": URL, "pat": PAT, "worktree": true})
        ]
    );
    // Remember is on: the token is vaulted under its host before the spawn.
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    let order: Vec<&str> = asked
        .iter()
        .map(|(p, _)| p.as_str())
        .filter(|p| p.contains("put") || p.contains("spawn"))
        .collect();
    assert_eq!(order, ["/api/vault/put", "/api/fleet/spawn"]);
    let put: Value = serde_json::from_str(
        asked
            .iter()
            .find(|(p, _)| p == "/api/vault/put")
            .and_then(|(_, b)| b.as_deref())
            .expect("put"),
    )
    .expect("json");
    assert_eq!(
        put,
        json!({"ref": "git_pat_github_com", "kind": "apikey", "value": PAT, "label": "GitHub token (github.com)"})
    );
    // The refusal is the engine's words; the token field is empty after the attempt.
    h.get_by_label(HELD);
    let pat = h.get_by_label("Personal access token for this repository host");
    assert_eq!(pat.value().as_deref(), Some(""));
}

#[test]
fn spawn_ssh_remote_hides_the_token_row() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, None);
    type_url(&mut h, "git@github.com:acme/widgets.git");
    assert!(
        h.query_by_label("Personal access token for this repository host")
            .is_none()
    );
    h.get_by_label("Clone into");
}

#[test]
fn spawn_checks_before_posting() {
    let mut h = harness("lucid-dark", WIDE, NO_WORKSPACE, Some(OK.into()));
    click_spawn(&mut h);
    h.get_by_label("Pick the folder the agent works in, or paste a repo URL to clone.");
    type_url(&mut h, "just words");
    h.get_by_label("Not a repo URL. Paste an https:// link, or a git@host:org/repo remote.");
    click_spawn(&mut h);
    h.get_by_label(
        "That is not a repo URL. Paste an https:// link, or a git@host:org/repo remote.",
    );
    assert_eq!(spawn_bodies(&h), Vec::<Value>::new());
}

#[test]
fn spawn_success_closes_the_form_and_refreshes() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    let before = h.state().engine.asked.lock().expect("lock").len();
    click_spawn(&mut h);
    assert!(h.query_by_label("The folder this agent works in").is_none());
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    assert!(
        asked[before..]
            .iter()
            .any(|(p, _)| p == "/api/fleet/status"),
        "status polled at once"
    );
}

#[test]
fn spawn_shows_its_phases() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, None);
    type_url(&mut h, URL);
    click_spawn(&mut h);
    h.get_by_label("Cloning\u{2026}");
    for _ in 0..90 {
        h.step();
    }
    h.get_by_label("Still spawning\u{2026}");
    assert!(
        h.query_by_label_contains("Taking longer than usual")
            .is_some()
    );
}

#[test]
fn spawn_esc_closes_and_x_closes() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, None);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("The folder this agent works in").is_none());
    assert!(
        h.get_by_label("+ Agent").is_focused(),
        "focus returns to + Agent"
    );
    h.get_by_label("+ Agent").click();
    h.run();
    h.get_by_label("Close the new-agent form").click();
    h.run();
    assert!(h.query_by_label("The folder this agent works in").is_none());
}

#[test]
fn spawn_token_not_saved_leads_the_refusal() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(refused(HELD)));
    h.state_mut().engine.put = PUT_FAIL;
    type_url(&mut h, URL);
    type_into(
        &mut h,
        "Personal access token for this repository host",
        PAT,
    );
    click_spawn(&mut h);
    h.get_by_label(&format!(
        "Token not saved (the secret was not stored: disk full) - used for this clone only. {HELD}"
    ));
    // Unticking Remember sends no put at all.
    h.state_mut().engine.asked.lock().expect("lock").clear();
    type_into(
        &mut h,
        "Personal access token for this repository host",
        PAT,
    );
    h.get_by_label("Remember this token").click();
    h.run();
    click_spawn(&mut h);
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    assert!(!asked.iter().any(|(p, _)| p == "/api/vault/put"));
}
