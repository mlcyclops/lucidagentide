// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The workspace bar (`renderWorkspaceBar`, app.ts) and the title bar repo chip with its details
//! card (`desktop/renderer/repo_chip.ts`), driven through the mounted shell against a fake engine.

use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Key, OutputCommand, Vec2, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::repo_git::RepoGitArea;
use lucid_ui::areas::settings::SettingsArea;
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method,
    Requests, ShellEvent, UiPrefs,
};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const ROOT: &str = "/home/ada/projects/lucidagentide";
const CHIP: &str = "Repository and push target: lucidagentide, main, mlcyclops/lucidagentide";
const BAR: &str = "Workspace: lucidagentide, main \u{2192} GitHub mlcyclops/lucidagentide (main)";
const LOADING: &str = "loading workspace\u{2026}";

fn workspace(name: &str) -> String {
    format!(
        r#"{{"ok":true,"data":{{"current":"/home/ada/projects/{name}","name":"{name}","isGit":true,"recent":[]}}}}"#
    )
}

fn push(owner: &str, repo: &str, branch: &str) -> String {
    format!(
        r#"{{"remote":"origin","branch":"{branch}","host":"github.com","provider":"github","owner":"{owner}","repo":"{repo}","webUrl":"https://github.com/{owner}/{repo}"}}"#
    )
}

fn view(root: &str, name: &str, branch: &str, head: &str, worktree: &str, push: &str) -> String {
    format!(
        r#"{{"root":"{root}","name":"{name}","branch":"{branch}","head":"{head}","worktree":{worktree},"remotes":1,"push":{push}}}"#
    )
}

fn context(repo: &str, source: &str, others: &str) -> String {
    format!(
        r#"{{"ok":true,"data":{{"cwd":"{ROOT}","repo":{repo},"source":"{source}","others":[{others}]}}}}"#
    )
}

/// Main works in the workspace folder's own repo.
fn here() -> String {
    let push = push("mlcyclops", "lucidagentide", "main");
    context(
        &view(ROOT, "lucidagentide", "main", "abc1234", "false", &push),
        "folder",
        "",
    )
}

/// Main `cd`'d into another checkout and changed a file there.
fn elsewhere(name: &str) -> String {
    let push_to = push("mlcyclops", name, "fix/login");
    let root = format!("/home/ada/projects/{name}");
    let other = view(
        ROOT,
        "lucidagentide",
        "main",
        "abc1234",
        "false",
        &push("mlcyclops", "lucidagentide", "main"),
    );
    context(
        &view(&root, name, "fix/login", "def5678", "true", &push_to),
        "activity",
        &other,
    )
}

fn detached() -> String {
    let push = push("mlcyclops", "lucidagentide", "");
    context(
        &view(ROOT, "lucidagentide", "", "abc1234", "false", &push),
        "folder",
        "",
    )
}

#[derive(Debug, Default)]
struct Answers {
    /// `None` fails the request.
    workspace: Option<String>,
    context: Option<String>,
    /// The workspace after a `POST /api/workspace`.
    switched: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Fake {
    answers: Arc<Mutex<Answers>>,
    calls: Arc<Mutex<Vec<String>>>,
    hang: bool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Fake {
    fn new(workspace: Option<String>, context: Option<String>) -> Self {
        let fake = Self::default();
        {
            let mut a = lock(&fake.answers);
            a.workspace = workspace;
            a.context = context;
        }
        fake
    }

    fn hanging() -> Self {
        Self {
            hang: true,
            ..Self::default()
        }
    }

    fn asked(&self, path: &str) -> usize {
        lock(&self.calls).iter().filter(|p| *p == path).count()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        lock(&self.calls).push(call.path.clone());
        if self.hang {
            return;
        }
        let mut a = lock(&self.answers);
        let body = match call.path.as_str() {
            "/api/workspace" if call.method == Method::Post => {
                let switched = a.switched.clone();
                a.workspace.clone_from(&switched);
                switched
            }
            "/api/workspace" => a.workspace.clone(),
            "/api/repo/context" => a.context.clone(),
            "/api/sessions" => {
                Some(r#"{"ok":true,"data":{"sessions":[],"ingest":[],"archived":0}}"#.to_owned())
            }
            _ => None,
        };
        drop(a);
        reply(body.ok_or_else(|| EngineError::Failed("HTTP 500".into())));
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The real shell, on `area`.
fn shell(engine: Fake, size: Vec2, area: AreaId) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_nav(Nav::default().open(area));
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    // The loading spinner never stops asking for frames.
    h.run_steps(4);
    h
}

fn has<S>(h: &Harness<'_, S>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

/// Presses the button named `label` and gathers what the frames after it ask the platform for.
fn press(h: &mut Harness<'_, Shell>, label: &str) -> Vec<OutputCommand> {
    h.get_by_role_and_label(Role::Button, label).click();
    let mut commands = Vec::new();
    for _ in 0..4 {
        h.step();
        commands.extend(h.output().platform_output.commands.iter().cloned());
    }
    commands
}

#[test]
fn the_title_bar_chip_names_repo_branch_and_push_target_on_every_screen() {
    let engine = Fake::new(Some(workspace("lucidagentide")), Some(here()));
    let h = shell(engine.clone(), WIDE, AreaId::Chat);
    h.get_by_role_and_label(Role::Button, CHIP);
    assert_eq!(engine.asked("/api/repo/context"), 1);
    assert_eq!(engine.asked("/api/workspace"), 1, "the sidebar's bar");
}

#[test]
fn hovering_the_chip_lists_every_fact() {
    let engine = Fake::new(None, Some(elsewhere("site")));
    let mut h = shell(engine, WIDE, AreaId::Chat);
    h.get_by_label_contains("Repository and push target")
        .hover();
    h.run_steps(60);
    for line in [
        "site (worktree)",
        "/home/ada/projects/site",
        "Branch: fix/login",
        "Pushes to: GitHub mlcyclops/site (fix/login)",
        "https://github.com/mlcyclops/site",
        "Known from the files this session changed",
        "Session folder: /home/ada/projects/lucidagentide",
        "Also touched: lucidagentide",
    ] {
        assert!(has(&h, line), "{line}");
    }
}

#[test]
fn a_plain_folder_a_local_repo_and_a_failed_read_show_no_chip() {
    let local = context(
        &view(ROOT, "lucidagentide", "main", "abc1234", "false", "null"),
        "folder",
        "",
    );
    for answer in [Some(context("null", "folder", "")), Some(local), None] {
        let engine = Fake::new(Some(workspace("lucidagentide")), answer.clone());
        let h = shell(engine, WIDE, AreaId::RepoGit);
        assert!(!has(&h, "Repository and push target"), "{answer:?}");
        // The bar then names only the workspace.
        h.get_by_role_and_label(Role::Button, "Workspace: lucidagentide");
    }
}

#[test]
fn a_detached_head_shows_the_short_commit() {
    let engine = Fake::new(Some(workspace("lucidagentide")), Some(detached()));
    let mut h = shell(engine, WIDE, AreaId::RepoGit);
    h.get_by_role_and_label(
        Role::Button,
        "Workspace: lucidagentide, abc1234 \u{2192} GitHub mlcyclops/lucidagentide",
    );
    press(
        &mut h,
        "Repository and push target: lucidagentide, @abc1234, mlcyclops/lucidagentide",
    );
    h.get_by_label("detached at abc1234");
}

#[test]
fn the_details_card_names_the_repo_and_opens_or_copies() {
    let engine = Fake::new(None, Some(elsewhere("site")));
    let mut h = shell(engine, WIDE, AreaId::Chat);
    let chip = "Repository and push target: site, fix/login, mlcyclops/site";
    press(&mut h, chip);
    for text in [
        "worktree",
        "Main",
        "/home/ada/projects/site",
        "fix/login",
        "GitHub mlcyclops/site (fix/login)",
        "origin on GitHub",
        "Known from the files this session changed or ran commands in. Session folder: /home/ada/projects/lucidagentide.",
        "Also changed",
    ] {
        assert!(h.query_all_by_label(text).next().is_some(), "{text}");
    }
    let commands = press(&mut h, "Open mlcyclops/site");
    assert!(
        commands.iter().any(|c| matches!(
            c,
            OutputCommand::OpenUrl(u) if u.url == "https://github.com/mlcyclops/site"
        )),
        "{commands:?}"
    );
    assert!(!has(&h, "Copy folder path"), "opening closes the card");

    press(&mut h, chip);
    let commands = press(&mut h, "Copy folder path");
    assert!(
        commands.iter().any(|c| matches!(
            c,
            OutputCommand::CopyText(t) if t == "/home/ada/projects/site"
        )),
        "{commands:?}"
    );
    assert!(!has(&h, "Copy folder path"), "copying closes the card");

    press(&mut h, chip);
    h.get_by_label("Copy folder path");
    h.key_press(Key::Escape);
    h.run();
    assert!(!has(&h, "Copy folder path"), "Esc closes the card");
}

#[test]
fn a_narrow_title_bar_drops_the_push_target_first() {
    let engine = Fake::new(None, Some(elsewhere("a-repository-with-a-long-name")));
    let wide = shell(engine.clone(), WIDE, AreaId::Chat);
    wide.get_by_label(
        "Repository and push target: a-repository-with-a-long-name, fix/login, mlcyclops/a-repository-with-a-long-name",
    );
    let smaller = Vec2::new(1060.0, 600.0);
    let narrow = shell(engine.clone(), smaller, AreaId::Chat);
    let chip = narrow.get_by_label_contains("Repository and push target");
    assert_eq!(
        chip.accesskit_node().label().as_deref(),
        Some("Repository and push target: a-repository-with-a-long-name, fix/login")
    );
    assert!(chip.rect().width() <= smaller.x * 0.34);
    // At the smallest window the branch goes too; the repository never does.
    let smallest = shell(engine, NARROW, AreaId::Chat);
    smallest.get_by_label("Repository and push target: a-repository-with-a-long-name");
}

#[test]
fn the_chip_and_bar_follow_the_repo_the_agent_moved_to() {
    let engine = Fake::new(Some(workspace("lucidagentide")), Some(here()));
    let mut h = shell(engine.clone(), WIDE, AreaId::RepoGit);
    h.get_by_role_and_label(Role::Button, BAR);
    lock(&engine.answers).context = Some(elsewhere("site"));
    // One frame is a quarter of a second in this harness.
    h.run_steps(40);
    assert_eq!(engine.asked("/api/repo/context"), 1, "not yet due");
    h.run_steps(24);
    assert_eq!(engine.asked("/api/repo/context"), 2);
    h.get_by_role_and_label(
        Role::Button,
        "Repository and push target: site, fix/login, mlcyclops/site",
    );
    // The repo is not the workspace folder, so the bar names it.
    h.get_by_role_and_label(
        Role::Button,
        "Workspace: lucidagentide, site \u{b7} fix/login \u{2192} GitHub mlcyclops/site (fix/login)",
    );
}

#[test]
fn the_bar_loads_paints_the_cache_and_then_the_live_answer() {
    // Nothing cached and no answer yet.
    let h = shell(Fake::hanging(), WIDE, AreaId::RepoGit);
    h.get_by_label(LOADING);

    let cached = r#"{"current":"/home/ada/projects/old","name":"old","isGit":false,"recent":[]}"#;
    let with_cache = |engine: Fake| {
        let prefs = MemPrefs::default();
        prefs.set("lucid.workspace", cached).expect("set");
        let mut shell = Shell::new(Box::new(engine)).with_prefs(Box::new(prefs));
        shell.set_nav(Nav::default().open(AreaId::RepoGit));
        let mut h = Harness::builder()
            .with_size(WIDE)
            .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
        h.run_steps(4);
        h
    };
    let h = with_cache(Fake::hanging());
    h.get_by_role_and_label(Role::Button, "Workspace: old");
    assert!(!has(&h, LOADING));

    let h = with_cache(Fake::new(Some(workspace("lucidagentide")), None));
    h.get_by_role_and_label(Role::Button, "Workspace: lucidagentide");

    // A failed first load hides the bar, cache or not.
    let h = with_cache(Fake::new(None, None));
    assert!(!has(&h, "Workspace: "));
    assert!(!has(&h, LOADING));
}

#[test]
fn the_bar_opens_settings_on_the_workspace_card_and_a_switch_there_updates_it() {
    let engine = Fake::new(Some(workspace("lucidagentide")), Some(here()));
    lock(&engine.answers).switched = Some(workspace("site"));
    let mut h = shell(engine.clone(), WIDE, AreaId::RepoGit);
    press(&mut h, BAR);
    h.run();
    assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings));
    let card = h.get_by_role_and_label(Role::Button, "Workspace");
    assert!(card.is_focused(), "the Workspace card was jumped to");

    let field = h.get_by_role_and_label(Role::TextInput, "Folder path");
    field.focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Folder path")
        .type_text("/home/ada/projects/site");
    h.run();
    let asked = engine.asked("/api/repo/context");
    press(&mut h, "Open");
    // The toast keeps asking for frames.
    h.run_steps(8);
    // Both are read again at once, not 15 s later.
    assert!(engine.asked("/api/repo/context") > asked);
    h.key_press(Key::Escape);
    h.run_steps(4);
    h.get_by_label_contains("Workspace: site");
}

struct Panel {
    area: RepoGitArea,
    requests: Requests,
    engine: Fake,
    prefs: MemPrefs,
    palette: &'static Palette,
}

/// The title bar with the area's chip over the area, as the shell lays them out. Stills use this
/// so another area's change to the shell does not redraw them.
fn panel(engine: Fake, theme_id: &str, size: Vec2) -> Harness<'static, Panel> {
    let state = Panel {
        area: RepoGitArea::with_clock(0.0),
        requests: Requests::default(),
        engine,
        prefs: MemPrefs::default(),
        palette: theme::palette(theme_id).expect("theme"),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut Panel| {
            theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine).with_prefs(&s.prefs);
            egui::Panel::top("bar")
                .exact_size(40.0)
                .resizable(false)
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label(egui::RichText::new("LUCID").strong().size(16.0));
                        s.area.titlebar_chip_ui(ui, &ctx);
                    });
                });
            egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
        },
        state,
    );
    h.run_steps(4);
    h
}

const VARIANTS: [(&str, Vec2, &str); 4] = [
    ("lucid-dark", WIDE, "wide"),
    ("lucid-dark", NARROW, "narrow"),
    ("lucid-light", WIDE, "wide"),
    ("lucid-light", NARROW, "narrow"),
];

/// Writes the four stills of one state, each passing the layout audit.
fn stills(row: &str, engine: impl Fn() -> Fake, arrange: impl Fn(&mut Harness<'static, Panel>)) {
    let mut results = SnapshotResults::new();
    for (theme_id, size, tag) in VARIANTS {
        let mut h = panel(engine(), theme_id, size);
        arrange(&mut h);
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
        let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        results.extend(h.take_snapshot_results());
    }
}

fn populated() -> Fake {
    Fake::new(Some(workspace("lucidagentide")), Some(here()))
}

#[test]
fn stills_of_the_chip_and_bar() {
    stills("407", populated, |_| {});
}

#[test]
fn stills_of_the_tooltip() {
    let engine = || Fake::new(Some(workspace("lucidagentide")), Some(elsewhere("site")));
    stills("410", engine, |h| {
        h.get_by_label_contains("Repository and push target")
            .hover();
        h.run_steps(60);
    });
}

#[test]
fn stills_of_the_details_card() {
    let engine = || Fake::new(Some(workspace("lucidagentide")), Some(elsewhere("site")));
    stills("412", engine, |h| {
        h.get_by_label_contains("Repository and push target")
            .click();
        h.run_steps(8);
    });
}

#[test]
fn stills_of_a_detached_head() {
    let engine = || Fake::new(Some(workspace("lucidagentide")), Some(detached()));
    stills("353", engine, |_| {});
}

#[test]
fn stills_of_loading() {
    stills("368", Fake::hanging, |_| {});
}

#[test]
fn stills_of_a_long_name() {
    let engine = || {
        Fake::new(
            Some(workspace("lucidagentide")),
            Some(elsewhere("a-repository-with-a-long-name")),
        )
    };
    stills("411", engine, |_| {});
}

/// What the bar's press leaves on screen: Settings told to show the Workspace card.
#[test]
fn stills_of_the_jump_to_the_workspace_card() {
    struct Jumped {
        area: SettingsArea,
        requests: Requests,
        engine: Fake,
        palette: &'static Palette,
    }
    let mut results = SnapshotResults::new();
    for (theme_id, size, tag) in VARIANTS {
        let engine = populated();
        let palette = theme::palette(theme_id).expect("theme");
        let requests = Requests::default();
        let mut area = SettingsArea::default();
        area.on_event(
            &ShellEvent::SettingsTarget("workspace"),
            &AreaCtx::new(palette, &requests, &engine),
        );
        let state = Jumped {
            area,
            requests,
            engine,
            palette,
        };
        let mut h = Harness::builder().with_size(size).build_ui_state(
            |ui, s: &mut Jumped| {
                theme::apply(ui.ctx(), s.palette);
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
                egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
            },
            state,
        );
        h.run_steps(8);
        assert!(
            h.get_by_role_and_label(Role::Button, "Workspace")
                .is_focused()
        );
        let report = audit_harness(&h);
        assert!(report.is_clean(), "370 {theme_id} {tag}: {report:?}");
        let name = format!("WORKSPACE-370-after-{theme_id}-{tag}");
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        results.extend(h.take_snapshot_results());
    }
}

#[test]
fn the_bar_and_card_keep_one_line_labels_in_a_small_panel() {
    let engine = Fake::new(
        Some(workspace(&"a-very-long-workspace-name".repeat(4))),
        Some(here()),
    );
    let h = panel(engine, "lucid-dark", vec2(320.0, 400.0));
    let bar = h.get_by_label_contains("Workspace: ");
    assert!(bar.rect().height() < 60.0, "{:?}", bar.rect());
    assert!(bar.rect().right() <= 320.0, "{:?}", bar.rect());
}

#[test]
fn a_turn_end_reads_the_repo_again() {
    let engine = populated();
    let mut h = panel(engine.clone(), "lucid-dark", WIDE);
    assert_eq!(engine.asked("/api/repo/context"), 1);
    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    s.area.on_event(&ShellEvent::TurnEnded, &ctx);
    h.run_steps(2);
    assert_eq!(engine.asked("/api/repo/context"), 2);
}
