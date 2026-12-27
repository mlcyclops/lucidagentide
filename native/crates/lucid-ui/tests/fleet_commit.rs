// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The commit panel of Review changes (`git_ai_panel.ts`) against a fake engine answering the real route shapes
//! (`native/fixtures/lucid-ui/fleet/review/`): snapshot evidence and a box audit in Lucid Dark and
//! Lucid Light, wide and narrow, then the note, send, persistence and keyboard behavior.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Key, Vec2};
use egui_kittest::kittest::NodeT;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests, fleet,
};
use lucid_ui_kit::audit::{AuditReport, MIN_GAP, audit_boxes, collect_boxes};
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const STATUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_populated.json");
const BOARDS: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");
const REVIEW: &str = include_str!("../../../fixtures/lucid-ui/fleet/review/review_populated.json");
const PREFS: &str = r#"{"ok":true,"data":{"prefs":{}}}"#;

const STAGED: &str = r#"{"ok":true,"data":{"branch":"agent/tl-412","files":["src/auth/session.rs","docs/AUTH.md"],"filesMore":3,"hooks":["pre-commit","commit-msg"],"failure":null,"commitBlocked":null}}"#;
const EMPTY: &str = r#"{"ok":true,"data":{"branch":"main","files":[],"filesMore":0,"hooks":[],"failure":null,"commitBlocked":null}}"#;
const BLOCKED: &str = r#"{"ok":true,"data":{"branch":"main","files":["a.rs"],"filesMore":0,"hooks":[],"failure":null,"commitBlocked":"Commit is turned off here: your organization's policy requires agent commands to run isolated, and a commit runs this repository's hooks on this computer, outside that isolation. Nothing was committed. Commit from your own git tool, or ask your administrator."}}"#;
const FAILED_BEFORE: &str = r#"{"ok":true,"data":{"branch":"agent/tl-412","files":["src/auth/session.rs"],"filesMore":0,"hooks":["pre-commit"],"failure":{"hook":"pre-commit","output":"lint: src/auth/session.rs:14 unused variable\nlint failed","omittedLines":7,"message":"Refresh sessions before expiry","at":1},"commitBlocked":null}}"#;
const DRAFTED: &str = r#"{"ok":true,"data":{"message":"Refresh sessions before they expire","truncated":true,"cap":40000}}"#;
const COMMITTED: &str = r#"{"ok":true,"data":{"head":"1a2b3c4"}}"#;
const REJECTED: &str = r#"{"ok":true,"data":{"refused":"hook","text":"The pre-commit hook rejected the commit. Nothing was committed.","failure":{"hook":"pre-commit","output":"lint failed","omittedLines":0,"message":"wip","at":1}}}"#;

const CHANGES: &str = "Review and commit this agent's changes";
const BOX: &str = "Commit message";
const DRAFT: &str = "Draft with AI";
const NO_ANSWER: &str = "The engine did not answer. Try again in a moment.";

/// Answers from a route table (path without query, method) and records every call.
#[derive(Default)]
struct FakeEngine {
    routes: Mutex<HashMap<(&'static str, &'static str), &'static str>>,
    calls: Mutex<Vec<(Method, String, Option<String>)>>,
    /// Paths whose answers wait for [`FakeEngine::release`], to land out of order.
    hold: Mutex<Vec<&'static str>>,
    held: Mutex<Vec<(String, EngineReply)>>,
}

impl Engine for FakeEngine {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.split('?').next().unwrap_or_default().to_owned();
        let m = if call.method == Method::Get {
            "GET"
        } else {
            "POST"
        };
        let body = self
            .routes
            .lock()
            .expect("lock")
            .iter()
            .find(|((p, mm), _)| *p == path && *mm == m)
            .map(|(_, b)| (*b).to_owned());
        self.calls
            .lock()
            .expect("lock")
            .push((call.method, call.path, call.body));
        if self.hold.lock().expect("lock").iter().any(|p| *p == path) {
            self.held
                .lock()
                .expect("lock")
                .push((body.unwrap_or_default(), reply));
            return;
        }
        reply(body.ok_or(EngineError::Failed("offline".into())));
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl FakeEngine {
    /// Answers the `i`th held call now.
    fn release(&self, i: usize) {
        let (body, reply) = self.held.lock().expect("lock").remove(i);
        reply(Ok(body));
    }

    fn set(&self, path: &'static str, method: &'static str, body: &'static str) {
        self.routes
            .lock()
            .expect("lock")
            .insert((path, method), body);
    }

    fn posts(&self, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|(m, p, _)| *m == Method::Post && p == path)
            .filter_map(|(_, _, b)| b.clone())
            .collect()
    }
}

/// A fixed wall clock (epoch ms), so ages stay put.
fn clock() -> f64 {
    1_766_300_430_000.0
}

struct State {
    area: Box<dyn Area>,
    engine: Arc<FakeEngine>,
    palette: &'static Palette,
    applied: bool,
}

/// A harness with lane-1's review open and `status` answering the panel (`None`: no answer).
fn reviewing(theme_id: &str, size: Vec2, status: Option<&'static str>) -> Harness<'static, State> {
    let engine = Arc::new(FakeEngine::default());
    engine.set("/api/fleet/status", "GET", STATUS);
    engine.set("/api/fleet/boards", "GET", BOARDS);
    engine.set("/api/fleet/review", "GET", REVIEW);
    engine.set("/api/ui/prefs", "GET", PREFS);
    engine.set("/api/ui/prefs", "POST", PREFS);
    if let Some(status) = status {
        engine.set("/api/git-ai/status", "POST", status);
    }
    let state = State {
        area: fleet::area_at(clock),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
        applied: false,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(16)
        .build_ui_state(
            |ui, s: &mut State| {
                let requests = Requests::default();
                if !lucid_ui_kit::look::enabled(ui.ctx()) {
                    lucid_ui_kit::look::enable(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
                if !s.applied {
                    theme::apply(ui.ctx(), s.palette);
                    s.applied = true;
                }
                let ctx = AreaCtx::new(s.palette, &requests, s.engine.as_ref());
                egui::Frame::new()
                    .fill(s.palette.color("bg-1").unwrap_or_default())
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        s.area.ui(ui, &ctx);
                    });
            },
            state,
        );
    h.run();
    h.get_all_by_label(CHANGES).next().expect("a card").click();
    h.run();
    h
}

/// The panel open over lane-1's review.
fn opened(status: Option<&'static str>) -> Harness<'static, State> {
    let mut h = reviewing("lucid-dark", WIDE, status);
    press_opener(&mut h);
    h
}

/// The footer's button and the panel's share the label; the footer's is the only one while closed
/// and the first in the tree while open.
fn press_opener(h: &mut Harness<'_, State>) {
    h.get_all_by_label("Commit").next().expect("opener").click();
    h.run();
}

fn press_commit(h: &mut Harness<'_, State>) {
    h.get_all_by_label("Commit").last().expect("commit").click();
    h.run();
}

fn has(h: &Harness<'_, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn is_open(h: &Harness<'_, State>) -> bool {
    h.query_by_label(BOX).is_some()
}

fn disabled(h: &Harness<'_, State>, label: &str) -> bool {
    h.get_all_by_label(label)
        .last()
        .expect("button")
        .accesskit_node()
        .is_disabled()
}

fn message(h: &Harness<'_, State>) -> String {
    h.get_by_label(BOX).value().unwrap_or_default()
}

fn type_message(h: &mut Harness<'_, State>, text: &str) {
    h.get_by_label(BOX).click();
    h.run();
    h.get_by_label(BOX).type_text(text);
    h.run();
}

#[test]
fn commit_lists_the_staged_files_and_focuses_the_message() {
    let h = opened(Some(STAGED));
    for want in [
        "agent/tl-412",
        "5 staged files",
        "src/auth/session.rs",
        "docs/AUTH.md",
        "and 3 more",
        "Runs this repository's hooks: pre-commit, commit-msg.",
    ] {
        assert!(has(&h, want), "{want}");
    }
    assert!(h.get_by_label(BOX).is_focused());
    assert_eq!(
        h.state().engine.posts("/api/git-ai/status"),
        [r#"{"laneId":"lane-1"}"#]
    );
}

#[test]
fn commit_shows_loading_until_the_status_lands() {
    let mut h = reviewing("lucid-dark", WIDE, Some(STAGED));
    h.state()
        .engine
        .hold
        .lock()
        .expect("lock")
        .push("/api/git-ai/status");
    press_opener(&mut h);
    assert!(has(&h, "Reading the staged files"));
    h.state().engine.release(0);
    h.run();
    assert!(has(&h, "5 staged files"));
}

#[test]
fn commit_with_nothing_staged_disables_both_buttons() {
    let h = opened(Some(EMPTY));
    assert!(has(
        &h,
        "Nothing is staged. Stage the files to commit first."
    ));
    assert!(has(&h, "This repository has no commit hooks to run."));
    assert!(disabled(&h, DRAFT) && disabled(&h, "Commit"));
}

#[test]
fn commit_draft_fills_the_message_and_commits_nothing() {
    let mut h = opened(Some(STAGED));
    h.state().engine.set("/api/git-ai/draft", "POST", DRAFTED);
    h.get_by_label(DRAFT).click();
    h.run();
    assert_eq!(message(&h), "Refresh sessions before they expire");
    assert!(has(
        &h,
        "Drafted from the first 40,000 characters of the diff."
    ));
    assert!(h.get_by_label(BOX).is_focused());
    assert_eq!(
        h.state().engine.posts("/api/git-ai/commit"),
        Vec::<String>::new()
    );
}

#[test]
fn commit_while_busy_disables_the_buttons() {
    let mut h = opened(Some(STAGED));
    h.state()
        .engine
        .hold
        .lock()
        .expect("lock")
        .push("/api/git-ai/draft");
    h.get_by_label(DRAFT).click();
    h.run();
    assert!(has(&h, "Drafting from the staged diff"));
    assert!(disabled(&h, DRAFT) && disabled(&h, "Commit"));
}

/// Words typed while a draft or a commit is out stay in the box when its answer lands.
#[test]
fn commit_answers_keep_words_typed_since() {
    for (path, answer, button) in [
        ("/api/git-ai/draft", DRAFTED, DRAFT),
        ("/api/git-ai/commit", COMMITTED, "Commit"),
    ] {
        let mut h = opened(Some(STAGED));
        type_message(&mut h, "Tidy");
        h.state().engine.set(path, "POST", answer);
        h.state().engine.hold.lock().expect("lock").push(path);
        h.get_all_by_label(button).last().expect(button).click();
        h.run();
        h.get_by_label(BOX).focus();
        h.run();
        h.get_by_label(BOX).type_text(" auth");
        h.run();
        h.state().engine.release(0);
        h.run();
        assert_eq!(message(&h), "Tidy auth", "{button}");
    }
}

#[test]
fn commit_success_notes_the_sha_clears_the_box_and_rereads() {
    let mut h = opened(Some(STAGED));
    h.state()
        .engine
        .set("/api/git-ai/commit", "POST", COMMITTED);
    type_message(&mut h, "Tidy auth");
    h.state().engine.set("/api/git-ai/status", "POST", EMPTY);
    press_commit(&mut h);
    assert!(has(&h, "Committed 1a2b3c4."));
    assert!(has(&h, "Nothing is staged."));
    assert_eq!(message(&h), "");
    assert_eq!(
        h.state().engine.posts("/api/git-ai/commit"),
        [r#"{"laneId":"lane-1","message":"Tidy auth"}"#]
    );
    assert_eq!(h.state().engine.posts("/api/git-ai/status").len(), 2);
}

#[test]
fn commit_hook_rejection_shows_the_hook_output() {
    let mut h = opened(Some(STAGED));
    h.state().engine.set("/api/git-ai/commit", "POST", REJECTED);
    type_message(&mut h, "wip");
    h.state()
        .engine
        .set("/api/git-ai/status", "POST", FAILED_BEFORE);
    press_commit(&mut h);
    assert!(has(
        &h,
        "The pre-commit hook rejected the commit. Nothing was committed."
    ));
    assert!(has(&h, "pre-commit hook output"));
    assert!(has(&h, "[7 earlier lines not shown]"));
    assert_eq!(message(&h), "wip", "the typed message stays");
}

#[test]
fn commit_reopened_shows_the_last_failure_and_refills_the_message() {
    let mut h = opened(Some(FAILED_BEFORE));
    press_opener(&mut h);
    assert!(!is_open(&h), "a second press closes");
    press_opener(&mut h);
    assert!(has(&h, "lint failed"));
    assert_eq!(message(&h), "Refresh sessions before expiry");
}

#[test]
fn commit_policy_off_says_why_and_still_drafts() {
    let h = opened(Some(BLOCKED));
    assert!(has(&h, "Commit is turned off here"));
    assert!(disabled(&h, "Commit"));
    assert!(!disabled(&h, DRAFT));
}

#[test]
fn commit_no_answer_and_engine_reasons() {
    let mut h = opened(None);
    assert!(has(&h, NO_ANSWER));
    h.state().engine.set(
        "/api/git-ai/draft",
        "POST",
        r#"{"ok":false,"error":"git could not read the staged changes."}"#,
    );
    h.get_by_label(DRAFT).click();
    h.run();
    assert!(has(&h, "git could not read the staged changes."));
    type_message(&mut h, "wip");
    press_commit(&mut h);
    assert!(has(&h, NO_ANSWER));
    assert_eq!(message(&h), "wip");
}

#[test]
fn commit_esc_closes_only_the_panel_and_hands_focus_back() {
    let mut h = opened(Some(STAGED));
    type_message(&mut h, "c");
    h.key_press(Key::Escape);
    h.run();
    assert!(!is_open(&h));
    assert!(has(&h, "Review changes"), "the dialog stays");
    assert!(h.get_by_label("Commit").is_focused());
}

#[test]
fn commit_click_outside_closes_only_the_panel() {
    let mut h = opened(Some(STAGED));
    h.get_by_label("Notes").click();
    h.run();
    assert!(!is_open(&h));
    assert!(has(&h, "Review changes"));
}

#[test]
fn commit_keys_typed_in_the_panel_are_not_review_shortcuts() {
    let mut h = reviewing("lucid-dark", WIDE, Some(STAGED));
    // A selection the review's own C and Escape would act on.
    h.get_all_by_label("Add a note on this line")
        .next()
        .expect("plus")
        .click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    press_opener(&mut h);
    h.get_by_label(DRAFT).focus();
    h.run();
    h.key_press(Key::C);
    h.run();
    assert!(h.query_by_label("Note for the agent").is_none());
    h.key_press(Key::Escape);
    h.run();
    assert!(!is_open(&h));
    h.key_press(Key::C);
    h.run();
    h.get_by_label("Note for the agent");
}

/// The box audit over the panel's card alone.
fn audit_panel(h: &Harness<'_, State>) -> AuditReport {
    let card = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("fleet-commit")))
        .expect("the panel");
    let boxes = collect_boxes(h);
    assert!(
        card.contains_rect(h.get_by_label(BOX).rect()),
        "the card holds the message box"
    );
    let keep: Vec<bool> = boxes.iter().map(|b| card.contains_rect(b.rect)).collect();
    let mut at = Vec::with_capacity(boxes.len());
    let mut n = 0;
    for k in &keep {
        at.push(n);
        n += usize::from(*k);
    }
    let kept: Vec<_> = boxes
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(b, _)| {
            let mut b = b.clone();
            b.parent = b.parent.filter(|p| keep[*p]).map(|p| at[p]);
            b
        })
        .collect();
    audit_boxes(&kept, MIN_GAP)
}

fn evidence(row: &str, theme_id: &str, tag: &str, status: Option<&'static str>) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
    let mut h = reviewing(theme_id, size, status);
    press_opener(&mut h);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_panel(&h);
    assert!(report.is_clean(), "{name}: {report}");
}

macro_rules! stills {
    ($($name:ident: $row:literal, $theme:literal, $tag:literal, $status:expr;)*) => {$(
        #[test]
        fn $name() {
            evidence($row, $theme, $tag, $status);
        }
    )*};
}

stills! {
    commit_staged_lucid_dark_wide: "241", "lucid-dark", "wide", Some(STAGED);
    commit_staged_lucid_dark_narrow: "241", "lucid-dark", "narrow", Some(STAGED);
    commit_staged_lucid_light_wide: "241", "lucid-light", "wide", Some(STAGED);
    commit_staged_lucid_light_narrow: "241", "lucid-light", "narrow", Some(STAGED);
    commit_empty_lucid_dark_wide: "242", "lucid-dark", "wide", Some(EMPTY);
    commit_empty_lucid_dark_narrow: "242", "lucid-dark", "narrow", Some(EMPTY);
    commit_empty_lucid_light_wide: "242", "lucid-light", "wide", Some(EMPTY);
    commit_empty_lucid_light_narrow: "242", "lucid-light", "narrow", Some(EMPTY);
    commit_blocked_lucid_dark_wide: "245", "lucid-dark", "wide", Some(BLOCKED);
    commit_blocked_lucid_dark_narrow: "245", "lucid-dark", "narrow", Some(BLOCKED);
    commit_blocked_lucid_light_wide: "245", "lucid-light", "wide", Some(BLOCKED);
    commit_blocked_lucid_light_narrow: "245", "lucid-light", "narrow", Some(BLOCKED);
    commit_error_lucid_dark_wide: "251", "lucid-dark", "wide", None;
    commit_error_lucid_dark_narrow: "251", "lucid-dark", "narrow", None;
    commit_error_lucid_light_wide: "251", "lucid-light", "wide", None;
    commit_error_lucid_light_narrow: "251", "lucid-light", "narrow", None;
    commit_hook_lucid_dark_wide: "269", "lucid-dark", "wide", Some(FAILED_BEFORE);
    commit_hook_lucid_dark_narrow: "269", "lucid-dark", "narrow", Some(FAILED_BEFORE);
    commit_hook_lucid_light_wide: "269", "lucid-light", "wide", Some(FAILED_BEFORE);
    commit_hook_lucid_light_narrow: "269", "lucid-light", "narrow", Some(FAILED_BEFORE);
}
