// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The first-run chain and the CUI session surfaces, driven through the whole shell with a fake
//! engine.

use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::onboarding::cui::DOD_TITLE;
use lucid_ui::areas::providers::picker::CONFIG_CACHE_KEY;
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, UiPrefs};
use lucid_ui::shell::Shell;
use serde_json::{Value, json};

const SECRET: &str = "sk-fixture-0000";

#[derive(Default)]
struct Held(Vec<EngineReply>);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} held", self.0.len())
    }
}

#[expect(clippy::struct_excessive_bools, reason = "switches of the fake")]
#[derive(Debug, Default)]
struct World {
    role: Option<String>,
    email_decided: bool,
    allow_skip: bool,
    managed_only: bool,
    govcon: Option<bool>,
    only: bool,
    mode: &'static str,
    providers: usize,
    mute_config: bool,
    /// Paths that answer with an error, or never.
    refuse: Vec<&'static str>,
    silent: Vec<&'static str>,
    held: Held,
    posts: Vec<(String, Value)>,
}

#[derive(Debug, Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn new(f: impl FnOnce(&mut World)) -> Self {
        let mut w = World {
            allow_skip: true,
            mode: "cui",
            ..World::default()
        };
        f(&mut w);
        Self(Arc::new(Mutex::new(w)))
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        let w = self.0.lock().expect("lock");
        w.posts
            .iter()
            .filter(|p| p.0 == path)
            .map(|p| p.1.clone())
            .collect()
    }
}

impl World {
    fn settings(&self) -> Value {
        json!({
            "role": self.role,
            "govconCui": self.govcon,
            "attribution": {
                "decided": self.email_decided, "workstation": "box", "allowSkip": self.allow_skip,
                "managed": !self.allow_skip, "orgName": "Acme",
                "allowedDomains": if self.allow_skip { json!([]) } else { json!(["acme.test"]) },
                "identity": "box", "source": "workstation",
            },
        })
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let mut w = self.0.lock().expect("lock");
        let path = call.path.clone();
        let body: Value = call
            .body
            .as_deref()
            .map_or(Value::Null, |b| serde_json::from_str(b).expect("body"));
        if call.method == Method::Post {
            w.posts.push((path.clone(), body.clone()));
        }
        if w.mute_config && path == "/api/config" {
            w.held.0.push(reply);
            return;
        }
        if w.silent.iter().any(|p| *p == path) && call.method == Method::Post {
            w.held.0.push(reply);
            return;
        }
        if w.refuse.iter().any(|p| *p == path) {
            drop(w);
            return reply(Err(EngineError::Failed("HTTP 500".into())));
        }
        let data = match path.as_str() {
            "/api/settings" => {
                if let Some(r) = body["role"].as_str() {
                    w.role = Some(r.to_owned());
                }
                if let Some(g) = body["govconCui"].as_bool() {
                    w.govcon = Some(g);
                }
                let mut s = w.settings();
                if body["skip"] == true {
                    s["attribution"]["decided"] = json!(true);
                }
                if body["email"].is_string() {
                    s["attribution"]["source"] = json!("email");
                }
                s
            }
            "/api/managed" => json!({ "asksageOnly": w.managed_only }),
            "/api/asksage" => {
                if let Some(only) = body["only"].as_bool() {
                    w.only = only;
                }
                json!({ "only": w.only, "configured": true })
            }
            "/api/session-mode" => {
                if let Some(m) = body["mode"].as_str() {
                    w.mode = if m == "search" { "search" } else { "cui" };
                }
                json!({ "id": "s1", "mode": w.mode })
            }
            "/api/auth" => {
                let majors: Vec<Value> = (0..w.providers)
                    .map(|i| json!({ "id": format!("p{i}"), "name": "P", "keySet": true }))
                    .collect();
                json!({ "gateway": [], "majors": majors, "others": [] })
            }
            "/api/config" => json!([{ "id": "model", "currentValue": "anthropic/claude-opus-5-5",
                "options": [{ "value": "anthropic/claude-opus-5-5", "name": "Opus" },
                            { "value": "asksage/claude-gov", "name": "Gov" }] }]),
            _ => Value::Null,
        };
        drop(w);
        reply(Ok(json!({ "ok": true, "data": data }).to_string()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn open(fake: &Fake, size: Vec2) -> Harness<'static, Shell> {
    let shell = Shell::new(Box::new(fake.clone()));
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(4);
    h
}

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);

fn has(h: &Harness<'_, Shell>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

fn press(h: &mut Harness<'_, Shell>, label: &str) {
    h.query_all_by_label_contains(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .click();
    h.run_steps(4);
}

fn type_into(h: &mut Harness<'_, Shell>, field: &str, text: &str) {
    let secret = field.contains("key");
    let role = if secret {
        Role::PasswordInput
    } else {
        Role::TextInput
    };
    h.get_by_role_and_label(role, field).focus();
    h.run_steps(2);
    h.get_by_role_and_label(role, field).type_text(text);
    h.run_steps(3);
}

#[test]
fn onboarding_fresh_install_walks_role_email_gov_provider() {
    let fake = Fake::new(|_| {});
    let mut h = open(&fake, WIDE);
    assert!(has(&h, "what's your role?"));
    press(&mut h, "Security engineer.");
    assert_eq!(fake.posts("/api/settings"), [json!({ "role": "security" })]);
    assert!(has(&h, "Set your work email (optional)"));
    type_into(&mut h, "Work email", "nope");
    press(&mut h, "Save");
    assert!(has(&h, "Enter a valid email address"));
    h.key_press(Key::Escape);
    h.run_steps(5);
    assert_eq!(fake.posts("/api/settings")[1], json!({ "skip": true }));
    assert!(has(&h, "Do you handle Government CUI?"));
    press(&mut h, "No - standard use");
    assert_eq!(
        fake.posts("/api/settings")[2],
        json!({ "govconCui": false })
    );
    assert!(has(&h, "Connect an AI provider"));
    press(&mut h, "I'll do it later");
    assert!(!has(&h, "Connect an AI provider"));
}

#[test]
fn onboarding_asks_nothing_when_everything_is_answered_or_unreadable() {
    let fake = Fake::new(|w| {
        w.role = Some("developer".into());
        w.email_decided = true;
        w.govcon = Some(false);
        w.providers = 1;
    });
    let h = open(&fake, WIDE);
    assert!(!has(&h, "what's your role?") && !has(&h, "Connect an AI provider"));
    assert!(!has(&h, "Government CUI"));

    let fake = Fake::new(|w| w.refuse = vec!["/api/settings"]);
    let h = open(&fake, WIDE);
    assert!(!has(&h, "what's your role?"));
    assert_eq!(fake.posts("/api/settings"), Vec::<Value>::new());
}

#[test]
fn onboarding_managed_email_cannot_be_skipped_and_wrong_domain_is_refused() {
    let fake = Fake::new(|w| {
        w.role = Some("developer".into());
        w.allow_skip = false;
    });
    let mut h = open(&fake, WIDE);
    assert!(has(&h, "Required by Acme"));
    assert!(!has(&h, "Skip - use"));
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(has(&h, "Set your work email"));
    type_into(&mut h, "Work email", "a@other.test");
    press(&mut h, "Save");
    assert!(has(&h, "Use your Acme email (@acme.test)."));
    assert_eq!(fake.posts("/api/settings"), Vec::<Value>::new());
}

#[test]
fn onboarding_refused_email_save_keeps_the_dialog_and_says_why() {
    let fake = Fake::new(|w| w.role = Some("developer".into()));
    let mut h = open(&fake, WIDE);
    fake.0.lock().expect("lock").refuse = vec!["/api/settings"];
    type_into(&mut h, "Work email", "a@b.test");
    press(&mut h, "Save");
    assert!(has(&h, "HTTP 500"));
    assert!(has(&h, "Set your work email"));
}

fn at_gov_setup(fake: &Fake) -> Harness<'static, Shell> {
    let mut h = open(fake, WIDE);
    press(&mut h, "Yes - set up CUI (gov) mode");
    h
}

fn answered() -> Fake {
    Fake::new(|w| {
        w.role = Some("developer".into());
        w.email_decided = true;
    })
}

#[test]
fn onboarding_gov_setup_saves_key_then_lockdown_and_shows_consent() {
    let fake = answered();
    let mut h = at_gov_setup(&fake);
    assert_eq!(
        fake.posts("/api/asksage")[0],
        json!({ "baseUrl": "https://api.civ.asksage.ai/server" })
    );
    press(&mut h, "Save & turn on Lockdown");
    assert!(has(&h, "Paste your AskSage API key to turn on lockdown"));
    assert_eq!(fake.posts("/api/auth/key"), Vec::<Value>::new());
    type_into(&mut h, "AskSage API key", SECRET);
    assert!(!format!("{:?}", h.state()).contains(SECRET));
    press(&mut h, "Save & turn on Lockdown");
    h.run_steps(4);
    assert_eq!(
        fake.posts("/api/auth/key"),
        [json!({ "env": "ASKSAGE_API_KEY", "key": SECRET })]
    );
    assert_eq!(fake.posts("/api/asksage")[1]["only"], true);
    assert_eq!(
        fake.posts("/api/setConfig"),
        [json!({ "configId": "model", "value": "asksage/claude-gov" })]
    );
    assert_eq!(
        fake.posts("/api/config/refresh").len(),
        0,
        "the engine restarted the agent for the key itself"
    );
    assert!(has(&h, DOD_TITLE));
    // The consent banner closes on its button.
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(has(&h, DOD_TITLE));
    press(&mut h, "OK - I Agree");
    assert!(!has(&h, DOD_TITLE));
    assert!(has(&h, "CUI MODE - Controlled"));
}

#[test]
fn onboarding_lockdown_follows_the_engine_answer() {
    for silent in [false, true] {
        let fake = answered();
        let mut h = at_gov_setup(&fake);
        {
            let mut w = fake.0.lock().expect("lock");
            if silent {
                w.silent = vec!["/api/auth/key"];
            } else {
                w.refuse = vec!["/api/auth/key"];
            }
        }
        type_into(&mut h, "AskSage API key", SECRET);
        press(&mut h, "Save & turn on Lockdown");
        if silent {
            h.input_mut().time = Some(100.0);
            h.run_steps(3);
        }
        assert!(has(&h, "Lockdown is not on."), "silent {silent}");
        assert!(!has(&h, "CUI MODE") && !has(&h, DOD_TITLE));
        assert!(!has(&h, "Session mode"));
        assert!(fake.posts("/api/asksage").iter().all(|p| p["only"] != true));
    }
}

fn locked() -> Fake {
    Fake::new(|w| {
        w.role = Some("developer".into());
        w.email_decided = true;
        w.govcon = Some(true);
        w.only = true;
        w.providers = 1;
    })
}

#[test]
fn onboarding_search_mode_shows_the_engine_answer() {
    let fake = locked();
    let mut h = open(&fake, WIDE);
    press(&mut h, "OK - I Agree");
    assert!(has(&h, "CUI MODE - Controlled"));
    let search = |h: &mut Harness<'_, Shell>| {
        h.get_by_label("Search mode").click();
        h.run_steps(4);
    };
    search(&mut h);
    press(&mut h, "Yes - CUI is here");
    assert_eq!(fake.posts("/api/session-mode"), Vec::<Value>::new());
    assert!(has(&h, "Keep this session in CUI"));
    search(&mut h);
    press(&mut h, "No - enable Search");
    assert_eq!(
        fake.posts("/api/session-mode"),
        [json!({ "mode": "search" })]
    );
    assert!(!has(&h, "CUI MODE - Controlled"));
    // After a refused change back, the banner waits for the engine.
    fake.0.lock().expect("lock").refuse = vec!["/api/session-mode"];
    h.get_by_label("CUI mode").click();
    h.run_steps(4);
    assert!(has(&h, "Session mode not changed"));
    assert!(!has(&h, "CUI MODE - Controlled"));
}

#[test]
fn onboarding_cui_surfaces_follow_the_lockdown_answer() {
    let fake = locked();
    fake.0.lock().expect("lock").refuse = vec!["/api/asksage", "/api/managed"];
    let h = open(&fake, WIDE);
    assert!(!has(&h, "Session mode") && !has(&h, "CUI MODE") && !has(&h, DOD_TITLE));
}

#[test]
fn onboarding_model_badge_opens_the_picker() {
    let fake = answered();
    fake.0.lock().expect("lock").govcon = Some(false);
    fake.0.lock().expect("lock").providers = 1;
    let mut h = open(&fake, WIDE);
    press(&mut h, "Model: Opus");
    assert!(has(&h, "Add or manage providers"));
}

#[test]
fn onboarding_kept_model_paints_before_the_engine_answers() {
    let prefs = MemPrefs::default();
    let kept = json!([{ "id": "model", "currentValue": "xai/grok-4.7",
        "options": [{ "value": "xai/grok-4.7", "name": "Grok Kept" }] }]);
    prefs
        .set(CONFIG_CACHE_KEY, &kept.to_string())
        .expect("kept");
    let fake = answered();
    fake.0.lock().expect("lock").mute_config = true;
    let shell = Shell::new(Box::new(fake)).with_prefs(Box::new(prefs));
    let mut h = Harness::builder()
        .with_size(WIDE)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(4);
    assert!(has(&h, "Model: Grok Kept"));
}

const NARROW: Vec2 = Vec2::new(940.0, 600.0);

fn shot(h: &mut Harness<'static, Shell>, name: &str) {
    // Past the dialog fade and the toasts' slide.
    h.run_steps(30);
    let opts = SnapshotOptions::new().output_path(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../docs/parity/evidence"
    ));
    h.try_snapshot_options(name, &opts)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
}

/// The committed pictures of each surface, dark and light, wide and narrow.
#[test]
fn onboarding_evidence() {
    for theme in ["lucid-dark", "lucid-light"] {
        for (size, width) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let at = |fake: &Fake| {
                let mut h = open(fake, size);
                h.state_mut().set_theme(theme);
                h.run_steps(3);
                h
            };
            let name = |row: &str| format!("{row}-after-{theme}-{width}");
            let fake = Fake::new(|_| {});
            let mut h = at(&fake);
            shot(&mut h, &name("APPD-664"));
            press(&mut h, "Developer.");
            shot(&mut h, &name("APPA-594"));
            press(&mut h, "Skip - use box");
            shot(&mut h, &name("SECURITY-254"));
            press(&mut h, "Yes - set up CUI (gov) mode");
            shot(&mut h, &name("SECURITY-260"));
            press(&mut h, "I'll add it later");

            let mut h = at(&answered_no_gov());
            shot(&mut h, &name("APPA-600"));

            let mut h = at(&locked());
            shot(&mut h, &name("APPC-295"));
            press(&mut h, "OK - I Agree");
            shot(&mut h, &name("APPC-297"));
            h.get_by_label("Search mode").click();
            h.run_steps(3);
            shot(&mut h, &name("APPC-298"));
            press(&mut h, "Yes - CUI is here");

            let fake = answered_no_gov();
            fake.0.lock().expect("lock").providers = 1;
            let mut h = at(&fake);
            press(&mut h, "Model: Opus");
            let row = h
                .query_all_by_label("Opus")
                .last()
                .expect("Opus row")
                .rect()
                .center();
            h.hover_at(row);
            h.run_steps(30);
            shot(&mut h, &name("APPD-577"));
        }
    }
}

fn answered_no_gov() -> Fake {
    let fake = answered();
    fake.0.lock().expect("lock").govcon = Some(false);
    fake
}
