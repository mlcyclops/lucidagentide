// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The model picker: golden checks of the `model_families.ts` / `model_favorites.ts` port
//! against fixtures the TypeScript wrote (native/fixtures/lucid-ui/providers/picker/), and the
//! drawn picker driven through a fake engine.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::providers::picker::{
    ADD_PROVIDERS, CurateOpts, ModelConfig, PickerScreen, curated_models, fallback_models,
};
use lucid_ui::areas::providers::picker_families as f;
use lucid_ui::areas::providers::picker_families::{LocalProviderRef, ModelOption};
use lucid_ui::areas::{
    AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Method, NoEngine, Requests,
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
    NoClaude,
}

#[derive(Debug, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    mode: Mode,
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
            (_, "/api/config" | "/api/config/refresh") => {
                ok(config_json("anthropic/claude-opus-5-5", IDS))
            }
            (_, "/api/setConfig") => {
                let v: Value = serde_json::from_str(&body).expect("body");
                ok(config_json(v["value"].as_str().expect("value"), IDS))
            }
            (Mode::NoClaude, "/api/auth") => {
                Ok(SAMPLE.replace("\"oauthActive\": true", "\"oauthActive\": false"))
            }
            (_, "/api/auth") => Ok(SAMPLE.to_owned()),
            (_, "/api/asksage") => ok(json!({ "configured": true, "only": false })),
            (_, "/api/china-ack") => ok(json!({ "acknowledged": false })),
            (_, "/api/build-info") => ok(json!({ "platform": "linux" })),
            (_, "/api/local-providers") => ok(json!({ "providers": [
                { "ompProvider": "dgx-spark", "enabled": true, "models": [{ "id": "glm-5.3-flash" }, { "id": "qwen-next" }] }
            ] })),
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
}

fn harness(theme_id: &'static str, size: Vec2, engine: Box<dyn Engine>) -> Harness<'static, Rig> {
    let rig = Rig {
        screen: PickerScreen::new(),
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
                rig.screen.ui(ui, &ctx);
            });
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
    assert!(h.query_by_label("Favorites  1").is_none());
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
fn providers_picker_footer_opens_hub_and_restart_toasts() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Ok)));
    h.get_by_label(ADD_PROVIDERS).click();
    h.run();
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Providers));
    h.get_by_label("Restart now").click();
    h.run();
    let t = h.state().requests.take_toasts();
    assert!(
        t.iter().any(|t| t.title.starts_with("Restarting LUCID")),
        "{t:?}"
    );
}

#[test]
fn providers_picker_login_opens_oauth_page() {
    let eng = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(eng.clone()));
    if h.query_all_by_label("Login").next().is_none() {
        h.get_by_label_contains("Login").click();
        h.run();
    }
    h.query_all_by_label("Login")
        .next()
        .expect("a Login button")
        .click();
    h.run();
    h.run();
    assert_eq!(eng.posts("/api/auth/oauth").len(), 1);
    assert_eq!(
        h.state().requests.take_external(),
        ["https://accounts.example.com/oauth"]
    );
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
    let want = fallback_models();
    assert_eq!(want.options.len(), 4);
    assert!(h.query_all_by_label("Claude Opus 5.5").count() >= 1);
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
