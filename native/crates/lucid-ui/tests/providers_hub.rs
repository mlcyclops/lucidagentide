// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Provider Hub: golden checks of the pure ports against fixtures the TypeScript wrote
//! (native/fixtures/lucid-ui/providers/gen_fixtures.ts), and the drawn hub driven through a
//! fake engine: snapshots, box audit, the ACKNOWLEDGE gate, tile accordion, key save, Esc and
//! the engine-down and error states.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::providers::ProvidersArea;
use lucid_ui::areas::providers::auth::{AuthStatus, ProviderAuth};
use lucid_ui::areas::providers::hub::{
    HubOpts, HubSection, build_hub_sections, configured_provider_count, credentialed_provider_ids,
    provider_configured,
};
use lucid_ui::areas::providers::json::{self, Value};
use lucid_ui::areas::providers::relogin::{
    human_model_id, login_choices, provider_short_name, relogin_copy, relogin_targets,
};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, NoEngine, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;

const HUB: &str = include_str!("../../../fixtures/lucid-ui/providers/hub.json");
const RELOGIN: &str = include_str!("../../../fixtures/lucid-ui/providers/relogin.json");
const SAMPLE: &str = include_str!("../../../fixtures/lucid-ui/providers/auth_sample.json");
const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(760.0, 560.0);

fn parse(text: &str) -> Value {
    json::parse(text).expect("fixture parses")
}

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    match v {
        Value::Obj(pairs) => pairs
            .iter()
            .find(|(k, _)| k == key)
            .map_or_else(|| panic!("missing {key}"), |(_, v)| v),
        _ => panic!("not an object at {key}"),
    }
}

fn items(v: &Value) -> &[Value] {
    match v {
        Value::Arr(a) => a,
        _ => panic!("not an array"),
    }
}

fn text(v: &Value) -> &str {
    match v {
        Value::Str(s) => s,
        _ => panic!("not a string"),
    }
}

fn flag(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        _ => panic!("not a bool"),
    }
}

fn auth_of(v: &Value) -> Option<AuthStatus> {
    match v {
        Value::Null => None,
        v => Some(AuthStatus::from_json(v)),
    }
}

fn provider_of(v: &Value) -> ProviderAuth {
    let wrapped = Value::Obj(vec![
        ("gateway".into(), Value::Arr(vec![])),
        ("majors".into(), Value::Arr(vec![v.clone()])),
        ("others".into(), Value::Arr(vec![])),
    ]);
    AuthStatus::from_json(&wrapped).majors.remove(0)
}

fn check_section(name: &str, got: &HubSection, want: &Value) {
    assert_eq!(got.key.as_str(), text(field(want, "key")), "{name}");
    assert_eq!(got.title, text(field(want, "title")), "{name}");
    assert_eq!(got.subtitle, text(field(want, "subtitle")), "{name}");
    assert_eq!(got.locked, flag(field(want, "locked")), "{name}");
    let wp = items(field(want, "providers"));
    assert_eq!(got.providers.len(), wp.len(), "{name}");
    for (g, w) in got.providers.iter().zip(wp) {
        assert_eq!(g.id, text(field(w, "id")), "{name}");
        assert_eq!(g.name, text(field(w, "name")), "{name}");
        assert_eq!(
            g.configured,
            flag(field(w, "configured")),
            "{name} {}",
            g.id
        );
        assert_eq!(g.can_oauth, flag(field(w, "canOauth")), "{name} {}", g.id);
        assert_eq!(g.oauth_only, flag(field(w, "oauthOnly")), "{name} {}", g.id);
    }
}

#[test]
fn providers_golden_hub() {
    let hub = parse(HUB);
    for c in items(field(&hub, "configured")) {
        let p = provider_of(field(c, "input"));
        assert_eq!(
            provider_configured(&p),
            flag(field(c, "output")),
            "{}",
            p.id
        );
    }
    let cases = items(field(&hub, "cases"));
    assert!(cases.len() >= 16);
    for c in cases {
        let name = text(field(c, "name"));
        let auth = auth_of(field(c, "auth"));
        let ack = flag(field(c, "ack"));
        let secs = build_hub_sections(
            auth.as_ref(),
            HubOpts {
                third_party_ack: ack,
            },
        );
        let want = items(field(c, "sections"));
        assert_eq!(secs.len(), want.len(), "{name}");
        for (g, w) in secs.iter().zip(want) {
            check_section(name, g, w);
        }
        let mut ids: Vec<String> = credentialed_provider_ids(auth.as_ref())
            .into_iter()
            .collect();
        ids.sort();
        let want_ids: Vec<&str> = items(field(c, "credentialed")).iter().map(text).collect();
        assert_eq!(ids, want_ids, "{name}");
        let Value::Num(n) = field(c, "count") else {
            panic!("count")
        };
        assert_eq!(
            configured_provider_count(auth.as_ref()).to_string(),
            n.to_string(),
            "{name}"
        );
    }
}

#[test]
fn providers_golden_relogin() {
    let r = parse(RELOGIN);
    for c in items(field(&r, "shortName")) {
        let input = text(field(c, "input"));
        assert_eq!(
            provider_short_name(input),
            text(field(c, "output")),
            "{input:?}"
        );
    }
    for c in items(field(&r, "humanModelId")) {
        let input = text(field(c, "input"));
        assert_eq!(human_model_id(input), text(field(c, "output")), "{input:?}");
    }
    for c in items(field(&r, "targets")) {
        let name = text(field(c, "name"));
        let auth = auth_of(field(c, "auth"));
        let dismissed: HashSet<String> = items(field(c, "dismissed"))
            .iter()
            .map(|v| text(v).to_string())
            .collect();
        let got: Vec<&str> = relogin_targets(auth.as_ref(), &dismissed)
            .iter()
            .map(|p| p.oauth_id.as_str())
            .collect();
        let want: Vec<&str> = items(field(c, "output")).iter().map(text).collect();
        assert_eq!(got, want, "{name}");
    }
    for c in items(field(&r, "choices")) {
        let name = text(field(c, "name"));
        let auth = auth_of(field(c, "auth"));
        let got: Vec<String> = login_choices(auth.as_ref())
            .iter()
            .map(|c| format!("{}:{}", c.provider.oauth_id, c.state.as_str()))
            .collect();
        let want: Vec<String> = items(field(c, "output"))
            .iter()
            .map(|w| format!("{}:{}", text(field(w, "oauthId")), text(field(w, "state"))))
            .collect();
        assert_eq!(got, want, "{name}");
    }
    for c in items(field(&r, "copy")) {
        let name = text(field(c, "name"));
        let targets: Vec<ProviderAuth> =
            items(field(c, "targets")).iter().map(provider_of).collect();
        let refs: Vec<&ProviderAuth> = targets.iter().collect();
        let upgraded = match c {
            Value::Obj(pairs) => pairs
                .iter()
                .find(|(k, _)| k == "upgradedFrom")
                .map(|(_, v)| text(v)),
            _ => None,
        };
        let restore = flag(field(c, "restore"));
        let got = relogin_copy(&refs, upgraded, |p: &ProviderAuth| {
            if restore {
                p.restore_model.as_deref().map(human_model_id)
            } else {
                None
            }
        });
        let want = field(c, "output");
        assert_eq!(got.title, text(field(want, "title")), "{name}");
        assert_eq!(got.body, text(field(want, "body")), "{name}");
    }
}

/// How the fake engine answers.
#[derive(Debug, Clone, Copy)]
enum Mode {
    /// Fixture replies.
    Ok,
    /// Every call fails with an engine error.
    Fail,
    /// Fixture replies, except a POST to `/api/thirdparty-ack` fails.
    AckPostFails,
}

/// Records every call and replies synchronously: `/api/auth` from `auth`, the third-party
/// acknowledgment from a stored flag a POST updates, `/api/auth/oauth` with `oauth_url`.
#[derive(Debug, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    mode: Mode,
    auth: String,
    acked: Arc<Mutex<bool>>,
    oauth_url: &'static str,
}

impl FakeEngine {
    fn new(mode: Mode) -> Self {
        Self {
            calls: Arc::default(),
            mode,
            auth: SAMPLE.to_string(),
            acked: Arc::default(),
            oauth_url: "https://accounts.example.com/oauth",
        }
    }

    fn posts(&self, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("calls lock")
            .iter()
            .filter(|c| c.method == Method::Post && c.path == path)
            .map(|c| c.body.clone().unwrap_or_default())
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        let post = call.method == Method::Post;
        let body = call.body.clone().unwrap_or_default();
        self.calls.lock().expect("calls lock").push(call);
        let fail =
            || -> Result<String, EngineError> { Err(EngineError::Failed("engine said no".into())) };
        match (self.mode, path.as_str()) {
            (Mode::Fail, _) => reply(fail()),
            (Mode::AckPostFails, "/api/thirdparty-ack") if post => reply(fail()),
            (_, "/api/auth") => reply(Ok(self.auth.clone())),
            (_, "/api/thirdparty-ack") => {
                let mut acked = self.acked.lock().expect("ack lock");
                if post {
                    *acked = body.contains("true");
                }
                reply(Ok(format!(
                    r#"{{"ok":true,"data":{{"acknowledged":{}}}}}"#,
                    *acked
                )));
            }
            (_, "/api/auth/oauth") => reply(Ok(format!(
                r#"{{"ok":true,"data":{{"url":"{}"}}}}"#,
                self.oauth_url
            ))),
            _ => reply(Ok(r#"{"ok":true}"#.to_string())),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct Rig {
    area: ProvidersArea,
    engine: Box<dyn Engine>,
    requests: Requests,
    theme: &'static str,
}

fn harness(theme_id: &'static str, size: Vec2, engine: Box<dyn Engine>) -> Harness<'static, Rig> {
    let rig = Rig {
        area: ProvidersArea::new(),
        engine,
        requests: Requests::default(),
        theme: theme_id,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, rig: &mut Rig| {
            let palette = theme::palette(rig.theme).expect("palette");
            theme::apply(ui.ctx(), palette);
            egui::CentralPanel::default().show(ui, |ui| {
                let ctx = AreaCtx::new(palette, &rig.requests, rig.engine.as_ref());
                rig.area.ui(ui, &ctx);
            });
        },
        rig,
    );
    h.run();
    h.run();
    h
}

fn evidence_dir() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence")
}

fn evidence(name: &str, theme_id: &'static str, size: Vec2) {
    let mut h = harness(theme_id, size, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(
        h.query_by_label("Frontier providers").is_some(),
        "{name}: hub drew"
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(evidence_dir()));
}

#[test]
fn providers_hub_lucid_dark_wide() {
    evidence("SETTINGS-550-hub-after-lucid-dark-wide", "lucid-dark", WIDE);
}

#[test]
fn providers_hub_lucid_dark_narrow() {
    evidence(
        "SETTINGS-550-hub-after-lucid-dark-narrow",
        "lucid-dark",
        NARROW,
    );
}

#[test]
fn providers_hub_lucid_light_wide() {
    evidence(
        "SETTINGS-550-hub-after-lucid-light-wide",
        "lucid-light",
        WIDE,
    );
}

#[test]
fn providers_hub_lucid_light_narrow() {
    evidence(
        "SETTINGS-550-hub-after-lucid-light-narrow",
        "lucid-light",
        NARROW,
    );
}

#[test]
fn providers_ack_gate_reveals_only_on_exact_word() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(
        h.query_by_label("DeepSeek").is_none(),
        "open section hidden while locked"
    );
    assert!(
        h.get_by_label("Reveal").accesskit_node().is_disabled(),
        "Reveal starts disabled"
    );
    h.get_by_label("Type ACKNOWLEDGE to reveal").click();
    h.run();
    h.get_by_label("Type ACKNOWLEDGE to reveal")
        .type_text("acknowledge");
    h.run();
    assert!(
        h.get_by_label("Reveal").accesskit_node().is_disabled(),
        "case matters"
    );
    for _ in 0.."acknowledge".len() {
        h.key_press(egui::Key::Backspace);
    }
    h.run();
    h.get_by_label("Type ACKNOWLEDGE to reveal")
        .type_text("ACKNOWLEDGE");
    h.run();
    assert!(
        !h.get_by_label("Reveal").accesskit_node().is_disabled(),
        "exact word enables Reveal"
    );
    h.get_by_label("Reveal").click();
    h.run();
    h.run();
    assert!(
        h.query_by_label("DeepSeek").is_some(),
        "open providers revealed"
    );
    assert!(
        h.query_by_label("ElevenLabs").is_none(),
        "voice provider excluded"
    );
    assert!(
        h.query_by_label("TypeSafe").is_none(),
        "judgment provider excluded"
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "revealed: {report:?}");
    h.get_by_label("Re-lock").click();
    h.run();
    h.run();
    assert!(h.query_by_label("DeepSeek").is_none(), "re-locked");
}

#[test]
fn providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    let field = "OPENAI_API_KEY";
    assert!(h.query_by_label(field).is_none(), "accordion closed");
    h.get_by_label("OpenAI \u{b7} ChatGPT").click();
    h.run();
    assert!(
        h.query_by_label(field).is_some(),
        "tile click opens its accordion"
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "accordion: {report:?}");
    h.get_by_label(field).click();
    h.run();
    h.get_by_label(field).type_text("sk-test-1234");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.run();
    let posts = engine.posts("/api/auth/key");
    assert_eq!(posts.len(), 1, "one key post");
    assert!(posts[0].contains("sk-test-1234"), "body carries the key");
    assert!(posts[0].contains("OPENAI_API_KEY"), "body names the env");
    let shown = h.get_by_label(field).value().unwrap_or_default();
    assert!(!shown.contains("sk-test"), "field cleared after posting");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label(field).is_none(),
        "Esc closes the accordion"
    );
}

#[test]
fn providers_no_engine_shows_not_running() {
    let mut h = harness("lucid-dark", WIDE, Box::new(NoEngine));
    assert!(
        h.query_by_label_contains("not running").is_some(),
        "engine-down state"
    );
    assert!(h.query_by_label("Frontier providers").is_none());
    let report = audit_harness(&h);
    assert!(report.is_clean(), "no engine: {report:?}");
    h.snapshot_options(
        "SETTINGS-550-hub-after-no-engine",
        &SnapshotOptions::new().output_path(evidence_dir()),
    );
}

#[test]
fn providers_engine_error_shows_error() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Fail)));
    assert!(
        h.query_by_label_contains("engine said no").is_some(),
        "error state names the failure"
    );
    assert!(h.query_by_label("Frontier providers").is_none());
    let report = audit_harness(&h);
    assert!(report.is_clean(), "error: {report:?}");
    h.snapshot_options(
        "SETTINGS-550-hub-after-error",
        &SnapshotOptions::new().output_path(evidence_dir()),
    );
}

/// Steps `frames` frames and returns every URL the hub asked the platform to open.
fn opened_urls(h: &mut Harness<'static, Rig>, frames: usize) -> Vec<String> {
    let mut urls = Vec::new();
    for _ in 0..frames {
        h.step();
        for c in &h.output().platform_output.commands {
            if let egui::OutputCommand::OpenUrl(o) = c {
                urls.push(o.url.clone());
            }
        }
    }
    urls
}

fn type_ack(h: &mut Harness<'static, Rig>) {
    h.get_by_label("Type ACKNOWLEDGE to reveal").click();
    h.run();
    h.get_by_label("Type ACKNOWLEDGE to reveal")
        .type_text("ACKNOWLEDGE");
    h.run();
    h.get_by_label("Reveal").click();
    h.run();
    h.run();
}

#[test]
fn providers_empty_open_section_says_none_available() {
    let mut engine = FakeEngine::new(Mode::Ok);
    engine.auth = SAMPLE.replace(r#""others": ["#, r#""others": [], "unused": ["#);
    *engine.acked.lock().expect("ack lock") = true;
    let h = harness("lucid-dark", WIDE, Box::new(engine));
    assert!(
        h.query_by_label("Re-lock").is_some(),
        "acknowledged on load"
    );
    assert!(
        h.query_by_label("none available").is_some(),
        "empty section says so"
    );
    assert!(h.query_by_label("DeepSeek").is_none());
}

#[test]
fn providers_connect_posts_oauth_and_opens_https_only() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Google \u{b7} Gemini").click();
    h.run();
    h.get_by_label("Connect via OAuth").click();
    let urls = opened_urls(&mut h, 4);
    assert_eq!(
        engine.posts("/api/auth/oauth"),
        vec![r#"{"oauthId":"google-gemini-cli"}"#.to_string()]
    );
    assert_eq!(urls, vec!["https://accounts.example.com/oauth".to_string()]);

    let mut evil = FakeEngine::new(Mode::Ok);
    evil.oauth_url = "javascript:alert(1)";
    let mut h = harness("lucid-dark", WIDE, Box::new(evil.clone()));
    h.get_by_label("Google \u{b7} Gemini").click();
    h.run();
    h.get_by_label("Connect via OAuth").click();
    let urls = opened_urls(&mut h, 4);
    assert_eq!(
        evil.posts("/api/auth/oauth").len(),
        1,
        "sign-in still asked"
    );
    assert!(urls.is_empty(), "a non-http(s) url never opens: {urls:?}");
}

#[test]
fn providers_ack_post_failure_stays_locked() {
    let engine = FakeEngine::new(Mode::AckPostFails);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    type_ack(&mut h);
    assert_eq!(
        engine.posts("/api/thirdparty-ack").len(),
        1,
        "ack was posted"
    );
    assert!(
        h.query_by_label("DeepSeek").is_none(),
        "failed ack reveals nothing"
    );
    assert!(h.query_by_label("Re-lock").is_none(), "still locked");
    assert!(h.query_by_label("Type ACKNOWLEDGE to reveal").is_some());
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts
            .iter()
            .any(|t| t.title.contains("Couldn't change the acknowledgment")),
        "failure is told: {toasts:?}"
    );
}
