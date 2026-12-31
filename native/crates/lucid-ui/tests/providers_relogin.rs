// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A sign-in that used to work and is gone: the notice under the model chip, the chip's amber dot,
//! Log in from the notice and the picker, the poll, and putting the displaced model back. The
//! whole shell is drawn over a fake engine, and pressed with the pointer.

use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{
    Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use serde_json::{Value, json};

const OPUS: &str = "anthropic/claude-opus-5-5";
const SOL: &str = "openai/gpt-6-sol";
const TITLE: &str = "Log in to Claude again";
const BODY: &str = "Claude ended your saved sign-in, so its models left the picker. Log in to get back to Claude Opus 5.5.";
const FINISH: &str = "Finish signing in in your browser";

/// The switches of the fake engine.
#[derive(Default)]
#[expect(clippy::struct_excessive_bools, reason = "switches of the fake")]
struct World {
    claude_lost: bool,
    chatgpt_lost: bool,
    /// The Claude sign-in finished in the browser.
    landed: bool,
    /// The landed provider's models are not listed.
    not_offered: bool,
    role: &'static str,
    current: String,
    posts: Vec<(String, Value)>,
    /// The agent refuses a model switch: it still answers ok, with the model that runs.
    refuses: bool,
    /// The next read of the accounts fails.
    accounts_down: bool,
    /// The sign-in does not start.
    oauth_down: bool,
    /// The chat's mode: `None` is not answered, `Some(true)` full auto.
    full_auto: Option<bool>,
    /// Turns that keep running.
    running: Vec<lucid_ui::areas::StreamSink>,
    /// The next mode read fails.
    modes_down: bool,
    auth_reads: usize,
    account_reads: usize,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    fn lost() -> Self {
        let fake = Self::default();
        {
            let mut w = fake.world();
            w.claude_lost = true;
            w.role = "developer";
            SOL.clone_into(&mut w.current);
        }
        fake
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.0.lock().expect("lock")
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        let w = self.world();
        let of_path = w.posts.iter().filter(|(p, _)| p == path);
        of_path.map(|(_, b)| b.clone()).collect()
    }
}

impl World {
    fn auth(&self) -> Value {
        let gone = self.claude_lost && !self.landed;
        let mut claude = json!({ "id": "anthropic", "name": "Anthropic \u{b7} Claude",
            "oauthId": "anthropic", "canOauth": true, "oauthActive": !gone });
        if gone {
            claude["relogin"] = json!({ "reason": "expired" });
        }
        // The engine keeps the displaced model until it is told it went back.
        if self.claude_lost {
            claude["restoreModel"] = json!(OPUS);
        }
        let mut chatgpt = json!({ "id": "openai", "name": "OpenAI \u{b7} ChatGPT",
            "oauthId": "openai-codex", "canOauth": true, "oauthActive": !self.chatgpt_lost });
        if self.chatgpt_lost {
            chatgpt["relogin"] = json!({ "reason": "missing" });
        }
        // One provider that stays connected: with none, the shell asks for a first one.
        let gemini = json!({ "id": "google", "name": "Google \u{b7} Gemini",
            "oauthId": "google-gemini-cli", "canOauth": true, "oauthActive": true });
        json!({ "gateway": [], "others": [], "majors": [claude, chatgpt, gemini] })
    }

    fn config(&self) -> Value {
        let mut options = vec![json!({ "value": SOL, "name": "GPT 6 Sol" })];
        if (!self.claude_lost || self.landed) && !self.not_offered {
            options.push(json!({ "value": OPUS, "name": "Claude Opus 5.5" }));
        }
        json!([{ "id": "model", "currentValue": self.current, "options": options }])
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let mut w = self.world();
        let body: Value = call
            .body
            .as_deref()
            .and_then(|b| serde_json::from_str(b).ok())
            .unwrap_or_default();
        let post = call.method == Method::Post;
        if post {
            w.posts.push((call.path.clone(), body.clone()));
        }
        let data = match call.path.as_str() {
            "/api/auth" => {
                w.auth_reads += 1;
                Some(w.auth())
            }
            "/api/accounts" => {
                w.account_reads += 1;
                (!std::mem::take(&mut w.accounts_down)).then(|| {
                    json!({ "google": [
                        { "id": "key:w", "name": "Work", "kind": "key", "active": true, "removable": true },
                        { "id": "key:h", "name": "Home", "kind": "key", "active": false, "removable": true }
                    ] })
                })
            }
            "/api/auth/oauth" => {
                (!w.oauth_down).then(|| json!({ "started": true, "url": "https://example.com/in" }))
            }
            "/api/auth/relogin-restored" => Some(json!(true)),
            "/api/settings" => Some(json!({ "role": w.role })),
            "/api/model/chosen" => Some(json!(SOL)),
            "/api/config" | "/api/config?fresh=1" | "/api/config/refresh" => Some(w.config()),
            "/api/setConfig" => {
                if !w.refuses {
                    body["value"]
                        .as_str()
                        .unwrap_or_default()
                        .clone_into(&mut w.current);
                }
                Some(w.config())
            }
            "/api/modes" if !w.modes_down => w.full_auto.map(|on| {
                json!({ "ui": if on { "auto" } else { "agent" },
                    "fullAuto": { "allowed": true, "accepted": true, "guests": true } })
            }),
            "/api/session/busy" => Some(json!({ "busy": null, "sessionId": null })),
            "/api/asksage" => Some(json!({ "configured": false, "only": false })),
            "/api/managed" => Some(json!({ "asksageOnly": false })),
            _ => None,
        };
        let status = (call.path == "/api/chat/status")
            .then(|| json!({ "data": { "running": false } }).to_string());
        drop(w);
        reply(match (status, data) {
            (Some(s), _) => Ok(s),
            (None, Some(d)) => Ok(json!({ "ok": true, "data": d }).to_string()),
            (None, None) => Err(EngineError::NotStarted),
        });
    }

    fn stream(&self, _: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        self.world().running.push(sink);
        stream
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn shell_at(fake: &Fake, size: Vec2, theme_id: &str) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(fake.clone()));
    shell.set_theme(theme_id);
    let mut h = Harness::builder()
        .with_size(size)
        // Short frames, so two presses in a row are a double click.
        .with_step_dt(0.05)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(8);
    h
}

fn shell(fake: &Fake) -> Harness<'static, Shell> {
    shell_at(fake, Vec2::new(1320.0, 860.0), "lucid-dark")
}

fn has(h: &Harness<'_, Shell>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// The notice is up: its "Not now" buttons are on screen.
fn noticed(h: &Harness<'_, Shell>) -> bool {
    has(h, "Not now")
}

fn press_at(h: &mut Harness<'_, Shell>, at: Pos2) {
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.step();
}

fn center(h: &Harness<'_, Shell>, label: &str) -> Pos2 {
    h.query_all_by_label(label)
        .last()
        .unwrap_or_else(|| panic!("{label} is not on screen"))
        .rect()
        .center()
}

fn press(h: &mut Harness<'_, Shell>, label: &str) {
    let at = center(h, label);
    press_at(h, at);
    h.run_steps(6);
}

/// Lets `seconds` pass in one frame, then settles.
fn pass(h: &mut Harness<'_, Shell>, seconds: f64) {
    let now = h.ctx.input(|i| i.time);
    h.input_mut().time = Some(now + seconds);
    h.run_steps(8);
}

fn focus_away_and_back(h: &mut Harness<'_, Shell>) {
    h.input_mut().focused = false;
    h.run_steps(2);
    h.input_mut().focused = true;
    h.run_steps(6);
}

/// Pixels of the palette's amber inside the model chip.
fn amber_in_chip(h: &mut Harness<'_, Shell>, theme_id: &str) -> usize {
    let chip = h.get_by_label_contains("Model: ").rect().expand(1.0);
    let amber = theme::palette(theme_id)
        .expect("palette")
        .color("amber")
        .expect("amber");
    // Away from the chip, so no hover paint or tip is in the picture.
    h.event(Event::PointerGone);
    h.run_steps(2);
    let image = h.render().expect("render");
    let mut found = 0;
    for (x, y, px) in image.enumerate_pixels() {
        #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "pixels")]
        let at = Pos2::new(x as f32, y as f32);
        let near = |a: u8, b: u8| a.abs_diff(b) < 12;
        if chip.contains(at)
            && near(px[0], amber.r())
            && near(px[1], amber.g())
            && near(px[2], amber.b())
        {
            found += 1;
        }
    }
    found
}

#[test]
fn providers_relogin_notice_shows_and_not_now_hides_it_while_the_dot_stays() {
    let fine = Fake::default();
    let mut h = shell(&fine);
    assert!(!noticed(&h), "nothing lost, nothing said");
    assert_eq!(amber_in_chip(&mut h, "lucid-dark"), 0, "the dot is green");

    let fake = Fake::lost();
    let mut h = shell(&fake);
    assert!(has(&h, TITLE));
    assert!(has(&h, BODY));
    assert!(amber_in_chip(&mut h, "lucid-dark") > 8, "the dot warns");
    let chip = h.get_by_label_contains("Model: ").rect();
    let title = h.get_by_label(BODY).rect();
    assert!(title.top() > chip.bottom(), "under the chip");

    press(&mut h, "Not now");
    assert!(!noticed(&h) && !has(&h, BODY));
    assert!(amber_in_chip(&mut h, "lucid-dark") > 8, "the dot stays");
    // Read again later, still lost, still not asked about.
    pass(&mut h, 20.0);
    focus_away_and_back(&mut h);
    assert!(!noticed(&h), "hidden for this launch");
    assert!(amber_in_chip(&mut h, "lucid-dark") > 8);
    assert_eq!(
        fake.posts("/api/auth/oauth"),
        [Value::Null; 0],
        "no sign-in"
    );
}

#[test]
fn providers_relogin_notice_takes_escape_only_with_the_keyboard_in_it() {
    let fake = Fake::lost();
    let mut h = shell(&fake);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(noticed(&h), "it takes no focus on its own");
    h.get_by_label("Log in").focus();
    h.run_steps(4);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!noticed(&h));
}

#[test]
fn providers_relogin_is_read_again_on_focus_at_most_every_15_seconds() {
    let fake = Fake::default();
    let mut h = shell(&fake);
    fake.world().claude_lost = true;
    focus_away_and_back(&mut h);
    assert!(!noticed(&h), "read a moment ago");
    pass(&mut h, 16.0);
    assert!(!noticed(&h), "time alone reads nothing");
    focus_away_and_back(&mut h);
    assert!(noticed(&h));
}

#[test]
fn providers_relogin_log_in_posts_once_on_a_double_click() {
    let fake = Fake::lost();
    fake.world().chatgpt_lost = true;
    let mut h = shell(&fake);
    let at = center(&h, "Log in to Claude");
    press_at(&mut h, at);
    press_at(&mut h, at);
    h.run_steps(8);
    assert_eq!(
        fake.posts("/api/auth/oauth"),
        vec![json!({ "oauthId": "anthropic" })]
    );
    // The other lost sign-in is still asked about, and its own press works.
    assert!(has(&h, "Log in to ChatGPT again"));
    pass(&mut h, 1.0);
    press(&mut h, "Log in");
    assert_eq!(fake.posts("/api/auth/oauth").len(), 2);
    assert!(!noticed(&h));
}

/// Presses Log in on the notice, finishes in the "browser" and lets the poll see it.
fn sign_in(fake: &Fake, h: &mut Harness<'static, Shell>) {
    press(h, "Log in");
    assert!(has(h, FINISH), "the sign-in started");
    pass(h, 2.5);
    assert_eq!(
        fake.posts("/api/model/chosen"),
        [Value::Null; 0],
        "not landed yet"
    );
    fake.world().landed = true;
    pass(h, 2.5);
    pass(h, 0.5);
}

#[test]
fn providers_relogin_landed_sign_in_rereads_the_models_and_puts_the_model_back() {
    let fake = Fake::lost();
    let mut h = shell(&fake);
    sign_in(&fake, &mut h);
    assert_eq!(
        fake.posts("/api/config/refresh").len(),
        1,
        "no Refresh press"
    );
    assert_eq!(
        fake.posts("/api/model/chosen"),
        vec![json!({ "value": OPUS })]
    );
    assert_eq!(
        fake.posts("/api/auth/relogin-restored"),
        vec![json!({ "oauthId": "anthropic" })]
    );
    assert_eq!(
        fake.posts("/api/setConfig"),
        vec![json!({ "configId": "model", "value": OPUS })]
    );
    assert!(has(&h, "Back on Claude Opus 5.5"));
    assert!(has(&h, "Model: Claude Opus 5.5"), "the chip follows");
    assert!(!has(&h, FINISH), "the prompt went with the poll");
    assert!(!noticed(&h));
    assert_eq!(amber_in_chip(&mut h, "lucid-dark"), 0);
    // Nothing is asked twice later.
    pass(&mut h, 3.0);
    assert_eq!(fake.posts("/api/auth/relogin-restored").len(), 1);
    assert_eq!(fake.posts("/api/setConfig").len(), 1);

    press(&mut h, "Keep GPT 6 Sol");
    assert_eq!(
        fake.posts("/api/setConfig").last(),
        Some(&json!({ "configId": "model", "value": SOL }))
    );
    assert_eq!(
        fake.posts("/api/model/chosen").last(),
        Some(&json!({ "value": SOL }))
    );
}

#[test]
fn providers_relogin_keeps_the_outage_pick_when_the_model_is_not_offered() {
    let fake = Fake::lost();
    fake.world().not_offered = true;
    let mut h = shell(&fake);
    sign_in(&fake, &mut h);
    assert_eq!(
        fake.posts("/api/auth/relogin-restored"),
        [Value::Null; 0],
        "kept"
    );
    assert_eq!(fake.posts("/api/setConfig"), [Value::Null; 0], "no switch");
    assert_eq!(
        fake.posts("/api/model/chosen"),
        vec![json!({ "value": OPUS }), json!({ "value": SOL })]
    );
    assert!(has(&h, "Connected - models updated"));
}

#[test]
fn providers_relogin_leaves_the_model_alone_for_the_lucid_agent_role() {
    let fake = Fake::lost();
    fake.world().role = "lucid-agent";
    let mut h = shell(&fake);
    press(&mut h, "Log in");
    fake.world().landed = true;
    pass(&mut h, 2.5);
    pass(&mut h, 0.5);
    assert_eq!(
        fake.posts("/api/model/chosen"),
        [Value::Null; 0],
        "untouched"
    );
    assert_eq!(
        fake.posts("/api/auth/relogin-restored"),
        [Value::Null; 0],
        "kept"
    );
    assert!(has(&h, "Connected - models updated"));
}

#[test]
fn providers_relogin_picker_hides_the_notice_and_fills_without_refresh() {
    let fake = Fake::lost();
    let mut h = shell(&fake);
    let chip = h.get_by_label_contains("Model: ").rect().center();
    press_at(&mut h, chip);
    h.run_steps(8);
    assert!(!noticed(&h), "the picker carries the same Login");
    assert!(!has(&h, "Claude Opus 5.5"));
    press(&mut h, TITLE);
    assert_eq!(
        fake.posts("/api/auth/oauth"),
        vec![json!({ "oauthId": "anthropic" })]
    );
    fake.world().landed = true;
    pass(&mut h, 2.5);
    pass(&mut h, 0.5);
    assert_eq!(fake.posts("/api/config/refresh").len(), 1);
    assert!(
        h.query_all_by_label_contains("Claude Opus 5.5").count() > 0,
        "the list filled itself"
    );
}

#[test]
fn providers_relogin_sign_in_gives_up_after_150_checks() {
    let fake = Fake::lost();
    let mut h = shell(&fake);
    press(&mut h, "Log in");
    assert!(has(&h, FINISH));
    let before = fake.world().account_reads;
    for _ in 0..160 {
        let now = h.ctx.input(|i| i.time);
        h.input_mut().time = Some(now + 2.1);
        h.run_steps(2);
    }
    pass(&mut h, 2.0);
    assert!(!has(&h, FINISH));
    let checks = fake.world().account_reads - before;
    assert!((149..=152).contains(&checks), "{checks} checks");
    // The dot stays: nothing landed.
    assert!(amber_in_chip(&mut h, "lucid-dark") > 8);
}

/// PNGs of the notice and the dot at the smallest window, into `RELOGIN_SHOTS` when it is set.
#[test]
fn providers_relogin_pictures_at_the_smallest_window() {
    let Ok(dir) = std::env::var("RELOGIN_SHOTS") else {
        return;
    };
    let size = Vec2::from(MIN_SIZE);
    let save = |h: &mut Harness<'static, Shell>, name: &str| {
        h.event(Event::PointerGone);
        h.run_steps(12);
        let image = h.render().expect("render");
        image.save(format!("{dir}/{name}.png")).expect("saved");
    };
    for (short, theme_id) in [("dark", "lucid-dark"), ("light", "lucid-light")] {
        let mut h = shell_at(&Fake::default(), size, theme_id);
        save(&mut h, &format!("relogin-notice-before-{short}"));
        save(&mut h, &format!("relogin-dot-before-{short}"));
        let mut h = shell_at(&Fake::lost(), size, theme_id);
        save(&mut h, &format!("relogin-notice-after-{short}"));
        press(&mut h, "Not now");
        save(&mut h, &format!("relogin-dot-after-{short}"));
        let two = Fake::lost();
        two.world().chatgpt_lost = true;
        let mut h = shell_at(&two, size, theme_id);
        save(&mut h, &format!("relogin-two-after-{short}"));
    }
}

#[test]
fn providers_relogin_refused_model_switch_is_not_reported_as_back() {
    let fake = Fake::lost();
    fake.world().refuses = true;
    let mut h = shell(&fake);
    sign_in(&fake, &mut h);
    assert_eq!(fake.posts("/api/setConfig").len(), 1);
    assert_eq!(
        fake.posts("/api/auth/relogin-restored"),
        [Value::Null; 0],
        "kept"
    );
    assert!(!has(&h, "Back on Claude Opus 5.5"));
    assert!(has(&h, "Couldn't confirm Model"));
    assert_eq!(
        fake.posts("/api/model/chosen").last(),
        Some(&json!({ "value": SOL }))
    );
}

#[test]
fn providers_relogin_a_failed_first_read_starts_no_sign_in() {
    let fake = Fake::lost();
    let mut h = shell(&fake);
    fake.world().accounts_down = true;
    press(&mut h, "Log in");
    pass(&mut h, 2.5);
    assert!(has(&h, "Sign-in did not start"));
    assert_eq!(fake.posts("/api/auth/oauth"), [Value::Null; 0]);
    assert_eq!(fake.posts("/api/config/refresh"), [Value::Null; 0]);
}

#[test]
fn providers_relogin_a_sign_in_that_did_not_start_is_not_polled() {
    let fake = Fake::lost();
    fake.world().oauth_down = true;
    let mut h = shell(&fake);
    press(&mut h, "Log in");
    assert!(has(&h, "Sign-in did not start"));
    let reads = fake.world().account_reads;
    pass(&mut h, 2.5);
    pass(&mut h, 2.5);
    assert_eq!(fake.world().account_reads, reads);
}

#[test]
fn providers_relogin_not_now_gives_the_focus_back_to_the_model_chip() {
    let fake = Fake::lost();
    let mut h = shell(&fake);
    press(&mut h, "Not now");
    assert!(!noticed(&h));
    let chip = h.get_by_label_contains("Model: ");
    assert!(chip.accesskit_node().is_focused());
}

/// Ask Lucid open, docked right, docked at the bottom and floating: the notice's buttons still
/// get their presses.
#[test]
fn providers_relogin_notice_stays_pressable_beside_ask_lucid() {
    for mode in [None, Some("Dock bottom"), Some("Float")] {
        for size in SIZES {
            let fake = Fake::lost();
            let mut h = shell_at(&fake, size, "lucid-dark");
            press(&mut h, "Ask Lucid");
            h.run_steps(20);
            if let Some(button) = mode {
                press(&mut h, button);
                h.run_steps(20);
            }
            assert!(has(&h, "Close Ask Lucid"), "{mode:?} {size:?}: open");
            assert!(has(&h, "Log in"), "{mode:?} {size:?}: the notice");
            if let Ok(dir) = std::env::var("GAPS_SHOTS")
                && size == SIZES[0]
            {
                let name = mode
                    .unwrap_or("Dock right")
                    .replace(' ', "-")
                    .to_lowercase();
                let img = h.render().expect("render");
                img.save(format!("{dir}/relogin-asklucid-{name}.png"))
                    .expect("save");
            }
            press(&mut h, "Log in");
            assert_eq!(
                fake.posts("/api/auth/oauth").len(),
                1,
                "{mode:?} {size:?}: the press reached Log in"
            );
        }
    }
}

/// Full auto and a lost sign-in at once: the badge says both in its picture, its name and its
/// tip. Then the same with the mode not readable any more.
#[test]
fn providers_relogin_badge_says_full_auto_and_the_lost_sign_in_together() {
    let fake = Fake::lost();
    fake.world().full_auto = Some(true);
    let mut h = shell_at(&fake, SIZES[0], "lucid-dark");
    let badge = |h: &Harness<'static, Shell>| {
        let label = "Model: GPT 6 Sol. Full auto is on. A sign-in is needed";
        h.query_by_label(label).map(|n| n.rect())
    };
    let at = badge(&h).expect("the badge says both");
    assert!(amber_in_chip(&mut h, "lucid-dark") > 8);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{report:?}");
    if let Ok(dir) = std::env::var("GAPS_SHOTS") {
        let img = h.render().expect("render");
        img.save(format!("{dir}/titlebar-fullauto-signin.png"))
            .expect("save");
    }
    h.hover_at(at.center());
    for _ in 0..20 {
        h.step();
    }
    assert!(
        h.query_by_label_contains("A saved sign-in ended: log in again.")
            .is_some(),
        "the tip says it"
    );
}

#[test]
fn providers_relogin_badge_says_full_auto_may_be_on_beside_the_lost_sign_in() {
    let fake = Fake::lost();
    fake.world().full_auto = Some(true);
    let mut h = shell(&fake);
    fake.world().modes_down = true;
    // A sign-in that lands reads the models, and the mode with them.
    sign_in(&fake, &mut h);
    assert!(has(
        &h,
        "Model: Claude Opus 5.5. Full auto may be on: the mode could not be read"
    ));
}

/// A toast with Ask Lucid docked: it stands left of the panel, and leaves the notice's
/// buttons free.
#[test]
fn providers_relogin_notice_stays_pressable_under_a_toast_beside_a_panel() {
    for size in SIZES {
        let fake = Fake::lost();
        fake.world().chatgpt_lost = true;
        fake.world().oauth_down = true;
        let mut h = shell_at(&fake, size, "lucid-dark");
        press(&mut h, "Ask Lucid");
        h.run_steps(20);
        press(&mut h, "Log in to Claude");
        assert!(has(&h, "Sign-in did not start"), "{size:?}: a toast is up");
        press(&mut h, "Log in");
        assert_eq!(
            fake.posts("/api/auth/oauth").len(),
            2,
            "{size:?}: the other notice button took its press"
        );
    }
}

/// A switch restarts the agent: under a running turn it is refused, and nothing is posted.
#[test]
fn providers_an_account_is_not_switched_under_a_running_turn() {
    let fake = Fake::default();
    let mut h = shell(&fake);
    h.get_by_role_and_label(Role::MultilineTextInput, "Message the agent")
        .focus();
    h.run_steps(2);
    h.event(Event::Text("count without end".to_owned()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(8);
    let chip = h.get_by_label_contains("Model: ").rect().center();
    press_at(&mut h, chip);
    h.run_steps(8);
    press(&mut h, "Providers");
    press(&mut h, "Google \u{b7} Gemini");
    press(&mut h, "Switch to this account");
    assert_eq!(fake.posts("/api/accounts/switch"), [Value::Null; 0]);
    assert!(has(&h, "A turn is still running"));
}

/// The checklist's four window sizes.
const SIZES: [Vec2; 4] = [
    Vec2::new(MIN_SIZE[0], MIN_SIZE[1]),
    Vec2::new(1320.0, 860.0),
    Vec2::new(1920.0, 1080.0),
    Vec2::new(2560.0, 1440.0),
];

#[test]
fn providers_relogin_notice_is_on_top_and_spaced_at_every_size() {
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            let fake = Fake::lost();
            let mut h = shell_at(&fake, size, theme_id);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme_id} {size:?}: {report:?}");
            for label in ["Log in", "Not now"] {
                let at = center(&h, label);
                assert!(
                    at.x < size.x && at.y < size.y,
                    "{size:?}: {label} at {at:?}"
                );
            }
            // A pointer press where the button shows reaches it: nothing lies over it.
            press(&mut h, "Log in");
            assert_eq!(
                fake.posts("/api/auth/oauth").len(),
                1,
                "{theme_id} {size:?}"
            );
        }
    }
}

/// Agent's two kinds come up inside the dialog, with every login button above them.
#[test]
fn providers_relogin_both_kinds_of_agent_are_inside_the_dialog() {
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            let fake = Fake::lost();
            fake.world().full_auto = Some(false);
            let mut h = shell_at(&fake, size, theme_id);
            let chip = h.get_by_label_contains("Model: ").rect().center();
            press_at(&mut h, chip);
            h.run_steps(8);
            press(&mut h, "Agent");
            // The dialog ends above the status bar.
            let head = h.get_by_label("Close Providers and models").rect().bottom();
            let foot = size.y - 44.0;
            for kind in ["Agent: ", "Full auto: "] {
                let r = h.get_by_label_contains(kind).rect();
                assert!(
                    r.top() >= head && r.bottom() <= foot,
                    "{theme_id} {size:?} {kind}: {r:?} not between {head} and {foot}"
                );
            }
        }
    }
}

/// The kinds close with their dialog: opened again it shows none, and one press opens them.
#[test]
fn providers_relogin_the_kinds_close_with_their_dialog() {
    let fake = Fake::lost();
    fake.world().full_auto = Some(false);
    let mut h = shell_at(&fake, SIZES[0], "lucid-dark");
    let chip = h.get_by_label_contains("Model: ").rect().center();
    press_at(&mut h, chip);
    h.run_steps(8);
    press(&mut h, "Agent");
    press(&mut h, "Close Providers and models");
    h.run_steps(8);
    let chip = h.get_by_label_contains("Model: ").rect().center();
    press_at(&mut h, chip);
    h.run_steps(8);
    assert!(h.query_by_label_contains("Full auto: ").is_none());
    press(&mut h, "Agent");
    assert!(h.query_by_label_contains("Full auto: ").is_some());
}
