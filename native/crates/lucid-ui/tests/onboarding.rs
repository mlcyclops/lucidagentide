// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The first-run chain and the CUI session surfaces, driven through the whole shell with a fake
//! engine.

use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Event, Key, Vec2};
use egui_kittest::kittest::{By, NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::onboarding::cui::DOD_TITLE;
use lucid_ui::areas::providers::picker::CONFIG_CACHE_KEY;
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, UiPrefs,
};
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
    /// `/api/managed` `data` for a computer with a policy problem.
    policy: Option<&'static str>,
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
    /// Posts to these paths wait for [`Fake::release`].
    hold: Vec<&'static str>,
    parked: Vec<Parked>,
    posts: Vec<(String, Value)>,
    gets: Vec<String>,
}

struct Parked(EngineCall, EngineReply);

impl std::fmt::Debug for Parked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "parked {}", self.0.path)
    }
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

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.0.lock().expect("lock")
    }

    fn gets(&self, path: &str) -> usize {
        self.world().gets.iter().filter(|p| *p == path).count()
    }

    /// The engine takes the oldest `n` waiting posts and answers them as it stands now.
    fn release(&self, n: usize) {
        let parked: Vec<Parked> = {
            let mut w = self.world();
            w.hold.clear();
            w.parked.drain(..n).collect()
        };
        for Parked(call, reply) in parked {
            self.answer(&call, reply);
        }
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

fn body_of(call: &EngineCall) -> Value {
    call.body
        .as_deref()
        .map_or(Value::Null, |b| serde_json::from_str(b).expect("body"))
}

impl Fake {
    /// What `desktop/dev.ts` answers.
    fn answer(&self, call: &EngineCall, reply: EngineReply) {
        let mut w = self.world();
        let path = call.path.trim_end_matches("?fresh=1").to_owned();
        let body = body_of(call);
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
            "/api/managed" if w.policy.is_some() => {
                serde_json::from_str(w.policy.unwrap_or_default()).expect("policy")
            }
            "/api/managed" => {
                json!({ "managed": w.managed_only, "orgName": "", "attribution": null,
                "asksageOnly": w.managed_only, "locks": [], "mcpCatalog": [] })
            }
            "/api/asksage" => {
                if let Some(only) = body["only"].as_bool() {
                    w.only = only;
                }
                json!({ "configured": true, "base": "https://api.civ.asksage.ai/server", "only": w.only,
                    "limit": 200_000, "datasets": [], "queryModel": "gpt-5.6-luna", "persona": "" })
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
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        // The window says that somebody is in front of it: nothing of the first start's.
        if call.path == "/api/needed" {
            return reply(Ok(json!({ "ok": true }).to_string()));
        }
        // The badge says nothing of a mode that is not full auto.
        if call.path == "/api/modes" {
            return reply(Ok(r#"{"ok":true,"data":{"ui":"plan"}}"#.to_owned()));
        }
        let mut w = self.world();
        let path = call.path.clone();
        let post = call.method == Method::Post;
        if post {
            w.posts.push((path.clone(), body_of(&call)));
        } else {
            w.gets.push(path.clone());
        }
        if w.mute_config && path == "/api/config" {
            w.held.0.push(reply);
            return;
        }
        if w.silent.iter().any(|p| *p == path) && post {
            w.held.0.push(reply);
            return;
        }
        if w.hold.iter().any(|p| *p == path) && post {
            w.parked.push(Parked(call, reply));
            return;
        }
        drop(w);
        self.answer(&call, reply);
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
    // What comes up or moves takes a press after half a second.
    h.run_steps(8);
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
    h.run_steps(7);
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
    h.run_steps(8);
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
    // The dialog takes input.
    h.run_steps(3);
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
        [json!({ "mode": "search", "id": "s1" })],
        "the change names the session it was asked for"
    );
    assert!(!has(&h, "CUI MODE - Controlled"));
    // After a refused change back, the banner waits for the engine.
    fake.0.lock().expect("lock").refuse = vec!["/api/session-mode"];
    h.get_by_label("CUI mode").click();
    h.run_steps(4);
    assert!(has(&h, "Session mode not changed"));
    assert!(!has(&h, "CUI MODE - Controlled"));
}

const UNKNOWN: &str = "Lockdown state unknown";

#[test]
fn onboarding_a_failed_lockdown_read_is_repeated_and_unknown_until_then() {
    for managed in [false, true] {
        let fake = locked();
        {
            let mut w = fake.world();
            w.only = !managed;
            w.managed_only = managed;
            w.refuse = vec!["/api/asksage", "/api/managed"];
        }
        let mut h = open(&fake, WIDE);
        assert!(has(&h, UNKNOWN) && has(&h, "LOCKDOWN UNKNOWN"));
        assert!(!has(&h, "Session mode") && !has(&h, "CUI MODE") && !has(&h, DOD_TITLE));
        // Soon, then slower.
        for t in 0..600 {
            h.input_mut().time = Some(10.0 + f64::from(t));
            h.step();
        }
        let asked = fake.gets("/api/managed");
        assert!((10..40).contains(&asked), "{asked}");
        assert!(has(&h, UNKNOWN));
        fake.world().refuse.clear();
        h.input_mut().time = Some(700.0);
        h.run_steps(4);
        assert!(!has(&h, UNKNOWN) && !has(&h, "LOCKDOWN UNKNOWN"));
        assert!(has(&h, DOD_TITLE), "managed {managed}");
        press(&mut h, "OK - I Agree");
        assert!(has(&h, "CUI MODE - Controlled") && has(&h, "Session mode"));
        // Answered: nothing more is asked.
        let asked = fake.gets("/api/managed");
        h.input_mut().time = Some(5000.0);
        h.run_steps(4);
        assert_eq!(fake.gets("/api/managed"), asked);
    }
}

fn window_back(h: &mut Harness<'_, Shell>) {
    h.input_mut().events.push(Event::WindowFocused(true));
    h.run_steps(4);
}

#[test]
fn onboarding_a_later_failed_read_keeps_lockdown_and_never_says_off() {
    let fake = locked();
    let mut h = open(&fake, WIDE);
    press(&mut h, "OK - I Agree");
    fake.world().refuse = vec!["/api/asksage", "/api/managed"];
    window_back(&mut h);
    assert!(has(&h, "CUI MODE - Controlled") && has(&h, "Session mode"));
    // The mode is read again too; without an answer it is unknown, not Search.
    fake.world().refuse = vec!["/api/session-mode"];
    window_back(&mut h);
    assert!(has(&h, "MODE UNKNOWN") && !has(&h, "CUI MODE"));
    fake.world().refuse.clear();
    h.input_mut().time = Some(100.0);
    h.run_steps(3);
    assert!(has(&h, "CUI MODE - Controlled"));

    let fake = locked();
    fake.world().only = false;
    let mut h = open(&fake, WIDE);
    assert!(!has(&h, UNKNOWN) && !has(&h, "Session mode"));
    fake.world().refuse = vec!["/api/asksage"];
    window_back(&mut h);
    assert!(has(&h, UNKNOWN));
}

#[test]
fn onboarding_a_restart_and_a_second_window_show_what_the_engine_holds() {
    let fake = locked();
    let mut a = open(&fake, WIDE);
    press(&mut a, "OK - I Agree");
    // Restarted while the engine is not ready yet.
    fake.world().refuse = vec!["/api/asksage", "/api/managed", "/api/settings"];
    let mut b = open(&fake, WIDE);
    assert!(has(&b, UNKNOWN) && !has(&b, DOD_TITLE));
    fake.world().refuse.clear();
    b.input_mut().time = Some(100.0);
    b.run_steps(4);
    assert!(has(&b, DOD_TITLE));
    press(&mut b, "OK - I Agree");
    assert!(has(&b, "CUI MODE - Controlled"));
    // The first window turns Search on; the second learns it when the person comes back to it.
    a.get_by_label("Search mode").click();
    a.run_steps(4);
    press(&mut a, "No - enable Search");
    window_back(&mut b);
    assert!(!has(&a, "CUI MODE") && !has(&b, "CUI MODE"));
    // Lockdown ends: the switch goes in both.
    fake.world().only = false;
    for h in [&mut a, &mut b] {
        window_back(h);
        assert!(!has(h, "Session mode") && !has(h, UNKNOWN));
    }
}

#[test]
fn onboarding_the_consent_notice_goes_when_lockdown_ends() {
    let fake = locked();
    let mut h = open(&fake, WIDE);
    assert!(has(&h, DOD_TITLE));
    fake.world().refuse = vec!["/api/asksage"];
    window_back(&mut h);
    assert!(has(&h, DOD_TITLE), "a failed read ends nothing");
    fake.world().refuse.clear();
    fake.world().only = false;
    window_back(&mut h);
    assert!(!has(&h, DOD_TITLE));
    fake.world().only = true;
    window_back(&mut h);
    assert!(has(&h, DOD_TITLE), "it was not agreed to");
}

/// At "No - enable Search" with the change waiting in the engine.
fn search_parked(fake: &Fake) -> Harness<'static, Shell> {
    let mut h = open(fake, WIDE);
    press(&mut h, "OK - I Agree");
    h.get_by_label("Search mode").click();
    h.run_steps(4);
    fake.world().hold = vec!["/api/session-mode"];
    press(&mut h, "No - enable Search");
    h
}

#[test]
fn onboarding_a_late_answer_to_a_mode_change_counts() {
    let fake = locked();
    let mut h = search_parked(&fake);
    let asked = fake.gets("/api/session-mode");
    window_back(&mut h);
    assert_eq!(
        fake.gets("/api/session-mode"),
        asked,
        "no read while it is out"
    );
    assert!(has(&h, "CUI MODE - Controlled"));
    fake.release(1);
    h.run_steps(4);
    assert!(!has(&h, "CUI MODE"));
    assert!(has(&h, "Search enabled for this session"));

    let fake = locked();
    let mut h = search_parked(&fake);
    fake.world().refuse = vec!["/api/session-mode"];
    fake.release(1);
    h.run_steps(4);
    assert!(has(&h, "Session mode not changed"));

    // After the time limit the mode is read again, and the answer still counts.
    let fake = locked();
    let mut h = search_parked(&fake);
    h.input_mut().time = Some(100.0);
    h.run_steps(7);
    assert!(has(&h, "The engine did not answer."));
    assert!(has(&h, "CUI MODE - Controlled"));
    fake.release(1);
    h.run_steps(4);
    assert!(!has(&h, "CUI MODE"));
    assert!(has(&h, "Search enabled for this session"));
}

#[test]
fn onboarding_the_last_of_two_mode_changes_holds() {
    let fake = locked();
    let mut h = search_parked(&fake);
    h.get_by_label("CUI mode").click();
    h.run_steps(4);
    assert_eq!(
        fake.posts("/api/session-mode"),
        [
            json!({ "mode": "search", "id": "s1" }),
            json!({ "mode": "cui", "id": "s1" })
        ]
    );
    fake.release(1);
    h.run_steps(4);
    fake.release(1);
    h.run_steps(4);
    assert!(has(&h, "CUI MODE - Controlled"));
    assert_eq!(fake.world().mode, "cui");
}

/// The real frame rate, and time for the first dialog to settle.
fn open60(fake: &Fake) -> Harness<'static, Shell> {
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, s: &mut Shell| s.ui(ui),
            Shell::new(Box::new(fake.clone())),
        );
    h.run_steps(60);
    h
}

fn click_at(h: &mut Harness<'_, Shell>, pos: egui::Pos2) {
    for pressed in [true, false] {
        let events = &mut h.input_mut().events;
        events.push(Event::PointerMoved(pos));
        events.push(Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
}

/// Two presses at one point, 100 ms apart.
fn double_click(h: &mut Harness<'_, Shell>, label: &str) {
    let pos = h
        .query_all_by_label_contains(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .rect()
        .center();
    click_at(h, pos);
    h.run_steps(4);
    click_at(h, pos);
    h.run_steps(60);
}

#[test]
fn onboarding_a_double_click_answers_one_step() {
    for (label, role) in [
        ("Developer.", "developer"),
        ("Security engineer.", "security"),
        ("Manager", "manager"),
        ("Executive", "executive"),
        ("Hands-free", "lucid-agent"),
        ("Skip - use Developer", "developer"),
    ] {
        for email_decided in [true, false] {
            let fake = Fake::new(|w| w.email_decided = email_decided);
            let mut h = open60(&fake);
            double_click(&mut h, label);
            let posts = fake.world().posts.clone();
            assert_eq!(
                posts,
                [("/api/settings".to_owned(), json!({ "role": role }))],
                "{label}"
            );
        }
    }
    let fake = answered();
    let mut h = open60(&fake);
    double_click(&mut h, "No - standard use");
    assert!(has(&h, "Connect an AI provider"));
    // Once it stands, it takes the press.
    double_click(&mut h, "I'll do it later");
    assert!(!has(&h, "Connect an AI provider"));
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "as egui's own events say it"
)]
fn key(h: &mut Harness<'_, Shell>, key: Key, pressed: bool) {
    h.input_mut().events.push(Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
}

#[test]
fn onboarding_a_held_escape_answers_one_step() {
    let fake = Fake::new(|_| {});
    let mut h = open60(&fake);
    for _ in 0..90 {
        key(&mut h, Key::Escape, true);
    }
    assert_eq!(
        fake.posts("/api/settings"),
        [json!({ "role": "developer" })]
    );
    key(&mut h, Key::Escape, false);
    h.run_steps(10);
    // The email dialog has the focus once it takes input.
    assert_eq!(focus(&h).as_deref(), Some("Work email"));
    key(&mut h, Key::Escape, true);
    assert_eq!(fake.posts("/api/settings")[1], json!({ "skip": true }));
}

fn focus(h: &Harness<'_, Shell>) -> Option<String> {
    let root = h.root();
    let tree = root.accesskit_node().tree_state;
    tree.focus().and_then(|n| n.label())
}

#[test]
fn onboarding_a_lockdown_answer_after_the_time_limit_counts() {
    for later in [false, true] {
        let fake = answered();
        let mut h = at_gov_setup(&fake);
        type_into(&mut h, "AskSage API key", SECRET);
        fake.world().hold = vec!["/api/asksage"];
        press(&mut h, "Save & turn on Lockdown");
        h.input_mut().time = Some(100.0);
        h.run_steps(3);
        assert!(has(&h, "Lockdown is not on."));
        if later {
            fake.world().hold.clear();
            press(&mut h, "I'll add it later");
        }
        fake.release(1);
        h.run_steps(6);
        assert!(fake.world().only);
        assert!(has(&h, DOD_TITLE), "later {later}");
        assert!(!has(&h, "Lockdown is not on."));
        assert_eq!(fake.posts("/api/setConfig").len(), 1);
        press(&mut h, "OK - I Agree");
        assert!(has(&h, "CUI MODE - Controlled"));
    }
}

#[test]
fn onboarding_an_answer_belongs_to_its_own_save() {
    let fake = Fake::new(|w| w.role = Some("developer".into()));
    let mut h = open(&fake, WIDE);
    fake.world().hold = vec!["/api/settings"];
    type_into(&mut h, "Work email", "a@b.test");
    press(&mut h, "Save");
    h.input_mut().time = Some(100.0);
    h.run_steps(3);
    assert!(has(&h, "The engine did not answer."));
    // The clock stands where the test set it; the error moved the buttons.
    h.input_mut().time = Some(101.0);
    h.run_steps(3);
    press(&mut h, "Save");
    assert_eq!(fake.posts("/api/settings").len(), 2);
    // The answer to the first save leaves the second one waiting.
    fake.release(1);
    h.run_steps(4);
    assert!(has(&h, "Set your work email") && has(&h, "Saving"));
    fake.release(1);
    h.run_steps(4);
    assert!(!has(&h, "Set your work email") && has(&h, "Email saved"));
}

#[test]
fn onboarding_the_focus_goes_back_to_the_refused_field() {
    let fake = answered();
    let mut h = at_gov_setup(&fake);
    press(&mut h, "Save & turn on Lockdown");
    assert_eq!(focus(&h).as_deref(), Some("AskSage API key"));
    type_into(&mut h, "AskSage API key", SECRET);
    fake.world().refuse = vec!["/api/auth/key"];
    press(&mut h, "Save & turn on Lockdown");
    assert!(has(&h, "Lockdown is not on."));
    assert_eq!(focus(&h).as_deref(), Some("AskSage API key"));

    let fake = Fake::new(|w| w.role = Some("developer".into()));
    let mut h = open(&fake, WIDE);
    fake.world().refuse = vec!["/api/settings"];
    type_into(&mut h, "Work email", "a@b.test");
    press(&mut h, "Save");
    assert_eq!(focus(&h).as_deref(), Some("Work email"));
}

#[test]
fn onboarding_a_dialog_says_its_name_once() {
    let named = |h: &Harness<'_, Shell>, name: &str| {
        h.query_all(By::new().predicate(|n| {
            n.label().as_deref() == Some(name) || n.value().as_deref() == Some(name)
        }))
        .count()
    };
    let h = at_gov_setup(&answered());
    assert_eq!(named(&h, "Set up CUI (gov) mode"), 1);
    let h = open(&locked(), WIDE);
    assert_eq!(named(&h, DOD_TITLE), 1);
}

/// The smallest window at 150%.
fn open_small(fake: &Fake) -> Harness<'static, Shell> {
    let mut h = Harness::builder()
        .with_size(Vec2::new(870.0, 556.0) / 1.5)
        .with_pixels_per_point(1.5)
        .build_ui_state(
            |ui, s: &mut Shell| s.ui(ui),
            Shell::new(Box::new(fake.clone())),
        );
    h.run_steps(8);
    h
}

#[test]
fn onboarding_dialogs_fit_the_smallest_window() {
    let h = open_small(&Fake::new(|_| {}));
    let left = |label| {
        h.query_all_by_label_contains(label)
            .next()
            .expect("card")
            .rect()
            .left()
    };
    assert!((left("Developer.") - left("Security engineer.")).abs() < 1.0);

    let mut h = open_small(&locked());
    let ok = h.get_by_label("OK - I Agree").rect();
    assert!(h.ctx.content_rect().contains_rect(ok), "{ok:?}");
    click_at(&mut h, ok.center());
    h.run_steps(3);
    assert!(!has(&h, DOD_TITLE));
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

#[test]
fn onboarding_a_damaged_policy_is_said_and_asks_no_email() {
    let open = |policy| {
        let fake = Fake::new(|w| {
            w.policy = policy;
            w.role = Some("developer".into());
        });
        open60(&fake)
    };
    let h = open(Some(
        r#"{"damaged":"/etc/lucid/managed.json","reason":"it is not valid JSON"}"#,
    ));
    assert!(has(&h, "The company policy cannot be read"));
    assert!(has(
        &h,
        "/etc/lucid/managed.json (it is not valid JSON). Until it is repaired"
    ));
    assert!(!has(&h, "Set your work email"));

    let h = open(Some(r#"{"ignoredVariablePath":"/tmp/mine.json"}"#));
    assert!(has(&h, "A policy file is not used"));
    assert!(has(&h, "/tmp/mine.json is not used, because"));
    assert!(has(&h, "Set your work email"));

    let h = open(None);
    assert!(!has(&h, "policy"));
    assert!(has(&h, "Set your work email"));
}

/// The two start toasts at every size and theme: their buttons are inside the window, apart from
/// each other and on top, a real press opens Settings, "Close" brings the older toast forward, and
/// the keyboard reaches them too.
#[test]
fn ux_policy_toasts_take_real_input() {
    const BOTH: &str = r#"{"damaged":"/etc/lucid/managed.json","reason":"it is not valid JSON","ignoredVariablePath":"/tmp/mine.json"}"#;
    let sizes = [
        Vec2::new(940.0, 600.0),
        Vec2::new(1320.0, 860.0),
        Vec2::new(1920.0, 1080.0),
        Vec2::new(2560.0, 1440.0),
    ];
    for theme in ["lucid-dark", "lucid-light"] {
        for size in sizes {
            let at = format!("{theme} {size:?}");
            let open = || {
                let fake = answered();
                fake.world().policy = Some(BOTH);
                let mut shell = Shell::new(Box::new(fake));
                shell.set_theme(theme);
                let mut h = Harness::builder()
                    .with_size(size)
                    .with_step_dt(1.0 / 60.0)
                    .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
                h.run_steps(60);
                h
            };
            let mut h = open();
            if size == sizes[0]
                && let Ok(dir) = std::env::var("LUCID_SHOTS")
            {
                let mut shell = Shell::new(Box::new(answered()));
                shell.set_theme(theme);
                let mut before = Harness::builder()
                    .with_size(size)
                    .with_step_dt(1.0 / 60.0)
                    .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
                before.run_steps(60);
                let short = theme.trim_start_matches("lucid-");
                for (shown, when) in [(&mut before, "before"), (&mut h, "after")] {
                    let png = shown.render().expect("render");
                    png.save(format!("{dir}/policy-toasts-{short}-{when}.png"))
                        .expect("save");
                }
            }
            assert!(has(&h, "The company policy cannot be read"), "{at}");
            let names = ["Open Settings", "Close", "Dismiss notification"];
            let rects = names.map(|n| h.get_by_label(n).rect());
            for (i, r) in rects.iter().enumerate() {
                assert!(h.ctx.content_rect().contains_rect(*r), "{at}: {}", names[i]);
                for other in &rects[i + 1..] {
                    assert!(!r.intersects(*other), "{at}: {} overlaps", names[i]);
                }
            }
            click_at(&mut h, rects[1].center());
            h.run_steps(30);
            // The older toast comes forward with its own buttons.
            assert!(has(&h, "/tmp/mine.json is not used"), "{at}");
            assert!(!has(&h, "Until it is repaired"), "{at}");

            let mut h = open();
            let to_settings = h.get_by_label("Open Settings").rect().center();
            click_at(&mut h, to_settings);
            h.run_steps(30);
            assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings), "{at}");
            h.key_press(Key::Escape);
            h.run_steps(8);
            assert_eq!(h.state().nav().overlay(), None, "{at}");

            let mut h = open();
            let focused = |h: &Harness<'_, Shell>| h.get_by_label("Open Settings").is_focused();
            let mut tabs = 0;
            while !focused(&h) {
                assert!(tabs < 200, "{at}: Tab never reaches the toast");
                h.key_press(Key::Tab);
                h.run_steps(2);
                tabs += 1;
            }
            h.key_press(Key::Enter);
            h.run_steps(30);
            assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings), "{at}");
        }
    }
}

/// No toast lies over a first-run step: what there is to say waits until the run is over.
#[test]
fn onboarding_no_toast_lies_over_a_step() {
    let fake = Fake::new(|_| {});
    fake.world().policy = Some(r#"{"ignoredVariablePath":"/tmp/mine.json"}"#);
    let mut h = open(&fake, NARROW);
    for step in [
        "Developer.",
        "Skip - use box",
        "Yes - set up CUI (gov) mode",
    ] {
        assert!(!has(&h, "Dismiss notification"), "before {step}");
        press(&mut h, step);
        h.run_steps(8);
    }
    assert!(!has(&h, "Dismiss notification"), "on the last step");
    // The setup opens Settings for the key; the offer of a provider waits under it.
    press(&mut h, "I'll add it later");
    press(&mut h, "Close Settings");
    assert!(!has(&h, "Dismiss notification"), "on the provider offer");
    press(&mut h, "I'll do it later");
    h.run_steps(30);
    assert!(has(&h, "Dismiss notification"), "said after the run");
}
