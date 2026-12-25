// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The workspace setup offer (WORKSPACE-392..406), driven through the whole window against a fake
//! engine: a folder is opened from Settings, then the dialog and the result toast.

mod lockdown_off;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::accesskit::Role;
use egui::{Id, Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineError, EngineReply};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, collect_boxes};

/// The size of the Electron pictures.
const WIDE: Vec2 = Vec2::new(1440.0, 944.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const SCAN: &str = "Scan and set up .agents";
const SET_UP: &str = "Set up .agents framework";
const CODE: &str = r#""isEmpty":false,"hasCode":true,"stack":["node","react","next"]"#;
const EMPTY: &str = r#""isEmpty":true,"hasCode":false,"stack":[]"#;
const DOCS: &str = r#""isEmpty":false,"hasCode":false,"stack":[]"#;
const CREATED: &str = r#"{"ok":true,"data":{"ok":true,"created":["AGENTS.md",".agents/README.md",".agents/CONTEXT.md",".agents/PROGRESS.md",".agents/DECISIONS.md",".agents/skills/SOURCES.md"],"skipped":[]}}"#;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
struct World {
    /// The folder flags of the profile.
    folder: &'static str,
    framework: bool,
    asked: bool,
    init: &'static str,
    calls: Vec<(String, String)>,
    /// The folder `/api/workspace` says the engine is in.
    current: &'static str,
    /// Keep profile replies in `held` instead of answering.
    hold_profile: bool,
    held: Vec<Held>,
}

struct Held(EngineReply, String);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

#[derive(Debug, Clone)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn new(folder: &'static str) -> Self {
        Self(Arc::new(Mutex::new(World {
            folder,
            framework: false,
            asked: false,
            init: CREATED,
            calls: Vec::new(),
            current: "/work/app",
            hold_profile: false,
            held: Vec::new(),
        })))
    }

    fn sent(&self, path: &str) -> Vec<String> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, body)| body.clone())
            .collect()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let mut w = lock(&self.0);
        let body = call.body.clone().unwrap_or_default();
        w.calls.push((call.path.clone(), body));
        let answer = match call.path.as_str() {
            "/api/workspace" => Some(format!(
                r#"{{"ok":true,"data":{{"current":"{}","name":"app","isGit":false,"recent":[]}}}}"#,
                w.current
            )),
            "/api/workspace/setup-profile" => Some(format!(
                r#"{{"ok":true,"data":{{"path":"/work/app","isGit":false,{},"hasAgentsFramework":{},"fileCount":3,"asked":{}}}}}"#,
                w.folder, w.framework, w.asked
            )),
            "/api/workspace/agents-init" => {
                w.asked = true;
                Some(w.init.to_owned())
            }
            "/api/workspace/setup-dismiss" => {
                w.asked = true;
                Some(r#"{"ok":true,"data":{"asked":true}}"#.to_owned())
            }
            _ => None,
        };
        if w.hold_profile && call.path == "/api/workspace/setup-profile" {
            if let Some(body) = answer {
                w.held.push(Held(reply, body));
            }
            return;
        }
        drop(w);
        reply(answer.ok_or_else(|| EngineError::Failed("HTTP 500".into())));
    }

    fn is_running(&self) -> bool {
        true
    }
}

type Window = Harness<'static, Shell>;

fn window_at(fake: &Fake, theme: &str, size: Vec2) -> Window {
    let mut shell = Shell::new(Box::new(fake.clone()));
    shell.set_theme(theme);
    shell.set_nav(Nav::default().open(AreaId::Settings));
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(8);
    h
}

fn window(fake: &Fake) -> Window {
    window_at(fake, "lucid-dark", WIDE)
}

fn click(h: &mut Window, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(8);
}

/// Opens a folder the way a user does, from the Workspace card.
fn open_folder(h: &mut Window) {
    if h.query_by_role_and_label(Role::TextInput, "Folder path")
        .is_none()
    {
        click(h, "Workspace & profile");
        click(h, "Workspace");
    }
    h.get_by_role_and_label(Role::TextInput, "Folder path")
        .focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Folder path")
        .type_text("/work/app");
    h.run_steps(2);
    h.get_by_label("Open").scroll_to_me();
    h.run_steps(8);
    click(h, "Open");
}

fn has(h: &Window, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn offered(h: &Window) -> bool {
    h.state().prompt() == Some(AreaId::RepoGit)
}

#[test]
fn a_code_project_is_scanned_and_reported() {
    let fake = Fake::new(CODE);
    let mut h = window(&fake);
    assert!(!offered(&h), "no folder was opened yet");
    open_folder(&mut h);
    assert!(has(&h, "Existing project detected"));
    assert!(has(&h, "(detected: node, react, next)"));
    click(&mut h, SCAN);
    assert_eq!(
        fake.sent("/api/workspace/agents-init"),
        [r#"{"purpose":"app","scan":true}"#]
    );
    assert!(has(&h, "Workspace initialized"));
    assert!(has(&h, "AGENTS.md and .agents/ created (6 files)."));
    assert!(!offered(&h));
}

#[test]
fn an_empty_folder_asks_what_it_is_for_first() {
    let fake = Fake::new(EMPTY);
    let mut h = window(&fake);
    open_folder(&mut h);
    assert!(has(&h, "Set up this new workspace"));
    let top = |h: &Window, label: &str| h.get_by_label(label).rect().top();
    assert!(top(&h, "Build a new application") < top(&h, "Analyze documents"));
    click(&mut h, "Research or data analysis");
    assert!(has(&h, "Set up the .agents framework?"));
    assert_eq!(
        fake.sent("/api/workspace/agents-init"),
        Vec::<String>::new()
    );
    click(&mut h, SET_UP);
    assert_eq!(
        fake.sent("/api/workspace/agents-init"),
        [r#"{"purpose":"analysis","scan":false}"#]
    );
}

#[test]
fn a_document_folder_lists_documents_first() {
    let fake = Fake::new(DOCS);
    let mut h = window(&fake);
    open_folder(&mut h);
    assert!(has(&h, "Set up this workspace"));
    let top = |label: &str| h.get_by_label(label).rect().top();
    assert!(top("Analyze documents") < top("Build a new application"));
}

#[test]
fn a_dismissed_offer_is_recorded_and_not_repeated() {
    for way in ["Skip", "Not now", "Esc"] {
        let fake = Fake::new(if way == "Not now" { CODE } else { EMPTY });
        let mut h = window(&fake);
        open_folder(&mut h);
        assert!(offered(&h), "{way}");
        if way == "Esc" {
            h.key_press(Key::Escape);
            h.run_steps(8);
        } else {
            click(&mut h, way);
        }
        assert!(!offered(&h), "{way}");
        assert_eq!(fake.sent("/api/workspace/setup-dismiss").len(), 1, "{way}");
        // The card only reports a switch when the engine names another folder.
        lock(&fake.0).current = "/work/other";
        open_folder(&mut h);
        assert_eq!(fake.sent("/api/workspace/setup-profile").len(), 2, "{way}");
        assert!(!offered(&h), "{way}");
    }
}

#[test]
fn a_folder_with_the_framework_is_left_alone() {
    let fake = Fake::new(CODE);
    lock(&fake.0).framework = true;
    let mut h = window(&fake);
    open_folder(&mut h);
    assert_eq!(fake.sent("/api/workspace/setup-profile").len(), 1);
    assert!(!offered(&h));
}

#[test]
fn an_agent_with_a_purpose_is_not_asked_again() {
    let fake = Fake::new(EMPTY);
    let mut h = window(&fake);
    let doc = r#"{"v":1,"agents":[{"id":"/work/app","path":"/work/app","name":null,"theme":null,"hue":0,"saved":true,"purpose":"docs"}],"hidden":[],"manual":false,"main":null}"#;
    h.ctx
        .data_mut(|d| d.insert_persisted(Id::unique("lucid.agents.v1"), doc.to_owned()));
    open_folder(&mut h);
    assert!(has(&h, "Set up the .agents framework?"));
    click(&mut h, SET_UP);
    assert_eq!(
        fake.sent("/api/workspace/agents-init"),
        [r#"{"purpose":"docs","scan":false}"#]
    );
}

#[test]
fn a_failed_setup_says_why() {
    let fake = Fake::new(CODE);
    lock(&fake.0).init = r#"{"ok":false,"data":{"ok":false,"created":[],"skipped":[],"error":"AGENTS.md: permission denied"},"error":"AGENTS.md: permission denied"}"#;
    let mut h = window(&fake);
    open_folder(&mut h);
    click(&mut h, SCAN);
    assert!(has(&h, "Workspace setup failed"));
    assert!(has(&h, "AGENTS.md: permission denied"));
}

/// A real pointer click: an accessibility click would reach through a modal.
fn point_and_click(h: &mut Window, label: &str) {
    let at = h.get_by_label(label).rect().center();
    h.hover_at(at);
    h.run_steps(2);
    h.drag_at(at);
    h.run_steps(2);
    h.drop_at(at);
    h.run_steps(8);
}

/// Folder switches sent to the engine.
fn switches(fake: &Fake) -> usize {
    fake.sent("/api/workspace")
        .iter()
        .filter(|body| !body.is_empty())
        .count()
}

#[test]
fn nothing_behind_the_offer_is_usable() {
    let fake = Fake::new(CODE);
    let mut h = window(&fake);
    open_folder(&mut h);
    assert_eq!(switches(&fake), 1);
    point_and_click(&mut h, "Open");
    assert_eq!(switches(&fake), 1);
    assert!(offered(&h));
}

#[test]
fn an_answer_for_a_folder_the_engine_left_is_dropped() {
    for answer in [SCAN, "Not now"] {
        let fake = Fake::new(CODE);
        let mut h = window(&fake);
        open_folder(&mut h);
        lock(&fake.0).current = "/work/clone";
        click(&mut h, answer);
        assert!(!offered(&h), "{answer}");
        assert_eq!(
            fake.sent("/api/workspace/agents-init"),
            Vec::<String>::new(),
            "{answer}"
        );
        assert_eq!(
            fake.sent("/api/workspace/setup-dismiss"),
            Vec::<String>::new(),
            "{answer}"
        );
    }
}

#[test]
fn escape_that_closes_a_popup_keeps_the_offer() {
    let fake = Fake::new(CODE);
    lock(&fake.0).hold_profile = true;
    let mut h = window(&fake);
    open_folder(&mut h);
    // The path field's right-click menu is a popup of the window like any other.
    h.run_steps(60);
    h.get_by_role_and_label(Role::TextInput, "Folder path")
        .click_secondary();
    h.run_steps(8);
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
    let held = std::mem::take(&mut lock(&fake.0).held);
    for Held(reply, body) in held {
        reply(Ok(body));
    }
    h.run_steps(8);
    assert!(offered(&h));
    h.key_press(Key::Escape);
    h.run_steps(8);
    assert!(offered(&h));
    assert_eq!(
        fake.sent("/api/workspace/setup-dismiss"),
        Vec::<String>::new()
    );
}

#[test]
fn the_offer_is_a_named_dialog() {
    let mut h = window(&Fake::new(CODE));
    open_folder(&mut h);
    h.get_by_role_and_label(Role::Dialog, "Existing project detected");
}

#[test]
fn a_new_application_is_set_up_without_a_scan() {
    let fake = Fake::new(EMPTY);
    let mut h = window(&fake);
    open_folder(&mut h);
    click(&mut h, "Build a new application");
    click(&mut h, SET_UP);
    assert_eq!(
        fake.sent("/api/workspace/agents-init"),
        [r#"{"purpose":"app","scan":false}"#]
    );
}

#[test]
fn a_late_profile_of_an_earlier_open_is_ignored() {
    let fake = Fake::new(EMPTY);
    lock(&fake.0).hold_profile = true;
    let mut h = window(&fake);
    open_folder(&mut h);
    lock(&fake.0).folder = CODE;
    lock(&fake.0).current = "/work/other";
    open_folder(&mut h);
    let mut held = std::mem::take(&mut lock(&fake.0).held);
    assert_eq!(switches(&fake), 2, "{:?}", fake.sent("/api/workspace"));
    assert_eq!(held.len(), 2);
    held.reverse();
    for Held(reply, body) in held {
        reply(Ok(body));
        h.run_steps(8);
    }
    assert!(has(&h, "Existing project detected"));
    assert!(!has(&h, "Set up this new workspace"));
}

/// Four stills of one state; the dialog's own boxes pass the layout audit.
fn stills(
    name: &str,
    folder: &'static str,
    boxes_in_dialog: &[&str],
    arrange: impl Fn(&mut Window),
) {
    let mut results = SnapshotResults::new();
    for (theme, size, tag) in [
        ("lucid-dark", WIDE, "wide"),
        ("lucid-dark", NARROW, "narrow"),
        ("lucid-light", WIDE, "wide"),
        ("lucid-light", NARROW, "narrow"),
    ] {
        // Opened wide: at the narrow size the card's Open button is under the inspector.
        let mut h = window_at(&Fake::new(folder), theme, WIDE);
        open_folder(&mut h);
        h.set_size(size);
        h.run_steps(8);
        arrange(&mut h);
        let mut boxes = collect_boxes(&h);
        boxes.retain(|b| boxes_in_dialog.iter().any(|l| b.name.contains(l)));
        if !boxes_in_dialog.is_empty() {
            assert!(
                boxes.len() >= boxes_in_dialog.len(),
                "{name} {theme} {tag}: {boxes:?}"
            );
        }
        let report = audit_boxes(&boxes, MIN_GAP);
        assert!(
            report.violations.is_empty(),
            "{name} {theme} {tag}: {report:?}"
        );
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(
            format!("WORKSPACE-{name}-after-{theme}-{tag}"),
            &SnapshotOptions::new().output_path(out),
        );
        results.extend(h.take_snapshot_results());
    }
}

#[test]
fn stills_of_the_existing_project() {
    stills(
        "393",
        CODE,
        &["\"Not now\"", "\"Scan and set up .agents\""],
        |_| {},
    );
}

#[test]
fn stills_of_the_purpose_choice() {
    stills(
        "394",
        EMPTY,
        &[
            "Build a new application",
            "Analyze documents",
            "Research or data analysis",
            "Something else",
            "\"Skip\"",
        ],
        |_| {},
    );
}

#[test]
fn stills_of_the_framework_step() {
    stills(
        "399",
        EMPTY,
        &["\"Not now\"", "\"Set up .agents framework\""],
        |h| click(h, "Something else"),
    );
}

#[test]
fn stills_of_the_initialized_toast() {
    stills("402", CODE, &["Dismiss notification"], |h| click(h, SCAN));
}
