// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The model picker: golden checks of the `model_families.ts` / `model_favorites.ts` port
//! against fixtures the TypeScript wrote (native/fixtures/lucid-ui/providers/picker/), and the
//! drawn picker driven through a fake engine.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::providers::picker::{
    ADD_PROVIDERS, CurateOpts, FABLE_PICKED_WARN, FAVS_KEY, LOGIN_MENU, LoginPress, ModelConfig,
    POLICY_FAILED, PickerScreen, RESTART_HINT, clean_model_name, curated_models, fallback_models,
};
use lucid_ui::areas::providers::picker_families as f;
use lucid_ui::areas::providers::picker_families::{LocalProviderRef, ModelOption};
use lucid_ui::areas::{
    AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, NoEngine,
    Requests, UiPrefs,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use serde_json::{Value, json};

const FAM: &str = include_str!("../../../fixtures/lucid-ui/providers/picker/families.json");
const SAMPLE: &str = include_str!("../../../fixtures/lucid-ui/providers/auth_sample.json");
const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(760.0, 560.0);

fn fx() -> Value {
    serde_json::from_str(FAM).expect("fixture parses")
}
fn g<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.get(k).unwrap_or_else(|| panic!("missing {k}"))
}
fn arr(v: &Value) -> &[Value] {
    v.as_array().expect("array")
}
fn s(v: &Value) -> &str {
    v.as_str().expect("string")
}
fn strs(v: &Value) -> Vec<String> {
    arr(v).iter().map(|x| s(x).to_owned()).collect()
}
fn opt(v: &Value) -> ModelOption {
    ModelOption::new(
        s(g(v, "value")),
        v.get("name").and_then(Value::as_str).unwrap_or_default(),
    )
}
fn opts(ids: &[String]) -> Vec<ModelOption> {
    ids.iter()
        .map(|v| ModelOption::new(v.clone(), v.rsplit('/').next().unwrap_or(v)))
        .collect()
}
fn values(ms: &[ModelOption]) -> Vec<String> {
    ms.iter().map(|m| m.value.clone()).collect()
}

#[test]
fn providers_picker_golden_per_id() {
    let v = fx();
    let local: HashSet<String> = ["dgx-spark".to_owned()].into();
    let vertex: HashSet<String> = ["google-vertex".to_owned()].into();
    for c in arr(g(&v, "perId")) {
        let id = s(g(c, "id"));
        assert_eq!(f::family_of(id).id, s(g(c, "family")), "family {id}");
        assert_eq!(f::provider_prefix_of(id), s(g(c, "prefix")), "{id}");
        assert_eq!(Value::from(f::is_gov_model(id)), *g(c, "gov"), "gov {id}");
        assert_eq!(
            Value::from(f::is_embedding_model(id)),
            *g(c, "embedding"),
            "embed {id}"
        );
        assert_eq!(
            Value::from(f::is_auxiliary_model(id)),
            *g(c, "auxiliary"),
            "aux {id}"
        );
        assert_eq!(
            Value::from(f::is_china_model(id)),
            *g(c, "china"),
            "china {id}"
        );
        assert_eq!(f::gpt_version(id), g(c, "gptVersion").as_f64(), "gptv {id}");
        assert_eq!(
            Value::from(f::is_rejected_by_provider(id)),
            *g(c, "rejected"),
            "rej {id}"
        );
        assert_eq!(
            Value::from(f::is_deprecated_model(id)),
            *g(c, "deprecated"),
            "dep {id}"
        );
        assert_eq!(
            Value::from(f::capability_tier(id)),
            *g(c, "tier"),
            "tier {id}"
        );
        assert_eq!(
            Value::from(f::is_api_only_model(id)),
            *g(c, "apiOnly"),
            "api {id}"
        );
        assert_eq!(
            Value::from(f::is_local_model(id, &local)),
            *g(c, "local"),
            "local {id}"
        );
        assert_eq!(f::provider_label_of(id), s(g(c, "label")), "label {id}");
        assert_eq!(
            Value::from(f::is_unconfigured_ambient_model(id, &vertex)),
            *g(c, "ambient"),
            "amb {id}"
        );
    }
    for c in arr(g(&v, "special")) {
        let m = opt(g(c, "m"));
        assert_eq!(
            Value::from(f::is_special_variant_model(&m)),
            *g(c, "out"),
            "{m:?}"
        );
    }
    for c in arr(g(&v, "platform")) {
        let pl = g(c, "platform").as_str();
        assert_eq!(
            Value::from(f::provider_allowed_on_platform(s(g(c, "provider")), pl)),
            *g(c, "out")
        );
    }
    for c in arr(g(&v, "hints")) {
        let i: Vec<bool> = arr(g(c, "input"))
            .iter()
            .map(|b| b.as_bool().expect("bool"))
            .collect();
        let h = f::no_response_restart_hint(f::RestartInput {
            cloud_connected: i[0],
            cloud_models_listed: i[1],
            failed_is_local: i[2],
        });
        assert_eq!(Value::from(h.strong), *g(c, "strong"));
        assert_eq!(h.text, s(g(c, "text")));
    }
}

#[test]
fn providers_picker_golden_ranking() {
    let v = fx();
    for c in arr(g(&v, "defaultCases")) {
        let name = s(g(c, "name"));
        let list = opts(&strs(g(c, "input")));
        let got = f::preferred_default_model(&list, &|_| true).map(|m| m.value.as_str());
        assert_eq!(got, g(c, "output").as_str(), "default {name}");
        let top = f::top_model(&list, &|_| true).map(|m| m.value.as_str());
        assert_eq!(top, g(c, "top").as_str(), "top {name}");
        let not_anthropic = |v: &str| !v.starts_with("anthropic/");
        let got = f::preferred_default_model(&list, &not_anthropic).map(|m| m.value.as_str());
        assert_eq!(got, g(c, "acceptNotAnthropic").as_str(), "accept {name}");
        let top = f::top_model(&list, &not_anthropic).map(|m| m.value.as_str());
        assert_eq!(top, g(c, "topNotAnthropic").as_str(), "top accept {name}");
    }
    let sc = g(&v, "sortCases");
    let want = strs(g(sc, "newest"));
    let mut got = want.clone();
    got.sort_by(|a, b| f::cmp_models_newest_first(a, b));
    assert_eq!(got, want, "newest");
    let want = strs(g(sc, "byLevel"));
    let mut got = want.clone();
    got.reverse();
    got.sort_by(|a, b| f::cmp_models_by_level(a, b));
    assert_eq!(got, want, "byLevel");
    let ids = strs(g(sc, "newest"));
    let mut by_input: Vec<String> = arr(g(&v, "perId"))
        .iter()
        .map(|c| s(g(c, "id")).to_owned())
        .collect();
    let o = opts(&by_input);
    assert_eq!(
        values(&f::sort_gov_first_by_level(&o)),
        strs(g(sc, "govFirst")),
        "govFirst"
    );
    by_input.sort();
    let mut ids_sorted = ids;
    ids_sorted.sort();
    assert_eq!(by_input, ids_sorted);

    let oc = g(&v, "orderCase");
    let sessions: Vec<(String, f64)> = arr(g(oc, "sessions"))
        .iter()
        .map(|r| (s(&r[0]).to_owned(), r[1].as_f64().expect("num")))
        .collect();
    let input: Vec<ModelOption> = arr(g(oc, "input")).iter().map(opt).collect();
    let usage = f::usage_from_sessions(&sessions);
    assert_eq!(
        values(&f::order_by_usage(&input, &usage)),
        strs(g(oc, "output"))
    );
}

#[test]
fn providers_picker_golden_groups_and_local() {
    let v = fx();
    let all: Vec<String> = arr(g(&v, "perId"))
        .iter()
        .map(|c| s(g(c, "id")).to_owned())
        .collect();
    let o = opts(&all);
    for c in arr(g(&v, "filters")) {
        assert_eq!(
            values(&f::filter_models(&o, s(g(c, "q")))),
            strs(g(c, "output")),
            "q {}",
            g(c, "q")
        );
    }
    for c in arr(g(&v, "groups")) {
        let order: Option<Vec<String>> = g(c, "order").as_array().map(|_| strs(g(c, "order")));
        let order_refs: Option<Vec<&str>> = order
            .as_ref()
            .map(|o| o.iter().map(String::as_str).collect());
        let got = f::group_by_family(&o, order_refs.as_deref());
        let want = arr(g(c, "output"));
        assert_eq!(got.len(), want.len());
        for ((fam, ms), w) in got.iter().zip(want) {
            assert_eq!(fam.id, s(&w[0]));
            assert_eq!(fam.label, s(&w[1]));
            assert_eq!(values(ms), strs(&w[2]), "{}", fam.id);
        }
    }
    let l = g(&v, "local");
    let lps: Vec<LocalProviderRef> = arr(g(l, "providers"))
        .iter()
        .map(|p| LocalProviderRef {
            omp_provider: s(g(p, "ompProvider")).to_owned(),
            enabled: g(p, "enabled").as_bool().expect("bool"),
            models: arr(g(p, "models"))
                .iter()
                .map(|m| s(g(m, "id")).to_owned())
                .collect(),
            enclave: false,
        })
        .collect();
    let prefixes = f::local_prefix_set(&lps);
    let mut got: Vec<_> = prefixes.iter().cloned().collect();
    got.sort();
    assert_eq!(got, strs(g(l, "prefixes")));
    assert_eq!(
        values(&f::split_local_models(&o, &prefixes).0),
        strs(g(l, "split"))
    );
    let pending = f::pending_local_models(&lps, &o);
    let want: Vec<ModelOption> = arr(g(l, "pending")).iter().map(opt).collect();
    assert_eq!(pending, want);
}

#[test]
fn providers_picker_golden_favorites() {
    let v = fx();
    let fav = g(&v, "favorites");
    assert_eq!(Value::from(f::MAX_FAVS), *g(fav, "max"));
    for c in arr(g(fav, "parse")) {
        assert_eq!(
            f::parse_favs(g(c, "raw").as_str()),
            strs(g(c, "out")),
            "{}",
            g(c, "raw")
        );
    }
    for c in arr(g(fav, "toggle")) {
        assert_eq!(
            f::toggle_fav(&strs(g(c, "favs")), s(g(c, "value"))),
            strs(g(c, "out"))
        );
    }
    let models = opts(&["a".into(), "b".into(), "c".into()]);
    for c in arr(g(fav, "starred")) {
        assert_eq!(
            values(&f::starred_of(&models, &strs(g(c, "favs")))),
            strs(g(c, "out"))
        );
    }
    for c in arr(g(fav, "offered")) {
        let got = f::offered_models(&models, &strs(g(c, "favs")), s(g(c, "current")));
        assert_eq!(values(&got), strs(g(c, "out")));
    }
}

#[test]
fn providers_picker_curation_hides_and_keeps_current() {
    let cfg = ModelConfig {
        current: "openai/gpt-4o".into(),
        options: opts(&[
            "openai/gpt-4o".into(),
            "anthropic/claude-opus-5".into(),
            "ollama/nomic-embed-text".into(),
            "asksage-openai/gpt-5.6".into(),
            "deepseek/deepseek-v4".into(),
            "dgx-spark/glm-5.3".into(),
            "amazon-bedrock/claude-opus-5".into(),
            "apple/on-device".into(),
        ]),
    };
    let base = CurateOpts {
        local: ["dgx-spark".to_owned()].into(),
        ..CurateOpts::default()
    };
    let got = values(&curated_models(&cfg, &base));
    assert_eq!(
        got,
        [
            "openai/gpt-4o",
            "anthropic/claude-opus-5",
            "dgx-spark/glm-5.3"
        ],
        "deprecated current kept on top"
    );
    let open = CurateOpts {
        gov_ok: true,
        china_ok: true,
        platform: Some("darwin".into()),
        credentialed: ["amazon-bedrock".to_owned()].into(),
        ..base
    };
    let got = values(&curated_models(&cfg, &open));
    for want in [
        "asksage-openai/gpt-5.6",
        "deepseek/deepseek-v4",
        "amazon-bedrock/claude-opus-5",
        "apple/on-device",
    ] {
        assert!(got.iter().any(|g| g == want), "{want} in {got:?}");
    }
    assert_eq!(got[0], "openai/gpt-4o");
    assert_eq!(got[1], "asksage-openai/gpt-5.6", "gov first");
}

// ---- drawn picker ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Ok,
    Fail,
    Empty,
    /// The list of an earlier run is there, omp's own is not.
    Old,
    /// The same, and omp does not start.
    OldOnly,
    NoClaude,
    Lockdown,
    ManagedLockdown,
    Collide,
    /// `/api/managed` fails.
    PolicyFails,
    /// Lockdown, and the enclave host says `"enabled": "true"` (a string).
    LockdownStrEnabled,
    /// The sample plus a signed-out GitHub Copilot card.
    Copilot,
}

#[derive(Debug, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    mode: Mode,
    /// Set mid-test: the user switched CUI lockdown on.
    locked: Arc<AtomicBool>,
}

fn config_json(current: &str, ids: &[&str]) -> Value {
    let options: Vec<Value> = ids
        .iter()
        .map(|v| json!({ "value": v, "name": human(v) }))
        .collect();
    json!([{ "id": "model", "name": "Model", "currentValue": current, "options": options },
           { "id": "thinking", "currentValue": "high", "options": [] }])
}

fn human(v: &str) -> String {
    lucid_ui::areas::providers::relogin::human_model_id(v)
}

const IDS: &[&str] = &[
    "anthropic/claude-opus-5-5",
    "anthropic/claude-sonnet-5-5",
    "anthropic/claude-fable-5-2",
    "openai/gpt-6-astra",
    "openai/gpt-6-sol",
    "asksage-openai/gpt-5.6-luna",
    "google/gemini-4-neon",
    "xai/grok-4.7",
    "dgx-spark/glm-5.3-flash",
    "openai/tab_flash",
];

impl FakeEngine {
    fn new(mode: Mode) -> Self {
        Self {
            calls: Arc::default(),
            mode,
            locked: Arc::default(),
        }
    }
    fn posts(&self, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.method == Method::Post && c.path == path)
            .map(|c| c.body.clone().unwrap_or_default())
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        let body = call.body.clone().unwrap_or_default();
        self.calls.lock().expect("lock").push(call);
        let ok = |d: Value| Ok(json!({ "ok": true, "data": d }).to_string());
        let r: Result<String, EngineError> = match (self.mode, path.as_str()) {
            (Mode::Fail, _) => Err(EngineError::Failed("engine said no".into())),
            (Mode::Empty, "/api/config") => ok(json!([])),
            (Mode::Old | Mode::OldOnly, "/api/config") => {
                let data = config_json("xai/grok-4.7", &["xai/grok-4.7"]);
                Ok(json!({ "ok": true, "data": data, "asOf": 1 }).to_string())
            }
            (Mode::OldOnly, "/api/config?fresh=1") => Err(EngineError::Failed("no omp".into())),
            (_, "/api/config?fresh=1") => ok(config_json("openai/gpt-6-sol", IDS)),
            (Mode::Collide, "/api/config") => ok(config_json(
                "xai/grok-4.7",
                &["xai/grok-4.7", "xai-oauth/grok-4.7"],
            )),
            (_, "/api/config" | "/api/config/refresh") => {
                ok(config_json("anthropic/claude-opus-5-5", IDS))
            }
            (_, "/api/setConfig") => {
                let v: Value = serde_json::from_str(&body).expect("body");
                ok(config_json(v["value"].as_str().expect("value"), IDS))
            }
            (Mode::Copilot, "/api/auth") => {
                let mut v: Value = serde_json::from_str(SAMPLE).expect("sample");
                v["data"]["majors"].as_array_mut().expect("majors").push(json!({
                    "id": "github-copilot", "name": "GitHub Copilot", "env": "", "oauthId": "github-copilot",
                    "canOauth": true, "oauthActive": false, "keySet": false
                }));
                Ok(v.to_string())
            }
            (Mode::NoClaude, "/api/auth") => {
                Ok(SAMPLE.replace("\"oauthActive\": true", "\"oauthActive\": false"))
            }
            (_, "/api/auth") => Ok(SAMPLE.to_owned()),
            (Mode::Lockdown | Mode::ManagedLockdown | Mode::LockdownStrEnabled, "/api/asksage") => {
                ok(json!({ "configured": true, "only": true }))
            }
            (_, "/api/asksage") => {
                ok(json!({ "configured": true, "only": self.locked.load(Ordering::SeqCst) }))
            }
            (Mode::PolicyFails, "/api/managed") => {
                Err(EngineError::Failed("engine said no".into()))
            }
            (Mode::ManagedLockdown, "/api/managed") => ok(json!({ "asksageOnly": true })),
            (_, "/api/managed") => ok(json!({ "asksageOnly": false })),
            (_, "/api/sessions") => ok(json!({ "sessions": [
                { "model": "openai/gpt-6-sol", "updatedAt": 50 },
                { "model": "-", "updatedAt": 99 }
            ] })),
            (_, "/api/china-ack") => ok(json!({ "acknowledged": false })),
            (_, "/api/build-info") => ok(json!({ "platform": "linux" })),
            (Mode::LockdownStrEnabled, "/api/local-providers") => ok(json!({ "providers": [
                { "ompProvider": "dgx-spark", "enabled": "true", "enclave": true, "models": [{ "id": "glm-5.3-flash" }] }
            ] })),
            (_, "/api/local-providers") => ok(json!({ "providers": [
                { "ompProvider": "dgx-spark", "enabled": true, "enclave": true, "models": [{ "id": "glm-5.3-flash" }, { "id": "qwen-next" }] }
            ] })),
            (_, "/api/modes") => ok(json!({ "current": "default", "ui": "agent" })),
            (_, "/api/auth/oauth") => ok(json!({ "url": "https://accounts.example.com/oauth" })),
            _ => ok(Value::Null),
        };
        reply(r);
    }
    fn is_running(&self) -> bool {
        self.mode != Mode::Fail
    }
}

struct Rig {
    screen: PickerScreen,
    engine: Box<dyn Engine>,
    requests: Requests,
    theme: &'static str,
    /// An overlay (Settings) is drawn on top of the picker.
    covered: bool,
    /// The preferences store; none keeps nothing.
    prefs: Option<std::rc::Rc<MemPrefs>>,
}

fn harness(theme_id: &'static str, size: Vec2, engine: Box<dyn Engine>) -> Harness<'static, Rig> {
    built(theme_id, size, engine, None)
}

fn harness_with(
    theme_id: &'static str,
    size: Vec2,
    engine: Box<dyn Engine>,
    prefs: std::rc::Rc<MemPrefs>,
) -> Harness<'static, Rig> {
    built(theme_id, size, engine, Some(prefs))
}

fn built(
    theme_id: &'static str,
    size: Vec2,
    engine: Box<dyn Engine>,
    prefs: Option<std::rc::Rc<MemPrefs>>,
) -> Harness<'static, Rig> {
    let rig = Rig {
        prefs,
        screen: PickerScreen::new(),
        engine,
        requests: Requests::default(),
        theme: theme_id,
        covered: false,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, rig: &mut Rig| {
            let palette = theme::palette(rig.theme).expect("palette");
            theme::apply(ui.ctx(), palette);
            egui::CentralPanel::default().show(ui, |ui| {
                let mut ctx = AreaCtx::new(palette, &rig.requests, rig.engine.as_ref());
                if let Some(prefs) = &rig.prefs {
                    ctx = ctx.with_prefs(prefs.as_ref());
                }
                rig.screen.ui(ui, &ctx);
            });
            if rig.covered {
                egui::Modal::new(egui::Id::unique("over")).show(ui.ctx(), |ui| {
                    ui.label("Settings");
                });
            }
        },
        rig,
    );
    h.run();
    h.run();
    h
}

fn evidence(name: &str, theme_id: &'static str, size: Vec2) {
    let mut h = harness(theme_id, size, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(
        h.query_by_label_contains("Anthropic Claude").is_some(),
        "{name}: drew"
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(dir));
}

#[test]
fn providers_picker_lucid_dark_wide() {
    evidence(
        "SETTINGS-518-picker-after-lucid-dark-wide",
        "lucid-dark",
        WIDE,
    );
}
#[test]
fn providers_picker_lucid_dark_narrow() {
    evidence(
        "SETTINGS-518-picker-after-lucid-dark-narrow",
        "lucid-dark",
        NARROW,
    );
}
#[test]
fn providers_picker_lucid_light_wide() {
    evidence(
        "SETTINGS-518-picker-after-lucid-light-wide",
        "lucid-light",
        WIDE,
    );
}
#[test]
fn providers_picker_lucid_light_narrow() {
    evidence(
        "SETTINGS-518-picker-after-lucid-light-narrow",
        "lucid-light",
        NARROW,
    );
}

#[test]
fn providers_picker_sections_order_and_hidden_rows() {
    let h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    let labels: Vec<String> = h
        .query_all_by_role(egui::accesskit::Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    let pos = |t: &str| {
        labels
            .iter()
            .position(|l| l.contains(t))
            .unwrap_or_else(|| panic!("{t} in {labels:?}"))
    };
    assert!(
        pos("Local (self-hosted)") < pos("OpenAI GPT"),
        "local pinned top"
    );
    assert!(
        pos("OpenAI GPT") < pos("Google Gemini") && pos("Google Gemini") < pos("Anthropic Claude"),
        "AskSage order"
    );
    assert!(
        h.query_by_label_contains("Qwen-next loads after a restart")
            .is_none()
    );
    assert!(
        h.query_by_label_contains("qwen-next loads after a restart")
            .is_some(),
        "pending row"
    );
    assert!(
        h.query_by_label_contains("Tab_flash").is_none(),
        "aux hidden"
    );
    assert!(h.query_by_label("Gov").is_some(), "gov pill");
}

#[test]
fn providers_picker_star_pins_and_never_selects() {
    let eng = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng.clone()));
    assert!(h.query_by_label_contains("Favorites").is_none());
    h.query_all_by_label("Star").next().expect("a star").click();
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("Favorites").is_some(),
        "favorites section"
    );
    assert_eq!(h.state().screen.favorites().len(), 1);
    assert!(eng.posts("/api/setConfig").is_empty(), "star never selects");
    h.query_all_by_label("Unstar")
        .next()
        .expect("unstar")
        .click();
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Favorites").is_none());
}

#[test]
fn providers_picker_pick_posts_set_config() {
    let eng = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng.clone()));
    h.get_by_label("Grok 4.7").click();
    h.run();
    h.run();
    let posts = eng.posts("/api/setConfig");
    assert_eq!(posts.len(), 1);
    let v: Value = serde_json::from_str(&posts[0]).expect("json");
    assert_eq!(v, json!({ "configId": "model", "value": "xai/grok-4.7" }));
}

#[test]
fn providers_picker_search_filters_and_empty_state() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    h.get_by_label("Search models").click();
    h.run();
    h.get_by_label("Search models").type_text("gemini");
    h.run();
    h.run();
    assert!(h.query_by_label("Gemini 4 Neon").is_some());
    assert!(h.query_by_label("Grok 4.7").is_none());
    h.get_by_label("Search models").type_text("zzz");
    h.run();
    h.run();
    assert!(h.query_by_label_contains("No models match").is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    h.run();
    assert!(
        h.query_by_label("Grok 4.7").is_some(),
        "Esc clears the search"
    );
}

#[test]
fn providers_picker_family_collapses() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(h.query_by_label("Grok 4.7").is_some());
    h.get_by_label_contains("xAI Grok").click();
    h.run();
    h.run();
    assert!(h.query_by_label("Grok 4.7").is_none(), "collapsed");
}

#[test]
fn providers_picker_footer_opens_hub_and_pending_is_honest() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    h.get_by_label(ADD_PROVIDERS).click();
    h.run();
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Providers));
    assert!(
        h.query_by_label("Restart now").is_none(),
        "no fake relaunch"
    );
    assert!(h.query_by_label_contains(RESTART_HINT).is_some());
}

#[test]
fn providers_picker_login_asks_the_area_once_and_starts_nothing_itself() {
    let eng = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng.clone()));
    if h.query_all_by_label("Login").next().is_none() {
        h.get_by_label(LOGIN_MENU).click();
        h.run();
    }
    h.query_all_by_label("Login")
        .next()
        .expect("a Login button")
        .click();
    h.run();
    h.run();
    assert!(matches!(
        h.state_mut().screen.take_login(),
        Some(LoginPress::Direct(_))
    ));
    assert!(eng.posts("/api/auth/oauth").is_empty(), "the area posts it");
}

#[test]
fn providers_picker_stars_survive_a_new_picker_and_a_damaged_store() {
    let prefs = std::rc::Rc::new(MemPrefs::default());
    let star = |prefs: std::rc::Rc<MemPrefs>| {
        let eng = FakeEngine::new(Mode::Ok);
        let mut h = harness_with("lucid-dark", WIDE, Box::new(eng), prefs);
        h.run();
        h
    };
    let mut h = star(std::rc::Rc::clone(&prefs));
    h.query_all_by_label("Star").next().expect("a star").click();
    h.run();
    h.run();
    let kept = h.state().screen.favorites().to_vec();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        prefs.get(FAVS_KEY),
        Some(serde_json::to_string(&kept).expect("json"))
    );
    let h = star(std::rc::Rc::clone(&prefs));
    assert_eq!(h.state().screen.favorites(), kept);
    assert!(h.query_by_label_contains("Favorites").is_some());

    prefs.set(FAVS_KEY, "{not json").expect("memory");
    let mut h = star(std::rc::Rc::clone(&prefs));
    assert!(h.state().screen.favorites().is_empty(), "damaged");
    h.query_all_by_label("Star").next().expect("a star").click();
    h.run();
    h.run();
    assert_eq!(h.state().screen.favorites().len(), 1);
    h.query_all_by_label("Unstar")
        .next()
        .expect("unstar")
        .click();
    h.run();
    h.run();
    assert_eq!(prefs.get(FAVS_KEY).as_deref(), Some("[]"));
}

#[test]
fn providers_picker_keeps_a_star_the_store_could_not_write() {
    // A context with no store: every write fails.
    let eng = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng));
    h.query_all_by_label("Star").next().expect("a star").click();
    h.run();
    h.run();
    // Covered and back: the screen reads everything again.
    h.state_mut().covered = true;
    h.run();
    h.state_mut().covered = false;
    h.run();
    h.run();
    assert_eq!(h.state().screen.favorites().len(), 1);
    assert!(h.query_by_label_contains("Favorites").is_some());
}

#[test]
fn providers_picker_unavailable_api_only_without_claude() {
    let h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(
        h.query_by_label("Currently Unavailable").is_none(),
        "Claude signed in"
    );
    let h = harness(
        "lucid-dark",
        WIDE,
        Box::new(FakeEngine::new(Mode::NoClaude)),
    );
    assert!(
        h.query_by_label("Currently Unavailable").is_some(),
        "Claude signed out"
    );
}

#[test]
fn providers_picker_engine_down_shows_offline_list() {
    let h = harness("lucid-dark", WIDE, Box::new(NoEngine));
    assert!(h.query_by_label_contains("engine is not running").is_some());
    for o in fallback_models().options {
        assert!(h.query_all_by_label(&o.name).count() >= 1, "{}", o.name);
    }
    assert!(h.query_all_by_label("Claude Opus 5.6").count() >= 1);
}

#[test]
fn providers_picker_error_and_empty_states() {
    let eng = FakeEngine::new(Mode::Fail);
    let h = harness("lucid-dark", WIDE, Box::new(eng));
    assert!(h.query_by_label_contains("Couldn't load models").is_some());
    let eng = FakeEngine::new(Mode::Empty);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng.clone()));
    assert!(h.query_by_label_contains("No models yet").is_some());
    h.get_by_label("Refresh").click();
    h.run();
    h.run();
    assert_eq!(eng.posts("/api/config/refresh").len(), 1);
    assert!(
        h.query_by_label("Grok 4.7").is_some(),
        "refresh brought models"
    );
}

#[test]
fn providers_picker_usage_order_unused_map_is_identity() {
    let o = opts(&["a/x".into(), "b/y".into()]);
    assert_eq!(f::order_by_usage(&o, &HashMap::new()), o);
}

#[test]
fn providers_picker_golden_lockdown_and_labels() {
    let v = fx();
    for c in arr(g(&v, "labels")) {
        let id = s(g(c, "id"));
        assert_eq!(f::provider_label(id), s(g(c, "out")), "{id:?}");
    }
    let lps: Vec<LocalProviderRef> = arr(g(&v, "lockProviders"))
        .iter()
        .map(|p| LocalProviderRef {
            omp_provider: s(g(p, "ompProvider")).to_owned(),
            enabled: g(p, "enabled").as_bool().expect("bool"),
            models: Vec::new(),
            enclave: g(p, "enclave").as_bool().expect("bool"),
        })
        .collect();
    for case in arr(g(&v, "lockdown")) {
        let lock = if g(case, "managed").as_bool().expect("bool") {
            f::ManagedLock::On
        } else {
            f::ManagedLock::Off
        };
        let set = f::enclave_provider_set(&lps, lock);
        let mut got: Vec<_> = set.iter().cloned().collect();
        got.sort();
        assert_eq!(got, strs(g(case, "set")), "{lock:?}");
        for c in arr(g(case, "cases")) {
            let id = s(g(c, "id"));
            assert_eq!(
                Value::from(f::is_asksage_routed(id)),
                *g(c, "routed"),
                "{id:?}"
            );
            assert_eq!(
                Value::from(f::is_lockdown_routable(id, &set)),
                *g(c, "routable"),
                "{lock:?} {id:?}"
            );
        }
    }
}

#[test]
fn providers_picker_clean_model_name_suffixes() {
    for (input, want) in [
        ("GPT 5.6 \u{b7} AskSage Gov", "GPT 5.6"),
        ("GPT 5.6  \u{b7}   asksage \t  gov  ", "GPT 5.6"),
        ("GPT 5.6 \u{b7} Gov", "GPT 5.6"),
        ("GPT 5.6\u{b7}AskSage", "GPT 5.6"),
        ("GPT AskSage \u{b7} Gov", "GPT AskSage"),
        ("Govern \u{b7} x", "Govern \u{b7} x"),
        ("GPT 5.6 AskSageGov", "GPT 5.6 AskSageGov"),
        ("\u{b7} Gov", "\u{b7} Gov"),
        ("  Plain  ", "Plain"),
    ] {
        assert_eq!(clean_model_name(input), want, "{input:?}");
    }
}

#[test]
fn providers_picker_lockdown_keeps_only_routable_rows() {
    let eng = FakeEngine::new(Mode::Lockdown);
    let h = harness("lucid-dark", WIDE, Box::new(eng));
    assert!(
        h.query_by_label("GPT 5.6 Luna").is_some(),
        "AskSage row kept"
    );
    assert!(
        h.query_by_label("Glm 5.3 Flash").is_some(),
        "enclave row kept"
    );
    for gone in [
        "Grok 4.7",
        "GPT 6 Astra",
        "Gemini 4 Neon",
        "Claude Sonnet 5.5",
    ] {
        assert!(
            h.query_by_label(gone).is_none(),
            "{gone} hidden under lockdown"
        );
    }
    let h = harness(
        "lucid-dark",
        WIDE,
        Box::new(FakeEngine::new(Mode::ManagedLockdown)),
    );
    assert!(h.query_by_label("GPT 5.6 Luna").is_some());
    assert!(
        h.query_by_label("Glm 5.3 Flash").is_none(),
        "managed lock ignores enclaves"
    );
}

#[test]
fn providers_picker_colliding_names_get_a_provider_tag() {
    let h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Collide)));
    assert!(
        h.query_by_label("X sign-in").is_some(),
        "{:?}",
        "xai-oauth tag"
    );
    assert!(h.query_by_label("API key").is_some(), "xai tag");
    let h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(
        h.query_by_label("API key").is_none(),
        "no tag without a collision"
    );
}

#[test]
fn providers_picker_session_usage_orders_family() {
    let h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    let labels: Vec<String> = h
        .query_all_by_role(egui::accesskit::Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    let pos = |t: &str| {
        labels
            .iter()
            .position(|l| l == t)
            .unwrap_or_else(|| panic!("{t}"))
    };
    assert!(
        pos("GPT 6 Sol") < pos("GPT 6 Astra"),
        "recently used Sol leads: {labels:?}"
    );
}

#[test]
fn providers_picker_login_toggle_name_and_expanded() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    let expanded = |h: &Harness<'_, Rig>| {
        h.get_by_label(LOGIN_MENU)
            .accesskit_node()
            .data()
            .is_expanded()
    };
    let first = expanded(&h);
    h.get_by_label(LOGIN_MENU).click();
    h.run();
    h.run();
    assert_ne!(expanded(&h), first, "toggles");
    assert!(first.is_some(), "the toggle reports its expanded state");
}

#[test]
fn providers_picker_hides_models_when_lockdown_is_unknown() {
    let h = harness(
        "lucid-dark",
        WIDE,
        Box::new(FakeEngine::new(Mode::PolicyFails)),
    );
    assert!(h.query_by_label(POLICY_FAILED).is_some());
    assert!(
        h.query_by_label("Grok 4.7").is_none(),
        "no direct rows while lockdown is unknown"
    );
}

#[test]
fn providers_picker_enabled_must_be_literal_true() {
    let h = harness(
        "lucid-dark",
        WIDE,
        Box::new(FakeEngine::new(Mode::LockdownStrEnabled)),
    );
    assert!(h.query_by_label("GPT 5.6 Luna").is_some(), "drew");
    assert!(
        h.query_by_label("Glm 5.3 Flash").is_none(),
        "a string \"true\" does not enable an enclave host"
    );
}

#[test]
fn providers_picker_pick_is_remembered_and_fable_warns() {
    let eng = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng.clone()));
    h.get_by_label("Grok 4.7").click();
    h.run();
    h.run();
    let chosen = eng.posts("/api/model/chosen");
    assert_eq!(chosen.len(), 1);
    let v: Value = serde_json::from_str(&chosen[0]).expect("json");
    assert_eq!(v, json!({ "value": "xai/grok-4.7" }));
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Model: Grok 4.7"),
        "{toasts:?}"
    );
    h.query_all_by_label_contains("Fable")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .expect("Fable row")
        .click();
    h.run();
    h.run();
    let toasts = h.state().requests.take_toasts();
    let t = toasts
        .iter()
        .find(|t| t.desc == FABLE_PICKED_WARN)
        .unwrap_or_else(|| panic!("{toasts:?}"));
    assert_eq!(t.timeout_ms, None, "lasts until dismissed");
}

#[test]
fn providers_picker_copilot_login_opens_its_hub_card() {
    let eng = FakeEngine::new(Mode::Copilot);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng.clone()));
    if h.query_by_label("GitHub Copilot").is_none() {
        h.get_by_label(LOGIN_MENU).click();
        h.run();
    }
    let row = h.get_by_label("GitHub Copilot").rect();
    h.query_all_by_label("Login")
        .find(|n| (n.rect().center().y - row.center().y).abs() < 12.0)
        .expect("Copilot's Login")
        .click();
    h.run();
    h.run();
    assert!(eng.posts("/api/auth/oauth").is_empty(), "no bare post");
    assert_eq!(
        h.state_mut().screen.take_login(),
        Some(LoginPress::Card {
            oauth_id: "github-copilot".to_owned(),
            provider: "github-copilot".to_owned()
        })
    );
}

#[test]
fn providers_picker_rereads_lockdown_when_an_overlay_closes() {
    let engine = FakeEngine::new(Mode::Ok);
    let locked = Arc::clone(&engine.locked);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    assert!(h.query_by_label("Grok 4.7").is_some());
    h.state_mut().covered = true;
    h.run();
    h.run();
    locked.store(true, Ordering::SeqCst);
    h.state_mut().covered = false;
    h.run();
    h.run();
    h.run();
    assert!(
        h.query_by_label("Grok 4.7").is_none(),
        "direct rows hidden under the new lockdown"
    );
}

/// Answers config reads, and keeps every `/api/setConfig` as `how` says.
#[derive(Debug, Clone)]
struct Switching {
    inner: FakeEngine,
    refuse: bool,
}

impl Engine for Switching {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let think = |level: &str| {
            json!({ "ok": true, "data": [
                config_json("anthropic/claude-opus-5-5", IDS)[0],
                { "id": "thinking", "currentValue": level, "options": [
                    { "value": "low", "name": "low" }, { "value": "xhigh", "name": "xhigh" } ] } ] })
            .to_string()
        };
        match call.path.as_str() {
            "/api/config" => reply(Ok(think("low"))),
            "/api/setConfig" if self.refuse => reply(Err(EngineError::Failed("HTTP 500".into()))),
            "/api/setConfig" => reply(Ok(think("xhigh"))),
            _ => self.inner.call(call, reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[expect(clippy::fn_params_excessive_bools, reason = "whether the fake refuses")]
fn switching(refuse: bool) -> Harness<'static, Rig> {
    let engine = Switching {
        inner: FakeEngine::new(Mode::Ok),
        refuse,
    };
    harness("lucid-dark", WIDE, Box::new(engine))
}

#[test]
fn providers_picker_thinking_level_applies_and_an_unconfirmed_one_reverts() {
    for refuse in [false, true] {
        let mut h = switching(refuse);
        h.get_by_label("Thinking level").click();
        h.run();
        h.get_by_label("X-High").click();
        h.run();
        h.run();
        let toasts = h.state().requests.take_toasts();
        let want = if refuse {
            "Couldn't confirm Thinking"
        } else {
            "Thinking: X-High"
        };
        assert!(toasts.iter().any(|t| t.title == want), "{toasts:?}");
        let shown = h.get_by_label("Thinking level");
        let value = shown.accesskit_node().value().unwrap_or_default();
        assert!(!refuse || !value.contains("X-High"), "{value}");
    }
}

/// The engine's side of the Mode switch.
#[derive(Clone)]
struct Modes {
    inner: FakeEngine,
    /// What `/api/modes` says is on.
    on: Arc<Mutex<&'static str>>,
    /// How `/api/uimode` answers: `None` fails, else the mode the engine says is on after it.
    after: Option<&'static str>,
    /// Keeps the answer to `/api/uimode` back.
    held: Option<Arc<Mutex<Vec<EngineReply>>>>,
}

impl std::fmt::Debug for Modes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Modes").finish_non_exhaustive()
    }
}

fn mode_answer(ui: &str) -> String {
    json!({ "ok": true, "data": { "current": "default", "ui": ui } }).to_string()
}

impl Engine for Modes {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        match call.path.as_str() {
            "/api/modes" => reply(Ok(mode_answer(*self.on.lock().expect("lock")))),
            "/api/uimode" => {
                self.inner.calls.lock().expect("lock").push(call);
                match (&self.held, self.after) {
                    (Some(held), _) => held.lock().expect("lock").push(reply),
                    (None, Some(ui)) => reply(Ok(mode_answer(ui))),
                    (None, None) => reply(Err(EngineError::Failed("HTTP 500".into()))),
                }
            }
            _ => self.inner.call(call, reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn modes(on: &'static str, after: Option<&'static str>) -> Modes {
    Modes {
        inner: FakeEngine::new(Mode::Ok),
        on: Arc::new(Mutex::new(on)),
        after,
        held: None,
    }
}

/// The segment that reads as chosen.
fn mode_shown(h: &Harness<'static, Rig>) -> Vec<&'static str> {
    ["Agent", "Ask", "Plan"]
        .into_iter()
        .filter(|m| {
            h.query_by_role_and_label(egui::accesskit::Role::RadioButton, m)
                .is_some_and(|n| {
                    n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
                })
        })
        .collect()
}

#[test]
fn providers_picker_mode_shows_the_engines_and_a_press_asks_for_it() {
    let engine = modes("plan", Some("ask"));
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    assert_eq!(mode_shown(&h), ["Plan"], "omp may have changed it");
    h.get_by_label("Ask").click();
    h.run();
    h.run();
    let sent = engine.inner.posts("/api/uimode");
    assert_eq!(sent, [r#"{"uiMode":"ask"}"#]);
    assert_eq!(mode_shown(&h), ["Ask"]);
    let toasts = h.state().requests.take_toasts();
    assert!(toasts.iter().any(|t| t.title == "Mode: Ask"), "{toasts:?}");
}

#[test]
fn providers_picker_a_mode_the_engine_did_not_confirm_is_not_shown() {
    // It failed, or the engine says another one is on: Ask must not look on while the agent runs freely.
    for after in [None, Some("agent"), Some("a mode of a later version")] {
        let mut h = harness("lucid-dark", WIDE, Box::new(modes("agent", after)));
        h.get_by_label("Ask").click();
        h.run();
        h.run();
        assert_eq!(mode_shown(&h), ["Agent"], "{after:?}");
        let toasts = h.state().requests.take_toasts();
        assert!(
            toasts
                .iter()
                .any(|t| t.title == "Ask mode is not confirmed"),
            "{toasts:?}"
        );
    }
}

#[test]
fn providers_picker_the_mode_is_locked_while_a_change_is_out() {
    let mut engine = modes("agent", None);
    let held = Arc::new(Mutex::new(Vec::new()));
    engine.held = Some(Arc::clone(&held));
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Plan").click();
    h.step();
    h.step();
    h.get_by_label("Agent").click();
    h.step();
    h.step();
    assert_eq!(engine.inner.posts("/api/uimode").len(), 1);
    let reply = held.lock().expect("lock").pop().expect("one change out");
    reply(Ok(mode_answer("plan")));
    h.run();
    assert_eq!(mode_shown(&h), ["Plan"]);
}

#[test]
fn providers_picker_an_unknown_mode_says_so_and_can_be_read_again() {
    let engine = modes("something new", None);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    assert!(mode_shown(&h).is_empty(), "no mode is claimed");
    assert!(h.query_by_label("Couldn't read the mode").is_some());
    *engine.on.lock().expect("lock") = "ask";
    h.get_by_label("Retry").click();
    h.run();
    h.run();
    assert_eq!(mode_shown(&h), ["Ask"]);
}

#[test]
fn providers_picker_refused_model_switch_reverts_with_a_warning() {
    let mut h = switching(true);
    h.get_by_label("Grok 4.7").click();
    h.run();
    h.run();
    let toasts = h.state().requests.take_toasts();
    assert!(
        toasts.iter().any(|t| t.title == "Couldn't confirm Model"),
        "{toasts:?}"
    );
    assert!(h.query_by_label("Claude Opus 5.5 ").is_none());
    let grok = h.get_by_role_and_label(egui::accesskit::Role::Button, "Grok 4.7");
    assert_ne!(
        grok.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "the old model stays selected"
    );
}

#[test]
fn providers_picker_hover_card_waits_then_shows_and_leaves() {
    let mut h = switching(false);
    let at = h.get_by_label("Grok 4.7").rect().center();
    h.hover_at(at);
    h.step();
    assert!(
        h.query_by_label("Token Expense 2 of 5").is_none(),
        "not before 320 ms"
    );
    for _ in 0..8 {
        h.input_mut().time = None;
        h.step();
    }
    h.run_steps(30);
    assert!(h.query_by_label("Token Expense 2 of 5").is_some());
    assert!(h.query_by_label("Intelligence Level 4 of 5").is_some());
    h.hover_at(egui::pos2(2.0, 2.0));
    h.run_steps(3);
    assert!(h.query_by_label("Token Expense 2 of 5").is_none());
}

/// `docs/parity/lean-start.md`: the picker shows the last list until omp has given its own.
#[test]
fn the_picker_shows_the_last_list_and_then_omps_own() {
    for (mode, more) in [(Mode::Old, true), (Mode::OldOnly, false)] {
        let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(mode)));
        h.run();
        // The current model has its name in two places.
        let shows = |name| h.query_all_by_label(name).next().is_some();
        assert!(shows("Grok 4.7"));
        assert_eq!(shows("Gemini 4 Neon"), more);
        assert!(h.query_by_label_contains("Couldn't load models").is_none());
    }
}
