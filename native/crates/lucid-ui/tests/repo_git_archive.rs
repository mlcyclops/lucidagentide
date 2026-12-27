// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Archive, restore, delete and the two groups under the chats (`desktop/renderer/app.ts`
//! `archiveOne`, `restoreOne`, `confirmDeleteSession`, `confirmClearIngest`, `archivedGroup`),
//! driven through the sessions screen and the toast stack against a fake engine
//! (WORKSPACE-510..567).

use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::repo_git::RepoGitArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Requests, ShellEvent,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::ToastStack;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const NOW: f64 = 1_791_468_000_000.0;
const INGEST: &str = "Knowledge Graph Ingest (2)";
const LOGIN: &str = "Session: Fix the flaky login test";
const DOCS: &str = "Session: Write the release notes";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn row(id: &str, title: &str, extra: &str) -> String {
    let at = NOW - 7_200_000.0;
    format!(
        r#"{{"id":"{id}","title":"{title}","model":"anthropic/claude-opus-5-5","updatedAt":{at},"turns":4{extra}}}"#
    )
}

/// What the fake engine holds.
#[derive(Debug)]
struct World {
    chats: Vec<String>,
    ingest: usize,
    archived: usize,
    /// `data` of `/api/session/busy`.
    busy: &'static str,
    /// `data` of the action routes.
    action: &'static str,
    /// The archived route fails.
    archive_list_fails: bool,
    /// Keep archived replies instead of answering.
    hold_archived: bool,
    held: Vec<Held>,
    calls: Vec<(String, String)>,
}

struct Held(EngineReply);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

impl Default for World {
    fn default() -> Self {
        Self {
            chats: vec![
                row("a", "Fix the flaky login test", ""),
                row("b", "Write the release notes", ""),
            ],
            ingest: 2,
            archived: 1,
            busy: r#"{"sessionId":"a"}"#,
            action: r#"{"ok":true,"cleared":2}"#,
            archive_list_fails: false,
            hold_archived: false,
            held: Vec::new(),
            calls: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn with(change: impl FnOnce(&mut World)) -> Self {
        let fake = Self::default();
        change(&mut lock(&fake.0));
        fake
    }

    /// The bodies sent to `path`.
    fn sent(&self, path: &str) -> Vec<String> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| b.clone())
            .collect()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        let mut w = lock(&self.0);
        w.calls.push((path.clone(), call.body.unwrap_or_default()));
        let data = match path.as_str() {
            "/api/sessions" => {
                let ingest: Vec<String> = (1..=w.ingest)
                    .map(|i| row(&format!("i{i}"), &format!("Extract DURABLE facts {i}"), ""))
                    .collect();
                Some(format!(
                    r#"{{"sessions":[{}],"ingest":[{}],"archived":{}}}"#,
                    w.chats.join(","),
                    ingest.join(","),
                    w.archived
                ))
            }
            "/api/sessions/archived" => {
                if w.hold_archived {
                    w.held.push(Held(reply));
                    return;
                }
                let rows: Vec<String> = (1..=w.archived)
                    .map(|i| {
                        row(
                            &format!("z{i}"),
                            &format!("Old spike {i}"),
                            r#","archived":true"#,
                        )
                    })
                    .collect();
                (!w.archive_list_fails).then(|| format!(r#"{{"sessions":[{}]}}"#, rows.join(",")))
            }
            "/api/session/busy" => Some(w.busy.to_owned()),
            "/api/session/archive"
            | "/api/session/restore"
            | "/api/session/delete"
            | "/api/sessions/ingest/clear" => Some(w.action.to_owned()),
            _ => None,
        };
        drop(w);
        reply(
            data.map(|d| format!(r#"{{"ok":true,"data":{d}}}"#))
                .ok_or_else(|| EngineError::Failed("HTTP 500".into())),
        );
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    area: RepoGitArea,
    requests: Requests,
    toasts: ToastStack,
    events: Vec<ShellEvent>,
    engine: Fake,
    palette: &'static Palette,
}

fn harness_at(engine: Fake, theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let state = State {
        area: RepoGitArea::with_clock(NOW),
        requests: Requests::default(),
        toasts: ToastStack::default(),
        events: Vec::new(),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .build_ui_state(
            |ui, s: &mut State| {
                theme::apply(ui.ctx(), s.palette);
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
                s.area.background(&ctx);
                egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
                s.events.extend(s.requests.take_events());
                for t in s.requests.take_toasts() {
                    s.toasts.push(t);
                }
                s.toasts.show(ui.ctx(), s.palette);
            },
            state,
        );
    h.run_steps(4);
    h
}

fn harness(engine: Fake) -> Harness<'static, State> {
    harness_at(engine, "lucid-dark", WIDE)
}

fn has(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(6);
}

/// Hovers the row, then presses one of the buttons that shows.
fn row_action(h: &mut Harness<'static, State>, row: &str, action: &str) {
    h.get_by_label(row).hover();
    h.run_steps(3);
    click(h, action);
}

#[test]
fn row_buttons_show_on_hover_and_a_live_row_offers_no_archive() {
    let engine = Fake::with(|w| {
        w.chats = vec![row(
            "a",
            "Fix the flaky login test",
            r#","live":{"where":"main","busy":true}"#,
        )];
    });
    let mut h = harness(engine);
    assert!(!has(&h, "Delete session"));
    h.get_by_label(LOGIN).hover();
    h.run_steps(3);
    assert!(has(&h, "Delete session"));
    assert!(!has(&h, "Archive session"));
}

#[test]
fn the_keyboard_reaches_the_row_buttons() {
    let mut h = harness(Fake::default());
    h.get_by_label(DOCS).focus();
    h.run_steps(3);
    h.get_by_label("Delete session").focus();
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert!(has(&h, "Delete session?"));
}

#[test]
fn archiving_offers_undo_which_restores() {
    let mut h = harness(Fake::default());
    row_action(&mut h, DOCS, "Archive session");
    assert_eq!(
        h.state().engine.sent("/api/session/archive"),
        [r#"{"id":"b"}"#]
    );
    assert!(has(&h, "Session archived"));
    assert_eq!(h.state().engine.sent("/api/session/restore").len(), 0);
    // Pressing Archive does not open the row.
    assert_eq!(h.state().engine.sent("/api/fleet/status").len(), 0);
    let lists = h.state().engine.sent("/api/sessions").len();
    click(&mut h, "Undo");
    assert_eq!(
        h.state().engine.sent("/api/session/restore"),
        [r#"{"id":"b"}"#]
    );
    assert!(h.state().engine.sent("/api/sessions").len() > lists);
}

#[test]
fn a_refused_archive_says_why() {
    let engine = Fake::with(|w| {
        w.action = r#"{"ok":false,"error":"This session is open in Main or an agent."}"#;
    });
    let mut h = harness(engine);
    row_action(&mut h, DOCS, "Archive session");
    assert!(has(&h, "Couldn't archive"));
    assert!(has(&h, "This session is open in Main or an agent."));
    assert!(!has(&h, "Session archived"));
}

#[test]
fn the_archived_group_loads_on_expand_restores_and_rereads_the_count() {
    let engine = Fake::with(|w| w.hold_archived = true);
    let mut h = harness(engine);
    assert_eq!(h.state().engine.sent("/api/sessions/archived").len(), 0);
    click(&mut h, "Archived (1)");
    assert!(has(&h, "Loading archived sessions"));
    let held = std::mem::take(&mut lock(&h.state().engine.0).held);
    lock(&h.state().engine.0).hold_archived = false;
    let archived = format!(
        r#"{{"ok":true,"data":{{"sessions":[{}]}}}}"#,
        row("z1", "Old spike 1", r#","archived":true"#)
    );
    for reply in held {
        (reply.0)(Ok(archived.clone()));
    }
    h.run_steps(3);
    assert!(has(&h, "archived \u{b7} opening it restores it"));
    // The restore leaves nothing archived: the open group reads its rows again.
    lock(&h.state().engine.0).archived = 0;
    row_action(&mut h, "Session: Old spike 1", "Restore session");
    assert_eq!(
        h.state().engine.sent("/api/session/restore"),
        [r#"{"id":"z1"}"#]
    );
    assert!(has(&h, "Nothing archived yet."));
    assert!(has(&h, "Archived (0)"));
}

#[test]
fn a_failed_archived_load_says_so_and_reopening_retries() {
    let engine = Fake::with(|w| w.archive_list_fails = true);
    let mut h = harness(engine);
    click(&mut h, "Archived (1)");
    assert!(has(&h, "Couldn't load archived sessions"));
    lock(&h.state().engine.0).archive_list_fails = false;
    click(&mut h, "Archived (1)");
    click(&mut h, "Archived (1)");
    assert!(has(&h, "Session: Old spike 1"));
}

#[test]
fn a_refused_restore_says_why() {
    let engine = Fake::with(|w| w.action = r#"{"ok":false,"error":"name taken"}"#);
    let mut h = harness(engine);
    click(&mut h, "Archived (1)");
    row_action(&mut h, "Session: Old spike 1", "Restore session");
    assert!(has(&h, "Couldn't restore") && has(&h, "name taken"));
}

#[test]
fn an_empty_workspace_still_shows_what_is_archived() {
    let engine = Fake::with(|w| {
        w.chats.clear();
        w.ingest = 0;
    });
    let h = harness(engine);
    assert!(has(&h, "No sessions yet") && has(&h, "Archived (1)"));
    let engine = Fake::with(|w| {
        w.chats.clear();
        w.ingest = 0;
        w.archived = 0;
    });
    assert!(!has(&harness(engine), "Archived ("));
}

#[test]
fn delete_asks_first_and_cancel_keeps_the_session() {
    let mut h = harness(Fake::default());
    row_action(&mut h, DOCS, "Delete session");
    assert!(has(&h, "Delete session?"));
    assert!(has(
        &h,
        "\"Write the release notes\" will be removed from history."
    ));
    click(&mut h, "Cancel");
    assert_eq!(h.state().engine.sent("/api/session/delete").len(), 0);
}

#[test]
fn deleting_another_session_keeps_the_conversation() {
    let mut h = harness(Fake::default());
    row_action(&mut h, DOCS, "Delete session");
    click(&mut h, "Delete");
    assert_eq!(
        h.state().engine.sent("/api/session/delete"),
        [r#"{"id":"b"}"#]
    );
    assert!(has(&h, "Session deleted"));
    assert!(!h.state().events.contains(&ShellEvent::SessionReset));
}

#[test]
fn deleting_the_open_session_resets_the_conversation() {
    let mut h = harness(Fake::default());
    row_action(&mut h, LOGIN, "Delete session");
    click(&mut h, "Delete");
    assert_eq!(h.state().events, [ShellEvent::SessionReset]);
}

#[test]
fn delete_is_refused_while_a_turn_runs() {
    let engine = Fake::with(|w| w.busy = r#"{"sessionId":"a","busy":"a turn is running"}"#);
    let mut h = harness(engine);
    row_action(&mut h, DOCS, "Delete session");
    assert!(has(&h, "Finish the current turn first"));
    assert!(!has(&h, "Delete session?"));
}

#[test]
fn a_refused_delete_says_why_and_resets_nothing() {
    let engine = Fake::with(|w| {
        w.action = r#"{"ok":false,"error":"session belongs to another workspace"}"#;
    });
    let mut h = harness(engine);
    row_action(&mut h, LOGIN, "Delete session");
    click(&mut h, "Delete");
    assert!(has(&h, "Couldn't delete") && has(&h, "session belongs to another workspace"));
    assert_eq!(h.state().events.len(), 0);
}

#[test]
fn the_ingest_group_is_folded_until_asked() {
    let mut h = harness(Fake::default());
    assert!(!has(&h, "Extract DURABLE facts"));
    click(&mut h, INGEST);
    assert!(has(&h, "Session: Extract DURABLE facts 1"));
    click(&mut h, INGEST);
    assert!(!has(&h, "Extract DURABLE facts"));
}

#[test]
fn clearing_ingest_asks_then_reports() {
    let mut h = harness(Fake::default());
    click(&mut h, "Clear ingest sessions");
    assert!(has(&h, "Clear ingest sessions?"));
    click(&mut h, "Cancel");
    assert_eq!(h.state().engine.sent("/api/sessions/ingest/clear").len(), 0);
    click(&mut h, "Clear ingest sessions");
    click(&mut h, "Clear");
    assert_eq!(h.state().engine.sent("/api/sessions/ingest/clear").len(), 1);
    assert!(has(&h, "Cleared 2 ingest sessions"));

    let mut h = harness(Fake::with(|w| w.action = r#"{"ok":true,"cleared":0}"#));
    click(&mut h, "Clear ingest sessions");
    click(&mut h, "Clear");
    assert!(has(&h, "Nothing to clear"));

    let mut h = harness(Fake::with(|w| w.action = r#"{"ok":false,"cleared":0}"#));
    click(&mut h, "Clear ingest sessions");
    click(&mut h, "Clear");
    assert!(has(&h, "Couldn't clear"));
}

/// Takes the pointer off the screen, so no row stays hovered.
fn away(h: &mut Harness<'static, State>) {
    h.remove_cursor();
    h.run_steps(3);
}

fn stills(row: &str, engine: impl Fn() -> Fake, arrange: impl Fn(&mut Harness<'static, State>)) {
    let variants = [
        ("lucid-dark", WIDE, "wide"),
        ("lucid-dark", NARROW, "narrow"),
        ("lucid-light", WIDE, "wide"),
        ("lucid-light", NARROW, "narrow"),
    ];
    let mut results = SnapshotResults::new();
    for (theme_id, size, tag) in variants {
        let mut h = harness_at(engine(), theme_id, size);
        arrange(&mut h);
        let report = audit_harness(&h);
        // A toast floats over the screen on purpose; its own buttons still have to clear
        // each other, and the screen's boxes too.
        let under_toast = |message: &str| {
            let floating = ["Dismiss notification", "Undo", "Delete", "Cancel", "Clear"]
                .iter()
                .filter(|b| message.contains(&format!("button \"{b}\"")))
                .count();
            floating == 1
        };
        // A row's buttons sit on its card, as `.sess-del` does.
        let on_its_row = |message: &str| {
            message.contains("button \"Session: ")
                && ["Archive", "Restore", "Delete"]
                    .iter()
                    .any(|b| message.contains(&format!("button \"{b} session\"")))
        };
        assert!(
            report
                .violations
                .iter()
                .all(|v| under_toast(&v.message) || on_its_row(&v.message)),
            "{theme_id} {tag}: {report:?}"
        );
        let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        results.extend(h.take_snapshot_results());
    }
}

#[test]
fn stills_of_the_groups() {
    stills("510", Fake::default, |h| {
        click(h, INGEST);
        click(h, "Archived (1)");
        away(h);
    });
}

#[test]
fn stills_of_the_archive_toast() {
    stills("538", Fake::default, |h| {
        row_action(h, DOCS, "Archive session");
        away(h);
    });
}

#[test]
fn stills_of_the_row_buttons() {
    stills("536", Fake::default, |h| {
        h.get_by_label(DOCS).hover();
        h.run_steps(3);
    });
}

#[test]
fn stills_of_the_delete_question() {
    stills("563", Fake::default, |h| {
        row_action(h, DOCS, "Delete session");
        away(h);
    });
}

#[test]
fn stills_of_the_clear_question() {
    stills("514", Fake::default, |h| {
        click(h, "Clear ingest sessions");
        away(h);
    });
}
