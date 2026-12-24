// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Chrome browser relay" card (Connectors), driven with real input against fixture replies,
//! plus evidence snapshots.
//!
//! Replies: `GET /api/browser-relay/status` and `POST /api/browser-relay/install`
//! (`desktop/dev.ts:4393-4405`, shapes of `desktop/browser_relay_host.ts`). Fixtures and goldens:
//! `native/fixtures/lucid-ui/settings/browser_relay/gen.ts`, which runs the TypeScript builders.

#[path = "settings_support.rs"]
mod support;

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use lucid_ui::areas::Method;
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use serde_json::Value;
use support::{FakeEngine, NARROW, St, WIDE, evidence_card, fixture, harness, panel, show_card};

const STATUS: &str = "/api/browser-relay/status";
const INSTALL: &str = "/api/browser-relay/install";
const LOAD_ERROR: &str = "The browser relay status could not be loaded.";

fn fx(name: &str) -> String {
    fixture(&format!("browser_relay/{name}.json"))
}

fn golden(state: &str) -> Value {
    let g: Value = serde_json::from_str(&fx("golden")).expect("golden");
    g[state].clone()
}

fn engine(state: &str) -> FakeEngine {
    FakeEngine::default()
        .get(STATUS, &fx(state))
        .post(INSTALL, &fx("install_ok"))
}

fn open(e: FakeEngine) -> Harness<'static, St> {
    let mut h = harness(lucid_dark(), WIDE, e, |a| {
        show_card(a, "connectors", "browserRelay");
    });
    h.run();
    h
}

fn button<'h>(h: &'h Harness<'_, St>, label: &'h str) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::Button, label)
}

fn click(h: &mut Harness<'_, St>, label: &str) {
    button(h, label).scroll_to_me();
    h.run();
    button(h, label).click();
    h.run();
}

fn toasts(h: &Harness<'_, St>) -> Vec<(String, String, Option<String>)> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| (t.title, t.desc, t.meta))
        .collect()
}

/// Every golden line of `state` is on screen.
fn shows_lines(h: &Harness<'_, St>, state: &str) {
    for line in golden(state)["lines"].as_array().expect("lines") {
        let text = line[1].as_str().expect("text");
        assert!(h.query_by_label(text).is_some(), "{state}: missing {text}");
    }
}

fn has_button(h: &Harness<'_, St>, label: &str) -> bool {
    h.query_by_role_and_label(Role::Button, label).is_some()
}

#[test]
fn registered_shows_its_status_lines_and_the_extension_id() {
    for state in ["running", "idle"] {
        let h = open(engine(state));
        shows_lines(&h, state);
        h.get_by_label("abcdefghijklmnopabcdefghijklmnop");
        assert!(has_button(&h, "Repair"), "{state}");
    }
}

#[test]
fn an_unregistered_or_broken_host_says_so_and_offers_the_right_button() {
    let h = open(engine("unregistered"));
    shows_lines(&h, "unregistered");
    assert!(has_button(&h, "Install") && !has_button(&h, "Repair"));
    let h = open(engine("needs_repair"));
    shows_lines(&h, "needs_repair");
    assert!(has_button(&h, "Repair"));
}

#[test]
fn an_unsupported_platform_hides_the_id_and_the_buttons() {
    let h = open(engine("unsupported"));
    shows_lines(&h, "unsupported");
    assert!(!has_button(&h, "Install"));
    assert!(!has_button(&h, "Install and open in Chrome"));
    assert!(!has_button(&h, "Copy"));
}

#[test]
fn managed_policy_off_disables_both_install_buttons() {
    let mut h = open(engine("policy_off"));
    shows_lines(&h, "policy_off");
    for label in ["Install", "Install and open in Chrome"] {
        assert!(button(&h, label).accesskit_node().is_disabled(), "{label}");
        click(&mut h, label);
    }
    assert_eq!(h.state().engine.calls_to(INSTALL), []);
}

#[test]
fn managed_auto_policy_shows_the_fixed_folder() {
    let h = open(engine("policy_auto"));
    shows_lines(&h, "policy_auto");
}

#[test]
fn a_failed_status_read_shows_the_load_error_only() {
    for e in [
        FakeEngine::default().fail(Method::Get, STATUS, "boom"),
        FakeEngine::default().get(STATUS, r#"{"ok":false,"data":null}"#),
    ] {
        let h = open(e);
        h.get_by_label(LOAD_ERROR);
        assert!(!has_button(&h, "Install"));
    }
}

#[test]
fn copy_puts_the_id_on_the_clipboard() {
    let mut h = open(engine("running"));
    button(&h, "Copy").scroll_to_me();
    h.run();
    button(&h, "Copy").click();
    h.step();
    let copied = h.output().platform_output.commands.iter().any(|c| {
        matches!(c, egui::OutputCommand::CopyText(t) if t == "abcdefghijklmnopabcdefghijklmnop")
    });
    assert!(copied, "{:?}", h.output().platform_output.commands);
    h.run();
    assert_eq!(
        toasts(&h),
        [(
            "Copied".to_owned(),
            "The extension id is on your clipboard.".to_owned(),
            None
        )]
    );
}

#[test]
fn install_posts_toasts_and_reads_the_status_again() {
    for (label, chrome) in [("Install", false), ("Install and open in Chrome", true)] {
        let mut h = open(engine("unregistered"));
        click(&mut h, label);
        let posts = h.state().engine.calls_to(INSTALL);
        let body: Value =
            serde_json::from_str(posts[0].body.as_deref().expect("body")).expect("json");
        assert_eq!(body, serde_json::json!({ "loadIntoChrome": chrome }));
        assert_eq!(
            toasts(&h),
            [(
                "Browser relay installed".to_owned(),
                "The Chrome browser relay is installed.".to_owned(),
                Some("Extension id abcdefghijklmnopabcdefghijklmnop".to_owned())
            )]
        );
        assert_eq!(h.state().engine.calls_to(STATUS).len(), 2);
    }
}

#[test]
fn install_refusals_and_failures_toast_the_engines_reason() {
    const REFUSED: &str =
        "Your organization has switched the Chrome browser relay off, so it cannot be installed.";
    let refused = format!("the engine answered HTTP 403: {REFUSED}");
    let failed = FakeEngine::default()
        .get(STATUS, &fx("unregistered"))
        .post(INSTALL, &fx("install_failed"));
    let cases = [
        (
            engine("unregistered").fail(Method::Post, INSTALL, &refused),
            REFUSED,
        ),
        (failed, "omp could not install the browser relay (exit 1)."),
        (
            engine("unregistered").fail(Method::Post, INSTALL, "connection refused"),
            "The engine did not answer. Try again in a moment.",
        ),
    ];
    for (e, why) in cases {
        let mut h = open(e);
        click(&mut h, "Install");
        assert_eq!(
            toasts(&h),
            [(
                "Browser relay was not installed".to_owned(),
                why.to_owned(),
                None
            )]
        );
    }
}

#[test]
fn an_install_under_way_shows_working_and_survives_reopening_settings() {
    let mut h = open(engine("unregistered").silent(Method::Post, INSTALL));
    click(&mut h, "Install");
    assert!(button(&h, "Working\u{2026}").accesskit_node().is_disabled());
    h.state_mut().closed = true;
    h.run_steps(2);
    h.state_mut().closed = false;
    h.run_steps(2);
    assert!(button(&h, "Working\u{2026}").accesskit_node().is_disabled());
    assert_eq!(h.state().engine.calls_to(INSTALL).len(), 1);
}

#[test]
fn reopening_settings_reads_the_status_again() {
    let mut h = open(engine("running"));
    h.state_mut().closed = true;
    h.run_steps(2);
    h.state_mut().closed = false;
    h.run();
    assert_eq!(h.state().engine.calls_to(STATUS).len(), 2);
    h.get_by_label("Extension id");
}

fn still(palette: &'static Palette, size: Vec2, state: &str, name: &str) -> SnapshotResults {
    let mut h = harness(palette, size, engine(state), |a| {
        show_card(a, "connectors", "browserRelay");
        if size == NARROW {
            panel(a);
        }
    });
    h.run();
    // The card sits below two others in Connectors: bring its buttons into view.
    let last = h.get_by_label_contains("Intune: allow");
    last.scroll_to_me();
    h.run();
    evidence_card(&mut h, "Chrome browser relay", name);
    h.take_snapshot_results()
}

#[test]
fn evidence_browser_relay() {
    let mut all = SnapshotResults::new();
    for (theme, palette) in [("lucid-dark", lucid_dark()), ("lucid-light", lucid_light())] {
        for (size_name, size) in [("wide", WIDE), ("narrow", NARROW)] {
            all.extend(still(
                palette,
                size,
                "running",
                &format!("WORKSPACE-027-after-{theme}-{size_name}"),
            ));
        }
        all.extend(still(
            palette,
            WIDE,
            "policy_off",
            &format!("WORKSPACE-037-after-{theme}-wide"),
        ));
        all.extend(still(
            palette,
            NARROW,
            "needs_repair",
            &format!("WORKSPACE-028-after-{theme}-narrow"),
        ));
    }
}
