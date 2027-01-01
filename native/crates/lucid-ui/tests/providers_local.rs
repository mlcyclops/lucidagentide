// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Local Providers card: golden checks of the pure ports against fixtures the TypeScript
//! wrote (native/fixtures/lucid-ui/providers/local/gen_fixtures.ts), and the drawn card driven
//! through a fake engine: snapshots, box audit, row controls, the add form, preset chips, the
//! tool-output window select, the endpoint host confirm, Esc and the engine-down and error states.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_models::local_presets::{
    LOCAL_MODEL_PRESETS, LocalModelDef, enrich_model_from_catalog, normalize_model_id,
    preset_for_served_id,
};
use lucid_ui::areas::providers::local_model::{
    EndpointListing, LocalHubTarget, LocalProviderDef, LpForm, ResultWindowView, Tone,
    context_field_value, draft_from_form, local_hub_tiles, models_field_value,
    parse_context_window_field, provider_status, provider_subline, provider_with_discovered,
};
use lucid_ui::areas::providers::local_presets::{preset_chip_label, preset_chip_tip};
use lucid_ui::areas::providers::local_ui::{
    ENCLAVE_LABEL, LocalScreen, PH_CTX, PH_KEY, PH_MODELS, PH_NAME, PH_REKEY, PH_URL,
};
use lucid_ui::areas::{
    AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, NoEngine, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

const LOCAL: &str = include_str!("../../../fixtures/lucid-ui/providers/local/local.json");
const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(760.0, 560.0);

fn fx() -> Value {
    serde_json::from_str(LOCAL).expect("fixture parses")
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().expect("array")
}

fn st(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn refs(v: &Value) -> HashSet<String> {
    arr(v).iter().map(|r| st(r).to_owned()).collect()
}

#[test]
fn providers_local_golden_presets() {
    let f = fx();
    for c in arr(&f["normalize"]) {
        assert_eq!(normalize_model_id(st(&c["input"])), st(&c["output"]), "{c}");
    }
    for c in arr(&f["presetFor"]) {
        let got = preset_for_served_id(st(&c["input"])).map(|p| p.id);
        assert_eq!(got, c["output"].as_str(), "{c}");
    }
    for c in arr(&f["enrich"]) {
        let got = enrich_model_from_catalog(&LocalModelDef::from_json(&c["input"])).to_json();
        assert_eq!(got, c["output"], "{c}");
    }
    let labels: Vec<String> = LOCAL_MODEL_PRESETS.iter().map(preset_chip_label).collect();
    let tips: Vec<String> = LOCAL_MODEL_PRESETS.iter().map(preset_chip_tip).collect();
    assert_eq!(json!(labels), f["chips"]["labels"]);
    assert_eq!(json!(tips), f["chips"]["tips"]);
}

#[test]
fn providers_local_golden_form() {
    let f = fx();
    for c in arr(&f["ctxField"]) {
        let want = &c["output"];
        let got = parse_context_window_field(st(&c["input"]));
        match got {
            Ok(v) => {
                assert!(want.get("error").is_none(), "{c}");
                assert_eq!(v, want.get("value").and_then(Value::as_u64), "{c}");
            }
            Err(e) => assert_eq!(e, st(&want["error"]), "{c}"),
        }
    }
    for c in arr(&f["ctxValue"]) {
        let models: Vec<LocalModelDef> = arr(&c["input"])
            .iter()
            .map(LocalModelDef::from_json)
            .collect();
        assert_eq!(context_field_value(&models), st(&c["output"]), "{c}");
    }
    for c in arr(&f["drafts"]) {
        let i = &c["input"];
        let form = LpForm {
            name: st(&i["name"]).to_owned(),
            base_url: st(&i["baseUrl"]).to_owned(),
            auth: st(&i["auth"]).to_owned(),
            models: st(&i["models"]).to_owned(),
            context_window: i["contextWindow"].as_str().unwrap_or_default().to_owned(),
            external: i["external"].as_bool().unwrap_or(false),
            enclave: i["enclave"].as_bool().unwrap_or(false),
        };
        let d = draft_from_form(&form, 1_700_000_000_000);
        let want = &c["output"];
        assert_eq!(json!(d.errors), want["errors"], "{c}");
        assert_eq!(
            d.needs_key,
            want["needsKey"].as_bool().expect("bool"),
            "{c}"
        );
        assert_eq!(d.def.map(|x| x.to_json()), want.get("def").cloned(), "{c}");
    }
}

#[test]
fn providers_local_golden_rows_window_endpoints() {
    let f = fx();
    let vault = refs(&f["vaultRefs"]);
    for c in arr(&f["providers"]) {
        let p = LocalProviderDef::from_json(&c["input"]);
        let (label, tone) = provider_status(&p, &vault);
        assert_eq!(label, st(&c["status"]["label"]));
        assert_eq!(tone == Tone::Ok, st(&c["status"]["tone"]) == "ok");
        assert_eq!(provider_subline(&p), st(&c["sub"]));
        assert_eq!(p.to_json(), c["input"], "round trip keeps the stored JSON");
    }
    for c in arr(&f["windows"]) {
        let v = ResultWindowView::from_json(&c["input"]);
        assert_eq!(v.summary(), st(&c["summary"]));
        let opts = v.options();
        let labels: Vec<&str> = opts.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(json!(labels), c["options"]);
        let sel: Vec<String> = opts
            .iter()
            .filter(|(s, _)| *s == v.setting)
            .map(|(s, _)| s.to_json().to_string().trim_matches('"').to_owned())
            .collect();
        assert_eq!(json!(sel), c["selected"]);
    }
    let e = &f["endpoints"];
    let l = EndpointListing::from_json(&e["listing"]);
    let ev = refs(&e["vaultRefs"]);
    let rows: Vec<_> = l.rows().collect();
    let names: Vec<&str> = rows.iter().map(|(c, _)| c.label.as_str()).collect();
    assert_eq!(json!(names), e["names"]);
    let tips: Vec<String> = rows.iter().map(|(_, r)| r.host_tip()).collect();
    assert_eq!(json!(tips), e["hostTips"]);
    let subs: Vec<String> = rows.iter().map(|(c, _)| c.subline(&ev)).collect();
    assert_eq!(json!(subs), e["subs"]);
    let confirms: Vec<Option<String>> = l
        .reviews
        .iter()
        .map(|r| (!r.confirm.is_empty()).then(|| r.confirm_text()))
        .collect();
    assert_eq!(json!(confirms), e["confirms"]);
    assert_eq!(
        l.skipped_text(),
        "Skipped 1 endpoint file: bad.json (not JSON)."
    );
    for (i, want) in arr(&e["skipped"]).iter().enumerate() {
        let listing = match i {
            0 => json!({"endpoints": [], "rejects": [], "overflow": 0, "reviews": []}),
            1 => {
                json!({"endpoints": [], "rejects": [{"file": "a.json", "reason": "x"}, {"file": "b.json", "reason": "y"}], "overflow": 1, "reviews": []})
            }
            _ => json!({"endpoints": [], "rejects": [], "overflow": 3, "reviews": []}),
        };
        let l = EndpointListing::from_json(&listing);
        assert_eq!(l.is_empty(), i == 0);
        let got = l.skipped_text();
        assert_eq!(
            (!got.is_empty()).then_some(got),
            want.as_str().map(str::to_owned)
        );
    }
    let d = &f["discovered"];
    let def = LocalProviderDef::from_json(&d["def"]);
    let found: Vec<LocalModelDef> = arr(&d["input"])
        .iter()
        .map(LocalModelDef::from_json)
        .collect();
    let (next, added, removed) =
        provider_with_discovered(&def, &found, 1_700_000_000_000).expect("changed");
    assert_eq!(next.to_json(), d["output"]["def"]);
    assert_eq!(json!(added), d["output"]["added"]);
    assert_eq!(json!(removed), d["output"]["removed"]);
    assert!(
        provider_with_discovered(&def, &[], 1).is_none(),
        "empty answer leaves the def"
    );
    assert_eq!(models_field_value(&found), st(&d["field"]));
}

#[test]
fn providers_local_hub_tiles() {
    let f = fx();
    let defs: Vec<LocalProviderDef> = arr(&f["providers"])
        .iter()
        .map(|c| LocalProviderDef::from_json(&c["input"]))
        .collect();
    let tiles = local_hub_tiles(&defs);
    assert_eq!(tiles.len(), defs.len() + LOCAL_MODEL_PRESETS.len() + 1);
    assert_eq!((tiles[0].badge.as_str(), tiles[0].ok), ("1 model", true));
    assert_eq!(tiles[1].badge, "4 models");
    assert_eq!(tiles[2].badge, "0 models");
    let gpt = tiles
        .iter()
        .find(|t| t.label == "gpt-oss 120B")
        .expect("preset tile");
    assert_eq!(
        (gpt.badge.as_str(), &gpt.target),
        ("~120B MoE", &LocalHubTarget::Preset("gpt-oss-120b"))
    );
    let last = tiles.last().expect("add tile");
    assert_eq!(
        (last.label.as_str(), last.badge.as_str(), &last.target),
        ("Add a custom endpoint", "manual", &LocalHubTarget::Add)
    );
}

/// How the fake engine answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Ok,
    Empty,
    Fail,
}

const CONFIRM_REFUSAL: &str = "confirm http://x.lan first: new host for vault entry DGX_KEY";

/// Records every call and replies synchronously from the fixture.
#[derive(Debug, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    mode: Mode,
    /// Replaces the fixture's provider list.
    providers: Option<Value>,
}

impl FakeEngine {
    fn new(mode: Mode) -> Self {
        Self {
            calls: Arc::default(),
            mode,
            providers: None,
        }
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

fn ok(data: &Value) -> String {
    json!({ "ok": true, "data": data }).to_string()
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        let body: Value =
            serde_json::from_str(call.body.as_deref().unwrap_or("null")).unwrap_or(Value::Null);
        let url = body["baseUrl"].as_str().unwrap_or_default().to_owned();
        self.calls.lock().expect("calls lock").push(call);
        if self.mode == Mode::Fail {
            return reply(Err(EngineError::Failed("engine said no".into())));
        }
        let f = fx();
        let full = self.mode == Mode::Ok;
        match path.as_str() {
            "/api/local-providers" if body["provider"]["name"] == "Rejected" => {
                reply(Ok(json!({ "ok": false, "error": "a GitHub token looks pasted into a text field" }).to_string()));
            }
            "/api/local-providers" if body["provider"]["name"] == "Moved" => {
                reply(Ok(
                    json!({ "ok": false, "error": CONFIRM_REFUSAL }).to_string()
                ));
            }
            "/api/local-providers" if self.providers.is_some() => {
                reply(Ok(ok(
                    &json!({ "providers": self.providers, "saved": true }),
                )));
            }
            "/api/local-providers" => {
                let list: Vec<Value> = if full {
                    arr(&f["providers"])
                        .iter()
                        .map(|c| c["input"].clone())
                        .collect()
                } else {
                    Vec::new()
                };
                reply(Ok(ok(&json!({ "providers": list, "saved": true }))));
            }
            "/api/vault/list" => {
                reply(Ok(ok(&json!({ "entries": [{ "ref": "lpkey_lp_dgx_2" }] }))));
            }
            "/api/result-window" => reply(Ok(ok(&f["windows"][0]["input"].clone()))),
            "/api/model-endpoints" => reply(Ok(ok(&if full {
                f["endpoints"]["listing"].clone()
            } else {
                json!({"endpoints": [], "rejects": [], "overflow": 0, "reviews": []})
            }))),
            "/api/local-providers/test" if url.contains("down") => reply(Ok(ok(
                &json!({ "reachable": false, "error": "connect refused." }),
            ))),
            "/api/local-providers/test" => reply(Ok(ok(
                &json!({ "reachable": true, "status": 401, "authed": true }),
            ))),
            "/api/local-providers/discover" => reply(Ok(ok(&if url.contains("down") {
                json!({ "reachable": false })
            } else if url.contains("auth") {
                json!({ "reachable": true, "status": 401, "authRequired": true })
            } else if url.contains("empty") {
                json!({ "reachable": true, "status": 200, "models": [] })
            } else {
                json!({ "reachable": true, "status": 200, "dropped": 1, "models": [{ "id": "m-a", "contextWindow": 32768 }, { "id": "m-b", "contextWindow": 16384 }, { "id": "m-c" }] })
            }))),
            "/api/vault/put" if body["value"] == "fail" => {
                reply(Ok(
                    json!({ "ok": false, "error": "vault locked" }).to_string()
                ));
            }
            "/api/model-endpoints/add" => reply(Ok(ok(
                &json!({ "status": "saved", "review": f["endpoints"]["listing"]["reviews"][1], "provider": { "id": "lp_b", "name": "Endpoint b", "vaultRef": "DGX_KEY" } }),
            ))),
            _ => reply(Ok(ok(&json!({ "saved": true })))),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct Rig {
    screen: LocalScreen,
    engine: Box<dyn Engine>,
    requests: Requests,
    theme: &'static str,
}

fn harness_with(
    theme_id: &'static str,
    size: Vec2,
    engine: Box<dyn Engine>,
    screen: LocalScreen,
) -> Harness<'static, Rig> {
    let rig = Rig {
        screen,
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

fn harness(theme_id: &'static str, size: Vec2, engine: Box<dyn Engine>) -> Harness<'static, Rig> {
    harness_with(theme_id, size, engine, LocalScreen::new())
}

fn toasts(h: &mut Harness<'static, Rig>) -> Vec<ToastOpts> {
    h.run();
    h.state().requests.take_toasts()
}

fn evidence_dir() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence")
}

fn snap(h: &mut Harness<'static, Rig>, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(evidence_dir()));
}

fn evidence(theme_id: &'static str, size: Vec2, w: &str) {
    let mut h = harness(theme_id, size, Box::new(FakeEngine::new(Mode::Ok)));
    assert!(
        h.query_by_label("open \u{b7} no key").is_some(),
        "rows drew"
    );
    snap(&mut h, &format!("SETTINGS-431-local-after-{theme_id}-{w}"));
}

fn evidence_add(theme_id: &'static str, size: Vec2, w: &str) {
    let mut h = harness(theme_id, size, Box::new(FakeEngine::new(Mode::Empty)));
    h.get_by_label("Add a local provider").click();
    h.run();
    assert!(h.query_by_label(PH_URL).is_some(), "add form open");
    snap(
        &mut h,
        &format!("SETTINGS-455-local-add-after-{theme_id}-{w}"),
    );
}

#[test]
fn providers_local_lucid_dark_wide() {
    evidence("lucid-dark", WIDE, "wide");
}

#[test]
fn providers_local_add_lucid_dark_wide() {
    evidence_add("lucid-dark", WIDE, "wide");
}

#[test]
fn providers_local_lucid_dark_narrow() {
    evidence("lucid-dark", NARROW, "narrow");
}

#[test]
fn providers_local_add_lucid_dark_narrow() {
    evidence_add("lucid-dark", NARROW, "narrow");
}

#[test]
fn providers_local_lucid_light_wide() {
    evidence("lucid-light", WIDE, "wide");
}

#[test]
fn providers_local_add_lucid_light_wide() {
    evidence_add("lucid-light", WIDE, "wide");
}

#[test]
fn providers_local_lucid_light_narrow() {
    evidence("lucid-light", NARROW, "narrow");
}

#[test]
fn providers_local_add_lucid_light_narrow() {
    evidence_add("lucid-light", NARROW, "narrow");
}

#[test]
fn providers_local_rows_show_pills_and_toggles_post() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    assert!(h.query_by_label("key in vault").is_some());
    assert_eq!(h.query_all_by_label("needs a key").count(), 2);
    assert!(
        h.query_by_label_contains("quit and reopen LUCID").is_some(),
        "an enabled provider says how to apply"
    );
    h.get_all_by_label("Enable / disable")
        .next()
        .expect("toggle")
        .click();
    h.run();
    assert_eq!(
        engine.posts("/api/local-providers/enable"),
        vec![json!({"id": "lp_box_1", "enabled": false})]
    );
    h.get_all_by_label(ENCLAVE_LABEL)
        .next()
        .expect("enclave tick")
        .click();
    let t = toasts(&mut h);
    let saved = engine.posts("/api/local-providers");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["provider"]["enclave"], json!(true));
    assert_eq!(saved[0]["provider"]["id"], json!("lp_box_1"));
    assert!(
        t.iter().any(|t| t.title == "Marked as a DGX enclave host"),
        "{t:?}"
    );
    h.get_all_by_label("Test").next().expect("Test").click();
    let t = toasts(&mut h);
    assert_eq!(
        engine.posts("/api/local-providers/test"),
        vec![json!({"baseUrl": "http://10.0.0.5:8000/v1"})]
    );
    assert!(
        t.iter().any(|t| t.title == "Endpoint reachable"
            && t.desc.starts_with("HTTP 401 \u{b7} auth required")),
        "{t:?}"
    );
    h.get_all_by_label("Remove this provider")
        .next()
        .expect("remove")
        .click();
    h.run();
    assert_eq!(
        engine.posts("/api/local-providers/delete"),
        vec![json!({"id": "lp_box_1"})]
    );
}

#[test]
fn providers_local_key_posts_to_vault_clears_and_esc_closes() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    assert!(h.query_by_label(PH_REKEY).is_none());
    h.get_all_by_label("Key").last().expect("Key").click();
    h.run();
    h.get_by_label(PH_REKEY).click();
    h.run();
    h.get_by_label(PH_REKEY).type_text("tok-secret-1");
    h.run();
    h.get_by_label("Save key").click();
    // The fake answers inside the call and wakes no one, unlike the engine: the list read after the
    // store is one frame further on.
    h.run();
    h.step();
    let t = toasts(&mut h);
    let stored = engine.posts("/api/vault/put");
    assert_eq!(
        stored,
        vec![
            json!({"ref": "lpkey_lp_one_4", "kind": "apikey", "value": "tok-secret-1", "label": "Local Provider \u{b7} One"})
        ]
    );
    let bound = engine.posts("/api/local-providers");
    assert_eq!(
        bound.len(),
        1,
        "a provider with no vault ref is saved with its own"
    );
    assert_eq!(bound[0]["provider"]["vaultRef"], json!("lpkey_lp_one_4"));
    assert!(
        t.iter().any(|t| t.title == "Key stored in the vault"),
        "{t:?}"
    );
    assert!(
        h.query_by_label(PH_REKEY).is_none(),
        "reload closes the field"
    );
    h.get_all_by_label("Key").last().expect("Key").click();
    h.run();
    assert!(h.query_by_label(PH_REKEY).is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label(PH_REKEY).is_none(),
        "Esc closes the key field"
    );
}

fn open_form(h: &mut Harness<'static, Rig>) {
    h.get_by_label("Add a local provider").click();
    h.run();
}

fn type_into(h: &mut Harness<'static, Rig>, field: &str, text: &str) {
    h.get_by_label(field).click();
    h.run();
    h.get_by_label(field).type_text(text);
    h.run();
}

#[test]
fn providers_local_add_form_validates_before_any_post() {
    let engine = FakeEngine::new(Mode::Empty);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    assert!(
        h.query_by_label_contains("No local providers yet")
            .is_some(),
        "honest empty state"
    );
    open_form(&mut h);
    type_into(&mut h, PH_NAME, "OpenAI");
    type_into(&mut h, PH_URL, "http://x/v1");
    type_into(&mut h, PH_MODELS, "m");
    h.get_by_label("Add provider").click();
    let t = toasts(&mut h);
    assert!(
        t.iter().any(|t| t.title == "Check the provider details"
            && t.desc == "provider id \"openai\" is reserved for a built-in provider"
            && t.tone == ToastTone::Warn),
        "{t:?}"
    );
    type_into(&mut h, PH_CTX, "8");
    h.get_by_label("Add provider").click();
    let t = toasts(&mut h);
    assert!(
        t.iter()
            .any(|t| t.desc
                == "context window must be a whole number of tokens from 1024 to 100000000"),
        "{t:?}"
    );
    assert!(
        engine.posts("/api/local-providers").is_empty(),
        "nothing saved"
    );
}

#[test]
fn providers_local_preset_chip_then_add_stores_key_then_saves() {
    let engine = FakeEngine::new(Mode::Empty);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_form(&mut h);
    h.get_by_label("gpt-oss \u{b7} gpt-oss 120B").click();
    h.run();
    h.get_by_label("Qwen \u{b7} Qwen 3.8").click();
    h.run();
    h.get_by_label("gpt-oss \u{b7} gpt-oss 120B").click();
    h.run();
    assert_eq!(
        h.get_by_label(PH_MODELS).value().as_deref(),
        Some("gpt-oss-120b, qwen3.8"),
        "deduped append"
    );
    assert_eq!(
        h.get_by_label(PH_NAME).value().as_deref(),
        Some("Unified LLM gateway")
    );
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Auth")
            .value()
            .as_deref(),
        Some("Bearer token"),
        "auth nudged to bearer"
    );
    type_into(&mut h, PH_URL, "http://gw.lan/v1");
    h.get_by_label("Add provider").click();
    let t = toasts(&mut h);
    assert!(t.iter().any(|t| t.title == "Paste the API key"), "{t:?}");
    type_into(&mut h, PH_KEY, "tok-abc");
    h.get_by_label("Add provider").click();
    let t = toasts(&mut h);
    let stored = engine.posts("/api/vault/put");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0]["value"], json!("tok-abc"));
    let saved = engine.posts("/api/local-providers");
    assert_eq!(saved.len(), 1);
    let p = &saved[0]["provider"];
    assert_eq!(p["vaultRef"], json!(format!("lpkey_{}", st(&p["id"]))));
    assert_eq!(
        p["models"][0]["contextWindow"],
        json!(131_072),
        "catalog window"
    );
    assert!(t.iter().any(|t| t.title == "Local provider added"), "{t:?}");
    assert!(
        h.query_by_label(PH_KEY).is_none(),
        "card reloaded, form closed"
    );
}

#[test]
fn providers_local_apply_preset_from_hub_opens_form() {
    let mut screen = LocalScreen::new();
    screen.apply_preset("glm-5.3-flash");
    let h = harness_with(
        "lucid-dark",
        WIDE,
        Box::new(FakeEngine::new(Mode::Empty)),
        screen,
    );
    assert_eq!(
        h.get_by_label(PH_MODELS).value().as_deref(),
        Some("glm-5.3-flash")
    );
}

#[test]
fn providers_local_endpoint_confirm_names_host_then_posts() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    assert!(
        h.query_by_label("added").is_some(),
        "saved endpoint shows the pill"
    );
    assert!(h.query_by_label("Update").is_some());
    h.get_all_by_label("Add").next().expect("Add").click();
    h.run();
    assert!(
        engine.posts("/api/model-endpoints/add").is_empty(),
        "Add only opens the confirm"
    );
    assert!(
        h.query_by_label_contains("to https://203.0.113.5. Confirm only if you know this host")
            .is_some()
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Confirm host and add").is_none(),
        "Esc closes the confirm"
    );
    h.get_all_by_label("Add").next().expect("Add").click();
    h.run();
    h.get_by_label("Confirm host and add").click();
    let t = toasts(&mut h);
    assert_eq!(
        engine.posts("/api/model-endpoints/add"),
        vec![
            json!({"id": "b", "confirmOrigin": "https://203.0.113.5", "confirmVaultRef": "DGX_KEY"})
        ]
    );
    assert!(
        t.iter().any(|t| t.title == "Local provider added"
            && t.desc.contains("vault entry DGX_KEY to 203.0.113.5")),
        "{t:?}"
    );
}

#[test]
fn providers_local_window_select_posts_setting() {
    let engine = FakeEngine::new(Mode::Ok);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    assert!(
        h.query_by_label_contains("glm-5.3-flash has a 524,288 token context window")
            .is_some()
    );
    h.get_by_role_and_label(Role::ComboBox, "Tool output window")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Tool output window")
        .click();
    h.run();
    h.get_by_label("8 KB (about 2,048 tokens)").click();
    let t = toasts(&mut h);
    assert_eq!(
        engine.posts("/api/result-window"),
        vec![json!({"setting": 8})]
    );
    assert!(
        t.iter().any(|t| t.title == "Tool output window saved"),
        "{t:?}"
    );
}

#[test]
fn providers_local_no_engine_state() {
    let mut h = harness("lucid-dark", WIDE, Box::new(NoEngine));
    assert!(h.query_by_label_contains("not running").is_some());
    assert!(
        h.query_by_label_contains("No local providers yet")
            .is_none(),
        "down is never empty"
    );
    snap(&mut h, "SETTINGS-431-local-after-no-engine");
}

#[test]
fn providers_local_error_state() {
    let mut h = harness("lucid-dark", WIDE, Box::new(FakeEngine::new(Mode::Fail)));
    assert!(h.query_by_label_contains("engine said no").is_some());
    assert!(
        h.query_by_label_contains("No local providers yet")
            .is_none(),
        "unknown is never empty"
    );
    snap(&mut h, "SETTINGS-431-local-after-error");
}

fn click(h: &mut Harness<'static, Rig>, label: &str) -> Vec<ToastOpts> {
    h.get_by_label(label).click();
    toasts(h)
}

fn has(t: &[ToastOpts], title: &str, desc: &str) -> bool {
    t.iter().any(|t| t.title == title && t.desc.contains(desc))
}

#[test]
fn providers_local_form_test_and_discover_post_and_toast() {
    let engine = FakeEngine::new(Mode::Empty);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_form(&mut h);
    let t = click(&mut h, "Test connection");
    assert!(has(&t, "Enter a base URL first", "then test it"), "{t:?}");
    let t = click(&mut h, "Discover models");
    assert!(
        has(&t, "Enter a base URL first", "discover its models"),
        "{t:?}"
    );
    assert!(
        engine.posts("/api/local-providers/test").is_empty()
            && engine.posts("/api/local-providers/discover").is_empty()
    );
    type_into(&mut h, PH_URL, "https://down.lan/v1");
    let t = click(&mut h, "Test connection");
    assert_eq!(
        engine.posts("/api/local-providers/test"),
        vec![json!({"baseUrl": "https://down.lan/v1"})]
    );
    assert!(
        has(&t, "Testing connection\u{2026}", "https://down.lan/v1"),
        "{t:?}"
    );
    assert!(
        has(
            &t,
            "Not reachable",
            "connect refused. Check the VPN tunnel, TLS cert, and port."
        ),
        "{t:?}"
    );
    let t = click(&mut h, "Discover models");
    assert_eq!(
        engine.posts("/api/local-providers/discover"),
        vec![json!({"baseUrl": "https://down.lan/v1"})]
    );
    assert!(has(&t, "Asking the endpoint\u{2026}", "down.lan"), "{t:?}");
    assert!(
        has(&t, "Not reachable", "no response. Check the VPN tunnel"),
        "{t:?}"
    );
    for (url, title, desc) in [
        (
            "http://auth.lan/v1",
            "This endpoint needs a key",
            "LUCID never sends a key through this probe.",
        ),
        (
            "http://empty.lan/v1",
            "No models reported",
            "HTTP 200 with an empty list. Type the model ids by hand.",
        ),
    ] {
        h.get_by_label(PH_URL).click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.key_press(egui::Key::Backspace);
        h.run();
        type_into(&mut h, PH_URL, url);
        let t = click(&mut h, "Discover models");
        assert!(has(&t, title, desc), "{url}: {t:?}");
    }
    assert_eq!(
        h.get_by_label(PH_MODELS)
            .value()
            .as_deref()
            .unwrap_or_default(),
        "",
        "refusals leave the form"
    );
    h.get_by_label(PH_URL).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.run();
    type_into(&mut h, PH_URL, "http://ok.lan/v1");
    let t = click(&mut h, "Discover models");
    assert!(
        has(
            &t,
            "Found 3 models",
            "2 with a real context window \u{b7} 1 entry skipped as unusable. Edit the list"
        ),
        "{t:?}"
    );
    assert_eq!(
        h.get_by_label(PH_MODELS).value().as_deref(),
        Some("m-a, m-b, m-c")
    );
    assert_eq!(
        h.get_by_label(PH_CTX).value().as_deref(),
        Some("16384"),
        "smallest window"
    );
}

#[test]
fn providers_local_add_toasts_for_vault_and_save_failures() {
    let engine = FakeEngine::new(Mode::Empty);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_form(&mut h);
    let t = click(&mut h, "Add provider");
    assert!(
        t.iter()
            .any(|t| t.title == "Check the provider details" && t.desc == "name is required"),
        "{t:?}"
    );
    type_into(&mut h, PH_NAME, "Rejected");
    type_into(&mut h, PH_URL, "http://x.lan/v1");
    type_into(&mut h, PH_MODELS, "m");
    let t = click(&mut h, "Add provider");
    assert!(
        has(
            &t,
            "Couldn't save the provider",
            "a GitHub token looks pasted"
        ),
        "{t:?}"
    );
    assert!(
        h.query_by_label(PH_URL).is_some(),
        "a refused save keeps the form"
    );
    // The engine's host-confirm gate answers in the same envelope (`desktop/dev.ts`).
    h.get_by_label(PH_NAME).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.run();
    type_into(&mut h, PH_NAME, "Moved");
    let t = click(&mut h, "Add provider");
    assert!(
        has(&t, "Couldn't save the provider", CONFIRM_REFUSAL),
        "{t:?}"
    );
    h.get_by_role_and_label(Role::ComboBox, "Auth").click();
    h.run();
    h.get_by_label("Bearer token").click();
    h.run();
    type_into(&mut h, PH_KEY, "fail");
    let t = click(&mut h, "Add provider");
    assert!(has(&t, "Couldn't store the key", "vault locked"), "{t:?}");
    assert_eq!(engine.posts("/api/vault/put").len(), 1);
    assert_eq!(
        engine.posts("/api/local-providers").len(),
        2,
        "no save after a failed store"
    );
    assert_eq!(
        h.get_by_label(PH_KEY)
            .value()
            .as_deref()
            .unwrap_or_default(),
        "\u{2022}".repeat(4),
        "a refused key stays in its field"
    );
}

#[test]
fn providers_local_pasted_secret_refused_before_vault() {
    let engine = FakeEngine::new(Mode::Empty);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    open_form(&mut h);
    type_into(&mut h, PH_NAME, "Box");
    type_into(&mut h, PH_URL, "http://x.lan/v1");
    type_into(&mut h, PH_MODELS, "sk-abcdefghijklmnop1234");
    h.get_by_role_and_label(Role::ComboBox, "Auth").click();
    h.run();
    h.get_by_label("Bearer token").click();
    h.run();
    type_into(&mut h, PH_KEY, "tok");
    let t = click(&mut h, "Add provider");
    assert!(t.iter().any(|t| t.title == "Check the provider details" && t.desc == "a OpenAI-style key looks pasted into a text field. Put the secret in the vault, not the provider fields"), "{t:?}");
    assert!(engine.posts("/api/vault/put").is_empty(), "no vault call");
}

#[test]
fn providers_local_inline_secret_shapes() {
    use lucid_ui::areas::providers::local_model::inline_secret;
    let def = |name: &str| {
        LocalProviderDef::from_json(
            &json!({"name": name, "baseUrl": "http://x/v1", "ompProvider": "x", "models": [{"id": "m"}]}),
        )
    };
    for (name, want) in [
        ("-----BEGIN RSA PRIVATE KEY-----", Some("PEM private key")),
        ("AKIAABCDEFGHIJKLMNOP", Some("AWS access key id")),
        ("AKIAABCDEFGHIJKLMNOPQ", None),
        ("xsk-abcdefghijklmnop", None),
        ("sk-abcdefghijklmnop", Some("OpenAI-style key")),
        ("ghp_abcdefghijklmnopqrst", Some("GitHub token")),
        ("xoxb-1234567890", Some("Slack token")),
        ("AIzaabcdefghijklmnopqrst", Some("Google API key")),
        ("bearer  abcdefghijklmnopqrst", Some("bearer token")),
        ("Bearer short", None),
        ("bearer\u{a0}abcdefghijklmnopqrst", Some("bearer token")),
        ("Hybrid/Private Cloud LLM", None),
    ] {
        assert_eq!(inline_secret(&def(name)), want, "{name}");
    }
}

fn one_provider(extra: &Value) -> FakeEngine {
    let mut p = json!({"id": "lp_a", "name": "One", "ompProvider": "one", "baseUrl": "http://10.0.0.5/v1",
        "authKind": "apikey", "zone": "internal", "enabled": true, "models": [{"id": "m"}]});
    for (k, v) in extra.as_object().expect("object") {
        p[k] = v.clone();
    }
    let mut engine = FakeEngine::new(Mode::Ok);
    engine.providers = Some(json!([p]));
    engine
}

#[test]
fn providers_local_replace_key_refuses_a_foreign_vault_ref() {
    let engine = one_provider(&json!({"vaultRef": "key:OPENAI_API_KEY"}));
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Key").click();
    h.run();
    type_into(&mut h, PH_REKEY, "tok-1");
    h.get_by_label("Save key").click();
    let t = toasts(&mut h);
    assert_eq!(engine.posts("/api/vault/put"), Vec::<Value>::new());
    assert!(
        t.iter().any(|t| t.title == "Couldn't store the key"),
        "{t:?}"
    );
}

/// The key is stored, but the provider that should use it is not saved.
#[test]
fn providers_local_key_without_its_provider_is_told() {
    let engine = one_provider(&json!({"name": "Rejected"}));
    let mut h = harness("lucid-dark", WIDE, Box::new(engine.clone()));
    h.get_by_label("Key").click();
    h.run();
    type_into(&mut h, PH_REKEY, "tok-1");
    h.get_by_label("Save key").click();
    h.run();
    h.step();
    let titles: Vec<String> = toasts(&mut h).into_iter().map(|t| t.title).collect();
    assert_eq!(engine.posts("/api/vault/put").len(), 1);
    assert_eq!(titles, ["Couldn't save the provider"]);
}

#[test]
fn providers_local_unknown_zone_is_not_internal() {
    for zone in [json!("dmz"), Value::Null] {
        let engine = one_provider(&json!({ "zone": zone }));
        let h = harness("lucid-dark", WIDE, Box::new(engine));
        assert!(h.query_by_label(ENCLAVE_LABEL).is_none(), "{zone}");
    }
}

#[test]
fn providers_local_esc_drops_the_add_forms_key() {
    let engine = FakeEngine::new(Mode::Empty);
    let mut h = harness("lucid-dark", WIDE, Box::new(engine));
    open_form(&mut h);
    type_into(&mut h, PH_URL, "http://a/v1");
    h.get_by_role_and_label(Role::ComboBox, "Auth").click();
    h.run();
    h.get_by_label("Bearer token").click();
    h.run();
    type_into(&mut h, PH_KEY, "tok-secret-7");
    let shown = format!("{:?}", h.state().screen);
    assert!(!shown.contains("tok-secret-7"), "{shown}");
    h.key_press(egui::Key::Escape);
    h.run();
    open_form(&mut h);
    for field in [PH_URL, PH_KEY] {
        let left = h.get_by_label(field).value().unwrap_or_default();
        assert_eq!(left, "", "{field}: the form starts over");
    }
}
