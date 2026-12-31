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
use lucid_ui::areas::providers::auth::{AuthStatus, ProviderAuth};
use lucid_ui::areas::providers::hub::{
    HubOpts, HubSection, build_hub_sections, configured_provider_count, credentialed_provider_ids,
    provider_configured,
};
use lucid_ui::areas::providers::hub_ui::HubUi;
use lucid_ui::areas::providers::relogin::{
    human_model_id, login_choices, provider_short_name, relogin_copy, relogin_targets,
};
use lucid_ui::areas::providers::{hub_signin, hub_ui};
use lucid_ui::areas::{
    AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, NoEngine, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use lucid_ui_kit::widgets::ToastAction;
use serde_json::{Value, json};

const HUB: &str = include_str!("../../../fixtures/lucid-ui/providers/hub.json");
const RELOGIN: &str = include_str!("../../../fixtures/lucid-ui/providers/relogin.json");
const SAMPLE: &str = include_str!("../../../fixtures/lucid-ui/providers/auth_sample.json");
const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(760.0, 560.0);

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture parses")
}

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

fn items(v: &Value) -> &[Value] {
    v.as_array().expect("not an array")
}

fn text(v: &Value) -> &str {
    v.as_str().expect("not a string")
}

fn flag(v: &Value) -> bool {
    v.as_bool().expect("not a bool")
}

fn auth_of(v: &Value) -> Option<AuthStatus> {
    match v {
        Value::Null => None,
        v => Some(AuthStatus::from_json(v)),
    }
}

fn provider_of(v: &Value) -> ProviderAuth {
    let wrapped = json!({ "gateway": [], "majors": [v], "others": [] });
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
        let n = field(c, "count");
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
        let upgraded = c.get("upgradedFrom").map(text);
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
    /// Fixture replies, except a POST to `/api/auth/key` fails.
    KeyPostFails,
}

/// A reply the engine computed but holds back until the test releases it.
#[derive(Clone, Default)]
struct Held(Arc<Mutex<Vec<HeldReply>>>);

/// A held reply and the result it will be called with.
type HeldReply = (EngineReply, Result<String, EngineError>);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

/// Records every call and replies synchronously: `/api/auth` from `auth`, the third-party
/// acknowledgment from a stored flag a POST updates, `/api/auth/oauth` with `oauth_url`.
#[derive(Debug, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    mode: Mode,
    auth: Arc<Mutex<String>>,
    acked: Arc<Mutex<bool>>,
    oauth_url: &'static str,
    /// The `/api/accounts` snapshot; mutations answer with it.
    accounts: Arc<Mutex<Value>>,
    /// `/api/asksage` `configured`.
    asksage: bool,
    /// Calls whose path starts with this ("GET " or "POST " then the path) are held.
    hold: Arc<Mutex<Option<&'static str>>>,
    held: Held,
}

impl FakeEngine {
    fn new(mode: Mode) -> Self {
        Self {
            calls: Arc::default(),
            mode,
            auth: Arc::new(Mutex::new(SAMPLE.to_string())),
            acked: Arc::default(),
            oauth_url: "https://accounts.example.com/oauth",
            accounts: Arc::new(Mutex::new(json!({}))),
            asksage: false,
            hold: Arc::default(),
            held: Held::default(),
        }
    }

    /// Holds the replies of calls matching `prefix` ("GET /api/..." or "POST /api/...").
    fn hold(&self, prefix: Option<&'static str>) {
        *self.hold.lock().expect("hold lock") = prefix;
    }

    /// Delivers the held replies, in the given order of arrival (indexes into the held list).
    fn release(&self, order: &[usize]) {
        let mut held: Vec<_> = std::mem::take(&mut *self.held.0.lock().expect("held lock"))
            .into_iter()
            .map(Some)
            .collect();
        for &i in order {
            let (reply, res) = held[i].take().expect("released once");
            reply(res);
        }
    }

    fn gets(&self, path: &str) -> usize {
        self.calls
            .lock()
            .expect("calls lock")
            .iter()
            .filter(|c| c.method == Method::Get && c.path == path)
            .count()
    }

    fn set_auth(&self, text: String) {
        *self.auth.lock().expect("auth lock") = text;
    }

    fn posts(&self, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("calls lock")
            .iter()
            .filter(|c| c.method == Method::Post && c.path == path)
            .map(|c| canonical(c.body.as_deref().unwrap_or_default()))
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        let post = call.method == Method::Post;
        let body = call.body.clone().unwrap_or_default();
        let key = format!("{} {path}", if post { "POST" } else { "GET" });
        self.calls.lock().expect("calls lock").push(call);
        let fail =
            || -> Result<String, EngineError> { Err(EngineError::Failed("engine said no".into())) };
        let res = match (self.mode, path.as_str()) {
            (Mode::Fail, _) => fail(),
            (Mode::AckPostFails, "/api/thirdparty-ack") | (Mode::KeyPostFails, "/api/auth/key")
                if post =>
            {
                fail()
            }
            (_, "/api/auth") => Ok(self.auth.lock().expect("auth lock").clone()),
            (_, p) if p.starts_with("/api/accounts") => {
                let snap = self.accounts.lock().expect("accounts lock").clone();
                Ok(json!({ "ok": true, "data": snap }).to_string())
            }
            (_, "/api/asksage") => {
                Ok(json!({ "ok": true, "data": { "configured": self.asksage } }).to_string())
            }
            (_, "/api/asksage/tokens") => Ok(json!({
                "ok": true, "data": { "used": 600, "remaining": 400, "limit": 1000 }
            })
            .to_string()),
            (_, p) if p.starts_with("/api/auth/login-warning") => Ok(json!({
                "ok": true,
                "data": { "required": true, "warning": "WARNING FROM OMP", "source": "omp" }
            })
            .to_string()),
            (_, "/api/auth/oauth-code") => {
                Ok(json!({ "ok": true, "data": { "sent": true } }).to_string())
            }
            (_, "/api/thirdparty-ack") => {
                let mut acked = self.acked.lock().expect("ack lock");
                if post {
                    *acked = body.contains("true");
                }
                Ok(format!(
                    r#"{{"ok":true,"data":{{"acknowledged":{}}}}}"#,
                    *acked
                ))
            }
            (_, "/api/auth/oauth") => Ok(format!(
                r#"{{"ok":true,"data":{{"started":true,"url":"{}"}}}}"#,
                self.oauth_url
            )),
            _ => Ok(r#"{"ok":true}"#.to_string()),
        };
        if self
            .hold
            .lock()
            .expect("hold lock")
            .is_some_and(|p| key.starts_with(p))
        {
            self.held.0.lock().expect("held lock").push((reply, res));
        } else {
            reply(res);
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The body with sorted keys: key order depends on which workspace crates are built together
/// (`serde_json`'s `preserve_order`).
fn canonical(body: &str) -> String {
    serde_json::from_str::<std::collections::BTreeMap<String, Value>>(body).map_or_else(
        |_| body.to_owned(),
        |m| {
            let parts: Vec<String> = m.iter().map(|(k, v)| format!("{}:{v}", json!(k))).collect();
            format!("{{{}}}", parts.join(","))
        },
    )
}

struct Rig {
    area: HubUi,
    /// The user is in another area: the hub is not drawn.
    away: bool,
    engine: Box<dyn Engine>,
    requests: Requests,
    theme: &'static str,
}

fn harness(theme_id: &'static str, size: Vec2, engine: Box<dyn Engine>) -> Harness<'static, Rig> {
    let rig = Rig {
        area: HubUi::new(),
        away: false,
        engine,
        requests: Requests::default(),
        theme: theme_id,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, rig: &mut Rig| {
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            let palette = theme::palette(rig.theme).expect("palette");
            theme::apply(ui.ctx(), palette);
            egui::CentralPanel::default().show(ui, |ui| {
                if rig.away {
                    return;
                }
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
        h.query_all_by_label(field).last().is_some(),
        "tile click opens its accordion"
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "accordion: {report:?}");
    h.query_all_by_label(field)
        .last()
        .expect("key field")
        .scroll_to_me();
    h.run();
    h.query_all_by_label(field)
        .last()
        .expect("key field")
        .click();
    h.run();
    h.query_all_by_label(field)
        .last()
        .expect("key field")
        .type_text("sk-test-1234");
    h.run();
    press_below(&mut h, "Save");
    h.run();
    h.run();
    let posts = engine.posts("/api/auth/key");
    assert_eq!(posts.len(), 1, "one key post");
    assert!(posts[0].contains("sk-test-1234"), "body carries the key");
    assert!(posts[0].contains("OPENAI_API_KEY"), "body names the env");
    let shown = h
        .query_all_by_label(field)
        .last()
        .expect("key field")
        .value()
        .unwrap_or_default();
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

/// Steps `frames` frames and returns every URL the hub asked the shell to open externally.
fn opened_urls(h: &mut Harness<'static, Rig>, frames: usize) -> Vec<String> {
    let mut urls = Vec::new();
    for _ in 0..frames {
        h.step();
        urls.extend(h.state().requests.take_external());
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
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(SAMPLE.replace(r#""others": ["#, r#""others": [], "unused": ["#));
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
    press_below(&mut h, "Connect via OAuth");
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
    press_below(&mut h, "Connect via OAuth");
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

const SIGNIN: &str = include_str!("../../../fixtures/lucid-ui/providers/signin.json");

#[test]
fn providers_golden_oauth_failure_hint() {
    for c in items(field(&parse(SIGNIN), "oauthFailureHint")) {
        let msg = text(field(c, "message"));
        assert_eq!(
            lucid_ui::areas::providers::hub_signin::oauth_failure_hint(msg),
            text(field(c, "hint")),
            "{msg}"
        );
    }
}

/// Audits the frame and writes the four evidence captures of one screen.
fn evidence_set(row: &str, setup: impl Fn(&mut Harness<'static, Rig>), engine: &FakeEngine) {
    let mut results = egui_kittest::SnapshotResults::new();
    for (theme_id, size, tag) in [
        ("lucid-dark", WIDE, "lucid-dark-wide"),
        ("lucid-dark", NARROW, "lucid-dark-narrow"),
        ("lucid-light", WIDE, "lucid-light-wide"),
        ("lucid-light", NARROW, "lucid-light-narrow"),
    ] {
        let mut h = harness(theme_id, size, Box::new(engine.clone()));
        let h = &mut h;
        setup(h);
        let report = audit_harness(h);
        assert!(report.is_clean(), "{row} {tag}: {report:?}");
        h.snapshot_options(
            format!("{row}-after-{tag}"),
            &SnapshotOptions::new().output_path(evidence_dir()),
        );
        results.extend_harness(h);
    }
    results.unwrap();
}

fn two_accounts() -> Value {
    json!({ "anthropic": [
        { "id": "oauth:a@x.com", "name": "Work", "kind": "oauth", "active": true, "identity": "a@x.com", "removable": true },
        { "id": "oauth:b@x.com", "name": "Home", "kind": "oauth", "active": false, "identity": "b@x.com", "parked": true, "removable": true }
    ] })
}

fn open_claude(h: &mut Harness<'static, Rig>) {
    h.get_by_label("Anthropic \u{b7} Claude").click();
    h.run();
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one walk through the four account actions"
)]
fn providers_accounts_block_switch_add_rename_remove() {
    let engine = FakeEngine::new(Mode::Ok);
    *engine.accounts.lock().expect("accounts lock") = two_accounts();
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_claude(&mut h);
    assert!(
        h.query_by_label("Work \u{b7} a@x.com").is_some(),
        "row name and identity"
    );
    assert!(h.query_by_label("parked").is_some(), "parked badge");
    assert!(
        h.query_by_label("Disconnect all").is_some(),
        "two OAuth accounts: Disconnect all"
    );
    assert!(h.query_by_label("Add another account").is_some());

    // Switch: the engine answers with the new snapshot; the toast names the new active account.
    let mut switched = two_accounts();
    switched["anthropic"][0]["active"] = json!(false);
    switched["anthropic"][1]["active"] = json!(true);
    *engine.accounts.lock().expect("accounts lock") = switched;
    h.get_by_label("Switch to this account").click();
    h.run();
    h.run();
    assert_eq!(
        engine.posts("/api/accounts/switch"),
        vec![r#"{"accountId":"oauth:b@x.com","providerId":"anthropic"}"#.to_string()]
    );
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Switched to Home"),
        "{toasts:?}"
    );

    // Add needs both fields; the key leaves the field once posted.
    h.get_by_label("Add account").click();
    h.run();
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Name and key required"),
        "{toasts:?}"
    );
    h.get_by_label("Account name").click();
    h.run();
    h.get_by_label("Account name").type_text("Team");
    h.run();
    let key = h
        .query_all_by_label("Key for the new account")
        .next()
        .expect("add key field");
    key.click();
    h.run();
    h.query_all_by_label("Key for the new account")
        .next()
        .expect("add key field")
        .type_text("sk-ant-9");
    h.run();
    h.get_by_label("Add account").click();
    h.run();
    h.run();
    let adds = engine.posts("/api/accounts/add");
    assert_eq!(
        adds,
        vec![r#"{"key":"sk-ant-9","name":"Team","providerId":"anthropic"}"#.to_string()]
    );
    let shown = h
        .query_all_by_label("Key for the new account")
        .next()
        .and_then(|n| n.value())
        .unwrap_or_default();
    assert!(!shown.contains("sk-ant"), "add key cleared");
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts
            .iter()
            .any(|t| t.desc == "Team is saved on this machine. Switch to it to make omp use it."),
        "{toasts:?}"
    );

    // Rename opens an inline Name field; Esc cancels it, Save posts it.
    h.query_all_by_label("Rename this account")
        .next()
        .expect("rename")
        .click();
    h.run();
    assert!(h.query_by_label("Name").is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Name").is_none(),
        "Esc closes the rename first"
    );
    assert!(
        h.query_by_label("Work \u{b7} a@x.com").is_some(),
        "tile stays open"
    );
    h.query_all_by_label("Rename this account")
        .next()
        .expect("rename")
        .click();
    h.run();
    h.get_by_label("Name").click();
    h.run();
    h.get_by_label("Name").type_text(" 2");
    h.run();
    h.query_all_by_label("Save")
        .next()
        .expect("rename Save")
        .click();
    h.run();
    h.run();
    assert_eq!(engine.posts("/api/accounts/rename").len(), 1);
    assert!(engine.posts("/api/accounts/rename")[0].contains(r#""accountId":"oauth:a@x.com""#));

    // Remove asks first.
    h.query_all_by_label("Remove this account")
        .next()
        .expect("remove")
        .click();
    h.run();
    assert!(
        h.query_by_label("Disconnect this account from omp: remove \"Work\"?")
            .is_some()
    );
    h.get_by_label("OK").click();
    h.run();
    h.run();
    assert_eq!(
        engine.posts("/api/accounts/remove"),
        vec![r#"{"accountId":"oauth:a@x.com","providerId":"anthropic"}"#.to_string()]
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "accounts: {report:?}");
}

#[test]
fn providers_accounts_evidence() {
    let engine = FakeEngine::new(Mode::Ok);
    *engine.accounts.lock().expect("accounts lock") = two_accounts();
    evidence_set("SETTINGS-066-hub-accounts", open_claude, &engine);
}

#[test]
fn providers_sign_out_all_confirms_then_posts() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Sign out of all providers").click();
    h.run();
    assert!(
        h.query_by_label("Sign out of all providers?").is_some(),
        "asks first"
    );
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.query_by_label("Sign out of all providers?").is_none());
    assert!(
        engine.posts("/api/auth/logout-all").is_empty(),
        "Cancel posts nothing"
    );
    h.get_by_label("Sign out of all providers").click();
    h.run();
    h.get_by_label("Sign out of all").click();
    h.run();
    h.run();
    assert_eq!(engine.posts("/api/auth/logout-all"), vec!["{}".to_string()]);
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts
            .iter()
            .any(|t| t.title == "Signed out of all providers"),
        "{toasts:?}"
    );
}

#[test]
fn providers_sign_out_all_evidence() {
    let engine = FakeEngine::new(Mode::Ok);
    evidence_set(
        "SETTINGS-064-hub-sign-out-all",
        |h| {
            h.get_by_label("Sign out of all providers").click();
            h.run();
        },
        &engine,
    );
}

fn open_asksage(h: &mut Harness<'static, Rig>) {
    h.get_by_label("AskSage").click();
    h.run();
    h.run();
}

#[test]
fn providers_asksage_note_and_usage() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    open_asksage(&mut h);
    assert!(
        h.query_by_label(hub_signin::ASKSAGE_ADD_KEY).is_some(),
        "no key: add-key note"
    );
    assert!(
        h.query_by_label("AskSage Monthly Token Usage").is_none(),
        "no bar without a key"
    );
    let mut engine = FakeEngine::new(Mode::Ok);
    engine.asksage = true;
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    open_asksage(&mut h);
    assert!(h.query_by_label(hub_signin::ASKSAGE_ACTIVE).is_some());
    assert!(h.query_by_label("600 / 1.0k").is_some());
    assert!(h.query_by_label("60% used \u{b7} 400 left").is_some());
}

#[test]
fn providers_asksage_evidence() {
    let mut engine = FakeEngine::new(Mode::Ok);
    engine.asksage = true;
    evidence_set("SETTINGS-097-hub-asksage-usage", open_asksage, &engine);
}

/// The sample plus a risk-gated card carrying the engine's AI Ultra copy (`auth_status.ts`).
fn gated_auth() -> String {
    let mut v = parse(SAMPLE);
    let copy = json!({
        "button": "Sign in with Google (AI Ultra)",
        "title": "Read this before you connect your Google AI Ultra plan",
        "accept": "I understand: personal account, not for confidential code",
        "proceed": "Continue to Google sign-in",
        "starting": "Starting Google's sign-in for your AI Ultra plan\u{2026}",
        "paste": "Google's sign-in page opened. Choose the personal Google account that has AI Ultra and select Connect. The card usually connects on its own when the page finishes; if the page shows a code or ends on an address that does not load, paste it below.",
        "waiting": "Code sent. Waiting for Google to finish. This card updates on its own once you are connected."
    });
    let p = json!({ "id": "google-ultra", "name": "Google \u{b7} AI Ultra", "env": "", "oauthId": "google-ultra",
        "canOauth": true, "oauthActive": false, "keySet": false, "riskGated": true, "signInCopy": copy });
    v["data"]["majors"].as_array_mut().expect("majors").push(p);
    v.to_string()
}

fn open_ultra(h: &mut Harness<'static, Rig>) {
    h.get_by_label("Google \u{b7} AI Ultra").scroll_to_me();
    h.run();
    h.get_by_label("Google \u{b7} AI Ultra").click();
    h.run();
    h.get_by_label("Sign in with Google (AI Ultra)")
        .scroll_to_me();
    h.run();
    h.get_by_label("Sign in with Google (AI Ultra)").click();
    h.run();
    h.run();
}

#[test]
fn providers_risk_gated_sign_in_uses_engine_copy() {
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(gated_auth());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_ultra(&mut h);
    assert!(
        engine.posts("/api/auth/oauth").is_empty(),
        "nothing starts before acceptance"
    );
    assert!(
        h.query_by_label("Read this before you connect your Google AI Ultra plan")
            .is_some()
    );
    assert!(
        h.query_by_label("WARNING FROM OMP").is_some(),
        "the engine's warning"
    );
    assert!(
        h.get_by_label("Continue to Google sign-in")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("I understand: personal account, not for confidential code")
        .click();
    h.run();
    h.get_by_label("Continue to Google sign-in").click();
    let urls = opened_urls(&mut h, 4);
    assert_eq!(
        engine.posts("/api/auth/oauth"),
        vec![r#"{"acceptRisk":true,"oauthId":"google-ultra"}"#.to_string()]
    );
    assert_eq!(urls, vec!["https://accounts.example.com/oauth".to_string()]);
    let field = "Paste the authorization code or callback address";
    h.get_by_label("Submit").click();
    h.run();
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Nothing to send"),
        "{toasts:?}"
    );
    h.get_by_label(field).click();
    h.run();
    h.get_by_label(field).type_text("4/abc");
    h.run();
    h.get_by_label("Submit").click();
    h.run();
    h.run();
    assert_eq!(
        engine.posts("/api/auth/oauth-code"),
        vec![r#"{"code":"4/abc","oauthId":"google-ultra"}"#.to_string()]
    );
    assert!(
        h.query_by_label_contains("Code sent. Waiting for Google to finish.")
            .is_some()
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label_contains("Code sent.").is_none(),
        "Esc closes the flow box first"
    );
    assert!(
        h.query_by_label("Sign in with Google (AI Ultra)").is_some(),
        "the tile stays open"
    );
}

#[test]
fn providers_risk_gated_evidence() {
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(gated_auth());
    evidence_set("SETTINGS-556-hub-risk-gated", open_ultra, &engine);
}

#[test]
fn providers_sign_in_poll_toasts_connected_then_failure() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Google \u{b7} Gemini").click();
    h.run();
    press_below(&mut h, "Connect via OAuth");
    h.run();
    h.state().requests.take_toasts();
    for _ in 0..12 {
        h.step();
    }
    assert!(h.state().requests.take_toasts().is_empty(), "still waiting");
    engine.set_auth(SAMPLE.replace(
        r#""oauthId": "google-gemini-cli", "canOauth": true, "oauthActive": false"#,
        r#""oauthId": "google-gemini-cli", "canOauth": true, "oauthActive": true"#,
    ));
    for _ in 0..12 {
        h.step();
    }
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts
            .iter()
            .any(|t| t.title == "Connected - models updated"
                && t.desc == "Google \u{b7} Gemini is ready in the model picker."),
        "{toasts:?}"
    );

    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Google \u{b7} Gemini").click();
    h.run();
    press_below(&mut h, "Connect via OAuth");
    h.run();
    let far = u64::MAX / 2;
    engine.set_auth(SAMPLE.replace(
        r#""oauthId": "google-gemini-cli", "canOauth": true,"#,
        &format!(r#""oauthId": "google-gemini-cli", "canOauth": true, "oauthError": {{ "message": "requires GOOGLE_CLOUD_PROJECT", "at": {far} }},"#),
    ));
    for _ in 0..12 {
        h.step();
    }
    let toasts = h.state().requests.take_toasts();
    let failed = toasts
        .iter()
        .find(|t| t.title == "Google \u{b7} Gemini: sign-in failed");
    assert!(
        failed.is_some_and(|t| t.timeout_ms.is_none()),
        "persistent failure toast: {toasts:?}"
    );
}

#[test]
fn providers_onboarding_opens_guided_setup() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(h.query_by_label(hub_ui::ONBOARD_NOTE).is_some());
    h.get_by_label(hub_ui::ONBOARD_BUTTON).click();
    h.run();
    assert_eq!(
        h.state().requests.take_open(),
        Some(lucid_ui::areas::AreaId::Onboarding)
    );
}

/// The sample plus a GitHub Copilot card (OAuth only) and an Amazon Bedrock card with extra fields,
/// in the `/api/auth` shape of `auth_status.ts`.
fn round2_auth() -> String {
    let mut v = parse(SAMPLE);
    let majors = v["data"]["majors"].as_array_mut().expect("majors");
    majors.push(json!({ "id": "github-copilot", "name": "GitHub \u{b7} Copilot", "env": "", "oauthId": "github-copilot",
        "canOauth": true, "oauthActive": false, "keySet": false }));
    majors.push(json!({ "id": "amazon-bedrock", "name": "Amazon \u{b7} Bedrock", "env": "AWS_BEARER_TOKEN_BEDROCK", "oauthId": "",
        "canOauth": false, "oauthActive": false, "keySet": false, "fields": [
            { "env": "AWS_ACCESS_KEY_ID", "label": "Access key ID", "secret": true, "set": true, "last4": "WXYZ" },
            { "env": "AWS_REGION", "label": "Region", "placeholder": "us-east-1", "set": true, "value": "us-west-2" },
            { "env": "AWS_AUTH_MODE", "label": "Sign-in mode", "set": false,
              "options": [{ "value": "key", "label": "Access key" }, { "value": "profile", "label": "Profile" }] }
        ] }));
    v.to_string()
}

#[test]
fn providers_copilot_domain_box_posts_prompt_answer() {
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(round2_auth());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("GitHub \u{b7} Copilot").click();
    h.run();
    press_below(&mut h, "Connect via OAuth");
    h.run();
    assert!(
        engine.posts("/api/auth/oauth").is_empty(),
        "the domain box comes first"
    );
    let field = "GitHub Enterprise domain (blank for github.com)";
    h.get_by_label(field).click();
    h.run();
    h.get_by_label(field).type_text("ghe.example.com");
    h.run();
    h.get_by_label("Start Copilot sign-in").click();
    let urls = opened_urls(&mut h, 4);
    assert_eq!(
        engine.posts("/api/auth/oauth"),
        vec![r#"{"oauthId":"github-copilot","promptAnswer":"ghe.example.com"}"#.to_string()]
    );
    assert_eq!(urls, vec!["https://accounts.example.com/oauth".to_string()]);
    assert!(
        h.query_by_label_contains("Enter the code above on the opened GitHub page.")
            .is_some()
    );
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Finish in your browser"),
        "{toasts:?}"
    );
}

#[test]
fn providers_card_badges_and_extra_fields_post_and_clear() {
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(round2_auth());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Amazon \u{b7} Bedrock").click();
    h.run();
    assert!(
        h.query_by_label("configured").is_some(),
        "fields set, no key: configured"
    );
    assert!(h.query_by_label("Access key ID").is_some() && h.query_by_label("Region").is_some());
    assert_eq!(
        h.get_by_label("AWS_REGION").value().as_deref(),
        Some("us-west-2"),
        "non-secret pre-filled"
    );
    h.get_by_label("AWS_ACCESS_KEY_ID").click();
    h.run();
    h.get_by_label("AWS_ACCESS_KEY_ID").type_text("AKIATEST");
    h.run();
    h.query_all_by_label("Save")
        .nth(1)
        .expect("field Save")
        .click();
    h.run();
    h.run();
    assert_eq!(
        engine.posts("/api/auth/key"),
        vec![r#"{"env":"AWS_ACCESS_KEY_ID","key":"AKIATEST"}"#.to_string()]
    );
    let shown = h
        .get_by_label("AWS_ACCESS_KEY_ID")
        .value()
        .unwrap_or_default();
    assert!(!shown.contains("AKIA"), "secret cleared after post");
    h.query_all_by_label("Clear")
        .next()
        .expect("field Clear")
        .click();
    h.run();
    assert_eq!(engine.posts("/api/auth/key").len(), 2);
    assert!(engine.posts("/api/auth/key")[1].contains(r#""key":"""#));
    // A closed choice is a combo box named by its env; Save posts the chosen value.
    h.get_by_label("AWS_AUTH_MODE").click();
    h.run();
    h.get_by_label("Profile").click();
    h.run();
    h.query_all_by_label("Save")
        .nth(3)
        .expect("mode Save")
        .click();
    h.run();
    h.run();
    assert_eq!(
        engine.posts("/api/auth/key").last().map(String::as_str),
        Some(r#"{"env":"AWS_AUTH_MODE","key":"profile"}"#)
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "fields: {report:?}");

    h.get_by_label("Anthropic \u{b7} Claude").scroll_to_me();
    h.run();
    h.get_by_label("Anthropic \u{b7} Claude").click();
    h.run();
    assert!(
        h.query_by_label("OAuth active").is_some(),
        "card head badge"
    );
}

#[test]
fn providers_fields_evidence() {
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(round2_auth());
    evidence_set(
        "SETTINGS-023-hub-bedrock-fields",
        |h| {
            h.get_by_label("Amazon \u{b7} Bedrock").click();
            h.run();
        },
        &engine,
    );
}

#[test]
fn providers_device_code_connect_posts_device_id_and_shows_code_box() {
    let mut engine = FakeEngine::new(Mode::Ok);
    engine.oauth_url = "https://auth.openai.com/codex/device";
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("OpenAI \u{b7} ChatGPT").click();
    h.run();
    press_below(&mut h, "Connect with a device code");
    let urls = opened_urls(&mut h, 4);
    assert_eq!(
        engine.posts("/api/auth/oauth"),
        vec![r#"{"oauthId":"openai-codex-device"}"#.to_string()]
    );
    assert_eq!(
        urls,
        vec!["https://auth.openai.com/codex/device".to_string()]
    );
    assert!(
        h.query_by_label("Enter this code on auth.openai.com/codex/device:")
            .is_some()
    );
    assert!(
        h.query_by_label("code not shown yet").is_some(),
        "the broker printed no code yet"
    );
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts
            .iter()
            .any(|t| t.title == "Finish the device sign-in in your browser"),
        "{toasts:?}"
    );
}

#[test]
fn providers_device_code_sign_in_page_address() {
    for url in [
        "https://accounts.example.com/oauth",
        "http://auth.openai.com/codex/device",
        "https://auth.openai.com.example.com/",
        "https://auth.openai.com@example.com/",
    ] {
        let mut engine = FakeEngine::new(Mode::Ok);
        engine.oauth_url = url;
        let mut h = harness("lucid-dark", WIDE, Box::new(engine));
        h.get_by_label("OpenAI \u{b7} ChatGPT").click();
        h.run();
        press_below(&mut h, "Connect with a device code");
        assert_eq!(opened_urls(&mut h, 4), Vec::<String>::new(), "{url}");
    }
}

/// Scrolls a control of the open card into view (the usage notes sit above it) and clicks it.
fn press_below(h: &mut Harness<'static, Rig>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
}

fn reveal(h: &mut Harness<'static, Rig>) {
    h.get_by_label("Type ACKNOWLEDGE to reveal").click();
    h.run();
    h.get_by_label("Type ACKNOWLEDGE to reveal")
        .type_text("ACKNOWLEDGE");
    h.run();
    h.get_by_label("Reveal").click();
    h.run();
    h.run();
    assert!(h.query_by_label("DeepSeek").is_some(), "revealed");
}

/// The user leaves the hub for a frame and comes back.
fn away_and_back(h: &mut Harness<'static, Rig>) {
    h.state_mut().away = true;
    h.run();
    h.state_mut().away = false;
    h.run();
}

#[test]
fn providers_relock_wins_over_an_older_ack_read() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    reveal(&mut h);
    // A reload's acknowledgment read is still out (it saw `true`) when Re-lock is pressed.
    engine.hold(Some("GET /api/thirdparty-ack"));
    away_and_back(&mut h);
    engine.hold(None);
    h.get_by_label("Re-lock").click();
    h.run();
    h.run();
    assert!(h.query_by_label("DeepSeek").is_none(), "re-locked");
    engine.release(&[0]);
    h.run();
    h.run();
    assert!(
        h.query_by_label("DeepSeek").is_none(),
        "the older read does not undo Re-lock"
    );
}

#[test]
fn providers_late_risk_warning_stays_with_its_card() {
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(gated_auth());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    engine.hold(Some("GET /api/auth/login-warning"));
    open_ultra(&mut h);
    engine.hold(None);
    h.get_by_label("OpenAI \u{b7} ChatGPT").click();
    h.run();
    engine.release(&[0]);
    h.run();
    h.run();
    assert!(
        h.query_by_label("WARNING FROM OMP").is_none(),
        "the Ultra warning does not show under the OpenAI card"
    );
}

#[test]
fn providers_hub_reloads_when_the_user_comes_back() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    let before = engine.gets("/api/auth");
    h.run();
    assert_eq!(engine.gets("/api/auth"), before, "no reload while shown");
    away_and_back(&mut h);
    assert_eq!(engine.gets("/api/auth"), before + 1, "reloaded on return");
}

#[test]
fn providers_failed_clear_says_the_key_is_still_stored() {
    let engine = FakeEngine::new(Mode::KeyPostFails);
    let mut auth = parse(SAMPLE);
    for p in auth["data"]["majors"].as_array_mut().expect("majors") {
        if p["env"] == "OPENAI_API_KEY" {
            p["keySet"] = json!(true);
        }
    }
    engine.set_auth(auth.to_string());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    h.get_by_label("OpenAI \u{b7} ChatGPT").click();
    h.run();
    press_below(&mut h, "Clear");
    h.run();
    h.run();
    let toasts = h.state().requests.take_toasts();
    let t = toasts
        .iter()
        .find(|t| t.title == "OPENAI_API_KEY not removed")
        .unwrap_or_else(|| panic!("{toasts:?}"));
    assert_eq!(t.desc, hub_ui::KEY_NOT_CLEARED);
}

#[test]
fn providers_debug_never_prints_typed_secrets() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    h.get_by_label("OpenAI \u{b7} ChatGPT").click();
    h.run();
    let field = h
        .query_all_by_label("OPENAI_API_KEY")
        .last()
        .expect("key field");
    field.click();
    h.run();
    h.query_all_by_label("OPENAI_API_KEY")
        .last()
        .expect("key field")
        .type_text("sk-secret-9876");
    h.run();
    let shown = format!("{:?}", h.state().area);
    assert!(!shown.contains("sk-secret-9876"), "{shown}");
}

#[test]
fn providers_hub_shows_the_subscription_notice() {
    let h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(
        h.query_by_label_contains("Subscriptions are not unlimited agent time.")
            .is_some()
    );
}

#[test]
fn providers_debug_never_prints_the_one_time_code() {
    use lucid_ui::areas::providers::hub_signin::Flow;
    for flow in [
        Flow::ShowCode {
            started: true,
            code: Some("WXYZ-1234".into()),
            url: None,
            failed: None,
        },
        Flow::Copilot {
            out: Some("Enter WXYZ-1234".into()),
        },
    ] {
        let shown = format!("{flow:?}");
        assert!(!shown.contains("WXYZ-1234"), "{shown}");
    }
}

#[test]
fn providers_hub_reload_keeps_unsaved_field_text() {
    let engine = FakeEngine::new(Mode::Ok);
    engine.set_auth(round2_auth());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    h.get_by_label("Amazon \u{b7} Bedrock").click();
    h.run();
    h.get_by_label("AWS_REGION").click();
    h.run();
    h.get_by_label("AWS_REGION").type_text("-edited");
    h.run();
    let typed = h.get_by_label("AWS_REGION").value();
    assert!(typed.as_deref().is_some_and(|v| v.contains("-edited")));
    away_and_back(&mut h);
    h.run();
    assert_eq!(h.get_by_label("AWS_REGION").value(), typed);
}

#[test]
fn providers_older_sign_in_landing_keeps_the_other_cards_flow() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut auth = parse(&round2_auth());
    engine.set_auth(auth.to_string());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Google \u{b7} Gemini").click();
    h.run();
    press_below(&mut h, "Connect via OAuth");
    h.run();
    h.get_by_label("GitHub \u{b7} Copilot").click();
    h.run();
    press_below(&mut h, "Connect via OAuth");
    h.run();
    let field = "GitHub Enterprise domain (blank for github.com)";
    assert!(h.query_by_label(field).is_some());
    h.state().requests.take_toasts();
    for list in ["majors", "open"] {
        for p in auth["data"][list].as_array_mut().into_iter().flatten() {
            if p["oauthId"] == "google-gemini-cli" {
                p["oauthActive"] = json!(true);
            }
        }
    }
    engine.set_auth(auth.to_string());
    // Gemini displaced a model, so the toast follows the steps that try to put it back.
    for _ in 0..24 {
        h.step();
    }
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts
            .iter()
            .any(|t| t.title == "Connected - models updated"),
        "{toasts:?}"
    );
    assert!(h.query_by_label(field).is_some(), "Copilot box stays open");
}

#[test]
fn providers_card_shows_the_budget_or_says_it_is_unknown() {
    // The fake's `/api/memory` reply holds no `budgets`, which is an unreadable report.
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    h.get_by_label("OpenAI \u{b7} ChatGPT").click();
    h.run();
    assert!(
        h.query_by_label(lucid_ui::areas::providers::budgets::UNREAD)
            .is_some()
    );
}

fn key_accounts() -> Value {
    json!({ "anthropic": [
        { "id": "key:w", "name": "Work", "kind": "key", "active": true, "keyLast4": "0001", "removable": true },
        { "id": "key:h", "name": "Home", "kind": "key", "active": false, "keyLast4": "0002", "removable": true }
    ] })
}

fn removes() -> [String; 1] {
    [r#"{"accountId":"key:w","providerId":"anthropic"}"#.to_string()]
}

/// Removing the account in use says so first, and afterwards that none is in use, with the
/// next one a press away. Nothing is switched on its own.
#[test]
fn providers_removing_the_account_in_use_says_so_and_offers_the_next() {
    let engine = FakeEngine::new(Mode::Ok);
    *engine.accounts.lock().expect("lock") = key_accounts();
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_claude(&mut h);
    h.query_all_by_label("Remove this account")
        .next()
        .expect("trash")
        .click();
    h.run();
    assert!(
        h.query_by_label("\"Work\" is the account in use. Really remove it and its saved key?")
            .is_some()
    );
    *engine.accounts.lock().expect("lock") = json!({ "anthropic": [
        { "id": "key:h", "name": "Home", "kind": "key", "active": false, "keyLast4": "0002", "removable": true }
    ] });
    h.get_by_label("OK").click();
    h.run();
    h.run();
    assert_eq!(engine.posts("/api/accounts/remove"), removes());
    assert_eq!(engine.posts("/api/accounts/switch"), [""; 0]);
    let toasts = h.state().requests.take_toasts();
    let said = toasts
        .iter()
        .find(|t| t.title == "No account is in use now")
        .expect("said");
    let labels: Vec<_> = said.actions.iter().map(ToastAction::label).collect();
    assert_eq!(labels, ["OK", "Use Home"]);
    said.actions[1].press();
    h.run();
    h.run();
    assert_eq!(
        engine.posts("/api/accounts/switch"),
        [r#"{"accountId":"key:h","providerId":"anthropic"}"#]
    );
}

#[test]
fn providers_enter_in_the_key_field_adds_the_account() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_claude(&mut h);
    for (field, typed) in [
        ("Account name", "Team"),
        ("Key for the new account", "sk-9"),
    ] {
        h.query_all_by_label(field).next().expect("field").click();
        h.run();
        h.query_all_by_label(field)
            .next()
            .expect("field")
            .type_text(typed);
        h.run();
    }
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert_eq!(engine.posts("/api/accounts/add").len(), 1);
}

/// A card opened near the bottom is scrolled into view: its head is where the eye is.
#[test]
fn providers_an_opened_card_is_brought_into_view() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", Vec2::new(760.0, 1400.0), Box::new(engine));
    // The window ends just under the tile, as at the fold.
    let tile = h.get_by_label("Google \u{b7} Gemini").rect();
    let size = Vec2::new(760.0, tile.bottom() + 4.0);
    h.set_size(size);
    h.run();
    h.get_by_label("Google \u{b7} Gemini").click();
    for _ in 0..30 {
        h.step();
    }
    let name = h
        .query_all_by_label("Account name")
        .next()
        .expect("the card's add row")
        .rect();
    assert!(
        name.bottom() <= size.y && name.top() >= 0.0,
        "the card is out of view: {name:?}"
    );
}

#[test]
fn providers_a_lost_sign_in_is_said_on_its_card() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut auth: Value = serde_json::from_str(SAMPLE).expect("sample");
    let claude = auth["data"]["majors"]
        .as_array_mut()
        .expect("majors")
        .iter_mut()
        .find(|p| p["id"] == "anthropic")
        .expect("claude");
    claude["oauthActive"] = json!(false);
    claude["relogin"] = json!({ "reason": "expired" });
    engine.set_auth(auth.to_string());
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    open_claude(&mut h);
    assert!(
        h.query_by_label_contains("Your sign-in here ended. Log in again")
            .is_some()
    );
}
