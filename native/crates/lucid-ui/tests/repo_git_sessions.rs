// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The session list (`desktop/renderer/app.ts` `renderSessions`) drawn through the UI against a
//! fake engine.

mod double_press;

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Toggled;
use egui::{Vec2, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::repo_git::RepoGitArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Requests, ShellEvent,
    UiPrefs,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const NOW: f64 = 1_791_468_000_000.0;
const EMPTY_TEXT: &str =
    "No sessions yet - send a prompt to start one. They persist here across runs.";
const ERROR_TEXT: &str = "Couldn't load history - the GUI server looks out of date. Relaunch it (launcher, then G), or restart bun run desktop:web.";
const CONFIG: &str = r#"{"ok":true,"data":[{"id":"model","options":[{"value":"anthropic/claude-opus-5-5","name":"Claude Opus 5.5 · Gov"}]}]}"#;

fn row(id: &str, title: &str, age_s: f64, turns: u32, extra: &str) -> String {
    let at = NOW - age_s * 1000.0;
    format!(
        r#"{{"id":"{id}","title":"{title}","model":"anthropic/claude-opus-5-5","updatedAt":{at},"turns":{turns},"kind":"chat"{extra}}}"#
    )
}

fn list(rows: &[String]) -> String {
    format!(
        r#"{{"ok":true,"data":{{"sessions":[{}],"ingest":[],"archived":0}}}}"#,
        rows.join(",")
    )
}

fn full_list() -> String {
    let spoke = |name: &str, status: &str| {
        format!(r#","live":{{"where":"spoke","laneId":"l","name":"{name}","status":"{status}"}}"#)
    };
    list(&[
        row(
            "a",
            "Fix the flaky login test",
            20.0,
            1,
            r#","live":{"where":"main","busy":true}"#,
        ),
        row(
            "b",
            "Review the release notes",
            300.0,
            4,
            &spoke("Docs", "needs-approval"),
        ),
        row("c", "Port the sidebar", 7200.0, 12, &spoke("UI", "working")),
        row(
            "d",
            "Audit dependencies",
            90_000.0,
            0,
            r#","spoke":"Scout""#,
        ),
    ])
}

/// Answers `/api/sessions` with the next scripted list (the last repeats); `None` fails.
#[derive(Debug, Clone, Default)]
struct Fake {
    lists: Arc<Mutex<Vec<Option<String>>>>,
    main: Arc<Mutex<Option<&'static str>>>,
    calls: Arc<Mutex<Vec<String>>>,
    hang: bool,
    starting: bool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Fake {
    fn answering(lists: impl IntoIterator<Item = Option<String>>) -> Self {
        let fake = Self::default();
        lock(&fake.lists).extend(lists);
        fake
    }

    fn list_calls(&self) -> Vec<String> {
        lock(&self.calls)
            .iter()
            .filter(|p| p.starts_with("/api/sessions"))
            .cloned()
            .collect()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        lock(&self.calls).push(call.path.clone());
        if self.hang {
            // Never answers: the reply is dropped.
            return;
        }
        let body = match call.path.as_str() {
            "/api/config" => Some(CONFIG.to_owned()),
            // The workspace bar above the list; `repo_git_repo_chip.rs` covers it.
            "/api/workspace" | "/api/repo/context" => None,
            "/api/session/busy" => {
                let id = lock(&self.main).map_or("null".to_owned(), |id| format!("\"{id}\""));
                Some(format!(
                    r#"{{"ok":true,"data":{{"busy":null,"sessionId":{id}}}}}"#
                ))
            }
            _ => {
                let mut lists = lock(&self.lists);
                if lists.len() > 1 {
                    lists.remove(0)
                } else {
                    lists.first().cloned().flatten()
                }
            }
        };
        reply(body.ok_or_else(|| EngineError::Failed("HTTP 500".into())));
    }

    fn is_running(&self) -> bool {
        !self.starting
    }
}

struct State {
    area: RepoGitArea,
    requests: Requests,
    engine: Fake,
    prefs: Rc<MemPrefs>,
    palette: &'static Palette,
}

fn harness_full(
    engine: Fake,
    prefs: Rc<MemPrefs>,
    theme_id: &str,
    size: Vec2,
) -> Harness<'static, State> {
    let waits = engine.hang || engine.starting;
    let state = State {
        area: RepoGitArea::with_clock(NOW),
        requests: Requests::default(),
        engine,
        prefs,
        palette: theme::palette(theme_id).expect("theme"),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine).with_prefs(s.prefs.as_ref());
            // The shell draws an area in its central panel.
            egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
        },
        state,
    );
    if waits {
        // The workspace bar's loading spinner never stops asking for frames.
        h.run_steps(4);
    } else {
        h.run();
    }
    h
}

fn harness(engine: Fake) -> Harness<'static, State> {
    harness_full(engine, Rc::default(), "lucid-dark", WIDE)
}

fn raise(h: &mut Harness<'static, State>, event: &ShellEvent) {
    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine).with_prefs(s.prefs.as_ref());
    s.area.on_event(event, &ctx);
    h.run();
}

fn has(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn highlighted(h: &Harness<'static, State>, title: &str) -> bool {
    h.get_by_label(&format!("Session: {title}"))
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

#[test]
fn populated_rows_show_title_model_turns_time_and_live_state() {
    let h = harness(Fake::answering([Some(full_list())]));
    for text in [
        "Fix the flaky login test",
        "Claude Opus 5.5 \u{b7} 1 turn \u{b7} just now",
        "4 turns \u{b7} 5m ago",
        "12 turns \u{b7} 2h ago",
        "0 turns \u{b7} 1d ago",
        "working in Main",
        "agent \"Docs\" \u{b7} needs your approval",
        "agent \"UI\" \u{b7} working",
        "agent \"Scout\"",
    ] {
        assert!(has(&h, text), "{text}");
    }
    assert_eq!(h.state().engine.list_calls(), ["/api/sessions"]);
}

#[test]
fn the_newest_row_is_highlighted_until_main_holds_another() {
    let h = harness(Fake::answering([Some(full_list())]));
    assert!(highlighted(&h, "Fix the flaky login test"));
    let engine = Fake::answering([Some(full_list())]);
    *lock(&engine.main) = Some("c");
    let h = harness(engine);
    assert!(highlighted(&h, "Port the sidebar"));
    assert!(!highlighted(&h, "Fix the flaky login test"));
}

#[test]
fn hovering_a_row_shows_model_turns_time_and_live_state() {
    let mut h = harness(Fake::answering([Some(full_list())]));
    h.get_by_label("Session: Port the sidebar").hover();
    h.run_steps(60);
    assert!(has(
        &h,
        "Claude Opus 5.5 \u{b7} 12 turns \u{b7} 2h ago \u{b7} agent \"UI\" \u{b7} working"
    ));
}

#[test]
fn loading_shows_five_placeholders() {
    let engine = Fake {
        hang: true,
        ..Fake::default()
    };
    let h = harness(engine);
    for i in 1..=5 {
        h.get_by_label(&format!("Loading session {i}"));
    }
}

#[test]
fn a_starting_engine_keeps_the_skeleton_and_is_not_called() {
    let engine = Fake {
        starting: true,
        ..Fake::default()
    };
    let h = harness(engine);
    h.get_by_label("Loading session 1");
    assert_eq!(h.state().engine.list_calls(), Vec::<String>::new());
    assert!(!has(&h, ERROR_TEXT));
}

#[test]
fn an_empty_workspace_says_so() {
    let h = harness(Fake::answering([Some(list(&[]))]));
    h.get_by_label(EMPTY_TEXT);
}

#[test]
fn a_failed_first_load_shows_the_error() {
    let h = harness(Fake::answering([None]));
    h.get_by_label(ERROR_TEXT);
}

#[test]
fn the_cache_paints_first_and_survives_a_failed_refresh() {
    let prefs = Rc::new(MemPrefs::default());
    let _first = harness_full(
        Fake::answering([Some(full_list())]),
        Rc::clone(&prefs),
        "lucid-dark",
        WIDE,
    );
    assert!(prefs.get("lucid.sessions").is_some(), "cached");
    let h = harness_full(Fake::answering([None]), prefs, "lucid-dark", WIDE);
    assert!(has(&h, "Fix the flaky login test"));
    assert!(!has(&h, ERROR_TEXT));
}

#[test]
fn the_list_reloads_after_fifteen_seconds_a_turn_and_a_workspace_switch() {
    let next = list(&[row("z", "A newer chat", 1.0, 1, "")]);
    let engine = Fake::answering([Some(full_list()), Some(next)]);
    let mut h = harness(engine);
    assert_eq!(h.state().engine.list_calls().len(), 1);
    // One frame is a quarter of a second in this harness.
    h.run_steps(40);
    assert_eq!(h.state().engine.list_calls().len(), 1, "not yet due");
    h.run_steps(24);
    assert_eq!(h.state().engine.list_calls().len(), 2);
    assert!(has(&h, "A newer chat"));
    raise(&mut h, &ShellEvent::TurnEnded);
    assert_eq!(h.state().engine.list_calls().len(), 3);
    raise(&mut h, &ShellEvent::WorkspaceOpened("/tmp/other".into()));
    assert_eq!(h.state().engine.list_calls().len(), 4);
}

#[test]
fn the_agents_preference_asks_for_spoke_sessions() {
    let prefs = Rc::new(MemPrefs::default());
    prefs.set("lucid.sessions.spokes", "1").expect("set");
    let h = harness_full(
        Fake::answering([Some(full_list())]),
        prefs,
        "lucid-dark",
        WIDE,
    );
    assert_eq!(h.state().engine.list_calls(), ["/api/sessions?spokes=1"]);
}

const VARIANTS: [(&str, Vec2, &str); 4] = [
    ("lucid-dark", WIDE, "wide"),
    ("lucid-dark", NARROW, "narrow"),
    ("lucid-light", WIDE, "wide"),
    ("lucid-light", NARROW, "narrow"),
];

/// Writes the four stills of one state of the screen, each passing the layout audit.
fn stills(row: &str, engine: impl Fn() -> Fake, arrange: impl Fn(&mut Harness<'static, State>)) {
    let mut results = SnapshotResults::new();
    for (theme_id, size, tag) in VARIANTS {
        let mut h = harness_full(engine(), Rc::default(), theme_id, size);
        arrange(&mut h);
        let report = audit_harness(&h);
        // A row's buttons sit on its card, as `.sess-del` does.
        assert!(
            report.violations.iter().all(|v| {
                v.message.contains("button \"Session: ")
                    && v.message.contains("button \"Delete session\"")
            }),
            "{theme_id} {tag}: {report:?}"
        );
        let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        results.extend(h.take_snapshot_results());
    }
}

fn populated() -> Fake {
    let engine = Fake::answering([Some(full_list())]);
    *lock(&engine.main) = Some("a");
    engine
}

#[test]
fn stills_of_the_list() {
    stills("492", populated, |_| {});
}

#[test]
fn stills_of_the_tooltip() {
    stills("495", populated, |h| {
        h.get_by_label("Session: Port the sidebar").hover();
        h.run_steps(60);
    });
}

#[test]
fn stills_of_loading() {
    let engine = || Fake {
        hang: true,
        ..Fake::default()
    };
    stills("501", engine, |_| {});
}

#[test]
fn stills_of_empty() {
    stills("503", || Fake::answering([Some(list(&[]))]), |_| {});
}

#[test]
fn stills_of_the_error() {
    stills("504", || Fake::answering([None]), |_| {});
}

#[test]
fn narrow_rows_stay_one_line_each() {
    let long = "A very long session title that cannot possibly fit in a narrow column ".repeat(3);
    let h = harness_full(
        Fake::answering([Some(list(&[row("a", &long, 1.0, 1, "")]))]),
        Rc::default(),
        "lucid-dark",
        vec2(320.0, 400.0),
    );
    let rect = h.get_by_label(&format!("Session: {long}")).rect();
    assert!(rect.height() < 60.0, "{rect:?}");
}

/// A session that is archived leaves the list, and the next one's button moves under the pointer.
#[test]
fn a_second_press_archives_no_second_session() {
    for mouse in [true, false] {
        let rows = [
            row("s1", "first", 60.0, 2, ""),
            row("s2", "second", 120.0, 2, ""),
            row("s3", "third", 180.0, 2, ""),
        ];
        let engine = Fake::answering([Some(list(&rows))]);
        let mut h = harness(engine.clone());
        h.query_all_by_label_contains("Session: ")
            .next()
            .expect("a row")
            .hover();
        h.run_steps(3);
        let button = h.query_all_by_label("Archive session").next();
        let button = button.expect("the row's button");
        if mouse {
            let at = button.rect().center();
            double_press::double_click(&mut h, at);
        } else {
            button.focus();
            h.run_steps(3);
            double_press::enter_twice(&mut h);
        }
        let asked = lock(&engine.calls);
        let archived = asked.iter().filter(|p| p.contains("archive")).count();
        assert_eq!(archived, 1, "mouse {mouse}: {asked:?}");
    }
}
