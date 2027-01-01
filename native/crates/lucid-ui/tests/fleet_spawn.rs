// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet grid's New agent form against a fake engine: snapshot evidence and a box audit in
//! Lucid Dark and Lucid Light, wide and narrow, plus the `submitSpawn` behaviors.

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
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
const ASKSAGE_OFF: &str = r#"{"ok":true,"data":{"configured":false,"only":false}}"#;
const ASKSAGE_ONLY: &str = r#"{"ok":true,"data":{"configured":true,"only":true}}"#;
const MANAGED_OFF: &str = r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#;
const MANAGED_ONLY: &str = r#"{"ok":true,"data":{"managed":true,"asksageOnly":true}}"#;
const READ_FAILED: &str = r#"{"ok":false,"error":"settings unreadable"}"#;
const AUTH_NONE: &str = r#"{"ok":true,"data":{"gateway":[],"majors":[],"others":[]}}"#;
const AUTH_CLAUDE: &str = r#"{"ok":true,"data":{"gateway":[],"majors":[{"id":"anthropic","oauthActive":true,"keySet":false}],"others":[]}}"#;
const NO_LOCALS: &str = r#"{"ok":true,"data":{"providers":[]}}"#;
const ENCLAVE: &str = r#"{"ok":true,"data":{"providers":[{"id":"p1","ompProvider":"dgx","enabled":true,"enclave":true,"models":[]}]}}"#;
/// Main on a direct model, beside a gateway, an enclave and an API-only Claude model.
const MIXED: &str = r#"{"ok":true,"data":[{"id":"model","currentValue":"anthropic/claude-opus-5-5","options":[{"value":"anthropic/claude-opus-5-5","name":"Opus 5.5"},{"value":"anthropic/claude-sonnet-5","name":"Sonnet 5"},{"value":"anthropic/claude-fable-5","name":"Fable 5"},{"value":"asksage-openai/gpt-6","name":"Gateway GPT"},{"value":"dgx/llama","name":"Enclave Llama"}]}]}"#;
const GOV: &str = "asksage-openai/gpt-6";
const NO_POLICY: &str = "The lockdown setting could not be read. LUCID will try again.";
const NONE_ALLOWED: &str = "No allowed model. Check your providers and CUI lockdown.";

fn refused(reason: &str) -> String {
    json!({"ok": true, "data": {"ok": false, "reason": reason}}).to_string()
}

/// One recorded call: path and body.
type Asked = (String, Option<String>);

/// Answers from a fixed table and records every call. A `None` spawn reply is held unanswered.
struct FakeEngine {
    workspace: &'static str,
    /// The `/api/asksage` answer (its `only` is the user's CUI lockdown).
    asksage: &'static str,
    /// The `/api/managed` answer (its `asksageOnly` is the org's lock).
    managed: &'static str,
    locals: &'static str,
    auth: &'static str,
    config: &'static str,
    /// Paths whose replies wait for [`release`].
    hold: Vec<&'static str>,
    held: Mutex<Vec<(Method, String, EngineReply)>>,
    spawn: Option<String>,
    /// The `/api/fleet/status` answer.
    status: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.asked
            .lock()
            .expect("lock")
            .push((call.path.clone(), call.body.clone()));
        if self.hold.contains(&call.path.as_str()) {
            self.held
                .lock()
                .expect("lock")
                .push((call.method, call.path, reply));
            return;
        }
        let Some(body) = self.answer(call.method, &call.path) else {
            return;
        };
        reply(Ok::<_, EngineError>(body));
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl FakeEngine {
    /// The table; `None` holds a spawn unanswered.
    fn answer(&self, method: Method, path: &str) -> Option<String> {
        Some(match (method, path) {
            (Method::Get, "/api/fleet/status") => self.status.clone(),
            (Method::Post, "/api/fleet/watch") => r#"{"ok":true,"data":{}}"#.to_owned(),
            (Method::Get, p) if p.starts_with("/api/fleet/transcript") => {
                r#"{"ok":true,"data":[]}"#.to_owned()
            }
            (Method::Get, "/api/fleet/boards") => BOARDS_NONE.to_owned(),
            (Method::Get, "/api/workspace") => self.workspace.to_owned(),
            (Method::Get, "/api/config") => self.config.to_owned(),
            (Method::Get, "/api/config?fresh=1") => CONFIG.to_owned(),
            (Method::Get, "/api/asksage") => self.asksage.to_owned(),
            (Method::Get, "/api/managed") => self.managed.to_owned(),
            (Method::Get, "/api/local-providers") => self.locals.to_owned(),
            (Method::Get, "/api/auth") => self.auth.to_owned(),
            (Method::Post, "/api/fleet/spawn") => self.spawn.clone()?,
            other => panic!("unexpected call {other:?}"),
        })
    }
}

/// Answers every held call, then runs a frame.
fn release(h: &mut Harness<'_, State>) {
    let held = std::mem::take(&mut *h.state().engine.held.lock().expect("lock"));
    for (method, path, reply) in held {
        let body = h.state().engine.answer(method, &path).expect("body");
        reply(Ok(body));
    }
    h.run();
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
    harness_with(theme_id, size, workspace, spawn, |_| {})
}

fn harness_with(
    theme_id: &str,
    size: Vec2,
    workspace: &'static str,
    spawn: Option<String>,
    tune: impl FnOnce(&mut FakeEngine),
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area(),
        engine: FakeEngine {
            workspace,
            asksage: ASKSAGE_OFF,
            managed: MANAGED_OFF,
            locals: NO_LOCALS,
            auth: AUTH_NONE,
            config: CONFIG,
            hold: Vec::new(),
            held: Mutex::default(),
            spawn,
            status: EMPTY.to_owned(),
            asked: Arc::default(),
        },
        palette,
        applied: false,
    };
    let mut state = state;
    tune(&mut state.engine);
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            let requests = Requests::default();
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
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
            json!({"cwd": "/home/me/projects/lucidagentide", "model": "anthropic/claude-opus-5-5", "name": "scout", "repoUrl": URL, "pat": PAT, "patHost": "github.com", "worktree": true})
        ]
    );
    // Nothing is stored: the only write is the spawn.
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    assert!(
        !asked.iter().any(|(p, _)| p.starts_with("/api/vault")),
        "{asked:?}"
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

/// The form over [`MIXED`], its settings set by `tune`.
fn mixed(tune: impl FnOnce(&mut FakeEngine)) -> Harness<'static, State> {
    harness_with("lucid-dark", WIDE, WORKSPACE, Some(OK.into()), |e| {
        e.config = MIXED;
        tune(e);
    })
}

/// Opens the model box and says which of `names` it offers.
fn offered(h: &mut Harness<'_, State>, names: &[&'static str]) -> Vec<&'static str> {
    h.get_by_label("The model this agent runs").click();
    h.run();
    names
        .iter()
        .copied()
        .filter(|n| h.query_all_by_label(n).count() > 0)
        .collect()
}

const NAMES: [&str; 5] = [
    "Opus 5.5",
    "Sonnet 5",
    "Fable 5",
    "Gateway GPT",
    "Enclave Llama",
];

#[test]
fn spawn_lockdown_offers_only_allowed_models() {
    let mut h = mixed(|e| {
        e.asksage = ASKSAGE_ONLY;
        e.locals = ENCLAVE;
    });
    assert_eq!(offered(&mut h, &NAMES), ["Gateway GPT", "Enclave Llama"]);
    h.get_all_by_label("Enclave Llama")
        .last()
        .expect("option")
        .click();
    h.run();
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["model"], "dgx/llama");

    // An enclave host never widens the org's lock.
    let mut h = mixed(|e| {
        e.managed = MANAGED_ONLY;
        e.locals = ENCLAVE;
    });
    assert_eq!(offered(&mut h, &NAMES), ["Gateway GPT"]);
}

#[test]
fn spawn_hides_a_claude_model_that_needs_an_account() {
    let mut h = mixed(|_| {});
    assert_eq!(
        offered(&mut h, &NAMES),
        ["Opus 5.5", "Sonnet 5", "Gateway GPT", "Enclave Llama"]
    );
    let mut h = mixed(|e| e.auth = AUTH_CLAUDE);
    assert_eq!(offered(&mut h, &NAMES), NAMES);
}

#[test]
fn spawn_lockdown_does_not_start_on_mains_direct_model() {
    let mut h = mixed(|e| e.asksage = ASKSAGE_ONLY);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["model"], GOV);
}

#[test]
fn spawn_lockdown_drops_a_remembered_direct_model() {
    let mut h = mixed(|_| {});
    h.get_by_label("The model this agent runs").click();
    h.run();
    h.get_all_by_label("Sonnet 5")
        .last()
        .expect("option")
        .click();
    h.run();
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["model"], "anthropic/claude-sonnet-5");
    // Lockdown goes on, and the form opens again with that model remembered.
    h.state_mut().engine.asksage = ASKSAGE_ONLY;
    h.get_by_label("+ Agent").click();
    h.run();
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[1]["model"], GOV);
}

#[test]
fn spawn_lockdown_without_an_allowed_model_sends_nothing() {
    let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, Some(OK.into()), |e| {
        e.asksage = ASKSAGE_ONLY;
    });
    h.get_by_label(NONE_ALLOWED);
    click_spawn(&mut h);
    h.get_by_label("The folder this agent works in").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(spawn_bodies(&h), Vec::<Value>::new());
}

#[test]
fn spawn_waits_for_the_lockdown_setting() {
    let held = |e: &mut FakeEngine| {
        e.asksage = ASKSAGE_ONLY;
        e.hold = vec!["/api/asksage"];
    };
    let mut h = mixed(held);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h), Vec::<Value>::new());
    release(&mut h);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["model"], GOV);

    // On a form of its own: an open model box may cover Spawn.
    let mut h = mixed(held);
    assert_eq!(offered(&mut h, &NAMES), Vec::<&str>::new());
}

#[test]
fn spawn_sends_nothing_while_the_lockdown_setting_is_unreadable() {
    let mut h = mixed(|e| e.asksage = READ_FAILED);
    h.get_by_label(NO_POLICY);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h), Vec::<Value>::new());
    // The setting is read again every 10 s; each step is 0.25 s.
    h.state_mut().engine.asksage = ASKSAGE_OFF;
    h.run_steps(45);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["model"], "anthropic/claude-opus-5-5");
}

#[test]
fn spawn_waits_for_the_models() {
    let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, Some(OK.into()), |e| {
        e.hold = vec!["/api/config"];
    });
    type_url(&mut h, URL);
    type_into(
        &mut h,
        "Personal access token for this repository host",
        PAT,
    );
    click_spawn(&mut h);
    assert_eq!(
        spawn_bodies(&h),
        Vec::<Value>::new(),
        "Spawn waits for the model list"
    );
    release(&mut h);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["model"], "anthropic/claude-opus-5-5");
}

/// `docs/parity/lean-start.md`: the form does not wait for omp.
#[test]
fn spawn_is_ready_before_omp_has_given_its_models() {
    // Nothing known yet, and one model from an earlier run.
    for (config, first) in [
        (r#"{"ok":true,"data":[],"asOf":0}"#, Value::Null),
        (
            r#"{"ok":true,"asOf":1,"data":[{"id":"model","currentValue":"a/old","options":[{"value":"a/old","name":"Old"}]}]}"#,
            "a/old".into(),
        ),
    ] {
        for wait in [false, true] {
            let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, Some(OK.into()), |e| {
                e.config = config;
                e.hold = vec!["/api/config?fresh=1"];
            });
            if wait {
                release(&mut h);
            }
            click_spawn(&mut h);
            let model = spawn_bodies(&h)[0]["model"].clone();
            // omp's own list takes the place of the old one.
            let own: Value = "anthropic/claude-opus-5-5".into();
            assert_eq!(model, if wait { own } else { first.clone() });
        }
    }
}

#[test]
fn spawn_enter_uses_the_url_typed_in_the_same_frame() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    type_url(&mut h, URL);
    type_into(
        &mut h,
        "Personal access token for this repository host",
        PAT,
    );
    h.get_by_label("A GitHub, GitLab or Azure DevOps repository URL to clone")
        .focus();
    h.run();
    // Past the harness's queue, which gives every event a frame of its own.
    h.input_mut().events.extend([
        egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        },
        egui::Event::Text("https://gitlab.com/team/app.git".into()),
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.step();
    h.run();
    // The token typed for github.com stays with that host: this Enter says so and sends nothing.
    assert_eq!(spawn_bodies(&h), Vec::<Value>::new());
    h.get_by_label("Token cleared: it was typed for github.com.");
    click_spawn(&mut h);
    let body = &spawn_bodies(&h)[0];
    assert_eq!(body["repoUrl"], "https://gitlab.com/team/app.git");
    assert_eq!(body.get("pat"), None);
}

const REPO_FIELD: &str = "A GitHub, GitLab or Azure DevOps repository URL to clone";
const TOKEN_FIELD: &str = "Personal access token for this repository host";

/// Replaces the whole URL with `url`.
fn retype_url(h: &mut Harness<'_, State>, url: &str) {
    h.get_by_label(REPO_FIELD).focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    h.get_by_label(REPO_FIELD).type_text(url);
    h.run();
}

#[test]
fn spawn_token_belongs_to_the_host_it_was_typed_for() {
    for (other, host_after) in [
        ("https://gitlab.com/team/app.git", true),
        ("git@github.com:acme/widgets.git", false),
    ] {
        let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
        type_url(&mut h, URL);
        type_into(&mut h, TOKEN_FIELD, PAT);
        retype_url(&mut h, other);
        if host_after {
            let pat = h.get_by_label(TOKEN_FIELD);
            assert_eq!(pat.value().as_deref(), Some(""), "{other}");
        }
        h.get_by_label("Token cleared: it was typed for github.com.");
        click_spawn(&mut h);
        assert_eq!(spawn_bodies(&h)[0].get("pat"), None, "{other}");
    }
}

#[test]
fn spawn_token_stays_while_the_host_is_typed_again() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    type_url(&mut h, URL);
    type_into(&mut h, TOKEN_FIELD, PAT);
    // Half a host names no other one.
    retype_url(&mut h, "https://github.c");
    assert!(h.query_by_label_contains("Token cleared").is_none());
    retype_url(&mut h, URL);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["pat"], PAT);
}

#[test]
fn spawn_cleared_token_note_goes_when_one_is_typed_again() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    type_url(&mut h, URL);
    type_into(&mut h, TOKEN_FIELD, PAT);
    retype_url(&mut h, "https://gitlab.com/team/app.git");
    h.get_by_label("Token cleared: it was typed for github.com.");
    type_into(&mut h, TOKEN_FIELD, PAT);
    assert!(h.query_by_label_contains("Token cleared").is_none());
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["patHost"], "gitlab.com");
}

#[test]
fn spawn_clicking_the_words_toggles_the_box() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    type_url(&mut h, URL);
    h.get_by_label("Own worktree: this agent gets a new branch and its own copy of the repo, so it runs beside other agents here. I accept that merging it back can conflict.").click();
    h.run();
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["worktree"], true);
}

#[test]
fn spawn_refuses_an_address_whose_host_reads_two_ways() {
    for url in [
        r"https://evil.example\@github.com/a/b",
        "https://evil.example?@github.com/a/b",
        "https://evil.example#@github.com/a/b",
        "https://github.com./a/b",
        "https://127.1/a/b",
    ] {
        let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
        type_url(&mut h, url);
        assert!(h.query_by_label(TOKEN_FIELD).is_none(), "{url}");
        click_spawn(&mut h);
        h.get_by_label(
            "That is not a repo URL. Paste an https:// link, or a git@host:org/repo remote.",
        );
        assert_eq!(spawn_bodies(&h), Vec::<Value>::new(), "{url}");
    }
}

#[test]
fn spawn_repo_field_shows_the_url_placeholder() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, None);
    h.get_by_label("Clone from a URL").click();
    h.run();
    // `fleet_grid.ts:2687`.
    assert_eq!(
        h.get_by_label("A GitHub, GitLab or Azure DevOps repository URL to clone")
            .accesskit_node()
            .placeholder(),
        Some("https://github.com/org/repo.git or git@github.com:org/repo.git")
    );
}

/// The empty repo field with its placeholder, "Clone from a URL" expanded.
#[test]
fn spawn_repo_placeholder_stills() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (tag, size) in [("wide", WIDE), ("narrow", NARROW)] {
            let name = format!("WORKSPACE-309-after-{theme_id}-{tag}");
            let mut h = harness(theme_id, size, WORKSPACE, None);
            h.get_by_label("Clone from a URL").click();
            h.run();
            h.get_by_label("A GitHub, GitLab or Azure DevOps repository URL to clone")
                .scroll_to_me();
            h.run();
            h.get_by_label("LUCID Fleet").hover();
            h.run();
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{name}: {report:?}");
            results.extend_harness(&mut h);
        }
    }
}

/// The status with one agent in `state`, as the engine lists it while its spawn has not answered yet.
fn with_agent(state: &str) -> String {
    let mut v: Value = serde_json::from_str(EMPTY).expect("json");
    v["data"]["lanes"] = json!([{
        "id": "l9", "name": "helper", "cwd": "/home/me/projects/lucidagentide", "model": "xai/grok-4.3",
        "status": state, "turns": 0, "respawns": 0, "queued": [], "promoted": false,
        "lastActivityAt": 1_766_300_500_000_u64,
    }]);
    v.to_string()
}

/// Types `text` into whatever has the focus, one key a frame, and calls `at` before each.
fn keys(
    h: &mut Harness<'static, State>,
    text: &str,
    mut at: impl FnMut(&mut Harness<'static, State>, usize),
) {
    for (i, c) in text.chars().enumerate() {
        at(h, i);
        h.event(egui::Event::Text(c.to_string()));
        h.step();
    }
    h.run_steps(3);
}

/// Answers the oldest held call of `path`.
fn release_one(h: &Harness<'_, State>, path: &str) {
    let mut held = h.state().engine.held.lock().expect("lock");
    let at = held
        .iter()
        .position(|(_, p, _)| p == path)
        .expect("held call");
    let (method, path, reply) = held.remove(at);
    drop(held);
    let body = h.state().engine.answer(method, &path).expect("body");
    reply(Ok(body));
}

fn text_of(h: &Harness<'_, State>, label: &str) -> String {
    h.get_by_label(label).value().unwrap_or_default()
}

const NAME_FIELD: &str = "A name for this agent";
const PROMPT_FIELD: &str = "Prompt this agent";

#[test]
fn spawn_the_name_typed_while_the_form_loads_is_kept() {
    const LOADS: [&str; 5] = [
        "/api/config",
        "/api/asksage",
        "/api/managed",
        "/api/local-providers",
        "/api/auth",
    ];
    let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, None, |e| {
        e.hold = LOADS.to_vec();
        e.asksage = ASKSAGE_ONLY;
    });
    h.get_by_label(NAME_FIELD).focus();
    h.step();
    keys(&mut h, "helper for docs", |h, i| {
        if let Some(path) = LOADS.get(i / 2).filter(|_| i % 2 == 1) {
            release_one(h, path);
        }
    });
    assert_eq!(text_of(&h, NAME_FIELD), "helper for docs");
    assert!(h.get_by_label(NAME_FIELD).is_focused());
}

#[test]
fn spawn_the_name_typed_while_the_agent_starts_is_kept() {
    let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, Some(refused(HELD)), |e| {
        e.hold = vec!["/api/fleet/spawn"];
    });
    click_spawn(&mut h);
    h.get_by_label(NAME_FIELD).focus();
    h.step();
    keys(&mut h, "helper", |h, i| {
        if i == 3 {
            release_one(h, "/api/fleet/spawn");
        }
    });
    h.get_by_label(HELD);
    assert_eq!(text_of(&h, NAME_FIELD), "helper");
}

#[test]
fn spawn_the_url_and_the_token_are_typed_key_by_key() {
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    h.get_by_label("Clone from a URL").click();
    h.run();
    for (label, text) in [(REPO_FIELD, URL), (TOKEN_FIELD, PAT)] {
        h.get_by_label(label).focus();
        h.step();
        keys(&mut h, text, |_, _| {});
        assert!(h.get_by_label(label).is_focused(), "{label}");
    }
    assert_eq!(text_of(&h, REPO_FIELD), URL);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["pat"], PAT);
}

#[test]
fn spawn_the_prompt_typed_while_the_agent_starts_is_kept() {
    let text = "Please say hello from the lane";
    for answered_at in 0..text.len() {
        let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, Some(OK.into()), |e| {
            e.hold = vec!["/api/fleet/spawn"];
        });
        h.get_by_label("Spawn").click();
        h.run_steps(2);
        // The next poll lists the agent; its spawn has not answered.
        h.state_mut().engine.status = with_agent("starting");
        h.run_steps(15);
        h.get_by_label(PROMPT_FIELD).focus();
        h.step();
        keys(&mut h, text, |h, i| {
            if i == answered_at {
                h.state_mut().engine.status = with_agent("awaiting-input");
                release_one(h, "/api/fleet/spawn");
            }
        });
        assert!(h.query_by_label(NAME_FIELD).is_none(), "the form closed");
        assert_eq!(text_of(&h, PROMPT_FIELD), text, "answered at {answered_at}");
        assert!(h.get_by_label(PROMPT_FIELD).is_focused());
    }
}

#[test]
fn spawn_success_gives_the_focus_back_only_when_the_form_had_it() {
    let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, Some(OK.into()), |e| {
        e.hold = vec!["/api/fleet/spawn"];
    });
    h.get_by_label(NAME_FIELD).focus();
    h.step();
    h.key_press(egui::Key::Enter);
    h.step();
    release_one(&h, "/api/fleet/spawn");
    h.run_steps(4);
    assert!(h.query_by_label(NAME_FIELD).is_none(), "the form closed");
    assert!(h.get_by_label("+ Agent").is_focused());
}

#[test]
fn spawn_the_name_typed_while_an_agent_comes_up_is_kept() {
    let mut h = harness_with("lucid-dark", WIDE, NO_WORKSPACE, None, |e| {
        e.hold = vec!["/api/workspace", "/api/fleet/status"];
    });
    h.get_by_label(NAME_FIELD).focus();
    h.step();
    // The head of the panel, above the form, gains its readings and then "Next that needs you".
    keys(&mut h, "helper for docs", |h, i| match i {
        3 => release_one(h, "/api/workspace"),
        6 => {
            h.state_mut().engine.status = with_agent("needs-approval");
            release_one(h, "/api/fleet/status");
        }
        _ => {}
    });
    h.get_by_label_contains("Next that needs you");
    assert_eq!(text_of(&h, NAME_FIELD), "helper for docs");
}

#[test]
fn spawn_token_host_keeps_the_port() {
    let ported = "https://git.example.org:8443/team/app.git";
    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    type_url(&mut h, ported);
    type_into(&mut h, TOKEN_FIELD, PAT);
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0]["patHost"], "git.example.org:8443");

    let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
    type_url(&mut h, ported);
    type_into(&mut h, TOKEN_FIELD, PAT);
    retype_url(&mut h, "https://git.example.org/team/app.git");
    click_spawn(&mut h);
    assert_eq!(spawn_bodies(&h)[0].get("pat"), None);
}

#[test]
fn spawn_token_is_sent_over_https_only() {
    const PLAIN: &str = "http://git.example.org/team/app.git";
    // Typed beside the http address, and typed for https before the address lost its s.
    for typed_at in [PLAIN, "https://git.example.org/team/app.git"] {
        let mut h = harness("lucid-dark", WIDE, WORKSPACE, Some(OK.into()));
        type_url(&mut h, typed_at);
        type_into(&mut h, TOKEN_FIELD, PAT);
        if typed_at != PLAIN {
            retype_url(&mut h, PLAIN);
        }
        h.get_by_label("Tokens are sent only over https, so none goes to git.example.org.");
        assert!(
            h.query_by_label("Used for this clone only, not saved.")
                .is_none()
        );
        click_spawn(&mut h);
        assert_eq!(spawn_bodies(&h), Vec::<Value>::new(), "{typed_at}");
        h.get_by_label("Tokens are sent only over https, so it was not sent to git.example.org.");
        assert_eq!(h.get_by_label(TOKEN_FIELD).value().as_deref(), Some(""));
        click_spawn(&mut h);
        let body = &spawn_bodies(&h)[0];
        assert_eq!((body.get("pat"), body.get("patHost")), (None, None));
    }
}

/// An http address with a typed token, after the first Spawn: both lines say no token goes there.
#[test]
fn spawn_http_token_stills() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        let name = format!("WORKSPACE-314-after-{theme_id}-wide");
        let mut h = harness(theme_id, WIDE, WORKSPACE, None);
        type_url(&mut h, "http://git.example.org/team/app.git");
        type_into(&mut h, TOKEN_FIELD, PAT);
        click_spawn(&mut h);
        h.get_by_label("LUCID Fleet").hover();
        h.run();
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{name}: {report:?}");
        results.extend_harness(&mut h);
    }
}

/// A token dropped because the address now names another host, said above the fold.
#[test]
fn spawn_token_cleared_stills() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        let name = format!("WORKSPACE-314-cleared-after-{theme_id}-wide");
        let mut h = harness(theme_id, WIDE, WORKSPACE, None);
        type_url(&mut h, URL);
        type_into(&mut h, TOKEN_FIELD, PAT);
        retype_url(&mut h, "https://gitlab.com/team/app.git");
        h.get_by_label("LUCID Fleet").hover();
        h.run();
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{name}: {report:?}");
        results.extend_harness(&mut h);
    }
}

#[test]
fn spawn_repo_field_is_as_wide_as_the_form() {
    for size in [WIDE, NARROW] {
        let mut h = harness("lucid-dark", size, WORKSPACE, None);
        type_url(&mut h, URL);
        let left = h
            .get_by_label("The folder this agent works in")
            .rect()
            .left();
        let right = h.get_by_label("Browse").rect().right();
        let field = h.get_by_label(REPO_FIELD).rect();
        // `.fleet-spawn-more` insets its fields by 1 px of border and 8 of padding.
        for inset in [field.left() - left, right - field.right()] {
            assert!(
                (inset - 9.0).abs() <= 1.0,
                "{size}: {field} {left}..{right}"
            );
        }
    }
}

/// The first fleet status arrives while the pointer is down on "+ Agent": the meters come into the
/// head beside the button, and the press is still the button's.
#[test]
fn a_press_on_add_holds_while_the_first_status_arrives() {
    use egui::{Event, Modifiers, PointerButton};

    let mut h = harness_with("lucid-dark", WIDE, WORKSPACE, None, |e| {
        e.hold = vec!["/api/fleet/status"];
    });
    // The harness opened the form; this press closes it again.
    h.get_by_label("The folder this agent works in");
    let at = h.get_by_label("+ Agent").rect().center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.input_mut().events.push(Event::PointerMoved(at));
    h.input_mut().events.push(button(true));
    h.step();
    assert!(h.query_by_label("CPU").is_none(), "no status yet");
    // Answered by hand and one frame only: a press held through `release`'s frames is no click.
    let held = std::mem::take(&mut *h.state().engine.held.lock().expect("lock"));
    for (method, path, reply) in held {
        let body = h.state().engine.answer(method, &path).expect("body");
        reply(Ok(body));
    }
    h.step();
    h.get_by_label("CPU");
    h.input_mut().events.push(button(false));
    h.run();
    assert!(
        h.query_by_label("The folder this agent works in").is_none(),
        "the press that began on the button counts"
    );
}
