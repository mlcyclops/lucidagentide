// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session search and the Agents toggle (`desktop/renderer/app.ts` `renderSessionSearch`,
//! `paintSpokesToggle`) driven through the sessions screen against a fake engine
//! (WORKSPACE-517..532).

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::repo_git::RepoGitArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Requests, UiPrefs,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const NOW: f64 = 1_791_468_000_000.0;
const BOX: &str = "Search sessions by title or by what was said";
const ERROR_TEXT: &str =
    "Search did not answer. The engine may be restarting; try again in a moment.";
/// One frame; three of them are still inside the 180 ms debounce.
const STEP: f32 = 0.05;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn row(id: &str, title: &str, extra: &str) -> String {
    let at = NOW - 7_200_000.0;
    format!(
        r#"{{"id":"{id}","title":"{title}","model":"anthropic/claude-opus-5-5","updatedAt":{at},"turns":4{extra}}}"#
    )
}

fn list_body(hidden: u32) -> String {
    format!(
        r#"{{"ok":true,"data":{{"sessions":[{}],"ingest":[],"archived":0,"hiddenSpokes":{hidden}}}}}"#,
        row("a", "Fix the flaky login test", "")
    )
}

fn search_body(total: u32, hidden: u32, hits: &[String]) -> String {
    format!(
        r#"{{"ok":true,"data":{{"hits":[{}],"total":{total},"hiddenSpokes":{hidden}}}}}"#,
        hits.join(",")
    )
}

fn two_hits() -> Vec<String> {
    vec![
        row("t", "Sidebar search port", ""),
        row(
            "s",
            "Audit dependencies",
            r#","archived":true,"snippet":"…then the sidebar search has to mark every matched word in the reply, and keep the row two lines tall even when the text around the match is long…""#,
        ),
    ]
}

/// Answers the list with [`list_body`] and every search with `search` (`None` fails it).
#[derive(Debug, Clone)]
struct Fake {
    search: Arc<Mutex<Option<String>>>,
    hidden: u32,
    calls: Arc<Mutex<Vec<String>>>,
    /// Keep search replies here instead of answering.
    hold: bool,
    held: Arc<Mutex<Vec<Held>>>,
}

struct Held(EngineReply);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

impl Fake {
    fn answering(search: Option<String>) -> Self {
        Self {
            search: Arc::new(Mutex::new(search)),
            hidden: 3,
            calls: Arc::default(),
            hold: false,
            held: Arc::default(),
        }
    }

    fn two() -> Self {
        Self::answering(Some(search_body(2, 0, &two_hits())))
    }

    fn calls(&self, prefix: &str) -> Vec<String> {
        lock(&self.calls)
            .iter()
            .filter(|p| p.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn searches(&self) -> Vec<String> {
        self.calls("/api/sessions/search")
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        lock(&self.calls).push(call.path.clone());
        let path = call.path.as_str();
        let body = if path.starts_with("/api/sessions/search") {
            if self.hold {
                lock(&self.held).push(Held(reply));
                return;
            }
            lock(&self.search).clone()
        } else if path.starts_with("/api/sessions") {
            let hidden = if path.contains("spokes=1") {
                0
            } else {
                self.hidden
            };
            Some(list_body(hidden))
        } else {
            None
        };
        reply(body.ok_or_else(|| EngineError::Failed("HTTP 500".into())));
    }

    fn is_running(&self) -> bool {
        true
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
    let state = State {
        area: RepoGitArea::with_clock(NOW),
        requests: Requests::default(),
        engine,
        prefs,
        palette: theme::palette(theme_id).expect("theme"),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(STEP)
        .build_ui_state(
            |ui, s: &mut State| {
                theme::apply(ui.ctx(), s.palette);
                let ctx =
                    AreaCtx::new(s.palette, &s.requests, &s.engine).with_prefs(s.prefs.as_ref());
                egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
            },
            state,
        );
    h.run_steps(3);
    h
}

fn harness(engine: Fake) -> Harness<'static, State> {
    harness_full(engine, Rc::default(), "lucid-dark", WIDE)
}

/// Types into the box and stays inside the debounce.
fn type_text(h: &mut Harness<'static, State>, text: &str) {
    h.get_by_label(BOX).focus();
    h.run_steps(1);
    h.get_by_label(BOX).type_text(text);
    h.run_steps(2);
}

/// Types and lets the debounce and the answer pass.
fn search(h: &mut Harness<'static, State>, text: &str) {
    type_text(h, text);
    h.run_steps(8);
}

fn has(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

#[test]
fn typing_asks_once_after_it_stops_and_shows_the_hits() {
    let mut h = harness(Fake::two());
    type_text(&mut h, "side");
    assert_eq!(h.state().engine.searches(), Vec::<String>::new());
    search(&mut h, "bar & search");
    assert_eq!(
        h.state().engine.searches(),
        ["/api/sessions/search?q=sidebar%20%26%20search"]
    );
    for text in [
        "2 matches",
        "Session: Sidebar search port",
        "has to mark every matched word",
        "archived \u{b7} opening it restores it",
    ] {
        assert!(has(&h, text), "{text}");
    }
    assert!(!has(&h, "Fix the flaky login test"));
    assert!(!has(&h, "Add a word to narrow it."));
}

#[test]
fn a_capped_search_says_how_many_and_what_is_hidden() {
    let mut h = harness(Fake::answering(Some(search_body(72, 4, &two_hits()))));
    search(&mut h, "sidebar");
    assert!(has(&h, "Newest 2 of 72 matches"));
    assert!(has(
        &h,
        "Add a word to narrow it. 4 more in agent sessions; turn on Agents to see them."
    ));
    assert!(has(&h, "Show agent sessions (4 hidden)"));
}

#[test]
fn no_match_names_the_query() {
    let mut h = harness(Fake::answering(Some(search_body(0, 0, &[]))));
    search(&mut h, "zebra");
    assert!(has(&h, "No sessions match \"zebra\"."));
    assert!(!has(&h, "agent sessions; turn on"));
    let mut h = harness(Fake::answering(Some(search_body(0, 1, &[]))));
    search(&mut h, "zebra");
    assert!(has(
        &h,
        "No sessions match \"zebra\". 1 more in agent sessions; turn on Agents to see them."
    ));
}

#[test]
fn a_search_with_no_answer_says_so_and_the_next_one_recovers() {
    let mut h = harness(Fake::answering(None));
    search(&mut h, "sidebar");
    assert!(has(&h, ERROR_TEXT));
    *lock(&h.state().engine.search) = Some(search_body(2, 0, &two_hits()));
    search(&mut h, " port");
    assert!(has(&h, "2 matches") && !has(&h, ERROR_TEXT));
}

#[test]
fn the_list_stays_until_the_answer_and_a_stale_one_is_dropped() {
    let mut engine = Fake::two();
    engine.hold = true;
    let mut h = harness(engine);
    search(&mut h, "old");
    assert!(has(&h, "Fix the flaky login test"));
    search(&mut h, "er");
    let held = std::mem::take(&mut *lock(&h.state().engine.held));
    let mut held = held.into_iter();
    let old = held.next().expect("first search");
    let new = held.next().expect("second search");
    (new.0)(Ok(search_body(0, 0, &[])));
    (old.0)(Ok(search_body(2, 0, &two_hits())));
    h.run_steps(3);
    assert!(has(&h, "No sessions match \"older\"."));
}

#[test]
fn escape_clears_the_box_and_brings_the_list_back() {
    let mut h = harness(Fake::two());
    search(&mut h, "sidebar");
    h.key_press(Key::Escape);
    h.run_steps(8);
    assert!(has(&h, "Session: Fix the flaky login test"));
    assert!(!has(&h, "2 matches"));
    assert_eq!(h.get_by_label(BOX).value().as_deref(), Some(""));
    // The box keeps the keyboard.
    h.get_by_label(BOX).type_text("port");
    h.run_steps(10);
    assert!(has(&h, "2 matches"));
}

#[test]
fn clicking_a_hit_opens_it_like_a_row_even_beyond_the_list() {
    let mut h = harness(Fake::two());
    search(&mut h, "sidebar");
    h.get_by_label("Session: Sidebar search port").click();
    h.run_steps(3);
    // The preflight of the switch flow (WORKSPACE-568).
    assert_eq!(h.state().engine.calls("/api/fleet/status").len(), 1);
}

#[test]
fn the_agents_toggle_counts_what_is_hidden_and_remembers_the_choice() {
    let prefs = Rc::new(MemPrefs::default());
    let mut h = harness_full(Fake::two(), Rc::clone(&prefs), "lucid-dark", WIDE);
    let toggle = "Show agent sessions (3 hidden)";
    h.get_by_label(toggle).hover();
    h.run_steps(20);
    assert!(has(
        &h,
        "3 sessions your fleet agents ran are hidden. Click to show them."
    ));
    h.get_by_label(toggle).click();
    h.run_steps(4);
    assert_eq!(prefs.get("lucid.sessions.spokes").as_deref(), Some("1"));
    assert_eq!(
        h.state()
            .engine
            .calls("/api/sessions")
            .last()
            .map(String::as_str),
        Some("/api/sessions?spokes=1")
    );
    assert!(has(&h, "Hide agent sessions") && !has(&h, "hidden)"));
    search(&mut h, "sidebar");
    assert_eq!(
        h.state().engine.searches(),
        ["/api/sessions/search?q=sidebar&spokes=1"]
    );
    // Turning it off with a query on screen asks again without them.
    h.get_by_label("Hide agent sessions").click();
    h.run_steps(4);
    assert_eq!(prefs.get("lucid.sessions.spokes").as_deref(), Some("0"));
    assert_eq!(
        h.state().engine.searches().last().map(String::as_str),
        Some("/api/sessions/search?q=sidebar")
    );
    // A later run of the app starts from the stored choice.
    let _ = prefs.set("lucid.sessions.spokes", "1");
    let h = harness_full(Fake::two(), prefs, "lucid-dark", WIDE);
    assert!(has(&h, "Hide agent sessions"));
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
        let mut h = harness_full(engine(), Rc::default(), theme_id, size);
        arrange(&mut h);
        // The caret blinks: a still is taken without it.
        h.ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        h.run_steps(3);
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{theme_id} {tag}: {report:?}");
        let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        results.extend(h.take_snapshot_results());
    }
}

#[test]
fn stills_of_the_hits() {
    stills(
        "522",
        || Fake::answering(Some(search_body(72, 4, &two_hits()))),
        |h| search(h, "sidebar search"),
    );
}

#[test]
fn stills_of_no_match() {
    stills(
        "526",
        || Fake::answering(Some(search_body(0, 3, &[]))),
        |h| search(h, "zebra"),
    );
}

#[test]
fn stills_of_the_error() {
    stills("527", || Fake::answering(None), |h| search(h, "sidebar"));
}

#[test]
fn stills_of_the_box_and_the_hidden_count() {
    stills("532", Fake::two, |_| {});
}
