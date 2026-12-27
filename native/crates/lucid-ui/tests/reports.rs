// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engineering Reports in the shell, driven by clicks and keys over a fake engine with the reply
//! shapes of `desktop/dev.ts` (`/api/brief`, `/api/report*`, `/api/personal`).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{
    DialogTicket, Engine, EngineCall, EngineError, EngineReply, FileDialog, FileDialogResult,
    FileDialogs,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1440.0, 900.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const REPOS: &str = r#"{"ok":true,"data":{"ghAuth":true,"repos":[
{"path":"C:\\work\\shop","name":"shop","remoteUrl":"https://bot:hunter2@github.com/acme/shop.git","isGit":true,"isGitHub":true,"lastActive":100},
{"path":"/home/dev/atlas","name":"atlas","remoteUrl":"","isGit":true,"isGitHub":false,"lastActive":200}]}}"#;
const MORE_REPOS: &str = r#"{"ok":true,"data":{"ghAuth":true,"repos":[
{"path":"C:\\work\\shop","name":"shop","remoteUrl":"","isGit":true,"isGitHub":true,"lastActive":100},
{"path":"/home/dev/newone","name":"newone","remoteUrl":"","isGit":true,"isGitHub":false,"lastActive":1}]}}"#;
const LIST: &str = r#"{"ok":true,"data":[
{"kind":"brief","id":"1","title":"Engineering Update","role":"security","updatedAt":1796000000000,"rel":"1-security.md"},
{"kind":"aar","id":"2","title":"Make the auth tests pass","role":"","updatedAt":1795000000000,"rel":".omp/loops/2.md"}]}"#;
const ONE: &str = r#"{"ok":true,"data":[{"kind":"brief","id":"1","title":"Engineering Update","role":"security","updatedAt":1796000000000,"rel":"1-security.md"}]}"#;
const NONE: &str = r#"{"ok":true,"data":[]}"#;
const SETTINGS: &str = r#"{"ok":true,"data":{"role":"security"}}"#;
const BRIEF: &str = r##"{"ok":true,"data":{"brief":"# Engineering Update\n\n## Shipped\n\nThe parser is fixed.\n","counts":{"risks":2,"commits":14,"PRs merged":3},"role":"security","savedRel":"9-security.md"}}"##;
const REPORT: &str = r##"{"ok":true,"data":{"kind":"brief","rel":"1-security.md","markdown":"# Engineering Update\n\n**\u2705 Condition met** after 2 turns\n\n## What changed\n\nThe parser accepts empty input.\n\n```\nLines added     \u2588\u2588\u2588\u2588\u2588\u2588  +120\nLines removed   \u2588\u2588  -40\n```\n"}}"##;
const REPORT_PATH: &str = "/api/report?kind=brief&rel=1-security.md";

type Reply = Result<String, EngineError>;

#[derive(Debug, Default, Clone)]
struct Fake {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<HashMap<String, VecDeque<String>>>>,
}

impl Fake {
    /// The next answers to `path`, in order; the last one stays.
    fn on(self, path: &str, body: &str) -> Self {
        self.replies
            .lock()
            .expect("replies")
            .entry(path.to_owned())
            .or_default()
            .push_back(body.to_owned());
        self
    }

    fn standard() -> Self {
        Self::default()
            .on("/api/report/repos", REPOS)
            .on("/api/reports", LIST)
            .on("/api/settings", SETTINGS)
    }

    fn paths(&self) -> Vec<String> {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .map(|c| c.path.clone())
            .collect()
    }

    fn body(&self, path: &str) -> serde_json::Value {
        let calls = self.calls.lock().expect("calls");
        let call = calls
            .iter()
            .rfind(|c| c.path == path)
            .unwrap_or_else(|| panic!("{path} was not called"));
        serde_json::from_str(call.body.as_deref().expect("a body")).expect("json")
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let answer: Reply = {
            let mut replies = self.replies.lock().expect("replies");
            match replies.get_mut(&call.path) {
                Some(q) if q.len() > 1 => Ok(q.pop_front().unwrap_or_default()),
                Some(q) => q.front().cloned().ok_or(EngineError::NotStarted),
                None => Err(EngineError::NotStarted),
            }
        };
        self.calls.lock().expect("calls").push(call);
        reply(answer);
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[derive(Debug, Default, Clone)]
struct Saves {
    asked: Arc<Mutex<Vec<(String, String)>>>,
    done: Vec<DialogTicket>,
}

impl FileDialogs for Saves {
    fn open(&mut self, ticket: DialogTicket, dialog: FileDialog) {
        if let FileDialog::SaveText {
            default_name, text, ..
        } = dialog
        {
            self.asked.lock().expect("asked").push((default_name, text));
        }
        self.done.push(ticket);
    }

    fn poll(&mut self) -> Vec<(DialogTicket, FileDialogResult)> {
        self.done
            .drain(..)
            .map(|t| (t, FileDialogResult::Picked("out".into())))
            .collect()
    }
}

fn shell(engine: &Fake, saves: &Saves, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone())).with_dialogs(Box::new(saves.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    settle(&mut h);
    h
}

fn settle(h: &mut Harness<'_, Shell>) {
    for _ in 0..6 {
        h.step();
    }
}

fn press(h: &mut Harness<'_, Shell>, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    settle(h);
}

/// The first of several controls of one name: the first row's.
fn first(h: &mut Harness<'_, Shell>, name: &str) {
    h.get_all_by_role_and_label(Role::Button, name)
        .next()
        .unwrap_or_else(|| panic!("no {name}"))
        .click();
    settle(h);
}

fn open(engine: &Fake, saves: &Saves) -> Harness<'static, Shell> {
    let mut h = shell(engine, saves, "lucid-dark", WIDE);
    press(&mut h, "Engineering Reports");
    h
}

fn says(h: &Harness<'_, Shell>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

#[test]
fn the_panel_asks_only_when_opened_and_shows_what_the_engine_has() {
    let engine = Fake::standard();
    let mut h = shell(&engine, &Saves::default(), "lucid-dark", WIDE);
    assert!(
        !engine.paths().iter().any(|p| p.starts_with("/api/report")),
        "nothing is asked while the panel is closed"
    );
    press(&mut h, "Engineering Reports");
    for text in [
        "shop",
        "atlas",
        "local only (no remote)",
        "2 saved",
        "Make the auth tests pass",
        "Brief \u{b7} security",
        "AAR",
        "POA&M (CSV)",
    ] {
        assert!(says(&h, text), "{text}");
    }
    assert!(says(&h, "https://github.com/acme/shop.git"));
    assert!(!says(&h, "hunter2"), "the remote is shown as host and path");
    // A second press closes it.
    h.get_all_by_role_and_label(Role::Button, "Engineering Reports")
        .next()
        .expect("the rail button")
        .click();
    settle(&mut h);
    assert!(!says(&h, "2 saved"));
}

#[test]
fn a_failed_load_is_neither_empty_nor_zero() {
    let engine = Fake::default();
    let h = open(&engine, &Saves::default());
    assert!(says(&h, "Could not load the repositories."));
    assert!(says(&h, "Could not load the reports."));
    assert!(!says(&h, "No git repositories found"));
    assert!(!says(&h, "No reports yet"));
    assert!(!says(&h, "0 saved"));
}

#[test]
fn an_answered_empty_list_says_so() {
    let engine = Fake::default()
        .on(
            "/api/report/repos",
            r#"{"ok":true,"data":{"repos":[],"ghAuth":false}}"#,
        )
        .on("/api/reports", NONE);
    let h = open(&engine, &Saves::default());
    assert!(says(&h, "No git repositories found. Add one below."));
    assert!(says(&h, "No reports yet"));
}

#[test]
fn generate_sends_the_ticked_repositories_and_shows_the_brief() {
    let engine = Fake::standard().on("/api/brief", BRIEF);
    let mut h = open(&engine, &Saves::default());
    h.get_by_role_and_label(Role::CheckBox, "PRs of shop")
        .click();
    settle(&mut h);
    press(&mut h, "Generate report");
    let body = engine.body("/api/brief");
    assert_eq!(
        body,
        serde_json::json!({
            "role": "security", "save": true, "sinceDays": 7,
            "repos": [{ "path": "C:\\work\\shop", "fetch": true, "prs": true }],
        })
    );
    assert!(says(&h, "14 commits \u{b7} 3 PRs merged \u{b7} 2 risks"));
    assert!(says(&h, "The parser is fixed."));
    assert!(says(&h, "1 repo selected"), "the picker folds away");
    assert!(
        engine
            .paths()
            .iter()
            .filter(|p| *p == "/api/reports")
            .count()
            >= 2
    );
}

#[test]
fn a_reopened_panel_ticks_the_workspace_of_that_time() {
    // Workspace A (shop) first, then workspace B (atlas) after a switch.
    let switched = r#"{"ok":true,"data":{"ghAuth":true,"repos":[
{"path":"/home/dev/atlas","name":"atlas","remoteUrl":"","isGit":true,"isGitHub":false,"lastActive":200},
{"path":"C:\\work\\shop","name":"shop","remoteUrl":"","isGit":true,"isGitHub":true,"lastActive":100}]}}"#;
    let engine = Fake::default()
        .on("/api/report/repos", REPOS)
        .on("/api/report/repos", switched)
        .on("/api/reports", LIST)
        .on("/api/settings", SETTINGS)
        .on("/api/brief", BRIEF);
    let mut h = open(&engine, &Saves::default());
    h.get_by_role_and_label(Role::CheckBox, "PRs of shop")
        .click();
    settle(&mut h);
    press(&mut h, "Engineering Reports");
    press(&mut h, "Engineering Reports");
    press(&mut h, "Generate report");
    assert_eq!(
        engine.body("/api/brief")["repos"],
        serde_json::json!([{ "path": "/home/dev/atlas", "fetch": true, "prs": false }])
    );
}

#[test]
fn a_refused_brief_says_so_and_can_be_asked_again() {
    let engine = Fake::standard().on("/api/brief", r#"{"ok":false,"error":"nope"}"#);
    let mut h = open(&engine, &Saves::default());
    press(&mut h, "Generate report");
    assert!(says(&h, "Could not generate"));
    assert!(
        h.query_by_role_and_label(Role::Button, "Generate report")
            .is_some()
    );
}

#[test]
fn adding_a_repository_ticks_it_and_a_refusal_keeps_the_list() {
    let refused = r#"{"ok":false,"data":{"repos":[],"ghAuth":true,"error":"clone of https://u:hunter2@host.test/x.git failed"}}"#;
    let engine = Fake::standard()
        .on("/api/report/repos/add", refused)
        .on("/api/report/repos/add", MORE_REPOS);
    let mut h = open(&engine, &Saves::default());
    let field = |h: &mut Harness<'_, Shell>, text: &str| {
        let f = h.get_by_role_and_label(Role::TextInput, "Add a repo");
        f.focus();
        f.type_text(text);
        settle(h);
    };
    field(&mut h, "https://u:hunter2@host.test/x.git");
    press(&mut h, "Add");
    assert_eq!(
        engine.body("/api/report/repos/add"),
        serde_json::json!({ "url": "https://u:hunter2@host.test/x.git" })
    );
    assert!(says(&h, "Could not add repo"));
    assert!(says(&h, "https://host.test/x.git"));
    assert!(!says(&h, "clone of https://u:hunter2"));
    assert!(says(&h, "shop"), "the list is kept");
    press(&mut h, "Add");
    assert!(says(&h, "Repo added"));
    let new = h.get_by_role_and_label(Role::CheckBox, "newone");
    assert_eq!(
        new.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

#[test]
fn the_row_actions_report_what_the_engine_did() {
    let engine = Fake::standard()
        .on(
            "/api/report/archive",
            r#"{"ok":true,"data":{"archived":false}}"#,
        )
        .on(
            "/api/report/archive",
            r#"{"ok":true,"data":{"archived":true}}"#,
        )
        .on("/api/reports?archived=1", ONE)
        .on(
            "/api/report/restore",
            r#"{"ok":true,"data":{"restored":true}}"#,
        )
        .on(
            "/api/report/delete",
            r#"{"ok":false,"data":{"deleted":false}}"#,
        );
    let mut h = open(&engine, &Saves::default());
    first(&mut h, "Archive (soft-delete)");
    assert!(says(&h, "Not archived"));
    first(&mut h, "Archive (soft-delete)");
    assert!(says(&h, "Moved to the archive."));
    assert_eq!(
        engine.body("/api/report/archive"),
        serde_json::json!({ "kind": "brief", "rel": "1-security.md" })
    );
    h.get_by_role_and_label(Role::RadioButton, "Archived")
        .click();
    settle(&mut h);
    assert!(says(&h, "1 archived"));
    press(&mut h, "Restore to active");
    assert!(says(&h, "Back in the active list."));
    press(&mut h, "Delete permanently");
    assert!(says(
        &h,
        "Only archived reports can be permanently deleted."
    ));
}

#[test]
fn a_report_opens_in_the_viewer_copies_downloads_and_closes_with_esc() {
    let engine = Fake::standard().on(REPORT_PATH, REPORT);
    let saves = Saves::default();
    let mut h = open(&engine, &saves);
    press(&mut h, "Engineering Update");
    for text in [
        "Condition met",
        "What changed",
        "The parser accepts empty input.",
        "Lines added: +120",
        "Lines removed: -40",
        "1-security.md",
    ] {
        assert!(says(&h, text), "{text}");
    }
    press(&mut h, "Copy");
    assert!(says(&h, "Report markdown is on your clipboard."));
    press(&mut h, ".md");
    {
        let asked = saves.asked.lock().expect("asked");
        assert_eq!(asked[0].0, "engineering-update.md");
        assert!(asked[0].1.starts_with("# Engineering Update"));
    }
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!says(&h, "What changed"), "the viewer closed");
    assert!(says(&h, "2 saved"), "the panel stayed");
}

#[test]
fn a_report_that_cannot_be_read_does_not_open() {
    let engine = Fake::standard().on(REPORT_PATH, r#"{"ok":false,"error":"report not found"}"#);
    let mut h = open(&engine, &Saves::default());
    press(&mut h, "Engineering Update");
    assert!(says(&h, "Could not open"));
    assert!(h.query_by_label("Close").is_none());
    first(&mut h, "Copy markdown");
    assert!(says(&h, "Could not read"));
}

#[test]
fn a_push_to_the_graph_asks_which_one_and_tells_how_it_went() {
    let status = |enabled, unlocked, cui| {
        format!(
            r#"{{"ok":true,"data":{{"enabled":{enabled},"unlocked":{unlocked},"cuiUnlocked":{cui}}}}}"#
        )
    };
    let engine = Fake::standard()
        .on("/api/personal", &status(false, false, false))
        .on("/api/personal", &status(true, false, false))
        .on("/api/personal", &status(true, true, false))
        .on(
            "/api/report/to-kg",
            r#"{"ok":false,"error":"compartment is locked"}"#,
        )
        .on("/api/report/to-kg", r#"{"ok":true,"data":{"ok":true}}"#);
    let mut h = open(&engine, &Saves::default());
    first(&mut h, "Push to the knowledge graph");
    assert!(says(&h, "Personalization is off"));
    first(&mut h, "Push to the knowledge graph");
    assert!(says(&h, "Knowledge graph locked"));
    first(&mut h, "Push to the knowledge graph");
    assert!(says(&h, "Push to which graph?"));
    press(&mut h, "Personal graph");
    assert_eq!(
        engine.body("/api/report/to-kg"),
        serde_json::json!({ "kind": "brief", "rel": "1-security.md", "scope": "personal", "archived": false })
    );
    assert!(says(&h, "compartment is locked"));
    first(&mut h, "Push to the knowledge graph");
    press(&mut h, "Work graph");
    assert!(says(&h, "Saved to your Work graph as a report node."));
}

#[test]
fn the_security_exports_save_what_the_engine_built() {
    let engine = Fake::standard().on(
        "/api/brief/poam",
        r#"{"ok":true,"data":{"csv":"a,b\n","rows":2,"filename":"shop-poam.csv"}}"#,
    );
    let saves = Saves::default();
    let mut h = open(&engine, &saves);
    press(&mut h, "POA&M (CSV)");
    assert_eq!(
        *saves.asked.lock().expect("asked"),
        [("shop-poam.csv".to_owned(), "a,b\n".to_owned())]
    );
    assert!(says(&h, "2 control-mapped items."));
    press(&mut h, "STIG (.ckl)");
    assert!(says(&h, "The checklist generator returned nothing."));
}

#[test]
fn the_rollup_is_opened_and_a_failure_says_so() {
    let engine = Fake::standard()
        .on("/api/eval/rollup", r#"{"ok":false}"#)
        .on(
            "/api/eval/rollup",
            r#"{"ok":true,"data":{"rel":"1-security.md"}}"#,
        )
        .on(REPORT_PATH, REPORT);
    let mut h = open(&engine, &Saves::default());
    press(&mut h, "Model-Evaluation rollup");
    assert!(says(&h, "Couldn't build the rollup"));
    press(&mut h, "Model-Evaluation rollup");
    assert!(says(&h, "What changed"));
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "with or without the viewer"
)]
fn picture(name: &str, theme: &str, size: Vec2, viewer: bool) -> SnapshotResults {
    let engine = Fake::standard().on(REPORT_PATH, REPORT);
    let mut h = shell(&engine, &Saves::default(), theme, size);
    press(&mut h, "Engineering Reports");
    if viewer {
        press(&mut h, "Engineering Update");
    }
    h.remove_cursor();
    h.run();
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(
        format!("REPORTS-{name}"),
        &SnapshotOptions::new().output_path(out),
    );
    h.take_snapshot_results()
}

#[test]
fn pictures_of_the_panel_and_the_viewer() {
    let mut results = SnapshotResults::new();
    for theme in ["lucid-dark", "lucid-light"] {
        for (w, size) in [("wide", WIDE), ("narrow", NARROW)] {
            results.extend(picture(&format!("panel-{theme}-{w}"), theme, size, false));
            results.extend(picture(&format!("viewer-{theme}-{w}"), theme, size, true));
        }
    }
}
