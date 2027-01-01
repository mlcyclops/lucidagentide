// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! About, What's new, the rail About button and the update card (`about.ts`, `whats_new.ts`,
//! `update_card.ts` and their `app.ts` wiring), driven through the UI against a recording engine.

use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Rect, Vec2, pos2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::jobs::about::{
    AboutPanel, UpdateCard, UpdatePhase, UpdateState, WhatsNewDecision, WhatsNewInput,
    rail_about_button, update_notice_toast,
};
use lucid_ui::areas::{AreaCtx, AreaId, Engine, EngineCall, EngineReply, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
/// The manifest's newest release with highlights.
const SHOWN: &str = "2.7.2-beta.7";
const VERSION: &str = "2.8.2-beta.4";

/// Recorded calls: path and body.
type Calls = Arc<Mutex<Vec<(String, Option<String>)>>>;

#[derive(Debug, Default, Clone)]
struct Rec(Calls);

impl Engine for Rec {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((call.path, call.body));
        reply(Ok("{}".into()));
    }
    fn is_running(&self) -> bool {
        true
    }
}

/// What the shell would do: the frame's inputs and everything the panels asked for.
#[derive(Default)]
struct Shell {
    avoid: Vec<Rect>,
    notice: Option<String>,
    launch: Option<WhatsNewInput<'static>>,
    decision: Option<WhatsNewDecision>,
    rail_pressed: bool,
    opened: Vec<AreaId>,
    external: Vec<String>,
    toasts: Vec<ToastOpts>,
    checks: usize,
    choices: Vec<usize>,
}

struct State {
    about: AboutPanel,
    card: UpdateCard,
    requests: Requests,
    engine: Rec,
    palette: &'static Palette,
    shell: Shell,
}

fn harness(theme_id: &str, size: Vec2, setup: impl FnOnce(&mut State)) -> Harness<'static, State> {
    let mut state = State {
        about: AboutPanel::new(VERSION),
        card: UpdateCard::new(),
        requests: Requests::default(),
        engine: Rec::default(),
        palette: theme::palette(theme_id).expect("theme"),
        shell: Shell::default(),
    };
    setup(&mut state);
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
            if let Some(input) = s.shell.launch.take() {
                s.shell.decision = Some(s.about.launch_whats_new(&ctx, &input));
            }
            if let Some(text) = s.shell.notice.take() {
                update_notice_toast(&ctx, &text);
            }
            ui.horizontal(|ui| {
                if rail_about_button(ui, &ctx, &s.card).clicked() {
                    s.shell.rail_pressed = true;
                    s.about.open();
                }
                ui.label("Main area");
            });
            s.about.ui(ui, &ctx);
            if s.about.is_open() {
                s.card.ui_behind_modal(ui);
            } else {
                s.card.ui(ui, &ctx, &s.shell.avoid);
            }
            s.shell.checks += usize::from(s.about.take_check_for_updates());
            s.shell.choices.extend(s.card.take_choice().map(|(_, i)| i));
            s.shell.opened.extend(s.requests.take_open());
            s.shell.external.extend(s.requests.take_external());
            s.shell.toasts.extend(s.requests.take_toasts());
        },
        state,
    );
    h.run();
    h
}

fn has(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn open_about(h: &mut Harness<'static, State>) {
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run();
    assert!(has(h, "AGENT IDE"), "About is open");
}

fn calls(h: &Harness<'static, State>) -> Vec<(String, Option<String>)> {
    h.state()
        .engine
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn state(phase: UpdatePhase, fraction: f64) -> UpdateState {
    let mut s = UpdateState::new(phase, "2.9.0", fraction);
    s.eta = Some("about 2 min left".into());
    s
}

fn ready() -> UpdateState {
    let mut s = UpdateState::new(UpdatePhase::Ready, "2.9.0", 1.0);
    s.detail = Some("Two lanes are running.".into());
    s.choices = vec![
        "Restart now".into(),
        "Install when lanes finish".into(),
        "Later".into(),
    ];
    s
}

#[test]
fn shell_300_about_content() {
    let mut h = harness("lucid-dark", WIDE, |_| {});
    open_about(&mut h);
    for t in [
        "LUCID",
        "Secure agentic IDE \u{00B7} provenance \u{00B7} memory",
        &format!("v{VERSION}"),
        "lucid-agents.com",
        "Documentation",
        "Fail-closed by design.",
        "TECHLEAD 187 LLC",
        "Business Source License 1.1",
        "2030-06-27 to MPL-2.0",
    ] {
        assert!(has(&h, t), "{t}");
    }
}

#[test]
fn shell_300_links_open_in_the_browser() {
    let mut h = harness("lucid-dark", WIDE, |_| {});
    open_about(&mut h);
    h.get_by_label_contains("lucid-agents.com").click();
    h.run();
    h.get_by_label_contains("Documentation").click();
    h.run();
    assert_eq!(
        h.state().shell.external,
        [
            "https://lucid-agents.com/",
            "https://docs.lucid-agents.com/"
        ]
    );
}

#[test]
fn shell_302_take_the_tour_opens_onboarding() {
    let mut h = harness("lucid-dark", WIDE, |_| {});
    open_about(&mut h);
    h.get_by_label_contains("Take the tour").click();
    h.run();
    assert_eq!(h.state().shell.opened, [AreaId::Onboarding]);
    assert!(!has(&h, "AGENT IDE"), "About closed");
}

#[test]
fn shell_303_check_for_updates_only_when_possible() {
    let mut h = harness("lucid-dark", WIDE, |_| {});
    open_about(&mut h);
    assert!(!has(&h, "Check for updates"), "dev or managed build");

    let mut h = harness("lucid-dark", WIDE, |s| s.about.allow_update_checks());
    open_about(&mut h);
    h.get_by_label_contains("Check for updates").click();
    h.run();
    assert_eq!(h.state().shell.checks, 1);
    assert!(!has(&h, "AGENT IDE"), "About closed");
}

#[test]
fn shell_304_whats_new_replay_keeps_seen_state() {
    let mut h = harness("lucid-dark", WIDE, |_| {});
    open_about(&mut h);
    h.get_by_label_contains("What's new").click();
    h.run();
    assert!(has(&h, "What's new in LUCID"));
    assert!(has(&h, &format!("v{SHOWN}")));
    assert!(calls(&h).is_empty(), "no seen-version write");
    h.get_by_label("Dismiss").click();
    h.run();
    assert!(!has(&h, "What's new in LUCID"));
    assert!(!has(&h, "saved in About"), "no hint after a replay");
}

#[test]
fn shell_305_close_paths_and_focus() {
    // Close button.
    let mut h = harness("lucid-dark", WIDE, |_| {});
    open_about(&mut h);
    h.get_all_by_role_and_label(Role::Button, "Close")
        .last()
        .expect("Close")
        .click();
    h.run();
    assert!(!has(&h, "AGENT IDE"));
    // The X.
    open_about(&mut h);
    let x = h
        .get_all_by_role_and_label(Role::Button, "Close")
        .next()
        .expect("x");
    x.click();
    h.run();
    assert!(!has(&h, "AGENT IDE"));
    // Esc, and the rail button gets focus back.
    let about = h.get_by_role_and_label(Role::Button, "About");
    about.focus();
    h.run();
    about_press(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!has(&h, "AGENT IDE"));
    assert!(
        h.get_by_role_and_label(Role::Button, "About").is_focused(),
        "focus returns"
    );
    // Backdrop.
    open_about(&mut h);
    let at = pos2(5.0, 850.0);
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run();
    }
    assert!(!has(&h, "AGENT IDE"), "backdrop press closes");
}

fn about_press(h: &mut Harness<'static, State>) {
    h.state_mut().about.open();
    h.state_mut().about.open(); // single instance
    h.run();
    assert_eq!(
        h.query_all_by_label_contains("AGENT IDE").count(),
        1,
        "single instance"
    );
}

fn manual(mut s: UpdateState) -> UpdateState {
    s.manual = true;
    s
}

fn launch(seen: Option<&'static str>) -> WhatsNewInput<'static> {
    let mut i = WhatsNewInput::new(VERSION);
    i.seen = seen;
    i
}

#[test]
fn shell_306_308_upgrade_shows_and_records() {
    let h = harness("lucid-dark", WIDE, |s| {
        s.shell.launch = Some(launch(Some("2.7.2-beta.3")));
    });
    assert_eq!(h.state().shell.decision, Some(WhatsNewDecision::Show));
    assert!(has(&h, "What's new in LUCID"));
    assert!(has(&h, "New features") && has(&h, "Agent Worlds"));
    assert!(has(&h, "New in v2.7.2-beta.5"));
    assert_eq!(
        calls(&h),
        [(
            "/api/settings".to_owned(),
            Some(format!(r#"{{"whatsNewSeen":"{VERSION}"}}"#))
        )]
    );
}

#[test]
fn shell_306_learn_more_opens_docs() {
    let mut h = harness("lucid-dark", Vec2::new(1320.0, 9000.0), |s| {
        s.shell.launch = Some(launch(Some("0.0.1")));
    });
    h.get_all_by_label_contains("Learn more")
        .next()
        .expect("a link")
        .click();
    h.run();
    let ext = &h.state().shell.external;
    assert!(
        ext.iter()
            .all(|u| u.starts_with("https://docs.lucid-agents.com/")),
        "{ext:?}"
    );
    assert_eq!(ext.len(), 1);
}

#[test]
fn shell_308_fresh_install_records_silently() {
    let h = harness("lucid-dark", WIDE, |s| {
        s.shell.launch = Some({
            let mut i = launch(None);
            i.first_run = true;
            i
        });
    });
    assert_eq!(h.state().shell.decision, Some(WhatsNewDecision::Record));
    assert!(!has(&h, "What's new in LUCID"));
    assert_eq!(calls(&h).len(), 1);
    let h = harness("lucid-dark", WIDE, |s| {
        s.shell.launch = Some(launch(Some(VERSION)));
    });
    assert_eq!(h.state().shell.decision, Some(WhatsNewDecision::None));
    assert_eq!(calls(&h).len(), 0, "nothing to record");
    let h = harness("lucid-dark", WIDE, |s| {
        let mut i = launch(Some("2.7.2-beta.3"));
        i.onboarding_active = true;
        s.shell.launch = Some(i);
    });
    assert_eq!(h.state().shell.decision, Some(WhatsNewDecision::Wait));
    assert_eq!(calls(&h).len(), 0, "a wait records nothing");
    assert!(!has(&h, "What's new in LUCID"));
}

#[test]
fn shell_309_dismiss_shows_hint_then_open_about() {
    let mut h = harness("lucid-dark", WIDE, |s| {
        s.shell.launch = Some(launch(Some("2.7.2-beta.3")));
    });
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!has(&h, "What's new in LUCID"));
    assert!(has(&h, "What's new is saved in About"));
    assert!(has(
        &h,
        "Review these notes any time from About > What's new."
    ));
    h.get_by_label("Open About").click();
    h.run();
    assert!(has(&h, "AGENT IDE"));
    assert!(!has(&h, "saved in About"));
}

#[test]
fn shell_309_got_it_closes_hint() {
    let mut h = harness("lucid-dark", Vec2::new(1320.0, 9000.0), |s| {
        s.shell.launch = Some(launch(Some("2.7.2-beta.3")));
    });
    h.get_by_label("Dismiss").click();
    h.run();
    h.get_by_label("Got it").click();
    h.run();
    assert!(!has(&h, "saved in About"));
}

#[test]
fn shell_142_310_download_card_forward_only() {
    let mut h = harness("lucid-dark", WIDE, |s| {
        s.card.set_state(Some(state(UpdatePhase::Download, 0.42)));
    });
    assert!(has(&h, "Updating to LUCID 2.9.0"));
    h.get_by_label("Download, current step");
    h.get_by_label("Verify");
    assert!(has(&h, "42%") && has(&h, "about 2 min left"));
    h.state_mut()
        .card
        .set_state(Some(state(UpdatePhase::Download, 0.30)));
    h.run();
    assert!(has(&h, "42%"), "progress never goes back");
    h.state_mut()
        .card
        .set_state(Some(state(UpdatePhase::Verify, 0.1)));
    h.run();
    h.get_by_label("Verify, current step");
    assert!(has(&h, "10%"));
    h.state_mut().card.set_state(None);
    h.run();
    assert!(!has(&h, "Updating to LUCID"));
}

#[test]
fn shell_146_311_ready_choices_click() {
    let mut h = harness("lucid-dark", WIDE, |s| s.card.set_state(Some(ready())));
    assert!(has(&h, "LUCID 2.9.0 is ready to install"));
    assert!(has(&h, "Two lanes are running."));
    h.get_by_label("Install when lanes finish").click();
    h.run();
    assert_eq!(h.state().shell.choices, [1]);
    assert!(!has(&h, "ready to install"), "the card goes");
}

#[test]
fn shell_311_manual_focuses_later_and_esc_picks_it() {
    let mut h = harness("lucid-dark", WIDE, |s| {
        s.card.set_state(Some(manual(ready())));
    });
    h.run();
    assert!(
        h.get_by_label("Later").is_focused(),
        "a manual check focuses Later"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().shell.choices, [2]);
}

#[test]
fn shell_301_312_held_card_flags_the_rail() {
    let mut h = harness("lucid-dark", WIDE, |s| {
        s.shell.avoid = vec![Rect::from_min_size(pos2(0.0, 60.0), WIDE)];
        s.card.set_state(Some(ready()));
    });
    h.run();
    assert!(!has(&h, "ready to install"), "held");
    h.get_by_role_and_label(Role::Button, "About, update ready");
    h.state_mut().shell.avoid.clear();
    h.run();
    h.run();
    assert!(has(&h, "ready to install"));
    h.get_by_role_and_label(Role::Button, "About");
}

#[test]
fn shell_312_hides_while_a_modal_is_open() {
    let mut h = harness("lucid-dark", WIDE, |s| {
        s.card.set_state(Some(state(UpdatePhase::Download, 0.5)));
    });
    open_about(&mut h);
    assert!(!has(&h, "Updating to LUCID"));
    h.get_by_role_and_label(Role::Button, "About");
}

#[test]
fn shell_313_announces_ready() {
    let h = harness("lucid-dark", WIDE, |s| s.card.set_state(Some(ready())));
    h.get_by_role_and_label(Role::Status, "Update 2.9.0 ready");
    let h = harness("lucid-dark", WIDE, |s| {
        s.card.set_state(Some(manual(ready())));
    });
    assert!(
        h.query_by_role(Role::Status).is_none(),
        "a manual check is not announced"
    );
}

#[test]
fn shell_314_appa_001_updates_notice_toast() {
    let h = harness("lucid-dark", WIDE, |s| {
        s.shell.notice = Some("You have the latest version".into());
    });
    let t = &h.state().shell.toasts;
    assert_eq!(t.len(), 1);
    assert_eq!(
        (t[0].title.as_str(), t[0].desc.as_str(), t[0].tone),
        ("Updates", "You have the latest version", ToastTone::Info)
    );
    assert_eq!(t[0].timeout_ms, Some(6000.0));
}

fn evidence(
    row: &str,
    slug: &str,
    theme_id: &str,
    size: Vec2,
    tag: &str,
    setup: impl FnOnce(&mut State),
) {
    let mut h = harness(theme_id, size, setup);
    h.run();
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
    let name = format!("{row}-{slug}-{theme_id}-{tag}-after");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
}

macro_rules! snapshots {
    ($($name:ident: $row:literal, $slug:literal, $theme:literal, $size:ident, $tag:literal, $setup:expr;)*) => {$(
        #[test]
        fn $name() {
            evidence($row, $slug, $theme, $size, $tag, $setup);
        }
    )*};
}

fn about_open(s: &mut State) {
    s.about.allow_update_checks();
    s.about.open();
}
fn whats_new_open(s: &mut State) {
    s.shell.launch = Some(launch(Some("2.7.2-beta.5")));
}
fn card_ready(s: &mut State) {
    s.card.set_state(Some(ready()));
}

snapshots! {
    shell_300_dark_wide: "SHELL-300", "about", "lucid-dark", WIDE, "wide", about_open;
    shell_300_dark_narrow: "SHELL-300", "about", "lucid-dark", NARROW, "narrow", about_open;
    shell_300_light_wide: "SHELL-300", "about", "lucid-light", WIDE, "wide", about_open;
    shell_300_light_narrow: "SHELL-300", "about", "lucid-light", NARROW, "narrow", about_open;
    shell_306_dark_wide: "SHELL-306", "whats-new", "lucid-dark", WIDE, "wide", whats_new_open;
    shell_306_dark_narrow: "SHELL-306", "whats-new", "lucid-dark", NARROW, "narrow", whats_new_open;
    shell_306_light_wide: "SHELL-306", "whats-new", "lucid-light", WIDE, "wide", whats_new_open;
    shell_306_light_narrow: "SHELL-306", "whats-new", "lucid-light", NARROW, "narrow", whats_new_open;
    shell_310_dark_wide: "SHELL-310", "update-card", "lucid-dark", WIDE, "wide", card_ready;
    shell_310_dark_narrow: "SHELL-310", "update-card", "lucid-dark", NARROW, "narrow", card_ready;
    shell_310_light_wide: "SHELL-310", "update-card", "lucid-light", WIDE, "wide", card_ready;
    shell_310_light_narrow: "SHELL-310", "update-card", "lucid-light", NARROW, "narrow", card_ready;
}

#[test]
fn shell_311_esc_picks_later_when_a_button_had_focus() {
    let mut h = harness("lucid-dark", WIDE, |_| {});
    h.get_by_role_and_label(Role::Button, "About").focus();
    h.run();
    h.state_mut().card.set_state(Some(manual(ready())));
    h.run();
    assert!(
        h.get_by_label("Later").is_focused(),
        "a focused button does not block focus"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().shell.choices, [2]);
}

#[test]
fn shell_308_waits_while_about_is_open() {
    let mut h = harness("lucid-dark", WIDE, |s| s.about.open());
    h.state_mut().shell.launch = Some(launch(Some("2.7.2-beta.3")));
    h.run();
    assert_eq!(h.state().shell.decision, Some(WhatsNewDecision::Wait));
    assert_eq!(calls(&h).len(), 0, "a wait records nothing");
}

#[test]
fn shell_304_replay_with_nothing_to_show_returns_focus() {
    let mut h = harness("lucid-dark", WIDE, |s| s.about = AboutPanel::new("0.0.1"));
    h.get_by_role_and_label(Role::Button, "About").focus();
    h.run();
    h.state_mut().about.open();
    h.run();
    h.get_by_label_contains("What's new").click();
    h.run();
    assert!(!h.state().about.is_open(), "nothing to replay: all closed");
    assert!(
        h.get_by_role_and_label(Role::Button, "About").is_focused(),
        "focus returns"
    );
}

#[test]
fn shell_146_card_keeps_its_width_over_hundreds_of_frames() {
    let mut h = harness("lucid-dark", WIDE, |s| s.card.set_state(Some(ready())));
    let width =
        |h: &Harness<'static, State>| h.get_by_label("Install when lanes finish").rect().width();
    let first = width(&h);
    h.run_steps(600);
    assert!(
        (width(&h) - first).abs() < 0.5,
        "{} then {first}",
        width(&h)
    );
}

#[test]
fn shell_311_escape_closing_about_does_not_postpone_the_update() {
    let mut h = harness("lucid-dark", WIDE, |s| {
        s.card.set_state(Some(manual(ready())));
    });
    h.run();
    assert!(h.get_by_label("Later").is_focused());
    open_about(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!has(&h, "AGENT IDE"), "About closed");
    assert!(h.state().shell.choices.is_empty(), "Later was not picked");
    assert!(has(&h, "ready to install"), "the card is back");
}
