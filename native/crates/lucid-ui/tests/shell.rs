// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The shell in Lucid Dark and Lucid Light, wide and narrow: snapshot evidence and a box audit
//! of the same frame, plus navigation driven through the rail.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::SnapshotOptions;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{AreaId, NoEngine};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

fn harness(theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(NoEngine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

/// Presses the button `name`; a panel's heading may carry the same words.
fn press(h: &mut Harness<'_, Shell>, name: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, name)
        .click();
}

fn evidence(name: &str, theme: &str, size: Vec2) {
    let mut h = harness(theme, size);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn shell_lucid_dark_wide() {
    evidence("SHELL-skeleton-lucid-dark-wide", "lucid-dark", WIDE);
}

#[test]
fn shell_lucid_dark_narrow() {
    evidence("SHELL-skeleton-lucid-dark-narrow", "lucid-dark", NARROW);
}

#[test]
fn shell_lucid_light_wide() {
    evidence("SHELL-skeleton-lucid-light-wide", "lucid-light", WIDE);
}

#[test]
fn shell_lucid_light_narrow() {
    evidence("SHELL-skeleton-lucid-light-narrow", "lucid-light", NARROW);
}

#[test]
fn settings_overlay_covers_main_and_esc_closes() {
    let mut h = harness("lucid-dark", WIDE);
    assert!(h.state().main_rect().is_some(), "main area is free");
    h.get_by_label("Settings").click();
    h.run();
    assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings));
    assert!(
        h.state().main_rect().is_none(),
        "web views hide under the overlay"
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "overlay: {report:?}");
    h.snapshot_options(
        "SHELL-settings-overlay",
        &SnapshotOptions::new().output_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/parity/evidence"
        )),
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().nav(), Nav::default());
}

/// A rail entry opens its side panel beside the chat, and the same press closes it. The chat
/// stays, the inspector and the sessions make room, and only the inspector comes back.
#[test]
fn rail_opens_a_panel_beside_the_chat_and_closes_it() {
    let mut h = harness("lucid-dark", WIDE);
    h.get_by_label("Expand panel");
    press(&mut h, "Preview");
    h.run();
    assert_eq!(h.state().nav().main(), AreaId::Preview);
    h.get_by_label("Ask the agent anything");
    assert!(h.query_by_label("Expand panel").is_none(), "inspector");
    assert!(h.query_by_label("New session").is_none(), "sessions");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "preview: {report:?}");
    press(&mut h, "Preview");
    h.run();
    assert_eq!(h.state().nav(), Nav::default());
    h.get_by_label("Expand panel");
    assert!(h.query_by_label("New session").is_none());
    press(&mut h, "Sessions panel");
    h.run();
    h.get_by_label("New session");
}

/// Fleet floats over the chat and stays there while a side panel opens and closes.
#[test]
fn fleet_floats_over_the_chat_and_outlives_a_side_panel() {
    let mut h = harness("lucid-dark", WIDE);
    let nav = h.state().nav().open(AreaId::Fleet);
    h.state_mut().set_nav(nav);
    h.run_steps(4);
    h.get_by_label("LUCID Fleet");
    h.get_by_label("Ask the agent anything");
    for want in [AreaId::Preview, AreaId::Chat] {
        press(&mut h, "Preview");
        h.run_steps(4);
        assert_eq!(h.state().nav().main(), want);
        h.get_by_label("LUCID Fleet");
    }
}

/// Minimized, by its button or by one press of Esc, Fleet takes no more room than its pill in the status bar:
/// the chat and the whole message box can be pressed again.
#[test]
fn a_minimized_fleet_covers_only_its_pill() {
    for size in [WIDE, NARROW] {
        for esc in [false, true] {
            let mut h = harness("lucid-dark", size);
            let nav = h.state().nav().open(AreaId::Fleet);
            h.state_mut().set_nav(nav);
            h.run_steps(4);
            // The harness leaves 8 px around the window.
            let bar = h.ctx.content_rect().shrink(8.0);
            // Inside the dock, over the right end of the message box.
            let covered = bar.right_bottom() - egui::vec2(60.0, 120.0);
            let layer = |h: &Harness<'_, Shell>| h.ctx.layer_id_at(covered).map(|l| l.order);
            assert_eq!(layer(&h), Some(egui::Order::Middle), "the dock is there");
            if esc {
                h.key_press(egui::Key::Escape);
            } else {
                h.get_by_label("Minimize (Esc, agents keep running)")
                    .click();
            }
            h.run_steps(4);
            assert_ne!(layer(&h), Some(egui::Order::Middle), "nothing covers it");
            let pill = h.get_by_label("Restore the fleet panel").rect();
            assert!(
                pill.top() >= bar.bottom() - 30.0,
                "in the status bar: {pill:?}"
            );
            assert!(bar.contains_rect(pill) && pill.width() < 200.0, "{pill:?}");
            h.get_by_label("Restore the fleet panel").click();
            h.run_steps(4);
            assert_eq!(layer(&h), Some(egui::Order::Middle), "it comes back");
        }
    }
}

/// Security and Memory open the inspector on their tab; the rail entry folds it again.
#[test]
fn the_inspector_opens_on_the_tab_of_its_rail_entry() {
    let mut h = harness("lucid-dark", WIDE);
    press(&mut h, "Security");
    h.run();
    let on = |h: &Harness<'_, Shell>, tab: &str| {
        h.get_by_label(tab).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert!(on(&h, "Security tab") && !on(&h, "Memory tab"));
    press(&mut h, "Memory & context");
    h.run();
    assert!(on(&h, "Memory tab"));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "inspector: {report:?}");
    press(&mut h, "Memory & context");
    h.run();
    h.get_by_label("Expand panel");
}

/// Ctrl+K finds an area the rail does not list and opens it.
#[test]
fn search_opens_what_the_rail_does_not_list() {
    let mut h = harness("lucid-dark", WIDE);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    h.run_steps(3);
    h.get_by_label("Command palette search").type_text("vault");
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().nav().overlay(), Some(AreaId::Vault));
}

/// The window buttons and the bar itself speak to the window manager.
#[test]
fn the_title_bar_runs_the_window() {
    use egui::ViewportCommand as Cmd;
    let mut h = harness("lucid-dark", WIDE);
    let mut press = |label: &str| {
        h.get_by_label(label).click();
        let mut seen = Vec::new();
        for _ in 0..3 {
            h.step();
            for v in h.output().viewport_output.values() {
                seen.extend(v.commands.iter().cloned());
            }
        }
        seen
    };
    assert!(press("Minimize window").contains(&Cmd::Minimized(true)));
    assert!(press("Maximize window").contains(&Cmd::Maximized(true)));
    assert!(press("Close window").contains(&Cmd::Close));
}

/// The zoom keys move the text zoom and it is kept; 100% is the app's own 1.08.
#[test]
fn text_zoom_steps_and_resets() {
    let mut h = harness("lucid-dark", WIDE);
    let scale = |h: &mut Harness<'_, Shell>| h.state_mut().scale();
    assert!((scale(&mut h) - 1.08).abs() < 0.001);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Plus);
    h.run_steps(2);
    assert!((scale(&mut h) - 1.188).abs() < 0.001);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num0);
    h.run_steps(2);
    assert!((scale(&mut h) - 1.08).abs() < 0.001);
}

#[test]
fn a_closed_dialog_gives_the_focus_back_to_what_opened_it() {
    use egui::accesskit::Role;
    let mut h = harness("lucid-dark", WIDE);
    let button = |h: &Harness<'_, Shell>| {
        h.get_by_role_and_label(Role::Button, "Settings")
            .is_focused()
    };
    h.get_by_role_and_label(Role::Button, "Settings").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings));
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(h.state().nav().overlay(), None);
    assert!(button(&h));
}

#[test]
fn settings_is_in_sight_on_the_rail_of_the_smallest_window() {
    let mut shell = Shell::new(Box::new(NoEngine));
    let scale = shell.scale();
    let mut h = Harness::builder()
        .with_size(egui::Vec2::from(lucid_ui::shell::MIN_SIZE) / scale)
        .with_pixels_per_point(scale)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(4);
    let status_bar = h.ctx.content_rect().bottom() - 30.0;
    let settings = h.get_by_role_and_label(egui::accesskit::Role::Button, "Settings");
    assert!(
        settings.rect().bottom() <= status_bar,
        "{:?}",
        settings.rect()
    );
    press(&mut h, "Settings");
    h.run_steps(4);
    assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings));
}

/// Pictures to look at, not evidence: `LUCID_LOOK=<dir> cargo test -p lucid-ui --test shell look`.
#[test]
fn look() {
    let Ok(dir) = std::env::var("LUCID_LOOK") else {
        return;
    };
    for theme in ["lucid-dark", "lucid-light"] {
        for (w, h) in [(1440.0, 900.0), (940.0, 600.0)] {
            for (name, open) in [
                ("rest", None),
                ("fleet", Some(AreaId::Fleet)),
                ("settings", Some(AreaId::Settings)),
                ("hub", Some(AreaId::Providers)),
                ("preview", Some(AreaId::Preview)),
                ("skills", Some(AreaId::SkillsPlugins)),
                ("kg", Some(AreaId::KnowledgeFlat)),
                ("jobs", Some(AreaId::Jobs)),
                ("vault", Some(AreaId::Vault)),
                ("orbit", Some(AreaId::Orbit)),
                ("ask", Some(AreaId::AskLucid)),
                ("agents", None),
            ] {
                let mut shell = Shell::new(Box::new(NoEngine));
                shell.set_theme(theme);
                if let Some(id) = open.filter(|id| *id != AreaId::AskLucid) {
                    shell.set_nav(shell.nav().open(id));
                }
                let scale = shell.scale();
                let mut hn = Harness::builder()
                    .with_size(egui::vec2(w, h) / scale)
                    .with_pixels_per_point(scale)
                    .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
                hn.run_steps(6);
                if let Some((_, button)) = [("agents", "Show Agents"), ("ask", "Ask Lucid")]
                    .into_iter()
                    .find(|(n, _)| *n == name)
                {
                    press(&mut hn, button);
                    hn.run_steps(4);
                }
                let image = hn.render().expect("render");
                let file = format!("{dir}/{name}-{theme}-{w}.png");
                image.save(file).expect("save");
            }
        }
    }
}

/// `lucid-ui-kit/build.rs` sets these; without them parallel snapshot tests crash the process.
#[cfg(windows)]
#[test]
fn windows_snapshot_settings_reach_the_tests() {
    for name in ["WGPU_BACKEND", "RUST_TEST_THREADS"] {
        assert!(
            std::env::var_os(name).is_some(),
            "{name} is not set; run the tests through cargo"
        );
    }
}
