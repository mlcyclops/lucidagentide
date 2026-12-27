// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The in-app folder browser behind Settings > Workspace > Browse: it opens when the native
//! dialog cannot, lists `GET /api/fs/list` (`desktop/fs_browse.ts` `listDir`: `FsList`), and the
//! folder confirmed becomes the workspace. Driven with real input, plus evidence snapshots.

#[path = "settings_support.rs"]
mod support;

use egui::accesskit::Role;
use egui::{Id, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{AreaId, FileDialog, FileDialogResult, Method, ShellEvent};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, collect_boxes};
use lucid_ui_kit::theme::{Palette, lucid_dark, lucid_light};
use support::{FakeEngine, NARROW, St, WIDE, fixture, harness, show_card};

const HOME: &str = "/api/fs/list";
/// What the Home button asks for.
const HOME_PATH: &str = "/api/fs/list?path=%2Fhome%2Fada";
const PROJECTS: &str = "/api/fs/list?path=%2Fhome%2Fada%2Fprojects";
const REPO: &str = "/api/fs/list?path=%2Fhome%2Fada%2Fprojects%2Flucid-app";
const CONFIRM: &str = "Open this folder";

fn fx(name: &str) -> String {
    fixture(&format!("workspace/{name}"))
}

fn engine() -> FakeEngine {
    let switched = r#"{"ok":true,"data":{"current":"/home/ada/projects/lucid-app","name":"lucid-app","isGit":true,"recent":[]}}"#;
    FakeEngine::default()
        .get("/api/workspace", &fx("workspace.json"))
        .post("/api/workspace", switched)
        .get("/api/vault/list", &fx("vault_list.json"))
        .get(HOME, &fx("fs_home.json"))
        .get(HOME_PATH, &fx("fs_home.json"))
        .get(PROJECTS, &fx("fs_projects.json"))
        .get(REPO, &fx("fs_empty_repo.json"))
}

/// The button named `label` drawn last: the browser is above the card, whose recent pills share
/// names with folders.
fn last<'h>(h: &'h Harness<'_, St>, label: &'h str) -> egui_kittest::Node<'h> {
    h.get_all_by_role_and_label(Role::Button, label)
        .last()
        .unwrap_or_else(|| panic!("no button {label}"))
}

fn click(h: &mut Harness<'_, St>, label: &str) {
    last(h, label).scroll_to_me();
    h.run();
    last(h, label).click();
    h.run();
}

/// Presses Browse and answers the native dialog with `result`.
fn browse(h: &mut Harness<'_, St>, result: FileDialogResult) {
    click(h, "Browse");
    let mut asked = h.state().requests.take_dialogs();
    let (ticket, dialog) = asked.pop().expect("Browse asked for a dialog");
    assert!(
        matches!(&dialog, FileDialog::PickFolder { title, .. } if title == "Choose or create a workspace folder"),
        "{dialog:?}"
    );
    h.state().requests.deliver_dialog(ticket, result);
    h.step();
    h.run();
}

fn open_at(p: &'static Palette, size: Vec2, e: FakeEngine) -> Harness<'static, St> {
    let mut h = harness(p, size, e, |a| show_card(a, "workspace", "workspace"));
    h.run();
    browse(&mut h, FileDialogResult::Failed("no folder dialog".into()));
    h
}

fn opened(e: FakeEngine) -> Harness<'static, St> {
    open_at(lucid_dark(), WIDE, e)
}

fn disabled(h: &Harness<'_, St>, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

fn is_open(h: &Harness<'_, St>) -> bool {
    h.query_by_role_and_label(Role::Button, CONFIRM).is_some()
}

fn posted(h: &Harness<'_, St>) -> Vec<String> {
    h.state()
        .engine
        .calls_to("/api/workspace")
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .filter_map(|c| c.body)
        .collect()
}

#[test]
fn browse_from_home_into_a_subfolder_up_and_confirm() {
    let mut h = opened(engine());
    // Home: subfolders with the repo marked.
    h.get_by_label("/home/ada");
    h.get_by_label("Open ada");
    last(&h, "notes");
    h.get_by_role_and_label(Role::Button, "site, git");
    click(&mut h, "projects");
    h.get_by_label("/home/ada/projects");
    click(&mut h, "lucid-app, git");
    h.get_by_label("Open lucid-app");
    h.get_by_label("No subfolders here.");
    click(&mut h, "Up");
    h.get_by_label("/home/ada/projects");
    click(&mut h, "Home");
    h.get_by_label("/home/ada");
    click(&mut h, "projects");
    click(&mut h, "lucid-app, git");
    h.state().requests.take_toasts();
    click(&mut h, CONFIRM);
    assert!(!is_open(&h));
    assert_eq!(posted(&h), [r#"{"path":"/home/ada/projects/lucid-app"}"#]);
    assert_eq!(
        h.state().requests.take_events(),
        [ShellEvent::WorkspaceOpened(
            "/home/ada/projects/lucid-app".into()
        )]
    );
    let toasts: Vec<_> = h
        .state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(toasts, ["Switching workspace…", "Workspace set"]);
}

#[test]
fn a_picked_folder_or_a_cancel_never_opens_the_browser() {
    let mut h = harness(lucid_dark(), WIDE, engine(), |a| {
        show_card(a, "workspace", "workspace");
    });
    browse(&mut h, FileDialogResult::Cancelled);
    assert!(!is_open(&h));
    assert_eq!(posted(&h), Vec::<String>::new());
    browse(
        &mut h,
        FileDialogResult::Picked("/home/ada/projects/lucid-app".into()),
    );
    assert!(!is_open(&h));
    assert_eq!(posted(&h).len(), 1);
    assert_eq!(h.state().engine.calls_to(HOME), Vec::new());
}

#[test]
fn cancel_close_and_esc_leave_the_workspace_alone() {
    for how in ["Cancel", "Close", "Esc"] {
        let mut h = opened(engine());
        if how == "Esc" {
            h.key_press(egui::Key::Escape);
            h.run();
        } else {
            click(&mut h, how);
        }
        assert!(!is_open(&h), "{how}");
        assert!(posted(&h).is_empty(), "{how}");
    }
}

#[test]
fn an_unreadable_listing_says_so_and_cannot_be_confirmed() {
    let mut h = opened(engine().fail(Method::Get, HOME, "engine down"));
    h.get_by_label("Couldn't read that folder.");
    assert!(disabled(&h, CONFIRM));
    assert!(disabled(&h, "Up"));
    click(&mut h, "Cancel");
}

#[test]
fn a_failed_step_keeps_the_folder_it_was_on() {
    let mut h = opened(engine().fail(Method::Get, PROJECTS, "boom"));
    click(&mut h, "projects");
    h.get_by_label("Couldn't read that folder.");
    h.get_by_label("/home/ada");
    assert!(!disabled(&h, CONFIRM));
}

#[test]
fn a_managed_root_has_no_up() {
    let h = opened(engine().get(HOME, &fx("fs_managed_root.json")));
    h.get_by_label("/srv/work");
    assert!(disabled(&h, "Up"));
}

/// In the whole app, with no dialog backend (`NoDialogs` fails at once): the browser opens above
/// the Settings overlay, and Esc closes it alone.
#[test]
fn in_the_shell_the_browser_sits_above_settings() {
    let shell = Shell::new(Box::new(engine()));
    let mut h = Harness::builder()
        .with_size(WIDE)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    for label in ["Settings", "Workspace & profile", "Workspace", "Browse"] {
        h.get_all_by_role_and_label(Role::Button, label)
            .last()
            .unwrap_or_else(|| panic!("no button {label}"))
            .click();
        h.run_steps(8);
    }
    h.get_by_role_and_label(Role::Button, CONFIRM);
    h.key_press(egui::Key::Escape);
    h.run_steps(8);
    assert!(h.query_by_role_and_label(Role::Button, CONFIRM).is_none());
    assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings));
}

/// Audits what lies inside the browser (the dimmed Settings under it overlaps by design), then
/// snapshots the frame.
fn evidence(p: &'static Palette, size: Vec2, name: &str, results: &mut SnapshotResults) {
    let mut h = open_at(p, size, engine());
    click(&mut h, "projects");
    let modal = h
        .ctx
        .memory(|m| m.area_rect(Id::unique("lucid-folder-browser")))
        .expect("browser drawn");
    assert!(
        h.ctx.content_rect().contains_rect(modal),
        "{name}: {modal:?} leaves the window"
    );
    let mut boxes = collect_boxes(&h);
    boxes.retain(|b| modal.contains_rect(b.rect) && b.rect != modal);
    let report = audit_boxes(&boxes, MIN_GAP);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
    results.extend(h.take_snapshot_results());
}

/// A focused folder stays the focused one when a repository above it is scrolled out of view.
#[test]
fn enter_opens_the_focused_folder_after_scrolling() {
    let dirs: Vec<String> = (0..40)
        .map(|i| {
            let git = i % 3 == 0;
            format!(r#"{{"name":"dir{i:02}","path":"/home/ada/dir{i:02}","isGit":{git}}}"#)
        })
        .collect();
    let listing = format!(
        r#"{{"ok":true,"data":{{"path":"/home/ada","parent":"/home","home":"/home/ada","dirs":[{}]}}}}"#,
        dirs.join(",")
    );
    let mut h = opened(
        FakeEngine::default()
            .get("/api/workspace", &fx("workspace.json"))
            .get("/api/vault/list", &fx("vault_list.json"))
            .get(HOME, &listing),
    );
    last(&h, "dir08").focus();
    h.run();
    assert!(last(&h, "dir08").accesskit_node().is_focused());
    // dir00, a repository, leaves the list at its top; dir08 stays in it.
    let over = last(&h, "dir08").rect().center();
    h.hover_at(over);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -120.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    for _ in 0..12 {
        h.step();
    }
    assert!(
        last(&h, "dir08").rect().top() < over.y - 60.0,
        "it scrolled"
    );
    h.key_press(egui::Key::Enter);
    h.run();
    let asked: Vec<String> = h
        .state()
        .engine
        .calls
        .borrow()
        .iter()
        .map(|c| c.path.clone())
        .filter(|p| p.contains("fs/list?path="))
        .collect();
    assert_eq!(asked, ["/api/fs/list?path=%2Fhome%2Fada%2Fdir08"]);
}

#[test]
fn folder_browser_stills() {
    let mut results = SnapshotResults::new();
    for (p, theme) in [(lucid_dark(), "lucid-dark"), (lucid_light(), "lucid-light")] {
        for (size, width) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let name = format!("WORKSPACE-321-after-{theme}-{width}");
            evidence(p, size, &name, &mut results);
        }
    }
}
