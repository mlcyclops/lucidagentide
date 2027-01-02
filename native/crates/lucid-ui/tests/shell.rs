// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The shell in Lucid Dark and Lucid Light, wide and narrow: snapshot evidence and a box audit
//! of the same frame, plus navigation driven through the rail.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use egui::accesskit::Role;
use egui::{Rect, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::SnapshotOptions;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineError, EngineReply, NoEngine};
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
    h.get_by_label("Search views, settings, sessions, agents and commands")
        .type_text("vault");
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

/// An engine with a long model name, a repository and something quarantined. Counts its reads.
#[derive(Debug, Clone, Default)]
struct Busy(Rc<RefCell<Vec<String>>>);

impl Engine for Busy {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let body = match call.path.as_str() {
            "/api/config" => {
                r#"{"ok":true,"data":[{"id":"model","currentValue":"p/m","options":[{"value":"p/m","name":"A model with a rather long name for a narrow bar"}]}]}"#
            }
            "/api/repo/context" => {
                r#"{"ok":true,"data":{"cwd":"/w","repo":{"root":"/w","name":"a-repository-with-a-long-name","branch":"feature/long-branch","head":"abc1234","worktree":false,"remotes":1,"push":{"remote":"origin","branch":"main","host":"github.com","provider":"github","owner":"someone","repo":"a-repository-with-a-long-name","webUrl":"https://github.com/someone/a"}},"source":"folder","others":[]}}"#
            }
            "/api/security" => r#"{"ok":true,"data":{"live":{"quarantined":[{}]},"approvals":[]}}"#,
            "/api/settings" => r#"{"ok":true,"data":{"whatsNewSeen":"1.0.0","role":"developer"}}"#,
            "/api/build-info" => r#"{"ok":true,"data":{"version":"1.0.0"}}"#,
            "/api/auth" => r#"{"ok":true,"data":{}}"#,
            "/api/left-out" => r#"{"ok":true,"data":{"items":[]}}"#,
            "/api/workspace" => {
                r#"{"ok":true,"data":{"current":"/w","name":"w","isGit":true,"recent":[]}}"#
            }
            "/api/session/busy" => r#"{"ok":true,"data":{"sessionId":"s1","busy":false}}"#,
            "/api/sessions" => {
                r#"{"ok":true,"data":{"sessions":[],"groups":[],"hiddenSpokes":0,"archived":0}}"#
            }
            "/api/asksage" => r#"{"ok":true,"data":{"configured":false,"only":false}}"#,
            "/api/managed" => r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#,
            "/api/secret/pending" => r#"{"ok":true,"data":{"requests":[]}}"#,
            "/api/recovery/state" => r#"{"ok":true,"data":{"previous":null,"incidents":[]}}"#,
            p if p.starts_with("/api/net-status") => {
                r#"{"ok":true,"data":{"state":"online","target":"p","stable":true,"samples":6,"loss":0}}"#
            }
            _ => "",
        };
        self.0.borrow_mut().push(call.path);
        reply(if body.is_empty() {
            Err(EngineError::NotStarted)
        } else {
            Ok(body.to_owned())
        });
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn busy(size: Vec2) -> (Harness<'static, Shell>, Busy) {
    let engine = Busy::default();
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, shell: &mut Shell| shell.ui(ui),
        Shell::new(Box::new(engine.clone())),
    );
    h.run_steps(6);
    (h, engine)
}

/// Every button of the title bar, left to right.
fn bar(h: &Harness<'_, Shell>) -> Vec<(String, Rect)> {
    let mut out: Vec<_> = h
        .query_all_by_role(Role::Button)
        .filter(|n| n.rect().center().y < 40.0)
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
        .collect();
    out.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    out
}

#[test]
fn the_parts_of_the_title_bar_never_overlap() {
    let repo = |parts: &[(String, Rect)]| parts.iter().any(|(n, _)| n.starts_with("Repository"));
    for w in [484.0, 520.0, 560.0, 640.0, 679.0, 760.0, 870.0, 1222.0] {
        let (h, _) = busy(vec2(w, 556.0));
        let parts = bar(&h);
        for pair in parts.windows(2) {
            assert!(
                pair[0].1.right() <= pair[1].1.left() + 0.01,
                "{w}: {pair:?}"
            );
        }
        for name in ["Text zoom", "Ask Lucid", "Minimize window", "Close window"] {
            assert!(parts.iter().any(|(n, _)| n == name), "{w}: {name}");
        }
        let last = parts.last().expect("a bar").1;
        assert!(last.right() <= w, "{w}: {last:?}");
        assert_eq!(repo(&parts), w > 700.0, "{w}: {parts:?}");
    }
}

#[test]
fn tab_walks_the_title_bar_from_left_to_right() {
    let (mut h, _) = busy(vec2(1222.0, 796.0));
    let want: Vec<_> = bar(&h).into_iter().map(|(n, _)| n).collect();
    assert!(want.len() >= 8, "{want:?}");
    let mut got = Vec::new();
    for _ in 0..want.len() {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        // The zoom controls drop down while the magnifier has the focus; they are not in the bar.
        let on = h
            .query_all_by_role(Role::Button)
            .find(egui_kittest::Node::is_focused);
        got.push(
            on.and_then(|n| n.accesskit_node().label())
                .unwrap_or_default(),
        );
    }
    got.retain(|n| want.contains(n));
    assert_eq!(got, want[..got.len()]);
}

/// What the window asks the engine in `seconds`, by path without its query.
fn asked(
    h: &mut Harness<'_, Shell>,
    engine: &Busy,
    (focused, minimized): (bool, bool),
    seconds: usize,
) -> BTreeMap<String, usize> {
    engine.0.borrow_mut().clear();
    for _ in 0..seconds * 4 {
        let root = h.input().viewport_id;
        let v = h.input_mut().viewports.entry(root).or_default();
        (v.focused, v.minimized) = (Some(focused), Some(minimized));
        h.step();
    }
    let mut n = BTreeMap::new();
    for p in engine.0.borrow().iter() {
        *n.entry(p.split('?').next().unwrap_or_default().to_owned())
            .or_default() += 1;
    }
    n
}

const FRONT: (bool, bool) = (true, false);
const BEHIND: (bool, bool) = (false, false);
const MINIMIZED: (bool, bool) = (true, true);

#[test]
fn a_window_at_rest_asks_only_for_what_can_have_changed() {
    let (mut h, engine) = busy(vec2(1222.0, 796.0));
    asked(&mut h, &engine, FRONT, 30);
    let expect = |got: &BTreeMap<String, usize>, want: &[(&str, usize)], what: &str| {
        for (path, n) in got {
            let most = want.iter().find(|w| w.0 == path).map_or(0, |w| w.1);
            assert!(*n <= most, "{what}: {path} {n} times, {got:?}");
        }
    };
    let front = asked(&mut h, &engine, FRONT, 60);
    expect(
        &front,
        &[
            ("/api/attention", 20),
            ("/api/net-status", 3),
            ("/api/sessions", 4),
            ("/api/repo/context", 4),
            ("/api/memory", 2),
            ("/api/security", 2),
            ("/api/secret/pending", 4),
            // The usage meter's own 15 s, in front and behind (usage_meter_seg.ts).
            ("/api/usage/limits", 4),
        ],
        "in front",
    );
    // Not older than in the original either.
    assert!(front["/api/attention"] >= 19, "{front:?}");
    assert!(front["/api/sessions"] >= 3, "{front:?}");
    let mut behind = asked(&mut h, &engine, BEHIND, 60);
    assert!(behind.remove("/api/usage/limits") <= Some(4), "behind");
    assert!(behind.values().sum::<usize>() <= 10, "behind: {behind:?}");
    let hidden = asked(&mut h, &engine, MINIMIZED, 60);
    expect(
        &hidden,
        &[("/api/net-status", 1), ("/api/usage/limits", 1)],
        "minimized",
    );
    let back = asked(&mut h, &engine, FRONT, 1);
    for path in [
        "/api/attention",
        "/api/config",
        "/api/memory",
        "/api/security",
        "/api/sessions",
        "/api/repo/context",
        "/api/net-status",
        "/api/usage/limits",
    ] {
        assert_eq!(
            back.get(path),
            Some(&1),
            "{path} at once when it comes back"
        );
    }
}

#[test]
fn the_agents_beside_the_chat_do_not_ask_all_the_time_either() {
    let (mut h, engine) = busy(vec2(1222.0, 796.0));
    press(&mut h, "Show Agents");
    asked(&mut h, &engine, FRONT, 30);
    let n = asked(&mut h, &engine, FRONT, 60);
    assert!(n["/api/workspace"] <= 4, "{n:?}");
    assert!(n["/api/session/busy"] <= 4, "{n:?}");
}

#[test]
fn an_open_dashboard_is_read_as_often_as_in_the_original() {
    let (mut h, engine) = busy(vec2(1222.0, 796.0));
    press(&mut h, "Security");
    let n = asked(&mut h, &engine, FRONT, 60);
    assert!((14..=16).contains(&n["/api/security"]), "{n:?}");
    assert!((14..=16).contains(&n["/api/memory"]), "{n:?}");
}

#[test]
fn the_window_can_be_closed_under_every_dialog() {
    for id in [
        AreaId::Settings,
        AreaId::Providers,
        AreaId::Jobs,
        AreaId::SkillsPlugins,
    ] {
        let mut h = harness("lucid-dark", vec2(870.0, 556.0));
        let nav = h.state().nav().open(id);
        h.state_mut().set_nav(nav);
        h.run_steps(6);
        h.get_by_label("Close window").click();
        let mut closed = false;
        for _ in 0..3 {
            h.step();
            closed |= h
                .output()
                .viewport_output
                .values()
                .any(|v| v.commands.contains(&egui::ViewportCommand::Close));
        }
        assert!(closed, "{id:?}");
        assert_eq!(h.state().nav().overlay(), Some(id), "the dialog stays");
    }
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

/// Its engine saved a change that the running agent does not have yet.
#[derive(Debug)]
struct Noted(Rc<RefCell<Vec<String>>>);

impl Engine for Noted {
    fn call(&self, _: EngineCall, reply: EngineReply) {
        reply(Err(EngineError::NotStarted));
    }

    fn is_running(&self) -> bool {
        false
    }

    fn take_notes(&self) -> Vec<String> {
        self.0.take()
    }
}

#[test]
fn a_note_of_the_engine_is_shown() {
    let notes = Rc::<RefCell<Vec<String>>>::default();
    let shell = Shell::new(Box::new(Noted(Rc::clone(&notes))));
    let mut h = Harness::builder()
        .with_size(NARROW)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(4);
    assert!(h.query_by_label_contains("not in use yet").is_none());
    let note = "The agent that is running does not answer and still works with the old settings. It gets the new ones as soon as it answers again.";
    notes
        .borrow_mut()
        .extend([note.to_owned(), note.to_owned()]);
    h.run_steps(20);
    // Once, however many changes said so.
    assert!(h.query_by_label_contains("not in use yet").is_some());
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
